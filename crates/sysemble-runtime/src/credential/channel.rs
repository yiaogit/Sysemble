//! The two channels that carry credentials into a workspace (design 0016
//! §4, §5; experiment S24).
//!
//! - `ssh`: a key agent of the workspace's own (the system's `ssh-agent`),
//!   holding only the keys attached to that workspace. The keys are handed
//!   to it on standard input and never written to a file. Its socket is
//!   forwarded into the workspace over the runtime's connection.
//! - `token`: a small server of the workspace's own that answers the `git`
//!   credential protocol, and only for a host that one of the tokens
//!   attached to that workspace names exactly. Its socket is forwarded in
//!   the same way; in the workspace, `sysemble-guest credential` speaks to it.
//!
//! Nothing here records a value anywhere.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The file names of the two sockets in the workspace's socket directory.
pub const AGENT_SOCKET: &str = "ssh-agent.sock";
pub const CREDENTIAL_SOCKET: &str = "credential.sock";
/// What `git` is told the user name is (design 0016 §5).
pub const TOKEN_USERNAME: &str = "x-access-token";

/// The most a request to the credential server may be.
const REQUEST_MAX_BYTES: usize = 8 * 1024;
const REQUEST_MAX_LINES: usize = 64;

/// One token as the server holds it.
#[derive(Clone)]
pub struct Served {
    pub name: String,
    pub hosts: Vec<String>,
    pub value: Vec<u8>,
}

/// What a request asked for and what it got; for the app's own log and the
/// tests. Never the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Given { name: String, host: String },
    NoMatch { host: String },
    Refused(String),
}

/// The answer to one request, as `git` reads it.
pub fn answer(request: &[u8], tokens: &[Served]) -> (Vec<u8>, Answer) {
    let text = String::from_utf8_lossy(request);
    let mut fields: BTreeMap<&str, &str> = BTreeMap::new();
    for line in text.lines() {
        if line.is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once('=') {
            fields.entry(key).or_insert(value);
        }
    }
    let host = fields.get("host").copied().unwrap_or("").to_string();
    if fields.get("protocol").copied() != Some("https") {
        return (b"\n".to_vec(), Answer::Refused("not https".to_string()));
    }
    let found: Vec<&Served> = tokens
        .iter()
        .filter(|token| token.hosts.contains(&host))
        .collect();
    match found.as_slice() {
        [one] => {
            let mut reply = format!("username={TOKEN_USERNAME}\npassword=").into_bytes();
            reply.extend_from_slice(&one.value);
            reply.extend_from_slice(b"\n\n");
            (
                reply,
                Answer::Given {
                    name: one.name.clone(),
                    host,
                },
            )
        }
        // Attaching refuses overlapping hosts on one workspace, so more than
        // one cannot happen; if it ever did, give nothing rather than guess.
        _ => (b"\n".to_vec(), Answer::NoMatch { host }),
    }
}

/// Read one request: lines up to an empty line or the end, within bounds.
fn read_request(stream: &mut UnixStream) -> Result<Vec<u8>, String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|error| error.to_string())?;
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut request = Vec::new();
    let mut lines = 0;
    loop {
        let mut line = Vec::new();
        let read = (&mut reader)
            .take((REQUEST_MAX_BYTES - request.len() + 1) as u64)
            .read_until(b'\n', &mut line)
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        request.extend_from_slice(&line);
        lines += 1;
        if request.len() > REQUEST_MAX_BYTES || lines > REQUEST_MAX_LINES {
            return Err("the request is too long".to_string());
        }
        if line == b"\n" || line == b"\r\n" {
            break;
        }
    }
    Ok(request)
}

/// The credential server of one workspace.
struct Server {
    socket: PathBuf,
    tokens: Arc<RwLock<Vec<Served>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    fn start(socket: PathBuf, tokens: Vec<Served>, log: Arc<Log>) -> Result<Self, String> {
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket)
            .map_err(|error| format!("cannot listen on {}: {error}", socket.display()))?;
        restrict(&socket);
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        let tokens = Arc::new(RwLock::new(tokens));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let tokens = Arc::clone(&tokens);
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("sysemble-credential".to_string())
                .spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((mut stream, _)) => {
                                let _ = stream.set_nonblocking(false);
                                let outcome = match read_request(&mut stream) {
                                    Ok(request) => {
                                        let held = tokens.read().unwrap_or_else(|p| p.into_inner());
                                        let (reply, outcome) = answer(&request, &held);
                                        drop(held);
                                        let _ = stream.write_all(&reply);
                                        outcome
                                    }
                                    Err(why) => Answer::Refused(why),
                                };
                                log.push(outcome);
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            Err(_) => std::thread::sleep(Duration::from_millis(50)),
                        }
                    }
                })
                .map_err(|error| error.to_string())?
        };
        Ok(Self {
            socket,
            tokens,
            stop,
            thread: Some(thread),
        })
    }

    fn set(&self, tokens: Vec<Served>) {
        *self.tokens.write().unwrap_or_else(|p| p.into_inner()) = tokens;
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// The key agent of one workspace.
struct Agent {
    socket: PathBuf,
    child: Child,
}

impl Agent {
    /// Start `ssh-agent` and hand it the keys on standard input.
    fn start(socket: PathBuf, keys: &[(String, Vec<u8>)]) -> Result<Self, String> {
        let _ = std::fs::remove_file(&socket);
        let child = Command::new("ssh-agent")
            .arg("-D")
            .arg("-a")
            .arg(&socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("cannot start ssh-agent: {error}"))?;
        let mut agent = Self { socket, child };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !agent.socket.exists() {
            if Instant::now() > deadline {
                return Err("ssh-agent did not open its socket".to_string());
            }
            if let Ok(Some(status)) = agent.child.try_wait() {
                return Err(format!("ssh-agent exited at once ({status})"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        restrict(&agent.socket);
        for (name, key) in keys {
            agent.add(name, key)?;
        }
        Ok(agent)
    }

    fn add(&mut self, name: &str, key: &[u8]) -> Result<(), String> {
        let mut add = Command::new("ssh-add")
            .arg("-q")
            .arg("-")
            .env("SSH_AUTH_SOCK", &self.socket)
            .env_remove("SSH_ASKPASS")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot run ssh-add: {error}"))?;
        if let Some(mut input) = add.stdin.take() {
            let mut text = key.to_vec();
            if !text.ends_with(b"\n") {
                text.push(b'\n');
            }
            input
                .write_all(&text)
                .map_err(|error| format!("cannot hand the key to ssh-add: {error}"))?;
        }
        let output = add
            .wait_with_output()
            .map_err(|error| format!("ssh-add did not finish: {error}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "ssh-add refused the key `{name}`: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// What was served, newest last; bounded.
#[derive(Default)]
pub struct Log {
    entries: Mutex<Vec<Answer>>,
}

impl Log {
    fn push(&self, answer: Answer) {
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        entries.push(answer);
        let excess = entries.len().saturating_sub(256);
        entries.drain(..excess);
    }

    pub fn entries(&self) -> Vec<Answer> {
        self.entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

#[derive(Default)]
struct Carried {
    // Dropped first: the carrying into the workspace ends before the host
    // ends go.
    agent_forward: Option<crate::exec::Forward>,
    server_forward: Option<crate::exec::Forward>,
    agent: Option<Agent>,
    server: Option<Server>,
}

/// Which of a workspace's two channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Agent,
    Server,
}

/// The channels of every workspace that has something attached.
pub struct Channels {
    dir: PathBuf,
    /// What tells this runtime's sockets from another's in the same
    /// directory (its home).
    scope: String,
    workspaces: Mutex<BTreeMap<String, Carried>>,
    log: Arc<Log>,
}

impl Channels {
    /// `dir`: a private directory of the runtime's user (K16) for the host
    /// ends; `scope`: this runtime's home.
    pub fn new(dir: PathBuf, scope: &Path) -> Self {
        Self {
            dir,
            scope: scope.display().to_string(),
            workspaces: Mutex::new(BTreeMap::new()),
            log: Arc::new(Log::default()),
        }
    }

    pub fn log(&self) -> Arc<Log> {
        Arc::clone(&self.log)
    }

    /// The sockets' directory: made on first use, private to this user (the
    /// same check as the SSH control directory it usually is).
    fn ready(&self) -> Result<(), String> {
        crate::exec::ssh::ensure_private_directory(&self.dir).map_err(|error| error.to_string())
    }

    /// The same path for the life of a workspace's channel: the forward into
    /// the workspace points at it, so a restarted agent is found again. The
    /// runtime's home is in the name too: two runtimes of one user (tests)
    /// share the private directory.
    fn host_socket(&self, kind: char, env: &str) -> PathBuf {
        let digest = crate::oplog::sha256_hex(format!("{}\0{env}", self.scope).as_bytes());
        self.dir.join(format!("{kind}-{}", &digest[..12]))
    }

    /// Hold exactly these keys for `env` (an empty list takes the agent
    /// down). Returns the host socket when an agent runs.
    pub fn set_keys(
        &self,
        env: &str,
        keys: &[(String, Vec<u8>)],
    ) -> Result<Option<PathBuf>, String> {
        let mut workspaces = self.workspaces.lock().unwrap_or_else(|p| p.into_inner());
        let carried = workspaces.entry(env.to_string()).or_default();
        // Restarting is simpler than removing one key by its public half,
        // and the keys are in the vault anyway.
        carried.agent = None;
        if keys.is_empty() {
            return Ok(None);
        }
        self.ready()?;
        let agent = Agent::start(self.host_socket('a', env), keys)?;
        let socket = agent.socket.clone();
        carried.agent = Some(agent);
        Ok(Some(socket))
    }

    /// Serve exactly these tokens for `env` (an empty list takes the server
    /// down). Returns the host socket when a server runs.
    pub fn set_tokens(&self, env: &str, tokens: Vec<Served>) -> Result<Option<PathBuf>, String> {
        let mut workspaces = self.workspaces.lock().unwrap_or_else(|p| p.into_inner());
        let carried = workspaces.entry(env.to_string()).or_default();
        if tokens.is_empty() {
            carried.server = None;
            return Ok(None);
        }
        if let Some(server) = &carried.server {
            server.set(tokens);
            return Ok(Some(server.socket.clone()));
        }
        self.ready()?;
        let server = Server::start(self.host_socket('c', env), tokens, Arc::clone(&self.log))?;
        let socket = server.socket.clone();
        carried.server = Some(server);
        Ok(Some(socket))
    }

    /// The host sockets `env` has now: (agent, server).
    pub fn sockets(&self, env: &str) -> (Option<PathBuf>, Option<PathBuf>) {
        let workspaces = self.workspaces.lock().unwrap_or_else(|p| p.into_inner());
        match workspaces.get(env) {
            Some(carried) => (
                carried.agent.as_ref().map(|agent| agent.socket.clone()),
                carried.server.as_ref().map(|server| server.socket.clone()),
            ),
            None => (None, None),
        }
    }

    /// Whether the channel `which` of `env` is being carried into the
    /// workspace now (its forward is kept and still alive).
    pub fn carried(&self, env: &str, which: Which) -> bool {
        let mut workspaces = self.workspaces.lock().unwrap_or_else(|p| p.into_inner());
        let Some(carried) = workspaces.get_mut(env) else {
            return false;
        };
        let forward = match which {
            Which::Agent => carried.agent_forward.as_mut(),
            Which::Server => carried.server_forward.as_mut(),
        };
        forward.is_some_and(crate::exec::Forward::alive)
    }

    /// Keep `forward` as the carrying of `which` (`None` ends it). Returns
    /// whether one was kept before.
    pub fn set_forward(
        &self,
        env: &str,
        which: Which,
        forward: Option<crate::exec::Forward>,
    ) -> bool {
        let previous = {
            let mut workspaces = self.workspaces.lock().unwrap_or_else(|p| p.into_inner());
            let carried = workspaces.entry(env.to_string()).or_default();
            let slot = match which {
                Which::Agent => &mut carried.agent_forward,
                Which::Server => &mut carried.server_forward,
            };
            std::mem::replace(slot, forward)
        };
        previous.is_some()
    }

    /// Take everything of `env` down.
    pub fn clear(&self, env: &str) {
        let removed = self
            .workspaces
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(env);
        drop(removed);
    }
}

fn restrict(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(name: &str, hosts: &[&str], value: &str) -> Served {
        Served {
            name: name.to_string(),
            hosts: hosts.iter().map(|host| host.to_string()).collect(),
            value: value.as_bytes().to_vec(),
        }
    }

    #[test]
    fn a_token_is_given_only_for_https_and_an_exact_host() {
        let tokens = [token(
            "forge",
            &["git.example.com", "git.example.com:8443"],
            "tok-0123456789",
        )];
        let (reply, outcome) = answer(b"protocol=https\nhost=git.example.com\n\n", &tokens);
        assert_eq!(
            reply,
            b"username=x-access-token\npassword=tok-0123456789\n\n"
        );
        assert_eq!(
            outcome,
            Answer::Given {
                name: "forge".into(),
                host: "git.example.com".into()
            }
        );
        let (reply, _) = answer(
            b"protocol=https\nhost=git.example.com:8443\npath=a/b.git\n\n",
            &tokens,
        );
        assert!(reply.starts_with(b"username="));
        for request in [
            &b"protocol=http\nhost=git.example.com\n\n"[..],
            b"protocol=https\nhost=evil.example.com\n\n",
            b"protocol=https\nhost=sub.git.example.com\n\n",
            b"protocol=https\nhost=git.example.com.evil\n\n",
            b"protocol=https\n\n",
            b"",
        ] {
            let (reply, _) = answer(request, &tokens);
            assert_eq!(reply, b"\n", "{}", String::from_utf8_lossy(request));
        }
        // The first value of a key counts, not a later one slipped in.
        let (reply, _) = answer(
            b"protocol=https\nhost=evil.example.com\nhost=git.example.com\n\n",
            &tokens,
        );
        assert_eq!(reply, b"\n");
    }

    fn dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sx-ch-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Private, as the sockets' directory must be.
        std::fs::set_permissions(
            &dir,
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700),
        )
        .unwrap();
        dir
    }

    fn ask(socket: &Path, request: &[u8]) -> Vec<u8> {
        let mut stream = UnixStream::connect(socket).unwrap();
        stream.write_all(request).unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).unwrap();
        reply
    }

    #[test]
    fn the_server_answers_follows_the_attached_tokens_and_goes_away() {
        let dir = dir("server");
        let channels = Channels::new(dir.clone(), &dir);
        let socket = channels
            .set_tokens(
                "dev",
                vec![token("forge", &["git.example.com"], "tok-0123456789")],
            )
            .unwrap()
            .unwrap();
        let request = b"protocol=https\nhost=git.example.com\n\n";
        assert!(ask(&socket, request).starts_with(b"username="));
        // A second token: same server, both served.
        let again = channels
            .set_tokens(
                "dev",
                vec![
                    token("forge", &["git.example.com"], "tok-0123456789"),
                    token("lab", &["lab.example.com"], "tok-abcdefghij"),
                ],
            )
            .unwrap()
            .unwrap();
        assert_eq!(again, socket);
        assert!(ask(&socket, b"protocol=https\nhost=lab.example.com\n\n")
            .ends_with(b"tok-abcdefghij\n\n"));
        // An endless request is cut off.
        let mut stream = UnixStream::connect(&socket).unwrap();
        let _ = stream.write_all(&vec![b'x'; 9000]);
        let mut reply = Vec::new();
        let _ = stream.read_to_end(&mut reply);
        assert!(reply.is_empty());
        let log = channels.log().entries();
        assert!(log.iter().any(|entry| matches!(entry, Answer::Refused(_))));
        assert!(!format!("{log:?}").contains("tok-"));
        channels.set_tokens("dev", Vec::new()).unwrap();
        assert!(!socket.exists());
        assert!(UnixStream::connect(&socket).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_agent_holds_the_keys_given_on_standard_input() {
        if Command::new("ssh-agent").arg("-h").output().is_err() {
            eprintln!("ssh-agent is not here; skipped");
            return;
        }
        let dir = dir("agent");
        let key_path = dir.join("k");
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f"])
            .arg(&key_path)
            .status()
            .unwrap();
        assert!(made.success());
        let key = std::fs::read(&key_path).unwrap();
        std::fs::remove_file(&key_path).unwrap();
        let channels = Channels::new(dir.clone(), &dir);
        let socket = channels
            .set_keys("dev", &[("deploy".to_string(), key)])
            .unwrap()
            .unwrap();
        let listed = Command::new("ssh-add")
            .arg("-L")
            .env("SSH_AUTH_SOCK", &socket)
            .output()
            .unwrap();
        let public = std::fs::read_to_string(dir.join("k.pub")).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&listed.stdout)
                .split_whitespace()
                .nth(1),
            public.split_whitespace().nth(1)
        );
        // Not a key: refused, and nothing runs.
        let bad = channels.set_keys("web", &[("x".to_string(), b"not a key".to_vec())]);
        assert!(bad.is_err());
        assert_eq!(channels.sockets("web").0, None);
        channels.clear("dev");
        assert!(!socket.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
