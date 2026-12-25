//! The local interface service: socket lifecycle, single instance, accept
//! loop, connection threads and graceful shutdown.
//!
//! Threads and blocking I/O only; no async runtime (design 0005 §15).

mod approvals;
pub(crate) mod connection;
pub(crate) mod dispatch;
pub mod event;
mod evidence_out;
mod installs;
pub(crate) mod peer;
mod portable;
pub(crate) mod probe;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::Value;
use sysemble_api::{Actor, ApiError, Client, Request, VERSION};

use self::dispatch::Handler;
use self::probe::{probe_socket, InstanceLock, LockError, SocketProbe};
use crate::control::{NoOwnership, OwnershipLookup};
use crate::home::{home_from_env, HomeLayout};
use crate::oplog::{Oplog, OplogError};

/// Default graceful-shutdown budget for in-flight requests.
pub const DEFAULT_SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// How long a client may take to send its one request line.
pub const CONNECTION_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// How often the runtime looks at detached commands that have not ended.
/// `job.list` answers from stored records, so this bounds how long a
/// command that ended on its own can keep showing as running.
pub const JOB_WATCH_INTERVAL: Duration = Duration::from_secs(2);

/// Runtime startup options.
pub struct RuntimeConfig {
    pub home: PathBuf,
    /// Initial readiness. Tests start with `false` to exercise the gate; the
    /// test host calls [`RuntimeHandle::mark_ready`] after startup.
    pub ready: bool,
    /// Whether a socket client's self-declared `client.actor` is believed.
    /// Default `false`: every socket request is an agent (revised K3).
    pub trust_client_actor: bool,
    pub ownership: Arc<dyn OwnershipLookup>,
    /// When set, the runtime owns real workspaces and runs the recovery
    /// inventory at startup.
    pub supervisor: Option<crate::supervisor::SupervisorConfig>,
    /// Whether to run the recovery inventory. Ignored without a supervisor.
    pub recover: bool,
    pub app_version: String,
    pub shutdown_grace: Duration,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self::from_env()
    }
}

impl RuntimeConfig {
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            ready: false,
            trust_client_actor: false,
            ownership: Arc::new(NoOwnership),
            supervisor: None,
            recover: true,
            app_version: VERSION.to_string(),
            shutdown_grace: DEFAULT_SHUTDOWN_GRACE,
        }
    }

    /// Runtime home from `SYSEMBLE_HOME` (contract K2).
    pub fn from_env() -> Self {
        Self::new(home_from_env())
    }

    pub fn with_ready(mut self, ready: bool) -> Self {
        self.ready = ready;
        self
    }

    pub fn with_ownership(mut self, ownership: Arc<dyn OwnershipLookup>) -> Self {
        self.ownership = ownership;
        self
    }

    /// Only the test host enables this (via `--trust-client-actor`).
    pub fn with_trust_client_actor(mut self, trust: bool) -> Self {
        self.trust_client_actor = trust;
        self
    }

    pub fn with_supervisor(mut self, supervisor: crate::supervisor::SupervisorConfig) -> Self {
        self.supervisor = Some(supervisor);
        self
    }

    pub fn with_recovery(mut self, recover: bool) -> Self {
        self.recover = recover;
        self
    }
}

/// Trusted identities for in-process calls from the app. Agents cannot obtain
/// one: the socket path always starts from an untrusted actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InProcessIdentity {
    User,
    System,
}

impl InProcessIdentity {
    pub fn actor(self) -> Actor {
        match self {
            InProcessIdentity::User => Actor::User,
            InProcessIdentity::System => Actor::System,
        }
    }
}

/// A startup failure. The already-running case carries a human-readable
/// reason for the second instance (acceptance item 8).
#[derive(Debug)]
pub enum RuntimeError {
    AlreadyRunning { home: PathBuf, reason: String },
    Io { path: PathBuf, source: io::Error },
    Oplog(OplogError),
    Thread(String),
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RuntimeError::AlreadyRunning { home, reason } => write!(
                f,
                "cannot start the Sysemble runtime for {}: {reason}",
                home.display()
            ),
            RuntimeError::Io { path, source } => {
                write!(f, "cannot access {}: {source}", path.display())
            }
            RuntimeError::Oplog(error) => write!(f, "cannot open the operation log: {error}"),
            RuntimeError::Thread(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for RuntimeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            RuntimeError::Io { source, .. } => Some(source),
            RuntimeError::Oplog(error) => Some(error),
            _ => None,
        }
    }
}

impl From<OplogError> for RuntimeError {
    fn from(error: OplogError) -> Self {
        RuntimeError::Oplog(error)
    }
}

impl From<ApiError> for RuntimeError {
    fn from(error: ApiError) -> Self {
        RuntimeError::Thread(error.to_string())
    }
}

fn io_error(path: impl Into<PathBuf>, source: io::Error) -> RuntimeError {
    RuntimeError::Io {
        path: path.into(),
        source,
    }
}

/// Shared runtime state. Hold it through [`RuntimeHandle`].
pub struct Runtime {
    home: PathBuf,
    socket_path: PathBuf,
    app_version: String,
    trust_client_actor: bool,
    // Shared with the job watcher, which must not keep the `Runtime` itself
    // alive: the instance lock is released when the last reference goes.
    ready: Arc<AtomicBool>,
    shutting_down: Arc<AtomicBool>,
    oplog: Arc<Oplog>,
    ownership: Arc<dyn OwnershipLookup>,
    supervisor: Option<Arc<crate::supervisor::Supervisor>>,
    handlers: BTreeMap<&'static str, Handler>,
    active: Mutex<usize>,
    active_changed: Condvar,
    shutdown_grace: Duration,
    cleanup_done: AtomicBool,
    /// The rules of the approval points (M4 contract Q4).
    policy: crate::approval::PolicyStore,
    _instance_lock: InstanceLock,
}

impl Runtime {
    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn app_version(&self) -> &str {
        &self.app_version
    }

    /// Whether the recovery inventory is done.
    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }

    /// Kernel entry point for the readiness gate. The next round calls this
    /// after the recovery inventory finishes; tests also use it to flip the
    /// gate back to `false`.
    pub fn set_ready(&self, ready: bool) {
        self.ready.store(ready, Ordering::SeqCst);
    }

    pub fn mark_ready(&self) {
        self.set_ready(true);
    }

    /// Whether socket clients may declare their own actor.
    pub fn trust_client_actor(&self) -> bool {
        self.trust_client_actor
    }

    /// The effective actor for a socket request (revised K3): the declared
    /// value only when this runtime was started with trust enabled, otherwise
    /// always `agent`.
    pub(crate) fn socket_actor(&self, client: &Client) -> Actor {
        if self.trust_client_actor {
            client.actor()
        } else {
            Actor::Agent
        }
    }

    /// In-process entry point for the app's own interface. It runs the same
    /// method lookup, readiness gate, control hook, parameter validation,
    /// handler dispatch and operation-log recording as the socket; only the
    /// identity is explicit and events are discarded.
    ///
    /// The synthetic client uses session `app`, agent `app`, and version
    /// [`VERSION`].
    pub fn call_in_process(
        &self,
        method: &str,
        params: Value,
        identity: InProcessIdentity,
    ) -> Result<Value, ApiError> {
        self.call_in_process_in(method, params, identity, None)
    }

    /// [`call_in_process`](Self::call_in_process) with the language to
    /// answer in; `None` states none.
    pub fn call_in_process_in(
        &self,
        method: &str,
        params: Value,
        identity: InProcessIdentity,
        lang: Option<sysemble_api::Lang>,
    ) -> Result<Value, ApiError> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let id = format!("in-process-{}", NEXT_ID.fetch_add(1, Ordering::SeqCst));
        let mut client = Client::new(VERSION, "app", "app", "").with_actor(identity.actor());
        client.lang = lang;
        let request = Request::new(id.clone(), method, params, client);
        let events = event::EventSink::discard(id);
        let (_, outcome) = dispatch::dispatch_request(
            self,
            request,
            identity.actor(),
            dispatch::Origin::InProcess,
            events,
        );
        outcome
    }

    /// The operation log of this home.
    pub fn oplog(&self) -> &Oplog {
        &self.oplog
    }

    /// The rules of the approval points.
    pub fn policy(&self) -> &crate::approval::PolicyStore {
        &self.policy
    }

    pub(crate) fn ownership(&self) -> &dyn OwnershipLookup {
        self.ownership.as_ref()
    }

    pub fn supervisor(&self) -> Option<&Arc<crate::supervisor::Supervisor>> {
        self.supervisor.as_ref()
    }

    /// The masking of attached credential values (M4 contract Q7 item 4);
    /// `None` without a supervisor.
    pub(crate) fn masker(&self) -> Option<Arc<crate::credential::mask::Masker>> {
        self.supervisor
            .as_ref()
            .map(|supervisor| supervisor.masker())
    }

    pub(crate) fn handler(&self, method: &str) -> Option<Handler> {
        self.handlers.get(method).copied()
    }

    fn connection_started(&self) {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *active += 1;
        self.active_changed.notify_all();
    }

    fn connection_finished(&self) {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *active = active.saturating_sub(1);
        self.active_changed.notify_all();
    }

    fn wait_quiescent(&self) {
        let deadline = Instant::now() + self.shutdown_grace;
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while *active > 0 {
            let now = Instant::now();
            if now >= deadline {
                eprintln!(
                    "sysemble-runtime: {} request(s) still running after the shutdown grace period",
                    *active
                );
                break;
            }
            let (guard, _) = self
                .active_changed
                .wait_timeout(active, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            active = guard;
        }
    }

    fn cleanup_socket(&self) {
        if self
            .cleanup_done
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            match fs::remove_file(&self.socket_path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => eprintln!(
                    "sysemble-runtime: cannot remove socket {}: {error}",
                    self.socket_path.display()
                ),
            }
        }
    }
}

/// Handle returned by [`start_runtime`]. Dropping it performs a graceful stop.
pub struct RuntimeHandle {
    runtime: Arc<Runtime>,
    accept_thread: Mutex<Option<JoinHandle<()>>>,
    shutdown_lock: Mutex<()>,
    stopped: AtomicBool,
}

impl RuntimeHandle {
    pub fn runtime(&self) -> &Arc<Runtime> {
        &self.runtime
    }

    pub fn socket_path(&self) -> &Path {
        self.runtime.socket_path()
    }

    pub fn home(&self) -> &Path {
        self.runtime.home()
    }

    pub fn ready(&self) -> bool {
        self.runtime.ready()
    }

    pub fn set_ready(&self, ready: bool) {
        self.runtime.set_ready(ready);
    }

    pub fn mark_ready(&self) {
        self.runtime.mark_ready();
    }

    /// In-process app call; see [`Runtime::call_in_process`].
    pub fn call_in_process(
        &self,
        method: &str,
        params: Value,
        identity: InProcessIdentity,
    ) -> Result<Value, ApiError> {
        self.runtime.call_in_process(method, params, identity)
    }

    /// Stop accepting, wait for in-flight requests (bounded), remove the
    /// socket file. Idempotent.
    pub fn shutdown(&self) {
        // Serialize concurrent calls: the second caller waits until the first
        // has stopped every helper and removed the socket.
        let _shutdown = self
            .shutdown_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        self.runtime.shutting_down.store(true, Ordering::SeqCst);
        // The job watcher is not joined: it may sit in a guest query for a
        // long time. From here on its passes change nothing.
        if let Some(supervisor) = &self.runtime.supervisor {
            supervisor.jobs.stop_watching();
        }
        if let Some(thread) = self
            .accept_thread
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            if thread.join().is_err() {
                eprintln!("sysemble-runtime: accept thread panicked");
            }
        }
        self.runtime.wait_quiescent();
        if let Some(supervisor) = &self.runtime.supervisor {
            supervisor.shutdown();
        }
        self.runtime.cleanup_socket();
    }
}

impl Drop for RuntimeHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Bind the socket, take the single-instance lock and start the accept loop.
pub fn start_runtime(config: RuntimeConfig) -> Result<RuntimeHandle, RuntimeError> {
    // Before anything is opened: an app starts with room for few files.
    let _ = crate::files::raise_once();
    let layout = HomeLayout::new(config.home.clone());
    layout
        .ensure()
        .map_err(|error| io_error(layout.run_dir(), error))?;

    let lock = InstanceLock::acquire(&layout.lock_path()).map_err(|error| match error {
        LockError::Busy { path } => RuntimeError::AlreadyRunning {
            home: layout.root().to_path_buf(),
            reason: format!(
                "another instance holds {}; stop it before starting a second runtime",
                path.display()
            ),
        },
        LockError::Io { path, source } => RuntimeError::Io { path, source },
    })?;

    let socket_path = layout.socket_path();
    if socket_path.exists() {
        match probe_socket(&socket_path) {
            SocketProbe::Alive => {
                return Err(RuntimeError::AlreadyRunning {
                    home: layout.root().to_path_buf(),
                    reason: format!("{} is already accepting connections", socket_path.display()),
                })
            }
            SocketProbe::Dead => {
                fs::remove_file(&socket_path).map_err(|error| io_error(&socket_path, error))?;
            }
        }
    }

    let listener = bind_listener(&socket_path)?;
    let oplog = Arc::new(Oplog::open(layout.oplog_dir())?);
    let supervisor = match config.supervisor {
        Some(supervisor_config) => Some(crate::supervisor::Supervisor::new(supervisor_config)?),
        None => None,
    };
    if let Some(supervisor) = &supervisor {
        supervisor.attach_oplog(Arc::clone(&oplog));
    }
    let ownership: Arc<dyn OwnershipLookup> = match &supervisor {
        Some(supervisor) => Arc::clone(supervisor) as Arc<dyn OwnershipLookup>,
        None => config.ownership,
    };
    let recover = config.recover && supervisor.is_some();
    let initial_ready = config.ready && !recover;
    let policy = crate::approval::PolicyStore::load(layout.root(), &oplog);
    let runtime = Arc::new(Runtime {
        home: layout.root().to_path_buf(),
        socket_path: socket_path.clone(),
        app_version: config.app_version,
        trust_client_actor: config.trust_client_actor,
        ready: Arc::new(AtomicBool::new(initial_ready)),
        shutting_down: Arc::new(AtomicBool::new(false)),
        oplog,
        ownership,
        supervisor: supervisor.clone(),
        handlers: dispatch::build_handlers(),
        active: Mutex::new(0),
        active_changed: Condvar::new(),
        shutdown_grace: config.shutdown_grace,
        cleanup_done: AtomicBool::new(false),
        policy,
        _instance_lock: lock,
    });

    let accept_runtime = Arc::clone(&runtime);
    let accept_thread = thread::Builder::new()
        .name("sysemble-accept".to_string())
        .spawn(move || accept_loop(accept_runtime, listener))
        .map_err(|error| {
            RuntimeError::Thread(format!("cannot start the accept thread: {error}"))
        })?;

    if let Some(supervisor) = runtime.supervisor.clone() {
        let ready = Arc::clone(&runtime.ready);
        let stop = Arc::clone(&runtime.shutting_down);
        thread::Builder::new()
            .name("sysemble-job-watch".to_string())
            .spawn(move || job_watch_loop(ready, stop, supervisor))
            .map_err(|error| {
                RuntimeError::Thread(format!("cannot start the job watcher: {error}"))
            })?;
    }

    if recover {
        if let Some(supervisor) = supervisor {
            let recovery_runtime = Arc::clone(&runtime);
            thread::Builder::new()
                .name("sysemble-recovery".to_string())
                .spawn(move || {
                    if let Err(error) = supervisor.recover() {
                        eprintln!("sysemble-runtime: recovery inventory failed: {error}");
                    }
                    recovery_runtime.set_ready(true);
                })
                .map_err(|error| {
                    RuntimeError::Thread(format!("cannot start the recovery thread: {error}"))
                })?;
        }
    }

    Ok(RuntimeHandle {
        runtime,
        accept_thread: Mutex::new(Some(accept_thread)),
        shutdown_lock: Mutex::new(()),
        stopped: AtomicBool::new(false),
    })
}

fn bind_listener(socket_path: &Path) -> Result<UnixListener, RuntimeError> {
    let listener = match UnixListener::bind(socket_path) {
        Ok(listener) => listener,
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
            // A peer may have died between the probe and the bind.
            let _ = fs::remove_file(socket_path);
            UnixListener::bind(socket_path).map_err(|error| io_error(socket_path, error))?
        }
        Err(error) => return Err(io_error(socket_path, error)),
    };
    fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600))
        .map_err(|error| io_error(socket_path, error))?;
    Ok(listener)
}

/// Keep the stored state of detached commands current.
///
/// Nothing else notices when a detached command ends on its own: without
/// this loop its job stays `running` (and the host stays awake) until a
/// client asks for that one job. The loop sleeps in short slices so it ends
/// soon after a shutdown, and stays out of the way until the recovery
/// inventory has finished. It holds the two flags, not the `Runtime`: a
/// reference to the runtime here would keep the instance lock held after
/// the handle is gone and make an immediate restart fail.
fn job_watch_loop(
    ready: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    supervisor: Arc<crate::supervisor::Supervisor>,
) {
    const SLICE: Duration = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    while !stop.load(Ordering::SeqCst) {
        thread::sleep(SLICE);
        waited += SLICE;
        if waited < JOB_WATCH_INTERVAL {
            continue;
        }
        waited = Duration::ZERO;
        if !ready.load(Ordering::SeqCst) {
            continue;
        }
        supervisor.jobs.refresh_active(&supervisor);
        // Requests whose wait for the user is over (M4 contract Q4 item 9).
        supervisor.jobs.expire_held(crate::oplog::now_millis());
    }
}

fn accept_loop(runtime: Arc<Runtime>, listener: UnixListener) {
    if let Err(error) = listener.set_nonblocking(true) {
        eprintln!("sysemble-runtime: cannot set the listener non-blocking: {error}");
        return;
    }
    while !runtime.shutting_down.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _address)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(CONNECTION_READ_TIMEOUT));
                let _ = stream.set_write_timeout(Some(CONNECTION_READ_TIMEOUT));
                runtime.connection_started();
                let guard = ConnectionGuard {
                    runtime: Arc::clone(&runtime),
                };
                let thread_runtime = Arc::clone(&runtime);
                let spawn = thread::Builder::new()
                    .name("sysemble-connection".to_string())
                    .spawn(move || {
                        let _guard = guard;
                        connection::handle(thread_runtime, stream);
                    });
                if let Err(error) = spawn {
                    // The closure (and its guard) was dropped, so the active
                    // count is already back to normal.
                    eprintln!("sysemble-runtime: cannot start a connection thread: {error}");
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                eprintln!("sysemble-runtime: accept failed: {error}");
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

struct ConnectionGuard {
    runtime: Arc<Runtime>,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.runtime.connection_finished();
    }
}
