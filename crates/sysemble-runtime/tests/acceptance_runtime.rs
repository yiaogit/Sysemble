//! Protocol- and kernel-level acceptance tests (items 1–8, 12–14).
//!
//! The runtime is started in-process on a temporary home and exercised
//! through a real Unix socket, so these tests cover the same code path as the
//! test host and the app.

mod support;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_api::{Owner, METHODS};
use sysemble_runtime::{
    start_runtime, OwnershipLookup, RuntimeConfig, RuntimeError, RuntimeHandle,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);
static REQUEST_ID: AtomicU64 = AtomicU64::new(0);

struct TempHome(PathBuf);

impl TempHome {
    fn new(tag: &str) -> Self {
        let counter = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = PathBuf::from("/tmp").join(format!(
            "sysemble-rt-{}-{counter}-{tag}",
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
        support::remove_tree(&self.0);
    }
}

fn start(home: &TempHome, ready: bool) -> RuntimeHandle {
    start_runtime(RuntimeConfig::new(home.path()).with_ready(ready)).expect("start runtime")
}

fn start_trusting(home: &TempHome) -> RuntimeHandle {
    start_runtime(
        RuntimeConfig::new(home.path())
            .with_ready(true)
            .with_trust_client_actor(true),
    )
    .expect("start trusted runtime")
}

fn client(actor: Option<&str>) -> Value {
    let mut client = json!({
        "cli": "test",
        "session": "s-test",
        "agent": "test-agent",
        "cwd": "/tmp",
    });
    if let Some(actor) = actor {
        client["actor"] = json!(actor);
    }
    client
}

fn send(socket: &Path, request: &Value) -> Vec<Value> {
    let mut bytes = serde_json::to_vec(request).expect("encode request");
    bytes.push(b'\n');
    send_raw(socket, &bytes)
}

fn request_with_actor(
    socket: &Path,
    method: &str,
    params: Value,
    actor: Option<&str>,
) -> Vec<Value> {
    let id = REQUEST_ID.fetch_add(1, Ordering::SeqCst);
    send(
        socket,
        &json!({
            "v": 11,
            "id": format!("t{id}"),
            "method": method,
            "params": params,
            "client": client(actor),
        }),
    )
}

fn request(socket: &Path, method: &str, params: Value) -> Vec<Value> {
    request_with_actor(socket, method, params, None)
}

fn send_raw(socket: &Path, bytes: &[u8]) -> Vec<Value> {
    let mut stream = UnixStream::connect(socket).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .expect("read timeout");
    stream.write_all(bytes).expect("write request");
    stream.flush().expect("flush request");
    let mut reader = BufReader::new(stream);
    let mut frames = Vec::new();
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).expect("read reply");
        assert!(read > 0, "connection closed before a final frame");
        let frame: Value = serde_json::from_str(&line).expect("reply is JSON");
        let final_frame = frame.get("result").is_some() || frame.get("error").is_some();
        frames.push(frame);
        if final_frame {
            return frames;
        }
    }
}

fn final_frame(frames: &[Value]) -> &Value {
    frames.last().expect("at least one frame")
}

fn result(frames: &[Value]) -> &Value {
    let frame = final_frame(frames);
    frame
        .get("result")
        .unwrap_or_else(|| panic!("expected a result, got {frame}"))
}

fn error(frames: &[Value]) -> &Value {
    let frame = final_frame(frames);
    frame
        .get("error")
        .unwrap_or_else(|| panic!("expected an error, got {frame}"))
}

fn error_code(frames: &[Value]) -> &str {
    error(frames)["code"].as_str().unwrap_or("")
}

fn assert_hello_ok(socket: &Path) {
    let frames = request(socket, "hello", json!({}));
    assert_eq!(result(&frames)["protocol"], 11);
}

/// Acceptance 1: `hello` returns protocol version, version and readiness.
#[test]
fn acceptance_01_hello_returns_protocol_version_and_ready() {
    let home = TempHome::new("hello");
    let runtime = start(&home, true);
    let frames = request(runtime.socket_path(), "hello", json!({}));
    let result = result(&frames);
    assert_eq!(result["protocol"], sysemble_api::PROTOCOL_VERSION);
    assert_eq!(result["app_version"], sysemble_api::VERSION);
    assert_eq!(result["ready"], true);
    assert!(final_frame(&frames)["id"]
        .as_str()
        .unwrap_or("")
        .starts_with('t'));
}

/// Acceptance 2: every non-`hello` method is gated while not ready; the gate
/// can be flipped back and forth by the kernel.
#[test]
fn acceptance_02_not_ready_gate_and_flip() {
    let home = TempHome::new("not-ready");
    let runtime = start(&home, false);
    let socket = runtime.socket_path();

    let hello = request(socket, "hello", json!({}));
    assert_eq!(result(&hello)["ready"], false);

    let gated = request(socket, "env.list", json!({}));
    assert_eq!(error_code(&gated), "SYSEMBLE_NOT_READY");
    assert_eq!(error(&gated)["retryable"], true);

    runtime.set_ready(true);
    let open = request(socket, "env.list", json!({}));
    assert_eq!(error_code(&open), "SYSEMBLE_INTERNAL");

    runtime.set_ready(false);
    let gated_again = request(socket, "history.query", json!({}));
    assert_eq!(error_code(&gated_again), "SYSEMBLE_NOT_READY");
}

/// Acceptance 3: an unknown `v` is a version mismatch and `next` names both
/// versions.
#[test]
fn acceptance_03_unknown_version_mismatch_lists_both_versions() {
    let home = TempHome::new("version");
    let runtime = start(&home, true);
    // Protocol 1 was M1-M3 and 2 was M4; this runtime speaks 11 (MC contract).
    let frames = send(
        runtime.socket_path(),
        &json!({
            "v": 1,
            "id": "v1",
            "method": "hello",
            "params": {},
            "client": client(None),
        }),
    );
    assert_eq!(error_code(&frames), "SYSEMBLE_VERSION_MISMATCH");
    let next = error(&frames)["next"].as_str().unwrap_or("");
    assert!(
        next.contains("v1;"),
        "next should name the client version: {next}"
    );
    assert!(
        next.contains("v11."),
        "next should name the runtime version: {next}"
    );

    let missing = send(
        runtime.socket_path(),
        &json!({
            "id": "v2",
            "method": "hello",
            "params": {},
            "client": client(None),
        }),
    );
    assert_eq!(error_code(&missing), "SYSEMBLE_INVALID_ARGUMENT");
}

#[test]
fn a_client_of_protocol_9_or_10_is_refused_with_both_versions() {
    let home = TempHome::new("version-older");
    let runtime = start(&home, true);
    for older in [9, 10] {
        let frames = send(
            runtime.socket_path(),
            &json!({
                "v": older,
                "id": "older",
                "method": "hello",
                "params": {},
                "client": client(None),
            }),
        );
        assert_eq!(error_code(&frames), "SYSEMBLE_VERSION_MISMATCH");
        let next = error(&frames)["next"].as_str().unwrap_or("");
        assert!(next.contains(&format!("v{older};")), "{next}");
        assert!(next.contains("v11."), "{next}");
    }
}

/// Acceptance 4: each malformed request gets `SYSEMBLE_INVALID_ARGUMENT` with
/// a pointer to the problem, and the service keeps running.
#[test]
fn acceptance_04_malformed_requests_are_invalid_arguments() {
    let home = TempHome::new("invalid");
    let runtime = start(&home, true);
    let socket = runtime.socket_path();

    // Not JSON.
    let frames = send_raw(socket, b"this is not json\n");
    assert_eq!(error_code(&frames), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(error(&frames)["message"]
        .as_str()
        .unwrap()
        .contains("invalid JSON"));

    // Missing `method`.
    let frames = send(
        socket,
        &json!({"v": 11, "id": "m1", "params": {}, "client": client(None)}),
    );
    assert_eq!(error_code(&frames), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(error(&frames)["message"]
        .as_str()
        .unwrap()
        .contains("method"));

    // Unknown method.
    let frames = request(socket, "does.not.exist", json!({}));
    assert_eq!(error_code(&frames), "SYSEMBLE_INVALID_ARGUMENT");
    let message = error(&frames)["message"].as_str().unwrap();
    assert!(message.contains("unknown method"), "message: {message}");
    assert!(message.contains("does.not.exist"), "message: {message}");

    // Wrong parameter type.
    let frames = request(socket, "env.up", json!({"cpus": "four"}));
    assert_eq!(error_code(&frames), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(error(&frames)["message"]
        .as_str()
        .unwrap()
        .contains("/params/cpus"));

    // Unknown parameter field.
    let frames = request(socket, "env.up", json!({"colour": "red"}));
    assert_eq!(error_code(&frames), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(error(&frames)["message"]
        .as_str()
        .unwrap()
        .contains("/params/colour"));

    // Unknown envelope field.
    let mut request = json!({
        "v": 11,
        "id": "e1",
        "method": "hello",
        "params": {},
        "client": client(None),
    });
    request["colour"] = json!("red");
    let frames = send(socket, &request);
    assert_eq!(error_code(&frames), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(error(&frames)["message"]
        .as_str()
        .unwrap()
        .contains("colour"));

    // Oversized request line.
    let oversized = vec![b'x'; sysemble_api::REQUEST_LINE_MAX_BYTES + 1];
    let frames = send_raw(socket, &oversized);
    assert_eq!(error_code(&frames), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(error(&frames)["message"]
        .as_str()
        .unwrap()
        .contains("exceeds"));

    // Still alive after all of that.
    assert_hello_ok(socket);
}

/// Acceptance 5: every registered method dispatches; unimplemented ones
/// return the agreed `SYSEMBLE_INTERNAL` message. The loop walks the registry,
/// it does not list methods by hand.
#[test]
fn acceptance_05_every_registered_method_dispatches() {
    let home = TempHome::new("dispatch");
    // This test exercises dispatch, not the socket identity policy; trust the
    // declared user so env.takeover/handback reach their handlers.
    let runtime = start_trusting(&home);
    let socket = runtime.socket_path();

    for spec in METHODS {
        let params = (spec.example_params)();
        if spec.requires_user {
            // M4 contract Q3: the user's own decisions come only from the
            // app's process; the socket refuses them even when it trusts the
            // declared actor.
            let from_socket = request_with_actor(socket, spec.name, params.clone(), Some("user"));
            assert_eq!(
                error_code(&from_socket),
                "SYSEMBLE_USER_IN_CONTROL",
                "{}",
                spec.name
            );
            let in_process = runtime.runtime().call_in_process(
                spec.name,
                params,
                sysemble_runtime::InProcessIdentity::User,
            );
            match spec.name {
                // The rules need no supervisor.
                "gate.set" => {
                    assert!(in_process.is_ok(), "{}: {in_process:?}", spec.name);
                }
                _ => assert_eq!(
                    in_process.unwrap_err().code,
                    sysemble_api::ErrorCode::SysembleInternal,
                    "{} should reach its handler in process",
                    spec.name
                ),
            }
            continue;
        }
        let frames = request_with_actor(socket, spec.name, params, Some("user"));
        match spec.name {
            "hello" => {
                assert_eq!(result(&frames)["protocol"], 11, "{}", spec.name);
            }
            "history.query" => {
                assert!(result(&frames)["records"].is_array(), "{}", spec.name);
            }
            "history.verify" => {
                assert!(result(&frames)["ok"].is_boolean(), "{}", spec.name);
            }
            "gate.get" => {
                assert_eq!(result(&frames)["source"], "defaults", "{}", spec.name);
            }
            // The catalogue is the program's own.
            "audit.rules" => {
                assert!(result(&frames)["rules"].is_array(), "{}", spec.name);
            }
            "gc" | "doctor" => {
                let frame = final_frame(&frames);
                assert!(
                    frame.get("result").is_some() || frame.get("error").is_some(),
                    "{} must return a final frame: {frame}",
                    spec.name
                );
            }
            _ => {
                assert_eq!(
                    error_code(&frames),
                    "SYSEMBLE_INTERNAL",
                    "{} should report a dispatchable internal error: {:?}",
                    spec.name,
                    final_frame(&frames)
                );
                if !matches!(
                    spec.name,
                    "env.up"
                        | "env.list"
                        | "env.status"
                        | "env.inspect"
                        | "env.exec"
                        | "env.run"
                        | "env.down"
                        | "env.rm"
                        | "env.finish"
                        | "env.checkpoint"
                        | "env.checkpoints"
                        | "env.tree"
                        | "env.frame"
                        | "summary"
                        | "target.up"
                        | "target.status"
                        | "target.down"
                        | "target.serial"
                        | "target.ui"
                        | "target.frame"
                        | "target.input"
                        | "target.wait"
                        | "target.exec"
                        | "target.copy"
                        | "target.checkpoint"
                        | "target.restore"
                        | "target.diff"
                        | "target.list"
                        | "target.link"
                        | "target.fault"
                        | "net.create"
                        | "net.rm"
                        | "net.list"
                        | "check.run"
                        | "verify.run"
                        | "bisect.run"
                        | "evidence.list"
                        | "evidence.get"
                        | "evidence.verify"
                        | "env.restore"
                        | "env.reset"
                        | "env.diff"
                        | "env.takeover"
                        | "env.handback"
                        | "job.list"
                        | "job.status"
                        | "job.logs"
                        | "job.wait"
                        | "job.cancel"
                        | "approval.list"
                        | "approval.decide"
                        | "review.request"
                        | "review.list"
                        | "review.decide"
                        | "review.pack"
                        | "review.diff"
                        | "baseline.list"
                        | "baseline.show"
                        | "baseline.result"
                        | "baseline.waive"
                        | "credential.list"
                        | "credential.attach"
                        | "credential.detach"
                        | "gc"
                        | "doctor"
                        | "evidence.export"
                        | "evidence.sign"
                        | "evidence.sbom_diff"
                        | "image.export"
                        | "image.import"
                        | "checkpoint.export"
                        | "checkpoint.import"
                        | "state.list"
                        | "state.rm"
                        | "verify.replay"
                        | "verify.compare"
                        | "verify.probe"
                        | "claim.add"
                        | "claim.list"
                        | "claim.withdraw"
                        | "check.confirm"
                        | "check.status"
                        | "check.show"
                        | "audit.run"
                        | "audit.rules"
                        | "env.forward"
                        | "target.forward"
                        | "forward.list"
                ) {
                    assert_eq!(
                        error(&frames)["message"],
                        format!("not implemented in this build: {}", spec.name)
                    );
                }
            }
        }
    }
}

struct SlowOwnership {
    entered: Mutex<Option<mpsc::Sender<()>>>,
    delay: Duration,
}

impl OwnershipLookup for SlowOwnership {
    fn owner_of(&self, _env: &str) -> Option<Owner> {
        if let Some(sender) = self.entered.lock().unwrap().take() {
            let _ = sender.send(());
        }
        std::thread::sleep(self.delay);
        Some(Owner::Agent)
    }
}

/// Acceptance 6: a slow request does not block another connection.
#[test]
fn acceptance_06_connections_do_not_block_each_other() {
    let home = TempHome::new("concurrent");
    let (sender, receiver) = mpsc::channel();
    let ownership = Arc::new(SlowOwnership {
        entered: Mutex::new(Some(sender)),
        delay: Duration::from_millis(900),
    });
    let runtime = start_runtime(
        RuntimeConfig::new(home.path())
            .with_ready(true)
            .with_ownership(ownership),
    )
    .expect("start runtime");
    let socket = runtime.socket_path().to_path_buf();

    let slow_socket = socket.clone();
    let slow = std::thread::spawn(move || {
        let started = Instant::now();
        let frames = request(&slow_socket, "env.up", json!({"name": "dev"}));
        (started.elapsed(), frames)
    });

    receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("the slow request never entered the control hook");

    let started = Instant::now();
    assert_hello_ok(&socket);
    let hello_elapsed = started.elapsed();

    let (slow_elapsed, slow_frames) = slow.join().expect("slow request thread");
    assert!(
        slow_elapsed >= Duration::from_millis(850),
        "slow request returned too early: {slow_elapsed:?}"
    );
    assert_eq!(error_code(&slow_frames), "SYSEMBLE_INTERNAL");
    assert!(
        hello_elapsed < Duration::from_millis(500),
        "hello waited for the slow request: {hello_elapsed:?}"
    );
}

/// Acceptance 7: directory 0700, socket 0600. The peer-uid decision itself has
/// unit tests in `server::peer`.
#[test]
fn acceptance_07_socket_and_directory_permissions() {
    let home = TempHome::new("permissions");
    let runtime = start(&home, true);
    let run_dir = home.path().join("run");
    let directory = std::fs::metadata(&run_dir).expect("run dir metadata");
    assert_eq!(directory.permissions().mode() & 0o777, 0o700);
    let socket = std::fs::metadata(runtime.socket_path()).expect("socket metadata");
    assert_eq!(socket.permissions().mode() & 0o777, 0o600);
    let lock = std::fs::metadata(run_dir.join("app.lock")).expect("lock metadata");
    assert_eq!(lock.permissions().mode() & 0o777, 0o600);
}

/// Acceptance 8: a second instance fails with a reason; a stale socket from a
/// killed process is cleaned up and a fresh runtime starts.
#[test]
fn acceptance_08_single_instance_and_stale_socket() {
    let home = TempHome::new("single");
    let first = start(&home, true);

    let second = start_runtime(RuntimeConfig::new(home.path()));
    match second {
        Err(RuntimeError::AlreadyRunning { reason, .. }) => {
            assert!(
                reason.contains("another instance") || reason.contains("already"),
                "reason should explain the conflict: {reason}"
            );
        }
        Err(other) => panic!("unexpected error: {other}"),
        Ok(_) => panic!("a second runtime in the same home must not start"),
    }

    drop(first);

    // Simulate a killed runtime: a socket file with no listener.
    let stale = home.path().join("run/api.sock");
    let listener = UnixListener::bind(&stale).expect("bind stale socket");
    drop(listener);
    assert!(stale.exists(), "stale socket file should remain");

    let restarted = start(&home, true);
    assert!(restarted.socket_path().exists());
    assert_hello_ok(restarted.socket_path());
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

/// Acceptance 12: the registry's `read_only` flag alone decides recording.
/// Every non-read-only request is one line (including failures); read-only
/// methods produce none, even when they succeed or fail.
#[test]
fn acceptance_12_read_only_registry_drives_recording() {
    let home = TempHome::new("oplog-rules");
    let runtime = start(&home, true);
    let socket = runtime.socket_path();

    let mut recorded_methods = Vec::new();
    for spec in METHODS {
        let before = oplog_records(home.path()).len();
        // The socket actor is deliberately "user"; the default runtime must
        // still record "agent".
        let _ = request_with_actor(socket, spec.name, (spec.example_params)(), Some("user"));
        let records = oplog_records(home.path());
        let delta = records.len() - before;
        if spec.read_only {
            assert_eq!(
                delta, 0,
                "{} is read-only and must not be recorded",
                spec.name
            );
        } else {
            assert_eq!(
                delta, 1,
                "{} is not read-only and must be recorded exactly once",
                spec.name
            );
            let record = records.last().expect("record");
            assert_eq!(record["method"], spec.name);
            assert_eq!(record["actor"], "agent", "untrusted socket actor");
            recorded_methods.push(spec.name);
        }
    }
    assert_eq!(oplog_records(home.path()).len(), recorded_methods.len());

    // A failed request is recorded too, with the error code as `result`.
    let before = oplog_records(home.path()).len();
    let failed = request(socket, "env.up", json!({"name": "Dev"}));
    assert_eq!(error_code(&failed), "SYSEMBLE_INVALID_ARGUMENT");
    let records = oplog_records(home.path());
    assert_eq!(records.len(), before + 1);
    assert_eq!(
        records.last().unwrap()["result"],
        "SYSEMBLE_INVALID_ARGUMENT"
    );
    assert_eq!(records.last().unwrap()["actor"], "agent");

    // The chain is still intact after the registry walk.
    let verify = request(socket, "history.verify", json!({}));
    assert_eq!(result(&verify)["ok"], true);
    assert_eq!(
        oplog_records(home.path()).len(),
        records.len(),
        "history.verify is read-only and must not add a line"
    );
}

/// Acceptance 13: every `history.query` filter over the socket.
#[test]
fn acceptance_13_history_query_filters() {
    let home = TempHome::new("query");
    let runtime = start(&home, true);
    let socket = runtime.socket_path();

    let _ = request(socket, "env.up", json!({"name": "dev"}));
    let _ = request(socket, "env.exec", json!({"env": "dev", "argv": ["true"]}));
    let _ = request(
        socket,
        "env.exec",
        json!({"env": "other", "argv": ["true"]}),
    );
    let _ = request(socket, "env.down", json!({"env": "dev"}));

    let all = request(socket, "history.query", json!({}));
    let all = result(&all);
    assert_eq!(all["matched"], 4);
    assert_eq!(all["records"].as_array().unwrap().len(), 4);

    let by_env = request(socket, "history.query", json!({"env": "dev"}));
    let by_env = result(&by_env);
    assert_eq!(by_env["matched"], 3);
    assert!(by_env["records"]
        .as_array()
        .unwrap()
        .iter()
        .all(|record| record["target"] == "dev"));

    let by_method = request(socket, "history.query", json!({"method": "env.exec"}));
    let by_method = result(&by_method);
    assert_eq!(by_method["matched"], 2);

    let since_date = request(
        socket,
        "history.query",
        json!({"method": "env.down", "since": "2000-01-01"}),
    );
    assert_eq!(result(&since_date)["matched"], 1);

    let since_future = request(
        socket,
        "history.query",
        json!({"method": "env.down", "since": "2999-01-01"}),
    );
    assert_eq!(result(&since_future)["matched"], 0);

    let since_relative = request(
        socket,
        "history.query",
        json!({"method": "env.up", "since": "1h"}),
    );
    assert_eq!(result(&since_relative)["matched"], 1);

    let limited = request(
        socket,
        "history.query",
        json!({"method": "env.exec", "limit": 1}),
    );
    let limited = result(&limited);
    assert_eq!(limited["matched"], 2);
    assert_eq!(limited["returned"], 1);
    assert_eq!(limited["truncated"], true);

    let combined = request(
        socket,
        "history.query",
        json!({"env": "dev", "method": "env.exec"}),
    );
    let combined = result(&combined);
    assert_eq!(combined["matched"], 1);
    assert_eq!(combined["records"][0]["target"], "dev");
    assert_eq!(combined["records"][0]["method"], "env.exec");
}

struct MapOwnership {
    owners: BTreeMap<String, Owner>,
}

impl OwnershipLookup for MapOwnership {
    fn owner_of(&self, env: &str) -> Option<Owner> {
        self.owners.get(env).copied()
    }
}

/// Acceptance 14: the registry's `read_only` flag alone decides control-hook
/// exemption; user requests pass. The target workspace is also registry-driven
/// (`target_param`). Methods without a workspace target are not decided by this
/// hook yet (job.cancel belongs to the supervisor round).
#[test]
fn acceptance_14_control_hook_blocks_agents_by_read_only_set() {
    let home = TempHome::new("control");
    let mut owners = BTreeMap::new();
    owners.insert("dev".to_string(), Owner::User);
    let ownership = Arc::new(MapOwnership { owners });
    let runtime = start_runtime(
        RuntimeConfig::new(home.path())
            .with_ready(true)
            .with_trust_client_actor(true)
            .with_ownership(ownership),
    )
    .expect("start runtime");
    let socket = runtime.socket_path();

    for spec in METHODS {
        let params = (spec.example_params)();
        let target = spec
            .target_param
            .and_then(|field| params.get(field))
            .and_then(Value::as_str);

        let agent = request_with_actor(socket, spec.name, params.clone(), Some("agent"));
        let blocked = final_frame(&agent)
            .get("error")
            .and_then(|error| error["code"].as_str())
            == Some("SYSEMBLE_USER_IN_CONTROL");
        if spec.requires_user {
            // M4 contract Q3: never from the socket, whatever the target.
            assert!(
                blocked,
                "{} is the user's own and must be blocked",
                spec.name
            );
        } else if !spec.follows_control() {
            assert!(
                !blocked,
                "{} is read-only and must not be blocked",
                spec.name
            );
        } else if target.is_some() {
            assert!(
                blocked,
                "{} targets a user-owned workspace and must be blocked",
                spec.name
            );
        } else {
            // No workspace target to resolve this round.
            assert!(!blocked, "{} has no target this round", spec.name);
        }

        let user_blocked = if spec.requires_user {
            // Only from the app's process (M4 contract Q3).
            runtime
                .runtime()
                .call_in_process(spec.name, params, sysemble_runtime::InProcessIdentity::User)
                .err()
                .is_some_and(|error| error.code == sysemble_api::ErrorCode::SysembleUserInControl)
        } else {
            let user = request_with_actor(socket, spec.name, params, Some("user"));
            final_frame(&user)
                .get("error")
                .and_then(|error| error["code"].as_str())
                == Some("SYSEMBLE_USER_IN_CONTROL")
        };
        assert!(!user_blocked, "{} must pass for the user", spec.name);
    }
}

/// Revised K3: a socket client cannot call itself `user` unless the runtime
/// explicitly trusts the field. `env.takeover` cannot be self-escalated, and
/// the operation log records the effective `agent` identity.
#[test]
fn actor_trust_defaults_to_agent_on_the_socket() {
    let home = TempHome::new("trust-default");
    let mut owners = BTreeMap::new();
    owners.insert("dev".to_string(), Owner::User);
    let runtime = start_runtime(
        RuntimeConfig::new(home.path())
            .with_ready(true)
            .with_ownership(Arc::new(MapOwnership { owners })),
    )
    .expect("start runtime");
    let socket = runtime.socket_path();

    for (method, params) in [
        ("env.takeover", json!({"env": "dev"})),
        ("env.exec", json!({"env": "dev", "argv": ["true"]})),
    ] {
        let frames = request_with_actor(socket, method, params, Some("user"));
        assert_eq!(
            error_code(&frames),
            "SYSEMBLE_USER_IN_CONTROL",
            "{method} must not trust the self-declared user"
        );
        let records = oplog_records(home.path());
        assert_eq!(records.last().unwrap()["actor"], "agent");
        assert_eq!(records.last().unwrap()["method"], method);
    }
}

/// Only the explicit test-host configuration trusts `client.actor`; even
/// then a method that only the user may call is refused from the socket
/// (M4 contract Q3).
#[test]
fn actor_trust_flag_accepts_declared_user_on_the_socket() {
    let home = TempHome::new("trust-flag");
    let mut owners = BTreeMap::new();
    owners.insert("dev".to_string(), Owner::User);
    let runtime = start_runtime(
        RuntimeConfig::new(home.path())
            .with_ready(true)
            .with_trust_client_actor(true)
            .with_ownership(Arc::new(MapOwnership { owners })),
    )
    .expect("start runtime");
    let socket = runtime.socket_path();

    let frames = request_with_actor(
        socket,
        "env.exec",
        json!({"env": "dev", "argv": ["true"]}),
        Some("user"),
    );
    assert_eq!(error_code(&frames), "SYSEMBLE_INTERNAL");
    assert_eq!(oplog_records(home.path()).last().unwrap()["actor"], "user");

    let frames = request_with_actor(socket, "env.takeover", json!({"env": "dev"}), Some("user"));
    assert_eq!(error_code(&frames), "SYSEMBLE_USER_IN_CONTROL");
    let last = oplog_records(home.path()).last().unwrap().clone();
    assert_eq!(last["method"], "env.takeover");
    assert_eq!(last["result"], "SYSEMBLE_USER_IN_CONTROL");
}

/// The in-process entry is the trusted app path: same dispatch, validation and
/// recording, with an explicit identity and no socket.
#[test]
fn in_process_identity_is_trusted_and_recorded() {
    let home = TempHome::new("in-process");
    let mut owners = BTreeMap::new();
    owners.insert("dev".to_string(), Owner::User);
    let runtime = start_runtime(
        RuntimeConfig::new(home.path())
            .with_ready(true)
            .with_ownership(Arc::new(MapOwnership { owners })),
    )
    .expect("start runtime");

    let takeover = runtime.call_in_process(
        "env.takeover",
        json!({"env": "dev"}),
        sysemble_runtime::InProcessIdentity::User,
    );
    assert_eq!(
        takeover.unwrap_err().code,
        sysemble_api::ErrorCode::SysembleInternal
    );
    let records = oplog_records(home.path());
    let record = records.last().expect("in-process record");
    assert_eq!(record["actor"], "user");
    assert_eq!(record["session"], "app");
    assert_eq!(record["method"], "env.takeover");

    let exec = runtime.call_in_process(
        "env.exec",
        json!({"env": "dev", "argv": ["true"]}),
        sysemble_runtime::InProcessIdentity::System,
    );
    assert_eq!(
        exec.unwrap_err().code,
        sysemble_api::ErrorCode::SysembleInternal
    );
    assert_eq!(
        oplog_records(home.path()).last().unwrap()["actor"],
        "system"
    );

    let before = oplog_records(home.path()).len();
    let hello = runtime
        .call_in_process(
            "hello",
            json!({}),
            sysemble_runtime::InProcessIdentity::User,
        )
        .expect("hello");
    assert_eq!(hello["protocol"], 11);
    assert_eq!(
        oplog_records(home.path()).len(),
        before,
        "read-only hello must not be recorded"
    );
}
