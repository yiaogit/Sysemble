//! A shipped baseline check in its form for a workspace
//! (`checks/baseline/declared-tcp-ports/check.workspace.yaml`), through
//! `verify.compare` and `verify.probe`. The check, its script, its
//! parameters and its defect are the shipped ones, byte for byte; what they
//! ask of the machine (`ss`, `systemctl`, being root) is answered from the
//! machine's disk, which is a text file here: the ports that are listened on.

mod state_support;
mod support;
mod val_support;

use std::fs;
use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};
use state_support::StateExecutor;
use support::*;

const CHECK: &str = "checks/baseline/declared-tcp-ports/check.workspace.yaml";
/// The first thing the shipped scripts do; the stand-ins go in front.
const OWN_PATH: &str = "PATH=/usr/sbin:/usr/bin:/sbin:/bin";

/// The programs of the machine, below its directory.
fn programs(dir: &Path) {
    let place = dir.join("programs");
    if place.exists() {
        return;
    }
    fs::create_dir_all(&place).unwrap();
    for made in ["var-tmp", "units"] {
        fs::create_dir_all(dir.join(made)).unwrap();
    }
    let program = |name: &str, body: &str| {
        write_executable(&place.join(name), format!("#!/bin/sh\n{body}\n").as_bytes());
    };
    program("id", "echo 0");
    program("timeout", "shift\nexec \"$@\"");
    program(
        "ss",
        "sed 's/.*/LISTEN 0 128 0.0.0.0:& 0.0.0.0:*/' \"$DISK\"",
    );
    // Starting a socket unit is what makes the port listened on.
    program(
        "systemctl",
        &format!(
            "case \"$1\" in\n  is-system-running) echo running ;;\n  enable) sed -n 's/^ListenStream=//p' \"{}/units/$3\" >>\"$DISK\" ;;\nesac",
            dir.display()
        ),
    );
}

/// What a command names of a Linux machine, in the machine's directory
/// instead: nothing outside it is written.
fn at_home(dir: &Path, argument: &str) -> String {
    programs(dir);
    let here = dir.display();
    let run = "$as sh /var/tmp/sysemble-baseline.sh ";
    argument
        .replace(
            run,
            &format!(
                "sed \"s|^PATH=.*|PATH={here}/programs:/usr/sbin:/usr/bin:/sbin:/bin|\" {here}/var-tmp/sysemble-baseline.sh >{here}/guest; $as sh {here}/guest "
            ),
        )
        .replace("/var/tmp/", &format!("{here}/var-tmp/"))
        .replace("/etc/systemd/system/", &format!("{here}/units/"))
        .replace(
            OWN_PATH,
            &format!("PATH={here}/programs:/usr/sbin:/usr/bin:/sbin:/bin"),
        )
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let place = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &place);
        } else {
            fs::copy(entry.path(), place).unwrap();
        }
    }
}

#[test]
fn a_shipped_check_shows_what_the_work_did_and_that_it_notices_its_defect() {
    let fixture = Fixture::new("bl-workspace");
    val_support::write_runtime_key(fixture.home.path());
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../checks/baseline");
    copy_tree(&shipped, &fixture.repo.join("checks/baseline"));
    let executor = Arc::new(StateExecutor::new());
    *executor.edit.lock().unwrap() = Some(Arc::new(at_home));
    let mut config = fixture.config();
    config.executor = executor.clone();
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let disk = |ports: &str| {
        fs::write(
            fixture.home.path().join("workspaces/dev/vm-disk.img"),
            ports,
        )
        .unwrap();
    };
    let job = |method: &str, params: Value| {
        let started = client.call(method, params);
        let job = result(&started)["job"].as_str().unwrap().to_string();
        result(&client.wait_job(&job, 60)).clone()
    };
    let last_step = |id: &Value| {
        let got = client.call("evidence.get", json!({"id": id}));
        let steps = result(&got)["manifest"]["runs"][0]["steps"].clone();
        steps.as_array().unwrap().last().unwrap().clone()
    };

    // Telnet is there before the work and gone after it.
    disk("22\n23\n");
    let made = client.call("env.checkpoint", json!({"env": "dev"}));
    let base = result(&made)["checkpoint"].clone();
    disk("22\n");
    let pair = job(
        "verify.compare",
        json!({"env": "dev", "check": CHECK, "base": base}),
    );
    let pair = &pair["result"];
    let before = last_step(&pair["base"]["evidence"]);
    let after = last_step(&pair["head"]["evidence"]);
    assert_eq!(pair["effect"], "caused", "{before}\n{after}");
    let why = before["detail"].as_str().unwrap();
    assert!(
        why.contains("listening without being declared: 23"),
        "{why}"
    );

    // The defect is the one `meta.json` names.
    let probe = job("verify.probe", json!({"env": "dev", "check": CHECK}));
    let probe = &probe["result"];
    let with = last_step(&probe["evidence"]);
    assert_eq!(probe["sensitive"], true, "{probe}\n{with}");
    assert_eq!(probe["defect"]["name"], "undeclared-tcp-port");
    let why = with["detail"].as_str().unwrap();
    assert!(
        why.contains("listening without being declared: 47021"),
        "{why}"
    );
    // The workspace has it not.
    let own = fixture.home.path().join("workspaces/dev/vm-disk.img");
    assert_eq!(fs::read_to_string(own).unwrap(), "22\n");
}
