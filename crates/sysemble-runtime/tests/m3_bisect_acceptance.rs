//! `bisect.run` through the socket with a stand-in workbench and verifier.

mod support;
mod val_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::bisect::workbench::{
    source_below, BisectOf, Built, MakeWorkbench, WorkError, Workbench,
};
use sysemble_runtime::target::FakeTarget;
use val_support::ValExecutor;

const IMAGE: &[u8] = b"bisect acceptance image\n";
const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";

fn check_definition() -> String {
    "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"check\", expect_stdout: \"good\"}\n  - assert: {exec: \"after\", expect_stdout: \"good\"}\n".to_string()
}

#[derive(Clone, Default)]
struct Switches {
    broken_build: Option<String>,
    timeout_build: Option<String>,
    missing_image: Option<String>,
    remove_fails: bool,
    block_build: Option<String>,
    user_control_at_checkout: Option<u32>,
    user_control_at_remove: bool,
    slow_check_commit: Option<String>,
    slow_all_candidates: bool,
    wrong_first_parent: bool,
    too_many_candidates: bool,
    target_file_check: bool,
}

#[derive(Default)]
struct Observed {
    build_entered: AtomicBool,
    build_stopped: AtomicBool,
    remove_called: AtomicBool,
    checkouts: AtomicU32,
}

struct FakeBench {
    of: BisectOf,
    commits: Vec<String>,
    driver: Arc<FakeTarget>,
    switches: Switches,
    observed: Arc<Observed>,
}

impl FakeBench {
    fn source(&self) -> PathBuf {
        self.of.shared_root.join(source_below(&self.of.job))
    }

    fn ensure_source(&self) {
        let source = self.source();
        fs::create_dir_all(source.join("out")).unwrap();
        fs::write(source.join("out/disk.img"), IMAGE).unwrap();
        fs::write(
            source.join("target.yaml"),
            fs::read(self.of.shared_root.join("target.yaml"))
                .unwrap_or_else(|_| TARGET.as_bytes().to_vec()),
        )
        .unwrap();
        fs::write(
            source.join("check.yaml"),
            fs::read(self.of.shared_root.join("check.yaml"))
                .unwrap_or_else(|_| check_definition().into_bytes()),
        )
        .unwrap();
    }

    fn is_good(&self, commit: &str) -> bool {
        self.commits[..4].iter().any(|known| known == commit)
    }

    fn set_check(&self, commit: &str) {
        let position = self.commits.iter().position(|known| known == commit);
        let endpoint = matches!(position, Some(0) | Some(7));
        let slow = self.switches.slow_check_commit.as_deref() == Some(commit)
            || (self.switches.slow_all_candidates && !endpoint);
        let output = if self.is_good(commit) { "good" } else { "bad" };
        let delay = if slow {
            Duration::from_secs(2)
        } else {
            Duration::ZERO
        };
        for target in [&self.driver, &self.driver.sibling("server")] {
            target.set_command("check", output.as_bytes(), b"", 0, delay);
            target.set_command("after", b"good", b"", 0, Duration::ZERO);
        }
    }
}

impl Workbench for FakeBench {
    fn prepare(&self) -> Result<(), WorkError> {
        self.ensure_source();
        Ok(())
    }

    fn resolve(&self, rev: &str) -> Result<Option<String>, WorkError> {
        Ok(self.commits.iter().find(|commit| *commit == rev).cloned())
    }

    fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool, WorkError> {
        let ancestor = self.commits.iter().position(|commit| commit == ancestor);
        let descendant = self.commits.iter().position(|commit| commit == descendant);
        Ok(
            matches!((ancestor, descendant), (Some(ancestor), Some(descendant)) if ancestor <= descendant),
        )
    }

    fn first_parent_line(
        &self,
        good: &str,
        bad: &str,
        max: usize,
    ) -> Result<Vec<String>, WorkError> {
        if self.switches.too_many_candidates {
            return Ok((0..10001)
                .take(max)
                .map(|index| format!("{:040x}", 100_000 + index))
                .collect());
        }
        let start = self
            .commits
            .iter()
            .position(|commit| commit == good)
            .ok_or_else(|| WorkError::Malformed("good is not known".to_string()))?;
        let end = self
            .commits
            .iter()
            .position(|commit| commit == bad)
            .ok_or_else(|| WorkError::Malformed("bad is not known".to_string()))?;
        Ok(self.commits[start + 1..=end]
            .iter()
            .rev()
            .take(max)
            .cloned()
            .collect())
    }

    fn first_parent(&self, commit: &str) -> Result<Option<String>, WorkError> {
        if self.switches.wrong_first_parent && commit == self.commits[1] {
            return Ok(Some(self.commits[2].clone()));
        }
        let position = self.commits.iter().position(|known| known == commit);
        Ok(position
            .and_then(|position| position.checked_sub(1))
            .map(|position| self.commits[position].clone()))
    }

    fn subject(&self, commit: &str) -> Result<String, WorkError> {
        Ok(format!("subject {}", &commit[..7]))
    }

    fn check_out(&self, commit: &str) -> Result<Result<(), String>, WorkError> {
        let number = self.observed.checkouts.fetch_add(1, Ordering::SeqCst) + 1;
        if self.switches.user_control_at_checkout == Some(number) {
            return Err(WorkError::UserInControl);
        }
        self.ensure_source();
        if self.switches.missing_image.as_deref() == Some(commit) {
            let _ = fs::remove_file(self.source().join("out/disk.img"));
        }
        eprintln!(
            "CHECKOUT {commit} target_file={}",
            self.switches.target_file_check
        );
        if self.switches.target_file_check {
            let bytes: &[u8] = if self.is_good(commit) {
                b"good"
            } else {
                b"bad"
            };
            self.driver.set_file("/etc/version", bytes);
            self.driver
                .sibling("server")
                .set_file("/etc/version", bytes);
        } else {
            self.set_check(commit);
        }
        Ok(Ok(()))
    }

    fn build(
        &self,
        _command: &str,
        commit: &str,
        _limit: Duration,
        stop: &dyn Fn() -> bool,
    ) -> Result<Built, WorkError> {
        if self.switches.block_build.as_deref() == Some(commit) {
            self.observed.build_entered.store(true, Ordering::SeqCst);
            let started = Instant::now();
            while !stop() && started.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(10));
            }
            self.observed.build_stopped.store(stop(), Ordering::SeqCst);
            return Ok(Built {
                exit: None,
                ms: 0,
                tail: String::new(),
                timed_out: false,
                stopped: true,
            });
        }
        let broken = self.switches.broken_build.as_deref() == Some(commit);
        let timed_out = self.switches.timeout_build.as_deref() == Some(commit);
        Ok(Built {
            exit: if timed_out {
                None
            } else {
                Some(if broken { 1 } else { 0 })
            },
            ms: 0,
            tail: if broken {
                "broken build".to_string()
            } else if timed_out {
                "build timed out".to_string()
            } else {
                String::new()
            },
            timed_out,
            stopped: false,
        })
    }

    fn remove(&self) -> Result<(), WorkError> {
        self.observed.remove_called.store(true, Ordering::SeqCst);
        if self.switches.user_control_at_remove {
            // As the real one does: the control check comes first, and
            // nothing is done in the workspace.
            return Err(WorkError::UserInControl);
        }
        if self.switches.remove_fails {
            return Err(WorkError::Failed(
                "cannot remove the source directory".to_string(),
            ));
        }
        let _ = fs::remove_dir_all(
            self.of
                .shared_root
                .join(".sysemble/bisect")
                .join(&self.of.job),
        );
        Ok(())
    }
}

struct Maker {
    commits: Vec<String>,
    driver: Arc<FakeTarget>,
    switches: Switches,
    observed: Arc<Observed>,
}

impl MakeWorkbench for Maker {
    fn make(&self, of: &BisectOf) -> Box<dyn Workbench> {
        Box::new(FakeBench {
            of: of.clone(),
            commits: self.commits.clone(),
            driver: Arc::clone(&self.driver),
            switches: self.switches.clone(),
            observed: Arc::clone(&self.observed),
        })
    }
}

struct Bench {
    _runtime: sysemble_runtime::RuntimeHandle,
    _fixture: Fixture,
    client: Client,
    commits: Vec<String>,
    observed: Arc<Observed>,
    driver: Arc<FakeTarget>,
}

fn new(tag: &str) -> Bench {
    new_with(tag, Switches::default(), None)
}

fn new_with(tag: &str, switches: Switches, max_memory_mb: Option<u64>) -> Bench {
    let fixture = Fixture::new(tag);
    val_support::write_runtime_key(fixture.home.path());
    fs::create_dir_all(fixture.repo.join(".git")).unwrap();
    fs::create_dir_all(fixture.repo.join("out")).unwrap();
    fs::write(fixture.repo.join("out/disk.img"), IMAGE).unwrap();
    fs::write(fixture.repo.join("target.yaml"), TARGET).unwrap();
    fs::write(fixture.repo.join("check.yaml"), check_definition()).unwrap();
    let commits: Vec<String> = (1..=8).map(|number| format!("{number:040x}")).collect();
    let driver = Arc::new(FakeTarget::new());
    driver.set_work_file("/work/out/disk.img", IMAGE);
    let observed = Arc::new(Observed::default());
    let mut config = fixture
        .config()
        .with_target_driver(driver.clone() as Arc<dyn sysemble_runtime::target::TargetDriver>);
    if let Some(limit) = max_memory_mb {
        config.limits.max_memory_mb = limit;
    }
    config.bisect_workbench = Some(Arc::new(Maker {
        commits: commits.clone(),
        driver: Arc::clone(&driver),
        switches,
        observed: Arc::clone(&observed),
    }));
    config.executor = ValExecutor::new("");
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    Bench {
        _fixture: fixture,
        _runtime: runtime,
        client,
        commits,
        observed,
        driver,
    }
}

fn start(client: &Client, good: &str, bad: &str) -> Value {
    client.call(
        "bisect.run",
        json!({"env": "dev", "good": good, "bad": bad, "build": "true", "file": "check.yaml"}),
    )
}

fn job_of(started: &Value) -> String {
    result(started)["job"]
        .as_str()
        .unwrap_or_else(|| panic!("no job in {started}"))
        .to_string()
}

fn wait(client: &Client, started: &Value) -> Value {
    result(&client.wait_job(&job_of(started), 120)).clone()
}

fn wait_raw(client: &Client, started: &Value) -> Value {
    client.wait_job(&job_of(started), 120)
}

fn cancel(client: &Client, job: &str) {
    let frame = client.call("job.cancel", json!({"job": job}));
    assert!(frame.get("error").is_none(), "{frame}");
}

fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if predicate() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("condition was not reached in time");
}

fn assert_evidence_commit(client: &Client, step: &Value) {
    let evidence = step["evidence"]
        .as_str()
        .unwrap_or_else(|| panic!("step without evidence: {step}"));
    let got = client.call("evidence.get", json!({"id": evidence}));
    let dir = result(&got)["dir"]
        .as_str()
        .unwrap_or_else(|| panic!("no dir in {got}"));
    let manifest: Value =
        serde_json::from_slice(&fs::read(Path::new(dir).join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["bisect"]["commit"], step["commit"], "{manifest}");
}

#[test]
fn finds_the_first_bad_commit_and_leaves_verifiable_evidence() {
    let bench = new("m3b-found");
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let waited = wait(&bench.client, &started);
    let outcome = &waited["result"];
    assert_eq!(outcome["status"], "found", "{waited}");
    assert_eq!(outcome["first_bad"], bench.commits[4], "{waited}");
    assert_eq!(outcome["last_good"], bench.commits[3], "{waited}");
    let steps = outcome["steps"].as_array().unwrap();
    for step in steps {
        // Revision 4: each step says how long it took and how much of that
        // was the verdict; the rest, without the build, is the overhead.
        let elapsed = step["elapsed_ms"].as_u64().expect("elapsed_ms");
        let verdict = step["verdict_ms"].as_u64().expect("verdict_ms");
        let build = step["build_ms"].as_u64().expect("build_ms");
        assert!(elapsed >= verdict + build, "{step}");
        let evidence = step["evidence"]
            .as_str()
            .unwrap_or_else(|| panic!("step without evidence: {step}"));
        let verified = bench
            .client
            .call("evidence.verify", json!({"id": evidence}));
        assert!(
            result(&verified)["checked"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == evidence),
            "{verified}"
        );
        assert_evidence_commit(&bench.client, step);
    }
    let listed = bench
        .client
        .call("evidence.list", json!({"job": job_of(&started)}));
    assert_eq!(
        result(&listed)["evidence"].as_array().unwrap().len(),
        steps.len(),
        "{listed}"
    );
    assert!(bench.observed.remove_called.load(Ordering::SeqCst));
}

#[test]
fn swapped_endpoints_are_refused_without_a_verdict_or_evidence() {
    let bench = new("m3b-swapped");
    let started = start(&bench.client, &bench.commits[7], &bench.commits[0]);
    let waited = wait_raw(&bench.client, &started);
    assert_eq!(
        waited["result"]["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT",
        "{waited}"
    );
    let listed = bench.client.call("evidence.list", json!({}));
    assert_eq!(result(&listed)["evidence"].as_array().unwrap().len(), 0);
}

#[test]
fn a_good_end_that_is_really_bad_is_endpoints_invalid_with_two_verdicts() {
    let bench = new("m3b-endpoints");
    let started = start(&bench.client, &bench.commits[4], &bench.commits[7]);
    let waited = wait(&bench.client, &started);
    let outcome = &waited["result"];
    assert_eq!(outcome["status"], "endpoints_invalid", "{waited}");
    assert_eq!(outcome["steps"].as_array().unwrap().len(), 2, "{waited}");
    for step in outcome["steps"].as_array().unwrap() {
        assert!(step["evidence"].as_str().is_some(), "{step}");
    }
}

#[test]
fn a_broken_build_is_skipped_and_the_first_bad_is_still_found() {
    let switches = Switches {
        broken_build: Some(format!("{:040x}", 6)),
        ..Switches::default()
    };
    let bench = new_with("m3b-broken-build", switches, None);
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let waited = wait(&bench.client, &started);
    let outcome = &waited["result"];
    assert_eq!(outcome["status"], "found", "{waited}");
    assert_eq!(outcome["first_bad"], bench.commits[4], "{waited}");
    let broken = outcome["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["commit"] == bench.commits[5])
        .unwrap_or_else(|| panic!("step 6 not tried: {waited}"));
    assert_eq!(broken["class"], "skipped", "{broken}");
    assert!(broken["evidence"].is_null(), "{broken}");
}

#[test]
fn a_matrix_definition_is_refused() {
    let bench = new("m3b-matrix");
    fs::write(
        bench._fixture.repo.join("check.yaml"),
        format!(
            "{}matrix:\n  server.memory_mb: [256, 512]\n",
            check_definition()
        ),
    )
    .unwrap();
    let refused = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    assert_eq!(
        refused["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
}

#[test]
fn git_as_a_file_or_a_link_is_refused() {
    for (tag, link) in [("m3b-git-file", false), ("m3b-git-link", true)] {
        let bench = new(tag);
        fs::remove_dir_all(bench._fixture.repo.join(".git")).unwrap();
        if link {
            std::os::unix::fs::symlink(
                bench._fixture.repo.join("out"),
                bench._fixture.repo.join(".git"),
            )
            .unwrap();
        } else {
            fs::write(bench._fixture.repo.join(".git"), "gitdir: nowhere\n").unwrap();
        }
        let refused = start(&bench.client, &bench.commits[0], &bench.commits[7]);
        assert_eq!(
            refused["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT",
            "{tag}: {refused}"
        );
        let listed = bench.client.call("evidence.list", json!({}));
        assert_eq!(result(&listed)["evidence"].as_array().unwrap().len(), 0);
    }
}

#[test]
fn a_good_that_is_not_on_the_first_parent_line_is_refused() {
    let switches = Switches {
        wrong_first_parent: true,
        ..Switches::default()
    };
    let bench = new_with("m3b-wrong-parent", switches, None);
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let waited = wait_raw(&bench.client, &started);
    assert_eq!(
        waited["result"]["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT",
        "{waited}"
    );
    let listed = bench.client.call("evidence.list", json!({}));
    assert_eq!(result(&listed)["evidence"].as_array().unwrap().len(), 0);
}

#[test]
fn more_than_ten_thousand_candidates_is_refused() {
    let switches = Switches {
        too_many_candidates: true,
        ..Switches::default()
    };
    let bench = new_with("m3b-too-many", switches, None);
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let waited = wait_raw(&bench.client, &started);
    assert_eq!(
        waited["result"]["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT",
        "{waited}"
    );
    let listed = bench.client.call("evidence.list", json!({}));
    assert_eq!(result(&listed)["evidence"].as_array().unwrap().len(), 0);
}

#[test]
fn a_verifier_that_never_fits_the_budget_is_refused() {
    let bench = new_with("m3b-budget", Switches::default(), Some(5000));
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let refused = wait_raw(&bench.client, &started);
    assert_eq!(
        refused["result"]["error"]["code"], "SYSEMBLE_BUDGET_EXCEEDED",
        "{refused}"
    );
    let listed = bench.client.call("evidence.list", json!({}));
    assert_eq!(result(&listed)["evidence"].as_array().unwrap().len(), 0);
}

#[test]
fn a_timed_out_build_and_a_missing_input_are_skipped() {
    let switches = Switches {
        timeout_build: Some(format!("{:040x}", 4)),
        ..Switches::default()
    };
    let timed = new_with("m3b-timeout", switches, None);
    let started = start(&timed.client, &timed.commits[0], &timed.commits[7]);
    let waited = wait(&timed.client, &started);
    assert_eq!(waited["result"]["status"], "ambiguous", "{waited}");
    let step = waited["result"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["commit"] == timed.commits[3])
        .unwrap();
    assert!(step["build_exit"].is_null(), "{step}");
    assert_eq!(step["class"], "skipped", "{step}");

    let switches = Switches {
        missing_image: Some(format!("{:040x}", 4)),
        ..Switches::default()
    };
    let missing = new_with("m3b-missing", switches, None);
    let started = start(&missing.client, &missing.commits[0], &missing.commits[7]);
    let waited = wait(&missing.client, &started);
    assert_eq!(waited["result"]["status"], "ambiguous", "{waited}");
    let step = waited["result"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["commit"] == missing.commits[3])
        .unwrap();
    assert_eq!(step["class"], "skipped", "{step}");
    assert!(
        step["build_output_tail"]
            .as_str()
            .unwrap_or("")
            .lines()
            .last()
            .is_some_and(|line| line.starts_with("[sysemble] ")),
        "{step}"
    );
}

#[test]
fn a_failed_remove_is_reported_as_leftover() {
    let switches = Switches {
        remove_fails: true,
        ..Switches::default()
    };
    let bench = new_with("m3b-leftover", switches, None);
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let waited = wait(&bench.client, &started);
    assert_eq!(waited["result"]["status"], "found", "{waited}");
    assert!(
        waited["result"]["leftover"].as_str().is_some(),
        "leftover missing: {waited}"
    );
}

fn wait_for_log(client: &Client, job: &str, needle: &str) {
    wait_until(|| {
        let log = client.call("job.logs", json!({"job": job}));
        log["result"]["stdout"]
            .as_str()
            .unwrap_or("")
            .contains(needle)
    });
}

#[test]
fn cancellation_during_a_build_is_cancelled_and_stops_the_build() {
    let switches = Switches {
        block_build: Some(format!("{:040x}", 5)),
        ..Switches::default()
    };
    let bench = new_with("m3b-cancel-build", switches, None);
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let job = job_of(&started);
    wait_until(|| bench.observed.build_entered.load(Ordering::SeqCst));
    cancel(&bench.client, &job);
    let waited = wait_raw(&bench.client, &started);
    let outcome = &waited["result"]["result"];
    assert_eq!(outcome["status"], "cancelled", "{waited}");
    assert!(outcome["first_bad"].is_null(), "{waited}");
    assert!(outcome["last_good"].is_null(), "{waited}");
    // Both ends were verified before the cancelled build, so the segment
    // still possibly holding the first bad one is candidates 2 through 8.
    let remaining: Vec<&str> = outcome["remaining"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert_eq!(
        remaining,
        bench.commits[4..=5]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    assert!(bench.observed.build_stopped.load(Ordering::SeqCst));
    assert!(bench.observed.remove_called.load(Ordering::SeqCst));
}

#[test]
fn cancellation_while_waiting_for_the_verifier_is_cancelled_without_evidence() {
    let bench = new("m3b-cancel-wait");
    let hold = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"hold\", expect_stdout: \"hold\"}\n";
    fs::write(bench._fixture.repo.join("hold.yaml"), hold).unwrap();
    // The occupying verdict has a command of its own; the bisection changes
    // `check`, never `hold`.
    let driver = Arc::clone(&bench.driver);
    for target in [&driver, &driver.sibling("server")] {
        target.set_command("hold", b"hold", b"", 0, Duration::from_secs(5));
    }
    let started_verify = bench
        .client
        .call("verify.run", json!({"env": "dev", "file": "hold.yaml"}));
    let verify_job = job_of(&started_verify);
    wait_for_log(&bench.client, &verify_job, "verifier ready");
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let job = job_of(&started);
    wait_for_log(&bench.client, &job, "waiting for the verifier");
    cancel(&bench.client, &job);
    let waited = wait_raw(&bench.client, &started);
    let outcome = &waited["result"]["result"];
    assert_eq!(outcome["status"], "cancelled", "{waited}");
    let skipped: Vec<&Value> = outcome["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|step| step["class"] == "skipped")
        .collect();
    assert!(!skipped.is_empty(), "{waited}");
    assert!(
        skipped.iter().all(|step| step["evidence"].is_null()),
        "{waited}"
    );
    let verify = bench.client.wait_job(&verify_job, 120);
    assert_eq!(verify["result"]["result"]["verdict"], "pass", "{verify}");
}

#[test]
fn cancellation_during_a_verdict_is_cancelled_and_that_step_is_skipped() {
    let switches = Switches {
        slow_all_candidates: true,
        ..Switches::default()
    };
    let bench = new_with("m3b-cancel-verdict", switches, None);
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let job = job_of(&started);
    wait_for_log(&bench.client, &job, "step 3: build");
    cancel(&bench.client, &job);
    let waited = wait_raw(&bench.client, &started);
    let outcome = &waited["result"]["result"];
    assert_eq!(outcome["status"], "cancelled", "{waited}");
    let step = outcome["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["commit"] == bench.commits[3])
        .unwrap_or_else(|| panic!("the judged step is missing: {waited}"));
    assert_eq!(step["class"], "skipped", "{step}");
    assert!(step["verdict"].is_null(), "{step}");
}

#[test]
fn a_takeover_before_a_step_ends_with_user_in_control_and_no_remove() {
    let switches = Switches {
        user_control_at_checkout: Some(3),
        ..Switches::default()
    };
    let bench = new_with("m3b-takeover", switches, None);
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let job = job_of(&started);
    let waited = wait_raw(&bench.client, &started);
    assert_eq!(
        waited["result"]["error"]["code"], "SYSEMBLE_USER_IN_CONTROL",
        "{waited}"
    );
    assert!(waited["result"]["result"].is_null(), "{waited}");
    assert!(!bench.observed.remove_called.load(Ordering::SeqCst));
    let message = waited["result"]["error"]["message"].as_str().unwrap_or("");
    assert!(message.contains("2 step(s)"), "{waited}");
    assert!(
        message.contains(&format!("sysemble evidence list --job {job}")),
        "{waited}"
    );
    let listed = bench.client.call("evidence.list", json!({"job": job}));
    assert_eq!(
        result(&listed)["evidence"].as_array().unwrap().len(),
        2,
        "{listed}"
    );
}

#[test]
fn a_second_bisection_in_the_same_workspace_is_busy() {
    let switches = Switches {
        block_build: Some(format!("{:040x}", 5)),
        ..Switches::default()
    };
    let bench = new_with("m3b-busy", switches, None);
    let first = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let job = job_of(&first);
    wait_until(|| bench.observed.build_entered.load(Ordering::SeqCst));
    let second = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    assert_eq!(second["error"]["code"], "SYSEMBLE_BUSY", "{second}");
    cancel(&bench.client, &job);
    let waited = wait_raw(&bench.client, &first);
    assert_eq!(
        waited["result"]["result"]["status"], "cancelled",
        "{waited}"
    );
}

#[test]
fn a_check_v2_definition_with_a_discriminating_assert_finds_the_first_bad() {
    let bench = new("m3b-check-v2");
    fs::write(
        bench._fixture.repo.join("check.yaml"),
        "apiVersion: sysemble.dev/check/v2\ntargets:\n  server: target.yaml\nsteps:\n  - boot: {target: server}\n  - assert: {target: server, exec: \"check\", expect_stdout: \"good\"}\n",
    )
    .unwrap();
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let waited = wait(&bench.client, &started);
    assert_eq!(waited["result"]["status"], "found", "{waited}");
    assert_eq!(waited["result"]["first_bad"], bench.commits[4], "{waited}");
    for step in waited["result"]["steps"].as_array().unwrap() {
        assert_evidence_commit(&bench.client, step);
    }
}

#[test]
fn a_takeover_after_the_last_step_keeps_the_result_and_reports_the_leftover() {
    // Design 0015 §7.1, §7.2: every step is done and the result is whole;
    // only the clean-up finds the user in control. The result is given,
    // and what was not removed is said in `leftover`.
    let switches = Switches {
        user_control_at_remove: true,
        ..Switches::default()
    };
    let bench = new_with("m3b-takeover-late", switches, None);
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let waited = wait_raw(&bench.client, &started);
    let outcome = &waited["result"]["result"];
    assert_eq!(outcome["status"], "found", "{waited}");
    assert_eq!(outcome["first_bad"], bench.commits[4], "{waited}");
    let leftover = outcome["leftover"]
        .as_str()
        .unwrap_or_else(|| panic!("{waited}"));
    assert!(leftover.contains("user"), "{leftover}");
    assert!(leftover.contains(".sysemble/bisect/"), "{leftover}");
    assert!(bench.observed.remove_called.load(Ordering::SeqCst));
}

#[test]
fn the_verifier_of_a_step_is_in_the_budget_while_the_step_is_judged_and_not_during_a_build() {
    let switches = Switches {
        // The first step's verdict takes its time, the third step's build
        // does not end.
        slow_check_commit: Some(format!("{:040x}", 1)),
        block_build: Some(format!("{:040x}", 5)),
        ..Switches::default()
    };
    let bench = new_with("m3b-room", switches, Some(8000));
    let started = start(&bench.client, &bench.commits[0], &bench.commits[7]);
    let job = job_of(&started);
    let taking = || taking_memory(&bench.client, &bench._fixture.repo);
    wait_until(|| taking() == format!("dev (4096 MiB), verdict:{job} (2048 MiB)"));
    wait_until(|| bench.observed.build_entered.load(Ordering::SeqCst));
    assert_eq!(taking(), "dev (4096 MiB)");
    cancel(&bench.client, &job);
    let waited = wait_raw(&bench.client, &started);
    assert_eq!(
        waited["result"]["result"]["status"], "cancelled",
        "{waited}"
    );
}
