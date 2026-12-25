//! Acceptance tests for `env.diff` (M1-9/M1-10b, K9).
//!
//! The workspace lifecycle uses the fake helper; the executor is a test double
//! that intercepts only the comparison command and writes a canned
//! `sysemble-guest diff --json` document. No real virtual machine is started.

mod support;
mod val_support;

use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::{Client, Fixture, MarkingExecutor, ScriptedHelper};
use sysemble_runtime::supervisor::Supervisor;
use sysemble_runtime::RuntimeHandle;
use val_support::{Behavior, CompareMode, ValExecutor};

fn start(fixture: &Fixture, json: &str) -> (RuntimeHandle, Arc<Supervisor>, Arc<ValExecutor>) {
    val_support::write_runtime_key(fixture.home.path());
    let executor = ValExecutor::new(json);
    let mut config = fixture.config();
    config.executor = executor.clone();
    let handle = fixture.start_with(config, true, false, None);
    let supervisor = handle.runtime().supervisor().expect("supervisor").clone();
    (handle, supervisor, executor)
}

fn up(client: &Client, fixture: &Fixture) {
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
}

fn write_disk(fixture: &Fixture, contents: &[u8]) {
    fs::write(
        fixture.home.path().join("workspaces/dev/vm-disk.img"),
        contents,
    )
    .unwrap();
}

fn checkpoint(client: &Client) -> String {
    let result = client.call("env.checkpoint", json!({"env": "dev"}));
    result["result"]["checkpoint"].as_str().unwrap().to_string()
}

fn diff(client: &Client, params: Value) -> (String, Value) {
    let started = client.call("env.diff", params);
    assert!(
        started.get("error").is_none(),
        "env.diff could not start: {started}"
    );
    let job = started["result"]["job"].as_str().unwrap().to_string();
    let waited = client.wait_job(&job, 30);
    (job, waited)
}

fn runner_entries(fixture: &Fixture) -> Vec<String> {
    fs::read_dir(fixture.home.path().join("runners"))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn leases(fixture: &Fixture) -> Value {
    val_support::leases(fixture.home.path())
}

fn checkpoint_dirs(fixture: &Fixture) -> Vec<String> {
    fs::read_dir(fixture.home.path().join("workspaces/dev/checkpoints"))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn workspace_state(fixture: &Fixture) -> Value {
    serde_json::from_slice(
        &fs::read(fixture.home.path().join("workspaces/dev/workspace.json")).unwrap(),
    )
    .unwrap()
}

fn assert_clean(fixture: &Fixture) {
    assert!(runner_entries(fixture).is_empty(), "runner residue");
    let leases = leases(fixture);
    let residue: Vec<String> = leases["leases"]
        .as_object()
        .map(|map| map.keys().filter(|key| *key != "dev").cloned().collect())
        .unwrap_or_default();
    assert!(residue.is_empty(), "lease residue: {residue:?} ({leases})");
}

fn assert_no_secret(text: &str, fixture: &Fixture) -> bool {
    let key = fixture
        .home
        .path()
        .join("keys/runtime_ed25519")
        .display()
        .to_string();
    !text.contains("192.168.64.") && !text.contains(&key) && !text.contains("ssh -i")
}

// Behavior 5/7: step order, baseline/current disks, result shape and timings.
#[test]
fn diff_from_a_checkpoint_uses_vdb_and_vdc_and_returns_the_guest_payload() {
    let fixture = Fixture::new("diff-from");
    let (runtime, _supervisor, executor) = start(&fixture, &val_support::sample_diff_json());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    write_disk(&fixture, b"version-one");
    let base = checkpoint(&client);
    write_disk(&fixture, b"version-two");
    let checkpoints_before = checkpoint_dirs(&fixture);
    let state_before = workspace_state(&fixture);

    let (job, waited) = diff(&client, json!({"env": "dev", "from": base}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let payload = &waited["result"]["result"];
    assert_eq!(payload["files"]["added"][0]["path"], "/etc/new.conf");
    assert_eq!(payload["packages"]["installed"][0]["name"], "tree");
    assert_eq!(payload["baseline"]["kind"], "checkpoint");
    assert_eq!(payload["baseline"]["checkpoint"], base);
    for key in [
        "temporary_checkpoint",
        "runner_start",
        "deliver",
        "compare",
        "destroy",
        "total",
    ] {
        assert!(
            payload["timings_ms"][key].is_u64(),
            "missing timing {key}: {payload}"
        );
    }
    assert!(payload["timings_ms"]["total"].as_u64().unwrap() > 0);

    let script = executor.compare_script.lock().unwrap().clone();
    assert!(script.contains("/dev/vdb"), "{script}");
    assert!(script.contains("/dev/vdc"), "{script}");
    assert!(script.contains("--json"), "{script}");
    assert!(!script.contains("--full"), "{script}");

    let helper_args = executor.guest_args.lock().unwrap().clone();
    assert!(helper_args.contains("--mode runner"), "{helper_args}");
    assert!(helper_args.contains("--no-repo"), "{helper_args}");
    let disks = val_support::extra_disks_from_helper_args(&helper_args);
    assert_eq!(disks.len(), 2, "{helper_args}");
    assert_eq!(
        disks[0],
        format!(
            "{}:ro",
            fixture
                .home
                .path()
                .join(format!("workspaces/dev/checkpoints/{base}/disk.img"))
                .display()
        )
    );
    assert!(
        disks[1].contains("/runners/.diff-") && disks[1].ends_with("snapshot.img:ro"),
        "second disk must be the temporary snapshot: {disks:?}"
    );
    let contents = executor.disk_contents.lock().unwrap().clone();
    assert_eq!(contents.len(), 2);
    assert_eq!(
        contents[0], b"version-one",
        "old disk is the baseline checkpoint"
    );
    assert_eq!(
        contents[1], b"version-two",
        "new disk is the current workspace state"
    );

    assert!(
        *executor.freeze_calls.lock().unwrap() >= 1,
        "a running workspace is frozen for the temporary snapshot"
    );
    // No checkpoint was created or moved by the diff.
    assert_eq!(checkpoint_dirs(&fixture), checkpoints_before);
    let state_after = workspace_state(&fixture);
    assert_eq!(state_after["head"], state_before["head"]);
    assert_eq!(
        state_after["checkpoint_seq"],
        state_before["checkpoint_seq"]
    );
    assert_clean(&fixture);

    // The job log has stages but no address/key; the operation log has the
    // request summary and no secrets.
    let log = client.call("job.logs", json!({"job": job}));
    let text = log["result"]["stdout"].as_str().unwrap_or_default();
    let mut last = 0usize;
    for stage in [
        "temporary checkpoint",
        "starting validation machine",
        "delivering sysemble-guest",
        "comparing",
        "destroying validation machine",
    ] {
        let position = text
            .find(stage)
            .unwrap_or_else(|| panic!("missing stage {stage}: {text}"));
        assert!(position >= last, "stage {stage} out of order: {text}");
        last = position;
    }
    assert!(assert_no_secret(text, &fixture), "job log leaked: {text}");
    let status = client.call("job.status", json!({"job": job}));
    let status_text = serde_json::to_string(&status).unwrap();
    assert!(
        assert_no_secret(&status_text, &fixture),
        "job status leaked: {status_text}"
    );
    let oplog = read_all(&fixture.home.path().join("oplog"));
    assert!(oplog.contains("env.diff"), "{oplog}");
    assert!(assert_no_secret(&oplog, &fixture), "oplog leaked: {oplog}");
    drop(runtime);
}

// Behavior 6/4: the temporary snapshot and a checkpoint share the workspace
// reservation. Without it, both would freeze at the same time and the second
// freeze (the "busy" fake tool) would exit before printing frozen.
#[test]
fn diff_snapshot_and_checkpoint_serialize_on_the_workspace() {
    let fixture = Fixture::new("diff-reserve");
    val_support::write_runtime_key(fixture.home.path());
    let executor = ValExecutor::new(&val_support::empty_diff_json());
    let mut config = fixture.config();
    config.executor = executor;
    config.guest_tool = Some(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/fake-freeze-busy.sh"),
    );
    let handle = fixture.start_with(config, true, false, None);
    let client = Client::new(handle.socket_path());
    up(&client, &fixture);
    fs::write(
        fixture
            .home
            .path()
            .join("workspaces/dev/control/fake-freeze-mode"),
        "busy",
    )
    .unwrap();
    write_disk(&fixture, b"one");
    let base = checkpoint(&client);
    write_disk(&fixture, b"two");
    let started = client.call("env.diff", json!({"env": "dev", "from": base}));
    assert!(started.get("error").is_none(), "{started}");
    let job = started["result"]["job"].as_str().unwrap().to_string();
    // Immediately afterwards, the same sequence that used to fail in the real
    // e2e: a checkpoint while the diff job is taking its temporary snapshot.
    let checkpoint_result = client.call("env.checkpoint", json!({"env": "dev"}));
    assert!(
        checkpoint_result.get("error").is_none(),
        "checkpoint must wait for the diff snapshot: {checkpoint_result}"
    );
    let waited = client.wait_job(&job, 30);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    assert_clean(&fixture);
    drop(handle);
}

#[test]
fn diff_without_from_uses_the_head_and_passes_full() {
    let fixture = Fixture::new("diff-head");
    let (runtime, _supervisor, executor) = start(&fixture, &val_support::empty_diff_json());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    write_disk(&fixture, b"one");
    let head = checkpoint(&client);
    write_disk(&fixture, b"two");
    let (_, waited) = diff(&client, json!({"env": "dev", "full": true}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let payload = &waited["result"]["result"];
    assert_eq!(payload["baseline"]["kind"], "head");
    assert_eq!(payload["baseline"]["checkpoint"], head);
    assert_eq!(payload["files"]["added"].as_array().unwrap().len(), 0);
    let script = executor.compare_script.lock().unwrap().clone();
    assert!(script.contains("--full"), "{script}");
    assert_clean(&fixture);
    drop(runtime);
}

#[test]
fn diff_without_any_checkpoint_uses_the_base_image_disk() {
    let fixture = Fixture::new("diff-base");
    let (runtime, _supervisor, executor) = start(&fixture, &val_support::empty_diff_json());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let (_, waited) = diff(&client, json!({"env": "dev"}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let payload = &waited["result"]["result"];
    assert_eq!(payload["baseline"]["kind"], "base_image");
    assert_eq!(
        payload["baseline"]["image"],
        sysemble_runtime::DEFAULT_IMAGE_REF
    );
    let version = sysemble_runtime::DEFAULT_IMAGE_REF
        .strip_prefix("sysemble-vm:")
        .expect("image ref shape");
    let helper_args = executor.guest_args.lock().unwrap().clone();
    let disks = val_support::extra_disks_from_helper_args(&helper_args);
    assert_eq!(
        disks[0],
        format!(
            "{}:ro",
            fixture.image_root.join(version).join("disk.img").display()
        )
    );
    assert_clean(&fixture);
    drop(runtime);
}

#[test]
fn stopped_workspace_diff_clones_without_freezing() {
    let fixture = Fixture::new("diff-stopped");
    let (runtime, _supervisor, executor) = start(&fixture, &val_support::empty_diff_json());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    write_disk(&fixture, b"one");
    let base = checkpoint(&client);
    let before = *executor.freeze_calls.lock().unwrap();
    client.call("env.down", json!({"env": "dev"}));
    let (_, waited) = diff(&client, json!({"env": "dev", "from": base}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    assert_eq!(
        *executor.freeze_calls.lock().unwrap(),
        before,
        "a stopped workspace must not be frozen"
    );
    assert_clean(&fixture);
    drop(runtime);
}

/// Whether the file system of the fixture's home lets two files share blocks,
/// asked of `cp`, not of what is tested here.
fn can_share_blocks(fixture: &Fixture) -> bool {
    let (from, to) = (
        fixture.home.path().join("share-a"),
        fixture.home.path().join("share-b"),
    );
    fs::write(&from, vec![1u8; 65536]).unwrap();
    let mut cp = std::process::Command::new("cp");
    if cfg!(target_os = "macos") {
        cp.arg("-c");
    } else {
        cp.arg("--reflink=always");
    }
    let shared = cp.arg(&from).arg(&to).output().unwrap().status.success();
    let _ = fs::remove_file(from);
    let _ = fs::remove_file(to);
    // Apple's `cp -c` copies without a word where it cannot clone; the
    // temporary directory of a Mac is on APFS, which can.
    shared
}

/// What the workspace's helper was told and when its file systems were
/// frozen, in order.
fn freezes_and_pauses(helpers: &ScriptedHelper) -> Vec<String> {
    helpers
        .timeline()
        .iter()
        .filter_map(|line| {
            if line["freeze"] == "started" {
                return Some("freeze".to_string());
            }
            let command = line["got"]["cmd"].as_str()?;
            matches!(command, "pause" | "resume").then(|| command.to_string())
        })
        .collect()
}

// A copy may take longer than the guest's tool keeps the file systems frozen.
#[test]
fn the_machine_stands_still_while_its_disk_is_copied_and_only_then() {
    for pause_fails in [false, true] {
        let fixture = Fixture::new("diff-paused");
        let shares = can_share_blocks(&fixture);
        val_support::write_runtime_key(fixture.home.path());
        let helpers = ScriptedHelper::install(fixture.home.path());
        let mut config = fixture.config().with_helper(helpers.program());
        config.executor =
            MarkingExecutor::over(ValExecutor::new(&val_support::sample_diff_json()), &helpers);
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        up(&client, &fixture);
        write_disk(&fixture, &[5u8; 65536]);
        if pause_fails {
            helpers.rule("dev", json!({"cmd": "pause", "error": "not now"}));
        }
        let (_, waited) = diff(&client, json!({"env": "dev"}));
        if shares {
            assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
            assert_eq!(freezes_and_pauses(&helpers), ["freeze"]);
        } else {
            // It goes on in any case: a helper that says it did not pause
            // may have done so all the same.
            assert_eq!(freezes_and_pauses(&helpers), ["freeze", "pause", "resume"]);
            let state = if pause_fails { "failed" } else { "succeeded" };
            assert_eq!(waited["result"]["state"], state, "{waited}");
            assert_eq!(waited.to_string().contains("not now"), pause_fails);
        }
        let status = client.call("env.status", json!({"env": "dev"}));
        assert_eq!(status["result"]["state"], "ready", "{status}");
        assert_eq!(status["result"]["helper"]["paused"], false, "{status}");
        assert_clean(&fixture);
        drop(runtime);
    }
}

#[test]
fn workspace_stays_usable_while_the_validation_machine_compares() {
    let fixture = Fixture::new("diff-usable");
    let (runtime, _supervisor, executor) = start(&fixture, &val_support::sample_diff_json());
    let mode = CompareMode::with(Behavior::Block);
    executor.set_mode(mode.clone());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    write_disk(&fixture, b"one");
    let base = checkpoint(&client);
    let started = client.call("env.diff", json!({"env": "dev", "from": base}));
    assert!(started.get("error").is_none(), "{started}");
    let job = started["result"]["job"].as_str().unwrap().to_string();
    assert!(
        val_support::wait_until(Duration::from_secs(20), || {
            mode.started.load(Ordering::SeqCst)
        }),
        "the comparison did not start"
    );
    // The workspace is not reserved during the comparison.
    let exec = client.call(
        "env.exec",
        json!({"env": "dev", "argv": ["sh", "-c", "echo ok"]}),
    );
    assert!(
        exec.get("error").is_none(),
        "workspace was busy during diff: {exec}"
    );
    assert_eq!(exec["result"]["exit_code"], 0, "{exec}");
    mode.release.store(true, Ordering::SeqCst);
    let waited = client.wait_job(&job, 30);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    assert_clean(&fixture);
    drop(runtime);
}

#[test]
fn cancellation_stops_the_comparison_and_cleans_up() {
    let fixture = Fixture::new("diff-cancel");
    let (runtime, _supervisor, executor) = start(&fixture, &val_support::sample_diff_json());
    let mode = CompareMode::with(Behavior::Block);
    executor.set_mode(mode.clone());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let started = client.call("env.diff", json!({"env": "dev"}));
    let job = started["result"]["job"].as_str().unwrap().to_string();
    assert!(val_support::wait_until(Duration::from_secs(20), || {
        mode.started.load(Ordering::SeqCst)
    }));
    let cancelled = client.call("job.cancel", json!({"job": job}));
    assert!(cancelled.get("error").is_none(), "{cancelled}");
    mode.release.store(true, Ordering::SeqCst);
    let waited = client.wait_job(&job, 20);
    assert_eq!(waited["result"]["state"], "cancelled", "{waited}");
    assert!(
        val_support::wait_until(Duration::from_secs(20), || {
            runner_entries(&fixture).is_empty()
                && leases(&fixture)["leases"]
                    .as_object()
                    .map(|map| map.keys().all(|key| key == "dev"))
                    .unwrap_or(true)
        }),
        "cancellation left residue: {:?}",
        runner_entries(&fixture)
    );
    drop(runtime);
}

#[test]
fn runtime_recovery_marks_the_job_interrupted_and_the_job_still_cleans_up() {
    let fixture = Fixture::new("diff-interrupted");
    let (runtime, supervisor, executor) = start(&fixture, &val_support::sample_diff_json());
    let mode = CompareMode::with(Behavior::Block);
    executor.set_mode(mode.clone());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let started = client.call("env.diff", json!({"env": "dev"}));
    let job = started["result"]["job"].as_str().unwrap().to_string();
    assert!(val_support::wait_until(Duration::from_secs(20), || {
        mode.started.load(Ordering::SeqCst)
    }));
    supervisor.jobs.recover(&supervisor).unwrap();
    let waited = client.wait_job(&job, 20);
    assert_eq!(waited["result"]["state"], "interrupted", "{waited}");
    mode.release.store(true, Ordering::SeqCst);
    assert!(
        val_support::wait_until(Duration::from_secs(20), || {
            runner_entries(&fixture).is_empty()
        }),
        "interrupted job left a runner"
    );
    drop(runtime);
}

#[test]
fn every_diff_error_has_a_code_message_and_cleans_up() {
    // Unknown --from fails before a job is created.
    let fixture = Fixture::new("diff-errors");
    let (runtime, _supervisor, executor) = start(&fixture, &val_support::sample_diff_json());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let checkpoints_before = checkpoint_dirs(&fixture);
    let state_before = workspace_state(&fixture);
    let missing = client.call("env.diff", json!({"env": "dev", "from": "c99"}));
    assert_eq!(missing["error"]["code"], "SYSEMBLE_NOT_FOUND", "{missing}");
    assert!(missing["error"]["message"]
        .as_str()
        .unwrap()
        .contains("c99"));
    assert_eq!(checkpoint_dirs(&fixture), checkpoints_before);
    assert_eq!(workspace_state(&fixture)["head"], state_before["head"]);
    assert_eq!(
        workspace_state(&fixture)["checkpoint_seq"],
        state_before["checkpoint_seq"]
    );

    // Comparison exits non-zero: the job carries the tool's stderr summary.
    executor.set_mode(CompareMode::with(Behavior::Exit {
        code: 2,
        stderr: "cannot identify the filesystem on /dev/vdc".to_string(),
    }));
    let (_, waited) = diff(&client, json!({"env": "dev"}));
    assert_eq!(waited["result"]["state"], "failed", "{waited}");
    assert_eq!(waited["result"]["error"]["code"], "SYSEMBLE_INTERNAL");
    let message = waited["result"]["error"]["message"].as_str().unwrap();
    assert!(message.contains("exited 2"), "{message}");
    assert!(message.contains("cannot identify"), "{message}");
    assert_clean(&fixture);

    // Invalid JSON.
    executor.set_mode(CompareMode::with(Behavior::InvalidJson));
    let (_, waited) = diff(&client, json!({"env": "dev"}));
    assert_eq!(waited["result"]["state"], "failed", "{waited}");
    assert!(waited["result"]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("invalid JSON"));
    assert_clean(&fixture);

    // Timeout of the comparison command.
    executor.set_mode(CompareMode::with(Behavior::Timeout));
    let (_, waited) = diff(&client, json!({"env": "dev"}));
    assert_eq!(waited["result"]["state"], "failed", "{waited}");
    assert_eq!(waited["result"]["error"]["code"], "SYSEMBLE_TIMEOUT");
    assert_clean(&fixture);
    drop(runtime);

    // The validation machine cannot start.
    let fixture = Fixture::new("diff-runner-fail");
    val_support::write_runtime_key(fixture.home.path());
    let failing = fixture.home.path().join("failing-helper.sh");
    let contents = format!(
        "#!/bin/sh\nfor arg in \"$@\"; do [ \"$arg\" = runner ] && exit 4; done\nexec {} \"$@\"\n",
        fixture.helper.display()
    );
    support::write_executable(&failing, contents.as_bytes());
    let executor = ValExecutor::new(&val_support::sample_diff_json());
    let mut config = fixture.config();
    config.executor = executor;
    config.helper_program = failing;
    let handle = fixture.start_with(config, true, false, None);
    let client = Client::new(handle.socket_path());
    up(&client, &fixture);
    let (_, waited) = diff(&client, json!({"env": "dev"}));
    assert_eq!(waited["result"]["state"], "failed", "{waited}");
    assert_eq!(
        waited["result"]["error"]["code"], "SYSEMBLE_GUEST_UNREACHABLE",
        "{waited}"
    );
    assert_clean(&fixture);
    drop(handle);

    // Missing sysemble-guest is reported synchronously with build advice.
    let fixture = Fixture::new("diff-no-tool");
    val_support::write_runtime_key(fixture.home.path());
    let mut config = fixture.config();
    config.guest_tool = Some(fixture.home.path().join("does-not-exist"));
    let handle = fixture.start_with(config, true, false, None);
    let client = Client::new(handle.socket_path());
    up(&client, &fixture);
    let missing_tool = client.call("env.diff", json!({"env": "dev"}));
    assert_eq!(
        missing_tool["error"]["code"], "SYSEMBLE_INTERNAL",
        "{missing_tool}"
    );
    assert!(missing_tool["error"]["message"]
        .as_str()
        .unwrap()
        .contains("tools/build-guest.sh"));
    drop(handle);
}

#[test]
fn user_takeover_blocks_env_diff_for_agents() {
    let fixture = Fixture::new("diff-control");
    let (runtime, _supervisor, _executor) = start(&fixture, &val_support::sample_diff_json());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let takeover = client.call("env.takeover", json!({"env": "dev"}));
    assert!(takeover.get("error").is_none(), "{takeover}");
    let blocked = client.call_as("env.diff", json!({"env": "dev"}), "agent");
    assert_eq!(
        blocked["error"]["code"], "SYSEMBLE_USER_IN_CONTROL",
        "{blocked}"
    );
    client.call("env.handback", json!({"env": "dev"}));
    drop(runtime);
}

#[test]
fn job_result_does_not_include_the_runner_address_or_key() {
    let fixture = Fixture::new("diff-secrets");
    let (runtime, _supervisor, _executor) = start(&fixture, &val_support::sample_diff_json());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    let (job, waited) = diff(&client, json!({"env": "dev"}));
    let text = serde_json::to_string(&waited).unwrap();
    assert!(
        assert_no_secret(&text, &fixture),
        "job result leaked: {text}"
    );
    let logs = client.call("job.logs", json!({"job": job}));
    let logs_text = serde_json::to_string(&logs).unwrap();
    assert!(
        assert_no_secret(&logs_text, &fixture),
        "job logs leaked: {logs_text}"
    );
    assert_clean(&fixture);
    drop(runtime);
}

#[test]
fn env_diff_returns_a_job_and_no_temporary_checkpoint_id() {
    let fixture = Fixture::new("diff-shape");
    let (runtime, _supervisor, _executor) = start(&fixture, &val_support::sample_diff_json());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    write_disk(&fixture, b"one");
    let base = checkpoint(&client);
    write_disk(&fixture, b"two");
    let started = client.call("env.diff", json!({"env": "dev", "from": base}));
    assert!(started.get("error").is_none(), "{started}");
    assert!(started["result"]["job"].as_str().unwrap().starts_with('j'));
    assert_eq!(started["result"]["from"], base);
    assert!(started["result"]["to"].is_null(), "{started}");
    // Let the job finish before the fixture goes away.
    let job = started["result"]["job"].as_str().unwrap().to_string();
    let waited = client.wait_job(&job, 30);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    drop(runtime);
}

fn read_all(dir: &Path) -> String {
    let mut text = String::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(contents) = fs::read_to_string(entry.path()) {
                text.push_str(&contents);
            }
        }
    }
    text
}

#[test]
fn diff_to_a_checkpoint_compares_two_checkpoints_and_does_not_look_at_the_workspace() {
    let fixture = Fixture::new("diff-to");
    let (runtime, _supervisor, executor) = start(&fixture, &val_support::sample_diff_json());
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture);
    write_disk(&fixture, b"version-one");
    let older = checkpoint(&client);
    write_disk(&fixture, b"version-two");
    let newer = checkpoint(&client);
    // The workspace has moved on since; that is not part of the comparison.
    write_disk(&fixture, b"version-three");
    let freezes_before = *executor.freeze_calls.lock().unwrap();

    let started = client.call(
        "env.diff",
        json!({"env": "dev", "from": older, "to": newer}),
    );
    assert_eq!(started["result"]["from"], older, "{started}");
    assert_eq!(started["result"]["to"], newer, "{started}");
    let job = started["result"]["job"].as_str().unwrap().to_string();
    let waited = client.wait_job(&job, 30);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let payload = &waited["result"]["result"];
    assert_eq!(payload["baseline"]["checkpoint"], older);
    assert_eq!(payload["timings_ms"]["temporary_checkpoint"], 0);

    let helper_args = executor.guest_args.lock().unwrap().clone();
    let disks = val_support::extra_disks_from_helper_args(&helper_args);
    let checkpoints = fixture.home.path().join("workspaces/dev/checkpoints");
    assert_eq!(
        disks,
        vec![
            format!("{}:ro", checkpoints.join(&older).join("disk.img").display()),
            format!("{}:ro", checkpoints.join(&newer).join("disk.img").display()),
        ],
        "{helper_args}"
    );
    // No temporary snapshot: the guest was not frozen for this.
    assert_eq!(*executor.freeze_calls.lock().unwrap(), freezes_before);
    assert!(runner_entries(&fixture)
        .iter()
        .all(|entry| !entry.starts_with(".diff-")));

    // A later side that does not exist is refused before any job starts.
    let missing = client.call(
        "env.diff",
        json!({"env": "dev", "from": older, "to": "c99"}),
    );
    assert_eq!(missing["error"]["code"], "SYSEMBLE_NOT_FOUND", "{missing}");
}
