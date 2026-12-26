//! The checker of a sealed verdict on a peer target (docs/plan/MP2b-contract.md):
//! a second, minimal machine that holds the SSH client, so that `copy`,
//! `assert exec` and `assert file_sha256` work where the host is not to speak
//! SSH to what is being judged.
//!
//! * [`image`] — which image, and whether it may be used.
//! * [`payload`] — what it needs for this verdict, at the end of its disk.
//! * [`console`] — how it is asked and how it answers.
//! * [`link`] — the only way between it and the machine being judged.
//! * [`link_look`] — asking over it what one port of that machine does.
//! * [`Checker`] — one of them, from its start to its end.
//!
//! The machine itself is a peer target like any other to [`PeerDriver`] and
//! the helper. What it says is believed no further than what a peer target's
//! SSH service says: a line that is not of the protocol is noise, an answer
//! that is not whole is none.

pub mod console;
pub mod fake;
pub mod image;
pub mod link;
pub mod link_look;
pub mod payload;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sysemble_api::{OutsideProbeRecord, TargetDefinition, COPY_MAX_BYTES};

use super::net::ports::PortProbe;
use super::{PeerDriver, PeerReach};
use crate::exec::Forward;
use crate::target::driver::{
    DownReport, DriverError, DriverErrorKind, ExecReport, Frame, Login, Moved, SerialChunk,
    StatusReport, StopReason, TargetDriver, TextBuffer, UpReport, OUTPUT_MAX,
};
use crate::target::launch::{translate, Instance, LaunchSpec, Seat};
use crate::target::outside::{probe_of, Question};
use crate::target::wire;
use console::{Kind, Line, Reader, CHUNK};
use link::{Link, LinkStats};
use link_look::LookStats;

/// What the runtime and the program in the checker agree on.
pub const PROTOCOL: u64 = 2;
pub const MEMORY_MB: u64 = 512;
pub const CPUS: u32 = 1;
/// The port the checker takes the runtime's connections at, on its own card.
pub const LINK_PORT: u16 = 2222;
/// Its directory below the verdict's runner directory.
pub const CHECKER_DIR: &str = "checker";

/// At most this many chunks are asked for again in one request.
const WANT_MAX: usize = 256;
/// The checker may print this much besides what it was asked for.
const NOISE_ALLOWANCE: u64 = 16 * 1024 * 1024;
const LOOK: Duration = Duration::from_millis(10);

/// How long the runtime waits for a checker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patience {
    /// From its start to the first thing it says.
    pub hello: Duration,
    /// Without anything from it before it is asked again.
    pub silence: Duration,
    /// How often in a row it is asked again.
    pub tries: u32,
    /// After the limit of the step itself.
    pub grace: Duration,
    /// For everything of an answer to have come, after its head.
    pub transfer: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Patience {
            hello: Duration::from_secs(90),
            silence: Duration::from_secs(5),
            tries: 6,
            grace: Duration::from_secs(30),
            transfer: Duration::from_secs(600),
        }
    }
}

/// Why the checker cannot be used now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotReady {
    /// The verdict was cancelled while waiting for it.
    Cancelled,
    /// It is of no use any more; why, for a person.
    Broken(String),
}

/// What one request was and what came of it, for the evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Transcript {
    /// `checker` when this was a look from outside, which the checker makes
    /// itself; everything else is done inside the machine being judged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<&'static str>,
    /// What was asked: never a secret, a command by its digest.
    pub request: Value,
    /// The tool's answer as it gave it; `null` when there was none.
    pub answer: Value,
    pub exit_code: Option<i32>,
    /// The host keys the machine being judged has shown in this boot.
    pub host_keys: Vec<String>,
    /// How often it was asked again.
    pub asked_again: u32,
    pub duration_ms: u64,
}

/// The host keys of one boot of the machine being judged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BootKeys {
    /// Counted over the whole verdict, all its executions.
    pub boot: u32,
    pub host_keys: Vec<String>,
}

/// What the checker as a whole did, for the evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub requests: u64,
    /// From its start to the first thing it said.
    pub answered_after_ms: Option<u64>,
    pub boots: Vec<BootKeys>,
    pub link: LinkStats,
    /// `None` when the check names no port.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ports: Option<LookStats>,
    pub broken: Option<String>,
}

/// The head of an answer.
#[derive(Debug, Clone, Deserialize)]
struct Head {
    exit_code: i32,
    answer: Value,
    #[serde(default)]
    streams: Vec<Stream>,
    #[serde(default)]
    host_keys: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct Stream {
    name: String,
    bytes: u64,
    sha256: String,
}

impl Stream {
    fn chunks(&self) -> u64 {
        self.bytes.div_ceil(CHUNK as u64)
    }
}

struct Talk {
    reader: Reader,
    next_id: u64,
    answered_after: Option<Duration>,
}

/// One checker machine.
pub struct Checker {
    driver: PeerDriver,
    instance: Instance,
    nonce: String,
    patience: Patience,
    started: Instant,
    /// Dropped before the machines are: nothing is carried to a machine
    /// that is being stopped.
    link: Mutex<Option<Link>>,
    link_stats: Mutex<(LinkStats, Option<LookStats>)>,
    talk: Mutex<Talk>,
    broken: Mutex<Option<String>>,
    /// The boots of the machine being judged it was led to, and the keys
    /// seen in each.
    boots: Mutex<Vec<BootKeys>>,
    transcript: Mutex<Option<Transcript>>,
    /// Files brought out, by the name they are taken by.
    out: Mutex<BTreeMap<String, Vec<u8>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The launch of a checker: what [`PeerDriver`] goes by.
fn launch_spec(instance: &Instance) -> Result<LaunchSpec, String> {
    let definition: TargetDefinition = serde_json::from_value(json!({
        "apiVersion": "sysemble.dev/target/v1",
        "image": "checker.img",
        "arch": "aarch64",
        "backend": "peer",
        "cpus": CPUS,
        "memory_mb": MEMORY_MB,
    }))
    .map_err(|error| error.to_string())?;
    Ok(translate(
        &definition,
        instance,
        &|path| path.to_string(),
        &Seat {
            slot: 1,
            nics: Vec::new(),
            clock_offset_ms: 0,
        },
    ))
}

impl Checker {
    /// Start one: `driver` is a preloaded peer driver on a directory whose
    /// disk is in place and has its payload, with `nonce` in it. Does not
    /// wait for the machine to answer.
    ///
    /// Always gives a checker: one that did not start is broken, says why at
    /// every step that needs it, and the rest of the check is judged.
    pub fn start(driver: PeerDriver, nonce: &str, patience: Patience) -> Arc<Checker> {
        Checker::start_naming(driver, nonce, patience, BTreeSet::new())
    }

    /// The same, and the ports `named` of the machine being judged may be
    /// looked at.
    pub fn start_naming(
        driver: PeerDriver,
        nonce: &str,
        patience: Patience,
        named: BTreeSet<u16>,
    ) -> Arc<Checker> {
        let driver = driver.with_network(Some(LINK_PORT));
        let instance = Instance::generate();
        let begun = launch_spec(&instance)
            .and_then(|launch| driver.up(&launch).map_err(|error| error.message))
            .and_then(|_| {
                let socket = driver
                    .network_socket(&instance)
                    .map_err(|error| error.message)?;
                Link::start_naming(socket, named)
                    .map_err(|error| format!("its link cannot be made: {error}"))
            });
        let (link, broken) = match begun {
            Ok(link) => (Some(link), None),
            Err(why) => (None, Some(format!("did not start: {why}"))),
        };
        let checker = Checker {
            talk: Mutex::new(Talk {
                reader: Reader::new(driver.serial_path(), nonce),
                next_id: 1,
                answered_after: None,
            }),
            driver,
            instance,
            nonce: nonce.to_string(),
            patience,
            started: Instant::now(),
            link: Mutex::new(link),
            link_stats: Mutex::default(),
            broken: Mutex::new(None),
            boots: Mutex::new(Vec::new()),
            transcript: Mutex::new(None),
            out: Mutex::new(BTreeMap::new()),
        };
        if let Some(why) = broken {
            checker.break_with(why);
        }
        Arc::new(checker)
    }

    /// Why it is of no use, when it is not: begins with `the checker machine`.
    pub fn broken(&self) -> Option<String> {
        lock(&self.broken).clone()
    }

    /// It is of no use from now on, and is stopped.
    fn break_with(&self, why: String) -> String {
        let why = format!("the checker machine {why}");
        lock(&self.broken).get_or_insert_with(|| why.clone());
        self.stop();
        why
    }

    /// Stop the link and the machine. What it wrote stays until its
    /// directory is removed.
    pub fn stop(&self) {
        if let Some(link) = lock(&self.link).take() {
            // Counted once every connection has ended.
            let (carried, looked) = link.stats_at_the_end();
            *lock(&self.link_stats) = (carried, Some(looked));
        }
        let _ = self.driver.down(&self.instance, true, StopReason::Down);
    }

    /// Wait until it has said something. `keep_going` is asked meanwhile.
    pub fn wait_ready(&self, keep_going: &dyn Fn() -> bool) -> Result<(), NotReady> {
        let broken = |why: String| NotReady::Broken(self.break_with(why));
        if let Some(why) = self.broken() {
            return Err(NotReady::Broken(why));
        }
        let mut talk = lock(&self.talk);
        while talk.answered_after.is_none() {
            let lines = talk
                .reader
                .poll()
                .map_err(|error| broken(format!("cannot be read: {error}")))?;
            if let Some(hello) = lines.iter().find(|line| line.kind == Kind::Hello) {
                let said: Value = serde_json::from_slice(&hello.data).unwrap_or(Value::Null);
                if said["protocol"].as_u64() != Some(PROTOCOL) {
                    return Err(broken("speaks another protocol".to_string()));
                }
                talk.answered_after = Some(self.started.elapsed());
                break;
            }
            if !keep_going() {
                return Err(NotReady::Cancelled);
            }
            if !self.driver.is_running(&self.instance) {
                return Err(broken("stopped before it was up".to_string()));
            }
            if self.started.elapsed() >= self.patience.hello {
                return Err(broken(format!(
                    "said nothing within {} s of its start",
                    self.patience.hello.as_secs()
                )));
            }
            if talk.reader.read_so_far() > NOISE_ALLOWANCE {
                return Err(broken("printed without end".to_string()));
            }
            std::thread::sleep(LOOK);
        }
        Ok(())
    }

    /// The last request, once.
    pub fn take_transcript(&self) -> Option<Transcript> {
        lock(&self.transcript).take()
    }

    pub fn summary(&self) -> Summary {
        let talk = lock(&self.talk);
        let (link, ports) = match lock(&self.link).as_ref() {
            Some(link) => (link.stats(), Some(link.look_stats())),
            None => lock(&self.link_stats).clone(),
        };
        Summary {
            requests: talk.next_id - 1,
            answered_after_ms: talk.answered_after.map(|after| after.as_millis() as u64),
            boots: lock(&self.boots).clone(),
            link,
            ports: ports.filter(|ports| !ports.named.is_empty()),
            broken: self.broken(),
        }
    }

    /// The end of what it printed that was not of the protocol.
    pub fn noise(&self) -> Vec<u8> {
        let mut talk = lock(&self.talk);
        let _ = talk.reader.poll();
        talk.reader.noise()
    }

    /// Ask for one thing and take its whole answer. An error is the
    /// checker's own: what the machine being judged answered, a refusal of
    /// its included, is in the head.
    fn ask(
        &self,
        mut request: Value,
        limit: Duration,
        streams_max: u64,
    ) -> Result<(Head, Vec<Vec<u8>>), DriverError> {
        let began = Instant::now();
        let boot = {
            let boots = lock(&self.boots);
            boots.len()
        };
        request["boot"] = json!(boot.to_string());
        request["timeout_s"] = json!(limit.as_secs().max(1));
        let mut asked_again = 0;
        let asked = match self.broken() {
            Some(why) => Err(why),
            None => self
                .exchange(&request, limit, streams_max, &mut asked_again)
                .map_err(|why| self.break_with(why)),
        };
        let head = asked.as_ref().ok().map(|(head, _)| head);
        if let (Some(head), Some(last)) = (head, lock(&self.boots).last_mut()) {
            last.host_keys = head.host_keys.clone();
        }
        let outside = request["op"]
            .as_str()
            .is_some_and(|op| op.starts_with("probe_"));
        *lock(&self.transcript) = Some(Transcript {
            from: outside.then_some("checker"),
            request,
            answer: match &asked {
                Ok((head, _)) => head.answer.clone(),
                Err(_) => Value::Null,
            },
            exit_code: head.map(|head| head.exit_code),
            host_keys: head.map(|head| head.host_keys.clone()).unwrap_or_default(),
            asked_again,
            duration_ms: began.elapsed().as_millis() as u64,
        });
        // Never a timeout: that would be the machine being judged's, and a
        // `fail` (contract item 11).
        asked.map_err(|why| DriverError::new(DriverErrorKind::Internal, why))
    }

    fn exchange(
        &self,
        request: &Value,
        limit: Duration,
        streams_max: u64,
        asked_again: &mut u32,
    ) -> Result<(Head, Vec<Vec<u8>>), String> {
        let mut talk = lock(&self.talk);
        let id = talk.next_id;
        talk.next_id += 1;
        // Whatever is left of the answer before.
        talk.reader
            .poll()
            .map_err(|error| format!("cannot be read: {error}"))?;
        // Every byte comes in base64, may be sent twice over, and a little
        // else is printed.
        let allowance = talk
            .reader
            .read_so_far()
            .saturating_add(NOISE_ALLOWANCE)
            .saturating_add(streams_max.saturating_mul(3));
        self.send(id, request)?;
        let asked = Instant::now();
        let mut last_said = Instant::now();
        let mut last_sent = Instant::now();
        let mut in_a_row = 0;
        let mut whole = Assembly::new(streams_max);
        let mut head_at: Option<Instant> = None;
        loop {
            let lines = talk
                .reader
                .poll()
                .map_err(|error| format!("cannot be read: {error}"))?;
            let mut ended = false;
            for line in lines.into_iter().filter(|line| line.id == id) {
                last_said = Instant::now();
                match line.kind {
                    Kind::Head => {
                        whole.head(&line.data)?;
                        head_at.get_or_insert_with(Instant::now);
                    }
                    Kind::Data => {
                        if whole.chunk(line)? {
                            in_a_row = 0;
                        }
                    }
                    Kind::End => ended = true,
                    // It is at work: nothing was lost so far.
                    Kind::Alive => {
                        if head_at.is_none() {
                            in_a_row = 0;
                        }
                    }
                    Kind::Hello | Kind::Request => {}
                }
            }
            if whole.complete() {
                return whole.finish();
            }
            if !self.driver.is_running(&self.instance) {
                return Err("stopped while it was at work".to_string());
            }
            if talk.reader.read_so_far() > allowance {
                return Err("printed far more than it was asked for".to_string());
            }
            let silent = last_said.elapsed().min(last_sent.elapsed()) >= self.patience.silence;
            if ended || silent {
                if in_a_row >= self.patience.tries {
                    return Err(if whole.head.is_some() {
                        "did not get its whole answer through".to_string()
                    } else {
                        "stopped answering".to_string()
                    });
                }
                in_a_row += 1;
                *asked_again += 1;
                let mut again = request.clone();
                // A checker that never got the request does all of it.
                again["want"] = json!(whole.missing());
                self.send(id, &again)?;
                last_sent = Instant::now();
            }
            match head_at {
                None if asked.elapsed() >= limit + self.patience.grace => {
                    return Err(format!(
                        "did not answer within {} s of the step's own limit",
                        self.patience.grace.as_secs()
                    ));
                }
                Some(at) if at.elapsed() >= self.patience.transfer => {
                    return Err(format!(
                        "did not get its answer through within {} s",
                        self.patience.transfer.as_secs()
                    ));
                }
                _ => {}
            }
            std::thread::sleep(LOOK);
        }
    }

    fn send(&self, id: u64, request: &Value) -> Result<(), String> {
        let line = Line::new(Kind::Request, id, request.to_string().as_bytes());
        self.driver
            .serial_write(&self.instance, line.encode(&self.nonce).as_bytes())
            .map(|_| ())
            .map_err(|error| format!("could not be asked: {}", error.message))
    }

    fn put(&self, from: &str, to: &str, timeout: Duration) -> Result<Moved, DriverError> {
        // The checker knows the files by their path under `/work`.
        let name = from.strip_prefix("/work/").unwrap_or(from);
        let request = json!({"op": "put", "from": name, "to": to});
        let (head, _) = self.ask(request, timeout, 0)?;
        wire::moved(head.read()?)
    }

    fn get(&self, from: &str, to: &str, timeout: Duration) -> Result<Moved, DriverError> {
        let request = json!({"op": "get", "from": from, "max_bytes": COPY_MAX_BYTES});
        let (head, mut streams) = self.ask(request, timeout, COPY_MAX_BYTES)?;
        let moved = wire::moved(head.read()?)?;
        let bytes = head.stream("file", &mut streams, moved.bytes, &moved.sha256)?;
        lock(&self.out).insert(to.to_string(), bytes);
        Ok(moved)
    }

    fn exec(&self, command: &str, timeout: Duration) -> Result<ExecReport, DriverError> {
        let request = json!({"op": "exec", "command": payload::command_name(command)});
        let (head, mut streams) = self.ask(request, timeout, 2 * OUTPUT_MAX)?;
        let mut report = wire::exec_report(head.read()?, timeout)?;
        report.stdout = head.stream(
            "stdout",
            &mut streams,
            report.stdout_bytes,
            &report.stdout_sha256,
        )?;
        report.stderr = head.stream(
            "stderr",
            &mut streams,
            report.stderr_bytes,
            &report.stderr_sha256,
        )?;
        Ok(report)
    }

    fn sha256(&self, path: &str, timeout: Duration) -> Result<Moved, DriverError> {
        let (head, _) = self.ask(json!({"op": "sha256", "path": path}), timeout, 0)?;
        wire::moved(head.read()?)
    }

    /// Look at the machine being judged from the checker (design 0035).
    fn look(&self, question: Question) -> Result<OutsideProbeRecord, DriverError> {
        let request = question.request().ok_or_else(|| {
            DriverError::new(
                DriverErrorKind::Unsupported,
                "the checker machine is not asked this",
            )
        })?;
        let (head, _) = self.ask(request, question.limit(), 0)?;
        question.read(head.read()?)
    }

    /// A name for the next file brought out, and where the driver is told
    /// to put it: the same, it stays in the runtime's memory.
    pub fn outbox(&self) -> (String, String) {
        let name = format!("out-{}", lock(&self.talk).next_id);
        (name.clone(), name)
    }

    pub fn take_out(&self, name: &str) -> Option<Vec<u8>> {
        lock(&self.out).remove(name)
    }
}

impl Drop for Checker {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Head {
    /// The tool's answer, read as one from a workspace is.
    fn read(&self) -> Result<Value, DriverError> {
        wire::read_answer(self.exit_code, self.answer.to_string().as_bytes())
    }

    /// The bytes of the stream `name`, when they are what the tool said.
    fn stream(
        &self,
        name: &str,
        streams: &mut [Vec<u8>],
        bytes: u64,
        sha256: &str,
    ) -> Result<Vec<u8>, DriverError> {
        self.streams
            .iter()
            .position(|stream| {
                stream.name == name && stream.bytes == bytes && stream.sha256 == sha256
            })
            .map(|index| std::mem::take(&mut streams[index]))
            .ok_or_else(|| {
                DriverError::malformed(format!("`{name}` did not come as the tool said"))
            })
    }
}

/// An answer as it comes in.
struct Assembly {
    streams_max: u64,
    head: Option<Head>,
    chunks: BTreeMap<(u64, u64), Vec<u8>>,
}

impl Assembly {
    fn new(streams_max: u64) -> Self {
        Assembly {
            streams_max,
            head: None,
            chunks: BTreeMap::new(),
        }
    }

    fn head(&mut self, data: &[u8]) -> Result<(), String> {
        if self.head.is_some() {
            return Ok(());
        }
        let head: Head = serde_json::from_slice(data)
            .map_err(|_| "gave an answer that cannot be read".to_string())?;
        let mut total = 0u64;
        for stream in &head.streams {
            total = total.saturating_add(stream.bytes);
        }
        if total > self.streams_max || head.streams.len() > 2 {
            return Err("answered with more than it was asked for".to_string());
        }
        self.head = Some(head);
        Ok(())
    }

    /// Whether it was one that was missing.
    fn chunk(&mut self, line: Line) -> Result<bool, String> {
        if line.a >= 2 || line.b.saturating_mul(CHUNK as u64) >= self.streams_max {
            return Err("answered with more than it was asked for".to_string());
        }
        Ok(self.chunks.insert((line.a, line.b), line.data).is_none())
    }

    fn all_missing<'a>(&'a self, head: &'a Head) -> impl Iterator<Item = (u64, u64)> + 'a {
        head.streams
            .iter()
            .enumerate()
            .flat_map(|(index, stream)| {
                (0..stream.chunks()).map(move |chunk| (index as u64, chunk))
            })
            .filter(|place| !self.chunks.contains_key(place))
    }

    /// The chunks to ask for again; none before the head has come, which
    /// always comes again.
    fn missing(&self) -> Vec<(u64, u64)> {
        self.head.as_ref().map_or_else(Vec::new, |head| {
            self.all_missing(head).take(WANT_MAX).collect()
        })
    }

    fn complete(&self) -> bool {
        self.head.as_ref().is_some_and(|head| {
            let expected: u64 = head.streams.iter().map(Stream::chunks).sum();
            self.chunks.len() as u64 >= expected && self.all_missing(head).next().is_none()
        })
    }

    fn finish(mut self) -> Result<(Head, Vec<Vec<u8>>), String> {
        let head = self.head.take().ok_or("gave no answer")?;
        let mut streams = Vec::new();
        for (index, stream) in head.streams.iter().enumerate() {
            let mut bytes = Vec::with_capacity(stream.bytes as usize);
            for chunk in 0..stream.chunks() {
                if let Some(data) = self.chunks.remove(&(index as u64, chunk)) {
                    bytes.extend(data);
                }
            }
            if bytes.len() as u64 != stream.bytes || super::hex_sha256(&bytes) != stream.sha256 {
                return Err("gave an answer that is not what it said it was".to_string());
            }
            streams.push(bytes);
        }
        Ok((head, streams))
    }
}

/// How the machine being judged is reached: through a checker. Each boot of
/// that machine is led to anew.
pub struct ThroughChecker(pub Arc<Checker>);

impl PeerReach for ThroughChecker {
    fn ports(&self, ports: Arc<dyn PortProbe>) {
        if let Some(link) = lock(&self.0.link).as_ref() {
            link.set_ports(Some(ports));
        }
    }

    fn forward(&self, mark: &str, local: &Path) -> Result<(String, Forward), DriverError> {
        let checker = &self.0;
        let mut boots = lock(&checker.boots);
        let boot = boots.len() as u32 + 1;
        boots.push(BootKeys {
            boot,
            host_keys: Vec::new(),
        });
        if let Some(link) = lock(&checker.link).as_ref() {
            link.set_target(local.to_path_buf());
        }
        Ok((mark.to_string(), Forward::standing()))
    }

    fn tool(&self, _remote: &str) -> Result<Arc<dyn TargetDriver>, DriverError> {
        Ok(Arc::new(Hands(Arc::clone(&self.0))))
    }
}

/// The checker as the driver a peer target's `exec` and copies go to. It is
/// asked for nothing else.
struct Hands(Arc<Checker>);

fn not_here<T>() -> Result<T, DriverError> {
    Err(DriverError::new(
        DriverErrorKind::Unsupported,
        "the checker only runs commands and moves files",
    ))
}

impl TargetDriver for Hands {
    fn up(&self, _launch: &LaunchSpec) -> Result<UpReport, DriverError> {
        not_here()
    }
    fn resume(&self, _instance: &Instance) -> Result<UpReport, DriverError> {
        not_here()
    }
    fn status(&self, _instance: &Instance) -> Result<StatusReport, DriverError> {
        not_here()
    }
    fn down(
        &self,
        _instance: &Instance,
        _keep: bool,
        _reason: StopReason,
    ) -> Result<DownReport, DriverError> {
        not_here()
    }
    fn serial(
        &self,
        _instance: &Instance,
        _since: u64,
        _max_bytes: u64,
    ) -> Result<SerialChunk, DriverError> {
        not_here()
    }
    fn frame(&self, _instance: &Instance) -> Result<Frame, DriverError> {
        not_here()
    }
    fn textbuf(&self, _instance: &Instance) -> Result<TextBuffer, DriverError> {
        not_here()
    }
    fn keys(&self, _instance: &Instance, _keys: &[Vec<String>]) -> Result<u32, DriverError> {
        not_here()
    }
    fn serial_write(&self, _instance: &Instance, _bytes: &[u8]) -> Result<u64, DriverError> {
        not_here()
    }

    // The login is the one of the definition, which the checker has with it.
    fn exec(
        &self,
        _instance: &Instance,
        _login: &Login,
        command: &str,
        timeout: Duration,
    ) -> Result<ExecReport, DriverError> {
        self.0.exec(command, timeout)
    }
    fn put(
        &self,
        _instance: &Instance,
        _login: &Login,
        from_guest_path: &str,
        to: &str,
        timeout: Duration,
    ) -> Result<Moved, DriverError> {
        self.0.put(from_guest_path, to, timeout)
    }
    fn get(
        &self,
        _instance: &Instance,
        _login: &Login,
        from: &str,
        to_guest_path: &str,
        timeout: Duration,
    ) -> Result<Moved, DriverError> {
        self.0.get(from, to_guest_path, timeout)
    }
    fn file_sha256(
        &self,
        _instance: &Instance,
        _login: &Login,
        path: &str,
        timeout: Duration,
    ) -> Result<Moved, DriverError> {
        self.0.sha256(path, timeout)
    }
    fn look_from_outside(
        &self,
        _instance: &Instance,
        question: Question,
    ) -> Result<OutsideProbeRecord, DriverError> {
        self.0.look(question)
    }
}

/// The payload of a verdict: its login, the commands and files of its
/// definition. `stored` says where the file taken from a path under `/work`
/// is kept, and its digest.
pub fn payload_of(
    nonce: &str,
    check: &sysemble_api::CheckDefinition,
    target: &TargetDefinition,
    stored: &dyn Fn(&str) -> Option<payload::Source>,
) -> Result<payload::Payload, String> {
    let ssh = target
        .access
        .as_ref()
        .and_then(|access| access.ssh.as_ref())
        .ok_or("the target has no `access.ssh`")?;
    let source = |path: &str| {
        stored(path).ok_or_else(|| format!("`{path}` is not among the inputs of the verdict"))
    };
    let mut login = json!({"version": 1, "user": ssh.user});
    let mut key = None;
    match (&ssh.password, &ssh.key) {
        // A look from outside takes the user's name and no secret.
        _ if !logs_in(check) => {}
        (Some(password), None) => login["password"] = json!(password),
        (None, Some(path)) => {
            key = Some(source(path)?);
            login["key"] = json!("");
        }
        _ => return Err("the target's `access.ssh` has not exactly one way in".to_string()),
    }
    let files: BTreeSet<&str> = check.referenced_files().into_iter().collect();
    Ok(payload::Payload {
        nonce: nonce.to_string(),
        login,
        key,
        commands: check
            .steps
            .iter()
            .filter_map(|step| match step {
                sysemble_api::CheckStep::Assert(assert) => assert.exec.clone(),
                _ => None,
            })
            .chain(
                crate::inventory::wanted_by(check)
                    .then(crate::inventory::commands)
                    .unwrap_or_default(),
            )
            .collect(),
        files: files
            .into_iter()
            .map(|path| Ok((path.to_string(), source(path)?)))
            .collect::<Result<_, String>>()?,
    })
}

/// Whether a check has a step a checker does: one that goes into the
/// target, or one that looks at it from outside. A look at every port is the
/// runtime's own, and has the checker all the same: a judged machine gets its
/// network card with one, and never without.
pub fn needed_by(check: &sysemble_api::CheckDefinition) -> bool {
    logs_in(check) || check.steps.iter().any(|step| probe_of(step).is_some())
}

/// Whether a check has a step that goes into the target, with the login of
/// its definition.
pub fn logs_in(check: &sysemble_api::CheckDefinition) -> bool {
    check.steps.iter().any(|step| match step {
        sysemble_api::CheckStep::Copy(_) => true,
        sysemble_api::CheckStep::Assert(assert) => matches!(
            assert.kind(),
            Some(sysemble_api::AssertKind::Exec | sysemble_api::AssertKind::FileSha256)
        ),
        sysemble_api::CheckStep::Sbom(_) => true,
        _ => false,
    })
}

/// A checker's own directory below a verdict's.
pub fn dir_in(runner_dir: &Path) -> PathBuf {
    runner_dir.join(CHECKER_DIR)
}

/// Put `payload` on the checker's disk, in `dir` (`<checker dir>/peer`).
pub fn provision(dir: &Path, payload: &payload::Payload) -> io::Result<()> {
    payload::append(&dir.join(super::clone::DISK_NAME), payload)
}
