//! A bisection whose check looks at the disk each commit builds
//! (docs/plan/AU-contract.md): with a stand-in workbench, verifier and
//! reader.

mod audit_support;
mod support;
mod val_support;

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use audit_support::{sha256, write_reader_image, EMULATED, SYSTEM};
use serde_json::{json, Value};
use support::*;
use sysemble_runtime::bisect::workbench::{
    source_below, BisectOf, Built, MakeWorkbench, WorkError, Workbench,
};
use sysemble_runtime::target::peer::fake::FakePeerHost;
use sysemble_runtime::target::peer::reader::fake::{finding, FakeReaderHost};
use sysemble_runtime::target::peer::reader::{self, image};
use sysemble_runtime::target::FakeTarget;

const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - audit: {system: system.yaml}\n";

/// The disk commit number `n` builds.
fn disk_of(number: usize) -> Vec<u8> {
    vec![number as u8; 1024]
}

/// Eight commits, each with a disk of its own. From the fifth on there is a
/// second root account, and the declaration of the sixth is not one.
struct Commits {
    of: BisectOf,
    all: Vec<String>,
    driver: Arc<FakeTarget>,
    reader: FakeReaderHost,
}

impl Commits {
    fn at(&self, commit: &str) -> Option<usize> {
        self.all.iter().position(|known| known == commit)
    }

    fn source(&self) -> PathBuf {
        self.of.shared_root.join(source_below(&self.of.job))
    }
}

impl Workbench for Commits {
    fn prepare(&self) -> Result<(), WorkError> {
        Ok(())
    }

    fn resolve(&self, rev: &str) -> Result<Option<String>, WorkError> {
        Ok(self.at(rev).map(|at| self.all[at].clone()))
    }

    fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool, WorkError> {
        Ok(self.at(ancestor) <= self.at(descendant))
    }

    fn first_parent_line(
        &self,
        good: &str,
        bad: &str,
        max: usize,
    ) -> Result<Vec<String>, WorkError> {
        let (good, bad) = (self.at(good).unwrap(), self.at(bad).unwrap());
        let line = self.all[good + 1..=bad].iter().rev();
        Ok(line.take(max).cloned().collect())
    }

    fn first_parent(&self, commit: &str) -> Result<Option<String>, WorkError> {
        let before = self.at(commit).and_then(|at| at.checked_sub(1));
        Ok(before.map(|at| self.all[at].clone()))
    }

    fn subject(&self, commit: &str) -> Result<String, WorkError> {
        Ok(format!("subject {}", self.at(commit).unwrap() + 1))
    }

    fn check_out(&self, commit: &str) -> Result<Result<(), String>, WorkError> {
        let number = self.at(commit).unwrap() + 1;
        let source = self.source();
        fs::create_dir_all(source.join("out")).unwrap();
        fs::write(source.join("out/disk.img"), disk_of(number)).unwrap();
        self.driver
            .set_work_file("/work/out/disk.img", &disk_of(number));
        fs::write(source.join("target.yaml"), EMULATED).unwrap();
        fs::write(source.join("check.yaml"), CHECK).unwrap();
        let declared = if number == 6 { "name: 6\n" } else { SYSTEM };
        fs::write(source.join("system.yaml"), declared).unwrap();
        self.reader.finds(move |report| {
            if number >= 5 {
                finding(report, "one-root-account", &[("toor", None)]);
            }
        });
        Ok(Ok(()))
    }

    fn build(
        &self,
        _command: &str,
        _commit: &str,
        _limit: Duration,
        _stop: &dyn Fn() -> bool,
    ) -> Result<Built, WorkError> {
        Ok(Built {
            exit: Some(0),
            ms: 0,
            tail: String::new(),
            timed_out: false,
            stopped: false,
        })
    }

    fn remove(&self) -> Result<(), WorkError> {
        let _ = fs::remove_dir_all(
            self.of
                .shared_root
                .join(".sysemble/bisect")
                .join(&self.of.job),
        );
        Ok(())
    }
}

struct Maker(Mutex<Vec<String>>, Arc<FakeTarget>, FakeReaderHost);

impl MakeWorkbench for Maker {
    fn make(&self, of: &BisectOf) -> Box<dyn Workbench> {
        Box::new(Commits {
            of: of.clone(),
            all: self.0.lock().unwrap().clone(),
            driver: Arc::clone(&self.1),
            reader: self.2.clone(),
        })
    }
}

struct Bench {
    _runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    client: Client,
    reader: FakeReaderHost,
    commits: Vec<String>,
}

impl Bench {
    fn new(tag: &str, max_memory_mb: u64) -> Self {
        let fixture = Fixture::new(tag);
        val_support::write_runtime_key(fixture.home.path());
        fs::create_dir_all(fixture.repo.join(".git")).unwrap();
        fs::create_dir_all(fixture.repo.join("out")).unwrap();
        for (name, bytes) in [
            ("out/disk.img", disk_of(8)),
            ("target.yaml", EMULATED.into()),
            ("check.yaml", CHECK.into()),
            ("system.yaml", SYSTEM.into()),
        ] {
            fs::write(fixture.repo.join(name), bytes).unwrap();
        }
        let commits: Vec<String> = (1..=8).map(|number| format!("{number:040x}")).collect();
        let driver = Arc::new(FakeTarget::new());
        let reader = FakeReaderHost::new(Arc::new(FakePeerHost::new()));
        let mut config = fixture
            .config()
            .with_peer_host(Arc::new(reader.clone()))
            .with_target_driver(driver.clone());
        let images = fixture.home.path().join("reader-image");
        write_reader_image(&images, 6, json!({}));
        config.reader.image_dir = Some(images);
        config.limits.max_memory_mb = max_memory_mb;
        config.bisect_workbench = Some(Arc::new(Maker(
            Mutex::new(commits.clone()),
            driver,
            reader.clone(),
        )));
        config.executor = val_support::ValExecutor::new("");
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let up = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(up["result"]["state"], "succeeded", "{up}");
        Self {
            _runtime: runtime,
            fixture,
            client,
            reader,
            commits,
        }
    }

    fn start(&self) -> Value {
        self.client.call(
            "bisect.run",
            json!({"env": "dev", "file": "check.yaml", "build": "make",
                "good": self.commits[0], "bad": self.commits[7]}),
        )
    }
}

#[test]
fn the_commit_that_put_it_on_the_disk_is_found() {
    let bench = Bench::new("audit-bisect", 100_000);
    let started = bench.start();
    let job = result(&started)["job"].as_str().unwrap().to_string();
    let done = result(&bench.client.wait_job(&job, 120)).clone();
    let found = &done["result"];
    assert_eq!(found["status"], "found", "{done}");
    assert_eq!(found["first_bad"], bench.commits[4], "{done}");
    // Each commit's own disk was looked at, and not that of the sixth: its
    // declaration is none, which is a skipped step and no end.
    let looked_at = bench.reader.with(|state| state.looked_at.clone());
    let disk = |number: usize| sha256(&disk_of(number));
    assert!(looked_at.contains(&disk(5)) && looked_at.contains(&disk(4)));
    assert!(!looked_at.contains(&disk(6)), "{done}");
    let steps = found["steps"].as_array().unwrap();
    let skipped: Vec<&Value> = steps
        .iter()
        .filter(|step| step["class"] == "skipped")
        .collect();
    assert_eq!(skipped.len(), 1, "{done}");
    assert_eq!(skipped[0]["commit"], bench.commits[5]);
    let tail = skipped[0]["build_output_tail"].as_str().unwrap();
    assert!(tail.contains("steps[0].audit.system: "), "{tail}");
    let left = fs::read_dir(bench.fixture.home.path().join("runners"))
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(left, 0);
}

/// The reader runs beside the verifier in every step: when the two could
/// never fit beside the workspace, that is said at once and not waited for.
#[test]
fn what_could_never_fit_is_refused_at_once() {
    let bench = Bench::new("audit-bisect-budget", 4096 + reader::MEMORY_MB);
    let started = bench.start();
    let job = result(&started)["job"].as_str().unwrap().to_string();
    let failed = result(&bench.client.wait_job(&job, 60)).clone();
    let error = &failed["error"];
    assert_eq!(error["code"], "SYSEMBLE_BUDGET_EXCEEDED", "{failed}");
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("with the machine that reads their disks"),
        "{message}"
    );
    assert!(bench.reader.with(|state| state.launched.is_empty()));
    fs::remove_dir_all(bench.fixture.home.path().join("reader-image")).unwrap();
    let refused = bench.start();
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_HOST_UNSUPPORTED",
        "{refused}"
    );
    assert!(error_message(&refused).contains(&image::KIND.reference()));
}
