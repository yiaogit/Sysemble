//! Approval points through the socket (M4 contract Q4, Q13, Q15 items 1–4;
//! design 0017). The driver and helper are the in-memory stand-ins.

mod support;

use serde_json::{json, Value};
use support::*;

const TIGHT: &str =
    r#"{"gates": {"rm": true, "network": true, "credential": true}, "approval_timeout_s": 3600}"#;

fn tighten(client: &Client) {
    let set = client.call_as("gate.set", serde_json::from_str(TIGHT).unwrap(), "user");
    assert!(set.get("error").is_none(), "{set}");
    assert_eq!(set["result"]["gates"]["network"], true, "{set}");
}

/// `env.up` as an agent, answered at once.
fn up_as_agent(client: &Client, fixture: &Fixture, name: &str) -> Value {
    client.call_as(
        "env.up",
        json!({"name": name, "repo": fixture.repo.display().to_string()}),
        "agent",
    )
}

fn held_job(answer: &Value) -> String {
    assert_eq!(error_code(answer), "SYSEMBLE_APPROVAL_REQUIRED", "{answer}");
    let details = &answer["error"]["details"];
    assert!(answer["error"]["next"]
        .as_str()
        .unwrap()
        .starts_with("sysemble job wait "));
    details["job"].as_str().expect("details.job").to_string()
}

fn decide(client: &Client, job: &str, decision: &str, note: Option<&str>) -> Value {
    let mut params = json!({"job": job, "decision": decision});
    if let Some(note) = note {
        params["note"] = json!(note);
    }
    client.call_as("approval.decide", params, "user")
}

fn state_of(client: &Client, job: &str) -> String {
    client.call("job.status", json!({"job": job}))["result"]["state"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

#[test]
fn the_rules_default_and_change_only_from_the_app() {
    let fixture = Fixture::new("m4a-rules");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let got = client.call_as("gate.get", json!({}), "agent");
    assert_eq!(got["result"]["source"], "defaults", "{got}");
    assert_eq!(got["result"]["gates"]["network"], false);
    assert_eq!(got["result"]["gates"]["credential"], true);
    assert_eq!(got["result"]["gates"]["waiver"], true);

    // From the socket, whatever the request says about its actor.
    for actor in ["agent", "user"] {
        let frames = client.frames(
            "gate.set",
            serde_json::from_str(TIGHT).unwrap(),
            "s-test",
            actor,
        );
        // `user` goes through the door in the test client; ask the socket
        // itself for the agent.
        if actor == "agent" {
            assert_eq!(
                error_code(frames.last().unwrap()),
                "SYSEMBLE_USER_IN_CONTROL"
            );
        }
    }
    // Loosening without the device owner is refused; tightening is not.
    let loose = client.call_as(
        "gate.set",
        json!({"gates": {"rm": false, "network": false, "credential": false}, "approval_timeout_s": 86400}),
        "user",
    );
    assert_eq!(error_code(&loose), "SYSEMBLE_INVALID_ARGUMENT", "{loose}");
    tighten(&client);
    let got = client.call_as("gate.get", json!({}), "agent");
    assert_eq!(got["result"]["source"], "ok");
    assert_eq!(got["result"]["approval_timeout_s"], 3600);
    drop(client);
    runtime.shutdown();
    drop(runtime);

    // After a restart the rules are as saved; changed outside, all on.
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    assert_eq!(client.call("gate.get", json!({}))["result"]["source"], "ok");
    runtime.shutdown();
    drop(runtime);
    let policy = fixture.home.path().join("policy.json");
    let mut bytes = std::fs::read(&policy).unwrap();
    bytes.push(b'\n');
    std::fs::write(&policy, bytes).unwrap();
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let got = client.call("gate.get", json!({}));
    assert_eq!(got["result"]["source"], "changed_outside", "{got}");
    assert_eq!(got["result"]["gates"]["rm"], true);
    assert_eq!(got["result"]["gates"]["network"], true);
}

#[test]
fn a_network_up_waits_and_runs_in_the_same_job_once_approved() {
    let fixture = Fixture::new("m4a-up");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    tighten(&client);

    let answer = up_as_agent(&client, &fixture, "dev");
    let job = held_job(&answer);
    assert_eq!(answer["error"]["details"]["gate"], "network");
    assert_eq!(state_of(&client, &job), "awaiting_approval");
    // The same request again: the same job.
    assert_eq!(held_job(&up_as_agent(&client, &fixture, "dev")), job);
    // Waiting for it ends at the wait's limit as for a running job, and
    // says where it stands (contract revision 1 of Q4 item 6).
    let waited = client.call("job.wait", json!({"job": job, "timeout_s": 1}));
    assert_eq!(error_code(&waited), "SYSEMBLE_TIMEOUT", "{waited}");
    assert_eq!(
        waited["error"]["details"]["state"], "awaiting_approval",
        "{waited}"
    );
    assert!(
        waited["error"]["next"]
            .as_str()
            .is_some_and(|next| next.contains("approval list")),
        "{waited}"
    );
    let listed = client.call_as("approval.list", json!({}), "agent");
    let approvals = listed["result"]["approvals"].as_array().unwrap();
    assert_eq!(approvals.len(), 1, "{listed}");
    assert_eq!(approvals[0]["job"], job.as_str());
    assert_eq!(approvals[0]["state"], "waiting");
    assert_eq!(approvals[0]["env"], "dev");

    let decided = decide(&client, &job, "approve", None);
    assert!(decided.get("error").is_none(), "{decided}");
    let done = client.wait_job(&job, 30);
    assert_eq!(done["result"]["state"], "succeeded", "{done}");

    // The same result as an `env.up` without a gate.
    let free = Fixture::new("m4a-up-free");
    let free_runtime = free.start();
    let free_client = Client::new(free_runtime.socket_path());
    let plain = free_client.up("dev", &free.repo, json!({}));
    let keys = |value: &Value| -> Vec<String> {
        let mut keys: Vec<String> = value["result"]["result"]
            .as_object()
            .map(|object| object.keys().cloned().collect())
            .unwrap_or_default();
        keys.sort();
        keys
    };
    assert_eq!(keys(&done), keys(&plain), "{done}\n{plain}");
    assert_eq!(done["result"]["kind"], plain["result"]["kind"]);
    let listed = client.call_as("approval.list", json!({"state": "decided"}), "agent");
    assert_eq!(
        listed["result"]["approvals"][0]["state"], "approved",
        "{listed}"
    );
}

#[test]
fn deny_withdraw_and_a_user_who_took_over_end_the_job() {
    let fixture = Fixture::new("m4a-deny");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    // Up before the gates go on: it is taken over later.
    let up = client.up("keep", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    tighten(&client);

    let job = held_job(&up_as_agent(&client, &fixture, "dev"));
    let decided = decide(&client, &job, "deny", Some("not on a weekday"));
    assert_eq!(decided["result"]["state"], "failed", "{decided}");
    let status = client.call("job.status", json!({"job": job}));
    assert_eq!(
        status["result"]["error"]["code"],
        "SYSEMBLE_APPROVAL_DENIED"
    );
    assert!(status["result"]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("not on a weekday"));
    // Deciding again: it is not waiting any more.
    assert_eq!(
        error_code(&decide(&client, &job, "approve", None)),
        "SYSEMBLE_INVALID_ARGUMENT"
    );

    // Withdrawn by the agent.
    let job = held_job(&up_as_agent(&client, &fixture, "dev"));
    let cancelled = client.call_as("job.cancel", json!({"job": job}), "agent");
    assert_eq!(cancelled["result"]["state"], "cancelled", "{cancelled}");
    let listed = client.call_as("approval.list", json!({"state": "decided"}), "agent");
    let states: Vec<&str> = listed["result"]["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|approval| approval["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["withdrawn", "denied"], "{listed}");

    // From the socket, approving is refused.
    let frames = client.frames(
        "approval.decide",
        json!({"job": job, "decision": "approve"}),
        "s-test",
        "agent",
    );
    assert_eq!(
        error_code(frames.last().unwrap()),
        "SYSEMBLE_USER_IN_CONTROL"
    );

    // A workspace that exists, taken over while its removal waits.
    let job = held_job(&client.call_as("env.rm", json!({"env": "keep"}), "agent"));
    let taken = client.call_as("env.takeover", json!({"env": "keep"}), "user");
    assert!(taken.get("error").is_none(), "{taken}");
    assert!(decide(&client, &job, "approve", None)
        .get("error")
        .is_none());
    let done = client.wait_job(&job, 30);
    assert_eq!(done["result"]["state"], "failed", "{done}");
    assert_eq!(
        done["result"]["error"]["code"], "SYSEMBLE_USER_IN_CONTROL",
        "{done}"
    );
}

#[test]
fn an_approved_removal_answers_as_env_rm_and_an_archive_is_not_held() {
    let fixture = Fixture::new("m4a-rm");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    tighten(&client);

    let job = held_job(&client.call_as("env.rm", json!({"env": "dev"}), "agent"));
    assert!(decide(&client, &job, "approve", None)
        .get("error")
        .is_none());
    let done = client.wait_job(&job, 30);
    assert_eq!(done["result"]["state"], "succeeded", "{done}");
    assert_eq!(done["result"]["result"]["archived"], false, "{done}");
    assert_eq!(done["result"]["result"]["env"], "dev", "{done}");
}

#[test]
fn a_waiting_request_survives_a_restart_and_expires_as_a_denial() {
    let fixture = Fixture::new("m4a-restart");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    tighten(&client);
    let job = held_job(&up_as_agent(&client, &fixture, "dev"));
    drop(client);
    runtime.shutdown();
    drop(runtime);

    let runtime = fixture.start_with(fixture.config(), true, true, None);
    let client = Client::new(runtime.socket_path());
    assert!(wait_until(std::time::Duration::from_secs(20), || {
        client.call("hello", json!({}))["result"]["ready"] == true
    }));
    assert_eq!(state_of(&client, &job), "awaiting_approval");
    // Its time is up: closed as a denial with the fixed note.
    let supervisor = runtime.runtime().supervisor().unwrap().clone();
    assert_eq!(supervisor.jobs.expire_held(i64::MAX), 1);
    let status = client.call("job.status", json!({"job": job}));
    assert_eq!(status["result"]["state"], "failed", "{status}");
    assert_eq!(
        status["result"]["error"]["code"],
        "SYSEMBLE_APPROVAL_DENIED"
    );
    assert_eq!(status["result"]["error"]["message"], "expired");
    let listed = client.call_as("approval.list", json!({"state": "all"}), "agent");
    assert_eq!(
        listed["result"]["approvals"][0]["state"], "expired",
        "{listed}"
    );
}

#[test]
fn a_wait_on_a_running_job_says_running_and_does_not_point_at_approvals() {
    let fixture = Fixture::new("m4a-wait-running");
    let mut config = fixture.config();
    config.up_test_pause = Some(std::time::Duration::from_millis(2500));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let started = up_as_agent(&client, &fixture, "dev");
    let job = started["result"]["job"]
        .as_str()
        .unwrap_or_else(|| panic!("{started}"))
        .to_string();
    let waited = client.call("job.wait", json!({"job": job, "timeout_s": 1}));
    assert_eq!(error_code(&waited), "SYSEMBLE_TIMEOUT", "{waited}");
    assert_eq!(waited["error"]["details"]["state"], "running", "{waited}");
    assert!(
        !waited["error"]["next"]
            .as_str()
            .unwrap_or("")
            .contains("approval"),
        "{waited}"
    );
    let done = client.wait_job(&job, 20);
    assert_eq!(done["result"]["state"], "succeeded", "{done}");
}

#[test]
fn the_same_request_at_once_from_many_connections_waits_as_one_job() {
    let fixture = Fixture::new("m4a-hold-race");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    tighten(&client);
    let repo = fixture.repo.display().to_string();
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let socket = runtime.socket_path().to_path_buf();
            let repo = repo.clone();
            std::thread::spawn(move || {
                let client = Client { socket };
                let answer =
                    client.call_as("env.up", json!({"name": "dev", "repo": repo}), "agent");
                held_job(&answer)
            })
        })
        .collect();
    let jobs: std::collections::BTreeSet<String> = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    let listed = client.call_as("approval.list", json!({}), "agent");
    assert_eq!(
        listed["result"]["approvals"].as_array().unwrap().len(),
        1,
        "{listed}"
    );
}

/// `approval.list` with `decided` gives every way a request can end, and
/// `waiting` none of them (Q4 item 10): approved, denied, withdrawn and
/// expired, newest first.
#[test]
fn every_way_a_request_ends_is_listed_as_decided() {
    let fixture = Fixture::new("m4a-ends");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    tighten(&client);

    let approved = held_job(&up_as_agent(&client, &fixture, "one"));
    assert!(decide(&client, &approved, "approve", None)
        .get("error")
        .is_none());
    let done = client.wait_job(&approved, 60);
    assert_eq!(done["result"]["state"], "succeeded", "{done}");
    let denied = held_job(&up_as_agent(&client, &fixture, "two"));
    assert!(decide(&client, &denied, "deny", Some("no"))
        .get("error")
        .is_none());
    let withdrawn = held_job(&up_as_agent(&client, &fixture, "three"));
    let cancelled = client.call_as("job.cancel", json!({"job": withdrawn}), "agent");
    assert_eq!(cancelled["result"]["state"], "cancelled", "{cancelled}");
    let expired = held_job(&up_as_agent(&client, &fixture, "four"));
    let supervisor = runtime.runtime().supervisor().unwrap().clone();
    assert_eq!(supervisor.jobs.expire_held(i64::MAX), 1);

    let rows = |state: &str| -> Vec<(String, String)> {
        let listed = client.call_as("approval.list", json!({ "state": state }), "agent");
        listed["result"]["approvals"]
            .as_array()
            .unwrap_or_else(|| panic!("{listed}"))
            .iter()
            .map(|approval| {
                (
                    approval["job"].as_str().unwrap().to_string(),
                    approval["state"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let decided = rows("decided");
    assert_eq!(
        decided,
        [
            (expired.clone(), "expired".to_string()),
            (withdrawn.clone(), "withdrawn".to_string()),
            (denied.clone(), "denied".to_string()),
            (approved.clone(), "approved".to_string()),
        ],
    );
    assert!(rows("waiting").is_empty());
    assert_eq!(rows("all"), decided);
}

/// A request waiting on a workspace that is removed meanwhile is taken back:
/// it ends `cancelled` and can no longer be decided (Q4 item 10, Q15 item 3).
#[test]
fn a_request_waiting_on_a_workspace_that_is_removed_is_cancelled() {
    let fixture = Fixture::new("m4a-gone");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("gone", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    tighten(&client);

    let job = held_job(&client.call_as("env.rm", json!({"env": "gone"}), "agent"));
    assert_eq!(state_of(&client, &job), "awaiting_approval");
    // The user switches the gate off (a request already waiting keeps
    // waiting); a second removal goes through.
    let loosened = client.call_as(
        "gate.set",
        json!({"gates": {"rm": false, "network": true, "credential": true},
               "approval_timeout_s": 3600, "auth": "device_owner"}),
        "user",
    );
    assert!(loosened.get("error").is_none(), "{loosened}");
    assert_eq!(state_of(&client, &job), "awaiting_approval");
    let removed = client.call_as("env.rm", json!({"env": "gone"}), "agent");
    assert!(removed.get("error").is_none(), "{removed}");
    if let Some(rm_job) = removed["result"]["job"].as_str() {
        let done = client.wait_job(rm_job, 30);
        assert_eq!(done["result"]["state"], "succeeded", "{done}");
        assert_eq!(done["result"]["result"]["removed"], true, "{done}");
    }
    let done = client.wait_job(&job, 30);
    assert_eq!(done["result"]["state"], "cancelled", "{done}");
    assert_eq!(
        error_code(&decide(&client, &job, "approve", None)),
        "SYSEMBLE_INVALID_ARGUMENT"
    );
}
