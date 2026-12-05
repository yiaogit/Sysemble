//! `verify.run` and `evidence.*` through the socket. Design 0014; contract
//! L8, L10 and amendment 10.
//!
//! The workspace and the verifier are the fake helper's; what the runtime
//! sends into the verifier (`mount`, `dmesg`) is answered by the test
//! executor and never run on the test host; the target is the stand-in
//! driver. The executor's rules are tested on a scripted bench
//! (`src/check/tests.rs`), the evidence store on its own
//! (`src/evidence/tests.rs`), taking inputs on its own
//! (`src/artifacts/tests.rs`). These tests are about what is between them:
//! what is refused before a verdict starts, what a verdict that ended
//! leaves, and what one that could not get going does not.

mod support;
mod val_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::picture::Picture;
use sysemble_runtime::target::FakeTarget;
use val_support::ValExecutor;

const PASSWORD: &str = "test-only-password";

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";

const CHECK: &str = r#"apiVersion: sysemble.dev/check/v1
target: target.yaml
steps:
  - boot: {}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
  - copy: {to: /tmp/tool.sh, src: tools/tool.sh}
  - copy: {from: /etc/version, dst: out/version}
  - fault: {power_cut: {after_s: 1}}
  - boot: {}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
"#;

const IMAGE: &[u8] = b"not a real disk image, but the same bytes every time\n";
const TOOL: &[u8] = b"#!/bin/sh\n";

struct Bench {
    fixture: Fixture,
    _runtime: sysemble_runtime::RuntimeHandle,
    driver: Arc<FakeTarget>,
    executor: Arc<ValExecutor>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Bench {
    /// A ready workspace `dev` whose shared directory has the two
    /// definitions, an image and a tool; and a target (wherever it is
    /// started) whose `/etc/version` says 1.0.
    fn new(tag: &str) -> (Self, Client) {
        Self::with_limit(tag, None)
    }

    fn with_limit(tag: &str, max_memory_mb: Option<u64>) -> (Self, Client) {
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
        fs::create_dir_all(fixture.repo.join("tools")).unwrap();
        fs::write(fixture.repo.join("out/disk.img"), IMAGE).unwrap();
        fs::write(fixture.repo.join("tools/tool.sh"), TOOL).unwrap();
        fs::write(fixture.repo.join("target.yaml"), TARGET).unwrap();
        fs::write(fixture.repo.join("check.yaml"), CHECK).unwrap();
        driver.set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
        driver.set_file("/etc/version", b"1.0\n");
        // What the verifier's /work holds, as the stand-in sees it.
        driver.set_work_file("/work/out/disk.img", IMAGE);
        driver.set_work_file("/work/tools/tool.sh", TOOL);
        (
            Self {
                fixture,
                _runtime: runtime,
                driver,
                executor,
            },
            client,
        )
    }

    fn home(&self) -> &Path {
        self.fixture.home.path()
    }

    fn write_check(&self, text: &str) {
        fs::write(self.fixture.repo.join("check.yaml"), text).unwrap();
    }

    fn evidence_dirs(&self) -> Vec<String> {
        names_in(&self.home().join("evidence"))
    }

    fn runner_dirs(&self) -> Vec<String> {
        names_in(&self.home().join("runners"))
    }
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Every regular file under `dir`, as paths relative to it.
fn files_under(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, found);
            } else {
                found.push(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .to_string(),
                );
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found.sort();
    found
}

fn start(client: &Client) -> Value {
    client.call("verify.run", json!({"env": "dev", "file": "check.yaml"}))
}

fn job_of(started: &Value) -> String {
    result(started)["job"]
        .as_str()
        .unwrap_or_else(|| panic!("no job in {started}"))
        .to_string()
}

/// Start a verdict and wait for its job; the job's record.
fn ran(client: &Client) -> Value {
    let job = job_of(&start(client));
    let waited = client.wait_job(&job, 60);
    result(&waited).clone()
}

fn jobs_of_kind(client: &Client, kind: &str) -> usize {
    let listed = client.call("job.list", json!({}));
    result(&listed)["jobs"]
        .as_array()
        .map(|jobs| jobs.iter().filter(|job| job["kind"] == kind).count())
        .unwrap_or(0)
}

fn step_verdicts(job: &Value, run: usize) -> Vec<String> {
    job["result"]["runs"][run]["steps"]
        .as_array()
        .unwrap_or_else(|| panic!("no steps in {job}"))
        .iter()
        .map(|step| match step["reason"].as_str() {
            Some(reason) => format!("{}/{reason}", step["verdict"].as_str().unwrap()),
            None => step["verdict"].as_str().unwrap().to_string(),
        })
        .collect()
}

fn evidence_dir(client: &Client, id: &str) -> PathBuf {
    let got = client.call("evidence.get", json!({"id": id}));
    PathBuf::from(
        result(&got)["dir"]
            .as_str()
            .unwrap_or_else(|| panic!("no dir in {got}")),
    )
}

fn seal_lines(home: &Path) -> Vec<Value> {
    oplog(home)
        .into_iter()
        .filter(|line| line["method"] == "evidence.seal")
        .collect()
}

#[test]
fn a_verdict_runs_in_the_verifier_and_leaves_registered_evidence() {
    let (bench, client) = Bench::new("verify-pass");
    let job = ran(&client);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["exit_code"], 0, "{job}");
    let verdict = &job["result"];
    assert_eq!(verdict["protection"], "sealed", "{verdict}");
    assert_eq!(verdict["verdict"], "pass", "{verdict}");
    assert_eq!(verdict["evidence"], "e1", "{verdict}");
    assert_eq!(step_verdicts(&job, 0), vec!["pass"; 7]);

    // It ran in a machine of its own, with the inputs as its read-only
    // /work, and that machine is gone.
    let mounts = bench.executor.mounts.lock().unwrap().clone();
    assert_eq!(mounts.len(), 1, "{mounts:?}");
    assert!(
        mounts[0].contains("'-o' 'ro,nosuid,nodev'"),
        "{}",
        mounts[0]
    );
    assert!(bench.runner_dirs().is_empty(), "{:?}", bench.runner_dirs());
    assert!(names_in(&bench.home().join("artifacts/laid-out")).is_empty());
    // The workspace has no target of this: nothing an agent can address.
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(error_code(&status), "SYSEMBLE_NOT_FOUND", "{status}");

    // The inputs were taken, and are kept under their digests.
    let image_sha = sha256_hex(IMAGE);
    let tool_sha = sha256_hex(TOOL);
    for digest in [&image_sha, &tool_sha] {
        assert!(
            bench.home().join("artifacts/sha256").join(digest).is_file(),
            "{digest} is not in the store"
        );
    }

    // The evidence: listed, readable, and what the verdict said.
    let listed = client.call("evidence.list", json!({}));
    let rows = result(&listed)["evidence"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 1, "{listed}");
    assert_eq!(rows[0]["id"], "e1");
    assert_eq!(rows[0]["workspace"], "dev");
    assert_eq!(rows[0]["verdict"], "pass");
    assert_eq!(rows[0]["job"], job["job"]);
    assert_eq!(rows[0]["problem"], Value::Null);

    let got = client.call("evidence.get", json!({"id": "e1"}));
    let evidence = result(&got);
    let manifest = &evidence["manifest"];
    assert_eq!(manifest["id"], "e1");
    assert_eq!(manifest["environment"], "simulated");
    assert_eq!(manifest["protection"], "sealed");
    assert_eq!(manifest["verdict"], "pass");
    assert_eq!(manifest["previous"], Value::Null);
    assert_eq!(manifest["origin"]["workspace"], "dev");
    // The workspace was running: there is a save point to come back to.
    assert!(
        manifest["origin"]["checkpoint"].is_string(),
        "{}",
        manifest["origin"]
    );
    assert_eq!(
        manifest["inputs"]["files"],
        json!([
            {"role": "image", "path": "out/disk.img", "sha256": image_sha, "size": IMAGE.len()},
            {"role": "copy_src", "path": "tools/tool.sh", "sha256": tool_sha, "size": TOOL.len()},
        ])
    );
    assert_eq!(
        manifest["inputs"]["check_sha256"],
        sha256_hex(CHECK.as_bytes())
    );
    assert_eq!(
        manifest["inputs"]["target_sha256"],
        sha256_hex(TARGET.as_bytes())
    );
    assert_eq!(manifest["runs"], verdict["runs"]);

    // What is in the directory.
    let dir = PathBuf::from(evidence["dir"].as_str().unwrap());
    assert_eq!(dir, bench.home().join("evidence/e1"));
    let files = files_under(&dir);
    for expected in [
        "manifest.json",
        "check.yaml",
        "target.yaml",
        "steps/2/stdout",
        "steps/2/stderr",
        "steps/4/files/out/version",
    ] {
        assert!(
            files.contains(&expected.to_string()),
            "{expected}: {files:?}"
        );
    }
    assert_eq!(fs::read(dir.join("check.yaml")).unwrap(), CHECK.as_bytes());
    assert_eq!(fs::read(dir.join("steps/2/stdout")).unwrap(), b"1.0\n");
    // A file brought out of the target goes into the evidence and nowhere
    // an agent can write to.
    assert_eq!(
        fs::read(dir.join("steps/4/files/out/version")).unwrap(),
        b"1.0\n"
    );
    assert!(!bench.fixture.repo.join("out/version").exists());
    assert_eq!(
        evidence["files"].as_array().unwrap().len(),
        files.len(),
        "{evidence}"
    );
    // The password is in none of it.
    for file in &files {
        let bytes = fs::read(dir.join(file)).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains(PASSWORD),
            "{file} has the password"
        );
    }
    let target_kept = fs::read_to_string(dir.join("target.yaml")).unwrap();
    assert!(target_kept.contains("<redacted>"), "{target_kept}");
    // Nothing of it can be written to.
    for file in &files {
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(dir.join(file)).unwrap().permissions().mode()
        };
        assert_eq!(mode & 0o222, 0, "{file} is writable: {mode:o}");
    }

    // Registered in the record of operations, with the digest that is
    // reported and that a recount confirms.
    let seals = seal_lines(bench.home());
    assert_eq!(seals.len(), 1, "{seals:?}");
    assert_eq!(seals[0]["params_sha256"], evidence["digest"]);
    assert_eq!(seals[0]["target"], "e1", "{}", seals[0]);
    assert_eq!(seals[0]["job"], job["job"], "{}", seals[0]);
    assert_eq!(seals[0]["actor"], "system", "{}", seals[0]);
    assert_eq!(seals[0]["summary"], "verdict=pass workspace=dev");
    let verified = client.call("evidence.verify", json!({}));
    assert_eq!(result(&verified)["checked"], json!(["e1"]), "{verified}");
    let history = client.call("history.verify", json!({}));
    assert_eq!(result(&history)["ok"], true, "{history}");
    // The call itself is in the record too, by the file it was given.
    let asked = client.call(
        "history.query",
        json!({"env": "dev", "method": "verify.run"}),
    );
    let records = result(&asked)["records"].as_array().unwrap().clone();
    assert_eq!(records.len(), 1, "{asked}");
    assert!(
        records[0]["summary"]
            .as_str()
            .is_some_and(|summary| summary.contains("check.yaml")),
        "{asked}"
    );

    // The tree shows the verdict on the save point it was asked from, and
    // `summary` has nothing to report of it.
    let node = manifest["origin"]["checkpoint"].as_str().unwrap();
    let tree = client.call("env.tree", json!({"env": "dev"}));
    let shown = result(&tree)["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|shown| shown["id"] == format!("dev:{node}"))
        .unwrap_or_else(|| panic!("{node} is not in {tree}"));
    assert_eq!(
        shown["evidence"],
        json!([{"id": "e1", "verdict": "pass"}]),
        "{tree}"
    );
    let summary = client.call("summary", json!({}));
    assert!(
        result(&summary)["text"]
            .as_str()
            .unwrap()
            .contains("判定：没有不是 pass 的"),
        "{summary}"
    );

    // A second verdict is the next number and points back at the first.
    let again = ran(&client);
    assert_eq!(again["result"]["evidence"], "e2", "{again}");
    let second = client.call("evidence.get", json!({"id": "e2"}));
    assert_eq!(
        result(&second)["manifest"]["previous"],
        json!({"id": "e1", "digest": evidence["digest"]}),
        "{second}"
    );
    assert_eq!(
        result(&client.call("evidence.verify", json!({})))["checked"],
        json!(["e1", "e2"])
    );
    assert_eq!(bench.evidence_dirs(), ["e1", "e2"]);
}

#[test]
fn what_the_files_become_afterwards_is_not_what_was_judged() {
    let (bench, client) = Bench::new("verify-inputs");
    let job = ran(&client);
    assert_eq!(job["result"]["verdict"], "pass", "{job}");
    // The agent rewrites the image and the definitions once the verdict is
    // in. The evidence says what was judged, and still checks out.
    fs::write(bench.fixture.repo.join("out/disk.img"), b"another image").unwrap();
    fs::write(bench.fixture.repo.join("check.yaml"), b"steps: []\n").unwrap();
    fs::write(bench.fixture.repo.join("target.yaml"), b"nothing\n").unwrap();
    let got = client.call("evidence.get", json!({"id": "e1"}));
    assert_eq!(
        result(&got)["manifest"]["inputs"]["files"][0]["sha256"],
        sha256_hex(IMAGE)
    );
    let kept = bench
        .home()
        .join("artifacts/sha256")
        .join(sha256_hex(IMAGE));
    assert_eq!(fs::read(kept).unwrap(), IMAGE);
    assert_eq!(
        fs::read(bench.home().join("evidence/e1/check.yaml")).unwrap(),
        CHECK.as_bytes()
    );
    assert_eq!(
        result(&client.call("evidence.verify", json!({"id": "e1"})))["checked"],
        json!(["e1"])
    );
}

#[test]
fn a_fail_is_a_verdict_with_evidence_and_exits_one() {
    let (bench, client) = Bench::new("verify-fail");
    bench.driver.set_command(
        "cat /etc/version",
        b"0.9\n",
        b"",
        0,
        Duration::from_millis(900),
    );
    let job = job_of(&start(&client));
    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .contains(&"exec".to_string())),
        "the command never ran"
    );
    // What the target shows and says while the command runs.
    let picture = Picture::from_rgb(4, 2, vec![7; 4 * 2 * 3])
        .unwrap()
        .encode();
    bench.driver.show(4, 2, &picture);
    bench
        .driver
        .print_serial(b"Linux version 6.1\r\n\x1b[1mlogin:\x1b[0m ");
    let waited = client.wait_job(&job, 60);
    let job = result(&waited).clone();
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["exit_code"], 1, "{job}");
    assert_eq!(job["result"]["verdict"], "fail");
    assert_eq!(job["result"]["evidence"], "e1");
    let verdicts = step_verdicts(&job, 0);
    assert_eq!(verdicts[0], "pass");
    assert_eq!(verdicts[1], "fail");
    assert!(verdicts[2..]
        .iter()
        .all(|verdict| verdict == "inconclusive/not_run"));
    let dir = evidence_dir(&client, "e1");
    let files = files_under(&dir);
    // What the command said is there to be read.
    assert_eq!(fs::read(dir.join("steps/2/stdout")).unwrap(), b"0.9\n");
    // So is what the screen showed when the step did not pass: one more
    // look was taken, and the step says which frame it is.
    assert_eq!(fs::read(dir.join("frames/1.png")).unwrap(), picture);
    assert!(!files.contains(&"frames/2.png".to_string()), "{files:?}");
    assert_eq!(
        job["result"]["runs"][0]["steps"][1]["frames"][0], 1,
        "{job}"
    );
    // And what the target wrote to its serial port: as it came, and once
    // more with the control sequences taken out.
    assert_eq!(
        fs::read(dir.join("serial/boot-1.raw")).unwrap(),
        b"Linux version 6.1\r\n\x1b[1mlogin:\x1b[0m "
    );
    let readable = fs::read_to_string(dir.join("serial/boot-1.log")).unwrap();
    assert!(readable.contains("Linux version 6.1"), "{readable:?}");
    assert!(readable.contains("login:"), "{readable:?}");
    assert!(!readable.contains('\x1b'), "{readable:?}");
    let listed = client.call("evidence.list", json!({}));
    assert_eq!(result(&listed)["evidence"][0]["verdict"], "fail");
    assert!(bench.runner_dirs().is_empty());

    // `summary` says which verdict, which step, why, and how the serial
    // log ended.
    let summary = client.call("summary", json!({}));
    let text = result(&summary)["text"].as_str().unwrap().to_string();
    assert!(
        text.contains("判定：最近一次不是 pass 的是 e1（工位 dev，fail）"),
        "{text}"
    );
    assert!(text.contains("第 2 步 assert："), "{text}");
    assert!(text.contains("\"0.9\""), "{text}");
    assert!(text.contains("串口最后 2 行："), "{text}");
    assert!(text.contains("login:"), "{text}");
    assert!(!text.contains('\x1b'), "{text}");
}

#[test]
fn evidence_that_was_changed_or_is_gone_is_found_out() {
    let (bench, client) = Bench::new("verify-tamper");
    assert_eq!(ran(&client)["result"]["evidence"], "e1");
    assert_eq!(ran(&client)["result"]["evidence"], "e2");

    // An id that was never registered.
    let unknown = client.call("evidence.get", json!({"id": "e9"}));
    assert_eq!(error_code(&unknown), "SYSEMBLE_NOT_FOUND", "{unknown}");
    let unknown = client.call("evidence.verify", json!({"id": "e9"}));
    assert_eq!(error_code(&unknown), "SYSEMBLE_NOT_FOUND", "{unknown}");
    // A directory that looks like evidence and was never registered is not
    // evidence.
    fs::create_dir_all(bench.home().join("evidence/e7")).unwrap();
    fs::write(bench.home().join("evidence/e7/manifest.json"), b"{}").unwrap();
    let listed = client.call("evidence.list", json!({}));
    assert_eq!(result(&listed)["evidence"].as_array().unwrap().len(), 2);
    assert_eq!(
        error_code(&client.call("evidence.get", json!({"id": "e7"}))),
        "SYSEMBLE_NOT_FOUND"
    );

    // One byte of the first is changed (by whoever can write on the host).
    let dir = bench.home().join("evidence/e1");
    let stdout = dir.join("steps/2/stdout");
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.join("steps/2"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&stdout, fs::Permissions::from_mode(0o644)).unwrap();
    }
    fs::write(&stdout, b"1.1\n").unwrap();
    let one = client.call("evidence.verify", json!({"id": "e1"}));
    assert_eq!(error_code(&one), "SYSEMBLE_INTEGRITY", "{one}");
    assert!(error_message(&one).contains("e1"), "{one}");
    let all = client.call("evidence.verify", json!({}));
    assert_eq!(error_code(&all), "SYSEMBLE_INTEGRITY", "{all}");
    assert!(error_message(&all).contains("e1"), "{all}");
    assert!(!error_message(&all).contains("e2"), "{all}");
    // The other one is as it was.
    assert_eq!(
        result(&client.call("evidence.verify", json!({"id": "e2"})))["checked"],
        json!(["e2"])
    );

    // The second is taken away altogether: it is still listed, as missing.
    let gone = bench.home().join("evidence/e2");
    {
        use std::os::unix::fs::PermissionsExt;
        fn open_up(dir: &Path) {
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                if entry.path().is_dir() {
                    open_up(&entry.path());
                }
            }
        }
        open_up(&gone);
    }
    fs::remove_dir_all(&gone).unwrap();
    let listed = client.call("evidence.list", json!({}));
    let rows = result(&listed)["evidence"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 2, "{listed}");
    assert_eq!(rows[1]["id"], "e2");
    assert!(rows[1]["problem"].is_string(), "{listed}");
    assert_eq!(
        error_code(&client.call("evidence.get", json!({"id": "e2"}))),
        "SYSEMBLE_INTEGRITY"
    );
    assert_eq!(
        error_code(&client.call("evidence.verify", json!({"id": "e2"}))),
        "SYSEMBLE_INTEGRITY"
    );
    // The next verdict takes neither the number of one that is gone nor
    // one that a directory already has, registered or not.
    assert_eq!(ran(&client)["result"]["evidence"], "e8");
}

#[test]
fn what_cannot_start_is_refused_at_once_with_no_job_and_no_evidence() {
    let (bench, client) = Bench::new("verify-refuse");
    let repo = bench.fixture.repo.clone();

    // No such definition; a definition that cannot be run.
    let missing = client.call("verify.run", json!({"env": "dev", "file": "nope.yaml"}));
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND", "{missing}");
    bench.write_check("apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - wait: {stage: login}\n");
    let unrunnable = start(&client);
    assert_eq!(
        error_code(&unrunnable),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{unrunnable}"
    );
    bench.write_check(CHECK);

    // No such workspace.
    let nobody = client.call("verify.run", json!({"env": "ghost", "file": "check.yaml"}));
    assert_eq!(error_code(&nobody), "SYSEMBLE_NOT_FOUND", "{nobody}");

    // The image is not there.
    fs::rename(repo.join("out/disk.img"), repo.join("out/disk.img.away")).unwrap();
    let gone = start(&client);
    assert_eq!(error_code(&gone), "SYSEMBLE_NOT_FOUND", "{gone}");
    assert!(error_message(&gone).contains("out/disk.img"), "{gone}");

    // It is a symbolic link — to a file of the host, which is the point.
    let outside = bench.home().join("host-secret");
    fs::write(&outside, b"not for a workspace").unwrap();
    std::os::unix::fs::symlink(&outside, repo.join("out/disk.img")).unwrap();
    let linked = start(&client);
    assert_eq!(error_code(&linked), "SYSEMBLE_NOT_FOUND", "{linked}");
    assert!(error_message(&linked).contains("symbolic link"), "{linked}");
    fs::remove_file(repo.join("out/disk.img")).unwrap();

    // It has a second name.
    fs::hard_link(repo.join("out/disk.img.away"), repo.join("out/disk.img")).unwrap();
    let twice = start(&client);
    assert_eq!(error_code(&twice), "SYSEMBLE_NOT_FOUND", "{twice}");
    assert!(error_message(&twice).contains("hard link"), "{twice}");
    assert!(twice["error"]["next"].is_string(), "{twice}");
    fs::remove_file(repo.join("out/disk.img.away")).unwrap();

    // A file to copy in is a directory.
    fs::remove_file(repo.join("tools/tool.sh")).unwrap();
    fs::create_dir(repo.join("tools/tool.sh")).unwrap();
    let directory = start(&client);
    assert_eq!(error_code(&directory), "SYSEMBLE_NOT_FOUND", "{directory}");
    assert!(
        error_message(&directory).contains("tools/tool.sh"),
        "{directory}"
    );
    fs::remove_dir(repo.join("tools/tool.sh")).unwrap();
    fs::write(repo.join("tools/tool.sh"), TOOL).unwrap();

    // Nothing was started, taken or written by any of these.
    assert_eq!(jobs_of_kind(&client, "verify.run"), 0);
    assert!(
        bench.evidence_dirs().is_empty(),
        "{:?}",
        bench.evidence_dirs()
    );
    assert!(names_in(&bench.home().join("artifacts/sha256")).is_empty());
    assert!(bench.executor.mounts.lock().unwrap().is_empty());
    assert!(seal_lines(bench.home()).is_empty());
    assert_eq!(
        result(&client.call("evidence.list", json!({})))["evidence"],
        json!([])
    );
    assert_eq!(
        result(&client.call("evidence.verify", json!({})))["checked"],
        json!([])
    );

    // And with everything back in place it runs.
    assert_eq!(ran(&client)["result"]["verdict"], "pass");
}

#[test]
fn a_verifier_that_does_not_fit_the_budget_is_refused() {
    // The workspace fits; the workspace and a 2048 MiB verifier do not.
    let (bench, client) = Bench::with_limit("verify-budget", Some(5000));
    let refused = start(&client);
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_BUDGET_EXCEEDED",
        "{refused}"
    );
    assert_eq!(jobs_of_kind(&client, "verify.run"), 0);
    assert!(bench.evidence_dirs().is_empty());
    // With the workspace stopped there is room, and a verdict does not need
    // the workspace to run: its files are read on the host.
    let down = client.call("env.down", json!({"env": "dev"}));
    assert!(down.get("error").is_none(), "{down}");
    let job = ran(&client);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["result"]["verdict"], "pass", "{job}");
    let got = client.call("evidence.get", json!({"id": "e1"}));
    // Nothing was running, so there is no save point to point at.
    assert_eq!(
        result(&got)["manifest"]["origin"],
        json!({"workspace": "dev", "checkpoint": null, "stage": null}),
        "{got}"
    );
}

#[test]
fn a_verifier_that_does_not_come_up_fails_the_job_and_leaves_no_evidence() {
    let (bench, client) = Bench::new("verify-no-verifier");
    *bench.executor.mount_exit.lock().unwrap() = 32;
    let job = ran(&client);
    assert_eq!(job["state"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "SYSEMBLE_GUEST_UNREACHABLE", "{job}");
    assert_eq!(job["result"], Value::Null, "{job}");
    assert_eq!(job["exit_code"], Value::Null, "{job}");
    assert!(
        bench.evidence_dirs().is_empty(),
        "{:?}",
        bench.evidence_dirs()
    );
    assert!(seal_lines(bench.home()).is_empty());
    assert!(bench.runner_dirs().is_empty());
    assert!(names_in(&bench.home().join("artifacts/laid-out")).is_empty());
    // Not one step of the definition was executed.
    assert!(!bench.driver.calls().contains(&"up".to_string()));

    // The verifier does not see the image as it was taken.
    *bench.executor.mount_exit.lock().unwrap() = 0;
    bench.driver.set_work_file("/work/out/disk.img", b"short");
    let job = ran(&client);
    assert_eq!(job["state"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "SYSEMBLE_GUEST_UNREACHABLE", "{job}");
    assert!(bench.evidence_dirs().is_empty());
    assert!(bench.runner_dirs().is_empty());

    // The place is free again, and the next one runs.
    bench.driver.set_work_file("/work/out/disk.img", IMAGE);
    let job = ran(&client);
    assert_eq!(job["result"]["evidence"], "e1", "{job}");
}

#[test]
fn one_verdict_at_a_time_and_a_cancelled_one_still_leaves_evidence() {
    let (bench, client) = Bench::new("verify-cancel");
    // The first command takes long enough to be cancelled in.
    bench.driver.set_command(
        "cat /etc/version",
        b"1.0\n",
        b"",
        0,
        Duration::from_millis(1500),
    );
    let job = job_of(&start(&client));

    // A second verdict — of any workspace — is told which job is in the way.
    let second = start(&client);
    assert_eq!(error_code(&second), "SYSEMBLE_BUSY", "{second}");

    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .contains(&"up".to_string())),
        "the verifier's target never started"
    );
    std::thread::sleep(Duration::from_millis(300));
    let second = start(&client);
    assert_eq!(error_code(&second), "SYSEMBLE_BUSY", "{second}");
    assert!(error_message(&second).contains(&job), "{second}");

    let cancelled = client.call("job.cancel", json!({"job": job}));
    assert_eq!(result(&cancelled)["state"], "running", "{cancelled}");
    let waited = client.wait_job(&job, 30);
    let record = result(&waited);
    assert_eq!(record["state"], "cancelled", "{record}");
    assert_eq!(record["error"]["code"], "SYSEMBLE_CANCELLED");
    assert_eq!(record["result"]["verdict"], "inconclusive", "{record}");
    assert_eq!(record["result"]["reason"], "cancelled");
    // The verifier was up, so there is evidence, and it says as much.
    assert_eq!(record["result"]["evidence"], "e1", "{record}");
    let got = client.call("evidence.get", json!({"id": "e1"}));
    assert_eq!(result(&got)["manifest"]["verdict"], "inconclusive");
    assert_eq!(result(&got)["manifest"]["reason"], "cancelled");
    assert_eq!(
        result(&client.call("evidence.verify", json!({})))["checked"],
        json!(["e1"])
    );
    assert!(bench.runner_dirs().is_empty());

    // The place is free for the next.
    bench
        .driver
        .set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
    assert_eq!(ran(&client)["result"]["evidence"], "e2");
}

#[test]
fn cancelled_before_the_verifier_is_up_is_cancelled_with_nothing_to_show() {
    let (bench, client) = Bench::new("verify-cancel-early");
    let repo = bench.fixture.repo.clone();
    // The stand-in helper reads how to behave from two files in the
    // directory it is given. Named as files to copy in, they are among the
    // inputs — so the verifier, and only it, takes three seconds to start.
    fs::write(repo.join("fake-mode"), b"slow").unwrap();
    fs::write(repo.join("fake-slow-seconds"), b"3").unwrap();
    bench.write_check(
        r#"apiVersion: sysemble.dev/check/v1
target: target.yaml
steps:
  - boot: {}
  - copy: {to: /tmp/a, src: fake-mode}
  - copy: {to: /tmp/b, src: fake-slow-seconds}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
"#,
    );
    let job = job_of(&start(&client));
    let laid_out = bench.home().join("artifacts/laid-out").join(&job);
    assert!(
        wait_until(Duration::from_secs(20), || laid_out.is_dir()),
        "the inputs were never laid out"
    );
    let cancelled = client.call("job.cancel", json!({"job": job}));
    assert_eq!(result(&cancelled)["state"], "running", "{cancelled}");
    let waited = client.wait_job(&job, 60);
    let record = result(&waited);
    assert_eq!(record["state"], "cancelled", "{record}");
    assert_eq!(record["error"]["code"], "SYSEMBLE_CANCELLED", "{record}");
    assert_eq!(record["result"], Value::Null, "{record}");
    assert_eq!(record["exit_code"], Value::Null, "{record}");
    // Nothing was judged and nothing says otherwise.
    assert!(!bench.driver.calls().contains(&"up".to_string()));
    assert!(
        bench.evidence_dirs().is_empty(),
        "{:?}",
        bench.evidence_dirs()
    );
    assert!(seal_lines(bench.home()).is_empty());
    assert!(bench.runner_dirs().is_empty(), "{:?}", bench.runner_dirs());
    assert!(!laid_out.exists());
    // What was taken stays taken; it is not evidence of anything.
    assert!(bench
        .home()
        .join("artifacts/sha256")
        .join(sha256_hex(IMAGE))
        .is_file());

    // The place is free for the next.
    fs::remove_file(repo.join("fake-mode")).unwrap();
    fs::remove_file(repo.join("fake-slow-seconds")).unwrap();
    bench.write_check(CHECK);
    assert_eq!(ran(&client)["result"]["evidence"], "e1");
}

#[test]
fn a_verdict_outlives_what_happens_to_its_workspace() {
    let (bench, client) = Bench::new("verify-outlives");
    bench.driver.set_command(
        "cat /etc/version",
        b"1.0\n",
        b"",
        0,
        Duration::from_millis(1500),
    );
    let job = job_of(&start(&client));
    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .contains(&"up".to_string())),
        "the verifier's target never started"
    );
    // The workspace is stopped under it. A self-test would be interrupted;
    // a verdict does not run there and goes on.
    let down = client.call("env.down", json!({"env": "dev"}));
    assert!(down.get("error").is_none(), "{down}");
    let waited = client.wait_job(&job, 60);
    let record = result(&waited);
    assert_eq!(record["state"], "succeeded", "{record}");
    assert_eq!(record["result"]["verdict"], "pass", "{record}");
    assert_eq!(record["result"]["evidence"], "e1");
}

#[test]
fn a_target_killed_because_the_verifier_ran_out_of_memory_is_not_the_targets_fault() {
    let (bench, client) = Bench::new("verify-memory");
    bench.write_check(
        r#"apiVersion: sysemble.dev/check/v1
target: target.yaml
steps:
  - boot: {}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
"#,
    );
    bench.driver.set_command(
        "cat /etc/version",
        b"1.0\n",
        b"",
        0,
        Duration::from_millis(1200),
    );
    *bench.executor.kernel_log.lock().unwrap() =
        "[  812.4] Out of memory: Killed process 1234 (qemu-system-x86) total-vm:3246568kB\n"
            .to_string();
    let job = job_of(&start(&client));
    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .contains(&"exec".to_string())),
        "the first command never ran"
    );
    // While the first command runs, the emulator is killed.
    bench.driver.exit_by_itself(137);
    let waited = client.wait_job(&job, 60);
    let record = result(&waited);
    assert_eq!(record["state"], "succeeded", "{record}");
    assert_eq!(record["exit_code"], 2, "{record}");
    assert_eq!(record["result"]["verdict"], "inconclusive", "{record}");
    assert_eq!(record["result"]["reason"], "verifier_memory", "{record}");
    let steps = record["result"]["runs"][0]["steps"].as_array().unwrap();
    let said = steps
        .iter()
        .find(|step| step["reason"] == "verifier_memory")
        .unwrap_or_else(|| panic!("no such step in {record}"));
    let detail = said["detail"].as_str().unwrap();
    assert!(detail.contains("2048 MiB"), "{detail}");
    assert!(detail.contains("256 MiB"), "{detail}");
    assert!(*bench.executor.kernel_log_asked.lock().unwrap() >= 1);
    assert_eq!(record["result"]["evidence"], "e1");

    // The same exit with nothing of the kind in the kernel log is the
    // target's own doing.
    *bench.executor.kernel_log.lock().unwrap() =
        "[  812.4] Out of memory: Killed process 99 (python3) total-vm:1kB\n".to_string();
    let job = job_of(&start(&client));
    let before = bench.driver.calls().iter().filter(|c| *c == "exec").count();
    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .iter()
            .filter(|call| *call == "exec")
            .count()
            > before),
        "the first command never ran"
    );
    bench.driver.exit_by_itself(137);
    let waited = client.wait_job(&job, 60);
    let record = result(&waited);
    assert_eq!(record["result"]["verdict"], "inconclusive", "{record}");
    assert_eq!(record["result"]["reason"], "target_exited", "{record}");
    assert_eq!(record["result"]["evidence"], "e2");
}

#[test]
fn a_screen_that_has_not_changed_is_kept_once_and_named_by_each_step_that_saw_it() {
    use sysemble_runtime::target::driver::DriverError;
    let (bench, client) = Bench::new("verify-same-screen");
    // Two steps in a row that do not pass. The first is "no conclusion"
    // (the tool failed), after which the run goes on; the second fails.
    bench.write_check(
        r#"apiVersion: sysemble.dev/check/v1
target: target.yaml
steps:
  - boot: {}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
  - assert: {serial: "this never appears"}
"#,
    );
    bench.driver.set_command(
        "cat /etc/version",
        b"1.0\n",
        b"",
        0,
        Duration::from_millis(900),
    );
    let job = job_of(&start(&client));
    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .contains(&"exec".to_string())),
        "the command never ran"
    );
    // While the first command runs: the screen is drawn once and never
    // changes again, and the next command will fail on the tool's account.
    let picture = Picture::from_rgb(4, 2, vec![9; 4 * 2 * 3])
        .unwrap()
        .encode();
    bench.driver.show(4, 2, &picture);
    bench
        .driver
        .fail_next_exec(DriverError::malformed("the tool answered nonsense"));
    let waited = client.wait_job(&job, 60);
    let record = result(&waited);
    let steps = record["result"]["runs"][0]["steps"].as_array().unwrap();
    assert_eq!(steps[1]["verdict"], "pass", "{record}");
    assert_eq!(steps[2]["verdict"], "inconclusive", "{record}");
    assert_eq!(steps[3]["verdict"], "fail", "{record}");
    // The look taken when the third step did not pass made the frame. The
    // look taken for the fourth saw the same screen: no second copy, and
    // the fourth step names the frame too.
    assert_eq!(steps[2]["frames"], json!([1]), "{record}");
    assert_eq!(steps[3]["frames"], json!([1]), "{record}");
    let dir = evidence_dir(&client, "e1");
    let files = files_under(&dir);
    assert_eq!(
        files
            .iter()
            .filter(|file| file.starts_with("frames/"))
            .collect::<Vec<_>>(),
        ["frames/1.png"],
        "{files:?}"
    );
}

#[test]
fn a_look_that_failed_is_not_a_look_taken_the_end_of_the_execution_looks_again() {
    use sysemble_runtime::target::driver::DriverError;
    let (bench, client) = Bench::new("verify-look-failed");
    bench.driver.set_command(
        "cat /etc/version",
        b"0.9\n",
        b"",
        0,
        Duration::from_millis(900),
    );
    let job = job_of(&start(&client));
    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .contains(&"exec".to_string())),
        "the command never ran"
    );
    // The screen is there, but the first look at it will fail.
    let picture = Picture::from_rgb(4, 2, vec![5; 4 * 2 * 3])
        .unwrap()
        .encode();
    bench.driver.show(4, 2, &picture);
    bench
        .driver
        .fail_next_frame(DriverError::malformed("no picture this once"));
    let waited = client.wait_job(&job, 60);
    let record = result(&waited);
    let steps = record["result"]["runs"][0]["steps"].as_array().unwrap();
    assert_eq!(steps[1]["verdict"], "fail", "{record}");
    // The look for the step that failed saw nothing: the step names no
    // frame, the verdict is what it was, and it is said what is missing.
    assert_eq!(steps[1]["frames"], json!([]), "{record}");
    assert_eq!(record["result"]["verdict"], "fail", "{record}");
    let limitations = record["result"]["limitations"].as_array().unwrap();
    assert!(
        limitations.iter().any(|line| {
            let line = line.as_str().unwrap_or("");
            line.contains("run 1 step 2") && line.contains("could not be looked at")
        }),
        "{limitations:?}"
    );
    // And the look at the end of the execution was still taken.
    let dir = evidence_dir(&client, "e1");
    assert_eq!(fs::read(dir.join("frames/1.png")).unwrap(), picture);
}

#[test]
fn a_workspace_is_not_removed_while_a_verdict_of_it_is_under_way() {
    let (bench, client) = Bench::new("verify-rm");
    bench.driver.set_command(
        "cat /etc/version",
        b"1.0\n",
        b"",
        0,
        Duration::from_millis(2500),
    );
    let job = job_of(&start(&client));
    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .contains(&"exec".to_string())),
        "the command never ran"
    );
    // The verdict has taken its save point and has registered nothing yet.
    assert!(seal_lines(bench.home()).is_empty());
    let removed = client.call("env.rm", json!({"env": "dev"}));
    // Going by the evidence registered so far, nothing refers to the
    // workspace. It is archived all the same, its checkpoints kept.
    assert_eq!(result(&removed)["archived"], true, "{removed}");
    assert_eq!(result(&removed)["removed"], false, "{removed}");
    let waited = client.wait_job(&job, 60);
    let record = result(&waited);
    assert_eq!(record["result"]["evidence"], "e1", "{record}");
    // What the evidence names as its origin is still there.
    let got = client.call("evidence.get", json!({"id": "e1"}));
    let node = result(&got)["manifest"]["origin"]["checkpoint"]
        .as_str()
        .unwrap_or_else(|| panic!("no save point in {got}"))
        .to_string();
    assert!(
        bench
            .home()
            .join("workspaces/dev/checkpoints")
            .join(&node)
            .join("meta.json")
            .is_file(),
        "{node} is gone"
    );
    // With the verdict over, the reason to keep it is the evidence itself.
    let again = client.call("env.rm", json!({"env": "dev"}));
    assert_eq!(result(&again)["archived"], true, "{again}");
    assert_eq!(result(&again)["kept_checkpoints"], json!([node]), "{again}");
}

#[test]
fn a_workspace_with_no_checkpoints_has_nothing_to_keep_even_with_a_verdict_under_way() {
    let (bench, client) = Bench::new("verify-rm-bare");
    // Stopped: the verdict takes no save point of it.
    let down = client.call("env.down", json!({"env": "dev"}));
    assert!(down.get("error").is_none(), "{down}");
    bench.driver.set_command(
        "cat /etc/version",
        b"1.0\n",
        b"",
        0,
        Duration::from_millis(2000),
    );
    let job = job_of(&start(&client));
    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .contains(&"exec".to_string())),
        "the command never ran"
    );
    assert!(names_in(&bench.home().join("workspaces/dev/checkpoints")).is_empty());
    // Nothing in it a verdict could rest on: it is removed, as always.
    let removed = client.call("env.rm", json!({"env": "dev"}));
    assert_eq!(result(&removed)["removed"], true, "{removed}");
    // The verdict goes on to its end and names no save point.
    let waited = client.wait_job(&job, 60);
    let record = result(&waited);
    assert_eq!(record["result"]["verdict"], "pass", "{record}");
    let got = client.call("evidence.get", json!({"id": "e1"}));
    assert_eq!(
        result(&got)["manifest"]["origin"],
        json!({"workspace": "dev", "checkpoint": null, "stage": null}),
        "{got}"
    );
    assert_eq!(
        result(&client.call("evidence.verify", json!({})))["checked"],
        json!(["e1"])
    );
}

#[test]
fn what_a_boot_wrote_after_the_last_step_is_fetched_before_the_next_boot_discards_it() {
    let (bench, client) = Bench::new("verify-serial-gap");
    // A command returns, and then the target shuts itself down — as after
    // `shutdown` — before the next step, which starts it again.
    bench.write_check(
        r#"apiVersion: sysemble.dev/check/v1
target: target.yaml
steps:
  - boot: {}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
  - boot: {}
  - assert: {exec: "cat /etc/version", expect_stdout: "1.0"}
"#,
    );
    bench.driver.set_command(
        "cat /etc/version",
        b"1.0\n",
        b"",
        0,
        Duration::from_millis(900),
    );
    let job = job_of(&start(&client));
    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .contains(&"exec".to_string())),
        "the command never ran"
    );
    // While the command runs: something is on the serial port already;
    // and once the log has been read twice more — when the command has
    // returned, and when its step has ended — the target says its last
    // words and stops.
    bench.driver.print_serial(b"up and running\r\n");
    bench.driver.last_words_after(1, b"going down now\r\n", 0);
    let waited = client.wait_job(&job, 60);
    let record = result(&waited);
    let steps = record["result"]["runs"][0]["steps"].as_array().unwrap();
    assert_eq!(steps[1]["verdict"], "pass", "{record}");
    assert_eq!(steps[2]["verdict"], "pass", "{record}");
    assert_eq!(
        steps[2]["detail"], "started again on the disks it had",
        "{record}"
    );
    assert_eq!(steps[3]["verdict"], "pass", "{record}");
    // Starting it again discarded the first boot's log in the verifier.
    // The last words were written after the step before had ended; they
    // are in the evidence because the log was fetched once more just
    // before the boot.
    let dir = evidence_dir(&client, "e1");
    let first = fs::read(dir.join("serial/boot-1.raw")).unwrap_or_else(|error| {
        panic!(
            "{error}: {:?} {:?} {record}",
            files_under(&dir),
            bench.driver.calls()
        )
    });
    assert_eq!(
        String::from_utf8_lossy(&first),
        "up and running\r\ngoing down now\r\n",
        "{:?}",
        bench.driver.calls()
    );
}

#[test]
fn the_one_validation_machine_is_a_verdicts_or_a_comparisons_never_both() {
    use sysemble_runtime::runner::{Runner, RunnerSpec};
    let (bench, client) = Bench::new("verify-slot");
    let supervisor = bench
        ._runtime
        .runtime()
        .supervisor()
        .expect("supervisor")
        .clone();
    // A comparison has the machine: a verdict is refused at once, no job.
    let held = Runner::start(&supervisor, RunnerSpec::new(Vec::new())).expect("a runner");
    let refused = start(&client);
    assert_eq!(error_code(&refused), "SYSEMBLE_BUSY", "{refused}");
    assert!(error_message(&refused).contains("env diff"), "{refused}");
    assert_eq!(jobs_of_kind(&client, "verify.run"), 0);
    held.destroy();
    // The refusal did not leave the place taken.
    bench.driver.set_command(
        "cat /etc/version",
        b"1.0\n",
        b"",
        0,
        Duration::from_millis(1500),
    );
    let job = job_of(&start(&client));
    assert!(
        wait_until(Duration::from_secs(20), || bench
            .driver
            .calls()
            .contains(&"up".to_string())),
        "the verifier's target never started"
    );
    // A verdict has the machine: whatever else wants one is told to wait.
    let error = Runner::start(&supervisor, RunnerSpec::new(Vec::new()))
        .expect_err("a second validation machine must be refused");
    assert_eq!(
        error.code,
        sysemble_api::ErrorCode::SysembleBusy,
        "{error:?}"
    );
    let waited = client.wait_job(&job, 60);
    assert_eq!(result(&waited)["result"]["verdict"], "pass", "{waited}");
}

#[test]
fn every_execution_of_a_repeated_verdict_is_kept_apart() {
    let (bench, client) = Bench::new("verify-repeat");
    bench.driver.print_serial(b"booting\r\n");
    let started = client.call(
        "verify.run",
        json!({"env": "dev", "file": "check.yaml", "repeat": 2}),
    );
    let job = job_of(&started);
    let waited = client.wait_job(&job, 60);
    let record = result(&waited);
    assert_eq!(record["state"], "succeeded", "{record}");
    assert_eq!(
        record["result"]["tally"],
        json!({"pass": 2, "fail": 0, "inconclusive": 0}),
        "{record}"
    );
    assert_eq!(step_verdicts(record, 0), vec!["pass"; 7]);
    assert_eq!(step_verdicts(record, 1), vec!["pass"; 7]);
    let dir = evidence_dir(&client, "e1");
    let files = files_under(&dir);
    for expected in [
        "steps/run-1/2/stdout",
        "steps/run-2/2/stdout",
        "steps/run-1/4/files/out/version",
        "steps/run-2/4/files/out/version",
    ] {
        assert!(
            files.contains(&expected.to_string()),
            "{expected}: {files:?}"
        );
    }
    assert!(!files.iter().any(|file| file.starts_with("steps/2/")));
    // One verifier for all of it.
    assert_eq!(bench.executor.mounts.lock().unwrap().len(), 1);
    assert_eq!(
        result(&client.call("evidence.verify", json!({})))["checked"],
        json!(["e1"])
    );
}
