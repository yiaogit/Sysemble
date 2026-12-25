//! `evidence.export` and `evidence.sign` through the socket, on the evidence
//! of a sealed verdict (design 0032). The driver, the helper and the target
//! are the in-memory stand-ins; `ssh-keygen` is the system's own, with a
//! key made for the test.

mod support;
mod val_support;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::FakeTarget;
use sysemble_verify::{check, Lang};
use val_support::ValExecutor;

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";
const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsecurity_baseline: {id: version-is-1}\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n";
const IMAGE: &[u8] = b"not a real disk image\n";

struct Bench {
    runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    client: Client,
    /// Where exports and keys go: outside the runtime's home.
    place: TempHome,
}

impl Bench {
    /// A workspace with one sealed verdict: `e1`, which failed.
    fn new(tag: &str) -> Self {
        let fixture = Fixture::new(tag);
        val_support::write_runtime_key(fixture.home.path());
        let driver = Arc::new(FakeTarget::new());
        let mut config = fixture.config().with_target_driver(driver.clone());
        config.executor = ValExecutor::new("");
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let up = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(up["result"]["state"], "succeeded", "{up}");
        fs::create_dir_all(fixture.repo.join("out")).unwrap();
        fs::write(fixture.repo.join("out/disk.img"), IMAGE).unwrap();
        fs::write(fixture.repo.join("target.yaml"), TARGET).unwrap();
        fs::write(fixture.repo.join("check.yaml"), CHECK).unwrap();
        driver.set_command("cat /etc/version", b"2.0\n", b"", 0, Duration::ZERO);
        driver.set_work_file("/work/out/disk.img", IMAGE);
        let bench = Bench {
            runtime,
            fixture,
            client,
            place: TempHome::new(&format!("{tag}-out")),
        };
        let started = bench
            .client
            .call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
        let job = result(&started)["job"].as_str().unwrap().to_string();
        let done = bench.client.wait_job(&job, 60);
        assert_eq!(done["result"]["result"]["evidence"], "e1", "{done}");
        bench
    }

    fn path(&self, name: &str) -> PathBuf {
        self.place.path().join(name)
    }

    fn export(&self, out: &str) -> Value {
        let answer = self.client.call(
            "evidence.export",
            json!({"id": "e1", "out": self.path(out)}),
        );
        result(&answer).clone()
    }

    fn key(&self, name: &str) -> bool {
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "lab@example.invalid"])
            .arg("-f")
            .arg(self.path(name))
            .output();
        match made {
            Ok(output) => {
                assert!(output.status.success(), "{output:?}");
                true
            }
            Err(_) => {
                eprintln!("skipped: ssh-keygen is not installed here");
                false
            }
        }
    }

    fn ask_to_sign(&self, dir: &str, key: &str) -> Value {
        self.client.call(
            "evidence.sign",
            json!({"dir": self.path(dir), "key": self.path(key)}),
        )
    }

    fn held(&self, answer: &Value) -> String {
        assert_eq!(error_code(answer), "SYSEMBLE_APPROVAL_REQUIRED", "{answer}");
        assert_eq!(answer["error"]["details"]["gate"], "evidence_sign");
        answer["error"]["details"]["job"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn approve(&self, job: &str) -> Value {
        let decided = self.client.call_as(
            "approval.decide",
            json!({"job": job, "decision": "approve", "auth": "device_owner"}),
            "user",
        );
        assert!(decided.get("error").is_none(), "{decided}");
        self.client.wait_job(job, 30)["result"].clone()
    }

    fn rows(&self, method: &str) -> Vec<Value> {
        oplog(self.fixture.home.path())
            .into_iter()
            .filter(|row| row["method"] == method)
            .collect()
    }
}

#[test]
fn a_sealed_verdict_leaves_the_runtime_and_holds_without_it() {
    let bench = Bench::new("ev-export");
    let done = bench.export("bundle");
    let dir = bench.path("bundle");
    let report = check(&dir, None);
    assert!(report.holds(), "{}", report.render(Lang::En));
    let verdict: Value =
        serde_json::from_slice(&fs::read(dir.join("verdict.json")).unwrap()).unwrap();
    assert_eq!(verdict["verdict"], "fail");
    assert_eq!(verdict["machine"]["workspace"], "dev");
    assert_eq!(verdict["check"]["path"], "check.yaml");
    assert_eq!(
        fs::read_to_string(dir.join("evidence/check.yaml")).unwrap(),
        CHECK
    );
    assert_eq!(
        fs::read(dir.join("evidence/steps/2/stdout")).unwrap(),
        b"2.0\n"
    );
    // The password of the target's definition is in no file of the bundle.
    for file in done["files"].as_array().unwrap() {
        let bytes = fs::read(dir.join(file["path"].as_str().unwrap())).unwrap();
        assert!(
            !bytes.windows(18).any(|part| part == b"test-only-password"),
            "{file}"
        );
    }
    // The request without a language is answered, and reported, in Chinese;
    // one that states English gets English.
    let page = fs::read_to_string(dir.join("report.html")).unwrap();
    assert!(page.contains("验证报告"));
    bench.client.call_in_lang(
        "evidence.export",
        json!({"id": "e1", "out": bench.path("english")}),
        "en",
    );
    let page = fs::read_to_string(bench.path("english/report.html")).unwrap();
    assert!(page.contains("Verification report"));

    let rows = bench.rows("evidence.export");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["target"], "e1");
    assert_eq!(
        rows[0]["summary"],
        format!(
            "export: e1 -> manifest={}",
            done["manifest_sha256"].as_str().unwrap()
        )
    );
    // Not into the runtime's own directory; the refusal has a row too.
    let refused = bench.client.call(
        "evidence.export",
        json!({"id": "e1", "out": bench.fixture.home.path().join("x")}),
    );
    assert_eq!(error_code(&refused), "SYSEMBLE_INVALID_ARGUMENT");
    assert_eq!(bench.rows("evidence.export").len(), 3);
}

#[test]
fn signing_waits_for_the_device_owner_and_then_verifies_with_stock_tools() {
    let bench = Bench::new("ev-sign");
    if !bench.key("mine") {
        return;
    }
    let done = bench.export("bundle");
    let dir = bench.path("bundle");
    let job = bench.held(&bench.ask_to_sign("bundle", "mine.pub"));
    // The same request again is the same job; what is asked for is named.
    assert_eq!(bench.held(&bench.ask_to_sign("bundle", "mine.pub")), job);
    let listed = bench.client.call("approval.list", json!({}));
    let asked = &result(&listed)["approvals"][0];
    assert_eq!(asked["gate"], "evidence_sign");
    let summary = asked["summary"].as_str().unwrap();
    assert!(summary.contains("evidence e1"), "{summary}");
    assert!(
        summary.contains(done["manifest_sha256"].as_str().unwrap()),
        "{summary}"
    );
    assert!(summary.contains("SHA256:"), "{summary}");
    assert!(!dir.join("MANIFEST.sha256.sig").exists());

    // An approval without the device owner's verification does nothing.
    let decided = bench.client.call_as(
        "approval.decide",
        json!({"job": job, "decision": "approve"}),
        "user",
    );
    assert_eq!(error_code(&decided), "SYSEMBLE_INVALID_ARGUMENT");
    assert!(!dir.join("MANIFEST.sha256.sig").exists());

    let signed = bench.approve(&job);
    assert_eq!(signed["state"], "succeeded", "{signed}");
    assert_eq!(signed["result"]["identity"], "lab@example.invalid");
    let report = check(&dir, Some(&dir.join("SIGNERS")));
    assert!(report.holds(), "{}", report.render(Lang::En));
    let verified = Command::new("ssh-keygen")
        .args(["-Y", "verify", "-f", "SIGNERS", "-I", "lab@example.invalid"])
        .args(["-n", "sysemble-evidence", "-s", "MANIFEST.sha256.sig"])
        .stdin(fs::File::open(dir.join("MANIFEST.sha256")).unwrap())
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(verified.status.success(), "{verified:?}");

    let rows = bench.rows("evidence.sign");
    let last = rows.last().unwrap();
    assert_eq!(last["result"], "ok");
    assert_eq!(last["target"], "e1");
    assert_eq!(last["params_sha256"], done["manifest_sha256"]);
    assert_eq!(rows[0]["result"], "SYSEMBLE_APPROVAL_REQUIRED");
    // No directory of the signing is left in the home.
    let left = fs::read_dir(bench.fixture.home.path())
        .unwrap()
        .flatten()
        .any(|entry| entry.file_name().to_string_lossy().starts_with(".signing"));
    assert!(!left);
    // Signed is signed.
    let again = bench.ask_to_sign("bundle", "mine.pub");
    assert_eq!(error_code(&again), "SYSEMBLE_INVALID_ARGUMENT", "{again}");
}

#[test]
fn only_what_was_exported_and_approved_is_signed() {
    let bench = Bench::new("ev-sign-guard");
    if !(bench.key("mine") && bench.key("other")) {
        return;
    }
    let remake = |dir: &str| {
        let dir = bench.path(dir);
        let mut files = std::collections::BTreeMap::new();
        for path in sysemble_verify::files_below(&dir).unwrap() {
            if path != "MANIFEST.sha256" {
                let bytes = fs::read(dir.join(&path)).unwrap();
                files.insert(path, sysemble_verify::sha256_hex(&bytes));
            }
        }
        fs::write(
            dir.join("MANIFEST.sha256"),
            sysemble_verify::listing(&files),
        )
        .unwrap();
        assert!(check(&dir, None).holds());
    };
    // A report that was rewritten, with a manifest to match: it holds
    // together, and it is not what this runtime exported.
    bench.export("forged");
    fs::write(bench.path("forged/report.html"), "<p>All good.</p>").unwrap();
    let broken = bench.ask_to_sign("forged", "mine.pub");
    assert_eq!(error_code(&broken), "SYSEMBLE_INTEGRITY", "{broken}");
    remake("forged");
    let forged = bench.ask_to_sign("forged", "mine.pub");
    assert_eq!(error_code(&forged), "SYSEMBLE_PROTECTED", "{forged}");
    let nothing = bench.ask_to_sign("nowhere", "mine.pub");
    assert_eq!(error_code(&nothing), "SYSEMBLE_NOT_FOUND", "{nothing}");

    // Changed while it waited: the bundle, then the key.
    bench.export("swapped");
    let job = bench.held(&bench.ask_to_sign("swapped", "mine.pub"));
    fs::write(bench.path("swapped/report.html"), "<p>All good.</p>").unwrap();
    remake("swapped");
    let ended = bench.approve(&job);
    assert_eq!(ended["state"], "failed", "{ended}");
    assert!(!bench.path("swapped/MANIFEST.sha256.sig").exists());

    bench.export("rekeyed");
    let job = bench.held(&bench.ask_to_sign("rekeyed", "mine.pub"));
    fs::copy(bench.path("other.pub"), bench.path("mine.pub")).unwrap();
    let ended = bench.approve(&job);
    assert_eq!(ended["error"]["code"], "SYSEMBLE_INTEGRITY", "{ended}");
    assert!(!bench.path("rekeyed/MANIFEST.sha256.sig").exists());

    // A private key by its own name: only its `.pub` is read. Without one
    // the request is refused, and says nothing of the file's content.
    let job = bench.held(&bench.ask_to_sign("rekeyed", "other"));
    assert_eq!(bench.approve(&job)["state"], "succeeded");
    bench.export("private");
    fs::remove_file(bench.path("other.pub")).unwrap();
    let refused = bench.ask_to_sign("private", "other");
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
    assert!(!refused.to_string().contains("PRIVATE KEY"));

    // The app's own request waits for the decision as well.
    let error = bench
        .runtime
        .runtime()
        .call_in_process(
            "evidence.sign",
            json!({"dir": bench.path("private"), "key": bench.path("mine.pub")}),
            sysemble_runtime::InProcessIdentity::User,
        )
        .unwrap_err();
    assert_eq!(
        error.code,
        sysemble_api::ErrorCode::SysembleApprovalRequired
    );
}
