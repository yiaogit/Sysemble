//! The M3 method layer (contract N4–N8): listing, link faults, balloon,
//! clock, and named networks through the socket. The driver is the in-memory
//! stand-in; no virtual machine is involved.

mod support;

use std::fs;
use std::sync::Arc;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::FakeTarget;

fn definition(memory_mb: u64, networks: &[&str]) -> String {
    let mut text = format!(
        "apiVersion: sysemble.dev/target/v2\nimage: out/disk.img\narch: x86_64\nmemory_mb: {memory_mb}\naccess:\n  ssh:\n    user: dev\n    key: keys/id\n"
    );
    if !networks.is_empty() {
        text.push_str("networks:\n");
        for net in networks {
            text.push_str(&format!("  - {{name: {net}}}\n"));
        }
    }
    text
}

fn setup(
    tag: &str,
) -> (
    Fixture,
    Arc<FakeTarget>,
    Client,
    sysemble_runtime::RuntimeHandle,
) {
    let fixture = Fixture::new(tag);
    let driver = Arc::new(FakeTarget::new());
    let config = fixture.config().with_target_driver(driver.clone());
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({"memory_mb": 4096}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    (fixture, driver, client, runtime)
}

fn up(client: &Client, name: &str, file: &str) -> Value {
    client.call("target.up", json!({"env":"dev","name":name,"file":file}))
}

#[test]
fn target_list_link_and_faults_answer_through_the_socket() {
    let (fixture, driver, client, _runtime) = setup("m3m-targets");
    fs::write(fixture.repo.join("t.yaml"), definition(2048, &["lan"])).unwrap();
    let created = client.call(
        "net.create",
        json!({"env":"dev","net":"lan","subnet":"10.80.0.0/24"}),
    );
    assert!(created.get("error").is_none(), "{created}");
    assert!(up(&client, "main", "t.yaml").get("error").is_none());

    let list = client.call("target.list", json!({"env":"dev"}));
    assert_eq!(list["result"]["targets"][0]["name"], "main", "{list}");
    assert_eq!(list["result"]["targets"][0]["state"], "running", "{list}");
    assert_eq!(list["result"]["targets"][0]["networks"], json!(["lan"]));

    let set = client.call(
        "target.link",
        json!({"env":"dev","name":"main","net":"lan","delay_ms":100}),
    );
    assert_eq!(set["result"]["interface"]["net"], "lan", "{set}");
    assert_eq!(
        set["result"]["interface"]["conditions"]["delay_ms"], 100,
        "{set}"
    );
    let clear = client.call(
        "target.link",
        json!({"env":"dev","name":"main","net":"lan","clear":true}),
    );
    assert!(
        clear["result"]["interface"]["conditions"].is_null(),
        "{clear}"
    );
    let unplug = client.call(
        "target.link",
        json!({"env":"dev","name":"main","net":"lan","unplug":true}),
    );
    assert_eq!(unplug["result"]["interface"]["unplugged"], true, "{unplug}");
    let plug = client.call(
        "target.link",
        json!({"env":"dev","name":"main","net":"lan","plug":true}),
    );
    assert_eq!(plug["result"]["interface"]["unplugged"], false, "{plug}");

    let disk = client.call(
        "target.fault",
        json!({"env":"dev","name":"main","disk_error":0}),
    );
    assert_eq!(disk["result"]["disk_errors"], json!([0]), "{disk}");
    let clear_disk = client.call(
        "target.fault",
        json!({"env":"dev","name":"main","disk_error":0,"clear":true}),
    );
    assert_eq!(
        clear_disk["result"]["disk_errors"],
        json!([]),
        "{clear_disk}"
    );

    let memory = client.call(
        "target.fault",
        json!({"env":"dev","name":"main","memory_mb":512}),
    );
    assert_eq!(memory["result"]["balloon"]["target_mb"], 512, "{memory}");
    assert_eq!(memory["result"]["balloon"]["actual_mb"], 512, "{memory}");
    driver.set_balloon_step(Some(0));
    let timeout = client.call(
        "target.fault",
        json!({"env":"dev","name":"main","memory_mb":256,"timeout":1}),
    );
    assert_eq!(error_code(&timeout), "SYSEMBLE_TIMEOUT", "{timeout}");
    assert!(
        timeout["error"]["message"]
            .as_str()
            .unwrap()
            .contains("512"),
        "{timeout}"
    );
    driver.set_balloon_step(None);
    let freed = client.call(
        "target.fault",
        json!({"env":"dev","name":"main","clear":true}),
    );
    assert_eq!(freed["result"]["balloon"]["target_mb"], 2048, "{freed}");

    client.call(
        "target.down",
        json!({"env":"dev","name":"main","keep":true}),
    );
    let clock = client.call(
        "target.fault",
        json!({"env":"dev","name":"main","clock_by_s":3600}),
    );
    assert!(clock.get("error").is_none(), "{clock}");
    let status = client.call("target.status", json!({"env":"dev","name":"main"}));
    assert_eq!(status["result"]["state"], "stopped", "{status}");
    assert_eq!(status["result"]["clock_offset_ms"], 3600000, "{status}");
}

#[test]
fn named_networks_create_list_rm_and_rebuild_on_up() {
    let (fixture, driver, client, _runtime) = setup("m3m-nets");
    let made = client.call(
        "net.create",
        json!({"env":"dev","net":"lan","subnet":"10.80.0.0/24"}),
    );
    assert_eq!(made["result"]["network"]["net"], "lan", "{made}");
    assert_eq!(made["result"]["network"]["made_by"], "agent", "{made}");
    let listed = client.call("net.list", json!({"env":"dev"}));
    assert_eq!(listed["result"]["networks"][0]["net"], "lan", "{listed}");
    fs::write(fixture.repo.join("t.yaml"), definition(512, &["lan"])).unwrap();
    assert!(up(&client, "main", "t.yaml").get("error").is_none());
    let busy = client.call("net.rm", json!({"env":"dev","net":"lan"}));
    assert_eq!(error_code(&busy), "SYSEMBLE_BUSY", "{busy}");
    assert!(
        busy["error"]["message"].as_str().unwrap().contains("main"),
        "{busy}"
    );
    client.call("target.down", json!({"env":"dev","name":"main"}));
    let removed = client.call("net.rm", json!({"env":"dev","net":"lan"}));
    assert!(removed.get("error").is_none(), "{removed}");
    assert_eq!(
        client.call("net.list", json!({"env":"dev"}))["result"]["networks"],
        json!([])
    );

    // A restart has no bridge/tap left; target.up asks the driver to make
    // the recorded network again.
    let made = client.call(
        "net.create",
        json!({"env":"dev","net":"lan","subnet":"10.80.0.0/24"}),
    );
    assert!(made.get("error").is_none(), "{made}");
    fs::write(fixture.repo.join("t.yaml"), definition(512, &["lan"])).unwrap();
    let again = up(&client, "main", "t.yaml");
    assert!(again.get("error").is_none(), "{again}");
    driver.lose_networks();
    client.call(
        "target.down",
        json!({"env":"dev","name":"main","keep":true}),
    );
    let rebuilt = client.call("target.up", json!({"env":"dev","name":"main"}));
    assert!(rebuilt.get("error").is_none(), "{rebuilt}");
    assert!(
        driver.networks().contains_key(&1),
        "{:?}",
        driver.net_calls()
    );
}

#[test]
fn the_n8_failures_and_read_only_under_takeover_are_visible() {
    let (fixture, _driver, client, _runtime) = setup("m3m-errors");
    fs::write(fixture.repo.join("t.yaml"), definition(512, &["lan"])).unwrap();
    assert!(client
        .call(
            "net.create",
            json!({"env":"dev","net":"lan","subnet":"10.80.0.0/24"})
        )
        .get("error")
        .is_none());
    assert!(up(&client, "a", "t.yaml").get("error").is_none());
    assert!(up(&client, "b", "t.yaml").get("error").is_none());
    let ambiguous = client.call("target.status", json!({"env":"dev"}));
    assert_eq!(
        error_code(&ambiguous),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{ambiguous}"
    );
    let bad_link = client.call(
        "target.link",
        json!({"env":"dev","name":"a","net":"wan","delay_ms":1}),
    );
    assert_eq!(
        error_code(&bad_link),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{bad_link}"
    );
    let bad_disk = client.call(
        "target.fault",
        json!({"env":"dev","name":"a","disk_error":1}),
    );
    assert_eq!(
        error_code(&bad_disk),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{bad_disk}"
    );
    let bad_memory = client.call(
        "target.fault",
        json!({"env":"dev","name":"a","memory_mb":4096}),
    );
    assert_eq!(
        error_code(&bad_memory),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{bad_memory}"
    );
    let no_net = client.call("net.rm", json!({"env":"dev","net":"missing"}));
    assert_eq!(error_code(&no_net), "SYSEMBLE_NOT_FOUND", "{no_net}");
    let takeover = client.call("env.takeover", json!({"env":"dev"}));
    assert!(takeover.get("error").is_none(), "{takeover}");
    assert_eq!(
        client.call("target.list", json!({"env":"dev"}))["result"]["targets"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        client.call("net.list", json!({"env":"dev"}))["result"]["networks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let forbidden = client.call_as(
        "net.create",
        json!({"env":"dev","net":"lan2","subnet":"10.82.0.0/24"}),
        "agent",
    );
    assert_eq!(
        error_code(&forbidden),
        "SYSEMBLE_USER_IN_CONTROL",
        "{forbidden}"
    );
    let denied = client.call_as("net.rm", json!({"env":"dev","net":"lan"}), "agent");
    assert_eq!(error_code(&denied), "SYSEMBLE_USER_IN_CONTROL", "{denied}");
}

#[test]
fn link_directions_and_stopped_targets_and_fault_combinations() {
    let (fixture, _driver, client, _runtime) = setup("m3m-link-more");
    fs::write(fixture.repo.join("t.yaml"), definition(512, &["lan"])).unwrap();
    assert!(client
        .call(
            "net.create",
            json!({"env":"dev","net":"lan","subnet":"10.80.0.0/24"})
        )
        .get("error")
        .is_none());
    assert!(up(&client, "main", "t.yaml").get("error").is_none());
    for direction in ["to", "from", "both"] {
        let set = client.call(
            "target.link",
            json!({"env":"dev","name":"main","net":"lan","delay_ms":10,"direction":direction}),
        );
        assert_eq!(
            set["result"]["interface"]["conditions"]["direction"], direction,
            "{set}"
        );
    }
    let running_clock = client.call(
        "target.fault",
        json!({"env":"dev","name":"main","clock_by_s":1}),
    );
    assert_eq!(
        error_code(&running_clock),
        "SYSEMBLE_BUSY",
        "{running_clock}"
    );
    assert!(running_clock["error"]["next"]
        .as_str()
        .unwrap()
        .contains("--keep"));
    client.call(
        "target.down",
        json!({"env":"dev","name":"main","keep":true}),
    );
    for link in [
        json!({"env":"dev","name":"main","net":"lan","delay_ms":1}),
        json!({"env":"dev","name":"main","net":"lan","clear":true}),
    ] {
        assert_eq!(
            error_code(&client.call("target.link", link)),
            "SYSEMBLE_TARGET_EXITED"
        );
    }
    for fault in [
        json!({"env":"dev","name":"main","disk_error":0}),
        json!({"env":"dev","name":"main","memory_mb":256}),
    ] {
        assert_eq!(
            error_code(&client.call("target.fault", fault)),
            "SYSEMBLE_TARGET_EXITED"
        );
    }
    for fault in [
        json!({"env":"dev","name":"main","memory_mb":256,"clear":true}),
        json!({"env":"dev","name":"main","disk_error":0,"timeout":10}),
        json!({"env":"dev","name":"main","clock_by_s":1,"timeout":10}),
        json!({"env":"dev","name":"main","clock_to":"2030-01-01T00:00:00Z","clock_by_s":1}),
        json!({"env":"dev","name":"main"}),
        json!({"env":"dev","name":"main","disk_error":0,"memory_mb":256}),
        json!({"env":"dev","name":"main","clear":true,"clock_to":"2030-01-01T00:00:00Z"}),
    ] {
        let answer = client.call("target.fault", fault);
        assert_eq!(error_code(&answer), "SYSEMBLE_INVALID_ARGUMENT", "{answer}");
    }
}

#[test]
fn bad_target_record_is_skipped_and_net_validation_and_takeover_follow_n8() {
    let fixture = Fixture::new("m3m-list-bad");
    let driver = Arc::new(FakeTarget::new());
    let scripted = Arc::new(ScriptedExecutor::new());
    *scripted.route_output.lock().unwrap() = Some(b"10.80.0.0/24 dev eth0 scope link\n".to_vec());
    let config = fixture
        .config()
        .with_target_driver(driver)
        .with_executor(scripted);
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({"memory_mb":4096}));
    fs::write(fixture.repo.join("t.yaml"), definition(256, &[])).unwrap();
    assert!(up(&client, "a", "t.yaml").get("error").is_none());
    assert!(up(&client, "b", "t.yaml").get("error").is_none());
    fs::write(
        fixture.home.path().join("targets/dev/a/target.json"),
        b"{broken",
    )
    .unwrap();
    let list = client.call("target.list", json!({"env":"dev"}));
    let names: Vec<&str> = list["result"]["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["b"], "{list}");

    for (net, subnet) in [
        ("Bad", "10.80.0.0/24"),
        ("ok", "10.80.0.0/30"),
        ("mgmt", "10.0.2.0/24"),
    ] {
        let answer = client.call("net.create", json!({"env":"dev","net":net,"subnet":subnet}));
        assert_eq!(error_code(&answer), "SYSEMBLE_INVALID_ARGUMENT", "{answer}");
    }
    let attach = client.call(
        "net.create",
        json!({"env":"dev","net":"lan","subnet":"10.80.0.0/24","attach":true}),
    );
    assert_eq!(error_code(&attach), "SYSEMBLE_INVALID_ARGUMENT", "{attach}");
    for i in 0..4 {
        let answer = client.call(
            "net.create",
            json!({"env":"dev","net":format!("n{i}"),"subnet":format!("10.9{i}.0.0/24")}),
        );
        assert!(answer.get("error").is_none(), "{answer}");
    }
    let fifth = client.call(
        "net.create",
        json!({"env":"dev","net":"n5","subnet":"10.95.0.0/24"}),
    );
    assert_eq!(error_code(&fifth), "SYSEMBLE_BUDGET_EXCEEDED", "{fifth}");
    let takeover = client.call("env.takeover", json!({"env":"dev"}));
    assert!(takeover.get("error").is_none());
    assert!(client.call("net.list", json!({"env":"dev"}))["result"]["networks"].is_array());
    let rm = client.call_as("net.rm", json!({"env":"dev","net":"n0"}), "agent");
    assert_eq!(error_code(&rm), "SYSEMBLE_USER_IN_CONTROL", "{rm}");
}

#[test]
fn target_fault_memory_does_not_hold_the_target_call_lock_while_waiting() {
    let (fixture, driver, client, _runtime) = setup("m3m-fault-lock");
    fs::write(fixture.repo.join("t.yaml"), definition(512, &[])).unwrap();
    assert!(up(&client, "main", "t.yaml").get("error").is_none());
    driver.set_balloon_step(Some(1));
    let socket = client.socket.clone();
    let waiting = std::thread::spawn(move || {
        let other = Client::new(&socket);
        other.call(
            "target.fault",
            json!({"env":"dev","name":"main","memory_mb":510,"timeout":30}),
        )
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    let status = client.call("target.status", json!({"env":"dev","name":"main"}));
    assert!(status.get("error").is_none(), "{status}");
    assert_eq!(status["result"]["state"], "running", "{status}");
    let result = waiting.join().unwrap();
    assert!(result.get("error").is_none(), "{result}");
    assert!(
        result["result"]["balloon"]["actual_mb"].as_u64().unwrap() <= 526,
        "{result}"
    );
}

#[test]
fn hints_name_the_target_only_when_it_is_not_main() {
    let (fixture, _driver, client, _runtime) = setup("m3m-hints");
    fs::write(fixture.repo.join("t.yaml"), definition(256, &[])).unwrap();
    assert!(up(&client, "main", "t.yaml").get("error").is_none());
    let main = client.call("target.checkpoint", json!({"env":"dev","name":"main"}));
    assert_eq!(error_code(&main), "SYSEMBLE_BUSY", "{main}");
    assert!(
        !main["error"]["next"].as_str().unwrap().contains("--name"),
        "{main}"
    );
    assert!(up(&client, "server", "t.yaml").get("error").is_none());
    let named = client.call("target.checkpoint", json!({"env":"dev","name":"server"}));
    assert_eq!(error_code(&named), "SYSEMBLE_BUSY", "{named}");
    assert!(
        named["error"]["next"]
            .as_str()
            .unwrap()
            .contains("--name server"),
        "{named}"
    );
}

#[test]
fn net_rm_removes_a_registration_when_the_workspace_is_stopped() {
    let (fixture, _driver, client, _runtime) = setup("m3m-net-stopped");
    client.call("env.down", json!({"env":"dev"}));
    let dir = fixture.home.path().join("targets/dev");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("networks.json"),
        serde_json::to_vec(&json!({
            "version": 1,
            "networks": [{"name":"lan","subnet":"10.80.0.0/24","id":1,"attach":false,"made_by":"agent"}]
        }))
        .unwrap(),
    )
    .unwrap();
    let removed = client.call("net.rm", json!({"env":"dev","net":"lan"}));
    assert!(removed.get("error").is_none(), "{removed}");
    assert_eq!(removed["result"]["torn_down"], false, "{removed}");
    assert!(!dir.join("networks.json").exists());
}

#[test]
fn archived_workspace_answers_net_list_and_refuses_net_create() {
    let (fixture, _driver, client, _runtime) = setup("m3m-archived");
    let checkpoint = client.call("env.checkpoint", json!({"env":"dev"}));
    assert!(checkpoint.get("error").is_none(), "{checkpoint}");
    let id = checkpoint["result"]["checkpoint"].as_str().unwrap();
    let exp = client.call(
        "env.up",
        json!({"name":"exp","from":format!("dev:{id}"),"repo":fixture.repo.display().to_string()}),
    );
    assert!(exp.get("error").is_none(), "{exp}");
    let job = exp["result"]["job"].as_str().unwrap();
    let waited = client.wait_job(job, 30);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let removed = client.call("env.rm", json!({"env":"dev"}));
    assert!(removed.get("error").is_none(), "{removed}");
    assert_eq!(removed["result"]["archived"], true, "{removed}");
    let list = client.call("net.list", json!({"env":"dev"}));
    assert!(list.get("error").is_none(), "{list}");
    let create = client.call(
        "net.create",
        json!({"env":"dev","net":"lan","subnet":"10.80.0.0/24"}),
    );
    assert_eq!(error_code(&create), "SYSEMBLE_PROTECTED", "{create}");
}

#[test]
fn net_rm_is_busy_while_the_workspace_is_creating_starting_or_restoring() {
    for state in ["creating", "starting", "restoring"] {
        let fixture = Fixture::new(&format!("m3m-net-{state}"));
        let driver = Arc::new(FakeTarget::new());
        let config = fixture.config().with_target_driver(driver);
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        client.up("dev", &fixture.repo, json!({"memory_mb":4096}));
        let targets = fixture.home.path().join("targets/dev");
        fs::create_dir_all(&targets).unwrap();
        fs::write(
            targets.join("networks.json"),
            serde_json::to_vec(&json!({
                "version": 1,
                "networks": [{"name":"lan","subnet":"10.80.0.0/24","id":1,"attach":false,"made_by":"agent"}]
            }))
            .unwrap(),
        )
        .unwrap();
        drop(runtime);
        let record_path = fixture.home.path().join("workspaces/dev/workspace.json");
        let mut record: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        record["state"] = json!(state);
        fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
        let runtime = fixture.start();
        let client = Client::new(runtime.socket_path());
        let answer = client.call("net.rm", json!({"env":"dev","net":"lan"}));
        assert_eq!(error_code(&answer), "SYSEMBLE_BUSY", "{state}: {answer}");
    }
}

#[test]
fn fault_clock_to_on_a_stopped_target_sets_the_offset_to_that_time() {
    let (fixture, _driver, client, _runtime) = setup("m3m-clock-to");
    fs::write(fixture.repo.join("t.yaml"), definition(1024, &[])).unwrap();
    assert!(up(&client, "main", "t.yaml").get("error").is_none());
    let down = client.call(
        "target.down",
        json!({"env":"dev","name":"main","keep":true}),
    );
    assert!(down.get("error").is_none(), "{down}");

    let to = "2030-01-01T00:00:00Z";
    let target_ms = sysemble_api::parse_utc_seconds(to).unwrap() * 1000;
    let now_ms = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
    };
    let before = now_ms();
    let moved = client.call(
        "target.fault",
        json!({"env":"dev","name":"main","clock_to":to}),
    );
    let after = now_ms();
    assert!(moved.get("error").is_none(), "{moved}");
    let status = client.call("target.status", json!({"env":"dev","name":"main"}));
    assert_eq!(status["result"]["state"], "stopped", "{status}");
    let offset = status["result"]["clock_offset_ms"]
        .as_i64()
        .unwrap_or_else(|| panic!("no clock offset in {status}"));
    // The offset makes the clock read `to` at the moment of the call:
    // between `to - after` and `to - before`, give or take a second.
    assert!(
        offset >= target_ms - after - 1000 && offset <= target_ms - before + 1000,
        "offset {offset} for {to}, called between {before} and {after}"
    );
    // The answer of the call itself says the same.
    let answered = moved["result"]["clock_offset_ms"].as_i64().unwrap();
    assert!((answered - offset).abs() <= 1000, "{moved} {status}");
}

#[test]
fn targets_and_networks_stay_across_a_restart_of_the_workspace() {
    // Contract N5 ("工位重启后被测机也都停了", rebuilt from the
    // registration) and N14 item 15.
    let (fixture, driver, client, _runtime) = setup("m3m-restart");
    // Registered with the workspace on it. Written directly: `net.create
    // --attach` reads the workspace's routes with a command this host may
    // not have, and how it does that is not what is tested here.
    let dir = fixture.home.path().join("targets/dev");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("networks.json"),
        serde_json::to_vec(&json!({
            "version": 1,
            "networks": [{"name":"lan","subnet":"10.80.0.0/24","id":1,"attach":true,"made_by":"agent"}]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(fixture.repo.join("t.yaml"), definition(512, &["lan"])).unwrap();
    for name in ["server", "client"] {
        let started = up(&client, name, "t.yaml");
        assert!(started.get("error").is_none(), "{name}: {started}");
    }
    let down = client.call("env.down", json!({"env":"dev"}));
    assert!(down.get("error").is_none(), "{down}");

    // While the workspace is stopped: both targets listed as stopped, the
    // network still registered.
    let listed = client.call("target.list", json!({"env":"dev"}));
    let states: Vec<(String, String)> = listed["result"]["targets"]
        .as_array()
        .unwrap_or_else(|| panic!("{listed}"))
        .iter()
        .map(|t| {
            (
                t["name"].as_str().unwrap().to_string(),
                t["state"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        states,
        vec![
            ("client".to_string(), "stopped".to_string()),
            ("server".to_string(), "stopped".to_string())
        ],
        "{listed}"
    );
    let nets = client.call("net.list", json!({"env":"dev"}));
    assert_eq!(nets["result"]["networks"][0]["net"], "lan", "{nets}");
    assert_eq!(
        nets["result"]["networks"][0]["workspace_address"], "10.80.0.254",
        "{nets}"
    );

    // The machine came back without its bridges, taps and emulators (the
    // stand-in is told so).
    driver.lose_networks();
    for name in ["server", "client"] {
        driver.sibling(name).lose_the_emulator();
    }
    let waited = client.up("dev", &fixture.repo, json!({"memory_mb": 4096}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let nets = client.call("net.list", json!({"env":"dev"}));
    assert_eq!(
        nets["result"]["networks"].as_array().map(Vec::len),
        Some(1),
        "{nets}"
    );
    for name in ["server", "client"] {
        let status = client.call("target.status", json!({"env":"dev","name":name}));
        assert_eq!(status["result"]["state"], "stopped", "{name}: {status}");
        let again = client.call("target.up", json!({"env":"dev","name":name}));
        assert!(again.get("error").is_none(), "{name}: {again}");
        assert_eq!(
            client.call("target.status", json!({"env":"dev","name":name}))["result"]["state"],
            "running",
            "{name}"
        );
    }
    // Made again as registered, the workspace's address included.
    assert_eq!(
        driver.networks().get(&1),
        Some(&("10.80.0.0/24".to_string(), true)),
        "{:?}",
        driver.net_calls()
    );
}

#[test]
fn removing_restoring_or_resetting_still_forgets_targets_and_networks() {
    let (fixture, _driver, client, _runtime) = setup("m3m-forget");
    let made = client.call(
        "net.create",
        json!({"env":"dev","net":"lan","subnet":"10.80.0.0/24"}),
    );
    assert!(made.get("error").is_none(), "{made}");
    fs::write(fixture.repo.join("t.yaml"), definition(512, &["lan"])).unwrap();
    let checkpoint = client.call("env.checkpoint", json!({"env":"dev"}));
    let id = checkpoint["result"]["checkpoint"]
        .as_str()
        .unwrap()
        .to_string();
    let dir = fixture.home.path().join("targets/dev");

    // Restored while stopped: the disk is another one, so nothing stays.
    assert!(up(&client, "server", "t.yaml").get("error").is_none());
    client.call("env.down", json!({"env":"dev"}));
    assert!(dir.join("server/target.json").is_file());
    let restored = client.call("env.restore", json!({"env":"dev","checkpoint":id}));
    assert!(restored.get("error").is_none(), "{restored}");
    assert!(!dir.exists(), "after env.restore of a stopped workspace");

    // Reset while stopped: the same.
    let waited = client.up("dev", &fixture.repo, json!({"memory_mb": 4096}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let made = client.call(
        "net.create",
        json!({"env":"dev","net":"lan","subnet":"10.80.0.0/24"}),
    );
    assert!(made.get("error").is_none(), "{made}");
    assert!(up(&client, "server", "t.yaml").get("error").is_none());
    client.call("env.down", json!({"env":"dev"}));
    let reset = client.call("env.reset", json!({"env":"dev"}));
    assert!(reset.get("error").is_none(), "{reset}");
    assert!(!dir.exists(), "after env.reset of a stopped workspace");

    // Removed: the same.
    let waited = client.up("dev", &fixture.repo, json!({"memory_mb": 4096}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let made = client.call(
        "net.create",
        json!({"env":"dev","net":"lan","subnet":"10.80.0.0/24"}),
    );
    assert!(made.get("error").is_none(), "{made}");
    let started = up(&client, "server", "t.yaml");
    assert!(started.get("error").is_none(), "{started}");
    client.call("env.down", json!({"env":"dev"}));
    let removed = client.call("env.rm", json!({"env":"dev"}));
    assert!(removed.get("error").is_none(), "{removed}");
    assert!(!dir.exists(), "after env.rm");
}

#[test]
fn finishing_a_session_keeps_the_targets_of_the_workspaces_it_stops() {
    let (fixture, _driver, client, _runtime) = setup("m3m-finish");
    fs::write(fixture.repo.join("t.yaml"), definition(512, &[])).unwrap();
    assert!(up(&client, "server", "t.yaml").get("error").is_none());
    let finished = client.call("env.finish", json!({}));
    assert_eq!(
        finished["result"]["outcomes"][0]["action"], "stopped",
        "{finished}"
    );
    let record = fixture.home.path().join("targets/dev/server/target.json");
    assert!(record.is_file(), "env.finish forgot the target");
    let listed = client.call("target.list", json!({"env":"dev"}));
    assert_eq!(
        listed["result"]["targets"][0]["state"], "stopped",
        "{listed}"
    );
}

#[test]
fn target_list_and_net_list_refuse_a_missing_workspace_and_a_bad_parameter() {
    let (_fixture, _driver, client, _runtime) = setup("m3m-list-fail");
    for method in ["target.list", "net.list"] {
        let missing = client.call(method, json!({"env":"ghost"}));
        assert_eq!(
            error_code(&missing),
            "SYSEMBLE_NOT_FOUND",
            "{method}: {missing}"
        );
        assert!(missing.get("result").is_none(), "{method}: {missing}");
        let bad = client.call(method, json!({"env":5}));
        assert_eq!(
            error_code(&bad),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{method}: {bad}"
        );
        // The workspace that does exist still answers.
        let listed = client.call(method, json!({"env":"dev"}));
        assert!(listed.get("error").is_none(), "{method}: {listed}");
    }
}
