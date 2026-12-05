//! `target.checkpoint`, `target.restore` and `target.diff` through the
//! socket, with the stand-in driver. Design 0012 §3; contract L5 and L13
//! item 12.

mod support;

use std::fs;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::{DriverError, DriverErrorKind, FakeTarget};

const DEFINITION: &str =
    "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\n";

struct Bench {
    fixture: Fixture,
    _runtime: sysemble_runtime::RuntimeHandle,
    driver: Arc<FakeTarget>,
}

impl Bench {
    /// A workspace `dev` with a running target.
    fn new(tag: &str) -> (Self, Client) {
        let fixture = Fixture::new(tag);
        let driver = Arc::new(FakeTarget::new());
        let config = fixture.config().with_target_driver(driver.clone());
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let waited = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::write(fixture.repo.join("target.yaml"), DEFINITION).unwrap();
        let up = client.call("target.up", json!({"env": "dev", "file": "target.yaml"}));
        assert!(up.get("result").is_some(), "{up}");
        (
            Self {
                fixture,
                _runtime: runtime,
                driver,
            },
            client,
        )
    }

    /// The same, with the target stopped and its disks kept.
    fn stopped(tag: &str) -> (Self, Client) {
        let (bench, client) = Self::new(tag);
        stop(&client);
        (bench, client)
    }
}

fn stop(client: &Client) {
    let down = client.call("target.down", json!({"env": "dev", "keep": true}));
    assert_eq!(result(&down)["kept"], true, "{down}");
}

fn checkpoint(client: &Client) -> Value {
    client.call("target.checkpoint", json!({"env": "dev"}))
}

fn restore(client: &Client, id: &str) -> Value {
    client.call("target.restore", json!({"env": "dev", "checkpoint": id}))
}

fn diff(client: &Client, from: &str, to: Option<&str>) -> Value {
    let mut params = json!({"env": "dev", "from": from});
    if let Some(to) = to {
        params["to"] = json!(to);
    }
    client.call("target.diff", params)
}

/// Start a comparison and wait for its job.
fn compared(client: &Client, from: &str, to: Option<&str>) -> Value {
    let started = diff(client, from, to);
    let job = result(&started)["job"]
        .as_str()
        .expect("job id")
        .to_string();
    client.wait_job(&job, 20)
}

fn added(job: &Value) -> Vec<String> {
    result(job)["result"]["disks"][0]["partitions"][0]["report"]["files"]["added"]
        .as_array()
        .unwrap_or_else(|| panic!("no list of added files in {job}"))
        .iter()
        .map(|entry| entry["path"].as_str().unwrap().to_string())
        .collect()
}

fn next_of(frame: &Value) -> &str {
    frame["error"]["next"].as_str().unwrap_or("")
}

fn jobs_of_kind(client: &Client, kind: &str) -> usize {
    let listed = client.call("job.list", json!({}));
    result(&listed)["jobs"]
        .as_array()
        .map(|jobs| jobs.iter().filter(|job| job["kind"] == kind).count())
        .unwrap_or(0)
}

/// Contract L13 item 12, step by step, on the stand-in.
#[test]
fn stop_save_start_change_stop_compare_go_back() {
    let (bench, client) = Bench::new("saves-l13");

    // Running: no save point.
    let busy = checkpoint(&client);
    assert_eq!(error_code(&busy), "SYSEMBLE_BUSY", "{busy}");
    assert!(next_of(&busy).contains("target down dev --keep"), "{busy}");

    stop(&client);
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(result(&status)["state"], "stopped", "{status}");
    assert_eq!(result(&status)["checkpoints"], json!([]));

    let taken = checkpoint(&client);
    assert_eq!(result(&taken)["checkpoint"], "t1", "{taken}");
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(result(&status)["checkpoints"], json!(["t1"]));

    // Started again on the same disks; something is written; stopped.
    let again = client.call("target.up", json!({"env": "dev"}));
    assert_eq!(result(&again)["created"], false, "{again}");
    bench.driver.set_file("/home/dev/made-after-t1.txt", b"new");
    stop(&client);

    let job = compared(&client, "t1", None);
    assert_eq!(result(&job)["state"], "succeeded", "{job}");
    assert_eq!(added(&job), ["/home/dev/made-after-t1.txt"]);
    let report = &result(&job)["result"];
    assert_eq!(report["from"], "t1");
    assert!(report["to"].is_null(), "{report}");
    assert_eq!(report["skipped"], json!([]));
    assert!(
        report["timings_ms"]["host_total"].is_u64(),
        "the host's own timing is missing: {report}"
    );

    let back = restore(&client, "t1");
    assert_eq!(result(&back)["checkpoint"], "t1", "{back}");
    assert!(
        !bench
            .driver
            .disk_files()
            .contains_key("/home/dev/made-after-t1.txt"),
        "the file is still on the disk after going back"
    );
    // The boot count goes on: this is the third start, not the second again.
    let third = client.call("target.up", json!({"env": "dev"}));
    assert!(third.get("result").is_some(), "{third}");
    assert!(
        bench
            .driver
            .calls()
            .iter()
            .filter(|c| *c == "resume")
            .count()
            == 2
    );

    let gone = client.call("target.down", json!({"env": "dev"}));
    assert_eq!(result(&gone)["kept"], false, "{gone}");
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(error_code(&status), "SYSEMBLE_NOT_FOUND", "{status}");
    for answer in [
        checkpoint(&client),
        restore(&client, "t1"),
        diff(&client, "t1", None),
    ] {
        assert_eq!(error_code(&answer), "SYSEMBLE_NOT_FOUND", "{answer}");
        assert!(next_of(&answer).contains("target up dev"), "{answer}");
    }
}

#[test]
fn what_diff_can_see_at_once_it_answers_itself_and_makes_no_job() {
    let (_bench, client) = Bench::stopped("saves-diff-checks");
    assert_eq!(result(&checkpoint(&client))["checkpoint"], "t1");

    let same = diff(&client, "t1", Some("t1"));
    assert_eq!(error_code(&same), "SYSEMBLE_INVALID_ARGUMENT", "{same}");

    let missing = diff(&client, "t1", Some("t4"));
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND", "{missing}");
    assert!(error_message(&missing).contains("`t4`"), "{missing}");
    assert!(error_message(&missing).contains("it has: t1"), "{missing}");

    let malformed = diff(&client, "c1", None);
    assert_eq!(
        error_code(&malformed),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{malformed}"
    );

    let up = client.call("target.up", json!({"env": "dev"}));
    assert!(up.get("result").is_some(), "{up}");
    let running = diff(&client, "t1", None);
    assert_eq!(error_code(&running), "SYSEMBLE_BUSY", "{running}");
    assert!(next_of(&running).contains("--keep"), "{running}");

    assert_eq!(jobs_of_kind(&client, "target.diff"), 0);
}

#[test]
fn two_save_points_are_compared_with_each_other() {
    let (bench, client) = Bench::stopped("saves-two");
    bench.driver.set_file("/etc/one", b"1");
    assert_eq!(result(&checkpoint(&client))["checkpoint"], "t1");
    bench.driver.set_file("/etc/two", b"2");
    assert_eq!(result(&checkpoint(&client))["checkpoint"], "t2");
    bench.driver.set_file("/etc/three", b"3");

    let job = compared(&client, "t1", Some("t2"));
    assert_eq!(result(&job)["state"], "succeeded", "{job}");
    assert_eq!(result(&job)["result"]["to"], "t2");
    assert_eq!(added(&job), ["/etc/two"]);

    let job = compared(&client, "t2", None);
    assert_eq!(added(&job), ["/etc/three"]);
}

#[test]
fn the_tools_refusals_arrive_with_their_codes_and_nothing_is_lost() {
    let (bench, client) = Bench::stopped("saves-refusals");
    assert_eq!(result(&checkpoint(&client))["checkpoint"], "t1");

    bench.driver.fail_next_save(DriverError::new(
        DriverErrorKind::NoSpace,
        "needs 2048 MiB, 300 MiB are free",
    ));
    let full = checkpoint(&client);
    assert_eq!(error_code(&full), "SYSEMBLE_BUDGET_EXCEEDED", "{full}");
    assert!(error_message(&full).contains("needs 2048 MiB"), "{full}");
    assert!(next_of(&full).contains("target down dev"), "{full}");

    bench.driver.set_file("/etc/current", b"kept");
    bench.driver.fail_next_load(DriverError::new(
        DriverErrorKind::Mismatch,
        "overlay.qcow2 is not the file that was saved",
    ));
    let damaged = restore(&client, "t1");
    assert_eq!(error_code(&damaged), "SYSEMBLE_INTEGRITY", "{damaged}");
    assert!(
        error_message(&damaged).contains("current disks were not touched"),
        "{damaged}"
    );
    assert!(bench.driver.disk_files().contains_key("/etc/current"));

    let missing = restore(&client, "t8");
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND", "{missing}");
    assert!(error_message(&missing).contains("it has: t1"), "{missing}");
    // The target is still there.
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(result(&status)["state"], "stopped", "{status}");

    // A comparison the tool refuses fails as a job, with the same code.
    bench.driver.fail_next_diff(DriverError::new(
        DriverErrorKind::Mismatch,
        "t1/overlay.qcow2 points at another file",
    ));
    let job = compared(&client, "t1", None);
    assert_eq!(result(&job)["state"], "failed", "{job}");
    assert_eq!(result(&job)["error"]["code"], "SYSEMBLE_INTEGRITY", "{job}");
}

#[test]
fn status_is_answered_while_a_comparison_is_under_way() {
    let (bench, client) = Bench::stopped("saves-meanwhile");
    assert_eq!(result(&checkpoint(&client))["checkpoint"], "t1");

    let barrier = Arc::new(Barrier::new(2));
    bench.driver.hold_next_diff(barrier.clone());
    let started = diff(&client, "t1", None);
    let job = result(&started)["job"]
        .as_str()
        .expect("job id")
        .to_string();
    // The driver's call has begun and is being held.
    barrier.wait();

    let asked = Instant::now();
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(result(&status)["state"], "stopped", "{status}");
    let serial = client.call("target.serial", json!({"env": "dev"}));
    assert!(serial.get("result").is_some(), "{serial}");
    assert!(
        asked.elapsed() < Duration::from_secs(3),
        "status and serial waited behind the comparison: {:?}",
        asked.elapsed()
    );
    let unfinished = client.call("job.status", json!({"job": job}));
    assert_eq!(result(&unfinished)["state"], "running", "{unfinished}");

    barrier.wait();
    let done = client.wait_job(&job, 20);
    assert_eq!(result(&done)["state"], "succeeded", "{done}");
}

#[test]
fn all_three_are_recorded() {
    let (bench, client) = Bench::stopped("saves-oplog");
    assert_eq!(result(&checkpoint(&client))["checkpoint"], "t1");
    let job = compared(&client, "t1", None);
    assert_eq!(result(&job)["state"], "succeeded", "{job}");
    assert_eq!(result(&restore(&client, "t1"))["checkpoint"], "t1");

    let log = oplog(bench.fixture.home.path());
    let of = |method: &str| -> Vec<&Value> {
        log.iter().filter(|line| line["method"] == method).collect()
    };
    assert_eq!(of("target.checkpoint").len(), 1);
    assert_eq!(of("target.checkpoint")[0]["result"], "ok");
    // The same wording as `env.checkpoint` and `env.restore` get: what was
    // asked, an arrow, the save point in the answer.
    assert_eq!(
        of("target.checkpoint")[0]["summary"],
        "checkpoint: dev -> t1"
    );
    assert_eq!(of("target.restore").len(), 1);
    assert_eq!(of("target.restore")[0]["summary"], "restore: t1 -> t1");
    assert_eq!(of("target.diff").len(), 1);
    assert_eq!(of("target.diff")[0]["summary"], "diff: t1");
    assert!(
        of("target.diff")[0]["job"].is_string(),
        "the record of a comparison names its job: {}",
        of("target.diff")[0]
    );
}

/// A user in control stops all three, like every recorded method (the
/// control tests go through the registry); the comparison is named here
/// because it only reads and one might expect it to pass.
#[test]
fn a_user_in_control_stops_the_agent_from_comparing_too() {
    let (_bench, client) = Bench::stopped("saves-control");
    assert_eq!(result(&checkpoint(&client))["checkpoint"], "t1");
    let taken = client.call("env.takeover", json!({"env": "dev"}));
    assert!(taken.get("result").is_some(), "{taken}");

    for (method, params) in [
        ("target.checkpoint", json!({"env": "dev"})),
        ("target.restore", json!({"env": "dev", "checkpoint": "t1"})),
        ("target.diff", json!({"env": "dev", "from": "t1"})),
    ] {
        let refused = client.call_as(method, params, "agent");
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_USER_IN_CONTROL",
            "{method}: {refused}"
        );
    }
    assert_eq!(jobs_of_kind(&client, "target.diff"), 0);
    // The user themself still can.
    let job = compared(&client, "t1", None);
    assert_eq!(result(&job)["state"], "succeeded", "{job}");
}
