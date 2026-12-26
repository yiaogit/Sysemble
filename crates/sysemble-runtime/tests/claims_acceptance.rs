//! Claims, verdicts with a control, probes and confirmed checks through the
//! socket (MC contract). The workspace's disk and every checkpoint of it are
//! text files here: what "the agent" does to its machine is a line in the
//! file, and a command in a sealed machine finds that machine's copy in
//! `$DISK`. Everything else — the helper's life, the copies, the evidence,
//! the records — is the runtime's own.

mod state_support;
mod support;
mod val_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use state_support::StateExecutor;
use support::*;
use sysemble_runtime::target::FakeTarget;
use sysemble_runtime::InProcessIdentity;
use val_support::ValExecutor;

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nbackend: workspace\nimage: checkpoint\narch: aarch64\nmemory_mb: 1024\n";
const IMAGE_TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";
const INVALID: &str = "SYSEMBLE_INVALID_ARGUMENT";
const NOT_FOUND: &str = "SYSEMBLE_NOT_FOUND";

/// The check that the disk says `word`, also after a power cut.
fn check_of(word: &str) -> String {
    format!(
        "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {{}}\n  - assert: {{exec: \"grep -qx {word} $DISK\"}}\n  - fault: {{power_cut: {{after_s: 0}}}}\n  - boot: {{}}\n  - assert: {{exec: \"grep -qx {word} $DISK\"}}\n"
    )
}

const EMPTY: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"true\"}\n";

fn defect(command: &str) -> String {
    format!("#!/bin/sh\n# defect: planted\n# breaks: what the check is about is taken away\n{command}\n")
}

struct Bench {
    runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    executor: Arc<StateExecutor>,
    client: Client,
}

impl Bench {
    fn new(tag: &str) -> Self {
        let bench = Self::on(Fixture::new(tag), false);
        let up = bench.client.up("dev", &bench.fixture.repo, json!({}));
        assert_eq!(up["result"]["state"], "succeeded", "{up}");
        bench.write("target.yaml", TARGET);
        bench.write("firewall.yaml", &check_of("firewall"));
        bench.write("sshd.yaml", &check_of("sshd"));
        bench
    }

    fn on(fixture: Fixture, again: bool) -> Self {
        val_support::write_runtime_key(fixture.home.path());
        let executor = Arc::new(StateExecutor::new());
        let mut config = fixture.config();
        config.executor = executor.clone();
        let runtime = fixture.start_with(config, !again, again, None);
        let client = Client::new(runtime.socket_path());
        Self {
            runtime,
            fixture,
            executor,
            client,
        }
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.fixture.repo.join(name), text).unwrap();
    }

    fn workspace(&self) -> PathBuf {
        self.fixture.home.path().join("workspaces/dev")
    }

    /// The agent's work: the disk is now this.
    fn disk(&self, text: &str) {
        fs::write(self.workspace().join("vm-disk.img"), text).unwrap();
    }

    fn checkpoint(&self) -> String {
        self.ok("env.checkpoint", json!({"env": "dev"}))["checkpoint"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// A state with `sshd`, kept; then the work: `firewall` instead.
    fn worked(tag: &str) -> (Self, String) {
        let bench = Self::new(tag);
        bench.disk("sshd\n");
        let base = bench.checkpoint();
        bench.disk("firewall\n");
        (bench, base)
    }

    /// Ask as the agent, over the socket.
    fn ask(&self, method: &str, params: Value) -> Value {
        self.client.call_as(method, params, "agent")
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        result(&self.ask(method, params)).clone()
    }

    /// Start a long-running method and wait for its job.
    fn job(&self, method: &str, params: Value) -> Value {
        let started = self.ok(method, params);
        let job = started["job"].as_str().unwrap();
        result(&self.client.wait_job(job, 60)).clone()
    }

    fn compare(&self, check: &str, base: &str) -> Value {
        self.job(
            "verify.compare",
            json!({"env": "dev", "check": check, "base": base}),
        )
    }

    fn verify(&self, check: &str) -> Value {
        self.job("verify.run", json!({"env": "dev", "file": check}))
    }

    fn claim(&self, text: &str, check: &str, base: Option<&str>) -> String {
        let mut params = json!({"env": "dev", "text": text, "check": check});
        if let Some(base) = base {
            params["base"] = json!(base);
        }
        self.ok("claim.add", params)["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn claims(&self) -> Value {
        self.ok("claim.list", json!({"env": "dev"}))
    }

    fn claim_now(&self, id: &str) -> Value {
        self.claims()["claims"]
            .as_array()
            .unwrap()
            .iter()
            .find(|claim| claim["id"] == id)
            .unwrap()
            .clone()
    }

    fn as_user(&self, method: &str, params: Value) -> Result<Value, Value> {
        self.runtime
            .call_in_process(method, params, InProcessIdentity::User)
            .map_err(|error| serde_json::to_value(error.into_body()).unwrap())
    }

    fn confirm(&self, path: &str) -> Value {
        self.as_user("check.confirm", json!({"env": "dev", "path": path}))
            .unwrap()
    }

    fn manifest(&self, id: &Value) -> Value {
        self.ok("evidence.get", json!({"id": id}))["manifest"].clone()
    }

    fn evidence(&self) -> Vec<Value> {
        self.ok("evidence.list", json!({"workspace": "dev"}))["evidence"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn summary_names(&self, evidence: &Value) -> bool {
        fn names(value: &Value, id: &Value) -> bool {
            match value {
                Value::Array(all) => all.iter().any(|one| names(one, id)),
                Value::Object(all) => all.values().any(|one| names(one, id)),
                // Whole, or as a word of a sentence.
                Value::String(text) => text
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|word| Some(word) == id.as_str()),
                _ => false,
            }
        }
        names(&self.ok("summary", json!({})), evidence)
    }

    /// No machine and no directory of one is left.
    fn nothing_left(&self) {
        let runners = self.fixture.home.path().join("runners");
        assert!(wait_until(Duration::from_secs(5), || {
            fs::read_dir(&runners).map_or(true, |mut entries| entries.next().is_none())
        }));
    }
}

fn counts(of: &[(&str, u32)]) -> Value {
    let mut all = json!({"caused": 0, "already_true": 0, "refuted": 0, "regressed": 0, "no_evidence": 0, "unconfirmed_check": 0});
    for (name, count) in of {
        all[*name] = json!(count);
    }
    all
}

#[test]
fn the_same_check_before_and_after_the_work_shows_what_the_work_did() {
    let (bench, base) = Bench::worked("cl-effects");
    bench.write("both.yaml", &check_of("'.*'"));
    bench.write("never.yaml", &check_of("nothing"));
    for (check, before, after, effect, code) in [
        ("firewall.yaml", "fail", "pass", "caused", 0),
        ("both.yaml", "pass", "pass", "already_true", 0),
        ("sshd.yaml", "pass", "fail", "regressed", 1),
        ("never.yaml", "fail", "fail", "refuted", 1),
    ] {
        let job = bench.compare(check, &base);
        assert_eq!(job["exit_code"], code, "{job}");
        let pair = &job["result"];
        assert_eq!(pair["base"]["result"], before, "{check}: {pair}");
        assert_eq!(pair["head"]["result"], after, "{check}: {pair}");
        assert_eq!(pair["effect"], effect, "{check}");
        assert_eq!(pair["base"]["checkpoint"], json!(base));
        assert_ne!(pair["head"]["checkpoint"], json!(base));
        assert_eq!(pair["check_confirmed"], false);
        let rows = bench.evidence();
        // Two ordinary pieces of evidence, of the same content; the list
        // says which belong together.
        for (side, other) in [("base", "head"), ("head", "base")] {
            let id = &pair[side]["evidence"];
            let manifest = bench.manifest(id);
            assert_eq!(manifest["protection"], "sealed");
            assert_eq!(manifest["environment"], "virtualized");
            assert_eq!(manifest["origin"]["checkpoint"], pair[side]["checkpoint"]);
            assert_eq!(manifest["inputs"]["check_sha256"], pair["check_sha256"]);
            assert_eq!(manifest["inputs"]["check_file"], check);
            assert_eq!(manifest["verdict"], pair[side]["result"]);
            assert!(manifest.get("pair").is_none());
            let row = rows.iter().find(|row| row["id"] == *id).unwrap();
            assert_eq!(row["pair"]["role"], side);
            assert_eq!(row["pair"]["other"], pair[other]["evidence"]);
            assert_eq!(row["pair"]["effect"], effect);
            let got = bench.ok("evidence.get", json!({"id": id}));
            assert_eq!(got["pair"], row["pair"]);
        }
    }
    let verified = bench.ok("evidence.verify", json!({}));
    assert_eq!(verified["checked"].as_array().unwrap().len(), 8);
    assert_eq!(
        fs::read_to_string(bench.workspace().join("vm-disk.img")).unwrap(),
        "firewall\n"
    );
    // One line with the pair, by the runtime, in the chain.
    let linked: Vec<Value> = oplog(bench.fixture.home.path())
        .into_iter()
        .filter(|line| line["method"] == "verify.compare" && line["actor"] == "system")
        .collect();
    assert_eq!(linked.len(), 4);
    let said = linked[0]["summary"].as_str().unwrap();
    assert!(said.starts_with("compare: caused (e1 fail on "), "{said}");
    // An ordinary verdict belongs to no pair.
    let alone = bench.verify("firewall.yaml")["result"]["evidence"].clone();
    let rows = bench.evidence();
    assert!(rows
        .iter()
        .find(|row| row["id"] == alone)
        .unwrap()
        .get("pair")
        .is_none());
    bench.nothing_left();
}

/// A check that has a file of its own brought in, and says `word`.
const WITH_A_FILE: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - copy: {to: /var/tmp/words, src: words}\n  - assert: {exec: \"grep -qx firewall $DISK\"}\n";

#[test]
fn the_state_before_the_work_is_judged_once_while_nothing_changes() {
    let (bench, base) = Bench::worked("cl-once");
    bench.write("words", "one\n");
    bench.write("file.yaml", WITH_A_FILE);
    let again = |check: &str, fresh: bool| {
        let mut params = json!({"env": "dev", "check": check, "base": base});
        if fresh {
            params["fresh"] = json!(true);
        }
        bench.job("verify.compare", params)["result"].clone()
    };
    let first = again("file.yaml", false);
    assert!(first["base"].get("judged_at").is_none(), "{first}");
    assert_eq!(first["effect"], "caused");
    let kept = first["base"]["evidence"].clone();

    // On goes the work, and the question is asked again.
    bench.disk("firewall\nmore\n");
    let machines = bench.executor.machines.lock().unwrap().len();
    let second = again("file.yaml", false);
    assert_eq!(second["base"]["evidence"], kept);
    assert_eq!(second["base"]["result"], "fail");
    assert_eq!(second["base"]["checkpoint"], json!(base));
    assert_eq!(
        second["base"]["judged_at"],
        bench.manifest(&kept)["created_at"]
    );
    // The state after it is always judged.
    assert!(second["head"].get("judged_at").is_none(), "{second}");
    assert_ne!(second["head"]["evidence"], first["head"]["evidence"]);
    assert_eq!(second["effect"], "caused");
    assert_eq!(bench.evidence().len(), 3);
    let seen = bench.executor.machines.lock().unwrap()[machines..].to_vec();
    let mut dirs: Vec<PathBuf> = seen.into_iter().map(|one| one.dir).collect();
    dirs.dedup();
    assert_eq!(dirs.len(), 1, "one machine, for the state after the work");
    // The record of the pair says which evidence, and from when.
    let said = oplog(bench.fixture.home.path())
        .into_iter()
        .rfind(|line| line["method"] == "verify.compare" && line["actor"] == "system")
        .unwrap();
    let said = said["summary"].as_str().unwrap();
    let judged = second["base"]["judged_at"].as_str().unwrap();
    assert!(
        said.contains(&format!("e1 fail on {base}, judged {judged}")),
        "{said}"
    );
    let got = bench.ok("evidence.get", json!({"id": second["head"]["evidence"]}));
    assert_eq!(got["pair"]["other"], kept);

    // A third time, from the second's record, it is still the first one's.
    let third = again("file.yaml", false);
    assert_eq!(third["base"], second["base"]);
    // Whoever wants it judged anew says so, and then that one counts.
    let fresh = again("file.yaml", true);
    assert!(fresh["base"].get("judged_at").is_none(), "{fresh}");
    assert_ne!(fresh["base"]["evidence"], kept);
    assert_eq!(
        again("file.yaml", false)["base"]["evidence"],
        fresh["base"]["evidence"]
    );
    bench.nothing_left();
}

#[test]
fn an_earlier_verdict_is_not_used_when_anything_it_rests_on_changed() {
    let (bench, base) = Bench::worked("cl-anew");
    bench.write("words", "one\n");
    bench.write("file.yaml", WITH_A_FILE);
    let compare = |base: &str| bench.compare("file.yaml", base)["result"].clone();
    let anew = |pair: &Value| pair["base"].get("judged_at").is_none();
    assert!(anew(&compare(&base)));
    assert!(!anew(&compare(&base)));

    // A file the check brings in.
    bench.write("words", "two\n");
    assert!(anew(&compare(&base)));
    assert!(!anew(&compare(&base)));
    // The check itself, and what it is judged on.
    bench.write(
        "file.yaml",
        &format!("# said in other words\n{WITH_A_FILE}"),
    );
    assert!(anew(&compare(&base)));
    assert!(!anew(&compare(&base)));
    bench.write("target.yaml", &TARGET.replace("1024", "2048"));
    assert!(anew(&compare(&base)));
    assert!(!anew(&compare(&base)));

    // Another checkpoint: with another disk no, with the same disk yes.
    let same = bench.checkpoint();
    let pair = compare(&same);
    assert!(
        !anew(&pair),
        "the head of the last one, judged then: {pair}"
    );
    assert_eq!(pair["base"]["checkpoint"], json!(same));
    bench.disk("another\n");
    let other = bench.checkpoint();
    assert!(anew(&compare(&other)));

    // The machine that judges: the helper, or a program it uses.
    let helper = bench.fixture.helper.clone();
    let mut text = fs::read_to_string(&helper).unwrap();
    text.push_str("# another build\n");
    write_executable(&helper, text.as_bytes());
    assert!(anew(&compare(&other)));
    assert!(!anew(&compare(&other)));
    let emulator = bench.fixture.home.path().join("qemu");
    fs::write(&emulator, "an emulator").unwrap();
    let probe = helper.with_file_name("probe.json");
    let says = json!({"supported": true, "qemu": {"path": emulator, "version": "11"}});
    fs::write(&probe, says.to_string()).unwrap();
    assert!(anew(&compare(&other)), "installed after it was judged");
    assert!(anew(
        &bench.job(
            "verify.compare",
            json!({"env": "dev", "check": "file.yaml", "base": other, "fresh": true})
        )["result"]
    ));
    assert!(!anew(&compare(&other)));
    // Not known: not used.
    fs::write(&probe, "no JSON").unwrap();
    assert!(anew(&compare(&other)));
    fs::remove_file(&probe).unwrap();
    let last = compare(&other);
    assert!(!anew(&last));

    // Evidence that is not what was registered is evidence of nothing.
    let id = last["base"]["evidence"].as_str().unwrap();
    let check = bench
        .fixture
        .home
        .path()
        .join("evidence")
        .join(id)
        .join("check.yaml");
    let _ = std::process::Command::new("chmod")
        .arg("u+w")
        .arg(&check)
        .status();
    fs::write(&check, "something else\n").unwrap();
    let pair = compare(&other);
    assert_ne!(pair["base"]["evidence"], json!(id));
}

#[test]
fn a_verdict_with_a_defect_or_without_a_conclusion_is_not_used_again() {
    let (bench, base) = Bench::worked("cl-not-these");
    // The state with `firewall`: a probe judges it, with and without.
    bench.write("take-away.sh", &defect("echo nothing > $DISK"));
    let head = bench.checkpoint();
    let probed = bench.job(
        "verify.probe",
        json!({"env": "dev", "check": "firewall.yaml", "defect": "take-away.sh"}),
    );
    assert_eq!(probed["result"]["sensitive"], true, "{probed}");
    bench.disk("firewall\nmore\n");
    let pair = bench.compare("firewall.yaml", &head)["result"].clone();
    assert!(pair["base"].get("judged_at").is_none(), "{pair}");
    assert_eq!(pair["base"]["result"], "pass");
    // One that came to no conclusion says nothing about the state.
    let asked = |params: Value| bench.job("verify.compare", params)["result"].clone();
    *bench.executor.before.lock().unwrap() = None;
    let sshd = json!({"env": "dev", "check": "sshd.yaml", "base": base});
    let first = asked(sshd.clone());
    assert!(first["base"].get("judged_at").is_none());
    let file = bench.workspace().join("comparisons.json");
    let text = fs::read_to_string(&file).unwrap();
    let mut runs: Value = serde_json::from_str(&text).unwrap();
    let last = runs["runs"].as_array_mut().unwrap().last_mut().unwrap();
    last["compare"]["base"]["result"] = json!("inconclusive");
    fs::write(&file, runs.to_string()).unwrap();
    assert!(asked(sshd)["base"].get("judged_at").is_none());
}

#[test]
fn the_machines_are_sealed_and_one_at_a_time() {
    let (bench, base) = Bench::worked("cl-sealed");
    bench.compare("firewall.yaml", &base);
    let seen = bench.executor.machines.lock().unwrap().clone();
    let mut dirs: Vec<&Path> = seen.iter().map(|one| one.dir.as_path()).collect();
    dirs.dedup();
    assert_eq!(dirs.len(), 2, "{seen:?}");
    for one in &seen {
        assert_eq!(one.running, 1, "two machines at once");
        assert!(one.socket);
        assert!(!one.root, "a check's commands are the user's");
        for given in ["--mode runner", "--no-repo", "--net-fd 3", "fd3=socket"] {
            assert!(one.args.contains(given), "{given}: {}", one.args);
        }
        for never in ["--display", "--repo ", "--extra-disk"] {
            assert!(!one.args.contains(never), "{never}: {}", one.args);
        }
    }
    bench.nothing_left();
}

#[test]
fn what_cannot_be_compared_is_refused_with_no_job_and_no_evidence() {
    let bench = Bench::new("cl-refused");
    bench.disk("one\n");
    let first = bench.checkpoint();
    bench.disk("two\n");
    let second = bench.checkpoint();
    // Another line: back to the first, and on from there.
    bench.ok("env.restore", json!({"env": "dev", "checkpoint": first}));
    let third = bench.checkpoint();
    let refused = |params: Value, code: &str, about: &str| {
        let mut asked = json!({"env": "dev", "check": "firewall.yaml", "base": first});
        for (field, value) in params.as_object().unwrap() {
            asked[field] = value.clone();
        }
        let answer = bench.ask("verify.compare", asked);
        assert_eq!(error_code(&answer), code, "{answer}");
        assert!(error_message(&answer).contains(about), "{answer}");
    };
    refused(json!({"base": second}), INVALID, "not on the line");
    refused(
        json!({"base": second, "head": third}),
        INVALID,
        "not on the line",
    );
    refused(
        json!({"base": third, "head": first}),
        INVALID,
        "not on the line",
    );
    refused(json!({"head": first}), INVALID, "the same checkpoint");
    refused(json!({"base": "c99"}), NOT_FOUND, "c99");
    refused(json!({"head": "c99"}), NOT_FOUND, "c99");
    refused(json!({"check": "gone.yaml"}), NOT_FOUND, "gone.yaml");
    bench.write("image.yaml", IMAGE_TARGET);
    bench.write(
        "of-image.yaml",
        &check_of("x").replace("target.yaml", "image.yaml"),
    );
    refused(
        json!({"check": "of-image.yaml"}),
        INVALID,
        "no checkpoint holds",
    );
    let head = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n";
    for step in [
        "wait: {serial: x}",
        "wait: {text: x}",
        "input: {type: x}",
        "copy: {from: /x, dst: x}",
        "assert: {serial: x}",
        "assert: {stage: login}",
        "fault: {power_cut: {when_serial: x}}",
    ] {
        bench.write("step.yaml", &format!("{head}  - {step}\n"));
        refused(json!({"check": "step.yaml"}), INVALID, "steps[1]");
    }
    // Where such a target is no use at all.
    for (method, file) in [("check.run", "firewall.yaml"), ("target.up", "target.yaml")] {
        let answer = bench.ask(method, json!({"env": "dev", "file": file}));
        assert_eq!(error_code(&answer), INVALID, "{method}: {answer}");
        assert!(
            error_message(&answer).contains("only a verdict"),
            "{answer}"
        );
    }
    assert!(bench.evidence().is_empty());
    assert!(!bench.workspace().join("comparisons.json").exists());
}

#[test]
fn a_definition_that_names_another_processor_is_refused_with_the_right_one() {
    let bench = Bench::new("cl-arch");
    bench.write("target.yaml", &TARGET.replace("aarch64", "x86_64"));
    let checkpoint = bench.checkpoint();
    for (method, asked) in [
        ("verify.run", json!({"env": "dev", "file": "firewall.yaml"})),
        (
            "verify.compare",
            json!({"env": "dev", "check": "firewall.yaml", "base": checkpoint}),
        ),
    ] {
        let answer = bench.ask(method, asked);
        assert_eq!(error_code(&answer), INVALID, "{method}: {answer}");
        let why = "arch: the workspace is `aarch64`, and its definition says `x86_64`";
        assert!(error_message(&answer).contains(why), "{answer}");
        let next = "write `arch: aarch64` or leave it out";
        assert_eq!(answer["error"]["next"], next, "{answer}");
    }
    assert!(bench.evidence().is_empty());
}

#[test]
fn a_side_without_a_conclusion_leaves_the_pair_without_one() {
    let (bench, base) = Bench::worked("cl-inconclusive");
    // In the first machine the command never gets through: the shell that
    // was to report it is killed.
    let mark = bench.fixture.repo.join("n");
    let command = format!(
        "[ -e {0} ] || {{ : > {0}; kill -9 $PPID; }}",
        mark.display()
    );
    bench.write(
        "cut.yaml",
        &EMPTY.replace("\"true\"", &serde_json::to_string(&command).unwrap()),
    );
    let job = bench.compare("cut.yaml", &base);
    let pair = &job["result"];
    assert_eq!(pair["base"]["result"], "inconclusive", "{pair}");
    assert_eq!(pair["head"]["result"], "pass", "{pair}");
    assert_eq!(pair["effect"], "inconclusive");
    assert_eq!(job["exit_code"], 2, "{job}");
    bench.nothing_left();
}

#[test]
fn a_cancelled_comparison_ends_and_leaves_no_machine() {
    let (bench, base) = Bench::worked("cl-cancel");
    let (begun, wait) = std::sync::mpsc::channel();
    let (go, hold) = std::sync::mpsc::channel::<()>();
    let (begun, hold) = (Mutex::new(begun), Mutex::new(hold));
    *bench.executor.before.lock().unwrap() = Some(Arc::new(move || {
        let _ = begun.lock().unwrap().send(());
        let _ = hold.lock().unwrap().recv_timeout(Duration::from_secs(20));
    }));
    let started = bench.ok(
        "verify.compare",
        json!({"env": "dev", "check": "firewall.yaml", "base": base}),
    );
    let job = started["job"].as_str().unwrap();
    wait.recv_timeout(Duration::from_secs(20)).unwrap();
    // One verdict at a time.
    let second = bench.ask("verify.run", json!({"env": "dev", "file": "firewall.yaml"}));
    assert_eq!(error_code(&second), "SYSEMBLE_BUSY");
    bench.ok("job.cancel", json!({"job": job}));
    drop(go);
    let ended = result(&bench.client.wait_job(job, 60)).clone();
    assert_eq!(ended["state"], "cancelled", "{ended}");
    assert_eq!(ended["result"]["head"], Value::Null, "{ended}");
    assert_eq!(ended["result"]["effect"], "inconclusive");
    bench.nothing_left();
    // The place is free again, and nothing of it counts as a verdict now.
    *bench.executor.before.lock().unwrap() = None;
    let id = bench.claim("there is a firewall", "firewall.yaml", None);
    assert_eq!(bench.claim_now(&id)["effect"], "no_evidence");
    assert_eq!(bench.verify("firewall.yaml")["result"]["verdict"], "pass");
}

#[test]
fn a_claim_comes_to_what_the_evidence_says_and_an_edited_check_starts_over() {
    let (bench, base) = Bench::worked("cl-claims");
    let id = bench.claim("the firewall survives", "firewall.yaml", Some(&base));
    assert_eq!(id, "k1");
    let claim = bench.claim_now(&id);
    assert_eq!(claim["effect"], "no_evidence");
    assert_eq!(claim["by"], "agent");
    assert_eq!(claim["withdrawn"], false);
    assert_eq!(claim["head"], Value::Null);

    // It passes now, but nothing says how it was before.
    let run = bench.verify("firewall.yaml");
    assert_eq!(run["result"]["verdict"], "pass", "{run}");
    assert_eq!(run["result"]["check_confirmed"], false);
    let claim = bench.claim_now(&id);
    assert_eq!(claim["effect"], "no_evidence");
    assert_eq!(claim["head"]["result"], "pass");
    assert_eq!(claim["baseline"], Value::Null);

    bench.compare("firewall.yaml", &base);
    let claim = bench.claim_now(&id);
    assert_eq!(claim["effect"], "unconfirmed_check", "{claim}");
    assert_eq!(claim["baseline"]["result"], "fail");
    assert_eq!(claim["baseline"]["checkpoint"], json!(base));
    bench.confirm("firewall.yaml");
    let claim = bench.claim_now(&id);
    assert_eq!(claim["effect"], "caused", "{claim}");
    assert_eq!(claim["check_confirmed"], true);

    // One comment more: neither the verdicts nor the confirmation are of it.
    let old = check_of("firewall");
    bench.write("firewall.yaml", &format!("# edited\n{old}"));
    let claim = bench.claim_now(&id);
    assert_eq!(claim["effect"], "no_evidence");
    assert_eq!(claim["head"], Value::Null);
    assert_eq!(claim["check_confirmed"], false);
    // The same content as before: all of it holds again.
    bench.write("firewall.yaml", &old);
    assert_eq!(bench.claim_now(&id)["effect"], "caused");
    fs::remove_file(bench.fixture.repo.join("firewall.yaml")).unwrap();
    let claim = bench.claim_now(&id);
    assert_eq!(claim["check_sha256"], Value::Null);
    assert_eq!(claim["effect"], "no_evidence");
    bench.write("firewall.yaml", &old);

    // It breaks afterwards: the newest verdict counts.
    bench.disk("nothing\n");
    bench.verify("firewall.yaml");
    assert_eq!(bench.claim_now(&id)["effect"], "refuted");
    // Back on the state from before the work, no verdict is of the present.
    bench.ok("env.restore", json!({"env": "dev", "checkpoint": base}));
    let claim = bench.claim_now(&id);
    assert_eq!(claim["effect"], "no_evidence", "{claim}");
    assert_eq!(claim["baseline"]["result"], "fail");
}

#[test]
fn bad_news_does_not_wait_for_a_confirmation_and_counts_add_up() {
    let (bench, base) = Bench::worked("cl-counts");
    let status = |bench: &Bench| bench.ok("env.status", json!({"env": "dev"}));
    assert!(status(&bench).get("claims").is_none());
    bench.write("never.yaml", &check_of("nothing"));
    let caused = bench.claim("a", "firewall.yaml", Some(&base));
    let regressed = bench.claim("b", "sshd.yaml", None);
    let refuted = bench.claim("c", "never.yaml", Some(&base));
    for check in ["firewall.yaml", "sshd.yaml", "never.yaml"] {
        bench.compare(check, &base);
    }
    assert_eq!(bench.claim_now(&caused)["effect"], "unconfirmed_check");
    // Without a base of its own, that of the last comparison.
    assert_eq!(bench.claim_now(&regressed)["effect"], "regressed");
    assert_eq!(bench.claim_now(&refuted)["effect"], "refuted");
    let expected = counts(&[("unconfirmed_check", 1), ("regressed", 1), ("refuted", 1)]);
    assert_eq!(bench.claims()["counts"], expected);
    assert_eq!(status(&bench)["claims"], expected);

    // The person takes it over and hands it back: there they are.
    bench
        .as_user("env.takeover", json!({"env": "dev"}))
        .unwrap();
    let mine = json!({"env": "dev", "text": "mine", "check": "never.yaml"});
    let by_agent = bench.ask("claim.add", mine.clone());
    assert_eq!(error_code(&by_agent), "SYSEMBLE_USER_IN_CONTROL");
    let by_user = bench.as_user("claim.add", mine).unwrap();
    assert_eq!(
        bench.claim_now(by_user["id"].as_str().unwrap())["by"],
        "user"
    );
    let back = bench
        .as_user("env.handback", json!({"env": "dev"}))
        .unwrap();
    let expected = counts(&[("unconfirmed_check", 1), ("regressed", 1), ("refuted", 2)]);
    assert_eq!(back["claims"], expected, "{back}");

    // Withdrawn: listed, and not counted.
    let gone = bench.ok("claim.withdraw", json!({"env": "dev", "id": refuted}));
    let again = bench.ok("claim.withdraw", json!({"env": "dev", "id": refuted}));
    assert_eq!(gone, again);
    let claim = bench.claim_now(&refuted);
    assert_eq!(claim["withdrawn"], true);
    assert_eq!(claim["withdrawn_at"], gone["withdrawn_at"]);
    assert_eq!(claim["withdrawn_by"], "agent");
    assert_eq!(bench.claims()["counts"]["refuted"], 1);
    let missing = bench.ask("claim.withdraw", json!({"env": "dev", "id": "k99"}));
    assert_eq!(error_code(&missing), NOT_FOUND);
    // Each has its line in the history, in the words that were used.
    let said: Vec<String> = oplog(bench.fixture.home.path())
        .iter()
        .filter(|line| line["method"].as_str().unwrap().starts_with("claim."))
        .map(|line| line["summary"].as_str().unwrap().to_string())
        .collect();
    assert!(said.contains(&"add: a".to_string()), "{said:?}");
    assert!(said.contains(&format!("withdraw: {refuted}")), "{said:?}");
}

#[test]
fn a_failure_that_was_expected_is_not_the_last_bad_news() {
    let (bench, base) = Bench::worked("cl-news");
    let real = bench.verify("sshd.yaml")["result"]["evidence"].clone();
    assert!(bench.summary_names(&real));
    let pair = bench.compare("firewall.yaml", &base);
    assert_eq!(pair["result"]["base"]["result"], "fail");
    assert!(!bench.summary_names(&pair["result"]["base"]["evidence"]));
    assert!(bench.summary_names(&real));
}

#[test]
fn a_claim_that_names_nothing_real_is_refused() {
    let bench = Bench::new("cl-add");
    bench.write("broken.yaml", "steps: 3\n");
    for (params, code) in [
        (json!({"text": " ", "check": "firewall.yaml"}), INVALID),
        (json!({"text": "a\nb", "check": "firewall.yaml"}), INVALID),
        (json!({"text": "a", "check": "../x"}), INVALID),
        (json!({"text": "a", "check": "broken.yaml"}), INVALID),
        (json!({"text": "a", "check": "gone.yaml"}), NOT_FOUND),
        (
            json!({"text": "a", "check": "firewall.yaml", "base": "c9"}),
            NOT_FOUND,
        ),
        (
            json!({"text": "a", "check": "firewall.yaml", "effect": "caused"}),
            INVALID,
        ),
    ] {
        let mut asked = params.clone();
        asked["env"] = json!("dev");
        let answer = bench.ask("claim.add", asked);
        assert_eq!(error_code(&answer), code, "{params}: {answer}");
    }
    assert_eq!(bench.claims()["claims"], json!([]));
}

#[test]
fn only_a_person_confirms_a_check_and_only_what_they_saw() {
    let bench = Bench::new("cl-confirm");
    let path = json!({"env": "dev", "path": "firewall.yaml"});
    let first = check_of("firewall");
    let shown = bench.ok("check.show", path.clone());
    assert_eq!(shown["content"], first);
    assert_eq!(shown["confirmed"], false);
    assert_eq!(shown["confirmed_content"], Value::Null);
    let status = bench.ok("check.status", path.clone());
    assert_eq!(status["sha256"], shown["sha256"]);
    assert_eq!(status["confirmed_sha256"], Value::Null);
    assert_eq!(status["changed_since_confirmed"], false);
    let answer = bench.ask("check.confirm", path.clone());
    assert_eq!(error_code(&answer), "SYSEMBLE_USER_IN_CONTROL", "{answer}");
    // Edited between the reading and the click.
    bench.write("firewall.yaml", &check_of("other"));
    let seen = json!({"env": "dev", "path": "firewall.yaml", "sha256": shown["sha256"]});
    let stale = bench.as_user("check.confirm", seen.clone()).unwrap_err();
    assert_eq!(stale["code"], INVALID, "{stale}");
    assert_eq!(bench.ok("check.status", path.clone())["confirmed"], false);

    bench.write("firewall.yaml", &first);
    let confirmed = bench.as_user("check.confirm", seen).unwrap();
    assert_eq!(confirmed["confirmed"], true);
    assert_eq!(confirmed["confirmed_sha256"], confirmed["sha256"]);
    let run = bench.verify("firewall.yaml");
    assert_eq!(run["result"]["check_confirmed"], true);

    // Edited: what was accepted can still be read beside it.
    bench.write("firewall.yaml", &check_of("third"));
    let shown = bench.ok("check.show", path);
    assert_eq!(shown["confirmed"], false);
    assert_eq!(shown["changed_since_confirmed"], true);
    assert_eq!(shown["content"], check_of("third"));
    assert_eq!(shown["confirmed_content"], first);
    assert_eq!(shown["confirmed_sha256"], confirmed["sha256"]);
    let run = bench.verify("firewall.yaml");
    assert_eq!(run["result"]["check_confirmed"], false);
    let line = oplog(bench.fixture.home.path())
        .into_iter()
        .rfind(|line| line["method"] == "check.confirm" && line["result"] == "ok")
        .unwrap();
    assert_eq!(line["actor"], "user");
    assert_eq!(line["summary"], "confirm: firewall.yaml");
}

#[test]
fn a_file_a_person_cannot_read_as_it_is_is_neither_shown_nor_confirmed() {
    let bench = Bench::new("cl-show");
    let good = check_of("firewall");
    fs::write(bench.fixture.repo.join("binary.yaml"), b"\x7fELF\x00\xff").unwrap();
    bench.write("hidden.yaml", &format!("# \u{202e}reversed\n{good}"));
    bench.write("large.yaml", &format!("{good}#{}\n", "x".repeat(70_000)));
    let outside = bench.fixture.home.path().join("outside.yaml");
    fs::write(&outside, &good).unwrap();
    std::os::unix::fs::symlink(&outside, bench.fixture.repo.join("link.yaml")).unwrap();
    for (path, code) in [
        ("binary.yaml", INVALID),
        ("hidden.yaml", INVALID),
        ("large.yaml", NOT_FOUND),
        ("link.yaml", NOT_FOUND),
        ("gone.yaml", NOT_FOUND),
        ("../outside.yaml", INVALID),
        ("/etc/passwd", INVALID),
    ] {
        let params = json!({"env": "dev", "path": path});
        let shown = bench.ask("check.show", params.clone());
        assert_eq!(error_code(&shown), code, "{path}: {shown}");
        let refused = bench.as_user("check.confirm", params).unwrap_err();
        assert_eq!(refused["code"], code, "{path}: {refused}");
    }
    assert!(!bench.workspace().join("claims.json").exists());
}

#[test]
fn a_probe_tells_a_check_that_can_fail_from_one_that_cannot() {
    let bench = Bench::new("cl-probe");
    bench.disk("firewall\n");
    bench.write("empty.yaml", EMPTY);
    bench.write("gone.sh", &defect(": > \"$DISK\""));
    bench.write("fails.sh", &defect("echo no such rule >&2; exit 4"));
    let probe = |check: &str, script: &str| {
        bench.job(
            "verify.probe",
            json!({"env": "dev", "check": check, "defect": script}),
        )
    };
    let claimed = bench.claim("there is a firewall", "firewall.yaml", None);
    let empty = bench.claim("all is well", "empty.yaml", None);
    assert_eq!(bench.claim_now(&claimed)["sensitive"], Value::Null);

    let job = probe("firewall.yaml", "gone.sh");
    let found = &job["result"];
    assert_eq!(found["sensitive"], true, "{job}");
    assert_eq!(job["exit_code"], 0);
    assert_eq!(found["control"]["result"], "pass");
    assert_eq!(found["result"], "fail");
    assert_eq!(found["defect"]["name"], "planted");
    // The defect is a step in the evidence, and only of the run it was made
    // in.
    let got = bench.ok("evidence.get", json!({"id": found["evidence"]}));
    let steps = got["manifest"]["runs"][0]["steps"].as_array().unwrap();
    let made = steps[1]["params"]["exec"].as_str().unwrap();
    assert!(made.starts_with("# verify.probe: a known defect, made on purpose: planted ("));
    assert!(made.contains(": > \"$DISK\""), "{made}");
    assert_eq!(steps[1]["verdict"], "pass");
    assert_eq!(steps[2]["verdict"], "fail");
    assert_eq!(got["pair"]["role"], "defect");
    assert_eq!(got["pair"]["other"], found["control"]["evidence"]);
    assert_eq!(got["pair"]["sensitive"], true);
    assert!(got["manifest"]["limitations"]
        .to_string()
        .contains("a known defect"));
    let control = bench.manifest(&found["control"]["evidence"]);
    assert!(!control.to_string().contains("defect"));
    // The workspace is as it was.
    assert_eq!(
        fs::read_to_string(bench.workspace().join("vm-disk.img")).unwrap(),
        "firewall\n"
    );
    // The expected failure counts neither for the claim nor as news.
    let claim = bench.claim_now(&claimed);
    assert_eq!(claim["sensitive"], true);
    assert_eq!(claim["head"]["evidence"], found["control"]["evidence"]);
    assert!(!bench.summary_names(&found["evidence"]));

    let job = probe("empty.yaml", "gone.sh");
    assert_eq!(job["result"]["sensitive"], false, "{job}");
    assert_eq!(job["exit_code"], 1);
    assert_eq!(bench.claim_now(&empty)["sensitive"], false);

    let job = probe("firewall.yaml", "fails.sh");
    assert_eq!(job["result"]["sensitive"], Value::Null, "{job}");
    assert_eq!(job["exit_code"], 2);
    let why = job["result"]["why"].as_str().unwrap();
    assert!(why.contains("could not be made: exit 4"), "{why}");

    // A check that fails anyway proves nothing by failing.
    let before = bench.evidence().len();
    let job = probe("sshd.yaml", "gone.sh");
    assert_eq!(job["result"]["sensitive"], Value::Null, "{job}");
    assert_eq!(job["result"]["control"]["result"], "fail");
    let why = job["result"]["why"].as_str().unwrap();
    assert!(
        why.contains("does not pass on the unmodified state"),
        "{why}"
    );
    assert_eq!(job["result"]["evidence"], Value::Null);
    assert_eq!(bench.evidence().len(), before + 1);

    bench.write("bare.sh", "rm x\n");
    let answer = bench.ask(
        "verify.probe",
        json!({"env": "dev", "check": "firewall.yaml", "defect": "bare.sh"}),
    );
    assert_eq!(error_code(&answer), INVALID);
    bench.nothing_left();
}

/// A check as the security baseline has them: it waits for the login, copies
/// its script in, holds it to a digest, and names its defect in the file
/// beside it.
#[test]
fn a_baseline_check_is_judged_and_probed_with_the_defect_beside_it() {
    use sha2::{Digest, Sha256};
    let (bench, base) = Bench::worked("cl-baseline");
    let place = "checks/baseline/filter";
    fs::create_dir_all(bench.fixture.repo.join(place)).unwrap();
    let guest = "grep -qx firewall \"$DISK\" && echo 'baseline: ok' || echo 'baseline: FAIL'\n";
    let digest: String = Sha256::digest(guest.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let there = bench.fixture.home.path().join("guest copy.sh");
    let check = format!(
        "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {{}}\n  - wait: {{stage: login}}\n  - copy: {{to: \"{0}\", src: {place}/guest.sh}}\n  - assert: {{file_sha256: {{path: \"{0}\", sha256: \"{digest}\"}}}}\n  - assert: {{exec: \"sudo -n sh '{0}'\", expect_stdout_contains: \"baseline: ok\"}}\n",
        there.display()
    );
    bench.write(&format!("{place}/check.yaml"), &check);
    bench.write(&format!("{place}/guest.sh"), guest);
    bench.write(&format!("{place}/defect.sh"), &defect(": > \"$DISK\""));
    let path = format!("{place}/check.yaml");
    let probe = json!({"env": "dev", "check": path});
    let refused = |code: &str, about: &str| {
        let answer = bench.ask("verify.probe", probe.clone());
        assert_eq!(error_code(&answer), code, "{answer}");
        assert!(error_message(&answer).contains(about), "{answer}");
    };
    refused(NOT_FOUND, "meta.json");
    let meta = |defect: &str| {
        json!({"format": "sysemble.dev/check-meta/v1", "check": "check.yaml", "defect": defect, "security_baseline": true})
            .to_string()
    };
    bench.write(&format!("{place}/meta.json"), &meta("../../x.sh"));
    refused(INVALID, "not a path beside the check");
    bench.write(&format!("{place}/meta.json"), &meta("defect.sh"));

    let pair = bench.compare(&path, &base);
    assert_eq!(pair["result"]["effect"], "caused", "{pair}");
    let manifest = bench.manifest(&pair["result"]["head"]["evidence"]);
    let input = &manifest["inputs"]["files"][0];
    assert_eq!(input["path"], format!("{place}/guest.sh"));
    assert_eq!(input["sha256"], digest);

    let job = bench.job("verify.probe", probe.clone());
    assert_eq!(job["result"]["sensitive"], true, "{job}");
    let defect = &job["result"]["defect"];
    assert_eq!(defect["file"], format!("{place}/defect.sh"));
    // After the wait, before the copy.
    let steps = bench.manifest(&job["result"]["evidence"])["runs"][0]["steps"].clone();
    assert_eq!(steps[1]["kind"], "wait");
    assert!(steps[2]["params"]["exec"]
        .as_str()
        .unwrap()
        .contains("known defect"));

    // A digest that no longer holds: the check fails with or without the
    // defect, which shows nothing about it.
    bench.write(&format!("{place}/guest.sh"), &format!("# new\n{guest}"));
    let job = bench.job("verify.probe", probe);
    assert_eq!(job["result"]["sensitive"], Value::Null, "{job}");
    assert_eq!(job["result"]["control"]["result"], "fail");
    bench.nothing_left();
}

/// An image instead of the workspace: two ordinary verdicts, the second with
/// the defect among its steps.
#[test]
fn a_check_of_an_image_can_be_probed_as_well() {
    let fixture = Fixture::new("cl-image");
    val_support::write_runtime_key(fixture.home.path());
    let driver = Arc::new(FakeTarget::new());
    let mut config = fixture.config().with_target_driver(driver.clone());
    config.executor = ValExecutor::new("");
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    fs::create_dir_all(fixture.repo.join("out")).unwrap();
    fs::write(fixture.repo.join("out/disk.img"), "an image\n").unwrap();
    fs::write(fixture.repo.join("target.yaml"), IMAGE_TARGET).unwrap();
    fs::write(
        fixture.repo.join("check.yaml"),
        EMPTY.replace("\"true\"", "judge"),
    )
    .unwrap();
    let script = defect("it's gone");
    fs::write(fixture.repo.join("defect.sh"), &script).unwrap();
    driver.set_work_file("/work/out/disk.img", b"an image\n");
    let probe = || {
        let params = json!({"env": "dev", "check": "check.yaml", "defect": "defect.sh"});
        let started = client.call("verify.probe", params);
        let job = result(&started)["job"].as_str().unwrap().to_string();
        result(&client.wait_job(&job, 60)).clone()
    };
    // Whatever is done to this machine, the command succeeds.
    let job = probe();
    assert_eq!(job["result"]["sensitive"], false, "{job}");
    let of = |id: &Value| result(&client.call("evidence.get", json!({"id": id}))).clone();
    let with = of(&job["result"]["evidence"]);
    let command = with["manifest"]["runs"][0]["steps"][1]["params"]["exec"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        command.contains(&script.replace('\'', "'\\''")),
        "{command}"
    );
    assert_eq!(with["pair"]["role"], "defect");
    assert_eq!(with["manifest"]["environment"], "simulated");
    let control = of(&job["result"]["control"]["evidence"]);
    assert_eq!(
        control["manifest"]["runs"][0]["steps"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // The defect takes a second; by then the check has something to find.
    driver.set_command(&command, b"", b"", 0, Duration::from_secs(1));
    let (evidence, breaks) = (fixture.home.path().join("evidence/e3"), driver.clone());
    let noticed = std::thread::spawn(move || {
        assert!(wait_until(Duration::from_secs(30), || evidence.exists()));
        breaks.set_command("judge", b"", b"", 1, Duration::ZERO);
    });
    let job = probe();
    noticed.join().unwrap();
    assert_eq!(job["result"]["sensitive"], true, "{job}");
    // It fails without the defect from now on.
    let job = probe();
    assert_eq!(job["result"]["sensitive"], Value::Null, "{job}");
    driver.set_command("judge", b"", b"", 0, Duration::ZERO);
    driver.set_command(&command, b"", b"no", 9, Duration::ZERO);
    let job = probe();
    assert_eq!(job["result"]["sensitive"], Value::Null, "{job}");
    let why = job["result"]["why"].as_str().unwrap();
    assert!(why.contains("could not be made: exit 9"), "{why}");
}

#[test]
fn claims_confirmations_and_pairs_survive_a_restart() {
    let (bench, base) = Bench::worked("cl-restart");
    bench.claim("there is a firewall", "firewall.yaml", None);
    bench.confirm("firewall.yaml");
    bench.compare("firewall.yaml", &base);
    let before = bench.claims();
    assert_eq!(before["claims"][0]["effect"], "caused", "{before}");
    // A comparison that was under way when the runtime went away.
    let file = bench.workspace().join("comparisons.json");
    let mut runs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let mut cut = runs["runs"][0].clone();
    cut["id"] = json!("x2");
    cut["job"] = json!("j-cut");
    cut["state"] = json!("running");
    cut.as_object_mut().unwrap().remove("compare");
    runs["runs"].as_array_mut().unwrap().push(cut);
    fs::write(&file, runs.to_string()).unwrap();

    let Bench {
        runtime,
        fixture,
        client,
        ..
    } = bench;
    drop(client);
    runtime.shutdown();
    drop(runtime);
    let bench = Bench::on(fixture, true);
    assert!(wait_until(Duration::from_secs(10), || {
        bench.ask("hello", json!({}))["result"]["ready"] == true
    }));
    assert_eq!(bench.claims(), before);
    let runs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(runs["runs"][0]["state"], "done");
    assert_eq!(runs["runs"][1]["state"], "interrupted");
    // Numbers go on where they were.
    let status = bench.ok("env.status", json!({"env": "dev"}));
    assert_eq!(status["claims"]["caused"], 1);

    // A damaged file is said to be damaged, and is left as it is; the
    // workspace's status can still be asked for.
    let claims = bench.workspace().join("claims.json");
    fs::write(&claims, "{\"version\":1").unwrap();
    let listed = bench.ask("claim.list", json!({"env": "dev"}));
    assert_eq!(error_code(&listed), "SYSEMBLE_INTERNAL", "{listed}");
    let refused = bench
        .as_user("check.confirm", json!({"env": "dev", "path": "sshd.yaml"}))
        .unwrap_err();
    assert_eq!(refused["code"], "SYSEMBLE_INTERNAL", "{refused}");
    assert_eq!(fs::read_to_string(&claims).unwrap(), "{\"version\":1");
    let status = bench.ok("env.status", json!({"env": "dev"}));
    assert!(status.get("claims").is_none());
}

#[test]
fn an_archived_workspace_keeps_what_was_said_of_it_and_a_removed_one_does_not() {
    let (bench, base) = Bench::worked("cl-archive");
    bench.claim("there is a firewall", "firewall.yaml", Some(&base));
    bench.confirm("firewall.yaml");
    bench.compare("firewall.yaml", &base);
    let kept = ["claims.json", "comparisons.json", "confirmed-checks"];
    let gone = bench.ok("env.rm", json!({"env": "dev"}));
    assert!(gone.to_string().contains("archived"), "{gone}");
    for name in kept {
        assert!(bench.workspace().join(name).exists(), "{name}");
    }
    assert!(!bench.workspace().join("vm-disk.img").exists());

    // With no checkpoint and no evidence nothing is archived, and a new
    // workspace of the name starts with nothing said of it.
    let bench = Bench::new("cl-removed");
    bench.claim("there is a firewall", "firewall.yaml", None);
    bench.ok("env.rm", json!({"env": "dev"}));
    assert!(!bench.workspace().exists());
    bench.client.up("dev", &bench.fixture.repo, json!({}));
    assert_eq!(bench.claims()["claims"], json!([]));
}

/// What `verify.run` writes for a check of an image is what it wrote before
/// there were claims: the files, and the manifest but for what differs from
/// one run to the next. The text it is compared with was written by the
/// runtime as it was then.
#[test]
fn the_evidence_of_an_ordinary_verdict_is_what_it_was() {
    let fixture = Fixture::new("cl-golden");
    val_support::write_runtime_key(fixture.home.path());
    let driver = Arc::new(FakeTarget::new());
    let mut config = fixture.config().with_target_driver(driver.clone());
    config.executor = ValExecutor::new("");
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    fs::create_dir_all(fixture.repo.join("out")).unwrap();
    fs::write(fixture.repo.join("out/disk.img"), "an image\n").unwrap();
    fs::write(fixture.repo.join("target.yaml"), IMAGE_TARGET).unwrap();
    fs::write(
        fixture.repo.join("check.yaml"),
        "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n",
    )
    .unwrap();
    driver.set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
    driver.set_work_file("/work/out/disk.img", b"an image\n");
    let started = client.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    let job = result(&started)["job"].as_str().unwrap().to_string();
    client.wait_job(&job, 60);
    let dir = fixture.home.path().join("evidence/e1");
    let mut files = Vec::new();
    let mut open = vec![dir.clone()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(next).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else {
                files.push(path.strip_prefix(&dir).unwrap().display().to_string());
            }
        }
    }
    files.sort();
    let mut text = files.join("\n") + "\n\n";
    let varies = [
        "created_at",
        "started_at",
        "finished_at",
        "job",
        "base_image",
        "base_image_sha256",
        "runtime_version",
    ];
    for line in fs::read_to_string(dir.join("manifest.json"))
        .unwrap()
        .lines()
    {
        let key = line.trim().split('"').nth(1).unwrap_or("");
        text += if varies.contains(&key) { key } else { line };
        text += "\n";
    }
    let golden =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cl-ordinary-evidence.txt");
    if std::env::var_os("SYSEMBLE_WRITE_GOLDEN").is_some() {
        fs::write(&golden, &text).unwrap();
    }
    assert_eq!(text, fs::read_to_string(golden).unwrap());
}

#[test]
fn the_software_before_and_after_the_work_is_compared() {
    let (bench, base) = Bench::worked("claims-sbom");
    bench.write(
        "software.yaml",
        "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - sbom: {expect: {absent: [sshd], present: [firewall]}}\n",
    );
    let compared = bench.compare("software.yaml", &base);
    assert_eq!(compared["state"], "succeeded", "{compared}");
    let pair = &compared["result"];
    assert_eq!(pair["base"]["result"], "fail", "{pair}");
    assert_eq!(pair["head"]["result"], "pass", "{pair}");
    let (before, after) = (&pair["base"]["evidence"], &pair["head"]["evidence"]);
    let step =
        bench.ok("evidence.get", json!({"id": after}))["manifest"]["runs"][0]["steps"][1].clone();
    assert_eq!(step["sbom"]["via"], "guest", "{step}");
    assert_eq!(step["sbom"]["file"], "sbom.cdx.json");
    assert_eq!(step["sbom"]["os"], "debian 12");

    let difference = bench.ok("evidence.sbom_diff", json!({"base": before, "head": after}));
    assert_eq!(difference["added"][0]["name"], "firewall", "{difference}");
    assert_eq!(difference["removed"][0]["name"], "sshd");
    assert_eq!(difference["same"], 0);

    // The export finds the pair by its job, and shows the same.
    let place = TempHome::new("claims-sbom-out");
    let out = place.path().join("bundle");
    bench.ok(
        "evidence.export",
        json!({"id": after, "out": out, "lang": "en"}),
    );
    let report = sysemble_verify::check(&out, None);
    assert!(
        report.holds(),
        "{}",
        report.render(sysemble_verify::Lang::En)
    );
    let verdict: Value =
        serde_json::from_slice(&fs::read(out.join("verdict.json")).unwrap()).unwrap();
    assert_eq!(verdict["comparison"]["role"], "head");
    assert_eq!(verdict["sbom_diff"][0]["difference"], difference);
    let page = fs::read_to_string(out.join("report.html")).unwrap();
    assert!(page.contains("1 packages added, 1 removed, 0 in another version, 0 the same."));
}
