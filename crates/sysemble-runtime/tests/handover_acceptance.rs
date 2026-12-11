//! Handover with freeze (design 0021): what a takeover and a handback keep,
//! what `discard` puts back, and what the agent is told afterwards.

mod support;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;

fn disk(fixture: &Fixture) -> PathBuf {
    fixture.home.path().join("workspaces/dev/vm-disk.img")
}

fn checkpoints(client: &Client) -> Vec<Value> {
    client.call("env.checkpoints", json!({"env":"dev"}))["result"]["checkpoints"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn status(client: &Client) -> Value {
    client.call("env.status", json!({"env":"dev"}))["result"].clone()
}

fn takeover(client: &Client) -> Value {
    client.call_as("env.takeover", json!({"env":"dev"}), "user")
}

fn handback(client: &Client, discard: bool) -> Value {
    client.call_as(
        "env.handback",
        json!({"env":"dev","discard":discard}),
        "user",
    )
}

#[test]
fn a_takeover_keeps_the_state_before_it_and_a_handback_the_state_after() {
    let fixture = Fixture::new("handover-pair");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    assert_eq!(status(&client)["handover"], Value::Null);
    fs::write(disk(&fixture), b"agent-left-this").unwrap();

    let taken = takeover(&client);
    assert_eq!(taken["result"]["owner"], "user", "{taken}");
    assert_eq!(taken["result"]["checkpoint"], "c1", "{taken}");
    assert_eq!(taken["result"]["warnings"], json!([]));
    let list = checkpoints(&client);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["kind"], "handover");
    assert_eq!(list[0]["label"], "before takeover");
    let open = status(&client)["handover"].clone();
    assert_eq!(open["before"], "c1");
    assert_eq!(open["returned_at"], Value::Null);
    assert_eq!(open["after"], Value::Null);
    assert_eq!(open["next"], Value::Null);

    // Taking over what is already taken over does nothing more.
    let again = takeover(&client);
    assert_eq!(again["result"]["owner"], "user");
    assert_eq!(again["result"]["checkpoint"], Value::Null);
    assert_eq!(checkpoints(&client).len(), 1);

    fs::write(disk(&fixture), b"user-changed-this").unwrap();
    let back = handback(&client, false);
    assert_eq!(back["result"]["owner"], "agent", "{back}");
    assert_eq!(back["result"]["checkpoint"], "c2");
    assert_eq!(back["result"]["discarded"], false);
    assert_eq!(back["result"]["warnings"], json!([]));
    // The user's changes stay on the workspace.
    assert_eq!(fs::read(disk(&fixture)).unwrap(), b"user-changed-this");
    let list = checkpoints(&client);
    assert_eq!(list.len(), 2);
    assert_eq!(list[1]["kind"], "handover");
    assert_eq!(list[1]["label"], "at handback");
    let home = fixture.home.path();
    assert_eq!(
        fs::read(home.join("workspaces/dev/checkpoints/c1/disk.img")).unwrap(),
        b"agent-left-this"
    );
    assert_eq!(
        fs::read(home.join("workspaces/dev/checkpoints/c2/disk.img")).unwrap(),
        b"user-changed-this"
    );

    // What the agent reads when it gets the workspace back.
    let closed =
        client.call_as("env.status", json!({"env":"dev"}), "agent")["result"]["handover"].clone();
    assert_eq!(closed["before"], "c1");
    assert_eq!(closed["after"], "c2");
    assert_eq!(closed["discarded"], false);
    assert!(closed["returned_at"].is_string());
    assert_eq!(closed["next"], "sysemble env diff dev --from c1 --to c2");

    // Handing back what is not taken over does nothing.
    let again = handback(&client, false);
    assert_eq!(again["result"]["owner"], "agent");
    assert_eq!(again["result"]["checkpoint"], Value::Null);
    assert_eq!(checkpoints(&client).len(), 2);
}

#[test]
fn discard_puts_the_disk_back_and_keeps_what_the_user_did() {
    let fixture = Fixture::new("handover-discard");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    fs::write(disk(&fixture), b"before").unwrap();
    assert_eq!(takeover(&client)["result"]["checkpoint"], "c1");
    fs::write(disk(&fixture), b"user-broke-it").unwrap();

    let back = handback(&client, true);
    assert_eq!(error_code(&back), "", "{back}");
    assert_eq!(back["result"]["owner"], "agent");
    assert_eq!(back["result"]["discarded"], true);
    assert_eq!(back["result"]["checkpoint"], "c2");
    assert_eq!(fs::read(disk(&fixture)).unwrap(), b"before");
    assert_eq!(
        fs::read(
            fixture
                .home
                .path()
                .join("workspaces/dev/checkpoints/c2/disk.img")
        )
        .unwrap(),
        b"user-broke-it"
    );
    let after = status(&client);
    assert_eq!(after["state"], "ready");
    assert_eq!(after["owner"], "agent");
    assert_eq!(after["handover"]["discarded"], true);
    assert_eq!(after["handover"]["before"], "c1");
    assert_eq!(after["handover"]["after"], "c2");
    assert_eq!(after["handover"]["next"], Value::Null);
    // The agent can use the workspace again.
    let exec = client
        .frames(
            "env.exec",
            json!({"env":"dev","argv":["true"]}),
            "s-test",
            "agent",
        )
        .last()
        .cloned()
        .unwrap();
    assert_eq!(error_code(&exec), "", "{exec}");
}

#[test]
fn a_takeover_is_not_stopped_by_a_checkpoint_that_fails_and_discard_then_has_nothing_to_go_back_to()
{
    let fixture = Fixture::new("handover-nofreeze");
    let mut config = fixture.config();
    config.fail_checkpoint_clone = true;
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    fs::write(disk(&fixture), b"state").unwrap();

    let taken = takeover(&client);
    assert_eq!(taken["result"]["owner"], "user", "{taken}");
    assert_eq!(taken["result"]["checkpoint"], Value::Null);
    let warning = taken["result"]["warnings"][0].as_str().unwrap();
    assert!(warning.contains("not kept"), "{warning}");
    assert_eq!(checkpoints(&client).len(), 0);
    assert_eq!(status(&client)["handover"]["before"], Value::Null);

    // Nothing to go back to: refused, nothing changed, still the user's.
    let refused = handback(&client, true);
    assert_eq!(error_code(&refused), "SYSEMBLE_NOT_FOUND", "{refused}");
    assert_eq!(status(&client)["owner"], "user");
    assert_eq!(fs::read(disk(&fixture)).unwrap(), b"state");

    // A plain handback goes through, with a warning for the second
    // checkpoint that could not be made either.
    let back = handback(&client, false);
    assert_eq!(back["result"]["owner"], "agent", "{back}");
    assert_eq!(back["result"]["checkpoint"], Value::Null);
    assert!(back["result"]["warnings"][0]
        .as_str()
        .unwrap()
        .contains("not kept"));
    let closed = status(&client)["handover"].clone();
    assert!(closed["returned_at"].is_string());
    assert_eq!(closed["next"], Value::Null);
}

#[test]
fn the_state_before_a_takeover_is_kept_while_the_agents_command_still_runs() {
    let fixture = Fixture::new("handover-running");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let marker = fixture.home.path().join("handover-command");
    let script = format!("touch {}; sleep 1; printf done", marker.display());
    let socket = runtime.socket_path().to_path_buf();
    let command = std::thread::spawn(move || {
        Client::new(&socket).frames(
            "env.exec",
            json!({"env":"dev","argv":["sh","-c",script]}),
            "s-test",
            "agent",
        )
    });
    assert!(wait_until(Duration::from_secs(10), || marker.exists()));
    let taken = takeover(&client);
    assert_eq!(taken["result"]["owner"], "user", "{taken}");
    assert_eq!(taken["result"]["checkpoint"], "c1", "{taken}");
    // The command that was running goes on to its end.
    let frames = command.join().unwrap();
    assert!(frames.last().unwrap().get("error").is_none(), "{frames:?}");
}

#[test]
fn only_the_user_hands_over_and_a_discard_is_the_users_too() {
    let fixture = Fixture::new("handover-actor");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let refused = client.call_as("env.takeover", json!({"env":"dev"}), "agent");
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_USER_IN_CONTROL",
        "{refused}"
    );
    assert_eq!(takeover(&client)["result"]["owner"], "user");
    let refused = client.call_as("env.handback", json!({"env":"dev","discard":true}), "agent");
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_USER_IN_CONTROL",
        "{refused}"
    );
    assert_eq!(status(&client)["owner"], "user");
    assert_eq!(checkpoints(&client).len(), 1);
}

#[test]
fn a_handover_file_that_does_not_read_is_no_handover() {
    let fixture = Fixture::new("handover-badfile");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    assert_eq!(takeover(&client)["result"]["checkpoint"], "c1");
    fs::write(
        fixture.home.path().join("workspaces/dev/handovers.json"),
        b"{not json",
    )
    .unwrap();
    let during = status(&client);
    assert_eq!(during["handover"], Value::Null);
    assert_eq!(during["owner"], "user");
    // Without the record there is no state to go back to.
    assert_eq!(error_code(&handback(&client, true)), "SYSEMBLE_NOT_FOUND");
    let back = handback(&client, false);
    assert_eq!(back["result"]["owner"], "agent", "{back}");
    assert_eq!(back["result"]["checkpoint"], "c2");
    let closed = status(&client)["handover"].clone();
    assert_eq!(closed["before"], Value::Null);
    assert_eq!(closed["after"], "c2");
}

#[test]
fn two_handbacks_at_once_are_one_handback() {
    let fixture = Fixture::new("handover-twice");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    fs::write(disk(&fixture), b"before").unwrap();
    assert_eq!(takeover(&client)["result"]["checkpoint"], "c1");
    fs::write(disk(&fixture), b"user-changed").unwrap();

    let socket = runtime.socket_path().to_path_buf();
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let socket = socket.clone();
            std::thread::spawn(move || handback(&Client::new(&socket), true))
        })
        .collect();
    let replies: Vec<Value> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    for reply in &replies {
        assert_eq!(error_code(reply), "", "{reply}");
        assert_eq!(reply["result"]["owner"], "agent", "{reply}");
    }
    // One of them did it; the others found nothing to hand back.
    let did: Vec<&Value> = replies
        .iter()
        .filter(|reply| reply["result"]["checkpoint"].is_string())
        .collect();
    assert_eq!(did.len(), 1, "{replies:?}");
    assert_eq!(did[0]["result"]["discarded"], true);
    assert_eq!(checkpoints(&client).len(), 2);
    assert_eq!(fs::read(disk(&fixture)).unwrap(), b"before");
    assert_eq!(status(&client)["handover"]["after"], "c2");
}

#[test]
fn a_workspace_the_agent_handed_over_is_the_users_to_hand_back() {
    let fixture = Fixture::new("handover-agent-to-user");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    // The state the agent's own hand-over leaves (nothing writes it yet;
    // the file is what a later version of the runtime would have written).
    let ownership = fixture.home.path().join("workspaces/dev/ownership.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&ownership).unwrap()).unwrap();
    value["owner"] = json!("agent_to_user");
    fs::write(&ownership, serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(status(&client)["owner"], "agent_to_user");

    // Taking it over makes it plainly the user's and keeps no state: the
    // user was already in control.
    let taken = takeover(&client);
    assert_eq!(taken["result"]["owner"], "user", "{taken}");
    assert_eq!(taken["result"]["checkpoint"], Value::Null);
    assert_eq!(checkpoints(&client).len(), 0);

    // Handed over by the agent and not taken over: still the user's to
    // hand back.
    value["owner"] = json!("agent_to_user");
    fs::write(&ownership, serde_json::to_vec(&value).unwrap()).unwrap();
    let back = handback(&client, false);
    assert_eq!(back["result"]["owner"], "agent", "{back}");
    assert_eq!(back["result"]["checkpoint"], "c1");
    assert_eq!(status(&client)["owner"], "agent");
}
