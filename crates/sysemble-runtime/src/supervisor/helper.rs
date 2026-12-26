//! The helper process and its K5 control channel.

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_api::Lang;

use super::save::SaveSupport;
use super::window::{WindowKey, WindowLedger, WindowReader, WindowSeat};
use super::window_receipts::{WindowGone, WindowReceipts, WindowWaiter};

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
    /// The machine's place in the window ledger; `None` for a helper that
    /// can have no window.
    pub window: Option<WindowSeat>,
    /// Sound output (design 0029); only beside a display, never for a runner.
    pub sound: bool,
}

#[derive(Debug, Clone)]
pub struct HelperReady {
    pub pid: i32,
    pub boot_id: String,
    pub guest_ip: String,
    pub ssh_port: u16,
    /// The socket file that leads to that port, where the host cannot connect
    /// to the address itself. Only the Linux helper has one.
    pub ssh_socket: Option<String>,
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

/// What a `window` command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction<'a> {
    Open {
        /// `None` leaves an open window as it is.
        fullscreen: Option<bool>,
        title: &'a str,
        lang: Lang,
    },
    Close,
}

/// On whose account a `window` command is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCause {
    /// A request of the user's.
    App,
    /// The runtime itself.
    System,
}

/// The `window` command as the helper reads it. `id` comes from the window
/// ledger.
pub fn window_question(id: u64, action: WindowAction<'_>, cause: WindowCause) -> Value {
    let mut question = json!({
        "cmd": "window",
        "id": id,
        "cause": match cause {
            WindowCause::App => "app",
            WindowCause::System => "system",
        },
    });
    match action {
        WindowAction::Open {
            fullscreen,
            title,
            lang,
        } => {
            question["action"] = json!("open");
            if let Some(fullscreen) = fullscreen {
                question["fullscreen"] = json!(fullscreen);
            }
            question["title"] = json!(title);
            question["lang"] = json!(lang.as_str());
        }
        WindowAction::Close => question["action"] = json!("close"),
    }
    question
}

/// Whether `line` is a receipt of a `window` command.
fn is_window_receipt(line: &Value) -> bool {
    line.get("cmd").and_then(Value::as_str) == Some("window")
}

pub struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
    pending: VecDeque<Value>,
    /// Where the reader hands the receipts of `window` commands; they never
    /// come through `lines`.
    window_receipts: Arc<WindowReceipts>,
    /// Set once the helper's output has ended: the helper has gone.
    gone: Arc<AtomicBool>,
    pub pid: i32,
    pub boot_id: String,
    pub guest_ip: String,
    pub ssh_port: u16,
    pub started_at: String,
    pub state: String,
    pub paused: bool,
    /// Whether its machine can be kept with its memory, as it said when it
    /// was ready.
    pub save_support: SaveSupport,
    log_path: PathBuf,
    control_dir: PathBuf,
}

impl Helper {
    /// Becomes true when this helper has gone, for somebody who holds
    /// nothing of the helper's (a port forward).
    pub fn gone(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.gone)
    }

    /// How long a `window` command may take to be answered.
    pub const WINDOW_TIMEOUT: Duration = Duration::from_secs(10);

    pub fn launch(spec: &HelperSpec) -> Result<Self, HelperError> {
        Self::launch_with(spec, None, None)
    }

    /// [`launch`](Self::launch), with the machine's one network card
    /// attached to `net`, whose other end the runtime holds, instead of the
    /// host's network (MC contract item 3).
    pub fn launch_on(spec: &HelperSpec, net: std::os::fd::OwnedFd) -> Result<Self, HelperError> {
        Self::launch_with(spec, Some(net), None)
    }

    /// [`launch`](Self::launch), the machine going on from the memory in
    /// `memory` instead of booting (design 0028 §5).
    pub fn launch_from(spec: &HelperSpec, memory: Option<&Path>) -> Result<Self, HelperError> {
        Self::launch_with(spec, None, memory)
    }

    fn launch_with(
        spec: &HelperSpec,
        net: Option<std::os::fd::OwnedFd>,
        memory: Option<&Path>,
    ) -> Result<Self, HelperError> {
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
            if spec.sound {
                command.arg("--sound");
            }
            draw_with(&mut command, spec.window.as_ref());
        }
        if let Some(net) = &net {
            hand_over(&mut command, net);
        }
        if let Some(memory) = memory {
            command.arg("--restore").arg(memory);
        }
        let helper = Self::spawn(
            command,
            log,
            &spec.program,
            &spec.log_path,
            &spec.control_dir,
            spec.window.clone(),
        );
        drop(net);
        helper
    }

    /// End the helper at once, its machine with it: a power cut. Nothing is
    /// asked of it first.
    pub fn cut(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Start the helper in its target mode for a peer target (MP contract
    /// item 4): no image directory, no repository, no control directory,
    /// no network; the clone as its one disk, a display, a keyboard and a
    /// pointer. Its "ready" event says the machine has started. `window` is
    /// the target's place in the window ledger.
    pub fn launch_target(
        program: &Path,
        spec: &crate::target::peer::PeerSpec,
        net: Option<std::os::fd::OwnedFd>,
        window: Option<WindowSeat>,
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
        draw_with(&mut command, window.as_ref());
        command.args(crate::target::peer::devices::helper_args(
            net.as_ref()
                .map(|_| (NET_FD, crate::target::peer::net::GUEST_MAC)),
            &spec.devices,
        ));
        if let Some(memory) = &spec.restore {
            command.arg("--restore").arg(memory);
        }
        for (option, path) in storage_options(spec) {
            command.arg(option).arg(path);
        }
        if let Some(net) = &net {
            // The card's other end is the helper's descriptor 3 (MP
            // contract item 10).
            pass_on(&mut command, net);
        }
        let helper = Self::spawn(command, log, program, &spec.log, &spec.dir, window);
        drop(net);
        helper
    }

    fn spawn(
        mut command: Command,
        log: fs::File,
        program: &Path,
        log_path: &Path,
        control_dir: &Path,
        window: Option<WindowSeat>,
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
        let window_receipts = Arc::new(WindowReceipts::default());
        let window = window.map(WindowReader::new);
        let gone = Arc::new(AtomicBool::new(false));
        thread::Builder::new()
            .name("sysemble-helper-reader".to_string())
            .spawn({
                let window_receipts = Arc::clone(&window_receipts);
                let gone = Arc::clone(&gone);
                move || {
                    read_lines(stdout, sender, &window_receipts, window);
                    gone.store(true, Ordering::SeqCst);
                }
            })
            .map_err(|error| HelperError::Spawn(error.to_string()))?;
        let pid = child.id() as i32;
        Ok(Self {
            child,
            stdin,
            lines: receiver,
            pending: VecDeque::new(),
            window_receipts,
            gone,
            pid,
            boot_id: String::new(),
            guest_ip: String::new(),
            ssh_port: 22,
            started_at: String::new(),
            state: "starting".to_string(),
            paused: false,
            save_support: SaveSupport::default(),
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

    /// Send a `window` command. Its receipt comes to the waiter, not to this
    /// helper's holder: let go of the helper before waiting, so that others
    /// can ask it things meanwhile.
    pub fn send_window(
        &mut self,
        id: u64,
        action: WindowAction<'_>,
        cause: WindowCause,
    ) -> Result<WindowWaiter, WindowGone> {
        let stdin = self.stdin.as_mut().ok_or(WindowGone)?;
        let waiter = self.window_receipts.expect(id)?;
        writeln!(stdin, "{}", window_question(id, action, cause))
            .and_then(|_| stdin.flush())
            .map_err(|_| WindowGone)?;
        Ok(waiter)
    }

    /// [`ask`](Self::ask), with an answer that is not `ok` handed back as
    /// it is: the caller reads what kind of refusal it was. Not for `window`
    /// commands; see [`send_window`](Self::send_window).
    pub fn ask_raw(&mut self, question: &Value, timeout: Duration) -> Result<Value, HelperError> {
        let command = question
            .get("cmd")
            .and_then(Value::as_str)
            .ok_or_else(|| HelperError::Control("a question without `cmd`".to_string()))?;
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
                    if value.get("cmd").and_then(Value::as_str) == Some(command) {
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
            self.save_support = SaveSupport::read(&value);
            return Some(HelperReady {
                pid: self.pid,
                boot_id: self.boot_id.clone(),
                guest_ip: self.guest_ip.clone(),
                ssh_port: self.ssh_port,
                ssh_socket: value
                    .get("ssh_socket")
                    .and_then(Value::as_str)
                    .map(str::to_string),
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

/// The disks beside the main one, as the helper's options (design 0031 §7).
fn storage_options(
    spec: &crate::target::peer::PeerSpec,
) -> impl Iterator<Item = (&'static str, &Path)> {
    use crate::target::peer::PeerDiskKind;
    let disc = spec.disc.iter().map(|path| ("--disc", path.as_path()));
    disc.chain(spec.extras.iter().map(|disk| {
        let option = match disk.kind {
            PeerDiskKind::Data => "--data-disk",
            PeerDiskKind::Removable { readonly: false } => "--usb-disk",
            PeerDiskKind::Removable { readonly: true } => "--usb-disk-ro",
        };
        (option, disk.path.as_path())
    }))
}

/// Name the program that draws the machine's window, if there is one.
fn draw_with(command: &mut Command, window: Option<&WindowSeat>) {
    if let Some(program) = window.and_then(|seat| seat.program.as_ref()) {
        command.arg("--window-program").arg(program);
    }
}

/// The helpers of peer targets (design 0025): the real `sysemble-vm`.
pub struct HelperPeerHost {
    pub program: PathBuf,
    /// Where the windows of the targets that have a key are kept.
    pub windows: Arc<WindowLedger>,
    /// What draws those windows, where the helper does not.
    pub window_program: Option<PathBuf>,
}

impl HelperPeerHost {
    /// The place of `spec`'s target in the window ledger, if it has a key.
    fn seat(&self, spec: &crate::target::peer::PeerSpec) -> Option<WindowSeat> {
        spec.window.clone().map(|key: WindowKey| WindowSeat {
            ledger: Arc::clone(&self.windows),
            key,
            baseline: spec.display,
            program: self.window_program.clone(),
        })
    }
}

/// The helper's descriptor for its network card's other end.
const NET_FD: i32 = 3;

/// Give `command` the machine's end of its network card as descriptor
/// [`NET_FD`], and say so. `net` must stay open until the command has been
/// spawned.
fn hand_over(command: &mut Command, net: &std::os::fd::OwnedFd) {
    command.arg("--net-fd").arg(NET_FD.to_string());
    pass_on(command, net);
}

/// [`hand_over`] for a command that has the argument already.
fn pass_on(command: &mut Command, net: &std::os::fd::OwnedFd) {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    let raw = net.as_raw_fd();
    // SAFETY: only `dup2` and `fcntl` run between fork and exec, both
    // async-signal-safe; the caller keeps `raw` open until the spawn has
    // returned.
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

impl crate::target::peer::PeerHost for HelperPeerHost {
    fn launch(
        &self,
        spec: &crate::target::peer::PeerSpec,
        net: Option<std::os::fd::OwnedFd>,
    ) -> Result<Box<dyn crate::target::peer::PeerProcess>, String> {
        Helper::launch_target(&self.program, spec, net, self.seat(spec))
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

    fn send_window(
        &mut self,
        id: u64,
        action: WindowAction<'_>,
        cause: WindowCause,
    ) -> Result<WindowWaiter, WindowGone> {
        Helper::send_window(self, id, action, cause)
    }

    fn save_support(&self) -> SaveSupport {
        self.save_support.clone()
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

/// Read a helper's output to its end. The window ledger takes each line
/// first; only then does the request that waits for it get it: the receipt
/// of a `window` command by its `id`, everything else through the channel.
fn read_lines(
    stdout: std::process::ChildStdout,
    sender: Sender<Value>,
    window_receipts: &WindowReceipts,
    mut window: Option<WindowReader>,
) {
    let reader = BufReader::new(stdout);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(line) {
            if let Some(window) = &mut window {
                window.line(&value);
            }
            if is_window_receipt(&value) {
                window_receipts.deliver(value);
                continue;
            }
            // Nobody listens any more. The ledger still wants what the
            // helper says on its way out.
            if sender.send(value).is_err() && window.is_none() {
                break;
            }
        }
    }
    // The generation is retired before anyone is told of the end.
    drop(window);
    window_receipts.end();
    drop(sender);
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

#[cfg(test)]
mod tests {
    use super::super::window::{WindowGate, WindowRequest};
    use super::super::window_receipts::NoReceipt;
    use super::*;
    use crate::oplog::OplogEntry;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    const WAIT: Duration = Duration::from_secs(10);

    /// A directory of its own, removed at the end.
    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "sysemble-window-helper-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/window-helper.sh")
    }

    fn seat(ledger: &Arc<WindowLedger>) -> WindowSeat {
        WindowSeat {
            ledger: Arc::clone(ledger),
            key: WindowKey::workspace("dev"),
            baseline: (1280, 800),
            program: None,
        }
    }

    fn launch(dir: &Dir, window: Option<WindowSeat>) -> Helper {
        let mut helper = Helper::launch(&HelperSpec {
            program: fixture(),
            image_dir: dir.0.clone(),
            state_dir: dir.0.clone(),
            control_dir: dir.0.clone(),
            name: "dev".to_string(),
            cpus: 1,
            memory_mb: 512,
            mac: "02:00:00:00:00:01".to_string(),
            repo: None,
            repo_ro: false,
            mode: None,
            extra_disk: None,
            egress_off: false,
            shutdown_timeout: 1,
            log_path: dir.0.join("helper.log"),
            display: Some((1280, 800)),
            window,
            sound: false,
        })
        .unwrap();
        helper.wait_ready(WAIT).unwrap();
        helper
    }

    fn open(title: &str) -> WindowAction<'_> {
        WindowAction::Open {
            fullscreen: None,
            title,
            lang: Lang::En,
        }
    }

    /// Send a `window` command and wait for its receipt.
    fn window(
        helper: &mut Helper,
        id: u64,
        action: WindowAction<'_>,
        timeout: Duration,
    ) -> Result<Value, NoReceipt> {
        helper
            .send_window(id, action, WindowCause::App)
            .expect("the helper runs")
            .wait(timeout)
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn window_receipts_left(helper: &Helper) -> usize {
        helper
            .pending
            .iter()
            .cloned()
            .chain(helper.lines.try_iter())
            .filter(is_window_receipt)
            .count()
    }

    #[test]
    fn a_window_command_is_written_as_the_contract_says() {
        assert_eq!(
            window_question(
                3,
                WindowAction::Open {
                    fullscreen: Some(false),
                    title: "dev / t1",
                    lang: Lang::Zh
                },
                WindowCause::App
            ),
            json!({"cmd": "window", "id": 3, "action": "open", "fullscreen": false,
                "cause": "app", "title": "dev / t1", "lang": "zh"})
        );
        assert_eq!(
            window_question(1, open("dev"), WindowCause::App),
            json!({"cmd": "window", "id": 1, "action": "open",
                "cause": "app", "title": "dev", "lang": "en"})
        );
        assert_eq!(
            window_question(4, WindowAction::Close, WindowCause::System),
            json!({"cmd": "window", "id": 4, "action": "close", "cause": "system"})
        );
    }

    #[test]
    fn a_receipt_with_another_id_is_neither_returned_nor_kept() {
        let dir = Dir::new();
        let ledger = WindowLedger::new();
        let mut helper = launch(&dir, Some(seat(&ledger)));
        // The helper answers with receipt 999 first, then with this one's.
        let receipt = window(&mut helper, 7, open("stray"), WAIT).unwrap();
        assert_eq!((&receipt["id"], &receipt["ok"]), (&json!(7), &json!(true)));
        assert_eq!(window_receipts_left(&helper), 0);
        // Another request is not given one either.
        let (sender, lines) = mpsc::channel();
        helper.lines = lines;
        let mut reader = Command::new("echo")
            .arg(r#"{"cmd":"window","id":8}"#)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        read_lines(
            reader.stdout.take().unwrap(),
            sender,
            &helper.window_receipts,
            None,
        );
        reader.wait().unwrap();
        assert_eq!(window_receipts_left(&helper), 0);
    }

    #[test]
    fn an_event_before_the_receipt_is_in_the_ledger_when_the_command_returns() {
        let dir = Dir::new();
        let ledger = WindowLedger::new();
        let key = WindowKey::workspace("dev");
        let mut helper = launch(&dir, Some(seat(&ledger)));
        let started = ledger.snapshot(&key).unwrap();
        assert_eq!((started.state.seq, started.state.open), (0, false));
        assert_eq!(started.boot_id, helper.boot_id);
        assert_eq!(ledger.baseline(&key), Some((1280, 800)));

        let id = ledger
            .begin(&key, WindowRequest::Open(Lang::En), Duration::ZERO)
            .unwrap();
        // The event was caused by the user, so that it leaves a record.
        window(&mut helper, id, open("by-user"), WAIT).unwrap();
        assert!(ledger.snapshot(&key).unwrap().state.open);
        assert_eq!(ledger.gate(&key), WindowGate::Open);
        assert_eq!(ledger.last_record(), 1);
    }

    #[test]
    fn a_refusal_is_handed_back_as_it_is() {
        let dir = Dir::new();
        let ledger = WindowLedger::new();
        let key = WindowKey::workspace("dev");
        let mut helper = launch(&dir, Some(seat(&ledger)));
        let id = ledger
            .begin(&key, WindowRequest::Open(Lang::En), Duration::ZERO)
            .unwrap();
        let receipt = window(&mut helper, id, open("refuse"), WAIT).unwrap();
        assert_eq!(receipt["ok"], false);
        assert_eq!(receipt["error"], "no screen");
        assert_eq!(ledger.gate(&key), WindowGate::Closed);
    }

    #[test]
    fn a_late_receipt_settles_the_gate_with_no_request_and_is_kept_nowhere() {
        let dir = Dir::new();
        let ledger = WindowLedger::new();
        let key = WindowKey::workspace("dev");
        let mut helper = launch(&dir, Some(seat(&ledger)));
        let id = ledger
            .begin(&key, WindowRequest::Open(Lang::En), Duration::ZERO)
            .unwrap();
        // The receipt comes only when the file is there.
        let timeout = Duration::from_millis(100);
        let error = window(&mut helper, id, open("late"), timeout).unwrap_err();
        assert_eq!(error, NoReceipt::Timeout(timeout));
        assert_eq!(ledger.gate(&key), WindowGate::Pending);
        fs::write(dir.0.join("answer-now"), "").unwrap();
        until("the late receipt opens the gate", || {
            ledger.gate(&key) == WindowGate::Open
        });
        // The channel still works, and nothing of the receipt is left in it.
        assert_eq!(helper.send("status", WAIT).unwrap().state, "running");
        assert_eq!(window_receipts_left(&helper), 0);
        let id = ledger
            .begin(&key, WindowRequest::Close, Duration::ZERO)
            .unwrap();
        let receipt = window(&mut helper, id, WindowAction::Close, WAIT).unwrap();
        assert_eq!(receipt["id"], id);
        assert_eq!(ledger.gate(&key), WindowGate::Closed);
    }

    #[test]
    fn a_wait_for_a_receipt_ends_with_the_helper() {
        let dir = Dir::new();
        let ledger = WindowLedger::new();
        let key = WindowKey::workspace("dev");
        let mut helper = launch(&dir, Some(seat(&ledger)));
        let id = ledger
            .begin(&key, WindowRequest::Open(Lang::En), Duration::ZERO)
            .unwrap();
        let waiter = helper
            .send_window(id, open("leave"), WindowCause::App)
            .unwrap();
        assert_eq!(waiter.wait(WAIT), Err(NoReceipt::Gone));
        // The ledger knew before the waiter was told.
        assert_eq!(ledger.snapshot(&key), None);
        assert_eq!(ledger.gate(&key), WindowGate::Closed);
        assert_eq!(
            helper
                .send_window(id + 1, WindowAction::Close, WindowCause::App)
                .err(),
            Some(WindowGone)
        );
    }

    #[test]
    fn what_a_helper_says_on_its_way_out_is_recorded_after_it_was_dropped() {
        let dir = Dir::new();
        let ledger = WindowLedger::new();
        let records: Arc<Mutex<Vec<OplogEntry>>> = Arc::default();
        ledger.attach_history({
            let records = Arc::clone(&records);
            move |entry| {
                records.lock().unwrap().push(entry);
                Ok(())
            }
        });
        let key = WindowKey::workspace("dev");
        let mut helper = launch(&dir, Some(seat(&ledger)));
        assert!(!ledger.wait_readers(Duration::ZERO));
        // Nobody listens to the channel any more, from the first line on.
        helper.lines = mpsc::channel().1;
        writeln!(helper.stdin.as_mut().unwrap(), r#"{{"cmd":"farewell"}}"#).unwrap();
        until("the helper ends", || !helper.is_running());
        drop(helper);
        assert!(ledger.wait_readers(WAIT));
        assert_eq!(ledger.drain(WAIT), 0);
        let records = records.lock().unwrap();
        assert_eq!(records.len(), 20);
        assert!(records.iter().all(|record| record.session == "system"));
        assert_eq!(ledger.snapshot(&key), None);
    }

    #[test]
    fn a_helper_without_a_place_in_the_ledger_works_as_before() {
        let dir = Dir::new();
        let mut helper = launch(&dir, None);
        assert_eq!(helper.boot_id, "boot-1");
        assert_eq!(helper.send("status", WAIT).unwrap().state, "running");
        let answer = helper.ask(&json!({"cmd": "status"}), WAIT).unwrap();
        assert_eq!(answer["window"]["open"], false);
        let answer = helper.ask_raw(&json!({"cmd": "other"}), WAIT).unwrap();
        assert_eq!(answer["error"], "unknown command");
        assert!(helper.stop(1));
    }

    #[test]
    fn a_peer_target_is_in_the_ledger_only_when_it_has_a_key() {
        use crate::target::peer::{PeerHost, PeerSpec};
        let dir = Dir::new();
        let ledger = WindowLedger::new();
        let host = HelperPeerHost {
            program: fixture(),
            windows: Arc::clone(&ledger),
            window_program: None,
        };
        let key = WindowKey::target("dev", "t1");
        let mut spec = PeerSpec {
            dir: dir.0.clone(),
            name: "dev.t1".to_string(),
            disk: dir.0.join("disk.img"),
            cpus: 1,
            memory_mb: 512,
            display: (1280, 800),
            log: dir.0.join("helper.log"),
            network: false,
            window: None,
            devices: Default::default(),
            restore: None,
            disc: None,
            extras: Vec::new(),
        };
        let mut process = host.launch(&spec, None).unwrap();
        process.wait_started(WAIT).unwrap();
        assert!(ledger.wait_readers(Duration::ZERO), "no reader has a seat");
        assert_eq!(ledger.snapshot(&key), None);
        process.stop();

        spec.window = Some(key.clone());
        let mut process = host.launch(&spec, None).unwrap();
        process.wait_started(WAIT).unwrap();
        assert!(!ledger.snapshot(&key).unwrap().state.open);
        // The target's driver sends the command and waits for it apart.
        let id = ledger
            .begin(&key, WindowRequest::Open(Lang::En), Duration::ZERO)
            .unwrap();
        let waiter = process
            .send_window(id, open("stray"), WindowCause::App)
            .expect("the helper runs");
        let receipt = waiter.wait(WAIT).expect("the window opens");
        assert_eq!(receipt["id"], id);
        assert_eq!(ledger.gate(&key), WindowGate::Open);
        process.stop();
        until("the machine leaves the ledger", || {
            ledger.snapshot(&key).is_none()
        });
        assert_eq!(ledger.gate(&key), WindowGate::Closed);
    }
}
