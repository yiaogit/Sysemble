//! S11 core: the local interface service shared by the Tauri host and the
//! headless test host.
//!
//! No Tauri and no GUI dependency lives here. This crate owns the Unix-socket
//! transport, the line-oriented JSON protocol, the peer-uid check, the
//! single-instance probe, and the "busy blocks quit" policy. Hosts plug in
//! through [`Host`] for the things only they can do (windows, tray, activation
//! policy, process exit).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Protocol version, mirrors the `v` field of design 0005 §4.2.
pub const PROTOCOL_VERSION: u64 = 1;

/// Default socket directory used by the spike.
pub const DEFAULT_RUN_DIR: &str = "/tmp/sysemble-spike-s11/run";

/// What a host (Tauri app or headless test host) must provide.
pub trait Host: Send + Sync + 'static {
    /// `"tauri"` or `"headless"`.
    fn kind(&self) -> &'static str;

    /// Create the main window if needed, show it and focus it.
    fn show_window(&self) -> Result<(), String>;

    /// Destroy the main window. The process must keep running.
    fn close_window(&self) -> Result<(), String>;

    /// Number of live windows.
    fn windows_open(&self) -> usize;

    /// Whether a menu-bar (tray) icon was created.
    fn tray_created(&self) -> bool;

    /// Current macOS activation policy: `"regular"` or `"accessory"`.
    fn activation_policy(&self) -> String;

    /// Change the activation policy (experiment c).
    fn set_activation_policy(&self, value: &str) -> Result<(), String>;

    /// Ask the host to terminate the process through its normal exit path.
    /// Called after the reply was flushed. Must return.
    fn request_exit(&self);

    /// Terminate the process through AppKit's `terminate:` selector, i.e. the
    /// same entry point a real Cmd+Q, Dock "Quit" or logout uses. Only used to
    /// measure what is interceptable (experiment f).
    fn force_terminate(&self) -> Result<(), String> {
        Err("force terminate unsupported by this host".to_string())
    }
}

/// Result of binding the socket at startup.
pub enum Startup {
    Serving(Arc<Server>, UnixListener),
    /// A listener already exists on the socket. `pid` is present when it
    /// answered a `ping`.
    AlreadyRunning { pid: Option<u64> },
}

/// What to do after a reply has been written.
enum After {
    Nothing,
    Exit,
    ForceTerminate,
}

/// Shared, thread-safe state of one running interface service.
pub struct Server {
    host: Arc<dyn Host>,
    sock_path: PathBuf,
    started: Instant,
    background: bool,
    busy: AtomicBool,
    shutting_down: AtomicBool,
    ready: AtomicBool,
    socket_owned: AtomicBool,
    cleaned: AtomicBool,
    quit_refusals: AtomicU64,
    peer_rejections: AtomicU64,
    sleep_calls: AtomicU64,
}

impl Server {
    /// Bind the socket, or report an already-running instance.
    ///
    /// A live ping means another instance is running. A refused connection is
    /// a leftover from kill -9; the file is removed and rebound. A connection
    /// that accepts but never answers is treated as alive (conservative: never
    /// steal a socket from a process that may be hung).
    pub fn prepare(
        dir: &Path,
        sock: &Path,
        host: Arc<dyn Host>,
        background: bool,
    ) -> std::io::Result<Startup> {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;

        if sock.exists() {
            match probe(sock) {
                Probe::Alive(pid) => return Ok(Startup::AlreadyRunning { pid }),
                Probe::Dead => {
                    std::fs::remove_file(sock)?;
                }
            }
        }

        let listener = match UnixListener::bind(sock) {
            Ok(listener) => listener,
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                match probe(sock) {
                    Probe::Alive(pid) => return Ok(Startup::AlreadyRunning { pid }),
                    Probe::Dead => {
                        std::fs::remove_file(sock)?;
                    }
                }
                UnixListener::bind(sock)?
            }
            Err(error) => return Err(error),
        };
        std::fs::set_permissions(sock, std::fs::Permissions::from_mode(0o600))?;

        Ok(Startup::Serving(
            Arc::new(Server {
                host,
                sock_path: sock.to_path_buf(),
                started: Instant::now(),
                background,
                busy: AtomicBool::new(false),
                shutting_down: AtomicBool::new(false),
                ready: AtomicBool::new(false),
                socket_owned: AtomicBool::new(true),
                cleaned: AtomicBool::new(false),
                quit_refusals: AtomicU64::new(0),
                peer_rejections: AtomicU64::new(0),
                sleep_calls: AtomicU64::new(0),
            }),
            listener,
        ))
    }

    pub fn sock_path(&self) -> &Path {
        &self.sock_path
    }

    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    /// Mark the host as fully initialised (window/tray created). Until this is
    /// set, `ping` still answers but reports `ready:false`, so a client can
    /// tell "socket bound" from "runtime usable".
    pub fn mark_ready(&self) {
        self.ready.store(true, Ordering::SeqCst);
    }

    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }

    pub fn set_busy(&self, value: bool) {
        self.busy.store(value, Ordering::SeqCst);
    }

    pub fn note_refusal(&self) {
        self.quit_refusals.fetch_add(1, Ordering::SeqCst);
    }

    /// True when a quit request may proceed. Called by the API `quit` method,
    /// the tray menu, and the app's `ExitRequested` handler, so the policy has
    /// exactly one owner.
    pub fn quit_allowed(&self) -> bool {
        !self.busy()
    }

    /// Remove the socket file if this process created it. Idempotent.
    pub fn cleanup_socket(&self) {
        if self.socket_owned.load(Ordering::SeqCst)
            && self
                .cleaned
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            let _ = std::fs::remove_file(&self.sock_path);
        }
    }

    /// Accept loop. Runs on a plain thread; each connection gets its own
    /// thread with blocking reads and writes.
    pub fn run(self: &Arc<Self>, listener: UnixListener) {
        listener.set_nonblocking(true).ok();
        while !self.shutting_down.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _addr)) => {
                    stream.set_nonblocking(false).ok();
                    let server = Arc::clone(self);
                    thread::spawn(move || server.handle(stream));
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(_error) => {
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
        self.cleanup_socket();
    }

    fn handle(self: Arc<Self>, stream: UnixStream) {
        // getpeereid: drop connections from any other system user.
        match peer_uid(&stream) {
            Ok(uid) if uid == unsafe { libc::geteuid() } => {}
            _ => {
                self.peer_rejections.fetch_add(1, Ordering::SeqCst);
                return;
            }
        }

        let mut writer = match stream.try_clone() {
            Ok(writer) => writer,
            Err(_) => return,
        };
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        if line.len() > 1_048_576 {
            let _ = write_reply(
                &mut writer,
                json!({"id": null, "error": {
                    "code": "S11_REQUEST_TOO_LARGE",
                    "message": "request line exceeds 1 MiB"}}),
            );
            return;
        }

        let request: Value = match serde_json::from_str(line.trim()) {
            Ok(value) => value,
            Err(error) => {
                let _ = write_reply(
                    &mut writer,
                    json!({"id": null, "error": {
                        "code": "S11_BAD_JSON", "message": error.to_string()}}),
                );
                return;
            }
        };

        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let version = request.get("v").and_then(Value::as_u64).unwrap_or(0);
        if version != PROTOCOL_VERSION {
            let _ = write_reply(
                &mut writer,
                json!({"id": id, "error": {
                    "code": "S11_VERSION_MISMATCH",
                    "message": format!(
                        "request v{version}, this host speaks v{PROTOCOL_VERSION}")}}),
            );
            return;
        }
        let method = request.get("method").and_then(Value::as_str).unwrap_or("");
        let params = request.get("params").cloned().unwrap_or(Value::Null);

        let (reply, after) = self.dispatch(method, &params, &id);
        if write_reply(&mut writer, reply).is_err() {
            return;
        }
        match after {
            After::Nothing => {}
            After::Exit => {
                self.shutting_down.store(true, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(30));
                self.cleanup_socket();
                self.host.request_exit();
            }
            After::ForceTerminate => {
                thread::sleep(Duration::from_millis(100));
                if let Err(error) = self.host.force_terminate() {
                    eprintln!("s11: force terminate failed: {error}");
                }
            }
        }
    }

    fn dispatch(&self, method: &str, params: &Value, id: &Value) -> (Value, After) {
        let ok = |result: Value| json!({"id": id, "result": result});
        let err = |code: &str, message: String| {
            json!({"id": id, "error": {"code": code, "message": message}})
        };
        match method {
            "ping" => (
                ok(json!({
                    "pong": true,
                    "ready": self.ready(),
                    "pid": std::process::id(),
                    "uptime_ms": self.started.elapsed().as_millis() as u64,
                })),
                After::Nothing,
            ),
            "state" => (
                ok(json!({
                    "windows_open": self.host.windows_open(),
                    "tray_created": self.host.tray_created(),
                    "activation_policy": self.host.activation_policy(),
                    "busy": self.busy(),
                    "background": self.background,
                    "ready": self.ready(),
                    "kind": self.host.kind(),
                    "pid": std::process::id(),
                    "uptime_ms": self.started.elapsed().as_millis() as u64,
                    "quit_refusals": self.quit_refusals.load(Ordering::SeqCst),
                    "peer_rejections": self.peer_rejections.load(Ordering::SeqCst),
                    "sleep_calls": self.sleep_calls.load(Ordering::SeqCst),
                })),
                After::Nothing,
            ),
            "window.show" => match self.host.show_window() {
                Ok(()) => (
                    ok(json!({"shown": true, "windows_open": self.host.windows_open()})),
                    After::Nothing,
                ),
                Err(message) => (err("S11_NO_WINDOW", message), After::Nothing),
            },
            "window.close" => match self.host.close_window() {
                Ok(()) => (
                    ok(json!({"closed": true, "windows_open": self.host.windows_open()})),
                    After::Nothing,
                ),
                Err(message) => (err("S11_NO_WINDOW", message), After::Nothing),
            },
            "policy.set" => {
                let value = params.get("value").and_then(Value::as_str).unwrap_or("");
                match self.host.set_activation_policy(value) {
                    Ok(()) => (
                        ok(json!({"activation_policy": self.host.activation_policy()})),
                        After::Nothing,
                    ),
                    Err(message) => (err("S11_BAD_POLICY", message), After::Nothing),
                }
            }
            "busy.set" => {
                let Some(value) = params.get("value").and_then(Value::as_bool) else {
                    return (
                        err("S11_BAD_PARAMS", "busy.set needs {\"value\": bool}".into()),
                        After::Nothing,
                    );
                };
                self.set_busy(value);
                (ok(json!({"busy": self.busy()})), After::Nothing)
            }
            "quit" => {
                if !self.quit_allowed() {
                    self.note_refusal();
                    (
                        ok(json!({
                            "quit": false,
                            "refused": true,
                            "reason": "busy",
                            "next": "busy.set false, then quit again",
                        })),
                        After::Nothing,
                    )
                } else {
                    (ok(json!({"quit": true, "refused": false})), After::Exit)
                }
            }
            "diag.open" => {
                // Launch a .app through /usr/bin/open from inside this
                // (unsandboxed) process, so the comparison is not affected by
                // the calling shell's sandbox.
                let app = params.get("app").and_then(Value::as_str).unwrap_or("");
                if !app.starts_with("/tmp/sysemble-spike-s11/") {
                    return (
                        err("S11_BAD_PARAMS", "app must live under /tmp/sysemble-spike-s11".into()),
                        After::Nothing,
                    );
                }
                let mut command = std::process::Command::new("/usr/bin/open");
                command.args(["-g", "-a", app]);
                if let Some(pair) = params.get("env").and_then(Value::as_str) {
                    command.args(["--env", pair]);
                }
                if let Some(args) = params.get("args").and_then(Value::as_array) {
                    command.arg("--args");
                    for arg in args {
                        if let Some(arg) = arg.as_str() {
                            command.arg(arg);
                        }
                    }
                }
                match command.output() {
                    Ok(output) => (
                        ok(json!({
                            "status": output.status.code(),
                            "stderr": String::from_utf8_lossy(&output.stderr),
                        })),
                        After::Nothing,
                    ),
                    Err(error) => (err("S11_DIAG_FAILED", error.to_string()), After::Nothing),
                }
            }
            "app.terminate" => (
                ok(json!({
                    "terminating": true,
                    "path": "NSApplication terminate: (same as Cmd+Q / Dock Quit)",
                })),
                After::ForceTerminate,
            ),
            "sleep" => {
                let ms = params
                    .get("ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    .min(60_000);
                self.sleep_calls.fetch_add(1, Ordering::SeqCst);
                let began = Instant::now();
                thread::sleep(Duration::from_millis(ms));
                (
                    ok(json!({
                        "requested_ms": ms,
                        "waited_ms": began.elapsed().as_millis() as u64,
                    })),
                    After::Nothing,
                )
            }
            other => (
                err("S11_UNKNOWN_METHOD", format!("unknown method `{other}`")),
                After::Nothing,
            ),
        }
    }
}

fn write_reply(writer: &mut UnixStream, value: Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

enum Probe {
    Alive(Option<u64>),
    Dead,
}

/// Connect to a socket and ask `ping`.
fn probe(sock: &Path) -> Probe {
    let Ok(mut stream) = UnixStream::connect(sock) else {
        return Probe::Dead;
    };
    stream
        .set_read_timeout(Some(Duration::from_millis(900)))
        .ok();
    let request = format!(
        "{{\"v\":{PROTOCOL_VERSION},\"id\":\"probe\",\"method\":\"ping\",\"params\":{{}}}}\n"
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return Probe::Alive(None);
    }
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return Probe::Alive(None);
    }
    match serde_json::from_str::<Value>(line.trim()) {
        Ok(value)
            if value
                .get("result")
                .and_then(|result| result.get("pong"))
                .and_then(Value::as_bool)
                == Some(true) =>
        {
            Probe::Alive(
                value
                    .get("result")
                    .and_then(|result| result.get("pid"))
                    .and_then(Value::as_u64),
            )
        }
        _ => Probe::Alive(None),
    }
}

fn peer_uid(stream: &UnixStream) -> std::io::Result<u32> {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(uid)
}
