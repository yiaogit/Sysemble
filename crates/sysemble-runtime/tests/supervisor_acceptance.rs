mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::exec::UnitStatus;
use sysemble_runtime::supervisor::{AddressProbe, AwakeState, BudgetLimits};

fn assert_ok(frame: &Value) {
    if let Some(error) = frame.get("error") {
        panic!("unexpected error: {error}");
    }
}

fn up_status(client: &Client, name: &str, repo: &Path) -> Value {
    let waited = client.up(name, repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    client.call("env.status", json!({"env": name}))["result"].clone()
}

// Behavior 1.
#[test]
fn behavior_01_env_up_full_flow_and_k2_layout() {
    let fixture = Fixture::new("b01");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let status = up_status(&client, "dev", &fixture.repo);
    assert_eq!(status["state"], "ready");
    assert_eq!(status["address"], "192.168.64.200");
    let dir = fixture.home.path().join("workspaces/dev");
    for file in [
        "workspace.json",
        "state.json",
        "ownership.json",
        "control/authorized_keys",
        "control/uid_gid",
        "control/net",
        "ssh/id_ed25519",
        "ssh/id_ed25519.pub",
        "logs/helper.log",
    ] {
        assert!(dir.join(file).exists(), "missing {file}");
    }
    assert!(dir.join("vm-disk.img").exists(), "vm-disk.img must exist");
    assert!(!dir.join("disk.img").exists(), "disk.img must not exist");
    let net = fs::read_to_string(dir.join("control/net")).unwrap();
    let lines: Vec<&str> = net.lines().collect();
    assert!(lines[0].starts_with("address=192.168.64.200/24"));
    assert!(lines[1].starts_with("gateway="));
    assert!(lines[2].starts_with("dns="));
    let args = fs::read_to_string(dir.join("helper-args.txt")).unwrap();
    for expected in [
        "--image-dir",
        "--state-dir",
        "--name",
        "dev",
        "--cpus",
        "4",
        "--memory-mb",
        "4096",
        "--mac",
        "--control-stdin",
        "--repo",
    ] {
        assert!(
            args.contains(expected),
            "helper args missing {expected}: {args}"
        );
    }
    let net_leases = leases(fixture.home.path());
    assert_eq!(net_leases["leases"]["dev"], "192.168.64.200");
}

// `env up --file env.yaml` supplies name/repo/cpus/memory.
#[test]
fn env_up_reads_env_yaml() {
    let fixture = Fixture::new("yaml");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let env_yaml = fixture.home.path().join("env.yaml");
    fs::write(
        &env_yaml,
        format!(
            "apiVersion: sysemble/env/v1\nname: yaml-env\nruntime: vm\nrepo:\n  path: {}\nresources:\n  cpus: 2\n  memory_mb: 2048\n",
            fixture.repo.display()
        ),
    )
    .unwrap();
    let up = client.call(
        "env.up",
        json!({"file": env_yaml.display().to_string(), "name": "yaml-env"}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    let waited = client.wait_job(&job, 20);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let status = client.call("env.status", json!({"env":"yaml-env"}));
    assert_eq!(status["result"]["cpus"], 2);
    assert_eq!(status["result"]["memory_mb"], 2048);
}

// Behavior 2.
#[test]
fn behavior_02_env_up_is_idempotent_and_rejects_config_change() {
    let fixture = Fixture::new("b02");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let first = up_status(&client, "dev", &fixture.repo);
    let pid = first["helper"]["pid"].as_i64().unwrap();
    let second = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(second["result"]["state"], "succeeded");
    let state: Value = serde_json::from_str(
        &fs::read_to_string(fixture.home.path().join("workspaces/dev/state.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        state["pid"].as_i64().unwrap(),
        pid,
        "a second helper was started"
    );
    let changed = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string(),"cpus":8}),
    );
    assert_eq!(error_code(&changed), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(error_message(&changed).contains("cpus"), "{changed}");
}

struct ClaimingProbe(Vec<&'static str>);
impl AddressProbe for ClaimingProbe {
    fn is_claimed(&self, address: std::net::Ipv4Addr) -> bool {
        self.0
            .iter()
            .any(|text| text.parse::<std::net::Ipv4Addr>().ok() == Some(address))
    }
}

// Behavior 3.
#[test]
fn behavior_03_address_unique_reuse_and_probe_skip() {
    let fixture = Fixture::new("b03");
    let mut config = fixture.config();
    config.probe = Arc::new(ClaimingProbe(vec!["192.168.64.200", "192.168.64.201"]));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let one = up_status(&client, "one", &fixture.repo);
    let two = up_status(&client, "two", &fixture.repo);
    assert_eq!(one["address"], "192.168.64.202");
    assert_eq!(two["address"], "192.168.64.203");
    assert_ne!(one["address"], two["address"]);
    let rm = client.call("env.rm", json!({"env":"one"}));
    assert_ok(&rm);
    assert!(leases(fixture.home.path())["leases"].get("one").is_none());
    let three_dir = fixture.home.path().join("repo-three");
    fs::create_dir_all(&three_dir).unwrap();
    let three = up_status(&client, "three", &three_dir);
    assert_eq!(
        three["address"], "192.168.64.204",
        "K16 rotates past the last allocated address instead of reusing the freed one immediately"
    );
}

// Behavior 4.
#[test]
fn behavior_04_host_key_mismatch_is_guest_unreachable() {
    let fixture = Fixture::new("b04");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    fs::write(
        fixture
            .home
            .path()
            .join("workspaces/dev/control/host_ed25519.pub"),
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOtherKey other@test\n",
    )
    .unwrap();
    let exec = client.call("env.exec", json!({"env":"dev","argv":["true"]}));
    assert_eq!(error_code(&exec), "SYSEMBLE_GUEST_UNREACHABLE");
}

// Behavior 5.
#[test]
fn behavior_05_budget_count_and_memory_list_occupants() {
    let fixture = Fixture::new("b05a");
    let mut config = fixture.config();
    config.limits = BudgetLimits {
        max_count: 1,
        max_memory_mb: 100_000,
    };
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up_status(&client, "one", &fixture.repo);
    let second = client.call(
        "env.up",
        json!({"name":"two","repo":fixture.repo.display().to_string()}),
    );
    assert_eq!(error_code(&second), "SYSEMBLE_BUDGET_EXCEEDED");
    assert!(error_message(&second).contains("one"), "{second}");

    let fixture = Fixture::new("b05b");
    let mut config = fixture.config();
    config.limits = BudgetLimits {
        max_count: 10,
        max_memory_mb: 4096,
    };
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up_status(&client, "one", &fixture.repo);
    let second = client.call(
        "env.up",
        json!({"name":"two","repo":fixture.repo.display().to_string()}),
    );
    assert_eq!(error_code(&second), "SYSEMBLE_BUDGET_EXCEEDED");
    assert!(error_message(&second).contains("one"), "{second}");
}

fn failed_up(mode: &str, tag: &str) {
    let fixture = Fixture::new(tag);
    fixture.set_mode(mode);
    let mut config = fixture.config();
    config.ready_timeout = Duration::from_millis(500);
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().expect("job").to_string();
    let waited = client.wait_job(&job, 10);
    assert_eq!(waited["result"]["state"], "failed", "{mode}: {waited}");
    assert!(waited["result"]["error"].is_object(), "{mode}: {waited}");
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(status["result"]["state"], "failed");
    let lease_file = leases(fixture.home.path());
    assert!(
        lease_file["leases"].get("dev").is_some(),
        "failed up must keep the lease: {lease_file}"
    );
    let state_path = fixture.home.path().join("workspaces/dev/state.json");
    if let Ok(text) = fs::read_to_string(state_path) {
        let state: Value = serde_json::from_str(&text).unwrap();
        if let Some(pid) = state["pid"].as_i64() {
            assert!(!pid_alive(pid as i32), "{mode}: helper pid {pid} is alive");
        }
    }
}

// Behavior 6.
#[test]
fn behavior_06_helper_failure_modes() {
    failed_up("fail", "b06-fail");
    failed_up("exit-after-start", "b06-exit");
    failed_up("slow", "b06-slow");
}

// Behavior 7.
#[test]
fn behavior_07_down_idempotent_rm_and_finish() {
    let fixture = Fixture::new("b07");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let first = client.call("env.down", json!({"env":"dev"}));
    assert_eq!(first["result"]["state"], "stopped");
    let second = client.call("env.down", json!({"env":"dev"}));
    assert_eq!(second["result"]["state"], "stopped");
    up_status(&client, "dev", &fixture.repo);
    let rm = client.call("env.rm", json!({"env":"dev"}));
    assert_eq!(rm["result"]["removed"], true);
    assert!(!fixture.home.path().join("workspaces/dev").exists());
    let lease_file = leases(fixture.home.path());
    assert!(
        lease_file["leases"].get("dev").is_none(),
        "env rm must release the lease: {lease_file}"
    );

    up_status(&client, "keep", &fixture.repo);
    up_status(&client, "stop", &fixture.repo);
    let other_repo = fixture.home.path().join("repo-other");
    fs::create_dir_all(&other_repo).unwrap();
    up_status(&client, "other", &other_repo);
    // Move `other` into another session by editing workspace.json is not enough;
    // create a separate workspace in another session instead.
    let up = client.frames(
        "env.up",
        json!({"name":"elsewhere","repo":other_repo.display().to_string()}),
        "s-other",
        "user",
    );
    let job = up.last().unwrap()["result"]["job"]
        .as_str()
        .unwrap()
        .to_string();
    client.call("job.wait", json!({"job":job,"timeout_s":20}));
    let takeover = client.call("env.takeover", json!({"env":"stop"}));
    assert_eq!(takeover["result"]["owner"], "user");
    let finish = client.call("env.finish", json!({"keep":["keep"]}));
    let outcomes = finish["result"]["outcomes"].as_array().unwrap();
    let by_env: BTreeMap<&str, &Value> = outcomes
        .iter()
        .map(|outcome| (outcome["env"].as_str().unwrap(), outcome))
        .collect();
    assert_eq!(by_env["keep"]["action"], "kept");
    assert_eq!(by_env["stop"]["action"], "skipped");
    assert!(!by_env.contains_key("elsewhere"));
    assert_eq!(
        client.call("env.status", json!({"env":"keep"}))["result"]["state"],
        "ready"
    );
    assert_eq!(
        client.call("env.status", json!({"env":"stop"}))["result"]["state"],
        "ready"
    );
    assert_eq!(
        client.call("env.status", json!({"env":"elsewhere"}))["result"]["state"],
        "ready"
    );
}

// Behavior 8.
#[test]
fn behavior_08_env_selector_rules() {
    let fixture = Fixture::new("b08");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let none = client
        .frames("env.status", json!({}), "s-test", "user")
        .last()
        .unwrap()
        .clone();
    assert_eq!(error_code(&none), "SYSEMBLE_INVALID_ARGUMENT");
    up_status(&client, "one", &fixture.repo);
    let one = client
        .frames("env.status", json!({}), "s-test", "user")
        .last()
        .unwrap()
        .clone();
    assert_eq!(one["result"]["name"], "one");
    up_status(&client, "two", &fixture.repo);
    let many = client
        .frames("env.status", json!({}), "s-test", "user")
        .last()
        .unwrap()
        .clone();
    assert_eq!(error_code(&many), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(error_message(&many).contains("one") && error_message(&many).contains("two"));
}

// Behavior 9.
#[test]
fn behavior_09_ownership_persists_and_job_cancel_checks_it() {
    let fixture = Fixture::new("b09");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let takeover = client.call("env.takeover", json!({"env":"dev"}));
    assert_eq!(takeover["result"]["owner"], "user");
    let blocked = client.call_as("env.exec", json!({"env":"dev","argv":["true"]}), "agent");
    assert_eq!(error_code(&blocked), "SYSEMBLE_USER_IN_CONTROL");
    let list = client.call_as("env.list", json!({}), "agent");
    assert_ok(&list);
    drop(runtime);
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    assert_eq!(
        client.call("env.status", json!({"env":"dev"}))["result"]["owner"],
        "user"
    );
    let handback = client.call("env.handback", json!({"env":"dev"}));
    assert_eq!(handback["result"]["owner"], "agent");
    // A detached job, then takeover, then job.cancel as agent.
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    client.call("job.wait", json!({"job":job,"timeout_s":20}));
    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sleep","30"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    client.call("env.takeover", json!({"env":"dev"}));
    let blocked = client
        .frames("job.cancel", json!({"job":job}), "s-test", "agent")
        .last()
        .unwrap()
        .clone();
    assert_eq!(error_code(&blocked), "SYSEMBLE_USER_IN_CONTROL");
    let cancelled = client.call("job.cancel", json!({"job":job}));
    assert_eq!(cancelled["result"]["state"], "cancelled");
}

// Behavior 10.
#[test]
fn behavior_10_same_workspace_locking() {
    let fixture = Fixture::new("b10");
    fixture.set_mode("slow");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    // The reservation is taken before the job starts.
    let second = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    assert_eq!(error_code(&second), "SYSEMBLE_BUSY");
    let other_repo = fixture.home.path().join("repo-other");
    fs::create_dir_all(&other_repo).unwrap();
    let other = client.call(
        "env.up",
        json!({"name":"other","repo":other_repo.display().to_string()}),
    );
    assert!(other["result"]["job"].is_string(), "{other}");
    let waited = client.wait_job(&job, 20);
    assert_eq!(waited["result"]["state"], "succeeded");
}

// Behavior 11.
#[test]
fn behavior_11_recovery_gate() {
    let fixture = Fixture::new("b11a");
    let mut config = fixture.config();
    config.recovery_delay = Duration::from_millis(500);
    let runtime = fixture.start_with(config, false, true, None);
    let client = Client::new(runtime.socket_path());
    let early = client
        .frames("env.list", json!({}), "s-test", "user")
        .last()
        .unwrap()
        .clone();
    assert_eq!(error_code(&early), "SYSEMBLE_NOT_READY");
    assert!(wait_until(Duration::from_secs(5), || runtime.ready()));
    let later = client.call("env.list", json!({}));
    assert_ok(&later);
}

fn write_workspace(home: &Path, name: &str, state: &str, pid: i32, boot_id: &str) {
    let dir = home.join("workspaces").join(name);
    let control = dir.join("control");
    let ssh = dir.join("ssh");
    fs::create_dir_all(&control).unwrap();
    fs::create_dir_all(&ssh).unwrap();
    let record = json!({
        "name":name,"id":"01234567","state":state,"address":"192.168.64.210",
        "mac":"02:00:00:00:00:01","cpus":4,"memory_mb":4096,
        "repo":{"host":"/tmp","guest":"/work","mode":"rw"},
        "network":"on","credentials":"none","session":"s-test","created_at":"2026-12-01T00:00:00.000Z",
        "image":{"reference":"sysemble-vm:0.4.0","dir":"/tmp","base_ref":"sysemble-vm:0.4.0","disk_sha256":"abc"},
        "ssh":{"user":"dev","port":22,"key":ssh.join("id_ed25519").display().to_string(),"known_hosts":ssh.join("known_hosts").display().to_string(),"command":""},
        "helper":{"pid":pid,"boot_id":boot_id,"started_at":"2026-12-01T00:00:00.000Z"},
        "host_public_key":null,"warnings":[]
    });
    fs::write(
        dir.join("workspace.json"),
        serde_json::to_vec_pretty(&record).unwrap(),
    )
    .unwrap();
    let state_json = json!({
        "state":state,"pid":pid,"boot_id":boot_id,"ready":true,"paused":false,
        "stop_reason":null,"shutdown_graceful":null,"shutdown_ms":null
    });
    fs::write(
        dir.join("state.json"),
        serde_json::to_vec_pretty(&state_json).unwrap(),
    )
    .unwrap();
}

#[test]
fn behavior_11_recovery_inventory() {
    let fixture = Fixture::new("b11b");
    let home = fixture.home.path();
    fs::create_dir_all(home.join("runners/residual")).unwrap();

    write_workspace(home, "stale", "ready", 999_999, "dead-boot");

    // A live, unrelated process cannot be distinguished by pid alone; its
    // boot id and command line do not match, so recovery must not signal it.
    let current = std::process::id() as i32;
    write_workspace(home, "reused", "ready", current, "expected-boot");
    let state =
        json!({"state":"ready","pid":current,"boot_id":"other-boot","ready":true,"paused":false});
    fs::write(
        home.join("workspaces/reused/state.json"),
        serde_json::to_vec(&state).unwrap(),
    )
    .unwrap();

    // A fake helper left by the previous runtime.
    let leftover_dir = home.join("workspaces/leftover");
    fs::create_dir_all(leftover_dir.join("control")).unwrap();
    let mut child = std::process::Command::new(&fixture.helper)
        .args([
            "serve",
            "--state-dir",
            leftover_dir.to_str().unwrap(),
            "--name",
            "leftover",
            "--image-dir",
            fixture.image_root.join("0.5.0").to_str().unwrap(),
            "--control-stdin",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("leftover helper");
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).expect("ready line");
    let state: Value =
        serde_json::from_str(&fs::read_to_string(leftover_dir.join("state.json")).unwrap())
            .unwrap();
    let pid = state["pid"].as_i64().unwrap() as i32;
    let boot_id = state["boot_id"].as_str().unwrap();
    write_workspace(home, "leftover", "ready", pid, boot_id);

    let runtime = fixture.start_with(fixture.config(), false, true, None);
    assert!(wait_until(Duration::from_secs(30), || runtime.ready()));
    assert!(pid_alive(current), "recovery must not signal a reused pid");
    let _ = child.wait();
    assert!(!pid_alive(pid), "leftover helper should be stopped");
    assert!(!home.join("runners/residual").exists());
    let stale: Value = serde_json::from_str(
        &fs::read_to_string(home.join("workspaces/stale/workspace.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(stale["state"], "stopped");
    let reused: Value = serde_json::from_str(
        &fs::read_to_string(home.join("workspaces/reused/workspace.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(reused["state"], "stopped");
}

// Behavior 12.
#[test]
fn behavior_12_runtime_shutdown_stops_helpers() {
    let fixture = Fixture::new("b12");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let stubborn_repo = fixture.home.path().join("repo-stubborn");
    fs::create_dir_all(&stubborn_repo).unwrap();
    fs::write(stubborn_repo.join("fake-mode"), "ignore-control").unwrap();
    up_status(&client, "stubborn", &stubborn_repo);
    let dev: Value = serde_json::from_str(
        &fs::read_to_string(fixture.home.path().join("workspaces/dev/state.json")).unwrap(),
    )
    .unwrap();
    let stubborn: Value = serde_json::from_str(
        &fs::read_to_string(fixture.home.path().join("workspaces/stubborn/state.json")).unwrap(),
    )
    .unwrap();
    let dev_pid = dev["pid"].as_i64().unwrap() as i32;
    let stubborn_pid = stubborn["pid"].as_i64().unwrap() as i32;
    runtime.shutdown();
    assert!(!pid_alive(dev_pid));
    assert!(!pid_alive(stubborn_pid));
}

// Behavior 13.
fn exec_frames(client: &Client, argv: Value, extra: Value) -> Vec<Value> {
    let mut params = json!({"env":"dev","argv":argv});
    if let Value::Object(extra) = extra {
        for (key, value) in extra {
            params[key] = value;
        }
    }
    client.frames("env.exec", params, "s-test", "user")
}

#[test]
fn behavior_13_exec_exit_codes_streams_and_arguments() {
    let fixture = Fixture::new("b13");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);

    for code in [0, 7] {
        let frames = exec_frames(
            &client,
            json!(["sh", "-c", format!("exit {code}")]),
            json!({}),
        );
        assert_eq!(frames.last().unwrap()["result"]["exit_code"], code);
    }
    let frames = exec_frames(&client, json!(["sh", "-c", "kill -TERM $$"]), json!({}));
    assert_eq!(frames.last().unwrap()["result"]["exit_code"], 143);

    let frames = exec_frames(
        &client,
        json!([
            "sh",
            "-c",
            "printf out1; printf err1 >&2; printf out2; printf err2 >&2"
        ]),
        json!({}),
    );
    let mut out = String::new();
    let mut err = String::new();
    for frame in &frames {
        if let Some(event) = frame.get("event").and_then(Value::as_str) {
            let data = frame["data"].as_str().unwrap_or("");
            if event == "stdout" {
                out.push_str(data);
            } else if event == "stderr" {
                err.push_str(data);
            }
        }
    }
    assert_eq!(out, "out1out2");
    assert_eq!(err, "err1err2");

    let args = [
        "a b",
        "q'uote",
        "line\nbreak",
        "$HOME",
        "`cmd`",
        "; rm -rf /tmp/nope",
    ];
    let frames = exec_frames(
        &client,
        json!([
            "sh",
            "-c",
            "printf '%s\\n' \"$@\"",
            "sh",
            args[0],
            args[1],
            args[2],
            args[3],
            args[4],
            args[5]
        ]),
        json!({}),
    );
    let out: String = frames
        .iter()
        .filter(|frame| frame.get("event").and_then(Value::as_str) == Some("stdout"))
        .map(|frame| frame["data"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(out, format!("{}\n", args.join("\n")));

    let frames = exec_frames(
        &client,
        json!([
            "sh",
            "-c",
            "i=0; while [ $i -lt 20000 ]; do printf '0123456789'; i=$((i+1)); done"
        ]),
        json!({}),
    );
    let mut out = String::new();
    let mut max = 0;
    for frame in &frames {
        if frame.get("event").and_then(Value::as_str) == Some("stdout") {
            let data = frame["data"].as_str().unwrap();
            max = max.max(data.len());
            out.push_str(data);
        }
    }
    assert_eq!(out.len(), 200_000);
    assert!(max <= sysemble_api::EVENT_DATA_MAX_BYTES);
}

// Behavior 14.
#[test]
fn behavior_14_exec_timeout_kills_the_group() {
    let fixture = Fixture::new("b14");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let pid_file = fixture.home.path().join("pids");
    let script = format!(
        "trap '' TERM; echo $$ > {}; sleep 30 & echo $! >> {}; wait",
        pid_file.display(),
        pid_file.display()
    );
    let frames = exec_frames(&client, json!(["sh", "-c", script]), json!({"timeout_s":1}));
    assert_eq!(error_code(frames.last().unwrap()), "SYSEMBLE_TIMEOUT");
    assert_eq!(frames.last().unwrap()["error"]["retryable"], true);
    assert!(
        wait_until(Duration::from_secs(10), || pid_file.exists()),
        "the timed-out command never wrote its pid"
    );
    let pids: Vec<i32> = fs::read_to_string(&pid_file)
        .unwrap()
        .lines()
        .filter_map(|line| line.parse::<i32>().ok())
        .collect();
    assert!(!pids.is_empty());
    let identities: Vec<Option<String>> = pids.iter().map(|pid| process_identity(*pid)).collect();
    assert!(
        wait_until(Duration::from_secs(20), || pids
            .iter()
            .zip(&identities)
            .all(|(pid, identity)| !pid_alive_with_identity(*pid, identity))),
        "processes survived the timeout: {pids:?} identities={identities:?}"
    );
}

// Behavior 15.
#[test]
fn behavior_15_client_disconnect_stops_the_command() {
    let fixture = Fixture::new("b15");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let pid_file = fixture.home.path().join("pid15");
    let script = format!(
        "echo $$ > {}; while :; do echo tick; sleep 0.1; done",
        pid_file.display()
    );
    let mut stream = UnixStream::connect(runtime.socket_path()).unwrap();
    let request = json!({"v": 11,"id":"d","method":"env.exec","params":{"env":"dev","argv":["sh","-c",script]},"client":{"cli":"t","session":"s-test","agent":"t","cwd":"/tmp","actor":"user"}});
    stream
        .write_all(serde_json::to_string(&request).unwrap().as_bytes())
        .unwrap();
    stream.write_all(b"\n").unwrap();
    stream.flush().unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.contains("\"event\":\"stdout\""));
    drop(reader);
    assert!(
        wait_until(Duration::from_secs(10), || pid_file.exists()),
        "the command never wrote its pid"
    );
    let pid: i32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        wait_until(Duration::from_secs(20), || !pid_alive(pid)),
        "disconnected command survived (pid {pid})"
    );
}

// Behavior 16.
#[test]
fn behavior_16_invalid_env_var_names_do_not_execute() {
    let fixture = Fixture::new("b16");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let marker = fixture.home.path().join("executed");
    let frames = exec_frames(
        &client,
        json!(["touch", marker.display().to_string()]),
        json!({"env_vars":{"1BAD":"x"}}),
    );
    assert_eq!(
        error_code(frames.last().unwrap()),
        "SYSEMBLE_INVALID_ARGUMENT"
    );
    assert!(!marker.exists());
}

// Behavior 17.
#[test]
fn behavior_17_run_steps_shared_shell_stop_and_truncation() {
    let fixture = Fixture::new("b17");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let script = "X=hello\ncd /tmp\n#@step one\necho $X\npwd\n#@step two\nexit 7\n#@step three\necho never\n";
    let run = client.call("env.run", json!({"env":"dev","script":script}));
    assert_eq!(run["result"]["failed"], true);
    let steps = run["result"]["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 3, "{run}");
    assert_eq!(steps[0]["name"], "setup");
    assert_eq!(steps[1]["name"], "one");
    assert_eq!(steps[1]["stdout"], "hello\n/tmp\n");
    assert_eq!(steps[2]["exit_code"], 7);
    assert!(steps.iter().all(|step| step["name"] != "three"));

    let plain = client.call("env.run", json!({"env":"dev","script":"echo plain\n"}));
    assert_eq!(plain["result"]["steps"].as_array().unwrap().len(), 1);
    assert_eq!(plain["result"]["steps"][0]["name"], "setup");
    assert_eq!(plain["result"]["steps"][0]["stdout"], "plain\n");

    let empty = client.call("env.run", json!({"env":"dev","script":""}));
    assert_eq!(empty["result"]["steps"].as_array().unwrap().len(), 0);

    let big = client.call("env.run", json!({"env":"dev","script":"#@step big\nawk 'BEGIN{for(i=0;i<300000;i++)printf \"x\"}'\n"}));
    let step = &big["result"]["steps"][0];
    assert_eq!(step["stdout"].as_str().unwrap().len(), 256 * 1024);
    assert!(step["stdout_dropped_bytes"].as_u64().unwrap() > 0);
}

// Behavior 18.
#[test]
fn behavior_18_inspect_parses_and_rejects_missing_fields() {
    let fixture = Fixture::new("b18");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let inspect = client.call("env.inspect", json!({"env":"dev"}));
    assert_ok(&inspect);
    let result = &inspect["result"];
    assert!(result["system"]["kernel"].as_str().is_some());
    assert!(result["memory"]["total_mb"].is_number());
    assert!(result["collected_at"].as_str().is_some());

    let scripted = Arc::new(ScriptedExecutor::new());
    *scripted.inspect_output.lock().unwrap() = Some("os\tX\n".to_string());
    let fixture2 = Fixture::new("b18b");
    let mut config = fixture2.config();
    config.executor = scripted;
    let runtime2 = fixture2.start_with(config, true, false, None);
    let client2 = Client::new(runtime2.socket_path());
    up_status(&client2, "dev", &fixture2.repo);
    let bad = client2.call("env.inspect", json!({"env":"dev"}));
    assert_eq!(error_code(&bad), "SYSEMBLE_INTERNAL");
}

// Behavior 19.
#[test]
fn behavior_19_jobs_state_wait_cancel_logs_and_recovery() {
    let fixture = Fixture::new("b19");
    fixture.set_mode("slow");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let slow_job = up["result"]["job"].as_str().unwrap().to_string();
    let status = client.call("job.status", json!({"job":slow_job}));
    assert!(
        matches!(
            status["result"]["state"].as_str(),
            Some("queued" | "running")
        ),
        "{status}"
    );
    let timed = client.call("job.wait", json!({"job":slow_job,"timeout_s":1}));
    assert_eq!(error_code(&timed), "SYSEMBLE_TIMEOUT");
    let waited = client.wait_job(&slow_job, 20);
    assert_eq!(waited["result"]["state"], "succeeded");

    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sh","-c","printf out; printf err >&2; exit 0"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    let waited = client.wait_job(&job, 20);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let logs = client.call("job.logs", json!({"job":job,"tail":1}));
    assert_eq!(logs["result"]["stdout"], "out");
    assert_eq!(logs["result"]["stderr"], "err");

    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sleep","30"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    let cancel = client.call("job.cancel", json!({"job":job}));
    assert_eq!(cancel["result"]["state"], "cancelled");
    let list = client.call("job.list", json!({}));
    assert!(list["result"]["jobs"].as_array().unwrap().len() >= 3);

    // Guest job re-query after a runtime restart uses the unit name.
    let fixture2 = Fixture::new("b19b");
    let scripted = Arc::new(ScriptedExecutor::new());
    *scripted.unit_statuses.lock().unwrap() = BTreeMap::from([(
        "sysemble-job-recovery".to_string(),
        UnitStatus {
            state: "inactive".to_string(),
            running: false,
            exit_code: Some(0),
            result: "success".to_string(),
        },
    )]);
    let mut config = fixture2.config();
    config.executor = scripted;
    let runtime2 = fixture2.start_with(config, true, false, None);
    let client2 = Client::new(runtime2.socket_path());
    up_status(&client2, "dev", &fixture2.repo);
    drop(runtime2);
    // The workspace is now stopped; recovery of a guest job only needs the
    // record's state to be ready, which is what the VM would be if its helper
    // were still alive. Put it back to ready for the job manager test.
    let workspace_path = fixture2.home.path().join("workspaces/dev/workspace.json");
    let mut workspace: Value =
        serde_json::from_str(&fs::read_to_string(&workspace_path).unwrap()).unwrap();
    workspace["state"] = json!("ready");
    fs::write(&workspace_path, serde_json::to_vec(&workspace).unwrap()).unwrap();

    let jobs_dir = fixture2.home.path().join("jobs");
    for (job, guest, unit, state) in [
        (
            "jrecovery01",
            true,
            Some("sysemble-job-recovery"),
            "running",
        ),
        ("jhostrecov01", false, None, "running"),
    ] {
        let dir = jobs_dir.join(job);
        fs::create_dir_all(&dir).unwrap();
        let record = json!({"job":job,"kind":"test","state":state,"env":"dev","created_at":"2026-12-01T00:00:00.000Z","started_at":"2026-12-01T00:00:00.000Z","finished_at":null,"exit_code":null,"result":null,"error":null,"unit":unit,"guest":guest,"session":"s-test"});
        fs::write(dir.join("job.json"), serde_json::to_vec(&record).unwrap()).unwrap();
    }
    let mut config2 = fixture2.config();
    let scripted2 = Arc::new(ScriptedExecutor::new());
    *scripted2.unit_statuses.lock().unwrap() = BTreeMap::from([(
        "sysemble-job-recovery".to_string(),
        UnitStatus {
            state: "inactive".to_string(),
            running: false,
            exit_code: Some(0),
            result: "success".to_string(),
        },
    )]);
    config2.executor = scripted2;
    let supervisor = sysemble_runtime::Supervisor::new(config2).unwrap();
    supervisor.jobs.recover(&supervisor).unwrap();
    let guest = supervisor.jobs.status("jrecovery01", &supervisor).unwrap();
    assert_eq!(guest.state, sysemble_api::JobState::Succeeded, "{guest:?}");
    let host = supervisor.jobs.status("jhostrecov01", &supervisor).unwrap();
    assert_eq!(host.state, sysemble_api::JobState::Interrupted, "{host:?}");
    let error = host.error.as_ref().expect("interrupted error");
    assert_eq!(error.code, sysemble_api::ErrorCode::SysembleCancelled);
    assert!(error.message.contains("runtime restarted"), "{error:?}");
}

// Behavior 20.
#[test]
fn behavior_20_sleep_assertion() {
    let fixture = Fixture::new("b20");
    fixture.set_mode("slow");
    let counters = SleepCounters::default();
    let sleep = Arc::new(AwakeState::new(Box::new(CountingSleep::new(
        counters.clone(),
    ))));
    let runtime = fixture.start_with(fixture.config(), true, false, Some(sleep));
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    assert!(wait_until(Duration::from_secs(3), || counters
        .active
        .load(std::sync::atomic::Ordering::SeqCst)
        > 0));
    client.wait_job(&job, 20);
    assert!(wait_until(Duration::from_secs(3), || counters
        .active
        .load(std::sync::atomic::Ordering::SeqCst)
        == 0));
    let exec = client.call("env.exec", json!({"env":"dev","argv":["sleep","0.5"]}));
    assert_ok(&exec);
    assert_eq!(counters.active.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(counters.acquired.load(std::sync::atomic::Ordering::SeqCst) >= 2);
}

// Behavior 21.
#[test]
fn behavior_21_oplog_target_job_summary_and_verify() {
    let fixture = Fixture::new("b21");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let exec = client.call("env.exec", json!({"env":"dev","argv":["true"]}));
    assert_ok(&exec);
    let run = client.call("env.run", json!({"env":"dev","script":"echo hi\n"}));
    assert_ok(&run);
    client.call("env.down", json!({"env":"dev"}));
    let records = oplog(fixture.home.path());
    let methods: Vec<&str> = records
        .iter()
        .filter_map(|r| r["method"].as_str())
        .collect();
    assert!(methods.contains(&"env.up"));
    assert!(methods.contains(&"env.exec"));
    assert!(methods.contains(&"env.run"));
    assert!(methods.contains(&"env.down"));
    let up = records.iter().find(|r| r["method"] == "env.up").unwrap();
    assert_eq!(up["target"], "dev");
    assert!(up["job"].as_str().is_some_and(|job| job.starts_with('j')));
    assert_eq!(up["summary"], "up: dev");
    let exec = records.iter().find(|r| r["method"] == "env.exec").unwrap();
    assert_eq!(exec["target"], "dev");
    assert_eq!(exec["summary"], "exec: true");
    let verify = client.call("history.verify", json!({}));
    assert_eq!(verify["result"]["ok"], true);
}

// Design 0037: what the helper has to say about a start that worked reaches
// the user word for word, and belongs to that start alone.
#[test]
fn what_the_helper_warns_of_is_in_the_status_until_the_next_start() {
    let fixture = Fixture::new("helper-warns");
    fixture.set_mode("warn");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let said = json!(["no sandbox here", "the disk was copied"]);
    assert_eq!(up_status(&client, "dev", &fixture.repo)["warnings"], said);
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(status["result"]["warnings"], said, "{status}");

    fixture.set_mode("ok");
    client.call("env.down", json!({"env":"dev"}));
    let status = up_status(&client, "dev", &fixture.repo);
    assert_eq!(status["warnings"], json!([]), "{status}");
}

// Design 0037 §4.2: on a Linux host the guest's address leads nowhere, and the
// way in is a socket that the helper names. The address is still what the
// workspace is known by.
#[test]
fn a_workspace_behind_a_socket_keeps_its_address_and_shows_a_command_that_works() {
    let fixture = Fixture::new("behind-socket");
    fixture.set_mode("socket");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let status = up_status(&client, "dev", &fixture.repo);
    let address = status["address"].as_str().unwrap();
    assert!(address.starts_with("192.168.64."), "{status}");
    assert_eq!(status["ssh"]["host"], address);
    let command = status["ssh"]["command"].as_str().unwrap();
    assert!(
        command.contains("ProxyCommand=")
            && command.contains("fake-helper.sh")
            && command.contains(" connect ")
            && command.contains("/run/user/1000/sysemble/ab.ssh")
            && command.ends_with(&format!(" dev@{address}")),
        "{command}"
    );
    let known = fs::read_to_string(status["ssh"]["known_hosts"].as_str().unwrap()).unwrap();
    assert!(
        known.starts_with(&format!("{address},sysemble-sealed ssh-ed25519 ")),
        "{known}"
    );
    assert_eq!(known.lines().count(), 1);
    let record: Value = serde_json::from_slice(
        &fs::read(fixture.home.path().join("workspaces/dev/workspace.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(record["address"], address);
    assert_eq!(
        record["ssh"]["via"]["socket"],
        "/run/user/1000/sysemble/ab.ssh"
    );

    // A helper that names no socket, like the macOS one, leaves no trace of it.
    fixture.set_mode("ok");
    client.call("env.down", json!({"env":"dev"}));
    let status = up_status(&client, "dev", &fixture.repo);
    let command = status["ssh"]["command"].as_str().unwrap();
    assert!(!command.contains("ProxyCommand"), "{command}");
}

// K16: status/list must notice a dead helper before answering.
#[test]
fn k16_status_and_list_report_a_dead_helper() {
    let fixture = Fixture::new("k16dead");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let status = up_status(&client, "dev", &fixture.repo);
    let pid = status["helper"]["pid"].as_i64().unwrap() as i32;
    let killed = std::process::Command::new("kill")
        .arg("-9")
        .arg(pid.to_string())
        .status()
        .unwrap();
    assert!(killed.success());
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(status["result"]["state"], "failed", "{status}");
    assert_eq!(status["result"]["ready"], false);
    assert!(
        status["result"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning
                .as_str()
                .unwrap_or("")
                .contains("helper exited unexpectedly")),
        "{status}"
    );
    let list = client.call("env.list", json!({}));
    let row = list["result"]["envs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "dev")
        .unwrap();
    assert_eq!(row["state"], "failed", "{list}");
}

// K16: ro repo is passed to the helper as --repo-ro.
#[test]
fn k16_repo_ro_is_passed_to_the_helper() {
    let fixture = Fixture::new("k16ro");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({"repo_mode":"ro"}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let args =
        fs::read_to_string(fixture.home.path().join("workspaces/dev/helper-args.txt")).unwrap();
    assert!(args.contains("--repo-ro"), "helper args: {args}");
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(status["result"]["channels"]["repo"], "ro");
}

// K16: a command job keeps its real exit code and both log files.
#[test]
fn k16_detached_job_exit_five_and_logs() {
    let fixture = Fixture::new("k16job");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sh","-c","sleep 0.2; echo job-out; echo job-err >&2; exit 5"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    let waited = client.wait_job(&job, 20);
    assert_eq!(waited["result"]["state"], "failed", "{waited}");
    assert_eq!(waited["result"]["exit_code"], 5, "{waited}");
    assert_eq!(waited["result"]["error"]["code"], "SYSEMBLE_INTERNAL");
    assert!(waited["result"]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("status 5"));
    let logs = client.call("job.logs", json!({"job":job,"tail":10}));
    assert_eq!(logs["result"]["stdout"], "job-out\n", "{logs}");
    assert_eq!(logs["result"]["stderr"], "job-err\n", "{logs}");
    let status = client.call("job.status", json!({"job":job}));
    assert_eq!(status["result"]["exit_code"], 5);
    assert_eq!(status["result"]["state"], "failed");

    let long = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sleep","30"],"detach":true}),
    );
    let long = long["result"]["job"].as_str().unwrap().to_string();
    let cancelled = client.call("job.cancel", json!({"job":long}));
    assert_eq!(cancelled["result"]["state"], "cancelled", "{cancelled}");
    let status = client.call("job.status", json!({"job":long}));
    assert_eq!(
        status["result"]["error"]["code"], "SYSEMBLE_CANCELLED",
        "{status}"
    );
}

// K16/M1-15 §4.6: a failed creation leaves a visible failed record, a stopped
// helper and the lease for the same name; the next up retries from scratch.
#[test]
fn k16_failed_up_keeps_a_retryable_record_and_lease() {
    let fixture = Fixture::new("k16fail");
    fixture.set_mode("fail");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    let failed = client.wait_job(&job, 20);
    assert_eq!(failed["result"]["state"], "failed", "{failed}");
    let record: Value = serde_json::from_slice(
        &fs::read(fixture.home.path().join("workspaces/dev/workspace.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(record["state"], "failed");
    assert!(record["helper"].is_null());
    assert!(
        record["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |warning| warning.as_str().unwrap_or("").contains("bootstrap")
                    || warning.as_str().unwrap_or("").contains("helper")
            ),
        "{record}"
    );
    let lease_file = leases(fixture.home.path());
    assert_eq!(
        lease_file["leases"]["dev"], "192.168.64.200",
        "{lease_file}"
    );
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(status["result"]["state"], "failed");

    fixture.set_mode("ok");
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    assert_eq!(client.wait_job(&job, 30)["result"]["state"], "succeeded");
    client.call("env.rm", json!({"env":"dev"}));
    let lease_file = leases(fixture.home.path());
    assert!(
        lease_file["leases"].get("dev").is_none(),
        "env rm must release the lease: {lease_file}"
    );
}

#[test]
fn delayed_helper_status_is_not_mistaken_for_exit() {
    let fixture = Fixture::new("helper-status-delay");
    fixture.set_mode("status-delay");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(status["result"]["state"], "ready", "{status}");
    assert!(
        status["result"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning
                .as_str()
                .unwrap_or("")
                .contains("temporarily unresponsive")),
        "{status}"
    );
    // `list` must not flip the record to failed either, and carries the same
    // read-only warning.
    let list = client.call("env.list", json!({}));
    assert_eq!(list["result"]["envs"][0]["state"], "ready", "{list}");
    assert!(
        list["result"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning
                .as_str()
                .unwrap_or("")
                .contains("temporarily unresponsive")),
        "{list}"
    );
    // The delayed reply eventually arrives; the same record recovers.
    let deadline = std::time::Instant::now() + Duration::from_secs(12);
    let mut recovered = false;
    while std::time::Instant::now() < deadline {
        let status = client.call("env.status", json!({"env":"dev"}));
        if status.get("error").is_none()
            && status["result"]["state"] == "ready"
            && status["result"]["warnings"]
                .as_array()
                .is_none_or(|warnings| warnings.is_empty())
        {
            recovered = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(recovered, "helper never answered after its delay");
    // Kill the real helper: now the same path must report failed within a
    // bounded time.
    let workspace: Value = serde_json::from_slice(
        &fs::read(fixture.home.path().join("workspaces/dev/workspace.json")).unwrap(),
    )
    .unwrap();
    let pid = workspace["helper"]["pid"].as_i64().unwrap() as i32;
    unsafe { libc::kill(pid, libc::SIGKILL) };
    let mut failed = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        let status = client.call("env.status", json!({"env":"dev"}));
        if status.get("error").is_none() && status["result"]["state"] == "failed" {
            failed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(failed, "killed helper was not reported failed");
}

#[test]
fn job_status_query_failures_do_not_finish_the_job() {
    use sysemble_runtime::exec::{UnitResult, UnitStatus};
    let fixture = Fixture::new("job-status-evidence");
    let scripted = Arc::new(ScriptedExecutor::new());
    let mut config = fixture.config();
    config.executor = scripted.clone();
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up_status(&client, "dev", &fixture.repo);
    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sh","-c","sleep 30"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    let unit = format!("sysemble-job-{job}");
    scripted.unit_statuses.lock().unwrap().insert(
        unit.clone(),
        UnitStatus {
            state: "active".to_string(),
            running: true,
            exit_code: None,
            result: String::new(),
        },
    );
    scripted
        .fail_unit_status
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let status = client.call("job.status", json!({"job":job}));
    assert_eq!(status["result"]["state"], "running", "{status}");
    scripted
        .fail_unit_status
        .store(false, std::sync::atomic::Ordering::SeqCst);
    scripted.unit_statuses.lock().unwrap().insert(
        unit.clone(),
        UnitStatus {
            state: "gone".to_string(),
            running: false,
            exit_code: None,
            result: "gone".to_string(),
        },
    );
    let status = client.call("job.status", json!({"job":job}));
    assert_eq!(status["result"]["state"], "interrupted", "{status}");
    assert_eq!(
        status["result"]["error"]["code"], "SYSEMBLE_CANCELLED",
        "{status}"
    );

    // Durable result wins even when systemd says the unit is gone.
    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sh","-c","sleep 30"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    let unit = format!("sysemble-job-{job}");
    scripted.unit_statuses.lock().unwrap().insert(
        unit,
        UnitStatus {
            state: "gone".to_string(),
            running: false,
            exit_code: None,
            result: "gone".to_string(),
        },
    );
    scripted.unit_results.lock().unwrap().insert(
        format!("/var/tmp/sysemble-jobs/{job}.result"),
        UnitResult {
            exit_code: 7,
            finished_at: Some("2026-12-01T00:00:00Z".to_string()),
        },
    );
    let status = client.call("job.status", json!({"job":job}));
    assert_eq!(status["result"]["state"], "failed", "{status}");
    assert_eq!(status["result"]["exit_code"], 7, "{status}");
    assert_eq!(
        status["result"]["finished_at"], "2026-12-01T00:00:00Z",
        "{status}"
    );
}

#[test]
fn waiting_connection_disconnect_does_not_cancel_env_up() {
    let fixture = Fixture::new("wait-disconnect");
    fixture.set_mode("slow");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    // A client that sends job.wait and disconnects mid-wait only stops waiting.
    let mut stream = std::os::unix::net::UnixStream::connect(&client.socket).unwrap();
    let request = json!({
        "v": 11,"id":"wait-disconnect","method":"job.wait",
        "params":{"job":job,"timeout_s":30},
        "client":{"cli":"test","session":"s-test","agent":"test","cwd":"/tmp","actor":"user"}
    });
    use std::io::Write;
    stream
        .write_all(serde_json::to_string(&request).unwrap().as_bytes())
        .unwrap();
    stream.write_all(b"\n").unwrap();
    stream.flush().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    drop(stream);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let mut final_state = String::new();
    while std::time::Instant::now() < deadline {
        let status = client.call("job.status", json!({"job":job}));
        final_state = status["result"]["state"].as_str().unwrap_or("").to_string();
        if matches!(
            final_state.as_str(),
            "succeeded" | "failed" | "cancelled" | "interrupted"
        ) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(final_state, "succeeded", "{up}");
    assert_eq!(
        client.call("env.status", json!({"env":"dev"}))["result"]["state"],
        "ready"
    );
}

/// One request from a client that is in the directory `cwd`.
fn call_from(client: &Client, cwd: &Path, method: &str, params: Value) -> Value {
    let mut stream = UnixStream::connect(&client.socket).unwrap();
    let request = json!({
        "v": 11, "id": "from", "method": method, "params": params,
        "client": {"cli": "test", "session": "s-test", "agent": "test", "cwd": cwd, "actor": "user"}
    });
    writeln!(stream, "{request}").unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn a_relative_repository_is_meant_from_where_the_client_is() {
    let fixture = Fixture::new("relative-repo");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let repo = fs::canonicalize(&fixture.repo).unwrap();
    let inside = repo.join("inside");
    fs::create_dir_all(&inside).unwrap();
    // Not from where the runtime is: for the app that is `/`.
    for (name, cwd, asked, meant) in [
        ("here", &repo, ".", &repo),
        ("up", &inside, "..", &repo),
        ("below", &repo, "inside", &inside),
        ("full", &inside, repo.to_str().unwrap(), &repo),
    ] {
        let up = call_from(&client, cwd, "env.up", json!({"name": name, "repo": asked}));
        let job = up["result"]["job"]
            .as_str()
            .unwrap_or_else(|| panic!("{up}"));
        let done = client.call("job.wait", json!({"job": job, "timeout_s": 30}));
        assert_eq!(done["result"]["state"], "succeeded", "{done}");
        let status = client.call("env.status", json!({"env": name}));
        assert_eq!(
            status["result"]["repo"]["host"],
            meant.to_str().unwrap(),
            "{asked} from {}",
            cwd.display()
        );
        assert_ok(&client.call("env.rm", json!({"env": name})));
    }
    for (cwd, asked) in [(repo.as_path(), "missing"), (Path::new(""), ".")] {
        let refused = call_from(&client, cwd, "env.up", json!({"name": "no", "repo": asked}));
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{refused}"
        );
    }
}

#[test]
fn busy_during_up_names_the_job_and_cancel_command() {
    let fixture = Fixture::new("up-busy-job");
    fixture.set_mode("slow");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    // Wait until the host job is actually running and still holds the
    // workspace reservation.
    assert!(wait_until(Duration::from_secs(10), || {
        client.call("job.status", json!({"job":job}))["result"]["state"] == "running"
    }));
    let down = client.call("env.down", json!({"env":"dev"}));
    assert_eq!(error_code(&down), "SYSEMBLE_BUSY", "{down}");
    let message = down["error"]["message"].as_str().unwrap();
    assert!(message.contains(&job), "{message}");
    assert!(
        message.contains(&format!("sysemble job cancel {job}")),
        "{message}"
    );
    assert_eq!(
        client.wait_job(&job, 30)["result"]["state"],
        "succeeded",
        "up should finish after the rejected down"
    );
}

#[test]
fn command_and_idempotent_up_are_busy_while_helper_status_is_delayed() {
    let fixture = Fixture::new("helper-status-delay-command");
    fixture.set_mode("status-delay");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let second = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(
        second["result"]["error"]["code"], "SYSEMBLE_BUSY",
        "{second}"
    );
    let blocked = exec_frames(&client, json!(["true"]), json!({}))
        .last()
        .cloned()
        .unwrap();
    assert_eq!(error_code(&blocked), "SYSEMBLE_BUSY", "{blocked}");
}

#[test]
fn up_start_window_mutations_get_busy_not_not_found() {
    let fixture = Fixture::new("up-window-busy");
    let mut config = fixture.config();
    config.up_test_pause = Some(Duration::from_secs(5));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    // Read-only queries keep their pre-existing behavior in this window: no
    // record exists yet, so they report NOT_FOUND (unlike helper-unresponsive
    // queries, which answer from the record).
    let status = client.call("env.status", json!({"env":"dev"}));
    assert_eq!(error_code(&status), "SYSEMBLE_NOT_FOUND", "{status}");
    let list = client.call("env.list", json!({}));
    assert_eq!(list["result"]["envs"], json!([]), "{list}");
    for method in ["env.checkpoints", "env.inspect"] {
        let response = client.call(method, json!({"env":"dev"}));
        assert_eq!(
            error_code(&response),
            "SYSEMBLE_NOT_FOUND",
            "{method}: {response}"
        );
    }
    for (method, params) in [
        ("env.down", json!({"env":"dev"})),
        ("env.rm", json!({"env":"dev"})),
        ("env.exec", json!({"env":"dev","argv":["true"]})),
        ("env.run", json!({"env":"dev","script":"true"})),
        (
            "env.up",
            json!({"name":"dev","repo":fixture.repo.display().to_string()}),
        ),
        ("env.restore", json!({"env":"dev","checkpoint":"c1"})),
        ("env.reset", json!({"env":"dev"})),
        ("env.checkpoint", json!({"env":"dev"})),
        ("env.diff", json!({"env":"dev"})),
        ("env.takeover", json!({"env":"dev"})),
        ("env.handback", json!({"env":"dev"})),
    ] {
        let response = if method == "env.exec" {
            exec_frames(&client, json!(["true"]), json!({"env":"dev"}))
                .last()
                .cloned()
                .unwrap()
        } else {
            client.call(method, params)
        };
        assert_eq!(
            error_code(&response),
            "SYSEMBLE_BUSY",
            "{method}: {response}"
        );
        let message = response["error"]["message"].as_str().unwrap();
        assert!(message.contains(&job), "{method}: {message}");
        assert!(
            message.contains(&format!("sysemble job cancel {job}")),
            "{method}: {message}"
        );
    }
    let finish = client.call("env.finish", json!({}));
    let outcome = finish["result"]["outcomes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|outcome| outcome["env"] == "dev")
        .expect("finish must include the starting workspace");
    assert_eq!(outcome["action"], "skipped", "{finish}");
    let finish_error = outcome["error"].as_str().unwrap();
    assert!(finish_error.contains(&job), "{finish_error}");
    assert!(
        finish_error.contains(&format!("sysemble job cancel {job}")),
        "{finish_error}"
    );
    let never = client.call("env.down", json!({"env":"never-created"}));
    assert_eq!(error_code(&never), "SYSEMBLE_NOT_FOUND", "{never}");
    client.call("job.cancel", json!({"job":job}));
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    let mut final_state = String::new();
    while std::time::Instant::now() < deadline {
        let status = client.call("job.status", json!({"job":job}));
        final_state = status["result"]["state"].as_str().unwrap_or("").to_string();
        if matches!(
            final_state.as_str(),
            "cancelled" | "failed" | "succeeded" | "interrupted"
        ) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(final_state, "cancelled", "job {job} did not cancel");
    // K16 keeps a failed creation record, so cancellation may leave a
    // stopped/failed record rather than an unknown name. Wait for the worker
    // to release the reservation, then accept either contractual outcome.
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    let after = loop {
        let response = client.call("env.down", json!({"env":"dev"}));
        if error_code(&response) != "SYSEMBLE_BUSY" || std::time::Instant::now() >= deadline {
            break response;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        error_code(&after) == "SYSEMBLE_NOT_FOUND" || after["result"]["state"] == "stopped",
        "{after}"
    );
}

#[test]
fn up_failure_before_record_removes_pending_name() {
    let fixture = Fixture::new("up-fail-before-record");
    let mut config = fixture.config();
    config.up_test_fail_before_record = true;
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    let job = up["result"]["job"].as_str().unwrap().to_string();
    let failed = client.wait_job(&job, 15);
    assert_eq!(failed["result"]["state"], "failed", "{failed}");
    let down = client.call("env.down", json!({"env":"dev"}));
    assert_eq!(error_code(&down), "SYSEMBLE_NOT_FOUND", "{down}");
    // Omitted-name resolution must no longer consider `dev` a candidate.
    let omitted = client.call("env.down", json!({}));
    assert_eq!(
        error_code(&omitted),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{omitted}"
    );
}

#[test]
fn up_panic_before_record_removes_pending_name() {
    let fixture = Fixture::new("up-panic-before-record");
    let mut config = fixture.config();
    config.up_test_panic_before_record = true;
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let up = client.call(
        "env.up",
        json!({"name":"dev","repo":fixture.repo.display().to_string()}),
    );
    assert!(up.get("error").is_none(), "{up}");
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    let omitted = loop {
        let response = client.call("env.down", json!({}));
        if error_code(&response) == "SYSEMBLE_INVALID_ARGUMENT"
            || std::time::Instant::now() >= deadline
        {
            break response;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        error_code(&omitted),
        "SYSEMBLE_INVALID_ARGUMENT",
        "pending name leaked after panic: {omitted}"
    );
    let down = client.call("env.down", json!({"env":"dev"}));
    assert_eq!(error_code(&down), "SYSEMBLE_NOT_FOUND", "{down}");
}

#[test]
fn refresh_reads_result_again_after_the_unit_is_seen_stopped() {
    use sysemble_runtime::exec::UnitResult;
    for (exit_code, expected_state) in [(0, "succeeded"), (7, "failed")] {
        let fixture = Fixture::new(&format!("result-race-{exit_code}"));
        let scripted = Arc::new(ScriptedExecutor::new());
        let mut config = fixture.config();
        config.executor = scripted.clone();
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        client.up("dev", &fixture.repo, json!({}));
        let detach = client.call(
            "env.exec",
            json!({"env":"dev","argv":["sh","-c","sleep 30"],"detach":true}),
        );
        let job = detach["result"]["job"].as_str().unwrap().to_string();
        let unit = format!("sysemble-job-{job}");
        scripted.unit_statuses.lock().unwrap().insert(
            unit,
            sysemble_runtime::exec::UnitStatus {
                state: "gone".to_string(),
                running: false,
                exit_code: None,
                result: "success".to_string(),
            },
        );
        {
            let mut sequence = scripted.unit_result_sequence.lock().unwrap();
            sequence.push_back(Ok(None));
            sequence.push_back(Ok(Some(UnitResult {
                exit_code,
                finished_at: Some("2026-12-02T00:00:00Z".to_string()),
            })));
        }
        let status = client.call("job.status", json!({"job":job}));
        assert_eq!(status["result"]["state"], expected_state, "{status}");
        assert_eq!(status["result"]["exit_code"], exit_code, "{status}");
        assert_eq!(
            status["result"]["finished_at"], "2026-12-02T00:00:00Z",
            "{status}"
        );
    }
}

#[test]
fn refresh_keeps_running_when_a_result_read_fails() {
    use sysemble_runtime::exec::UnitResult;
    let fixture = Fixture::new("result-read-failure");
    let scripted = Arc::new(ScriptedExecutor::new());
    let mut config = fixture.config();
    config.executor = scripted.clone();
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sh","-c","sleep 30"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    let unit = format!("sysemble-job-{job}");
    scripted.unit_statuses.lock().unwrap().insert(
        unit,
        sysemble_runtime::exec::UnitStatus {
            state: "gone".to_string(),
            running: false,
            exit_code: None,
            result: "success".to_string(),
        },
    );
    scripted.unit_result_sequence.lock().unwrap().push_back(Err(
        sysemble_runtime::exec::ExecError::Failed("injected result parse failure".to_string()),
    ));
    let status = client.call("job.status", json!({"job":job}));
    assert_eq!(status["result"]["state"], "running", "{status}");
    scripted
        .unit_result_sequence
        .lock()
        .unwrap()
        .push_back(Ok(Some(UnitResult {
            exit_code: 0,
            finished_at: Some("2026-12-02T00:00:00Z".to_string()),
        })));
    let status = client.call("job.status", json!({"job":job}));
    assert_eq!(status["result"]["state"], "succeeded", "{status}");

    // The confirmation read after "unit stopped" failing must also keep the
    // job running instead of turning the absence into interrupted.
    let detach = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sh","-c","sleep 30"],"detach":true}),
    );
    let job = detach["result"]["job"].as_str().unwrap().to_string();
    let unit = format!("sysemble-job-{job}");
    scripted.unit_statuses.lock().unwrap().insert(
        unit,
        sysemble_runtime::exec::UnitStatus {
            state: "gone".to_string(),
            running: false,
            exit_code: None,
            result: "success".to_string(),
        },
    );
    {
        let mut sequence = scripted.unit_result_sequence.lock().unwrap();
        sequence.push_back(Ok(None));
        sequence.push_back(Err(sysemble_runtime::exec::ExecError::Failed(
            "injected confirmation read failure".to_string(),
        )));
    }
    let status = client.call("job.status", json!({"job":job}));
    assert_eq!(status["result"]["state"], "running", "{status}");
    scripted
        .unit_result_sequence
        .lock()
        .unwrap()
        .push_back(Ok(Some(UnitResult {
            exit_code: 0,
            finished_at: Some("2026-12-02T00:00:00Z".to_string()),
        })));
    let status = client.call("job.status", json!({"job":job}));
    assert_eq!(status["result"]["state"], "succeeded", "{status}");
}
