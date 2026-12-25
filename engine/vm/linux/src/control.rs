//! The stdin control channel of `serve --control-stdin`: one JSON object per
//! line in, exactly one reply line per command out (`Control.swift`, and the
//! replies in `Serve.swift`).
//!
//! A thread of its own reads the pipe, so that `serve` never waits for it; the
//! channel's descriptor becomes readable when there is something to
//! [`take`](ControlChannel::take).

use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::state::Record;

/// One command, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Pause,
    Resume,
    Stop,
    Status,
    /// `frame`: the picture on the screen, into a file.
    Frame {
        path: String,
        known: Option<String>,
    },
    /// `window`: there is none yet; the caller's number goes into the answer.
    Window {
        id: Option<i64>,
        close: bool,
    },
}

/// One line from the parent. The name goes into the reply, also when the
/// command was not understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub name: String,
    pub action: Result<Action, String>,
}

pub fn parse(line: &str) -> Command {
    let nameless = |error: &str| Command {
        name: String::new(),
        action: Err(format!("malformed command line: {error}")),
    };
    let Ok(Value::Object(object)) = serde_json::from_str(line) else {
        return nameless("expected one JSON object");
    };
    let text = |field: &str| object.get(field).and_then(Value::as_str);
    let Some(name) = text("cmd") else {
        return nameless("missing string field \"cmd\"");
    };
    let action = match name {
        "pause" => Ok(Action::Pause),
        "resume" => Ok(Action::Resume),
        "stop" => Ok(Action::Stop),
        "status" => Ok(Action::Status),
        "frame" => match text("path") {
            Some(path) if !path.is_empty() => Ok(Action::Frame {
                path: path.to_owned(),
                known: text("known").map(str::to_owned),
            }),
            _ => Err("frame needs a string field \"path\"".to_owned()),
        },
        "window" => Ok(Action::Window {
            id: object.get("id").and_then(Value::as_i64),
            close: text("action") == Some("close"),
        }),
        _ => Err(format!("unknown command: {name}")),
    };
    Command {
        name: name.to_owned(),
        action,
    }
}

/// The reply to a command that was carried out. `status` adds `ready`.
pub fn reply(command: &str, record: &Record, millis: u64) -> Value {
    json!({
        "ok": true,
        "cmd": command,
        "ms": millis,
        "state": record.state.as_str(),
        "paused": record.paused,
    })
}

pub fn refusal(command: &str, error: &str) -> Value {
    json!({ "ok": false, "cmd": command, "error": error })
}

pub fn event(name: &str, mut fields: Map<String, Value>) -> Value {
    fields.insert("event".into(), json!(name));
    Value::Object(fields)
}

/// One compact object and a newline. A parent that is gone must not stop the
/// helper, so errors are ignored.
pub fn write_line(output: RawFd, object: &Value) {
    crate::sys::write_ignoring_errors(output, format!("{object}\n").as_bytes());
}

/// What has arrived since it was last asked.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Taken {
    /// Complete lines, without empty ones.
    pub lines: Vec<String>,
    /// The parent closed its end, or died. It stays true.
    pub ended: bool,
}

#[derive(Debug)]
pub struct ControlChannel {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    arrived: Mutex<Taken>,
    /// An eventfd: readable from an arrival until the next `take`.
    wake: File,
}

impl ControlChannel {
    /// Begin to read `input` on a thread that lives until the input ends.
    pub fn start(input: File) -> io::Result<Self> {
        // SAFETY: the new descriptor belongs to nobody else.
        let wake = unsafe {
            let fd = libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            File::from(OwnedFd::from_raw_fd(fd))
        };
        let shared = Arc::new(Shared {
            arrived: Mutex::default(),
            wake,
        });
        let reader = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("sysemble-control".into())
            .stack_size(256 * 1024)
            .spawn(move || reader.read_all(input))?;
        Ok(Self { shared })
    }

    /// Lines and the end are handed over together: a command that came before
    /// the end is never lost, and gets its reply.
    pub fn take(&self) -> Taken {
        let mut count = [0; 8];
        // Before the lock: an arrival after this line wakes the caller again.
        let _ = io::Read::read(&mut &self.shared.wake, &mut count);
        let mut arrived = self.shared.lock();
        Taken {
            lines: std::mem::take(&mut arrived.lines),
            ended: arrived.ended,
        }
    }
}

impl AsRawFd for ControlChannel {
    fn as_raw_fd(&self) -> RawFd {
        self.shared.wake.as_raw_fd()
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Taken> {
        self.arrived.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn announce(&self) {
        let _ = io::Write::write(&mut &self.wake, &1u64.to_ne_bytes());
    }

    /// A line is a command only once its newline is there. What a closing pipe
    /// leaves without one is dropped: acting on half a line would be worse.
    fn read_all(&self, input: File) {
        let mut input = BufReader::new(input);
        let mut line = Vec::new();
        loop {
            match input.read_until(b'\n', &mut line) {
                Ok(_) if line.ends_with(b"\n") => {
                    let text = String::from_utf8_lossy(&line).trim().to_owned();
                    line.clear();
                    if !text.is_empty() {
                        self.lock().lines.push(text);
                        self.announce();
                    }
                }
                // Whoever shares the pipe with us may have made it non-blocking.
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    crate::sys::readable(input.get_ref(), Duration::MAX);
                }
                _ => break,
            }
        }
        self.lock().ended = true;
        self.announce();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn pair() -> (File, File) {
        let (one, two) = crate::sys::stream_pair().expect("a pair");
        (File::from(one), File::from(two))
    }

    /// Take until `enough`, or fail after five seconds.
    fn collect(channel: &ControlChannel, enough: impl Fn(&Taken) -> bool) -> Taken {
        let mut all = Taken::default();
        while !enough(&all) {
            assert!(
                crate::sys::readable(channel, Duration::from_secs(5)),
                "nothing more came after {all:?}"
            );
            let taken = channel.take();
            all.lines.extend(taken.lines);
            all.ended = taken.ended;
        }
        all
    }

    fn error(line: &str) -> (String, String) {
        let command = parse(line);
        (command.name, command.action.expect_err("an error"))
    }

    #[test]
    fn the_commands_are_understood() {
        for (line, action) in [
            (r#"{"cmd":"pause"}"#, Action::Pause),
            (r#"{ "cmd" : "resume", "more": [1] }"#, Action::Resume),
            (r#"{"cmd":"stop"}"#, Action::Stop),
            (r#"{"cmd":"status"}"#, Action::Status),
            (
                r#"{"cmd":"frame","path":"/s/a.png"}"#,
                Action::Frame {
                    path: "/s/a.png".into(),
                    known: None,
                },
            ),
            (
                r#"{"cmd":"frame","path":"/s/a.png","known":"7"}"#,
                Action::Frame {
                    path: "/s/a.png".into(),
                    known: Some("7".into()),
                },
            ),
            (
                r#"{"cmd":"window","id":3,"action":"open","title":"dev","lang":"zh"}"#,
                Action::Window {
                    id: Some(3),
                    close: false,
                },
            ),
            (
                r#"{"cmd":"window","action":"close","cause":"app"}"#,
                Action::Window {
                    id: None,
                    close: true,
                },
            ),
        ] {
            assert_eq!(parse(line).action, Ok(action), "{line}");
        }
        assert_eq!(parse(r#"{"cmd":"pause"}"#).name, "pause");
    }

    #[test]
    fn a_line_that_is_no_command_gets_the_macos_wording() {
        let malformed = "malformed command line: expected one JSON object";
        for line in ["pause", "[]", "\"stop\"", "{\"cmd\":\"stop\"", "{} {}"] {
            assert_eq!(error(line), (String::new(), malformed.into()), "{line}");
        }
        let nameless = "malformed command line: missing string field \"cmd\"";
        for line in ["{}", r#"{"cmd":5}"#, r#"{"cmd":null}"#] {
            assert_eq!(error(line), (String::new(), nameless.into()), "{line}");
        }
        assert_eq!(
            error(r#"{"cmd":"keys"}"#),
            ("keys".into(), "unknown command: keys".into())
        );
        for line in [
            r#"{"cmd":"frame"}"#,
            r#"{"cmd":"frame","path":""}"#,
            r#"{"cmd":"frame","path":1}"#,
        ] {
            assert_eq!(
                error(line),
                ("frame".into(), "frame needs a string field \"path\"".into())
            );
        }
    }

    #[test]
    fn replies_are_one_line_with_sorted_keys_and_plain_slashes() {
        let record = Record::new("/s/logs/serial.log".into()).expect("a record");
        assert_eq!(
            reply("pause", &record, 3).to_string(),
            r#"{"cmd":"pause","ms":3,"ok":true,"paused":false,"state":"starting"}"#
        );
        assert_eq!(
            refusal("a/b", "no\nsuch \"thing\"").to_string(),
            r#"{"cmd":"a/b","error":"no\nsuch \"thing\"","ok":false}"#
        );
        assert_eq!(
            event("ready", Map::new()).to_string(),
            r#"{"event":"ready"}"#
        );
    }

    #[test]
    fn a_line_counts_once_its_newline_is_there() {
        let (mut parent, helper) = pair();
        let channel = ControlChannel::start(helper).expect("a channel");
        parent.write_all(b"{\"a\":").expect("half a line");
        assert!(!crate::sys::readable(&channel, Duration::from_millis(30)));
        assert_eq!(channel.take(), Taken::default());
        parent
            .write_all(b"1}\r\n\n   \n{\"b\":2}\n{\"c\"")
            .expect("the rest");
        let taken = collect(&channel, |all| all.lines.len() == 2);
        assert_eq!(taken.lines, [r#"{"a":1}"#, r#"{"b":2}"#]);
        assert!(!taken.ended);
        drop(parent);
        let taken = collect(&channel, |all| all.ended);
        assert_eq!(taken.lines, [""; 0], "the unfinished line is dropped");
    }

    #[test]
    fn the_end_is_remembered_and_does_not_keep_the_descriptor_readable() {
        let (mut parent, helper) = pair();
        parent.write_all(b"{\"cmd\":\"stop\"}\n").expect("a line");
        drop(parent);
        let channel = ControlChannel::start(helper).expect("a channel");
        let taken = collect(&channel, |all| all.ended);
        assert_eq!(taken.lines, [r#"{"cmd":"stop"}"#]);
        assert!(!crate::sys::readable(&channel, Duration::ZERO));
        assert!(channel.take().ended);
    }

    #[test]
    fn long_lines_and_broken_text_arrive_whole() {
        let (mut parent, helper) = pair();
        let channel = ControlChannel::start(helper).expect("a channel");
        let long = "x".repeat(300_000);
        parent.write_all(long.as_bytes()).expect("the text");
        parent.write_all(b"\n\xff\n").expect("the end of it");
        let taken = collect(&channel, |all| all.lines.len() == 2);
        assert_eq!(taken.lines, [long.as_str(), "\u{fffd}"]);
    }

    #[test]
    fn an_input_that_does_not_block_is_waited_for() {
        let (mut parent, helper) = pair();
        // SAFETY: a plain fcntl on a descriptor this test owns.
        assert_eq!(
            unsafe { libc::fcntl(helper.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) },
            0
        );
        let channel = ControlChannel::start(helper).expect("a channel");
        assert!(!crate::sys::readable(&channel, Duration::from_millis(30)));
        parent.write_all(b"{\"cmd\":").expect("half a line");
        std::thread::sleep(Duration::from_millis(10));
        parent.write_all(b"\"stop\"}\n").expect("the rest");
        let taken = collect(&channel, |all| !all.lines.is_empty());
        assert_eq!(taken.lines, [r#"{"cmd":"stop"}"#]);
        assert!(!taken.ended);
    }

    #[test]
    fn writing_to_a_parent_that_is_gone_changes_nothing() {
        let (parent, helper) = pair();
        drop(parent);
        write_line(helper.as_raw_fd(), &json!({"cmd": "stop"}));
    }
}
