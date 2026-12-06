//! Several targets in one workspace through the socket (contract N4, N5;
//! design 0008 §8.1, §8.6): addressing by name, numbers and ports, the
//! memory of the ones running, networks made before a target starts on
//! them, the move of an M2 target to `main`. The driver is the in-memory
//! stand-in; the networks are written into the host's list directly
//! (`net.create` is not part of this).

mod support;

use std::fs;
use std::sync::Arc;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::FakeTarget;

struct Bench {
    fixture: Fixture,
    runtime: sysemble_runtime::RuntimeHandle,
    driver: Arc<FakeTarget>,
}

fn definition(memory_mb: u64, nets: &[&str]) -> String {
    let mut text = format!(
        "apiVersion: sysemble.dev/target/v2\nimage: out/disk.img\narch: x86_64\nmemory_mb: {memory_mb}\naccess:\n  ssh:\n    user: dev\n    key: keys/id\n"
    );
    if !nets.is_empty() {
        text.push_str("networks:\n");
        for net in nets {
            text.push_str(&format!("  - {{name: {net}}}\n"));
        }
    }
    text
}

impl Bench {
    /// A ready workspace `dev` of 4096 MiB.
    fn new(tag: &str) -> (Bench, Client) {
        let fixture = Fixture::new(tag);
        let driver = Arc::new(FakeTarget::new());
        let config = fixture.config().with_target_driver(driver.clone());
        let runtime = fixture.start_with(config, true, false, None);
        let bench = Bench {
            fixture,
            runtime,
            driver,
        };
        let client = Client::new(bench.runtime.socket_path());
        let waited = client.up("dev", &bench.fixture.repo, json!({"memory_mb": 4096}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        (bench, client)
    }

    fn write(&self, file: &str, text: &str) {
        fs::write(self.fixture.repo.join(file), text).unwrap();
    }

    fn targets(&self) -> std::path::PathBuf {
        self.fixture.home.path().join("targets/dev")
    }

    /// Put networks into the host's list as `net.create` would.
    fn networks(&self, list: Value) {
        fs::create_dir_all(self.targets()).unwrap();
        fs::write(
            self.targets().join("networks.json"),
            serde_json::to_vec(&json!({"version": 1, "networks": list})).unwrap(),
        )
        .unwrap();
    }

    fn record(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.targets().join(name).join("target.json")).unwrap())
            .unwrap()
    }
}

fn ok(frame: &Value) -> &Value {
    assert!(frame.get("result").is_some(), "expected a result: {frame}");
    &frame["result"]
}

fn up(client: &Client, name: Option<&str>, file: &str) -> Value {
    let mut params = json!({"env": "dev", "file": file});
    if let Some(name) = name {
        params["name"] = json!(name);
    }
    client.call("target.up", params)
}

#[test]
fn targets_are_addressed_by_name_and_without_one_only_when_there_is_one() {
    let (bench, client) = Bench::new("m3t-names");
    bench.write("a.yaml", &definition(512, &[]));
    // Without a name a new target is `main`, and `main` is what M2 had.
    ok(&up(&client, None, "a.yaml"));
    assert!(bench.targets().join("main/target.json").is_file());
    assert_eq!(bench.record("main")["slot"], 1);
    ok(&client.call("target.status", json!({"env": "dev"})));

    ok(&up(&client, Some("server"), "a.yaml"));
    assert_eq!(bench.record("server")["slot"], 2);
    // The second one has its own port and its own stand-in.
    let launch = bench.driver.sibling("server").launch().unwrap();
    assert_eq!(launch.ssh_host_port, Some(2223));
    assert_eq!(bench.driver.launch().unwrap().ssh_host_port, Some(2222));

    let ambiguous = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(error_code(&ambiguous), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(
        ambiguous["error"]["message"]
            .as_str()
            .unwrap()
            .contains("main, server"),
        "{ambiguous}"
    );
    ok(&client.call("target.status", json!({"env": "dev", "name": "server"})));
    let absent = client.call("target.status", json!({"env": "dev", "name": "client"}));
    assert_eq!(error_code(&absent), "SYSEMBLE_NOT_FOUND");
    let bad = client.call("target.status", json!({"env": "dev", "name": "Server"}));
    assert_eq!(error_code(&bad), "SYSEMBLE_INVALID_ARGUMENT");

    // A name that is taken.
    let taken = up(&client, Some("server"), "a.yaml");
    assert_eq!(error_code(&taken), "SYSEMBLE_BUSY");
    assert!(
        taken["error"]["next"]
            .as_str()
            .unwrap()
            .contains("--name server"),
        "{taken}"
    );

    // Down one; the other is then the only one.
    let down = client.call("target.down", json!({"env": "dev", "name": "main"}));
    assert_eq!(ok(&down)["was"], "running");
    ok(&client.call("target.status", json!({"env": "dev"})));
    // Down a name that is not there: not found (N8).
    let gone = client.call("target.down", json!({"env": "dev", "name": "main"}));
    assert_eq!(error_code(&gone), "SYSEMBLE_NOT_FOUND");
    ok(&client.call("target.down", json!({"env": "dev"})));
    // None left: down without a name is still a success (M2 L5).
    let nothing = client.call("target.down", json!({"env": "dev"}));
    assert_eq!(ok(&nothing)["was"], Value::Null);
}

#[test]
fn a_new_target_takes_the_smallest_free_number_and_a_ninth_is_refused() {
    let (bench, client) = Bench::new("m3t-slots");
    bench.write("small.yaml", &definition(128, &[]));
    for (index, name) in ["t1", "t2", "t3"].iter().enumerate() {
        ok(&up(&client, Some(name), "small.yaml"));
        assert_eq!(bench.record(name)["slot"], index + 1);
    }
    ok(&client.call("target.down", json!({"env": "dev", "name": "t2"})));
    ok(&up(&client, Some("t4"), "small.yaml"));
    assert_eq!(bench.record("t4")["slot"], 2);
    for name in ["t5", "t6", "t7", "t8", "t9"] {
        ok(&up(&client, Some(name), "small.yaml"));
    }
    let ninth = up(&client, Some("t10"), "small.yaml");
    assert_eq!(error_code(&ninth), "SYSEMBLE_BUDGET_EXCEEDED", "{ninth}");
    // A stopped one still holds its number.
    ok(&client.call(
        "target.down",
        json!({"env": "dev", "name": "t1", "keep": true}),
    ));
    let still = up(&client, Some("t10"), "small.yaml");
    assert_eq!(error_code(&still), "SYSEMBLE_BUDGET_EXCEEDED");
}

#[test]
fn the_memory_of_the_targets_that_run_is_added_up() {
    let (bench, client) = Bench::new("m3t-memory");
    bench.write("big.yaml", &definition(2048, &[]));
    bench.write("huge.yaml", &definition(4000, &[]));
    // One alone too large: as M2.
    let alone = up(&client, Some("huge"), "huge.yaml");
    assert_eq!(error_code(&alone), "SYSEMBLE_INVALID_ARGUMENT");
    ok(&up(&client, Some("a"), "big.yaml"));
    // 2048 + 2048 > 4096 - 512.
    let two = up(&client, Some("b"), "big.yaml");
    assert_eq!(error_code(&two), "SYSEMBLE_BUDGET_EXCEEDED", "{two}");
    let message = two["error"]["message"].as_str().unwrap();
    assert!(message.contains("a 2048 MiB"), "{message}");
    assert!(!bench.targets().join("b").exists());
    // A stopped one does not count; starting it again does.
    ok(&client.call(
        "target.down",
        json!({"env": "dev", "name": "a", "keep": true}),
    ));
    ok(&up(&client, Some("b"), "big.yaml"));
    let again = client.call("target.up", json!({"env": "dev", "name": "a"}));
    assert_eq!(error_code(&again), "SYSEMBLE_BUDGET_EXCEEDED", "{again}");
}

#[test]
fn a_target_on_a_network_has_it_made_first_and_gets_a_tap_on_its_bridge() {
    let (bench, client) = Bench::new("m3t-nets");
    bench.write("lan.yaml", &definition(512, &["lan"]));
    let missing = up(&client, Some("server"), "lan.yaml");
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND");
    assert!(
        missing["error"]["next"]
            .as_str()
            .unwrap()
            .contains("net create"),
        "{missing}"
    );
    bench.networks(json!([
        {"name": "wan", "subnet": "10.81.0.0/24", "id": 1, "attach": false, "made_by": "agent"},
        {"name": "lan", "subnet": "10.80.0.0/24", "id": 2, "attach": true, "made_by": "check"}
    ]));
    ok(&up(&client, Some("server"), "lan.yaml"));
    assert_eq!(bench.driver.net_calls(), ["net up 2"]);
    assert_eq!(
        bench.driver.networks().get(&2),
        Some(&("10.80.0.0/24".to_string(), true))
    );
    let launch = bench.driver.sibling("server").launch().unwrap();
    let nics = launch.nics.unwrap();
    assert_eq!(nics.len(), 1);
    assert_eq!(
        (nics[0].tap.as_str(), nics[0].bridge.as_str()),
        ("sxt-1-1", "sxb-2")
    );
    assert_eq!(nics[0].mac, sysemble_api::default_mac("server", "lan"));
    let record = bench.record("server");
    assert_eq!(record["nics"][0]["net"], "lan");
    assert_eq!(record["launch_version"], 2);
    // The network a self-test made is the agent's now (N5).
    let list: Value =
        serde_json::from_slice(&fs::read(bench.targets().join("networks.json")).unwrap()).unwrap();
    assert_eq!(list["networks"][1]["made_by"], "agent");

    // The workspace lost its networks (restarted underneath): starting the
    // stopped target again makes them first.
    ok(&client.call(
        "target.down",
        json!({"env": "dev", "name": "server", "keep": true}),
    ));
    bench.driver.lose_networks();
    ok(&client.call("target.up", json!({"env": "dev", "name": "server"})));
    assert_eq!(bench.driver.net_calls(), ["net up 2", "net up 2"]);
    assert!(bench.driver.networks().contains_key(&2));
}

#[test]
fn two_interfaces_with_one_mac_on_one_network_are_refused() {
    let (bench, client) = Bench::new("m3t-mac");
    bench.networks(json!([
        {"name": "lan", "subnet": "10.80.0.0/24", "id": 1, "attach": false, "made_by": "agent"}
    ]));
    let fixed = format!(
        "{}networks:\n  - {{name: lan, mac: \"52:54:00:aa:bb:01\"}}\n",
        definition(256, &[])
    );
    bench.write("fixed.yaml", &fixed);
    ok(&up(&client, Some("one"), "fixed.yaml"));
    let two = up(&client, Some("two"), "fixed.yaml");
    assert_eq!(error_code(&two), "SYSEMBLE_INVALID_ARGUMENT", "{two}");
    assert!(two["error"]["message"].as_str().unwrap().contains("`one`"));
}

#[test]
fn an_m2_target_is_moved_to_main_on_first_use() {
    let (bench, client) = Bench::new("m3t-move");
    bench.write("a.yaml", &definition(256, &[]));
    ok(&up(&client, None, "a.yaml"));
    // Make it look like M2 left it: the record directly in the workspace's
    // directory, without the fields M3 adds.
    let main = bench.targets().join("main");
    let mut record = bench.record("main");
    for field in [
        "slot",
        "nics",
        "launch_version",
        "clock_offset_ms",
        "applied",
    ] {
        record.as_object_mut().unwrap().remove(field);
    }
    fs::write(
        main.join("target.json"),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    for entry in fs::read_dir(&main).unwrap() {
        let entry = entry.unwrap();
        fs::rename(entry.path(), bench.targets().join(entry.file_name())).unwrap();
    }
    fs::remove_dir(&main).unwrap();
    assert!(bench.targets().join("target.json").is_file());

    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(ok(&status)["state"], "running");
    assert!(bench.targets().join("main/target.json").is_file());
    assert!(!bench.targets().join("target.json").exists());
    assert_eq!(bench.record("main")["slot"], 1);
}

#[test]
fn a_wrong_definition_is_answered_before_a_list_of_networks_that_cannot_be_read() {
    // Design 0008 §8.6: the definition, its memory and the name come first;
    // the targets beside it and the networks are looked at after.
    let (bench, client) = Bench::new("m3t-order");
    fs::create_dir_all(bench.targets()).unwrap();
    fs::write(
        bench.targets().join("networks.json"),
        b"not a list of networks",
    )
    .unwrap();
    bench.write("bad.yaml", &format!("{}bogus: 1\n", definition(256, &[])));
    let answer = up(&client, Some("one"), "bad.yaml");
    assert_eq!(error_code(&answer), "SYSEMBLE_INVALID_ARGUMENT", "{answer}");
    bench.write("big.yaml", &definition(1_000_000, &[]));
    let answer = up(&client, Some("one"), "big.yaml");
    assert_eq!(error_code(&answer), "SYSEMBLE_INVALID_ARGUMENT", "{answer}");
    // A right definition then meets the list that cannot be read.
    bench.write("good.yaml", &definition(256, &[]));
    let answer = up(&client, Some("one"), "good.yaml");
    assert_eq!(error_code(&answer), "SYSEMBLE_INTERNAL", "{answer}");
}
