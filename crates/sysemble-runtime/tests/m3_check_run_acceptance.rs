//! `check.run` of a `check/v2` definition through the socket, with the
//! stand-in driver (contract N9, N10; design 0013 §10.4): several targets,
//! a named network made for the run, the port assertion, what is in the
//! workspace already, what a self-test leaves, a matrix.

mod support;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::change::ProbeOutcome;
use sysemble_runtime::target::FakeTarget;

fn target(memory_mb: u64) -> String {
    format!(
        "apiVersion: sysemble.dev/target/v2\nimage: out/disk.img\narch: x86_64\nmemory_mb: {memory_mb}\nnetworks:\n  - {{name: lan}}\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n"
    )
}

const CHECK: &str = r#"apiVersion: sysemble.dev/check/v2
networks:
  lan: {subnet: 10.80.0.0/24}
targets:
  server: server.yaml
  client: client.yaml
steps:
  - boot: {target: server}
  - boot: {target: client}
  - assert: {port: {net: lan, address: 10.80.0.2, port: 8080}}
  - assert: {target: client, exec: "cat /etc/version", expect_stdout: "1.0"}
"#;

struct Bench {
    fixture: Fixture,
    _runtime: sysemble_runtime::RuntimeHandle,
    driver: Arc<FakeTarget>,
}

impl Bench {
    fn new(tag: &str) -> (Self, Client) {
        let fixture = Fixture::new(tag);
        let driver = Arc::new(FakeTarget::new());
        let config = fixture.config().with_target_driver(driver.clone());
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let waited = client.up("dev", &fixture.repo, json!({"memory_mb": 4096}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::write(fixture.repo.join("server.yaml"), target(512)).unwrap();
        fs::write(fixture.repo.join("client.yaml"), target(512)).unwrap();
        fs::write(fixture.repo.join("check.yaml"), CHECK).unwrap();
        driver.answer_probe("10.80.0.2".parse().unwrap(), 8080, ProbeOutcome::Open);
        driver
            .sibling("client")
            .set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
        (
            Self {
                fixture,
                _runtime: runtime,
                driver,
            },
            client,
        )
    }

    fn targets(&self) -> std::path::PathBuf {
        self.fixture.home.path().join("targets/dev")
    }

    fn networks(&self) -> Value {
        serde_json::from_slice(&fs::read(self.targets().join("networks.json")).unwrap()).unwrap()
    }

    fn record(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.targets().join(name).join("target.json")).unwrap())
            .unwrap()
    }
}

fn start(client: &Client) -> Value {
    client.call("check.run", json!({"env": "dev", "file": "check.yaml"}))
}

fn ran(client: &Client) -> Value {
    let started = start(client);
    let job = result(&started)["job"]
        .as_str()
        .unwrap_or_else(|| panic!("no job in {started}"))
        .to_string();
    result(&client.wait_job(&job, 60)).clone()
}

#[test]
fn two_targets_and_a_network_run_to_a_pass_and_stay_as_they_ended() {
    let (bench, client) = Bench::new("m3c-pass");
    let job = ran(&client);
    assert_eq!(job["result"]["verdict"], "pass", "{job}");
    let steps = job["result"]["runs"][0]["steps"].as_array().unwrap();
    assert_eq!(steps[0]["target"], "server");
    assert_eq!(steps[1]["target"], "client");
    assert_eq!(steps[2]["probe"]["outcome"], "open");
    assert!(steps[2].get("target").is_none_or(Value::is_null));
    // The network was made for the run, and is the self-test's.
    let networks = bench.networks();
    assert_eq!(networks["networks"][0]["name"], "lan");
    assert_eq!(networks["networks"][0]["made_by"], "check");
    let calls = bench.driver.net_calls();
    assert!(calls.contains(&"net up 1".to_string()), "{calls:?}");
    assert!(
        calls.contains(&"net probe 1 10.80.0.2:8080".to_string()),
        "{calls:?}"
    );
    // The targets stay as they ended, the self-test's, on the network.
    for name in ["server", "client"] {
        let record = bench.record(name);
        assert_eq!(record["made_by"], "check", "{name}");
        assert_eq!(record["nics"][0]["net"], "lan", "{name}");
    }
    let listed = client.call("target.status", json!({"env": "dev", "name": "client"}));
    assert_eq!(result(&listed)["state"], "running");

    // The next run replaces all of it: the network is made again.
    let again = ran(&client);
    assert_eq!(again["result"]["verdict"], "pass", "{again}");
    // (Each target's start asks for its network again: that changes
    // nothing when it is there.)
    let calls = bench.driver.net_calls();
    assert_eq!(
        calls.iter().filter(|call| *call == "net down 1").count(),
        1,
        "{calls:?}"
    );
    let down = calls.iter().position(|call| call == "net down 1").unwrap();
    assert_eq!(calls[down + 1], "net up 1", "{calls:?}");
}

#[test]
fn a_target_or_a_network_an_agent_made_is_not_replaced() {
    let (bench, client) = Bench::new("m3c-busy");
    // An agent's network of the same name.
    fs::create_dir_all(bench.targets()).unwrap();
    fs::write(
        bench.targets().join("networks.json"),
        json!({"version": 1, "networks": [
            {"name": "lan", "subnet": "10.80.0.0/24", "id": 1, "attach": false, "made_by": "agent"}
        ]})
        .to_string(),
    )
    .unwrap();
    let refused = start(&client);
    assert_eq!(error_code(&refused), "SYSEMBLE_BUSY", "{refused}");
    assert!(refused["error"]["next"]
        .as_str()
        .unwrap()
        .contains("net rm dev lan"));
    fs::remove_file(bench.targets().join("networks.json")).unwrap();

    // An agent's target of a name the definition uses.
    fs::write(
        bench.fixture.repo.join("lone.yaml"),
        target(256).replace("networks:\n  - {name: lan}\n", ""),
    )
    .unwrap();
    let up = client.call(
        "target.up",
        json!({"env": "dev", "name": "server", "file": "lone.yaml"}),
    );
    assert!(up.get("result").is_some(), "{up}");
    let refused = start(&client);
    assert_eq!(error_code(&refused), "SYSEMBLE_BUSY", "{refused}");
    assert!(refused["error"]["next"]
        .as_str()
        .unwrap()
        .contains("--name server"));
}

#[test]
fn targets_that_do_not_fit_together_are_refused_before_a_job() {
    let (bench, client) = Bench::new("m3c-budget");
    fs::write(bench.fixture.repo.join("server.yaml"), target(2048)).unwrap();
    fs::write(bench.fixture.repo.join("client.yaml"), target(2048)).unwrap();
    let refused = start(&client);
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_BUDGET_EXCEEDED",
        "{refused}"
    );
}

#[test]
fn a_matrix_runs_each_cell_and_one_that_does_not_fit_is_recorded() {
    let (bench, client) = Bench::new("m3c-matrix");
    fs::write(
        bench.fixture.repo.join("check.yaml"),
        format!("{CHECK}matrix:\n  server.memory_mb: [256, 3500]\n  client.cpus: [1, 2]\n"),
    )
    .unwrap();
    let job = ran(&client);
    let cells = job["result"]["cells"]
        .as_array()
        .unwrap_or_else(|| panic!("{job}"));
    assert_eq!(cells.len(), 4);
    let started: Vec<&Value> = cells
        .iter()
        .filter(|cell| cell["not_started"].is_null())
        .collect();
    assert_eq!(started.len(), 2, "{cells:?}");
    assert!(started.iter().all(|cell| cell["verdict"] == "pass"));
    let budget: Vec<&Value> = cells
        .iter()
        .filter(|cell| cell["not_started"] == "budget")
        .collect();
    assert_eq!(budget.len(), 2, "{cells:?}");
    // Not every cell passed: the matrix has no conclusion (N10).
    assert_eq!(job["result"]["verdict"], "inconclusive");
    assert_eq!(cells[0]["settings"][0]["field"], "memory_mb");
    assert!(job["result"]["runs"].as_array().unwrap().is_empty());
}

#[test]
fn a_target_on_a_network_comes_back_after_a_power_cut() {
    // As in a verdict: the boot after the cut makes the self-test's network
    // again first and keeps the target's slot (contract N5).
    let (bench, client) = Bench::new("m3c-cut");
    let check = CHECK.replace(
        "  - assert: {port: {net: lan, address: 10.80.0.2, port: 8080}}\n",
        "  - fault: {power_cut: {target: server, after_s: 0}}\n  - boot: {target: server}\n  - assert: {port: {net: lan, address: 10.80.0.2, port: 8080}}\n",
    );
    fs::write(bench.fixture.repo.join("check.yaml"), check).unwrap();
    let slot_of = |bench: &Bench| bench.record("server")["slot"].clone();
    let started = client.call("check.run", json!({"env": "dev", "file": "check.yaml"}));
    let job = result(&started)["job"]
        .as_str()
        .unwrap_or_else(|| panic!("no job in {started}"))
        .to_string();
    let waited = result(&client.wait_job(&job, 120)).clone();
    assert_eq!(waited["result"]["verdict"], "pass", "{waited}");
    let boots = waited["result"]["runs"][0]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|step| step["kind"] == "boot" && step["verdict"] == "pass")
        .count();
    assert_eq!(boots, 3, "{waited}");
    assert_eq!(slot_of(&bench), json!(1), "the server kept its slot");
    assert!(
        bench.driver.networks().contains_key(&1),
        "{:?}",
        bench.driver.net_calls()
    );
}
