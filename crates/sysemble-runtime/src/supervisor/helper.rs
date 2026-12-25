//! The helper process and its K5 control channel.

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

#[derive(Debug, Clone)]
/// Everything needed to launch one helper. Public so the validation-machine
/// runner (a sibling module in this crate) can reuse the exact lifecycle while
/// keeping its state under `runners/<id>/`.
pub struct HelperSpec {
    pub program: PathBuf,
    pub image_dir: PathBuf,
    pub state_dir: PathBuf,
    pub control_dir: PathBuf,
    pub name: String,
    pub cpus: u32,
    pub memory_mb: u64,
    pub mac: String,
    pub repo: Option<PathBuf>,
    /// Share the repo read-only (K16 `--repo-ro`).
    pub repo_ro: bool,
    /// Optional helper mode (`runner` for the validation machine).
    pub mode: Option<String>,
    /// Optional extra read-only disk for the runner.
    pub extra_disk: Option<PathBuf>,
    pub egress_off: bool,
    pub shutdown_timeout: u64,
    pub log_path: PathBuf,
    /// A display of this many pixels (design 0024); never for a runner.
    pub display: Option<(u32, u32)>,
}

#[derive(Debug, Clone)]
pub struct HelperReady {
    pub pid: i32,
    pub boot_id: String,
    pub guest_ip: String,
    pub ssh_port: u16,
    pub started_at: String,
    pub state: String,
    /// What the user should know about this start though it worked, in the
    /// helper's words. Only the Linux helper has any (design 0037 §5).
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct HelperReply {
    pub state: String,
    pub paused: bool,
    pub ready: bool,
    pub ms: u64,
}

#[derive(Debug)]
pub enum HelperError {
    Spawn(String),
    Exited {
        code: Option<i32>,
        reason: String,
    },
    ReadyTimeout(Duration),
    Control(String),
    Protocol(String),
    /// The control channel is still open but did not answer in time.
    Timeout(Duration),
}

impl std::fmt::Display for HelperError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HelperError::Spawn(message) => write!(f, "cannot start the helper: {message}"),
            HelperError::Exited { code, reason } => {
                write!(f, "helper exited (code {code:?}): {reason}")
            }
            HelperError::ReadyTimeout(timeout) => {
                write!(f, "helper did not become ready within {timeout:?}")
            }
            HelperError::Control(message) => write!(f, "helper control channel failed: {message}"),
            HelperError::Protocol(message) => write!(f, "helper protocol error: {message}"),
            HelperError::Timeout(timeout) => {
                write!(f, "helper did not answer within {timeout:?}")
            }
        }
    }
}

pub struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
    pending: VecDeque<Value>,
    pub pid: i32,
    pub boot_id: String,
    pub guest_ip: String,
    pub ssh_port: u16,
    pub started_at: String,
    pub state: String,
    pub paused: bool,
    log_path: PathBuf,
    control_dir: PathBuf,
}

impl Helper {
    pub fn launch(spec: &HelperSpec) -> Result<Self, HelperError> {
        let log = fs::File::create(&spec.log_path)
            .map_err(|error| HelperError::Spawn(format!("{}: {error}", spec.log_path.display())))?;
        let mut command = Command::new(&spec.program);
        command
            .arg("serve")
            .arg("--image-dir")
            .arg(&spec.image_dir)
            .arg("--state-dir")
            .arg(&spec.state_dir)
            .arg("--name")
            .arg(&spec.name)
            .arg("--cpus")
            .arg(spec.cpus.to_string())
            .arg("--memory-mb")
            .arg(spec.memory_mb.to_string())
            .arg("--mac")
            .arg(&spec.mac)
            .arg("--control-stdin")
            .arg("--shutdown-timeout")
            .arg(spec.shutdown_timeout.to_string());
        if let Some(repo) = &spec.repo {
            command.arg("--repo").arg(repo);
            if spec.repo_ro {
                command.arg("--repo-ro");
            }
        } else {
            command.arg("--no-repo");
        }
        if let Some(mode) = &spec.mode {
            command.arg("--mode").arg(mode);
        }
        if let Some(disk) = &spec.extra_disk {
            command.arg("--extra-disk").arg(disk);
        }
        if spec.egress_off {
            command.arg("--egress").arg("off");
        }
        if let Some((width, height)) = spec.display {
            command.arg("--display").arg(format!("{width}x{height}"));
        }
        Self::spawn(
            command,
            log,
            &spec.program,
            &spec.log_path,
            &spec.control_dir,
        )
    }

    /// Start the helper in its target mode for a peer target (MP contract
    /// item 4): no image directory, no repository, no control directory,
    /// no network; the clone as its one disk, a display, a keyboard and a
    /// pointer. Its "ready" event says the machine has started.
    pub fn launch_target(
        program: &Path,
        spec: &crate::target::peer::PeerSpec,
        net: Option<std::os::fd::OwnedFd>,
    ) -> Result<Self, HelperError> {
        let log = fs::File::create(&spec.log)
            .map_err(|error| HelperError::Spawn(format!("{}: {error}", spec.log.display())))?;
        let mut command = Command::new(program);
        command
            .arg("serve")
            .arg("--mode")
            .arg("target")
            .arg("--state-dir")
            .arg(&spec.dir)
            .arg("--name")
            .arg(&spec.name)
            .arg("--disk")
            .arg(&spec.disk)
            .arg("--cpus")
            .arg(spec.cpus.to_string())
            .arg("--memory-mb")
            .arg(spec.memory_mb.to_string())
            .arg("--display")
            .arg(format!("{}x{}", spec.display.0, spec.display.1))
            .arg("--control-stdin");
        if let Some(net) = &net {
            // The card's other end is the helper's descriptor 3 (MP
            // contract item 10).
            use std::os::fd::AsRawFd;
            use std::os::unix::process::CommandExt;
            command
                .arg("--net-fd")
                .arg(NET_FD.to_string())
                .arg("--mac")
                .arg(crate::target::peer::net::GUEST_MAC);
            let raw = net.as_raw_fd();
            // SAFETY: only `dup2` and `fcntl` run between fork and exec,
            // both async-signal-safe; `raw` stays open until the spawn has
            // returned (`net` is dropped after it).
            unsafe {
                command.pre_exec(move || {
                    let result = if raw == NET_FD {
                        // Already in place: only let it through the exec.
                        libc::fcntl(raw, libc::F_SETFD, 0)
                    } else {
                        libc::dup2(raw, NET_FD)
                    };
                    if result < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let helper = Self::spawn(command, log, program, &spec.log, &spec.dir);
        drop(net);
        helper
    }

    fn spawn(
        mut command: Command,
        log: fs::File,
        program: &Path,
        log_path: &Path,
        control_dir: &Path,
    ) -> Result<Self, HelperError> {
        let log_err = log
            .try_clone()
            .map_err(|error| HelperError::Spawn(error.to_string()))?;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log_err));
        let mut child = command
            .spawn()
            .map_err(|error| HelperError::Spawn(format!("{}: {error}", program.display())))?;
        let _ = log.sync_all();
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| HelperError::Spawn("helper stdout was not captured".to_string()))?;
        let (sender, receiver): (Sender<Value>, Receiver<Value>) = mpsc::channel();
        thread::Builder::new()
            .name("sysemble-helper-reader".to_string())
            .spawn(move || read_lines(stdout, sender))
            .map_err(|error| HelperError::Spawn(error.to_string()))?;
        let pid = child.id() as i32;
        Ok(Self {
            child,
            stdin,
            lines: receiver,
            pending: VecDeque::new(),
            pid,
            boot_id: String::new(),
            guest_ip: String::new(),
            ssh_port: 22,
            started_at: String::new(),
            state: "starting".to_string(),
            paused: false,
            log_path: log_path.to_path_buf(),
            control_dir: control_dir.to_path_buf(),
        })
    }

    pub fn wait_ready(&mut self, timeout: Duration) -> Result<HelperReady, HelperError> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(failure) = self.failed_marker() {
                return Err(HelperError::Exited {
                    code: self
                        .child
                        .try_wait()
                        .ok()
                        .flatten()
                        .and_then(|status| status.code()),
                    reason: failure,
                });
            }
            if let Some(status) = self
                .child
                .try_wait()
                .map_err(|error| HelperError::Protocol(error.to_string()))?
            {
                return Err(HelperError::Exited {
                    code: status.code(),
                    reason: self.failure_reason("helper exited before ready"),
                });
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(HelperError::ReadyTimeout(timeout));
            }
            match self
                .lines
                .recv_timeout((deadline - now).min(Duration::from_millis(50)))
            {
                Ok(value) => {
                    if let Some(ready) = self.absorb(value) {
                        return Ok(ready);
                    }
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    // The helper closed its stdout; its exit follows a moment
                    // later, so wait briefly instead of sampling once.
                    let code = crate::exec::status_after_output_ended(
                        &mut self.child,
                        crate::exec::EXIT_AFTER_OUTPUT_GRACE,
                    )
                    .and_then(|status| status.code());
                    return Err(HelperError::Exited {
                        code,
                        reason: self.failure_reason("helper closed its stdout before ready"),
                    });
                }
            }
        }
    }

    /// Ask the helper something with more to it than a command's name, and
    /// give its whole answer: one question, one answer (design 0024 §3).
    /// `question` must carry `cmd`. An answer that is not `ok` is an error
    /// with what the helper said.
    pub fn ask(&mut self, question: &Value, timeout: Duration) -> Result<Value, HelperError> {
        let command = question
            .get("cmd")
            .and_then(Value::as_str)
            .ok_or_else(|| HelperError::Control("a question without `cmd`".to_string()))?
            .to_string();
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| HelperError::Control("stdin is closed".to_string()))?;
        writeln!(stdin, "{question}")
            .and_then(|_| stdin.flush())
            .map_err(|error| HelperError::Control(error.to_string()))?;
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(HelperError::Timeout(timeout));
            }
            match self
                .lines
                .recv_timeout((deadline - now).min(Duration::from_millis(50)))
            {
                Ok(value) => {
                    if value.get("cmd").and_then(Value::as_str) == Some(command.as_str()) {
                        if value.get("ok").and_then(Value::as_bool) == Some(true) {
                            return Ok(value);
                        }
                        return Err(HelperError::Control(
                            value
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("helper rejected the command")
                                .to_string(),
                        ));
                    }
                    self.remember(value);
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(HelperError::Control("helper closed its stdout".to_string()))
                }
            }
        }
    }

    /// [`ask`](Self::ask), with an answer that is not `ok` handed back as
    /// it is: the caller reads what kind of refusal it was.
    pub fn ask_raw(&mut self, question: &Value, timeout: Duration) -> Result<Value, HelperError> {
        let command = question
            .get("cmd")
            .and_then(Value::as_str)
            .ok_or_else(|| HelperError::Control("a question without `cmd`".to_string()))?
            .to_string();
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| HelperError::Control("stdin is closed".to_string()))?;
        writeln!(stdin, "{question}")
            .and_then(|_| stdin.flush())
            .map_err(|error| HelperError::Control(error.to_string()))?;
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(HelperError::Timeout(timeout));
            }
            match self
                .lines
                .recv_timeout((deadline - now).min(Duration::from_millis(50)))
            {
                Ok(value) => {
                    if value.get("cmd").and_then(Value::as_str) == Some(command.as_str()) {
                        return Ok(value);
                    }
                    self.remember(value);
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(HelperError::Control("helper closed its stdout".to_string()))
                }
            }
        }
    }

    pub fn send(&mut self, command: &str, timeout: Duration) -> Result<HelperReply, HelperError> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| HelperError::Control("stdin is closed".to_string()))?;
        writeln!(stdin, "{{\"cmd\":\"{command}\"}}")
            .and_then(|_| stdin.flush())
            .map_err(|error| HelperError::Control(error.to_string()))?;
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(HelperError::Timeout(timeout));
            }
            match self
                .lines
                .recv_timeout((deadline - now).min(Duration::from_millis(50)))
            {
                Ok(value) => {
                    if value.get("cmd").and_then(Value::as_str) == Some(command) {
                        if value.get("ok").and_then(Value::as_bool) == Some(true) {
                            let reply = HelperReply {
                                state: value
                                    .get("state")
                                    .and_then(Value::as_str)
                                    .unwrap_or(&self.state)
                                    .to_string(),
                                paused: value
                                    .get("paused")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(self.paused),
                                ready: value.get("ready").and_then(Value::as_bool).unwrap_or(true),
                                ms: value.get("ms").and_then(Value::as_u64).unwrap_or(0),
                            };
                            self.state = reply.state.clone();
                            self.paused = reply.paused;
                            return Ok(reply);
                        }
                        return Err(HelperError::Control(
                            value
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("helper rejected the command")
                                .to_string(),
                        ));
                    }
                    self.remember(value);
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(HelperError::Control("helper closed its stdout".to_string()))
                }
            }
        }
    }

    /// Stop gracefully; force-kill after the helper's shutdown timeout + 2s.
    pub fn stop(&mut self, shutdown_timeout: u64) -> bool {
        let _ = self.send("stop", Duration::from_secs(2));
        let deadline = Instant::now() + Duration::from_secs(shutdown_timeout + 2);
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return status.code() == Some(0),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                _ => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        false
    }

    /// Terminate a helper that no longer has a control channel (recovery).
    pub fn terminate(&mut self) {
        let _ = sysemble_env::terminate(self.pid);
        if !sysemble_env::wait_gone(self.pid, Duration::from_secs(10)) {
            let _ = sysemble_env::force_stop(self.pid);
            let _ = sysemble_env::wait_gone(self.pid, Duration::from_secs(2));
        }
        let _ = self.child.wait();
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn close_control(&mut self) {
        self.stdin.take();
    }

    pub fn log_tail(&self) -> String {
        fs::read_to_string(&self.log_path)
            .unwrap_or_default()
            .lines()
            .rev()
            .take(20)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn failed_marker(&self) -> Option<String> {
        fs::read_to_string(self.control_dir.join("failed"))
            .ok()
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    }

    fn failure_reason(&self, prefix: &str) -> String {
        let failed = self.failed_marker().unwrap_or_else(|| self.log_tail());
        if failed.trim().is_empty() {
            prefix.to_string()
        } else {
            format!("{prefix}: {}", failed.trim())
        }
    }

    fn absorb(&mut self, value: Value) -> Option<HelperReady> {
        let event = value.get("event").and_then(Value::as_str);
        if event == Some("ready") {
            self.state = value
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("running")
                .to_string();
            self.boot_id = value
                .get("boot_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            self.guest_ip = value
                .get("guest_ip")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            self.ssh_port = value.get("ssh_port").and_then(Value::as_u64).unwrap_or(22) as u16;
            self.started_at = value
                .get("started_at")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            return Some(HelperReady {
                pid: self.pid,
                boot_id: self.boot_id.clone(),
                guest_ip: self.guest_ip.clone(),
                ssh_port: self.ssh_port,
                started_at: self.started_at.clone(),
                state: self.state.clone(),
                warnings: value
                    .get("warnings")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
            });
        }
        if event == Some("teardown") {
            self.state = "stopped".to_string();
        }
        self.remember(value);
        None
    }

    fn remember(&mut self, value: Value) {
        self.pending.push_back(value);
        while self.pending.len() > 64 {
            self.pending.pop_front();
        }
    }
}

/// The helpers of peer targets (design 0025): the real `sysemble-vm`.
pub struct HelperPeerHost {
    pub program: PathBuf,
}

/// The helper's descriptor for its network card's other end.
const NET_FD: i32 = 3;

impl crate::target::peer::PeerHost for HelperPeerHost {
    fn launch(
        &self,
        spec: &crate::target::peer::PeerSpec,
        net: Option<std::os::fd::OwnedFd>,
    ) -> Result<Box<dyn crate::target::peer::PeerProcess>, String> {
        Helper::launch_target(&self.program, spec, net)
            .map(|helper| Box::new(helper) as Box<dyn crate::target::peer::PeerProcess>)
            .map_err(|error| error.to_string())
    }
}

impl crate::target::peer::PeerProcess for Helper {
    fn wait_started(&mut self, timeout: Duration) -> Result<String, String> {
        self.wait_ready(timeout)
            .map(|ready| ready.started_at)
            .map_err(|error| {
                // What the helper said was wrong, rather than the end of its
                // log: a usage error is followed by the whole usage text.
                let said: Vec<String> = fs::read_to_string(&self.log_path)
                    .unwrap_or_default()
                    .lines()
                    .filter(|line| line.starts_with("sysemble-vm: error:"))
                    .map(str::to_string)
                    .collect();
                match (&error, said.is_empty()) {
                    (HelperError::Exited { code, .. }, false) => {
                        format!("helper exited (code {code:?}): {}", said.join("; "))
                    }
                    _ => error.to_string(),
                }
            })
    }

    fn ask(
        &mut self,
        question: &Value,
        timeout: Duration,
    ) -> Result<Value, Result<crate::target::peer::Refused, String>> {
        let answer = self
            .ask_raw(question, timeout)
            .map_err(|error| Err(error.to_string()))?;
        if answer.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(answer);
        }
        Err(Ok(crate::target::peer::Refused {
            message: answer
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("the helper refused")
                .to_string(),
            kind: answer
                .get("kind")
                .and_then(Value::as_str)
                .map(str::to_string),
        }))
    }

    fn exited(&mut self) -> Option<Option<i32>> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.code()),
            Ok(None) => None,
            // It cannot be asked: as good as gone.
            Err(_) => Some(None),
        }
    }

    fn stop(&mut self) -> Option<i32> {
        // A target's helper cuts the power when told to stop: there is no
        // shutdown to wait for, only the helper's own end.
        let _ = self.send("stop", Duration::from_secs(2));
        self.close_control();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return status.code(),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                _ => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        None
    }

    fn pid(&self) -> u32 {
        self.pid as u32
    }

    fn log_tail(&self) -> String {
        Helper::log_tail(self)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if self.is_running() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn read_lines(stdout: std::process::ChildStdout, sender: Sender<Value>) {
    let reader = BufReader::new(stdout);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(line) {
            if sender.send(value).is_err() {
                break;
            }
        }
    }
}

/// Locate the real helper, unless a path is configured explicitly.
pub fn default_helper_program(explicit: Option<&Path>) -> PathBuf {
    default_helper_program_with_origin(explicit).0
}

/// Resolve the default helper and report whether the development override
/// (`SYSEMBLE_VM_HELPER`) supplied it. This is the only place the runtime reads
/// that variable; the CLI and doctor call this function instead.
pub fn default_helper_program_with_origin(explicit: Option<&Path>) -> (PathBuf, bool) {
    if let Some(path) = explicit {
        return (path.to_path_buf(), false);
    }
    let executable = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("sysemble"));
    helper_for_executable(&executable)
}

/// Resolve the helper around a specific (already symlink-resolved) executable.
/// The CLI doctor uses this for its own bundle; the development override still
/// wins and is reported.
pub fn helper_for_executable(executable: &Path) -> (PathBuf, bool) {
    if let Some(path) = std::env::var_os("SYSEMBLE_VM_HELPER") {
        return (PathBuf::from(path), true);
    }
    let program = sysemble_env::resolve_helper(None, executable)
        .unwrap_or_else(|_| PathBuf::from("sysemble-vm"));
    (program, false)
}
