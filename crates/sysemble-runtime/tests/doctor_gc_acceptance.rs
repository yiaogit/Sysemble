//! M1-14: `doctor` and `gc` through the real socket and dispatcher.
//!
//! Uses the shared read-only test fixture for the runtime and helper. The new
//! state it creates lives in a temporary `SYSEMBLE_HOME`.

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use support::{result, Client, Fixture};

static FILE_SEQ: AtomicU64 = AtomicU64::new(0);

/// `gc` reads its K16 external SSH-socket root from this test-only override;
/// never let an integration test look at the real `/tmp/sysemble-<uid>/`.
fn isolate_ssh_socket_root() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let root =
            std::path::PathBuf::from(format!("/tmp/sysemble-gc-test-{}", std::process::id()));
        std::env::set_var("SYSEMBLE_TEST_SSH_SOCKET_ROOT", root);
    });
}

fn write_file(path: &std::path::Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn doctor_is_read_only_under_user_control_and_not_recorded() {
    let fixture = Fixture::new("doctor-runtime");
    let handle = fixture.start();
    let client = Client::new(handle.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(result(&up)["result"]["state"], "ready", "{up}");

    // A human takes control; read-only doctor must still answer for the agent.
    let takeover = client.call("env.takeover", json!({"env": "dev"}));
    assert_eq!(result(&takeover)["owner"], "user", "{takeover}");

    let doctor = client.call_as("doctor", json!({}), "agent");
    let checks = result(&doctor)["checks"]
        .as_array()
        .expect("doctor checks array");
    assert_eq!(checks.len(), 11, "{checks:?}");
    for check in checks {
        assert!(check["name"].as_str().unwrap().starts_with("runtime-"));
        assert!(check["ok"].is_boolean());
        assert!(check["detail"].is_string());
    }

    let records = support::oplog(handle.home());
    assert!(
        records.iter().all(|record| record["method"] != "doctor"),
        "doctor is read-only and must not enter the operation log"
    );
    let verify = client.call("history.verify", json!({}));
    assert_eq!(result(&verify)["ok"], true, "{verify}");
}

#[test]
fn doctor_answers_while_an_exec_holds_the_workspace_lock() {
    let fixture = Fixture::new("doctor-busy");
    let handle = fixture.start();
    let client = Client::new(handle.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(result(&up)["result"]["state"], "ready", "{up}");

    let marker = fixture.home.path().join("exec-started");
    let script = format!("touch {}; sleep 2", marker.display());
    let socket = handle.socket_path().to_path_buf();
    let exec = std::thread::spawn(move || {
        let client = Client::new(&socket);
        client.frames(
            "env.exec",
            json!({"env": "dev", "argv": ["sh", "-c", script]}),
            "s-test",
            "user",
        )
    });
    assert!(
        support::wait_until(Duration::from_secs(20), || marker.exists()),
        "the exec never started"
    );

    let started = Instant::now();
    let doctor = client.call_as("doctor", json!({}), "agent");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "doctor must not wait for the workspace lock"
    );
    assert_eq!(result(&doctor)["checks"].as_array().unwrap().len(), 11);

    let frames = exec.join().expect("exec thread");
    assert!(frames.last().unwrap().get("result").is_some(), "{frames:?}");
}

#[test]
fn gc_dry_run_then_real_run_is_recorded_and_keeps_the_chain() {
    isolate_ssh_socket_root();
    let fixture = Fixture::new("gc-runtime");
    let handle = fixture.start();
    let client = Client::new(handle.socket_path());

    // A finished job past the 30-day retention. It is not known to the live
    // JobManager, which is exactly the on-disk residue `gc` must handle.
    let seq = FILE_SEQ.fetch_add(1, Ordering::SeqCst);
    let job = format!("j{seq:010}");
    let job_dir = handle.home().join("jobs").join(&job);
    write_file(
        &job_dir.join("job.json"),
        format!(
            r#"{{"job":"{job}","kind":"env.exec","state":"succeeded","env":null,"created_at":"2026-01-01T00:00:00.000Z","finished_at":"2026-01-01T00:00:00.000Z"}}"#
        )
        .as_bytes(),
    );
    write_file(&job_dir.join("stdout.log"), b"old output");

    let dry = client.call("gc", json!({"dry_run": true}));
    let dry_items = result(&dry)["removed"].as_array().expect("dry removed");
    assert!(
        dry_items.iter().any(|item| item["id"] == job),
        "dry-run should list the stale job: {dry}"
    );
    assert!(job_dir.exists(), "dry-run must not delete anything");

    let real = client.call("gc", json!({"dry_run": false}));
    let items = result(&real)["removed"].as_array().expect("removed");
    assert!(
        items.iter().any(|item| item["id"] == job),
        "real run should remove the stale job: {real}"
    );
    assert!(!job_dir.exists());

    let records = support::oplog(handle.home());
    let gc = records
        .iter()
        .find(|record| record["method"] == "gc")
        .expect("gc is recorded");
    let summary = gc["summary"].as_str().unwrap();
    assert!(summary.contains("removed"), "{summary}");
    assert!(summary.contains("bytes"), "{summary}");
    let verify = client.call("history.verify", json!({}));
    assert_eq!(result(&verify)["ok"], true, "{verify}");
}

#[test]
fn gc_skips_a_user_owned_workspace_through_the_runtime() {
    isolate_ssh_socket_root();
    let fixture = Fixture::new("gc-user");
    let handle = fixture.start();
    let client = Client::new(handle.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(result(&up)["result"]["state"], "ready", "{up}");
    let takeover = client.call("env.takeover", json!({"env": "dev"}));
    assert_eq!(result(&takeover)["owner"], "user");

    // Stop it so the only reason to skip is the user ownership.
    let down = client.call("env.down", json!({"env": "dev"}));
    assert_eq!(result(&down)["state"], "stopped", "{down}");
    let marker = handle.home().join("workspaces/dev/.workspace.json.tmp-1-2");
    write_file(&marker, b"leftover");

    let gc = client.call_as("gc", json!({"dry_run": false}), "agent");
    let skipped = result(&gc)["skipped"].as_array().expect("skipped");
    assert!(
        skipped.iter().any(|item| item["id"] == "dev"),
        "user-owned workspace must be skipped: {gc}"
    );
    assert!(marker.exists(), "gc must not touch a user-owned workspace");
}

#[test]
fn doctor_and_gc_are_registered_read_only_or_writable_as_the_contract_says() {
    // This is a cheap registry-level guard; the handlers themselves are tested
    // above. It fails if the wiring drifts from the registry.
    for (name, read_only) in [("doctor", true), ("gc", false)] {
        let spec = sysemble_api::find(name).unwrap();
        assert_eq!(spec.read_only, read_only, "{name}");
    }
    let _ = Value::Null;
}

#[test]
fn gc_uses_workspace_busy_for_an_exec_held_lock() {
    isolate_ssh_socket_root();
    let fixture = Fixture::new("gc-busy-lock");
    let handle = fixture.start();
    let client = Client::new(handle.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(result(&up)["result"]["state"], "ready", "{up}");

    let marker = fixture.home.path().join("gc-exec-started");
    let script = format!("touch {}; sleep 2", marker.display());
    let socket = handle.socket_path().to_path_buf();
    let exec = std::thread::spawn(move || {
        let client = Client::new(&socket);
        client.frames(
            "env.exec",
            json!({"env": "dev", "argv": ["sh", "-c", script]}),
            "s-test",
            "user",
        )
    });
    assert!(
        support::wait_until(Duration::from_secs(20), || marker.exists()),
        "the exec never started"
    );

    let gc = client.call_as("gc", json!({"dry_run": true}), "agent");
    let skipped = result(&gc)["skipped"].as_array().expect("skipped");
    assert!(
        skipped.iter().any(|item| {
            item["id"] == "dev" && item["reason"].as_str().unwrap_or("").contains("busy")
        }),
        "gc must use Supervisor::workspace_busy: {gc}"
    );
    let frames = exec.join().expect("exec thread");
    assert!(frames.last().unwrap().get("result").is_some(), "{frames:?}");
}

#[test]
fn gc_removes_stale_leases_through_the_supervisor() {
    isolate_ssh_socket_root();
    let fixture = Fixture::new("gc-leases");
    let handle = fixture.start();
    let client = Client::new(handle.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(result(&up)["result"]["state"], "ready", "{up}");
    let down = client.call("env.down", json!({"env": "dev"}));
    assert_eq!(result(&down)["state"], "stopped", "{down}");

    // Make the workspace directory disappear while its lease is still in the
    // supervisor's table and in net/leases.json.
    fs::remove_dir_all(handle.home().join("workspaces/dev")).unwrap();
    let gc = client.call_as("gc", json!({"dry_run": false}), "agent");
    let removed = result(&gc)["removed"].as_array().expect("removed");
    let lease = removed
        .iter()
        .find(|item| item["kind"] == "lease" && item["id"] == "lease:dev")
        .expect("stale lease should be removed through the supervisor");
    assert!(lease["path"].as_str().unwrap().ends_with("leases.json"));
    let text = fs::read_to_string(handle.home().join("net/leases.json")).unwrap();
    assert!(!text.contains("\"dev\""), "lease still on disk: {text}");
}
