//! Credentials through the socket (M4 contract Q7, Q13; design 0016 §8).
//! The local executor stands in for a guest: a link to the host socket
//! stands in for the forward, and the system's own `ssh-agent` serves keys.

mod support;

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::credential::store::{MemoryVault, Vault};

const TOKEN: &str = "ghp_TESTONLY0123456789abcdef";
const LOOSE: &str = r#"{"gates": {"rm": false, "network": false, "credential": false}, "approval_timeout_s": 86400, "auth": "device_owner"}"#;

struct Running {
    _runtime: Box<dyn std::any::Any>,
    fixture: Fixture,
    client: Client,
    vault: Arc<MemoryVault>,
}

fn running(tag: &str) -> Running {
    let fixture = Fixture::new(tag);
    let vault = Arc::new(MemoryVault::default());
    let mut config = fixture.config();
    config.vault = vault.clone();
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    Running {
        fixture,
        client,
        vault,
        _runtime: Box::new(runtime),
    }
}

impl Running {
    fn home(&self) -> &Path {
        self.fixture.home.path()
    }

    fn add(&self, name: &str, kind: &str, hosts: &[&str], value: &str) -> Value {
        self.client.call_as(
            "credential.add",
            json!({"name": name, "kind": kind, "hosts": hosts, "value": value, "auth": "device_owner"}),
            "user",
        )
    }

    fn up(&self, name: &str) {
        let up = self.client.up(name, &self.fixture.repo, json!({}));
        assert_eq!(up["result"]["state"], "succeeded", "{up}");
    }

    fn loosen(&self) {
        let set = self
            .client
            .call_as("gate.set", serde_json::from_str(LOOSE).unwrap(), "user");
        assert!(set.get("error").is_none(), "{set}");
    }

    fn agent(&self, method: &str, params: Value) -> Value {
        self.client.call_as(method, params, "agent")
    }

    /// `env.exec` as the agent; every frame.
    fn exec(&self, env: &str, script: &str) -> Vec<Value> {
        self.client.frames(
            "env.exec",
            json!({"env": env, "argv": ["sh", "-c", script]}),
            "s-test",
            "agent",
        )
    }

    /// A variable as the agent's command in `env` sees it.
    fn variable(&self, env: &str, name: &str) -> String {
        stdout(&self.exec(env, &format!("printf '%s' \"${{{name}}}\"")))
    }

    fn attached_to(&self, name: &str) -> Vec<Value> {
        let list = self.agent("credential.list", json!({}));
        list["result"]["credentials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .map(|entry| entry["attached_to"].as_array().unwrap().clone())
            .unwrap_or_default()
    }
}

fn stdout(frames: &[Value]) -> String {
    frames
        .iter()
        .filter(|frame| frame["event"] == "stdout")
        .map(|frame| frame["data"].as_str().unwrap_or(""))
        .collect()
}

/// Ask the credential socket the way `git` asks its helper.
fn ask(socket: &str, host: &str) -> String {
    let mut stream = UnixStream::connect(socket).expect("connect to the credential socket");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(stream, "protocol=https\nhost={host}\n\n").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

/// One request straight to the runtime's socket, whatever its actor says
/// (the test client sends the user's own decisions through the door).
fn on_the_socket(socket: &Path, method: &str, params: Value, actor: &str) -> Value {
    let mut stream = UnixStream::connect(socket).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let request = json!({
        "v": 11, "id": "raw-1", "method": method, "params": params,
        "client": {"cli": "test", "session": "s-test", "agent": "test", "cwd": "/tmp", "actor": actor}
    });
    writeln!(stream, "{request}").unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let last = text.lines().last().expect("a frame");
    serde_json::from_str(last).unwrap()
}

/// Every file under `dir` whose bytes hold `needle`.
fn files_holding(dir: &Path, needle: &[u8]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                let bytes = std::fs::read(entry.path()).unwrap_or_default();
                if bytes.windows(needle.len()).any(|window| window == needle) {
                    found.push(entry.path());
                }
            }
        }
    }
    found
}

#[test]
fn credentials_are_registered_only_from_the_app_and_their_values_are_never_written() {
    let running = running("m4a-cred-add");
    let params = json!({"name": "gh", "kind": "token", "hosts": ["github.com"], "value": TOKEN, "auth": "device_owner"});

    // From the socket, whatever it says about its actor — `user` included,
    // with the test host trusting what clients say about themselves.
    for actor in ["agent", "system", "user"] {
        let refused = on_the_socket(
            &running.client.socket,
            "credential.add",
            params.clone(),
            actor,
        );
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_USER_IN_CONTROL",
            "{refused}"
        );
    }
    // From the app, only with the device owner's verification.
    let mut unverified = params.clone();
    unverified["auth"] = Value::Null;
    let refused = running.client.call_as("credential.add", unverified, "user");
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
    assert!(running.vault.get("gh").unwrap().is_none());

    let added = running.add("gh", "token", &["github.com"], TOKEN);
    assert_eq!(added["result"]["name"], "gh", "{added}");
    assert!(!added.to_string().contains(TOKEN), "{added}");
    assert_eq!(
        running.vault.get("gh").unwrap().as_deref(),
        Some(TOKEN.as_bytes())
    );

    // A second one by the same name, a bad host, a bad value: refused.
    for (name, hosts, value) in [
        ("gh", vec!["github.com"], TOKEN),
        ("other", vec!["GitHub.com"], TOKEN),
        ("short", vec!["github.com"], "abc"),
    ] {
        let refused = running.add(name, "token", &hosts, value);
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{refused}"
        );
    }

    // The list is names, kinds, hosts; no value.
    let list = running.agent("credential.list", json!({}));
    let entry = &list["result"]["credentials"][0];
    assert_eq!(entry["name"], "gh", "{list}");
    assert_eq!(entry["kind"], "token");
    assert_eq!(entry["hosts"], json!(["github.com"]));
    assert_eq!(entry["attached_to"], json!([]));
    assert!(!list.to_string().contains(TOKEN));

    // The operation log's line is the digest of the parameters without the
    // value (K11's one exception), and no file under the home holds it.
    let line = oplog(running.home())
        .into_iter()
        .find(|line| line["method"] == "credential.add" && line["result"] == "ok")
        .expect("a line for credential.add");
    let mut without = params.clone();
    without.as_object_mut().unwrap().remove("value");
    assert_eq!(
        line["params_sha256"],
        sysemble_runtime::oplog::params_sha256(&without),
        "{line}"
    );
    assert_eq!(line["actor"], "user");
    assert!(
        files_holding(running.home(), TOKEN.as_bytes()).is_empty(),
        "{:?}",
        files_holding(running.home(), TOKEN.as_bytes())
    );

    // Removing it: from the socket refused, from the app gone everywhere.
    for actor in ["agent", "user"] {
        let refused = on_the_socket(
            &running.client.socket,
            "credential.rm",
            json!({"name": "gh"}),
            actor,
        );
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_USER_IN_CONTROL",
            "{refused}"
        );
    }
    assert!(running.vault.get("gh").unwrap().is_some());
    let removed = running
        .client
        .call_as("credential.rm", json!({"name": "gh"}), "user");
    assert_eq!(removed["result"]["detached_from"], json!([]), "{removed}");
    assert!(running.vault.get("gh").unwrap().is_none());
    let list = running.agent("credential.list", json!({}));
    assert_eq!(list["result"]["credentials"], json!([]), "{list}");
    let missing = running
        .client
        .call_as("credential.rm", json!({"name": "gh"}), "user");
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND", "{missing}");
}

#[test]
fn attaching_waits_for_approval_and_the_token_goes_only_to_its_hosts() {
    let running = running("m4a-cred-attach");
    running.add(
        "gh",
        "token",
        &["github.com", "git.example.test:8443"],
        TOKEN,
    );
    running.up("dev");
    assert_eq!(running.variable("dev", "SYSEMBLE_CREDENTIAL_SOCK"), "");

    // The gate is on by default: the request waits, nothing is served.
    let held = running.agent("credential.attach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(error_code(&held), "SYSEMBLE_APPROVAL_REQUIRED", "{held}");
    assert_eq!(held["error"]["details"]["gate"], "credential", "{held}");
    let job = held["error"]["details"]["job"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(running.attached_to("gh").is_empty());
    assert_eq!(running.variable("dev", "SYSEMBLE_CREDENTIAL_SOCK"), "");
    // What the user is asked: the credential the runtime found, by name.
    let waiting = running.agent("approval.list", json!({}));
    assert_eq!(
        waiting["result"]["approvals"][0]["summary"],
        "attach credential gh (token, for git.example.test:8443, github.com) to workspace dev",
        "{waiting}"
    );
    let approved = running.client.call_as(
        "approval.decide",
        json!({"job": job, "decision": "approve"}),
        "user",
    );
    assert!(approved.get("error").is_none(), "{approved}");
    let done = running.client.wait_job(&job, 30);
    assert_eq!(done["result"]["state"], "succeeded", "{done}");
    assert_eq!(done["result"]["result"]["attached"], true, "{done}");
    assert_eq!(done["result"]["result"]["env"], "dev", "{done}");
    assert_eq!(running.attached_to("gh"), vec![json!("dev")]);

    // What a command in the workspace gets: where to ask, and git told to.
    let socket = running.variable("dev", "SYSEMBLE_CREDENTIAL_SOCK");
    assert!(socket.ends_with("/credential.sock"), "{socket}");
    assert_eq!(running.variable("dev", "GIT_CONFIG_COUNT"), "1");
    assert_eq!(
        running.variable("dev", "GIT_CONFIG_KEY_0"),
        "credential.helper"
    );
    assert_eq!(
        running.variable("dev", "GIT_CONFIG_VALUE_0"),
        "/run/sysemble-tools/sysemble-guest credential"
    );
    // A variable the agent set itself wins.
    let frames = running.client.frames(
        "env.exec",
        json!({"env": "dev", "argv": ["sh", "-c", "printf '%s' \"$GIT_CONFIG_COUNT\""], "env_vars": {"GIT_CONFIG_COUNT": "0"}}),
        "s-test",
        "agent",
    );
    assert_eq!(stdout(&frames), "0");

    // The token goes to its hosts, exactly; to nothing else.
    assert_eq!(
        ask(&socket, "github.com"),
        format!("username=x-access-token\npassword={TOKEN}\n\n")
    );
    assert!(ask(&socket, "git.example.test:8443").contains(TOKEN));
    for other in ["gitlab.com", "github.com.evil.test", "git.example.test"] {
        assert_eq!(ask(&socket, other), "\n", "{other}");
    }

    // Attaching what is attached already: no second approval.
    let again = running.agent("credential.attach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(again["result"]["attached"], true, "{again}");

    // Detaching takes no approval, and the socket stops answering.
    let off = running.agent("credential.detach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(off["result"]["attached"], false, "{off}");
    assert!(running.attached_to("gh").is_empty());
    assert_eq!(running.variable("dev", "SYSEMBLE_CREDENTIAL_SOCK"), "");
    assert!(UnixStream::connect(&socket).is_err(), "{socket}");
    let not_attached = running.agent("credential.detach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(
        error_code(&not_attached),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{not_attached}"
    );
}

#[test]
fn what_cannot_be_attached_is_refused_before_any_approval() {
    let running = running("m4a-cred-refuse");
    running.add("gh", "token", &["github.com"], TOKEN);
    running.add(
        "gh2",
        "token",
        &["github.com", "gitlab.com"],
        "ghp_OTHERTESTONLY012345",
    );

    // An unknown credential; a workspace that does not run.
    let unknown = running.agent("credential.attach", json!({"env": "dev", "name": "nope"}));
    assert_ne!(
        error_code(&unknown),
        "SYSEMBLE_APPROVAL_REQUIRED",
        "{unknown}"
    );
    running.up("dev");
    let unknown = running.agent("credential.attach", json!({"env": "dev", "name": "nope"}));
    assert_eq!(error_code(&unknown), "SYSEMBLE_NOT_FOUND", "{unknown}");
    assert_eq!(
        unknown["error"]["next"], "sysemble credential list",
        "{unknown}"
    );
    let down = running.agent("env.down", json!({"env": "dev"}));
    assert!(down.get("error").is_none(), "{down}");
    let stopped = running.agent("credential.attach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(error_code(&stopped), "SYSEMBLE_NOT_READY", "{stopped}");
    assert_eq!(stopped["error"]["next"], "sysemble env up dev", "{stopped}");

    // Two tokens for one host on one workspace: the second is refused.
    running.up("dev");
    running.loosen();
    let first = running.agent("credential.attach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(first["result"]["attached"], true, "{first}");
    let overlap = running.agent("credential.attach", json!({"env": "dev", "name": "gh2"}));
    assert_eq!(
        error_code(&overlap),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{overlap}"
    );
    assert!(error_message(&overlap).contains("github.com"), "{overlap}");

    // While the user holds the workspace, the agent cannot attach.
    let taken = running
        .client
        .call_as("env.takeover", json!({"env": "dev"}), "user");
    assert!(taken.get("error").is_none(), "{taken}");
    let user_holds = running.agent("credential.attach", json!({"env": "dev", "name": "gh2"}));
    assert_eq!(
        error_code(&user_holds),
        "SYSEMBLE_USER_IN_CONTROL",
        "{user_holds}"
    );
    let user_holds = running.agent("credential.detach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(
        error_code(&user_holds),
        "SYSEMBLE_USER_IN_CONTROL",
        "{user_holds}"
    );
    // The user may take it off.
    let off = running.client.call_as(
        "credential.detach",
        json!({"env": "dev", "name": "gh"}),
        "user",
    );
    assert_eq!(off["result"]["attached"], false, "{off}");
}

#[test]
fn an_attached_token_is_masked_in_answers_events_and_job_logs() {
    let running = running("m4a-cred-mask");
    running.add("gh", "token", &["github.com"], TOKEN);
    running.up("dev");
    running.loosen();
    let attached = running.agent("credential.attach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(attached["result"]["attached"], true, "{attached}");
    let placeholder = "[credential:gh]";

    // The value printed by a command: events, split across two writes.
    let half = TOKEN.len() / 2;
    let frames = running.exec(
        "dev",
        &format!(
            "printf 'a %s' '{}'; sleep 0.2; printf '%s b\\n' '{}'; printf '{}' >&2",
            &TOKEN[..half],
            &TOKEN[half..],
            TOKEN
        ),
    );
    let all = serde_json::to_string(&frames).unwrap();
    assert!(!all.contains(TOKEN), "{all}");
    assert_eq!(stdout(&frames), format!("a {placeholder} b\n"));
    assert!(all.contains(placeholder), "{all}");

    // Bytes that are not UTF-8 travel as base64; the value inside is masked.
    let frames = running.exec("dev", &format!("printf '\\377{TOKEN}\\377'"));
    let encoded: Vec<u8> = frames
        .iter()
        .filter(|frame| frame["event"] == "stdout")
        .flat_map(|frame| {
            frame["data_b64"]
                .as_str()
                .map(|text| sysemble_api::base64_decode(text).unwrap())
                .unwrap_or_else(|| frame["data"].as_str().unwrap_or("").as_bytes().to_vec())
        })
        .collect();
    assert_eq!(
        encoded,
        [b"\xff".as_slice(), placeholder.as_bytes(), b"\xff"].concat()
    );

    // env.run: the steps' output in the answer.
    let run = running.agent(
        "env.run",
        json!({"env": "dev", "script": format!("#!/bin/sh\necho step {TOKEN}\n")}),
    );
    assert!(!run.to_string().contains(TOKEN), "{run}");
    assert!(run.to_string().contains(placeholder), "{run}");

    // An error message that carries it.
    let error = running.agent(
        "env.exec",
        json!({"env": "dev", "argv": [format!("/nonexistent/{TOKEN}")]}),
    );
    assert!(!error.to_string().contains(TOKEN), "{error}");

    // An envelope refused before it reaches a method quotes what was sent.
    let refused = on_the_socket(
        &running.client.socket,
        "env.exec",
        json!({"env": "dev", "argv": ["true"], "timeout_s": TOKEN}),
        "agent",
    );
    assert!(error_code(&refused).starts_with("SYSEMBLE_"), "{refused}");
    assert!(!refused.to_string().contains(TOKEN), "{refused}");
    let mut stream = UnixStream::connect(&running.client.socket).unwrap();
    writeln!(
        stream,
        "{}",
        json!({"v": 11, "id": "raw-2", "method": "env.list", "params": {}, "client": {"cli": "test", "session": "s", "agent": "a", "cwd": "/", "actor": TOKEN}})
    )
    .unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    assert!(text.contains("\"error\""), "{text}");
    assert!(!text.contains(TOKEN), "{text}");

    // A background command: its log through job.logs, and the job's files.
    let detached = running.agent(
        "env.exec",
        json!({"env": "dev", "argv": ["sh", "-c", format!("echo bg {TOKEN}")], "detach": true}),
    );
    let job = detached["result"]["job"].as_str().expect("job").to_string();
    let done = running.client.wait_job(&job, 30);
    assert_eq!(done["result"]["state"], "succeeded", "{done}");
    let logs = running.agent("job.logs", json!({"job": job}));
    assert_eq!(
        logs["result"]["stdout"],
        format!("bg {placeholder}\n"),
        "{logs}"
    );
    let jobs = running.home().join("jobs");
    assert!(
        files_holding(&jobs, TOKEN.as_bytes()).is_empty(),
        "{:?}",
        files_holding(&jobs, TOKEN.as_bytes())
    );
    // The operation log never holds it either.
    assert!(files_holding(&running.home().join("oplog"), TOKEN.as_bytes()).is_empty());

    // Once it is off every workspace, nothing is masked any more.
    let off = running.agent("credential.detach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(off["result"]["attached"], false, "{off}");
    let frames = running.exec("dev", &format!("printf '%s' '{TOKEN}'"));
    assert_eq!(stdout(&frames), TOKEN);
}

#[test]
fn stopping_a_workspace_or_removing_the_credential_takes_it_off() {
    let running = running("m4a-cred-off");
    running.add("gh", "token", &["github.com"], TOKEN);
    running.up("dev");
    running.up("two");
    running.loosen();
    for env in ["dev", "two"] {
        let attached = running.agent("credential.attach", json!({"env": env, "name": "gh"}));
        assert_eq!(attached["result"]["attached"], true, "{attached}");
    }
    let socket = running.variable("dev", "SYSEMBLE_CREDENTIAL_SOCK");

    // Down: off that workspace, and not back after it comes up again.
    let down = running.agent("env.down", json!({"env": "dev"}));
    assert!(down.get("error").is_none(), "{down}");
    assert_eq!(running.attached_to("gh"), vec![json!("two")]);
    assert!(UnixStream::connect(&socket).is_err());
    running.up("dev");
    assert!(running.attached_to("gh") == vec![json!("two")]);
    assert_eq!(running.variable("dev", "SYSEMBLE_CREDENTIAL_SOCK"), "");

    // Removed: off every workspace first.
    let removed = running
        .client
        .call_as("credential.rm", json!({"name": "gh"}), "user");
    assert_eq!(
        removed["result"]["detached_from"],
        json!(["two"]),
        "{removed}"
    );
    assert_eq!(running.variable("two", "SYSEMBLE_CREDENTIAL_SOCK"), "");
    assert!(running.vault.get("gh").unwrap().is_none());

    // Taking one off when what is left cannot be served (its value is gone
    // from the vault): everything comes off that workspace, and the value
    // taken off is not served on.
    running.add("gh", "token", &["github.com"], TOKEN);
    running.add("lab", "token", &["gitlab.com"], "glpat-TESTONLY0123456789");
    for name in ["gh", "lab"] {
        let attached = running.agent("credential.attach", json!({"env": "dev", "name": name}));
        assert_eq!(attached["result"]["attached"], true, "{attached}");
    }
    let socket = running.variable("dev", "SYSEMBLE_CREDENTIAL_SOCK");
    assert!(ask(&socket, "github.com").contains(TOKEN));
    running.vault.delete("lab").unwrap();
    let off = running.agent("credential.detach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(off["result"]["attached"], false, "{off}");
    assert!(running.attached_to("gh").is_empty());
    assert!(running.attached_to("lab").is_empty());
    match UnixStream::connect(&socket) {
        Err(_) => {}
        Ok(_) => assert!(!ask(&socket, "github.com").contains(TOKEN), "still served"),
    }
}

#[test]
fn a_workspace_that_dies_comes_back_without_what_was_attached() {
    let running = running("m4a-cred-crash");
    running.add("gh", "token", &["github.com"], TOKEN);
    running.up("dev");
    running.loosen();
    let attached = running.agent("credential.attach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(attached["result"]["attached"], true, "{attached}");
    let socket = running.variable("dev", "SYSEMBLE_CREDENTIAL_SOCK");
    let status = running.agent("env.status", json!({"env": "dev"}));
    let pid = status["result"]["helper"]["pid"]
        .as_i64()
        .expect("helper pid");
    let killed = Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    // Up again, straight away: the machine is new, and nothing is on it.
    running.up("dev");
    assert!(running.attached_to("gh").is_empty());
    assert_eq!(running.variable("dev", "SYSEMBLE_CREDENTIAL_SOCK"), "");
    match UnixStream::connect(&socket) {
        Err(_) => {}
        Ok(_) => assert!(!ask(&socket, "github.com").contains(TOKEN), "still served"),
    }
}

#[test]
fn a_workspace_found_dead_has_nothing_attached_any_more() {
    let running = running("m4a-cred-dead");
    running.add("gh", "token", &["github.com"], TOKEN);
    running.up("dev");
    running.loosen();
    let attached = running.agent("credential.attach", json!({"env": "dev", "name": "gh"}));
    assert_eq!(attached["result"]["attached"], true, "{attached}");
    let status = running.agent("env.status", json!({"env": "dev"}));
    let pid = status["result"]["helper"]["pid"]
        .as_i64()
        .expect("helper pid");
    assert!(Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .unwrap()
        .success());
    // The runtime notices when it next looks at the workspace.
    let noticed = wait_until(Duration::from_secs(10), || {
        let status = running.agent("env.status", json!({"env": "dev"}));
        status["result"]["state"] != "ready"
    });
    assert!(noticed, "the workspace still reads as ready");
    assert!(running.attached_to("gh").is_empty());
}

/// An unprotected OpenSSH key made for the test, or `None` without
/// `ssh-keygen`.
fn test_key(dir: &Path) -> Option<String> {
    let path = dir.join("key");
    let made = Command::new("ssh-keygen")
        .args([
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            "sysemble-test-key",
            "-f",
        ])
        .arg(&path)
        .status()
        .ok()?;
    if !made.success() {
        return None;
    }
    std::fs::read_to_string(&path).ok()
}

#[test]
fn an_attached_ssh_key_signs_in_the_workspace_and_never_leaves_the_vault() {
    let running = running("m4a-cred-ssh");
    let keys = running.home().join("keys-made-by-the-test");
    std::fs::create_dir_all(&keys).unwrap();
    let Some(key) = test_key(&keys) else {
        eprintln!("ssh-keygen is not there; skipped");
        return;
    };
    std::fs::remove_file(keys.join("key")).unwrap();
    let added = running.add("deploy", "ssh", &["git.example.test"], &key);
    assert!(added.get("error").is_none(), "{added}");
    running.up("dev");
    running.loosen();
    // The local executor runs commands on this machine, which may have an
    // agent of its own (macOS always does): before attaching, the command
    // sees that one, not ours.
    let own = std::env::var("SSH_AUTH_SOCK").unwrap_or_default();
    assert_eq!(running.variable("dev", "SSH_AUTH_SOCK"), own);
    let attached = running.agent("credential.attach", json!({"env": "dev", "name": "deploy"}));
    assert_eq!(attached["result"]["attached"], true, "{attached}");

    let agent_socket = running.variable("dev", "SSH_AUTH_SOCK");
    assert!(agent_socket.ends_with("/ssh-agent.sock"), "{agent_socket}");
    // No token is attached: git is not told about a helper.
    assert_eq!(running.variable("dev", "SYSEMBLE_CREDENTIAL_SOCK"), "");
    assert!(!running
        .variable("dev", "GIT_CONFIG_VALUE_0")
        .contains("sysemble-guest"));
    let listed = stdout(&running.exec("dev", "ssh-add -l"));
    assert!(listed.contains("sysemble-test-key"), "{listed}");
    assert!(listed.contains("ED25519"), "{listed}");
    // The key itself is in no answer and no file.
    let body = key.lines().nth(1).unwrap();
    assert!(files_holding(running.home(), body.as_bytes()).is_empty());

    let off = running.agent("credential.detach", json!({"env": "dev", "name": "deploy"}));
    assert_eq!(off["result"]["attached"], false, "{off}");
    assert_eq!(running.variable("dev", "SSH_AUTH_SOCK"), own);
    let gone = running.client.frames(
        "env.exec",
        json!({"env": "dev", "argv": ["sh", "-c", "ssh-add -l"], "env_vars": {"SSH_AUTH_SOCK": agent_socket}}),
        "s-test",
        "agent",
    );
    assert_ne!(gone.last().unwrap()["result"]["exit_code"], 0, "{gone:?}");
}
