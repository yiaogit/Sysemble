//! `env up` / `env status` / `env down` orchestration.
//!
//! The manager owns the one-shot lifecycle around the long-running VM helper:
//!
//! ```text
//! validate env.yaml -> resolve image -> lock -> stale-record check
//!   -> (adopt an interrupted boot) -> keys -> control/ -> launch
//!   -> write env.json state=starting -> wait for state.json
//!   -> known_hosts -> SSH health -> env.json state=running
//! ```
//!
//! Liveness is never decided from the pid alone: the pid must still exist, its
//! command line must be `sysemble-vm serve --state-dir <this env>`, and the
//! helper's `state.json` pid/boot id must match the record. `down` never sends
//! a signal when those checks fail.
//!
//! Every wait is bounded and every dependency (launcher, process table, exec
//! backend) is injectable, so the whole flow is unit-tested with fakes; nothing
//! here needs a real VM.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::envfile::{self, LoadedEnv};
use crate::error::EnvError;
use crate::exec::{ExecBackend, SshExecBackend};
use crate::image::{self, ImageRequest, ResolvedImage};
use crate::keys::{self, KeyPair};
use crate::launcher::{self, LaunchSpec, Launcher};
use crate::network::{self, Ipv4Cidr};
use crate::process::{ProcessTable, RealProcesses};
use crate::state::{self, BaseRecord, EnvPaths, EnvRecord, HelperState, RepoRecord, SshRecord};

/// Tunables for [`Manager`]. The defaults are the frozen M0 values.
#[derive(Debug, Clone)]
pub struct ManagerConfig {
    pub envs_root: PathBuf,
    pub engine_vm_root: PathBuf,
    /// Resolved helper binary.
    pub helper: Option<PathBuf>,
    /// `ssh-keygen` for generated per-env keys.
    pub ssh_keygen: Option<PathBuf>,
    /// Whether this host can run the `vm` runtime.
    pub allow_vm: bool,
    /// Total time `env up` waits for the helper to report ready.
    pub ready_timeout: Duration,
    /// `--ready-timeout` forwarded to the helper (guest boot budget).
    pub helper_ready_timeout: u32,
    /// Time `env up` keeps retrying the SSH health check after ready.
    pub health_timeout: Duration,
    /// Time `env down` waits for SIGTERM before SIGKILL.
    pub down_timeout: Duration,
    pub poll_interval: Duration,
    pub ssh_program: PathBuf,
    /// Guest subnet used to validate the address the guest reports (M0-L11).
    /// `None` means "detect from the host bridge at runtime".
    pub guest_network: Option<Ipv4Cidr>,
}

impl ManagerConfig {
    /// Defaults for a real host.
    pub fn new(envs_root: impl Into<PathBuf>, engine_vm_root: impl Into<PathBuf>) -> Self {
        Self {
            envs_root: envs_root.into(),
            engine_vm_root: engine_vm_root.into(),
            helper: None,
            ssh_keygen: keys::find_ssh_keygen(),
            allow_vm: cfg!(all(target_os = "macos", target_arch = "aarch64")),
            ready_timeout: Duration::from_secs(300),
            helper_ready_timeout: 180,
            health_timeout: Duration::from_secs(30),
            down_timeout: Duration::from_secs(60),
            poll_interval: Duration::from_millis(200),
            ssh_program: PathBuf::from("ssh"),
            guest_network: None,
        }
    }

    fn effective_guest_network(&self) -> Ipv4Cidr {
        self.guest_network.unwrap_or_else(network::guest_network)
    }
}

/// Builds the exec backend for a running record.
pub type BackendFactory =
    Arc<dyn Fn(&EnvRecord) -> Result<Box<dyn ExecBackend>, EnvError> + Send + Sync>;

/// The result of [`Manager::up`].
#[derive(Debug, Clone)]
pub struct UpOutcome {
    pub record: EnvRecord,
    /// True when an identical, already-running helper was reused.
    pub already_running: bool,
}

/// What the host could prove about the recorded helper pid.
#[derive(Debug, Clone, PartialEq, Eq)]
enum HelperLiveness {
    /// pid + command line + `state.json` pid/boot id all match.
    Alive { pid: i32, boot_id: String },
    /// The pid exists but belongs to something else. Never signal it.
    NotOurs { pid: i32, reason: String },
    /// The pid may be ours but one of the three checks cannot be made.
    /// Never signal it; `up` refuses to start a second helper.
    Unverifiable { pid: i32, reason: String },
    /// No live pid is recorded.
    Gone { pid: Option<i32> },
}

/// Orchestrates the environment lifecycle.
pub struct Manager {
    pub config: ManagerConfig,
    pub launcher: Arc<dyn Launcher>,
    pub processes: Arc<dyn ProcessTable>,
    pub backend_factory: BackendFactory,
}

impl Manager {
    /// Production wiring.
    pub fn new(config: ManagerConfig) -> Self {
        Self {
            config,
            launcher: Arc::new(launcher::RealLauncher),
            processes: Arc::new(RealProcesses),
            backend_factory: Arc::new(|record: &EnvRecord| {
                Ok(Box::new(SshExecBackend::new(
                    "ssh",
                    record.ssh.host.clone(),
                    record.ssh.port,
                    record.ssh.user.clone(),
                    record.ssh.key.clone(),
                    record.ssh.known_hosts.clone(),
                )) as Box<dyn ExecBackend>)
            }),
        }
    }

    /// Test wiring with injected pieces.
    pub fn with_parts(
        config: ManagerConfig,
        launcher: Arc<dyn Launcher>,
        processes: Arc<dyn ProcessTable>,
        backend_factory: BackendFactory,
    ) -> Self {
        Self {
            config,
            launcher,
            processes,
            backend_factory,
        }
    }

    /// `env up`: validate, resolve, boot, wait for SSH, persist the record.
    pub fn up(&self, env_path: &Path, image_dir: Option<&Path>) -> Result<UpOutcome, EnvError> {
        if !self.config.allow_vm {
            return Err(EnvError::unsupported(
                "runtime `vm` requires macOS on Apple Silicon; this host cannot run the \
                 Virtualization.framework helper",
            ));
        }

        let loaded = envfile::load_and_validate(env_path)?;
        if loaded.has_errors() {
            return Err(EnvError::validation(loaded.diagnostics.clone()));
        }

        let image = image::resolve_image(&ImageRequest {
            base_dir: &loaded.dir,
            cli_dir: image_dir,
            env_image: loaded.file.image.as_deref(),
            engine_vm_root: &self.config.engine_vm_root,
        })?;
        let disk_sha256 = image.disk_sha256()?.to_string();
        let ssh_user = image.ssh_user()?.to_string();
        let repo_path = loaded.repo_path();

        let paths = EnvPaths::new(&self.config.envs_root, &loaded.file.name);
        paths.ensure_layout()?;
        let _lock = state::Lock::acquire(&paths.lock())?;

        let env_sha256 = state::sha256_file(&loaded.path)?;
        let spec_sha256 = loaded.spec_sha256.clone();

        let previous = state::read_json_optional::<EnvRecord>(&paths.env_json())?;

        // M0-L3: a cloned disk belongs to exactly one base image.
        if let Some(previous) = &previous {
            if previous.base.disk_sha256 != disk_sha256 {
                return Err(EnvError::state(format!(
                    "environment `{}` was cloned from image `{}` (disk.sha256 {}), but the \
                     current image is `{}` (disk.sha256 {}). A cloned disk cannot be reused \
                     across images: run `sysemble env down --name {0}`, delete this \
                     environment's state directory `{}` (for example `rm -rf {}`), and run \
                     `sysemble env up` again.",
                    loaded.file.name,
                    previous.base.image_ref,
                    previous.base.disk_sha256,
                    image.reference,
                    disk_sha256,
                    paths.dir().display(),
                    paths.dir().display(),
                )));
            }
        }

        let mac = match &previous {
            Some(previous) if !previous.mac.is_empty() => {
                if !is_valid_mac(&previous.mac) {
                    return Err(EnvError::state(format!(
                        "environment `{}` has an invalid persisted MAC `{}` in `{}`; delete the \
                         state directory `{}` and run `sysemble env up` again",
                        loaded.file.name,
                        previous.mac,
                        paths.env_json().display(),
                        paths.dir().display(),
                    )));
                }
                previous.mac.clone()
            }
            _ => generate_mac()?,
        };

        let liveness = previous
            .as_ref()
            .map(|previous| self.check_helper(&paths, previous));

        match (previous, liveness) {
            (Some(previous), Some(HelperLiveness::Alive { pid, .. })) => {
                let same_configuration = previous.env_sha256 == env_sha256
                    && previous.spec_sha256 == spec_sha256
                    && previous.base.disk_sha256 == disk_sha256
                    && previous.base.image_ref == image.reference;
                if !same_configuration {
                    return Err(EnvError::state(format!(
                        "environment `{}` is already running (pid {pid}) with a different \
                         configuration; run `sysemble env down --name {}` and retry",
                        loaded.file.name, loaded.file.name
                    )));
                }
                if previous.state == "running" {
                    return Ok(UpOutcome {
                        record: previous,
                        already_running: true,
                    });
                }
                if previous.state == "starting" {
                    return self.adopt(&paths, previous, &ssh_user);
                }
                // Ours, but a previous up left it in stopped/failed: stop it
                // before booting a fresh helper on the same disk.
                self.stop_launched_helper(&paths, pid, Duration::from_secs(5));
                let _ = std::fs::remove_file(paths.state_json());
            }
            (Some(_), Some(HelperLiveness::Unverifiable { pid, reason })) => {
                return Err(EnvError::state(format!(
                    "pid {pid} is recorded for environment `{}`, but it cannot be verified as \
                     this environment's helper: {reason}. Refusing to start a second helper; \
                     inspect the process with `ps -p {pid}` and remove the state directory `{}` \
                     if the record is stale.",
                    loaded.file.name,
                    paths.dir().display(),
                )));
            }
            (Some(_), Some(HelperLiveness::NotOurs { pid, reason })) => {
                // A reused pid is not our helper, so it is safe to ignore it
                // (and never signal it) and boot on the recorded disk.
                let _ = pid;
                let _ = reason;
                let _ = std::fs::remove_file(paths.state_json());
            }
            (Some(_), Some(HelperLiveness::Gone { .. })) | (Some(_), None) | (None, _) => {
                // No live helper: clear a stale readiness marker and boot.
                let _ = std::fs::remove_file(paths.state_json());
            }
        }

        let keypair = keys::ensure_keypair(
            loaded.file.ssh.key.as_deref(),
            &loaded.dir,
            &paths.ssh_dir(),
            self.config.ssh_keygen.as_deref(),
            &format!("sysemble-env-{}", loaded.file.name),
        )?;
        let authorized_key = keys::public_key_text(&keypair)?;
        self.prepare_control(&paths, &authorized_key, &ssh_user)?;

        let helper = self.helper_path()?;
        let args = vec![
            "serve".to_string(),
            "--image-dir".to_string(),
            image.dir.to_string_lossy().into_owned(),
            "--repo".to_string(),
            repo_path.to_string_lossy().into_owned(),
            "--state-dir".to_string(),
            paths.dir().to_string_lossy().into_owned(),
            "--name".to_string(),
            loaded.file.name.clone(),
            "--cpus".to_string(),
            loaded.file.resources.cpus.to_string(),
            "--memory-mb".to_string(),
            loaded.file.resources.memory_mb.to_string(),
            "--ready-timeout".to_string(),
            self.config.helper_ready_timeout.to_string(),
            "--mac".to_string(),
            mac.clone(),
            "--json".to_string(),
        ];
        let launched = self.launcher.launch(&LaunchSpec {
            program: helper,
            args,
            log: paths.helper_log(),
            cwd: Some(loaded.dir.clone()),
        })?;

        // M0-L1: record the helper as soon as it exists, before waiting for
        // readiness, so an interrupted `up` still leaves a `status`/`down`
        // target behind.
        let mut record = build_record(
            &paths,
            &loaded,
            &image,
            &keypair,
            "",
            Some(launched.pid),
            None,
            None,
            &mac,
            &disk_sha256,
            &ssh_user,
            &repo_path,
            &spec_sha256,
            &env_sha256,
        );
        record.state = "starting".to_string();
        if let Err(error) = state::write_json_atomic(&paths.env_json(), &record) {
            self.stop_launched_helper(&paths, launched.pid, Duration::from_secs(5));
            return Err(error);
        }

        let helper_state = match self.wait_for_ready(&paths, launched.pid) {
            Ok(helper_state) => helper_state,
            Err(error) => {
                self.stop_launched_helper(&paths, launched.pid, Duration::from_secs(5));
                self.record_failed(&paths, &mut record, &error);
                return Err(self.with_logs(error, &paths));
            }
        };

        let record = self.finish_record(&paths, record, &helper_state, &ssh_user)?;
        Ok(UpOutcome {
            record,
            already_running: false,
        })
    }

    /// Complete an `up` that was interrupted after the helper became ready.
    fn adopt(
        &self,
        paths: &EnvPaths,
        mut record: EnvRecord,
        ssh_user: &str,
    ) -> Result<UpOutcome, EnvError> {
        let pid = record.helper_pid.unwrap_or_default();
        let helper_state = match self.wait_for_ready(paths, pid) {
            Ok(state) => state,
            Err(error) => {
                self.stop_launched_helper(paths, pid, Duration::from_secs(5));
                self.record_failed(paths, &mut record, &error);
                return Err(self.with_logs(error, paths));
            }
        };
        let record = self.finish_record(paths, record, &helper_state, ssh_user)?;
        Ok(UpOutcome {
            record,
            already_running: true,
        })
    }

    /// After the helper reports ready: validate the IP, install the host key,
    /// probe SSH, and persist `state=running`.
    fn finish_record(
        &self,
        paths: &EnvPaths,
        mut record: EnvRecord,
        helper_state: &HelperState,
        ssh_user: &str,
    ) -> Result<EnvRecord, EnvError> {
        let pid = record.helper_pid;
        let guest_ip = match self.guest_ip(paths, helper_state) {
            Ok(ip) => ip,
            Err(error) => {
                if let Some(pid) = pid {
                    self.stop_launched_helper(paths, pid, Duration::from_secs(5));
                }
                self.record_failed(paths, &mut record, &error);
                return Err(self.with_logs(error, paths));
            }
        };
        let host_key = match self.read_control(paths, "host_ed25519.pub") {
            Ok(text) if !text.trim().is_empty() => text.trim().to_string(),
            Ok(_) => {
                let error = EnvError::helper(format!(
                    "guest bootstrap wrote `{}` but the host key is empty",
                    paths.control_dir().join("host_ed25519.pub").display()
                ));
                if let Some(pid) = pid {
                    self.stop_launched_helper(paths, pid, Duration::from_secs(5));
                }
                self.record_failed(paths, &mut record, &error);
                return Err(self.with_logs(error, paths));
            }
            Err(error) => {
                if let Some(pid) = pid {
                    self.stop_launched_helper(paths, pid, Duration::from_secs(5));
                }
                self.record_failed(paths, &mut record, &error);
                return Err(self.with_logs(error, paths));
            }
        };
        if let Err(error) = keys::write_known_hosts(&paths.known_hosts(), &guest_ip, &host_key) {
            if let Some(pid) = pid {
                self.stop_launched_helper(paths, pid, Duration::from_secs(5));
            }
            self.record_failed(paths, &mut record, &error);
            return Err(error);
        }

        record.boot_id = Some(helper_state.boot_id.clone()).filter(|id| !id.is_empty());
        record.started_at = if helper_state.started_at.is_empty() {
            None
        } else {
            Some(helper_state.started_at.clone())
        };
        record.ssh.host = guest_ip.clone();
        record.ssh.user = ssh_user.to_string();
        record.ssh.command = ssh_command(
            Path::new(&record.ssh.key),
            &paths.known_hosts(),
            record.ssh.port,
            ssh_user,
            &guest_ip,
        );
        record.state = "running".to_string();

        if let Err(error) = self.wait_for_health(&record) {
            if let Some(pid) = pid {
                self.stop_launched_helper(paths, pid, Duration::from_secs(5));
            }
            self.record_failed(paths, &mut record, &error);
            return Err(self.with_logs(error, paths));
        }

        state::write_json_atomic(&paths.env_json(), &record)?;
        Ok(record)
    }

    /// Persist the failed state of an `up` whose helper has been stopped.
    fn record_failed(&self, paths: &EnvPaths, record: &mut EnvRecord, error: &EnvError) {
        record.state = "failed".to_string();
        record.helper_pid = None;
        if let Ok(Some(state)) = state::read_helper_state(paths) {
            if !state.boot_id.is_empty() {
                record.boot_id = Some(state.boot_id);
            }
        }
        record.warnings.push(error.to_string());
        let _ = state::write_json_atomic(&paths.env_json(), record);
    }

    /// `env status`: combine env.json, state.json, and verified helper identity.
    pub fn status(&self, name: &str) -> Result<EnvRecord, EnvError> {
        let paths = EnvPaths::new(&self.config.envs_root, name);
        if !paths.env_json().is_file() {
            return Err(EnvError::NotFound {
                message: format!(
                    "no environment named `{name}` under `{}`; run `sysemble env up` first",
                    self.config.envs_root.display()
                ),
            });
        }
        let mut record = state::read_record(&paths)?;
        let helper_state = state::read_helper_state(&paths)?;
        let helper_state_name = helper_state.as_ref().map(|state| state.state.as_str());

        let liveness = self.check_helper(&paths, &record);
        record.state = match &liveness {
            HelperLiveness::Alive { .. } => match helper_state_name {
                Some("starting") => "starting".to_string(),
                Some("stopped") => "stopped".to_string(),
                Some("failed") | Some("crashed") => "failed".to_string(),
                Some("running") => "running".to_string(),
                _ if record.state == "running" || record.state == "starting" => {
                    record.state.clone()
                }
                _ => record.state.clone(),
            },
            HelperLiveness::Gone { .. } => {
                if record.state == "running" || record.state == "starting" {
                    "stale".to_string()
                } else {
                    record.state.clone()
                }
            }
            HelperLiveness::NotOurs { .. } | HelperLiveness::Unverifiable { .. } => {
                "stale".to_string()
            }
        };
        if !matches!(liveness, HelperLiveness::Alive { .. }) {
            record.helper_pid = None;
        }
        Ok(record)
    }

    /// `env down`: SIGTERM, wait up to `down_timeout`, then SIGKILL.
    ///
    /// The signal is sent only when the pid, command line, and state.json all
    /// identify this environment's helper (M0-L2).
    pub fn down(&self, name: &str) -> Result<EnvRecord, EnvError> {
        let paths = EnvPaths::new(&self.config.envs_root, name);
        if !paths.env_json().is_file() {
            return Err(EnvError::NotFound {
                message: format!(
                    "no environment named `{name}` under `{}`; nothing to stop",
                    self.config.envs_root.display()
                ),
            });
        }
        let _lock = state::Lock::acquire(&paths.lock())?;
        let mut record = state::read_record(&paths)?;

        match self.check_helper(&paths, &record) {
            HelperLiveness::Alive { pid, .. } => {
                self.stop_verified_helper(pid);
                record.state = "stopped".to_string();
                record.helper_pid = None;
                record.boot_id = None;
            }
            HelperLiveness::Gone { .. } => {
                record.state = "stopped".to_string();
                record.helper_pid = None;
                record.boot_id = None;
            }
            HelperLiveness::NotOurs { pid, reason } => {
                record.state = "stale".to_string();
                record.helper_pid = None;
                record.boot_id = None;
                record.warnings.push(format!(
                    "pid {pid} was not signalled: it is not this environment's helper ({reason})"
                ));
            }
            HelperLiveness::Unverifiable { pid, reason } => {
                record.state = "stale".to_string();
                record.helper_pid = Some(pid);
                record.warnings.push(format!(
                    "pid {pid} was not signalled: its identity could not be verified ({reason})"
                ));
            }
        }

        state::write_json_atomic(&paths.env_json(), &record)?;
        Ok(record)
    }

    // MARK: - Helper identity (M0-L2)

    fn check_helper(&self, paths: &EnvPaths, record: &EnvRecord) -> HelperLiveness {
        let Some(pid) = record.helper_pid.filter(|pid| *pid > 0) else {
            return HelperLiveness::Gone { pid: None };
        };
        if !self.processes.alive(pid) {
            return HelperLiveness::Gone { pid: Some(pid) };
        }

        let state_dir = paths.dir();
        let dir_text = state_dir.to_string_lossy();
        let Some(command) = self.processes.command_line(pid) else {
            return HelperLiveness::Unverifiable {
                pid,
                reason: "the process command line could not be read".to_string(),
            };
        };
        if !command.contains("sysemble-vm")
            || !command.contains("serve")
            || !command.contains(dir_text.as_ref())
        {
            return HelperLiveness::NotOurs {
                pid,
                reason: format!(
                    "its command line is `{}`, expected `sysemble-vm serve --state-dir {}`",
                    command, dir_text
                ),
            };
        }

        match state::read_helper_state(paths) {
            Ok(Some(state)) if state.pid == pid && !state.boot_id.is_empty() => {
                if let Some(expected) = record.boot_id.as_deref() {
                    if expected != state.boot_id {
                        return HelperLiveness::NotOurs {
                            pid,
                            reason: format!(
                                "state.json boot_id {} does not match the recorded {}",
                                state.boot_id, expected
                            ),
                        };
                    }
                }
                HelperLiveness::Alive {
                    pid,
                    boot_id: state.boot_id,
                }
            }
            Ok(Some(state)) => HelperLiveness::Unverifiable {
                pid,
                reason: format!(
                    "state.json records pid {} and boot_id `{}`; expected pid {pid} with a \
                     non-empty boot_id",
                    state.pid, state.boot_id
                ),
            },
            Ok(None) => HelperLiveness::Unverifiable {
                pid,
                reason: format!("`{}` does not exist yet", paths.state_json().display()),
            },
            Err(error) => HelperLiveness::Unverifiable {
                pid,
                reason: error.to_string(),
            },
        }
    }

    /// Stop a helper that this `up` launched (command line checked, state.json
    /// may not exist yet).
    fn stop_launched_helper(&self, paths: &EnvPaths, pid: i32, timeout: Duration) {
        if !self.processes.alive(pid) {
            return;
        }
        let dir = paths.dir();
        let dir_text = dir.to_string_lossy();
        let Some(command) = self.processes.command_line(pid) else {
            // A zombie (or an unreadable process) no longer has argv; there is
            // nothing safe to signal, and the launcher's reaper will finish it.
            return;
        };
        if !command.contains("sysemble-vm")
            || !command.contains("serve")
            || !command.contains(dir_text.as_ref())
        {
            return;
        }
        self.signal_until_gone(pid, timeout);
    }

    /// Stop a helper whose full identity was already verified.
    fn stop_verified_helper(&self, pid: i32) {
        self.signal_until_gone(pid, self.config.down_timeout);
    }

    fn signal_until_gone(&self, pid: i32, timeout: Duration) {
        if !self.processes.alive(pid) {
            return;
        }
        let _ = self.processes.terminate(pid);
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if !self.processes.alive(pid) {
                return;
            }
            std::thread::sleep(self.config.poll_interval);
        }
        let _ = self.processes.force_stop(pid);
        let wait = Duration::from_secs(2).min(self.config.poll_interval * 20);
        let _ = crate::process::wait_gone(pid, wait);
    }

    // MARK: - Internals

    fn helper_path(&self) -> Result<PathBuf, EnvError> {
        let Some(path) = &self.config.helper else {
            return Err(EnvError::helper(launcher::helper_missing_message()));
        };
        if !path.is_file() {
            return Err(EnvError::helper(format!(
                "SYSEMBLE_VM_HELPER points at `{}`, which does not exist.\n{}",
                path.display(),
                launcher::helper_missing_message()
            )));
        }
        Ok(path.clone())
    }

    fn prepare_control(
        &self,
        paths: &EnvPaths,
        authorized_key: &str,
        user: &str,
    ) -> Result<(), EnvError> {
        let control = paths.control_dir();
        std::fs::create_dir_all(&control).map_err(|source| EnvError::Io {
            path: control.clone(),
            source,
        })?;
        for stale in [
            "ready",
            "failed",
            "ip.txt",
            "host_ed25519.pub",
            "bootstrap.log",
        ] {
            let _ = std::fs::remove_file(control.join(stale));
        }
        state::write_bytes_atomic(
            &control.join("authorized_keys"),
            format!("{}\n", authorized_key.trim()).as_bytes(),
        )?;
        state::write_bytes_atomic(
            &control.join("uid_gid"),
            format!(
                "{}:{}:{}\n",
                crate::process::uid(),
                crate::process::gid(),
                user
            )
            .as_bytes(),
        )?;
        Ok(())
    }

    fn wait_for_ready(&self, paths: &EnvPaths, pid: i32) -> Result<HelperState, EnvError> {
        let deadline = Instant::now() + self.config.ready_timeout;
        loop {
            if let Some(failure) = self.control_failure(paths)? {
                return Err(EnvError::helper(format!(
                    "guest bootstrap failed: {failure}"
                )));
            }

            if let Some(state) = state::read_helper_state(paths)? {
                match state.state.as_str() {
                    "running" => return Ok(state),
                    "failed" => {
                        return Err(EnvError::helper(format!(
                            "helper reported `failed`: {}",
                            state
                                .error
                                .unwrap_or_else(|| "no reason recorded".to_string())
                        )))
                    }
                    "stopped" => {
                        return Err(EnvError::helper(
                            "helper stopped before the guest became ready",
                        ))
                    }
                    _ => {}
                }
            }

            if !self.processes.alive(pid) {
                return Err(EnvError::helper(format!(
                    "helper exited (pid {pid}) before the guest became ready"
                )));
            }
            let dir = paths.dir();
            let dir_text = dir.to_string_lossy();
            match self.processes.command_line(pid) {
                Some(command)
                    if command.contains("sysemble-vm")
                        && command.contains("serve")
                        && command.contains(dir_text.as_ref()) => {}
                Some(command) => {
                    return Err(EnvError::helper(format!(
                        "pid {pid} is no longer this environment's helper (`{}`)",
                        command
                    )));
                }
                // A zombie keeps `kill(pid, 0)` succeeding but has no argv.
                None => {
                    return Err(EnvError::helper(format!(
                        "helper exited (pid {pid}) before the guest became ready"
                    )));
                }
            }

            if Instant::now() >= deadline {
                return Err(EnvError::timeout(
                    self.config.ready_timeout.as_secs(),
                    format!(
                        "waiting for the guest to become ready; see `{}` and `{}`",
                        paths.serial_log().display(),
                        paths.helper_log().display()
                    ),
                ));
            }
            std::thread::sleep(self.config.poll_interval);
        }
    }

    fn control_failure(&self, paths: &EnvPaths) -> Result<Option<String>, EnvError> {
        let path = paths.control_dir().join("failed");
        if !path.is_file() {
            return Ok(None);
        }
        let reason = std::fs::read_to_string(&path).unwrap_or_default();
        let reason = reason.trim();
        Ok(Some(if reason.is_empty() {
            "the guest wrote `failed` without a reason".to_string()
        } else {
            reason.to_string()
        }))
    }

    /// Validate the address the guest reported (M0-L11).
    fn guest_ip(&self, paths: &EnvPaths, state: &HelperState) -> Result<String, EnvError> {
        let ip_path = paths.control_dir().join("ip.txt");
        let candidate = if ip_path.exists() {
            let text = std::fs::read_to_string(&ip_path).map_err(|source| EnvError::Io {
                path: ip_path.clone(),
                source,
            })?;
            text.trim().to_string()
        } else {
            state.guest_ip.trim().to_string()
        };
        if candidate.is_empty() {
            return Err(EnvError::helper(
                "guest reported ready but neither control/ip.txt nor state.json carries an \
                 IPv4 address",
            ));
        }
        let network = self.config.effective_guest_network();
        let address: Ipv4Addr =
            network::validate_guest_ip(&candidate, network).map_err(EnvError::helper)?;
        Ok(address.to_string())
    }

    fn read_control(&self, paths: &EnvPaths, name: &str) -> Result<String, EnvError> {
        let path = paths.control_dir().join(name);
        std::fs::read_to_string(&path).map_err(|source| EnvError::Io { path, source })
    }

    fn wait_for_health(&self, record: &EnvRecord) -> Result<(), EnvError> {
        let backend = (self.backend_factory)(record)?;
        let deadline = Instant::now() + self.config.health_timeout;
        loop {
            match backend.health() {
                Ok(_) => return Ok(()),
                Err(error) => {
                    if Instant::now() >= deadline {
                        return Err(error);
                    }
                }
            }
            std::thread::sleep(self.config.poll_interval);
        }
    }

    fn with_logs(&self, error: EnvError, paths: &EnvPaths) -> EnvError {
        let bootstrap = tail_file(&paths.control_dir().join("bootstrap.log"), 20);
        let helper = tail_file(&paths.helper_log(), 20);
        if bootstrap.is_empty() && helper.is_empty() {
            return error;
        }
        let mut message = error.to_string();
        if !bootstrap.is_empty() {
            message.push_str("\n---- bootstrap.log (tail) ----\n");
            message.push_str(&bootstrap);
        }
        if !helper.is_empty() {
            message.push_str("\n---- helper.log (tail) ----\n");
            message.push_str(&helper);
        }
        match error {
            EnvError::Timeout { seconds, .. } => EnvError::Timeout { seconds, message },
            EnvError::Helper { .. } => EnvError::Helper { message },
            EnvError::Runtime { .. } => EnvError::Runtime { message },
            EnvError::Ssh { .. } => EnvError::Ssh { message },
            other => other,
        }
    }
}

/// True for a lowercase `02:xx:xx:xx:xx:xx` locally-administered unicast MAC.
pub fn is_valid_mac(value: &str) -> bool {
    let parts: Vec<&str> = value.split(':').collect();
    if parts.len() != 6 || parts.iter().any(|part| part.len() != 2) {
        return false;
    }
    if !parts.iter().all(|part| {
        part.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }) {
        return false;
    }
    let Ok(first) = u8::from_str_radix(parts[0], 16) else {
        return false;
    };
    // M0-C6 freezes the format to a locally-administered unicast address with
    // the first octet exactly `02`.
    first == 0x02
}

/// Generate a persistent locally-administered MAC for a new environment.
fn generate_mac() -> Result<String, EnvError> {
    let mut bytes = [0u8; 6];
    let mut filled = false;
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
            if file.read_exact(&mut bytes).is_ok() {
                filled = true;
            }
        }
    }
    if !filled {
        let seed = format!(
            "{}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default(),
            std::thread::current().id()
        );
        let digest = state::sha256_hex(seed.as_bytes());
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&digest[index * 2..index * 2 + 2], 16)
                .map_err(|error| EnvError::state(format!("cannot generate a MAC: {error}")))?;
        }
    }
    bytes[0] = 0x02;
    Ok(format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]
    ))
}

fn tail_file(path: &Path, max_lines: usize) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

/// Build the persisted record (also the `--json`/human output source).
#[allow(clippy::too_many_arguments)]
fn build_record(
    paths: &EnvPaths,
    loaded: &LoadedEnv,
    image: &ResolvedImage,
    keypair: &KeyPair,
    guest_ip: &str,
    helper_pid: Option<i32>,
    boot_id: Option<String>,
    started_at: Option<String>,
    mac: &str,
    disk_sha256: &str,
    ssh_user: &str,
    repo_path: &Path,
    spec_sha256: &Option<String>,
    env_sha256: &str,
) -> EnvRecord {
    let ssh_port = image.ssh_port();
    let ssh_command = if guest_ip.is_empty() {
        String::new()
    } else {
        ssh_command(
            &keypair.private,
            &paths.known_hosts(),
            ssh_port,
            ssh_user,
            guest_ip,
        )
    };

    EnvRecord {
        api_version: crate::ENV_API_VERSION.to_string(),
        name: loaded.file.name.clone(),
        id: paths.id(),
        state: "starting".to_string(),
        runtime: loaded.file.runtime.clone(),
        spec: loaded
            .spec_path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
        spec_sha256: spec_sha256.clone(),
        env_file: loaded.path.to_string_lossy().into_owned(),
        env_sha256: env_sha256.to_string(),
        repo: RepoRecord {
            host: repo_path.to_string_lossy().into_owned(),
            guest: "/work".to_string(),
            access: "rw".to_string(),
            host_uid: crate::process::uid(),
            host_gid: crate::process::gid(),
        },
        image: image.reference.clone(),
        image_dir: image.dir.to_string_lossy().into_owned(),
        mac: mac.to_string(),
        base: BaseRecord {
            image_ref: image.reference.clone(),
            disk_sha256: disk_sha256.to_string(),
        },
        ssh: SshRecord {
            host: guest_ip.to_string(),
            port: ssh_port,
            user: ssh_user.to_string(),
            key: keypair.private.to_string_lossy().into_owned(),
            known_hosts: paths.known_hosts().to_string_lossy().into_owned(),
            command: ssh_command,
        },
        helper_pid,
        boot_id,
        started_at,
        state_dir: paths.dir().to_string_lossy().into_owned(),
        warnings: loaded.warnings(),
    }
}

/// The copy-pasteable SSH command shown in human and JSON output.
pub fn ssh_command(key: &Path, known_hosts: &Path, port: u16, user: &str, host: &str) -> String {
    format!(
        "ssh -i {} -o IdentitiesOnly=yes -o UserKnownHostsFile={} \
         -o StrictHostKeyChecking=yes -p {} {}@{}",
        single_quote(&key.to_string_lossy()),
        single_quote(&known_hosts.to_string_lossy()),
        port,
        user,
        host
    )
}

fn single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::Health;
    use crate::launcher::Launched;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;

    // MARK: fixtures

    const ENV: &str = "\
apiVersion: sysemble/env/v1
name: dev
repo:
  path: .
";

    const DISK_SHA: &str = "e97cc109cae66f2f4460df098556021365decbc2dd37eae926c00cb1091ac5df";

    fn temp_root(label: &str) -> PathBuf {
        static NEXT_ID: AtomicU32 = AtomicU32::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sysemble-manager-{}-{id}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn executable(path: &Path, contents: &str) {
        std::fs::write(path, contents).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// A fake `ssh-keygen` that writes a deterministic ed25519-looking pair.
    fn fake_keygen(dir: &Path) -> PathBuf {
        let path = dir.join("ssh-keygen");
        executable(
            &path,
            "#!/bin/sh\n\
             for target do :; done\n\
             printf 'fake private key\\n' > \"$target\"\n\
             printf 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFAKEKEY sysemble-env-dev\\n' > \"$target.pub\"\n\
             chmod 600 \"$target\"\n\
             chmod 644 \"$target.pub\"\n",
        );
        path
    }

    fn make_image_with_sha(root: &Path, disk_sha: &str) {
        let dir = root.join("0.3.0");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("sysemble-vm.json"),
            format!(
                r#"{{
  "schema": 1,
  "name": "sysemble-vm",
  "version": "0.3.0",
  "ref": "sysemble-vm:0.3.0",
  "arch": "arm64",
  "disk": {{"path": "disk.img", "sha256": "{disk_sha}", "size_bytes": 12}},
  "dev": {{
    "modes": ["env"],
    "cmdline": "sysemble.mode=env",
    "bootstrap_unit": "sysemble-bootstrap.service",
    "repo_tag": "sysemble-repo",
    "control_tag": "sysemble-control",
    "ssh": {{"port": 22, "user": "dev"}}
  }}
}}"#
            ),
        )
        .unwrap();
        for name in ["vmlinuz", "initrd.img", "disk.img"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
    }

    fn make_image(root: &Path) {
        make_image_with_sha(root, DISK_SHA);
    }

    struct Fixture {
        root: PathBuf,
        env_dir: PathBuf,
        envs_root: PathBuf,
        image_root: PathBuf,
        helper: PathBuf,
    }

    impl Fixture {
        fn new(label: &str) -> Self {
            let root = temp_root(label);
            let env_dir = root.join("project");
            let envs_root = root.join("envs");
            let image_root = root.join("engine-vm");
            std::fs::create_dir_all(&env_dir).unwrap();
            std::fs::create_dir_all(&envs_root).unwrap();
            make_image(&image_root);
            std::fs::write(env_dir.join("env.yaml"), ENV).unwrap();
            let helper = root.join("sysemble-vm");
            executable(&helper, "#!/bin/sh\nexit 0\n");
            Self {
                root,
                env_dir,
                envs_root,
                image_root,
                helper,
            }
        }

        fn env_path(&self) -> PathBuf {
            self.env_dir.join("env.yaml")
        }

        fn paths(&self) -> EnvPaths {
            EnvPaths::new(&self.envs_root, "dev")
        }

        fn config(&self) -> ManagerConfig {
            let mut config = ManagerConfig::new(&self.envs_root, &self.image_root);
            config.helper = Some(self.helper.clone());
            config.ssh_keygen = Some(fake_keygen(&self.root));
            config.allow_vm = true;
            config.ready_timeout = Duration::from_millis(500);
            config.health_timeout = Duration::from_millis(300);
            config.down_timeout = Duration::from_millis(150);
            config.poll_interval = Duration::from_millis(5);
            config.guest_network = Some(network::default_guest_network());
            config
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Behavior {
        Success,
        ReadyWithIp(String),
        Failed,
        ExitEarly,
        Silent,
    }

    struct FakeLauncher {
        behavior: Behavior,
        pid: i32,
        hits: AtomicU32,
    }

    impl FakeLauncher {
        fn new(behavior: Behavior) -> Self {
            Self {
                behavior,
                pid: 4242,
                hits: AtomicU32::new(0),
            }
        }
    }

    fn arg_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
        args.iter()
            .position(|arg| arg == name)
            .and_then(|index| args.get(index + 1))
            .map(String::as_str)
    }

    impl Launcher for FakeLauncher {
        fn launch(&self, spec: &LaunchSpec) -> Result<Launched, EnvError> {
            self.hits.fetch_add(1, Ordering::Relaxed);
            let state_dir = PathBuf::from(arg_value(&spec.args, "--state-dir").unwrap());
            let control = state_dir.join("control");
            std::fs::create_dir_all(&control).unwrap();
            match &self.behavior {
                Behavior::Success | Behavior::ReadyWithIp(_) => {
                    let ip = match &self.behavior {
                        Behavior::ReadyWithIp(ip) => ip.clone(),
                        _ => "192.168.64.5".to_string(),
                    };
                    std::fs::write(control.join("ip.txt"), format!("{ip}\n")).unwrap();
                    std::fs::write(
                        control.join("host_ed25519.pub"),
                        "ssh-ed25519 AAAATESTHOSTKEY sysemble-vm\n",
                    )
                    .unwrap();
                    std::fs::write(control.join("ready"), "").unwrap();
                    std::fs::write(
                        state_dir.join("state.json"),
                        format!(
                            r#"{{
  "state": "running",
  "pid": {},
  "boot_id": "00000000-0000-0000-0000-000000000000",
  "guest_ip": "{ip}",
  "ssh_port": 22,
  "serial_log": "{}",
  "started_at": "2026-11-30T00:00:00Z",
  "ready": true
}}"#,
                            self.pid,
                            state_dir.join("logs/serial.log").display()
                        ),
                    )
                    .unwrap();
                }
                Behavior::Failed => {
                    std::fs::write(control.join("failed"), "bootstrap broke\n").unwrap();
                    std::fs::write(control.join("bootstrap.log"), "detail line\n").unwrap();
                }
                Behavior::ExitEarly | Behavior::Silent => {}
            }
            Ok(Launched { pid: self.pid })
        }
    }

    #[derive(Default)]
    struct FakeProcesses {
        alive: Mutex<HashSet<i32>>,
        commands: Mutex<HashMap<i32, String>>,
        terminated: Mutex<Vec<i32>>,
        forced: Mutex<Vec<i32>>,
    }

    impl FakeProcesses {
        fn with_alive(pid: i32) -> Self {
            let mut set = HashSet::new();
            set.insert(pid);
            let mut commands = HashMap::new();
            commands.insert(pid, String::new());
            Self {
                alive: Mutex::new(set),
                commands: Mutex::new(commands),
                terminated: Mutex::new(Vec::new()),
                forced: Mutex::new(Vec::new()),
            }
        }

        fn for_helper(pid: i32, state_dir: &Path) -> Self {
            let processes = Self::with_alive(pid);
            processes.set_command(
                pid,
                &format!(
                    "/tmp/sysemble-vm serve --state-dir {} --name dev",
                    state_dir.display()
                ),
            );
            processes
        }

        fn set_command(&self, pid: i32, command: &str) {
            self.commands
                .lock()
                .unwrap()
                .insert(pid, command.to_string());
        }

        fn clear(&self) {
            self.alive.lock().unwrap().clear();
        }
    }

    impl ProcessTable for FakeProcesses {
        fn alive(&self, pid: i32) -> bool {
            self.alive.lock().unwrap().contains(&pid)
        }

        fn command_line(&self, pid: i32) -> Option<String> {
            self.commands.lock().unwrap().get(&pid).cloned()
        }

        fn terminate(&self, pid: i32) -> Result<(), EnvError> {
            self.terminated.lock().unwrap().push(pid);
            self.alive.lock().unwrap().remove(&pid);
            Ok(())
        }

        fn force_stop(&self, pid: i32) -> Result<(), EnvError> {
            self.forced.lock().unwrap().push(pid);
            self.alive.lock().unwrap().remove(&pid);
            Ok(())
        }
    }

    struct FakeBackend {
        healthy: bool,
        banner: String,
    }

    impl ExecBackend for FakeBackend {
        fn exec(
            &self,
            _req: crate::exec::ExecRequest,
        ) -> Result<crate::exec::ExecResult, EnvError> {
            Err(EnvError::ssh("not used in manager tests"))
        }

        fn health(&self) -> Result<Health, EnvError> {
            if self.healthy {
                Ok(Health {
                    banner: self.banner.clone(),
                    exec_ok: true,
                })
            } else {
                Err(EnvError::ssh("connection refused"))
            }
        }
    }

    fn healthy_factory(healthy: bool) -> BackendFactory {
        Arc::new(move |_record: &EnvRecord| {
            Ok(Box::new(FakeBackend {
                healthy,
                banner: "SSH-2.0-OpenSSH_test".to_string(),
            }) as Box<dyn ExecBackend>)
        })
    }

    fn make_manager<L, P>(
        fixture: &Fixture,
        launcher: Arc<L>,
        processes: Arc<P>,
        healthy: bool,
    ) -> Manager
    where
        L: Launcher + 'static,
        P: ProcessTable + 'static,
    {
        Manager::with_parts(
            fixture.config(),
            launcher,
            processes,
            healthy_factory(healthy),
        )
    }

    fn processes_for(fixture: &Fixture) -> Arc<FakeProcesses> {
        Arc::new(FakeProcesses::for_helper(4242, &fixture.paths().dir()))
    }

    // MARK: up

    #[test]
    fn up_boots_writes_the_record_and_the_ssh_contract() {
        let fixture = Fixture::new("up");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher.clone(), processes, true);

        let outcome = manager.up(&fixture.env_path(), None).unwrap();
        assert!(!outcome.already_running);
        let record = outcome.record;
        assert_eq!(record.api_version, crate::ENV_API_VERSION);
        assert_eq!(record.name, "dev");
        assert_eq!(record.state, "running");
        assert_eq!(record.runtime, "vm");
        assert!(record.spec.is_none());
        assert!(record.spec_sha256.is_none());
        assert_eq!(record.image, "sysemble-vm:0.3.0");
        assert_eq!(record.image_dir, fixture.image_root.join("0.3.0"));
        assert_eq!(record.repo.guest, "/work");
        assert_eq!(record.repo.access, "rw");
        assert_eq!(record.repo.host, fixture.env_dir);
        assert_eq!(record.mac.len(), 17);
        assert!(is_valid_mac(&record.mac), "{}", record.mac);
        assert_eq!(record.base.image_ref, "sysemble-vm:0.3.0");
        assert_eq!(record.base.disk_sha256, DISK_SHA);
        assert_eq!(record.ssh.host, "192.168.64.5");
        assert_eq!(record.ssh.port, 22);
        assert_eq!(record.ssh.user, "dev");
        assert_eq!(
            record.ssh.command,
            format!(
                "ssh -i '{}' -o IdentitiesOnly=yes -o UserKnownHostsFile='{}' \
                 -o StrictHostKeyChecking=yes -p 22 dev@192.168.64.5",
                fixture.paths().private_key().display(),
                fixture.paths().known_hosts().display()
            )
        );
        assert_eq!(record.helper_pid, Some(4242));
        assert_eq!(
            record.boot_id.as_deref(),
            Some("00000000-0000-0000-0000-000000000000")
        );
        assert_eq!(record.started_at.as_deref(), Some("2026-11-30T00:00:00Z"));
        assert_eq!(record.state_dir, fixture.paths().dir().to_string_lossy());
        assert_eq!(record.id, fixture.paths().id());
        assert_eq!(record.env_sha256.len(), 64);

        let stored: EnvRecord = state::read_record(&fixture.paths()).unwrap();
        assert_eq!(stored, record);

        let control = fixture.paths().control_dir();
        assert!(control.join("ready").is_file());
        assert!(control.join("ip.txt").is_file());
        let authorized = std::fs::read_to_string(control.join("authorized_keys")).unwrap();
        assert!(
            authorized.starts_with("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFAKEKEY"),
            "{authorized}"
        );
        assert_eq!(
            std::fs::read_to_string(control.join("uid_gid")).unwrap(),
            format!("{}:{}:dev\n", crate::process::uid(), crate::process::gid())
        );

        assert_eq!(
            std::fs::read_to_string(fixture.paths().known_hosts()).unwrap(),
            "192.168.64.5 ssh-ed25519 AAAATESTHOSTKEY sysemble-vm\n"
        );
        assert_eq!(launcher.hits.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn up_is_idempotent_for_an_identical_running_configuration() {
        let fixture = Fixture::new("idempotent");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher.clone(), processes, true);

        let first = manager.up(&fixture.env_path(), None).unwrap();
        let second = manager.up(&fixture.env_path(), None).unwrap();
        assert!(second.already_running);
        assert_eq!(first.record, second.record);
        assert_eq!(
            launcher.hits.load(Ordering::Relaxed),
            1,
            "the second up must not launch another helper"
        );
    }

    #[test]
    fn up_rejects_a_configuration_change_while_running() {
        let fixture = Fixture::new("changed");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes, true);

        manager.up(&fixture.env_path(), None).unwrap();
        std::fs::write(
            fixture.env_dir.join("env.yaml"),
            ENV.replace("name: dev", "name: dev\nresources:\n  cpus: 6"),
        )
        .unwrap();
        let error = manager
            .up(&fixture.env_path(), None)
            .expect_err("changed config must not reuse the running env");
        assert_eq!(error.exit_code(), 1);
        assert!(error.to_string().contains("down"), "{error}");
    }

    #[test]
    fn up_reports_the_guest_bootstrap_failure() {
        let fixture = Fixture::new("failed");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Failed));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes.clone(), true);

        let error = manager.up(&fixture.env_path(), None).unwrap_err();
        assert_eq!(error.exit_code(), 1);
        let message = error.to_string();
        assert!(message.contains("bootstrap broke"), "{message}");
        assert!(message.contains("bootstrap.log"), "{message}");
        assert!(message.contains("detail line"), "{message}");
        assert_eq!(*processes.terminated.lock().unwrap(), vec![4242]);

        let stored: EnvRecord = state::read_record(&fixture.paths()).unwrap();
        assert_eq!(stored.state, "failed");
        assert_eq!(stored.helper_pid, None);
        assert!(stored
            .warnings
            .iter()
            .any(|warning| warning.contains("failed")));
    }

    #[test]
    fn up_reports_a_helper_that_exits_early() {
        let fixture = Fixture::new("early");
        let launcher = Arc::new(FakeLauncher::new(Behavior::ExitEarly));
        let processes = Arc::new(FakeProcesses::default());
        let manager = make_manager(&fixture, launcher, processes, true);

        let error = manager.up(&fixture.env_path(), None).unwrap_err();
        assert_eq!(error.exit_code(), 1);
        assert!(error.to_string().contains("exited"), "{error}");
    }

    /// A native binary that exits immediately is named `sysemble-vm...`, so
    /// the command-line check accepts it and the process-exit path is exercised
    /// without depending on shell startup time.
    #[test]
    #[cfg(unix)]
    fn l1_helper_that_exits_before_state_is_detected() {
        let fixture = Fixture::new("real-early");
        let helper = fixture.root.join("sysemble-vm-exit");
        std::os::unix::fs::symlink("/usr/bin/false", &helper).unwrap();
        let processes = Arc::new(crate::process::RealProcesses);
        let launcher = Arc::new(crate::launcher::RealLauncher);
        let mut config = fixture.config();
        config.helper = Some(helper);
        config.ready_timeout = Duration::from_secs(5);
        let manager = Manager::with_parts(config, launcher, processes, healthy_factory(true));

        let started = Instant::now();
        let error = manager.up(&fixture.env_path(), None).unwrap_err();
        assert!(
            error.to_string().contains("exited"),
            "a helper that exits must be reported, not waited out: {error}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the helper exit must be noticed promptly, took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn up_times_out_with_exit_code_four() {
        let fixture = Fixture::new("timeout");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Silent));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes.clone(), true);

        let error = manager.up(&fixture.env_path(), None).unwrap_err();
        assert!(matches!(error, EnvError::Timeout { .. }), "{error:?}");
        assert_eq!(error.exit_code(), 4);
        assert_eq!(*processes.terminated.lock().unwrap(), vec![4242]);
    }

    #[test]
    fn up_reports_unhealthy_ssh() {
        let fixture = Fixture::new("unhealthy");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes, false);

        let error = manager.up(&fixture.env_path(), None).unwrap_err();
        assert!(matches!(error, EnvError::Ssh { .. }), "{error:?}");
        assert_eq!(error.exit_code(), 1);
    }

    #[test]
    fn up_rejects_unsupported_hosts() {
        let fixture = Fixture::new("unsupported");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);

        let mut config = fixture.config();
        config.allow_vm = false;
        let manager = Manager::with_parts(config, launcher, processes, healthy_factory(true));
        let error = manager.up(&fixture.env_path(), None).unwrap_err();
        assert!(error.to_string().contains("macOS"), "{error}");
    }

    #[test]
    fn up_rejects_a_stale_lock() {
        let fixture = Fixture::new("lock");
        fixture.paths().ensure_layout().unwrap();
        std::fs::write(fixture.paths().lock(), format!("{}\n", std::process::id())).unwrap();

        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes, true);
        let error = manager.up(&fixture.env_path(), None).unwrap_err();
        assert!(error.to_string().contains("in progress"), "{error}");
    }

    #[test]
    fn up_honours_the_cli_image_directory() {
        let fixture = Fixture::new("cli-image");
        let other_root = fixture.root.join("other-images");
        make_image(&other_root);
        let cli_dir = other_root.join("0.3.0");

        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes, true);
        let outcome = manager.up(&fixture.env_path(), Some(&cli_dir)).unwrap();
        assert_eq!(outcome.record.image_dir, cli_dir);
    }

    #[test]
    fn up_passes_the_documented_helper_arguments() {
        let fixture = Fixture::new("args");
        let launcher = Arc::new(RecordingLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher.clone(), processes, true);
        manager.up(&fixture.env_path(), None).unwrap();

        let calls = launcher.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let spec = &calls[0];
        assert_eq!(spec.program, fixture.helper);
        assert_eq!(spec.log, fixture.paths().helper_log());
        assert_eq!(spec.args[0], "serve");
        assert_eq!(arg_value(&spec.args, "--name"), Some("dev"));
        assert_eq!(arg_value(&spec.args, "--cpus"), Some("4"));
        assert_eq!(arg_value(&spec.args, "--memory-mb"), Some("4096"));
        assert_eq!(arg_value(&spec.args, "--ready-timeout"), Some("180"));
        assert_eq!(arg_value(&spec.args, "--repo"), fixture.env_dir.to_str());
        assert_eq!(
            arg_value(&spec.args, "--state-dir"),
            fixture.paths().dir().to_str()
        );
        let mac = arg_value(&spec.args, "--mac").expect("--mac must be passed");
        assert!(is_valid_mac(mac), "{mac}");
        assert!(spec.args.iter().any(|arg| arg == "--json"));
    }

    /// Like [`FakeLauncher`] but also records the launch specs.
    struct RecordingLauncher {
        inner: FakeLauncher,
        calls: Mutex<Vec<LaunchSpec>>,
    }

    impl RecordingLauncher {
        fn new(behavior: Behavior) -> Self {
            Self {
                inner: FakeLauncher::new(behavior),
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl Launcher for RecordingLauncher {
        fn launch(&self, spec: &LaunchSpec) -> Result<Launched, EnvError> {
            self.calls.lock().unwrap().push(spec.clone());
            self.inner.launch(spec)
        }
    }

    // MARK: L1 / L2 / L3 / L4 / L11

    /// Simulate `up` being interrupted after the helper became ready: the
    /// backend factory panics during the SSH health probe, unwinding `up`
    /// before the final `env.json` write.
    #[test]
    fn l1_interrupted_up_is_visible_and_adoptable() {
        let fixture = Fixture::new("l1-interrupted");
        let launcher = Arc::new(RecordingLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let panicking: BackendFactory =
            Arc::new(|_record: &EnvRecord| panic!("simulated Ctrl-C during env up"));
        let manager = Manager::with_parts(
            fixture.config(),
            launcher.clone(),
            processes.clone(),
            panicking,
        );

        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            manager.up(&fixture.env_path(), None)
        }));
        assert!(interrupted.is_err(), "up should have been interrupted");
        assert_eq!(launcher.calls.lock().unwrap().len(), 1);

        // The orphaned boot is visible and still points at its helper.
        let stored: EnvRecord = state::read_record(&fixture.paths()).unwrap();
        assert_eq!(stored.state, "starting");
        assert_eq!(stored.helper_pid, Some(4242));
        assert!(fixture.paths().state_json().is_file());

        // A fresh manager can see, adopt, and stop it.
        let manager = make_manager(&fixture, launcher.clone(), processes.clone(), true);
        let status = manager.status("dev").unwrap();
        assert_eq!(status.state, "running");
        assert_eq!(status.helper_pid, Some(4242));

        let adopted = manager.up(&fixture.env_path(), None).unwrap();
        assert!(adopted.already_running);
        assert_eq!(
            launcher.calls.lock().unwrap().len(),
            1,
            "adopting an interrupted up must not start a second helper"
        );
        assert_eq!(
            state::read_record(&fixture.paths()).unwrap().state,
            "running"
        );

        let stopped = manager.down("dev").unwrap();
        assert_eq!(stopped.state, "stopped");
        assert_eq!(*processes.terminated.lock().unwrap(), vec![4242]);
    }

    #[test]
    fn l1_failed_up_keeps_a_visible_record() {
        let fixture = Fixture::new("l1-failed");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Failed));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes, true);

        manager.up(&fixture.env_path(), None).unwrap_err();
        let status = manager.status("dev").unwrap();
        assert_eq!(status.state, "failed");
        assert_eq!(status.helper_pid, None);

        // down is a no-op on an already stopped helper, not a NotFound.
        let down = manager.down("dev").unwrap();
        assert_eq!(down.state, "stopped");
    }

    #[test]
    fn l2_pid_reuse_is_not_signalled() {
        let fixture = Fixture::new("l2-reuse");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes.clone(), true);
        manager.up(&fixture.env_path(), None).unwrap();

        // The helper pid now belongs to an unrelated process (host reboot +
        // pid reuse, or a stray process).
        processes.set_command(4242, "/usr/bin/python3 unrelated-worker.py");

        let status = manager.status("dev").unwrap();
        assert_eq!(status.state, "stale");
        assert_eq!(status.helper_pid, None);

        let down = manager.down("dev").unwrap();
        assert_eq!(down.state, "stale");
        assert!(
            down.warnings
                .iter()
                .any(|warning| warning.contains("not signalled")),
            "{:?}",
            down.warnings
        );
        assert!(
            processes.terminated.lock().unwrap().is_empty(),
            "down must not signal a reused pid"
        );
        assert!(
            processes.forced.lock().unwrap().is_empty(),
            "down must not SIGKILL a reused pid"
        );
        assert!(processes.alive(4242), "the unrelated process must survive");
    }

    #[test]
    fn l2_mismatched_boot_id_is_not_signalled() {
        let fixture = Fixture::new("l2-boot-id");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes.clone(), true);
        manager.up(&fixture.env_path(), None).unwrap();

        let mut state: HelperState = state::read_helper_state(&fixture.paths()).unwrap().unwrap();
        state.boot_id = "different-boot".to_string();
        state::write_json_atomic(&fixture.paths().state_json(), &state).unwrap();

        let status = manager.status("dev").unwrap();
        assert_eq!(status.state, "stale");
        let down = manager.down("dev").unwrap();
        assert_eq!(down.state, "stale");
        assert!(processes.terminated.lock().unwrap().is_empty());
    }

    #[test]
    fn l3_image_change_is_rejected_before_launch() {
        let fixture = Fixture::new("l3");
        let launcher = Arc::new(RecordingLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher.clone(), processes.clone(), true);
        manager.up(&fixture.env_path(), None).unwrap();
        manager.down("dev").unwrap();
        let calls_before = launcher.calls.lock().unwrap().len();

        make_image_with_sha(
            &fixture.image_root,
            "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
        );
        let error = manager
            .up(&fixture.env_path(), None)
            .expect_err("a changed image must not reuse the cloned disk");
        let message = error.to_string();
        assert!(message.contains("delete this environment"), "{message}");
        assert!(message.contains("rm -rf"), "{message}");
        assert_eq!(
            launcher.calls.lock().unwrap().len(),
            calls_before,
            "no helper may be launched for a changed image"
        );
    }

    #[test]
    fn l4_mac_is_stable_and_valid_across_ups() {
        let fixture = Fixture::new("l4");
        let launcher = Arc::new(RecordingLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher.clone(), processes, true);

        manager.up(&fixture.env_path(), None).unwrap();
        let first = launcher.calls.lock().unwrap()[0].clone();
        let first_mac = arg_value(&first.args, "--mac").unwrap().to_string();
        assert!(is_valid_mac(&first_mac), "{first_mac}");
        assert!(first_mac.starts_with("02:"), "{first_mac}");

        manager.down("dev").unwrap();
        manager.up(&fixture.env_path(), None).unwrap();
        let calls = launcher.calls.lock().unwrap();
        let second_mac = arg_value(&calls[1].args, "--mac").unwrap().to_string();
        assert_eq!(first_mac, second_mac, "the MAC must be persisted");
        assert!(is_valid_mac(&second_mac), "{second_mac}");
        assert_eq!(state::read_record(&fixture.paths()).unwrap().mac, first_mac);
    }

    #[test]
    fn l11_out_of_subnet_guest_ip_is_rejected() {
        let fixture = Fixture::new("l11");
        let launcher = Arc::new(FakeLauncher::new(Behavior::ReadyWithIp(
            "10.1.2.3".to_string(),
        )));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes.clone(), true);

        let error = manager.up(&fixture.env_path(), None).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("outside"), "{message}");
        assert_eq!(*processes.terminated.lock().unwrap(), vec![4242]);
        let stored: EnvRecord = state::read_record(&fixture.paths()).unwrap();
        assert_eq!(stored.state, "failed");
    }

    #[test]
    fn mac_generation_and_validation_are_strict() {
        for _ in 0..16 {
            let mac = generate_mac().unwrap();
            assert!(is_valid_mac(&mac), "{mac}");
            assert_eq!(mac, mac.to_lowercase());
        }
        for invalid in [
            "",
            "02:11:22:33:44",
            "02:11:22:33:44:55:66",
            "00:11:22:33:44:55",
            "03:11:22:33:44:55",
            "06:11:22:33:44:55",
            "56:a5:ed:bd:d4:31",
            "02:11:22:33:44:GG",
            "02-11-22-33-44-55",
            "02:11:22:33:44:55 ",
        ] {
            assert!(!is_valid_mac(invalid), "`{invalid}` should be invalid");
        }
        assert!(is_valid_mac("02:00:00:00:00:01"));
        assert!(is_valid_mac("02:ab:cd:ef:12:34"));
    }

    // MARK: status / down

    #[test]
    fn status_reports_running_stopped_and_stale() {
        let fixture = Fixture::new("status");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes.clone(), true);

        manager.up(&fixture.env_path(), None).unwrap();
        let running = manager.status("dev").unwrap();
        assert_eq!(running.state, "running");
        assert_eq!(running.helper_pid, Some(4242));

        processes.clear();
        let stale = manager.status("dev").unwrap();
        assert_eq!(stale.state, "stale");
        assert_eq!(stale.helper_pid, None);

        manager.down("dev").unwrap();
        let stopped = manager.status("dev").unwrap();
        assert_eq!(stopped.state, "stopped");

        let error = manager.status("missing").unwrap_err();
        assert_eq!(error.exit_code(), 1);
        assert!(error.to_string().contains("missing"), "{error}");
    }

    #[test]
    fn down_stops_the_helper_and_is_idempotent() {
        let fixture = Fixture::new("down");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = processes_for(&fixture);
        let manager = make_manager(&fixture, launcher, processes.clone(), true);

        manager.up(&fixture.env_path(), None).unwrap();
        let record = manager.down("dev").unwrap();
        assert_eq!(record.state, "stopped");
        assert_eq!(record.helper_pid, None);
        assert_eq!(*processes.terminated.lock().unwrap(), vec![4242]);

        assert_eq!(
            state::read_record(&fixture.paths()).unwrap().state,
            "stopped"
        );
        assert!(fixture.paths().private_key().is_file() || fixture.paths().ssh_dir().is_dir());

        let again = manager.down("dev").unwrap();
        assert_eq!(again.state, "stopped");
        let error = manager.down("missing").unwrap_err();
        assert_eq!(error.exit_code(), 1);
    }

    #[test]
    fn down_escalates_to_sigkill_when_the_helper_ignores_sigterm() {
        let fixture = Fixture::new("down-force");
        let launcher = Arc::new(FakeLauncher::new(Behavior::Success));
        let processes = Arc::new(StubbornProcesses::for_helper(4242, &fixture.paths().dir()));
        let manager = make_manager(&fixture, launcher, processes.clone(), true);

        manager.up(&fixture.env_path(), None).unwrap();
        let record = manager.down("dev").unwrap();
        assert_eq!(record.state, "stopped");
        assert_eq!(*processes.terminated.lock().unwrap(), vec![4242]);
        assert_eq!(*processes.forced.lock().unwrap(), vec![4242]);
    }

    /// Ignores SIGTERM (stays alive) until force_stop.
    struct StubbornProcesses {
        alive: Mutex<HashSet<i32>>,
        commands: Mutex<HashMap<i32, String>>,
        terminated: Mutex<Vec<i32>>,
        forced: Mutex<Vec<i32>>,
    }

    impl StubbornProcesses {
        fn for_helper(pid: i32, state_dir: &Path) -> Self {
            let mut set = HashSet::new();
            set.insert(pid);
            let mut commands = HashMap::new();
            commands.insert(
                pid,
                format!(
                    "/tmp/sysemble-vm serve --state-dir {} --name dev",
                    state_dir.display()
                ),
            );
            Self {
                alive: Mutex::new(set),
                commands: Mutex::new(commands),
                terminated: Mutex::new(Vec::new()),
                forced: Mutex::new(Vec::new()),
            }
        }
    }

    impl ProcessTable for StubbornProcesses {
        fn alive(&self, pid: i32) -> bool {
            self.alive.lock().unwrap().contains(&pid)
        }

        fn command_line(&self, pid: i32) -> Option<String> {
            self.commands.lock().unwrap().get(&pid).cloned()
        }

        fn terminate(&self, pid: i32) -> Result<(), EnvError> {
            self.terminated.lock().unwrap().push(pid);
            Ok(())
        }

        fn force_stop(&self, pid: i32) -> Result<(), EnvError> {
            self.forced.lock().unwrap().push(pid);
            self.alive.lock().unwrap().remove(&pid);
            Ok(())
        }
    }

    // MARK: helpers

    #[test]
    fn formats_the_ssh_command_with_single_quotes() {
        let command = ssh_command(
            Path::new("/state/envs/dev/ssh/id_ed25519"),
            Path::new("/state/envs/dev/known_hosts"),
            22,
            "dev",
            "192.168.64.5",
        );
        assert_eq!(
            command,
            "ssh -i '/state/envs/dev/ssh/id_ed25519' -o IdentitiesOnly=yes \
             -o UserKnownHostsFile='/state/envs/dev/known_hosts' \
             -o StrictHostKeyChecking=yes -p 22 dev@192.168.64.5"
        );
    }

    #[test]
    fn tail_file_keeps_the_last_lines() {
        let root = temp_root("tail");
        let path = root.join("log");
        std::fs::write(&path, "a\nb\nc\nd\n").unwrap();
        assert_eq!(tail_file(&path, 2), "c\nd");
        assert_eq!(tail_file(&root.join("missing"), 2), "");
        let _ = std::fs::remove_dir_all(&root);
    }
}
