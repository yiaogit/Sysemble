//! Shared helpers for the CLI integration tests: temporary homes, a scripted
//! fake runtime that speaks the contract K3 wire format, and a process runner.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{json, Value};

pub const BIN: &str = env!("CARGO_BIN_EXE_sysemble");

pub fn write_executable(path: &Path, bytes: &[u8]) {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    let mut child = Command::new("sh")
        .arg("-c")
        .arg("cat > \"$1\" && chmod 755 \"$1\"")
        .arg("sh")
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawn executable writer");
    child
        .stdin
        .take()
        .expect("writer stdin")
        .write_all(bytes)
        .expect("write executable");
    let status = child.wait().expect("wait executable writer");
    assert!(
        status.success(),
        "cannot write executable {}",
        path.display()
    );
}
pub fn copy_executable(path: &Path, source: &Path) {
    write_executable(path, &std::fs::read(source).unwrap());
}

/// A unique home under `/tmp` (contract K2: tests always use `/tmp`).
pub struct TempHome {
    path: PathBuf,
}

impl TempHome {
    pub fn new(label: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = Path::new("/tmp").join(format!(
            "sysemble-cli-test-{}-{id}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temporary home");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn join(&self, part: &str) -> PathBuf {
        self.path.join(part)
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        remove_tree(&self.path);
    }
}

/// Make every directory in `root` owner-writable without following symlinks,
/// then remove the tree. If it still cannot be removed, say which directory
/// and what the error was; a test's cleanup does not panic.
pub fn remove_tree(root: &Path) {
    fn open_dirs(dir: &Path) -> std::io::Result<()> {
        let metadata = std::fs::symlink_metadata(dir)?;
        if !metadata.file_type().is_dir() {
            return Ok(());
        }
        let mode = metadata.permissions().mode();
        if mode & 0o700 != 0o700 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode | 0o700))?;
        }
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                open_dirs(&entry.path())?;
            }
        }
        Ok(())
    }
    let _ = open_dirs(root);
    if let Err(error) = std::fs::remove_dir_all(root) {
        if error.kind() != std::io::ErrorKind::NotFound {
            eprintln!(
                "could not remove the temporary directory {}: {error}",
                root.display()
            );
        }
    }
}

/// A small scripted Unix-socket server. Each accepted connection is one
/// request; `handler` receives the connection index, the parsed request and the
/// stream to write the reply frames to.
pub struct FakeServer {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl FakeServer {
    pub fn start<F>(home: &Path, handler: F) -> Self
    where
        F: FnMut(usize, &Value, &mut UnixStream) + Send + 'static,
    {
        let run_dir = home.join("run");
        std::fs::create_dir_all(&run_dir).expect("create run dir");
        let socket = sysemble_runtime::HomeLayout::new(home).socket_path();
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).expect("bind fake socket");
        listener
            .set_nonblocking(true)
            .expect("non-blocking listener");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_requests = Arc::clone(&requests);
        let thread_stop = Arc::clone(&stop);
        let join = thread::Builder::new()
            .name("fake-runtime".to_string())
            .spawn(move || {
                let mut handler = handler;
                let mut index = 0;
                while !thread_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let mut reader =
                                BufReader::new(stream.try_clone().expect("clone stream"));
                            let mut line = String::new();
                            if reader.read_line(&mut line).is_err() || line.is_empty() {
                                continue;
                            }
                            let Ok(request) = serde_json::from_str::<Value>(line.trim_end()) else {
                                continue;
                            };
                            thread_requests
                                .lock()
                                .expect("requests lock")
                                .push(request.clone());
                            handler(index, &request, &mut stream);
                            index += 1;
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn fake runtime");
        Self {
            socket,
            stop,
            join: Some(join),
            requests,
        }
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    pub fn requests(&self) -> Vec<Value> {
        self.requests.lock().expect("requests lock").clone()
    }

    pub fn request_count(&self) -> usize {
        self.requests.lock().expect("requests lock").len()
    }

    pub fn wait_for_requests(&self, count: usize) -> bool {
        for _ in 0..200 {
            if self.request_count() >= count {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// Serialize one frame followed by a newline.
pub fn send_frame(stream: &mut UnixStream, frame: &Value) {
    serde_json::to_writer(&mut *stream, frame).expect("encode frame");
    stream.write_all(b"\n").expect("frame newline");
    stream.flush().expect("flush frame");
}

pub fn send_raw(stream: &mut UnixStream, bytes: &[u8]) {
    stream.write_all(bytes).expect("raw bytes");
    stream.flush().expect("flush raw");
}

pub fn request_id(request: &Value) -> &str {
    request
        .get("id")
        .and_then(Value::as_str)
        .expect("request id")
}

pub fn event_frame(id: &str, kind: &str, data: &str) -> Value {
    json!({"id": id, "event": kind, "data": data})
}

pub fn result_frame(id: &str, result: &Value) -> Value {
    json!({"id": id, "result": result})
}

pub fn error_frame(id: &str, code: &str, message: &str, next: Option<&str>) -> Value {
    let retryable = matches!(
        code,
        "SYSEMBLE_APP_NOT_RUNNING"
            | "SYSEMBLE_TIMEOUT"
            | "SYSEMBLE_GUEST_UNREACHABLE"
            | "SYSEMBLE_BUSY"
            | "SYSEMBLE_NOT_READY"
    );
    json!({
        "id": id,
        "error": {
            "code": code,
            "message": message,
            "retryable": retryable,
            "next": next,
        }
    })
}

pub fn exec_result(exit_code: i64) -> Value {
    json!({"exit_code": exit_code, "duration_ms": 12, "job": null})
}

pub fn empty_env_list() -> Value {
    json!({"envs": []})
}

/// Build a CLI command with the test home and without ambient SYSEMBLE_* state.
pub fn cli_command(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> Command {
    let mut command = Command::new(BIN);
    command
        .args(args)
        .env("SYSEMBLE_HOME", home)
        .env("HOME", home)
        .env("SYSEMBLE_NO_AUTOSTART", "1")
        .env_remove("SYSEMBLE_SESSION")
        .env_remove("SYSEMBLE_AGENT")
        .env_remove("SYSEMBLE_APP")
        .env_remove("SYSEMBLE_CONNECT_TIMEOUT")
        .env_remove("SYSEMBLE_LANG");
    for (key, value) in envs {
        command.env(key, value);
    }
    command
}

pub fn run(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
    cli_command(home, args, envs)
        .output()
        .expect("run sysemble")
}

pub fn run_with_stdin(home: &Path, args: &[&str], envs: &[(&str, &str)], stdin: &[u8]) -> Output {
    let mut child = cli_command(home, args, envs)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sysemble");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin)
        .expect("write stdin");
    child.wait_with_output().expect("wait sysemble")
}

pub fn exit_code(output: &Output) -> i32 {
    output
        .status
        .code()
        .expect("sysemble terminated by a signal")
}

pub fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Parse stdout as exactly one JSON value (no trailing text allowed).
pub fn one_json_object(output: &Output) -> Value {
    let text = stdout(output);
    serde_json::from_str(text.trim())
        .unwrap_or_else(|error| panic!("stdout is not one JSON object ({error}): {text}"))
}

pub fn read_all(reader: impl Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut reader = reader;
    reader.read_to_end(&mut bytes).expect("read");
    bytes
}
