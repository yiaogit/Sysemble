//! `serve --mode target`: a machine under test beside the workspaces (design
//! 0025, design 0037 §6.1), and one that a system is being installed on
//! (design 0031). It boots its disk or its disc through UEFI, shares no directory and is not waited for; it has a screen that can be
//! looked at, a keyboard and a pointer. Commands, answers, events and exit
//! codes are the macOS helper's (`Target.swift`). What this one does not have
//! it refuses by name: a window, sound, saving the memory.
//!
//! Stopping a target is cutting its power.

mod firmware;
mod input;
mod machine;
pub mod storage;

use std::collections::VecDeque;
use std::fs::File;
use std::hash::Hasher;
use std::io;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::control::{self, ControlChannel};
use crate::error::HelperError;
use crate::machine::MachineState;
use crate::options::MacAddress;
use crate::serve::{wait_for_any, Signals};
use crate::state;
use crate::sys::Programs;
use input::{Act, Plan, Step};
use machine::Guest;

/// How often the machine is looked at although nothing woke the loop.
const TICK: Duration = Duration::from_secs(1);
/// How long the guest may leave what is typed on its serial port unread once
/// there is no more room for it.
const SERIAL_PATIENCE: Duration = Duration::from_secs(10);
const SERIAL_RETRY: Duration = Duration::from_millis(20);

/// Paths are absolute.
#[derive(Debug, Clone)]
pub struct TargetOptions {
    pub state_dir: PathBuf,
    pub name: String,
    pub disk: PathBuf,
    pub cpus: u32,
    pub memory_mb: u64,
    pub display: (u32, u32),
    /// The runtime's end of a datagram socket pair, and the card's address.
    pub network: Option<(RawFd, MacAddress)>,
    /// The address of a second card that reaches out.
    pub outbound: Option<MacAddress>,
    /// The disks beside `disk`, in the guest's order; usually none.
    pub storage: Vec<storage::Disk>,
}

impl TargetOptions {
    pub fn serial_log(&self) -> PathBuf {
        self.state_dir.join("serial.log")
    }

    pub fn variables(&self) -> PathBuf {
        self.state_dir.join("efi-vars.fd")
    }

    /// Which firmware the machine was started with.
    pub fn firmware(&self) -> PathBuf {
        self.state_dir.join("firmware.json")
    }

    /// Where QEMU puts a picture before it is looked at.
    fn scratch(&self) -> PathBuf {
        self.state_dir.join("screen.tmp")
    }
}

/// Returns the exit code; every failure has been reported by then.
pub fn run(options: &TargetOptions, programs: &Programs) -> i32 {
    let log = |line: &str| crate::sys::write_stderr(line);
    match begin(options, programs) {
        Ok((server, signals)) => server.execute(signals),
        Err(error) => {
            log(&format!("sysemble-vm: error: {error}"));
            error.code
        }
    }
}

type Begun<'a> = (Server<'a, machine::QemuGuest>, Signals);

fn begin<'a>(options: &'a TargetOptions, programs: &Programs) -> Result<Begun<'a>, HelperError> {
    let unexpected = |error: io::Error| HelperError::guest(format!("unexpected failure: {error}"));
    // Before the first thread, which inherits what is blocked.
    let signals = Signals::watch().map_err(unexpected)?;
    // The parent may be gone when the last line is written.
    // SAFETY: ignoring a signal installs no handler.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let input = io::stdin().as_fd().try_clone_to_owned().map(File::from);
    let control = input.and_then(ControlChannel::start).map_err(unexpected)?;
    if let Some((fd, _)) = options.network {
        // It came in open for every child; only QEMU may have it.
        // SAFETY: a plain fcntl on a descriptor the options have checked.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    let firmware = machine::check(options, programs)?;
    let (width, height) = options.display;
    crate::sys::write_stderr(&format!(
        "vm: target {}: {} vCPU, {} MiB, disk {}, display {width}x{height}, serial {}",
        options.name,
        options.cpus,
        options.memory_mb,
        options.disk.display(),
        options.serial_log().display()
    ));
    for disk in &options.storage {
        crate::sys::write_stderr(&format!(
            "vm: target {}: {} {}",
            options.name,
            disk.kind.option(),
            disk.path.display()
        ));
    }
    let started = state::utc_now();
    let guest = machine::start(options, programs, &firmware)?;
    let boot_id = state::new_boot_id().map_err(unexpected)?;
    let server = Server::new(options, guest, control, libc::STDOUT_FILENO);
    server.announce(&boot_id, &started);
    Ok((server, signals))
}

/// A command that takes time; the next ones wait for it.
struct Busy {
    command: String,
    steps: VecDeque<Step>,
    due: Instant,
    /// Since when the serial port has taken nothing.
    stuck: Option<Instant>,
    answer: Map<String, Value>,
}

struct Server<'a, G> {
    options: &'a TargetOptions,
    guest: G,
    control: ControlChannel,
    output: RawFd,
    waiting: VecDeque<String>,
    busy: Option<Busy>,
    paused: bool,
    stop_requested: bool,
    input_ended: bool,
    /// The size of the screen when it was last looked at.
    size: (u32, u32),
}

/// Why a command was not carried out, and the kind the runtime goes by.
struct Refusal {
    error: String,
    kind: Option<&'static str>,
}

fn refuse(kind: &'static str, error: impl Into<String>) -> Refusal {
    Refusal {
        error: error.into(),
        kind: Some(kind),
    }
}

impl From<String> for Refusal {
    fn from(error: String) -> Self {
        Self { error, kind: None }
    }
}

impl<'a, G: Guest> Server<'a, G> {
    fn new(options: &'a TargetOptions, guest: G, control: ControlChannel, output: RawFd) -> Self {
        Self {
            options,
            guest,
            control,
            output,
            waiting: VecDeque::new(),
            busy: None,
            paused: false,
            stop_requested: false,
            input_ended: false,
            size: options.display,
        }
    }

    fn say(&self, line: &Value) {
        control::write_line(self.output, line);
    }

    fn announce(&self, boot_id: &str, started: &str) {
        self.say(&json!({
            "event": "ready",
            "state": "running",
            "name": self.options.name,
            "pid": std::process::id(),
            "boot_id": boot_id,
            "started_at": started,
            "save_restore": save_support(),
            "window": self.window(),
        }));
    }

    /// The window there never is, at the size of the screen.
    fn window(&self) -> Value {
        json!({
            "seq": 0, "open": false, "fullscreen": false, "resizes": false,
            "width": self.size.0, "height": self.size.1,
        })
    }

    fn execute(mut self, mut signals: Signals) -> i32 {
        let (reason, code) = self.live(&mut signals);
        self.guest.cut();
        self.say(&json!({
            "event": "teardown", "reason": reason, "state": "stopped", "paused": false,
        }));
        crate::sys::write_stderr(&format!("sysemble-vm: teardown: {reason}"));
        code
    }

    fn live(&mut self, signals: &mut Signals) -> (&'static str, i32) {
        loop {
            self.take_commands();
            if let Some(signal) = signals.take() {
                let sigint = signal == libc::SIGINT;
                return (if sigint { "sigint" } else { "sigterm" }, 0);
            }
            if self.input_ended {
                return ("stdin-eof", 0);
            }
            if self.stop_requested {
                return ("stop-command", 0);
            }
            match self.guest.poll() {
                MachineState::Running => self.notice_paused(false),
                MachineState::Paused => self.notice_paused(true),
                MachineState::Stopped => return ("guest-stopped", 0),
                MachineState::Failed(why) => {
                    crate::sys::write_stderr(&format!(
                        "sysemble-vm: error: the machine stopped with an error: {why}"
                    ));
                    return ("error", 1);
                }
            }
            if self.go_on() {
                // The commands that waited may be answered at once.
                continue;
            }
            let rest = self.busy.as_ref().map_or(TICK, |busy| {
                busy.due.saturating_duration_since(Instant::now())
            });
            wait_for_any(
                [
                    Some(signals.as_raw_fd()),
                    Some(self.control.as_raw_fd()),
                    self.guest.event_fd(),
                ],
                rest.min(TICK),
            );
        }
    }

    /// QEMU stops the processors by itself when the host's disk is full.
    fn notice_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            crate::sys::write_stderr(&format!(
                "sysemble-vm: warning: the machine {} without being told to{}",
                if paused { "paused" } else { "resumed" },
                if paused {
                    "; is the disk of this host full?"
                } else {
                    ""
                }
            ));
        }
    }

    fn take_commands(&mut self) {
        let taken = self.control.take();
        self.waiting.extend(taken.lines);
        self.input_ended = taken.ended;
        while self.busy.is_none() {
            let Some(line) = self.waiting.pop_front() else {
                return;
            };
            self.handle(&line);
        }
    }

    /// Whether a command that took time is finished with this.
    fn go_on(&mut self) -> bool {
        let Some(mut busy) = self.busy.take() else {
            return false;
        };
        while busy.due <= Instant::now() {
            let Some(mut step) = busy.steps.pop_front() else {
                self.reply(&busy.command, busy.answer);
                return true;
            };
            let wrong = match &mut step.act {
                Act::Nothing => None,
                Act::Input(events) => self.guest.send(events).err(),
                Act::Serial(bytes) => match self.guest.type_in(bytes) {
                    Ok(count) if count == bytes.len() => {
                        busy.stuck = None;
                        None
                    }
                    Ok(count) => {
                        bytes.drain(..count);
                        let since = busy.stuck.get_or_insert_with(Instant::now);
                        if count > 0 {
                            *since = Instant::now();
                        }
                        if since.elapsed() > SERIAL_PATIENCE {
                            Some("the guest does not read its serial port".to_owned())
                        } else {
                            busy.steps.push_front(step);
                            busy.due = Instant::now() + SERIAL_RETRY;
                            continue;
                        }
                    }
                    Err(error) => Some(format!("the serial port: {error}")),
                },
            };
            if let Some(why) = wrong {
                self.refuse(&busy.command, why.into());
                return true;
            }
            busy.due =
                Instant::now() + busy.steps.front().map_or(Duration::ZERO, |next| next.after);
        }
        self.busy = Some(busy);
        false
    }

    fn reply(&self, command: &str, extra: Map<String, Value>) {
        let mut line = extra;
        line.insert("ok".into(), json!(true));
        line.insert("cmd".into(), json!(command));
        line.insert("state".into(), json!("running"));
        line.insert("paused".into(), json!(self.paused));
        self.say(&Value::Object(line));
    }

    fn refuse(&self, command: &str, refusal: Refusal) {
        let mut line = control::refusal(command, &refusal.error);
        if let Some(kind) = refusal.kind {
            line["kind"] = json!(kind);
        }
        match command {
            "save" => line["paused"] = json!(self.paused),
            "window" => line["window"] = self.window(),
            _ => {}
        }
        self.say(&line);
    }

    fn handle(&mut self, line: &str) {
        let object = serde_json::from_str::<Value>(line).unwrap_or_default();
        let Some(command) = object["cmd"].as_str() else {
            let error = "malformed command line: expected one JSON object with \"cmd\"";
            return self.refuse("", error.to_owned().into());
        };
        let done = match command {
            "status" => Ok(Some(self.status())),
            "pause" | "resume" => self.switch(command == "pause").map(|()| Some(Map::new())),
            "stop" => {
                self.stop_requested = true;
                Ok(Some(Map::new()))
            }
            "shutdown" => self.press_power().map(|()| Some(Map::new())),
            "frame" => self.frame(&object).map(Some),
            "keys" => input::keys(&object)
                .map_err(|error| refuse("invalid", error))
                .and_then(|plan| self.begin(command, plan)),
            "pointer" => self
                .look()
                .map_err(Refusal::from)
                .and_then(|_| {
                    input::pointer(&object, self.size).map_err(|error| refuse("invalid", error))
                })
                .and_then(|plan| self.begin(command, plan)),
            "serial" => input::serial(&object)
                .map_err(|error| refuse("invalid", error))
                .and_then(|plan| self.begin(command, plan)),
            "save" => Err(refuse(
                "unsupported",
                "a target's memory cannot be saved on Linux",
            )),
            "window" => {
                // Closing what is not open is done, as on macOS: the runtime
                // has every window closed before it saves a workspace.
                let mut line = if object["action"] == "close" {
                    json!({"ok": true, "cmd": command, "ms": 0})
                } else {
                    control::refusal(command, "a target has no window on Linux")
                };
                line["window"] = self.window();
                if let Some(id) = object["id"].as_i64() {
                    line["id"] = json!(id);
                }
                return self.say(&line);
            }
            _ => Err(format!("unknown command: {command}").into()),
        };
        match done {
            Ok(Some(extra)) => self.reply(command, extra),
            // Its answer comes when it is through.
            Ok(None) => {}
            Err(refusal) => self.refuse(command, refusal),
        }
    }

    fn status(&self) -> Map<String, Value> {
        let mut extra = Map::new();
        let (width, height) = self.size;
        extra.insert(
            "display".into(),
            json!({"width": width, "height": height, "shown": false}),
        );
        extra.insert("window".into(), self.window());
        extra.insert("save_restore".into(), save_support());
        extra
    }

    fn switch(&mut self, pause: bool) -> Result<(), Refusal> {
        if pause {
            self.guest.pause()?;
        } else {
            self.guest.resume()?;
        }
        self.paused = pause;
        Ok(())
    }

    /// The answer says that it was pressed. Whether the guest does anything
    /// about it is seen when the machine ends, or does not.
    fn press_power(&mut self) -> Result<(), Refusal> {
        if self.paused {
            return Err(refuse("paused", "the machine is paused"));
        }
        Ok(self.guest.press_power()?)
    }

    fn begin(&mut self, command: &str, plan: Plan) -> Result<Option<Map<String, Value>>, Refusal> {
        if self.paused {
            return Err(refuse("paused", "the machine is paused"));
        }
        let steps = VecDeque::from(plan.steps);
        self.busy = Some(Busy {
            command: command.to_owned(),
            due: Instant::now() + steps.front().map_or(Duration::ZERO, |first| first.after),
            steps,
            stuck: None,
            answer: plan.answer,
        });
        Ok(None)
    }

    /// Look at the screen, and remember its size.
    fn look(&mut self) -> Result<Option<machine::Picture>, String> {
        let picture = self.guest.picture(&self.options.scratch())?;
        if let Some(picture) = &picture {
            self.size = (picture.width, picture.height);
        }
        Ok(picture)
    }

    fn frame(&mut self, command: &Value) -> Result<Map<String, Value>, Refusal> {
        let path = command["path"]
            .as_str()
            .filter(|path| !path.is_empty())
            .ok_or_else(|| refuse("invalid", "frame needs a string field \"path\""))?;
        let path = Path::new(path);
        if !is_directly_in(path, &self.options.state_dir) {
            return Err(refuse(
                "invalid",
                "the path is not a file in the state directory",
            ));
        }
        let picture = self
            .look()?
            .ok_or_else(|| refuse("no_picture", "no picture yet"))?;
        let seed = seed(&picture);
        let mut extra = Map::new();
        extra.insert("width".into(), json!(picture.width));
        extra.insert("height".into(), json!(picture.height));
        if command["known"].as_str() == Some(&seed) {
            extra.insert("unchanged".into(), json!(true));
        } else {
            crate::state::replace(path, &picture.png)
                .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
            extra.insert("bytes".into(), json!(picture.png.len()));
        }
        extra.insert("seed".into(), json!(seed));
        Ok(extra)
    }
}

fn save_support() -> Value {
    json!({
        "supported": false,
        "kind": "system",
        "system": "Linux",
        "error": "saving a machine's memory is not available on Linux",
    })
}

/// The name of a picture: the same for the same pixels, as long as this helper
/// lives.
fn seed(picture: &machine::Picture) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hasher.write(&picture.png);
    format!(
        "{}x{}-{}-{:016x}",
        picture.width,
        picture.height,
        picture.png.len(),
        hasher.finish()
    )
}

/// A name of its own in that directory, however the directory is spelled.
fn is_directly_in(path: &Path, directory: &Path) -> bool {
    let (Some(parent), Some(_)) = (path.parent(), path.file_name()) else {
        return false;
    };
    let same = || Some(parent.canonicalize().ok()? == directory.canonicalize().ok()?);
    path.is_absolute()
        && (parent == directory || same().unwrap_or(false))
        && !std::fs::symlink_metadata(path).is_ok_and(|found| !found.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::tests::TempDir;
    use machine::Picture;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::{Arc, Mutex, MutexGuard};

    const PATIENCE: Duration = Duration::from_secs(20);

    /// What a pretend machine was told, and what it is to be like.
    struct Script {
        told: Vec<String>,
        state: MachineState,
        picture: Option<Picture>,
        /// How much the serial port still takes.
        room: usize,
        cut: bool,
    }

    struct Pretend(Arc<Mutex<Script>>);

    impl Pretend {
        fn script(&self) -> MutexGuard<'_, Script> {
            self.0.lock().expect("the script")
        }
    }

    impl Guest for Pretend {
        fn poll(&mut self) -> MachineState {
            self.script().state.clone()
        }
        fn event_fd(&self) -> Option<RawFd> {
            None
        }
        fn pause(&mut self) -> Result<(), String> {
            self.script().state = MachineState::Paused;
            Ok(())
        }
        fn resume(&mut self) -> Result<(), String> {
            self.script().state = MachineState::Running;
            Ok(())
        }
        fn press_power(&mut self) -> Result<(), String> {
            self.script().told.push("power".into());
            Ok(())
        }
        fn send(&mut self, events: &[Value]) -> Result<(), String> {
            let mut script = self.script();
            if script.state != MachineState::Running {
                return Err("QEMU refused `input-send-event`: VM not running".into());
            }
            for event in events {
                let data = &event["data"];
                let what = match event["type"].as_str() {
                    Some("key") => data["key"]["data"].to_string(),
                    Some("btn") => data["button"].to_string(),
                    _ => format!("{}={}", data["axis"], data["value"]),
                };
                let down = data["down"]
                    .as_bool()
                    .map_or("", |down| if down { "+" } else { "-" });
                script.told.push(format!("{}{down}", what.replace('"', "")));
            }
            Ok(())
        }
        fn type_in(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let mut script = self.script();
            let count = bytes.len().min(script.room);
            script.room -= count;
            let text = String::from_utf8_lossy(&bytes[..count]).into_owned();
            script.told.push(text);
            Ok(count)
        }
        fn picture(&mut self, _: &Path) -> Result<Option<Picture>, String> {
            Ok(self.script().picture.clone())
        }
        fn cut(&mut self) {
            self.script().cut = true;
        }
    }

    /// A server on a thread of its own, and both ends of its control channel.
    struct Bench {
        directory: TempDir,
        script: Arc<Mutex<Script>>,
        input: Option<UnixStream>,
        lines: std::sync::mpsc::Receiver<Value>,
        server: Option<std::thread::JoinHandle<i32>>,
    }

    impl Bench {
        fn new() -> Self {
            let directory = TempDir::new("target");
            let script = Arc::new(Mutex::new(Script {
                told: Vec::new(),
                state: MachineState::Running,
                picture: None,
                room: usize::MAX,
                cut: false,
            }));
            let (input, inner) = UnixStream::pair().expect("a pair");
            let (outer, output) = UnixStream::pair().expect("a pair");
            let options = TargetOptions {
                state_dir: directory.0.clone(),
                name: "web".into(),
                disk: "/disk".into(),
                cpus: 1,
                memory_mb: 512,
                display: (1280, 800),
                network: None,
                outbound: None,
                storage: Vec::new(),
            };
            let guest = Pretend(Arc::clone(&script));
            let server = std::thread::spawn(move || {
                let signals = Signals::watch().expect("signals");
                let control = ControlChannel::start(File::from(std::os::fd::OwnedFd::from(inner)))
                    .expect("a channel");
                let server = Server::new(&options, guest, control, output.as_raw_fd());
                server.announce("BOOT", "2026-12-25T00:00:00Z");
                server.execute(signals)
            });
            let (sender, lines) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                for line in BufReader::new(outer).lines().map_while(Result::ok) {
                    let value = serde_json::from_str(&line).expect("a line of JSON");
                    if sender.send(value).is_err() {
                        return;
                    }
                }
            });
            Self {
                directory,
                script,
                input: Some(input),
                lines,
                server: Some(server),
            }
        }

        fn begun() -> Self {
            let bench = Self::new();
            assert_eq!(bench.line()["event"], "ready");
            bench
        }

        fn set(&self, change: impl FnOnce(&mut Script)) {
            change(&mut self.script.lock().expect("the script"));
        }

        fn told(&self) -> Vec<String> {
            self.script.lock().expect("the script").told.clone()
        }

        fn write(&self, command: &Value) {
            let mut input = self.input.as_ref().expect("the channel");
            writeln!(input, "{command}").expect("room");
        }

        fn line(&self) -> Value {
            self.lines.recv_timeout(PATIENCE).expect("a line")
        }

        fn ask(&self, command: Value) -> Value {
            self.write(&command);
            self.line()
        }

        /// Its last line and its exit code.
        fn end(&mut self) -> (Value, i32) {
            let last = self.line();
            let code = self.server.take().expect("once").join().expect("no panic");
            assert!(self.script.lock().expect("the script").cut);
            (last, code)
        }
    }

    fn picture(bytes: &[u8], width: u32, height: u32) -> Option<Picture> {
        Some(Picture {
            png: bytes.to_vec(),
            width,
            height,
        })
    }

    #[test]
    fn it_says_that_it_runs_and_what_it_cannot_do() {
        let mut bench = Bench::new();
        let ready = bench.line();
        assert_eq!(ready["event"], "ready");
        assert_eq!(ready["state"], "running");
        assert_eq!(ready["name"], "web");
        assert_eq!(ready["boot_id"], "BOOT");
        assert_eq!(ready["save_restore"]["supported"], false);
        assert_eq!(ready["window"]["open"], false);
        assert_eq!(ready["window"]["width"], 1280);

        let status = bench.ask(json!({"cmd": "status"}));
        assert_eq!(status["ok"], true);
        assert_eq!(status["paused"], false);
        assert_eq!(
            status["display"],
            json!({"width": 1280, "height": 800, "shown": false})
        );

        let window = bench.ask(json!({"cmd": "window", "id": 7, "action": "open"}));
        assert_eq!((&window["ok"], &window["id"]), (&json!(false), &json!(7)));
        assert_eq!(window["window"]["open"], false);
        let save = bench.ask(json!({"cmd": "save", "path": "/m"}));
        assert_eq!(
            (&save["kind"], &save["paused"]),
            (&json!("unsupported"), &json!(false))
        );
        let unknown = bench.ask(json!({"cmd": "dance"}));
        assert_eq!(unknown["error"], "unknown command: dance");
        assert!(bench.ask(json!([1]))["error"]
            .as_str()
            .is_some_and(|error| error.starts_with("malformed command line")));

        assert_eq!(bench.ask(json!({"cmd": "stop"}))["ok"], true);
        let (last, code) = bench.end();
        assert_eq!(
            last,
            json!({"event": "teardown", "reason": "stop-command", "state": "stopped", "paused": false})
        );
        assert_eq!(code, 0);
    }

    #[test]
    fn the_power_button_is_pressed_and_the_guest_does_the_rest() {
        let mut bench = Bench::begun();
        bench.ask(json!({"cmd": "pause"}));
        let refused = bench.ask(json!({"cmd": "shutdown"}));
        assert_eq!(
            (&refused["ok"], &refused["kind"]),
            (&json!(false), &json!("paused"))
        );
        bench.ask(json!({"cmd": "resume"}));
        assert!(bench.told().is_empty(), "{:?}", bench.told());
        assert_eq!(
            bench.ask(json!({"cmd": "shutdown"})),
            json!({"ok": true, "cmd": "shutdown", "state": "running", "paused": false})
        );
        assert_eq!(bench.told(), ["power"]);
        assert_eq!(bench.ask(json!({"cmd": "status"}))["ok"], true);
        bench.set(|script| script.state = MachineState::Stopped);
        let (last, code) = bench.end();
        assert_eq!((&last["reason"], code), (&json!("guest-stopped"), 0));
    }

    #[test]
    fn a_picture_is_written_when_it_is_another_one() {
        let bench = Bench::begun();
        let path = bench.directory.0.join("frame.png");
        let ask = |known: Option<&Value>| {
            let mut command = json!({"cmd": "frame", "path": path});
            if let Some(known) = known {
                command["known"] = known.clone();
            }
            bench.ask(command)
        };
        let none = ask(None);
        assert_eq!(
            (&none["ok"], &none["kind"]),
            (&json!(false), &json!("no_picture"))
        );
        assert!(!path.exists());

        bench.set(|script| script.picture = picture(b"one", 1024, 768));
        let first = ask(None);
        assert_eq!(first["ok"], true, "{first}");
        assert_eq!(
            (&first["width"], &first["height"]),
            (&json!(1024), &json!(768))
        );
        assert_eq!(first["bytes"], 3);
        assert_eq!(std::fs::read(&path).expect("a picture"), b"one");

        std::fs::remove_file(&path).expect("it");
        let same = ask(Some(&first["seed"]));
        assert_eq!(
            (&same["ok"], &same["unchanged"]),
            (&json!(true), &json!(true))
        );
        assert!(!path.exists());
        bench.set(|script| script.picture = picture(b"two", 1024, 768));
        let other = ask(Some(&first["seed"]));
        assert_ne!(other["seed"], first["seed"]);
        assert_eq!(std::fs::read(&path).expect("a picture"), b"two");
        assert_eq!(
            bench.ask(json!({"cmd": "status"}))["display"]["width"],
            1024
        );

        for wrong in ["/etc/passwd", "frame.png", "", "/"] {
            let answer = bench.ask(json!({"cmd": "frame", "path": wrong}));
            assert_eq!(answer["kind"], "invalid", "{wrong}: {answer}");
        }
        std::os::unix::fs::symlink("/etc/passwd", bench.directory.0.join("link")).expect("a link");
        let link = bench.directory.0.join("link");
        assert_eq!(
            bench.ask(json!({"cmd": "frame", "path": link}))["kind"],
            "invalid"
        );
    }

    #[test]
    fn commands_wait_for_the_one_that_takes_time() {
        let bench = Bench::begun();
        bench.write(&json!({"cmd": "keys", "presses": [{"keys": [{"code": 0}]}], "hold_ms": 30, "gap_ms": 30}));
        bench.write(&json!({"cmd": "pointer", "gap_ms": 1, "actions": [
            {"action": "click", "x": 0, "y": 0, "button": "left"},
        ]}));
        bench.write(&json!({"cmd": "status"}));
        let begin = Instant::now();
        let keys = bench.line();
        assert_eq!((&keys["cmd"], &keys["sent"]), (&json!("keys"), &json!(1)));
        assert!(begin.elapsed() >= Duration::from_millis(50));
        let pointer = bench.line();
        assert_eq!(
            (&pointer["cmd"], &pointer["width"]),
            (&json!("pointer"), &json!(1280))
        );
        assert_eq!(bench.line()["cmd"], "status");
        assert_eq!(bench.told(), ["a+", "a-", "x=12", "y=20", "left+", "left-"]);
    }

    #[test]
    fn the_pointer_goes_by_the_screen_as_it_is_now() {
        let bench = Bench::begun();
        bench.set(|script| script.picture = picture(b"small", 640, 480));
        let command = json!({"cmd": "pointer", "actions": [{"action": "move", "x": 700, "y": 1}]});
        let answer = bench.ask(command);
        assert_eq!(answer["kind"], "invalid");
        assert_eq!(
            answer["error"],
            "(700,1) is outside the 640x480 screen; nothing was sent"
        );
        assert!(bench.told().is_empty());
    }

    #[test]
    fn a_paused_machine_takes_no_input_but_can_be_looked_at() {
        let bench = Bench::begun();
        bench.set(|script| script.picture = picture(b"one", 1280, 800));
        assert_eq!(bench.ask(json!({"cmd": "pause"}))["paused"], true);
        for command in [
            json!({"cmd": "keys", "presses": [{"keys": [{"code": 0}]}]}),
            json!({"cmd": "pointer", "actions": []}),
            json!({"cmd": "serial", "data": "YQ=="}),
        ] {
            let answer = bench.ask(command);
            assert_eq!(
                (&answer["ok"], &answer["kind"]),
                (&json!(false), &json!("paused"))
            );
        }
        let path = bench.directory.0.join("f.png");
        assert_eq!(bench.ask(json!({"cmd": "frame", "path": path}))["ok"], true);
        assert_eq!(bench.ask(json!({"cmd": "resume"}))["paused"], false);
        assert_eq!(
            bench.ask(json!({"cmd": "serial", "data": "YQ=="}))["sent"],
            1
        );
        assert_eq!(bench.told(), ["a"]);
    }

    #[test]
    fn a_serial_port_without_room_is_tried_again() {
        let bench = Bench::begun();
        bench.set(|script| script.room = 3);
        bench.write(&json!({"cmd": "serial", "data": "YWJjZGVm"}));
        let deadline = Instant::now() + PATIENCE;
        while bench.told().len() < 3 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        bench.set(|script| script.room = 100);
        let answer = bench.line();
        assert_eq!((&answer["ok"], &answer["sent"]), (&json!(true), &json!(6)));
        assert_eq!(bench.told().concat(), "abcdef");
    }

    #[test]
    fn each_way_to_end_has_its_name_and_its_code() {
        for (state, reason, code) in [
            (MachineState::Stopped, "guest-stopped", 0),
            (MachineState::Failed("QEMU ended".into()), "error", 1),
        ] {
            let mut bench = Bench::begun();
            bench.set(|script| script.state = state);
            let (last, ended) = bench.end();
            assert_eq!((&last["reason"], ended), (&json!(reason), code));
        }
        let mut bench = Bench::begun();
        // What was asked before the end is still answered.
        bench.write(&json!({"cmd": "status"}));
        bench.input = None;
        assert_eq!(bench.line()["cmd"], "status");
        let (last, code) = bench.end();
        assert_eq!((&last["reason"], code), (&json!("stdin-eof"), 0));
    }
}
