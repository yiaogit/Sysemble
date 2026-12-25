//! The validation machine is in the memory budget like every other (MP
//! contract item 6): the verifier of a verdict on emulated targets and the
//! machine of `env.diff`, from before the launch until they are gone. And a
//! workspace that `env.restore` or `env.reset` starts again keeps its room
//! while it is stopped.

mod support;
mod val_support;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::runner::active_count;
use sysemble_runtime::supervisor::{BudgetLimits, SupervisorConfig};
use sysemble_runtime::target::FakeTarget;
use sysemble_runtime::RuntimeHandle;
use val_support::{Behavior, CompareMode, ValExecutor};

const TARGET: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";
const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n";
const IMAGE: &[u8] = b"not a real disk image, but the same bytes every time\n";

/// What the workspace takes, and what a validation machine does (the least
/// a verifier has, and what a comparison always has).
const DEV: &str = "dev (4096 MiB)";
const MACHINE_MB: u64 = 2048;

/// A workspace `dev` of 4096 MiB on a host with `spare` MiB more, and a
/// helper whose validation machines start, wait or fail as a test says.
struct Bench {
    _runtime: RuntimeHandle,
    fixture: Fixture,
    client: Client,
    driver: Arc<FakeTarget>,
    compare: CompareMode,
    gate: PathBuf,
}

impl Bench {
    fn new(tag: &str, spare: u64) -> Self {
        let fixture = Fixture::new(tag);
        val_support::write_runtime_key(fixture.home.path());
        let gate = fixture.home.path().join("gate");
        fs::create_dir_all(&gate).unwrap();
        let program = fixture.home.path().join("gated-helper.sh");
        write_executable(
            &program,
            format!(
                "#!/bin/sh\ncase \" $* \" in\n*\" --mode runner \"*)\n    echo launched >> '{gate}/launched'\n    [ ! -e '{gate}/fail' ] || exit 4\n    while [ -e '{gate}/hold' ]; do sleep 0.05; done\n    ;;\nesac\nexec '{helper}' \"$@\"\n",
                gate = gate.display(),
                helper = fixture.helper.display(),
            )
            .as_bytes(),
        );
        let driver = Arc::new(FakeTarget::new());
        driver.set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
        driver.set_work_file("/work/out/disk.img", IMAGE);
        let executor = ValExecutor::new(&val_support::empty_diff_json());
        let compare = CompareMode::with(Behavior::Block);
        executor.set_mode(compare.clone());
        let mut config = fixture.config().with_target_driver(driver.clone());
        config.executor = executor;
        config.helper_program = program;
        config.limits = BudgetLimits {
            max_count: 10,
            max_memory_mb: 4096 + spare,
        };
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let waited = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::create_dir_all(fixture.repo.join("out")).unwrap();
        fs::write(fixture.repo.join("out/disk.img"), IMAGE).unwrap();
        fs::write(fixture.repo.join("target.yaml"), TARGET).unwrap();
        fs::write(fixture.repo.join("check.yaml"), CHECK).unwrap();
        Self {
            _runtime: runtime,
            fixture,
            client,
            driver,
            compare,
            gate,
        }
    }

    fn set(&self, switch: &str, on: bool) {
        let file = self.gate.join(switch);
        if on {
            fs::write(file, "").unwrap();
        } else {
            let _ = fs::remove_file(file);
        }
    }

    /// Validation machines launched so far.
    fn launched(&self) -> usize {
        fs::read_to_string(self.gate.join("launched"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn taking(&self) -> String {
        taking_memory(&self.client, &self.fixture.repo)
    }

    fn call(&self, method: &str) -> Value {
        let mut params = json!({"env": "dev"});
        if method == "verify.run" {
            params["file"] = json!("check.yaml");
        }
        self.client.call(method, params)
    }

    fn job(&self, method: &str) -> String {
        let started = self.call(method);
        result(&started)["job"]
            .as_str()
            .unwrap_or_else(|| panic!("no job in {started}"))
            .to_string()
    }

    fn ended(&self, job: &str) -> Value {
        result(&self.client.wait_job(job, 60)).clone()
    }

    /// Start `method` and stop its machine before it is up.
    fn held_at_start(&self, method: &str) -> String {
        let before = self.launched();
        self.set("hold", true);
        let job = self.job(method);
        until("the machine was never launched", || {
            self.launched() == before + 1
        });
        job
    }

    /// Whether the job of `method` is at work in its machine.
    fn at_work(&self, method: &str) -> bool {
        match method {
            "verify.run" => self.driver.calls().contains(&"up".to_string()),
            _ => self.compare.started.load(Ordering::SeqCst),
        }
    }

    /// The process of the validation machine there is.
    fn helper_pid(&self) -> i64 {
        fs::read_dir(self.fixture.home.path().join("runners"))
            .unwrap()
            .flatten()
            .find_map(|entry| fs::read(entry.path().join("state.json")).ok())
            .and_then(|text| serde_json::from_slice::<Value>(&text).ok())
            .and_then(|state| state["pid"].as_i64())
            .expect("a validation machine with a state")
    }
}

fn until(what: &str, done: impl FnMut() -> bool) {
    assert!(wait_until(Duration::from_secs(30), done), "{what}");
}

/// The two that were not counted, and what each goes by.
const KINDS: [(&str, &str); 2] = [("verify.run", "verdict"), ("env.diff", "diff")];

#[test]
fn the_machine_is_an_occupant_while_it_starts_and_runs_and_not_after() {
    for (method, kind) in KINDS {
        // Room for one machine and not for a second.
        let bench = Bench::new(&format!("vroom-{kind}"), MACHINE_MB + 1000);
        bench
            .driver
            .set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::from_secs(3));
        let job = bench.held_at_start(method);
        let machine = format!("{kind}:{job} ({MACHINE_MB} MiB)");
        assert_eq!(bench.taking(), format!("{DEV}, starting {machine}"));
        // Whoever wants its room is refused, and told who has it.
        let other = bench.client.call(
            "env.up",
            json!({
                "name": "other",
                "repo": bench.fixture.repo.display().to_string(),
                "memory_mb": 2048,
            }),
        );
        assert_eq!(error_code(&other), "SYSEMBLE_BUDGET_EXCEEDED", "{other}");
        assert!(error_message(&other).contains(&machine), "{other}");
        // A verdict beside it is not a question of memory: it has to wait.
        let verdict = bench.call("verify.run");
        assert_eq!(error_code(&verdict), "SYSEMBLE_BUSY", "{verdict}");

        bench.set("hold", false);
        until("nothing happened in the machine", || bench.at_work(method));
        assert_eq!(bench.taking(), format!("{DEV}, {machine}"));
        bench.compare.release.store(true, Ordering::SeqCst);
        let ended = bench.ended(&job);
        assert_eq!(ended["state"], "succeeded", "{ended}");
        assert_eq!(bench.taking(), DEV);
        assert_eq!(bench.launched(), 1);
    }
}

#[test]
fn a_machine_that_fails_is_cancelled_or_killed_gives_its_room_back() {
    for (method, kind) in KINDS {
        let bench = Bench::new(&format!("vroom-out-{kind}"), MACHINE_MB + 1000);
        bench.set("fail", true);
        let ended = bench.ended(&bench.job(method));
        assert_eq!(ended["state"], "failed", "{ended}");
        assert_eq!(bench.launched(), 1);
        assert_eq!(bench.taking(), DEV, "{method}: a start that failed");
        bench.set("fail", false);

        let job = bench.held_at_start(method);
        assert!(bench.taking().contains(&job));
        bench.client.call("job.cancel", json!({"job": job}));
        bench.set("hold", false);
        let ended = bench.ended(&job);
        assert_eq!(ended["state"], "cancelled", "{ended}");
        // The job of a comparison is over at once; its machine, and with it
        // the room, goes when the start it is in the middle of ends.
        until("cancelled at its start, it kept its room", || {
            bench.taking() == DEV
        });
        until("the machine's place was not given back", || {
            active_count(bench.fixture.home.path()) == 0
        });

        bench
            .driver
            .set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::from_secs(1));
        let job = bench.job(method);
        until("nothing happened in the machine", || bench.at_work(method));
        let killed = Command::new("kill")
            .args(["-9", &bench.helper_pid().to_string()])
            .status()
            .unwrap();
        assert!(killed.success());
        bench.compare.release.store(true, Ordering::SeqCst);
        bench.ended(&job);
        assert_eq!(bench.taking(), DEV, "{method}: killed");
    }
}

#[test]
fn a_replay_of_an_emulated_verdict_has_the_room_of_its_verifier() {
    let bench = Bench::new("vroom-replay", MACHINE_MB + 1000);
    let done = |method: &str, params: Value| {
        let started = bench.client.call(method, params);
        let ended = bench.ended(result(&started)["job"].as_str().unwrap());
        assert_eq!(ended["state"], "succeeded", "{ended}");
        ended["result"].clone()
    };
    done("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    let outside = TempHome::new("vroom-outside");
    let (bundle, state, withheld) = (
        outside.path().join("bundle"),
        outside.path().join("state.tar"),
        outside.path().join("withheld"),
    );
    let made = bench
        .client
        .call("evidence.export", json!({"id": "e1", "out": bundle}));
    assert!(made.get("error").is_none(), "{made}");
    done(
        "checkpoint.export",
        json!({"env": "dev", "checkpoint": "c1", "out": state}),
    );
    let taken = done("checkpoint.import", json!({"file": state}));
    // What an archive leaves out: the definition with its password.
    fs::create_dir_all(&withheld).unwrap();
    fs::write(withheld.join("target.yaml"), TARGET).unwrap();

    bench.set("hold", true);
    let started = bench.client.call(
        "verify.replay",
        json!({"bundle": bundle, "state": taken["state"]["id"], "withheld": withheld}),
    );
    let job = result(&started)["job"].as_str().unwrap().to_string();
    until("the machine was never launched", || bench.launched() == 2);
    let machine = format!("verdict:{job} ({MACHINE_MB} MiB)");
    assert_eq!(bench.taking(), format!("{DEV}, starting {machine}"));
    bench.set("hold", false);
    let ended = bench.ended(&job);
    assert_eq!(ended["result"]["outcome"], "reproduced", "{ended}");
    assert_eq!(bench.taking(), DEV);
}

#[test]
fn the_default_sizes_fit_a_host_of_16_gib() {
    let limit = 16 * 1024 * 60 / 100;
    let bench = Bench::new("vroom-16", limit - 4096);
    // 2048 MiB for the target, and 1024 more for its verifier.
    let target = TARGET.replace("memory_mb: 256\n", "");
    fs::write(bench.fixture.repo.join("target.yaml"), target).unwrap();
    let job = bench.held_at_start("verify.run");
    assert_eq!(
        bench.taking(),
        format!("{DEV}, starting verdict:{job} (3072 MiB)")
    );
    // Beside both, the workspace is put back to a checkpoint.
    let made = bench.client.call("env.checkpoint", json!({"env": "dev"}));
    let checkpoint = result(&made)["checkpoint"].clone();
    let restored = bench.client.call(
        "env.restore",
        json!({"env": "dev", "checkpoint": checkpoint}),
    );
    assert_eq!(result(&restored)["state"], "ready", "{restored}");
    bench.set("hold", false);
    let ended = bench.ended(&job);
    assert_eq!(ended["result"]["verdict"], "pass", "{ended}");
    bench.compare.release.store(true, Ordering::SeqCst);
    let ended = bench.ended(&bench.job("env.diff"));
    assert_eq!(ended["state"], "succeeded", "{ended}");
}

#[test]
fn a_comparison_without_room_starts_nothing_and_says_who_has_it() {
    let bench = Bench::new("vroom-diff-full", MACHINE_MB - 1);
    let ended = bench.ended(&bench.job("env.diff"));
    assert_eq!(ended["state"], "failed", "{ended}");
    assert_eq!(ended["error"]["code"], "SYSEMBLE_BUDGET_EXCEEDED");
    let said = ended["error"]["message"].as_str().unwrap();
    assert!(
        said.contains("memory 4096 MiB would become 6144 MiB"),
        "{said}"
    );
    assert!(said.contains(&format!("occupied by: {DEV}")), "{said}");
    assert_eq!(bench.launched(), 0);
    assert_eq!(bench.taking(), DEV);
}

// ------------------------------------------------ env.restore and env.reset

/// The two methods that stop a workspace and start it again.
fn restarts() -> [(&'static str, Value); 2] {
    [
        ("env.restore", json!({"env": "dev", "checkpoint": "c1"})),
        ("env.reset", json!({"env": "dev"})),
    ]
}

fn limited(fixture: &Fixture, max_memory_mb: u64) -> SupervisorConfig {
    let mut config = fixture.config();
    config.limits = BudgetLimits {
        max_count: 10,
        max_memory_mb,
    };
    config
}

/// Up, with a checkpoint `c1`.
fn up_with_a_checkpoint(client: &Client, fixture: &Fixture) {
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let made = client.call("env.checkpoint", json!({"env": "dev"}));
    assert_eq!(result(&made)["checkpoint"], "c1", "{made}");
}

#[test]
fn a_start_during_a_restore_or_a_reset_does_not_get_the_room() {
    let fixture = Fixture::new("vroom-restart");
    let socket: Arc<OnceLock<PathBuf>> = Arc::default();
    let answers: Arc<Mutex<Vec<Value>>> = Arc::default();
    let mut config = limited(&fixture, 4096 + 1000);
    let (to, told, repo) = (
        Arc::clone(&socket),
        Arc::clone(&answers),
        fixture.repo.display().to_string(),
    );
    // Between the stop and the start, with the workspace gone.
    config.restart_disk_replaced = Some(Arc::new(move || {
        let answer = Client::new(to.get().unwrap()).call(
            "env.up",
            json!({"name": "other", "repo": repo, "memory_mb": 4096}),
        );
        told.lock().unwrap().push(answer);
    }));
    let runtime = fixture.start_with(config, true, false, None);
    socket.set(runtime.socket_path().to_path_buf()).unwrap();
    let client = Client::new(runtime.socket_path());
    up_with_a_checkpoint(&client, &fixture);
    for (method, params) in restarts() {
        let done = client.call(method, params);
        assert_eq!(result(&done)["state"], "ready", "{method}: {done}");
        let answer = answers.lock().unwrap().pop().expect("the other start");
        assert_eq!(error_code(&answer), "SYSEMBLE_BUDGET_EXCEEDED", "{answer}");
        assert!(
            error_message(&answer).contains(&format!("occupied by: starting {DEV}")),
            "{answer}"
        );
        assert_eq!(taking_memory(&client, &fixture.repo), DEV);
    }
    // One that does not come up again gives the room back.
    for (method, params) in restarts() {
        fixture.set_mode("fail");
        let failed = client.call(method, params);
        assert!(failed.get("error").is_some(), "{method}: {failed}");
        assert_eq!(taking_memory(&client, &fixture.repo), "nothing");
        fixture.set_mode("ok");
        let waited = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    }
}

#[test]
fn without_room_nothing_is_stopped_and_a_stopped_workspace_asks_for_none() {
    let fixture = Fixture::new("vroom-no-room");
    let runtime = fixture.start();
    up_with_a_checkpoint(&Client::new(runtime.socket_path()), &fixture);
    drop(runtime);

    // Its size has changed, and it runs: a process stands in for its helper.
    let mut helper = Command::new("sleep")
        .arg("300")
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let place = fixture.home.path().join("workspaces/dev");
    let record_file = place.join("workspace.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&record_file).unwrap()).unwrap();
    record["memory_mb"] = json!(8192);
    record["state"] = json!("ready");
    record["helper"] =
        json!({"pid": helper.id(), "boot_id": "b", "started_at": "2026-12-25T00:00:00Z"});
    let written = serde_json::to_vec(&record).unwrap();
    fs::write(&record_file, &written).unwrap();
    fs::write(place.join("vm-disk.img"), b"as it is").unwrap();
    let runtime = fixture.start_with(limited(&fixture, 4096 + 1000), true, false, None);
    let client = Client::new(runtime.socket_path());
    for (method, params) in restarts() {
        let refused = client.call(method, params);
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_BUDGET_EXCEEDED",
            "{refused}"
        );
        assert!(error_message(&refused).contains("would become 8192 MiB"));
        assert!(helper.try_wait().unwrap().is_none(), "{method} stopped it");
        assert_eq!(fs::read(&record_file).unwrap(), written, "{method}");
        assert_eq!(fs::read(place.join("vm-disk.img")).unwrap(), b"as it is");
        assert_eq!(
            taking_memory(&client, &fixture.repo),
            "dev (8192 MiB)",
            "{method}"
        );
    }
    drop(runtime);
    let _ = helper.kill();
    let _ = helper.wait();

    // Stopped, it stays stopped and needs none.
    record["state"] = json!("stopped");
    record["helper"] = Value::Null;
    fs::write(&record_file, serde_json::to_vec(&record).unwrap()).unwrap();
    let hooked = Arc::new(AtomicBool::new(false));
    let mut config = limited(&fixture, 1);
    let told = Arc::clone(&hooked);
    config.restart_disk_replaced = Some(Arc::new(move || told.store(true, Ordering::SeqCst)));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    for (method, params) in restarts() {
        let done = client.call(method, params);
        assert_eq!(result(&done)["state"], "stopped", "{method}: {done}");
    }
    assert!(!hooked.load(Ordering::SeqCst), "nothing was started again");
}
