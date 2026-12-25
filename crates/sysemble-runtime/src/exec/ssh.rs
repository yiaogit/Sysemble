//! Real guest executor: one multiplexed SSH master per workspace.
//!
//! The remote side runs the shell wrapper in [`super::wrapper`] for `exec` and
//! sourced step files written into the shared control directory for `run`.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::process;
use super::wrapper::{forget_names, remote_command, shell_quote, WRAPPER};
use super::{
    local, CapturedOutput, ExecError, ExecRequest, ExecResult, Executor, FreezeSession, Step,
    StepResult, UnitLogPaths, UnitLogs, UnitResult, UnitSpec, UnitStatus, WorkspaceAccess,
};
use crate::server::event::EventSink;

pub struct SshExecutor;

static MASTER_LOCK: Mutex<()> = Mutex::new(());

/// Establish the shared ControlMaster before a command can race another
/// command doing the same. Only the first caller does work; later callers see
/// the socket and continue immediately.
fn ensure_control_master(access: &WorkspaceAccess) {
    let Ok(control) = control_path(access) else {
        return;
    };
    if control.exists() {
        return;
    }
    let _guard = MASTER_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    if control.exists() {
        return;
    }
    let Ok(mut command) = SshExecutor.base(access) else {
        return;
    };
    command
        .args(["-M", "-N", "-f"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if command.status().is_err() {
        return;
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !control.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl SshExecutor {
    /// A connection of its own that carries one socket into the workspace
    /// (`-R`) and nothing else: not on the shared master, which goes away
    /// when it has been idle; it ends when the workspace cannot be reached
    /// for 45 seconds, or the forward cannot be made.
    fn carrier(&self, access: &WorkspaceAccess) -> Command {
        let mut command = Command::new("ssh");
        command.args([
            "-i",
            &access.key.to_string_lossy(),
            "-p",
            &access.port.to_string(),
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            &format!(
                "UserKnownHostsFile={}",
                ssh_option_value(&access.known_hosts.to_string_lossy())
            ),
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "-o",
            "ExitOnForwardFailure=yes",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
            "-o",
            "ConnectTimeout=10",
            "-N",
        ]);
        command
    }

    fn base(&self, access: &WorkspaceAccess) -> Result<Command, ExecError> {
        let mut command = Command::new("ssh");
        let control = control_path(access)?;
        command.args([
            "-i",
            &access.key.to_string_lossy(),
            "-p",
            &access.port.to_string(),
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            &format!(
                "UserKnownHostsFile={}",
                ssh_option_value(&access.known_hosts.to_string_lossy())
            ),
            "-o",
            "ControlMaster=auto",
            "-o",
            &format!(
                "ControlPath={}",
                ssh_option_value(&control.to_string_lossy())
            ),
            "-o",
            "ControlPersist=60s",
            "-o",
            "ConnectTimeout=10",
        ]);
        destination(&mut command, access);
        Ok(command)
    }

    fn run_remote(
        &self,
        access: &WorkspaceAccess,
        remote: &str,
    ) -> Result<process::Captured, ExecError> {
        let mut command = self.base(access)?;
        command.arg(remote);
        process::capture(&mut command, Some(Duration::from_secs(60)))
    }
}

/// The host name a machine reached through a socket file goes by, in its
/// `known_hosts` as well.
pub const SOCKET_HOST: &str = "sysemble-sealed";

/// Where the connection goes: the last of ssh's options, and the host.
fn destination(command: &mut Command, access: &WorkspaceAccess) {
    let host = match access.socket() {
        // The machine is on no network of the host's: the connection
        // goes through the socket file the runtime forwards to it.
        Some(socket) => {
            command.args(["-o", &proxy_option(socket, access.connector.as_deref())]);
            // The user's own shell may read the quotes differently.
            command.env("SHELL", "/bin/sh");
            SOCKET_HOST
        }
        None => &access.address,
    };
    command.arg(format!("{}@{host}", access.user));
}

/// The option that carries a connection over the socket file `socket`.
/// OpenSSH expands `%` and hands the rest to the user's shell, with an `exec`
/// of its own in front: a second one zsh accepts, and sh, bash and fish close
/// the connection.
pub fn proxy_option(socket: &str, connector: Option<&Path>) -> String {
    let words = match connector {
        Some(helper) => format!(
            "{} connect {}",
            shell_quote(&helper.to_string_lossy()),
            shell_quote(socket)
        ),
        None => format!("nc -U {}", shell_quote(socket)),
    };
    format!("ProxyCommand={}", words.replace('%', "%%"))
}

/// How long a forward may take to be listening in the workspace.
const FORWARD_READY: Duration = Duration::from_secs(10);

/// A forwarded socket's path: absolute, plain characters only, and short
/// enough for a Unix socket.
fn check_socket_path(path: &str) -> Result<(), ExecError> {
    let plain = path.starts_with('/')
        && path.len() <= 100
        && !path.contains("..")
        && path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte));
    if plain {
        Ok(())
    } else {
        Err(ExecError::Failed(format!(
            "`{path}` is not a path a socket can be forwarded to"
        )))
    }
}

fn remote_parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(at) => &path[..at],
    }
}

/// Directory for multiplexed SSH sockets, shared per runtime user (K16).
pub fn control_dir() -> PathBuf {
    PathBuf::from(format!("/tmp/sysemble-{}", unsafe { libc::getuid() }))
}

/// The short ControlPath for one workspace. It is deliberately independent of
/// the workspace's home path so a deep SYSEMBLE_HOME cannot exceed the Unix
/// socket limit. The final path is checked against K16's 60-character bound.
pub fn control_path(access: &WorkspaceAccess) -> Result<PathBuf, ExecError> {
    control_path_in(&control_dir(), access)
}

/// Validate (and create) one control directory. Split out so tests can use a
/// temporary directory without touching the real per-user directory.
pub fn control_path_in(directory: &Path, access: &WorkspaceAccess) -> Result<PathBuf, ExecError> {
    ensure_private_directory(directory)?;
    let digest = crate::oplog::sha256_hex(access.name.as_bytes());
    let socket = directory.join(&digest[..8]);
    if socket.as_os_str().len() > 60 {
        return Err(ExecError::Failed(format!(
            "SSH control path {} exceeds 60 bytes",
            socket.display()
        )));
    }
    Ok(socket)
}

/// Validate or create a private runtime directory: a real directory, owned by
/// us, mode 0700 (K16). Used for SSH control sockets and long-home API sockets.
pub fn ensure_private_directory(directory: &Path) -> Result<(), ExecError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    match fs::symlink_metadata(directory) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(ExecError::Failed(format!(
                    "SSH control directory {} is not a real directory",
                    directory.display()
                )));
            }
            if metadata.uid() != unsafe { libc::getuid() } {
                return Err(ExecError::Failed(format!(
                    "SSH control directory {} is not owned by this user",
                    directory.display()
                )));
            }
            if metadata.permissions().mode() & 0o777 != 0o700 {
                return Err(ExecError::Failed(format!(
                    "SSH control directory {} must be mode 0700",
                    directory.display()
                )));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(directory).map_err(|error| {
                ExecError::Failed(format!(
                    "cannot create SSH control directory {}: {error}",
                    directory.display()
                ))
            })?;
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).map_err(|error| {
                ExecError::Failed(format!(
                    "cannot set mode 0700 on {}: {error}",
                    directory.display()
                ))
            })?;
        }
        Err(error) => {
            return Err(ExecError::Failed(format!(
                "cannot inspect runtime socket directory {}: {error}",
                directory.display()
            )))
        }
    }
    Ok(())
}

fn control_path_unchecked(access: &WorkspaceAccess) -> PathBuf {
    let digest = crate::oplog::sha256_hex(access.name.as_bytes());
    control_dir().join(&digest[..8])
}

/// Remove one workspace's ControlMaster socket (best effort). This does not
/// create or validate the directory; it is called while stopping/removing or
/// after a failed start.
pub fn remove_control_socket(access: &WorkspaceAccess) {
    let _ = fs::remove_file(control_path_unchecked(access));
}

/// Quote one OpenSSH option value. `-o` is parsed as config syntax, so a path
/// containing spaces, quotes or `#` must be one double-quoted value.
pub fn ssh_option_value(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{escaped}\"")
}

/// Per-process exec ids; never derived from client input.
fn new_exec_id() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!(
        "{}-{nanos:x}-{:x}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    )
}

/// Ask the guest wrapper to TERM then KILL exactly the recorded process group.
/// Uses a separate short session on the same ControlMaster; failures are
/// best-effort and never replace the caller's cancellation/timeout error.
fn terminate_remote_exec(access: &WorkspaceAccess, exec_id: &str) {
    eprintln!("sysemble: remote cleanup start for {exec_id}");
    let file = format!("/run/sysemble-exec/{exec_id}.pgid");
    let script = format!(
        "f={file}; [ -f \"$f\" ] || exit 0; pgid=$(sed -n 1p \"$f\" 2>/dev/null) || exit 0; rm -f \"$f\"; case \"$pgid\" in ''|*[!0-9]*) exit 0;; esac; prefix=; if command -v sudo >/dev/null 2>&1 && sudo -n true >/dev/null 2>&1; then prefix='sudo -n'; fi; $prefix kill -TERM -- -\"$pgid\" 2>/dev/null || true; i=0; while [ \"$i\" -lt 40 ] && $prefix kill -0 -- -\"$pgid\" 2>/dev/null; do sleep 0.05; i=$((i+1)); done; $prefix kill -KILL -- -\"$pgid\" 2>/dev/null || true"
    );
    let mut command = match SshExecutor.base(access) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("sysemble: remote cleanup for {exec_id} failed: {error}");
            return;
        }
    };
    command.arg(format!("sh -c {}", shell_quote(&script)));
    match command.output() {
        Ok(output) if output.status.success() => {
            eprintln!(
                "sysemble: remote cleanup for {exec_id} succeeded: {}",
                String::from_utf8_lossy(&output.stdout).trim()
            )
        }
        Ok(output) => eprintln!(
            "sysemble: remote cleanup for {exec_id} failed: status={} stdout={} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stdout).trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        ),
        Err(error) => eprintln!("sysemble: remote cleanup for {exec_id} failed: {error}"),
    }
}

/// Put `source` in place as the executable `tool` (owned by root, and
/// runnable by the login user too: `git` runs it as the credential helper,
/// design 0016 §5 — it is not setuid, and gives that user nothing their
/// `sudo` does not), as a shell fragment. The copy is made beside the destination and then renamed over
/// it: a tool that is running at that moment (the watcher of a target runs
/// for as long as the target does) cannot be written to — `cp` onto it fails
/// with "Text file busy" — but it can be replaced, and whoever is running the
/// old one keeps it.
pub fn replace_tool_fragment(source: &str, tool: &str) -> String {
    let source = shell_quote(source);
    let fresh = shell_quote(&format!("{tool}.new"));
    let tool = shell_quote(tool);
    // A copy that could not be finished is not left lying beside the tool.
    format!(
        "{{ sudo cp {source} {fresh} && sudo chmod 0755 {fresh} && sudo mv -f {fresh} {tool}; }} || {{ sudo rm -f {fresh}; false; }}"
    )
}

/// K16: install a delivered guest tool on an executable tmpfs. This is a
/// standalone shell fragment so the runner/validation machine can reuse the
/// exact same sequence.
pub fn guest_tool_install_script(name: &str, guest_path: &str) -> String {
    let quoted_tool = shell_quote(guest_path);
    let replace = replace_tool_fragment(&format!("/run/sysemble/tools/{name}"), guest_path);
    format!(
        "set -e; if ! mountpoint -q /run/sysemble-tools 2>/dev/null; then          sudo mkdir -p /run/sysemble-tools &&          sudo mount -t tmpfs -o size=16m,mode=0755 tmpfs /run/sysemble-tools; fi;          sudo install -d -m 1733 -o root -g root /run/sysemble-exec;          {replace};          sudo {quoted_tool} --version >/dev/null"
    )
}

/// Check that a tool already in place runs, without touching it.
pub fn guest_tool_verify_script(guest_path: &str) -> String {
    let quoted_tool = shell_quote(guest_path);
    format!(
        "set -e; sudo install -d -m 1733 -o root -g root /run/sysemble-exec;          sudo {quoted_tool} --version >/dev/null"
    )
}

impl Executor for SshExecutor {
    fn connect(&self, access: &WorkspaceAccess) -> Result<(), ExecError> {
        let mut command = self.base(access)?;
        command.arg("true");
        let captured = process::capture(&mut command, Some(Duration::from_secs(30)))?;
        if captured.exit_code != 0 {
            return Err(ExecError::GuestUnreachable(format!(
                "ssh exited {}: {}",
                captured.exit_code,
                String::from_utf8_lossy(&captured.stderr).trim()
            )));
        }
        let mut directory = self.base(access)?;
        directory.arg("sudo install -d -m 1733 -o root -g root /run/sysemble-exec");
        let captured = process::capture(&mut directory, Some(Duration::from_secs(10)))?;
        if captured.exit_code != 0 {
            eprintln!(
                "sysemble: cannot prepare /run/sysemble-exec: {}",
                String::from_utf8_lossy(&captured.stderr).trim()
            );
        }
        Ok(())
    }

    fn exec(
        &self,
        access: &WorkspaceAccess,
        request: &ExecRequest,
        events: &EventSink,
    ) -> Result<ExecResult, ExecError> {
        ensure_control_master(access);
        let started = std::time::Instant::now();
        let mut command = self.base(access)?;
        let exec_id = new_exec_id();
        let remote = remote_command(&request.argv, &request.env, &exec_id);
        command.arg(remote);
        let captured = match process::run(
            &mut command,
            request.timeout,
            Some(events),
            Arc::new(AtomicBool::new(false)),
            false,
        ) {
            Ok(captured) => captured,
            Err(error) => {
                terminate_remote_exec(access, &exec_id);
                return Err(error);
            }
        };
        Ok(ExecResult {
            exit_code: captured.exit_code,
            duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn capture(
        &self,
        access: &WorkspaceAccess,
        request: &ExecRequest,
    ) -> Result<CapturedOutput, ExecError> {
        ensure_control_master(access);
        let mut command = self.base(access)?;
        let exec_id = new_exec_id();
        let remote = remote_command(&request.argv, &request.env, &exec_id);
        command.arg(remote);
        // stdin stays open until the command ends, as for `inspect`: the
        // remote wrapper treats an early end of input as a cancellation.
        match process::capture_with_events_keep_stdin(&mut command, request.timeout, None) {
            Ok(captured) => Ok(CapturedOutput {
                exit_code: captured.exit_code,
                stdout: captured.stdout,
            }),
            Err(error) => {
                terminate_remote_exec(access, &exec_id);
                Err(error)
            }
        }
    }

    fn run_steps(
        &self,
        access: &WorkspaceAccess,
        steps: &[Step],
        subdir: &str,
        env: &std::collections::BTreeMap<String, String>,
        events: &EventSink,
    ) -> Result<Vec<StepResult>, ExecError> {
        ensure_control_master(access);
        let directory = access.control_dir.join(subdir);
        local::write_runner(&directory, steps)?;
        let exec_id = new_exec_id();
        let remote = remote_command(
            &[
                "sh".to_string(),
                format!("/run/sysemble/{subdir}/runner.sh"),
                format!("/run/sysemble/{subdir}"),
            ],
            env,
            &exec_id,
        );
        let mut command = self.base(access)?;
        command.arg(&remote);
        let captured = match process::capture_with_events_keep_stdin(
            &mut command,
            Some(Duration::from_secs(3600)),
            Some(events),
        ) {
            Ok(captured) => captured,
            Err(error) => {
                terminate_remote_exec(access, &exec_id);
                return Err(error);
            }
        };
        let results = local::read_step_results(&directory, steps)?;
        if results.is_empty() {
            return Err(ExecError::GuestUnreachable(format!(
                "step runner exited {}: {}",
                captured.exit_code,
                String::from_utf8_lossy(&captured.stderr).trim()
            )));
        }
        Ok(results)
    }

    fn inspect(
        &self,
        access: &WorkspaceAccess,
        script: &str,
        events: &EventSink,
    ) -> Result<String, ExecError> {
        ensure_control_master(access);
        let name = format!("inspect-{}.sh", std::process::id());
        let path = access.control_dir.join(&name);
        fs::write(&path, script).map_err(|error| ExecError::Failed(error.to_string()))?;
        let exec_id = new_exec_id();
        let remote = remote_command(
            &["sh".to_string(), format!("/run/sysemble/{name}")],
            &std::collections::BTreeMap::new(),
            &exec_id,
        );
        let mut command = self.base(access)?;
        command.arg(&remote);
        let captured = match process::capture_with_events_keep_stdin(
            &mut command,
            Some(Duration::from_secs(60)),
            Some(events),
        ) {
            Ok(captured) => captured,
            Err(error) => {
                terminate_remote_exec(access, &exec_id);
                return Err(error);
            }
        };
        let _ = fs::remove_file(&path);
        if captured.exit_code != 0 {
            return Err(ExecError::Failed(format!(
                "collector exited {}: {}",
                captured.exit_code,
                String::from_utf8_lossy(&captured.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&captured.stdout).into_owned())
    }

    fn sync_clock(&self, access: &WorkspaceAccess) -> Result<(), ExecError> {
        let remote = format!("sudo date -u -s @{}", crate::oplog::epoch_seconds());
        let captured = self.run_remote(access, &remote)?;
        if captured.exit_code != 0 {
            return Err(ExecError::GuestUnreachable(format!(
                "clock sync failed: {}",
                String::from_utf8_lossy(&captured.stderr).trim()
            )));
        }
        Ok(())
    }

    fn start_unit(&self, access: &WorkspaceAccess, spec: &UnitSpec) -> Result<(), ExecError> {
        let result = shell_quote(&spec.guest_result);
        let wrapper = format!(
            "tmp=\"{}.tmp.$$\"; \"$@\"; code=$?; printf '{{\"exit_code\":%d,\"finished_at\":\"%s\"}}\\n' \"$code\" \"$(date -u +%Y-%m-%dT%H:%M:%SZ)\" > \"$tmp\" && mv \"$tmp\" {result}; exit \"$code\"",
            spec.guest_result
        );
        let mut remote = format!(
            "{}sudo mkdir -p /var/tmp/sysemble-jobs && sudo rm -f {result} && sudo systemd-run --unit={} --property=Type=simple --property=StandardOutput=file:{} --property=StandardError=file:{}",
            forget_names(),
            shell_quote(&spec.unit),
            shell_quote(&spec.guest_out),
            shell_quote(&spec.guest_err)
        );
        for (key, value) in &spec.env {
            remote.push_str(&format!(
                " --setenv={}",
                shell_quote(&format!("{key}={value}"))
            ));
        }
        remote.push_str(" -- /bin/sh -c ");
        remote.push_str(&shell_quote(&wrapper));
        remote.push_str(" sysemble-job");
        for argument in &spec.argv {
            remote.push(' ');
            remote.push_str(&shell_quote(argument));
        }
        let captured = self.run_remote(access, &remote)?;
        if captured.exit_code != 0 {
            return Err(ExecError::Failed(format!(
                "systemd-run failed: {}",
                String::from_utf8_lossy(&captured.stderr).trim()
            )));
        }
        Ok(())
    }

    fn unit_result(
        &self,
        access: &WorkspaceAccess,
        path: &str,
    ) -> Result<Option<UnitResult>, ExecError> {
        let remote = unit_result_command(path);
        let captured = self.run_remote(access, &remote)?;
        parse_unit_result_capture(captured.exit_code, &captured.stdout, &captured.stderr)
    }

    fn unit_status(&self, access: &WorkspaceAccess, unit: &str) -> Result<UnitStatus, ExecError> {
        let remote = format!(
            "systemctl show -p LoadState -p ActiveState -p Result -p ExecMainStatus {}",
            shell_quote(unit)
        );
        let captured = self.run_remote(access, &remote)?;
        if captured.exit_code != 0 {
            return Err(ExecError::GuestUnreachable(format!(
                "systemctl show exited {}: {}",
                captured.exit_code,
                String::from_utf8_lossy(&captured.stderr).trim()
            )));
        }
        let text = String::from_utf8_lossy(&captured.stdout);
        let mut load = String::new();
        let mut active = String::new();
        let mut result = String::new();
        let mut exit = None;
        for line in text.lines() {
            if let Some(value) = line.strip_prefix("LoadState=") {
                load = value.trim().to_string();
            } else if let Some(value) = line.strip_prefix("ActiveState=") {
                active = value.trim().to_string();
            } else if let Some(value) = line.strip_prefix("Result=") {
                result = value.trim().to_string();
            } else if let Some(value) = line.strip_prefix("ExecMainStatus=") {
                exit = value.trim().parse::<i32>().ok();
            }
        }
        if active.is_empty() && load != "not-found" {
            return Err(ExecError::Failed(format!(
                "systemctl show returned no ActiveState: {text:?}"
            )));
        }
        if load == "not-found" {
            return Ok(UnitStatus {
                state: "gone".to_string(),
                running: false,
                exit_code: None,
                result,
            });
        }
        Ok(UnitStatus {
            running: matches!(active.as_str(), "active" | "activating" | "reloading"),
            state: if active.is_empty() {
                "gone".to_string()
            } else {
                active
            },
            exit_code: exit,
            result,
        })
    }

    fn cancel_unit(&self, access: &WorkspaceAccess, unit: &str) -> Result<(), ExecError> {
        let remote = format!("sudo systemctl stop {}", shell_quote(unit));
        let captured = self.run_remote(access, &remote)?;
        if captured.exit_code != 0 {
            return Err(ExecError::Failed(format!(
                "systemctl stop failed: {}",
                String::from_utf8_lossy(&captured.stderr).trim()
            )));
        }
        Ok(())
    }

    fn unit_logs(
        &self,
        access: &WorkspaceAccess,
        unit: &str,
        paths: &UnitLogPaths,
        tail: Option<u32>,
    ) -> Result<UnitLogs, ExecError> {
        let _ = unit;
        let read_one = |path: &str| -> Result<Vec<u8>, ExecError> {
            let remote = match tail {
                Some(lines) => format!("tail -n {lines} {}", shell_quote(path)),
                None => format!("tail -c 1572864 {}", shell_quote(path)),
            };
            let captured = self.run_remote(access, &remote)?;
            if captured.exit_code != 0 {
                return Ok(Vec::new());
            }
            Ok(captured.stdout)
        };
        Ok(UnitLogs {
            stdout: read_one(&paths.stdout)?,
            stderr: read_one(&paths.stderr)?,
            dropped_bytes: 0,
        })
    }

    fn forward_socket(
        &self,
        access: &WorkspaceAccess,
        remote: &str,
        local: &Path,
    ) -> Result<crate::exec::Forward, ExecError> {
        check_socket_path(remote)?;
        // The forward cannot bind over a file left by an earlier one (S24).
        let dir = remote_parent(remote);
        let prepare = format!(
            "mkdir -p {dir} && chmod 700 {dir} && rm -f {remote}",
            dir = shell_quote(dir),
            remote = shell_quote(remote)
        );
        let captured = self.run_remote(access, &prepare)?;
        if captured.exit_code != 0 {
            return Err(ExecError::Failed(format!(
                "cannot prepare {remote} in the workspace: {}",
                String::from_utf8_lossy(&captured.stderr).trim()
            )));
        }
        let mut command = self.carrier(access);
        command
            .arg("-R")
            .arg(format!("{remote}:{}", local.display()));
        destination(&mut command, access);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = command.spawn().map_err(|error| {
            ExecError::Failed(format!("cannot start the forward of {remote}: {error}"))
        })?;
        let mut forward = crate::exec::Forward::process(child);
        // Ready when the far end listens; a forward that cannot be made ends
        // its process (`ExitOnForwardFailure`).
        let probe = format!("test -S {}", shell_quote(remote));
        let deadline = std::time::Instant::now() + FORWARD_READY;
        loop {
            if !forward.alive() {
                return Err(ExecError::Failed(format!(
                    "the workspace connection did not forward {remote}"
                )));
            }
            if self.run_remote(access, &probe)?.exit_code == 0 {
                return Ok(forward);
            }
            if std::time::Instant::now() >= deadline {
                return Err(ExecError::Failed(format!(
                    "{remote} was not listening in the workspace within {} s",
                    FORWARD_READY.as_secs()
                )));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn loopback_socket(
        &self,
        access: &WorkspaceAccess,
        port: u16,
        local: &Path,
    ) -> Result<crate::exec::Forward, ExecError> {
        let mut command = self.carrier(access);
        // The name and not 127.0.0.1: a server told to listen on `localhost`
        // may have taken ::1 alone, and the far end tries both.
        command
            .args(["-o", "StreamLocalBindMask=0177"])
            .arg("-L")
            .arg(format!("{}:localhost:{port}", local.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        destination(&mut command, access);
        let child = command.spawn().map_err(|error| {
            ExecError::Failed(format!(
                "cannot start the connection for a forward: {error}"
            ))
        })?;
        let mut forward = crate::exec::Forward::process(child);
        // The file is made once the connection stands.
        let deadline = std::time::Instant::now() + FORWARD_READY;
        while !local.exists() {
            if !forward.alive() {
                return Err(ExecError::Failed(
                    "the workspace connection for a forward ended".to_string(),
                ));
            }
            if std::time::Instant::now() >= deadline {
                return Err(ExecError::Failed(format!(
                    "the workspace connection for a forward did not stand within {} s",
                    FORWARD_READY.as_secs()
                )));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(forward)
    }

    fn open_socket(
        &self,
        access: &WorkspaceAccess,
        guest_path: &str,
    ) -> Result<crate::exec::SocketStream, ExecError> {
        check_socket_path(guest_path)?;
        // A connection of its own, like a forward: it lives as long as the
        // stream does, whatever happens to the shared one.
        let mut command = Command::new("ssh");
        command.args([
            "-i",
            &access.key.to_string_lossy(),
            "-p",
            &access.port.to_string(),
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            &format!(
                "UserKnownHostsFile={}",
                ssh_option_value(&access.known_hosts.to_string_lossy())
            ),
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
            "-o",
            "ConnectTimeout=10",
        ]);
        destination(&mut command, access);
        command
            .arg(format!(
                "exec sudo -n socat STDIO UNIX-CONNECT:{}",
                shell_quote(guest_path)
            ))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().map_err(|error| {
            ExecError::Failed(format!(
                "cannot start the connection to {guest_path}: {error}"
            ))
        })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ExecError::Failed(format!(
                "the connection to {guest_path} has no pipes"
            )));
        };
        let child = std::sync::Arc::new(std::sync::Mutex::new(child));
        Ok(crate::exec::SocketStream {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            close: Box::new(move || {
                if let Ok(mut child) = child.lock() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }),
        })
    }

    fn cancel_socket(
        &self,
        access: &WorkspaceAccess,
        remote: &str,
        local: &Path,
    ) -> Result<(), ExecError> {
        check_socket_path(remote)?;
        let _ = local;
        // The carrying process is gone; the file it bound stays (S24).
        let _ = self.run_remote(access, &format!("rm -f {}", shell_quote(remote)));
        Ok(())
    }

    fn deliver_tool(
        &self,
        access: &WorkspaceAccess,
        local_tool: &Path,
        guest_path: &str,
    ) -> Result<bool, ExecError> {
        let bytes = fs::read(local_tool).map_err(|error| {
            ExecError::Failed(format!(
                "cannot read guest tool {}: {error}",
                local_tool.display()
            ))
        })?;
        let digest = crate::oplog::sha256_hex(&bytes);
        let name = local_tool
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("sysemble-guest");
        // As root: the tool is readable by root only, so without it the
        // digest could never be read and the tool was copied again on every
        // call.
        let remote = format!(
            "sudo sha256sum {} 2>/dev/null | awk '{{print $1}}'",
            shell_quote(guest_path)
        );
        let captured = self.run_remote(access, &remote)?;
        let remote_digest = String::from_utf8_lossy(&captured.stdout).trim().to_string();
        if captured.exit_code == 0 && remote_digest == digest {
            // The same tool is there already: only make sure it runs. It is
            // not copied again — it may be running right now. If it does not
            // run (its mode was changed, say), it is replaced below like a
            // tool that differs: replacing never writes onto the old file.
            let remote = guest_tool_verify_script(guest_path);
            let captured = self.run_remote(access, &remote)?;
            if captured.exit_code == 0 {
                return Ok(false);
            }
        }
        let tool_dir = access.control_dir.join("tools");
        fs::create_dir_all(&tool_dir).map_err(|error| ExecError::Failed(error.to_string()))?;
        fs::write(tool_dir.join(name), &bytes)
            .map_err(|error| ExecError::Failed(error.to_string()))?;
        let remote = guest_tool_install_script(name, guest_path);
        let captured = self.run_remote(access, &remote)?;
        if captured.exit_code != 0 {
            return Err(ExecError::Failed(format!(
                "cannot install guest tool: {}",
                String::from_utf8_lossy(&captured.stderr).trim()
            )));
        }
        Ok(true)
    }

    fn start_freeze(
        &self,
        access: &WorkspaceAccess,
        guest_tool: &str,
        thaw_ms: u64,
    ) -> Result<Box<dyn FreezeSession>, ExecError> {
        let mut command = self.base(access)?;
        let remote = format!(
            "sudo {} freeze --thaw-after-ms {}",
            shell_quote(guest_tool),
            thaw_ms
        );
        command
            .arg(remote)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| ExecError::Failed(format!("cannot start freeze ssh: {error}")))?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ExecError::Failed("freeze stdout was not captured".to_string()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| ExecError::Failed("freeze stderr was not captured".to_string()))?;
        let stderr_buffer = Arc::new(Mutex::new(Vec::new()));
        let stderr_thread = {
            let stderr_buffer = Arc::clone(&stderr_buffer);
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut chunk = [0u8; 1024];
                loop {
                    match std::io::Read::read(&mut reader, &mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            let mut buffer =
                                stderr_buffer.lock().unwrap_or_else(|p| p.into_inner());
                            buffer.extend_from_slice(&chunk[..count]);
                            let excess = buffer.len().saturating_sub(4096);
                            if excess > 0 {
                                buffer.drain(..excess);
                            }
                        }
                    }
                }
            })
        };
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Box::new(SshFreeze {
            child: Some(child),
            stdin,
            lines: receiver,
            stderr: stderr_buffer,
            stderr_thread: Some(stderr_thread),
        }))
    }
}

struct SshFreeze {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    stderr: Arc<Mutex<Vec<u8>>>,
    stderr_thread: Option<std::thread::JoinHandle<()>>,
}

impl FreezeSession for SshFreeze {
    fn wait_frozen(&mut self, timeout: Duration) -> Result<(), ExecError> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let now = std::time::Instant::now();
            if now >= deadline {
                return Err(ExecError::Timeout);
            }
            match self.lines.recv_timeout(deadline - now) {
                Ok(line) if line.trim() == "frozen" => return Ok(()),
                Ok(_) => continue,
                Err(mpsc::RecvTimeoutError::Timeout) => return Err(ExecError::Timeout),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some(handle) = self.stderr_thread.take() {
                        let _ = handle.join();
                    }
                    let status = self.child.as_mut().and_then(|child| {
                        crate::exec::status_after_output_ended(
                            child,
                            crate::exec::EXIT_AFTER_OUTPUT_GRACE,
                        )
                    });
                    let stderr = crate::exec::stderr_tail(
                        &self.stderr.lock().unwrap_or_else(|p| p.into_inner()),
                    );
                    return Err(ExecError::Failed(format!(
                        "freeze tool exited before printing frozen (status {}): {stderr}",
                        status
                            .map(|status| status
                                .code()
                                .map(|code| code.to_string())
                                .unwrap_or_else(|| "signal".to_string()))
                            .unwrap_or_else(|| "unknown".to_string())
                    )));
                }
            }
        }
    }

    fn finish_thaw(&mut self) -> Result<(), ExecError> {
        self.stdin.take();
        let Some(mut child) = self.child.take() else {
            if let Some(handle) = self.stderr_thread.take() {
                let _ = handle.join();
            }
            return Ok(());
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ExecError::Failed(
                        "freeze tool did not exit within 5s after stdin closed".to_string(),
                    ));
                }
                Err(error) => return Err(ExecError::Failed(error.to_string())),
            }
        };
        if let Some(handle) = self.stderr_thread.take() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(100);
            while !handle.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
        if status.success() {
            Ok(())
        } else {
            let stderr =
                crate::exec::stderr_tail(&self.stderr.lock().unwrap_or_else(|p| p.into_inner()));
            Err(ExecError::Failed(format!(
                "freeze tool exited with status {} while thawing: {stderr}",
                status
                    .code()
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "signal".to_string())
            )))
        }
    }
}

impl Drop for SshFreeze {
    fn drop(&mut self) {
        self.close_stdin();
    }
}

/// Build the SSH known_hosts line from the guest host public key.
pub fn known_hosts_line(address: &str, public_key: &str) -> String {
    format!("{address} {public_key}\n")
}

/// Environment-variable names accepted by `env.exec` (same rule as M0).
pub fn is_valid_env_name(name: &str) -> bool {
    sysemble_api::is_env_var_name(name)
}

/// Build the remote command that distinguishes "result file absent" (exit 44)
/// from a failed `sudo`/test/read (any other non-zero exit).
pub(crate) fn unit_result_command(path: &str) -> String {
    format!(
        "sudo -n /bin/sh -c 'test -f \"$1\" || exit 44; cat \"$1\"' sh {}",
        shell_quote(path)
    )
}

fn parse_unit_result_capture(
    exit_code: i32,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<Option<UnitResult>, ExecError> {
    if exit_code == 44 {
        return Ok(None);
    }
    if exit_code != 0 {
        return Err(ExecError::GuestUnreachable(format!(
            "cannot read job result: {}",
            String::from_utf8_lossy(stderr).trim()
        )));
    }
    let value: serde_json::Value = serde_json::from_slice(stdout)
        .map_err(|error| ExecError::Failed(format!("invalid job result: {error}")))?;
    let exit_code = value
        .get("exit_code")
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| ExecError::Failed("job result has no exit_code".to_string()))?
        as i32;
    let finished_at = value
        .get("finished_at")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    Ok(Some(UnitResult {
        exit_code,
        finished_at,
    }))
}

/// The unit name for a job (contract K8).
pub fn unit_name(job: &str) -> String {
    format!("sysemble-job-{job}")
}

/// Keep the wrapper constant referenced from production code.
pub const REMOTE_WRAPPER: &str = WRAPPER;

#[cfg(test)]
mod option_tests {
    use super::{destination, ssh_option_value, SshExecutor, WorkspaceAccess};
    use std::path::PathBuf;

    #[test]
    fn a_machine_behind_a_socket_is_reached_through_it_and_never_by_an_address() {
        let mut access = WorkspaceAccess {
            name: "r1-0".to_string(),
            address: "/tmp/a b/50%.net".to_string(),
            connector: None,
            user: "dev".to_string(),
            port: 22,
            key: PathBuf::from("/k"),
            known_hosts: PathBuf::from("/h"),
            control_dir: PathBuf::from("/c"),
            logs_dir: PathBuf::from("/l"),
        };
        let words = |access: &WorkspaceAccess| -> Vec<String> {
            SshExecutor
                .base(access)
                .unwrap()
                .get_args()
                .map(|word| word.to_string_lossy().into_owned())
                .collect()
        };
        let through = words(&access);
        assert_eq!(through.last().unwrap(), "dev@sysemble-sealed");
        assert!(through.contains(&"ProxyCommand=nc -U '/tmp/a b/50%%.net'".to_string()));
        access.address = "192.168.64.200".to_string();
        let direct = words(&access);
        assert_eq!(direct.last().unwrap(), "dev@192.168.64.200");
        assert!(!direct.iter().any(|word| word.contains("ProxyCommand")));
    }

    /// Every way ssh is started, not only the shared connection.
    #[test]
    fn on_a_linux_host_the_helper_carries_every_connection() {
        let access = WorkspaceAccess {
            name: "dev".to_string(),
            address: "/run/user/1000/sysemble/ab.ssh".to_string(),
            connector: Some(PathBuf::from("/仓库/it's 5%/sysemble-vm")),
            user: "dev".to_string(),
            port: 22,
            key: PathBuf::from("/k"),
            known_hosts: PathBuf::from("/h"),
            control_dir: PathBuf::from("/c"),
            logs_dir: PathBuf::from("/l"),
        };
        let mut carrier = SshExecutor.carrier(&access);
        destination(&mut carrier, &access);
        for command in [SshExecutor.base(&access).unwrap(), carrier] {
            let words: Vec<_> = command
                .get_args()
                .map(|word| word.to_string_lossy().into_owned())
                .collect();
            let (host, options) = words.split_last().unwrap();
            assert_eq!(host, "dev@sysemble-sealed");
            assert_eq!(
                options.last().unwrap(),
                "ProxyCommand='/仓库/it'\\''s 5%%/sysemble-vm' connect \
                 '/run/user/1000/sysemble/ab.ssh'"
            );
            let shell = command.get_envs().find(|(name, _)| *name == "SHELL");
            assert_eq!(shell.unwrap().1.unwrap(), "/bin/sh");
        }
    }

    #[test]
    fn ssh_option_paths_escape_config_syntax() {
        assert_eq!(
            ssh_option_value("/tmp/a b\"c#d%e"),
            "\"/tmp/a b\\\"c#d%%e\""
        );
    }
}

#[cfg(test)]
mod result_tests {
    use super::{parse_unit_result_capture, unit_result_command};
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn absent_and_failed_remote_reads_are_different() {
        let command = unit_result_command("/var/tmp/sysemble-jobs/j.result");
        assert!(command.starts_with("sudo -n /bin/sh -c"), "{command}");
        assert!(command.contains("exit 44"), "{command}");
        assert!(command.contains("cat"));
        assert_eq!(parse_unit_result_capture(44, b"", b"").unwrap(), None);
        assert!(parse_unit_result_capture(1, b"", b"sudo: a password is required").is_err());
        let parsed = parse_unit_result_capture(0, br#"not json"#, b"");
        assert!(parsed.is_err());
        let parsed = parse_unit_result_capture(
            0,
            br#"{"exit_code":7,"finished_at":"2026-12-02T00:00:00Z"}"#,
            b"",
        )
        .unwrap()
        .unwrap();
        assert_eq!(parsed.exit_code, 7);
    }

    fn write_script(path: &std::path::Path, body: &str) {
        let mut child = Command::new("sh")
            .args(["-c", "cat > \"$1\" && chmod 700 \"$1\"", "sh"])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(body.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn remote_command_separates_absent_from_sudo_failure() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("sysemble-r17-sudo-{stamp}"));
        std::fs::create_dir_all(&dir).unwrap();
        let sudo = dir.join("sudo");
        write_script(
            &sudo,
            "#!/bin/sh\n[ \"$1\" = -n ] && shift\nif [ \"$SUDO_FAIL\" = 1 ]; then exit 1; fi\nprog=$1; shift\nexec \"$prog\" \"$@\"\n",
        );
        let result = dir.join("missing.result");
        let command = unit_result_command(&result.display().to_string());
        let run = |fail: bool| {
            Command::new("/bin/sh")
                .arg("-c")
                .arg(&command)
                .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
                .env("SUDO_FAIL", if fail { "1" } else { "0" })
                .output()
                .unwrap()
        };
        let absent = run(false);
        assert_eq!(absent.status.code(), Some(44), "{absent:?}");
        let failed_sudo = run(true);
        assert_ne!(failed_sudo.status.code(), Some(44), "{failed_sudo:?}");
        assert_ne!(failed_sudo.status.code(), Some(0), "{failed_sudo:?}");
        std::fs::write(&result, br#"{"exit_code":5,"finished_at":null}"#).unwrap();
        let present = run(false);
        assert_eq!(present.status.code(), Some(0), "{present:?}");
        assert_eq!(
            parse_unit_result_capture(0, &present.stdout, &present.stderr)
                .unwrap()
                .unwrap()
                .exit_code,
            5
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
