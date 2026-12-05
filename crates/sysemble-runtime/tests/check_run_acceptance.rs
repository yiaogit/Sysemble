//! `check.run` through the socket, with the stand-in driver. Design 0013 §3;
//! contract L9 and amendment 9.
//!
//! The executor's own rules are tested on a scripted bench
//! (`src/check/tests.rs`). These tests are about the other half: what is
//! refused before a run starts, whose target a run may replace, one run at a
//! time, and what the job carries when it ends.

mod support;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::driver::ProbedKind;
use sysemble_runtime::target::FakeTarget;

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";

const CHECK: &str = r#"apiVersion: sysemble.dev/check/v1
target: target.yaml
steps:
  - boot: {}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
  - copy: {to: /tmp/tool.sh, src: tools/tool.sh}
  - assert: {file_sha256: {path: /etc/version, sha256: "__SHA__"}}
  - fault: {power_cut: {after_s: 1}}
  - boot: {}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
"#;

struct Bench {
    fixture: Fixture,
    _runtime: sysemble_runtime::RuntimeHandle,
    driver: Arc<FakeTarget>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Bench {
    /// A ready workspace `dev` with the two definitions in its shared
    /// directory and a target whose `/etc/version` says 1.0.
    fn new(tag: &str) -> (Self, Client) {
        let fixture = Fixture::new(tag);
        let driver = Arc::new(FakeTarget::new());
        let config = fixture.config().with_target_driver(driver.clone());
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let waited = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::write(fixture.repo.join("target.yaml"), TARGET).unwrap();
        fs::write(
            fixture.repo.join("check.yaml"),
            CHECK.replace("__SHA__", &sha256_hex(b"1.0\n")),
        )
        .unwrap();
        driver.set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
        driver.set_file("/etc/version", b"1.0\n");
        driver.set_work_file("/work/tools/tool.sh", b"#!/bin/sh\n");
        (
            Self {
                fixture,
                _runtime: runtime,
                driver,
            },
            client,
        )
    }

    fn write_check(&self, text: &str) {
        fs::write(self.fixture.repo.join("check.yaml"), text).unwrap();
    }
}

fn start(client: &Client) -> Value {
    client.call("check.run", json!({"env": "dev", "file": "check.yaml"}))
}

/// Start a run and wait for its job; the job's record.
fn ran(client: &Client) -> Value {
    let started = start(client);
    let job = result(&started)["job"]
        .as_str()
        .unwrap_or_else(|| panic!("no job in {started}"))
        .to_string();
    let waited = client.wait_job(&job, 60);
    result(&waited).clone()
}

fn jobs_of_kind(client: &Client, kind: &str) -> usize {
    let listed = client.call("job.list", json!({}));
    result(&listed)["jobs"]
        .as_array()
        .map(|jobs| jobs.iter().filter(|job| job["kind"] == kind).count())
        .unwrap_or(0)
}

fn step_verdicts(job: &Value) -> Vec<String> {
    job["result"]["runs"][0]["steps"]
        .as_array()
        .unwrap_or_else(|| panic!("no steps in {job}"))
        .iter()
        .map(|step| match step["reason"].as_str() {
            Some(reason) => format!("{}/{reason}", step["verdict"].as_str().unwrap()),
            None => step["verdict"].as_str().unwrap().to_string(),
        })
        .collect()
}

#[test]
fn a_definition_runs_to_a_pass_and_the_job_says_so() {
    let (bench, client) = Bench::new("check-pass");
    let job = ran(&client);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["exit_code"], 0, "{job}");
    let check = &job["result"];
    assert_eq!(check["protection"], "self_test");
    assert_eq!(check["verdict"], "pass", "{check}");
    assert_eq!(check["reason"], Value::Null);
    assert_eq!(check["evidence"], Value::Null);
    assert_eq!(
        check["tally"],
        json!({"pass": 1, "fail": 0, "inconclusive": 0})
    );
    assert_eq!(step_verdicts(&job), vec!["pass"; 7]);
    assert_eq!(check["runs"][0]["steps"][1]["exit_code"], 0);
    assert_eq!(
        check["runs"][0]["steps"][2]["params"],
        json!({"to": "/tmp/tool.sh", "src": "tools/tool.sh"})
    );

    // The target is left as the run ended: running, and the agent's to look at.
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(result(&status)["state"], "running", "{status}");
    // It went through a power cut and a second start.
    let calls = bench.driver.calls();
    assert!(calls.contains(&"probe".to_string()), "{calls:?}");

    // What the run did is in the record of operations.
    let history = client.call(
        "history.query",
        json!({"env": "dev", "method": "check.run"}),
    );
    let records = result(&history)["records"].as_array().unwrap().clone();
    assert_eq!(records.len(), 1, "{history}");
    assert!(
        records[0]["summary"]
            .as_str()
            .is_some_and(|summary| summary.contains("check.yaml")),
        "{history}"
    );
}

#[test]
fn a_fail_stops_the_run_leaves_the_target_and_exits_one() {
    let (bench, client) = Bench::new("check-fail");
    bench
        .driver
        .set_command("cat /etc/version", b"0.9\n", b"", 0, Duration::ZERO);
    let job = ran(&client);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["exit_code"], 1, "{job}");
    assert_eq!(job["result"]["verdict"], "fail");
    assert_eq!(
        step_verdicts(&job),
        [
            "pass",
            "fail",
            "inconclusive/not_run",
            "inconclusive/not_run",
            "inconclusive/not_run",
            "inconclusive/not_run",
            "inconclusive/not_run"
        ]
    );
    let detail = job["result"]["runs"][0]["steps"][1]["detail"]
        .as_str()
        .unwrap();
    assert!(
        detail.contains("\"0.9\"") && detail.contains("\"1.0\""),
        "{detail}"
    );
    // Still there to be looked at.
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(result(&status)["state"], "running", "{status}");

    // The next run replaces what this one left, without being asked to.
    bench
        .driver
        .set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
    let again = ran(&client);
    assert_eq!(again["result"]["verdict"], "pass", "{again}");
}

#[test]
fn what_cannot_start_is_refused_at_once_with_no_job_and_nothing_touched() {
    let (bench, client) = Bench::new("check-refused");

    // No such definition.
    let missing = client.call("check.run", json!({"env": "dev", "file": "nope.yaml"}));
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND", "{missing}");

    // A definition that does not parse, and one that parses but may not run.
    bench.write_check(
        "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - reboot: {}\n",
    );
    assert_eq!(error_code(&start(&client)), "SYSEMBLE_INVALID_ARGUMENT");
    bench.write_check("apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - wait: {stage: login}\n");
    let not_boot = start(&client);
    assert_eq!(
        error_code(&not_boot),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{not_boot}"
    );
    assert!(error_message(&not_boot).contains("the first step must be `boot`"));

    // (A command longer than a command may be is refused here as well —
    // `CheckDefinition::problems` — but no file small enough to be read as a
    // definition can hold one, so that rule is tested where it lives.)

    // A file the definitions refer to is not there; one to copy is a
    // directory; one to copy is too large.
    bench.write_check(&CHECK.replace("__SHA__", &"0".repeat(64)));
    bench
        .driver
        .set_probed("out/disk.img", ProbedKind::Missing, 0, false);
    let no_image = start(&client);
    assert_eq!(error_code(&no_image), "SYSEMBLE_NOT_FOUND", "{no_image}");
    assert!(error_message(&no_image).contains("out/disk.img"));
    bench
        .driver
        .set_probed("out/disk.img", ProbedKind::File, 4096, true);
    bench
        .driver
        .set_probed("tools/tool.sh", ProbedKind::Dir, 0, false);
    let a_directory = start(&client);
    assert_eq!(
        error_code(&a_directory),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{a_directory}"
    );
    bench.driver.set_probed(
        "tools/tool.sh",
        ProbedKind::File,
        64 * 1024 * 1024 + 1,
        true,
    );
    let too_large = start(&client);
    assert_eq!(
        error_code(&too_large),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{too_large}"
    );
    assert!(error_message(&too_large).contains("tools/tool.sh"));

    bench
        .driver
        .set_probed("tools/tool.sh", ProbedKind::File, 11, true);

    // The target's definition does not parse; and it asks for more memory
    // than this workspace can give a target.
    let target = bench.fixture.repo.join("target.yaml");
    fs::write(&target, TARGET.replace("arch: x86_64", "arch: pdp11")).unwrap();
    let bad_target = start(&client);
    assert_eq!(
        error_code(&bad_target),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{bad_target}"
    );
    fs::write(
        &target,
        TARGET.replace("memory_mb: 256", "memory_mb: 999999"),
    )
    .unwrap();
    let too_much = start(&client);
    assert_eq!(
        error_code(&too_much),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{too_much}"
    );
    assert!(error_message(&too_much).contains("memory_mb"), "{too_much}");

    fs::write(&target, TARGET).unwrap();

    // None of that made a job or a target.
    assert_eq!(jobs_of_kind(&client, "check.run"), 0);
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(error_code(&status), "SYSEMBLE_NOT_FOUND", "{status}");

    // And nothing was left in the way: with the definitions as they were,
    // the same call runs.
    bench.write_check(&CHECK.replace("__SHA__", &sha256_hex(b"1.0\n")));
    assert_eq!(ran(&client)["result"]["verdict"], "pass");
}

#[test]
fn a_target_the_agent_made_or_took_up_is_not_replaced() {
    let (_bench, client) = Bench::new("check-owner");

    // One the agent started itself.
    let up = client.call("target.up", json!({"env": "dev", "file": "target.yaml"}));
    assert!(up.get("result").is_some(), "{up}");
    let busy = start(&client);
    assert_eq!(error_code(&busy), "SYSEMBLE_BUSY", "{busy}");
    assert!(busy["error"]["next"]
        .as_str()
        .unwrap()
        .contains("sysemble target down dev"));
    assert_eq!(jobs_of_kind(&client, "check.run"), 0);
    let down = client.call("target.down", json!({"env": "dev"}));
    assert!(down.get("result").is_some(), "{down}");

    // One a self-test left: looking at it and working in it change nothing…
    assert_eq!(ran(&client)["result"]["verdict"], "pass");
    let looked = client.call(
        "target.exec",
        json!({"env": "dev", "argv": ["cat /etc/version"]}),
    );
    assert!(looked.get("result").is_some(), "{looked}");
    assert_eq!(ran(&client)["result"]["verdict"], "pass");

    // …but a save point on it is work put into it: it is the agent's now.
    let stopped = client.call("target.down", json!({"env": "dev", "keep": true}));
    assert!(stopped.get("result").is_some(), "{stopped}");
    let saved = client.call("target.checkpoint", json!({"env": "dev"}));
    assert_eq!(result(&saved)["checkpoint"], "t1", "{saved}");
    let busy = start(&client);
    assert_eq!(error_code(&busy), "SYSEMBLE_BUSY", "{busy}");
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(result(&status)["checkpoints"], json!(["t1"]), "{status}");
}

#[test]
fn a_cancelled_run_ends_cancelled_with_what_it_had_done() {
    let (bench, client) = Bench::new("check-cancel");
    // The first command takes long enough to be cancelled in.
    bench.driver.set_command(
        "cat /etc/version",
        b"1.0\n",
        b"",
        0,
        Duration::from_millis(1500),
    );
    let started = start(&client);
    let job = result(&started)["job"].as_str().unwrap().to_string();

    // A second run in the same workspace is told which job is in the way.
    let second = start(&client);
    assert_eq!(error_code(&second), "SYSEMBLE_BUSY", "{second}");
    assert!(error_message(&second).contains(&job), "{second}");

    std::thread::sleep(Duration::from_millis(400));
    let cancelled = client.call("job.cancel", json!({"job": job}));
    // The cancel is taken, the job is still running: it ends itself.
    assert_eq!(result(&cancelled)["state"], "running", "{cancelled}");
    let waited = client.wait_job(&job, 30);
    let record = result(&waited);
    assert_eq!(record["state"], "cancelled", "{record}");
    assert_eq!(record["exit_code"], Value::Null);
    assert_eq!(record["error"]["code"], "SYSEMBLE_CANCELLED");
    // What had been done is in the record the waiter got.
    assert_eq!(record["result"]["verdict"], "inconclusive", "{record}");
    assert_eq!(record["result"]["reason"], "cancelled");
    // The command that was running could not be stopped half way: it ran
    // to its end and is judged as it ended. The cancel took effect before
    // the next step.
    let verdicts = step_verdicts(record);
    assert_eq!(verdicts[0], "pass");
    assert_eq!(verdicts[1], "pass");
    assert_eq!(verdicts[2], "inconclusive/cancelled");
    assert!(verdicts[3..]
        .iter()
        .all(|verdict| verdict == "inconclusive/not_run"));

    // The workspace is free for the next run.
    bench
        .driver
        .set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
    assert_eq!(ran(&client)["result"]["verdict"], "pass");
}

#[test]
fn a_fail_seen_while_the_cancel_came_is_still_a_fail() {
    let (bench, client) = Bench::new("check-cancel-fail");
    // The command is running when the cancel comes, and then fails.
    bench.driver.set_command(
        "cat /etc/version",
        b"0.9\n",
        b"",
        0,
        Duration::from_millis(1500),
    );
    let started = start(&client);
    let job = result(&started)["job"].as_str().unwrap().to_string();
    std::thread::sleep(Duration::from_millis(400));
    let cancelled = client.call("job.cancel", json!({"job": job}));
    assert_eq!(result(&cancelled)["state"], "running", "{cancelled}");

    let waited = client.wait_job(&job, 30);
    let record = result(&waited);
    // A fail stops the run by itself; nothing was cut short by the cancel,
    // so the job is told as it ended: a check that did not pass.
    assert_eq!(record["result"]["verdict"], "fail", "{record}");
    assert_eq!(record["result"]["reason"], Value::Null);
    let verdicts = step_verdicts(record);
    assert_eq!(verdicts[0], "pass");
    assert_eq!(verdicts[1], "fail");
    assert!(verdicts[2..]
        .iter()
        .all(|verdict| verdict == "inconclusive/not_run"));
    assert_eq!(record["state"], "succeeded", "{record}");
    assert_eq!(record["exit_code"], 1);
    assert_eq!(record["error"], Value::Null);
}
