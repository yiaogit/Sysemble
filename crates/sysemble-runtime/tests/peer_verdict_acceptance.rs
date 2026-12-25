//! `verify.run` on a peer target: the virtualized verdict, its machine and
//! its evidence (MP2 contract items 7-13).

mod support;
mod val_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::gc::{self, GcOptions};
use sysemble_runtime::supervisor::{BudgetLimits, SupervisorConfig};
use sysemble_runtime::target::peer::fake::FakePeerHost;
use sysemble_runtime::target::FakeTarget;

const IMAGE: &[u8] = &[7u8; 8192];
const SERIAL: &[u8] =
    b"BdsDxe: loading Boot0001\n[    0.000000] Linux version 6.1.0\nhost login: \n";

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\naccess:\n  ssh:\n    user: root\n    key: missing-key\n";

const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: peer.yaml\nsteps:\n  - boot: {}\n  - assert: {serial: \"host login:\"}\n";

struct Bench {
    runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    host: FakePeerHost,
}

impl Bench {
    fn new(tag: &str) -> (Bench, Client) {
        Bench::with(tag, |_| {})
    }

    fn with(tag: &str, change: impl FnOnce(&mut SupervisorConfig)) -> (Bench, Client) {
        Bench::on(Fixture::new(tag), change)
    }

    fn on(fixture: Fixture, change: impl FnOnce(&mut SupervisorConfig)) -> (Bench, Client) {
        let host = FakePeerHost::new();
        host.with(|state| state.serial_on_start = SERIAL.to_vec());
        let driver = Arc::new(FakeTarget::new());
        let mut config = fixture
            .config()
            .with_peer_host(Arc::new(host.clone()))
            .with_target_driver(driver.clone());
        change(&mut config);
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let waited = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::create_dir_all(fixture.repo.join("out")).unwrap();
        fs::write(fixture.repo.join("out/disk.img"), IMAGE).unwrap();
        fs::write(fixture.repo.join("peer.yaml"), TARGET).unwrap();
        fs::write(fixture.repo.join("check.yaml"), CHECK).unwrap();
        (
            Bench {
                fixture,
                runtime,
                host,
            },
            client,
        )
    }

    fn supervisor(&self) -> Arc<sysemble_runtime::supervisor::Supervisor> {
        self.runtime
            .runtime()
            .supervisor()
            .expect("the runtime has a supervisor")
            .clone()
    }

    fn runners(&self) -> Vec<String> {
        fs::read_dir(self.fixture.home.path().join("runners"))
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn wait_until(timeout: Duration, mut look: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if look() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    look()
}

fn runner_dirs(home: &Path) -> Vec<PathBuf> {
    fs::read_dir(home.join("runners"))
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

/// Said before anything starts: nothing there would read what the step waits
/// for, and the target is not to be blamed for that.
#[cfg(target_os = "linux")]
#[test]
fn waiting_for_text_on_the_screen_is_refused_where_nothing_reads_it() {
    let (bench, client) = Bench::new("peer-no-reading");
    let check = "apiVersion: sysemble.dev/check/v1\ntarget: peer.yaml\nsteps:\n  - boot: {}\n  - wait: {text: \"host login:\"}\n";
    fs::write(bench.fixture.repo.join("check.yaml"), check).unwrap();
    for method in ["check.run", "verify.run"] {
        let said = client.call(method, json!({"env": "dev", "file": "check.yaml"}));
        assert_eq!(error_code(&said), "SYSEMBLE_INVALID_ARGUMENT", "{said}");
        assert!(
            error_message(&said).contains("没有识别画面文字的程序"),
            "{said}"
        );
        let details = json!({
            "backend": "peer", "method": method, "available": "later", "package": null, "step": 2,
        });
        assert_eq!(said["error"]["details"], details, "{said}");
        assert!(said["error"]["next"]
            .as_str()
            .unwrap()
            .contains("`wait serial`"));
    }
    assert!(bench.host.with(|state| state.launched.is_empty()));
    assert!(evidence_dirs(bench.fixture.home.path()).is_empty());
}

/// The host's own processor or none: told by every way to a peer target, in
/// the same words, before there is a job or a machine.
#[test]
fn a_peer_target_for_another_processor_is_refused_by_every_way_to_one() {
    use sysemble_api::Arch;
    for (here, other) in [(Arch::Aarch64, Arch::X86_64), (Arch::X86_64, Arch::Aarch64)] {
        let (bench, client) = Bench::on(Fixture::of("peer-arch", here), |config| {
            config.baselines = Some(config.home.join("app-baselines"));
        });
        fs::create_dir_all(bench.fixture.repo.join(".git")).unwrap();
        let baseline = bench.fixture.home.path().join("app-baselines/mini");
        fs::create_dir_all(baseline.join("checks")).unwrap();
        for (file, text) in [
            ("baseline.yaml", "apiVersion: sysemble.dev/baseline/v1\nname: mini\ndescription: a test baseline\nchecks: [one]\n"),
            ("checks/one.yaml", "apiVersion: sysemble.dev/check/v2\ntargets: [main]\nsteps:\n  - boot: {}\n"),
        ] {
            fs::write(baseline.join(file), text).unwrap();
        }
        let write = |arch: Arch| {
            let text = TARGET.replace("aarch64", arch.as_str());
            fs::write(bench.fixture.repo.join("peer.yaml"), text).unwrap();
        };
        write(other);
        let jobs = client.call("job.list", json!({}))["result"].clone();
        let check = json!({"env": "dev", "file": "check.yaml"});
        let with_a_baseline = json!({"env": "dev", "file": "check.yaml", "baseline": "mini"});
        let compared = json!({"env": "dev", "check": "check.yaml", "base": "c1"});
        let probed = json!({"env": "dev", "check": "check.yaml"});
        let bisected = json!({
            "env": "dev", "file": "check.yaml", "good": "a", "bad": "b", "build": "true",
        });
        for (method, params) in [
            ("target.up", json!({"env": "dev", "file": "peer.yaml"})),
            ("check.run", check.clone()),
            ("verify.run", check),
            ("verify.run", with_a_baseline),
            ("verify.compare", compared),
            ("verify.probe", probed),
            ("bisect.run", bisected),
        ] {
            let said = client.call(method, params);
            assert_eq!(
                error_code(&said),
                "SYSEMBLE_INVALID_ARGUMENT",
                "{method}: {said}"
            );
            let why = format!(
                "arch: a `backend: peer` target runs on the host's own processor, so it must be `{0}`; write `arch: {0}`, or leave out `backend` to emulate it",
                here.as_str()
            );
            assert!(error_message(&said).contains(&why), "{method}: {said}");
        }
        assert!(bench.host.with(|state| state.launched.is_empty()));
        assert_eq!(client.call("job.list", json!({}))["result"], jobs);
        assert!(evidence_dirs(bench.fixture.home.path()).is_empty());

        // For this one it is judged, and the evidence says which it was.
        write(here);
        let job = start_verify(&client);
        let record = client.wait_job(&job, 60)["result"].clone();
        assert_eq!(record["result"]["verdict"], "pass", "{record}");
        let id = record["result"]["evidence"].as_str().unwrap();
        let got = client.call("evidence.get", json!({"id": id}));
        let manifest = &got["result"]["manifest"];
        assert_eq!(manifest["machine"]["arch"], here.as_str(), "{got}");
    }
}

/// Wait for a peer verdict target's `target.json`. The check must hold the
/// verdict after its boot (`HOLD_CHECK`'s 30 s wait): a verdict that ends at
/// once can remove the file between two polls.
fn wait_for_peer_started(home: &Path) -> PathBuf {
    let mut found = None;
    assert!(
        wait_until(Duration::from_secs(30), || {
            found = runner_dirs(home)
                .into_iter()
                .find(|dir| dir.join("peer/target/target.json").is_file());
            found.is_some()
        }),
        "the verdict's peer target did not start"
    );
    found.unwrap()
}

fn cancel_and_wait(client: &Client, job: &str) -> Value {
    let cancelled = client.call("job.cancel", json!({"job": job}));
    assert!(cancelled.get("error").is_none(), "{cancelled}");
    let waited = client.wait_job(job, 60);
    waited["result"].clone()
}

fn evidence_dirs(home: &Path) -> Vec<String> {
    fs::read_dir(home.join("evidence"))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    (name != "index.json").then_some(name)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn start_verify(client: &Client) -> String {
    let started = client.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    assert!(started.get("error").is_none(), "{started}");
    started["result"]["job"].as_str().unwrap().to_string()
}

#[test]
fn a_virtualized_verdict_passes_and_fails_and_its_evidence_is_virtualized() {
    let (bench, client) = Bench::new("peer-verify-pass");
    let job = start_verify(&client);
    let waited = client.wait_job(&job, 60);
    let record = &waited["result"];
    assert_eq!(record["state"], "succeeded", "{waited}");
    assert_eq!(record["result"]["verdict"], "pass", "{waited}");
    assert_eq!(record["exit_code"], 0, "{waited}");
    assert!(bench.runners().is_empty(), "{:?}", bench.runners());
    let launches = bench.host.with(|state| state.launched.clone());
    assert_eq!(launches.len(), 1, "{launches:?}");
    assert_eq!(launches[0].name, format!("verdict:{job}"), "{launches:?}");
    assert!(!launches[0].network, "{launches:?}");
    assert!(launches[0].window.is_none(), "{launches:?}");
    assert_eq!(launches[0].display, (1280, 800), "{launches:?}");
    assert_eq!(launches[0].memory_mb, 512, "{launches:?}");
    assert_eq!(launches[0].cpus, 2, "{launches:?}");
    assert!(launches[0].disk.ends_with("peer/disk.img"), "{launches:?}");

    let evidence = client.call("evidence.list", json!({}));
    let rows = evidence["result"]["evidence"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{evidence}");
    let id = rows[0]["id"].as_str().unwrap().to_string();
    let verified = client.call("evidence.verify", json!({}));
    assert_eq!(verified["result"]["checked"], json!([id]), "{verified}");
    let got = client.call("evidence.get", json!({"id": id}));
    let manifest = &got["result"]["manifest"];
    assert_eq!(manifest["environment"], "virtualized", "{got}");
    assert_eq!(manifest["verdict"], "pass", "{got}");
    assert!(manifest["inputs"].get("base_image").is_none(), "{got}");
    assert!(
        manifest["inputs"].get("base_image_sha256").is_none(),
        "{got}"
    );
    assert!(manifest["inputs"].get("emulator").is_none(), "{got}");
    let roles: Vec<&str> = manifest["inputs"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["role"].as_str().unwrap())
        .collect();
    assert!(!roles.contains(&"key"), "{roles:?}");

    let machine = &manifest["machine"];
    assert!(machine.is_object(), "{got}");
    assert_eq!(machine["helper"]["version"], "unknown", "{got}");
    assert_eq!(
        machine["helper"]["sha256"].as_str().unwrap().len(),
        64,
        "{got}"
    );
    let linux = cfg!(target_os = "linux");
    let os = if linux { "Linux" } else { "macOS" };
    assert_eq!(machine["host"]["os"], os, "{got}");
    assert!(
        !machine["host"]["version"].as_str().unwrap().is_empty(),
        "{got}"
    );
    assert!(
        !machine["host"]["build"].as_str().unwrap().is_empty(),
        "{got}"
    );
    assert_eq!(machine["arch"], "aarch64", "{got}");
    assert_eq!(machine["memory_mb"], 512, "{got}");
    assert_eq!(machine["cpus"], 2, "{got}");
    assert_eq!(
        machine["display"],
        json!({"width": 1280, "height": 800}),
        "{got}"
    );
    assert_eq!(
        machine["devices"],
        json!({
            "disk": if linux { "virtio-blk cached+fdatasync" } else { "virtio-blk cached+fsync" },
            "keyboard": if linux { "ps/2" } else { "usb" },
            "pointer": "usb",
            "serial": "virtio-console",
            "network": null,
        }),
        "{got}"
    );
    // The stand-in for the helper names no firmware.
    let boot = if linux {
        "efi, firmware unknown, new variable store"
    } else {
        "efi, new variable store"
    };
    assert_eq!(machine["boot"], boot, "{got}");
    let recognizer = machine["recognizer"].as_str().unwrap();
    if linux {
        assert_eq!(recognizer, "none", "{got}");
    } else {
        assert!(
            recognizer.starts_with(&format!("host text recognition, {os} ")),
            "{got}"
        );
    }
    let limitations = manifest["limitations"].as_array().unwrap();
    assert!(
        limitations
            .iter()
            .any(|one| one == "这次判定没有检验机，被测机是平级虚拟机"),
        "{limitations:?}"
    );
    assert!(
        limitations
            .iter()
            .any(|one| one == "判定时被测机没有网卡（定义的网络是 ssh）"),
        "{limitations:?}"
    );

    // A failing check makes the second verdict fail, with its own evidence.
    fs::write(
        bench.fixture.repo.join("check.yaml"),
        "apiVersion: sysemble.dev/check/v1\ntarget: peer.yaml\nsteps:\n  - boot: {}\n  - assert: {serial: \"never printed\"}\n",
    )
    .unwrap();
    let job = start_verify(&client);
    let waited = client.wait_job(&job, 60);
    assert_eq!(waited["result"]["result"]["verdict"], "fail", "{waited}");
    assert_eq!(waited["result"]["exit_code"], 1, "{waited}");
    assert!(bench.runners().is_empty(), "{:?}", bench.runners());

    let verified = client.call("evidence.verify", json!({}));
    assert_eq!(
        verified["result"]["checked"],
        json!([id, "e2"]),
        "{verified}"
    );
}

const HOLD_CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: peer.yaml\nsteps:\n  - boot: {}\n  - wait: {serial: \"never-printed\", timeout: 30}\n  - assert: {serial: \"host login:\"}\n";

fn gc_options(dry_run: bool) -> GcOptions {
    GcOptions {
        dry_run,
        creation_grace: Duration::ZERO,
        now: SystemTime::now() + Duration::from_secs(120),
        ssh_socket_root: Some(PathBuf::from("/tmp/sysemble-p2a2-never-touch")),
        ..GcOptions::default()
    }
}

fn gc_names(result: &sysemble_api::GcResult, kind: &str) -> Vec<String> {
    let value = serde_json::to_value(result).unwrap();
    value["removed"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == kind)
        .filter_map(|item| item["id"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn a_running_verdict_peer_is_invisible_to_lists_and_gc_keeps_its_directory() {
    let (bench, client) = Bench::new("peer-verify-gc");
    fs::write(bench.fixture.repo.join("check.yaml"), HOLD_CHECK).unwrap();
    let before_targets = client.call("target.list", json!({"env": "dev"}));
    let before_envs = client.call("env.list", json!({}));
    let job = start_verify(&client);
    let runner = wait_for_peer_started(bench.fixture.home.path());
    let id = runner.file_name().unwrap().to_str().unwrap().to_string();

    let targets = client.call("target.list", json!({"env": "dev"}));
    assert_eq!(
        targets["result"]["targets"],
        before_targets["result"]["targets"]
    );
    assert_eq!(targets["result"]["targets"], json!([]));
    let envs = client.call("env.list", json!({}));
    assert_eq!(envs["result"]["envs"], before_envs["result"]["envs"]);
    assert!(!envs.to_string().contains(&id));

    let supervisor = bench.supervisor();
    let dry = gc::run_with(
        bench.fixture.home.path(),
        Some(supervisor.clone()),
        gc_options(true),
    )
    .unwrap();
    assert!(!gc_names(&dry, "runner").contains(&id), "{dry:?}");
    assert!(runner.join("peer/disk.img").is_file());
    let real = gc::run_with(
        bench.fixture.home.path(),
        Some(supervisor),
        gc_options(false),
    )
    .unwrap();
    assert!(!gc_names(&real, "runner").contains(&id), "{real:?}");
    assert!(runner.join("peer/disk.img").is_file());

    let waited = cancel_and_wait(&client, &job);
    assert_eq!(waited["state"], "cancelled", "{waited}");
    assert!(
        wait_until(Duration::from_secs(20), || runner_dirs(
            bench.fixture.home.path()
        )
        .is_empty()),
        "{:?}",
        runner_dirs(bench.fixture.home.path())
    );
}

#[test]
fn a_verdict_peer_is_in_the_memory_budget_as_verdict_job() {
    let (bench, client) = Bench::with("peer-verify-budget", |config| {
        config.limits = BudgetLimits {
            max_count: 4,
            max_memory_mb: 4608,
        };
    });
    fs::write(bench.fixture.repo.join("check.yaml"), HOLD_CHECK).unwrap();
    let job = start_verify(&client);
    wait_for_peer_started(bench.fixture.home.path());

    fs::write(
        bench.fixture.repo.join("small.yaml"),
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: aarch64\nbackend: peer\nmemory_mb: 128\n",
    )
    .unwrap();
    let frame = client.call(
        "target.up",
        json!({"env": "dev", "file": "small.yaml", "name": "other"}),
    );
    assert_eq!(error_code(&frame), "SYSEMBLE_BUDGET_EXCEEDED", "{frame}");
    let message = error_message(&frame);
    assert!(message.contains("occupied by:"), "{message}");
    assert!(message.contains(&format!("verdict:{job}")), "{message}");
    assert!(
        message.contains("virtual machines of other programs on this host take memory too"),
        "{message}"
    );

    cancel_and_wait(&client, &job);
}

#[test]
fn two_peer_targets_in_the_workspace_do_not_stop_a_verdict() {
    let (bench, client) = Bench::new("peer-verify-two-peers");
    let up = client.call(
        "target.up",
        json!({"env": "dev", "file": "peer.yaml", "name": "a"}),
    );
    assert!(up.get("error").is_none(), "{up}");
    let up = client.call(
        "target.up",
        json!({"env": "dev", "file": "peer.yaml", "name": "b"}),
    );
    assert!(up.get("error").is_none(), "{up}");
    let job = start_verify(&client);
    let waited = client.wait_job(&job, 60);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    assert_eq!(waited["result"]["result"]["verdict"], "pass", "{waited}");
    assert!(bench.runners().is_empty(), "{:?}", bench.runners());
}

#[test]
fn a_running_verdict_peer_holds_the_validation_slot_against_env_diff() {
    let executor = val_support::ValExecutor::new("{}");
    let (bench, client) = Bench::with("peer-verify-diff-busy", |config| {
        config.executor = executor.clone();
    });
    val_support::write_runtime_key(bench.fixture.home.path());
    fs::write(bench.fixture.repo.join("check.yaml"), HOLD_CHECK).unwrap();
    let job = start_verify(&client);
    wait_for_peer_started(bench.fixture.home.path());

    let started = client.call("env.diff", json!({"env": "dev"}));
    assert!(started.get("error").is_none(), "{started}");
    let diff_job = started["result"]["job"].as_str().unwrap().to_string();
    let waited = client.wait_job(&diff_job, 30);
    assert_eq!(waited["result"]["state"], "failed", "{waited}");
    assert_eq!(
        waited["result"]["error"]["code"], "SYSEMBLE_BUSY",
        "{waited}"
    );
    cancel_and_wait(&client, &job);
}

#[test]
fn env_diff_running_makes_a_peer_verdict_busy() {
    let executor = val_support::ValExecutor::new(&val_support::sample_diff_json());
    let mode = val_support::CompareMode::with(val_support::Behavior::Block);
    executor.set_mode(mode.clone());
    let (bench, client) = Bench::with("peer-verify-diff-first", |config| {
        config.executor = executor.clone();
    });
    val_support::write_runtime_key(bench.fixture.home.path());
    let started = client.call("env.diff", json!({"env": "dev"}));
    assert!(started.get("error").is_none(), "{started}");
    let diff_job = started["result"]["job"].as_str().unwrap().to_string();
    assert!(
        wait_until(Duration::from_secs(20), || {
            mode.started.load(Ordering::SeqCst)
        }),
        "the comparison did not start"
    );

    let before = evidence_dirs(bench.fixture.home.path());
    let frame = client.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_eq!(error_code(&frame), "SYSEMBLE_BUSY", "{frame}");
    assert_eq!(evidence_dirs(bench.fixture.home.path()), before);

    mode.release.store(true, Ordering::SeqCst);
    let waited = client.wait_job(&diff_job, 30);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
}

const CUT_HOLD_CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: peer.yaml\nrepeat: 2\nsteps:\n  - boot: {}\n  - fault: {power_cut: {when_serial: \"host login:\"}}\n";

#[test]
fn a_verdict_peer_keeps_gc_off_while_powered_off_for_seventy_seconds() {
    // After the cut the next step would see a stopped target (`target_exited`
    // ends the run at once, it does not wait out a timeout). The second
    // execution of a repeated definition puts its disk in place before its
    // boot; the disk-placed hook holds it there, after the cut and before
    // the next boot.
    let reached = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let told = Arc::clone(&reached);
    let go = Arc::clone(&release);
    let count = Arc::clone(&calls);
    let (bench, client) = Bench::with("peer-verify-cut-gc", move |config| {
        config.peer_verdict_disk_placed = Some(Arc::new(move |_| {
            if count.fetch_add(1, Ordering::SeqCst) == 1 {
                told.store(true, Ordering::SeqCst);
                while !go.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }));
    });
    fs::write(bench.fixture.repo.join("check.yaml"), CUT_HOLD_CHECK).unwrap();
    let job = start_verify(&client);
    assert!(
        wait_until(Duration::from_secs(20), || {
            bench.host.with(|state| state.stopped) > 0
        }),
        "the power cut did not happen"
    );
    assert!(
        wait_until(Duration::from_secs(20), || {
            reached.load(Ordering::SeqCst)
        }),
        "the next execution did not get to its boot"
    );
    // Wait for the hook that holds this execution after the cut. The first
    // execution's target.json comes and goes too quickly for a poll; the
    // runner directory and its state stay for the whole wait.
    let mut dirs = runner_dirs(bench.fixture.home.path());
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    let runner = dirs.remove(0);
    let state: Value =
        serde_json::from_slice(&fs::read(runner.join("state.json")).unwrap()).unwrap();
    assert_eq!(state["state"], "running", "{state}");
    assert_eq!(state["pid"], std::process::id() as i32, "{state}");
    assert_eq!(
        fs::metadata(&runner).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(runner.join("peer/disk.img"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    // After the cut, before the next boot.
    let state: Value =
        serde_json::from_slice(&fs::read(runner.join("state.json")).unwrap()).unwrap();
    assert_eq!(state["state"], "running", "{state}");
    assert_eq!(state["pid"], std::process::id() as i32, "{state}");

    let supervisor = bench.supervisor();
    let options = GcOptions {
        now: SystemTime::now() + Duration::from_secs(70),
        ssh_socket_root: Some(PathBuf::from("/tmp/sysemble-p2a2-never-touch")),
        ..GcOptions::default()
    };
    let result = gc::run_with(bench.fixture.home.path(), Some(supervisor), options).unwrap();
    assert!(
        !gc_names(&result, "runner")
            .contains(&runner.file_name().unwrap().to_str().unwrap().to_string()),
        "{result:?}"
    );
    assert!(
        runner.join("peer/disk.img").is_file(),
        "gc removed the powered-off verdict machine"
    );

    release.store(true, Ordering::SeqCst);
    cancel_and_wait(&client, &job);
    assert!(wait_until(Duration::from_secs(20), || runner_dirs(
        bench.fixture.home.path()
    )
    .is_empty()));
}

#[test]
fn a_verdict_runner_directory_is_live_from_the_moment_it_is_installed() {
    let checked = Arc::new(AtomicUsize::new(0));
    let problem = Arc::new(std::sync::Mutex::new(None::<String>));
    let checked_hook = Arc::clone(&checked);
    let problem_hook = Arc::clone(&problem);
    let (bench, client) = Bench::with("peer-verify-runner-installed", move |config| {
        let home = config.home.clone();
        config.peer_verdict_runner_dir_installed = Some(Arc::new(move |dir| {
            let state = fs::read(dir.join("state.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            if state.as_ref().is_some_and(|state| {
                state["state"] == "running" && state["pid"] == std::process::id() as i32
            }) {
                let id = dir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_string();
                let options = GcOptions {
                    now: SystemTime::now() + Duration::from_secs(70),
                    creation_grace: Duration::ZERO,
                    dry_run: true,
                    ssh_socket_root: Some(PathBuf::from("/tmp/sysemble-p2a2-never-touch")),
                    ..GcOptions::default()
                };
                match gc::run_with(&home, None, options) {
                    Ok(result) if gc_names(&result, "runner").contains(&id) => {
                        *problem_hook.lock().unwrap() =
                            Some(format!("gc would remove the live runner: {result:?}"));
                    }
                    Err(error) => {
                        *problem_hook.lock().unwrap() = Some(format!("gc failed: {error}"));
                    }
                    Ok(_) => {}
                }
            } else {
                *problem_hook.lock().unwrap() = Some(format!(
                    "state.json when the runner directory is first seen: {state:?}"
                ));
            }
            checked_hook.fetch_add(1, Ordering::SeqCst);
        }));
    });
    let job = start_verify(&client);
    // The default definition has nothing to hold the verdict: it can finish
    // and remove the runner directory before a poll sees target.json. Wait
    // for the hook itself, the moment this test is about.
    assert!(
        wait_until(Duration::from_secs(30), || {
            checked.load(Ordering::SeqCst) >= 1
        }),
        "the runner directory was never installed"
    );
    assert_eq!(*problem.lock().unwrap(), None);
    cancel_and_wait(&client, &job);
    assert!(wait_until(Duration::from_secs(20), || {
        runner_dirs(bench.fixture.home.path()).is_empty()
    }));
}

#[test]
fn a_repeated_verdict_clones_the_disk_again_for_each_execution() {
    use std::os::unix::fs::MetadataExt;
    use std::sync::Mutex;

    struct Seen {
        ino: u64,
        len: u64,
        file: fs::File,
    }

    let seen: Arc<Mutex<Vec<Seen>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let (bench, client) = Bench::with("peer-verify-repeat", move |config| {
        config.peer_verdict_disk_placed = Some(Arc::new(move |path| {
            let mut seen = sink.lock().unwrap();
            let metadata = fs::metadata(path).unwrap();
            if let Some(previous) = seen.last() {
                assert_eq!(
                    previous.file.metadata().unwrap().nlink(),
                    0,
                    "the previous execution's clone is still linked when the next one is placed"
                );
                assert_ne!(
                    previous.ino,
                    metadata.ino(),
                    "the next execution reused the previous clone's inode"
                );
            }
            seen.push(Seen {
                ino: metadata.ino(),
                len: metadata.len(),
                file: fs::File::open(path).unwrap(),
            });
        }));
    });
    fs::write(
        bench.fixture.repo.join("check.yaml"),
        "apiVersion: sysemble.dev/check/v1\ntarget: peer.yaml\nrepeat: 2\nsteps:\n  - boot: {}\n  - assert: {serial: \"host login:\"}\n",
    )
    .unwrap();
    let job = start_verify(&client);
    let waited = client.wait_job(&job, 60);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    assert_eq!(waited["result"]["result"]["verdict"], "pass", "{waited}");
    let runs = waited["result"]["result"]["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2, "{waited}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "{} placement(s)", seen.len());
    assert!(
        seen.iter().all(|seen| seen.len == IMAGE.len() as u64),
        "{:?}",
        seen.iter().map(|seen| seen.len).collect::<Vec<_>>()
    );
    assert_ne!(seen[0].ino, seen[1].ino, "{}", seen[0].ino);
    assert!(bench.runners().is_empty(), "{:?}", bench.runners());
}

#[test]
fn cancelling_during_the_copy_stops_it_and_leaves_no_evidence_or_directory() {
    let (bench, client) = Bench::with("peer-verify-cancel-copy", |config| {
        config.peer_verdict_force_copy = true;
        config.peer_verdict_copy_pause = Some(Duration::from_millis(700));
    });
    let job = start_verify(&client);
    let mut disk = None;
    assert!(
        wait_until(Duration::from_secs(20), || {
            disk = runner_dirs(bench.fixture.home.path())
                .into_iter()
                .map(|dir| dir.join("peer/disk.img"))
                .find(|path| path.exists());
            disk.is_some()
        }),
        "the copy did not begin"
    );
    let cancelled = client.call("job.cancel", json!({"job": job}));
    assert_eq!(cancelled["result"]["state"], "running", "{cancelled}");
    let waited = client.wait_job(&job, 60);
    let record = &waited["result"];
    assert_eq!(record["state"], "cancelled", "{record}");
    assert_eq!(record["error"]["code"], "SYSEMBLE_CANCELLED", "{record}");
    assert_eq!(record["result"], Value::Null, "{record}");
    assert!(evidence_dirs(bench.fixture.home.path()).is_empty());
    assert!(bench.runners().is_empty(), "{:?}", bench.runners());
    let logs = client.call("job.logs", json!({"job": job}));
    assert!(
        !logs["result"]["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("verdict machine ready"),
        "{logs}"
    );
}

#[test]
fn cancelling_after_the_machine_is_ready_still_writes_evidence() {
    let ready = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let told = Arc::clone(&ready);
    let go = Arc::clone(&release);
    let (bench, client) = Bench::with("peer-verify-cancel-ready", move |config| {
        config.peer_verdict_after_ready = Some(Arc::new(move || {
            told.store(true, Ordering::SeqCst);
            while !go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }));
    });
    let job = start_verify(&client);
    assert!(
        wait_until(Duration::from_secs(30), || ready.load(Ordering::SeqCst)),
        "the verdict machine was never ready"
    );
    let cancelled = client.call("job.cancel", json!({"job": job}));
    assert_eq!(cancelled["result"]["state"], "running", "{cancelled}");
    release.store(true, Ordering::SeqCst);
    let waited = client.wait_job(&job, 60);
    let record = &waited["result"];
    assert_eq!(record["state"], "cancelled", "{record}");
    assert_eq!(record["result"]["verdict"], "inconclusive", "{record}");
    assert_eq!(record["result"]["reason"], "cancelled", "{record}");
    let id = record["result"]["evidence"].as_str().unwrap().to_string();
    let verified = client.call("evidence.verify", json!({}));
    assert_eq!(verified["result"]["checked"], json!([id]), "{verified}");
    assert!(bench.runners().is_empty(), "{:?}", bench.runners());
    let logs = client.call("job.logs", json!({"job": job}));
    let all = format!(
        "{}\n{}",
        logs["result"]["stdout"].as_str().unwrap_or(""),
        logs["result"]["stderr"].as_str().unwrap_or("")
    );
    assert!(all.contains("verdict machine ready"), "{logs}");
}

#[test]
fn a_boot_that_fails_after_the_verdict_machine_is_ready_still_writes_evidence() {
    let (bench, client) = Bench::new("peer-verify-boot-fails");
    bench
        .host
        .with(|state| state.fail_start = Some("the stand-in helper cannot start".to_string()));
    let job = start_verify(&client);
    let waited = client.wait_job(&job, 60);
    let record = &waited["result"];
    assert_eq!(record["state"], "succeeded", "{waited}");
    assert_eq!(record["result"]["verdict"], "inconclusive", "{waited}");
    let reason = record["result"]["reason"].as_str().unwrap_or("");
    assert!(
        reason == "tool_error" || reason == "target_exited",
        "the first boot's failure should be tool_error or target_exited: {waited}"
    );
    let id = record["result"]["evidence"].as_str().unwrap_or("");
    assert!(
        !id.is_empty(),
        "no evidence after a boot that failed: {waited}"
    );
    let got = client.call("evidence.get", json!({"id": id}));
    assert_eq!(
        got["result"]["manifest"]["verdict"], "inconclusive",
        "{got}"
    );
    assert_eq!(got["result"]["manifest"]["reason"], reason, "{got}");
    let verified = client.call("evidence.verify", json!({}));
    assert_eq!(verified["result"]["checked"], json!([id]), "{verified}");
    let logs = client.call("job.logs", json!({"job": job}));
    assert!(
        logs["result"]["stdout"]
            .as_str()
            .unwrap_or("")
            .contains("verdict machine ready"),
        "{logs}"
    );
    assert!(bench.runners().is_empty(), "{:?}", bench.runners());
}

#[test]
fn the_helper_digest_is_taken_before_the_first_start() {
    let fixture = Fixture::new("peer-verify-helper-sha");
    let host = FakePeerHost::new();
    host.with(|state| state.serial_on_start = SERIAL.to_vec());
    let driver = Arc::new(FakeTarget::new());
    let before = fs::read(&fixture.helper).unwrap();
    let digest = sysemble_runtime::oplog::sha256_hex(&before);
    let helper = fixture.helper.clone();
    let mut config = fixture
        .config()
        .with_peer_host(Arc::new(host))
        .with_target_driver(driver);
    config.peer_verdict_after_ready = Some(Arc::new(move || {
        fs::write(&helper, b"a different helper after the machine is ready\n").unwrap();
    }));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    fs::create_dir_all(fixture.repo.join("out")).unwrap();
    fs::write(fixture.repo.join("out/disk.img"), IMAGE).unwrap();
    fs::write(fixture.repo.join("peer.yaml"), TARGET).unwrap();
    fs::write(fixture.repo.join("check.yaml"), CHECK).unwrap();
    let job = start_verify(&client);
    let waited = client.wait_job(&job, 60);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let id = waited["result"]["result"]["evidence"].as_str().unwrap();
    let got = client.call("evidence.get", json!({"id": id}));
    assert_eq!(
        got["result"]["manifest"]["machine"]["helper"]["sha256"], digest,
        "{got}"
    );
}

#[test]
fn a_runtime_killed_during_a_peer_verdict_is_recovered_at_the_next_start() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};

    let marker = std::env::temp_dir().join(format!(
        "sysemble-peer-crash-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_file(&marker);
    let exe = std::env::current_exe().unwrap();
    let mut child = Command::new(exe)
        .args([
            "--exact",
            "a_runtime_killed_during_a_peer_verdict_child",
            "--nocapture",
        ])
        .env("SYSEMBLE_PEER_CRASH_CHILD", "1")
        .env("SYSEMBLE_PEER_CRASH_MARKER", &marker)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    if !wait_until(Duration::from_secs(60), || marker.is_file()) {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the child runtime never reached verdict machine ready");
    }
    let info: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    let home = PathBuf::from(info["home"].as_str().unwrap());
    let job = info["job"].as_str().unwrap().to_string();
    let runner = PathBuf::from(info["runner"].as_str().unwrap());
    assert!(
        runner.is_dir(),
        "the child had no runner directory: {}",
        runner.display()
    );
    assert_eq!(runner_dirs(&home).len(), 1, "{:?}", runner_dirs(&home));

    assert!(child.kill().is_ok(), "cannot kill the child runtime");
    let status = child.wait().unwrap();
    assert_eq!(
        status.signal(),
        Some(9),
        "the child did not die by SIGKILL: {status:?}"
    );
    assert!(
        runner.exists(),
        "the killed runtime ran its normal cleanup: the runner directory is gone"
    );

    // A fresh runtime over the home the killed one left: recovery is what
    // starts at this point.
    let fixture = Fixture::adopt(home);
    let config = fixture
        .config()
        .with_peer_host(Arc::new(FakePeerHost::new()))
        .with_target_driver(Arc::new(FakeTarget::new()));
    let runtime = fixture.start_with(config, true, true, None);
    let client = Client::new(runtime.socket_path());
    assert!(
        wait_until(Duration::from_secs(30), || {
            client.call("hello", json!({}))["result"]["ready"] == true
        }),
        "the runtime did not finish its recovery"
    );
    assert!(
        !runner.exists(),
        "recovery left the verdict runner directory"
    );
    assert!(
        runner_dirs(fixture.home.path()).is_empty(),
        "{:?}",
        runner_dirs(fixture.home.path())
    );
    // The stand-in helper lived in the killed child; a real helper's
    // absence is proved by the real-machine R523 pgrep check, not here.
    let status = client.call("job.status", json!({"job": job}));
    assert_eq!(status["result"]["state"], "interrupted", "{status}");
    assert_eq!(
        status["result"]["error"]["code"], "SYSEMBLE_CANCELLED",
        "{status}"
    );
    let waited = client.wait_job(&job, 30);
    assert_eq!(waited["result"]["state"], "interrupted", "{waited}");
    let _ = fs::remove_file(&marker);
}

/// The child half of the test above: a live runtime with a peer verdict at
/// `verdict machine ready`, which the parent kills with SIGKILL.
#[test]
fn a_runtime_killed_during_a_peer_verdict_child() {
    if std::env::var_os("SYSEMBLE_PEER_CRASH_CHILD").is_none() {
        return;
    }
    let marker = PathBuf::from(std::env::var_os("SYSEMBLE_PEER_CRASH_MARKER").unwrap());
    let (bench, client) = Bench::new("peer-verify-crash-child");
    fs::write(
        bench.fixture.repo.join("check.yaml"),
        "apiVersion: sysemble.dev/check/v1\ntarget: peer.yaml\nsteps:\n  - boot: {}\n  - wait: {serial: \"NEVER-SEEN-BY-A-PEER-VERDICT\", timeout: 120}\n",
    )
    .unwrap();
    let job = start_verify(&client);
    assert!(
        wait_until(Duration::from_secs(30), || {
            let logs = client.call("job.logs", json!({"job": job, "tail": 200}));
            logs["result"]["stdout"]
                .as_str()
                .is_some_and(|text| text.contains("verdict machine ready"))
        }),
        "the child verdict machine never became ready"
    );
    let dirs = runner_dirs(bench.fixture.home.path());
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    let info = json!({
        "home": bench.fixture.home.path().to_string_lossy(),
        "job": job,
        "runner": dirs[0].to_string_lossy(),
    });
    let temporary = marker.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_vec(&info).unwrap()).unwrap();
    fs::rename(&temporary, &marker).unwrap();
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

#[test]
fn a_bad_image_is_refused_in_the_method_stage_for_both_entries() {
    let (bench, client) = Bench::new("peer-verify-bad-image");
    let jobs = client.call("job.list", json!({}))["result"]["jobs"].clone();
    let mut qcow2 = vec![0u8; 1024];
    qcow2[..4].copy_from_slice(b"QFI\xfb");
    let bad = [
        ("qcow2", qcow2),
        ("empty", Vec::new()),
        ("not-a-sector-multiple", vec![0u8; 100]),
    ];
    for (name, bytes) in &bad {
        fs::write(bench.fixture.repo.join("out/disk.img"), bytes).unwrap();
        for method in ["verify.run", "check.run"] {
            let frame = client.call(method, json!({"env": "dev", "file": "check.yaml"}));
            assert_eq!(
                error_code(&frame),
                "SYSEMBLE_INVALID_ARGUMENT",
                "{name} {method}: {frame}"
            );
            assert!(
                error_message(&frame).starts_with("image: `out/disk.img`"),
                "{name} {method}: {frame}"
            );
        }
        assert_eq!(
            client.call("job.list", json!({}))["result"]["jobs"],
            jobs,
            "{name}"
        );
        assert!(
            evidence_dirs(bench.fixture.home.path()).is_empty(),
            "{name}"
        );
        assert!(bench.runners().is_empty(), "{name}");
    }
}

#[test]
fn a_bad_image_swapped_before_the_take_fails_the_job_without_evidence() {
    let fixture = Fixture::new("peer-verify-swap-image");
    let host = FakePeerHost::new();
    host.with(|state| state.serial_on_start = SERIAL.to_vec());
    let driver = Arc::new(FakeTarget::new());
    let image_path = fixture.repo.join("out/disk.img");
    let swapped = Arc::new(AtomicBool::new(false));
    let to_swap = swapped.clone();
    let mut config = fixture
        .config()
        .with_peer_host(Arc::new(host.clone()))
        .with_target_driver(driver);
    config.peer_verdict_before_take = Some(Arc::new(move || {
        if !to_swap.swap(true, Ordering::SeqCst) {
            let mut qcow2 = vec![0u8; 1024];
            qcow2[..4].copy_from_slice(b"QFI\xfb");
            fs::write(&image_path, qcow2).unwrap();
        }
    }));
    let runtime = fixture.start_with(config, true, false, None);
    let bench = Bench {
        runtime,
        fixture,
        host,
    };
    let client = Client::new(bench.runtime.socket_path());
    let waited = client.up("dev", &bench.fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    fs::create_dir_all(bench.fixture.repo.join("out")).unwrap();
    fs::write(bench.fixture.repo.join("out/disk.img"), IMAGE).unwrap();
    fs::write(bench.fixture.repo.join("peer.yaml"), TARGET).unwrap();
    fs::write(bench.fixture.repo.join("check.yaml"), CHECK).unwrap();

    let started = client.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    assert!(started.get("error").is_none(), "{started}");
    let job = started["result"]["job"].as_str().unwrap().to_string();
    let waited = client.wait_job(&job, 60);
    assert_eq!(waited["result"]["state"], "failed", "{waited}");
    assert_eq!(
        waited["result"]["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT",
        "{waited}"
    );
    assert!(evidence_dirs(bench.fixture.home.path()).is_empty());
    assert!(fs::read_dir(bench.fixture.home.path().join("runners"))
        .map(|entries| entries.count() == 0)
        .unwrap_or(true));
}

#[test]
fn a_leftover_verdict_runner_directory_is_removed_by_recovery() {
    let (bench, client) = Bench::new("peer-verify-recover");
    let job = start_verify(&client);
    let waited = client.wait_job(&job, 60);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    assert!(bench.runners().is_empty());
    let leftover = bench.fixture.home.path().join("runners/r12345-1/peer");
    fs::create_dir_all(&leftover).unwrap();
    fs::write(leftover.join("disk.img"), IMAGE).unwrap();
    fs::write(
        bench
            .fixture
            .home
            .path()
            .join("runners/r12345-1/state.json"),
        br#"{"state":"running","pid":1}"#,
    )
    .unwrap();
    bench.supervisor().recover().unwrap();
    assert!(!bench.fixture.home.path().join("runners/r12345-1").exists());
}

#[test]
fn recovery_removes_runner_staging_directories_but_not_other_directories() {
    let (bench, _client) = Bench::new("peer-verify-recover-staging");
    let home = bench.fixture.home.path();
    let staging = home.join(".runner-staging-123-1");
    fs::create_dir_all(staging.join("peer")).unwrap();
    fs::write(
        staging.join("state.json"),
        br#"{"state":"running","pid":1}"#,
    )
    .unwrap();
    let ordinary = home.join("a-directory-recovery-does-not-own");
    fs::create_dir_all(&ordinary).unwrap();
    bench.supervisor().recover().unwrap();
    assert!(!staging.exists(), "{}", staging.display());
    assert!(ordinary.is_dir(), "{}", ordinary.display());
}

#[test]
fn a_verdict_peer_that_does_not_fit_the_memory_budget_is_refused_in_the_method_stage() {
    let (bench, client) = Bench::with("peer-verify-budget-refused", |config| {
        config.limits = BudgetLimits {
            max_count: 4,
            max_memory_mb: 4600,
        };
    });
    let jobs = client.call("job.list", json!({}))["result"]["jobs"].clone();
    let frame = client.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_eq!(error_code(&frame), "SYSEMBLE_BUDGET_EXCEEDED", "{frame}");
    let message = error_message(&frame);
    assert!(message.contains("would become 4608 MiB"), "{message}");
    assert!(message.contains("occupied by: dev (4096 MiB)"), "{message}");
    assert!(
        message.contains("virtual machines of other programs on this host take memory too"),
        "{message}"
    );
    assert_eq!(client.call("job.list", json!({}))["result"]["jobs"], jobs);
    assert!(evidence_dirs(bench.fixture.home.path()).is_empty());
    assert!(bench.runners().is_empty());
}
