//! Replays of verdicts on a workspace's own state (design 0034 §4, MC
//! contract section 1), through the socket. As in `claims_acceptance.rs` the
//! disks are text files; two homes are two machines.

mod state_support;
mod support;
mod val_support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde_json::{json, Value};
use state_support::StateExecutor;
use support::*;

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nbackend: workspace\nimage: checkpoint\narch: aarch64\nmemory_mb: 1024\n";
/// The disk says `firewall`, also after a power cut.
const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"grep -qx firewall $DISK\"}\n  - fault: {power_cut: {after_s: 0}}\n  - boot: {}\n  - assert: {exec: \"grep -qx firewall $DISK\"}\n";
const INVALID: &str = "SYSEMBLE_INVALID_ARGUMENT";
const INTEGRITY: &str = "SYSEMBLE_INTEGRITY";

struct Host {
    _runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    executor: Arc<StateExecutor>,
    client: Client,
    outside: TempHome,
}

impl Host {
    fn new(tag: &str) -> Self {
        Self::on(Fixture::new(tag))
    }

    fn on(fixture: Fixture) -> Self {
        val_support::write_runtime_key(fixture.home.path());
        let executor = Arc::new(StateExecutor::new());
        let mut config = fixture.config();
        config.executor = executor.clone();
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        Self {
            _runtime: runtime,
            fixture,
            executor,
            client,
            outside: TempHome::new("outside"),
        }
    }

    /// A workspace `dev` without a firewall, kept as the state it returns,
    /// and then with one.
    fn worked(tag: &str) -> (Self, String) {
        Self::worked_on(Fixture::new(tag))
    }

    fn worked_on(fixture: Fixture) -> (Self, String) {
        let host = Self::on(fixture);
        let up = host.client.up("dev", &host.fixture.repo, json!({}));
        assert_eq!(up["result"]["state"], "succeeded", "{up}");
        fs::create_dir_all(host.fixture.repo.join("tools")).unwrap();
        host.write("tools/word", "firewall\n");
        host.write("target.yaml", TARGET);
        host.write("check.yaml", CHECK);
        host.disk("nothing\n");
        let made = host.client.call("env.checkpoint", json!({"env": "dev"}));
        let base = result(&made)["checkpoint"].as_str().unwrap().to_string();
        host.disk("firewall\n");
        (host, base)
    }

    fn home(&self) -> &Path {
        self.fixture.home.path()
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.fixture.repo.join(name), text).unwrap();
    }

    fn disk(&self, text: &str) {
        fs::write(self.home().join("workspaces/dev/vm-disk.img"), text).unwrap();
    }

    fn job(&self, method: &str, params: Value) -> Value {
        let started = self.client.call(method, params);
        let job = result(&started)["job"]
            .as_str()
            .unwrap_or_else(|| panic!("no job in {started}"))
            .to_string();
        result(&self.client.wait_job(&job, 60)).clone()
    }

    fn done(&self, method: &str, params: Value) -> Value {
        let job = self.job(method, params);
        assert_eq!(job["state"], "succeeded", "{job}");
        job["result"].clone()
    }

    /// `verify.run`; the evidence's id.
    fn verified(&self) -> String {
        let run = self.job("verify.run", json!({"env": "dev", "file": "check.yaml"}));
        run["result"]["evidence"].as_str().unwrap().to_string()
    }

    fn manifest(&self, id: &str) -> Value {
        let got = self.client.call("evidence.get", json!({"id": id}));
        result(&got)["manifest"].clone()
    }

    /// The state `id` judged, as a file.
    fn state_of(&self, id: &str) -> PathBuf {
        let checkpoint = self.manifest(id)["origin"]["checkpoint"].clone();
        let out = self.outside.path().join(format!("state-{id}.tar"));
        self.done(
            "checkpoint.export",
            json!({"env": "dev", "checkpoint": checkpoint, "out": out}),
        );
        out
    }

    fn bundle(&self, id: &str) -> PathBuf {
        let dir = self.outside.path().join(format!("bundle-{id}"));
        let made = self
            .client
            .call("evidence.export", json!({"id": id, "out": dir}));
        assert!(made.get("error").is_none(), "{made}");
        dir
    }

    fn take(&self, file: &Path) -> String {
        let taken = self.done("checkpoint.import", json!({"file": file}));
        taken["state"]["id"].as_str().unwrap().to_string()
    }

    fn nothing_left(&self) {
        let runners = self.home().join("runners");
        assert!(wait_until(std::time::Duration::from_secs(5), || {
            fs::read_dir(&runners).map_or(true, |mut entries| entries.next().is_none())
        }));
    }
}

/// The check, and first a file copied to `place`: the machine's file system
/// is the test host's here.
fn check_with_copy(place: &Path) -> String {
    let copy = format!(
        "  - boot: {{}}\n  - copy: {{src: tools/word, to: \"{}\"}}\n",
        place.display()
    );
    CHECK.replacen("  - boot: {}\n", &copy, 1)
}

#[test]
fn a_verdict_on_a_workspaces_own_state_is_reproduced_on_another_machine() {
    let (from, _) = Host::worked("own-from");
    let place = from.outside.path().join("word");
    from.write("check.yaml", &check_with_copy(&place));
    let id = from.verified();
    assert_eq!(from.manifest(&id)["verdict"], "pass");
    let (file, bundle) = (from.state_of(&id), from.bundle(&id));
    fs::remove_file(&place).unwrap();

    let to = Host::new("own-to");
    let state = to.take(&file);
    let job = to.job("verify.replay", json!({"bundle": bundle, "state": state}));
    assert_eq!(job["exit_code"], 0, "{job}");
    let replay = &job["result"];
    assert_eq!(replay["outcome"], "reproduced", "{replay}");
    assert_eq!(replay["first_difference"], Value::Null);
    assert_eq!(replay["state"]["tied_by"], "state_digest", "{replay}");
    assert_eq!(replay["environment_differences"], json!([]), "{replay}");
    // What was copied in came from the archive.
    assert_eq!(fs::read_to_string(&place).unwrap(), "firewall\n");

    // The same sealed machine, one at a time, and nothing of it is left.
    let seen = to.executor.machines.lock().unwrap().clone();
    assert!(!seen.is_empty());
    for one in &seen {
        assert_eq!(one.running, 1);
        for given in ["--mode runner", "--no-repo", "--net-fd 3", "fd3=socket"] {
            assert!(one.args.contains(given), "{given}: {}", one.args);
        }
        for never in ["--display", "--repo ", "--extra-disk"] {
            assert!(!one.args.contains(never), "{never}: {}", one.args);
        }
    }
    to.nothing_left();

    // Evidence like any other, of no workspace.
    let manifest = to.manifest("e1");
    assert_eq!(manifest["workspace"], format!("replay:{state}"));
    assert_eq!(manifest["origin"]["checkpoint"], Value::Null);
    assert_eq!(manifest["environment"], "virtualized");
    assert_eq!(manifest["inputs"]["base_image"], "sysemble-vm:0.5.0");
    assert_eq!(
        manifest["machine"]["checkpoint_sha256"],
        sysemble_verify::sha256_hex(b"firewall\n")
    );
    let limits = manifest["limitations"].to_string();
    assert!(
        limits.contains(&format!("replay state `{state}`: workspace `dev`")),
        "{limits}"
    );
    let report = sysemble_verify::check(&to.bundle("e1"), None);
    assert!(report.holds(), "{report:?}");
    // The state is as it was, and can be replayed again and removed.
    let disk = to.home().join(format!("replay-states/{state}/disk.img"));
    assert_eq!(fs::read_to_string(&disk).unwrap(), "firewall\n");
    let again = to.done("verify.replay", json!({"bundle": bundle, "state": state}));
    assert_eq!(again["outcome"], "reproduced");
    result(&to.client.call("state.rm", json!({"state": state})));
}

#[test]
fn a_verdict_from_a_host_with_another_processor_is_told_from_one_that_differs() {
    let (from, _) = Host::worked("own-arm");
    let id = from.verified();
    let (file, bundle) = (from.state_of(&id), from.bundle(&id));
    let fixture = Fixture::new("own-amd");
    *fixture.arch.lock().unwrap() = sysemble_api::Arch::X86_64;
    let to = Host::on(fixture);
    let state = to.take(&file);
    let said = to
        .client
        .call("verify.replay", json!({"bundle": bundle, "state": state}));
    assert_eq!(error_code(&said), "SYSEMBLE_HOST_UNSUPPORTED", "{said}");
    let why = "given on a machine with aarch64, and this host runs only x86_64 ones";
    assert!(error_message(&said).contains(why), "{said}");
    assert!(to.executor.machines.lock().unwrap().is_empty());
    let listed = to.client.call("evidence.list", json!({}));
    assert_eq!(result(&listed)["evidence"], json!([]), "{listed}");
}

/// A host with `arch`, and its image for that.
fn host_with(tag: &str, arch: sysemble_api::Arch) -> Fixture {
    let fixture = Fixture::new(tag);
    if arch == sysemble_api::Arch::X86_64 {
        let manifest = fixture.image_root.join("0.5.0/sysemble-vm.json");
        let text = fs::read_to_string(&manifest).unwrap();
        fs::write(&manifest, text.replace("arm64", "amd64")).unwrap();
    }
    *fixture.arch.lock().unwrap() = arch;
    fixture
}

/// One definition for workspaces of either processor: what it leaves out is
/// in the evidence, and a replay goes by that.
#[test]
fn a_definition_without_an_architecture_fits_both_and_the_evidence_has_the_real_one() {
    use sysemble_api::Arch;
    let mut of_the_definition = Vec::new();
    for (arch, name, other) in [
        (Arch::Aarch64, "aarch64", Arch::X86_64),
        (Arch::X86_64, "x86_64", Arch::Aarch64),
    ] {
        let (from, _) = Host::worked_on(host_with("own-any", arch));
        from.write("target.yaml", &TARGET.replace("arch: aarch64\n", ""));
        let id = from.verified();
        let manifest = from.manifest(&id);
        assert_eq!(manifest["verdict"], "pass", "{manifest}");
        assert_eq!(manifest["machine"]["arch"], name, "{manifest}");
        of_the_definition.push(manifest["inputs"]["target_sha256"].clone());

        let (file, bundle) = (from.state_of(&id), from.bundle(&id));
        let kept = fs::read_to_string(bundle.join("evidence/target.yaml")).unwrap();
        assert!(!kept.contains("arch"), "{kept}");
        let report = fs::read_to_string(bundle.join("report.html")).unwrap();
        assert!(report.contains(name), "{report}");

        for (here, exit_code) in [(arch, Some(0)), (other, None)] {
            let to = Host::on(host_with("own-any-to", here));
            let state = to.take(&file);
            let asked = json!({"bundle": bundle, "state": state});
            if let Some(exit_code) = exit_code {
                let job = to.job("verify.replay", asked);
                assert_eq!(job["exit_code"], exit_code, "{job}");
                continue;
            }
            let said = to.client.call("verify.replay", asked);
            assert_eq!(error_code(&said), "SYSEMBLE_HOST_UNSUPPORTED", "{said}");
            let why = format!("given on a machine with {name}, and this host");
            assert!(error_message(&said).contains(&why), "{said}");
            assert!(to.executor.machines.lock().unwrap().is_empty());
        }
    }
    assert_eq!(of_the_definition[0], of_the_definition[1]);
}

#[test]
fn a_verdict_on_a_state_that_comes_out_otherwise_differs() {
    let (from, _) = Host::worked("own-differs-from");
    let mark = from.outside.path().join("mark");
    let command = format!("grep -qx firewall $DISK && [ ! -e {} ]", mark.display());
    from.write(
        "check.yaml",
        &CHECK.replacen("grep -qx firewall $DISK", &command, 1),
    );
    let id = from.verified();
    assert_eq!(from.manifest(&id)["verdict"], "pass");
    let (file, bundle) = (from.state_of(&id), from.bundle(&id));
    fs::write(&mark, "").unwrap();

    let to = Host::new("own-differs-to");
    let state = to.take(&file);
    let job = to.job("verify.replay", json!({"bundle": bundle, "state": state}));
    assert_eq!(job["exit_code"], 1, "{job}");
    let replay = &job["result"];
    assert_eq!(replay["outcome"], "differs", "{replay}");
    let difference = &replay["first_difference"];
    assert_eq!(difference["step"], 2, "{replay}");
    assert_eq!(difference["original"], "pass");
    assert_eq!(difference["replayed"], "fail");
    assert_eq!(difference["may_vary"], "command");
    to.nothing_left();
}

#[test]
fn each_side_of_a_comparison_is_replayed_on_its_own_state() {
    let (from, base) = Host::worked("own-pair-from");
    let pair = from.done(
        "verify.compare",
        json!({"env": "dev", "check": "check.yaml", "base": base}),
    );
    assert_eq!(pair["effect"], "caused", "{pair}");
    let side = |which: &str| {
        let id = pair[which]["evidence"].as_str().unwrap();
        (from.state_of(id), from.bundle(id))
    };
    let (before, after) = (side("base"), side("head"));

    let to = Host::new("own-pair-to");
    let (state_before, state_after) = (to.take(&before.0), to.take(&after.0));
    for (bundle, state, verdict) in [
        (&before.1, &state_before, "fail"),
        (&after.1, &state_after, "pass"),
    ] {
        let replay = to.done("verify.replay", json!({"bundle": bundle, "state": state}));
        assert_eq!(replay["outcome"], "reproduced", "{replay}");
        assert_eq!(replay["verdict"], verdict, "{replay}");
        assert_eq!(replay["original"]["verdict"], verdict);
    }
    // The two crossed over: refused before anything runs.
    let ran = to.executor.machines.lock().unwrap().len();
    for (bundle, state) in [(&before.1, &state_after), (&after.1, &state_before)] {
        let said = to
            .client
            .call("verify.replay", json!({"bundle": bundle, "state": state}));
        assert_eq!(error_code(&said), INTEGRITY, "{said}");
    }
    assert_eq!(to.executor.machines.lock().unwrap().len(), ran);
}

#[test]
fn a_verdict_with_a_planted_defect_is_not_replayed_without_it() {
    let (from, _) = Host::worked("own-probe-from");
    from.write(
        "defect.sh",
        "#!/bin/sh\n# defect: planted\n# breaks: the firewall is gone\necho nothing > \"$DISK\"\n",
    );
    let probe = from.done(
        "verify.probe",
        json!({"env": "dev", "check": "check.yaml", "defect": "defect.sh"}),
    );
    assert_eq!(probe["sensitive"], true, "{probe}");
    let control = probe["control"]["evidence"].as_str().unwrap();
    let with = probe["evidence"].as_str().unwrap();
    let to = Host::new("own-probe-to");
    let state = to.take(&from.state_of(control));
    let said = to.client.call(
        "verify.replay",
        json!({"bundle": from.bundle(with), "state": state}),
    );
    assert_eq!(error_code(&said), INVALID, "{said}");
    assert!(error_message(&said).contains("defect"), "{said}");
    let replay = to.done(
        "verify.replay",
        json!({"bundle": from.bundle(control), "state": state}),
    );
    assert_eq!(replay["outcome"], "reproduced", "{replay}");
}

/// `bundle` as a runtime from before the digest was recorded would have
/// written it, its chain and its manifest in order.
fn older(bundle: &Path) {
    let read = |name: &str| -> Value {
        serde_json::from_slice(&fs::read(bundle.join(name)).unwrap()).unwrap()
    };
    let write =
        |name: &str, value: &Value| fs::write(bundle.join(name), value.to_string()).unwrap();
    let without = |mut value: Value| {
        let machine = value["machine"].as_object_mut().unwrap();
        assert!(machine.remove("checkpoint_sha256").unwrap().is_string());
        value
    };
    write(
        "evidence/manifest.json",
        &without(read("evidence/manifest.json")),
    );
    let listed = |below: &Path| -> BTreeMap<String, String> {
        sysemble_verify::files_below(below)
            .unwrap()
            .into_iter()
            .map(|name| {
                let digest = sysemble_verify::sha256_hex(&fs::read(below.join(&name)).unwrap());
                (name, digest)
            })
            .collect()
    };
    let evidence = sysemble_verify::listing(&listed(&bundle.join("evidence")));
    let digest = json!(sysemble_verify::sha256_hex(evidence.as_bytes()));
    let history = fs::read_to_string(bundle.join("history.jsonl")).unwrap();
    let (before, last) = history.trim_end().rsplit_once('\n').unwrap();
    let mut row: BTreeMap<String, Value> = serde_json::from_str(last).unwrap();
    row.remove("hash");
    row.insert("params_sha256".to_string(), digest.clone());
    let hash = json!(sysemble_verify::row_hash(&row));
    row.insert("hash".to_string(), hash.clone());
    let last = serde_json::to_string(&row).unwrap();
    fs::write(bundle.join("history.jsonl"), format!("{before}\n{last}\n")).unwrap();
    let mut verdict = without(read("verdict.json"));
    verdict["registered"]["digest"] = digest;
    verdict["registered"]["hash"] = hash;
    write("verdict.json", &verdict);
    fs::remove_file(bundle.join("MANIFEST.sha256")).unwrap();
    let manifest = sysemble_verify::listing(&listed(bundle));
    fs::write(bundle.join("MANIFEST.sha256"), manifest).unwrap();
}

#[test]
fn the_digest_of_the_disk_ties_a_bundle_to_its_state_and_names_do_where_there_is_none() {
    // Two machines whose workspace and checkpoint are called the same.
    let one = |tag: &str, disk: &str| {
        let (host, _) = Host::worked(tag);
        host.disk(disk);
        let id = host.verified();
        (host.state_of(&id), host.bundle(&id), host, id)
    };
    let (_, bundle, first, id) = one("own-digest-one", "firewall\n");
    let (other_state, _, second, other_id) = one("own-digest-two", "firewall\nand more\n");
    let origin = |host: &Host, id: &str| host.manifest(id)["origin"].clone();
    assert_eq!(origin(&first, &id), origin(&second, &other_id));

    // It is in the evidence, in the bundle, and in what a reviewer reads.
    let sha256 = sysemble_verify::sha256_hex(b"firewall\n");
    let manifest = first.manifest(&id);
    assert_eq!(manifest["machine"]["checkpoint_sha256"], json!(sha256));
    let verdict: Value =
        serde_json::from_slice(&fs::read(bundle.join("verdict.json")).unwrap()).unwrap();
    assert_eq!(verdict["machine"]["checkpoint_sha256"], json!(sha256));
    let report = sysemble_verify::check(&bundle, None);
    assert!(report.holds(), "{report:?}");
    assert!(report.render(sysemble_verify::Lang::En).contains(&sha256));
    let page = fs::read_to_string(bundle.join("report.html")).unwrap();
    assert!(page.contains(&sha256));
    assert!(!page.contains("without a network card"), "{page}");

    let to = Host::new("own-digest-to");
    let state = to.take(&other_state);
    let params = json!({"bundle": bundle, "state": state});
    let said = to.client.call("verify.replay", params.clone());
    assert_eq!(error_code(&said), INTEGRITY, "{said}");
    assert!(error_message(&said).contains(&sha256), "{said}");

    // Without the digest only the names can be compared, and it is said.
    older(&bundle);
    let report = sysemble_verify::check(&bundle, None);
    assert!(report.holds(), "{report:?}");
    let replay = to.done("verify.replay", params);
    assert_eq!(replay["state"]["tied_by"], "names", "{replay}");
    assert_eq!(replay["outcome"], "reproduced");
}

#[test]
fn a_state_whose_disk_is_no_longer_what_was_imported_leaves_no_evidence() {
    let (from, _) = Host::worked("own-altered-from");
    let id = from.verified();
    let to = Host::new("own-altered-to");
    let state = to.take(&from.state_of(&id));
    let disk = to.home().join(format!("replay-states/{state}/disk.img"));
    fs::remove_file(&disk).unwrap();
    fs::write(&disk, "firewall\nand a way in\n").unwrap();
    let job = to.job(
        "verify.replay",
        json!({"bundle": from.bundle(&id), "state": state}),
    );
    assert_eq!(job["error"]["code"], INTEGRITY, "{job}");
    let listed = to.client.call("evidence.list", json!({}));
    assert_eq!(result(&listed)["evidence"], json!([]), "{listed}");
    to.nothing_left();
}

#[test]
fn a_replays_evidence_is_exported_signed_and_verified_like_any_other() {
    let keys = TempHome::new("own-sign-keys");
    let key = keys.path().join("mine");
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "lab@example.invalid"])
        .arg("-f")
        .arg(&key)
        .output();
    let Ok(made) = made else {
        eprintln!("skipped: ssh-keygen is not installed here");
        return;
    };
    assert!(made.status.success(), "{made:?}");
    let (from, _) = Host::worked("own-sign-from");
    let id = from.verified();
    let to = Host::new("own-sign-to");
    let state = to.take(&from.state_of(&id));
    let replay = to.done(
        "verify.replay",
        json!({"bundle": from.bundle(&id), "state": state}),
    );
    let own = replay["evidence"].as_str().unwrap();
    let verified = to.client.call("evidence.verify", json!({}));
    assert_eq!(result(&verified)["checked"], json!([own]), "{verified}");

    let dir = to.bundle(own);
    let asked = to.client.call(
        "evidence.sign",
        json!({"dir": dir, "key": key.with_extension("pub")}),
    );
    assert_eq!(error_code(&asked), "SYSEMBLE_APPROVAL_REQUIRED", "{asked}");
    let job = asked["error"]["details"]["job"].as_str().unwrap();
    let decided = to.client.call_as(
        "approval.decide",
        json!({"job": job, "decision": "approve", "auth": "device_owner"}),
        "user",
    );
    assert!(decided.get("error").is_none(), "{decided}");
    let signed = result(&to.client.wait_job(job, 30)).clone();
    assert_eq!(signed["state"], "succeeded", "{signed}");
    let report = sysemble_verify::check(&dir, Some(&dir.join("SIGNERS")));
    assert!(report.holds(), "{report:?}");
    let verdict: Value =
        serde_json::from_slice(&fs::read(dir.join("verdict.json")).unwrap()).unwrap();
    assert_eq!(verdict["machine"]["workspace"], format!("replay:{state}"));

    // It says which disk it was on, so it can itself be replayed.
    let again = to.done("verify.replay", json!({"bundle": dir, "state": state}));
    assert_eq!(again["outcome"], "reproduced", "{again}");
    assert_eq!(again["state"]["tied_by"], "state_digest");
    assert_eq!(again["original"]["signature"]["signed"], true);
}

#[test]
fn a_replay_that_differs_is_not_the_last_failed_verdict_and_states_are_only_reported() {
    let (host, _) = Host::worked("own-news");
    let mark = host.outside.path().join("mark");
    host.write(
        "check.yaml",
        &CHECK.replace(
            "grep -qx firewall $DISK",
            &format!("[ ! -e {} ]", mark.display()),
        ),
    );
    let id = host.verified();
    let (file, bundle) = (host.state_of(&id), host.bundle(&id));
    let checks = |host: &Host| -> Vec<Value> {
        let said = host.client.call("doctor", json!({}));
        let checks = result(&said)["checks"].as_array().unwrap().clone();
        checks
            .into_iter()
            .filter(|check| check["name"] == "runtime-replay-states")
            .collect()
    };
    assert_eq!(checks(&host), Vec::<Value>::new());
    let state = host.take(&file);
    fs::write(&mark, "").unwrap();
    let job = host.job("verify.replay", json!({"bundle": bundle, "state": state}));
    assert_eq!(job["result"]["outcome"], "differs", "{job}");
    let replayed = job["result"]["evidence"].as_str().unwrap().to_string();
    let summary = |host: &Host| {
        let said = host.client.call("summary", json!({}));
        result(&said).to_string()
    };
    let said = summary(&host);
    assert!(!said.contains(&format!("replay:{state}")), "{said}");
    // A verdict of the workspace that fails still is news.
    let failed = host.verified();
    assert_ne!(failed, replayed);
    assert!(summary(&host).contains(&failed), "{}", summary(&host));

    // Reported by `doctor` and `gc`, with how to remove it, and not removed.
    let doctor = checks(&host);
    assert_eq!(doctor[0]["ok"], true, "{doctor:?}");
    assert!(doctor[0]["detail"].as_str().unwrap().contains(&state));
    std::env::set_var(
        "SYSEMBLE_TEST_SSH_SOCKET_ROOT",
        host.outside.path().join("sockets"),
    );
    let gc = host.client.call("gc", json!({"dry_run": false}));
    let skipped = result(&gc)["skipped"].as_array().unwrap();
    let reason = |id: &str| {
        let one = skipped.iter().find(|one| one["id"] == id);
        one.unwrap_or_else(|| panic!("no {id} in {gc}"))["reason"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert!(reason(&state).contains(&format!("sysemble state rm {state}")));
    assert!(reason("replays").contains('1'));
    assert!(host
        .home()
        .join(format!("replay-states/{state}/disk.img"))
        .is_file());
    assert!(host
        .home()
        .join(format!("replays/{replayed}.json"))
        .is_file());
}
