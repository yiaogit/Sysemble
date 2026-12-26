//! A machine's window on the user's screen (design 0037 §6.3): the `window`
//! command, its answers and its events, as the MV contract has them (2.3 to
//! 2.5) and as the macOS helper gives them (`Window.swift`, `Display.swift`).
//!
//! The helper draws nothing. It starts a program with one end of two socket
//! pairs: over one the program gets the machine's picture and gives its input,
//! straight from and to QEMU; the other is the line described below. Closing
//! the window ends the program, and with it both connections. Nothing listens
//! anywhere.
//!
//! The program is started as `PROGRAM --machine-window LINE PICTURE`, two
//! numbers of descriptors. One JSON object per line goes over the first.
//!
//! To the program:
//! - `{"do":"show","title":T,"lang":"zh"|"en","fullscreen":B}`: come up, or to
//!   the front; `fullscreen` only when it is to change.
//! - `{"do":"machine","running":B}`: the machine was paused, or runs again.
//! - `{"do":"close"}`: let go of every key and leave.
//!
//! From the program:
//! - `{"said":"shown"}`: it is on the screen; one for every `show`.
//! - `{"said":"fullscreen","on":B}`: after a `shown`, whenever it changed.
//! - `{"said":"size","width":W,"height":H}`: the guest's picture has changed to
//!   this size, and stayed so for half a second.
//! - `{"said":"typed"|"type_cancelled","chars":N}`: text typed for the user.
//! - `{"said":"leave"}`: the user closed the window; the program ends next.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::control;
use crate::screen::Size;
use crate::state;
use crate::sys::{self, os, ManagedChild};

/// For one command in all: the runtime waits ten seconds.
const PATIENCE: Duration = Duration::from_secs(9);
/// For full screen to settle, within that.
const SETTLING: Duration = Duration::from_secs(5);
/// For the program to leave when it is told to.
const LEAVING: Duration = Duration::from_secs(2);
/// For a program that has closed its line to be gone altogether.
const GOING: Duration = Duration::from_millis(500);
/// A program loses its picture, and ends, when the machine ends. Whether that
/// is why it has gone shows within this time.
const MACHINE_FIRST: Duration = Duration::from_millis(300);
/// More than this in one line is no line of the program's.
const LONGEST_LINE: usize = 64 * 1024;

/// The runtime knows these words and says what they mean for the user.
const NO_WINDOW: &str = "a machine has no window on Linux";
const NO_SCREEN: &str = "no screen";
const NOT_SETTLED: &str = "fullscreen did not settle";

/// Gives QEMU the other end of a picture.
pub type Connect<'a> = dyn FnMut(OwnedFd) -> Result<(), String> + 'a;

#[derive(Debug)]
pub struct Window {
    /// What draws it; without one there is no window.
    program: Option<PathBuf>,
    /// What the program printed.
    log: PathBuf,
    /// Whether the user is logged in where a window can be seen.
    screen: bool,
    seq: u64,
    open: bool,
    ever_open: bool,
    fullscreen: bool,
    size: Size,
    /// The machine is not paused.
    running: bool,
    waiting: VecDeque<Asked>,
    doing: Option<Doing>,
    painter: Option<Painter>,
    /// Lines that wait to be said.
    news: Vec<Value>,
}

#[derive(Debug)]
struct Asked {
    id: Option<i64>,
    order: Order,
}

#[derive(Debug)]
enum Order {
    Open {
        cause: String,
        title: String,
        lang: String,
        fullscreen: Option<bool>,
    },
    Close {
        cause: String,
    },
    /// Refused as it is, but in its turn.
    Wrong(String),
}

#[derive(Debug)]
struct Doing {
    id: Option<i64>,
    cause: String,
    begun: Instant,
    until: Instant,
    stage: Stage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Until the program says that it is on the screen, and then this much of
    /// it.
    Showing(Option<bool>),
    Settling(bool),
    Leaving,
}

/// The program that draws, and the line to it.
#[derive(Debug)]
struct Painter {
    child: ManagedChild,
    line: UnixStream,
    partial: Vec<u8>,
    /// It said that the user closed the window.
    leaving: bool,
    /// It has gone and nobody asked it to; until then it may be the machine.
    gone: Option<Instant>,
}

impl Window {
    pub fn new(size: Size, program: Option<PathBuf>, log: PathBuf) -> Self {
        Self {
            program,
            log,
            screen: graphical_session(),
            seq: 0,
            open: false,
            ever_open: false,
            fullscreen: false,
            size,
            running: true,
            waiting: VecDeque::new(),
            doing: None,
            painter: None,
            news: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn was_ever_open(&self) -> bool {
        self.ever_open
    }

    /// The size of the guest's picture as far as is known.
    pub fn size(&self) -> Size {
        self.size
    }

    /// `window` in answers and events: the `W` of the contract.
    pub fn state(&self) -> Value {
        json!({
            "seq": self.seq,
            "open": self.open,
            "fullscreen": self.fullscreen,
            "resizes": false,
            "width": self.size.0,
            "height": self.size.1,
        })
    }

    /// The guest's picture had this size when it was looked at. Before the
    /// machine is `ready` that is no change of the window's.
    pub fn saw(&mut self, size: Size, ready: bool) {
        if self.size == size {
            return;
        }
        self.size = size;
        if ready {
            self.changed("resize", None);
        }
    }

    /// Whether the machine runs, whoever paused it: nothing is typed into one
    /// that does not.
    pub fn machine_runs(&mut self, running: bool) {
        if self.running != running {
            self.running = running;
            self.tell_whether_it_runs();
        }
    }

    fn tell_whether_it_runs(&mut self) {
        let running = self.running;
        if let Some(painter) = &mut self.painter {
            painter.tell(&json!({"do": "machine", "running": running}));
        }
    }

    /// A `window` command. Its answer comes out of [`go_on`](Self::go_on), in
    /// the order of the commands.
    pub fn ask(&mut self, command: &Value) {
        self.waiting.push_back(Asked {
            id: command["id"].as_i64(),
            order: order(command),
        });
    }

    /// Readable when the program has something to say.
    pub fn fd(&self) -> Option<RawFd> {
        self.painter
            .as_ref()
            .filter(|painter| painter.gone.is_none())
            .map(|painter| painter.line.as_raw_fd())
    }

    /// How long nothing needs to be done unless the program speaks.
    pub fn rest(&self) -> Option<Duration> {
        let gone = self.painter.as_ref().and_then(|painter| painter.gone);
        let doing = self.doing.as_ref().map(|doing| doing.until);
        gone.or(doing)
            .map(|until| until.saturating_duration_since(Instant::now()))
    }

    /// Do what can be done without waiting, and return what is to be said.
    pub fn go_on(&mut self, connect: &mut Connect<'_>) -> Vec<Value> {
        loop {
            self.listen();
            self.look_at_the_clock();
            if self.doing.is_some() {
                break;
            }
            let Some(asked) = self.waiting.pop_front() else {
                break;
            };
            self.begin(asked, connect);
        }
        std::mem::take(&mut self.news)
    }

    fn begin(&mut self, Asked { id, order }: Asked, connect: &mut Connect<'_>) {
        let now = Instant::now();
        let mut doing = Doing {
            id,
            cause: String::new(),
            begun: now,
            until: now + PATIENCE,
            stage: Stage::Leaving,
        };
        match order {
            Order::Wrong(why) => self.finish(&doing, Err(why)),
            Order::Close { cause } => {
                let Some(painter) = &mut self.painter else {
                    // Closing what is not open is done: the runtime has every
                    // window closed before it saves a workspace.
                    return self.finish(&doing, Ok(()));
                };
                painter.tell(&json!({"do": "close"}));
                doing.cause = cause;
                doing.until = now + LEAVING;
                self.doing = Some(doing);
            }
            Order::Open {
                cause,
                title,
                lang,
                fullscreen,
            } => {
                if self.painter.is_none() {
                    match self.start_program(connect) {
                        Ok(painter) => {
                            self.painter = Some(painter);
                            if !self.running {
                                self.tell_whether_it_runs();
                            }
                        }
                        Err(why) => return self.finish(&doing, Err(why)),
                    }
                }
                let mut show = json!({"do": "show", "title": title, "lang": lang});
                if let Some(on) = fullscreen {
                    show["fullscreen"] = json!(on);
                }
                if let Some(painter) = &mut self.painter {
                    painter.tell(&show);
                }
                doing.cause = cause;
                doing.stage = Stage::Showing(fullscreen);
                self.doing = Some(doing);
            }
        }
    }

    fn start_program(&self, connect: &mut Connect<'_>) -> Result<Painter, String> {
        let program = self.program.as_deref().ok_or(NO_WINDOW)?;
        if !self.screen {
            return Err(NO_SCREEN.into());
        }
        let failed = |error: io::Error| format!("cannot start {}: {error}", program.display());
        let (ours, its) = sys::stream_pair().map_err(failed)?;
        let (picture, qemus) = sys::stream_pair().map_err(failed)?;
        let line = UnixStream::from(ours);
        line.set_nonblocking(true).map_err(failed)?;
        connect(qemus)?;
        let descriptors = [its.as_raw_fd(), picture.as_raw_fd()];
        let mut arguments: Vec<OsString> = vec![os("--machine-window")];
        arguments.extend(descriptors.map(|fd| os(fd.to_string())));
        // Its ends are closed here with this function: the end of the program
        // is the end of both connections.
        let child =
            ManagedChild::spawn(program, &arguments, &descriptors, &self.log).map_err(failed)?;
        Ok(Painter {
            child,
            line,
            partial: Vec::new(),
            leaving: false,
            gone: None,
        })
    }

    /// Take in what the program has said, and notice that it is gone.
    fn listen(&mut self) {
        let Some(painter) = &mut self.painter else {
            return;
        };
        let (said, over) = painter.hear();
        for line in said {
            self.heard(&line);
        }
        let Some(painter) = self.painter.as_mut().filter(|_| over) else {
            return;
        };
        // Whoever asks for something now, or did before, is not kept waiting.
        if !painter.leaving && self.doing.is_none() && self.waiting.is_empty() {
            let until = painter
                .gone
                .get_or_insert_with(|| Instant::now() + MACHINE_FIRST);
            if *until > Instant::now() {
                return;
            }
        }
        self.painter_is_gone();
    }

    fn heard(&mut self, said: &Value) {
        match said["said"].as_str() {
            Some("shown") => self.came_up(),
            Some("fullscreen") => self.filled(said["on"] == true),
            Some("size") => {
                let number = |name: &str| said[name].as_u64().and_then(|n| u32::try_from(n).ok());
                if let (Some(width @ 1..), Some(height @ 1..)) = (number("width"), number("height"))
                {
                    self.saw((width, height), true);
                }
            }
            Some(kind @ ("typed" | "type_cancelled")) => {
                let mut event = self.event(kind, Some("window"));
                event["chars"] = json!(said["chars"].as_u64().unwrap_or(0));
                self.news.push(event);
            }
            Some("leave") => {
                if let Some(painter) = &mut self.painter {
                    painter.leaving = true;
                }
            }
            _ => sys::write_stderr(&format!(
                "sysemble-vm: warning: the window program said {said}"
            )),
        }
    }

    fn came_up(&mut self) {
        let Some(mut doing) = self.doing.take() else {
            return;
        };
        let Stage::Showing(wanted) = doing.stage else {
            self.doing = Some(doing);
            return;
        };
        if !self.open {
            self.open = true;
            self.ever_open = true;
            self.changed("open", Some(&doing.cause));
        }
        match wanted {
            Some(on) if on != self.fullscreen => {
                doing.stage = Stage::Settling(on);
                doing.until = doing.until.min(Instant::now() + SETTLING);
                self.doing = Some(doing);
            }
            _ => self.finish(&doing, Ok(())),
        }
    }

    fn filled(&mut self, on: bool) {
        if !self.open || self.fullscreen == on {
            return;
        }
        self.fullscreen = on;
        let kind = if on {
            "fullscreen_enter"
        } else {
            "fullscreen_exit"
        };
        let asked_for = |doing: &mut Doing| doing.stage == Stage::Settling(on);
        match self.doing.take_if(asked_for) {
            Some(doing) => {
                self.changed(kind, Some(&doing.cause));
                self.finish(&doing, Ok(()));
            }
            None => self.changed(kind, Some("window")),
        }
    }

    /// Every way for a window to go ends here.
    fn painter_is_gone(&mut self) {
        let Some(mut painter) = self.painter.take() else {
            return;
        };
        painter.child.end(GOING);
        let doing = self.doing.take();
        let told_to = doing
            .as_ref()
            .filter(|doing| doing.stage == Stage::Leaving)
            .map(|doing| doing.cause.clone());
        let by_the_user = painter.leaving.then(|| "window".to_owned());
        let unasked = told_to.is_none() && by_the_user.is_none();
        let why = format!(
            "the window program ended by itself: {}",
            last_words(&painter.child)
        );
        if unasked {
            sys::write_stderr(&format!("sysemble-vm: warning: {why}"));
        }
        let cause = told_to.or(by_the_user);
        let cause = cause.as_deref().unwrap_or("program");
        if self.open {
            if self.fullscreen {
                self.fullscreen = false;
                self.changed("fullscreen_exit", Some(cause));
            }
            self.open = false;
            self.changed("close", Some(cause));
        }
        match doing {
            Some(doing) if doing.stage == Stage::Leaving => self.finish(&doing, Ok(())),
            Some(doing) if unasked => self.finish(&doing, Err(why)),
            Some(doing) => self.finish(&doing, Err("the window was closed meanwhile".into())),
            None => {}
        }
    }

    fn look_at_the_clock(&mut self) {
        let late = |doing: &mut Doing| doing.until <= Instant::now();
        let Some(doing) = self.doing.take_if(late) else {
            return;
        };
        match doing.stage {
            Stage::Leaving => {
                // It is ended there, whatever it is still doing.
                self.doing = Some(doing);
                self.painter_is_gone();
            }
            Stage::Settling(_) => self.finish(&doing, Err(NOT_SETTLED.into())),
            Stage::Showing(_) if self.open => {
                self.finish(&doing, Err("the window does not answer".into()));
            }
            Stage::Showing(_) => {
                let why = self.painter.take().map_or_else(String::new, |mut painter| {
                    painter.child.end(Duration::ZERO);
                    last_words(&painter.child)
                });
                self.finish(&doing, Err(format!("the window did not come up: {why}")));
            }
        }
    }

    /// The answer to a command, after the events it caused.
    fn finish(&mut self, doing: &Doing, how: Result<(), String>) {
        let mut line = match how {
            Ok(()) => json!({
                "ok": true,
                "cmd": "window",
                "ms": u64::try_from(doing.begun.elapsed().as_millis()).unwrap_or(u64::MAX),
            }),
            Err(why) => control::refusal("window", &why),
        };
        line["window"] = self.state();
        if let Some(id) = doing.id {
            line["id"] = json!(id);
        }
        self.news.push(line);
    }

    /// One change of the state is one number and one event.
    fn changed(&mut self, kind: &str, cause: Option<&str>) {
        self.seq += 1;
        let event = self.event(kind, cause);
        self.news.push(event);
    }

    fn event(&self, kind: &str, cause: Option<&str>) -> Value {
        let mut fields = Map::new();
        fields.insert("kind".into(), json!(kind));
        fields.insert("at".into(), json!(state::utc_now()));
        fields.insert("window".into(), self.state());
        if let Some(cause) = cause {
            fields.insert("cause".into(), json!(cause));
        }
        control::event("window", fields)
    }
}

/// Read one command, with the macOS helper's words for what is wrong with it.
fn order(command: &Value) -> Order {
    let wrong = |why: &str| Order::Wrong(why.to_owned());
    let text = |name: &str| command[name].as_str().map(str::to_owned);
    let cause = text("cause").filter(|cause| ["app", "system"].contains(&cause.as_str()));
    let fullscreen = command.get("fullscreen");
    if fullscreen.is_some_and(|value| !value.is_boolean()) {
        return wrong("window fullscreen must be true or false");
    }
    let open = match command["action"].as_str() {
        Some("open") => true,
        Some("close") => false,
        _ => return wrong("window needs action \"open\" or \"close\""),
    };
    if !open && fullscreen.is_some() {
        return wrong("window close does not take fullscreen");
    }
    let Some(cause) = cause else {
        return wrong("window cause must be \"app\" or \"system\"");
    };
    if !open {
        return Order::Close { cause };
    }
    let Some(title) = text("title") else {
        return wrong("window open needs a string field \"title\"");
    };
    let Some(lang) = text("lang").filter(|lang| ["zh", "en"].contains(&lang.as_str())) else {
        return wrong("window open needs lang \"zh\" or \"en\"");
    };
    Order::Open {
        cause,
        title,
        lang,
        fullscreen: fullscreen.and_then(Value::as_bool),
    }
}

/// The answer to a `window` command of a machine without a screen.
pub fn no_display(command: &Value) -> Value {
    let mut line = control::refusal("window", "this machine has no display");
    if let Some(id) = command["id"].as_i64() {
        line["id"] = json!(id);
    }
    line
}

/// The helper has the session's variables from the runtime, and the runtime
/// from whoever started it.
fn graphical_session() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

fn last_words(child: &ManagedChild) -> String {
    let log = child.log_tail();
    match log.lines().last() {
        Some(line) if !line.trim().is_empty() => line.trim().to_owned(),
        _ => "it said nothing".to_owned(),
    }
}

impl Painter {
    /// A program that is gone or does not read shows elsewhere.
    fn tell(&mut self, what: &Value) {
        let _ = self.line.write_all(format!("{what}\n").as_bytes());
    }

    /// The lines that have come, and whether there will be no more.
    fn hear(&mut self) -> (Vec<Value>, bool) {
        // In this order: what a program that has ended said is all there.
        let mut over = self.child.poll().is_some();
        let mut chunk = [0; 4096];
        loop {
            match self.line.read(&mut chunk) {
                Ok(0) => {
                    over = true;
                    break;
                }
                Ok(count) => self.partial.extend_from_slice(&chunk[..count]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    over = true;
                    break;
                }
            }
            if self.partial.len() > LONGEST_LINE && !self.partial.contains(&b'\n') {
                over = true;
                break;
            }
        }
        let mut lines = Vec::new();
        while let Some(end) = self.partial.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=end).collect();
            if !line.iter().all(u8::is_ascii_whitespace) {
                lines.push(
                    serde_json::from_slice(&line)
                        .unwrap_or_else(|_| json!(String::from_utf8_lossy(&line).trim())),
                );
            }
        }
        (lines, over)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::share::tests::{pretend, word_after, PRETEND};
    use crate::sys::tests::TempDir;
    use std::io::{BufRead, BufReader};
    use std::os::fd::FromRawFd;

    const LONG: Duration = Duration::from_secs(20);
    /// How a pretend program differs from an obedient one.
    const HABITS: &str = "SYSEMBLE_VM_PRETEND_WINDOW";

    /// It repeats to the other end of the picture what the helper tells it,
    /// and says to the helper what comes from there; `end` ends it.
    #[test]
    #[ignore = "a pretend program that other tests run"]
    fn pretend_window_process() {
        if std::env::var_os(PRETEND).is_none() {
            return;
        }
        let descriptor = |number: Option<String>| {
            let number = number.and_then(|number| number.parse().ok());
            // SAFETY: the helper started this process with the two for its own.
            unsafe { UnixStream::from_raw_fd(number.expect("a descriptor")) }
        };
        let line = word_after("--machine-window").expect("the line");
        let picture = descriptor(word_after(&line));
        let line = descriptor(Some(line));
        let habits = std::env::var(HABITS).unwrap_or_default();
        let has = |habit: &str| habits.split(' ').any(|word| word == habit);
        if has("dies") {
            sys::write_stderr("no such display");
            std::process::exit(1);
        }
        let say = |to: &UnixStream, what: &Value| {
            let mut to = to;
            let _ = to.write_all(format!("{what}\n").as_bytes());
        };
        let (from_there, to_helper) = (picture.try_clone(), line.try_clone());
        std::thread::spawn(move || {
            let to_helper = to_helper.expect("a copy");
            for words in BufReader::new(from_there.expect("a copy")).lines() {
                match words.as_deref() {
                    Ok("end") | Err(_) => std::process::exit(3),
                    Ok(words) => {
                        let _ = (&to_helper).write_all(format!("{words}\n").as_bytes());
                    }
                }
            }
        });
        let mut full = false;
        for told in BufReader::new(&line).lines().map_while(Result::ok) {
            let told: Value = serde_json::from_str(&told).expect("JSON");
            say(&picture, &told);
            match told["do"].as_str() {
                Some("show") => {}
                Some("close") if !has("stays") => std::process::exit(0),
                _ => continue,
            }
            say(&line, &json!({"said": "shown"}));
            if let Some(on) = told["fullscreen"].as_bool() {
                if on != full && !has("small") {
                    full = on;
                    say(&line, &json!({"said": "fullscreen", "on": on}));
                }
            }
        }
        std::thread::sleep(LONG);
    }

    struct Bench {
        window: Window,
        _directory: TempDir,
        /// QEMU's end of the last picture.
        picture: Option<BufReader<UnixStream>>,
        qemu_refuses: bool,
    }

    impl Bench {
        fn new(habits: &str) -> Self {
            let directory = TempDir::new("window");
            let first = match habits {
                // Without a word, in its log neither.
                "mute" => "exec sleep 20".into(),
                _ => format!("export {HABITS}='{habits}'"),
            };
            let program = pretend(
                &directory.0,
                "window::tests::pretend_window_process",
                &first,
            );
            let log = directory.0.join("window.log");
            let mut window = Window::new((1280, 800), Some(program), log);
            window.screen = true;
            Self {
                window,
                _directory: directory,
                picture: None,
                qemu_refuses: false,
            }
        }

        /// Go on until something is said.
        fn next(&mut self) -> Vec<Value> {
            let begun = Instant::now();
            loop {
                let picture = &mut self.picture;
                let refuses = self.qemu_refuses;
                let said = self.window.go_on(&mut |socket| {
                    if refuses {
                        return Err("QEMU refused `getfd`: no".into());
                    }
                    *picture = Some(BufReader::new(UnixStream::from(socket)));
                    Ok(())
                });
                if !said.is_empty() {
                    return said;
                }
                assert!(begun.elapsed() < LONG, "nothing was said");
                let rest = self.window.rest().unwrap_or(LONG);
                match &self.window.painter {
                    Some(painter) => {
                        sys::readable(&painter.line, rest.min(Duration::from_millis(100)));
                    }
                    None => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        }

        fn ask(&mut self, command: Value) {
            self.window.ask(&command);
        }

        /// Everything up to and with the answer to `command`.
        fn answer(&mut self, command: Value) -> Vec<Value> {
            self.ask(command);
            let mut all = Vec::new();
            while all
                .last()
                .is_none_or(|line: &Value| line["cmd"] != "window")
            {
                all.extend(self.next());
            }
            all
        }

        fn told(&mut self) -> Value {
            let mut line = String::new();
            let picture = self.picture.as_mut().expect("a picture");
            picture.read_line(&mut line).expect("a line");
            serde_json::from_str(&line).expect("JSON")
        }

        /// What the program is to say, or `end`.
        fn there(&mut self, what: &str) {
            let picture = self.picture.as_mut().expect("a picture");
            let _ = writeln!(picture.get_mut(), "{what}");
        }

        /// The connection to QEMU is closed.
        fn assert_picture_is_gone(&mut self) {
            let mut picture = self.picture.take().expect("a picture");
            let patience = picture.get_ref().set_read_timeout(Some(LONG));
            patience.expect("a time limit");
            let mut rest = String::new();
            while picture.read_line(&mut rest).expect("no more") > 0 {}
        }
    }

    fn open(id: i64, fullscreen: Option<bool>) -> Value {
        let mut command = json!({"cmd": "window", "id": id, "action": "open", "cause": "app",
            "title": "dev", "lang": "zh"});
        if let Some(on) = fullscreen {
            command["fullscreen"] = json!(on);
        }
        command
    }

    fn close(id: i64, cause: &str) -> Value {
        json!({"cmd": "window", "id": id, "action": "close", "cause": cause})
    }

    /// Events as "kind cause seq open fullscreen", answers as "id ok … error".
    fn short(lines: &[Value]) -> Vec<String> {
        let word = |value: &Value| value.as_str().unwrap_or("-").to_owned();
        let short = |line: &Value| {
            let window = &line["window"];
            let state = format!(
                "{} {} {}",
                window["seq"], window["open"], window["fullscreen"]
            );
            match line["event"].as_str() {
                Some(_) => format!("{} {} {state}", word(&line["kind"]), word(&line["cause"])),
                None => {
                    let wrong = line["error"].as_str().map(|why| format!(": {why}"));
                    let wrong = wrong.unwrap_or_default();
                    format!("#{} {} {state}{wrong}", line["id"], line["ok"])
                }
            }
        };
        lines.iter().map(short).collect()
    }

    #[test]
    fn a_window_opens_and_closes() {
        let mut bench = Bench::new("");
        assert_eq!(
            short(&bench.answer(open(1, None))),
            ["open app 1 true false", "#1 true 1 true false"]
        );
        let told = json!({"do": "show", "title": "dev", "lang": "zh"});
        assert_eq!(bench.told(), told);
        // Again: to the front, and nothing has changed.
        assert_eq!(
            short(&bench.answer(open(2, None))),
            ["#2 true 1 true false"]
        );
        assert_eq!(bench.told(), told);
        let lines = bench.answer(close(3, "system"));
        assert_eq!(
            short(&lines),
            ["close system 2 false false", "#3 true 2 false false"]
        );
        assert!(lines[0]["at"].as_str().is_some_and(|at| at.ends_with('Z')));
        assert_eq!(lines[1]["window"]["resizes"], false);
        assert!(lines[1]["ms"].is_u64());
        assert_eq!(bench.told(), json!({"do": "close"}));
        bench.assert_picture_is_gone();
        assert!(bench.window.fd().is_none() && bench.window.rest().is_none());
        assert_eq!(
            short(&bench.answer(close(4, "system"))),
            ["#4 true 2 false false"]
        );
        // And once more, with a program of its own.
        assert_eq!(
            short(&bench.answer(open(5, None))),
            ["open app 3 true false", "#5 true 3 true false"]
        );
    }

    #[test]
    fn full_screen_is_a_change_of_its_own() {
        let mut bench = Bench::new("");
        assert_eq!(
            short(&bench.answer(open(1, Some(true)))),
            [
                "open app 1 true false",
                "fullscreen_enter app 2 true true",
                "#1 true 2 true true"
            ]
        );
        assert_eq!(bench.told()["fullscreen"], true);
        assert_eq!(
            short(&bench.answer(open(2, Some(true)))),
            ["#2 true 2 true true"]
        );
        // The user leaves it, the user goes back.
        bench.there(r#"{"said":"fullscreen","on":false}"#);
        assert_eq!(
            short(&bench.next()),
            ["fullscreen_exit window 3 true false"]
        );
        bench.there(r#"{"said":"fullscreen","on":true}"#);
        assert_eq!(
            short(&bench.next()),
            ["fullscreen_enter window 4 true true"]
        );
        assert_eq!(
            short(&bench.answer(close(3, "system"))),
            [
                "fullscreen_exit system 5 true false",
                "close system 6 false false",
                "#3 true 6 false false"
            ]
        );
    }

    #[test]
    fn what_the_user_does_in_the_window_is_told() {
        let mut bench = Bench::new("");
        bench.answer(open(1, None));
        bench.there(r#"{"said":"typed","chars":312}"#);
        let typed = bench.next();
        assert_eq!(short(&typed), ["typed window 1 true false"]);
        assert_eq!(typed[0]["chars"], 312);
        bench.there(r#"{"said":"size","width":1024,"height":768}"#);
        let resized = bench.next();
        assert_eq!(short(&resized), ["resize - 2 true false"]);
        assert!(resized[0].get("cause").is_none());
        assert_eq!(bench.window.size(), (1024, 768));
        bench.there("nonsense\n{\"said\":\"size\",\"width\":0,\"height\":768}");
        bench.there("{\"said\":\"leave\"}\nend");
        assert_eq!(short(&bench.next()), ["close window 3 false false"]);
        bench.assert_picture_is_gone();
    }

    #[test]
    fn the_program_knows_whether_the_machine_runs() {
        let mut bench = Bench::new("");
        bench.window.machine_runs(false);
        bench.answer(open(1, None));
        let word = |running: bool| json!({"do": "machine", "running": running});
        assert_eq!(bench.told(), word(false));
        assert_eq!(bench.told()["do"], "show");
        bench.window.machine_runs(false);
        bench.window.machine_runs(true);
        assert_eq!(bench.told(), word(true));
        bench.answer(close(2, "app"));
        assert_eq!(bench.told(), json!({"do": "close"}));
        bench.window.machine_runs(false);
    }

    #[test]
    fn a_program_that_ends_by_itself_takes_the_window_with_it() {
        let mut bench = Bench::new("");
        bench.answer(open(1, Some(true)));
        bench.there("end");
        // Nobody closed it, and the events say so.
        assert_eq!(
            short(&bench.next()),
            [
                "fullscreen_exit program 3 true false",
                "close program 4 false false"
            ]
        );
        assert_eq!(
            short(&bench.answer(open(2, None))),
            ["open app 5 true false", "#2 true 5 true false"]
        );
    }

    #[test]
    fn a_program_that_has_gone_may_have_gone_with_the_machine() {
        let mut bench = Bench::new("");
        bench.answer(open(1, None));
        bench.there("end");
        bench.assert_picture_is_gone();
        // Nothing yet: if the machine has ended too, nothing is to be said.
        while bench.window.fd().is_some() {
            assert!(bench.window.go_on(&mut |_| Ok(())).is_empty());
        }
        assert!(bench.window.is_open());
        assert!(bench.window.rest().expect("a time to look again") <= MACHINE_FIRST);
        // But whoever asks is answered at once, and first told what happened.
        assert_eq!(
            short(&bench.answer(open(2, None))),
            [
                "close program 2 false false",
                "open app 3 true false",
                "#2 true 3 true false"
            ]
        );
    }

    #[test]
    fn a_program_that_does_not_come_up_is_a_refusal() {
        let mut bench = Bench::new("dies");
        assert_eq!(
            short(&bench.answer(open(1, None))),
            ["#1 false 0 false false: the window program ended by itself: no such display"]
        );
        let mut bench = Bench::new("mute");
        bench.ask(open(1, None));
        bench.window.go_on(&mut |_| Ok(()));
        let doing = bench.window.doing.as_mut().expect("a window that comes");
        assert!(doing.until - doing.begun == PATIENCE);
        doing.until = Instant::now();
        assert_eq!(
            short(&bench.next()),
            ["#1 false 0 false false: the window did not come up: it said nothing"]
        );
        assert!(bench.window.painter.is_none());

        let mut bench = Bench::new("");
        bench.window.program = Some("/nowhere/window".into());
        let lines = short(&bench.answer(open(1, None)));
        assert!(
            lines[0].starts_with("#1 false 0 false false: cannot start /nowhere/window: "),
            "{lines:?}"
        );
        bench.qemu_refuses = true;
        assert_eq!(
            short(&bench.answer(open(2, None))),
            ["#2 false 0 false false: QEMU refused `getfd`: no"]
        );
    }

    #[test]
    fn full_screen_that_does_not_settle_leaves_the_window() {
        let mut bench = Bench::new("small stays");
        bench.ask(open(1, Some(true)));
        assert_eq!(short(&bench.next()), ["open app 1 true false"]);
        let rest = bench.window.rest().expect("a limit");
        assert!(rest <= SETTLING, "{rest:?}");
        bench.window.doing.as_mut().expect("a change").until = Instant::now();
        assert_eq!(
            short(&bench.next()),
            ["#1 false 1 true false: fullscreen did not settle"]
        );
        // One that is told to leave and stays is ended.
        bench.ask(close(2, "app"));
        assert!(bench.window.go_on(&mut |_| Ok(())).is_empty());
        assert!(bench.window.rest().expect("a limit") <= LEAVING);
        bench.window.doing.as_mut().expect("a close").until = Instant::now();
        assert_eq!(
            short(&bench.next()),
            ["close app 2 false false", "#2 true 2 false false"]
        );
        bench.assert_picture_is_gone();
    }

    #[test]
    fn commands_are_answered_in_their_order_whatever_is_wrong_with_them() {
        let mut bench = Bench::new("");
        bench.ask(open(1, Some(true)));
        bench.ask(json!({"cmd": "window", "id": 2, "action": "close", "cause": "me"}));
        bench.ask(close(3, "app"));
        bench.ask(open(4, None));
        let mut all = Vec::new();
        while all.last().is_none_or(|line: &Value| line["id"] != 4) {
            all.extend(bench.next());
        }
        assert_eq!(
            short(&all),
            [
                "open app 1 true false",
                "fullscreen_enter app 2 true true",
                "#1 true 2 true true",
                "#2 false 2 true true: window cause must be \"app\" or \"system\"",
                "fullscreen_exit app 3 true false",
                "close app 4 false false",
                "#3 true 4 false false",
                "open app 5 true false",
                "#4 true 5 true false",
            ]
        );
    }

    #[test]
    fn without_a_program_or_a_screen_there_is_no_window() {
        let mut bench = Bench::new("");
        bench.window.screen = false;
        assert_eq!(
            short(&bench.answer(open(1, None))),
            ["#1 false 0 false false: no screen"]
        );
        bench.window.program = None;
        assert_eq!(
            short(&bench.answer(open(2, None))),
            ["#2 false 0 false false: a machine has no window on Linux"]
        );
        assert_eq!(
            short(&bench.answer(close(3, "system"))),
            ["#3 true 0 false false"]
        );
        assert!(bench.picture.is_none());
    }

    #[test]
    fn a_command_is_read_as_on_a_mac() {
        for (change, why) in [
            (
                json!({"action": "toggle"}),
                "window needs action \"open\" or \"close\"",
            ),
            (
                json!({"fullscreen": 1}),
                "window fullscreen must be true or false",
            ),
            (
                json!({"action": "close", "fullscreen": true}),
                "window close does not take fullscreen",
            ),
            (
                json!({"cause": "window"}),
                "window cause must be \"app\" or \"system\"",
            ),
            (
                json!({"title": 7}),
                "window open needs a string field \"title\"",
            ),
            (
                json!({"lang": "fr"}),
                "window open needs lang \"zh\" or \"en\"",
            ),
        ] {
            let mut command = open(1, None);
            for (name, value) in change.as_object().expect("an object") {
                command[name] = value.clone();
            }
            let Order::Wrong(said) = order(&command) else {
                panic!("{command} was taken");
            };
            assert_eq!(said, why);
        }
    }

    #[test]
    fn a_picture_of_another_size_is_a_change_once_the_machine_is_ready() {
        let mut window = Window::new((1280, 800), None, "/nowhere".into());
        window.saw((1024, 768), false);
        assert_eq!(window.state()["seq"], 0);
        window.saw((1024, 768), true);
        assert!(window.go_on(&mut |_| Ok(())).is_empty());
        window.saw((800, 600), true);
        assert_eq!(
            short(&window.go_on(&mut |_| Ok(()))),
            ["resize - 1 false false"]
        );
    }
}
