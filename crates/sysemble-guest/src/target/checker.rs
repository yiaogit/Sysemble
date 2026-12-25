//! `sysemble-guest target checker`: what runs in the checker machine of a
//! sealed verdict on a peer target (docs/plan/MP2b-contract.md).
//!
//! The checker holds the SSH client of the verdict. It is told what to do
//! over its serial console, one line a message, and answers there; what it
//! needs to do it (the login, the commands, the files to copy in) was put at
//! the end of its disk before it started, so that none of it crosses the
//! console. It reaches the machine being judged through connections the
//! runtime opens to it: it can open none itself.
//!
//! A line is eight words:
//!
//! ```text
//! ~sc1 <nonce> <kind> <id> <a> <b> <base64 or -> <first 16 of the sha256 of all before>
//! ```
//!
//! `Q` is a request (from the runtime); `H` hello, `A` "have it, at work on
//! it", `R` the answer's head, `D` a chunk of stream `a` numbered `b`, `E`
//! the end. A request whose id was done before is answered again, not done
//! again: whole, or only the chunks it names in `want`.
//!
//! The runtime's half is `sysemble-runtime`'s `target::peer::checker`; the
//! two are tested against each other in `tests/checker_pair.rs`.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::exit;
use crate::target::error::Failure;
use crate::target::outside;
use crate::target::reach::{self, ExecOptions, GetOptions, PutOptions, Way};

pub const PROTOCOL: u64 = 2;
const MARK: &str = "~sc1";
/// The mark of the last 512 bytes of the disk.
const TRAILER_MAGIC: &[u8; 32] = b"SYSEMBLE-CHECKER-PAYLOAD-1\n\0\0\0\0\0";
const TRAILER_BYTES: u64 = 512;
const INDEX_MAX: u64 = 64 * 1024 * 1024;
/// Bytes of a stream in one line.
const CHUNK: usize = 3072;
const LINE_MAX: usize = 64 * 1024;
const HELLO_EVERY: Duration = Duration::from_secs(1);
const ALIVE_EVERY: Duration = Duration::from_secs(2);
/// How long a connection from the SSH client waits for one of the
/// runtime's.
const CONNECTION_WAIT: Duration = Duration::from_secs(10);
/// Connections of the runtime kept waiting; one more pushes the oldest out.
const IDLE_MAX: usize = 8;

pub fn main(args: Vec<OsString>) -> ExitCode {
    let options = match Options::parse(args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!(
                "usage: sysemble-guest target checker --console <DEVICE> --payload <DISK> --listen <ADDRESS:PORT> --dir <DIR>"
            );
            return ExitCode::from(exit::USAGE);
        }
    };
    match run(&options) {
        Ok(()) => ExitCode::from(exit::OK),
        Err(message) => {
            eprintln!("sysemble-checker: {message}");
            ExitCode::from(exit::TARGET_INTERNAL)
        }
    }
}

struct Options {
    console: PathBuf,
    payload: PathBuf,
    listen: String,
    dir: PathBuf,
}

impl Options {
    fn parse(args: Vec<OsString>) -> Result<Options, String> {
        let mut found: BTreeMap<String, OsString> = BTreeMap::new();
        let mut args = args.into_iter();
        while let Some(name) = args.next() {
            let name = name
                .into_string()
                .map_err(|_| "an option that is not UTF-8".to_string())?;
            if !["--console", "--payload", "--listen", "--dir"].contains(&name.as_str()) {
                return Err(format!("unknown option: {name}"));
            }
            let value = args.next().ok_or_else(|| format!("{name} needs a value"))?;
            found.insert(name, value);
        }
        let mut take = |name: &str| {
            found
                .remove(name)
                .ok_or_else(|| format!("{name} is needed"))
        };
        Ok(Options {
            console: take("--console")?.into(),
            payload: take("--payload")?.into(),
            listen: take("--listen")?
                .into_string()
                .map_err(|_| "--listen is not UTF-8".to_string())?,
            dir: take("--dir")?.into(),
        })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn run(options: &Options) -> Result<(), String> {
    fs::create_dir_all(options.dir.join("in"))
        .and_then(|()| fs::set_permissions(&options.dir, fs::Permissions::from_mode(0o700)))
        .map_err(|error| format!("cannot make {}: {error}", options.dir.display()))?;
    let payload = Arc::new(Payload::open(&options.payload)?);
    let (input, output) = open_console(&options.console)?;
    let console = Arc::new(Console {
        nonce: payload.nonce.clone(),
        output: Mutex::new(output),
    });

    // The way to the machine being judged: the runtime's connections wait
    // here, the SSH client's `ProxyCommand` comes to the socket file.
    let listener = TcpListener::bind(&options.listen)
        .map_err(|error| format!("cannot listen on {}: {error}", options.listen))?;
    let socket = options.dir.join("link.sock");
    let _ = fs::remove_file(&socket);
    let clients = UnixListener::bind(&socket)
        .map_err(|error| format!("cannot make {}: {error}", socket.display()))?;
    let idle = Arc::new(Idle::default());
    let waiting = Arc::clone(&idle);
    let to_ask = Arc::clone(&idle);
    std::thread::spawn(move || {
        for connection in listener.incoming().flatten() {
            waiting.put(connection);
        }
    });
    std::thread::spawn(move || {
        for client in clients.incoming().flatten() {
            let idle = Arc::clone(&idle);
            std::thread::spawn(move || {
                if let Some(connection) = idle.take(CONNECTION_WAIT) {
                    carry(client, connection);
                }
            });
        }
    });

    let work = Arc::new(Work {
        dir: options.dir.clone(),
        socket: socket
            .to_str()
            .ok_or("the directory is not UTF-8")?
            .to_string(),
        payload,
        idle: to_ask,
        state: Mutex::new(State::default()),
    });
    let hello = Arc::clone(&console);
    let begun = Arc::clone(&work);
    std::thread::spawn(move || {
        // Said again until something is asked: the first one may be lost
        // among what the kernel prints.
        while lock(&begun.state).id == 0 {
            hello.say_json(
                "H",
                0,
                &json!({"protocol": PROTOCOL, "version": env!("CARGO_PKG_VERSION")}),
            );
            std::thread::sleep(HELLO_EVERY);
        }
    });
    listen(input, &console, &work)
}

// ---- the console ---------------------------------------------------------

/// Open the console both ways, as plain bytes: no echo, no line editing, no
/// translation of line ends.
fn open_console(path: &Path) -> Result<(File, File), String> {
    let output = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(path)
        .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    // SAFETY: `termios` is plain data filled in by tcgetattr before use, on a
    // descriptor that stays open for both calls.
    unsafe {
        let mut settings: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(output.as_raw_fd(), &mut settings) == 0 {
            libc::cfmakeraw(&mut settings);
            settings.c_cc[libc::VMIN] = 1;
            settings.c_cc[libc::VTIME] = 0;
            libc::tcsetattr(output.as_raw_fd(), libc::TCSANOW, &settings);
        }
    }
    let input = output
        .try_clone()
        .map_err(|error| format!("cannot open {} twice: {error}", path.display()))?;
    Ok((input, output))
}

struct Console {
    nonce: String,
    output: Mutex<File>,
}

impl Console {
    fn say(&self, kind: &str, id: u64, a: u64, b: u64, data: &[u8]) {
        let line = line_of(&self.nonce, kind, id, a, b, data);
        let mut output = lock(&self.output);
        // Nobody to tell when the console fails: the runtime sees silence.
        let _ = output.write_all(line.as_bytes());
    }

    fn say_json(&self, kind: &str, id: u64, value: &Value) {
        self.say(kind, id, 0, 0, value.to_string().as_bytes());
    }
}

fn sum_of(text: &str) -> String {
    crate::util::hex(&Sha256::digest(text.as_bytes())[..8])
}

fn line_of(nonce: &str, kind: &str, id: u64, a: u64, b: u64, data: &[u8]) -> String {
    let data = if data.is_empty() {
        "-".to_string()
    } else {
        base64_encode(data)
    };
    let text = format!("{MARK} {nonce} {kind} {id} {a} {b} {data}");
    // A line of its own even when something else was printing.
    format!("\n{text} {}\n", sum_of(&text))
}

/// The request in `line`: its id and what it says. `None` for anything else.
fn request_in(line: &[u8], nonce: &str) -> Option<(u64, Value)> {
    let text = std::str::from_utf8(line).ok()?.trim_end_matches('\r');
    let start = text.rfind(MARK)?;
    let (before, sum) = text[start..].rsplit_once(' ')?;
    if sum != sum_of(before) {
        return None;
    }
    let words: Vec<&str> = before.split(' ').collect();
    let [MARK, said, "Q", id, _, _, data] = words[..] else {
        return None;
    };
    if said != nonce {
        return None;
    }
    let value = serde_json::from_slice(&base64_decode(data)?).ok()?;
    Some((id.parse().ok()?, value))
}

/// Read requests until the console ends.
fn listen(mut input: File, console: &Arc<Console>, work: &Arc<Work>) -> Result<(), String> {
    let mut line: Vec<u8> = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let n = match input.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("the console cannot be read: {error}")),
        };
        for byte in &buffer[..n] {
            if *byte != b'\n' {
                if line.len() < LINE_MAX {
                    line.push(*byte);
                }
                continue;
            }
            if let Some((id, request)) = request_in(&line, &console.nonce) {
                take_request(id, request, console, work);
            }
            line.clear();
        }
    }
}

fn take_request(id: u64, request: Value, console: &Arc<Console>, work: &Arc<Work>) {
    let mut state = lock(&work.state);
    if id < state.id {
        return;
    }
    console.say("A", id, 0, 0, b"");
    if id == state.id {
        // Asked again: still at work on it, or it is said again.
        if let Some(answer) = state.answer.clone() {
            drop(state);
            let wanted = wanted_in(&request);
            let console = Arc::clone(console);
            std::thread::spawn(move || answer.say(&console, id, wanted.as_deref()));
        }
        return;
    }
    state.id = id;
    state.answer = None;
    drop(state);
    let alive = Arc::clone(console);
    let watched = Arc::clone(work);
    std::thread::spawn(move || loop {
        std::thread::sleep(ALIVE_EVERY);
        let state = lock(&watched.state);
        if state.id != id || state.answer.is_some() {
            return;
        }
        drop(state);
        alive.say("A", id, 0, 0, b"");
    });
    let console = Arc::clone(console);
    let work = Arc::clone(work);
    std::thread::spawn(move || {
        let answer = Arc::new(work.carry_out(id, &request));
        lock(&work.state).answer = Some(Arc::clone(&answer));
        answer.say(&console, id, None);
    });
}

/// The chunks a repeated request names, `[[stream, chunk], ...]`.
fn wanted_in(request: &Value) -> Option<Vec<(u64, u64)>> {
    Some(
        request
            .get("want")?
            .as_array()?
            .iter()
            .filter_map(|pair| Some((pair.get(0)?.as_u64()?, pair.get(1)?.as_u64()?)))
            .collect(),
    )
}

// ---- the work --------------------------------------------------------------

#[derive(Default)]
struct State {
    id: u64,
    answer: Option<Arc<Answer>>,
}

struct Work {
    dir: PathBuf,
    socket: String,
    payload: Arc<Payload>,
    idle: Arc<Idle>,
    state: Mutex<State>,
}

/// What came of a request, kept until the next one.
struct Answer {
    head: Value,
    /// Files whose bytes go with it, with their length.
    streams: Vec<(PathBuf, u64)>,
}

impl Answer {
    fn say(&self, console: &Console, id: u64, wanted: Option<&[(u64, u64)]>) {
        console.say_json("R", id, &self.head);
        let mut chunks = 0;
        for (index, (path, bytes)) in self.streams.iter().enumerate() {
            let count = bytes.div_ceil(CHUNK as u64);
            chunks += count;
            let Ok(file) = File::open(path) else {
                continue;
            };
            let mut say = |chunk: u64| {
                let mut data = vec![0u8; CHUNK];
                let mut filled = 0;
                while filled < CHUNK {
                    match file.read_at(&mut data[filled..], chunk * CHUNK as u64 + filled as u64) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => filled += n,
                    }
                }
                console.say("D", id, index as u64, chunk, &data[..filled]);
            };
            match wanted {
                None => (0..count).for_each(&mut say),
                Some(wanted) => wanted
                    .iter()
                    .filter(|(stream, chunk)| *stream == index as u64 && *chunk < count)
                    .for_each(|(_, chunk)| say(*chunk)),
            }
        }
        console.say("E", id, 0, chunks, b"");
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        for (path, _) in &self.streams {
            let _ = fs::remove_file(path);
        }
    }
}

impl Work {
    fn carry_out(&self, id: u64, request: &Value) -> Answer {
        let mut streams = Vec::new();
        let boot = request.get("boot").and_then(Value::as_str).unwrap_or("");
        // One file of known hosts for each boot of the machine being judged.
        let known_hosts = self.dir.join(format!("known-{}", sum_of(boot)));
        let done = self.try_to(id, request, &known_hosts, &mut streams);
        let mut head = match &done {
            Ok(value) => json!({"exit_code": 0, "answer": value}),
            Err(failure) => {
                json!({"exit_code": failure.exit_code(), "answer": failure.to_json()})
            }
        };
        let mut told = Vec::new();
        let mut kept = Vec::new();
        if done.is_ok() {
            for (name, path) in streams {
                match digest_of(&path) {
                    Ok((bytes, sha256)) => {
                        told.push(json!({"name": name, "bytes": bytes, "sha256": sha256}));
                        kept.push((path, bytes));
                    }
                    Err(error) => {
                        let failure =
                            Failure::internal(format!("an output cannot be read back: {error}"));
                        head =
                            json!({"exit_code": failure.exit_code(), "answer": failure.to_json()});
                    }
                }
            }
        } else {
            for (_, path) in streams {
                let _ = fs::remove_file(path);
            }
        }
        head["streams"] = Value::Array(told);
        head["host_keys"] = json!(fingerprints(&known_hosts));
        Answer {
            head,
            streams: kept,
        }
    }

    fn try_to(
        &self,
        id: u64,
        request: &Value,
        known_hosts: &Path,
        streams: &mut Vec<(&'static str, PathBuf)>,
    ) -> Result<Value, Failure> {
        let text = |name: &str| {
            request
                .get(name)
                .and_then(Value::as_str)
                .ok_or_else(|| Failure::usage(format!("the request has no `{name}`")))
        };
        let timeout_s = request
            .get("timeout_s")
            .and_then(Value::as_u64)
            .filter(|seconds| *seconds > 0)
            .ok_or_else(|| Failure::usage("the request has no `timeout_s`"))?;
        // Looks from outside: nobody logs in, no login is made ready.
        let limit = Duration::from_secs(timeout_s);
        match text("op")? {
            "probe_tcp" => {
                let port = request
                    .get("port")
                    .and_then(Value::as_u64)
                    .and_then(|port| u16::try_from(port).ok())
                    .ok_or_else(|| Failure::usage("the request has no `port`"))?;
                let link = self.idle.take(CONNECTION_WAIT.min(limit)).ok_or_else(|| {
                    Failure::internal("the runtime opened no connection to ask over")
                })?;
                return outside::tcp(link, port, limit);
            }
            "probe_ssh" => {
                let user = self
                    .payload
                    .login
                    .get("user")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Failure::internal("no user came with the verdict"))?;
                return outside::ssh_logins(&self.dir, id, &self.socket, known_hosts, user, limit);
            }
            _ => {}
        }
        let login = self.login(id)?;
        let way = Way::Pinned {
            socket: &self.socket,
            known_hosts,
        };
        match text("op")? {
            "exec" => {
                let command = self.payload.command(text("command")?)?;
                let command_file = self.dir.join(format!("command-{id}"));
                write_private(&command_file, command.as_bytes())?;
                let stdout = self.dir.join(format!("stdout-{id}"));
                let stderr = self.dir.join(format!("stderr-{id}"));
                streams.push(("stdout", stdout.clone()));
                streams.push(("stderr", stderr.clone()));
                let ran = reach::exec(
                    &self.dir,
                    way,
                    &login,
                    timeout_s,
                    &ExecOptions {
                        command_file: &command_file,
                        stdout: &stdout,
                        stderr: &stderr,
                    },
                );
                let _ = fs::remove_file(&command_file);
                ran
            }
            "put" => {
                let from = self.dir.join("in").join(id.to_string());
                self.payload.file(text("from")?, &from)?;
                let moved = reach::put(
                    &self.dir,
                    way,
                    &login,
                    timeout_s,
                    &PutOptions {
                        from: &from,
                        to: text("to")?,
                    },
                );
                let _ = fs::remove_file(&from);
                moved
            }
            "get" => {
                let to = self.dir.join(format!("out-{id}"));
                streams.push(("file", to.clone()));
                reach::get(
                    &self.dir,
                    way,
                    &login,
                    timeout_s,
                    &GetOptions {
                        from: text("from")?,
                        to: &to,
                        max_bytes: request
                            .get("max_bytes")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| Failure::usage("the request has no `max_bytes`"))?,
                    },
                )
            }
            "sha256" => reach::sha256_command(&self.dir, way, &login, timeout_s, text("path")?),
            other => Err(Failure::usage(format!("no operation `{other}`"))),
        }
    }

    /// The login of the verdict, in the file the tool reads it from and
    /// removes. A key goes beside it.
    fn login(&self, id: u64) -> Result<PathBuf, Failure> {
        let mut login = self.payload.login.clone();
        if login.get("key").is_some() {
            let key = self.dir.join("key");
            if !key.exists() {
                self.payload.blob_to("key", &self.payload.key, &key)?;
            }
            login["key"] = json!(key.to_string_lossy());
        }
        let path = self.dir.join(format!("login-{id}"));
        write_private(&path, login.to_string().as_bytes())?;
        Ok(path)
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let _ = fs::remove_file(path);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|error| Failure::internal(format!("cannot write {}: {error}", path.display())))
}

fn digest_of(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok((total, crate::util::hex(&hash.finalize()))),
            Ok(n) => {
                hash.update(&buffer[..n]);
                total += n as u64;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// `<type> SHA256:<digest>` of every key in a file of known hosts, as
/// `ssh-keygen -l` writes them.
fn fingerprints(known_hosts: &Path) -> Vec<String> {
    fs::read_to_string(known_hosts)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().skip(1);
            let (kind, key) = (words.next()?, base64_decode(words.next()?)?);
            let digest = base64_encode(&Sha256::digest(&key));
            Some(format!("{kind} SHA256:{}", digest.trim_end_matches('=')))
        })
        .collect()
}

// ---- the payload -----------------------------------------------------------

#[derive(Clone, Default)]
struct Blob {
    offset: u64,
    bytes: u64,
    sha256: String,
}

struct Payload {
    disk: File,
    nonce: String,
    login: Value,
    key: Blob,
    commands: BTreeMap<String, String>,
    files: BTreeMap<String, Blob>,
}

impl Payload {
    /// Read what was put at the end of the disk: the last 512 bytes say
    /// where its index is, the index where everything else is.
    fn open(path: &Path) -> Result<Payload, String> {
        let mut disk =
            File::open(path).map_err(|error| format!("cannot open {}: {error}", path.display()))?;
        let length = disk
            .seek(SeekFrom::End(0))
            .map_err(|error| format!("cannot size {}: {error}", path.display()))?;
        let mut trailer = [0u8; TRAILER_BYTES as usize];
        length
            .checked_sub(TRAILER_BYTES)
            .ok_or("the disk is too small".to_string())
            .and_then(|at| {
                disk.read_exact_at(&mut trailer, at)
                    .map_err(|error| format!("cannot read the end of the disk: {error}"))
            })?;
        if &trailer[..32] != TRAILER_MAGIC {
            return Err("nothing was put at the end of the disk for this verdict".to_string());
        }
        let number = |at: usize| {
            u64::from_le_bytes(trailer[at..at + 8].try_into().expect("eight bytes of 512"))
        };
        let (offset, bytes) = (number(32), number(40));
        if bytes > INDEX_MAX || offset.checked_add(bytes).is_none_or(|end| end > length) {
            return Err("the index at the end of the disk is out of bounds".to_string());
        }
        let mut index = vec![0u8; bytes as usize];
        disk.read_exact_at(&mut index, offset)
            .map_err(|error| format!("cannot read the index: {error}"))?;
        if Sha256::digest(&index)[..] != trailer[48..80] {
            return Err("the index at the end of the disk is not what was written".to_string());
        }
        let index: Value =
            serde_json::from_slice(&index).map_err(|_| "the index is not JSON".to_string())?;
        if index.get("version").and_then(Value::as_u64) != Some(PROTOCOL) {
            return Err("the index is of another version".to_string());
        }
        let blob = |value: &Value| {
            Some(Blob {
                offset: value.get("offset")?.as_u64()?,
                bytes: value.get("bytes")?.as_u64()?,
                sha256: value.get("sha256")?.as_str()?.to_string(),
            })
        };
        let object = |name: &str| index.get(name).and_then(Value::as_object);
        Ok(Payload {
            disk,
            nonce: index
                .get("nonce")
                .and_then(Value::as_str)
                .filter(|nonce| {
                    nonce.len() == 32 && nonce.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .ok_or("the index has no nonce")?
                .to_string(),
            login: index
                .get("login")
                .cloned()
                .ok_or("the index has no login")?,
            key: index.get("key").and_then(blob).unwrap_or_default(),
            commands: object("commands")
                .into_iter()
                .flatten()
                .filter_map(|(sha256, text)| Some((sha256.clone(), text.as_str()?.to_string())))
                .collect(),
            files: object("files")
                .into_iter()
                .flatten()
                .filter_map(|(path, value)| Some((path.clone(), blob(value)?)))
                .collect(),
        })
    }

    fn command(&self, sha256: &str) -> Result<&str, Failure> {
        self.commands
            .get(sha256)
            .map(String::as_str)
            .ok_or_else(|| Failure::internal(format!("no command {sha256} came with the verdict")))
    }

    /// The file the verdict calls `path`, written to `to`.
    fn file(&self, path: &str, to: &Path) -> Result<(), Failure> {
        let blob = self.files.get(path).ok_or_else(|| {
            Failure::not_found(format!("the file did not come with the verdict: {path}"))
        })?;
        self.blob_to(path, blob, to)
    }

    fn blob_to(&self, name: &str, blob: &Blob, to: &Path) -> Result<(), Failure> {
        let failed = |error: std::io::Error| {
            Failure::internal(format!("`{name}` cannot be taken off the disk: {error}"))
        };
        write_private(to, b"")?;
        let mut out = OpenOptions::new().write(true).open(to).map_err(failed)?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0u8; 256 * 1024];
        let mut done = 0;
        while done < blob.bytes {
            let want = (blob.bytes - done).min(buffer.len() as u64) as usize;
            self.disk
                .read_exact_at(&mut buffer[..want], blob.offset + done)
                .map_err(failed)?;
            hash.update(&buffer[..want]);
            out.write_all(&buffer[..want]).map_err(failed)?;
            done += want as u64;
        }
        if crate::util::hex(&hash.finalize()) != blob.sha256 {
            let _ = fs::remove_file(to);
            return Err(Failure::internal(format!(
                "`{name}` on the disk is not what the verdict took"
            )));
        }
        Ok(())
    }
}

// ---- the link ----------------------------------------------------------------

/// Connections the runtime opened, waiting to be used.
#[derive(Default)]
struct Idle {
    connections: Mutex<VecDeque<TcpStream>>,
    came: Condvar,
}

impl Idle {
    fn put(&self, connection: TcpStream) {
        let mut connections = lock(&self.connections);
        connections.push_back(connection);
        while connections.len() > IDLE_MAX {
            connections.pop_front();
        }
        self.came.notify_one();
    }

    /// A connection that is still open, waiting for one until `limit`.
    fn take(&self, limit: Duration) -> Option<TcpStream> {
        let deadline = Instant::now() + limit;
        let mut connections = lock(&self.connections);
        loop {
            while let Some(connection) = connections.pop_front() {
                if still_open(&connection) {
                    return Some(connection);
                }
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            connections = self
                .came
                .wait_timeout(connections, left)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }
}

/// Nothing is said on a waiting connection: anything to read is its end.
fn still_open(connection: &TcpStream) -> bool {
    let mut byte = [0u8; 1];
    let quiet = connection.set_nonblocking(true).is_ok()
        && matches!(connection.peek(&mut byte), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock);
    quiet && connection.set_nonblocking(false).is_ok()
}

/// Tell the runtime this connection is wanted for a login (one byte; the
/// other one, for a look at a port, is `outside::tcp`'s), then carry bytes
/// both ways until both ends are done.
fn carry(client: UnixStream, mut connection: TcpStream) {
    let _ = connection.set_nodelay(true);
    if connection.write_all(&[1]).is_err() {
        return;
    }
    let (Ok(mut from_client), Ok(mut to_link)) = (client.try_clone(), connection.try_clone())
    else {
        return;
    };
    let outward = std::thread::spawn(move || {
        let _ = std::io::copy(&mut from_client, &mut to_link);
        let _ = to_link.shutdown(std::net::Shutdown::Write);
    });
    let mut to_client = client;
    let _ = std::io::copy(&mut connection, &mut to_client);
    let _ = to_client.shutdown(std::net::Shutdown::Both);
    let _ = outward.join();
}

// ---- base64 --------------------------------------------------------------------

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let word = u32::from(group[0]) << 16
            | u32::from(*group.get(1).unwrap_or(&0)) << 8
            | u32::from(*group.get(2).unwrap_or(&0));
        for place in 0..4 {
            text.push(if place <= group.len() {
                char::from(ALPHABET[(word >> (18 - 6 * place)) as usize & 63])
            } else {
                '='
            });
        }
    }
    text
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || !text.len().is_multiple_of(4) {
        return None;
    }
    let body = text.trim_end_matches('=');
    if text.len() - body.len() > 2 {
        return None;
    }
    let mut bytes = Vec::with_capacity(body.len() / 4 * 3 + 2);
    let (mut word, mut bits) = (0u32, 0);
    for letter in body.bytes() {
        let value = ALPHABET.iter().position(|known| *known == letter)? as u32;
        word = (word << 6 | value) & 0xff_ffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((word >> bits) as u8);
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_both_ways_and_nothing_else() {
        for (plain, text) in [
            (&b"f"[..], "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64_encode(plain), text);
            assert_eq!(base64_decode(text).unwrap(), plain);
        }
        let all: Vec<u8> = (0..=255).cycle().take(1000).collect();
        assert_eq!(base64_decode(&base64_encode(&all)).unwrap(), all);
        for bad in ["", "Zg", "Zg=", "Z===", "Zm9*", "====", "Zm9v\n"] {
            assert_eq!(base64_decode(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_request_is_read_only_when_all_of_it_is_right() {
        let nonce = "0123456789abcdef0123456789abcdef";
        let whole = line_of(nonce, "Q", 7, 0, 0, br#"{"op":"exec"}"#);
        let line = whole.trim_matches('\n');
        let (id, request) = request_in(line.as_bytes(), nonce).unwrap();
        assert_eq!((id, request["op"].as_str()), (7, Some("exec")));
        // Behind something the kernel printed, with a carriage return.
        assert!(request_in(format!("[ 0.1] usb {line}\r").as_bytes(), nonce).is_some());
        assert!(request_in(line.as_bytes(), "f123456789abcdef0123456789abcdef").is_none());
        assert!(request_in(line.replace(" 7 ", " 8 ").as_bytes(), nonce).is_none());
        assert!(request_in(&line.as_bytes()[..line.len() - 1], nonce).is_none());
        let answer = line_of(nonce, "R", 7, 0, 0, b"{}");
        assert!(request_in(answer.trim().as_bytes(), nonce).is_none());
    }
}
