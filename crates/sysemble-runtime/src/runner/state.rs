//! A sealed machine that is a workspace as one of its checkpoints has it
//! (MC contract, section 1).
//!
//! The other validation machine boots the base image and keeps to itself
//! because the base image's own start-up script says so. This one boots a
//! disk an agent had root on, so nothing on that disk is relied on to keep
//! it in: its one network card ends in the runtime, which lets the runtime's
//! own SSH connection in and drops everything the machine sends anywhere
//! else. It shares no directory but the control directory made for it, has
//! no display and no window, and its disk is a copy that goes with it.

use std::fs;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sysemble_api::{ApiError, ErrorCode};
use sysemble_env::ResolvedImage;

use super::{
    ensure_runtime_key, new_runner_id, parse_address, read_public_key, read_trimmed,
    register_at_exit, remove_dir_eventually, set_private, ssh_target, unregister_at_exit,
    write_file, AtExitEntry,
};
use crate::exec::ssh::{self, SOCKET_HOST};
use crate::exec::WorkspaceAccess;
use crate::supervisor::{
    write_json_atomic, Helper, HelperError, HelperSpec, HelperStateRecord, HostNetwork,
    RunnerPaths, Supervisor,
};
use crate::target::peer::net::{Config as NetConfig, Forwarder};

/// The disk of a machine, in its state directory: the helper takes the one
/// that is there instead of copying its image's.
pub const DISK_NAME: &str = "vm-disk.img";

/// How long the runtime's SSH connection may take once the machine is ready.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// How often a start under way looks whether it is still wanted.
const LOOK: Duration = Duration::from_millis(250);

/// What a state machine is made from.
pub struct StateSpec {
    /// The checkpoint's disk. It is copied, never opened for writing.
    pub disk: PathBuf,
    /// The workspace's image: its kernel and initial RAM disk start the
    /// machine, as they start the workspace.
    pub image: ResolvedImage,
    pub cpus: u32,
    pub memory_mb: u64,
    /// The address and the card's address the workspace has.
    pub address: Option<String>,
    pub mac: String,
    pub boot_timeout: Duration,
}

/// Running: the helper, and the other end of the machine's network card.
struct Running {
    helper: Helper,
    _wire: Forwarder,
}

/// One machine and its disk. Dropping it removes both.
pub struct StateMachine {
    supervisor: Arc<Supervisor>,
    paths: RunnerPaths,
    spec: StateSpec,
    network: HostNetwork,
    address: Ipv4Addr,
    socket: PathBuf,
    access: WorkspaceAccess,
    running: Option<Running>,
    /// How often it has been started.
    pub boots: u32,
}

impl StateMachine {
    /// The machine's directory and its copy of the disk; not started yet.
    pub fn new(supervisor: &Arc<Supervisor>, spec: StateSpec) -> Result<Self, ApiError> {
        let network = HostNetwork::from_env();
        // A workspace that is stopped may have given its address back.
        let address = match &spec.address {
            Some(address) => parse_address(address)?,
            None => network
                .candidates()
                .next()
                .ok_or_else(|| ApiError::internal("the guest network has no address"))?,
        };
        let id = new_runner_id();
        let paths = supervisor.runner_paths(&id);
        let key = ensure_runtime_key(&supervisor.home().join("keys"))?;
        let directory = ssh::control_dir();
        ssh::ensure_private_directory(&directory)
            .map_err(|error| ApiError::internal(error.to_string()))?;
        let digest = crate::oplog::sha256_hex(id.as_bytes());
        let socket = directory.join(format!("{}.net", &digest[..8]));
        let (user, port) = ssh_target(&spec.image);
        let access = WorkspaceAccess {
            name: id,
            address: socket.display().to_string(),
            // The helper has nothing to do with this socket, but it is a
            // program that can use one, and there on every Linux host.
            connector: cfg!(target_os = "linux").then(|| supervisor.settings().helper_program),
            user,
            port,
            key,
            known_hosts: paths.ssh.join("known_hosts"),
            control_dir: paths.control.clone(),
            logs_dir: paths.logs.clone(),
        };
        // From here on dropping it clears up whatever has been made.
        let machine = StateMachine {
            supervisor: Arc::clone(supervisor),
            paths,
            spec,
            network,
            address,
            socket,
            access,
            running: None,
            boots: 0,
        };
        machine.lay_out()?;
        Ok(machine)
    }

    fn lay_out(&self) -> Result<(), ApiError> {
        self.paths.ensure().map_err(|error| {
            ApiError::internal(format!("cannot create the machine's directory: {error}"))
        })?;
        for directory in [
            &self.paths.dir,
            &self.paths.control,
            &self.paths.ssh,
            &self.paths.logs,
        ] {
            set_private(directory)?;
        }
        let disk = self.paths.dir.join(DISK_NAME);
        crate::supervisor::clone_disk(&self.spec.disk, &disk).map_err(|error| {
            ApiError::internal(format!("cannot copy the checkpoint's disk: {error}"))
        })?;
        // A checkpoint's disk may be read-only; the copy is the machine's.
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&disk, fs::Permissions::from_mode(0o600)).map_err(|error| {
            ApiError::internal(format!("cannot make the disk's copy writable: {error}"))
        })?;
        let public_key = read_public_key(&self.access.key)?;
        self.supervisor
            .write_runner_authorized_key(&self.paths, &public_key)?;
        write_file(
            &self.paths.control.join("uid_gid"),
            format!(
                "{}:{}:{}\n",
                sysemble_env::uid(),
                sysemble_env::gid(),
                self.access.user
            )
            .as_bytes(),
        )?;
        write_file(
            &self.paths.control.join("net"),
            self.network.net_line(self.address).as_bytes(),
        )?;
        self.held();
        Ok(())
    }

    /// Say that the directory is in use while no helper of its own says so:
    /// before the first start, and between a power cut and the next. `gc`
    /// takes a directory whose process is gone for a leftover.
    fn held(&self) {
        let state = HelperStateRecord {
            state: "running".to_string(),
            pid: std::process::id() as i32,
            ..HelperStateRecord::default()
        };
        let _ = write_json_atomic(&self.paths.dir.join("state.json"), &state);
    }

    /// Start it on the disk it has, until it can be reached, or until
    /// `wanted` says no.
    pub fn start(&mut self, wanted: &dyn Fn() -> bool) -> Result<(), ApiError> {
        if self.is_running() {
            return Ok(());
        }
        self.end();
        // What an earlier boot said about itself is not this one's.
        for name in ["ready", "failed", "ip.txt", "host_ed25519.pub"] {
            let _ = fs::remove_file(self.paths.control.join(name));
        }
        let config = NetConfig {
            gateway: self.network.gateway,
            guest: self.address,
            port: self.access.port,
            ..NetConfig::default()
        };
        let (wire, card) = Forwarder::start_as(&self.socket, config).map_err(|error| {
            ApiError::internal(format!(
                "cannot make the sealed machine's network card: {error}"
            ))
        })?;
        let spec = HelperSpec {
            program: self.supervisor.settings().helper_program,
            image_dir: self.spec.image.dir.clone(),
            state_dir: self.paths.dir.clone(),
            control_dir: self.paths.control.clone(),
            name: self.access.name.clone(),
            cpus: self.spec.cpus,
            memory_mb: self.spec.memory_mb,
            mac: self.spec.mac.clone(),
            repo: None,
            repo_ro: false,
            mode: Some("runner".to_string()),
            extra_disk: None,
            egress_off: false,
            shutdown_timeout: 1,
            log_path: self.paths.logs.join("helper.log"),
            display: None,
            window: None,
            sound: false,
        };
        let helper = Helper::launch_on(&spec, card).map_err(|error| unreachable_because(&error))?;
        register_at_exit(AtExitEntry {
            home: self.supervisor.home().to_path_buf(),
            dir: self.paths.dir.clone(),
            helper_pid: helper.pid,
            lease_id: self.access.name.clone(),
        });
        // Held from here: whatever fails below, `end` finds it.
        self.running = Some(Running {
            helper,
            _wire: wire,
        });
        self.boots += 1;
        let reached = self.reach(wanted);
        if reached.is_err() {
            self.end();
        }
        reached
    }

    fn reach(&mut self, wanted: &dyn Fn() -> bool) -> Result<(), ApiError> {
        let cancelled = || {
            ApiError::new(
                ErrorCode::SysembleCancelled,
                "cancelled while the sealed machine was starting",
            )
        };
        let deadline = Instant::now() + self.spec.boot_timeout;
        let helper = &mut self
            .running
            .as_mut()
            .ok_or_else(|| ApiError::internal("the sealed machine is not running"))?
            .helper;
        loop {
            match helper.wait_ready(LOOK) {
                Ok(_) => break,
                Err(HelperError::ReadyTimeout(_)) if !wanted() => return Err(cancelled()),
                Err(HelperError::ReadyTimeout(_)) if Instant::now() < deadline => {}
                Err(HelperError::ReadyTimeout(_)) => {
                    return Err(unreachable_because(&HelperError::ReadyTimeout(
                        self.spec.boot_timeout,
                    )))
                }
                Err(error) => return Err(unreachable_because(&error)),
            }
        }
        let host_key = read_trimmed(&self.paths.control.join("host_ed25519.pub"));
        // One line, and a key: it is written by a disk an agent had root on.
        if !host_key.starts_with("ssh-ed25519 ") || host_key.lines().count() != 1 {
            return Err(ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                "the sealed machine has no host key",
            ));
        }
        write_file(
            &self.access.known_hosts,
            format!("{SOCKET_HOST} {host_key}\n").as_bytes(),
        )?;
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        loop {
            match self.supervisor.executor().connect(&self.access) {
                Ok(()) => return Ok(()),
                Err(_) if !wanted() => return Err(cancelled()),
                Err(_) if Instant::now() < deadline => std::thread::sleep(LOOK),
                Err(error) => {
                    return Err(ApiError::new(
                        ErrorCode::SysembleGuestUnreachable,
                        format!("cannot reach the sealed machine over SSH: {error}"),
                    ))
                }
            }
        }
    }

    pub fn is_running(&mut self) -> bool {
        self.running
            .as_mut()
            .is_some_and(|running| running.helper.is_running())
    }

    /// Cut its power. The disk stays as it is at this moment.
    pub fn cut(&mut self) {
        self.end();
    }

    fn end(&mut self) {
        if let Some(mut running) = self.running.take() {
            running.helper.cut();
            unregister_at_exit(&self.access.name);
            self.held();
        }
        ssh::remove_control_socket(&self.access);
    }

    pub fn access(&self) -> &WorkspaceAccess {
        &self.access
    }

    /// The serial log of the boot under way, or of the last one.
    pub fn serial_log(&self) -> PathBuf {
        self.paths.logs.join("serial.log")
    }

    pub fn dir(&self) -> &Path {
        &self.paths.dir
    }
}

impl Drop for StateMachine {
    fn drop(&mut self) {
        self.end();
        remove_dir_eventually(&self.paths.dir, Duration::from_secs(2));
    }
}

fn unreachable_because(error: &HelperError) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleGuestUnreachable,
        format!("the machine made from the checkpoint did not start: {error}"),
    )
}
