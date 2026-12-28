//! `env.forward`, `target.forward` and `forward.list` (design 0029 §2, §6):
//! which forwards are open, what is checked before one is opened, who may
//! open one, and what closes them. The sockets are in `relay`.
//!
//! A forward belongs to one start of one machine. Whatever ends that start
//! closes it, and nothing opens it again but a new request.

use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use serde_json::json;
use sysemble_api::{
    Actor, ApiError, EnvForwardParams, ErrorCode, ForwardAction, ForwardBy, ForwardInfo,
    ForwardListParams, ForwardListResult, ForwardResult, TargetForwardParams, DEFAULT_TARGET_NAME,
    FORWARDS_PER_MACHINE, FORWARD_HOST, THIS_COMPUTER,
};

use super::relay::{self, GuestStream, OpenError, Relay, Way};
use super::window::WindowKey;
use super::{user_controls, Supervisor};
use crate::exec::{ssh, Executor, Forward, WorkspaceAccess};
use crate::i18n::{fill, tr};
use crate::oplog::{now_timestamp, params_sha256, Oplog, OplogEntry};
use crate::target::peer::net::dial::{Dialer, DIALED_MAX};

/// How long a workspace may take to answer on a port.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a request waits for a handover, a checkpoint or a stop that is
/// under way.
const CHANGING_WAIT: Duration = Duration::from_secs(10);

/// Connects to a workspace's address and port instead of the host's own
/// `connect` (tests: there is no guest at the address).
pub type ForwardDial = Arc<dyn Fn(Ipv4Addr, u16) -> io::Result<TcpStream> + Send + Sync>;

/// What closed a forward that nobody asked to close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardEnd {
    /// The machine is stopped: down, remove, restore, reset, the target's
    /// down, the runtime's end.
    Stop,
    /// The machine is put away with its memory.
    Suspend,
    /// The user hands the workspace back.
    Handback,
    /// The machine went away by itself.
    Gone,
}

impl ForwardEnd {
    fn words(self) -> &'static str {
        match self {
            ForwardEnd::Stop => "the machine is stopped",
            ForwardEnd::Suspend => "the machine is suspended",
            ForwardEnd::Handback => "the workspace is handed back",
            ForwardEnd::Gone => "the machine has gone",
        }
    }
}

struct Entry {
    id: u64,
    info: ForwardInfo,
    relay: Relay,
}

/// The forwards that are open. Never a verdict's or a self-test's own
/// machine: those have no key to be asked for by.
#[derive(Default)]
pub struct ForwardLedger {
    entries: Mutex<Vec<Entry>>,
    next: AtomicU64,
    oplog: OnceLock<Arc<Oplog>>,
}

fn of(info: &ForwardInfo, key: &WindowKey) -> bool {
    info.env == key.env && info.target == key.target
}

/// `127.0.0.1:18000 -> 8000`, after the target's name when it is a target's.
fn ends(info: &ForwardInfo) -> String {
    let name = match &info.target {
        Some(target) => format!("{target} "),
        None => String::new(),
    };
    format!(
        "{name}{}:{} -> {}",
        info.host, info.host_port, info.guest_port
    )
}

impl ForwardLedger {
    pub fn attach_oplog(&self, oplog: Arc<Oplog>) {
        let _ = self.oplog.set(oplog);
    }

    fn entries(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The open forwards `wanted` says yes to, by machine and host port.
    fn list(&self, wanted: impl Fn(&ForwardInfo) -> bool) -> Vec<ForwardInfo> {
        let mut found: Vec<ForwardInfo> = self
            .entries()
            .iter()
            .map(|entry| entry.info.clone())
            .filter(wanted)
            .collect();
        found.sort_by(|a, b| {
            (&a.env, &a.target, a.host_port).cmp(&(&b.env, &b.target, b.host_port))
        });
        found
    }

    /// The forwards into one machine.
    pub fn into_machine(&self, key: &WindowKey) -> Vec<ForwardInfo> {
        self.list(|info| of(info, key))
    }

    /// Listen and carry. The same forward open already is answered with it.
    fn open(
        self: &Arc<Self>,
        key: &WindowKey,
        guest_port: u16,
        host_port: u16,
        by: ForwardBy,
        way: Arc<dyn Way>,
    ) -> Result<ForwardResult, ApiError> {
        // Held to the end: the loop's own ending waits for the entry to be
        // there before it takes it out.
        let mut entries = self.entries();
        let mine: Vec<&Entry> = entries.iter().filter(|e| of(&e.info, key)).collect();
        if let Some(same) = mine
            .iter()
            .find(|e| e.info.host_port == host_port && e.info.guest_port == guest_port)
        {
            return Ok(ForwardResult {
                forward: same.info.clone(),
                changed: false,
            });
        }
        if mine.len() >= FORWARDS_PER_MACHINE {
            return Err(too_many());
        }
        let (listener, bound) =
            relay::listen(host_port).map_err(|error| listening(error, host_port))?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let ledger = Arc::downgrade(self);
        let relay = Relay::start(listener, way, move || {
            if let Some(ledger) = ledger.upgrade() {
                ledger.gone(id);
            }
        })
        .map_err(|error| ApiError::internal(format!("cannot start the forward: {error}")))?;
        let info = ForwardInfo {
            env: key.env.clone(),
            target: key.target.clone(),
            host: FORWARD_HOST.to_string(),
            host_port: bound,
            guest_port,
            since: now_timestamp(),
            by,
        };
        entries.push(Entry {
            id,
            info: info.clone(),
            relay,
        });
        Ok(ForwardResult {
            forward: info,
            changed: true,
        })
    }

    /// Take out what `wanted` says yes to and close it. The sockets are
    /// closed after the ledger has been let go of: closing one waits for its
    /// loop, and the loop may be on its way into the ledger.
    fn take(&self, wanted: impl Fn(&Entry) -> bool) -> Vec<ForwardInfo> {
        let taken: Vec<Entry> = {
            let mut entries = self.entries();
            let (taken, kept) = std::mem::take(&mut *entries).into_iter().partition(wanted);
            *entries = kept;
            taken
        };
        taken
            .into_iter()
            .map(|entry| {
                drop(entry.relay);
                entry.info
            })
            .collect()
    }

    fn close(&self, key: &WindowKey, host_port: u16) -> Option<ForwardInfo> {
        self.take(|entry| of(&entry.info, key) && entry.info.host_port == host_port)
            .pop()
    }

    /// Close every forward of workspace `env` (`target`: only that one's)
    /// and write each into the history.
    pub fn close_all(&self, env: &str, target: Option<&str>, why: ForwardEnd) {
        let closed = self.take(|entry| {
            entry.info.env == env && (target.is_none() || entry.info.target.as_deref() == target)
        });
        for info in closed {
            self.record_end(&info, why);
        }
    }

    /// Close everything: the runtime is going away.
    pub fn close_everything(&self) {
        for info in self.take(|_| true) {
            self.record_end(&info, ForwardEnd::Stop);
        }
    }

    /// A loop ended by itself.
    fn gone(&self, id: u64) {
        for info in self.take(|entry| entry.id == id) {
            self.record_end(&info, ForwardEnd::Gone);
        }
    }

    fn record_end(&self, info: &ForwardInfo, why: ForwardEnd) {
        self.record(
            info,
            "system",
            Actor::System,
            format!("forward: closed {} ({})", ends(info), why.words()),
        );
    }

    /// The row of a forward opened by a request that had been held: the
    /// request's own row says only that it had to wait.
    pub(crate) fn record_approved(&self, info: &ForwardInfo, session: &str) {
        self.record(
            info,
            session,
            Actor::Agent,
            format!("forward: add {} (approved)", ends(info)),
        );
    }

    fn record(&self, info: &ForwardInfo, session: &str, actor: Actor, summary: String) {
        let Some(oplog) = self.oplog.get() else {
            return;
        };
        let written = oplog.append(OplogEntry {
            session: session.to_string(),
            actor,
            method: if info.target.is_some() {
                "target.forward"
            } else {
                "env.forward"
            }
            .to_string(),
            target: info.env.clone(),
            params_sha256: params_sha256(&json!({
                "host_port": info.host_port,
                "guest_port": info.guest_port,
            })),
            summary,
            result: "ok".to_string(),
            duration_ms: 0,
            job: None,
        });
        if let Err(error) = written {
            eprintln!("sysemble-runtime: cannot write a forward's record: {error}");
        }
    }
}

/// Into a workspace: to its own address, as SSH goes, and where nothing
/// takes the connection there, to its loopback over SSH. A server that
/// listens on `localhost` alone is reached that way, and any server while
/// the system does not let this program onto the local network.
struct IntoWorkspace {
    /// `None`: the machine is on no network of the host's, and SSH reaches
    /// it by a socket file.
    address: Option<Ipv4Addr>,
    port: u16,
    gone: Arc<AtomicBool>,
    dial: Option<ForwardDial>,
    loopback: Loopback,
}

impl IntoWorkspace {
    fn direct(&self, address: Ipv4Addr) -> io::Result<TcpStream> {
        match &self.dial {
            Some(dial) => dial(address, self.port),
            None => TcpStream::connect_timeout(
                &SocketAddrV4::new(address, self.port).into(),
                CONNECT_TIMEOUT,
            ),
        }
    }
}

/// Whether another way in is worth trying. Refused: no server at that
/// address. The others are what macOS answers an app that the user has not
/// (yet) allowed to reach devices on the local network, which the guests are
/// to it; `ssh` is let through all the same.
fn turned_away(kind: io::ErrorKind) -> bool {
    matches!(
        kind,
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::HostUnreachable
            | io::ErrorKind::NetworkUnreachable
            | io::ErrorKind::PermissionDenied
    )
}

impl Way for IntoWorkspace {
    fn connect(&self) -> io::Result<GuestStream> {
        if let Some(address) = self.address {
            match self.direct(address) {
                Err(error) if turned_away(error.kind()) => {}
                answered => return answered.map(GuestStream::Tcp),
            }
        }
        if !self.standing() {
            return Err(io::ErrorKind::NotConnected.into());
        }
        self.loopback.connect().map(GuestStream::Unix)
    }

    fn standing(&self) -> bool {
        !self.gone.load(Ordering::SeqCst)
    }
}

/// A port of a workspace's own loopback, over an SSH connection that is made
/// when it is first needed and again when it has ended.
struct Loopback {
    executor: Arc<dyn Executor>,
    access: WorkspaceAccess,
    port: u16,
    carrier: Mutex<Option<Carrier>>,
}

/// The connection, and the socket file it listens on.
struct Carrier {
    forward: Forward,
    socket: PathBuf,
}

impl Drop for Carrier {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
    }
}

impl Loopback {
    fn connect(&self) -> io::Result<UnixStream> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut carrier = self.carrier.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(standing) = carrier.as_mut() {
            if standing.forward.alive() {
                return UnixStream::connect(&standing.socket);
            }
        }
        *carrier = None;
        // In the directory of the SSH connections, which only this user can
        // enter: the path is short and has nothing in it that `-L` reads as
        // its own.
        let directory = ssh::control_dir();
        ssh::ensure_private_directory(&directory)
            .map_err(|error| io::Error::other(error.to_string()))?;
        let socket = directory.join(format!(
            "fwd-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&socket);
        let forward = self
            .executor
            .loopback_socket(&self.access, self.port, &socket)
            .map_err(|error| {
                let _ = std::fs::remove_file(&socket);
                io::Error::other(error.to_string())
            })?;
        let stream = UnixStream::connect(&socket);
        *carrier = Some(Carrier { forward, socket });
        stream
    }
}

/// Into a peer target: its forwarding loop, as SSH goes.
struct IntoPeer {
    dialer: Dialer,
    port: u16,
}

impl Way for IntoPeer {
    fn connect(&self) -> io::Result<GuestStream> {
        self.dialer.dial(self.port).map(GuestStream::Unix)
    }

    fn standing(&self) -> bool {
        self.dialer.standing()
    }

    /// All the forwards into one target share the loop's places. Two that
    /// look at the last one together both go on, and one waits in
    /// [`Dialer::dial`] for the next.
    fn room(&self, _open: usize) -> bool {
        self.dialer.open() < DIALED_MAX
    }
}

/// A forward somebody asks for: to `target` or to the workspace itself.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked<'a> {
    pub env: Option<&'a str>,
    /// `None`: the workspace; `Some(name)`: a target, `name` as given.
    pub target: Option<Option<&'a str>>,
    pub action: ForwardAction,
    pub guest_port: Option<u16>,
    pub host_port: Option<u16>,
}

impl<'a> From<&'a EnvForwardParams> for Asked<'a> {
    fn from(params: &'a EnvForwardParams) -> Self {
        Self {
            env: params.env.as_deref(),
            target: None,
            action: params.action,
            guest_port: params.guest_port,
            host_port: params.host_port,
        }
    }
}

impl<'a> From<&'a TargetForwardParams> for Asked<'a> {
    fn from(params: &'a TargetForwardParams) -> Self {
        Self {
            env: params.env.as_deref(),
            target: Some(params.name.as_deref()),
            action: params.action,
            guest_port: params.guest_port,
            host_port: params.host_port,
        }
    }
}

/// What the checks of an `add` found.
pub(crate) struct ForwardPlan {
    pub env: String,
    /// The same forward is open: nothing to ask the user about.
    pub already: bool,
    /// The sentence the user reads.
    pub summary: String,
}

impl Supervisor {
    /// The forwards that are open.
    pub fn forwards(&self) -> &Arc<ForwardLedger> {
        &self.forwards
    }

    /// Close the forwards of workspace `name` (`target`: of that target
    /// only). For whatever ends the start of a machine, before it does.
    pub fn close_forwards(&self, name: &str, target: Option<&str>, why: ForwardEnd) {
        self.forwards.close_all(name, target, why);
    }

    /// `forward.list`.
    pub fn forward_list(
        &self,
        params: &ForwardListParams,
        session: &str,
    ) -> Result<ForwardListResult, ApiError> {
        let env = match params.env.as_deref() {
            Some(env) => Some(self.resolve_existing(Some(env), session)?),
            None => None,
        };
        Ok(ForwardListResult {
            forwards: self
                .forwards
                .list(|info| env.as_ref().is_none_or(|env| *env == info.env)),
        })
    }

    /// `env.forward` and `target.forward`, once they may run: asked by the
    /// user, let go by the user, or with the gate off.
    pub(crate) fn forward(
        &self,
        asked: Asked<'_>,
        session: &str,
        by: ForwardBy,
    ) -> Result<ForwardResult, ApiError> {
        let env = self.resolve_for_operation(asked.env, session)?;
        if asked.action == ForwardAction::Remove {
            let key = self.forward_key(&env, asked.target)?;
            let port = asked.host_port.unwrap_or(0);
            return self
                .forwards
                .close(&key, port)
                .map(|forward| ForwardResult {
                    forward,
                    changed: true,
                })
                .ok_or_else(|| no_such_forward(port));
        }
        let guest_port = asked.guest_port.unwrap_or(0);
        let lock = self.handover_lock(&env);
        let deadline = Instant::now() + CHANGING_WAIT;
        let _handover = loop {
            match lock.try_lock() {
                Ok(guard) => break guard,
                Err(TryLockError::Poisoned(poisoned)) => break poisoned.into_inner(),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(TryLockError::WouldBlock) => return Err(changing()),
            }
        };
        let _shared = loop {
            match self.locks.try_shared(&env, "forward") {
                Ok(slot) => break slot,
                Err(_) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => return Err(changing()),
            }
        };
        // The user may have taken over since the request was made.
        if by == ForwardBy::Agent && user_controls(self.paths(&env).read_ownership().owner()) {
            return Err(ApiError::new(
                ErrorCode::SysembleUserInControl,
                format!("workspace `{env}` is controlled by the user"),
            ));
        }
        let key = self.forward_key(&env, asked.target)?;
        let way = self.forward_way(&key, guest_port)?;
        self.forwards
            .open(&key, guest_port, asked.host_port.unwrap_or(0), by, way)
    }

    /// Everything an `add` checks before it opens anything (design 0017 §2:
    /// what waits for approval has passed these). Opens nothing.
    pub(crate) fn forward_checks(
        &self,
        asked: Asked<'_>,
        session: &str,
    ) -> Result<ForwardPlan, ApiError> {
        let env = self.resolve_for_operation(asked.env, session)?;
        let key = self.forward_key(&env, asked.target)?;
        let guest_port = asked.guest_port.unwrap_or(0);
        let host_port = asked.host_port.unwrap_or(0);
        self.forward_way(&key, guest_port)?;
        let mine = self.forwards.into_machine(&key);
        let already = mine
            .iter()
            .any(|info| info.host_port == host_port && info.guest_port == guest_port);
        if !already {
            if mine.len() >= FORWARDS_PER_MACHINE {
                return Err(too_many());
            }
            if host_port != 0 {
                relay::listen(host_port).map_err(|error| listening(error, host_port))?;
            }
        }
        let machine = match &key.target {
            None => format!("workspace {env}"),
            Some(target) => format!("target {target} of workspace {env}"),
        };
        let from = match host_port {
            0 => format!("a free port of {FORWARD_HOST}"),
            port => format!("{FORWARD_HOST}:{port}"),
        };
        Ok(ForwardPlan {
            env,
            already,
            summary: format!("open {from} on {THIS_COMPUTER} to port {guest_port} of {machine}"),
        })
    }

    fn forward_key(&self, env: &str, target: Option<Option<&str>>) -> Result<WindowKey, ApiError> {
        let Some(asked) = target else {
            return Ok(WindowKey::workspace(env));
        };
        let which = self
            .roster(env)?
            .resolve(asked)?
            .unwrap_or_else(|| DEFAULT_TARGET_NAME.to_string());
        Ok(WindowKey::target(env, &which))
    }

    /// The way into the machine `key` names, which must be running.
    fn forward_way(&self, key: &WindowKey, port: u16) -> Result<Arc<dyn Way>, ApiError> {
        let env = key.env.as_str();
        self.refuse_while_suspended(env)?;
        let record = self
            .record(env)
            .filter(|record| record.state == "ready")
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleBusy,
                    fill("工位 `{env}` 没在运行", &[("env", &env)]),
                )
                .with_next(tr("先启动工位，再开转发"))
            })?;
        let Some(target) = &key.target else {
            let gone = self
                .helpers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(env)
                .map(super::Helper::gone);
            let access = self.access(&record);
            let address = access.address.parse().ok();
            let (Some(gone), true) = (gone, address.is_some() || access.socket().is_some()) else {
                return Err(ApiError::internal(format!(
                    "workspace `{env}` is ready but has no helper or no address"
                )));
            };
            return Ok(Arc::new(IntoWorkspace {
                address,
                port,
                gone,
                dial: self.config.forward_dial.clone(),
                loopback: Loopback {
                    executor: Arc::clone(&self.config.executor),
                    access,
                    port,
                    carrier: Mutex::new(None),
                },
            }));
        };
        let record = self
            .roster(env)?
            .store(target)
            .load()
            .map_err(|error| {
                ApiError::internal(format!(
                    "the record of target `{target}` in workspace `{env}` cannot be read: {error}"
                ))
            })?
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    fill(
                        "工位 `{env}` 里没有被测机 `{name}`",
                        &[("env", &env), ("name", target)],
                    ),
                )
                .with_next(fill(
                    "先看有哪些被测机：sysemble target list {env}",
                    &[("env", &env)],
                ))
            })?;
        let never = |backend: &str, message: &str, next: &str| {
            ApiError::invalid(tr(message))
                .with_next(tr(next))
                .with_details(json!({
                    "backend": backend,
                    "method": "target.forward",
                    "available": "never",
                    "package": null,
                }))
        };
        if !record.is_peer() {
            return Err(never(
                "emulated",
                "模拟的被测机在工位里，没有自己的转发",
                "用 env.forward 转到工位，在工位里再接到被测机",
            ));
        }
        self.refuse_on_suspended_target(env, target, "target.forward")?;
        if !self
            .peer_driver(env, target, None)
            .is_running(&record.instance)
        {
            return Err(ApiError::new(
                ErrorCode::SysembleTargetExited,
                fill("被测机 `{name}` 已停", &[("name", target)]),
            )
            .with_next(tr("先重新启动被测机，再开转发")));
        }
        let dialer = self.peers.dialer(&record.instance).ok_or_else(|| {
            never(
                "peer",
                "这台被测机没有网卡，转发进不去",
                "去掉定义里的 `network: none`，重新起这台被测机",
            )
        })?;
        Ok(Arc::new(IntoPeer { dialer, port }))
    }
}

fn too_many() -> ApiError {
    ApiError::new(
        ErrorCode::SysembleBudgetExceeded,
        fill("这台机器已经有 {n} 条转发", &[("n", &FORWARDS_PER_MACHINE)]),
    )
    .with_next(tr("先收掉一条再开"))
}

fn changing() -> ApiError {
    ApiError::new(
        ErrorCode::SysembleBusy,
        tr("工位正在交接、做检查点、恢复或停机，转发没有开"),
    )
    .with_next(tr("等这个操作结束后再试"))
}

fn no_such_forward(port: u16) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleNotFound,
        fill("宿主端口 {port} 上没有这台机器的转发", &[("port", &port)]),
    )
    .with_next(tr("看现在开着哪些：sysemble forward list"))
}

fn listening(error: OpenError, port: u16) -> ApiError {
    match error {
        OpenError::Taken => ApiError::new(
            ErrorCode::SysembleBusy,
            fill("宿主端口 {port} 已经被占", &[("port", &port)]),
        )
        .with_next(tr("换一个端口，或不指定端口，由系统分配")),
        OpenError::Failed(error) => ApiError::new(
            ErrorCode::SysembleInternal,
            fill("宿主端口打不开：{error}", &[("error", &error)]),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::peer::net::dial::{dialer, Dialed};
    use std::io::{Read, Write};
    use std::net::Shutdown;
    use std::time::{Duration, Instant};

    /// The forwarding loop of a target, with a server behind it that sends one
    /// byte back: like the real one it closes what comes beyond its places.
    /// How many it has closed that way.
    fn the_loop(dialed: Dialed, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<usize> {
        std::thread::spawn(move || {
            let mut open: Vec<std::thread::JoinHandle<()>> = Vec::new();
            let mut closed = 0;
            while !stop.load(Ordering::SeqCst) {
                for (mut stream, _) in dialed.take() {
                    open.retain(|one| !one.is_finished());
                    if open.len() >= DIALED_MAX {
                        closed += 1;
                        continue;
                    }
                    open.push(std::thread::spawn(move || {
                        let mut byte = [0u8; 1];
                        if stream.read_exact(&mut byte).is_ok() {
                            std::thread::sleep(Duration::from_millis(2));
                            let _ = stream.write_all(&byte);
                        }
                        let _ = stream.shutdown(Shutdown::Both);
                    }));
                }
                open.retain(|one| !one.is_finished());
                dialed.carrying(open.len());
                std::thread::sleep(Duration::from_millis(1));
            }
            closed
        })
    }

    /// Many at once into a target: those that find no place wait for one, and
    /// none ends without an answer.
    #[test]
    fn a_connection_that_finds_no_place_in_the_target_waits_for_one() {
        let (dialer, dialed) = dialer().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let carried = the_loop(dialed, Arc::clone(&stop));
        let (listener, port) = relay::listen(0).unwrap();
        let way = Arc::new(IntoPeer { dialer, port: 80 });
        let _relay = Relay::start(listener, way, || {}).unwrap();
        let clients: Vec<_> = (0..4 * DIALED_MAX as u8)
            .map(|number| {
                std::thread::spawn(move || {
                    let mut answers = 0;
                    for _ in 0..8 {
                        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(20)))
                            .unwrap();
                        let mut back = Vec::new();
                        if stream.write_all(&[number]).is_ok()
                            && stream.read_to_end(&mut back).is_ok()
                            && back == [number]
                        {
                            answers += 1;
                        }
                    }
                    answers
                })
            })
            .collect();
        let began = Instant::now();
        let answers: usize = clients.into_iter().map(|one| one.join().unwrap()).sum();
        stop.store(true, Ordering::SeqCst);
        let closed = carried.join().unwrap();
        assert_eq!(
            (answers, closed),
            (4 * DIALED_MAX * 8, 0),
            "{:?}",
            began.elapsed()
        );
    }
}
