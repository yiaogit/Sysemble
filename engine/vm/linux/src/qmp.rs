//! QEMU's monitor protocol over a socket the helper made itself, so there is no
//! file another process could connect to.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Something QEMU reported by itself: `STOP`, `RESUME`, `SHUTDOWN`…
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub name: String,
    pub data: Value,
}

/// Why nothing more can be had from the monitor right now.
enum Trouble {
    Late,
    Gone(String),
}

#[derive(Debug)]
pub struct Qmp {
    socket: UnixStream,
    /// Bytes of a line that is not complete yet.
    partial: Vec<u8>,
    messages: VecDeque<Value>,
    events: VecDeque<Event>,
    /// The number of the last command. An answer that comes after its command
    /// was given up carries an older one and must not be taken for the next.
    last: u64,
    /// Set once the connection is of no more use.
    gone: Option<String>,
}

impl Qmp {
    /// Read the greeting and leave the capabilities phase.
    pub fn open(socket: OwnedFd, timeout: Duration) -> io::Result<Self> {
        let socket = UnixStream::from(socket);
        socket.set_nonblocking(true)?;
        let mut qmp = Self {
            socket,
            partial: Vec::new(),
            messages: VecDeque::new(),
            events: VecDeque::new(),
            last: 0,
            gone: None,
        };
        let deadline = Instant::now() + timeout;
        let greeting = qmp.message(deadline).map_err(|trouble| match trouble {
            Trouble::Late => io::Error::new(io::ErrorKind::TimedOut, "QEMU's monitor is silent"),
            Trouble::Gone(why) => io::Error::new(io::ErrorKind::UnexpectedEof, why),
        })?;
        if greeting.get("QMP").is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("QEMU's monitor did not greet but said {greeting}"),
            ));
        }
        qmp.execute("qmp_capabilities", None, left(deadline))
            .map_err(io::Error::other)?;
        Ok(qmp)
    }

    /// One command and its answer. Events that arrive in between are kept.
    pub fn execute(
        &mut self,
        command: &str,
        arguments: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.execute_with(command, arguments, None, timeout)
    }

    /// `execute`, with a descriptor that QEMU gets a copy of (`getfd`).
    pub fn execute_with(
        &mut self,
        command: &str,
        arguments: Option<Value>,
        descriptor: Option<BorrowedFd<'_>>,
        timeout: Duration,
    ) -> Result<Value, String> {
        let deadline = Instant::now() + timeout;
        self.last += 1;
        let mut request = json!({ "execute": command, "id": self.last });
        if let Some(arguments) = arguments {
            request["arguments"] = arguments;
        }
        let late = || format!("QEMU did not answer `{command}` within {timeout:?}");
        let said = |trouble| match trouble {
            Trouble::Late => late(),
            Trouble::Gone(why) => format!("`{command}`: {why}"),
        };
        self.send(format!("{request}\n").as_bytes(), descriptor, deadline)
            .map_err(said)?;
        loop {
            let mut answer = self.message(deadline).map_err(said)?;
            // A command that could not even be parsed is refused without an id.
            if answer
                .get("id")
                .is_some_and(|id| id.as_u64() != Some(self.last))
            {
                continue;
            }
            if let Some(error) = answer.get("error") {
                let text = error.get("desc").and_then(Value::as_str);
                return Err(format!(
                    "QEMU refused `{command}`: {}",
                    text.map_or_else(|| error.to_string(), str::to_owned)
                ));
            }
            if let Some(value) = answer.get_mut("return") {
                return Ok(value.take());
            }
        }
    }

    /// One line of the human monitor (`info usernet`), and the text it prints.
    pub fn human(&mut self, line: &str, timeout: Duration) -> Result<String, String> {
        let answer = self.execute(
            "human-monitor-command",
            Some(json!({ "command-line": line })),
            timeout,
        )?;
        match answer {
            Value::String(text) => Ok(text),
            other => Err(format!("QEMU answered `{line}` with {other}")),
        }
    }

    /// The oldest event that was not taken yet. Never blocks. An error means the
    /// connection is gone, which is how a QEMU that died shows.
    pub fn next_event(&mut self) -> Result<Option<Event>, String> {
        if self.events.is_empty() {
            self.receive();
        }
        match (self.events.pop_front(), &self.gone) {
            (Some(event), _) => Ok(Some(event)),
            (None, Some(why)) => Err(why.clone()),
            (None, None) => Ok(None),
        }
    }

    /// Wait for this event; others stay for `next_event`.
    pub fn wait_event(&mut self, name: &str, timeout: Duration) -> Result<Event, String> {
        let deadline = Instant::now() + timeout;
        loop {
            self.receive();
            if let Some(at) = self.events.iter().position(|event| event.name == name) {
                return Ok(self.events.remove(at).expect("an event at this position"));
            }
            if let Some(why) = &self.gone {
                return Err(format!("waiting for {name}: {why}"));
            }
            if !self.wait(deadline, libc::POLLIN) {
                return Err(format!("QEMU did not report {name} within {timeout:?}"));
            }
        }
    }

    /// Readable when there may be an event.
    pub fn fd(&self) -> RawFd {
        self.socket.as_raw_fd()
    }

    /// The next message that is not an event.
    fn message(&mut self, deadline: Instant) -> Result<Value, Trouble> {
        loop {
            self.receive();
            if let Some(message) = self.messages.pop_front() {
                return Ok(message);
            }
            if let Some(why) = &self.gone {
                return Err(Trouble::Gone(why.clone()));
            }
            if !self.wait(deadline, libc::POLLIN) {
                return Err(Trouble::Late);
            }
        }
    }

    /// The descriptor goes with the first bytes.
    fn send(
        &mut self,
        mut bytes: &[u8],
        mut descriptor: Option<BorrowedFd<'_>>,
        deadline: Instant,
    ) -> Result<(), Trouble> {
        if let Some(why) = &self.gone {
            return Err(Trouble::Gone(why.clone()));
        }
        while !bytes.is_empty() {
            let written = match descriptor {
                Some(fd) => crate::sys::write_with(&self.socket, bytes, fd),
                None => self.socket.write(bytes),
            };
            match written {
                Ok(written) => {
                    bytes = &bytes[written..];
                    descriptor = None;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if !self.wait(deadline, libc::POLLOUT) {
                        // Half a command is on its way: whatever is sent after
                        // it would be read as its rest.
                        self.lose("QEMU stopped reading its monitor");
                        return Err(Trouble::Late);
                    }
                }
                Err(error) => {
                    // What QEMU said before it left is still worth reading.
                    self.receive();
                    let why = self.lose(&format!("the connection to QEMU broke: {error}"));
                    return Err(Trouble::Gone(why));
                }
            }
        }
        Ok(())
    }

    /// Take in everything that is there, without waiting.
    fn receive(&mut self) {
        let mut chunk = [0; 16 * 1024];
        while self.gone.is_none() {
            match self.socket.read(&mut chunk) {
                Ok(0) => {
                    self.lose("the connection to QEMU is gone");
                }
                Ok(count) => self.take_in(&chunk[..count]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return,
                Err(error) => {
                    self.lose(&format!("the connection to QEMU broke: {error}"));
                }
            }
        }
    }

    /// Cut the bytes into lines, one message each. Only the new bytes are
    /// searched for the end of the line, however long it has become.
    fn take_in(&mut self, mut bytes: &[u8]) {
        while let Some(end) = bytes.iter().position(|byte| *byte == b'\n') {
            self.partial.extend_from_slice(&bytes[..end]);
            bytes = &bytes[end + 1..];
            let line = std::mem::take(&mut self.partial);
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match serde_json::from_slice::<Value>(&line) {
                Ok(message) => self.sort_in(message),
                Err(error) => {
                    self.lose(&format!("QEMU's monitor sent no JSON: {error}"));
                    return;
                }
            }
        }
        self.partial.extend_from_slice(bytes);
    }

    fn sort_in(&mut self, mut message: Value) {
        match message.get("event").and_then(Value::as_str) {
            Some(name) => self.events.push_back(Event {
                name: name.to_owned(),
                data: message.get_mut("data").map(Value::take).unwrap_or_default(),
            }),
            None => self.messages.push_back(message),
        }
    }

    fn lose(&mut self, why: &str) -> String {
        self.gone.get_or_insert_with(|| why.to_owned()).clone()
    }

    /// `false` when the deadline has passed.
    fn wait(&self, deadline: Instant, events: libc::c_short) -> bool {
        let mut entry = libc::pollfd {
            fd: self.fd(),
            events,
            revents: 0,
        };
        loop {
            let rest = left(deadline);
            // One more than the whole milliseconds, or the last one would spin.
            let millis = (rest.as_millis() + 1).min(i32::MAX as u128) as libc::c_int;
            // SAFETY: `entry` is one valid pollfd.
            if unsafe { libc::poll(&mut entry, 1, millis) } > 0 {
                return true;
            }
            if rest.is_zero() {
                return false;
            }
        }
    }
}

fn left(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys;
    use std::io::{BufRead, BufReader};
    use std::thread::JoinHandle;

    const SOON: Duration = Duration::from_secs(10);
    const GREETING: &str = r#"{"QMP": {"version": {}, "capabilities": ["oob"]}}"#;

    /// The other end of the socket. It greets, answers `qmp_capabilities`, and
    /// then does what the test says.
    struct Monitor {
        reader: BufReader<UnixStream>,
    }

    impl Monitor {
        /// The next command: its name, its id and all of it.
        fn command(&mut self) -> (String, u64, Value) {
            let mut line = String::new();
            self.reader.read_line(&mut line).expect("a command");
            let command: Value = serde_json::from_str(&line).expect("JSON");
            (
                command["execute"].as_str().expect("a name").to_owned(),
                command["id"].as_u64().expect("an id"),
                command,
            )
        }

        fn say(&mut self, text: &str) {
            let mut socket = self.reader.get_ref();
            socket.write_all(text.as_bytes()).expect("a listener");
        }

        fn answer(&mut self, value: Value) -> Value {
            let (_, id, command) = self.command();
            self.say(&format!("{}\r\n", json!({ "return": value, "id": id })));
            command
        }
    }

    fn with_monitor(
        script: impl FnOnce(&mut Monitor) + Send + 'static,
    ) -> (io::Result<Qmp>, JoinHandle<()>) {
        let (ours, theirs) = sys::stream_pair().expect("a pair");
        let monitor = std::thread::spawn(move || {
            let mut monitor = Monitor {
                reader: BufReader::new(UnixStream::from(theirs)),
            };
            monitor.say(&format!("{GREETING}\r\n"));
            assert_eq!(monitor.answer(json!({}))["execute"], "qmp_capabilities");
            script(&mut monitor);
        });
        (Qmp::open(ours, SOON), monitor)
    }

    fn opened(script: impl FnOnce(&mut Monitor) + Send + 'static) -> (Qmp, JoinHandle<()>) {
        let (qmp, monitor) = with_monitor(script);
        (qmp.expect("an open monitor"), monitor)
    }

    fn names(qmp: &mut Qmp) -> Vec<String> {
        let mut names = Vec::new();
        while let Ok(Some(event)) = qmp.next_event() {
            names.push(event.name);
        }
        names
    }

    #[test]
    fn a_command_carries_its_arguments_and_gets_its_answer() {
        let (mut qmp, monitor) = opened(|monitor| {
            let command = monitor.answer(json!({ "running": true }));
            assert_eq!(command["arguments"], json!({ "path": "a b" }));
            assert!(monitor.answer(json!({})).get("arguments").is_none());
        });
        assert_eq!(
            qmp.execute("query", Some(json!({ "path": "a b" })), SOON),
            Ok(json!({ "running": true }))
        );
        assert_eq!(qmp.execute("cont", None, SOON), Ok(json!({})));
        monitor.join().expect("the monitor's script");
    }

    #[test]
    fn a_descriptor_goes_with_its_command_and_not_with_the_next() {
        // SAFETY: plain calls on descriptors that this test owns; `recvmsg`
        // gets a message whose parts outlive it.
        fn receive(socket: &UnixStream) -> (String, Option<OwnedFd>) {
            use std::os::fd::FromRawFd;
            let mut bytes = [0_u8; 512];
            let mut control = [0_u64; 8];
            let mut content = libc::iovec {
                iov_base: bytes.as_mut_ptr().cast(),
                iov_len: bytes.len(),
            };
            let (count, passed) = unsafe {
                let mut message: libc::msghdr = std::mem::zeroed();
                message.msg_iov = &mut content;
                message.msg_iovlen = 1;
                message.msg_control = control.as_mut_ptr().cast();
                message.msg_controllen = std::mem::size_of_val(&control) as _;
                let count = libc::recvmsg(socket.as_raw_fd(), &mut message, 0);
                let header = libc::CMSG_FIRSTHDR(&message);
                let passed = (!header.is_null()).then(|| {
                    let fd = libc::CMSG_DATA(header).cast::<RawFd>().read_unaligned();
                    OwnedFd::from_raw_fd(fd)
                });
                (usize::try_from(count).expect("a message"), passed)
            };
            (
                String::from_utf8_lossy(&bytes[..count]).into_owned(),
                passed,
            )
        }
        let (mut qmp, monitor) = opened(|monitor| {
            for number in 0..2 {
                let (line, passed) = receive(monitor.reader.get_ref());
                let command: Value = serde_json::from_str(&line).expect("JSON");
                assert_eq!(passed.is_some(), number == 0, "{line}");
                if let Some(passed) = passed {
                    assert_eq!(command["arguments"], json!({"fdname": "window"}));
                    let mut passed = UnixStream::from(passed);
                    passed.write_all(b"through").expect("the other end");
                }
                let id = &command["id"];
                monitor.say(&format!("{}\r\n", json!({ "return": {}, "id": id })));
            }
        });
        let (ours, theirs) = sys::stream_pair().expect("a pair");
        let answer = qmp.execute_with(
            "getfd",
            Some(json!({"fdname": "window"})),
            Some(std::os::fd::AsFd::as_fd(&theirs)),
            SOON,
        );
        assert_eq!(answer, Ok(json!({})));
        drop(theirs);
        assert_eq!(qmp.execute("cont", None, SOON), Ok(json!({})));
        monitor.join().expect("the monitor's script");
        let mut through = String::new();
        UnixStream::from(ours)
            .read_to_string(&mut through)
            .expect("what came through");
        assert_eq!(through, "through");
    }

    #[test]
    fn a_refusal_says_what_qemu_said() {
        let (mut qmp, monitor) = opened(|monitor| {
            let (_, id, _) = monitor.command();
            monitor.say(&format!(
                "{}\r\n",
                json!({ "error": { "class": "GenericError", "desc": "no such thing" }, "id": id })
            ));
        });
        assert_eq!(
            qmp.execute("frob", None, SOON),
            Err("QEMU refused `frob`: no such thing".into())
        );
        monitor.join().expect("the monitor's script");
    }

    #[test]
    fn events_around_an_answer_are_kept_in_order() {
        let (mut qmp, monitor) = opened(|monitor| {
            monitor.say("{\"event\": \"ONE\", \"data\": {\"n\": 1}}\r\n");
            let (_, id, _) = monitor.command();
            // One write, three messages.
            monitor.say(&format!(
                "{{\"event\": \"TWO\"}}\r\n{{\"return\": {{}}, \"id\": {id}}}\r\n{{\"event\": \"THREE\"}}\r\n"
            ));
        });
        assert_eq!(qmp.execute("stop", None, SOON), Ok(json!({})));
        monitor.join().expect("the monitor's script");
        assert_eq!(
            qmp.next_event(),
            Ok(Some(Event {
                name: "ONE".into(),
                data: json!({ "n": 1 })
            }))
        );
        assert_eq!(names(&mut qmp), ["TWO", "THREE"]);
    }

    #[test]
    fn waiting_for_an_event_leaves_the_others() {
        let (mut qmp, monitor) = opened(|monitor| {
            monitor.say("{\"event\": \"A\"}\r\n{\"event\": \"STOP\"}\r\n{\"event\": \"B\"}\r\n");
        });
        assert_eq!(
            qmp.wait_event("STOP", SOON).map(|event| event.name),
            Ok("STOP".into())
        );
        monitor.join().expect("the monitor's script");
        assert_eq!(names(&mut qmp), ["A", "B"]);
        // Not at once: a child that another test is starting may hold a copy of the
        // monitor's end for a moment.
        assert!(qmp.wait_event("NEVER", SOON).is_err());
        assert!(qmp.next_event().is_err(), "the monitor has left");
    }

    #[test]
    fn a_line_may_arrive_in_pieces_and_be_very_long() {
        let text = "x".repeat(3 << 20);
        let expected = text.clone();
        let (mut qmp, monitor) = opened(move |monitor| {
            for piece in ["{\"event\":", " \"SL", "OW\"}\r", "\n"] {
                monitor.say(piece);
                std::thread::sleep(Duration::from_millis(3));
            }
            let command = monitor.answer(json!(text));
            assert_eq!(command["execute"], "human-monitor-command");
            assert_eq!(command["arguments"]["command-line"], "info usernet");
        });
        assert_eq!(qmp.human("info usernet", SOON), Ok(expected));
        assert_eq!(names(&mut qmp), ["SLOW"]);
        monitor.join().expect("the monitor's script");
    }

    #[test]
    fn once_there_is_no_event_the_descriptor_is_quiet() {
        let (hold, release) = std::sync::mpsc::channel::<()>();
        let (mut qmp, monitor) = opened(move |monitor| {
            // More than one read takes, and half a message at the end.
            let event = format!(
                "{{\"event\": \"E\", \"data\": \"{}\"}}\r\n",
                "x".repeat(700)
            );
            monitor.say(&(event.repeat(100) + "{\"event\": \"LAST\"}\r\n{\"event\""));
            let _ = release.recv();
        });
        qmp.wait_event("LAST", SOON).expect("the last one");
        let deadline = Instant::now() + SOON;
        // The half may come a moment after the rest.
        while qmp.partial.is_empty() && Instant::now() < deadline {
            qmp.receive();
        }
        assert_eq!(names(&mut qmp).len(), 100);
        assert_eq!(qmp.next_event(), Ok(None));
        assert!(!sys::readable(&qmp.socket, Duration::ZERO));
        drop(hold);
        monitor.join().expect("the monitor's script");
    }

    #[test]
    fn a_late_answer_is_not_taken_for_the_next_command() {
        let (mut qmp, monitor) = opened(|monitor| {
            let (_, first, _) = monitor.command();
            let (_, second, _) = monitor.command();
            monitor.say(&format!(
                "{}\r\n{}\r\n",
                json!({ "return": "late", "id": first }),
                json!({ "return": "right", "id": second })
            ));
        });
        let error = qmp
            .execute("slow", None, Duration::from_millis(10))
            .expect_err("no answer yet");
        assert_eq!(error, "QEMU did not answer `slow` within 10ms");
        assert_eq!(qmp.execute("next", None, SOON), Ok(json!("right")));
        monitor.join().expect("the monitor's script");
    }

    #[test]
    fn nothing_to_report_is_not_an_error_and_does_not_block() {
        let (hold, release) = std::sync::mpsc::channel::<()>();
        let (mut qmp, monitor) = opened(move |_| {
            let _ = release.recv();
        });
        assert_eq!(qmp.next_event(), Ok(None));
        let error = qmp
            .wait_event("STOP", Duration::from_millis(5))
            .expect_err("no event");
        assert_eq!(error, "QEMU did not report STOP within 5ms");
        assert!(qmp.fd() > 2);
        drop(hold);
        monitor.join().expect("the monitor's script");
    }

    #[test]
    fn a_qemu_that_died_shows_after_its_last_event() {
        let (mut qmp, monitor) = opened(|monitor| {
            monitor.say("{\"event\": \"SHUTDOWN\"}\r\n{\"event\": \"CUT");
        });
        monitor.join().expect("the monitor's script");
        // The answer never comes, but the event before the end is kept.
        let error = qmp.execute("stop", None, SOON).expect_err("nobody there");
        assert!(error.contains("the connection to QEMU"), "{error}");
        assert_eq!(
            qmp.next_event().map(|event| event.map(|event| event.name)),
            Ok(Some("SHUTDOWN".into()))
        );
        assert!(qmp.next_event().is_err());
        assert!(qmp.wait_event("STOP", SOON).is_err());
        assert!(qmp.human("info status", SOON).is_err());
    }

    #[test]
    fn a_monitor_that_does_not_open_is_reported() {
        let (ours, theirs) = sys::stream_pair().expect("a pair");
        let error = Qmp::open(ours, Duration::from_millis(5)).expect_err("silence");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        drop(theirs);

        let (ours, theirs) = sys::stream_pair().expect("a pair");
        drop(theirs);
        let error = Qmp::open(ours, SOON).expect_err("nobody");
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);

        let (ours, theirs) = sys::stream_pair().expect("a pair");
        UnixStream::from(theirs)
            .write_all(b"{\"hello\": 1}\n")
            .expect("written");
        let error = Qmp::open(ours, SOON).expect_err("no greeting");
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
