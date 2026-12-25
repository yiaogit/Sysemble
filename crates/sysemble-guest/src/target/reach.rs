//! The four commands that cross the target's SSH port.
//!
//! Everything here runs inside the workspace VM and reaches the target through
//! the forwarded loopback port. Each call gets its own state subdirectory, its
//! own control socket and its own master connection. The master runs as a
//! background child in its own process group; sessions are separate children
//! on the same control socket.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::target::error::Failure;
use crate::target::state;
use crate::target::util;

const OUTPUT_TAIL: u64 = 65_536;
const PUT_MAX: u64 = 67_108_864;
const GET_MAX: u64 = 67_108_864;
const COMMAND_MAX: usize = 65_536;
const PATH_MAX: usize = 4_096;
const LOGIN_MAX: u64 = 65_536;
const KEY_MAX: u64 = 65_536;
const MASTER_SETUP_MAX: Duration = Duration::from_secs(20);
const CHECK_STEP_MAX: Duration = Duration::from_secs(2);
const CLOSE_MAX: Duration = Duration::from_secs(5);
const PROBE_MAX: Duration = Duration::from_secs(10);
const PROBE_ENV: &str = "SYSEMBLE_TARGET_SSH_PROBE_MS";
/// Chunks of at most 64 KiB waiting between the pipe reader and its consumer.
const PIPE_QUEUE: usize = 8;

struct Login {
    user: String,
    auth: Auth,
}

enum Auth {
    Password(Vec<u8>),
    Key(PathBuf),
}

struct Reach {
    state_dir: PathBuf,
    instance: String,
    dir: PathBuf,
    call_id: String,
    ssh: PathBuf,
    port: u16,
    target: String,
    auth_args: Vec<String>,
    /// For a peer target: the `ProxyCommand` that reaches it.
    proxy: Option<String>,
    /// Where the host key is pinned; `None`: not looked at.
    known_hosts: Option<PathBuf>,
    master: Option<Child>,
    master_pid: i64,
    master_stderr: PathBuf,
    path: OsString,
    deadline: Instant,
    closed: bool,
}

/// Which target a call reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way<'a> {
    /// A target of this workspace, by its instance: through the port its
    /// emulator forwards.
    Instance(&'a str),
    /// A peer target, through this socket file in the workspace (the
    /// runtime forwards the target's own socket file here; MP contract item
    /// 11, revision 2).
    Via(&'a str),
    /// A peer target, through this socket file in the checker of a sealed
    /// verdict (MP2b contract item 7): the first host key seen is written to
    /// `known_hosts`, every later one has to be the same.
    Pinned {
        socket: &'a str,
        known_hosts: &'a Path,
    },
}

/// Whether `path` may stand in an SSH `ProxyCommand` as it is: an absolute
/// path of plain characters, no `..`, short enough for a socket.
pub fn plain_socket_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 100
        && !path.contains("..")
        && path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte))
}

/// The `ProxyCommand` that reaches a peer target through `socket`: this
/// tool's own `target connect`.
pub(super) fn proxy_command(socket: &str) -> Result<String, Failure> {
    if !plain_socket_path(socket) {
        return Err(Failure::invalid(format!(
            "`{socket}` is not a socket path this tool connects through"
        )));
    }
    let exe = std::env::current_exe()
        .map_err(|error| Failure::internal(format!("this tool cannot find itself: {error}")))?;
    // The command goes through a shell, and ssh reads `%` in it: only a
    // path of plain characters is put there.
    let exe = exe
        .to_str()
        .filter(|exe| {
            exe.starts_with('/')
                && exe
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte))
        })
        .ok_or_else(|| Failure::internal("this tool's own path cannot stand in a command line"))?;
    Ok(format!("{exe} target connect --socket {socket}"))
}

/// Carry standard input to the socket file `socket` and what comes back to
/// standard output (`target connect`, the `ProxyCommand` of a call into a
/// peer target). Ends when the far end closes; standard input ending only
/// closes the way there.
pub fn connect(socket: &Path) -> std::io::Result<()> {
    use std::os::unix::net::UnixStream;
    let stream = UnixStream::connect(socket)?;
    let mut outward = stream.try_clone()?;
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        let _ = std::io::copy(&mut input, &mut outward);
        let _ = outward.shutdown(std::net::Shutdown::Write);
    });
    let mut inward = stream;
    let mut output = std::io::stdout().lock();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = match inward.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        output.write_all(&buffer[..n])?;
        output.flush()?;
    }
    Ok(())
}

pub struct ExecOptions<'a> {
    pub command_file: &'a Path,
    pub stdout: &'a Path,
    pub stderr: &'a Path,
}

pub fn exec(
    state_dir: &Path,
    way: Way<'_>,
    login_path: &Path,
    timeout_s: u64,
    options: &ExecOptions<'_>,
) -> Result<Value, Failure> {
    cleanup_stale(state_dir);
    let login = read_login(login_path)?;
    let command = read_command(options.command_file)?;
    let mut reach = Reach::start(state_dir, way, login, timeout_s)?;
    let started = Instant::now();
    let mut child = reach.spawn_session(&command, Stdio::null(), Stdio::piped(), Stdio::piped())?;
    let stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            kill_group(child.id() as i64);
            let _ = child.wait();
            return Err(Failure::internal(
                "the session did not expose its standard output",
            ));
        }
    };
    let stderr = match child.stderr.take() {
        Some(stderr) => stderr,
        None => {
            kill_group(child.id() as i64);
            let _ = child.wait();
            return Err(Failure::internal(
                "the session did not expose its standard error",
            ));
        }
    };
    let stdout_reader = spawn_tail_reader(stdout);
    let stderr_reader = spawn_tail_reader(stderr);
    let outcome = match wait_child(&mut child, reach.deadline) {
        Ok(outcome) => outcome,
        Err(error) => {
            reach.abort();
            let _ = join_tail(stdout_reader);
            let _ = join_tail(stderr_reader);
            return Err(error);
        }
    };
    if outcome.timed_out {
        reach.abort();
        let _ = join_tail(stdout_reader);
        let _ = join_tail(stderr_reader);
        return Err(Failure::new(
            "timeout",
            "the target command did not finish within the time limit",
        ));
    }
    let (stdout, stdout_total) = join_tail(stdout_reader)?;
    let (stderr, stderr_total) = join_tail(stderr_reader)?;
    let code = outcome.code.unwrap_or(255);
    reach.classify_session_code(code, &stderr)?;
    write_atomic(options.stdout, &stdout)?;
    write_atomic(options.stderr, &stderr)?;
    reach.close();
    Ok(json!({
        "exit_code": code,
        "stdout_bytes": stdout.len() as u64,
        "stdout_sha256": sha256(&stdout),
        "stdout_dropped": stdout_total.saturating_sub(stdout.len() as u64),
        "stderr_bytes": stderr.len() as u64,
        "stderr_sha256": sha256(&stderr),
        "stderr_dropped": stderr_total.saturating_sub(stderr.len() as u64),
        "duration_ms": duration_ms(started),
    }))
}

pub struct PutOptions<'a> {
    pub from: &'a Path,
    pub to: &'a str,
}

pub fn put(
    state_dir: &Path,
    way: Way<'_>,
    login_path: &Path,
    timeout_s: u64,
    options: &PutOptions<'_>,
) -> Result<Value, Failure> {
    cleanup_stale(state_dir);
    let login = read_login(login_path)?;
    let to = remote_path(options.to)?;
    let source = open_put_source(options.from)?;
    let mut reach = Reach::start(state_dir, way, login, timeout_s)?;
    let command = format!("cat > {}", quote(&to));
    let mut child = reach.spawn_session(&command, Stdio::piped(), Stdio::null(), Stdio::piped())?;
    let (stdin, stderr) = match (child.stdin.take(), child.stderr.take()) {
        (Some(stdin), Some(stderr)) => (stdin, stderr),
        _ => {
            kill_group(child.id() as i64);
            let _ = child.wait();
            return Err(Failure::internal(
                "the session did not expose its standard input and error",
            ));
        }
    };
    let stderr_reader = spawn_tail_reader(stderr);
    let sender = spawn_sender(source, stdin);
    let outcome = match wait_child(&mut child, reach.deadline) {
        Ok(outcome) => outcome,
        Err(error) => {
            reach.abort();
            let _ = sender.join();
            let _ = join_tail(stderr_reader);
            return Err(error);
        }
    };
    if outcome.timed_out {
        reach.abort();
        let _ = sender.join();
        let _ = join_tail(stderr_reader);
        return Err(Failure::new(
            "timeout",
            "put did not finish within the time limit; a partial file may remain on the target",
        ));
    }
    let code = outcome.code.unwrap_or(255);
    let (stderr, _) = match join_tail(stderr_reader) {
        Ok(tail) => tail,
        Err(error) => {
            reach.abort();
            let _ = sender.join();
            return Err(error);
        }
    };
    let connection = reach.classify_session_code(code, &stderr);
    if code != 0 || connection.is_err() {
        // The sender may still be writing into a pipe the master holds.
        reach.abort();
    }
    let sent = sender
        .join()
        .map_err(|_| Failure::internal("the sender stopped unexpectedly"))?;
    connection?;
    if code != 0 {
        return Err(Failure::refused(format!(
            "the target could not write `{}`: {}",
            to,
            last_stderr_line(&stderr)
        )));
    }
    match sent.problem {
        None => {}
        Some(SendProblem::TooLarge) => {
            return Err(Failure::invalid(format!(
                "the source grew beyond {PUT_MAX} bytes while it was being sent; a partial file remains on the target"
            )));
        }
        Some(SendProblem::Read(error)) => {
            return Err(Failure::internal(format!(
                "the source could not be read to its end: {error}; a partial file remains on the target"
            )));
        }
        // The target's `cat` ended with 0 without having taken everything.
        Some(SendProblem::Write) => {
            return Err(Failure::internal(
                "the session closed its input before the whole file was sent",
            ));
        }
    }
    reach.close();
    Ok(json!({"bytes": sent.bytes, "sha256": sent.sha256}))
}

pub struct GetOptions<'a> {
    pub from: &'a str,
    pub to: &'a Path,
    pub max_bytes: u64,
}

pub fn get(
    state_dir: &Path,
    way: Way<'_>,
    login_path: &Path,
    timeout_s: u64,
    options: &GetOptions<'_>,
) -> Result<Value, Failure> {
    cleanup_stale(state_dir);
    let login = read_login(login_path)?;
    if options.max_bytes == 0 || options.max_bytes > GET_MAX {
        return Err(Failure::usage(format!(
            "--max-bytes must be between 1 and {GET_MAX}"
        )));
    }
    let from = remote_path(options.from)?;
    let parent = destination_parent(options.to);
    if !parent.is_dir() {
        return Err(Failure::not_found(format!(
            "the destination directory does not exist: {}",
            parent.display()
        )));
    }
    let mut reach = Reach::start(state_dir, way, login, timeout_s)?;
    let temporary = destination_parent(options.to).join(format!(
        ".tmp-get-{}-{}",
        std::process::id(),
        reach.call_id
    ));
    let mut file = create_new_nofollow(&temporary)?;
    let command = format!("cat -- {}", quote(&from));
    let mut child =
        match reach.spawn_session(&command, Stdio::null(), Stdio::piped(), Stdio::piped()) {
            Ok(child) => child,
            Err(failure) => {
                let _ = fs::remove_file(&temporary);
                return Err(failure);
            }
        };
    let stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            kill_group(child.id() as i64);
            let _ = child.wait();
            let _ = fs::remove_file(&temporary);
            return Err(Failure::internal(
                "the session did not expose its standard output",
            ));
        }
    };
    let stderr = match child.stderr.take() {
        Some(stderr) => stderr,
        None => {
            kill_group(child.id() as i64);
            let _ = child.wait();
            let _ = fs::remove_file(&temporary);
            return Err(Failure::internal(
                "the session did not expose its standard error",
            ));
        }
    };
    let stderr_reader = spawn_tail_reader(stderr);
    let (sender, receiver) = mpsc::sync_channel::<Vec<u8>>(PIPE_QUEUE);
    let reader = std::thread::spawn(move || {
        let mut stdout = stdout;
        let mut buffer = vec![0u8; 65_536];
        loop {
            match stdout.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    if sender.send(buffer[..count].to_vec()).is_err() {
                        break;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });
    let mut hash = Sha256::new();
    let mut received: u64 = 0;
    let mut timed_out = false;
    let mut child_status = None;
    loop {
        if Instant::now() >= reach.deadline {
            kill_group(child.id() as i64);
            timed_out = true;
            break;
        }
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(chunk) => {
                received += chunk.len() as u64;
                if received > options.max_bytes {
                    kill_group(child.id() as i64);
                    let _ = child.wait();
                    reach.abort();
                    drop(receiver);
                    let _ = reader.join();
                    let _ = join_tail(stderr_reader);
                    let _ = fs::remove_file(&temporary);
                    return Err(Failure::invalid(format!(
                        "the received file exceeds the {}-byte limit",
                        options.max_bytes
                    )));
                }
                hash.update(&chunk);
                if let Err(error) = file.write_all(&chunk) {
                    kill_group(child.id() as i64);
                    let _ = child.wait();
                    reach.abort();
                    drop(receiver);
                    let _ = reader.join();
                    let _ = join_tail(stderr_reader);
                    let _ = fs::remove_file(&temporary);
                    return Err(Failure::internal(format!(
                        "cannot write the temporary file: {error}"
                    )));
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if child_status.is_none() {
                    if let Ok(Some(status)) = child.try_wait() {
                        child_status = Some(status);
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(file);
    // A reader still waiting to hand over a chunk must not be joined before
    // the receiving end is gone.
    drop(receiver);
    if timed_out {
        let _ = child.wait();
        reach.abort();
        let _ = reader.join();
        let _ = join_tail(stderr_reader);
        let _ = fs::remove_file(&temporary);
        return Err(Failure::new(
            "timeout",
            "get did not finish within the time limit",
        ));
    }
    let code = if let Some(status) = child_status {
        status.code().unwrap_or(255)
    } else {
        let outcome = match wait_child(&mut child, reach.deadline) {
            Ok(outcome) => outcome,
            Err(error) => {
                reach.abort();
                let _ = reader.join();
                let _ = join_tail(stderr_reader);
                let _ = fs::remove_file(&temporary);
                return Err(error);
            }
        };
        if outcome.timed_out {
            reach.abort();
            let _ = reader.join();
            let _ = join_tail(stderr_reader);
            let _ = fs::remove_file(&temporary);
            return Err(Failure::new(
                "timeout",
                "get did not finish within the time limit",
            ));
        }
        outcome.code.unwrap_or(255)
    };
    let _ = reader.join();
    let (stderr, _) = match join_tail(stderr_reader) {
        Ok(tail) => tail,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
    };
    if let Err(failure) = reach.classify_session_code(code, &stderr) {
        let _ = fs::remove_file(&temporary);
        return Err(failure);
    }
    if code != 0 {
        let _ = fs::remove_file(&temporary);
        return Err(Failure::refused(format!(
            "the target could not read `{from}`: {}",
            last_stderr_line(&stderr)
        )));
    }
    fs::rename(&temporary, options.to).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        Failure::internal(format!("cannot replace {}: {error}", options.to.display()))
    })?;
    reach.close();
    Ok(json!({"bytes": received, "sha256": hex(&hash.finalize())}))
}

pub fn sha256_command(
    state_dir: &Path,
    way: Way<'_>,
    login_path: &Path,
    timeout_s: u64,
    path: &str,
) -> Result<Value, Failure> {
    cleanup_stale(state_dir);
    let login = read_login(login_path)?;
    let path = remote_path(path)?;
    let mut reach = Reach::start(state_dir, way, login, timeout_s)?;
    let command = format!("cat -- {}", quote(&path));
    let mut child = reach.spawn_session(&command, Stdio::null(), Stdio::piped(), Stdio::piped())?;
    let stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            kill_group(child.id() as i64);
            let _ = child.wait();
            return Err(Failure::internal(
                "the session did not expose its standard output",
            ));
        }
    };
    let stderr = match child.stderr.take() {
        Some(stderr) => stderr,
        None => {
            kill_group(child.id() as i64);
            let _ = child.wait();
            return Err(Failure::internal(
                "the session did not expose its standard error",
            ));
        }
    };
    let stderr_reader = spawn_tail_reader(stderr);
    let (sender, receiver) = mpsc::sync_channel::<Vec<u8>>(PIPE_QUEUE);
    let reader = std::thread::spawn(move || {
        let mut stdout = stdout;
        let mut buffer = vec![0u8; 65_536];
        loop {
            match stdout.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    if sender.send(buffer[..count].to_vec()).is_err() {
                        break;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });
    let mut hash = Sha256::new();
    let mut received: u64 = 0;
    let mut child_status = None;
    loop {
        if Instant::now() >= reach.deadline {
            kill_group(child.id() as i64);
            let _ = child.wait();
            reach.abort();
            drop(receiver);
            let _ = reader.join();
            let _ = join_tail(stderr_reader);
            return Err(Failure::new(
                "timeout",
                "sha256 did not finish within the time limit",
            ));
        }
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(chunk) => {
                received += chunk.len() as u64;
                hash.update(&chunk);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if child_status.is_none() {
                    if let Ok(Some(status)) = child.try_wait() {
                        child_status = Some(status);
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(receiver);
    let code = if let Some(status) = child_status {
        status.code().unwrap_or(255)
    } else {
        let outcome = match wait_child(&mut child, reach.deadline) {
            Ok(outcome) => outcome,
            Err(error) => {
                reach.abort();
                let _ = reader.join();
                let _ = join_tail(stderr_reader);
                return Err(error);
            }
        };
        if outcome.timed_out {
            reach.abort();
            let _ = reader.join();
            let _ = join_tail(stderr_reader);
            return Err(Failure::new(
                "timeout",
                "sha256 did not finish within the time limit",
            ));
        }
        outcome.code.unwrap_or(255)
    };
    let _ = reader.join();
    let (stderr, _) = join_tail(stderr_reader)?;
    reach.classify_session_code(code, &stderr)?;
    if code != 0 {
        return Err(Failure::refused(format!(
            "the target could not read `{path}`: {}",
            last_stderr_line(&stderr)
        )));
    }
    reach.close();
    Ok(json!({"bytes": received, "sha256": hex(&hash.finalize())}))
}

impl Reach {
    fn start(
        state_dir: &Path,
        way: Way<'_>,
        login: Login,
        timeout_s: u64,
    ) -> Result<Reach, Failure> {
        let (instance, port, proxy) = match way {
            Way::Instance(instance) => {
                let state = state::requiring(state_dir, instance)?;
                if !state::running(&state) {
                    return Err(Failure::not_running("the target is not running"));
                }
                let port = state
                    .get("ssh_port")
                    .and_then(Value::as_u64)
                    .filter(|port| (1..=65_535).contains(port))
                    .ok_or_else(|| Failure::invalid("the target has no SSH port forwarding"))?;
                (instance, port, None)
            }
            // Whether a peer target runs is the runtime's to know: it asked
            // just before, and asks again when this call fails.
            Way::Via(socket) | Way::Pinned { socket, .. } => ("", 22, Some(proxy_command(socket)?)),
        };
        let known_hosts = match way {
            Way::Pinned { known_hosts, .. } => Some(known_hosts.to_path_buf()),
            _ => None,
        };
        let ssh = std::env::var_os("SYSEMBLE_TARGET_SSH")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("ssh"));
        let path = std::env::var_os("PATH").unwrap_or_else(|| {
            OsString::from("/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
        });
        let dir = create_call_dir(state_dir)?;
        let call_id = dir
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.rsplit_once('-'))
            .map(|(_, suffix)| suffix.to_string())
            .unwrap_or_default();
        let ctl = dir.join("ctl");
        if ctl.as_os_str().as_encoded_bytes().len() >= 108 {
            let _ = fs::remove_dir_all(&dir);
            return Err(Failure::internal("the SSH control-socket path is too long"));
        }
        let mut reach = Reach {
            state_dir: state_dir.to_path_buf(),
            instance: instance.to_string(),
            dir,
            call_id,
            ssh,
            port: port as u16,
            target: match proxy {
                Some(_) => format!("{}@sysemble-peer", login.user),
                None => format!("{}@127.0.0.1", login.user),
            },
            proxy,
            known_hosts,
            auth_args: Vec::new(),
            master: None,
            master_pid: 0,
            master_stderr: PathBuf::new(),
            path,
            deadline: Instant::now() + Duration::from_secs(timeout_s),
            closed: false,
        };
        match reach.start_master(&login) {
            Ok(()) => Ok(reach),
            Err(failure) => {
                reach.close();
                Err(failure)
            }
        }
    }

    fn common(&self) -> Vec<String> {
        let control = self.dir.join("ctl");
        let mut args = vec!["-F".to_string(), "/dev/null".to_string()];
        // A peer target is reached by its `ProxyCommand`: no port of the
        // workspace's is involved.
        if self.proxy.is_none() {
            args.extend(["-p".to_string(), self.port.to_string()]);
        }
        args.extend([
            "-o".to_string(),
            format!("ControlPath={}", control.display()),
            "-o".to_string(),
            match &self.known_hosts {
                Some(_) => "StrictHostKeyChecking=accept-new".to_string(),
                None => "StrictHostKeyChecking=no".to_string(),
            },
            "-o".to_string(),
            match &self.known_hosts {
                Some(file) => format!("UserKnownHostsFile={}", file.display()),
                None => "UserKnownHostsFile=/dev/null".to_string(),
            },
            "-o".to_string(),
            "GlobalKnownHostsFile=/dev/null".to_string(),
            "-o".to_string(),
            "UpdateHostKeys=no".to_string(),
            "-o".to_string(),
            "LogLevel=ERROR".to_string(),
            "-o".to_string(),
            "ConnectTimeout=10".to_string(),
            "-o".to_string(),
            "ConnectionAttempts=1".to_string(),
            "-o".to_string(),
            "AddressFamily=inet".to_string(),
            "-o".to_string(),
            "ServerAliveInterval=5".to_string(),
            "-o".to_string(),
            "ServerAliveCountMax=3".to_string(),
            "-o".to_string(),
            match &self.proxy {
                Some(proxy) => format!("ProxyCommand={proxy}"),
                None => "ProxyCommand=none".to_string(),
            },
            "-o".to_string(),
            "ProxyJump=none".to_string(),
            "-o".to_string(),
            "PermitLocalCommand=no".to_string(),
            "-o".to_string(),
            "ForwardAgent=no".to_string(),
            "-o".to_string(),
            "ForwardX11=no".to_string(),
            "-o".to_string(),
            "ClearAllForwardings=yes".to_string(),
            "-o".to_string(),
            "Tunnel=no".to_string(),
            "-o".to_string(),
            "EscapeChar=none".to_string(),
            "-o".to_string(),
            "RequestTTY=no".to_string(),
            "-T".to_string(),
        ]);
        args.push(self.target.clone());
        args
    }

    fn master_args(&self) -> Vec<String> {
        let mut args = self.common();
        // The destination must come last; The SSH client treats everything after it
        // as the remote command, so the master and authentication options are
        // inserted before the host even though the design table lists the
        // common block first.
        let host = args.pop().expect("target");
        args.extend(
            [
                "-o",
                "ControlMaster=yes",
                "-o",
                "ControlPersist=no",
                "-N",
                "-o",
                "NumberOfPasswordPrompts=1",
            ]
            .iter()
            .map(|value| (*value).to_string()),
        );
        args.extend(self.auth_args.iter().cloned());
        args.push(host);
        args
    }

    fn start_master(&mut self, login: &Login) -> Result<(), Failure> {
        let askpass = self.dir.join("askpass");
        let password_file = self.dir.join("password");
        let password = match &login.auth {
            Auth::Password(password) => password.clone(),
            Auth::Key(path) => {
                let copied = self.dir.join("key");
                let mut key = Vec::new();
                File::open(path)
                    .and_then(|file| file.take(KEY_MAX + 1).read_to_end(&mut key))
                    .map_err(|_| Failure::invalid("the login key could not be read"))?;
                if key.len() as u64 > KEY_MAX {
                    return Err(Failure::invalid("the login key is too large"));
                }
                write_private(&copied, &key)?;
                self.auth_args = vec![
                    "-o".to_string(),
                    "PreferredAuthentications=publickey".to_string(),
                    "-o".to_string(),
                    "PasswordAuthentication=no".to_string(),
                    "-o".to_string(),
                    "KbdInteractiveAuthentication=no".to_string(),
                    "-o".to_string(),
                    "IdentitiesOnly=yes".to_string(),
                    "-i".to_string(),
                    copied.to_string_lossy().into_owned(),
                ];
                Vec::new()
            }
        };
        if matches!(login.auth, Auth::Password(_)) {
            self.auth_args = vec![
                "-o".to_string(),
                "PreferredAuthentications=password,keyboard-interactive".to_string(),
                "-o".to_string(),
                "PubkeyAuthentication=no".to_string(),
            ];
        }
        write_private(&password_file, &password)?;
        let script = format!(
            "#!/bin/sh\nexec cat {}\n",
            quote(&password_file.to_string_lossy())
        );
        write_private(&askpass, script.as_bytes())?;
        set_mode(&askpass, 0o700)?;
        self.master_stderr = self.dir.join("master.stderr");
        let stderr = create_private(&self.master_stderr)?;
        let mut command = Command::new(&self.ssh);
        command.args(self.master_args());
        command
            .env_clear()
            .env("SSH_ASKPASS", &askpass)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env("PATH", &self.path)
            .env("HOME", &self.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr))
            .process_group(0);
        let child = command
            .spawn()
            .map_err(|error| Failure::internal(format!("cannot run ssh: {error}")))?;
        self.master_pid = child.id() as i64;
        self.master = Some(child);
        let setup_deadline = (Instant::now() + MASTER_SETUP_MAX).min(self.deadline);
        loop {
            if !self.master_alive() {
                return Err(self.unreachable_from_master());
            }
            if Instant::now() >= setup_deadline {
                if Instant::now() >= self.deadline {
                    return Err(Failure::new(
                        "timeout",
                        "the SSH master connection did not start within the time limit",
                    ));
                }
                return Err(self.unreachable_from_master());
            }
            match self.run_control(&["-O", "check"], setup_deadline) {
                Ok(0) => {
                    // Logging in is over; nothing asks for these again.
                    let _ = fs::remove_file(&password_file);
                    let _ = fs::remove_file(&askpass);
                    return Ok(());
                }
                Ok(_) => {}
                Err(failure) if failure.code == "timeout" => {}
                Err(failure) => return Err(failure),
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn run_control(&mut self, extra: &[&str], deadline: Instant) -> Result<i32, Failure> {
        let mut args = self.common();
        let host = args.pop().expect("target");
        args.extend(extra.iter().map(|value| (*value).to_string()));
        args.push(host);
        let mut command = Command::new(&self.ssh);
        command
            .args(args)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        command.env("PATH", &self.path).env("HOME", &self.dir);
        let mut child = command
            .spawn()
            .map_err(|error| Failure::internal(format!("cannot run ssh: {error}")))?;
        let limit = deadline.min(Instant::now() + CHECK_STEP_MAX);
        let outcome = wait_child(&mut child, limit)?;
        if outcome.timed_out {
            return Err(Failure::new("timeout", "ssh control command timed out"));
        }
        Ok(outcome.code.unwrap_or(255))
    }

    fn master_alive(&mut self) -> bool {
        let Some(child) = self.master.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) => {
                self.master = None;
                false
            }
            Err(_) => false,
        }
    }

    fn spawn_session(
        &mut self,
        command: &str,
        stdin: Stdio,
        stdout: Stdio,
        stderr: Stdio,
    ) -> Result<Child, Failure> {
        if !self.master_alive() {
            return Err(self.connection_failure());
        }
        let mut args = self.common();
        let host = args.pop().expect("target");
        args.extend(["-o".to_string(), "ControlMaster=no".to_string()]);
        args.push(host);
        args.push("--".to_string());
        args.push(command.to_string());
        Command::new(&self.ssh)
            .args(args)
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.dir)
            .stdin(stdin)
            .stdout(stdout)
            .stderr(stderr)
            .process_group(0)
            .spawn()
            .map_err(|error| Failure::internal(format!("cannot run ssh: {error}")))
    }

    fn probe(&mut self) -> Result<(), Failure> {
        if !self.master_alive() {
            return Err(self.connection_failure());
        }
        let now = Instant::now();
        let remaining = self.deadline.saturating_duration_since(now);
        let configured = std::env::var(PROBE_ENV)
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .map(Duration::from_millis)
            .unwrap_or(PROBE_MAX);
        let limit = configured.min(remaining);
        if limit.is_zero() {
            return Err(self.connection_failure());
        }
        let mut child =
            self.spawn_session("exit 0", Stdio::null(), Stdio::null(), Stdio::null())?;
        let outcome = wait_child(&mut child, now + limit)?;
        if outcome.timed_out {
            return Err(self.connection_failure());
        }
        if outcome.code == Some(0) {
            Ok(())
        } else {
            Err(self.connection_failure())
        }
    }

    fn classify_session_code(&mut self, code: i32, stderr: &[u8]) -> Result<(), Failure> {
        if code != 255 {
            return Ok(());
        }
        if !self.master_alive() {
            return Err(self.connection_failure());
        }
        if connection_stderr_line(stderr) {
            return Err(self.connection_failure());
        }
        self.probe()
    }

    fn connection_failure(&mut self) -> Failure {
        if self.proxy.is_some() {
            // A peer target: whether it is still there is the runtime's to
            // settle; to this tool it is only a connection that failed.
            return self.unreachable_from_master();
        }
        let Some(state) = state::read_state(&self.state_dir) else {
            // The call began with a running target. If its record disappeared
            // during the call, the target stopped or was removed; that is the
            // "not running now" case, not a request for an absent target.
            return Failure::not_running("the target stopped while the command was running");
        };
        if state::instance_of(&state) != Some(self.instance.as_str()) {
            return Failure::not_found("the target no longer exists");
        }
        if state::running(&state) {
            Failure::unreachable(format!(
                "the SSH connection to the target failed: {}",
                self.master_message()
            ))
        } else {
            Failure::not_running("the target stopped while the command was running")
        }
    }

    fn unreachable_from_master(&mut self) -> Failure {
        Failure::unreachable(format!(
            "the SSH connection to the target failed: {}",
            self.master_message()
        ))
    }

    fn master_message(&self) -> String {
        let lines = util::stderr_tail(&self.master_stderr, 5);
        if lines.is_empty() {
            "ssh produced no diagnostic output".to_string()
        } else {
            lines.join(" | ")
        }
    }

    /// End the master at once, without asking it to leave.
    ///
    /// A session hands its output pipes to the master, and the master keeps
    /// them open for as long as the command runs in the target — also after
    /// the session's own process is gone. Whoever gives up on a session must
    /// therefore end the master before waiting for the readers of those
    /// pipes; otherwise the wait lasts as long as the command does.
    fn abort(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        kill_group(self.master_pid);
        if let Some(mut child) = self.master.take() {
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        if self.master_alive() {
            if Instant::now() >= self.deadline {
                kill_group(self.master_pid);
                if let Some(mut child) = self.master.take() {
                    let _ = child.wait();
                }
                let _ = fs::remove_dir_all(&self.dir);
                return;
            }
            let close_deadline = Instant::now() + CLOSE_MAX;
            let _ = self.run_control(&["-O", "exit"], close_deadline);
            let wait_until = Instant::now() + CLOSE_MAX;
            while self.master_alive() && Instant::now() < wait_until {
                std::thread::sleep(Duration::from_millis(20));
            }
            if self.master_alive() {
                kill_group(self.master_pid);
                if let Some(mut child) = self.master.take() {
                    let _ = child.wait();
                }
            }
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Drop for Reach {
    fn drop(&mut self) {
        self.close();
    }
}

// ---------------------------------------------------------------------------
// Login, paths, and local file handling
// ---------------------------------------------------------------------------

fn destination_parent(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

fn read_login(path: &Path) -> Result<Login, Failure> {
    // Opened without following a link, and judged by what was opened: the
    // exchange directory is writable from inside the workspace.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| {
            // A link is removed as a link; what it points at is not touched.
            let _ = fs::remove_file(path);
            Failure::invalid("the login file cannot be read")
        })?;
    let metadata = file
        .metadata()
        .map_err(|_| Failure::invalid("the login file cannot be read"))?;
    if !metadata.is_file() {
        let _ = fs::remove_file(path);
        return Err(Failure::invalid("the login file is not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(LOGIN_MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::invalid("the login file cannot be read"))?;
    // The host owns deletion, but removing the note here as well keeps it out
    // of the exchange directory on every path this tool can observe.
    let _ = fs::remove_file(path);
    if bytes.len() as u64 > LOGIN_MAX {
        return Err(Failure::invalid("the login file is too large"));
    }
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err(Failure::invalid(
            "the login file must be readable only by its owner",
        ));
    }
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| Failure::invalid("the login file is not valid JSON"))?;
    let object = value
        .as_object()
        .ok_or_else(|| Failure::invalid("the login file must be a JSON object"))?;
    if object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(Failure::invalid("the login file version must be 1"));
    }
    let user = object
        .get("user")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::invalid("the login file needs a user"))?;
    if user.is_empty() || user.contains('\0') || user.contains('\n') || user.contains('\r') {
        return Err(Failure::invalid("the login user is not valid"));
    }
    let password_value = object.get("password");
    let key_value = object.get("key");
    if password_value.is_some() == key_value.is_some() {
        return Err(Failure::invalid(
            "the login file must contain exactly one of password and key",
        ));
    }
    let password = password_value
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| Failure::invalid("the login password must be a string"))
        })
        .transpose()?;
    let key = key_value
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| Failure::invalid("the login key must be a string"))
        })
        .transpose()?;
    match (password, key) {
        (Some(password), None) => Ok(Login {
            user: user.to_string(),
            auth: Auth::Password(password.as_bytes().to_vec()),
        }),
        (None, Some(key)) => {
            let key_path = PathBuf::from(key);
            if !key_path.is_absolute()
                || key.contains('\0')
                || key.contains('\n')
                || key.contains('\r')
            {
                return Err(Failure::invalid("the login key path is not valid"));
            }
            let metadata = fs::metadata(&key_path)
                .map_err(|_| Failure::invalid("the login key does not exist"))?;
            if !metadata.is_file() {
                return Err(Failure::invalid("the login key is not a regular file"));
            }
            Ok(Login {
                user: user.to_string(),
                auth: Auth::Key(key_path),
            })
        }
        _ => Err(Failure::invalid(
            "the login file must contain exactly one of password and key",
        )),
    }
}

fn read_command(path: &Path) -> Result<String, Failure> {
    let bytes = fs::read(path).map_err(|_| {
        Failure::not_found(format!(
            "the command file does not exist: {}",
            path.display()
        ))
    })?;
    if bytes.is_empty() || bytes.len() > COMMAND_MAX || bytes.contains(&0) {
        return Err(Failure::invalid(
            "the command must be 1 to 65536 bytes and contain no NUL",
        ));
    }
    String::from_utf8(bytes).map_err(|_| Failure::invalid("the command is not valid UTF-8"))
}

/// Open the file to send. It is opened once, without following a link, and
/// everything said about it afterwards — that it is a regular file, its
/// length, its digest — is said of what was opened, not of the path.
fn open_put_source(path: &Path) -> Result<File, Failure> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| {
            if error.raw_os_error() == Some(libc::ELOOP) {
                Failure::invalid("the source is not a regular file")
            } else if error.kind() == std::io::ErrorKind::NotFound {
                Failure::not_found(format!(
                    "the source file does not exist: {}",
                    path.display()
                ))
            } else {
                Failure::not_found(format!(
                    "the source file cannot be read: {}",
                    path.display()
                ))
            }
        })?;
    let metadata = file.metadata().map_err(|_| {
        Failure::not_found(format!(
            "the source file cannot be read: {}",
            path.display()
        ))
    })?;
    if !metadata.is_file() {
        return Err(Failure::invalid("the source is not a regular file"));
    }
    if metadata.len() > PUT_MAX {
        return Err(Failure::invalid(format!(
            "the source is larger than {PUT_MAX} bytes"
        )));
    }
    Ok(file)
}

/// What the sender got through, and why it stopped early if it did.
struct Sent {
    bytes: u64,
    sha256: String,
    problem: Option<SendProblem>,
}

enum SendProblem {
    /// The file grew past the limit after it was opened.
    TooLarge,
    Read(String),
    /// The other end of the pipe went away. How the session ended says why.
    Write,
}

/// Feed `source` to a session's standard input, taking the digest of the
/// very bytes that are sent: the answer describes what went to the target,
/// whatever happens to the file meanwhile.
fn spawn_sender(mut source: File, mut stdin: std::process::ChildStdin) -> JoinHandle<Sent> {
    std::thread::spawn(move || {
        let mut hash = Sha256::new();
        let mut bytes: u64 = 0;
        let mut buffer = vec![0u8; 65_536];
        let problem = loop {
            match source.read(&mut buffer) {
                Ok(0) => break None,
                Ok(count) => {
                    if bytes + count as u64 > PUT_MAX {
                        break Some(SendProblem::TooLarge);
                    }
                    if stdin.write_all(&buffer[..count]).is_err() {
                        break Some(SendProblem::Write);
                    }
                    hash.update(&buffer[..count]);
                    bytes += count as u64;
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => break Some(SendProblem::Read(error.to_string())),
            }
        };
        // Closing the pipe is what tells the target's `cat` the file is over.
        drop(stdin);
        Sent {
            bytes,
            sha256: hex(&hash.finalize()),
            problem,
        }
    })
}

fn remote_path(raw: &str) -> Result<String, Failure> {
    if raw.is_empty()
        || !Path::new(raw).is_absolute()
        || raw.len() > PATH_MAX
        || raw.contains('\0')
        || raw.contains('\n')
        || raw.contains('\r')
    {
        return Err(Failure::invalid(
            "the target path must be absolute, 1 to 4096 bytes, without NUL or newline",
        ));
    }
    Ok(raw.to_string())
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn create_call_dir(state_dir: &Path) -> Result<PathBuf, Failure> {
    let root = state_dir.join("ssh");
    fs::create_dir_all(&root)
        .map_err(|error| Failure::internal(format!("cannot create {}: {error}", root.display())))?;
    set_mode(&root, 0o700)?;
    for _ in 0..20 {
        let name = format!("{}-{}", std::process::id(), random_hex());
        let dir = root.join(name);
        match fs::create_dir(&dir) {
            Ok(()) => {
                set_mode(&dir, 0o700)?;
                return Ok(dir);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(Failure::internal(format!(
                    "cannot create the call directory: {error}"
                )))
            }
        }
    }
    Err(Failure::internal("cannot allocate a call directory"))
}

fn random_hex() -> String {
    let mut bytes = [0u8; 8];
    if let Ok(mut file) = File::open("/dev/urandom") {
        if file.read_exact(&mut bytes).is_ok() {
            return hex(&bytes);
        }
    }
    let mut hasher = Sha256::new();
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            .to_le_bytes(),
    );
    hex(&hasher.finalize()[..8])
}

pub fn cleanup_stale(state_dir: &Path) {
    let root = state_dir.join("ssh");
    let Ok(entries) = fs::read_dir(&root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some((pid, suffix)) = name.split_once('-') else {
            continue;
        };
        if suffix.len() != 16 || !suffix.chars().all(|ch| ch.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(pid) = pid.parse::<i64>() else {
            continue;
        };
        if pid <= 1 || pid == std::process::id() as i64 {
            continue;
        }
        if util::process_exists(pid) {
            continue;
        }
        let path = entry.path();
        if let Ok(metadata) = fs::symlink_metadata(&path) {
            if metadata.file_type().is_dir() {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}

fn kill_group(pid: i64) {
    if pid > 1 {
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
        }
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGKILL);
        }
    }
}

#[derive(Debug)]
struct ChildOutcome {
    code: Option<i32>,
    timed_out: bool,
}

fn wait_child(child: &mut Child, deadline: Instant) -> Result<ChildOutcome, Failure> {
    loop {
        if Instant::now() >= deadline {
            kill_group(child.id() as i64);
            let _ = child.wait();
            return Ok(ChildOutcome {
                code: None,
                timed_out: true,
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                return Ok(ChildOutcome {
                    code: Some(status.code().unwrap_or(255)),
                    timed_out: false,
                });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(error) => {
                // Nothing more will be learnt about it: end it rather than
                // leave it behind.
                kill_group(child.id() as i64);
                let _ = child.wait();
                return Err(Failure::internal(format!("cannot wait for ssh: {error}")));
            }
        }
    }
}

fn create_private(path: &Path) -> Result<File, Failure> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            Failure::internal(format!("cannot create {}: {error}", parent.display()))
        })?;
    }
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| Failure::internal(format!("cannot create {}: {error}", path.display())))
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let mut file = create_private(path)?;
    file.write_all(bytes)
        .map_err(|error| Failure::internal(format!("cannot write {}: {error}", path.display())))?;
    set_mode(path, 0o600)
}

fn set_mode(path: &Path, mode: u32) -> Result<(), Failure> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|error| {
        Failure::internal(format!(
            "cannot set permissions on {}: {error}",
            path.display()
        ))
    })
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    util::atomic_write(path, bytes)
        .map_err(|error| Failure::internal(format!("cannot write {}: {error}", path.display())))
}

fn spawn_tail_reader<R: Read + Send + 'static>(mut reader: R) -> JoinHandle<(Vec<u8>, u64)> {
    std::thread::spawn(move || {
        let mut tail: Vec<u8> = Vec::with_capacity(OUTPUT_TAIL as usize);
        let mut total: u64 = 0;
        let mut buffer = [0u8; OUTPUT_TAIL as usize];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    total = total.saturating_add(count as u64);
                    let keep = OUTPUT_TAIL as usize;
                    if count >= keep {
                        tail.clear();
                        tail.extend_from_slice(&buffer[count - keep..count]);
                    } else {
                        let excess = (tail.len() + count).saturating_sub(keep);
                        if excess > 0 {
                            tail.drain(..excess);
                        }
                        tail.extend_from_slice(&buffer[..count]);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        (tail, total)
    })
}

fn join_tail(handle: JoinHandle<(Vec<u8>, u64)>) -> Result<(Vec<u8>, u64), Failure> {
    handle
        .join()
        .map_err(|_| Failure::internal("the session output reader stopped unexpectedly"))
}

fn create_new_nofollow(path: &Path) -> Result<File, Failure> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| Failure::internal(format!("cannot create {}: {error}", path.display())))
}

fn last_stderr_line(tail: &[u8]) -> String {
    util::stderr_tail_from_bytes(tail, 1)
        .into_iter()
        .next()
        .unwrap_or_else(|| "ssh reported no error output".to_string())
}

fn connection_stderr_line(tail: &[u8]) -> bool {
    let lines = util::stderr_tail_from_bytes(tail, 1);
    let Some(line) = lines.first() else {
        return false;
    };
    if line.starts_with("mux_client_")
        || line.starts_with("Shared connection to ")
        || line.starts_with("ControlSocket ")
    {
        return true;
    }
    if let Some(rest) = line.strip_prefix("channel ") {
        if let Some((number, suffix)) = rest.split_once(": open failed") {
            return !number.is_empty()
                && number.chars().all(|ch| ch.is_ascii_digit())
                && suffix.is_empty();
        }
    }
    false
}

fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}

fn duration_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u64::MAX as u128) as u64
}
