//! The queue of nodes the agent asks the user to confirm, through the socket
//! (M4 contract Q5). The driver and helper are the in-memory stand-ins.

mod support;

use serde_json::{json, Value};
use support::*;

fn ok(frame: &Value) -> &Value {
    assert!(frame.get("result").is_some(), "expected a result: {frame}");
    &frame["result"]
}

fn up(client: &Client, fixture: &Fixture, name: &str) {
    let waited = client.up(name, &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
}

fn checkpoint(client: &Client, env: &str) -> String {
    let made = client.call_as("env.checkpoint", json!({"env": env}), "agent");
    ok(&made)["checkpoint"].as_str().unwrap().to_string()
}

fn request(client: &Client, env: &str, node: &str, note: Option<&str>) -> Value {
    let mut params = json!({"env": env, "node": node});
    if let Some(note) = note {
        params["note"] = json!(note);
    }
    client.call_as("review.request", params, "agent")
}

fn decide(client: &Client, review: &str, decision: &str, note: Option<&str>) -> Value {
    let mut params = json!({"review": review, "decision": decision});
    if let Some(note) = note {
        params["note"] = json!(note);
    }
    client.call_as("review.decide", params, "user")
}

/// The `review` field of `node` in `env.tree`.
fn mark(client: &Client, env: &str, node: &str) -> Value {
    let tree = client.call_as("env.tree", json!({"env": env}), "agent");
    ok(&tree)["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["workspace"] == env && row["checkpoint"] == node)
        .unwrap_or_else(|| panic!("no {env}:{node} in {tree}"))["review"]
        .clone()
}

fn ids(list: &Value) -> Vec<String> {
    ok(list)["reviews"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["review"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_request_is_answered_at_once_and_the_user_decides_it() {
    let fixture = Fixture::new("m4a-review");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, "dev");
    assert_eq!(checkpoint(&client, "dev"), "c1");
    assert_eq!(checkpoint(&client, "dev"), "c2");

    // Answered at once, nothing held; the same node again is the same item.
    let first = request(&client, "dev", "c1", Some("the installer finishes now"));
    assert_eq!(
        ok(&first),
        &json!({"review": "r1", "env": "dev", "node": "c1", "state": "waiting"})
    );
    assert_eq!(ok(&request(&client, "dev", "c1", None))["review"], "r1");
    // Only a node that exists.
    let missing = request(&client, "dev", "c9", None);
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND", "{missing}");
    let nowhere = request(&client, "nope", "c1", None);
    assert_eq!(error_code(&nowhere), "SYSEMBLE_NOT_FOUND", "{nowhere}");
    // The agent's words are bounded.
    let long = request(&client, "dev", "c2", Some(&"x".repeat(2001)));
    assert_eq!(error_code(&long), "SYSEMBLE_INVALID_ARGUMENT", "{long}");

    // The tree marks the node; the other one has no mark.
    assert_eq!(
        mark(&client, "dev", "c1"),
        json!({"review": "r1", "state": "waiting", "note": null, "decided_at": null})
    );
    assert_eq!(mark(&client, "dev", "c2"), Value::Null);
    let waiting = client.call_as("review.list", json!({}), "agent");
    assert_eq!(ids(&waiting), ["r1"]);
    let row = &ok(&waiting)["reviews"][0];
    assert_eq!(row["agent_note"], "the installer finishes now");
    assert_eq!(row["state"], "waiting");
    assert!(row["requested_at"].is_string());

    // An agent cannot decide, whatever its request says about itself.
    let frames = client.frames(
        "review.decide",
        json!({"review": "r1", "decision": "confirm"}),
        "s-test",
        "agent",
    );
    assert_eq!(
        error_code(frames.last().unwrap()),
        "SYSEMBLE_USER_IN_CONTROL"
    );
    assert_eq!(mark(&client, "dev", "c1")["state"], "waiting");

    // The user rejects it, with a word.
    let rejected = decide(&client, "r1", "reject", Some("the login screen is blank"));
    assert_eq!(ok(&rejected), &json!({"review": "r1", "state": "rejected"}));
    let marked = mark(&client, "dev", "c1");
    assert_eq!(marked["state"], "rejected");
    assert_eq!(marked["note"], "the login screen is blank");
    assert!(marked["decided_at"].is_string(), "{marked}");
    // A decision about a request that does not exist.
    let unknown = decide(&client, "r7", "confirm", None);
    assert_eq!(error_code(&unknown), "SYSEMBLE_NOT_FOUND", "{unknown}");

    // The agent learns it from the summary too.
    let summary = client.call_as("summary", json!({}), "agent");
    let text = ok(&summary)["text"].as_str().unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.starts_with("确认："))
        .unwrap_or_else(|| panic!("no fifth part in:\n{text}"));
    assert_eq!(
        lines[at],
        "确认：0 项等人确认；最近的确认与驳回（共 1 项决定过）："
    );
    assert!(
        lines[at + 1].starts_with("  r1  dev:c1  驳回  ")
            && lines[at + 1].ends_with("  人写的：the login screen is blank"),
        "{}",
        lines[at + 1]
    );

    // Decided: asking again opens a new item, which becomes the mark.
    let again = request(&client, "dev", "c1", Some("fixed the display"));
    assert_eq!(ok(&again)["review"], "r2");
    assert_eq!(mark(&client, "dev", "c1")["review"], "r2");
    assert_eq!(
        ids(&client.call_as("review.list", json!({"state": "decided"}), "agent")),
        ["r1"]
    );
    assert_eq!(
        ids(&client.call_as(
            "review.list",
            json!({"state": "all", "env": "dev"}),
            "agent"
        )),
        ["r2", "r1"]
    );
    assert!(ids(&client.call_as("review.list", json!({"env": "other"}), "agent")).is_empty());

    // A decided item can be decided again; the last decision stands.
    ok(&decide(&client, "r2", "confirm", None));
    ok(&decide(&client, "r1", "confirm", Some("it was the cable")));
    let file: Value = serde_json::from_slice(
        &std::fs::read(fixture.home.path().join("reviews/r1.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(file["state"], "confirmed");
    assert_eq!(file["earlier"][0]["state"], "rejected");
    assert_eq!(file["earlier"][0]["note"], "the login screen is blank");
}

#[test]
fn a_decided_node_is_kept_like_one_evidence_refers_to() {
    let fixture = Fixture::new("m4a-review-keep");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    for name in ["dev", "try", "plain"] {
        up(&client, &fixture, name);
        assert_eq!(checkpoint(&client, name), "c1");
    }
    // `dev` decided, `try` only asked about, `plain` nothing.
    ok(&request(&client, "dev", "c1", None));
    ok(&decide(&client, "r1", "reject", None));
    ok(&request(&client, "try", "c1", None));

    let dry = client.call("gc", json!({"dry_run": true}));
    let skipped = ok(&dry)["skipped"].as_array().unwrap();
    let kept = skipped
        .iter()
        .find(|item| item["id"] == "dev/checkpoints/c1")
        .unwrap_or_else(|| panic!("dev:c1 is not kept: {dry}"));
    assert!(
        kept["reason"].as_str().unwrap().contains("确认事项 r1"),
        "{kept}"
    );
    assert!(!skipped
        .iter()
        .any(|item| item["id"] == "try/checkpoints/c1"));

    let dev = client.call("env.rm", json!({"env": "dev"}));
    assert_eq!(
        ok(&dev),
        &json!({"env": "dev", "removed": false, "archived": true, "kept_checkpoints": ["c1"]})
    );
    // An undecided request keeps nothing.
    let tried = client.call("env.rm", json!({"env": "try"}));
    assert_eq!(ok(&tried)["removed"], true, "{tried}");
    let plain = client.call("env.rm", json!({"env": "plain"}));
    assert_eq!(ok(&plain)["removed"], true, "{plain}");
    // The archived node still carries its mark.
    assert_eq!(mark(&client, "dev", "c1")["state"], "rejected");
}

#[test]
fn the_queue_survives_a_restart() {
    let fixture = Fixture::new("m4a-review-restart");
    {
        let runtime = fixture.start();
        let client = Client::new(runtime.socket_path());
        up(&client, &fixture, "dev");
        assert_eq!(checkpoint(&client, "dev"), "c1");
        ok(&request(&client, "dev", "c1", Some("look")));
        runtime.shutdown();
        drop(runtime);
    }
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let waiting = client.call_as("review.list", json!({}), "agent");
    assert_eq!(ids(&waiting), ["r1"]);
    ok(&decide(&client, "r1", "confirm", None));
    assert_eq!(mark(&client, "dev", "c1")["state"], "confirmed");
}
