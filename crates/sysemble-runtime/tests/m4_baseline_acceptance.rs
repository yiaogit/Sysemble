//! Baselines through the socket (M4 contract Q8, revision 3; Q15 item 9):
//! a verdict with a baseline on the stand-in stack, its deviations, the
//! overall result, and waivers through the waiver gate.

mod support;
mod val_support;

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::FakeTarget;
use val_support::ValExecutor;

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";
const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n";
const IMAGE: &[u8] = b"not a real disk image, but the same bytes every time\n";

fn baseline(root: &Path) {
    let dir = root.join("mini");
    fs::create_dir_all(dir.join("checks")).unwrap();
    fs::write(
        dir.join("baseline.yaml"),
        "apiVersion: sysemble.dev/baseline/v1\nname: mini\ndescription: a test baseline\nchecks: [ok, bad, web]\n",
    )
    .unwrap();
    fs::write(
        dir.join("checks/ok.yaml"),
        "apiVersion: sysemble.dev/check/v2\ntargets: [main]\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n",
    )
    .unwrap();
    fs::write(
        dir.join("checks/bad.yaml"),
        "apiVersion: sysemble.dev/check/v2\ntargets: [main]\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"2.0\"}\n",
    )
    .unwrap();
    fs::write(
        dir.join("checks/web.yaml"),
        "apiVersion: sysemble.dev/check/v2\ntargets: [web]\nsteps:\n  - boot: {}\n",
    )
    .unwrap();
}

struct Bench {
    fixture: Fixture,
    _runtime: sysemble_runtime::RuntimeHandle,
    _driver: Arc<FakeTarget>,
    client: Client,
}

impl Bench {
    fn new(tag: &str) -> Self {
        let fixture = Fixture::new(tag);
        val_support::write_runtime_key(fixture.home.path());
        let baselines = fixture.home.path().join("app-baselines");
        baseline(&baselines);
        let driver = Arc::new(FakeTarget::new());
        let mut config = fixture.config().with_target_driver(driver.clone());
        config.executor = ValExecutor::new("");
        config.baselines = Some(baselines);
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let waited = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::create_dir_all(fixture.repo.join("out")).unwrap();
        fs::write(fixture.repo.join("out/disk.img"), IMAGE).unwrap();
        fs::write(fixture.repo.join("target.yaml"), TARGET).unwrap();
        fs::write(fixture.repo.join("check.yaml"), CHECK).unwrap();
        driver.set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
        driver.set_work_file("/work/out/disk.img", IMAGE);
        Bench {
            fixture,
            _runtime: runtime,
            _driver: driver,
            client,
        }
    }

    fn manifest(&self, id: &str) -> Value {
        serde_json::from_slice(
            &fs::read(
                self.fixture
                    .home
                    .path()
                    .join("evidence")
                    .join(id)
                    .join("manifest.json"),
            )
            .unwrap(),
        )
        .unwrap()
    }

    fn waive(&self, job: &str, deviation: &str) -> Value {
        self.client.call_as(
            "baseline.waive",
            json!({"job": job, "deviation": deviation, "reason": "known and accepted"}),
            "agent",
        )
    }

    fn approve(&self, held: &str, auth: bool) -> Value {
        let mut params = json!({"job": held, "decision": "approve", "note": "fine for this run"});
        if auth {
            params["auth"] = json!("device_owner");
        }
        self.client.call_as("approval.decide", params, "user")
    }
}

#[test]
fn a_verdict_with_a_baseline_lists_deviations_and_waivers_change_the_overall_result() {
    let bench = Bench::new("m4a-baseline");
    let client = &bench.client;

    // The baselines, by name only.
    let listed = client.call_as("baseline.list", json!({}), "agent");
    assert_eq!(
        listed["result"]["baselines"],
        json!([{"name": "mini", "description": "a test baseline", "checks": ["ok", "bad", "web"]}])
    );
    let shown = client.call_as("baseline.show", json!({"name": "mini"}), "agent");
    assert_eq!(shown["result"]["checks"][1]["name"], "bad");
    assert!(shown["result"]["checks"][1]["text"]
        .as_str()
        .unwrap()
        .contains("2.0"));
    for name in ["nope", "../mini"] {
        let answer = client.call_as("baseline.show", json!({"name": name}), "agent");
        assert!(
            matches!(
                error_code(&answer),
                "SYSEMBLE_NOT_FOUND" | "SYSEMBLE_INVALID_ARGUMENT"
            ),
            "{answer}"
        );
    }
    let unknown = client.call_as(
        "verify.run",
        json!({"env": "dev", "file": "check.yaml", "baseline": "nope"}),
        "agent",
    );
    assert_eq!(error_code(&unknown), "SYSEMBLE_NOT_FOUND", "{unknown}");

    // The verdict: the agent's check passes; then the baseline's three.
    let started = client.call_as(
        "verify.run",
        json!({"env": "dev", "file": "check.yaml", "baseline": "mini"}),
        "agent",
    );
    let job = started["result"]["job"]
        .as_str()
        .unwrap_or_else(|| panic!("{started}"))
        .to_string();
    let waited = client.wait_job(&job, 90);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let result = &waited["result"]["result"];
    assert_eq!(result["verdict"], "pass", "{result}");
    assert_eq!(result["evidence"], "e1");
    let run = &result["baseline"];
    assert_eq!(run["name"], "mini");
    assert_eq!(
        run["checks"],
        json!([
            {"name": "ok", "verdict": "pass", "reason": null, "evidence": "e2"},
            {"name": "bad", "verdict": "fail", "reason": null, "evidence": "e3"},
            {"name": "web", "verdict": "inconclusive", "reason": "baseline_target_missing", "evidence": null}
        ])
    );
    let ids: Vec<&str> = run["deviations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|deviation| deviation["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["bad:2", "web:0"]);
    // The baseline's evidence: same origin as the agent's, labelled, no
    // file name of the agent's.
    let own = bench.manifest("e1");
    for id in ["e2", "e3"] {
        let manifest = bench.manifest(id);
        assert_eq!(manifest["origin"], own["origin"], "{id}");
        assert_eq!(manifest["baseline"]["job"], job);
        assert_eq!(manifest["baseline"]["name"], "mini");
        assert!(manifest["inputs"].get("check_file").is_none(), "{manifest}");
        // The same copy of the image.
        assert_eq!(manifest["inputs"]["files"], own["inputs"]["files"]);
    }
    assert_eq!(bench.manifest("e3")["baseline"]["check"], "bad");
    // In the list too: the agent's row names its file, the baseline's none.
    let listed = client.call_as("evidence.list", json!({"job": job}), "agent");
    let files: Vec<&Value> = listed["result"]["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["check_file"])
        .collect();
    assert_eq!(
        files,
        [&json!("check.yaml"), &Value::Null, &Value::Null],
        "{listed}"
    );

    // The overall result: a failing deviation not waived.
    let now = client.call_as("baseline.result", json!({"job": job}), "agent");
    assert_eq!(now["result"]["own_verdict"], "pass", "{now}");
    assert_eq!(now["result"]["overall"], "fail");

    // A waiver waits for the user, and only one at a time.
    let asked = bench.waive(&job, "bad:2");
    assert_eq!(error_code(&asked), "SYSEMBLE_APPROVAL_REQUIRED", "{asked}");
    assert_eq!(asked["error"]["details"]["gate"], "waiver");
    let held = asked["error"]["details"]["job"]
        .as_str()
        .unwrap()
        .to_string();
    let again = bench.waive(&job, "bad:2");
    assert_eq!(error_code(&again), "SYSEMBLE_INVALID_ARGUMENT", "{again}");
    assert_eq!(again["error"]["details"]["job"], held);
    // Approving a waiver needs the device owner.
    let bare = bench.approve(&held, false);
    assert_eq!(error_code(&bare), "SYSEMBLE_INVALID_ARGUMENT", "{bare}");
    let approved = bench.approve(&held, true);
    assert!(approved.get("error").is_none(), "{approved}");
    let done = client.wait_job(&held, 20);
    assert_eq!(done["result"]["state"], "succeeded", "{done}");
    assert_eq!(
        done["result"]["result"],
        json!({"job": job, "deviation": "bad:2", "waived": true})
    );
    let now = client.call_as("baseline.result", json!({"job": job}), "agent");
    let waived = &now["result"]["deviations"][0];
    assert_eq!(waived["waiver"]["reason"], "known and accepted");
    assert_eq!(waived["waiver"]["note"], "fine for this run");
    // The check that could not be judged keeps it from passing.
    assert_eq!(now["result"]["overall"], "inconclusive");
    let asked = bench.waive(&job, "web:0");
    let held = asked["error"]["details"]["job"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(bench.approve(&held, true).get("error").is_none());
    client.wait_job(&held, 20);
    let now = client.call_as("baseline.result", json!({"job": job}), "agent");
    assert_eq!(now["result"]["overall"], "pass", "{now}");
    // The job's own result is as it was written.
    let status = client.call("job.status", json!({"job": job}));
    assert_eq!(
        status["result"]["result"]["baseline"]["deviations"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // What cannot be waived.
    let twice = bench.waive(&job, "bad:2");
    assert_eq!(error_code(&twice), "SYSEMBLE_INVALID_ARGUMENT", "{twice}");
    let missing = bench.waive(&job, "bad:9");
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND", "{missing}");
    let up_job = client.call("job.list", json!({}))["result"]["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "env.up")
        .unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    for answer in [
        bench.waive(&up_job, "bad:2"),
        client.call_as("baseline.result", json!({"job": up_job}), "agent"),
    ] {
        assert_eq!(error_code(&answer), "SYSEMBLE_INVALID_ARGUMENT", "{answer}");
    }
}

/// A target on a network of the agent's check: the baseline's checks take
/// the network's declaration with the target (design 0019 §2), and their
/// evidence shows the same network.
#[test]
fn a_baseline_check_takes_the_network_its_borrowed_target_is_on() {
    let bench = Bench::new("m4a-baseline-net");
    let client = &bench.client;
    fs::write(
        bench.fixture.repo.join("lan-target.yaml"),
        "apiVersion: sysemble.dev/target/v2\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\nnetworks:\n  - {name: lan}\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n",
    )
    .unwrap();
    fs::write(
        bench.fixture.repo.join("lan-check.yaml"),
        "apiVersion: sysemble.dev/check/v2\nnetworks:\n  lan: {subnet: 10.81.0.0/24}\ntargets:\n  main: lan-target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n",
    )
    .unwrap();
    let started = client.call_as(
        "verify.run",
        json!({"env": "dev", "file": "lan-check.yaml", "baseline": "mini"}),
        "agent",
    );
    let job = started["result"]["job"]
        .as_str()
        .unwrap_or_else(|| panic!("{started}"))
        .to_string();
    let waited = client.wait_job(&job, 90);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let result = &waited["result"]["result"];
    assert_eq!(result["verdict"], "pass", "{result}");
    assert_eq!(
        result["baseline"]["checks"],
        json!([
            {"name": "ok", "verdict": "pass", "reason": null, "evidence": "e2"},
            {"name": "bad", "verdict": "fail", "reason": null, "evidence": "e3"},
            {"name": "web", "verdict": "inconclusive", "reason": "baseline_target_missing", "evidence": null}
        ])
    );
    let lan = json!([{"name": "lan", "subnet": "10.81.0.0/24"}]);
    for id in ["e1", "e2", "e3"] {
        assert_eq!(bench.manifest(id)["networks"], lan, "{id}");
    }
}
