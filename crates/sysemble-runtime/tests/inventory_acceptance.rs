//! The `sbom` step and `evidence.sbom_diff` through the socket (design
//! 0036), on stand-in machines: a target in a verifier, two of them, and a
//! peer target behind a checker machine.

mod checker_support;
mod support;
mod val_support;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::inventory::fake::answers;
use sysemble_runtime::target::FakeTarget;
use val_support::ValExecutor;

const DEBIAN: &str =
    "PRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\nVERSION_ID=\"12\"\nID=debian\n";
const BEFORE: &str = "libc6\t2.36-9\tarm64\tinstall ok installed\nopenssl\t3.0.11-1\tarm64\tinstall ok installed\ntelnetd\t0.17-1\tarm64\tinstall ok installed\n";
const AFTER: &str = "libc6\t2.36-9\tarm64\tinstall ok installed\nnftables\t1.0.6-2\tarm64\tinstall ok installed\nopenssl\t3.0.15-1\tarm64\tinstall ok installed\ntelnetd\t0.17-1\tarm64\tdeinstall ok config-files\n";
const IMAGE: &[u8] = b"not a real disk image\n";
const LOGIN: &str = "access:\n  ssh:\n    user: root\n    password: test-only-password\n";

struct Bench {
    _runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    driver: Arc<FakeTarget>,
    client: Client,
    place: TempHome,
}

impl Bench {
    fn new(tag: &str) -> Bench {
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
        fs::write(
            fixture.repo.join("target.yaml"),
            format!("apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\n{LOGIN}"),
        )
        .unwrap();
        driver.set_work_file("/work/out/disk.img", IMAGE);
        Bench {
            _runtime: runtime,
            fixture,
            driver,
            client,
            place: TempHome::new(&format!("{tag}-out")),
        }
    }

    fn judge(&self, check: &str) -> Value {
        fs::write(self.fixture.repo.join("check.yaml"), check).unwrap();
        let started = self
            .client
            .call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
        let job = result(&started)["job"].as_str().unwrap().to_string();
        let done = self.client.wait_job(&job, 60);
        done["result"]["result"].clone()
    }

    fn dir(&self, id: &str) -> PathBuf {
        self.fixture.home.path().join("evidence").join(id)
    }

    fn json(&self, id: &str, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.dir(id).join(name)).unwrap()).unwrap()
    }
}

fn installed(target: &FakeTarget, lists: &[(&str, &str)]) {
    for (command, stdout) in answers(Some(DEBIAN), lists) {
        target.set_command(&command, &stdout, b"", 0, Duration::ZERO);
    }
}

fn check(sbom: &str) -> String {
    format!("apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {{}}\n  - sbom: {sbom}\n")
}

#[test]
fn an_inventory_is_kept_compared_and_exported() {
    let bench = Bench::new("sbom");
    let expecting = check("{expect: {absent: [telnetd], present: [openssl]}}");
    installed(&bench.driver, &[("dpkg", BEFORE)]);
    let before = bench.judge(&expecting);
    assert_eq!(before["verdict"], "fail", "{before}");
    let step = &before["runs"][0]["steps"][1];
    assert!(
        step["detail"]
            .as_str()
            .unwrap()
            .starts_with("telnetd is installed (0.17-1); 3 packages (dpkg 3)"),
        "{step}"
    );
    installed(&bench.driver, &[("dpkg", AFTER)]);
    let after = bench.judge(&expecting);
    assert_eq!(after["verdict"], "pass", "{after}");
    assert_eq!(after["evidence"], "e2");

    let record = &after["runs"][0]["steps"][1]["sbom"];
    assert_eq!(record["file"], "sbom.cdx.json");
    assert_eq!(record["components"], 3);
    assert_eq!(record["via"], "guest");
    assert_eq!(record["os"], "Debian GNU/Linux 12 (bookworm)");
    assert_eq!(record["sources"][0]["name"], "dpkg");
    assert_eq!(record["sources"][0]["left_out"], 1);
    let bytes = fs::read(bench.dir("e2").join("sbom.cdx.json")).unwrap();
    assert_eq!(record["sha256"], checker_support::sha256(&bytes));
    let document = bench.json("e2", "sbom.cdx.json");
    assert_eq!(document["bomFormat"], "CycloneDX");
    assert_eq!(
        document["components"][1]["purl"],
        "pkg:deb/debian/nftables@1.0.6-2?arch=arm64"
    );
    // The raw answer is beside it, whole and as its digest says.
    let raw = fs::read(bench.dir("e2").join("steps/2/sbom/dpkg.txt")).unwrap();
    assert_eq!(raw, AFTER.as_bytes());
    assert_eq!(
        record["sources"][0]["output_sha256"],
        checker_support::sha256(&raw)
    );
    assert!(!bench.dir("e2").join("steps/2/stdout").exists());

    let diff = |params: Value| bench.client.call("evidence.sbom_diff", params);
    let answer = diff(json!({"base": "e1", "head": "e2"}));
    let found = result(&answer);
    assert_eq!(found["added"][0]["name"], "nftables");
    assert_eq!(found["removed"][0]["name"], "telnetd");
    assert_eq!(
        found["changed"],
        json!([{"name": "openssl", "from": "3.0.11-1", "to": "3.0.15-1", "arch": "arm64"}])
    );
    assert_eq!(found["same"], 1);
    assert_eq!(found["head"]["sha256"], record["sha256"]);

    // A bundle of it holds, with the inventory in it.
    let out = bench.place.path().join("bundle");
    result(
        &bench
            .client
            .call("evidence.export", json!({"id": "e2", "out": out})),
    );
    let report = sysemble_verify::check(&out, None);
    assert!(
        report.holds(),
        "{}",
        report.render(sysemble_verify::Lang::En)
    );
    assert_eq!(fs::read(out.join("evidence/sbom.cdx.json")).unwrap(), bytes);

    // The same system gives the same file, in another verdict.
    let again = bench.judge(&check("{}"));
    assert_eq!(again["reason"], "no_assert", "{again}");
    assert_eq!(
        fs::read(bench.dir("e3").join("sbom.cdx.json")).unwrap(),
        bytes
    );
    let same = diff(json!({"base": "e2", "head": "e3"}));
    assert_eq!(result(&same)["same"], 3);

    // What is not there, and what was changed, is said to be.
    let unknown = diff(json!({"base": "e2", "head": "e9"}));
    assert_eq!(error_code(&unknown), "SYSEMBLE_NOT_FOUND");
    let other = diff(json!({"base": "e2", "head": "e3", "target": "server"}));
    assert_eq!(error_code(&other), "SYSEMBLE_NOT_FOUND");
    assert!(error_message(&other).contains("it has: main"), "{other}");
    let file = bench.dir("e3").join("sbom.cdx.json");
    let _ = std::process::Command::new("chmod")
        .args(["u+w"])
        .arg(&file)
        .status();
    fs::write(
        &file,
        String::from_utf8(bytes)
            .unwrap()
            .replace("3.0.15", "3.0.16"),
    )
    .unwrap();
    let changed = diff(json!({"base": "e2", "head": "e3"}));
    assert_eq!(error_code(&changed), "SYSEMBLE_INTEGRITY", "{changed}");
}

#[test]
fn a_system_without_a_package_manager_leaves_no_inventory() {
    let bench = Bench::new("sbom-none");
    installed(&bench.driver, &[]);
    let judged = bench.judge(&check("{}"));
    let step = &judged["runs"][0]["steps"][1];
    assert_eq!(step["verdict"], "inconclusive");
    assert_eq!(step["reason"], "no_inventory");
    assert!(step.get("sbom").is_none(), "{step}");
    assert!(!bench.dir("e1").join("sbom.cdx.json").exists());
    let diff = bench
        .client
        .call("evidence.sbom_diff", json!({"base": "e1", "head": "e1"}));
    assert_eq!(error_code(&diff), "SYSEMBLE_NOT_FOUND");
    assert!(error_message(&diff).contains("no software inventory"));
}

#[test]
fn several_targets_and_several_executions_have_a_file_each() {
    let bench = Bench::new("sbom-several");
    for name in ["client", "server"] {
        fs::write(
            bench.fixture.repo.join(format!("{name}.yaml")),
            format!("apiVersion: sysemble.dev/target/v2\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\n{LOGIN}"),
        )
        .unwrap();
    }
    installed(&bench.driver.sibling("client"), &[("dpkg", BEFORE)]);
    installed(
        &bench.driver.sibling("server"),
        &[("rpm", "zlib\t(none)\t1.3-1\taarch64\n")],
    );
    let judged = bench.judge(
        "apiVersion: sysemble.dev/check/v2\nrepeat: 2\ntargets: {client: client.yaml, server: server.yaml}\nsteps:\n  - boot: {target: client}\n  - boot: {target: server}\n  - sbom: {target: client, expect: {present: [libc6]}}\n  - sbom: {target: server}\n",
    );
    assert_eq!(judged["verdict"], "pass", "{judged}");
    for run in 1..=2 {
        for (name, count) in [("client", 3), ("server", 1)] {
            let document = bench.json("e1", &format!("run-{run}/sbom.{name}.cdx.json"));
            assert_eq!(document["components"].as_array().unwrap().len(), count);
        }
        assert!(bench
            .dir("e1")
            .join(format!("steps/run-{run}/4/sbom/rpm.txt"))
            .is_file());
    }
    let diff = |params: Value| bench.client.call("evidence.sbom_diff", params);
    let which = diff(json!({"base": "e1", "head": "e1"}));
    assert_eq!(error_code(&which), "SYSEMBLE_INVALID_ARGUMENT", "{which}");
    assert!(error_message(&which).contains("client, server"), "{which}");
    let one = diff(json!({"base": "e1", "head": "e1", "target": "server"}));
    assert_eq!(result(&one)["base"]["file"], "run-1/sbom.server.cdx.json");
    assert_eq!(result(&one)["same"], 1);
}

#[test]
fn a_peer_target_is_asked_from_the_checker() {
    use checker_support::{Bench, PASSWORD};
    let bench = Bench::new("sbom-peer");
    // Longer than one answer of the checker may be.
    let long: String = (0..2_500)
        .map(|n| format!("package-{n}\t1.{n}-1\tarm64\tinstall ok installed\n"))
        .collect();
    for (command, stdout) in answers(Some(DEBIAN), &[("dpkg", &long)]) {
        bench.command(&command, 0, &stdout);
    }
    let judged = bench.judge("  - sbom: {expect: {present: [package-7], absent: [telnetd]}}\n");
    assert_eq!(judged.verdict(), "pass", "{}", judged.result);
    let record = &judged.steps[1]["sbom"];
    assert_eq!(record["via"], "checker");
    assert_eq!(record["components"], 2_500);
    let files = judged.files();
    assert_eq!(files["steps/2/sbom/dpkg.txt"], long.as_bytes());
    assert_eq!(
        record["sha256"],
        checker_support::sha256(&files["sbom.cdx.json"])
    );
    // Every question to the checker is on record, by the digest of its
    // command, which came with the checker and not over its console.
    let asked = bench.host.with(|state| state.requests.len());
    assert!(asked > 2, "{asked}");
    for number in 1..=asked {
        let transcript = judged.json(&format!("steps/2/sbom/checker-{number}.json"));
        assert_eq!(transcript["request"]["op"], "exec");
        assert_eq!(transcript["answer"]["exit_code"], 0);
    }
    assert!(!files.contains_key("steps/2/checker.json"));
    for (name, bytes) in &files {
        assert!(
            !String::from_utf8_lossy(bytes).contains(PASSWORD),
            "the password is in {name}"
        );
    }

    // The checker's own failure is not one of the system.
    bench
        .host
        .with(|state| state.trouble = sysemble_runtime::target::peer::checker::fake::Trouble::Dies);
    let broken = bench.judge("  - sbom: {expect: {present: [package-7]}}\n");
    let step = &broken.steps[1];
    assert_eq!(step["reason"], "tool_error", "{step}");
    assert!(step["detail"]
        .as_str()
        .unwrap()
        .starts_with("no inventory: the checker machine "));
    assert!(!broken.files().contains_key("sbom.cdx.json"));
}

#[test]
fn a_peer_target_without_a_way_in_is_refused_before_anything_starts() {
    let bench = checker_support::Bench::new("sbom-peer-closed");
    bench.write(
        "peer.yaml",
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\n",
    );
    bench.write("check.yaml", &checker_support::check_of("  - sbom: {}\n"));
    for method in ["verify.run", "check.run"] {
        let frame = bench
            .client
            .call(method, json!({"env": "dev", "file": "check.yaml"}));
        assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
        assert_eq!(frame["error"]["details"]["step"], 2, "{frame}");
    }
}
