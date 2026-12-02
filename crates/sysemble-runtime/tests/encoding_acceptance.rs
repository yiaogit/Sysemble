mod support;

use serde_json::{json, Value};
use std::fs;
use support::*;

fn events<'a>(frames: &'a [Value], kind: &str) -> Vec<&'a Value> {
    frames
        .iter()
        .filter(|frame| frame.get("event").and_then(Value::as_str) == Some(kind))
        .collect()
}

fn bytes_from_events(frames: &[Value]) -> Vec<u8> {
    let mut out = Vec::new();
    for frame in frames {
        if let Some(text) = frame.get("data").and_then(Value::as_str) {
            out.extend_from_slice(text.as_bytes());
        } else if let Some(b64) = frame.get("data_b64").and_then(Value::as_str) {
            out.extend_from_slice(&sysemble_api::base64_decode(b64).unwrap());
        }
    }
    out
}

#[test]
fn exec_events_preserve_invalid_and_split_multibyte_bytes() {
    let fixture = Fixture::new("enc-events");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));

    let invalid = fixture.repo.join("invalid.bin");
    fs::write(&invalid, [0xff, 0xff]).unwrap();
    let binary = client.frames(
        "env.exec",
        json!({"env":"dev","argv":["cat", invalid.display().to_string()]}),
        "s-test",
        "user",
    );
    let stdout = events(&binary, "stdout");
    assert!(stdout.iter().all(|frame| frame.get("data").is_none()));
    assert_eq!(bytes_from_events(&binary), vec![0xff, 0xff]);

    let valid_bytes = "éé;".as_bytes().to_vec();
    let valid_file = fixture.repo.join("valid.bin");
    fs::write(&valid_file, &valid_bytes).unwrap();
    let valid = client.frames(
        "env.exec",
        json!({"env":"dev","argv":["cat", valid_file.display().to_string()]}),
        "s-test",
        "user",
    );
    assert_eq!(bytes_from_events(&valid), valid_bytes);
    let many_bytes = "é".repeat(40000).into_bytes();
    let many_file = fixture.repo.join("many.bin");
    fs::write(&many_file, &many_bytes).unwrap();
    let many = client.frames(
        "env.exec",
        json!({"env":"dev","argv":["cat", many_file.display().to_string()]}),
        "s-test",
        "user",
    );
    assert_eq!(bytes_from_events(&many), many_bytes);
    assert!(events(&many, "stdout")
        .iter()
        .all(|frame| frame.get("data").is_some()));

    let incomplete_file = fixture.repo.join("incomplete.bin");
    fs::write(&incomplete_file, [0xe2]).unwrap();
    let incomplete = client.frames(
        "env.exec",
        json!({"env":"dev","argv":["cat", incomplete_file.display().to_string()]}),
        "s-test",
        "user",
    );
    assert_eq!(bytes_from_events(&incomplete), vec![0xe2]);

    let large_file = fixture.repo.join("large.bin");
    fs::write(&large_file, vec![0xff; 70000]).unwrap();
    let large = client.frames(
        "env.exec",
        json!({"env":"dev","argv":["cat", large_file.display().to_string()]}),
        "s-test",
        "user",
    );
    let bytes = bytes_from_events(&large);
    assert_eq!(bytes.len(), 70000);
    assert!(bytes.iter().all(|byte| *byte == 0xff));
}

#[test]
fn run_and_job_logs_carry_b64_for_invalid_utf8() {
    let fixture = Fixture::new("enc-results");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));

    let invalid = fixture.repo.join("run-invalid.bin");
    fs::write(&invalid, [0xff]).unwrap();
    let run = client.call(
        "env.run",
        json!({"env":"dev","script":format!("#@step bin\ncat {}\n", invalid.display())}),
    );
    let step = &run["result"]["steps"][0];
    assert_eq!(step["stdout_b64"], "/w==");
    assert!(step["stdout"].as_str().unwrap().contains('\u{fffd}'));

    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["cat", invalid.display().to_string()],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    client.wait_job(&job, 20);
    let logs = client.call("job.logs", json!({"job":job}));
    assert_eq!(logs["result"]["stdout_b64"], "/w==");
    assert!(logs["result"]["stdout"]
        .as_str()
        .unwrap()
        .contains('\u{fffd}'));
}
