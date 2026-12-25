//! A stand-in for the checker machine, in memory, for tests: it reads the
//! payload off its disk and answers on its serial log the way the real one
//! does, with a scripted machine being judged behind it. Every other machine
//! is started by the stand-in helper it is given.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::super::fake::FakePeerHost;
use super::super::{
    hex_sha256, PeerHost, PeerProcess, PeerSpec, Refused, WindowAction, WindowCause, WindowGone,
    WindowWaiter, SERIAL_LOG,
};
use super::console::{Kind, Line, CHUNK};
use super::payload::{self, Index};
use super::PROTOCOL;

/// How the names of checkers begin.
pub const NAME_PREFIX: &str = "checker:";

/// What is wrong with the checker.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Trouble {
    #[default]
    None,
    /// The helper cannot start it.
    NoStart,
    /// It never says anything.
    Silent,
    /// It says hello in another protocol.
    OtherProtocol,
    /// It takes requests and says nothing to them.
    Deaf,
    /// It stops when it is first asked.
    Dies,
    /// It says it is at work, for ever.
    NeverDone,
    /// Every chunk is broken the first time it is said.
    BreaksOnce,
    /// Chunks are broken every time.
    BreaksAlways,
    /// The bytes are not those of the head.
    WrongBytes,
    /// It answers with a file larger than was asked for.
    TooMuch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Default)]
pub struct FakeCheckerState {
    /// Every checker started.
    pub launched: Vec<PeerSpec>,
    /// How many were stopped.
    pub stopped: usize,
    pub trouble: Trouble,
    /// The payload of the last one started.
    pub payload: Option<Index>,
    /// The key that came with it.
    pub key: Option<Vec<u8>>,
    /// Every request, once however often it was said.
    pub requests: Vec<Value>,
    /// Lines of requests that came, whatever became of them.
    pub asked: u32,
    /// How often a request was said again.
    pub again: u32,
    /// What the commands do in the machine being judged; any other: 0 and
    /// nothing.
    pub commands: BTreeMap<String, Ran>,
    /// The files there.
    pub files: BTreeMap<String, Vec<u8>>,
    /// What its ports answer to a look from outside: the runtime's own
    /// words over the link (`seen`, `by`). Any other port: refused.
    pub ports: BTreeMap<u16, Value>,
    /// What its SSH service offers; `None`: it lets anybody in.
    pub logins: Option<Vec<String>>,
    /// The next answer is this failure: its code, its exit code, its words.
    pub refuse: Option<(String, i32, String)>,
}

/// The stand-in host. Clones share one state.
#[derive(Clone)]
pub struct FakeCheckerHost {
    pub others: FakePeerHost,
    pub state: Arc<Mutex<FakeCheckerState>>,
}

impl FakeCheckerHost {
    pub fn new(others: FakePeerHost) -> Self {
        FakeCheckerHost {
            others,
            state: Arc::default(),
        }
    }

    pub fn with<T>(&self, look: impl FnOnce(&mut FakeCheckerState) -> T) -> T {
        look(
            &mut self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }
}

impl PeerHost for FakeCheckerHost {
    fn launch(
        &self,
        spec: &PeerSpec,
        net: Option<OwnedFd>,
    ) -> Result<Box<dyn PeerProcess>, String> {
        if !spec.name.starts_with(NAME_PREFIX) {
            return self.others.launch(spec, net);
        }
        let index = payload::read(&spec.disk).map_err(|error| error.to_string())?;
        let key = index
            .key
            .as_ref()
            .map(|blob| payload::read_blob(&spec.disk, blob))
            .transpose()
            .map_err(|error| error.to_string())?;
        let nonce = index.nonce.clone();
        let trouble = self.with(|state| {
            state.launched.push(spec.clone());
            state.payload = Some(index);
            state.key = key;
            state.trouble
        });
        if trouble == Trouble::NoStart {
            return Err("the stand-in helper cannot start the checker".to_string());
        }
        let process = FakeChecker {
            host: self.clone(),
            spec: spec.clone(),
            nonce,
            _net: net,
            input: Vec::new(),
            answers: BTreeMap::new(),
            ended: false,
        };
        let _ = fs::write(&spec.log, b"fake checker helper\n");
        let _ = fs::remove_file(spec.dir.join(SERIAL_LOG));
        process.print("[    0.000000] Booting Linux\n");
        match trouble {
            Trouble::Silent => {}
            Trouble::OtherProtocol => process.say(Line::new(Kind::Hello, 0, br#"{"protocol":0}"#)),
            _ => process.say(Line::new(
                Kind::Hello,
                0,
                json!({"protocol": PROTOCOL, "version": "fake"})
                    .to_string()
                    .as_bytes(),
            )),
        }
        Ok(Box::new(process))
    }
}

struct FakeChecker {
    host: FakeCheckerHost,
    spec: PeerSpec,
    nonce: String,
    _net: Option<OwnedFd>,
    input: Vec<u8>,
    /// The head and the streams of what was answered, by request.
    answers: BTreeMap<u64, (Value, Vec<Vec<u8>>)>,
    ended: bool,
}

impl FakeChecker {
    fn print(&self, text: &str) {
        let _ = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.spec.dir.join(SERIAL_LOG))
            .and_then(|mut log| log.write_all(text.as_bytes()));
    }

    fn say(&self, line: Line) {
        self.print(&line.encode(&self.nonce));
    }

    fn take(&mut self, bytes: &[u8]) {
        self.input.extend_from_slice(bytes);
        while let Some(end) = self.input.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.input.drain(..=end).collect();
            if let Some(line) = Line::decode(&line[..end], &self.nonce) {
                self.request(line);
            }
        }
    }

    fn request(&mut self, line: Line) {
        let request: Value = serde_json::from_slice(&line.data).unwrap_or(Value::Null);
        let trouble = self.host.with(|state| {
            state.asked += 1;
            state.trouble
        });
        match trouble {
            Trouble::Deaf => return,
            Trouble::Dies => {
                self.ended = true;
                return;
            }
            _ => self.say(Line::new(Kind::Alive, line.id, b"")),
        }
        if trouble == Trouble::NeverDone {
            return;
        }
        let first = !self.answers.contains_key(&line.id);
        if first {
            let answer = self.host.with(|state| {
                state.requests.push(request.clone());
                answer_to(state, &request)
            });
            self.answers.insert(line.id, answer);
        } else {
            self.host.with(|state| state.again += 1);
        }
        let (head, streams) = self.answers[&line.id].clone();
        let wanted: Option<Vec<(u64, u64)>> = (!first)
            .then(|| serde_json::from_value(request["want"].clone()).ok())
            .flatten();
        self.say(Line::new(Kind::Head, line.id, head.to_string().as_bytes()));
        for (a, stream) in streams.iter().enumerate() {
            for (b, chunk) in stream.chunks(CHUNK).enumerate() {
                let place = (a as u64, b as u64);
                if wanted
                    .as_ref()
                    .is_some_and(|wanted| !wanted.contains(&place))
                {
                    continue;
                }
                let text = Line {
                    kind: Kind::Data,
                    id: line.id,
                    a: place.0,
                    b: place.1,
                    data: chunk.to_vec(),
                }
                .encode(&self.nonce);
                let broken =
                    trouble == Trouble::BreaksAlways || (trouble == Trouble::BreaksOnce && first);
                if broken {
                    // The kernel printed in the middle of it.
                    let (one, two) = text.split_at(text.len() / 2);
                    self.print(&format!("{one}[    9.9] printk\n{two}"));
                } else {
                    self.print(&text);
                }
            }
        }
        self.say(Line::new(Kind::End, line.id, b""));
    }
}

fn moved(bytes: &[u8]) -> Value {
    json!({"bytes": bytes.len(), "sha256": hex_sha256(bytes)})
}

fn stream(name: &str, bytes: &[u8]) -> Value {
    json!({"name": name, "bytes": bytes.len(), "sha256": hex_sha256(bytes)})
}

fn answer_to(state: &mut FakeCheckerState, request: &Value) -> (Value, Vec<Vec<u8>>) {
    let text = |name: &str| request[name].as_str().unwrap_or("").to_string();
    let head = |exit_code: i32, answer: Value, streams: Vec<Value>| {
        json!({
            "exit_code": exit_code,
            "answer": answer,
            "streams": streams,
            "host_keys": [format!("ssh-ed25519 SHA256:boot-{}", request["boot"].as_str().unwrap_or(""))],
        })
    };
    let failure = |code: &str, exit_code: i32, message: &str| {
        let answer = json!({"error": {"code": code, "message": message}});
        (head(exit_code, answer, Vec::new()), Vec::new())
    };
    if let Some((code, exit_code, message)) = state.refuse.take() {
        return failure(&code, exit_code, &message);
    }
    let index = state.payload.clone().expect("a checker that was started");
    match text("op").as_str() {
        "exec" => {
            let Some(command) = index.commands.get(&text("command")) else {
                return failure("internal", 1, "no such command came with the verdict");
            };
            let ran = state.commands.get(command).cloned().unwrap_or(Ran {
                exit_code: 0,
                stdout: Vec::new(),
                stderr: Vec::new(),
            });
            let answer = json!({
                "exit_code": ran.exit_code,
                "stdout_bytes": ran.stdout.len(),
                "stdout_sha256": hex_sha256(&ran.stdout),
                "stdout_dropped": 0,
                "stderr_bytes": ran.stderr.len(),
                "stderr_sha256": hex_sha256(&ran.stderr),
                "stderr_dropped": 0,
                "duration_ms": 1,
            });
            let streams = vec![stream("stdout", &ran.stdout), stream("stderr", &ran.stderr)];
            let mut bytes = vec![ran.stdout, ran.stderr];
            if state.trouble == Trouble::WrongBytes {
                if let Some(first) = bytes[0].first_mut() {
                    *first ^= 1;
                }
            }
            (head(0, answer, streams), bytes)
        }
        "put" => {
            let disk = &state.launched[state.launched.len() - 1].disk;
            match index
                .files
                .get(&text("from"))
                .and_then(|blob| payload::read_blob(disk, blob).ok())
            {
                Some(bytes) => {
                    let answer = moved(&bytes);
                    state.files.insert(text("to"), bytes);
                    (head(0, answer, Vec::new()), Vec::new())
                }
                None => failure("not_found", 21, "the file did not come with the verdict"),
            }
        }
        "get" | "sha256" => {
            let from = text("from") + &text("path");
            let Some(bytes) = state.files.get(&from).cloned() else {
                return failure(
                    "refused",
                    30,
                    &format!("the target could not read `{from}`: No such file or directory"),
                );
            };
            if text("op") == "sha256" {
                return (head(0, moved(&bytes), Vec::new()), Vec::new());
            }
            let mut told = stream("file", &bytes);
            if state.trouble == Trouble::TooMuch {
                told["bytes"] = json!(u64::MAX / 2);
            }
            (head(0, moved(&bytes), vec![told]), vec![bytes])
        }
        "probe_tcp" => {
            let port = request["port"]
                .as_u64()
                .and_then(|port| port.try_into().ok());
            let mut said = port
                .and_then(|port: u16| state.ports.get(&port).cloned())
                .unwrap_or_else(|| json!({"seen": "closed", "by": "reset"}));
            said["elapsed_ms"] = json!(12);
            (head(0, said, Vec::new()), Vec::new())
        }
        "probe_ssh" => {
            let said = match &state.logins {
                Some(names) => json!({"seen": "methods", "offered": names, "elapsed_ms": 12}),
                None => json!({"seen": "let_in", "elapsed_ms": 12}),
            };
            (head(0, said, Vec::new()), Vec::new())
        }
        _ => failure("usage", 2, "no such operation"),
    }
}

impl PeerProcess for FakeChecker {
    fn wait_started(&mut self, _timeout: Duration) -> Result<String, String> {
        Ok(crate::oplog::now_timestamp())
    }

    fn ask(
        &mut self,
        question: &Value,
        _timeout: Duration,
    ) -> Result<Value, Result<Refused, String>> {
        if self.ended {
            return Err(Err("helper closed its stdout".to_string()));
        }
        match question["cmd"].as_str() {
            Some("serial") => {
                let bytes = question["data"]
                    .as_str()
                    .and_then(|data| sysemble_api::base64_decode(data).ok())
                    .unwrap_or_default();
                self.take(&bytes);
                Ok(json!({"ok": true, "cmd": "serial", "sent": bytes.len()}))
            }
            Some("status") => Ok(json!({"ok": true, "cmd": "status", "paused": false})),
            _ => Err(Ok(Refused {
                message: "the checker is asked only over its serial port".to_string(),
                kind: None,
            })),
        }
    }

    fn send_window(
        &mut self,
        _id: u64,
        _action: WindowAction<'_>,
        _cause: WindowCause,
    ) -> Result<WindowWaiter, WindowGone> {
        Err(WindowGone)
    }

    fn exited(&mut self) -> Option<Option<i32>> {
        self.ended.then_some(Some(0))
    }

    fn stop(&mut self) -> Option<i32> {
        if !self.ended {
            self.ended = true;
            self.host.with(|state| state.stopped += 1);
        }
        Some(0)
    }

    fn pid(&self) -> u32 {
        4343
    }

    fn log_tail(&self) -> String {
        "fake checker helper".to_string()
    }
}
