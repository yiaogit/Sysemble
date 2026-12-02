mod support;

use std::time::Duration;

use serde_json::{json, Value};
use support::*;

fn exec(client: &Client, script: &str) -> Value {
    exec_frames(client, script)
        .last()
        .cloned()
        .unwrap_or(Value::Null)
}

fn exec_frames(client: &Client, script: &str) -> Vec<Value> {
    exec_frames_as(client, script, "user")
}

fn exec_frames_as(client: &Client, script: &str, actor: &str) -> Vec<Value> {
    exec_env_frames(client, "dev", script, actor)
}

fn exec_env_frames(client: &Client, env: &str, script: &str, actor: &str) -> Vec<Value> {
    client.frames(
        "env.exec",
        json!({"env":env,"argv":["sh","-c",script]}),
        "s-test",
        actor,
    )
}

fn stdout(frames: &[Value]) -> String {
    frames
        .iter()
        .filter(|frame| frame.get("event").and_then(Value::as_str) == Some("stdout"))
        .filter_map(|frame| frame.get("data").and_then(Value::as_str))
        .collect()
}

fn error_code(frame: &Value) -> &str {
    frame
        .get("error")
        .and_then(|error| error.get("code"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

#[test]
fn two_execs_share_a_workspace_and_keep_their_own_output() {
    let fixture = Fixture::new("parallel-two");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let socket = runtime.socket_path().to_path_buf();
    let mut handles = Vec::new();
    for (tag, delay) in [("A", 300), ("B", 300)] {
        let socket = socket.clone();
        let script = format!(
            "sleep 0.{}; printf '{tag}-out'; printf '{tag}-err' >&2",
            delay / 100
        );
        handles.push(std::thread::spawn(move || {
            exec_frames(&Client::new(&socket), &script)
        }));
    }
    let results: Vec<Vec<Value>> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    for (index, tag) in ["A", "B"].iter().enumerate() {
        assert!(
            results[index].last().unwrap().get("error").is_none(),
            "{:?}",
            results[index]
        );
        assert_eq!(results[index].last().unwrap()["result"]["exit_code"], 0);
        assert!(stdout(&results[index]).contains(&format!("{tag}-out")));
    }
}

#[test]
fn ninth_shared_command_gets_busy_at_the_limit() {
    let fixture = Fixture::new("parallel-nine");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let socket = runtime.socket_path().to_path_buf();
    let marker = fixture.home.path().join("nine-start");
    let mut handles = Vec::new();
    for index in 0..9 {
        let socket = socket.clone();
        let marker = marker.display().to_string();
        handles.push(std::thread::spawn(move || {
            let script = format!("touch {marker}-{index}; sleep 3");
            exec(&Client::new(&socket), &script)
        }));
    }
    assert!(
        wait_until(Duration::from_secs(20), || {
            std::fs::read_dir(fixture.home.path())
                .map(|entries| {
                    entries
                        .flatten()
                        .filter(|entry| {
                            entry
                                .file_name()
                                .to_string_lossy()
                                .starts_with("nine-start-")
                        })
                        .count()
                        >= 8
                })
                .unwrap_or(false)
        }),
        "not all eight slots started"
    );
    let results: Vec<Value> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let busy = results
        .iter()
        .filter(|frame| error_code(frame) == "SYSEMBLE_BUSY")
        .count();
    assert_eq!(busy, 1, "{results:?}");
    assert!(results.iter().any(|frame| frame.get("error").is_none()));
}

#[test]
fn exclusive_operations_wait_while_commands_run() {
    let fixture = Fixture::new("parallel-exclusive");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let marker = fixture.home.path().join("exclusive-start");
    let script = format!("touch {}; sleep 5", marker.display());
    let socket = runtime.socket_path().to_path_buf();
    let exec_thread = std::thread::spawn(move || exec(&Client::new(&socket), &script));
    assert!(wait_until(Duration::from_secs(10), || marker.exists()));
    let down = client.call("env.down", json!({"env":"dev"}));
    assert_eq!(error_code(&down), "SYSEMBLE_BUSY", "{down}");
    let restore = client.call("env.restore", json!({"env":"dev","checkpoint":"c1"}));
    assert_eq!(error_code(&restore), "SYSEMBLE_BUSY", "{restore}");
    let checkpoint = client.call("env.checkpoint", json!({"env":"dev"}));
    assert_eq!(error_code(&checkpoint), "SYSEMBLE_BUSY", "{checkpoint}");
    let frame = exec_thread.join().unwrap();
    assert!(frame.get("error").is_none(), "{frame}");
    assert_eq!(
        client.call("env.down", json!({"env":"dev"}))["result"]["state"],
        "stopped"
    );
}

#[test]
fn command_gets_busy_while_an_exclusive_reservation_is_held() {
    let fixture = Fixture::new("parallel-held");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let supervisor = runtime.runtime().supervisor().unwrap();
    let reservation = supervisor
        .reserve_workspace("dev", Duration::from_secs(1))
        .unwrap();
    let frame = exec(&client, "true");
    assert_eq!(error_code(&frame), "SYSEMBLE_BUSY", "{frame}");
    drop(reservation);
    let frame = exec(&client, "true");
    assert!(frame.get("error").is_none(), "{frame}");
}

#[test]
fn timeout_of_one_command_does_not_cancel_the_peer() {
    let fixture = Fixture::new("parallel-timeout");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let socket = runtime.socket_path().to_path_buf();
    let victim_socket = socket.clone();
    let victim = std::thread::spawn(move || {
        Client::new(&victim_socket).call(
            "env.exec",
            json!({"env":"dev","argv":["sh","-c","sleep 10"],"timeout_s":1}),
        )
    });
    let peer =
        std::thread::spawn(move || exec_frames(&Client::new(&socket), "sleep 1; printf peer-ok"));
    let victim = victim.join().unwrap();
    assert_eq!(error_code(&victim), "SYSEMBLE_TIMEOUT", "{victim}");
    let peer = peer.join().unwrap();
    assert!(peer.last().unwrap().get("error").is_none(), "{peer:?}");
    assert_eq!(peer.last().unwrap()["result"]["exit_code"], 0);
    assert_eq!(stdout(&peer), "peer-ok");
}

#[test]
fn takeover_succeeds_during_commands_and_blocks_later_agents() {
    let fixture = Fixture::new("takeover-running");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let marker = fixture.home.path().join("takeover-command");
    let script = format!(
        "touch {}; sleep 1; printf before-takeover",
        marker.display()
    );
    let socket = runtime.socket_path().to_path_buf();
    let command = std::thread::spawn(move || exec_frames(&Client::new(&socket), &script));
    assert!(wait_until(Duration::from_secs(10), || marker.exists()));
    let takeover = client.call_as("env.takeover", json!({"env":"dev"}), "user");
    assert_eq!(takeover["result"]["owner"], "user", "{takeover}");
    let frames = command.join().unwrap();
    assert!(frames.last().unwrap().get("error").is_none(), "{frames:?}");
    assert_eq!(stdout(&frames), "before-takeover");
    let blocked = exec_frames_as(&client, "true", "agent")
        .last()
        .cloned()
        .unwrap();
    assert_eq!(
        error_code(&blocked),
        "SYSEMBLE_USER_IN_CONTROL",
        "{blocked}"
    );
    let handback = client.call_as("env.handback", json!({"env":"dev"}), "user");
    assert_eq!(handback["result"]["owner"], "agent", "{handback}");
    let allowed = exec_frames_as(&client, "true", "agent")
        .last()
        .cloned()
        .unwrap();
    assert!(allowed.get("error").is_none(), "{allowed}");
}

#[test]
fn takeover_works_when_eight_shared_slots_are_held() {
    let fixture = Fixture::new("takeover-full");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let supervisor = runtime.runtime().supervisor().unwrap();
    let mut reservations = Vec::new();
    for _ in 0..8 {
        reservations.push(
            supervisor
                .reserve_shared("dev", "env.exec")
                .expect("shared slot"),
        );
    }
    let ninth = supervisor.reserve_shared("dev", "env.exec");
    assert!(ninth.is_err(), "ninth shared slot must be rejected");
    let takeover = client.call_as("env.takeover", json!({"env":"dev"}), "user");
    assert_eq!(takeover["result"]["owner"], "user", "{takeover}");
    drop(reservations);
    let after = supervisor.reserve_shared("dev", "env.exec");
    assert!(after.is_ok(), "slots must be released");
}

#[test]
fn takeover_gets_busy_while_exclusive_operation_is_held() {
    let fixture = Fixture::new("takeover-exclusive");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let supervisor = runtime.runtime().supervisor().unwrap();
    let reservation = supervisor
        .reserve_workspace("dev", Duration::from_secs(1))
        .unwrap();
    let takeover = client.call_as("env.takeover", json!({"env":"dev"}), "user");
    assert_eq!(error_code(&takeover), "SYSEMBLE_BUSY", "{takeover}");
    assert!(takeover["error"]["message"]
        .as_str()
        .unwrap()
        .contains("workspace operation"));
    drop(reservation);
    let takeover = client.call_as("env.takeover", json!({"env":"dev"}), "user");
    assert_eq!(takeover["result"]["owner"], "user", "{takeover}");
}

#[test]
fn finish_skips_busy_workspace_and_continues_with_the_rest() {
    let fixture = Fixture::new("finish-busy");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    for name in ["busy", "other"] {
        let repo = fixture.home.path().join(format!("repo-{name}"));
        std::fs::create_dir_all(&repo).unwrap();
        let up = client.up(name, &repo, json!({}));
        assert_eq!(up["result"]["state"], "succeeded", "{up}");
    }
    let marker = fixture.home.path().join("finish-command");
    let script = format!("touch {}; sleep 2", marker.display());
    let socket = runtime.socket_path().to_path_buf();
    let command = std::thread::spawn(move || {
        exec_env_frames(&Client::new(&socket), "busy", &script, "user")
            .last()
            .cloned()
            .unwrap()
    });
    assert!(wait_until(Duration::from_secs(10), || marker.exists()));
    let finish = client.call("env.finish", json!({}));
    let outcomes = finish["result"]["outcomes"].as_array().unwrap();
    let busy = outcomes.iter().find(|row| row["env"] == "busy").unwrap();
    let other = outcomes.iter().find(|row| row["env"] == "other").unwrap();
    assert_eq!(busy["action"], "skipped", "{finish}");
    assert!(busy["error"].as_str().unwrap().contains("busy"));
    assert_eq!(other["action"], "stopped", "{finish}");
    let frame = command.join().unwrap();
    assert!(frame.get("error").is_none(), "{frame}");
}
