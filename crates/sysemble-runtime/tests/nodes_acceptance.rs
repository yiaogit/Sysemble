//! Nodes and provenance through the socket (contract L12): milestones, the
//! repository state recorded with a node, starting a workspace from a node,
//! archiving instead of removing, the tree and the summary. The helper and
//! the guest are the same fakes the checkpoint tests use.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::exec::ExecError;
use sysemble_runtime::supervisor::{BudgetLimits, REPO_DIRTY_SCRIPT, REPO_DIRTY_TIMEOUT};

const COMMIT_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const COMMIT_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn up(client: &Client, fixture: &Fixture, name: &str) {
    let waited = client.up(name, &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
}

fn up_from(client: &Client, name: &str, from: &str, extra: Value) -> Value {
    let mut params = json!({"name": name, "from": from});
    if let Value::Object(extra) = extra {
        for (key, value) in extra {
            params[key] = value;
        }
    }
    let started = client.call("env.up", params);
    let job = started["result"]["job"]
        .as_str()
        .unwrap_or_else(|| panic!("env.up --from did not start a job: {started}"))
        .to_string();
    let waited = client.wait_job(&job, 20);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    waited
}

fn ok(frame: &Value) -> &Value {
    assert!(frame.get("result").is_some(), "expected a result: {frame}");
    &frame["result"]
}

fn checkpoint(client: &Client, env: &str, extra: Value) -> Value {
    let mut params = json!({"env": env});
    if let Value::Object(extra) = extra {
        for (key, value) in extra {
            params[key] = value;
        }
    }
    client.call("env.checkpoint", params)
}

fn workspace_dir(fixture: &Fixture, name: &str) -> PathBuf {
    fixture.home.path().join("workspaces").join(name)
}

fn meta(fixture: &Fixture, name: &str, checkpoint: &str) -> Value {
    let path = workspace_dir(fixture, name)
        .join("checkpoints")
        .join(checkpoint)
        .join("meta.json");
    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap()
}

fn record(fixture: &Fixture, name: &str) -> Value {
    serde_json::from_slice(&fs::read(workspace_dir(fixture, name).join("workspace.json")).unwrap())
        .unwrap()
}

fn git_head(repo: &Path, text: &str) {
    fs::create_dir_all(repo.join(".git/refs/heads")).unwrap();
    fs::write(repo.join(".git/HEAD"), text).unwrap();
}

fn listed(client: &Client, all: bool) -> Vec<(String, String)> {
    let frame = client.call("env.list", json!({"all": all}));
    ok(&frame)["envs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|env| {
            (
                env["name"].as_str().unwrap().to_string(),
                env["state"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// A directory under `evidence/` with this manifest. Not evidence until it
/// is registered.
fn evidence(fixture: &Fixture, id: &str, text: &str) {
    let dir = fixture.home.path().join("evidence").join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("manifest.json"), text).unwrap();
}

/// Register `id` in the operation log the way a verdict does when it seals
/// its evidence.
fn register(runtime: &sysemble_runtime::RuntimeHandle, id: &str) {
    use sysemble_runtime::oplog::OplogEntry;
    runtime
        .runtime()
        .oplog()
        .append(OplogEntry {
            session: "system".to_string(),
            actor: sysemble_api::Actor::System,
            method: sysemble_api::EVIDENCE_SEAL_METHOD.to_string(),
            target: id.to_string(),
            params_sha256: "0".repeat(64),
            summary: "verdict=fail workspace=dev".to_string(),
            result: "ok".to_string(),
            duration_ms: 0,
            job: Some("j0123456789".to_string()),
        })
        .unwrap();
}

// ---------------------------------------------------------------------------
// milestones
// ---------------------------------------------------------------------------

#[test]
fn a_stage_makes_a_milestone_and_the_listing_says_so() {
    let fixture = Fixture::new("nd-milestone");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");

    let plain = checkpoint(&client, "dev", json!({"label": "before"}));
    assert_eq!(ok(&plain)["checkpoint"], "c1");
    assert_eq!(ok(&plain)["kind"], "manual");
    assert_eq!(ok(&plain)["stage"], Value::Null);

    let milestone = checkpoint(&client, "dev", json!({"stage": "kernel"}));
    assert_eq!(ok(&milestone)["checkpoint"], "c2");
    assert_eq!(ok(&milestone)["kind"], "milestone");
    assert_eq!(ok(&milestone)["stage"], "kernel");
    assert_eq!(ok(&milestone)["parent"], "c1");

    // On disk, in the form design 0006 gives.
    let written = meta(&fixture, "dev", "c2");
    assert_eq!(written["kind"], "milestone");
    assert_eq!(written["stage"], "kernel");
    assert!(written["repo"].is_object(), "{written}");
    assert!(written["oplog_seq"].is_u64(), "{written}");
    let first = meta(&fixture, "dev", "c1");
    assert_eq!(first["kind"], "manual");
    assert!(first.get("stage").is_none(), "{first}");
    // The log stood further on when the second one was made.
    assert!(written["oplog_seq"].as_u64() > first["oplog_seq"].as_u64());

    let list = client.call("env.checkpoints", json!({"env": "dev"}));
    let rows = ok(&list)["checkpoints"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["kind"], "manual");
    assert_eq!(rows[1]["kind"], "milestone");
    assert_eq!(rows[1]["stage"], "kernel");
    assert_eq!(rows[1]["head"], true);
    for row in rows {
        for key in ["kind", "stage", "repo_commit", "repo_dirty"] {
            assert!(row.get(key).is_some(), "{key} missing in {row}");
        }
    }
}

#[test]
fn a_stage_name_follows_the_workspace_name_rule() {
    let fixture = Fixture::new("nd-stage-name");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    for bad in ["Kernel", "6-kernel", "kernel 6", "", "k_1"] {
        let frame = checkpoint(&client, "dev", json!({"stage": bad}));
        assert_eq!(
            error_code(&frame),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{bad:?}: {frame}"
        );
    }
    // Nothing was made by the refused requests.
    let list = client.call("env.checkpoints", json!({"env": "dev"}));
    assert_eq!(ok(&list)["checkpoints"].as_array().unwrap().len(), 0);
}

#[test]
fn a_checkpoint_from_before_m2_reads_as_manual() {
    let fixture = Fixture::new("nd-old-meta");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );
    // Strip the fields M2 added, as an M1 runtime would have written it.
    let path = workspace_dir(&fixture, "dev").join("checkpoints/c1/meta.json");
    let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for key in ["kind", "stage", "repo", "oplog_seq"] {
        old.as_object_mut().unwrap().remove(key);
    }
    fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();

    let list = client.call("env.checkpoints", json!({"env": "dev"}));
    let row = &ok(&list)["checkpoints"][0];
    assert_eq!(row["kind"], "manual");
    assert_eq!(row["stage"], Value::Null);
    assert_eq!(row["repo_commit"], Value::Null);
    assert_eq!(row["repo_dirty"], Value::Null);
    let tree = client.call("env.tree", json!({"env": "dev"}));
    assert_eq!(ok(&tree)["nodes"][0]["kind"], "manual");
}

// ---------------------------------------------------------------------------
// the repository state recorded with a node
// ---------------------------------------------------------------------------

#[test]
fn the_commit_is_read_from_the_shared_directory_and_changes_are_asked_inside() {
    let fixture = Fixture::new("nd-repo");
    let scripted = Arc::new(ScriptedExecutor::new());
    let mut config = fixture.config();
    config.executor = scripted.clone();
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    git_head(&fixture.repo, "ref: refs/heads/main\n");
    fs::write(
        fixture.repo.join(".git/refs/heads/main"),
        format!("{COMMIT_A}\n"),
    )
    .unwrap();
    up(&client, &fixture, "dev");

    // Changes: the command printed something and ended with 0.
    scripted.answer_capture(0, " M src/main.rs\n");
    let dirty = checkpoint(&client, "dev", json!({}));
    assert_eq!(ok(&dirty)["repo_commit"], COMMIT_A);
    assert_eq!(ok(&dirty)["repo_dirty"], true);

    // No changes: nothing printed, ended with 0.
    scripted.answer_capture(0, "");
    let clean = checkpoint(&client, "dev", json!({}));
    assert_eq!(ok(&clean)["repo_dirty"], false);

    // Any other ending is "not known", output or not; so is a time-out.
    scripted.answer_capture(97, "");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["repo_dirty"],
        Value::Null
    );
    scripted.answer_capture(128, "fatal: not a git repository\n");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["repo_dirty"],
        Value::Null
    );
    scripted.fail_capture(ExecError::Timeout);
    let timed_out = checkpoint(&client, "dev", json!({}));
    assert_eq!(ok(&timed_out)["repo_dirty"], Value::Null);
    // The checkpoint is made all the same, and the commit is still known.
    assert_eq!(ok(&timed_out)["checkpoint"], "c5");
    assert_eq!(ok(&timed_out)["repo_commit"], COMMIT_A);

    // What was asked: the contract's script, word for word, under `sh`, with
    // the contract's time limit.
    let requests = scripted.capture_requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 5);
    for request in &requests {
        assert_eq!(request.argv, ["sh", "-c", REPO_DIRTY_SCRIPT]);
        assert_eq!(request.timeout, Some(REPO_DIRTY_TIMEOUT));
    }
    assert_eq!(REPO_DIRTY_TIMEOUT, Duration::from_secs(2));
    assert_eq!(
        REPO_DIRTY_SCRIPT,
        "[ -d /work/.git ] && [ ! -L /work/.git ] || exit 97\n\
         GIT_OPTIONAL_LOCKS=0 exec git -c 'safe.directory=*' --git-dir=/work/.git \
         --work-tree=/work status --porcelain --untracked-files=normal \
         --ignore-submodules=none\n"
    );

    // The record on disk and the listing agree with the receipts.
    assert_eq!(
        meta(&fixture, "dev", "c1")["repo"],
        json!({"commit": COMMIT_A, "dirty": true})
    );
    assert_eq!(
        meta(&fixture, "dev", "c2")["repo"],
        json!({"commit": COMMIT_A, "dirty": false})
    );
    assert_eq!(
        meta(&fixture, "dev", "c3")["repo"],
        json!({"commit": COMMIT_A, "dirty": null})
    );

    // A stopped workspace is not asked at all.
    ok(&client.call("env.down", json!({"env": "dev"})));
    scripted.answer_capture(0, " M left-over-answer\n");
    let stopped = checkpoint(&client, "dev", json!({}));
    assert_eq!(ok(&stopped)["repo_commit"], COMMIT_A);
    assert_eq!(ok(&stopped)["repo_dirty"], Value::Null);
    assert_eq!(scripted.capture_requests.lock().unwrap().len(), 5);
}

#[test]
fn without_a_repository_nothing_is_recorded_and_nothing_is_asked() {
    let fixture = Fixture::new("nd-norepo");
    let scripted = Arc::new(ScriptedExecutor::new());
    let mut config = fixture.config();
    config.executor = scripted.clone();
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    // A repository is there, but the workspace does not mount it.
    git_head(&fixture.repo, &format!("{COMMIT_A}\n"));
    let waited = client.up("dev", &fixture.repo, json!({"repo_mode": "none"}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let made = checkpoint(&client, "dev", json!({}));
    assert_eq!(ok(&made)["repo_commit"], Value::Null);
    assert_eq!(ok(&made)["repo_dirty"], Value::Null);
    assert!(scripted.capture_requests.lock().unwrap().is_empty());
}

#[test]
fn a_directory_that_is_not_a_repository_gives_no_commit() {
    let fixture = Fixture::new("nd-notgit");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    // The local executor really runs the script; there is no /work/.git on
    // the test machine, so the answer is "not known", not an error.
    let made = checkpoint(&client, "dev", json!({}));
    assert_eq!(ok(&made)["checkpoint"], "c1");
    assert_eq!(ok(&made)["repo_commit"], Value::Null);
    assert_eq!(ok(&made)["repo_dirty"], Value::Null);
}

#[test]
fn restore_reports_the_recorded_commit_and_says_the_repository_did_not_move() {
    let fixture = Fixture::new("nd-restore");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    git_head(&fixture.repo, &format!("{COMMIT_A}\n"));
    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["repo_commit"],
        COMMIT_A
    );
    // The repository moves on.
    git_head(&fixture.repo, &format!("{COMMIT_B}\n"));
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["repo_commit"],
        COMMIT_B
    );

    let restored = client.call("env.restore", json!({"env": "dev", "checkpoint": "c1"}));
    let body = ok(&restored);
    assert_eq!(body["checkpoint"], "c1");
    assert_eq!(body["repo_commit"], COMMIT_A);
    assert_eq!(body["repo_dirty"], Value::Null);
    assert_eq!(body["repo_note"], sysemble_api::RESTORE_REPO_NOTE);
    // The repository itself was not touched.
    assert_eq!(
        fs::read_to_string(fixture.repo.join(".git/HEAD")).unwrap(),
        format!("{COMMIT_B}\n")
    );
}

// ---------------------------------------------------------------------------
// env.up --from
// ---------------------------------------------------------------------------

#[test]
fn up_from_reports_the_first_problem_in_the_contract_order() {
    let fixture = Fixture::new("nd-from-errors");
    let mut config = fixture.config();
    // Room for exactly one workspace, so a second one is over budget.
    config.limits = BudgetLimits {
        max_count: 1,
        max_memory_mb: 100_000,
    };
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );

    let call = |params: Value| client.call("env.up", params);
    // 1. The request itself — even when the name is also taken, the source
    //    is also missing and the budget is also exceeded.
    for params in [
        json!({"name": "dev", "from": "nope"}),
        json!({"name": "dev", "from": "nope:c9", "file": "env.yaml"}),
        json!({"from": "nope:c9"}),
    ] {
        let frame = call(params.clone());
        assert_eq!(
            error_code(&frame),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{params}: {frame}"
        );
    }
    // 2. The name is taken — before the missing source and the budget.
    let taken = call(json!({"name": "dev", "from": "nope:c9"}));
    assert_eq!(error_code(&taken), "SYSEMBLE_INVALID_ARGUMENT", "{taken}");
    assert!(error_message(&taken).contains("taken"), "{taken}");
    // 3. The source does not exist — before the budget.
    let no_workspace = call(json!({"name": "exp", "from": "nope:c1"}));
    assert_eq!(
        error_code(&no_workspace),
        "SYSEMBLE_NOT_FOUND",
        "{no_workspace}"
    );
    let no_checkpoint = call(json!({"name": "exp", "from": "dev:c9"}));
    assert_eq!(
        error_code(&no_checkpoint),
        "SYSEMBLE_NOT_FOUND",
        "{no_checkpoint}"
    );
    // 4. Everything is right except the budget.
    let over = call(json!({"name": "exp", "from": "dev:c1"}));
    assert_eq!(error_code(&over), "SYSEMBLE_BUDGET_EXCEEDED", "{over}");
    // Nothing was left behind by any of them.
    assert_eq!(
        listed(&client, true),
        [("dev".to_string(), "ready".to_string())]
    );
    assert!(!workspace_dir(&fixture, "exp").exists());
}

#[test]
fn up_from_clones_the_checkpoint_and_takes_the_source_configuration() {
    let fixture = Fixture::new("nd-from");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let waited = client.up("dev", &fixture.repo, json!({"cpus": 2, "memory_mb": 3072}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    fs::write(
        workspace_dir(&fixture, "dev").join("vm-disk.img"),
        b"state at c1",
    )
    .unwrap();
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({"stage": "rootfs"})))["checkpoint"],
        "c1"
    );
    // The source moves on after the checkpoint.
    fs::write(
        workspace_dir(&fixture, "dev").join("vm-disk.img"),
        b"later state",
    )
    .unwrap();

    up_from(&client, "exp", "dev:c1", json!({}));
    // The new disk is the checkpoint, not the base image and not the
    // source's current disk.
    assert_eq!(
        fs::read(workspace_dir(&fixture, "exp").join("vm-disk.img")).unwrap(),
        b"state at c1"
    );
    let exp = record(&fixture, "exp");
    assert_eq!(
        exp["origin"],
        json!({"workspace": "dev", "checkpoint": "c1"})
    );
    assert_eq!(exp["cpus"], 2);
    assert_eq!(exp["memory_mb"], 3072);
    assert_eq!(exp["repo"]["host"], record(&fixture, "dev")["repo"]["host"]);
    assert_eq!(exp["head"], Value::Null);
    // The source has no origin and says nothing about one.
    assert!(record(&fixture, "dev").get("origin").is_none());

    // Given parameters win over the source's.
    let other_repo = fixture.home.path().join("other-repo");
    fs::create_dir_all(&other_repo).unwrap();
    up_from(
        &client,
        "small",
        "dev:c1",
        json!({"cpus": 1, "memory_mb": 2048, "network": "off", "repo": other_repo.display().to_string(), "repo_mode": "ro"}),
    );
    let small = record(&fixture, "small");
    assert_eq!(small["cpus"], 1);
    assert_eq!(small["memory_mb"], 2048);
    assert_eq!(small["network"], "off");
    assert_eq!(small["repo"]["mode"], "ro");
    assert_eq!(small["repo"]["host"], other_repo.display().to_string());

    // Starting it again keeps where it came from and does not clone again.
    ok(&client.call("env.down", json!({"env": "exp"})));
    fs::write(
        workspace_dir(&fixture, "exp").join("vm-disk.img"),
        b"exp moved on",
    )
    .unwrap();
    let again = client.up("exp", &fixture.repo, json!({"cpus": 2, "memory_mb": 3072}));
    assert_eq!(again["result"]["state"], "succeeded", "{again}");
    assert_eq!(
        fs::read(workspace_dir(&fixture, "exp").join("vm-disk.img")).unwrap(),
        b"exp moved on"
    );
    assert_eq!(
        record(&fixture, "exp")["origin"],
        json!({"workspace": "dev", "checkpoint": "c1"})
    );

    // The tree: exp and small hang under dev:c1; both stand on it.
    assert_eq!(
        ok(&checkpoint(&client, "exp", json!({})))["checkpoint"],
        "c1"
    );
    let tree = client.call("env.tree", json!({"env": "small"}));
    let body = ok(&tree);
    assert_eq!(body["env"], "small");
    let nodes = body["nodes"].as_array().unwrap();
    let ids: Vec<&str> = nodes
        .iter()
        .map(|node| node["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["dev:c1", "exp:c1"]);
    assert_eq!(nodes[0]["parent"], Value::Null);
    assert_eq!(nodes[0]["kind"], "milestone");
    assert_eq!(nodes[0]["stage"], "rootfs");
    assert_eq!(nodes[0]["current_of"], json!(["dev", "small"]));
    assert_eq!(nodes[1]["parent"], "dev:c1");
    assert_eq!(nodes[1]["current_of"], json!(["exp"]));
    let workspaces = body["workspaces"].as_array().unwrap();
    let names: Vec<&str> = workspaces
        .iter()
        .map(|w| w["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["dev", "exp", "small"]);
    assert_eq!(workspaces[2]["origin"], "dev:c1");
    assert_eq!(workspaces[2]["position"], "dev:c1");
    // Asked from any member, the nodes are the same.
    let from_dev = client.call("env.tree", json!({"env": "dev"}));
    assert_eq!(ok(&from_dev)["nodes"], body["nodes"]);
    // A workspace that does not exist has no tree.
    let none = client.call("env.tree", json!({"env": "nope"}));
    assert_eq!(error_code(&none), "SYSEMBLE_NOT_FOUND", "{none}");
}

#[test]
fn a_workspace_from_a_node_never_gets_a_disk_from_the_base_image() {
    let fixture = Fixture::new("nd-from-retry");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    fs::write(
        workspace_dir(&fixture, "dev").join("vm-disk.img"),
        b"state at c1",
    )
    .unwrap();
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );
    up_from(&client, "exp", "dev:c1", json!({}));
    // As after a first start that failed before the disk was there: the
    // record names its origin, the disk is missing.
    ok(&client.call("env.down", json!({"env": "exp"})));
    fs::remove_file(workspace_dir(&fixture, "exp").join("vm-disk.img")).unwrap();
    let again = client.up("exp", &fixture.repo, json!({}));
    assert_eq!(again["result"]["state"], "succeeded", "{again}");
    // Cloned from the origin again — not made new by the helper, which
    // would have left an empty file here.
    assert_eq!(
        fs::read(workspace_dir(&fixture, "exp").join("vm-disk.img")).unwrap(),
        b"state at c1"
    );

    // If the origin is gone by then, starting fails instead of quietly
    // using a fresh disk.
    ok(&client.call("env.down", json!({"env": "exp"})));
    fs::remove_file(workspace_dir(&fixture, "exp").join("vm-disk.img")).unwrap();
    fs::remove_dir_all(workspace_dir(&fixture, "dev").join("checkpoints/c1")).unwrap();
    let failed = client.up("exp", &fixture.repo, json!({}));
    assert_eq!(failed["result"]["state"], "failed", "{failed}");
    assert_eq!(
        failed["result"]["error"]["code"], "SYSEMBLE_NOT_FOUND",
        "{failed}"
    );
    assert!(!workspace_dir(&fixture, "exp").join("vm-disk.img").exists());
}

#[test]
fn a_stopped_workspace_serves_as_a_source() {
    let fixture = Fixture::new("nd-from-stopped");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    fs::write(
        workspace_dir(&fixture, "dev").join("vm-disk.img"),
        b"state at c1",
    )
    .unwrap();
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );
    ok(&client.call("env.down", json!({"env": "dev"})));
    up_from(&client, "exp", "dev:c1", json!({}));
    assert_eq!(
        fs::read(workspace_dir(&fixture, "exp").join("vm-disk.img")).unwrap(),
        b"state at c1"
    );
    // The source is still stopped; using it as a source did not start it.
    assert_eq!(
        listed(&client, false),
        [
            ("dev".to_string(), "stopped".to_string()),
            ("exp".to_string(), "ready".to_string())
        ]
    );
}

#[test]
fn while_a_start_from_a_node_is_pending_the_name_is_taken_and_the_source_is_held() {
    let fixture = Fixture::new("nd-from-pending");
    let mut config = fixture.config();
    // Every start waits this long before it does anything, with its
    // reservations already taken: time to send other requests in between.
    config.up_test_pause = Some(Duration::from_millis(1500));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );

    let first = client.call("env.up", json!({"name": "exp", "from": "dev:c1"}));
    let job = ok(&first)["job"].as_str().unwrap().to_string();
    // The same name again, while the first is still on its way.
    let second = client.call("env.up", json!({"name": "exp", "from": "dev:c1"}));
    assert_eq!(error_code(&second), "SYSEMBLE_INVALID_ARGUMENT", "{second}");
    assert!(error_message(&second).contains("taken"), "{second}");
    // The source cannot be removed from under it, nor changed.
    let rm = client.call("env.rm", json!({"env": "dev"}));
    assert_eq!(error_code(&rm), "SYSEMBLE_BUSY", "{rm}");
    assert!(workspace_dir(&fixture, "dev")
        .join("checkpoints/c1/disk.img")
        .is_file());
    let restore = client.call("env.restore", json!({"env": "dev", "checkpoint": "c1"}));
    assert_eq!(error_code(&restore), "SYSEMBLE_BUSY", "{restore}");

    let waited = client.wait_job(&job, 20);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    // Now that the new workspace exists, removing the source archives it.
    let rm = client.call("env.rm", json!({"env": "dev"}));
    assert_eq!(ok(&rm)["archived"], true, "{rm}");
    assert_eq!(
        record(&fixture, "exp")["origin"],
        json!({"workspace": "dev", "checkpoint": "c1"})
    );
}

/// The source is free again once a start from it is over, however it ended.
/// "Free" is checked with a request that needs the source for itself alone:
/// stopping it. The job's record can say "over" a moment before the thread
/// that ran it has let go, so the check allows a few seconds; a hold that
/// leaked would never go away.
fn assert_source_becomes_free(client: &Client, fixture: &Fixture) {
    let mut last = Value::Null;
    let free = wait_until(Duration::from_secs(10), || {
        last = client.call("env.down", json!({"env": "dev"}));
        last.get("result").is_some()
    });
    assert!(free, "the source stayed held: {last}");
    assert_eq!(last["result"]["state"], "stopped", "{last}");
    assert!(workspace_dir(fixture, "dev")
        .join("checkpoints/c1/disk.img")
        .is_file());
}

#[test]
fn the_source_is_released_when_the_start_fails() {
    let fixture = Fixture::new("nd-hold-fail");
    let mut config = fixture.config();
    config.up_test_pause = Some(Duration::from_millis(1200));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c2"
    );
    let started = client.call("env.up", json!({"name": "exp", "from": "dev:c2"}));
    let job = ok(&started)["job"].as_str().unwrap().to_string();
    // While the start waits, the checkpoint it wants disappears (as only
    // something outside the runtime could make it): the clone must fail.
    fs::remove_dir_all(workspace_dir(&fixture, "dev").join("checkpoints/c2")).unwrap();
    let waited = client.wait_job(&job, 20);
    assert_eq!(waited["result"]["state"], "failed", "{waited}");
    assert_eq!(
        waited["result"]["error"]["code"], "SYSEMBLE_NOT_FOUND",
        "{waited}"
    );
    assert_source_becomes_free(&client, &fixture);
}

#[test]
fn the_source_is_released_when_the_start_is_cancelled() {
    let fixture = Fixture::new("nd-hold-cancel");
    let mut config = fixture.config();
    config.up_test_pause = Some(Duration::from_millis(1200));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );
    let started = client.call("env.up", json!({"name": "exp", "from": "dev:c1"}));
    let job = ok(&started)["job"].as_str().unwrap().to_string();
    let cancelled = client.call("job.cancel", json!({"job": job}));
    assert!(cancelled.get("result").is_some(), "{cancelled}");
    let waited = client.wait_job(&job, 20);
    assert_ne!(waited["result"]["state"], "running", "{waited}");
    assert_ne!(waited["result"]["state"], "queued", "{waited}");
    assert_source_becomes_free(&client, &fixture);
}

#[test]
fn the_source_is_released_when_the_start_panics() {
    let fixture = Fixture::new("nd-hold-panic");
    {
        let runtime = fixture.start();
        let client = Client::new(runtime.socket_path());
        up(&client, &fixture, "dev");
        assert_eq!(
            ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
            "c1"
        );
        runtime.shutdown();
    }
    // A runtime whose every start panics before it does anything.
    let mut config = fixture.config();
    config.up_test_panic_before_record = true;
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let started = client.call("env.up", json!({"name": "exp", "from": "dev:c1"}));
    assert!(started.get("result").is_some(), "{started}");
    // The source is not left held by the start that blew up. It is stopped
    // here (the first runtime was shut down), so "free" is: it can be
    // removed. (A job whose thread panicked is not reported as finished —
    // that is how M1 leaves it — so the job is not waited for.)
    let mut last = Value::Null;
    let free = wait_until(Duration::from_secs(10), || {
        last = client.call("env.rm", json!({"env": "dev"}));
        last.get("result").is_some()
    });
    assert!(free, "the source stayed held after the panic: {last}");
    assert_eq!(last["result"]["removed"], true, "{last}");
}

#[test]
fn the_source_is_free_while_the_new_workspace_is_still_starting() {
    // The hold ends when the new disk is in place, not when the new
    // workspace has finished starting.
    let fixture = Fixture::new("nd-hold-early");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );
    // The next machine started on this repository takes six seconds to come
    // up (the one already running is not affected).
    fs::write(fixture.repo.join("fake-mode"), "slow").unwrap();
    fs::write(fixture.repo.join("fake-slow-seconds"), "6").unwrap();
    let started = client.call("env.up", json!({"name": "exp", "from": "dev:c1"}));
    let job = ok(&started)["job"].as_str().unwrap().to_string();
    // Stopping the source needs it alone. It goes through as soon as the
    // clone is done...
    let mut last = Value::Null;
    let free = wait_until(Duration::from_secs(3), || {
        last = client.call("env.down", json!({"env": "dev"}));
        last.get("result").is_some()
    });
    assert!(
        free,
        "the source was held while the new one started: {last}"
    );
    // ...which is while the new workspace is still on its way up.
    let status = client.call("job.status", json!({"job": job}));
    assert_eq!(ok(&status)["state"], "running", "{status}");
    let waited = client.wait_job(&job, 30);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let states = listed(&client, false);
    assert!(
        states.contains(&("exp".to_string(), "ready".to_string())),
        "{states:?}"
    );
    assert!(
        states.contains(&("dev".to_string(), "stopped".to_string())),
        "{states:?}"
    );
}

#[test]
fn commands_running_in_the_source_do_not_refuse_a_start_from_it() {
    // The hold counts as one ordinary command in the source, once.
    let fixture = Fixture::new("nd-hold-once");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );
    // Seven commands that take a while, each holding the source as a
    // shared user: one below the limit of eight.
    let socket = runtime.socket_path().to_path_buf();
    let mut sleepers = Vec::new();
    for _ in 0..7 {
        let socket = socket.clone();
        sleepers.push(std::thread::spawn(move || {
            Client::new(&socket).call("env.exec", json!({"env": "dev", "argv": ["sleep", "3"]}))
        }));
    }
    std::thread::sleep(Duration::from_millis(600));
    // The start takes the eighth place once — not twice.
    up_from(&client, "exp", "dev:c1", json!({}));
    for sleeper in sleepers {
        let frame = sleeper.join().unwrap();
        assert_eq!(ok(&frame)["exit_code"], 0, "{frame}");
    }
}

#[test]
fn a_source_that_is_busy_refuses_to_be_a_source_for_now() {
    let fixture = Fixture::new("nd-from-busy");
    let mut config = fixture.config();
    config.up_test_pause = Some(Duration::from_millis(1500));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );
    ok(&client.call("env.down", json!({"env": "dev"})));
    // Starting `dev` again holds it exclusively for the length of the pause.
    let restart = client.call(
        "env.up",
        json!({"name": "dev", "repo": fixture.repo.display().to_string()}),
    );
    let job = ok(&restart)["job"].as_str().unwrap().to_string();
    let busy = client.call("env.up", json!({"name": "exp", "from": "dev:c1"}));
    assert_eq!(error_code(&busy), "SYSEMBLE_BUSY", "{busy}");
    assert!(!workspace_dir(&fixture, "exp").exists());
    let waited = client.wait_job(&job, 20);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    // Afterwards it works.
    up_from(&client, "exp", "dev:c1", json!({}));
}

#[test]
fn a_source_without_a_repository_gives_a_workspace_without_one() {
    let fixture = Fixture::new("nd-from-norepo");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let waited = client.up("dev", &fixture.repo, json!({"repo_mode": "none"}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );
    up_from(&client, "exp", "dev:c1", json!({}));
    assert_eq!(record(&fixture, "exp")["repo"]["mode"], "none");
    // Asking for a mounted repository without saying which is refused.
    let frame = client.call(
        "env.up",
        json!({"name": "exp2", "from": "dev:c1", "repo_mode": "rw"}),
    );
    assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
    // Naming one is enough; it is then mounted read-write.
    up_from(
        &client,
        "exp3",
        "dev:c1",
        json!({"repo": fixture.repo.display().to_string()}),
    );
    assert_eq!(record(&fixture, "exp3")["repo"]["mode"], "rw");
}

// ---------------------------------------------------------------------------
// env.rm: remove or archive
// ---------------------------------------------------------------------------

#[test]
fn a_workspace_that_is_an_origin_is_archived_until_nothing_refers_to_it() {
    let fixture = Fixture::new("nd-archive");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c1"
    );
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({"stage": "kernel"})))["checkpoint"],
        "c2"
    );
    up_from(&client, "exp", "dev:c2", json!({}));

    let removed = client.call("env.rm", json!({"env": "dev"}));
    assert_eq!(
        ok(&removed),
        &json!({"env": "dev", "removed": false, "archived": true, "kept_checkpoints": ["c1", "c2"]})
    );
    // Only the record, the ownership and the checkpoints are left.
    let mut left: Vec<String> = fs::read_dir(workspace_dir(&fixture, "dev"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, ["checkpoints", "ownership.json", "workspace.json"]);
    assert!(workspace_dir(&fixture, "dev")
        .join("checkpoints/c1/disk.img")
        .is_file());
    assert!(workspace_dir(&fixture, "dev")
        .join("checkpoints/c2/meta.json")
        .is_file());
    assert_eq!(record(&fixture, "dev")["state"], "archived");

    // Listed only on request.
    assert_eq!(
        listed(&client, false),
        [("exp".to_string(), "ready".to_string())]
    );
    assert_eq!(
        listed(&client, true),
        [
            ("dev".to_string(), "archived".to_string()),
            ("exp".to_string(), "ready".to_string())
        ]
    );
    // The read-only methods answer as before.
    let status = client.call("env.status", json!({"env": "dev"}));
    assert_eq!(ok(&status)["state"], "archived");
    let checkpoints = client.call("env.checkpoints", json!({"env": "dev"}));
    assert_eq!(ok(&checkpoints)["checkpoints"].as_array().unwrap().len(), 2);
    let tree = client.call("env.tree", json!({"env": "dev"}));
    assert_eq!(ok(&tree)["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(ok(&tree)["workspaces"][0]["state"], "archived");
    // It is no longer "this session's only workspace": that is exp now.
    let implicit = client.call("env.status", json!({}));
    assert_eq!(ok(&implicit)["name"], "exp");

    // Everything that would change it is refused, and so is starting it.
    for (method, params) in [
        ("env.checkpoint", json!({"env": "dev"})),
        ("env.restore", json!({"env": "dev", "checkpoint": "c1"})),
        ("env.reset", json!({"env": "dev"})),
        ("env.down", json!({"env": "dev"})),
        ("env.exec", json!({"env": "dev", "argv": ["true"]})),
        (
            "env.run",
            json!({"env": "dev", "script": "#@step one\ntrue\n"}),
        ),
        ("env.inspect", json!({"env": "dev"})),
        ("env.diff", json!({"env": "dev"})),
        ("env.takeover", json!({"env": "dev"})),
        ("env.handback", json!({"env": "dev"})),
        (
            "env.up",
            json!({"name": "dev", "repo": fixture.repo.display().to_string()}),
        ),
    ] {
        let frame = client.call(method, params);
        assert_eq!(
            error_code(&frame),
            "SYSEMBLE_PROTECTED",
            "{method}: {frame}"
        );
        // Not something to retry: the command line waits and retries on
        // "not ready", which is why that code is not used here.
        assert_eq!(frame["error"]["retryable"], false, "{method}: {frame}");
        assert!(
            frame["error"]["message"].to_string().contains("archived"),
            "{method}: {frame}"
        );
        assert!(
            frame["error"]["next"].to_string().contains("--from dev:"),
            "{method}: {frame}"
        );
    }
    // Its name stays taken for --from as well.
    let taken = client.call("env.up", json!({"name": "dev", "from": "dev:c1"}));
    assert_eq!(error_code(&taken), "SYSEMBLE_INVALID_ARGUMENT", "{taken}");
    // It still serves as a source.
    up_from(&client, "exp2", "dev:c1", json!({}));

    // Removing it again changes nothing while it is still referred to.
    let again = client.call("env.rm", json!({"env": "dev"}));
    assert_eq!(ok(&again)["archived"], true);
    assert_eq!(ok(&again)["kept_checkpoints"], json!(["c1", "c2"]));
    assert!(workspace_dir(&fixture, "dev")
        .join("checkpoints/c2/disk.img")
        .is_file());

    // The workspaces started from it have nothing referring to them.
    for name in ["exp", "exp2"] {
        let frame = client.call("env.rm", json!({"env": name}));
        assert_eq!(
            ok(&frame),
            &json!({"env": name, "removed": true, "archived": false, "kept_checkpoints": []})
        );
        assert!(!workspace_dir(&fixture, name).exists());
    }
    // Now nothing refers to dev: removing it once more removes it for good.
    let gone = client.call("env.rm", json!({"env": "dev"}));
    assert_eq!(ok(&gone)["removed"], true);
    assert!(!workspace_dir(&fixture, "dev").exists());
    assert!(listed(&client, true).is_empty());
    // And the name is free again.
    up(&client, &fixture, "dev");
}

#[test]
fn evidence_keeps_a_workspace_and_unreadable_evidence_keeps_it_too() {
    let fixture = Fixture::new("nd-evidence");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    for name in ["dev", "other", "plain"] {
        up(&client, &fixture, name);
        assert_eq!(
            ok(&checkpoint(&client, name, json!({})))["checkpoint"],
            "c1"
        );
    }
    // A workspace without checkpoints, for the last part.
    up(&client, &fixture, "bare");
    evidence(
        &fixture,
        "e1",
        r#"{"id":"e1","verdict":"fail","origin":{"workspace":"dev","checkpoint":"c1","stage":null}}"#,
    );
    // A directory nobody registered is not evidence: the tree shows nothing.
    let tree = client.call("env.tree", json!({"env": "dev"}));
    assert_eq!(ok(&tree)["nodes"][0]["evidence"], json!([]));
    register(&runtime, "e1");
    // Registered, the tree shows the verdict on the node.
    let tree = client.call("env.tree", json!({"env": "dev"}));
    assert_eq!(
        ok(&tree)["nodes"][0]["evidence"],
        json!([{"id": "e1", "verdict": "fail"}])
    );
    // Something that only looks like evidence for `plain` keeps nothing.
    evidence(
        &fixture,
        "e5",
        r#"{"id":"e5","verdict":"pass","origin":{"workspace":"plain","checkpoint":"c1","stage":null}}"#,
    );

    let dev = client.call("env.rm", json!({"env": "dev"}));
    assert_eq!(ok(&dev)["archived"], true, "{dev}");
    // Nothing refers to `plain`.
    let plain = client.call("env.rm", json!({"env": "plain"}));
    assert_eq!(ok(&plain)["removed"], true, "{plain}");

    // A manifest that cannot be read: what it refers to is not known, so a
    // workspace with checkpoints is kept rather than removed.
    evidence(&fixture, "e2", "{ damaged");
    register(&runtime, "e2");
    let other = client.call("env.rm", json!({"env": "other"}));
    assert_eq!(ok(&other)["archived"], true, "{other}");
    assert_eq!(ok(&other)["kept_checkpoints"], json!(["c1"]));
    // One without checkpoints has nothing a verdict could rest on.
    let bare = client.call("env.rm", json!({"env": "bare"}));
    assert_eq!(ok(&bare)["removed"], true, "{bare}");
}

#[test]
fn an_archived_workspace_survives_a_restart_as_archived() {
    let fixture = Fixture::new("nd-restart");
    {
        let runtime = fixture.start();
        let client = Client::new(runtime.socket_path());
        up(&client, &fixture, "dev");
        assert_eq!(
            ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
            "c1"
        );
        up_from(&client, "exp", "dev:c1", json!({}));
        assert_eq!(
            ok(&client.call("env.rm", json!({"env": "dev"})))["archived"],
            true
        );
        runtime.shutdown();
    }
    // Shutting down stops what runs; it must not turn `archived` into
    // `stopped`.
    assert_eq!(record(&fixture, "dev")["state"], "archived");
    let runtime = fixture.start_with(fixture.config(), true, true, None);
    let client = Client::new(runtime.socket_path());
    assert!(
        wait_until(Duration::from_secs(20), || {
            client.call("hello", json!({}))["result"]["ready"] == true
        }),
        "the runtime did not finish its recovery"
    );
    assert_eq!(
        listed(&client, true),
        [
            ("dev".to_string(), "archived".to_string()),
            ("exp".to_string(), "stopped".to_string())
        ]
    );
    assert_eq!(record(&fixture, "dev")["state"], "archived");
    // env.finish leaves it alone and does not report it.
    let finished = client.call("env.finish", json!({}));
    let outcomes = ok(&finished)["outcomes"].as_array().unwrap();
    assert!(
        outcomes.iter().all(|outcome| outcome["env"] != "dev"),
        "{finished}"
    );
    assert_eq!(record(&fixture, "dev")["state"], "archived");
}

// ---------------------------------------------------------------------------
// summary
// ---------------------------------------------------------------------------

#[test]
fn summary_is_short_plain_text_with_its_four_parts() {
    let fixture = Fixture::new("nd-summary");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let empty = client.call("summary", json!({}));
    let text = ok(&empty)["text"].as_str().unwrap().to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("工位：0 台占着预算"), "{text}");
    assert_eq!(lines[1], "  （没有工位）");
    assert_eq!(lines[2], "任务：没有正在运行的");
    assert_eq!(lines[3], "判定：没有不是 pass 的");

    up(&client, &fixture, "dev");
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({"stage": "rootfs"})))["checkpoint"],
        "c1"
    );
    assert_eq!(
        ok(&checkpoint(&client, "dev", json!({})))["checkpoint"],
        "c2"
    );
    up_from(&client, "exp", "dev:c2", json!({}));
    ok(&client.call("env.down", json!({"env": "exp"})));
    let text = ok(&client.call("summary", json!({})))["text"]
        .as_str()
        .unwrap()
        .to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() <= 40, "{text}");
    assert!(!text.ends_with('\n'));
    assert!(
        lines[0].starts_with("工位：1 台占着预算（上限 10 台），内存 4096 / "),
        "{text}"
    );
    assert_eq!(
        lines[1],
        "  dev  ready  4096 MiB  位置 dev:c2；最近的里程碑 rootfs（dev:c1）"
    );
    assert_eq!(
        lines[2],
        "  exp  stopped  不占内存  位置 dev:c2；最近的里程碑 rootfs（dev:c1）"
    );
    assert_eq!(lines[3], "任务：没有正在运行的");
    assert_eq!(lines[4], "判定：没有不是 pass 的");
    // It is a read-only method: asking leaves no line in the operation log.
    let logged: Vec<String> = oplog(fixture.home.path())
        .iter()
        .map(|line| line["method"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        !logged
            .iter()
            .any(|method| method == "summary" || method == "env.tree"),
        "{logged:?}"
    );
}
