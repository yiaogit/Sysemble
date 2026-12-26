//! `serve`: the life of one machine, from the checks to the teardown, over the
//! [`Launcher`] and [`Machine`](crate::machine::Machine) interfaces. The order
//! of the steps, the messages and the exit codes are `Serve.swift`'s.
//!
//! Everything happens on the calling thread, which must be the main thread:
//! the machine's processes are started from it and end with it. The one other
//! thread reads the control channel.

use std::convert::Infallible;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::net::Ipv4Addr;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::control::{self, Action, ControlChannel};
use crate::disk::{self, Origin};
use crate::error::HelperError;
use crate::machine::{LaunchPlan, Launcher, Machine, MachineState};
use crate::options::ServeOptions;
use crate::screen::{self, NoFrame};
use crate::state::{Ending, Lifecycle, Record};
use crate::window::{self, Window};

/// For the processors to stop or to run again; it takes milliseconds.
const SWITCH_TIMEOUT: Duration = Duration::from_secs(10);
/// For the machine's end once it is no longer asked but told.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a guest gets to power off after a failure. Only a teardown uses
/// `--shutdown-timeout`.
const FAILURE_GRACE: Duration = Duration::from_secs(20);
/// How often the guest's files are looked at while it boots.
const READY_TICK: Duration = Duration::from_millis(50);
/// `ready` may be seen a moment before the contents of `ip.txt`.
const ADDRESS_GRACE: Duration = Duration::from_millis(500);
/// How often a machine that is shutting down is looked at.
const STOP_TICK: Duration = Duration::from_millis(20);
/// How often a serving machine is looked at although nothing woke the loop: one
/// that announces its news needs it only for what has no descriptor.
const SERVE_TICK: Duration = Duration::from_secs(1);
const SERVE_TICK_WITHOUT_EVENTS: Duration = Duration::from_millis(200);

/// The runtime says the same about the copies it makes, and leaves it out when
/// these words are there already.
const DISK_WAS_COPIED: &str = "the file system cannot share blocks between files, so the disk was \
     copied from the image: every checkpoint takes the time and the room of a whole copy, too";

/// Returns the exit code; every failure has been reported by then.
pub fn run(options: &ServeOptions, launcher: &dyn Launcher) -> i32 {
    let input = io::stdin().as_fd().try_clone_to_owned().map(File::from);
    let host = Host {
        output: libc::STDOUT_FILENO,
        log: libc::STDERR_FILENO,
        extra_command_line: std::env::var_os("SYSEMBLE_VM_TEST_EXTRA_CMDLINE"),
        serial_input: std::env::var_os("SYSEMBLE_VM_TEST_SERIAL_INPUT"),
        prepare_disk: &disk::prepare,
        failure_grace: FAILURE_GRACE,
    };
    serve(options, launcher, input, host)
}

type PrepareDisk<'a> = &'a dyn Fn(&Path, &Path) -> Result<Origin, HelperError>;

/// What `serve` uses of the process around it. Tests bring their own.
struct Host<'a> {
    output: RawFd,
    log: RawFd,
    extra_command_line: Option<OsString>,
    serial_input: Option<OsString>,
    prepare_disk: PrepareDisk<'a>,
    failure_grace: Duration,
}

fn serve(
    options: &ServeOptions,
    launcher: &dyn Launcher,
    input: io::Result<File>,
    host: Host<'_>,
) -> i32 {
    let log = host.log;
    match Server::new(options, launcher, input, host) {
        Ok(server) => server.execute(),
        Err(error) => {
            write_log(
                log,
                &format!("sysemble-vm: error: unexpected failure: {error}"),
            );
            1
        }
    }
}

fn write_log(log: RawFd, line: &str) {
    crate::sys::write_ignoring_errors(log, format!("{line}\n").as_bytes());
}

/// Why the machine's life ends.
#[derive(Debug)]
enum End {
    /// Somebody wants it to: `stdin-eof`, `stop-command`, `sigterm`, `sigint`.
    Told(&'static str),
    Failed {
        error: HelperError,
        state: Lifecycle,
        /// Which logs explain it; their last lines go into the helper's.
        logs: Logs,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Logs {
    None,
    Serial,
    BootstrapAndSerial,
}

impl From<HelperError> for End {
    fn from(error: HelperError) -> Self {
        failed(error, Lifecycle::Failed, Logs::None)
    }
}

fn failed(error: HelperError, state: Lifecycle, logs: Logs) -> End {
    End::Failed { error, state, logs }
}

/// The runtime knows these words.
const STOPPED: &str = "the machine has stopped";

/// How the machine itself went.
struct Halt {
    graceful: bool,
    state: &'static str,
    warning: Option<String>,
}

struct Server<'a> {
    options: &'a ServeOptions,
    launcher: &'a dyn Launcher,
    host: Host<'a>,
    signals: Signals,
    control: Option<ControlChannel>,
    record: Record,
    machine: Option<Box<dyn Machine>>,
    input_ended: bool,
    stop_requested: bool,
    /// From the first step of the end on: the machine is not paused any more.
    ending: bool,
    /// `None` for a machine without a screen.
    window: Option<Window>,
}

impl<'a> Server<'a> {
    fn new(
        options: &'a ServeOptions,
        launcher: &'a dyn Launcher,
        input: io::Result<File>,
        host: Host<'a>,
    ) -> io::Result<Self> {
        // Before the first thread, which inherits what is blocked.
        let signals = Signals::watch()?;
        let control = if options.control_stdin {
            // The parent holds the other end of stdout. Once it is gone, the
            // last event must fail, not kill the helper before state.json.
            // SAFETY: ignoring a signal installs no handler.
            unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
            Some(ControlChannel::start(input?)?)
        } else {
            None
        };
        if let Some(fd) = options.net_fd {
            // It came in open for every child; only QEMU may have it.
            // SAFETY: a plain fcntl on a descriptor the options have checked.
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        Ok(Self {
            options,
            launcher,
            host,
            signals,
            control,
            record: Record::new(options.serial_log())?,
            machine: None,
            input_ended: false,
            stop_requested: false,
            ending: false,
            window: options.display.map(|size| {
                let program = options.window_program.clone();
                Window::new(size, program, options.logs_dir().join("window.log"))
            }),
        })
    }

    fn execute(mut self) -> i32 {
        let end = match self.live() {
            Ok(never) => match never {},
            Err(end) => end,
        };
        match end {
            End::Told(reason) => self.tear_down(reason),
            End::Failed { error, state, logs } => self.fail(error, state, logs),
        }
    }

    /// The whole life; it ends in one way or another.
    fn live(&mut self) -> Result<Infallible, End> {
        self.validate()?;
        self.launcher.check(self.options)?;
        self.prepare_state_directory()?;
        // Before any slow work: the runtime reads state.json to prove that a
        // recorded pid is this helper.
        self.save(Lifecycle::Starting)?;
        self.remove_stale_markers()?;
        self.go_on()?;
        let disk = self.prepare_disk()?;
        self.go_on()?;
        self.launch(disk)?;
        self.go_on()?;
        self.log(&format!(
            "vm: started; waiting up to {}s for {} / {}",
            self.options.ready_timeout.as_secs(),
            self.marker("ready").display(),
            self.marker("failed").display()
        ));
        let address = self.wait_until_ready()?;
        self.record.guest_ip = Some(address);
        self.record.ready = true;
        if let Err(error) = self.save(Lifecycle::Running) {
            return Err(HelperError::vm(error.message).into());
        }
        self.announce_ready(address);
        self.serve_until_the_end()
    }

    // ---- before the machine ------------------------------------------------

    fn validate(&self) -> Result<(), HelperError> {
        let options = self.options;
        let image = &options.image_dir;
        if !image.is_dir() {
            return Err(HelperError::paths(format!(
                "image directory not found: {}",
                image.display()
            )));
        }
        for name in ["disk.img", "vmlinuz", "initrd.img"] {
            let path = image.join(name);
            if !path.is_file() {
                return Err(HelperError::paths(format!(
                    "image is incomplete: missing regular file {} \
                     (expected disk.img, vmlinuz, initrd.img)",
                    path.display()
                )));
            }
        }
        let disk = image.join("disk.img");
        let size = std::fs::metadata(&disk).map_or(0, |found| found.len());
        if !size.is_multiple_of(512) {
            return Err(HelperError::paths(format!(
                "disk.img size {size} is not a multiple of 512 bytes: {}",
                disk.display()
            )));
        }
        if let Some(repo) = options.repo.as_ref().filter(|repo| !repo.is_dir()) {
            return Err(HelperError::paths(format!(
                "repository directory not found: {}",
                repo.display()
            )));
        }
        for (index, extra) in options.extra_disks.iter().enumerate() {
            // The path itself: a link is not a disk image.
            let found = std::fs::symlink_metadata(&extra.path);
            if !found.is_ok_and(|found| found.is_file()) {
                return Err(HelperError::paths(format!(
                    "extra disk {} is missing or not a regular file: {}",
                    index + 2,
                    extra.path.display()
                )));
            }
        }
        Ok(())
    }

    fn prepare_state_directory(&self) -> Result<(), HelperError> {
        for directory in [
            self.options.state_dir.clone(),
            self.options.control_dir(),
            self.options.logs_dir(),
        ] {
            std::fs::create_dir_all(&directory).map_err(|error| {
                HelperError::paths(format!("cannot create {}: {error}", directory.display()))
            })?;
        }
        Ok(())
    }

    fn marker(&self, name: &str) -> PathBuf {
        self.options.control_dir().join(name)
    }

    /// What an earlier boot left must never be taken for this one's. The guest
    /// can write here, so anything may have these names.
    fn remove_stale_markers(&self) -> Result<(), HelperError> {
        for name in [
            "ready",
            "failed",
            "ip.txt",
            "host_ed25519.pub",
            "bootstrap.log",
        ] {
            let path = self.marker(name);
            let removed = match std::fs::symlink_metadata(&path) {
                Ok(found) if found.is_dir() => std::fs::remove_dir_all(&path),
                Ok(_) => std::fs::remove_file(&path),
                Err(error) => Err(error),
            };
            match removed {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    return Err(HelperError::paths(format!(
                        "cannot remove stale {}: {error}",
                        path.display()
                    )));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn prepare_disk(&mut self) -> Result<PathBuf, HelperError> {
        let image = self.options.image_dir.join("disk.img");
        let disk = self.options.disk();
        let origin = (self.host.prepare_disk)(&image, &disk)?;
        let (from, to) = (image.display(), disk.display());
        if let Origin::Copied { .. } = origin {
            self.record.warnings.push(DISK_WAS_COPIED.into());
        }
        self.log(&match origin {
            Origin::Reused => format!("disk: reusing {to}"),
            Origin::Reflinked => format!("disk: reflink clone {from} -> {to}"),
            Origin::Copied { bytes } => format!(
                "disk: full copy {from} -> {to} ({} MiB written; \
                 this file system cannot share blocks)",
                bytes.div_ceil(1024 * 1024)
            ),
        });
        Ok(disk)
    }

    /// Test only (README): a fragment such as `init=/bin/sh` at the end of the
    /// kernel command line.
    fn kernel_command_line(&self) -> String {
        let mut line = self.options.kernel_command_line();
        if let Some(extra) = &self.host.extra_command_line {
            let extra = extra.to_string_lossy();
            if !extra.trim().is_empty() {
                line.push(' ');
                line.push_str(extra.trim());
            }
        }
        line
    }

    /// Test only (README): a file or FIFO with commands for the guest's
    /// console. It is not opened here: the only reader of a FIFO that goes
    /// away again takes the writer with it.
    fn serial_input(&self) -> Result<Option<PathBuf>, HelperError> {
        let Some(path) = self.host.serial_input.as_ref().map(PathBuf::from) else {
            return Ok(None);
        };
        if path.as_os_str().is_empty() || path == Path::new("/dev/null") {
            return Ok(None);
        }
        std::fs::metadata(&path).map_err(|error| {
            HelperError::paths(format!(
                "cannot open SYSEMBLE_VM_TEST_SERIAL_INPUT {}: {error}",
                path.display()
            ))
        })?;
        self.log(&format!("serial: test input from {}", path.display()));
        Ok(Some(path))
    }

    fn launch(&mut self, disk: PathBuf) -> Result<(), End> {
        let options = self.options;
        let serial_log = options.serial_log();
        // What an earlier boot printed must not explain this one's failure.
        File::create(&serial_log).map_err(|error| {
            HelperError::paths(format!(
                "cannot truncate serial log {}: {error}",
                serial_log.display()
            ))
        })?;
        let plan = LaunchPlan {
            options,
            disk,
            kernel_command_line: self.kernel_command_line(),
            serial_input: self.serial_input()?,
        };
        self.log(&self.describe());
        match self.launcher.launch(&plan) {
            Ok(machine) => {
                self.record.ssh_socket = machine.ssh_socket().map(Path::to_owned);
                self.record.warnings.extend(machine.warnings());
                self.machine = Some(machine);
                Ok(())
            }
            Err(error) => {
                // A parent that left while the machine was starting is answered
                // like any other parent that left.
                if let Some(reason) = self.pending() {
                    self.log(&format!("sysemble-vm: note: VM failed to start: {error}"));
                    return Err(End::Told(reason));
                }
                let error = match error.code {
                    4 => HelperError::vm(format!("VM failed to start: {error}")),
                    _ => error,
                };
                Err(failed(error, Lifecycle::Failed, Logs::Serial))
            }
        }
    }

    fn describe(&self) -> String {
        let options = self.options;
        let repo = options.repo.as_ref().map_or_else(
            || "none (--no-repo)".into(),
            |repo| repo.display().to_string(),
        );
        let mac = options
            .mac
            .map_or_else(|| "random".into(), |mac| mac.to_string());
        let extras: Vec<String> = options
            .extra_disks
            .iter()
            .enumerate()
            .map(|(index, extra)| {
                let mark = if extra.read_only { ":ro" } else { "" };
                format!("{}:{}{mark}", index + 2, extra.path.display())
            })
            .collect();
        let extras = if extras.is_empty() {
            "none".into()
        } else {
            extras.join(", ")
        };
        let screen = options.display.map_or_else(String::new, |(width, height)| {
            format!(", display {width}x{height}")
        });
        format!(
            "vm: serve {}: {} vCPU, {} MiB, mode {}, repo {repo}, control {}, mac {mac}, \
             extra disks [{extras}]{screen}, serial {}",
            options.name,
            options.cpus,
            options.memory_mb,
            options.mode.as_str(),
            options.control_dir().display(),
            options.serial_log().display()
        )
    }

    // ---- the machine's life ------------------------------------------------

    fn machine_state(&mut self) -> MachineState {
        self.machine
            .as_mut()
            .map_or(MachineState::Stopped, |machine| machine.poll())
    }

    /// Wait for the guest's `ready` and its address.
    fn wait_until_ready(&mut self) -> Result<Ipv4Addr, End> {
        let timeout = self.options.ready_timeout;
        let deadline = deadline_in(timeout);
        let mut ready_since: Option<Instant> = None;
        loop {
            self.go_on()?;
            // Asked before the files are read: a guest that wrote `failed` and
            // powered off has failed, not merely stopped.
            let machine = self.machine_state();
            // `failed` wins: the guest writes exactly one of the two.
            if let Some(reason) = read_guest_file(&self.marker("failed")) {
                let reason = match reason.trim() {
                    "" => "the guest wrote `failed` without a reason",
                    reason => reason,
                };
                return Err(bootstrap_failure(reason));
            }
            if ready_since.is_none() && read_guest_file(&self.marker("ready")).is_some() {
                ready_since = Some(Instant::now());
            }
            if let Some(since) = ready_since {
                let text = read_guest_file(&self.marker("ip.txt")).unwrap_or_default();
                match text.trim() {
                    "" if since.elapsed() >= ADDRESS_GRACE => {
                        return Err(bootstrap_failure("guest wrote ready but no valid ip.txt"));
                    }
                    "" => {}
                    text => {
                        return text.parse().map_err(|_| {
                            bootstrap_failure(&format!(
                                "guest wrote `{text}` to ip.txt, which is not IPv4"
                            ))
                        });
                    }
                }
            }
            let stopped = match &machine {
                MachineState::Failed(error) => Some(format!("VM stopped with an error: {error}")),
                MachineState::Stopped => Some("guest stopped before writing ready".into()),
                MachineState::Running | MachineState::Paused => {
                    self.notice_paused(machine == MachineState::Paused);
                    None
                }
            };
            if let Some(message) = stopped {
                return Err(failed(
                    HelperError::guest(message),
                    Lifecycle::Failed,
                    Logs::Serial,
                ));
            }
            if ready_since.is_none() && Instant::now() >= deadline {
                return Err(failed(
                    HelperError::vm(format!(
                        "guest did not write ready within {}s ({}); see {} and {}",
                        timeout.as_secs(),
                        self.marker("ready").display(),
                        self.options.serial_log().display(),
                        self.marker("bootstrap.log").display()
                    )),
                    Lifecycle::Failed,
                    Logs::BootstrapAndSerial,
                ));
            }
            self.sleep(READY_TICK);
        }
    }

    fn announce_ready(&self, address: Ipv4Addr) {
        let mut fields = self.record.ready_object(&self.options.name);
        if self.options.control_stdin {
            if let Some(window) = &self.window {
                fields.insert("window".into(), window.state());
                fields.insert("save_restore".into(), screen::save_support());
            }
            control::write_line(self.host.output, &control::event("ready", fields));
        } else {
            let text = if self.options.json {
                format!("{:#}\n", Value::Object(fields))
            } else {
                format!("ready: {address}\n")
            };
            crate::sys::write_ignoring_errors(self.host.output, text.as_bytes());
        }
    }

    fn serve_until_the_end(&mut self) -> Result<Infallible, End> {
        loop {
            self.go_on()?;
            match self.machine_state() {
                MachineState::Stopped => {
                    return Err(failed(
                        HelperError::guest(format!(
                            "guest stopped while serving `{}`",
                            self.options.name
                        )),
                        Lifecycle::Stopped,
                        Logs::None,
                    ));
                }
                MachineState::Failed(error) => {
                    return Err(failed(
                        HelperError::guest(format!("VM stopped with an error: {error}")),
                        Lifecycle::Crashed,
                        Logs::None,
                    ));
                }
                MachineState::Running => self.notice_paused(false),
                MachineState::Paused => self.notice_paused(true),
            }
            let has_events = self
                .machine
                .as_ref()
                .is_some_and(|machine| machine.event_fd().is_some());
            self.sleep(if has_events {
                SERVE_TICK
            } else {
                SERVE_TICK_WITHOUT_EVENTS
            });
        }
    }

    /// QEMU stops the processors by itself when the host's disk is full. The
    /// record says what is, whoever caused it; `resume` tries again.
    fn notice_paused(&mut self, paused: bool) {
        if self.record.paused == paused {
            return;
        }
        self.log(&format!(
            "sysemble-vm: warning: the machine {} without being told to{}",
            if paused { "paused" } else { "resumed" },
            if paused {
                "; is the disk of this host full?"
            } else {
                ""
            }
        ));
        self.record.paused = paused;
        self.write_record();
    }

    // ---- who wants what ----------------------------------------------------

    /// Between two steps: answer what was asked, and stop here if it is over.
    fn go_on(&mut self) -> Result<(), End> {
        self.pending()
            .map_or(Ok(()), |reason| Err(End::Told(reason)))
    }

    fn pending(&mut self) -> Option<&'static str> {
        self.answer_commands();
        if self.input_ended {
            return Some("stdin-eof");
        }
        if self.stop_requested {
            return Some("stop-command");
        }
        let signal = self.signals.take()?;
        self.log(&format!(
            "sysemble-vm: received signal {signal}; stopping VM"
        ));
        Some(if signal == libc::SIGINT {
            "sigint"
        } else {
            "sigterm"
        })
    }

    /// Sleep until something happens, but no longer than `timeout`.
    fn sleep(&self, timeout: Duration) {
        let window = self.window.as_ref();
        let rest = window.and_then(Window::rest).unwrap_or(timeout);
        wait_for_any(
            [
                Some(self.signals.as_raw_fd()),
                self.control.as_ref().map(AsRawFd::as_raw_fd),
                self.machine.as_ref().and_then(|machine| machine.event_fd()),
                window.and_then(Window::fd),
            ],
            timeout.min(rest),
        );
    }

    /// Answer every complete line that has come in, one reply for each.
    fn answer_commands(&mut self) {
        let Some(control) = &self.control else {
            return;
        };
        let taken = control.take();
        for line in taken.lines {
            let command = control::parse(&line);
            let reply = match command.action {
                Ok(Action::Window(command)) => match &mut self.window {
                    // It has its own turn, and its own answers.
                    Some(window) => {
                        window.ask(&command);
                        continue;
                    }
                    None => Ok(window::no_display(&command)),
                },
                Ok(action) => self.obey(&command.name, action),
                Err(error) => Err(error),
            }
            .unwrap_or_else(|error| control::refusal(&command.name, &error));
            control::write_line(self.host.output, &reply);
        }
        self.input_ended = taken.ended;
        self.tend_the_window();
    }

    /// A window comes and goes while other commands are answered.
    fn tend_the_window(&mut self) {
        let Some(window) = &mut self.window else {
            return;
        };
        let machine = &mut self.machine;
        let mut watch = |socket: OwnedFd| match machine {
            Some(machine) => match is_alive(&machine.poll()) {
                true => machine.watch(socket),
                false => Err(STOPPED.into()),
            },
            None => Err(STOPPED.into()),
        };
        window.machine_runs(!self.record.paused);
        for line in window.go_on(&mut watch) {
            control::write_line(self.host.output, &line);
        }
    }

    fn obey(&mut self, name: &str, action: Action) -> Result<Value, String> {
        let mut millis = 0;
        let mut extra = Map::new();
        match action {
            Action::Pause => millis = self.switch(true)?,
            Action::Resume => millis = self.switch(false)?,
            Action::Stop => self.stop_requested = true,
            Action::Status => extra = self.status(),
            Action::Frame { path, known } => {
                let begin = Instant::now();
                extra = self.frame(Path::new(&path), known.as_deref())?;
                millis = millis_since(begin);
            }
            // Answered before it comes here.
            Action::Window(_) => {}
        }
        let mut reply = control::reply(name, &self.record, millis);
        for (field, value) in extra {
            reply[field] = value;
        }
        Ok(reply)
    }

    fn status(&self) -> Map<String, Value> {
        let mut extra = Map::new();
        extra.insert("ready".into(), json!(self.record.ready));
        if let (Some(size), Some(window)) = (self.options.display, &self.window) {
            extra.insert("display".into(), screen::display(size, window.is_open()));
            extra.insert("window".into(), window.state());
            extra.insert("save_restore".into(), screen::save_support());
        }
        extra
    }

    fn frame(&mut self, path: &Path, known: Option<&str>) -> Result<Map<String, Value>, String> {
        let Some(window) = &mut self.window else {
            return Err("this workspace has no display".into());
        };
        let machine = &mut self.machine;
        let ending = self.ending;
        let (size, answer) = screen::frame(path, known, &self.options.state_dir, || {
            match machine {
                Some(machine) => match is_alive(&machine.poll()) {
                    true => machine.picture(),
                    false => Err(STOPPED.into()),
                },
                // It is being taken down, or its disk is still being made.
                None if ending => Err(STOPPED.into()),
                None => Ok(None),
            }
        })
        .map_err(NoFrame::into_words)?;
        window.saw(size, self.record.ready);
        Ok(answer)
    }

    /// Pause or resume. Doing what is already so succeeds.
    fn switch(&mut self, pause: bool) -> Result<u64, String> {
        let verb = if pause { "pause" } else { "resume" };
        if self.ending {
            return Err(format!("cannot {verb}: the machine is being stopped"));
        }
        let begin = Instant::now();
        let machine = self.machine.as_mut().ok_or("no VM")?;
        match (machine.poll(), pause) {
            (MachineState::Running, true) => machine.pause(SWITCH_TIMEOUT)?,
            (MachineState::Paused, false) => machine.resume(SWITCH_TIMEOUT)?,
            (MachineState::Running, false) | (MachineState::Paused, true) => {}
            (state, _) => {
                return Err(format!("cannot {verb} from state {}", state_name(&state)));
            }
        }
        let millis = millis_since(begin);
        self.record.paused = pause;
        if !self.write_record() {
            self.log(&format!(
                "sysemble-vm: warning: {verb}d, but cannot update {}",
                self.state_file().display()
            ));
        }
        Ok(millis)
    }

    // ---- the end -----------------------------------------------------------

    /// The one way out for a closed stdin, `stop` and the two signals.
    fn tear_down(&mut self, reason: &'static str) -> i32 {
        let begin = Instant::now();
        let grace = self.options.shutdown_timeout;
        self.log(&format!(
            "sysemble-vm: teardown: {reason}; requesting a graceful guest shutdown (timeout {}s)",
            grace.as_secs()
        ));
        let halt = self.halt(grace);
        let millis = millis_since(begin);
        self.record.ending = Some(Ending {
            reason,
            graceful: halt.graceful,
            millis,
        });
        self.record.state = Lifecycle::Stopped;
        self.write_record();
        if self.options.control_stdin {
            let mut fields = Map::new();
            fields.insert("reason".into(), json!(reason));
            fields.insert("graceful".into(), json!(halt.graceful));
            fields.insert("ms".into(), json!(millis));
            fields.insert("state".into(), json!(self.record.state.as_str()));
            fields.insert("paused".into(), json!(self.record.paused));
            control::write_line(self.host.output, &control::event("teardown", fields));
        }
        self.log(&format!(
            "sysemble-vm: teardown done: graceful={} ms={millis} state={} reason={reason}",
            halt.graceful, halt.state
        ));
        0
    }

    fn fail(&mut self, error: HelperError, state: Lifecycle, logs: Logs) -> i32 {
        self.log(&format!("sysemble-vm: error: {error}"));
        if logs == Logs::BootstrapAndSerial {
            self.show_log("bootstrap.log", &self.marker("bootstrap.log"));
        }
        if logs != Logs::None {
            self.show_log("serial.log", &self.options.serial_log());
        }
        self.halt(self.host.failure_grace);
        self.record.error = Some(error.message);
        self.record.state = state;
        // A record that still says `running` would make the runtime wrong about
        // this boot. Without a directory there is nothing to be wrong about.
        if self.options.state_dir.is_dir() {
            self.write_record();
        }
        error.code
    }

    /// Bring the machine down: let it run again if it is paused, press the
    /// power button, wait, then end it and everything that belongs to it.
    fn halt(&mut self, grace: Duration) -> Halt {
        self.ending = true;
        let halt = match self.machine.take() {
            Some(mut machine) => self.halt_machine(machine.as_mut(), grace),
            None => Halt {
                graceful: false,
                state: "none",
                warning: None,
            },
        };
        if let Some(warning) = &halt.warning {
            self.log(&format!("sysemble-vm: warning: {warning}"));
        }
        self.record.paused = false;
        self.record.ssh_socket = None;
        halt
    }

    fn halt_machine(&mut self, machine: &mut dyn Machine, grace: Duration) -> Halt {
        let mut awake = true;
        if machine.poll() == MachineState::Paused {
            // Paused processors do not see the power button.
            if let Err(error) = machine.resume(SWITCH_TIMEOUT) {
                awake = false;
                self.log(&format!(
                    "sysemble-vm: note: cannot resume the paused VM before shutting it down: \
                     {error}"
                ));
            }
        }
        let mut graceful = false;
        if awake && is_alive(&machine.poll()) {
            match machine.request_power_off() {
                Ok(()) => {
                    let deadline = deadline_in(grace);
                    let mut state = machine.poll();
                    while is_alive(&state) && Instant::now() < deadline {
                        wait_for_any(
                            [
                                self.control.as_ref().map(AsRawFd::as_raw_fd),
                                machine.event_fd(),
                                self.window.as_ref().and_then(Window::fd),
                            ],
                            STOP_TICK.min(deadline.saturating_duration_since(Instant::now())),
                        );
                        // Whoever asks now still gets an answer.
                        self.answer_commands();
                        state = machine.poll();
                    }
                    graceful = state == MachineState::Stopped;
                }
                Err(error) => self.log(&format!(
                    "sysemble-vm: note: the power button does not work ({error}); forcing stop"
                )),
            }
        }
        let last = machine.poll();
        match machine.stop(STOP_TIMEOUT) {
            Ok(()) => Halt {
                graceful,
                state: match last {
                    MachineState::Failed(_) => state_name(&last),
                    _ => "stopped",
                },
                warning: None,
            },
            Err(error) => {
                let state = state_name(&machine.poll());
                Halt {
                    graceful,
                    state,
                    warning: Some(format!(
                        "VM did not reach the stopped state within {}s (state: {state}): {error}",
                        (grace + STOP_TIMEOUT).as_secs()
                    )),
                }
            }
        }
    }

    // ---- telling about it --------------------------------------------------

    fn state_file(&self) -> PathBuf {
        self.options.state_dir.join("state.json")
    }

    fn save(&mut self, state: Lifecycle) -> Result<(), HelperError> {
        self.record.state = state;
        if self.write_record() {
            return Ok(());
        }
        Err(HelperError::paths(format!(
            "cannot write {}",
            self.state_file().display()
        )))
    }

    fn write_record(&self) -> bool {
        let path = self.state_file();
        match self.record.write(&path) {
            Ok(()) => true,
            Err(error) => {
                self.log(&format!(
                    "sysemble-vm: error: cannot write {}: {error}",
                    path.display()
                ));
                false
            }
        }
    }

    fn log(&self, line: &str) {
        write_log(self.host.log, line);
    }

    fn show_log(&self, label: &str, path: &Path) {
        let shown = path.display();
        let Some(file) = open_guest_file(path) else {
            self.log(&format!("---- {label}: not found ({shown}) ----"));
            return;
        };
        // By way of the open file: the guest could put another one in its place.
        let text = crate::sys::tail(
            Path::new(&format!("/proc/self/fd/{}", file.as_raw_fd())),
            40,
        );
        let text = if text.is_empty() { "(empty)" } else { &text };
        self.log(&format!(
            "---- {label} (tail, {shown}) ----\n{text}\n---- end {label} ----"
        ));
    }
}

fn bootstrap_failure(reason: &str) -> End {
    failed(
        HelperError::guest(format!("guest bootstrap failed: {reason}")),
        Lifecycle::Failed,
        Logs::BootstrapAndSerial,
    )
}

fn is_alive(state: &MachineState) -> bool {
    matches!(state, MachineState::Running | MachineState::Paused)
}

fn state_name(state: &MachineState) -> &'static str {
    match state {
        MachineState::Running => "running",
        MachineState::Paused => "paused",
        MachineState::Stopped => "stopped",
        MachineState::Failed(_) => "error",
    }
}

fn millis_since(begin: Instant) -> u64 {
    begin.elapsed().as_millis() as u64
}

/// The command line can ask for more seconds than an `Instant` holds.
fn deadline_in(timeout: Duration) -> Instant {
    const YEAR: Duration = Duration::from_secs(365 * 24 * 3600);
    Instant::now() + timeout.min(YEAR)
}

/// A regular file in the directory the guest writes to. The guest may put
/// anything there: a link must not lead out of it, and a FIFO not block here.
fn open_guest_file(path: &Path) -> Option<File> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// One of the guest's one-line files; `None` when there is none.
fn read_guest_file(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    open_guest_file(path)?
        .take(4096)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Sleep until one of the descriptors is readable or the time is up.
pub(crate) fn wait_for_any<const N: usize>(descriptors: [Option<RawFd>; N], timeout: Duration) {
    let mut entries = descriptors.map(|fd| libc::pollfd {
        // poll skips negative descriptors.
        fd: fd.unwrap_or(-1),
        events: libc::POLLIN,
        revents: 0,
    });
    // Rounded up: a wait of less than a millisecond must not become a spin.
    let millis = timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as libc::c_int;
    // SAFETY: the pointer and the length describe `entries`.
    unsafe { libc::poll(entries.as_mut_ptr(), entries.len() as libc::nfds_t, millis) };
}

/// SIGTERM and SIGINT as something to poll. They stay blocked for good: one
/// more of them while the machine is being torn down must not end the helper.
/// Children start with nothing blocked (`sys::ManagedChild` sees to it).
pub(crate) struct Signals {
    fd: File,
}

impl AsRawFd for Signals {
    fn as_raw_fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }
}

impl Signals {
    pub(crate) fn watch() -> io::Result<Self> {
        // SAFETY: `set` is initialised by sigemptyset before anything reads it,
        // and the new descriptor belongs to nobody else.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGTERM);
            libc::sigaddset(&mut set, libc::SIGINT);
            let error = libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error));
            }
            let fd = libc::signalfd(-1, &set, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                fd: File::from(OwnedFd::from_raw_fd(fd)),
            })
        }
    }

    /// The number of a signal that has arrived, once.
    pub(crate) fn take(&mut self) -> Option<i32> {
        let mut entry = [0; std::mem::size_of::<libc::signalfd_siginfo>()];
        let length = self.fd.read(&mut entry).ok()?;
        // `ssi_signo` is the first field.
        let number = entry[..length].first_chunk()?;
        Some(u32::from_ne_bytes(*number) as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::{ExtraDisk, Mode};
    use crate::screen::Picture;
    use crate::sys::tests::TempDir;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::os::unix::thread::JoinHandleExt;
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::thread::JoinHandle;

    /// Longer than anything here takes, even on a busy machine.
    const PATIENCE: Duration = Duration::from_secs(20);

    #[derive(Clone, Copy, PartialEq)]
    enum PowerButton {
        Works,
        Ignored,
        Broken,
    }

    type Meanwhile = Box<dyn FnOnce() + Send>;

    /// The pretend machine's behaviour, and what was done with it.
    struct Pretend {
        calls: Vec<&'static str>,
        polls: usize,
        state: MachineState,
        power_button: PowerButton,
        check: Result<(), HelperError>,
        disk: Result<Origin, HelperError>,
        launch: Result<(), HelperError>,
        pause: Result<(), String>,
        resume: Result<(), String>,
        stop: Result<(), String>,
        /// Something else that happens during one of the calls.
        meanwhile: Option<(&'static str, Meanwhile)>,
        command_line: String,
        serial_input: Option<PathBuf>,
        ssh_socket: Option<PathBuf>,
        warnings: Vec<String>,
        picture: Result<Option<Picture>, String>,
        /// `None`: a machine without an event descriptor.
        bell: Option<UnixStream>,
    }

    #[derive(Clone)]
    struct World(Arc<Mutex<Pretend>>);

    impl World {
        fn lock(&self) -> MutexGuard<'_, Pretend> {
            self.0.lock().expect("the pretend machine")
        }

        fn call(&self, name: &'static str) {
            let mut pretend = self.lock();
            pretend.calls.push(name);
            let meanwhile = match pretend.meanwhile.take() {
                Some((when, action)) if when == name => Some(action),
                other => {
                    pretend.meanwhile = other;
                    None
                }
            };
            drop(pretend);
            if let Some(action) = meanwhile {
                action();
            }
        }

        fn become_state(&self, state: MachineState) {
            let mut pretend = self.lock();
            pretend.state = state;
            if let Some(bell) = &mut pretend.bell {
                bell.write_all(&[1]).expect("the bell");
            }
        }
    }

    struct PretendLauncher(World);

    impl Launcher for PretendLauncher {
        fn check(&self, _options: &ServeOptions) -> Result<(), HelperError> {
            self.0.call("check");
            self.0.lock().check.clone()
        }

        fn launch(&self, plan: &LaunchPlan<'_>) -> Result<Box<dyn Machine>, HelperError> {
            self.0.call("launch");
            let world = self.0.clone();
            let mut pretend = self.0.lock();
            pretend.command_line = plan.kernel_command_line.clone();
            pretend.serial_input = plan.serial_input.clone();
            assert_eq!(plan.disk, plan.options.disk());
            assert!(plan.options.serial_log().is_file(), "an empty serial log");
            pretend.launch.clone()?;
            let bell = pretend.bell.take().map(|bell| {
                let (sender, receiver) = UnixStream::pair().expect("a bell");
                receiver.set_nonblocking(true).expect("no blocking");
                drop(bell);
                pretend.bell = Some(sender);
                receiver
            });
            let ssh_socket = pretend.ssh_socket.clone();
            Ok(Box::new(PretendMachine {
                world,
                bell,
                ssh_socket,
            }))
        }
    }

    struct PretendMachine {
        world: World,
        bell: Option<UnixStream>,
        ssh_socket: Option<PathBuf>,
    }

    impl PretendMachine {
        fn switch(
            &self,
            name: &'static str,
            result: Result<(), String>,
            state: MachineState,
        ) -> Result<(), String> {
            self.world.call(name);
            result?;
            self.world.become_state(state);
            Ok(())
        }
    }

    impl Machine for PretendMachine {
        fn poll(&mut self) -> MachineState {
            if let Some(bell) = &mut self.bell {
                let _ = bell.read(&mut [0; 16]);
            }
            let mut pretend = self.world.lock();
            pretend.polls += 1;
            pretend.state.clone()
        }

        fn event_fd(&self) -> Option<RawFd> {
            self.bell.as_ref().map(AsRawFd::as_raw_fd)
        }

        fn pause(&mut self, _timeout: Duration) -> Result<(), String> {
            let result = self.world.lock().pause.clone();
            self.switch("pause", result, MachineState::Paused)
        }

        fn resume(&mut self, _timeout: Duration) -> Result<(), String> {
            let result = self.world.lock().resume.clone();
            self.switch("resume", result, MachineState::Running)
        }

        fn request_power_off(&mut self) -> Result<(), String> {
            self.world.call("power-off");
            let button = self.world.lock().power_button;
            match button {
                PowerButton::Works => self.world.become_state(MachineState::Stopped),
                PowerButton::Ignored => {}
                PowerButton::Broken => return Err("no monitor".into()),
            }
            Ok(())
        }

        fn stop(&mut self, _timeout: Duration) -> Result<(), String> {
            self.world.call("stop");
            let mut pretend = self.world.lock();
            pretend.stop.clone()?;
            if is_alive(&pretend.state) {
                pretend.state = MachineState::Stopped;
            }
            Ok(())
        }

        fn picture(&mut self) -> Result<Option<Picture>, String> {
            self.world.call("picture");
            self.world.lock().picture.clone()
        }

        fn watch(&mut self, _socket: OwnedFd) -> Result<(), String> {
            self.world.call("watch");
            Ok(())
        }

        fn ssh_socket(&self) -> Option<&Path> {
            self.ssh_socket.as_deref()
        }

        fn warnings(&self) -> Vec<String> {
            self.world.lock().warnings.clone()
        }
    }

    /// A workspace that could be started, on files of its own.
    struct Bench {
        directory: TempDir,
        options: ServeOptions,
        world: World,
        extra_command_line: Option<OsString>,
        serial_input: Option<OsString>,
        failure_grace: Duration,
        /// The parent's ends of the control channel.
        stdin: Option<UnixStream>,
        helper_stdin: Option<UnixStream>,
    }

    impl Bench {
        fn new() -> Self {
            let directory = TempDir::new("serve");
            let mut options = crate::options::tests::sample();
            options.image_dir = directory.0.join("image");
            options.state_dir = directory.0.join("state");
            options.repo = Some(directory.0.join("repo"));
            options.shutdown_timeout = PATIENCE;
            options.ready_timeout = PATIENCE;
            std::fs::create_dir(directory.0.join("repo")).expect("a repository");
            std::fs::create_dir(&options.image_dir).expect("an image");
            for name in ["disk.img", "vmlinuz", "initrd.img"] {
                std::fs::write(options.image_dir.join(name), [0; 1024]).expect("a file");
            }
            let (stdin, helper_stdin) = UnixStream::pair().expect("a control channel");
            let (bell, _) = UnixStream::pair().expect("a bell");
            Self {
                directory,
                options,
                world: World(Arc::new(Mutex::new(Pretend {
                    calls: Vec::new(),
                    polls: 0,
                    state: MachineState::Running,
                    power_button: PowerButton::Works,
                    check: Ok(()),
                    disk: Ok(Origin::Reflinked),
                    launch: Ok(()),
                    pause: Ok(()),
                    resume: Ok(()),
                    stop: Ok(()),
                    meanwhile: None,
                    command_line: String::new(),
                    serial_input: None,
                    ssh_socket: Some("/run/user/1000/sysemble/ab.ssh".into()),
                    warnings: Vec::new(),
                    picture: Ok(None),
                    bell: Some(bell),
                }))),
                extra_command_line: None,
                serial_input: None,
                failure_grace: PATIENCE,
                stdin: Some(stdin),
                helper_stdin: Some(helper_stdin),
            }
        }

        fn meanwhile(&self, when: &'static str, action: impl FnOnce() + Send + 'static) {
            self.world.lock().meanwhile = Some((when, Box::new(action)));
        }

        /// Close stdin, and wait until the helper's reader has seen it.
        fn close_stdin_during(&mut self, when: &'static str) {
            let stdin = self.stdin.take().expect("an open stdin");
            self.meanwhile(when, move || close(stdin));
        }

        fn start(mut self) -> Run {
            let (stdout, helper_stdout) = UnixStream::pair().expect("a pair");
            stdout.set_read_timeout(Some(PATIENCE)).expect("a timeout");
            let log = File::create(self.directory.0.join("log")).expect("a log");
            let input = OwnedFd::from(self.helper_stdin.take().expect("a stdin"));
            let options = self.options.clone();
            let world = self.world.clone();
            let extra_command_line = self.extra_command_line.take();
            let serial_input = self.serial_input.take();
            let failure_grace = self.failure_grace;
            let server = std::thread::spawn(move || {
                let prepare_disk = |image: &Path, disk: &Path| {
                    assert_eq!(image, options.image_dir.join("disk.img"));
                    assert_eq!(disk, options.disk());
                    world.call("disk");
                    world.lock().disk.clone()
                };
                let host = Host {
                    output: helper_stdout.as_raw_fd(),
                    log: log.as_raw_fd(),
                    extra_command_line,
                    serial_input,
                    prepare_disk: &prepare_disk,
                    failure_grace,
                };
                let launcher = PretendLauncher(world.clone());
                serve(&options, &launcher, Ok(File::from(input)), host)
            });
            Run {
                bench: self,
                stdout: BufReader::new(stdout),
                server: Some(server),
            }
        }

        fn state(&self) -> Value {
            let text = std::fs::read(self.options.state_dir.join("state.json")).expect("a state");
            serde_json::from_slice(&text).expect("JSON")
        }

        fn log(&self) -> String {
            std::fs::read_to_string(self.directory.0.join("log")).expect("a log")
        }

        fn calls(&self) -> Vec<&'static str> {
            self.world.lock().calls.clone()
        }
    }

    fn close(stdin: UnixStream) {
        stdin
            .shutdown(std::net::Shutdown::Write)
            .expect("a closed stdin");
        // Nothing is ever sent this way: readable means the reader let go of it.
        assert!(crate::sys::readable(&stdin, PATIENCE));
    }

    fn wait_until(what: &str, mut holds: impl FnMut() -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !holds() {
            assert!(Instant::now() < deadline, "waited in vain until {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// `serve` on a thread of its own, which stands for the main thread.
    struct Run {
        bench: Bench,
        stdout: BufReader<UnixStream>,
        server: Option<JoinHandle<i32>>,
    }

    impl Run {
        fn send(&self, line: &str) {
            let mut stdin = self.bench.stdin.as_ref().expect("an open stdin");
            stdin
                .write_all(format!("{line}\n").as_bytes())
                .expect("a command");
        }

        /// Send a line, and wait until the helper's reader has passed it on: it
        /// asks for more only then, and an empty line is nothing to pass on.
        fn send_and_be_read(&self, line: &str) {
            let taken = || {
                let mut unread: libc::c_int = 0;
                let stdin = self.bench.stdin.as_ref().expect("an open stdin");
                // SAFETY: TIOCOUTQ writes one int.
                let asked = unsafe { libc::ioctl(stdin.as_raw_fd(), libc::TIOCOUTQ, &mut unread) };
                asked == 0 && unread == 0
            };
            for line in [line, ""] {
                self.send(line);
                wait_until("the line is read", taken);
            }
        }

        /// The next line on stdout.
        fn line(&mut self) -> Option<Value> {
            let mut line = String::new();
            self.stdout.read_line(&mut line).expect("a line in time");
            (!line.is_empty()).then(|| {
                assert!(line.ends_with('\n'), "{line:?}");
                let value: Value = serde_json::from_str(&line).expect("JSON");
                assert_ne!(
                    value.get("cmd").is_some(),
                    value.get("event").is_some(),
                    "either a reply or an event: {line}"
                );
                value
            })
        }

        fn ask(&mut self, command: &str) -> Value {
            self.send(&json!({ "cmd": command }).to_string());
            let reply = self.line().expect("a reply");
            assert_eq!(reply["cmd"], command);
            reply
        }

        fn wait_for_call(&self, name: &str) {
            wait_until(name, || self.bench.world.lock().calls.contains(&name));
        }

        /// As the guest writes its files: all at once.
        fn guest_writes(&self, name: &str, text: &str) {
            let control = self.bench.options.control_dir();
            let temporary = control.join(format!(".{name}.tmp"));
            std::fs::write(&temporary, text).expect("a file");
            std::fs::rename(&temporary, control.join(name)).expect("a file in place");
        }

        fn guest_is_ready(&self) {
            self.wait_for_call("launch");
            self.guest_writes("ip.txt", "192.168.64.200\n");
            self.guest_writes("ready", "\n");
        }

        /// Up to and including the `ready` event.
        fn become_ready(&mut self) -> Value {
            self.guest_is_ready();
            let event = self.line().expect("an event");
            assert_eq!(event["event"], "ready");
            event
        }

        /// To this thread alone, which has it blocked: the test process and its
        /// other threads never see it.
        fn signal(&self, number: i32) {
            let server = self.server.as_ref().expect("a running server");
            assert!(!server.is_finished());
            // SAFETY: the thread has not been joined, so its handle is valid.
            assert_eq!(
                unsafe { libc::pthread_kill(server.as_pthread_t(), number) },
                0
            );
        }

        fn close_stdin(&mut self) {
            close(self.bench.stdin.take().expect("an open stdin"));
        }

        fn exit_code(&mut self) -> i32 {
            let server = self.server.take().expect("a running server");
            wait_until("serve returns", || server.is_finished());
            server.join().expect("no panic")
        }

        /// The end of a machine that was told to stop.
        fn torn_down(mut self, reason: &str, graceful: bool) -> Bench {
            let event = self.line().expect("an event");
            assert_eq!(event["event"], "teardown", "{event}");
            assert_eq!(event["reason"], reason);
            assert_eq!(event["graceful"], graceful);
            assert_eq!(event["state"], "stopped");
            assert_eq!(event["paused"], false);
            assert_eq!(self.exit_code(), 0);
            assert_eq!(self.line(), None, "the event is the last line");
            let state = self.bench.state();
            assert_eq!(state["state"], "stopped");
            assert_eq!(state["stop_reason"], reason);
            assert_eq!(state["shutdown_graceful"], graceful);
            assert_eq!(state["shutdown_ms"], event["ms"]);
            assert_eq!(state["paused"], false);
            assert_eq!(state.get("error"), None);
            assert_eq!(state.get("ssh_socket"), None, "it is gone by then");
            assert!(self
                .bench
                .log()
                .contains(&format!("teardown done: graceful={graceful} ")));
            self.bench
        }

        /// The end of a machine that failed: no event, a code and an error.
        fn has_failed(mut self, code: i32, state: &str, error: &str) -> Bench {
            assert_eq!(self.exit_code(), code);
            assert_eq!(self.line(), None);
            let record = self.bench.state();
            assert_eq!(record["state"], state);
            let found = record["error"].as_str().expect("an error");
            assert!(found.contains(error), "{found}");
            assert_eq!(record["stop_reason"], Value::Null);
            assert_eq!(record["shutdown_graceful"], Value::Null);
            assert!(self
                .bench
                .log()
                .contains(&format!("sysemble-vm: error: {found}")));
            self.bench
        }
    }

    const WHOLE_LIFE: [&str; 5] = ["check", "disk", "launch", "power-off", "stop"];

    #[test]
    fn a_workspace_from_its_start_to_a_stop() {
        let mut run = Bench::new().start();
        run.wait_for_call("launch");
        let starting = run.bench.state();
        assert_eq!(starting["state"], "starting");
        assert_eq!(starting["ready"], false);
        assert_eq!(starting["pid"], std::process::id());

        let event = run.become_ready();
        assert_eq!(event["state"], "running");
        assert_eq!(event["name"], "one");
        assert_eq!(event["guest_ip"], "192.168.64.200");
        assert_eq!(event["ssh_port"], 22);
        assert_eq!(event["ssh_socket"], "/run/user/1000/sysemble/ab.ssh");
        assert_eq!(
            event["serial_log"],
            run.bench.options.serial_log().to_str().expect("text")
        );
        let running = run.bench.state();
        assert_eq!(running["state"], "running");
        assert_eq!(running["ready"], true);
        for field in ["boot_id", "started_at", "pid", "guest_ip", "ssh_socket"] {
            assert_eq!(running[field], event[field], "{field}");
        }
        assert_eq!(running["boot_id"], starting["boot_id"]);

        let reply = run.ask("stop");
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["state"], "running");
        let bench = run.torn_down("stop-command", true);
        assert_eq!(bench.calls(), WHOLE_LIFE);
        assert_eq!(bench.state()["boot_id"], starting["boot_id"]);
        assert_eq!(bench.state()["ready"], true, "it was, as on macOS");
        let log = bench.log();
        for line in [
            "disk: reflink clone ",
            "vm: serve one: 2 vCPU, 2048 MiB, mode env, repo ",
            "mac random, extra disks [none], serial ",
            "vm: started; waiting up to 20s for ",
        ] {
            assert!(log.contains(line), "{line}: {log}");
        }
    }

    #[test]
    fn every_command_gets_one_reply_in_its_order() {
        let mut run = Bench::new().start();
        run.wait_for_call("launch");
        let status = run.ask("status");
        assert_eq!(
            status.to_string(),
            r#"{"cmd":"status","ms":0,"ok":true,"paused":false,"ready":false,"state":"starting"}"#
        );
        run.become_ready();
        run.send("nonsense\n\n{\"cmd\":\"status\"}\n{\"cmd\":\"keys\"}\n{\"cmd\":\"frame\"}");
        run.send(r#"{"cmd":"frame","path":"/x.png"}"#);
        let mut lines = || run.line().expect("a line").to_string();
        assert_eq!(
            lines(),
            r#"{"cmd":"","error":"malformed command line: expected one JSON object","ok":false}"#
        );
        assert_eq!(
            lines(),
            r#"{"cmd":"status","ms":0,"ok":true,"paused":false,"ready":true,"state":"running"}"#
        );
        assert_eq!(
            lines(),
            r#"{"cmd":"keys","error":"unknown command: keys","ok":false}"#
        );
        assert_eq!(
            lines(),
            r#"{"cmd":"frame","error":"frame needs a string field \"path\"","ok":false}"#
        );
        assert_eq!(
            lines(),
            r#"{"cmd":"frame","error":"this workspace has no display","ok":false}"#
        );
        run.close_stdin();
        run.torn_down("stdin-eof", true);
    }

    fn picture(bytes: &[u8], width: u32, height: u32) -> Result<Option<Picture>, String> {
        Ok(Some(Picture {
            png: bytes.to_vec(),
            width,
            height,
        }))
    }

    #[test]
    fn a_workspace_with_a_screen_shows_it() {
        let mut bench = Bench::new();
        bench.options.display = Some((1280, 800));
        let path = bench.options.state_dir.join("frame.png");
        let frame = json!({"cmd": "frame", "path": path}).to_string();
        let mut run = bench.start();
        let event = run.become_ready();
        let window = json!({
            "seq": 0, "open": false, "fullscreen": false, "resizes": false,
            "width": 1280, "height": 800,
        });
        assert_eq!(event["window"], window);
        assert_eq!(event["save_restore"]["system"], "Linux");
        let line = run.bench.world.lock().command_line.clone();
        assert!(line.ends_with(" sysemble.display=1"), "{line}");
        assert!(run.bench.log().contains(", display 1280x800, serial "));

        run.send(&frame);
        assert_eq!(
            run.line().expect("a line").to_string(),
            r#"{"cmd":"frame","error":"no picture yet","ok":false}"#
        );
        run.bench.world.lock().picture = picture(b"small", 1024, 768);
        run.send(&frame);
        let reply = run.line().expect("a line");
        assert_eq!(
            (&reply["ok"], &reply["cmd"]),
            (&json!(true), &json!("frame"))
        );
        assert_eq!(
            (&reply["width"], &reply["bytes"]),
            (&json!(1024), &json!(5))
        );
        assert_eq!(
            (&reply["state"], &reply["paused"]),
            (&json!("running"), &json!(false))
        );
        assert_eq!(std::fs::read(&path).expect("the picture"), b"small");
        let event = run.line().expect("a line");
        assert_eq!(
            (&event["event"], &event["kind"]),
            (&json!("window"), &json!("resize"))
        );
        assert_eq!(event["window"]["seq"], 1);

        // The size that was asked for, and the one there is now.
        let status = run.ask("status");
        assert_eq!(
            status["display"],
            json!({"width": 1280, "height": 800, "shown": false})
        );
        assert_eq!(status["window"]["width"], 1024);
        assert_eq!(status["save_restore"]["supported"], false);

        // A paused machine can be looked at.
        run.ask("pause");
        run.send(&json!({"cmd": "frame", "path": path, "known": reply["seed"]}).to_string());
        assert_eq!(run.line().expect("a line")["unchanged"], true);
        run.send(r#"{"cmd":"frame","path":"/tmp/frame.png"}"#);
        assert_eq!(
            run.line().expect("a line")["error"],
            "the path is not a file in the state directory"
        );

        run.send(
            r#"{"cmd":"window","id":4,"action":"open","cause":"app","title":"dev","lang":"zh"}"#,
        );
        let refused = run.line().expect("a line");
        assert_eq!((&refused["ok"], &refused["id"]), (&json!(false), &json!(4)));
        assert_eq!(refused["error"], "a machine has no window on Linux");
        assert_eq!(refused["window"]["open"], false);
        run.send(r#"{"cmd":"window","id":5,"action":"close","cause":"system"}"#);
        assert_eq!(run.line().expect("a line")["ok"], true);
        run.ask("stop");
        run.torn_down("stop-command", true);
    }

    #[test]
    fn before_and_after_the_machine_there_is_no_picture() {
        let mut bench = Bench::new();
        bench.options.display = Some((1280, 800));
        bench.world.lock().picture = picture(b"never", 1280, 800);
        let frame = json!({"cmd": "frame", "path": bench.options.state_dir.join("f")}).to_string();
        let asked = |run: &mut Run| {
            run.send(&frame);
            run.line().expect("a line")["error"].clone()
        };
        // While its disk is made.
        let gate = Arc::new(std::sync::Barrier::new(2));
        let held = gate.clone();
        bench.meanwhile("disk", move || {
            held.wait();
        });
        let mut run = bench.start();
        run.wait_for_call("disk");
        run.send_and_be_read(&frame);
        gate.wait();
        assert_eq!(run.line().expect("a line")["error"], "no picture yet");
        run.become_ready();
        // While it shuts down.
        run.bench.world.lock().power_button = PowerButton::Ignored;
        run.bench.world.lock().bell = None;
        run.ask("stop");
        run.wait_for_call("power-off");
        assert_eq!(asked(&mut run), "the machine has stopped");
        run.bench.world.become_state(MachineState::Stopped);
        run.torn_down("stop-command", true);
    }

    #[test]
    fn a_workspace_without_a_screen_says_so_about_its_window() {
        let mut run = Bench::new().start();
        let event = run.become_ready();
        assert!(event.get("window").is_none() && event.get("save_restore").is_none());
        run.send(r#"{"cmd":"window","id":1,"action":"close"}"#);
        assert_eq!(
            run.line().expect("a line").to_string(),
            r#"{"cmd":"window","error":"this machine has no display","id":1,"ok":false}"#
        );
        run.ask("stop");
        run.torn_down("stop-command", true);
    }

    #[test]
    fn pausing_and_resuming_show_in_the_reply_and_in_the_record() {
        let mut run = Bench::new().start();
        run.become_ready();
        for _ in 0..2 {
            let reply = run.ask("pause");
            assert_eq!(
                (&reply["ok"], &reply["paused"], &reply["state"]),
                (&json!(true), &json!(true), &json!("running"))
            );
            assert!(reply["ms"].is_u64());
            let state = run.bench.state();
            assert_eq!(
                (&state["paused"], &state["state"]),
                (&json!(true), &json!("running"))
            );
        }
        assert_eq!(run.ask("status")["paused"], true);
        for _ in 0..2 {
            assert_eq!(run.ask("resume")["paused"], false);
            assert_eq!(run.bench.state()["paused"], false);
        }
        run.ask("stop");
        let bench = run.torn_down("stop-command", true);
        // The second of each found it done.
        assert_eq!(
            bench.calls(),
            [
                "check",
                "disk",
                "launch",
                "pause",
                "resume",
                "power-off",
                "stop"
            ]
        );
    }

    #[test]
    fn a_pause_before_the_guest_is_ready_leaves_the_lifecycle_alone() {
        let mut run = Bench::new().start();
        run.wait_for_call("launch");
        let reply = run.ask("pause");
        assert_eq!(
            (&reply["ok"], &reply["state"]),
            (&json!(true), &json!("starting"))
        );
        let state = run.bench.state();
        assert_eq!(
            (&state["state"], &state["ready"]),
            (&json!("starting"), &json!(false))
        );
        run.ask("resume");
        run.become_ready();
        run.close_stdin();
        run.torn_down("stdin-eof", true);
    }

    #[test]
    fn a_pause_that_fails_is_refused_with_the_reason() {
        let bench = Bench::new();
        bench.world.lock().pause = Err("QEMU did not answer".into());
        let mut run = bench.start();
        run.become_ready();
        let reply = run.ask("pause");
        assert_eq!(
            reply.to_string(),
            r#"{"cmd":"pause","error":"QEMU did not answer","ok":false}"#
        );
        assert_eq!(run.bench.state()["paused"], false);
        assert_eq!(run.ask("status")["paused"], false);
        run.close_stdin();
        run.torn_down("stdin-eof", true);
    }

    #[test]
    fn a_command_that_comes_before_there_is_a_machine_is_answered() {
        let mut bench = Bench::new();
        let mut stdin = bench.stdin.take().expect("a stdin");
        stdin
            .write_all(b"{\"cmd\":\"pause\"}\n{\"cmd\":\"stop\"}\n")
            .expect("commands");
        // With the end of stdin both lines have been read, whatever the timing.
        bench.meanwhile("check", move || close(stdin));
        let mut run = bench.start();
        let reply = run.line().expect("a reply");
        assert_eq!(
            reply.to_string(),
            r#"{"cmd":"pause","error":"no VM","ok":false}"#
        );
        assert_eq!(run.line().expect("a reply")["cmd"], "stop");
        let bench = run.torn_down("stdin-eof", false);
        assert_eq!(bench.calls(), ["check"]);
        assert!(bench.log().contains(" state=none reason=stdin-eof"));
    }

    #[test]
    fn closing_stdin_stops_every_stage_of_the_start() {
        for (when, calls) in [
            ("check", &WHOLE_LIFE[..1]),
            ("disk", &WHOLE_LIFE[..2]),
            ("launch", &WHOLE_LIFE[..]),
        ] {
            let mut bench = Bench::new();
            bench.close_stdin_during(when);
            let bench = bench.start().torn_down("stdin-eof", calls.len() == 5);
            assert_eq!(bench.calls(), calls, "{when}");
            assert_eq!(bench.state()["ready"], false);
        }
        let mut run = Bench::new().start();
        run.wait_for_call("launch");
        run.close_stdin();
        assert_eq!(run.torn_down("stdin-eof", true).calls(), WHOLE_LIFE);
    }

    #[test]
    fn a_stop_while_the_guest_boots_is_a_teardown() {
        let mut run = Bench::new().start();
        run.wait_for_call("launch");
        assert_eq!(run.ask("stop")["state"], "starting");
        let bench = run.torn_down("stop-command", true);
        assert_eq!(bench.state()["guest_ip"], "");
    }

    #[test]
    fn a_paused_machine_is_resumed_before_the_power_button() {
        let mut run = Bench::new().start();
        run.become_ready();
        run.ask("pause");
        run.close_stdin();
        let bench = run.torn_down("stdin-eof", true);
        assert_eq!(bench.calls()[3..], ["pause", "resume", "power-off", "stop"]);
    }

    #[test]
    fn a_paused_machine_that_does_not_resume_is_ended_at_once() {
        let bench = Bench::new();
        bench.world.lock().resume = Err("stuck".into());
        let mut run = bench.start();
        run.become_ready();
        run.ask("pause");
        run.close_stdin();
        let bench = run.torn_down("stdin-eof", false);
        assert_eq!(bench.calls()[3..], ["pause", "resume", "stop"]);
        assert!(bench.log().contains("cannot resume the paused VM"));
    }

    #[test]
    fn a_guest_that_ignores_the_power_button_is_ended_after_the_timeout() {
        let mut bench = Bench::new();
        bench.options.shutdown_timeout = Duration::from_millis(80);
        bench.world.lock().power_button = PowerButton::Ignored;
        let mut run = bench.start();
        run.become_ready();
        run.close_stdin();
        let bench = run.torn_down("stdin-eof", false);
        assert_eq!(bench.calls(), WHOLE_LIFE);
        let millis = bench.state()["shutdown_ms"].as_u64().expect("a number");
        assert!((80..5000).contains(&millis), "{millis}");
    }

    #[test]
    fn a_power_button_that_does_not_work_is_not_waited_for() {
        let bench = Bench::new();
        bench.world.lock().power_button = PowerButton::Broken;
        let mut run = bench.start();
        run.become_ready();
        run.close_stdin();
        let bench = run.torn_down("stdin-eof", false);
        assert!(bench.state()["shutdown_ms"].as_u64().expect("a number") < 10_000);
        assert!(bench
            .log()
            .contains("the power button does not work (no monitor)"));
    }

    #[test]
    fn a_machine_that_cannot_be_ended_is_warned_about() {
        let mut bench = Bench::new();
        bench.options.shutdown_timeout = Duration::from_millis(10);
        bench.world.lock().power_button = PowerButton::Ignored;
        bench.world.lock().stop = Err("still there".into());
        let mut run = bench.start();
        run.become_ready();
        run.close_stdin();
        let bench = run.torn_down("stdin-eof", false);
        assert!(bench.log().contains(
            "warning: VM did not reach the stopped state within 10s (state: running): still there"
        ));
    }

    #[test]
    fn whoever_asks_during_a_teardown_gets_an_answer() {
        let bench = Bench::new();
        bench.world.lock().power_button = PowerButton::Ignored;
        let mut run = bench.start();
        run.become_ready();
        run.signal(libc::SIGTERM);
        run.wait_for_call("power-off");
        assert_eq!(run.ask("status")["ok"], true);
        assert_eq!(run.ask("stop")["ok"], true);
        assert_eq!(
            run.ask("pause")["error"],
            "cannot pause: the machine is being stopped"
        );
        run.bench.world.become_state(MachineState::Stopped);
        run.torn_down("sigterm", true);
    }

    #[test]
    fn both_signals_take_the_same_way_and_a_second_one_changes_nothing() {
        for (number, reason) in [(libc::SIGTERM, "sigterm"), (libc::SIGINT, "sigint")] {
            for ready in [true, false] {
                let bench = Bench::new();
                bench.world.lock().power_button = PowerButton::Ignored;
                let mut run = bench.start();
                run.wait_for_call("launch");
                if ready {
                    run.become_ready();
                }
                run.signal(number);
                run.wait_for_call("power-off");
                run.signal(libc::SIGTERM);
                run.signal(libc::SIGINT);
                run.bench.world.become_state(MachineState::Stopped);
                let bench = run.torn_down(reason, true);
                assert!(bench.log().contains(&format!("received signal {number};")));
                assert_eq!(bench.state()["ready"], ready);
            }
        }
    }

    #[test]
    fn a_child_does_not_inherit_what_is_done_with_signals() {
        // On a thread of its own, which stays the only one with them blocked.
        std::thread::spawn(|| {
            let _signals = Signals::watch().expect("signals");
            // SAFETY: neither installs a handler. Every Rust program starts out
            // ignoring the first; a shell that starts one in the background
            // may have it ignore the second, which is not what is asked here.
            unsafe {
                libc::signal(libc::SIGPIPE, libc::SIG_IGN);
                libc::signal(libc::SIGINT, libc::SIG_DFL);
            }
            let directory = TempDir::new("mask");
            let mut child = crate::sys::ManagedChild::spawn(
                // Not through a shell: some of them clear the mask themselves.
                Path::new("/usr/bin/env"),
                &[
                    "grep".into(),
                    "-E".into(),
                    "^Sig(Blk|Ign)".into(),
                    "/proc/self/status".into(),
                ],
                &[],
                &directory.0.join("log"),
            )
            .expect("a shell");
            assert!(child.wait_for(PATIENCE).expect("a status").success());
            let masks = child.log_tail();
            for name in ["SigBlk:", "SigIgn:"] {
                let line = masks.lines().find_map(|line| line.strip_prefix(name));
                let mask = u64::from_str_radix(line.expect(name).trim(), 16).expect("a mask");
                let ours = [libc::SIGTERM, libc::SIGINT, libc::SIGPIPE];
                let left = ours
                    .iter()
                    .filter(|signal| mask & (1 << (*signal - 1)) != 0);
                assert_eq!(left.count(), 0, "{name} {mask:x}");
            }
        })
        .join()
        .expect("no panic");
    }

    #[test]
    fn a_guest_that_fails_ends_the_helper_with_its_reason() {
        let run = Bench::new().start();
        run.wait_for_call("launch");
        run.guest_writes("bootstrap.log", "one\ntwo\n");
        std::fs::write(run.bench.options.serial_log(), "kernel\n").expect("a console");
        // `failed` wins over `ready`.
        run.guest_writes("failed", " sshd did not start \n");
        run.guest_writes("ip.txt", "192.168.64.200\n");
        run.guest_writes("ready", "\n");
        let bench = run.has_failed(1, "failed", "guest bootstrap failed: sshd did not start");
        assert_eq!(bench.calls(), WHOLE_LIFE, "it may still power off");
        let log = bench.log();
        assert!(log.contains("---- bootstrap.log (tail, "), "{log}");
        assert!(
            log.contains("\none\ntwo\n---- end bootstrap.log ----"),
            "{log}"
        );
        assert!(log.contains("\nkernel\n---- end serial.log ----"), "{log}");
        assert_eq!(bench.state()["ready"], false);
    }

    #[test]
    fn a_guest_that_failed_and_powered_off_has_failed() {
        let run = Bench::new().start();
        run.wait_for_call("launch");
        // Hold the helper between two looks at the files.
        let mut pretend = run.bench.world.lock();
        run.guest_writes("failed", "\n");
        pretend.state = MachineState::Stopped;
        drop(pretend);
        let bench = run.has_failed(
            1,
            "failed",
            "guest bootstrap failed: the guest wrote `failed` without a reason",
        );
        assert_eq!(bench.calls(), ["check", "disk", "launch", "stop"]);
        let log = bench.log();
        assert!(log.contains("---- bootstrap.log: not found ("), "{log}");
        assert!(log.contains("\n(empty)\n---- end serial.log ----"), "{log}");
    }

    #[test]
    fn ready_without_a_good_address_is_a_failure() {
        for (address, message) in [
            (None, "guest wrote ready but no valid ip.txt"),
            (Some("\n"), "guest wrote ready but no valid ip.txt"),
            (
                Some("192.168.64.200/24\n"),
                "guest wrote `192.168.64.200/24` to ip.txt, which is not IPv4",
            ),
            (
                Some("fd00::2"),
                "guest wrote `fd00::2` to ip.txt, which is not IPv4",
            ),
        ] {
            let run = Bench::new().start();
            run.wait_for_call("launch");
            if let Some(address) = address {
                run.guest_writes("ip.txt", address);
            }
            run.guest_writes("ready", "\n");
            run.has_failed(1, "failed", message);
        }
    }

    #[test]
    fn an_address_that_comes_a_moment_after_ready_is_waited_for() {
        let mut run = Bench::new().start();
        run.wait_for_call("launch");
        run.guest_writes("ready", "\n");
        std::thread::sleep(ADDRESS_GRACE / 5);
        run.guest_writes("ip.txt", "192.168.64.7");
        assert_eq!(run.line().expect("an event")["guest_ip"], "192.168.64.7");
        run.close_stdin();
        run.torn_down("stdin-eof", true);
    }

    #[test]
    fn a_guest_that_never_gets_ready_is_a_timeout() {
        let mut bench = Bench::new();
        bench.options.ready_timeout = Duration::from_millis(120);
        bench.failure_grace = Duration::from_millis(50);
        bench.world.lock().power_button = PowerButton::Ignored;
        let bench = bench
            .start()
            .has_failed(4, "failed", "guest did not write ready within 0s (");
        assert_eq!(bench.calls(), WHOLE_LIFE);
        assert!(bench.log().contains("---- end serial.log ----"));
    }

    #[test]
    fn a_machine_that_ends_before_ready_is_a_failure() {
        for (state, message) in [
            (MachineState::Stopped, "guest stopped before writing ready"),
            (
                MachineState::Failed("QEMU was killed by signal 9".into()),
                "VM stopped with an error: QEMU was killed by signal 9",
            ),
        ] {
            let run = Bench::new().start();
            run.wait_for_call("launch");
            run.bench.world.become_state(state);
            let bench = run.has_failed(1, "failed", message);
            assert_eq!(bench.calls(), ["check", "disk", "launch", "stop"]);
        }
    }

    #[test]
    fn a_machine_that_ends_while_serving_is_told_apart_from_a_crash() {
        for (end, state, message) in [
            (
                MachineState::Stopped,
                "stopped",
                "guest stopped while serving `one`",
            ),
            (
                MachineState::Failed("gone".into()),
                "crashed",
                "VM stopped with an error: gone",
            ),
        ] {
            let mut run = Bench::new().start();
            run.become_ready();
            run.bench.world.become_state(end);
            let bench = run.has_failed(1, state, message);
            assert_eq!(bench.calls(), ["check", "disk", "launch", "stop"]);
        }
    }

    #[test]
    fn a_machine_that_ends_while_paused_is_noticed() {
        let mut run = Bench::new().start();
        run.become_ready();
        run.ask("pause");
        run.bench
            .world
            .become_state(MachineState::Failed("killed".into()));
        let bench = run.has_failed(1, "crashed", "VM stopped with an error: killed");
        assert_eq!(bench.state()["paused"], false);
    }

    #[test]
    fn a_machine_that_pauses_by_itself_shows_as_paused() {
        let mut run = Bench::new().start();
        run.become_ready();
        run.bench.world.become_state(MachineState::Paused);
        wait_until("the record says so", || run.bench.state()["paused"] == true);
        assert_eq!(run.ask("status")["paused"], true);
        assert!(run.bench.log().contains("paused without being told to"));
        assert_eq!(run.ask("resume")["paused"], false);
        run.close_stdin();
        run.torn_down("stdin-eof", true);
    }

    #[test]
    fn a_machine_that_does_not_start_keeps_the_errors_code() {
        for (error, code, message) in [
            (
                HelperError::vm("QEMU ended"),
                4,
                "VM failed to start: QEMU ended",
            ),
            (HelperError::paths("no vmlinuz"), 3, "no vmlinuz"),
        ] {
            let bench = Bench::new();
            bench.world.lock().launch = Err(error);
            std::fs::create_dir_all(bench.options.logs_dir()).expect("a directory");
            std::fs::write(bench.options.serial_log(), "an earlier boot").expect("a log");
            let bench = bench.start().has_failed(code, "failed", message);
            assert_eq!(bench.calls(), ["check", "disk", "launch"]);
            assert_eq!(bench.state()["error"], message);
            let log = bench.log();
            assert!(log.contains("\n(empty)\n---- end serial.log ----"), "{log}");
        }
    }

    #[test]
    fn a_start_that_fails_after_the_parent_left_is_a_teardown() {
        let mut bench = Bench::new();
        bench.world.lock().launch = Err(HelperError::vm("QEMU ended"));
        bench.close_stdin_during("launch");
        let bench = bench.start().torn_down("stdin-eof", false);
        assert!(bench.log().contains("note: VM failed to start: QEMU ended"));
    }

    #[test]
    fn what_the_host_lacks_is_refused_before_anything_is_touched() {
        let bench = Bench::new();
        bench.world.lock().check = Err(HelperError::environment("virtiofsd was not found"));
        let mut run = bench.start();
        assert_eq!(run.exit_code(), 3);
        assert_eq!(run.line(), None);
        assert_eq!(run.bench.calls(), ["check"]);
        assert!(!run.bench.options.state_dir.exists());
        assert!(run
            .bench
            .log()
            .contains("sysemble-vm: error: virtiofsd was not found\n"));

        // A record of an earlier boot must not go on saying `running`.
        let bench = Bench::new();
        std::fs::create_dir(&bench.options.state_dir).expect("a directory");
        bench.world.lock().check = Err(HelperError::usage("--cpus 900 is too much"));
        bench
            .start()
            .has_failed(2, "failed", "--cpus 900 is too much");
    }

    #[test]
    fn missing_files_are_named() {
        type Damage = fn(&mut Bench);
        let cases: [(Damage, &str); 8] = [
            (
                |bench| bench.options.image_dir.push("missing"),
                "image directory not found: ",
            ),
            (
                |bench| {
                    std::fs::remove_file(bench.options.image_dir.join("initrd.img")).expect("gone")
                },
                "image is incomplete: missing regular file ",
            ),
            (
                |bench| {
                    std::fs::write(bench.options.image_dir.join("disk.img"), [0; 513])
                        .expect("a file")
                },
                "disk.img size 513 is not a multiple of 512 bytes: ",
            ),
            (
                |bench| bench.options.repo = Some("/no/such/repository".into()),
                "repository directory not found: /no/such/repository",
            ),
            (
                |bench| add_disk(bench, "missing"),
                "extra disk 2 is missing or not a regular file: ",
            ),
            (
                |bench| {
                    add_disk(bench, "image/vmlinuz");
                    add_disk(bench, "repo");
                },
                "extra disk 3 is missing or not a regular file: ",
            ),
            (
                |bench| {
                    std::os::unix::fs::symlink("image/vmlinuz", bench.directory.0.join("link"))
                        .expect("a link");
                    add_disk(bench, "link");
                },
                "extra disk 2 is missing or not a regular file: ",
            ),
            (
                |bench| {
                    std::fs::write(&bench.options.state_dir, "").expect("a file in the way");
                },
                "cannot create ",
            ),
        ];
        for (damage, message) in cases {
            let mut bench = Bench::new();
            damage(&mut bench);
            let mut run = bench.start();
            assert_eq!(run.exit_code(), 3, "{message}");
            assert_eq!(run.line(), None);
            let log = run.bench.log();
            assert!(
                log.starts_with(&format!("sysemble-vm: error: {message}")),
                "{log}"
            );
            assert!(!run.bench.calls().contains(&"launch"));
        }
    }

    fn add_disk(bench: &mut Bench, name: &str) {
        bench.options.extra_disks.push(ExtraDisk {
            path: bench.directory.0.join(name),
            read_only: true,
        });
    }

    #[test]
    fn a_disk_that_cannot_be_made_is_a_path_error() {
        let bench = Bench::new();
        bench.world.lock().disk = Err(HelperError::paths("no space left"));
        let bench = bench.start().has_failed(3, "failed", "no space left");
        assert_eq!(bench.calls(), ["check", "disk"]);
    }

    #[test]
    fn the_log_says_how_the_disk_was_made() {
        for (origin, line) in [
            (Origin::Reused, "disk: reusing "),
            (
                Origin::Copied {
                    bytes: 3 * 1024 * 1024 - 1,
                },
                "vm-disk.img (3 MiB written; this file system cannot share blocks)",
            ),
        ] {
            let mut bench = Bench::new();
            bench.world.lock().disk = Ok(origin);
            bench.close_stdin_during("disk");
            let bench = bench.start().torn_down("stdin-eof", false);
            assert!(bench.log().contains(line), "{}", bench.log());
        }
    }

    #[test]
    fn what_an_earlier_boot_left_is_removed_whatever_it_is() {
        let mut bench = Bench::new();
        let control = bench.options.control_dir();
        std::fs::create_dir_all(control.join("ready/deep")).expect("a directory");
        std::os::unix::fs::symlink("/no/such/file", control.join("failed")).expect("a link");
        std::fs::write(control.join("ip.txt"), "10.0.0.1").expect("a file");
        std::fs::write(control.join("bootstrap.log"), "old").expect("a file");
        std::fs::write(control.join("authorized_keys"), "key").expect("a file");
        bench.close_stdin_during("disk");
        let bench = bench.start().torn_down("stdin-eof", false);
        let left: Vec<_> = std::fs::read_dir(bench.options.control_dir())
            .expect("a directory")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(left, ["authorized_keys"]);
    }

    #[test]
    fn the_guest_cannot_lead_the_helper_out_of_its_directory_or_block_it() {
        let mut bench = Bench::new();
        bench.options.ready_timeout = Duration::from_millis(100);
        let run = bench.start();
        run.wait_for_call("launch");
        let control = run.bench.options.control_dir();
        let secret = run.bench.directory.0.join("secret");
        std::fs::write(&secret, "secret").expect("a file");
        std::os::unix::fs::symlink(&secret, control.join("failed")).expect("a link");
        std::os::unix::fs::symlink(&secret, control.join("bootstrap.log")).expect("a link");
        let fifo =
            std::ffi::CString::new(control.join("ready").to_str().expect("text")).expect("a name");
        // SAFETY: `fifo` is a valid C string.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let bench = run.has_failed(4, "failed", "guest did not write ready");
        assert!(!bench.log().contains("secret"), "{}", bench.log());
    }

    #[test]
    fn without_the_control_channel_stdin_is_left_alone() {
        for (json, start) in [
            (false, "ready: 192.168.64.200\n"),
            (true, "{\n  \"boot_id\""),
        ] {
            let mut bench = Bench::new();
            bench.options.control_stdin = false;
            bench.options.json = json;
            // Closed from the start: nobody looks.
            drop(bench.stdin.take());
            let mut run = bench.start();
            run.guest_is_ready();
            wait_until("it serves", || run.bench.state()["state"] == "running");
            run.signal(libc::SIGTERM);
            assert_eq!(run.exit_code(), 0);
            let mut text = String::new();
            run.stdout.read_to_string(&mut text).expect("the output");
            assert!(text.starts_with(start), "{text}");
            if json {
                let value: Value = serde_json::from_str(&text).expect("one object");
                assert_eq!(value["guest_ip"], "192.168.64.200");
                assert_eq!(value.get("event"), None);
            } else {
                assert_eq!(text, start);
            }
            assert_eq!(run.bench.state()["stop_reason"], "sigterm");
        }
    }

    #[test]
    fn a_parent_that_died_still_gets_its_last_record() {
        let mut run = Bench::new().start();
        run.become_ready();
        let (nobody, _) = UnixStream::pair().expect("a pair");
        run.stdout = BufReader::new(nobody);
        run.close_stdin();
        assert_eq!(run.exit_code(), 0);
        assert_eq!(run.bench.state()["stop_reason"], "stdin-eof");
        assert_eq!(run.bench.state()["shutdown_graceful"], true);
    }

    #[test]
    fn what_the_user_should_know_is_in_the_event_and_in_the_state_to_the_end() {
        let bench = Bench::new();
        bench.world.lock().disk = Ok(Origin::Copied { bytes: 1 });
        bench.world.lock().warnings = vec!["no sandbox".into()];
        let mut run = bench.start();
        let expected = json!([DISK_WAS_COPIED, "no sandbox"]);
        assert_eq!(run.become_ready()["warnings"], expected);
        assert_eq!(run.bench.state()["warnings"], expected);
        run.close_stdin();
        let bench = run.torn_down("stdin-eof", true);
        assert_eq!(bench.state()["warnings"], expected);

        let mut run = Bench::new().start();
        assert_eq!(run.become_ready().get("warnings"), None);
        assert_eq!(run.bench.state().get("warnings"), None);
        run.close_stdin();
        run.torn_down("stdin-eof", true);
    }

    #[test]
    fn a_machine_without_an_ssh_socket_does_not_mention_one() {
        let bench = Bench::new();
        bench.world.lock().ssh_socket = None;
        let mut run = bench.start();
        assert_eq!(run.become_ready().get("ssh_socket"), None);
        assert_eq!(run.bench.state().get("ssh_socket"), None);
        run.close_stdin();
        run.torn_down("stdin-eof", true);
    }

    #[test]
    fn the_test_hooks_reach_the_machine() {
        let mut bench = Bench::new();
        bench.options.mode = Mode::Runner;
        bench.options.repo = None;
        let commands = bench.directory.0.join("commands");
        std::fs::write(&commands, "cat /proc/cmdline\n").expect("a file");
        bench.extra_command_line = Some(" init=/bin/sh \n".into());
        bench.serial_input = Some(commands.clone().into());
        bench.close_stdin_during("launch");
        let bench = bench.start().torn_down("stdin-eof", true);
        let pretend = bench.world.lock();
        assert_eq!(
            pretend.command_line,
            "console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target \
             sysemble.mode=env sysemble.norepo=1 sysemble.runner=1 init=/bin/sh"
        );
        assert_eq!(pretend.serial_input.as_ref(), Some(&commands));
        drop(pretend);

        let mut bench = Bench::new();
        bench.serial_input = Some("/no/such/input".into());
        bench.start().has_failed(
            3,
            "failed",
            "cannot open SYSEMBLE_VM_TEST_SERIAL_INPUT /no/such/input: ",
        );
        let mut bench = Bench::new();
        bench.serial_input = Some("/dev/null".into());
        bench.extra_command_line = Some(" ".into());
        bench.close_stdin_during("launch");
        let bench = bench.start().torn_down("stdin-eof", true);
        assert_eq!(bench.world.lock().serial_input, None);
        assert!(bench
            .world
            .lock()
            .command_line
            .ends_with("sysemble.mode=env"));
    }

    #[test]
    fn the_loop_sleeps_and_still_answers_at_once() {
        for with_events in [true, false] {
            let bench = Bench::new();
            if !with_events {
                bench.world.lock().bell = None;
            }
            let mut run = bench.start();
            run.become_ready();
            let quickest = (0..5)
                .map(|_| {
                    let begin = Instant::now();
                    run.ask("pause");
                    run.ask("resume");
                    begin.elapsed()
                })
                .min()
                .expect("a time");
            assert!(quickest < Duration::from_millis(100), "{quickest:?}");
            let before = run.bench.world.lock().polls;
            std::thread::sleep(Duration::from_millis(300));
            let polls = run.bench.world.lock().polls - before;
            assert!(polls <= 5, "{polls} turns in 0.3 s, events: {with_events}");
            run.close_stdin();
            run.torn_down("stdin-eof", true);
        }
    }

    #[test]
    fn a_machine_that_announces_its_end_is_not_waited_for() {
        let quickest = (0..3)
            .map(|_| {
                let mut run = Bench::new().start();
                run.become_ready();
                // Into the middle of a sleep, which would last a second.
                std::thread::sleep(Duration::from_millis(50));
                let begin = Instant::now();
                run.bench.world.become_state(MachineState::Stopped);
                run.has_failed(1, "stopped", "guest stopped");
                begin.elapsed()
            })
            .min()
            .expect("a time");
        assert!(quickest < SERVE_TICK / 2, "{quickest:?}");
    }

    #[test]
    fn a_wait_is_never_shorter_than_asked_and_never_overflows() {
        let begin = Instant::now();
        wait_for_any([None; 3], Duration::from_micros(200));
        assert!(begin.elapsed() >= Duration::from_micros(200));
        assert!(deadline_in(Duration::MAX) > Instant::now());
    }
}
