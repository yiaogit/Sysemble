//! `verify.run` of a `check/v2` definition through the socket (contract N9,
//! N10, N11; design 0014 §11–§12): several targets and a network in the
//! verifier, a matrix of two cells, the evidence of each.

mod support;
mod val_support;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::change::ProbeOutcome;
use sysemble_runtime::target::FakeTarget;
use val_support::ValExecutor;

const IMAGE: &[u8] = b"not a real disk image, but the same bytes every time\n";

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
matrix:
  server.memory_mb: [256, 512]
"#;

struct Bench {
    _runtime: sysemble_runtime::RuntimeHandle,
    _fixture: Fixture,
    _driver: Arc<FakeTarget>,
    _executor: Arc<ValExecutor>,
}

fn new(tag: &str) -> (Bench, Client) {
    with_limit(tag, None)
}

fn with_limit(tag: &str, max_memory_mb: Option<u64>) -> (Bench, Client) {
    let fixture = Fixture::new(tag);
    val_support::write_runtime_key(fixture.home.path());
    let driver = Arc::new(FakeTarget::new());
    let executor = ValExecutor::new("");
    let mut config = fixture.config().with_target_driver(driver.clone());
    config.executor = executor.clone();
    if let Some(limit) = max_memory_mb {
        config.limits.max_memory_mb = limit;
    }
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    fs::create_dir_all(fixture.repo.join("out")).unwrap();
    fs::write(fixture.repo.join("out/disk.img"), IMAGE).unwrap();
    fs::write(fixture.repo.join("server.yaml"), target(256)).unwrap();
    fs::write(fixture.repo.join("client.yaml"), target(256)).unwrap();
    fs::write(fixture.repo.join("check.yaml"), CHECK).unwrap();
    driver.set_work_file("/work/out/disk.img", IMAGE);
    driver.answer_probe("10.80.0.2".parse().unwrap(), 8080, ProbeOutcome::Open);
    driver
        .sibling("client")
        .set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
    (
        Bench {
            _fixture: fixture,
            _runtime: runtime,
            _driver: driver,
            _executor: executor,
        },
        client,
    )
}

fn evidence_dir(client: &Client, id: &str) -> PathBuf {
    let got = client.call("evidence.get", json!({"id": id}));
    PathBuf::from(
        result(&got)["dir"]
            .as_str()
            .unwrap_or_else(|| panic!("no dir in {got}")),
    )
}

#[test]
fn each_cell_is_a_verdict_of_two_targets_and_a_network_with_its_own_evidence() {
    let (_bench, client) = new("m3v-matrix");
    let started = client.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    let job = result(&started)["job"]
        .as_str()
        .unwrap_or_else(|| panic!("no job in {started}"))
        .to_string();
    let waited = result(&client.wait_job(&job, 120)).clone();
    let outcome = &waited["result"];
    assert_eq!(outcome["verdict"], "pass", "{waited}");
    let cells = outcome["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 2);
    for cell in cells {
        // Revision 4: how long the cell took, and how much was the verdict.
        let elapsed = cell["elapsed_ms"].as_u64().expect("elapsed_ms");
        let verdict = cell["verdict_ms"].as_u64().expect("verdict_ms");
        assert!(elapsed >= verdict, "{cell}");
    }
    let ids: Vec<String> = cells
        .iter()
        .map(|cell| cell["evidence"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["e1", "e2"]);

    for (index, id) in ids.iter().enumerate() {
        let dir = evidence_dir(&client, id);
        for name in ["server", "client"] {
            let written = fs::read_to_string(dir.join(format!("targets/{name}/target.yaml")))
                .unwrap_or_else(|error| panic!("{id} {name}: {error}"));
            assert!(!written.contains("test-only-password"), "{written}");
            assert!(written.contains("<redacted>"), "{written}");
        }
        assert!(!dir.join("target.yaml").exists());
        let manifest: Value =
            serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        let names: Vec<&str> = manifest["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|target| target["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["client", "server"]);
        assert_eq!(manifest["targets"][0]["interfaces"][0]["net"], "lan");
        assert_eq!(
            manifest["networks"],
            json!([{"name": "lan", "subnet": "10.80.0.0/24"}])
        );
        assert_eq!(manifest["matrix"]["job"], job.as_str());
        assert_eq!(manifest["matrix"]["cell"], index + 1);
        assert_eq!(manifest["matrix"]["cells"], 2);
        assert_eq!(
            manifest["matrix"]["values"]["server.memory_mb"],
            if index == 0 { 256 } else { 512 }
        );
        let steps = manifest["runs"][0]["steps"].as_array().unwrap();
        assert_eq!(steps[0]["target"], "server");
        assert_eq!(steps[2]["probe"]["outcome"], "open");
    }
    let listed = client.call("evidence.list", json!({"job": job}));
    assert_eq!(
        result(&listed)["evidence"].as_array().unwrap().len(),
        2,
        "{listed}"
    );
    let verified = client.call("evidence.verify", json!({}));
    assert!(verified.get("result").is_some(), "{verified}");
}

#[test]
fn the_command_line_kept_is_the_one_of_the_first_start() {
    // Two runs: the second starts both targets anew, with another command
    // line; the evidence keeps the first (design 0014 §11.3).
    let (bench, client) = new("m3v-argv");
    let check = CHECK.replace("matrix:\n  server.memory_mb: [256, 512]\n", "repeat: 2\n");
    fs::write(bench._fixture.repo.join("check.yaml"), check).unwrap();
    let started = client.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    let job = result(&started)["job"]
        .as_str()
        .unwrap_or_else(|| panic!("no job in {started}"))
        .to_string();
    let waited = result(&client.wait_job(&job, 120)).clone();
    let outcome = &waited["result"];
    assert_eq!(outcome["verdict"], "pass", "{waited}");
    assert_eq!(outcome["runs"].as_array().unwrap().len(), 2, "{waited}");
    let id = outcome["evidence"].as_str().unwrap().to_string();
    let dir = evidence_dir(&client, &id);
    let manifest: Value =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let server = manifest["targets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["name"] == "server")
        .unwrap();
    let kept = server["argv"]
        .as_array()
        .unwrap_or_else(|| panic!("no argv in {server}"))
        .iter()
        .filter_map(Value::as_str)
        .find(|word| word.starts_with("instance="))
        .unwrap_or_else(|| panic!("no instance in {server}"))
        .to_string();
    let last = bench
        ._driver
        .sibling("server")
        .launch()
        .map(|launch| format!("instance={}", launch.instance))
        .unwrap_or_default();
    assert!(!last.is_empty());
    assert_ne!(
        kept, last,
        "the evidence keeps the last start's command line"
    );
}

#[test]
fn a_target_on_a_network_comes_back_after_a_power_cut() {
    // The scenario of contract N14 item 9 cuts the server's power and
    // boots it again: the boot after the cut must find the network of the
    // execution (it is made again first, N5), on the same slot.
    let (bench, client) = new("m3v-cut");
    let check = CHECK
        .replace("matrix:\n  server.memory_mb: [256, 512]\n", "")
        .replace(
            "  - assert: {port: {net: lan, address: 10.80.0.2, port: 8080}}\n",
            "  - fault: {power_cut: {target: server, after_s: 0}}\n  - boot: {target: server}\n  - assert: {port: {net: lan, address: 10.80.0.2, port: 8080}}\n",
        );
    fs::write(bench._fixture.repo.join("check.yaml"), check).unwrap();
    let started = client.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    let job = result(&started)["job"]
        .as_str()
        .unwrap_or_else(|| panic!("no job in {started}"))
        .to_string();
    let waited = result(&client.wait_job(&job, 120)).clone();
    let outcome = &waited["result"];
    assert_eq!(outcome["verdict"], "pass", "{waited}");
    let kinds: Vec<(String, String)> = outcome["runs"][0]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| {
            (
                step["kind"].as_str().unwrap().to_string(),
                step["verdict"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        kinds.iter().filter(|(kind, _)| kind == "boot").count(),
        3,
        "{kinds:?}"
    );
    assert!(
        kinds.iter().all(|(_, verdict)| verdict == "pass"),
        "{kinds:?}"
    );
}

#[test]
fn a_cell_has_the_room_of_its_verifier_and_one_without_room_says_so() {
    // The workspace, and a verifier of 2048 MiB but not one of 2304.
    let (bench, client) = with_limit("m3v-room", Some(4096 + 2048 + 100));
    let check = CHECK.replace("[256, 512]", "[256, 1024]");
    fs::write(bench._fixture.repo.join("check.yaml"), check).unwrap();
    bench._driver.sibling("client").set_command(
        "cat /etc/version",
        b"1.0\n",
        b"",
        0,
        Duration::from_secs(2),
    );
    let started = client.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    let job = result(&started)["job"].as_str().unwrap().to_string();
    let taking = || taking_memory(&client, &bench._fixture.repo);
    let expected = format!("dev (4096 MiB), verdict:{job} (2048 MiB)");
    assert!(
        wait_until(Duration::from_secs(20), || taking() == expected),
        "{}",
        taking()
    );
    let waited = result(&client.wait_job(&job, 120)).clone();
    let cells = waited["result"]["cells"].as_array().unwrap();
    assert_eq!(cells[0]["verdict"], "pass", "{waited}");
    assert_eq!(cells[1]["not_started"], "budget", "{waited}");
    assert_eq!(taking(), "dev (4096 MiB)");
}
