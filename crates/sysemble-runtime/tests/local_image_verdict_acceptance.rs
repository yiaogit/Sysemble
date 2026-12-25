//! Checks and sealed verdicts on a local image (design 0031 §5, §6.2): what
//! the machine starts with, what the evidence says of it, what is refused,
//! and what becomes of such a verdict elsewhere (design 0034).

mod checker_support;
mod install_support;
mod support;
mod val_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use install_support::*;
use serde_json::{json, Value};
use sysemble_runtime::supervisor::SupervisorConfig;
use sysemble_runtime::target::peer::checker::fake::{FakeCheckerHost, Ran};
use sysemble_runtime::target::peer::devices::MachineDevices;
use sysemble_runtime::target::peer::fake::FakePeerHost;
use val_support::ValExecutor;

const LOCAL: &str = "apiVersion: sysemble.dev/target/v1\nimage: local:deb\narch: aarch64\nbackend: peer\nmemory_mb: 512\nnetwork: none\n";
const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {serial: \"host login:\"}\n";
/// With a way in, for a verdict with a checker machine.
const LOCAL_SSH: &str = "apiVersion: sysemble.dev/target/v1\nimage: local:deb\narch: aarch64\nbackend: peer\nmemory_mb: 512\naccess:\n  ssh:\n    user: root\n    password: only-for-this-verdict\n";
const CHECK_INSIDE: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"id -un\", expect_stdout: \"root\"}\n";
const VARIABLES: &[u8] = b"variables of deb";
/// What a verdict says of the firmware: on a Linux host it is a file of the
/// distribution's, which the stand-in for the helper does not name.
const FIRMWARE: &str = if cfg!(target_os = "linux") {
    "firmware unknown, "
} else {
    ""
};

/// What a machine that was started for a check or a verdict found in its
/// directory, as the runtime put it there.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    disk: Vec<u8>,
    variables: Option<Vec<u8>>,
}

struct Judge {
    bench: Bench,
    machines: FakePeerHost,
    checkers: FakeCheckerHost,
    /// What each execution of a verdict found.
    found: Arc<Mutex<Vec<Found>>>,
    disk: Vec<u8>,
}

impl Judge {
    /// `dev` with the check, and the local image `deb`.
    fn new(tag: &str) -> Self {
        Self::with(tag, &|_| {})
    }

    fn with(tag: &str, change: &dyn Fn(&mut SupervisorConfig)) -> Self {
        let machines = FakePeerHost::new();
        machines.with(|state| state.serial_on_start = b"host login: \n".to_vec());
        let checkers = FakeCheckerHost::new(machines.clone());
        checkers.with(|state| {
            let ran = Ran {
                exit_code: 0,
                stdout: b"root\n".to_vec(),
                stderr: Vec::new(),
            };
            state.commands.insert("id -un".to_string(), ran);
        });
        let found = Arc::new(Mutex::new(Vec::new()));
        let bench = Bench::with(tag, &|config| {
            config.peer_host = Some(Arc::new(checkers.clone()));
            config.executor = ValExecutor::new("");
            let images = config.home.join("checker-image");
            checker_support::write_checker_image(&images);
            config.checker.image_dir = Some(images);
            let found = Arc::clone(&found);
            config.peer_verdict_disk_placed = Some(Arc::new(move |disk| {
                let variables = disk.with_file_name("efi-vars.fd");
                found.lock().unwrap().push(Found {
                    disk: fs::read(disk).unwrap(),
                    variables: fs::read(&variables).ok(),
                });
            }));
            change(config);
        });
        val_support::write_runtime_key(bench.home());
        bench.up("dev", json!({}));
        let (_, disk) = bench.image("deb");
        bench.share("target.yaml", LOCAL);
        bench.share("check.yaml", CHECK);
        bench.share("out/disk.img", [7u8; 8192]);
        machines.with(|state| state.launched.clear());
        Self {
            bench,
            machines,
            checkers,
            found,
            disk,
        }
    }

    fn launched(&self) -> usize {
        self.machines.with(|state| state.launched.len())
    }

    /// The end of the job a method started.
    fn job(&self, method: &str, params: Value) -> Value {
        let started = self
            .bench
            .call(method, params)
            .unwrap_or_else(|error| panic!("{method}: {error}"));
        let job = started["job"].as_str().unwrap();
        self.bench.client.wait_job(job, 60)["result"].clone()
    }

    fn verify(&self) -> Value {
        self.job("verify.run", json!({"env": "dev", "file": "check.yaml"}))
    }

    /// A verdict that passes; its evidence.
    fn passes(&self) -> Value {
        let job = self.verify();
        assert_eq!(job["result"]["verdict"], "pass", "{job}");
        self.evidence(job["result"]["evidence"].as_str().unwrap())
    }

    fn evidence(&self, id: &str) -> Value {
        self.bench.call("evidence.get", json!({"id": id})).unwrap()["manifest"].clone()
    }

    fn no_evidence(&self) {
        let listed = self.bench.call("evidence.list", json!({})).unwrap();
        assert_eq!(listed["evidence"], json!([]), "{listed}");
    }

    /// Change a file of the local image.
    fn change(&self, name: &str, bytes: &[u8]) {
        change_image(self.bench.home(), name, bytes);
    }

    fn bundle(&self, id: &str) -> PathBuf {
        let dir = self.bench.outside.path().join(format!("bundle-{id}"));
        self.bench
            .call("evidence.export", json!({"id": id, "out": dir}))
            .unwrap();
        dir
    }

    /// The checkpoint evidence `id` came from, exported; the file, and what
    /// was left out.
    fn state_of(&self, id: &str) -> (PathBuf, Value) {
        let checkpoint = self.evidence(id)["origin"]["checkpoint"].clone();
        let out = self.bench.outside.path().join(format!("state-{id}.tar"));
        let job = self.job(
            "checkpoint.export",
            json!({"env": "dev", "checkpoint": checkpoint, "out": out}),
        );
        assert_eq!(job["state"], "succeeded", "{job}");
        (out, job["result"]["withheld"].clone())
    }

    fn take_state(&self, file: &Path) -> String {
        let job = self.job("checkpoint.import", json!({"file": file}));
        job["result"]["state"]["id"]
            .as_str()
            .unwrap_or_else(|| panic!("{job}"))
            .to_string()
    }
}

fn change_image(home: &Path, name: &str, bytes: &[u8]) {
    let path = home.join("local-images/deb").join(name);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(path, bytes).unwrap();
}

// ---- Checks.

#[test]
fn a_self_test_starts_from_the_image_each_time_and_may_have_disks() {
    let judge = Judge::new("local-check");
    judge.bench.share("images/stick.img", [5u8; 2048]);
    judge.bench.share(
        "target.yaml",
        format!(
            "{LOCAL}disks:\n  - image: images/stick.img\n    readonly: false\n  - size_gb: 1\n"
        ),
    );
    let job = judge.job(
        "check.run",
        json!({"env": "dev", "file": "check.yaml", "repeat": 2}),
    );
    assert_eq!(job["result"]["verdict"], "pass", "{job}");
    let launched = judge.machines.with(|state| state.launched.clone());
    assert_eq!(launched.len(), 2);
    for spec in &launched {
        assert_eq!(spec.extras.len(), 2, "{spec:?}");
        assert!(spec.disc.is_none(), "{spec:?}");
    }
    // The target that is left has the image's variables and disk.
    let dir = judge.bench.home().join("targets/dev/main/peer");
    assert_eq!(fs::read(dir.join("efi-vars.fd")).unwrap(), VARIABLES);
    assert!(fs::read(dir.join("disk.img")).unwrap() == judge.disk);
    // One whose stick will not do is refused before there is a job, as one
    // whose main image will not is.
    let run = json!({"env": "dev", "file": "check.yaml"});
    judge.bench.share("images/stick.img", [5u8; 700]);
    let error = judge.bench.call("check.run", run.clone()).unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_INVALID_ARGUMENT", "{error}");
    fs::remove_file(judge.bench.fixture.repo.join("images/stick.img")).unwrap();
    let error = judge.bench.call("check.run", run).unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_NOT_FOUND", "{error}");
}

#[test]
fn a_self_test_on_an_image_that_is_missing_or_damaged_starts_nothing() {
    let judge = Judge::new("local-check-bad");
    let run = json!({"env": "dev", "file": "check.yaml"});
    judge
        .bench
        .share("target.yaml", LOCAL.replace("local:deb", "local:none"));
    let error = judge.bench.call("check.run", run.clone()).unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_NOT_FOUND", "{error}");
    judge.bench.share("target.yaml", LOCAL);
    // The digest is what takes time, so it is the job that sees it.
    judge.change("efi-vars.fd", b"other variables");
    let job = judge.job("check.run", run);
    assert_eq!(job["result"]["verdict"], "inconclusive", "{job}");
    assert!(job.to_string().contains("variable store"), "{job}");
    assert_eq!(judge.launched(), 0);
}

// ---- Verdicts.

#[test]
fn a_verdicts_evidence_names_the_image_its_digest_and_its_variables() {
    let judge = Judge::new("local-verdict");
    judge
        .bench
        .share("check.yaml", format!("{CHECK}repeat: 2\n"));
    let manifest = judge.passes();
    assert_eq!(manifest["environment"], "virtualized", "{manifest}");
    assert_eq!(
        manifest["inputs"]["files"],
        json!([{"role": "image", "path": "local:deb", "sha256": sha256(&judge.disk),
            "size": judge.disk.len()}])
    );
    assert_eq!(
        manifest["machine"]["boot"],
        format!(
            "efi, {FIRMWARE}variable store of the local image, sha256 {}",
            sha256(VARIABLES)
        )
    );
    // Each execution started with both as they were installed, and without
    // a window, a card or another disk.
    let as_installed = Found {
        disk: judge.disk.clone(),
        variables: Some(VARIABLES.to_vec()),
    };
    let found = judge.found.lock().unwrap().clone();
    assert!(
        found == [as_installed.clone(), as_installed],
        "{}",
        found.len()
    );
    for spec in judge.machines.with(|state| state.launched.clone()) {
        assert!(!spec.network && spec.window.is_none(), "{spec:?}");
        assert!(spec.extras.is_empty() && spec.disc.is_none(), "{spec:?}");
    }
    let verified = judge.bench.call("evidence.verify", json!({})).unwrap();
    assert_eq!(verified["checked"], json!(["e1"]), "{verified}");
    // Removing the image leaves the evidence as good as it was, and it goes
    // out as a bundle that holds.
    judge.bench.done("image.rm", json!({"name": "deb"}));
    judge.bench.call("evidence.verify", json!({})).unwrap();
    let report = sysemble_verify::check(&judge.bundle("e1"), None);
    assert!(report.holds(), "{report:?}");
    // An image from the shared directory has none of it.
    judge
        .bench
        .share("target.yaml", LOCAL.replace("local:deb", "out/disk.img"));
    let manifest = judge.passes();
    assert_eq!(
        manifest["machine"]["boot"],
        format!("efi, {FIRMWARE}new variable store")
    );
    assert_eq!(judge.found.lock().unwrap().last().unwrap().variables, None);
}

#[test]
fn a_verdict_on_an_image_that_is_not_what_it_was_starts_nothing_and_leaves_nothing() {
    let judge = Judge::new("local-verdict-bad");
    let mut other = judge.disk.clone();
    other[600] ^= 1;
    // It is read through every time: having been good does not count.
    judge.passes();
    let launched = judge.launched();
    let refused = |what: &str, words: &str| {
        let error = match judge
            .bench
            .call("verify.run", json!({"env": "dev", "file": "check.yaml"}))
        {
            Ok(started) => {
                let job = started["job"].as_str().unwrap();
                judge.bench.client.wait_job(job, 60)["result"]["error"].clone()
            }
            Err(error) => error,
        };
        let message = error["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{what}: {error}"));
        assert!(message.contains(words), "{what}: {message}");
        assert_eq!(judge.launched(), launched, "{what}");
    };
    judge.change("disk.img", &other);
    refused("another disk", "deb");
    judge.change("disk.img", &judge.disk);
    judge.change("efi-vars.fd", b"other variables");
    refused("other variables", "variable store");
    judge.change("efi-vars.fd", VARIABLES);
    judge.passes();
    judge.bench.done("image.rm", json!({"name": "deb"}));
    let launched = judge.launched();
    let error = judge
        .bench
        .call("verify.run", json!({"env": "dev", "file": "check.yaml"}))
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_NOT_FOUND", "{error}");
    assert_eq!(judge.launched(), launched);
    let listed = judge.bench.call("evidence.list", json!({})).unwrap();
    assert_eq!(names_of(&listed["evidence"], "id").len(), 2, "{listed}");
}

/// The disk is taken, and then the image is another one: the variables that
/// go with it now are not those of the disk that was taken.
#[test]
fn an_image_changed_while_a_verdict_takes_it_is_refused() {
    let judge = Judge::with("local-verdict-changed", &|config| {
        let home = config.home.clone();
        config.peer_verdict_before_take = Some(Arc::new(move || {
            let path = home.join("local-images/deb/manifest.json");
            let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            manifest["sha256"] = json!("0".repeat(64));
            fs::write(&path, manifest.to_string()).unwrap();
        }));
    });
    let job = judge.verify();
    assert_eq!(job["state"], "failed", "{job}");
    let message = job["error"]["message"].as_str().unwrap();
    assert!(message.contains("changed meanwhile"), "{message}");
    assert_eq!(judge.launched(), 0);
    judge.no_evidence();
}

#[test]
fn what_a_verdict_cannot_have_is_refused_before_there_is_a_job() {
    let judge = Judge::new("local-verdict-refused");
    let bench = &judge.bench;
    let refused = |method: &str, params: Value| -> Value {
        let error = bench
            .call(method, params.clone())
            .expect_err(&format!("{method} {params}"));
        assert_eq!(
            error["code"], "SYSEMBLE_INVALID_ARGUMENT",
            "{method}: {error}"
        );
        assert_eq!(judge.launched(), 0);
        error
    };
    let run = json!({"env": "dev", "file": "check.yaml"});
    // Disks beside the main one: leaving one out would judge another machine.
    bench.share("target.yaml", format!("{LOCAL}disks:\n  - size_gb: 1\n"));
    let error = refused("verify.run", run.clone());
    assert_eq!(error["details"]["available"], "later", "{error}");
    assert!(
        error["next"].as_str().unwrap().contains("check.run"),
        "{error}"
    );
    // An emulated target, and a matrix that makes one of it.
    let emulated = LOCAL
        .replace("backend: peer\n", "")
        .replace("network: none\n", "");
    bench.share("target.yaml", &emulated);
    for method in ["verify.run", "check.run"] {
        let error = refused(method, run.clone());
        assert!(
            error["message"].as_str().unwrap().contains("local image"),
            "{error}"
        );
    }
    bench.share("target.yaml", emulated.replace("local:deb", "out/disk.img"));
    bench.share("local:deb", [7u8; 4096]);
    bench.share(
        "matrix.yaml",
        "apiVersion: sysemble.dev/check/v2\ntargets:\n  vm: target.yaml\nmatrix:\n  vm.image: [out/disk.img, \"local:deb\"]\nsteps:\n  - boot: {target: vm}\n",
    );
    for method in ["verify.run", "check.run"] {
        let error = refused(method, json!({"env": "dev", "file": "matrix.yaml"}));
        assert!(
            error["message"].as_str().unwrap().contains("local image"),
            "{error}"
        );
    }
    // The workspace itself.
    bench.share(
        "target.yaml",
        "apiVersion: sysemble.dev/target/v1\nimage: local:deb\nbackend: workspace\n",
    );
    refused("verify.run", run);
    bench.share("target.yaml", LOCAL);
    // The two sides of a comparison are states of the workspace.
    bench.call("env.checkpoint", json!({"env": "dev"})).unwrap();
    refused(
        "verify.compare",
        json!({"env": "dev", "check": "check.yaml", "base": "c1"}),
    );
    judge.no_evidence();
}

// ---- With a checker machine beside it.

#[test]
fn a_verdict_that_goes_into_the_machine_starts_from_the_image_too() {
    let judge = Judge::new("local-checker");
    // What design 0029 may give a machine, a verdict's never has.
    judge.bench.share(
        "target.yaml",
        format!("{LOCAL_SSH}outbound: true\nsound: true\n"),
    );
    judge.bench.share("check.yaml", CHECK_INSIDE);
    let manifest = judge.passes();
    assert_eq!(manifest["inputs"]["files"][0]["path"], "local:deb");
    assert!(manifest["machine"]["boot"]
        .as_str()
        .unwrap()
        .contains(&sha256(VARIABLES)));
    let judged = judge.machines.with(|state| state.launched.clone());
    assert_eq!(judged.len(), 1);
    assert_eq!(judged[0].devices, MachineDevices::default());
    // The checker starts from its own image and has none of the other's.
    let checkers = judge.checkers.with(|state| state.launched.clone());
    assert_eq!(checkers.len(), 1);
    assert!(checkers[0].extras.is_empty() && checkers[0].disc.is_none());
    let found = judge.found.lock().unwrap().clone();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].variables.as_deref(), Some(VARIABLES));
}

#[test]
fn a_probe_makes_its_defect_in_a_copy_of_the_image() {
    let judge = Judge::new("local-probe");
    judge.bench.share("target.yaml", LOCAL_SSH);
    judge.bench.share("check.yaml", CHECK_INSIDE);
    judge.bench.share(
        "defect.sh",
        "#!/bin/sh\n# defect: broken\n# breaks: something on purpose\nfalse\n",
    );
    let job = judge.job(
        "verify.probe",
        json!({"env": "dev", "check": "check.yaml", "defect": "defect.sh"}),
    );
    assert_eq!(job["state"], "succeeded", "{job}");
    let found = judge.found.lock().unwrap().clone();
    assert_eq!(found.len(), 2, "{job}");
    assert!(found
        .iter()
        .all(|one| one.disk == judge.disk && one.variables.as_deref() == Some(VARIABLES)));
    let image = judge.bench.home().join("local-images/deb/disk.img");
    assert!(fs::read(image).unwrap() == judge.disk);
}

// ---- Elsewhere.

#[test]
fn such_a_verdict_is_replayed_where_the_image_is_and_nowhere_else() {
    let judge = Judge::new("local-replay");
    judge.passes();
    let bundle = judge.bundle("e1");
    let (file, withheld) = judge.state_of("e1");
    // The user's system does not travel with a checkpoint of the workspace.
    assert_eq!(
        withheld,
        json!([{"role": "image", "path": "local:deb", "sha256": sha256(&judge.disk),
            "reason": "local_image"}])
    );
    let state = judge.take_state(&file);
    let params = json!({"bundle": bundle, "state": state});
    let job = judge.job("verify.replay", params.clone());
    assert_eq!(job["result"]["outcome"], "reproduced", "{job}");
    let found = judge.found.lock().unwrap().clone();
    assert!(found.len() == 2 && found[0] == found[1]);

    let refused = |judge: &Judge, params: &Value, words: &str| {
        let launched = judge.launched();
        let error = judge
            .bench
            .call("verify.replay", params.clone())
            .unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_HOST_UNSUPPORTED", "{error}");
        let message = error["message"].as_str().unwrap();
        assert!(
            message.contains("local:deb") || message.contains("`deb`"),
            "{message}"
        );
        assert!(message.contains(words), "{message}");
        assert!(error["next"].is_string(), "{error}");
        assert_eq!(judge.launched(), launched);
    };
    // Another host, which has an image of that name or has none.
    let other = Judge::new("local-replay-to");
    let there = json!({"bundle": bundle, "state": other.take_state(&file)});
    installed_anew(&other, "another system", "variables of deb");
    refused(&other, &there, "another disk");
    other.bench.done("image.rm", json!({"name": "deb"}));
    refused(&other, &there, "there is no local image");
    // Here, once the image is not what it was.
    judge
        .bench
        .done("image.grow", json!({"name": "deb", "disk_gb": 5}));
    refused(&judge, &params, "another disk");
    judge.bench.done("image.rm", json!({"name": "deb"}));
    refused(&judge, &params, "there is no local image");
    // The same disk with other variables is another machine.
    let judge = Judge::new("local-replay-variables");
    let state = judge.take_state(&file);
    installed_anew(&judge, "the system deb", "others");
    let params = json!({"bundle": bundle, "state": state});
    refused(&judge, &params, "another variable store");
}

/// Install `deb` again, with other bytes on its disk or other variables.
fn installed_anew(judge: &Judge, disk: &str, variables: &str) {
    let bench = &judge.bench;
    bench.done("image.rm", json!({"name": "deb"}));
    bench.start("deb");
    bench.guest_writes("deb", disk.as_bytes());
    fs::write(bench.peer("deb").join("efi-vars.fd"), variables).unwrap();
    bench.done("install.finish", json!({"name": "deb"}));
}

#[test]
fn a_review_does_not_look_for_the_image_in_the_shared_directory() {
    let judge = Judge::new("local-review");
    judge.passes();
    let node = judge.evidence("e1")["origin"]["checkpoint"].clone();
    let shown = judge
        .bench
        .call("review.pack", json!({"env": "dev", "node": node}));
    let text = match shown {
        Ok(answer) => match answer["job"].as_str() {
            Some(job) => judge.bench.client.wait_job(job, 60).to_string(),
            None => answer.to_string(),
        },
        Err(error) => panic!("{error}"),
    };
    assert!(text.contains("local:deb"), "{text}");
    assert!(text.contains("本机镜像由运行时自己保管"), "{text}");
}
