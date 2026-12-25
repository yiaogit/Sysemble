//! The closed validation machine (K9, design §8).
//!
//! One small interface: start a machine (with any number of extra read-only
//! disks) → run a command in it and take the output → destroy it. The machine
//! boots a clone of the base image through the normal helper (`--mode runner
//! --no-repo`), is reachable only with the runtime's own key (`keys/
//! runtime_ed25519`), gets its address from the same lease table as
//! workspaces, and reuses the supervisor's executor/tool delivery.
//!
//! Everything the runner creates lives under `runners/<id>/` and is removed on
//! every exit path: normal completion, a failed command, timeouts, job
//! cancellation and a normal runtime exit (an `atexit` hook stops any helper
//! and removes the directory/lease; the helper also notices its parent going
//! away). Leftovers after a hard kill are removed by the supervisor's startup
//! recovery.
//!
//! The helper accepts `--extra-disk` repeatedly but `HelperSpec` only carries
//! one path, so the runner launches a tiny shell wrapper that appends the
//! remaining `--extra-disk <path>:ro` arguments. The report lists the missing
//! supervisor interface (`extra_disks: Vec<PathBuf>`); nothing here copies the
//! helper lifecycle.

pub mod state;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_api::{ApiError, ErrorCode};
use sysemble_env::ResolvedImage;

use crate::exec::ssh::SOCKET_HOST;
use crate::exec::{ExecError, ExecRequest, WorkspaceAccess};
use crate::server::event::EventSink;
use crate::supervisor::{
    write_json_atomic, Helper, HelperSpec, HostNetwork, RunnerPaths, Supervisor, GUEST_TOOL,
};
use crate::target::peer::room::{Room, Stage};

/// Fixed size of a validation machine (K9 asks for a configuration item).
#[derive(Debug, Clone)]
pub struct RunnerConfig {
    pub cpus: u32,
    pub memory_mb: u64,
    /// How long the helper may take to report `ready`.
    pub ready_timeout: Duration,
    /// How long an SSH connection may take to succeed after ready.
    pub connect_timeout: Duration,
    /// Default limit for one command executed in the machine.
    pub command_timeout: Duration,
    /// Upper bound for one whole diff job.
    pub overall_timeout: Duration,
    /// How long the helper gets to stop gracefully.
    pub shutdown_timeout: u64,
    /// M1: one validation machine at a time.
    pub max_concurrent: usize,
    pub network: HostNetwork,
}

impl Default for RunnerConfig {
    fn default() -> Self {
        Self {
            cpus: 2,
            memory_mb: 2048,
            ready_timeout: Duration::from_secs(120),
            connect_timeout: Duration::from_secs(30),
            command_timeout: Duration::from_secs(120),
            overall_timeout: Duration::from_secs(300),
            shutdown_timeout: 10,
            max_concurrent: 1,
            network: HostNetwork::from_env(),
        }
    }
}

/// What to start a validation machine with.
#[derive(Debug, Clone)]
pub struct RunnerSpec {
    /// Extra disks, in the order the guest sees them: `/dev/vdb`, `/dev/vdc`, …
    /// They are always attached read-only.
    pub extra_disks: Vec<PathBuf>,
    /// A directory of the host shown to the machine read-only at
    /// [`SHARE_MOUNT_POINT`] (design 0014 §1.2: the inputs of a verdict).
    /// Read-only is enforced by the host side of the share.
    pub share: Option<PathBuf>,
    pub config: RunnerConfig,
    /// What it goes by in the host's memory budget (MP contract item 6);
    /// its own id when nothing is said.
    pub label: Option<String>,
}

impl RunnerSpec {
    pub fn new(extra_disks: Vec<PathBuf>) -> Self {
        Self {
            extra_disks,
            share: None,
            config: RunnerConfig::default(),
            label: None,
        }
    }
}

/// Where a validation machine sees its read-only share: the path a workspace
/// has its shared directory at, so that a path written for one is a path in
/// the other.
pub const SHARE_MOUNT_POINT: &str = "/work";

/// The name the helper gives the share (the same one a workspace's has).
const SHARE_TAG: &str = "sysemble-repo";

/// How long mounting the share may take.
const SHARE_MOUNT_TIMEOUT: Duration = Duration::from_secs(30);

/// The result of one command in the validation machine.
#[derive(Debug, Clone)]
pub struct RunnerOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub(crate) struct ConcurrencySlot {
    home: PathBuf,
}

impl Drop for ConcurrencySlot {
    fn drop(&mut self) {
        if let Some(table) = active_table() {
            let mut table = table.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(count) = table.get_mut(&self.home) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    table.remove(&self.home);
                }
            }
        }
    }
}

fn active_table() -> Option<&'static Mutex<BTreeMap<PathBuf, usize>>> {
    static TABLE: OnceLock<Mutex<BTreeMap<PathBuf, usize>>> = OnceLock::new();
    Some(TABLE.get_or_init(|| Mutex::new(BTreeMap::new())))
}

pub(crate) fn acquire_slot(home: &Path, limit: usize) -> Result<ConcurrencySlot, ApiError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let _ = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut table = active_table()
        .expect("active table")
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let count = table.get(home).copied().unwrap_or(0);
    if count >= limit {
        return Err(ApiError::new(
            ErrorCode::SysembleBusy,
            format!(
                "another validation machine is already running (limit {limit}); \
                 wait for it to finish and retry"
            ),
        ));
    }
    table.insert(home.to_path_buf(), count + 1);
    drop(table);
    Ok(ConcurrencySlot {
        home: home.to_path_buf(),
    })
}

/// One running closed validation machine.
pub struct Runner {
    supervisor: Arc<Supervisor>,
    id: String,
    paths: RunnerPaths,
    config: RunnerConfig,
    address: Option<String>,
    access: Option<WorkspaceAccess>,
    helper: Option<Helper>,
    key: PathBuf,
    /// Its memory in the host's budget, from before its helper is launched
    /// until after that is gone. Given back before the slot: who gets the
    /// slot must not find this machine's memory still taken.
    room: Option<Room>,
    _slot: ConcurrencySlot,
    cleaned: bool,
    registered: bool,
}

impl Runner {
    /// Start a validation machine. Extra disks must already exist; they are
    /// attached read-only in the given order.
    pub fn start(supervisor: &Arc<Supervisor>, spec: RunnerSpec) -> Result<Runner, ApiError> {
        let home = supervisor.home().to_path_buf();
        let slot = acquire_slot(&home, spec.config.max_concurrent.max(1))?;
        let mut runner = Runner {
            supervisor: Arc::clone(supervisor),
            id: new_runner_id(),
            paths: supervisor.runner_paths(""),
            config: spec.config,
            address: None,
            access: None,
            helper: None,
            key: PathBuf::new(),
            room: None,
            _slot: slot,
            cleaned: false,
            registered: false,
        };
        // The id depends on the atomically generated name above; fill the
        // paths before creating anything.
        runner.paths = supervisor.runner_paths(&runner.id);
        let label = spec
            .label
            .unwrap_or_else(|| format!("runner:{}", runner.id));
        match runner.start_inner(spec.extra_disks, spec.share, &label) {
            Ok(()) => Ok(runner),
            Err(error) => {
                runner.cleanup();
                Err(error)
            }
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn paths(&self) -> &RunnerPaths {
        &self.paths
    }

    pub fn access(&self) -> Option<&WorkspaceAccess> {
        self.access.as_ref()
    }

    fn start_inner(
        &mut self,
        extra_disks: Vec<PathBuf>,
        share: Option<PathBuf>,
        label: &str,
    ) -> Result<(), ApiError> {
        if let Some(share) = &share {
            let is_directory = fs::symlink_metadata(share)
                .map(|metadata| metadata.file_type().is_dir())
                .unwrap_or(false);
            if !is_directory {
                return Err(ApiError::internal(format!(
                    "the directory to share with the validation machine, {}, is not a directory",
                    share.display()
                )));
            }
        }
        for disk in &extra_disks {
            let metadata = fs::symlink_metadata(disk).map_err(|error| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!(
                        "validation-machine disk {} is not available: {error}",
                        disk.display()
                    ),
                )
            })?;
            if !metadata.file_type().is_file() {
                return Err(ApiError::invalid(format!(
                    "validation-machine disk {} is not a regular file",
                    disk.display()
                )));
            }
        }
        self.take_room(label)?;
        self.paths.ensure().map_err(|error| {
            ApiError::internal(format!("cannot create runner directory: {error}"))
        })?;
        set_private(&self.paths.dir)?;
        set_private(&self.paths.control)?;
        set_private(&self.paths.ssh)?;
        set_private(&self.paths.logs)?;

        self.key = ensure_runtime_key(&self.supervisor.home().join("keys"))?;
        let public_key = read_public_key(&self.key)?;
        let image = self.supervisor.resolve_image(None).map_err(|error| {
            ApiError::internal(format!("cannot resolve the base image: {}", error.message))
        })?;
        let (ssh_user, ssh_port) = ssh_target(&image);

        let address = self.supervisor.allocate_guest_address(&self.id)?;
        let uid_gid = format!(
            "{}:{}:{}\n",
            sysemble_env::uid(),
            sysemble_env::gid(),
            ssh_user
        );
        self.supervisor
            .write_runner_authorized_key(&self.paths, &public_key)?;
        write_file(&self.paths.control.join("uid_gid"), uid_gid.as_bytes())?;
        write_file(
            &self.paths.control.join("net"),
            self.config
                .network
                .net_line(parse_address(&address)?)
                .as_bytes(),
        )?;
        self.address = Some(address.clone());

        let helper_program = self.supervisor.settings().helper_program;
        let wrapper = write_helper_wrapper(&self.paths, &helper_program, &extra_disks)?;
        let spec = HelperSpec {
            program: wrapper,
            image_dir: image.dir.clone(),
            state_dir: self.paths.dir.clone(),
            control_dir: self.paths.control.clone(),
            name: self.id.clone(),
            cpus: self.config.cpus,
            memory_mb: self.config.memory_mb,
            mac: mac_for(&self.id),
            repo: share.clone(),
            repo_ro: share.is_some(),
            mode: Some("runner".to_string()),
            extra_disk: None,
            egress_off: false,
            shutdown_timeout: self.config.shutdown_timeout,
            log_path: self.paths.logs.join("helper.log"),
            // A sealed verifier never has a display (design 0024 §6).
            display: None,
            window: None,
            sound: false,
        };
        let started = Instant::now();
        let mut helper = Helper::launch(&spec).map_err(|error| {
            ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                format!(
                    "cannot start the validation machine: {}",
                    self.redact(&error.to_string())
                ),
            )
        })?;
        let ready = match helper.wait_ready(self.config.ready_timeout) {
            Ok(ready) => ready,
            Err(error) => {
                drop(helper);
                return Err(ApiError::new(
                    ErrorCode::SysembleGuestUnreachable,
                    format!(
                        "the validation machine did not become ready: {}",
                        self.redact(&error.to_string())
                    ),
                ));
            }
        };
        let ready_ip = if ready.guest_ip.is_empty() {
            read_trimmed(&self.paths.control.join("ip.txt"))
        } else {
            ready.guest_ip.clone()
        };
        if !ready_ip.is_empty() && ready_ip != address {
            drop(helper);
            return Err(ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                "the validation machine reported an address that does not match its lease",
            ));
        }
        let host_key = read_trimmed(&self.paths.control.join("host_ed25519.pub"));
        if !host_key.starts_with("ssh-ed25519 ") && !host_key.starts_with("ssh-rsa ") {
            drop(helper);
            return Err(ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                "the validation machine has no host key",
            ));
        }
        let known_hosts = self.paths.ssh.join("known_hosts");
        let (address, connector, known_as) = match ready.ssh_socket {
            Some(socket) => (
                socket,
                Some(self.supervisor.settings().helper_program),
                SOCKET_HOST.to_string(),
            ),
            None => (ready_ip.clone(), None, ready_ip),
        };
        write_file(&known_hosts, format!("{known_as} {host_key}\n").as_bytes())?;
        let access = WorkspaceAccess {
            name: self.id.clone(),
            address,
            connector,
            user: ssh_user,
            port: ssh_port,
            key: self.key.clone(),
            known_hosts,
            control_dir: self.paths.control.clone(),
            logs_dir: self.paths.logs.clone(),
        };
        self.connect_with_retry(&access, started)?;
        self.access = Some(access);
        self.helper = Some(helper);
        if let Some(room) = &self.room {
            room.becomes(label, Stage::Running);
        }
        register_at_exit(AtExitEntry {
            home: self.supervisor.home().to_path_buf(),
            dir: self.paths.dir.clone(),
            helper_pid: self.helper.as_ref().map(|h| h.pid).unwrap_or(0),
            lease_id: self.id.clone(),
        });
        self.registered = true;
        if share.is_some() {
            self.mount_share()?;
        }
        Ok(())
    }

    /// Mount the read-only share. The base image's start-up script leaves
    /// `/work` alone in a validation machine, so the runtime mounts it
    /// itself; `ro` is said again here although the host already refuses
    /// writes.
    fn mount_share(&self) -> Result<(), ApiError> {
        let argv: Vec<String> = [
            "sudo",
            "-n",
            "mount",
            "-t",
            "virtiofs",
            "-o",
            "ro,nosuid,nodev",
            SHARE_TAG,
            SHARE_MOUNT_POINT,
        ]
        .iter()
        .map(|part| part.to_string())
        .collect();
        let events = EventSink::discard(format!("runner-{}", self.id));
        let output = self.run(&argv, SHARE_MOUNT_TIMEOUT, &events)?;
        if output.exit_code != 0 {
            return Err(ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                format!(
                    "the validation machine could not mount its read-only share (mount exited {}): {}",
                    output.exit_code,
                    self.redact(output.stderr.lines().last().unwrap_or("no message"))
                ),
            ));
        }
        Ok(())
    }

    /// Its place in the host's memory budget, asked for and taken in one
    /// step. It takes none in the count of workspaces.
    fn take_room(&mut self, label: &str) -> Result<(), ApiError> {
        let memory_mb = self.config.memory_mb;
        let room = self
            .supervisor
            .validation_room(label, memory_mb, false)
            .map_err(|mut error| {
                error.message = format!(
                    "the validation machine needs {memory_mb} MiB: {}",
                    error.message
                );
                error
            })?;
        self.room = Some(room);
        Ok(())
    }

    fn connect_with_retry(
        &self,
        access: &WorkspaceAccess,
        started: Instant,
    ) -> Result<(), ApiError> {
        let deadline = Instant::now() + self.config.connect_timeout;
        let overall = started + self.config.ready_timeout + self.config.connect_timeout;
        loop {
            if Instant::now() >= overall {
                return Err(ApiError::new(
                    ErrorCode::SysembleGuestUnreachable,
                    "the validation machine did not finish booting in time",
                ));
            }
            match self.supervisor.executor().connect(access) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    if Instant::now() >= deadline {
                        return Err(ApiError::new(
                            ErrorCode::SysembleGuestUnreachable,
                            format!(
                                "cannot reach the validation machine over SSH: {}",
                                self.redact(&error.to_string())
                            ),
                        ));
                    }
                    let _ = error;
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Run one command in the validation machine and take its output back.
    ///
    /// The command's stdout/stderr are written into the shared control
    /// directory and read on the host; this gives a per-command timeout (the
    /// executor's `exec`) and keeps the output out of the client event stream.
    pub fn run(
        &self,
        argv: &[String],
        timeout: Duration,
        events: &EventSink,
    ) -> Result<RunnerOutput, ApiError> {
        let Some(access) = &self.access else {
            return Err(ApiError::internal("the validation machine is not ready"));
        };
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let stem = format!(
            "runner-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let out_name = format!("{stem}.out");
        let err_name = format!("{stem}.err");
        let code_name = format!("{stem}.code");
        let out_path = access.control_dir.join(&out_name);
        let err_path = access.control_dir.join(&err_name);
        let code_path = access.control_dir.join(&code_name);
        let quoted = argv
            .iter()
            .map(|arg| shell_quote(arg))
            .collect::<Vec<_>>()
            .join(" ");
        let script = format!(
            "set +e; {quoted} > /run/sysemble/{out_name} 2> /run/sysemble/{err_name}; \
             printf '%s' \"$?\" > /run/sysemble/{code_name}"
        );
        let request = ExecRequest {
            argv: vec!["sh".to_string(), "-c".to_string(), script],
            env: BTreeMap::new(),
            timeout: Some(timeout),
        };
        let result = self
            .supervisor
            .executor()
            .exec(access, &request, events)
            .map_err(|error| match error {
                ExecError::Timeout => ApiError::new(
                    ErrorCode::SysembleTimeout,
                    format!(
                        "the command in the validation machine did not finish within {timeout:?}"
                    ),
                ),
                ExecError::Cancelled => {
                    ApiError::new(ErrorCode::SysembleCancelled, "the diff job was cancelled")
                }
                ExecError::GuestUnreachable(message) => ApiError::new(
                    ErrorCode::SysembleGuestUnreachable,
                    format!(
                        "the validation machine became unreachable: {}",
                        self.redact(&message)
                    ),
                ),
                ExecError::Failed(message) => ApiError::new(
                    ErrorCode::SysembleInternal,
                    format!(
                        "cannot run a command in the validation machine: {}",
                        self.redact(&message)
                    ),
                ),
            })?;
        let stdout = fs::read_to_string(&out_path).unwrap_or_default();
        let stderr = fs::read_to_string(&err_path).unwrap_or_default();
        let code_text = fs::read_to_string(&code_path).ok();
        let _ = fs::remove_file(&out_path);
        let _ = fs::remove_file(&err_path);
        let _ = fs::remove_file(&code_path);
        let exit_code = code_text
            .as_deref()
            .and_then(|text| text.trim().parse::<i32>().ok())
            .unwrap_or(result.exit_code);
        Ok(RunnerOutput {
            exit_code,
            stdout,
            stderr,
        })
    }

    /// Stop the helper, release the lease and remove the directory.
    pub fn destroy(mut self) {
        self.cleanup();
    }

    fn cleanup(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        if let Some(mut helper) = self.helper.take() {
            let _ = helper.stop(self.config.shutdown_timeout);
        }
        self.room = None;
        if let Some(access) = &self.access {
            crate::exec::ssh::remove_control_socket(access);
        }
        if self.address.is_some() {
            let _ = self.supervisor.release_guest_address(&self.id);
        }
        remove_dir_eventually(&self.paths.dir, Duration::from_secs(2));
        if self.registered {
            unregister_at_exit(&self.id);
            self.registered = false;
        }
    }

    fn redact(&self, text: &str) -> String {
        let mut text = text.to_string();
        if let Some(address) = &self.address {
            text = text.replace(address, "<address>");
            text = text.replace(
                &format!("-p {} ", self.access.as_ref().map(|a| a.port).unwrap_or(22)),
                "-p <port> ",
            );
        }
        if !self.key.as_os_str().is_empty() {
            text = text.replace(&self.key.display().to_string(), "<runtime-key>");
        }
        text = text.replace(&self.paths.dir.display().to_string(), "<runner-dir>");
        text
    }
}

impl std::fmt::Debug for Runner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runner")
            .field("id", &self.id)
            .field("dir", &self.paths.dir)
            .finish()
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn ssh_target(image: &ResolvedImage) -> (String, u16) {
    let ssh = image.manifest.dev.as_ref().and_then(|dev| dev.ssh.as_ref());
    (
        ssh.map(|ssh| ssh.user.clone())
            .filter(|user| !user.is_empty())
            .unwrap_or_else(|| "dev".to_string()),
        ssh.map(|ssh| ssh.port)
            .filter(|port| *port != 0)
            .unwrap_or(22),
    )
}

fn parse_address(text: &str) -> Result<std::net::Ipv4Addr, ApiError> {
    text.parse().map_err(|_| {
        ApiError::new(
            ErrorCode::SysembleBudgetExceeded,
            "the lease table returned an invalid address",
        )
    })
}

pub(crate) fn new_runner_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("r{millis}-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

fn mac_for(id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{id}\0{}\0runner", std::process::id()).as_bytes());
    format!(
        "02:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4]
    )
}

fn set_private(path: &Path) -> Result<(), ApiError> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|error| {
        ApiError::internal(format!("cannot set 0700 on {}: {error}", path.display()))
    })
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), ApiError> {
    crate::supervisor::write_bytes_atomic(path, bytes)
        .map_err(|error| ApiError::internal(format!("cannot write {}: {error}", path.display())))
}

fn read_trimmed(path: &Path) -> String {
    fs::read_to_string(path)
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

fn read_public_key(private: &Path) -> Result<String, ApiError> {
    let public = PathBuf::from(format!("{}.pub", private.display()));
    let text = fs::read_to_string(&public).map_err(|error| {
        ApiError::internal(format!("cannot read the runtime public key: {error}"))
    })?;
    let text = text.trim().to_string();
    if !text.starts_with("ssh-") {
        return Err(ApiError::internal(
            "the runtime public key is malformed (expected an OpenSSH public key)",
        ));
    }
    Ok(text)
}

/// `keys/runtime_ed25519` + `.pub`, created on first use (mode 0600).
fn ensure_runtime_key(keys_dir: &Path) -> Result<PathBuf, ApiError> {
    fs::create_dir_all(keys_dir).map_err(|error| {
        ApiError::internal(format!("cannot create {}: {error}", keys_dir.display()))
    })?;
    set_private(keys_dir)?;
    let private = keys_dir.join("runtime_ed25519");
    let public = keys_dir.join("runtime_ed25519.pub");
    if private.is_file() && public.is_file() {
        let _ = fs::set_permissions(&private, fs::Permissions::from_mode(0o600));
        return Ok(private);
    }
    let keygen = sysemble_env::find_ssh_keygen().ok_or_else(|| {
        ApiError::internal(
            "ssh-keygen was not found on PATH; it is needed to create the runtime SSH key",
        )
    })?;
    let _ = fs::remove_file(&private);
    let _ = fs::remove_file(&public);
    let output = std::process::Command::new(keygen)
        .args([
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            "sysemble-runtime",
            "-f",
        ])
        .arg(&private)
        .output()
        .map_err(|error| ApiError::internal(format!("cannot run ssh-keygen: {error}")))?;
    if !output.status.success() {
        return Err(ApiError::internal(format!(
            "ssh-keygen failed to create the runtime key: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).map_err(|error| {
        ApiError::internal(format!("cannot set 0600 on the runtime key: {error}"))
    })?;
    fs::set_permissions(&public, fs::Permissions::from_mode(0o644)).map_err(|error| {
        ApiError::internal(format!(
            "cannot set 0644 on the runtime public key: {error}"
        ))
    })?;
    Ok(private)
}

fn write_helper_wrapper(
    paths: &RunnerPaths,
    helper: &Path,
    extra_disks: &[PathBuf],
) -> Result<PathBuf, ApiError> {
    let wrapper = paths.dir.join("helper-wrapper.sh");
    let mut script = format!(
        "#!/bin/sh\nexec {} \"$@\"",
        shell_quote(&helper.display().to_string())
    );
    for disk in extra_disks {
        let arg = format!("{}:ro", disk.display());
        script.push_str(&format!(" --extra-disk {}", shell_quote(&arg)));
    }
    script.push('\n');
    // Write through a child process so another test thread forking cannot
    // inherit a write descriptor to the script and make the subsequent
    // spawn fail with ETXTBSY. The child also sets the mode.
    let mut writer = Command::new("sh")
        .arg("-c")
        .arg("cat > \"$1\" && chmod 700 \"$1\"")
        .arg("sh")
        .arg(&wrapper)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|error| ApiError::internal(format!("cannot write helper wrapper: {error}")))?;
    writer
        .stdin
        .take()
        .ok_or_else(|| ApiError::internal("helper wrapper stdin was not captured".to_string()))?
        .write_all(script.as_bytes())
        .map_err(|error| ApiError::internal(format!("cannot write helper wrapper: {error}")))?;
    let status = writer
        .wait()
        .map_err(|error| ApiError::internal(format!("cannot write helper wrapper: {error}")))?;
    if !status.success() {
        return Err(ApiError::internal(format!(
            "cannot write helper wrapper `{}`",
            wrapper.display()
        )));
    }
    Ok(wrapper)
}

/// Single-quote a string for `/bin/sh` (same rule as the executor's helper).
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

// ---------------------------------------------------------------------------
// Process-exit cleanup
// ---------------------------------------------------------------------------

struct AtExitEntry {
    home: PathBuf,
    dir: PathBuf,
    helper_pid: i32,
    lease_id: String,
}

fn at_exit_table() -> &'static Mutex<Vec<AtExitEntry>> {
    static TABLE: OnceLock<Mutex<Vec<AtExitEntry>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(Vec::new()))
}

fn register_at_exit(entry: AtExitEntry) {
    static REGISTERED: OnceLock<()> = OnceLock::new();
    REGISTERED.get_or_init(|| unsafe {
        libc::atexit(run_at_exit_cleanup);
    });
    at_exit_table()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(entry);
}

fn unregister_at_exit(id: &str) {
    let mut table = at_exit_table().lock().unwrap_or_else(|p| p.into_inner());
    table.retain(|entry| entry.lease_id != id);
}

extern "C" fn run_at_exit_cleanup() {
    let entries = {
        let mut table = at_exit_table().lock().unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *table)
    };
    cleanup_entries(entries);
}

fn cleanup_entries(entries: Vec<AtExitEntry>) {
    for entry in entries {
        if entry.helper_pid > 0 {
            unsafe {
                libc::kill(entry.helper_pid, libc::SIGTERM);
            }
        }
        remove_dir_eventually(&entry.dir, Duration::from_secs(2));
        remove_lease(&entry.home, &entry.lease_id);
    }
}

pub(crate) fn remove_dir_eventually(dir: &Path, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        match fs::remove_dir_all(dir) {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return,
        }
    }
}

fn remove_lease(home: &Path, id: &str) {
    let path = home.join("net").join("leases.json");
    let Ok(bytes) = fs::read(&path) else {
        return;
    };
    let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) else {
        return;
    };
    let Some(leases) = value.get_mut("leases").and_then(Value::as_object_mut) else {
        return;
    };
    if leases.remove(id).is_some() {
        let _ = write_json_atomic(&path, &value);
    }
}

/// Test/observability helper: the number of active validation machines.
pub fn active_count(home: &Path) -> usize {
    active_table()
        .expect("active table")
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(home)
        .copied()
        .unwrap_or(0)
}

/// Test hook: run the process-exit cleanup now (the real process would call it
/// from `atexit`). It is idempotent.
pub fn run_exit_cleanup() {
    run_at_exit_cleanup();
}

/// Test hook: the same cleanup, limited to one home. Tests run in parallel in
/// one process, so one test must not clean another test's runner.
pub fn run_exit_cleanup_for(home: &Path) {
    let entries = {
        let mut table = at_exit_table().lock().unwrap_or_else(|p| p.into_inner());
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *table)
            .into_iter()
            .partition(|entry| entry.home == home);
        *table = rest;
        mine
    };
    cleanup_entries(entries);
}

/// K9 path helper: the two extra disks appear as `/dev/vdb` and `/dev/vdc`.
pub fn guest_disk(index: usize) -> Option<String> {
    let letters = ["vdb", "vdc", "vdd", "vde", "vdf", "vdg", "vdh", "vdi"];
    letters.get(index).map(|name| format!("/dev/{name}"))
}

/// The delivered guest tool path inside the validation machine.
pub fn guest_tool_path() -> &'static str {
    GUEST_TOOL
}

/// Build the script name used by `Runner::run` output files (tests inspect it).
pub fn runner_output_names(job: &str) -> Value {
    json!({"job": job})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_disks_are_ordered() {
        assert_eq!(guest_disk(0).as_deref(), Some("/dev/vdb"));
        assert_eq!(guest_disk(1).as_deref(), Some("/dev/vdc"));
        assert_eq!(guest_disk(2).as_deref(), Some("/dev/vdd"));
    }

    #[test]
    fn shell_quotes() {
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }
}
