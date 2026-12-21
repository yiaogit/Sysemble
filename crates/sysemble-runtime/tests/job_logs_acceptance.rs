//! A host job's logs are on disk before its terminal state, and a runtime
//! started on the same home afterwards reads them back.

mod support;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::credential::store::MemoryVault;
use sysemble_runtime::jobs::Judged;

#[test]
fn host_job_logs_are_read_back_after_a_restart_with_the_same_tail() {
    let fixture = Fixture::new("job-logs-restart");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let job = up["result"]["job"].as_str().unwrap().to_string();
    let waited = client.wait_job(&job, 60);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");

    let before = client.call("job.logs", json!({"job": job}));
    assert!(before.get("error").is_none(), "{before}");
    let before_result = before["result"].clone();
    let stdout = before_result["stdout"].as_str().unwrap();
    assert!(stdout.lines().count() > 1, "{before}");
    let before_tail = client.call("job.logs", json!({"job": job, "tail": 1}));
    assert_ne!(
        before_tail["result"]["stdout"], before_result["stdout"],
        "{before_tail}"
    );

    drop(client);
    drop(runtime);

    let runtime = fixture.start_with(fixture.config(), true, true, None);
    let client = Client::new(runtime.socket_path());
    assert!(
        wait_until(Duration::from_secs(20), || {
            client.call("hello", json!({}))["result"]["ready"] == true
        }),
        "the runtime did not finish its recovery"
    );
    let after = client.call("job.logs", json!({"job": job}));
    assert_eq!(after["result"], before_result, "{after}");
    let after_tail = client.call("job.logs", json!({"job": job, "tail": 1}));
    assert_eq!(after_tail["result"], before_tail["result"], "{after_tail}");

    let job_dir = fixture.home.path().join("jobs").join(&job);

    // Damaged or missing dropped-byte counts default to zero and do not error.
    fs::write(job_dir.join("log-counts.json"), b"{not json").unwrap();
    let damaged = client.call("job.logs", json!({"job": job}));
    assert!(damaged.get("error").is_none(), "{damaged}");
    assert_eq!(
        damaged["result"]["stdout"], before_result["stdout"],
        "{damaged}"
    );
    assert_eq!(damaged["result"]["stdout_dropped_bytes"], 0, "{damaged}");
    assert_eq!(damaged["result"]["stderr_dropped_bytes"], 0, "{damaged}");
    fs::remove_file(job_dir.join("log-counts.json")).unwrap();
    let no_counts = client.call("job.logs", json!({"job": job}));
    assert!(no_counts.get("error").is_none(), "{no_counts}");
    assert_eq!(
        no_counts["result"]["stdout"], before_result["stdout"],
        "{no_counts}"
    );
    assert_eq!(
        no_counts["result"]["stdout_dropped_bytes"], 0,
        "{no_counts}"
    );

    // Truncated, invalid UTF-8 bytes keep the same lossy rendering.
    let broken = b"ok\n\xe2\x82";
    fs::write(job_dir.join("stdout.log"), broken).unwrap();
    let lossy = client.call("job.logs", json!({"job": job}));
    assert!(lossy.get("error").is_none(), "{lossy}");
    let lossy_stdout = String::from_utf8_lossy(broken).into_owned();
    assert_eq!(lossy["result"]["stdout"], lossy_stdout);
    assert_eq!(lossy["result"]["stdout_dropped_bytes"], 0, "{lossy}");

    // No files: the answer is the same empty log answer as before.
    fs::remove_file(job_dir.join("stdout.log")).unwrap();
    fs::remove_file(job_dir.join("stderr.log")).unwrap();
    let missing = client.call("job.logs", json!({"job": job}));
    assert_eq!(missing["result"]["stdout"], "", "{missing}");
    assert_eq!(missing["result"]["stderr"], "", "{missing}");
    assert_eq!(missing["result"]["stdout_dropped_bytes"], 0, "{missing}");
    assert_eq!(missing["result"]["stderr_dropped_bytes"], 0, "{missing}");
}

#[test]
fn a_legal_token_in_host_job_logs_is_masked_the_same_before_and_after_a_restart() {
    let token = "tok_ABCDEFGH";
    let name = "credential-name-abcdefghijklmnop";
    let placeholder = format!("[credential:{name}]");
    let lines: Vec<String> = (0..5)
        .map(|line| format!("line {line} {placeholder}"))
        .collect();
    let joined = format!("{}\n", lines.join("\n"));
    let tail_1 = lines[4].clone();
    let tail_3 = lines[2..].join("\n");

    let fixture = Fixture::new("job-logs-token-restart");
    let vault = Arc::new(MemoryVault::default());
    let config = || {
        let mut config = fixture.config();
        config.vault = vault.clone();
        config
    };
    let runtime = fixture.start_with(config(), true, false, None);
    let client = Client::new(runtime.socket_path());
    let added = client.call_as(
        "credential.add",
        json!({
            "name": name,
            "kind": "token",
            "hosts": ["github.com"],
            "value": token,
            "auth": "device_owner"
        }),
        "user",
    );
    assert!(added.get("error").is_none(), "{added}");
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let gates = client.call_as(
        "gate.set",
        json!({
            "gates": {"rm": false, "network": false, "credential": false},
            "approval_timeout_s": 86400,
            "auth": "device_owner"
        }),
        "user",
    );
    assert!(gates.get("error").is_none(), "{gates}");
    let attached = client.call_as(
        "credential.attach",
        json!({"env": "dev", "name": name}),
        "agent",
    );
    assert_eq!(attached["result"]["attached"], true, "{attached}");

    let supervisor = runtime.runtime().supervisor().unwrap().clone();
    let printed = token.to_string();
    let job = supervisor
        .jobs
        .spawn_host_judged("check.run", None, "s-test", move |context| {
            for line in 0..5 {
                context.progress(&format!("line {line} {printed}"))?;
            }
            Ok(Judged {
                result: Value::Null,
                exit_code: 0,
                stopped_on_request: false,
            })
        })
        .unwrap();
    let waited = client.wait_job(&job, 30);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");

    let before = client.call("job.logs", json!({"job": job}));
    let before_1 = client.call("job.logs", json!({"job": job, "tail": 1}));
    let before_3 = client.call("job.logs", json!({"job": job, "tail": 3}));
    assert_eq!(before["result"]["stdout"], joined, "{before}");
    assert_eq!(before_1["result"]["stdout"], tail_1, "{before_1}");
    assert_eq!(before_3["result"]["stdout"], tail_3, "{before_3}");
    for response in [&before, &before_1, &before_3] {
        let text = response.to_string();
        assert!(!text.contains(token), "{response}");
        assert!(text.contains(&placeholder), "{response}");
        assert!(!text.contains("[credential:[credential:"), "{response}");
    }

    drop(client);
    drop(runtime);
    let runtime = fixture.start_with(config(), true, true, None);
    let client = Client::new(runtime.socket_path());
    assert!(
        wait_until(Duration::from_secs(20), || {
            client.call("hello", json!({}))["result"]["ready"] == true
        }),
        "the runtime did not finish its recovery"
    );
    let before_reattach = client.call("job.logs", json!({"job": job}));
    assert_eq!(
        before_reattach["result"]["stdout"], before["result"]["stdout"],
        "{before_reattach}"
    );
    assert!(
        !before_reattach.to_string().contains(token),
        "{before_reattach}"
    );
    let status = client.call("job.status", json!({"job": job}));
    assert!(!status.to_string().contains(token), "{status}");
    let job_dir = fixture.home.path().join("jobs").join(&job);
    for name in ["job.json", "stdout.log", "stderr.log"] {
        let bytes = fs::read(job_dir.join(name)).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains(token), "{name}: {text}");
    }
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let gates = client.call_as(
        "gate.set",
        json!({
            "gates": {"rm": false, "network": false, "credential": false},
            "approval_timeout_s": 86400,
            "auth": "device_owner"
        }),
        "user",
    );
    assert!(gates.get("error").is_none(), "{gates}");
    let attached = client.call_as(
        "credential.attach",
        json!({"env": "dev", "name": name}),
        "agent",
    );
    assert_eq!(attached["result"]["attached"], true, "{attached}");

    let after = client.call("job.logs", json!({"job": job}));
    let after_1 = client.call("job.logs", json!({"job": job, "tail": 1}));
    let after_3 = client.call("job.logs", json!({"job": job, "tail": 3}));
    assert_eq!(after["result"], before["result"], "{after}");
    assert_eq!(after_1["result"], before_1["result"], "{after_1}");
    assert_eq!(after_3["result"], before_3["result"], "{after_3}");
    for response in [&after, &after_1, &after_3] {
        let text = response.to_string();
        assert!(!text.contains(token), "{response}");
        assert!(text.contains(&placeholder), "{response}");
        assert!(!text.contains("[credential:[credential:"), "{response}");
    }
}
