//! A look at the disk of a workspace's own state (docs/plan/AU-contract.md,
//! item 1), alone, before and after the work, beside a planted defect, and
//! repeated on another machine. As in `claims_acceptance.rs` the disks are
//! text files, and the reader is a stand-in.

mod audit_support;
mod state_support;
mod support;
mod val_support;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use audit_support::{sha256, write_reader_image, SYSTEM};
use serde_json::{json, Value};
use state_support::StateExecutor;
use support::*;
use sysemble_audit::report::Report;
use sysemble_runtime::target::peer::fake::FakePeerHost;
use sysemble_runtime::target::peer::reader::fake::{finding, FakeReaderHost, Trouble};
use sysemble_runtime::target::peer::reader::image;

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nbackend: workspace\nimage: checkpoint\narch: aarch64\nmemory_mb: 1024\n";
/// The disk is looked at, and its machine is started and asked.
const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - audit: {system: system.yaml}\n  - boot: {}\n  - assert: {exec: \"grep -qx work $DISK\"}\n";
const BEFORE: &str = "nothing\n";
const AFTER: &str = "work\n";

struct Host {
    _runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    reader: FakeReaderHost,
    client: Client,
    outside: TempHome,
}

impl Host {
    /// A machine whose reader's image is made of `fill`.
    fn new(tag: &str, fill: u8) -> Self {
        let fixture = Fixture::new(tag);
        val_support::write_runtime_key(fixture.home.path());
        let reader = FakeReaderHost::new(Arc::new(FakePeerHost::new()));
        let images = fixture.home.path().join("reader-image");
        write_reader_image(&images, fill, json!({}));
        let mut config = fixture.config().with_peer_host(Arc::new(reader.clone()));
        config.executor = Arc::new(StateExecutor::new());
        config.reader.image_dir = Some(images);
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        Self {
            _runtime: runtime,
            fixture,
            reader,
            client,
            outside: TempHome::new("outside"),
        }
    }

    /// A workspace `dev`, kept as `BEFORE`; then the work. The state before
    /// it.
    fn worked(tag: &str) -> (Self, String) {
        let host = Self::new(tag, 6);
        let up = host.client.up("dev", &host.fixture.repo, json!({}));
        assert_eq!(up["result"]["state"], "succeeded", "{up}");
        host.write("target.yaml", TARGET);
        host.write("system.yaml", SYSTEM);
        host.write("check.yaml", CHECK);
        host.disk(BEFORE);
        let made = host.client.call("env.checkpoint", json!({"env": "dev"}));
        let base = result(&made)["checkpoint"].as_str().unwrap().to_string();
        host.disk(AFTER);
        (host, base)
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.fixture.repo.join(name), text).unwrap();
    }

    fn disk(&self, text: &str) {
        let disk = self.fixture.home.path().join("workspaces/dev/vm-disk.img");
        fs::write(disk, text).unwrap();
    }

    fn job(&self, method: &str, params: Value) -> Value {
        let started = self.client.call(method, params);
        let job = result(&started)["job"].as_str().unwrap().to_string();
        let done = result(&self.client.wait_job(&job, 60)).clone();
        let runners = self.fixture.home.path().join("runners");
        let left: Vec<_> = fs::read_dir(runners)
            .map(|entries| entries.flatten().collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "{method}: {left:?}");
        done
    }

    fn verified(&self) -> Value {
        self.job("verify.run", json!({"env": "dev", "file": "check.yaml"}))["result"].clone()
    }

    fn manifest(&self, id: &Value) -> Value {
        let got = self.client.call("evidence.get", json!({"id": id}));
        result(&got)["manifest"].clone()
    }

    fn evidence_dir(&self, id: &Value) -> PathBuf {
        let home = self.fixture.home.path();
        home.join("evidence").join(id.as_str().unwrap())
    }

    fn looked_at(&self) -> Vec<String> {
        self.reader.with(|state| state.looked_at.clone())
    }
}

#[test]
fn the_disk_of_the_state_that_is_judged_is_looked_at() {
    let (host, _) = Host::worked("audit-state");
    host.reader.finds(|report| {
        finding(report, "every-owner-exists", &[("/srv", None)]);
    });
    let judged = host.verified();
    assert_eq!(judged["verdict"], "pass", "{judged}");
    assert_eq!(host.looked_at(), [sha256(AFTER.as_bytes())]);
    let manifest = host.manifest(&judged["evidence"]);
    let record = &manifest["runs"][0]["steps"][0]["audit"];
    assert_eq!(record["file"], "audit.json", "{manifest}");
    assert_eq!(record["declared"], "Fieldbox 0.3");
    let dir = host.evidence_dir(&judged["evidence"]);
    let bytes = fs::read(dir.join("audit.json")).unwrap();
    assert_eq!(record["sha256"], json!(sha256(&bytes)));
    let report: Report = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(report.system.declared.as_deref(), Some("Fieldbox 0.3"));
    assert!(dir.join("steps/1/audit/console.log").is_file());
    let inputs = manifest["inputs"]["files"].as_array().unwrap();
    assert!(
        inputs
            .iter()
            .any(|input| input["role"] == "system" && input["path"] == "system.yaml"),
        "{inputs:?}"
    );
    let verified = host.client.call("evidence.verify", json!({}));
    assert!(verified.get("error").is_none(), "{verified}");

    // A reader that breaks says nothing of the state, which is asked itself.
    host.reader.with(|state| state.trouble = Trouble::Dies);
    let judged = host.verified();
    assert_eq!(judged["reason"], "not_read", "{judged}");
    assert_eq!(judged["runs"][0]["steps"][2]["verdict"], "pass");

    // What cannot be used is refused before there is a job.
    host.write(
        "system.yaml",
        "apiVersion: sysemble.dev/system/v1\nname: \"\"\n",
    );
    let refused = host
        .client
        .call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
    assert!(error_message(&refused).starts_with("steps[0].audit.system: "));
}

/// `verify.compare`: each side's own disk, by the same declaration.
#[test]
fn the_disks_before_and_after_the_work_are_looked_at() {
    let (host, base) = Host::worked("audit-compare");
    host.write(
        "only.yaml",
        "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - audit: {system: system.yaml}\n",
    );
    let compared = host.job(
        "verify.compare",
        json!({"env": "dev", "check": "only.yaml", "base": base}),
    );
    let pair = &compared["result"];
    assert_eq!(pair["base"]["result"], "pass", "{compared}");
    assert_eq!(pair["head"]["result"], "pass", "{compared}");
    assert_eq!(pair["effect"], "already_true");
    let mut seen = host.looked_at();
    seen.sort();
    let mut both = [BEFORE, AFTER].map(|text| sha256(text.as_bytes()));
    both.sort();
    assert_eq!(seen, both);
    // The rules are in the reader's image, and that may be another one by
    // now: an earlier verdict on the state before the work is not taken.
    let again = host.job(
        "verify.compare",
        json!({"env": "dev", "check": "only.yaml", "base": base}),
    );
    let before = &again["result"]["base"];
    assert!(before.get("judged_at").is_none(), "{again}");
    assert_ne!(before["evidence"], pair["base"]["evidence"]);
}

/// `verify.probe` plants its defect in the machine that is running, so a
/// look at the disk as it was handed in has nothing to do with it: it is the
/// same with and without, and the other steps decide.
#[test]
fn a_planted_defect_is_not_on_the_disk_that_was_handed_in() {
    let (host, _) = Host::worked("audit-probe");
    host.write(
        "defect.sh",
        "#!/bin/sh\n# defect: planted\n# breaks: what the check is about\necho nothing >\"$DISK\"\n",
    );
    let probed = host.job(
        "verify.probe",
        json!({"env": "dev", "check": "check.yaml", "defect": "defect.sh"}),
    );
    let found = &probed["result"];
    assert_eq!(found["sensitive"], true, "{probed}");
    assert_eq!(
        host.looked_at(),
        [sha256(AFTER.as_bytes()), sha256(AFTER.as_bytes())]
    );
    for side in [&found["control"]["evidence"], &found["evidence"]] {
        let manifest = host.manifest(side);
        let steps = manifest["runs"][0]["steps"].as_array().unwrap().clone();
        let look = steps.iter().find(|step| step["kind"] == "audit").unwrap();
        assert_eq!(look["verdict"], "pass", "{side}: {look}");
    }

    // A check that starts nothing has no machine to make one in.
    host.write(
        "only.yaml",
        "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - audit: {}\n",
    );
    let refused = host.client.call(
        "verify.probe",
        json!({"env": "dev", "check": "only.yaml", "defect": "defect.sh"}),
    );
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
    assert!(error_message(&refused).contains("starts no machine"));
}

/// What of a verdict goes to another machine: the state it was made on and
/// its evidence.
struct Carried {
    state: PathBuf,
    bundle: PathBuf,
}

impl Carried {
    fn of(from: &Host, id: &Value) -> Self {
        let checkpoint = from.manifest(id)["origin"]["checkpoint"].clone();
        let state = from.outside.path().join("state.tar");
        let exported = from.job(
            "checkpoint.export",
            json!({"env": "dev", "checkpoint": checkpoint, "out": state}),
        );
        assert_eq!(exported["state"], "succeeded", "{exported}");
        let bundle = from.outside.path().join("bundle");
        let made = from
            .client
            .call("evidence.export", json!({"id": id, "out": bundle}));
        assert!(made.get("error").is_none(), "{made}");
        Self { state, bundle }
    }

    /// `verify.replay` of it on `to`: the answer of the method.
    fn started_on(&self, to: &Host) -> Value {
        let taken = to.job("checkpoint.import", json!({"file": self.state}));
        let state = taken["result"]["state"]["id"].clone();
        to.client.call(
            "verify.replay",
            json!({"bundle": self.bundle, "state": state}),
        )
    }

    /// What the replay came to.
    fn replayed_on(&self, to: &Host) -> Value {
        let started = self.started_on(to);
        let job = result(&started)["job"].as_str().unwrap().to_string();
        result(&to.client.wait_job(&job, 60))["result"].clone()
    }
}

/// On another machine: with the same reader the same comes out, and another
/// reader is not the machine the verdict was made with.
#[test]
fn a_verdict_is_repeated_with_the_same_reader_only() {
    let (from, _) = Host::worked("audit-replay-from");
    let judged = from.verified();
    assert_eq!(judged["verdict"], "pass", "{judged}");
    let carried = Carried::of(&from, &judged["evidence"]);

    let same = Host::new("audit-replay-same", 6);
    let done = carried.replayed_on(&same);
    assert_eq!(done["outcome"], "reproduced", "{done}");
    assert_eq!(same.looked_at(), [sha256(AFTER.as_bytes())]);

    // The disk is the same, and is said to have something wrong with it.
    let other = Host::new("audit-replay-differs", 6);
    other.reader.finds(|report| {
        finding(report, "one-root-account", &[("toor", None)]);
    });
    let done = carried.replayed_on(&other);
    assert_eq!(done["outcome"], "differs", "{done}");
    assert_eq!(done["first_difference"]["step"], 1, "{done}");

    // Another image: refused, with how the right one can be brought.
    let newer = Host::new("audit-replay-newer", 9);
    let refused = carried.started_on(&newer);
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_HOST_UNSUPPORTED",
        "{refused}"
    );
    assert!(error_message(&refused).contains("reader"), "{refused}");
    assert_eq!(newer.looked_at(), Vec::<String>::new());

    // It is carried like the checker's.
    let reference = image::KIND.reference();
    let packed = from.outside.path().join("reader.tar");
    let exported = from.job("image.export", json!({"image": reference, "out": packed}));
    assert_eq!(exported["state"], "succeeded", "{exported}");
    fs::remove_dir_all(newer.fixture.home.path().join("reader-image")).unwrap();
    let absent = newer.client.call("doctor", json!({}));
    let said = "the reader's image sysemble-reader:";
    assert!(absent.to_string().contains(said), "{absent}");
    let taken = newer.job("image.import", json!({"file": packed}));
    assert_eq!(taken["result"]["kind"], "reader", "{taken}");
    assert_eq!(taken["result"]["image"], json!(reference));
    let present = newer.client.call("doctor", json!({})).to_string();
    assert!(
        !present.contains(said) && present.contains(&reference),
        "{present}"
    );
    let done = carried.replayed_on(&newer);
    assert_eq!(done["outcome"], "reproduced", "{done}");
}

/// The same for a verdict on an image: the disk that was judged travels with
/// the state, and is the one that is looked at again.
#[test]
fn a_look_at_an_image_is_repeated_on_the_disk_that_travelled() {
    let (from, _) = Host::worked("audit-replay-image");
    let repo = &from.fixture.repo;
    fs::create_dir_all(repo.join("out")).unwrap();
    fs::write(repo.join("out/disk.img"), audit_support::DISK).unwrap();
    from.write("target.yaml", audit_support::PEER);
    from.write(
        "check.yaml",
        "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - audit: {system: system.yaml}\n",
    );
    let judged = from.verified();
    assert_eq!(judged["verdict"], "pass", "{judged}");
    let carried = Carried::of(&from, &judged["evidence"]);
    let to = Host::new("audit-replay-image-to", 6);
    let done = carried.replayed_on(&to);
    assert_eq!(done["outcome"], "reproduced", "{done}");
    assert_eq!(to.looked_at(), [sha256(audit_support::DISK)]);
    let job = to.reader.with(|state| state.jobs[0].clone());
    assert_eq!(job.system.unwrap().name, "Fieldbox");
}
