//! Acceptance tests for the headless test host (item 17) and for the
//! not-ready gate through the real binary (part of item 2).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

fn write_executable(path: &Path, bytes: &[u8]) {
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
fn write_executable_from(path: &Path, source: &Path) {
    write_executable(path, &std::fs::read(source).unwrap());
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempHome(PathBuf);

impl TempHome {
    fn new(tag: &str) -> Self {
        let counter = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "sysemble-testhost-{}-{counter}-{tag}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp home");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        remove_tree(&self.0);
    }
}

/// Make every directory in `root` owner-writable without following symlinks,
/// then remove the tree. If it still cannot be removed, say which directory
/// and what the error was; a test's cleanup does not panic.
fn remove_tree(root: &Path) {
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

fn testhost_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_sysemble-testhost"))
}

fn spawn(home: &Path, not_ready: bool, trust_client_actor: bool) -> (Child, String, PathBuf) {
    spawn_with_env(home, not_ready, trust_client_actor, &[])
}

fn spawn_with_env(
    home: &Path,
    not_ready: bool,
    trust_client_actor: bool,
    environment: &[(&str, String)],
) -> (Child, String, PathBuf) {
    let mut command = Command::new(testhost_binary());
    command
        .arg("--home")
        .arg(home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in environment {
        command.env(key, value);
    }
    if not_ready {
        command.arg("--not-ready");
    }
    if trust_client_actor {
        command.arg("--trust-client-actor");
    }
    let mut child = command.spawn().expect("spawn testhost");
    let stdout = child.stdout.take().expect("stdout");
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let _ = reader.read_line(&mut line);
        let _ = sender.send(line);
    });
    let line = receiver
        .recv_timeout(Duration::from_secs(15))
        .expect("testhost did not print a startup line");
    let trimmed = line.trim_end().to_string();
    let socket = PathBuf::from(
        trimmed
            .strip_prefix("ready ")
            .or_else(|| trimmed.strip_prefix("listening "))
            .unwrap_or_else(|| panic!("unexpected first line: {trimmed:?}")),
    );
    (child, trimmed, socket)
}

fn request(socket: &Path, request: Value) -> Vec<Value> {
    let mut stream = UnixStream::connect(socket).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    let line = serde_json::to_string(&request).expect("encode");
    stream.write_all(line.as_bytes()).expect("write");
    stream.write_all(b"\n").expect("newline");
    stream.flush().expect("flush");
    let mut reader = BufReader::new(stream);
    let mut frames: Vec<Value> = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).expect("read reply");
        assert!(!line.is_empty(), "connection closed before a final frame");
        frames.push(serde_json::from_str(&line).expect("reply is JSON"));
        if frames
            .last()
            .and_then(|frame| frame.get("result").or_else(|| frame.get("error")))
            .is_some()
        {
            break;
        }
    }
    frames
}

fn hello(socket: &Path) -> Value {
    let frames = request(
        socket,
        json!({
            "v": 11,
            "id": "h1",
            "method": "hello",
            "params": {},
            "client": {"cli": "test", "session": "s", "agent": "test", "cwd": "/tmp"}
        }),
    );
    frames.last().expect("reply").clone()
}

fn stop_with_sigterm(child: &mut Child) {
    // SAFETY: `child.id()` is a live pid and SIGTERM is a valid signal number.
    let result = unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    assert_eq!(result, 0, "kill(SIGTERM) failed");
}

fn wait_for_exit(child: &mut Child) -> std::process::ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("testhost did not exit within 15 seconds of SIGTERM");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Acceptance 17: prints `ready`, exits 0 on SIGTERM and removes its socket.
#[test]
fn acceptance_17_testhost_ready_sigterm_and_socket_cleanup() {
    let home = TempHome::new("ready");
    let (mut child, ready_line, socket) = spawn(home.path(), false, false);
    assert_eq!(
        ready_line,
        format!("ready {}", socket.display()),
        "unexpected ready line"
    );
    assert!(socket.exists(), "socket file should exist after ready");
    let reply = hello(&socket);
    assert_eq!(reply["result"]["protocol"], 11);
    assert_eq!(reply["result"]["ready"], true);

    stop_with_sigterm(&mut child);
    let status = wait_for_exit(&mut child);
    assert_eq!(status.code(), Some(0), "testhost exit status: {status:?}");
    assert!(!socket.exists(), "socket file should be removed on exit");
}

/// Acceptance 2 through the real binary: `--not-ready` keeps the gate closed.
#[test]
fn acceptance_02_testhost_not_ready_gate() {
    let home = TempHome::new("not-ready");
    let (mut child, listening_line, socket) = spawn(home.path(), true, false);

    assert!(
        listening_line.starts_with("listening "),
        "not-ready start must use `listening`, got {listening_line:?}"
    );
    let hello_reply = hello(&socket);
    assert_eq!(hello_reply["result"]["ready"], false);

    let frames = request(
        &socket,
        json!({
            "v": 11,
            "id": "l1",
            "method": "env.list",
            "params": {},
            "client": {"cli": "test", "session": "s", "agent": "test", "cwd": "/tmp"}
        }),
    );
    let last = frames.last().expect("reply");
    assert_eq!(last["error"]["code"], "SYSEMBLE_NOT_READY");
    assert_eq!(last["error"]["retryable"], true);

    stop_with_sigterm(&mut child);
    assert_eq!(wait_for_exit(&mut child).code(), Some(0));
}

fn oplog_records(home: &Path) -> Vec<Value> {
    let dir = home.join("oplog");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("read oplog dir")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("jsonl"))
        .collect();
    files.sort();
    let mut records = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("read oplog file");
        for line in text.lines() {
            records.push(serde_json::from_str(line).expect("parse oplog line"));
        }
    }
    records
}

/// Revised K3: only `--trust-client-actor` makes the test host believe the
/// socket's self-declared `user`; takeover then reaches the handler and the
/// operation log records `user`.
#[test]
fn trust_client_actor_flag_enables_declared_user() {
    let home = TempHome::new("trust");
    let (mut child, ready_line, socket) = spawn(home.path(), false, true);
    assert!(ready_line.starts_with("ready "));

    let frames = request(
        &socket,
        json!({
            "v": 11,
            "id": "t1",
            "method": "env.takeover",
            "params": {"env": "dev"},
            "client": {
                "cli": "test",
                "session": "s",
                "agent": "test",
                "cwd": "/tmp",
                "actor": "user"
            }
        }),
    );
    // From the socket a takeover is refused even when the declared actor is
    // trusted (M4 contract Q3) ...
    let last = frames.last().expect("reply");
    assert_eq!(last["error"]["code"], "SYSEMBLE_USER_IN_CONTROL", "{last}");
    // ... and reaches the supervisor through the user door, as the app would.
    let door = socket.with_file_name("user-door.sock");
    let frames = request(
        &door,
        json!({"v": 11, "id": "t2", "method": "env.takeover", "params": {"env": "dev"}}),
    );
    let last = frames.last().expect("reply");
    assert_eq!(
        last["error"]["code"], "SYSEMBLE_NOT_FOUND",
        "takeover should pass the control hook and reach the supervisor: {last}"
    );
    let records = oplog_records(home.path());
    let record = records.last().expect("record");
    assert_eq!(record["actor"], "user");
    assert_eq!(record["method"], "env.takeover");

    stop_with_sigterm(&mut child);
    assert_eq!(wait_for_exit(&mut child).code(), Some(0));
    // The door goes with the host ...
    assert!(!door.exists(), "the user door outlived its host");

    // ... and one left behind is not there for a host that does not trust
    // the socket: a client must not find a door nobody opens.
    std::fs::write(&door, b"stale").unwrap();
    let (mut child, ready_line, _) = spawn(home.path(), false, false);
    assert!(ready_line.starts_with("ready "));
    assert!(
        !door.exists(),
        "a stale user door was left for an untrusting host"
    );
    stop_with_sigterm(&mut child);
    assert_eq!(wait_for_exit(&mut child).code(), Some(0));
}

/// Installing where nobody could see it is for a test that asks for it, on the
/// command line and nowhere else.
#[test]
fn installing_without_a_window_has_to_be_asked_for() {
    let start = |more: &[&str]| {
        let home = TempHome::new("install");
        let mut child = Command::new(testhost_binary())
            .arg("--home")
            .arg(home.path())
            .arg("--trust-client-actor")
            .args(more)
            .env("SYSEMBLE_TEST_INSTALL_WITHOUT_WINDOW", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn testhost");
        let mut line = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        let socket = PathBuf::from(line.trim_end().strip_prefix("ready ").unwrap());
        let frames = request(
            &socket.with_file_name("user-door.sock"),
            json!({"v": 11, "id": "i", "method": "install.start",
                "params": {"name": "deb", "iso": "/nowhere/deb.iso", "disk_gb": 1}}),
        );
        stop_with_sigterm(&mut child);
        wait_for_exit(&mut child);
        frames.last().expect("reply")["error"]["code"].clone()
    };
    let seen = if cfg!(target_os = "linux") {
        "SYSEMBLE_HOST_UNSUPPORTED"
    } else {
        "SYSEMBLE_INVALID_ARGUMENT"
    };
    assert_eq!(start(&[]), seen);
    // Allowed, it gets as far as the disc, which is not there.
    assert_eq!(
        start(&["--install-without-window"]),
        "SYSEMBLE_INVALID_ARGUMENT"
    );
}

/// K12 layer 2: the complete protocol chain through the real test-host binary,
/// with the fake helper and the local executor configured by environment.
#[test]
fn full_chain_env_up_exec_down_through_testhost() {
    let home = TempHome::new("full-chain");
    let repo = home.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let image_root = home.path().join("images");
    let image = image_root.join("0.5.0");
    std::fs::create_dir_all(&image).unwrap();
    for file in ["vmlinuz", "initrd.img", "disk.img"] {
        std::fs::write(image.join(file), b"x").unwrap();
    }
    std::fs::write(
        image.join("sysemble-vm.json"),
        r#"{"schema":1,"name":"sysemble-vm","version":"0.5.0","ref":"sysemble-vm:0.5.0","disk":{"sha256":"abc"},"dev":{"modes":["env"],"ssh":{"port":22,"user":"dev"}}}"#,
    )
    .unwrap();
    let helper = home.path().join("fake-helper.sh");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../sysemble-runtime/tests/fixtures/fake-helper.sh");
    write_executable_from(&helper, &source);
    let environment = [
        ("SYSEMBLE_TEST_HELPER", helper.display().to_string()),
        ("SYSEMBLE_TEST_IMAGE_ROOT", image_root.display().to_string()),
        ("SYSEMBLE_TEST_LOCAL_EXEC", "1".to_string()),
        ("SYSEMBLE_TEST_NO_PROBE", "1".to_string()),
        ("SYSEMBLE_TEST_BUDGET_COUNT", "10".to_string()),
        ("SYSEMBLE_TEST_BUDGET_MEMORY_MB", "100000".to_string()),
    ];
    let (mut child, ready, socket) = spawn_with_env(home.path(), false, true, &environment);
    assert!(ready.starts_with("ready "));

    let up = request(
        &socket,
        json!({"v": 11,"id":"u1","method":"env.up","params":{"name":"dev","repo":repo.display().to_string()},"client":{"cli":"t","session":"s-test","agent":"t","cwd":"/tmp","actor":"user"}}),
    );
    let job = up.last().unwrap()["result"]["job"]
        .as_str()
        .unwrap_or_else(|| panic!("env.up failed: {up:?}"))
        .to_string();
    let waited = request(
        &socket,
        json!({"v": 11,"id":"w1","method":"job.wait","params":{"job":job,"timeout_s":20},"client":{"cli":"t","session":"s-test","agent":"t","cwd":"/tmp","actor":"user"}}),
    );
    assert_eq!(
        waited.last().unwrap()["result"]["state"],
        "succeeded",
        "{waited:?}"
    );
    let hello = hello(&socket);
    assert_eq!(hello["result"]["ready"], true);
    let exec = request(
        &socket,
        json!({"v": 11,"id":"e1","method":"env.exec","params":{"env":"dev","argv":["sh","-c","printf chain"]},"client":{"cli":"t","session":"s-test","agent":"t","cwd":"/tmp","actor":"user"}}),
    );
    let stdout: String = exec
        .iter()
        .filter(|frame| frame.get("event").and_then(Value::as_str) == Some("stdout"))
        .map(|frame| frame["data"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(stdout, "chain");
    assert_eq!(exec.last().unwrap()["result"]["exit_code"], 0);

    stop_with_sigterm(&mut child);
    assert_eq!(wait_for_exit(&mut child).code(), Some(0));
    assert!(!socket.exists());
}

/// The window ledger can be read at the test host's door: a window that the
/// helper reports by itself is there with no request of the interface.
#[test]
fn the_window_ledger_is_read_at_the_door_without_a_request() {
    let home = TempHome::new("ledger");
    let repo = home.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let image_root = home.path().join("images");
    let image = image_root.join("0.5.0");
    std::fs::create_dir_all(&image).unwrap();
    for file in ["vmlinuz", "initrd.img", "disk.img"] {
        std::fs::write(image.join(file), b"x").unwrap();
    }
    std::fs::write(
        image.join("sysemble-vm.json"),
        r#"{"schema":1,"name":"sysemble-vm","version":"0.5.0","ref":"sysemble-vm:0.5.0","disk":{"sha256":"abc"},"dev":{"modes":["env"],"ssh":{"port":22,"user":"dev"}}}"#,
    )
    .unwrap();
    let stand_in = home.path().join("stand-in");
    let events = stand_in.join("helpers/dev/events");
    std::fs::create_dir_all(&events).unwrap();
    let helper = stand_in.join("scripted-helper.py");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../sysemble-runtime/tests/fixtures/scripted-helper.py");
    write_executable_from(&helper, &source);
    let environment = [
        ("SYSEMBLE_TEST_HELPER", helper.display().to_string()),
        ("SYSEMBLE_TEST_IMAGE_ROOT", image_root.display().to_string()),
        ("SYSEMBLE_TEST_LOCAL_EXEC", "1".to_string()),
        ("SYSEMBLE_TEST_NO_PROBE", "1".to_string()),
        ("SYSEMBLE_TEST_BUDGET_COUNT", "10".to_string()),
        ("SYSEMBLE_TEST_BUDGET_MEMORY_MB", "100000".to_string()),
        ("SYSEMBLE_DISPLAY_WITHOUT_DESKTOP", "1".to_string()),
    ];
    let (mut child, _, socket) = spawn_with_env(home.path(), false, true, &environment);
    let client = json!({"cli":"t","session":"s-test","agent":"t","cwd":"/tmp","actor":"user"});
    let up = request(
        &socket,
        json!({"v": 11,"id":"u1","method":"env.up","client":client,
            "params":{"name":"dev","repo":repo.display().to_string(),"display":true}}),
    );
    let job = up.last().unwrap()["result"]["job"]
        .as_str()
        .unwrap_or_else(|| panic!("env.up failed: {up:?}"))
        .to_string();
    let waited = request(
        &socket,
        json!({"v": 11,"id":"w1","method":"job.wait","params":{"job":job,"timeout_s":20},"client":client}),
    );
    assert_eq!(
        waited.last().unwrap()["result"]["state"],
        "succeeded",
        "{waited:?}"
    );

    let door = socket.with_file_name("user-door.sock");
    let ledger = |params: Value| {
        request(
            &door,
            json!({"id": "l1", "method": "testhost.window", "params": params}),
        )[0]["result"]
            .clone()
    };
    let before = ledger(json!({"env": "dev"}));
    assert_eq!(before["snapshot"]["open"], false, "{before}");
    assert_eq!(before["gate"], "closed");
    assert_eq!(before["inputs"], 0);
    std::fs::write(
        events.join("1.new"),
        r#"{"kind": "open", "cause": "window"}"#,
    )
    .unwrap();
    std::fs::rename(events.join("1.new"), events.join("1.json")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let now = ledger(json!({"env": "dev"}));
        if now["gate"] == "open" {
            assert_eq!(now["snapshot"]["open"], true, "{now}");
            assert_eq!(now["snapshot"]["seq"], 1, "{now}");
            break;
        }
        assert!(Instant::now() < deadline, "{now}");
        std::thread::sleep(Duration::from_millis(20));
    }
    // A machine that is not there.
    let none = ledger(json!({"env": "dev", "target": "t1"}));
    assert_eq!(none["snapshot"], Value::Null);
    assert_eq!(none["gate"], "closed");

    stop_with_sigterm(&mut child);
    assert_eq!(wait_for_exit(&mut child).code(), Some(0));
}

/// Acceptance 17: the test host does not link a GUI framework.
#[cfg(target_os = "macos")]
#[test]
fn acceptance_17_testhost_has_no_gui_frameworks() {
    let output = Command::new("otool")
        .arg("-L")
        .arg(testhost_binary())
        .output()
        .expect("run otool -L");
    assert!(output.status.success(), "otool failed");
    let text = String::from_utf8_lossy(&output.stdout);
    for framework in [
        "AppKit",
        "WebKit",
        "Cocoa",
        "QuartzCore",
        "SwiftUI",
        "CoreGraphics",
    ] {
        assert!(
            !text.contains(framework),
            "test host links {framework}:\n{text}"
        );
    }
}

/// Acceptance 17 on Linux: `ldd` must not show GUI toolkits either. The
/// contract names `otool`; this keeps the intent on the CI host.
#[cfg(target_os = "linux")]
#[test]
fn acceptance_17_testhost_has_no_gui_frameworks() {
    let output = Command::new("ldd").arg(testhost_binary()).output();
    let Ok(output) = output else {
        return; // ldd may be unavailable in a minimal container
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for library in ["gtk", "webkit", "X11", "wayland", "Qt"] {
        assert!(
            !text.to_lowercase().contains(&library.to_lowercase()),
            "test host links {library}:\n{text}"
        );
    }
}

#[test]
fn long_home_starts_with_a_short_api_socket() {
    let long_home = PathBuf::from(format!(
        "/tmp/sysemble-testhost-long-{}-with spaces and a suffix that is deliberately long enough to exceed one hundred bytes for the api socket",
        std::process::id()
    ));
    let short_root = PathBuf::from(format!(
        "/tmp/sys-{}-{}",
        std::process::id(),
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&long_home);
    let _ = std::fs::remove_dir_all(&short_root);
    let environment = [(
        "SYSEMBLE_SHORT_SOCKET_ROOT",
        short_root.display().to_string(),
    )];
    let (mut child, ready, socket) = spawn_with_env(&long_home, false, true, &environment);
    assert!(ready.starts_with("ready "), "{ready}");
    assert!(socket.as_os_str().len() < 100, "{}", socket.display());
    assert!(socket.starts_with(&short_root));
    let frames = request(
        &socket,
        json!({"v": 11,"id":"h","method":"hello","params":{},"client":{"cli":"t","session":"s","agent":"t","cwd":"/tmp","actor":"user"}}),
    );
    assert_eq!(frames.last().unwrap()["result"]["ready"], true);
    stop_with_sigterm(&mut child);
    let _ = wait_for_exit(&mut child);
    let _ = std::fs::remove_dir_all(&long_home);
    let _ = std::fs::remove_dir_all(&short_root);
}
