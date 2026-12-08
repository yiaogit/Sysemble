mod support;

use std::fs;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use support::*;

fn up(client: &Client, fixture: &Fixture) -> Value {
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    client.call("env.status", json!({"env":"dev"}))["result"].clone()
}

fn set_freeze_mode(fixture: &Fixture, mode: &str) {
    fs::write(
        fixture
            .home
            .path()
            .join("workspaces/dev/control/fake-freeze-mode"),
        mode,
    )
    .unwrap();
}

fn set_repo_mode(fixture: &Fixture, mode: &str) {
    fixture.set_mode(mode);
}

fn checkpoint(client: &Client, label: Option<&str>) -> Value {
    let params = match label {
        Some(label) => json!({"env":"dev","label":label}),
        None => json!({"env":"dev"}),
    };
    client.call("env.checkpoint", params)
}

fn assert_no_checkpoint_dirs(fixture: &Fixture) {
    let directory = fixture.home.path().join("workspaces/dev/checkpoints");
    if let Ok(entries) = fs::read_dir(&directory) {
        let names: Vec<String> = entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
            .collect();
        assert!(
            names.is_empty(),
            "half-written checkpoint remains: {names:?}"
        );
    }
}

fn assert_ready_and_running(client: &Client) {
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(status["result"]["state"], "ready", "{status}");
    assert_eq!(status["result"]["helper"]["paused"], false, "{status}");
}

// Behavior 1.
#[test]
fn checkpoint_running_flow_order_meta_and_ms() {
    let fixture = Fixture::new("ck1");
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut config = fixture.config();
    config.checkpoint_trace = Some(Arc::clone(&trace));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let disk = fixture.home.path().join("workspaces/dev/vm-disk.img");
    fs::write(&disk, b"checkpoint-A").unwrap();
    let result = checkpoint(&client, Some("before-upgrade"));
    let body = result["result"].clone();
    assert_eq!(body["checkpoint"], "c1", "{result}");
    assert!(body["freeze_ms"].is_number());
    assert!(body["pause_ms"].is_number());
    assert!(body["clone_ms"].is_number());
    assert!(body["thaw_ms"].is_number());
    assert!(body["duration_ms"].is_number());
    let dir = fixture.home.path().join("workspaces/dev/checkpoints/c1");
    assert!(dir.join("meta.json").is_file());
    assert_eq!(fs::read(dir.join("disk.img")).unwrap(), b"checkpoint-A");
    let meta: Value = serde_json::from_slice(&fs::read(dir.join("meta.json")).unwrap()).unwrap();
    for key in ["id", "label", "parent", "created_at", "base", "clean", "ms"] {
        assert!(meta.get(key).is_some(), "meta missing {key}: {meta}");
    }
    assert_eq!(meta["id"], "c1");
    assert_eq!(meta["label"], "before-upgrade");
    assert_eq!(meta["clean"], true);
    for key in ["freeze", "pause", "clone", "thaw", "total"] {
        assert!(meta["ms"][key].is_number(), "meta.ms missing {key}");
    }
    let stages: Vec<String> = trace
        .lock()
        .unwrap()
        .iter()
        .filter(|stage| stage.as_str() != "start")
        .cloned()
        .collect();
    let expected = [
        "freeze",
        "pause",
        "clone",
        "meta",
        "resume",
        "close-stdin",
        "sync-clock",
    ];
    for pair in expected.windows(2) {
        let left = stages
            .iter()
            .position(|stage| stage == pair[0])
            .expect("stage");
        let right = stages
            .iter()
            .position(|stage| stage == pair[1])
            .expect("stage");
        assert!(left < right, "stage order: {stages:?}");
    }
    let list = client.call("env.checkpoints", json!({"env":"dev"}));
    assert_eq!(list["result"]["checkpoints"][0]["head"], true);
    assert!(
        list["result"]["checkpoints"][0]["disk_bytes"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_ready_and_running(&client);
}

// Behavior 2.
fn failure_case(
    tag: &str,
    mode: &str,
    configure: impl FnOnce(&mut sysemble_runtime::SupervisorConfig),
    expect: &str,
) {
    let fixture = Fixture::new(tag);
    if !mode.is_empty() {
        set_repo_mode(&fixture, mode);
    }
    let mut config = fixture.config();
    config.freeze_timeout = Duration::from_secs(1);
    configure(&mut config);
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    if tag.contains("freeze") {
        set_freeze_mode(&fixture, "no-frozen");
    }
    let result = checkpoint(&client, None);
    assert_eq!(error_code(&result), expect, "{tag}: {result}");
    let message = error_message(&result).to_lowercase();
    assert!(
        message.contains(&tag.split('-').next().unwrap().to_lowercase())
            || message.contains("checkpoint"),
        "{tag}: unclear error {result}"
    );
    assert_no_checkpoint_dirs(&fixture);
    assert_ready_and_running(&client);
    let marker = fixture
        .home
        .path()
        .join("workspaces/dev/control/freeze-closed");
    assert!(
        wait_until(Duration::from_secs(10), || marker.exists()),
        "{tag}: freeze stdin was not closed"
    );
}

#[test]
fn checkpoint_failure_freeze_timeout() {
    failure_case("freeze", "", |_| {}, "SYSEMBLE_TIMEOUT");
}

#[test]
fn checkpoint_failure_pause() {
    failure_case(
        "pause-fail",
        "pause-fail",
        |_| {},
        "SYSEMBLE_GUEST_UNREACHABLE",
    );
}

#[test]
fn checkpoint_failure_clone() {
    failure_case(
        "clone-fail",
        "",
        |config| config.fail_checkpoint_clone = true,
        "SYSEMBLE_INTERNAL",
    );
}

#[test]
fn checkpoint_failure_meta() {
    failure_case(
        "meta-fail",
        "",
        |config| config.fail_checkpoint_meta = true,
        "SYSEMBLE_INTERNAL",
    );
}

#[test]
fn checkpoint_failure_resume() {
    failure_case(
        "resume-fail",
        "resume-fail",
        |_| {},
        "SYSEMBLE_GUEST_UNREACHABLE",
    );
}

#[test]
fn checkpoint_twice_immediately_waits_for_thaw() {
    let fixture = Fixture::new("ck-thaw-twice");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    set_freeze_mode(&fixture, "slow-exit");
    let first = checkpoint(&client, None);
    assert_eq!(first["result"]["checkpoint"], "c1", "{first}");
    assert!(
        first["result"]["thaw_ms"].as_u64().unwrap() >= 500,
        "{first}"
    );
    let second = checkpoint(&client, None);
    assert_eq!(second["result"]["checkpoint"], "c2", "{second}");
    assert!(
        second["result"]["thaw_ms"].as_u64().unwrap() >= 500,
        "{second}"
    );
    assert_ready_and_running(&client);
}

#[test]
fn checkpoint_reports_freeze_tool_early_exit_and_stderr() {
    let fixture = Fixture::new("ck-early-error");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    set_freeze_mode(&fixture, "early-error");
    let result = checkpoint(&client, None);
    assert_eq!(
        error_code(&result),
        "SYSEMBLE_GUEST_UNREACHABLE",
        "{result}"
    );
    let message = error_message(&result);
    assert!(message.contains("freeze exploded"), "{result}");
    assert!(message.contains("status 7"), "{result}");
    assert_no_checkpoint_dirs(&fixture);
    assert_ready_and_running(&client);
}

#[test]
fn checkpoint_reports_nonzero_thaw_exit_and_stderr() {
    let fixture = Fixture::new("ck-thaw-error");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    set_freeze_mode(&fixture, "exit-nonzero");
    let result = checkpoint(&client, None);
    assert_eq!(
        error_code(&result),
        "SYSEMBLE_GUEST_UNREACHABLE",
        "{result}"
    );
    let message = error_message(&result);
    assert!(message.contains("thaw exploded"), "{result}");
    assert!(message.contains("status 3"), "{result}");
    assert_no_checkpoint_dirs(&fixture);
    assert_ready_and_running(&client);
}

// Behavior 3.
#[test]
fn checkpoint_stopped_skips_freeze_and_pause() {
    let fixture = Fixture::new("ck3");
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut config = fixture.config();
    config.checkpoint_trace = Some(Arc::clone(&trace));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    client.call("env.down", json!({"env":"dev"}));
    let result = checkpoint(&client, None);
    assert_eq!(result["result"]["checkpoint"], "c1");
    let stages = trace.lock().unwrap().clone();
    assert!(!stages
        .iter()
        .any(|stage| stage == "freeze" || stage == "pause"));
    let meta: Value = serde_json::from_slice(
        &fs::read(
            fixture
                .home
                .path()
                .join("workspaces/dev/checkpoints/c1/meta.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(meta["clean"], true);
    assert_eq!(
        client.call("env.status", json!({"env":"dev"}))["result"]["state"],
        "stopped"
    );
}

// Behavior 4.
#[test]
fn checkpoint_numbering_parent_head_and_tree() {
    let fixture = Fixture::new("ck4");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    assert_eq!(checkpoint(&client, None)["result"]["checkpoint"], "c1");
    assert_eq!(checkpoint(&client, None)["result"]["checkpoint"], "c2");
    client.call("env.restore", json!({"env":"dev","checkpoint":"c1"}));
    let c3 = checkpoint(&client, None);
    assert_eq!(c3["result"]["checkpoint"], "c3");
    assert_eq!(c3["result"]["parent"], "c1");
    let list = client.call("env.checkpoints", json!({"env":"dev"}));
    let checkpoints = list["result"]["checkpoints"].as_array().unwrap();
    assert_eq!(checkpoints.len(), 3);
    assert_eq!(checkpoints[2]["id"], "c3");
    assert_eq!(checkpoints[2]["head"], true);
    assert_eq!(checkpoints[0]["head"], false);
    // A deleted checkpoint number is not reused.
    fs::remove_dir_all(fixture.home.path().join("workspaces/dev/checkpoints/c2")).unwrap();
    let c4 = checkpoint(&client, None);
    assert_eq!(c4["result"]["checkpoint"], "c4");
    assert_eq!(c4["result"]["parent"], "c3");
}

// Behavior 5.
#[test]
fn restore_replaces_disk_restarts_and_interrupts_jobs() {
    let fixture = Fixture::new("ck5");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let before = up(&client, &fixture);
    let disk = fixture.home.path().join("workspaces/dev/vm-disk.img");
    fs::write(&disk, b"checkpoint-A").unwrap();
    checkpoint(&client, None);
    fs::write(&disk, b"current-B").unwrap();
    let old_boot =
        client.call("env.status", json!({"env":"dev"}))["result"]["helper"]["boot_id"].clone();
    let record_path = fixture.home.path().join("workspaces/dev/workspace.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
    record["host_public_key"] = json!("old-key");
    fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sleep","30"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    let restored = client.call("env.restore", json!({"env":"dev","checkpoint":"c1"}));
    assert_eq!(error_code(&restored), "");
    assert_eq!(fs::read(&disk).unwrap(), b"checkpoint-A");
    assert!(restored["result"]["note"]
        .as_str()
        .unwrap()
        .contains("内存状态不保留"));
    let after = client.call("env.status", json!({"env":"dev"}))["result"].clone();
    assert_eq!(after["state"], "ready");
    assert_ne!(after["helper"]["boot_id"], old_boot);
    assert_eq!(after["address"], before["address"]);
    assert_eq!(after["mac"], before["mac"]);
    assert_eq!(after["channels"], before["channels"]);
    let control_key = fs::read_to_string(
        fixture
            .home
            .path()
            .join("workspaces/dev/control/host_ed25519.pub"),
    )
    .unwrap();
    let record: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
    assert_eq!(record["host_public_key"], control_key.trim());
    assert_eq!(record["head"], "c1");
    let job_status = client.call("job.status", json!({"job":job}));
    assert_eq!(job_status["result"]["state"], "interrupted");
    assert_eq!(
        job_status["result"]["error"]["code"], "SYSEMBLE_CANCELLED",
        "{job_status}"
    );
    assert!(job_status["result"]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("restore"));
}

// Behavior 6.
#[test]
fn restore_failure_keeps_original_disk_or_marks_failed() {
    let fixture = Fixture::new("ck6a");
    let mut config = fixture.config();
    config.fail_restore_clone = true;
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let disk = fixture.home.path().join("workspaces/dev/vm-disk.img");
    fs::write(&disk, b"original").unwrap();
    checkpoint(&client, None);
    let result = client.call("env.restore", json!({"env":"dev","checkpoint":"c1"}));
    assert_eq!(error_code(&result), "SYSEMBLE_INTERNAL");
    assert_eq!(fs::read(&disk).unwrap(), b"original");
    assert_eq!(
        client.call("env.status", json!({"env":"dev"}))["result"]["state"],
        "stopped"
    );

    let fixture = Fixture::new("ck6b");
    let scripted = Arc::new(ScriptedExecutor::new());
    let mut config = fixture.config();
    config.executor = scripted.clone();
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    fs::write(fixture.home.path().join("workspaces/dev/vm-disk.img"), b"B").unwrap();
    checkpoint(&client, None);
    scripted.fail_connect.store(true, Ordering::SeqCst);
    let result = client.call("env.restore", json!({"env":"dev","checkpoint":"c1"}));
    assert_ne!(error_code(&result), "");
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(status["result"]["state"], "failed");
}

// Behavior 7.
#[test]
fn restore_bad_checkpoint_errors() {
    let fixture = Fixture::new("ck7");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let missing = client.call("env.restore", json!({"env":"dev","checkpoint":"c99"}));
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND");
    let bad = client.call("env.restore", json!({"env":"dev","checkpoint":"nope"}));
    assert_eq!(error_code(&bad), "SYSEMBLE_INVALID_ARGUMENT");
}

// Behavior 8.
#[test]
fn reset_restores_base_keeps_checkpoints_and_clears_head() {
    let fixture = Fixture::new("ck8");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let before = up(&client, &fixture);
    let disk = fixture.home.path().join("workspaces/dev/vm-disk.img");
    fs::write(&disk, b"custom").unwrap();
    checkpoint(&client, None);
    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sleep","30"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    let result = client.call("env.reset", json!({"env":"dev"}));
    assert_eq!(error_code(&result), "");
    assert_eq!(fs::read(&disk).unwrap(), b"disk");
    let after = client.call("env.status", json!({"env":"dev"}))["result"].clone();
    assert_eq!(after["state"], "ready");
    assert_eq!(after["name"], before["name"]);
    assert_eq!(after["address"], before["address"]);
    assert_eq!(after["mac"], before["mac"]);
    assert_eq!(after["channels"], before["channels"]);
    let job = client.call("job.status", json!({"job":job}));
    assert_eq!(job["result"]["state"], "interrupted", "{job}");
    assert_eq!(
        job["result"]["error"]["code"], "SYSEMBLE_CANCELLED",
        "{job}"
    );
    assert!(job["result"]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("reset"));
    let list = client.call("env.checkpoints", json!({"env":"dev"}));
    let checkpoints = list["result"]["checkpoints"].as_array().unwrap();
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(checkpoints[0]["head"], false);
}

// Behavior 9.
#[test]
fn env_rm_deletes_checkpoints() {
    let fixture = Fixture::new("ck9");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    checkpoint(&client, None);
    assert!(fixture
        .home
        .path()
        .join("workspaces/dev/checkpoints/c1")
        .is_dir());
    client.call("env.rm", json!({"env":"dev"}));
    assert!(!fixture.home.path().join("workspaces/dev").exists());
}

// Behavior 10.
#[test]
fn guest_tool_delivery_copy_skip_reboot_and_missing() {
    let fixture = Fixture::new("ck10");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    checkpoint(&client, None);
    assert_eq!(fixture.executor.deliveries(), 1);
    checkpoint(&client, None);
    assert_eq!(
        fixture.executor.deliveries(),
        1,
        "same boot/digest must not recopy"
    );
    fixture.executor.clear_guest_tools();
    checkpoint(&client, None);
    assert_eq!(fixture.executor.deliveries(), 2, "a reboot must recopy");

    let fixture = Fixture::new("ck10b");
    let mut config = fixture.config();
    config.guest_tool = Some(fixture.home.path().join("does-not-exist"));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let result = checkpoint(&client, None);
    assert_eq!(error_code(&result), "SYSEMBLE_INTERNAL");
    assert!(error_message(&result).contains("sysemble-guest"));
}

// Behavior 11.
#[test]
fn checkpoint_control_rights() {
    let fixture = Fixture::new("ck11");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    checkpoint(&client, None);
    client.call("env.takeover", json!({"env":"dev"}));
    for (method, params) in [
        ("env.checkpoint", json!({"env":"dev"})),
        ("env.restore", json!({"env":"dev","checkpoint":"c1"})),
        ("env.reset", json!({"env":"dev"})),
    ] {
        let result = client.call_as(method, params, "agent");
        assert_eq!(error_code(&result), "SYSEMBLE_USER_IN_CONTROL", "{method}");
    }
    let list = client.call_as("env.checkpoints", json!({"env":"dev"}), "agent");
    assert!(list.get("result").is_some(), "{list}");
}

// Behavior 12.
#[test]
fn checkpoint_busy() {
    let fixture = Fixture::new("ck12");
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut config = fixture.config();
    config.checkpoint_trace = Some(Arc::clone(&trace));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    set_freeze_mode(&fixture, "slow-exit");
    let socket = runtime.socket_path().to_path_buf();
    let worker = std::thread::spawn(move || {
        let client = Client::new(&socket);
        checkpoint(&client, None)
    });
    assert!(wait_until(Duration::from_secs(10), || !trace
        .lock()
        .unwrap()
        .is_empty()));
    let down = client.call("env.down", json!({"env":"dev"}));
    assert_eq!(error_code(&down), "SYSEMBLE_BUSY");
    let result = worker.join().unwrap();
    assert!(result.get("result").is_some(), "{result}");
}

// Behavior 13.
#[test]
fn checkpoint_oplog_and_verify() {
    let fixture = Fixture::new("ck13");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    checkpoint(&client, None);
    let records = oplog(fixture.home.path());
    let record = records
        .iter()
        .find(|record| record["method"] == "env.checkpoint")
        .expect("checkpoint record");
    assert_eq!(record["target"], "dev");
    assert!(
        record["summary"].as_str().unwrap().contains("c1"),
        "{record}"
    );
    assert!(
        !records
            .iter()
            .any(|record| record["method"] == "env.checkpoints"),
        "read-only checkpoints must not enter the oplog"
    );
    let verify = client.call("history.verify", json!({}));
    assert_eq!(verify["result"]["ok"], true);
}

// Part 1 revisions.

#[test]
fn revision_idempotent_restarts_dead_helper() {
    let fixture = Fixture::new("rev-idem");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let before = up(&client, &fixture);
    let pid = before["helper"]["pid"].as_i64().unwrap();
    let killed = std::process::Command::new("kill")
        .arg("-9")
        .arg(pid.to_string())
        .status()
        .unwrap();
    assert!(killed.success());
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let after = client.call("env.status", json!({"env":"dev"}))["result"].clone();
    assert_eq!(after["state"], "ready");
    assert_ne!(after["helper"]["pid"], pid);
}

#[test]
fn revision_host_job_cancel_stops_helper() {
    let fixture = Fixture::new("rev-cancel");
    fixture.set_mode("slow");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    let cancel = client.call("job.cancel", json!({"job":job}));
    assert_eq!(error_code(&cancel), "", "{cancel}");
    assert!(wait_until(Duration::from_secs(20), || {
        client.call("job.status", json!({"job":job}))["result"]["state"] == "cancelled"
    }));
    let record_path = fixture.home.path().join("workspaces/dev/workspace.json");
    assert!(wait_until(Duration::from_secs(20), || {
        let Ok(bytes) = fs::read(&record_path) else {
            return false;
        };
        let record: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        matches!(record["state"].as_str(), Some("failed") | Some("stopped"))
    }));
    let record: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
    if let Some(pid) = record["helper"]["pid"].as_i64() {
        assert!(
            wait_until(Duration::from_secs(10), || {
                std::process::Command::new("kill")
                    .arg("-0")
                    .arg(pid.to_string())
                    .status()
                    .map(|status| !status.success())
                    .unwrap_or(true)
            }),
            "cancelled host job left helper pid {pid} alive"
        );
    }
}

#[test]
fn revision_egress_off_argument() {
    let fixture = Fixture::new("rev-egress");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let waited = client.up("dev", &fixture.repo, json!({"network":"off"}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let args =
        fs::read_to_string(fixture.home.path().join("workspaces/dev/helper-args.txt")).unwrap();
    assert!(args.contains("--egress off"), "helper args: {args}");
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(status["result"]["channels"]["network"], "off");
}

#[test]
fn revision_env_up_precedence() {
    let fixture = Fixture::new("rev-precedence");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let env_yaml = fixture.home.path().join("env.yaml");
    fs::write(
        &env_yaml,
        format!(
            "apiVersion: sysemble/env/v1\nname: yaml-env\nruntime: vm\nrepo:\n  path: {}\nresources:\n  cpus: 8\n  memory_mb: 8192\n",
            fixture.repo.display()
        ),
    )
    .unwrap();
    let file = env_yaml.display().to_string();
    let first = client.call("env.up", json!({"file":file,"name":"yaml-env"}));
    let job = first["result"]["job"].as_str().unwrap().to_string();
    assert_eq!(client.wait_job(&job, 20)["result"]["state"], "succeeded");
    let yaml = client.call("env.status", json!({"env":"yaml-env"}));
    assert_eq!(yaml["result"]["cpus"], 8, "{yaml}");
    assert_eq!(yaml["result"]["memory_mb"], 8192, "{yaml}");
    let second = client.call(
        "env.up",
        json!({"file":file,"name":"explicit","cpus":2,"network":"off"}),
    );
    let job = second["result"]["job"].as_str().unwrap().to_string();
    assert_eq!(client.wait_job(&job, 20)["result"]["state"], "succeeded");
    let explicit = client.call("env.status", json!({"env":"explicit"}));
    assert_eq!(explicit["result"]["cpus"], 2, "{explicit}");
    assert_eq!(explicit["result"]["memory_mb"], 8192, "{explicit}");
    assert_eq!(explicit["result"]["channels"]["network"], "off");
    let third = client.call(
        "env.up",
        json!({"file":file,"name":"explicit-default","cpus":4,"memory_mb":4096}),
    );
    let job = third["result"]["job"].as_str().unwrap().to_string();
    assert_eq!(client.wait_job(&job, 20)["result"]["state"], "succeeded");
    let explicit_default = client.call("env.status", json!({"env":"explicit-default"}));
    assert_eq!(explicit_default["result"]["cpus"], 4, "{explicit_default}");
    assert_eq!(
        explicit_default["result"]["memory_mb"], 4096,
        "{explicit_default}"
    );
}

#[test]
fn revision_name_derived_from_repo() {
    let fixture = Fixture::new("rev-name");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.call("env.up", json!({"repo":fixture.repo.display().to_string()}));
    let job = up["result"]["job"].as_str().unwrap().to_string();
    assert_eq!(client.wait_job(&job, 20)["result"]["state"], "succeeded");
    let status = client.call("env.status", json!({"env":"repo"}));
    assert_eq!(status["result"]["state"], "ready", "{status}");
}

#[test]
fn revision_env_diff_uses_from_option() {
    let spec = sysemble_api::find("env.diff").expect("env.diff");
    assert!((spec.example_params)().to_string().contains("from"));
    let option = spec
        .cli_args
        .iter()
        .find(|arg| arg.field == "from")
        .expect("from arg");
    assert_eq!(option.option, Some("--from"));
    assert!(!option.required);
    let optional_positionals = spec
        .cli_args
        .iter()
        .filter(|arg| arg.option.is_none() && !arg.required)
        .count();
    assert_eq!(
        optional_positionals, 1,
        "only [N] may be optional positional"
    );
}

#[test]
fn restore_stopped_only_replaces_disk() {
    let fixture = Fixture::new("ck5b");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let disk = fixture.home.path().join("workspaces/dev/vm-disk.img");
    fs::write(&disk, b"snapshot").unwrap();
    checkpoint(&client, None);
    client.call("env.down", json!({"env":"dev"}));
    fs::write(&disk, b"later").unwrap();
    let restored = client.call("env.restore", json!({"env":"dev","checkpoint":"c1"}));
    assert_eq!(restored["result"]["state"], "stopped");
    assert_eq!(fs::read(&disk).unwrap(), b"snapshot");
    assert!(!fixture
        .home
        .path()
        .join("workspaces/dev/vm-disk.img")
        .is_dir());
}

#[test]
fn concurrent_checkpoints_serialize_instead_of_failing() {
    let fixture = Fixture::new("ck-concurrent");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let supervisor = runtime.runtime().supervisor().unwrap();
    let reservation = supervisor
        .reserve_workspace("dev", Duration::from_secs(10))
        .unwrap();
    let socket = runtime.socket_path().to_path_buf();
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let socket = socket.clone();
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            let client = Client::new(&socket);
            barrier.wait();
            checkpoint(&client, None)
        }));
    }
    std::thread::sleep(Duration::from_millis(200));
    drop(reservation);
    let results: Vec<Value> = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();
    assert!(
        results.iter().all(|result| result.get("error").is_none()),
        "{results:?}"
    );
    let mut ids: Vec<String> = results
        .iter()
        .map(|result| result["result"]["checkpoint"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    assert_eq!(ids, vec!["c1", "c2"]);
    assert_ready_and_running(&client);
}

#[test]
fn checkpoint_times_out_with_busy_while_reservation_is_held() {
    let fixture = Fixture::new("ck-held");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let supervisor = runtime.runtime().supervisor().unwrap();
    let reservation = supervisor
        .reserve_workspace("dev", Duration::from_secs(10))
        .unwrap();
    let started = std::time::Instant::now();
    let result = checkpoint(&client, None);
    assert_eq!(error_code(&result), "SYSEMBLE_BUSY", "{result}");
    assert!(
        started.elapsed() >= Duration::from_secs(2),
        "checkpoint returned without waiting"
    );
    assert!(
        error_message(&result).contains("workspace operation"),
        "{result}"
    );
    drop(reservation);
    assert_ready_and_running(&client);
}

/// The test hook the real-machine R45 uses: with the file system frozen and
/// the machine paused, the checkpoint writes the workspace's name to the
/// marker and waits before cloning; nothing else changes.
#[test]
fn a_held_checkpoint_marks_the_frozen_window_and_then_completes() {
    let fixture = Fixture::new("ck-hold");
    let marker = fixture.home.path().join("held");
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut config = fixture.config();
    config.checkpoint_trace = Some(Arc::clone(&trace));
    config.checkpoint_hold = Some((Duration::from_millis(1500), marker.clone()));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let socket = runtime.socket_path().to_path_buf();
    let taking = std::thread::spawn(move || {
        Client::new(&socket).call("env.checkpoint", json!({"env":"dev","label":"held"}))
    });
    let started = std::time::Instant::now();
    while !marker.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the window never opened"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs::read_to_string(&marker).unwrap(), "dev");
    {
        // Inside the window: frozen, paused, nothing cloned yet.
        let stages = trace.lock().unwrap().clone();
        assert!(stages.contains(&"pause".to_string()), "{stages:?}");
        assert!(!stages.contains(&"clone".to_string()), "{stages:?}");
    }
    // The runtime still answers, and says the machine is paused (what the
    // real-machine R45 looks at before it kills the runtime).
    let asked = std::time::Instant::now();
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(status["result"]["helper"]["paused"], true, "{status}");
    assert!(
        asked.elapsed() < Duration::from_millis(1000),
        "status waited for the checkpoint"
    );
    let result = taking.join().unwrap();
    assert_eq!(result["result"]["checkpoint"], "c1", "{result}");
    assert!(started.elapsed() >= Duration::from_millis(1000));
    assert_ready_and_running(&client);
}
