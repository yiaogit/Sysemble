//! What happens to the windows when the runtime goes on with something else
//! (MV contract 2.5 and 2.7; acceptance 4 for `target.input`, 5, 6, 7, 8
//! and 9): they are closed before a freeze and before a stop, input goes
//! beside no window, a handback holds the gates, and the history has it.
//!
//! "Before" and "after" are read from the timeline file that the helpers
//! and the executor write to.

mod support;
mod val_support;
mod window_support;

use std::fs;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::*;
use sysemble_api::i18n::has_chinese;
use sysemble_api::Lang;
use sysemble_runtime::oplog::{params_sha256, Oplog, OplogEntry};
use sysemble_runtime::supervisor::window::WindowGate;
use sysemble_runtime::supervisor::Supervisor;
use sysemble_runtime::target::FakeTarget;
use val_support::ValExecutor;
use window_support::Machine::{Peer, Workspace};
use window_support::*;

const BOTH: [Machine; 2] = [Workspace, Peer];

fn open_both(bench: &Bench) {
    for machine in BOTH {
        bench.open(machine);
        assert_eq!(bench.gate(machine), WindowGate::Open);
    }
}

fn dev() -> Value {
    json!({"env": "dev"})
}

/// The receipts of the runtime's own closes that `machine`'s helper sent
/// after line `since`.
fn closed_at(bench: &Bench, machine: Machine, since: usize) -> Vec<usize> {
    let timeline = bench.helpers.timeline();
    let closes: Vec<Value> = timeline
        .iter()
        .skip(since)
        .filter(|line| {
            line["who"] == machine.helper()
                && line["got"]["cmd"] == "window"
                && line["got"]["action"] == "close"
                && line["got"]["cause"] == "system"
        })
        .map(|line| line["got"]["id"].clone())
        .collect();
    timeline
        .iter()
        .enumerate()
        .skip(since)
        .filter(|(_, line)| {
            line["who"] == machine.helper()
                && line["sent"]["cmd"] == "window"
                && line["sent"]["ok"] == true
                && closes.contains(&line["sent"]["id"])
        })
        .map(|(place, _)| place)
        .collect()
}

/// After line `since`: both machines' windows were closed, then exactly one
/// freeze started; and no window has been opened again.
fn assert_closed_before_the_freeze(bench: &Bench, since: usize) {
    let freezes: Vec<usize> = bench
        .helpers
        .freezes()
        .into_iter()
        .filter(|place| *place >= since)
        .collect();
    assert_eq!(freezes.len(), 1, "{:#?}", bench.helpers.timeline());
    for machine in BOTH {
        let closed = closed_at(bench, machine, since);
        assert!(!closed.is_empty(), "{machine:?} was not closed");
        assert!(
            closed.iter().all(|place| *place < freezes[0]),
            "{machine:?}: closed at {closed:?}, frozen at {freezes:?}"
        );
        assert_not_reopened(bench, machine, since);
    }
}

fn assert_not_reopened(bench: &Bench, machine: Machine, since: usize) {
    assert_eq!(bench.gate(machine), WindowGate::Closed);
    let opened = bench.helpers.places(|line| {
        line["who"] == machine.helper()
            && line["got"]["cmd"] == "window"
            && line["got"]["action"] == "open"
    });
    assert!(opened.iter().all(|place| *place < since), "{opened:?}");
}

/// From now on `machine`'s helper refuses every close.
fn refuse_to_close(bench: &Bench, machine: Machine) {
    bench.helpers.rule(
        machine.helper(),
        json!({"cmd": "window", "match": {"action": "close"}, "error": "stuck", "keep": true}),
    );
}

fn now(bench: &Bench) -> usize {
    bench.helpers.timeline().len()
}

// ---- Acceptance 5: closed before the freeze.

#[test]
fn a_checkpoint_closes_the_windows_before_the_freeze_starts() {
    let bench = Bench::new(Peer, "freeze-checkpoint");
    open_both(&bench);
    let since = now(&bench);
    bench.call("env.checkpoint", dev()).unwrap();
    assert_closed_before_the_freeze(&bench, since);
    for machine in BOTH {
        assert_eq!(
            bench.helpers.window_events(machine.helper()),
            ["open", "close"]
        );
    }
}

#[test]
fn a_checkpoint_fails_without_a_freeze_when_a_window_cannot_be_closed() {
    // The one after the other: both are asked all the same.
    for machine in BOTH {
        let bench = Bench::new(Peer, &format!("stuck-checkpoint-{}", machine.helper()));
        open_both(&bench);
        refuse_to_close(&bench, machine);
        let frozen = bench.helpers.freezes().len();
        let error = bench.call("env.checkpoint", dev()).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_INTERNAL", "{error}");
        assert_eq!(bench.helpers.freezes().len(), frozen);
        assert_eq!(bench.gate(machine), WindowGate::Open);
        let status = bench.call("env.status", dev()).unwrap();
        assert_eq!(status["state"], "ready", "{status}");
        let kept = bench.call("env.checkpoints", dev()).unwrap();
        // Only the one of the takeover.
        assert_eq!(kept["checkpoints"].as_array().unwrap().len(), 1, "{kept}");
    }
}

#[test]
fn a_checkpoint_fails_without_a_freeze_when_a_close_is_not_answered() {
    let bench = Bench::with(Peer, "silent-checkpoint", Duration::from_secs(1));
    open_both(&bench);
    bench
        .helpers
        .rule("dev.t1", json!({"cmd": "window", "until": "go"}));
    let frozen = bench.helpers.freezes().len();
    let error = bench.call("env.checkpoint", dev()).unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
    assert_eq!(bench.helpers.freezes().len(), frozen);
    assert_eq!(bench.gate(Peer), WindowGate::Pending);
    // The late receipt settles it, and the next checkpoint succeeds.
    bench.helpers.let_go("go");
    bench.until("the late receipt closes the gate", || {
        bench.gate(Peer) == WindowGate::Closed
    });
    bench.call("env.checkpoint", dev()).unwrap();
}

#[test]
fn a_takeover_closes_the_windows_before_the_freeze_starts() {
    let bench = Bench::empty("freeze-takeover", LONG);
    bench.up("dev", json!({"display": true}));
    bench.target_up("t1", "peer.yaml");
    let since = now(&bench);
    let taken = bench.call("env.takeover", dev()).unwrap();
    assert_eq!(taken["checkpoint"], "c1", "{taken}");
    assert_eq!(taken["warnings"], json!([]));
    assert_closed_before_the_freeze(&bench, since);
}

#[test]
fn a_takeover_keeps_no_state_and_freezes_nothing_when_a_window_cannot_be_closed() {
    let bench = Bench::empty("stuck-takeover", LONG);
    bench.up("dev", json!({"display": true}));
    bench.target_up("t1", "peer.yaml");
    refuse_to_close(&bench, Peer);
    let taken = bench.call("env.takeover", dev()).unwrap();
    // The checkpoint is what fails; a takeover goes on without one.
    assert_eq!(taken["owner"], "user");
    assert_eq!(taken["checkpoint"], Value::Null);
    assert_eq!(taken["warnings"].as_array().unwrap().len(), 1, "{taken}");
    assert!(bench.helpers.freezes().is_empty());
}

#[test]
fn a_handback_closes_the_windows_before_the_freeze_starts() {
    let bench = Bench::new(Peer, "freeze-handback");
    open_both(&bench);
    let since = now(&bench);
    let back = bench.call("env.handback", dev()).unwrap();
    assert_eq!(back["owner"], "agent");
    assert_eq!(back["checkpoint"], "c2");
    assert_closed_before_the_freeze(&bench, since);
}

#[test]
fn a_handback_freezes_nothing_when_a_window_cannot_be_closed() {
    let bench = Bench::new(Peer, "stuck-handback");
    open_both(&bench);
    refuse_to_close(&bench, Workspace);
    let frozen = bench.helpers.freezes().len();
    bench.call("env.handback", dev()).unwrap_err();
    assert_eq!(bench.helpers.freezes().len(), frozen);
    assert_eq!(bench.owner(), "user");
}

const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n";
const CHECKED: &str = "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";

/// A bench that can also run verdicts and comparisons.
fn verifying(tag: &str) -> Bench {
    let driver = Arc::new(FakeTarget::new());
    driver.set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
    driver.set_work_file("/work/images/a.img", &[7u8; 8192]);
    let bench = Bench::with_config(Peer, tag, LONG, |config| {
        val_support::write_runtime_key(&config.home);
        config.executor = ValExecutor::new(&val_support::sample_diff_json());
        config.target_driver = Some(driver);
    });
    fs::write(bench.fixture.repo.join("target.yaml"), CHECKED).unwrap();
    fs::write(bench.fixture.repo.join("check.yaml"), CHECK).unwrap();
    bench
}

/// Start a job and wait for its end.
fn job(bench: &Bench, method: &str, params: Value) -> Value {
    let started = bench.call(method, params).unwrap();
    let id = started["job"].as_str().expect("a job").to_string();
    result(&bench.client.wait_job(&id, 50)).clone()
}

#[test]
fn a_verdict_closes_the_windows_before_the_freeze_of_its_save_point_starts() {
    let bench = verifying("freeze-verify");
    open_both(&bench);
    let since = now(&bench);
    let ended = job(
        &bench,
        "verify.run",
        json!({"env": "dev", "file": "check.yaml"}),
    );
    assert_eq!(ended["result"]["verdict"], "pass", "{ended}");
    assert_closed_before_the_freeze(&bench, since);
    let kept = bench.call("env.checkpoints", dev()).unwrap();
    assert_eq!(kept["checkpoints"].as_array().unwrap().len(), 2, "{kept}");
}

#[test]
fn a_verdict_has_no_save_point_and_freezes_nothing_when_a_window_cannot_be_closed() {
    let bench = verifying("stuck-verify");
    open_both(&bench);
    refuse_to_close(&bench, Peer);
    let frozen = bench.helpers.freezes().len();
    let ended = job(
        &bench,
        "verify.run",
        json!({"env": "dev", "file": "check.yaml"}),
    );
    // The save point is what fails: a verdict goes on and says so.
    assert_eq!(ended["result"]["verdict"], "pass", "{ended}");
    assert_eq!(bench.helpers.freezes().len(), frozen);
    let kept = bench.call("env.checkpoints", dev()).unwrap();
    assert_eq!(kept["checkpoints"].as_array().unwrap().len(), 1, "{kept}");
}

#[test]
fn a_comparison_closes_the_windows_before_the_freeze_of_its_snapshot_starts() {
    let bench = verifying("freeze-diff");
    open_both(&bench);
    let since = now(&bench);
    let ended = job(&bench, "env.diff", dev());
    assert_eq!(ended["state"], "succeeded", "{ended}");
    assert_closed_before_the_freeze(&bench, since);
}

#[test]
fn a_comparison_fails_without_a_freeze_when_a_window_cannot_be_closed() {
    let bench = verifying("stuck-diff");
    open_both(&bench);
    refuse_to_close(&bench, Peer);
    let frozen = bench.helpers.freezes().len();
    let ended = job(&bench, "env.diff", dev());
    assert_eq!(ended["state"], "failed", "{ended}");
    assert_eq!(bench.helpers.freezes().len(), frozen);
}

/// `review.diff` compares the disks of two checkpoints. It takes no
/// snapshot of the workspace, so there is nothing a window could be in the
/// way of; the freeze is that of the checkpoint it compares.
#[test]
fn a_review_comparison_reads_a_checkpoint_made_after_the_windows_were_closed() {
    let bench = verifying("freeze-review");
    open_both(&bench);
    let since = now(&bench);
    let node = bench.call("env.checkpoint", dev()).unwrap()["checkpoint"].clone();
    assert_closed_before_the_freeze(&bench, since);
    open_both(&bench);
    let since = now(&bench);
    let ended = job(&bench, "review.diff", json!({"env": "dev", "node": node}));
    assert_eq!(ended["state"], "succeeded", "{ended}");
    assert!(bench.helpers.freezes().iter().all(|place| *place < since));
    for machine in BOTH {
        assert!(closed_at(&bench, machine, since).is_empty());
        assert_eq!(bench.gate(machine), WindowGate::Open);
    }
}

#[test]
fn a_workspace_without_a_window_is_frozen_and_stopped_with_no_window_command() {
    let bench = Bench::empty("no-window", LONG);
    bench.up("dev", json!({}));
    bench.call("env.checkpoint", dev()).unwrap();
    bench.call("env.takeover", dev()).unwrap();
    bench.call("env.handback", dev()).unwrap();
    bench
        .call("env.restore", json!({"env": "dev", "checkpoint": "c1"}))
        .unwrap();
    bench.call("env.reset", dev()).unwrap();
    bench.call("env.down", dev()).unwrap();
    bench.call("env.rm", dev()).unwrap();
    assert_eq!(bench.helpers.freezes().len(), 3);
    assert!(bench.helpers.window_commands("dev").is_empty());
}

// ---- Acceptance 6: closed before the stop.

fn disk(bench: &Bench) -> std::path::PathBuf {
    bench.fixture.home.path().join("workspaces/dev/vm-disk.img")
}

/// Where `machine`'s helper was told to stop, after line `since`.
fn stopped_at(bench: &Bench, machine: Machine, since: usize) -> Option<usize> {
    bench
        .helpers
        .places(|line| line["who"] == machine.helper() && line["got"]["cmd"] == "stop")
        .into_iter()
        .find(|place| *place >= since)
}

/// `env.restore` and `env.reset`: the method, its parameters, and the disk
/// after it.
fn replacing() -> [(&'static str, Value, &'static [u8]); 2] {
    [
        (
            "env.restore",
            json!({"env": "dev", "checkpoint": "c1"}),
            b"as it was",
        ),
        ("env.reset", dev(), b"disk"),
    ]
}

/// The user controls `dev` with both windows open; checkpoint `c1` has "as
/// it was" on the disk, which now has "as it is".
fn with_a_changed_disk(tag: &str, timeout: Duration) -> Bench {
    let bench = Bench::empty(tag, timeout);
    bench.up("dev", json!({"display": true}));
    bench.target_up("t1", "peer.yaml");
    fs::write(disk(&bench), b"as it was").unwrap();
    bench.take_over();
    fs::write(disk(&bench), b"as it is").unwrap();
    open_both(&bench);
    bench
}

#[test]
fn a_disk_is_replaced_after_the_windows_were_closed_and_nothing_is_opened_again() {
    for (method, params, after) in replacing() {
        let bench = with_a_changed_disk(&format!("replace-{method}"), LONG);
        let since = now(&bench);
        bench.call(method, params).unwrap();
        for machine in BOTH {
            let closed = closed_at(&bench, machine, since);
            let stopped = stopped_at(&bench, machine, since).expect("stopped");
            assert_eq!(closed.len(), 1, "{method} {machine:?}");
            assert!(closed[0] < stopped, "{method} {machine:?}");
            assert_not_reopened(&bench, machine, since);
            assert_eq!(bench.ledger().inputs(&machine.key()), 0);
        }
        assert_eq!(fs::read(disk(&bench)).unwrap(), after, "{method}");
        // The machine that came up is another one, with no window.
        assert!(!bench.seen(Workspace).open);
        assert_eq!(bench.seen(Workspace).seq, 0);
    }
}

#[test]
fn a_disk_is_not_touched_and_nothing_stops_when_a_window_cannot_be_closed() {
    for (method, params, _) in replacing() {
        for machine in BOTH {
            let tag = format!("stuck-{method}-{}", machine.helper());
            let bench = with_a_changed_disk(&tag, LONG);
            let since = now(&bench);
            refuse_to_close(&bench, machine);
            let error = bench.call(method, params.clone()).unwrap_err();
            assert_eq!(error["code"], "SYSEMBLE_INTERNAL", "{method}: {error}");
            for machine in BOTH {
                assert_eq!(stopped_at(&bench, machine, since), None, "{method}");
            }
            assert_eq!(fs::read(disk(&bench)).unwrap(), b"as it is", "{method}");
            let status = bench.call("env.status", dev()).unwrap();
            assert_eq!(status["state"], "ready", "{status}");
            assert_eq!(status["display"]["window_known"], true, "{status}");
        }
    }
}

/// The ways to stop: the method, its parameters, and the machines it stops.
fn stopping() -> [(&'static str, Value, &'static [Machine]); 3] {
    [
        ("env.down", dev(), &BOTH),
        ("env.rm", dev(), &BOTH),
        ("target.down", to_t1(json!({"keep": true})), &[Peer]),
    ]
}

#[test]
fn a_stop_closes_the_windows_first() {
    for (method, params, machines) in stopping() {
        let bench = Bench::new(Peer, &format!("stop-{method}"));
        open_both(&bench);
        let since = now(&bench);
        bench.call(method, params).unwrap();
        for machine in BOTH {
            let closed = closed_at(&bench, machine, since);
            if machines.contains(&machine) {
                let stopped = stopped_at(&bench, machine, since).expect("stopped");
                assert_eq!(closed.len(), 1, "{method} {machine:?}");
                assert!(closed[0] < stopped, "{method} {machine:?}");
                assert_not_reopened(&bench, machine, since);
            } else {
                // The workspace's own window has nothing to do with it.
                assert!(closed.is_empty(), "{method} {machine:?}");
                assert_eq!(stopped_at(&bench, machine, since), None);
                assert_eq!(bench.gate(machine), WindowGate::Open);
            }
        }
    }
}

#[test]
fn a_stop_goes_on_when_a_window_cannot_be_closed() {
    let refused = json!({"cmd": "window", "match": {"action": "close"}, "error": "stuck"});
    let silent = json!({"cmd": "window", "match": {"action": "close"}, "never": true});
    for (index, rule) in [refused, silent].into_iter().enumerate() {
        for (method, params, machines) in stopping() {
            let tag = format!("stop-stuck-{index}-{method}");
            let bench = Bench::with(Peer, &tag, Duration::from_secs(1));
            open_both(&bench);
            for machine in BOTH {
                bench.helpers.rule(machine.helper(), rule.clone());
            }
            let since = now(&bench);
            bench.call(method, params).unwrap();
            for machine in machines {
                assert!(stopped_at(&bench, *machine, since).is_some(), "{method}");
                // The gate is that of a machine that does not run.
                assert_eq!(bench.gate(*machine), WindowGate::Closed);
                assert_not_reopened(&bench, *machine, since);
            }
        }
    }
}

#[test]
fn a_stop_that_fails_too_gives_the_error_of_the_stop() {
    let bench = Bench::new(Workspace, "stop-fails");
    bench.open(Workspace);
    refuse_to_close(&bench, Workspace);
    // The record of the stopped workspace cannot be put in its place.
    let record = bench
        .fixture
        .home
        .path()
        .join("workspaces/dev/workspace.json");
    fs::remove_file(&record).unwrap();
    fs::create_dir(&record).unwrap();
    let error = bench.call("env.down", dev()).unwrap_err();
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("workspace.json"), "{error}");
}

// ---- Acceptance 4: `target.input` while a window command has no result.

fn assert_beside_a_window(refused: Result<Value, Value>) {
    let error = refused.expect_err("refused");
    assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
    assert_eq!(error["next"], "在窗口里操作，或先关窗口", "{error}");
}

/// How many commands of these the target has received.
fn keyed(bench: &Bench) -> usize {
    let sent = ["keys", "pointer"];
    bench
        .helpers
        .received("dev.t1")
        .iter()
        .filter(|command| sent.contains(&command["cmd"].as_str().unwrap()))
        .count()
}

#[test]
fn input_is_refused_while_an_open_is_in_flight_whatever_a_status_says() {
    let bench = Bench::new(Peer, "input-in-flight");
    bench
        .helpers
        .rule("dev.t1", json!({"cmd": "window", "until": "go"}));
    let answer = bench.open_apart(Peer);
    bench.until_received(Peer, 1);
    let (_, window) = bench.status(Peer);
    assert_eq!(window["open"], false, "{window}");
    assert_eq!(bench.gate(Peer), WindowGate::Pending);
    assert_beside_a_window(bench.input_as("user", json!({"text": "a"})));
    assert_beside_a_window(bench.input_as("user", json!({"keys": ["enter"]})));
    assert_eq!(keyed(&bench), 0);
    bench.helpers.let_go("go");
    answer.recv_timeout(LONG).unwrap().unwrap();
}

#[test]
fn input_is_refused_after_an_open_timed_out_until_the_window_is_closed() {
    let bench = Bench::with(Peer, "input-late", Duration::from_secs(1));
    bench
        .helpers
        .rule("dev.t1", json!({"cmd": "window", "until": "go"}));
    let error = bench
        .ask(Peer, json!({"action": "open"}), Lang::En)
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
    assert_eq!(bench.status(Peer).1["open"], false);
    assert_eq!(bench.gate(Peer), WindowGate::Pending);
    assert_beside_a_window(bench.input_as("user", json!({"text": "a"})));
    bench.helpers.let_go("go");
    bench.until("the late receipt opens the gate", || {
        bench.gate(Peer) == WindowGate::Open
    });
    assert_beside_a_window(bench.input_as("user", json!({"text": "a"})));
    bench.window(Peer, json!({"action": "close"}));
    assert_eq!(keyed(&bench), 0);
    bench.input_as("user", json!({"text": "a"})).unwrap();
    assert_eq!(keyed(&bench), 1);
}

#[test]
fn a_target_stopped_with_a_pending_command_takes_the_first_input_when_it_is_back() {
    let bench = Bench::with(Peer, "input-restart", Duration::from_secs(1));
    // Neither the open nor the close before the stop is answered.
    bench.helpers.rule(
        "dev.t1",
        json!({"cmd": "window", "never": true, "keep": true}),
    );
    bench
        .ask(Peer, json!({"action": "open"}), Lang::En)
        .unwrap_err();
    assert_eq!(bench.gate(Peer), WindowGate::Pending);
    bench
        .call("target.down", to_t1(json!({"keep": true})))
        .unwrap();
    bench.call("target.up", to_t1(json!({}))).unwrap();
    assert_eq!(bench.gate(Peer), WindowGate::Closed);
    assert_eq!(bench.ledger().inputs(&Peer.key()), 0);
    bench.input_as("user", json!({"text": "a"})).unwrap();
}

// ---- Acceptance 7: the handback.

/// A place in a request where it stops until the test lets it go on.
struct Stop {
    reached: Mutex<mpsc::Receiver<()>>,
    go_on: mpsc::Sender<()>,
}

impl Stop {
    fn new() -> (Self, impl Fn() + Send + Sync + 'static) {
        let (arrived, reached) = mpsc::channel();
        let (go_on, wait) = mpsc::channel();
        let (arrived, wait) = (Mutex::new(arrived), Mutex::new(wait));
        let stop = Self {
            reached: Mutex::new(reached),
            go_on,
        };
        (stop, move || {
            let _ = arrived.lock().unwrap().send(());
            // The test ending is a way to go on too.
            let _ = wait.lock().unwrap().recv();
        })
    }

    fn wait(&self) {
        self.reached.lock().unwrap().recv_timeout(LONG).unwrap();
    }

    fn go_on(&self) {
        self.go_on.send(()).unwrap();
    }
}

#[test]
fn the_agent_is_not_refused_between_getting_control_and_the_end_of_the_handback() {
    let (stop, hook) = Stop::new();
    let bench = Bench::with_config(Peer, "back-gap", LONG, |config| {
        config.handback_written = Some(Arc::new(hook));
    });
    open_both(&bench);
    let back = bench.call_apart("env.handback", dev());
    stop.wait();
    assert_eq!(bench.owner(), "agent");
    // The gates are still held.
    for machine in BOTH {
        assert_eq!(bench.gate(machine), WindowGate::Pending);
        assert!(!bench.seen(machine).open);
    }
    for what in [
        json!({"text": "a"}),
        json!({"keys": ["enter"]}),
        json!({"pointer": ["click:10,10"]}),
    ] {
        bench.input_as("agent", what).unwrap();
    }
    assert_eq!(keyed(&bench), 3);
    assert!(back.try_recv().is_err());
    stop.go_on();
    let back = back.recv_timeout(LONG).unwrap().unwrap();
    assert_eq!(back["owner"], "agent");
    assert_eq!(back["warnings"], json!([]));
    for machine in BOTH {
        assert_eq!(bench.gate(machine), WindowGate::Closed);
    }
    bench.input_as("agent", json!({"text": "a"})).unwrap();
}

#[test]
fn handing_back_what_the_agent_has_leaves_no_gate_pending() {
    let bench = Bench::empty("back-nothing", LONG);
    bench.up("dev", json!({"display": true}));
    bench.target_up("t1", "peer.yaml");
    let back = bench.call("env.handback", dev()).unwrap();
    assert_eq!(back["owner"], "agent");
    assert_eq!(back["checkpoint"], Value::Null);
    for machine in BOTH {
        assert_eq!(bench.gate(machine), WindowGate::Closed);
        assert_eq!(closed_at(&bench, machine, 0).len(), 1);
    }
    assert!(bench.helpers.freezes().is_empty());
}

#[test]
fn a_discarding_handback_that_fails_at_its_freeze_leaves_no_gate_pending() {
    let bench = Bench::new(Peer, "back-early");
    open_both(&bench);
    // The handback's own close is answered; the one before its freeze, the
    // next, is not carried out.
    bench.helpers.rule(
        "dev.t1",
        json!({"cmd": "window", "match": {"id": 4}, "error": "stuck"}),
    );
    let frozen = bench.helpers.freezes().len();
    let error = bench
        .call("env.handback", json!({"env": "dev", "discard": true}))
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_INTERNAL", "{error}");
    assert_eq!(bench.helpers.window_commands("dev.t1").len(), 4);
    assert_eq!(bench.helpers.freezes().len(), frozen);
    assert_eq!(bench.owner(), "user");
    for machine in BOTH {
        assert_eq!(bench.gate(machine), WindowGate::Closed);
    }
    // Everything works on from there.
    bench.input_as("user", json!({"text": "a"})).unwrap();
    open_both(&bench);
}

#[test]
fn a_discarding_handback_with_nothing_to_go_back_to_leaves_no_gate_pending() {
    let bench = Bench::new(Peer, "back-no-before");
    fs::remove_dir_all(
        bench
            .fixture
            .home
            .path()
            .join("workspaces/dev/checkpoints/c1"),
    )
    .unwrap();
    let error = bench
        .call("env.handback", json!({"env": "dev", "discard": true}))
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_NOT_FOUND", "{error}");
    for machine in BOTH {
        assert_eq!(bench.gate(machine), WindowGate::Closed);
    }
}

#[test]
fn a_discarding_handback_puts_the_disk_back_and_leaves_no_gate_pending() {
    let bench = with_a_changed_disk("back-discard", LONG);
    let since = now(&bench);
    let back = bench
        .call("env.handback", json!({"env": "dev", "discard": true}))
        .unwrap();
    assert_eq!(back["owner"], "agent");
    assert_eq!(fs::read(disk(&bench)).unwrap(), b"as it was");
    assert_not_reopened(&bench, Workspace, since);
}

#[test]
fn the_user_keeps_control_when_a_window_cannot_be_closed() {
    for machine in BOTH {
        let bench = Bench::new(Peer, &format!("back-stuck-{}", machine.helper()));
        open_both(&bench);
        refuse_to_close(&bench, machine);
        let error = bench.call("env.handback", dev()).unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_INTERNAL", "{error}");
        assert_eq!(bench.owner(), "user");
        // Each gate is what its window is: one was closed, one was not.
        for each in BOTH {
            let expected = if each == machine {
                WindowGate::Open
            } else {
                WindowGate::Closed
            };
            assert_eq!(bench.gate(each), expected);
        }
    }
}

#[test]
fn the_user_keeps_control_when_a_close_is_not_answered() {
    let bench = Bench::with(Peer, "back-silent", Duration::from_secs(1));
    open_both(&bench);
    bench
        .helpers
        .rule("dev.t1", json!({"cmd": "window", "never": true}));
    let error = bench.call("env.handback", dev()).unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
    assert!(error["next"].as_str().unwrap().contains("env down"));
    assert_eq!(bench.owner(), "user");
    assert_eq!(bench.gate(Workspace), WindowGate::Closed);
    // What the last state says, not pending.
    assert_eq!(bench.gate(Peer), WindowGate::Open);
}

#[test]
fn during_a_handback_no_window_opens_and_no_input_of_the_users_enters() {
    let (stop, hook) = Stop::new();
    let bench = Bench::new(Peer, "back-during");
    open_both(&bench);
    // After the receipts of the closes, before control is written.
    bench.freezes.set_before_freeze(hook);
    let back = bench.call_apart("env.handback", dev());
    stop.wait();
    assert_eq!(bench.owner(), "user");
    for machine in BOTH {
        assert!(!closed_at(&bench, machine, 0).is_empty());
        assert!(!bench.seen(machine).open);
        assert_eq!(bench.gate(machine), WindowGate::Pending);
        let opened = bench.helpers.app_commands(machine.helper()).len();
        let error = bench
            .ask(machine, json!({"action": "open"}), Lang::En)
            .unwrap_err();
        assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
        assert_eq!(bench.helpers.app_commands(machine.helper()).len(), opened);
    }
    // The freeze keeps every new request out by itself; the gate alone
    // would too.
    let error = bench
        .input_as("user", json!({"text": "a"}))
        .expect_err("refused");
    assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
    assert!(bench.ledger().enter_input(&Peer.key()).is_err());
    assert_eq!(keyed(&bench), 0);
    stop.go_on();
    back.recv_timeout(LONG).unwrap().unwrap();
    assert_eq!(bench.owner(), "agent");
}

/// A supervisor of its own, so that a test can give it a history of its own
/// making. The workspaces `dev` and `ops` run; the user controls `dev`.
struct Alone {
    supervisor: Arc<Supervisor>,
    helpers: ScriptedHelper,
    fixture: Fixture,
}

impl Alone {
    fn new(
        tag: &str,
        write: impl FnMut(OplogEntry) -> Result<(), String> + Send + 'static,
    ) -> Self {
        let fixture = Fixture::new(tag);
        let helpers = ScriptedHelper::install(fixture.home.path());
        let mut config = fixture.config().with_helper(helpers.program());
        config.display_without_desktop = true;
        let supervisor = Supervisor::new(config).unwrap();
        // The first history counts.
        supervisor.windows().attach_history(write);
        let oplog = Oplog::open(fixture.home.path().join("oplog")).unwrap();
        supervisor.attach_oplog(Arc::new(oplog));
        let alone = Self {
            supervisor,
            helpers,
            fixture,
        };
        for name in ["dev", "ops"] {
            alone.up(name);
        }
        let params = serde_json::from_value(dev()).unwrap();
        alone.supervisor.takeover(&params, "s").unwrap();
        alone
    }

    fn up(&self, name: &str) {
        let params = json!({"name": name, "display": true,
            "repo": self.fixture.repo.display().to_string()});
        let up = self
            .supervisor
            .up(serde_json::from_value(params).unwrap(), "s", "/tmp")
            .unwrap();
        let ended = self
            .supervisor
            .jobs
            .wait(&up.job, LONG, &self.supervisor)
            .unwrap();
        let ended = serde_json::to_value(ended).unwrap();
        assert_eq!(ended["state"], "succeeded", "{ended}");
    }

    /// The user opens the window: its record comes when it is closed.
    fn open(&self) {
        let params = serde_json::from_value(json!({"env": "dev", "action": "open"})).unwrap();
        self.supervisor.env_window(&params, Lang::En).unwrap();
    }

    fn hand_back(&self) -> Vec<String> {
        let params = serde_json::from_value(dev()).unwrap();
        self.supervisor.handback(&params, "s").unwrap().warnings
    }

    /// Without the one that is about the host: a Linux file system that cannot
    /// share blocks, as `/tmp` often is, has the checkpoints copied.
    fn warnings(&self, env: &str) -> Vec<String> {
        let params = serde_json::from_value(json!({"env": env})).unwrap();
        let mut warnings = self.supervisor.status(&params, "s").unwrap().warnings;
        if cfg!(target_os = "linux") {
            warnings.retain(|warning| !warning.contains("cannot share blocks between files"));
        }
        warnings
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        self.supervisor.shutdown();
    }
}

#[test]
fn a_handback_returns_after_its_own_records_are_written_whatever_others_queue() {
    let written: Arc<Mutex<Vec<OplogEntry>>> = Arc::default();
    let (let_go, stuck) = mpsc::channel::<()>();
    let alone = Alone::new("back-history", {
        let written = Arc::clone(&written);
        move |entry| {
            let own = entry.target == "dev";
            if own {
                // A slow disk.
                std::thread::sleep(Duration::from_millis(300));
            } else if written.lock().unwrap().iter().any(|e| e.target == "dev") {
                // What comes after is never done while the test looks.
                let _ = stuck.recv();
            }
            written.lock().unwrap().push(entry);
            Ok(())
        }
    });
    alone.open();
    for round in 0..200 {
        alone.helpers.event(
            "ops",
            json!({"kind": "typed", "cause": "window", "chars": round, "after_ms": round * 10}),
        );
    }
    assert!(wait_until(LONG, || !written.lock().unwrap().is_empty()));
    assert_eq!(alone.hand_back(), Vec::<String>::new());
    let summaries: Vec<String> = written
        .lock()
        .unwrap()
        .iter()
        .filter(|entry| entry.target == "dev")
        .map(|entry| entry.summary.clone())
        .collect();
    assert_eq!(summaries, ["window closed (handback)"]);
    drop(let_go);
}

#[test]
fn a_handback_goes_on_with_a_warning_when_its_records_take_too_long() {
    let (let_go, stuck) = mpsc::channel::<()>();
    let written = Arc::new(AtomicBool::new(false));
    let alone = Alone::new("back-slow", {
        let written = Arc::clone(&written);
        move |_| {
            let _ = stuck.recv();
            written.store(true, Ordering::SeqCst);
            Ok(())
        }
    });
    alone.open();
    let started = Instant::now();
    let warnings = alone.hand_back();
    assert!(started.elapsed() >= Duration::from_secs(2));
    assert!(!written.load(Ordering::SeqCst));
    // No language was stated.
    assert_eq!(warnings, ["收起窗口的记录还没有写进历史，稍后写入"]);
    assert!(!has_chinese(sysemble_api::i18n::tr(Lang::En, &warnings[0])));
    drop(let_go);
    assert!(wait_until(LONG, || written.load(Ordering::SeqCst)));
}

#[test]
fn a_record_that_cannot_be_written_holds_up_nothing_and_is_reported_once() {
    let written: Arc<Mutex<Vec<String>>> = Arc::default();
    let alone = Alone::new("back-lost", {
        let written = Arc::clone(&written);
        move |entry| {
            if entry.target == "dev" {
                return Err("the disk is full".to_string());
            }
            written.lock().unwrap().push(entry.summary);
            Ok(())
        }
    });
    alone.open();
    assert_eq!(alone.hand_back(), Vec::<String>::new());
    // The writer goes on with what comes after.
    alone.helpers.event(
        "ops",
        json!({"kind": "typed", "cause": "window", "chars": 312}),
    );
    assert!(wait_until(LONG, || written.lock().unwrap().len() == 1));
    assert_eq!(alone.warnings("ops"), ["有 1 条窗口记录没有写进历史"]);
    assert_eq!(alone.warnings("dev"), Vec::<String>::new());
}

#[test]
fn what_a_stop_at_the_end_of_the_runtime_causes_is_in_the_history() {
    let bench = Bench::new(Peer, "end");
    open_both(&bench);
    for machine in BOTH {
        let mut events: Vec<Value> = (1..=20)
            .map(|chars| json!({"kind": "typed", "cause": "window", "chars": chars}))
            .collect();
        events.push(json!({"kind": "close", "cause": "system"}));
        bench
            .helpers
            .rule(machine.helper(), json!({"cmd": "stop", "events": events}));
    }
    bench.runtime.shutdown();
    // Read at once: nothing is waited for here.
    let lines = oplog(bench.fixture.home.path());
    for (machine, start) in [(Workspace, ""), (Peer, "t1: ")] {
        let summaries: Vec<&str> = lines
            .iter()
            .filter(|line| line["method"] == machine.method() && line["job"].is_null())
            .filter(|line| line["session"] == "system" || line["session"] == "ui:window")
            .map(|line| line["summary"].as_str().unwrap())
            .collect();
        assert_eq!(summaries.len(), 21, "{summaries:?}");
        assert_eq!(summaries[0], format!("{start}typed 1 characters"));
        assert_eq!(
            summaries[20],
            format!("{start}window closed (by the runtime)")
        );
    }
}

// ---- Acceptance 8: the gate of the input.

/// Every kind of input that goes to the keyboard or the pointer.
fn inputs() -> [Value; 3] {
    [
        json!({"text": "a"}),
        json!({"keys": ["enter"]}),
        json!({"pointer": ["click:10,10"]}),
    ]
}

/// Start an input that the target takes in only when the file `sent` is
/// there, and wait until it is on its way.
fn long_input(bench: &Bench) -> mpsc::Receiver<Result<Value, Value>> {
    bench
        .helpers
        .rule("dev.t1", json!({"cmd": "keys", "until": "sent"}));
    let answer = bench.call_apart("target.input", to_t1(json!({"text": "hello"})));
    bench.until("the keys are on their way", || keyed(bench) == 1);
    assert_eq!(bench.ledger().inputs(&Peer.key()), 1);
    answer
}

/// Where the target said that the keys were sent.
fn sent_at(bench: &Bench) -> usize {
    bench
        .helpers
        .places(|line| line["who"] == "dev.t1" && line["sent"]["cmd"] == "keys")[0]
}

#[test]
fn an_input_longer_than_the_wait_makes_an_open_busy_and_is_not_cancelled() {
    // The real limit of ten seconds, once.
    let bench = Bench::with_config(Peer, "input-long", LONG, |config| {
        config.window_input_wait = Duration::from_secs(10);
    });
    let input = long_input(&bench);
    let started = Instant::now();
    let error = bench
        .ask(Peer, json!({"action": "open"}), Lang::En)
        .unwrap_err();
    assert!(started.elapsed() >= Duration::from_secs(10));
    assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("still being sent"),
        "{error}"
    );
    assert!(bench.helpers.app_commands("dev.t1").is_empty());
    assert!(input.try_recv().is_err());
    bench.helpers.let_go("sent");
    let answer = input.recv_timeout(LONG).unwrap().unwrap();
    assert_eq!(answer["sent"], 5, "{answer}");
    assert_eq!(bench.open(Peer), state(true, false));
}

#[test]
fn a_window_command_is_sent_only_after_the_input_that_was_on_its_way() {
    for action in ["open", "close"] {
        let bench = Bench::new(Peer, &format!("input-then-{action}"));
        let input = long_input(&bench);
        let (sender, answer) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _ = sender.send(bench.ask(Peer, json!({"action": action}), Lang::En));
            });
            bench.until_running("target.window");
            assert!(bench.helpers.app_commands("dev.t1").is_empty());
            bench.helpers.let_go("sent");
            answer.recv_timeout(LONG).unwrap().unwrap();
        });
        input.recv_timeout(LONG).unwrap().unwrap();
        let commanded = bench.helpers.places(|line| {
            line["who"] == "dev.t1"
                && line["got"]["cmd"] == "window"
                && line["got"]["cause"] == "app"
        });
        assert_eq!(commanded.len(), 1);
        assert!(sent_at(&bench) < commanded[0], "{action}");
    }
}

#[test]
fn an_input_that_fails_or_whose_caller_has_gone_is_no_longer_counted() {
    let bench = Bench::new(Peer, "input-over");
    bench
        .helpers
        .rule("dev.t1", json!({"cmd": "keys", "error": "no"}));
    bench
        .input_as("user", json!({"text": "a"}))
        .expect_err("the target refused the keys");
    assert_eq!(bench.ledger().inputs(&Peer.key()), 0);

    bench
        .helpers
        .rule("dev.t1", json!({"cmd": "keys", "until": "sent"}));
    let mut stream = UnixStream::connect(bench.runtime.socket_path()).unwrap();
    let request = json!({
        "v": 11, "id": "gone", "method": "target.input",
        "params": to_t1(json!({"text": "hello"})),
        "client": {"cli": "test", "session": "s-test", "agent": "test", "cwd": "/tmp",
            "actor": "user"}
    });
    stream.write_all(format!("{request}\n").as_bytes()).unwrap();
    bench.until("the input is counted", || {
        keyed(&bench) == 2 && bench.ledger().inputs(&Peer.key()) == 1
    });
    drop(stream);
    bench.helpers.let_go("sent");
    bench.until("the input is over", || {
        bench.ledger().inputs(&Peer.key()) == 0
    });
    bench.open(Peer);
}

#[test]
fn beside_an_open_window_only_the_serial_port_takes_input() {
    let bench = Bench::new(Peer, "input-beside");
    // No window yet: everything goes in, and nothing is left counted.
    for what in inputs() {
        bench.input_as("user", what).unwrap();
        assert_eq!(bench.ledger().inputs(&Peer.key()), 0);
    }
    assert_eq!(keyed(&bench), 3);
    // Another machine's window is not in the way.
    bench.open(Workspace);
    bench.input_as("user", json!({"text": "a"})).unwrap();
    bench.open(Peer);
    for what in inputs() {
        assert_beside_a_window(bench.input_as("user", what));
    }
    let english = bench
        .client
        .call_in_lang("target.input", to_t1(json!({"text": "a"})), "en")["error"]
        .clone();
    assert_eq!(
        english["next"],
        "operate in the window, or close the window first"
    );
    assert!(!has_chinese(english["message"].as_str().unwrap()));
    assert_eq!(keyed(&bench), 4);
    let answer = bench
        .input_as("user", json!({"text": "root\n", "to": "serial"}))
        .unwrap();
    assert_eq!(answer["to"], "serial", "{answer}");
    // The user closes the window with its button: no request is needed.
    bench
        .helpers
        .event("dev.t1", json!({"kind": "close", "cause": "window"}));
    bench.until("the gate closes", || bench.gate(Peer) == WindowGate::Closed);
    bench.input_as("user", json!({"text": "a"})).unwrap();
}

#[test]
fn an_input_of_the_users_is_refused_between_the_close_and_the_new_owner() {
    let bench = Bench::new(Peer, "input-during");
    bench.open(Peer);
    // The target's close is done and the workspace's is not: the handback
    // waits, before its freeze, and holds no slot of the workspace.
    bench
        .helpers
        .rule("dev", json!({"cmd": "window", "until": "go"}));
    let back = bench.call_apart("env.handback", dev());
    bench.until("the target's window is closed", || !bench.seen(Peer).open);
    assert_eq!(closed_at(&bench, Peer, 0).len(), 2);
    assert_eq!(bench.owner(), "user");
    for what in inputs() {
        assert_beside_a_window(bench.input_as("user", what));
    }
    assert_eq!(keyed(&bench), 0);
    assert!(back.try_recv().is_err());
    bench.helpers.let_go("go");
    back.recv_timeout(LONG).unwrap().unwrap();
    for what in inputs() {
        bench.input_as("agent", what).unwrap();
    }
    assert_eq!(keyed(&bench), 3);
}

#[test]
fn a_handback_waits_for_the_input_that_was_on_its_way() {
    let bench = Bench::new(Peer, "input-then-back");
    let input = long_input(&bench);
    let since = now(&bench);
    let back = bench.call_apart("env.handback", dev());
    // Held already, so that nothing new enters while it waits.
    bench.until("the gate is held", || {
        bench.gate(Peer) == WindowGate::Pending
    });
    assert!(closed_at(&bench, Peer, since).is_empty());
    assert_eq!(bench.owner(), "user");
    bench.helpers.let_go("sent");
    input.recv_timeout(LONG).unwrap().unwrap();
    back.recv_timeout(LONG).unwrap().unwrap();
    let closes = bench
        .helpers
        .places(|line| line["who"] == "dev.t1" && line["got"]["cmd"] == "window");
    let closes: Vec<usize> = closes.into_iter().filter(|place| *place >= since).collect();
    assert!(sent_at(&bench) < closes[0]);
    assert_eq!(bench.owner(), "agent");
    bench.input_as("agent", json!({"text": "a"})).unwrap();
}

#[test]
fn a_handback_fails_when_the_input_on_its_way_takes_too_long() {
    let bench = Bench::with(Peer, "input-over-back", Duration::from_secs(1));
    let input = long_input(&bench);
    let since = now(&bench);
    let error = bench
        .call_apart("env.handback", dev())
        .recv_timeout(LONG)
        .unwrap()
        .unwrap_err();
    assert_eq!(error["code"], "SYSEMBLE_BUSY", "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("still being sent"),
        "{error}"
    );
    assert_eq!(bench.owner(), "user");
    for machine in BOTH {
        assert_eq!(bench.gate(machine), WindowGate::Closed);
        assert!(closed_at(&bench, machine, since).is_empty());
    }
    assert!(input.try_recv().is_err());
    bench.helpers.let_go("sent");
    assert_eq!(input.recv_timeout(LONG).unwrap().unwrap()["sent"], 5);
}

// ---- Acceptance 9: the history.

/// The lines of `machine`'s window that no request wrote.
fn records(bench: &Bench, machine: Machine) -> Vec<Value> {
    let mut lines = bench.history(machine.method());
    lines.retain(|line| line["session"] == "ui:window" || line["session"] == "system");
    lines
}

/// Item 32 of 2.7, field by field.
fn assert_record(line: &Value, machine: Machine, kind: &str, cause: &str, sentence: &str) {
    let (session, actor) = match cause {
        "window" => ("ui:window", "user"),
        _ => ("system", "system"),
    };
    let summary = match machine {
        Workspace => sentence.to_string(),
        Peer => format!("t1: {sentence}"),
    };
    let mut line = line.clone();
    let fields = line.as_object_mut().unwrap();
    for own in ["seq", "ts", "prev", "hash"] {
        assert!(fields.remove(own).is_some(), "{own}");
    }
    // Absent and null say the same.
    if let Some(job) = fields.remove("job") {
        assert_eq!(job, Value::Null);
    }
    assert_eq!(
        line,
        json!({
            "session": session,
            "actor": actor,
            "method": machine.method(),
            "target": "dev",
            "params_sha256": params_sha256(&json!({"kind": kind, "cause": cause})),
            "summary": summary,
            "result": "ok",
            "duration_ms": 0,
        })
    );
}

/// What the user does in the window itself, and that it is in the ledger.
fn in_the_window(bench: &Bench, machine: Machine, event: Value) {
    let seq = bench.seen(machine).seq;
    bench.helpers.event(machine.helper(), event);
    bench.until("the event is in", || bench.seen(machine).seq == seq + 1);
    // The record is queued just after the state; the next answer of the
    // same helper comes after both.
    bench.status(machine);
}

#[test]
fn a_record_is_in_the_language_of_the_latest_open() {
    for machine in BOTH {
        let bench = Bench::new(machine, "history-lang");
        for (lang, sentence) in [
            (Lang::En, "window closed (close button)"),
            (Lang::Zh, "窗口关闭了（关闭按钮）"),
        ] {
            bench.ask(machine, json!({"action": "open"}), lang).unwrap();
            in_the_window(&bench, machine, json!({"kind": "close", "cause": "window"}));
            let lines = records(&bench, machine);
            assert_record(lines.last().unwrap(), machine, "close", "window", sentence);
        }
        assert_eq!(records(&bench, machine).len(), 2);
    }
}

#[test]
fn what_a_request_does_has_the_line_of_the_request_and_no_other() {
    for machine in BOTH {
        let bench = Bench::new(machine, "history-app");
        let lines = || bench.history(machine.method()).len();
        bench.open(machine);
        assert_eq!(lines(), 1);
        // Again: one line more, and no event.
        bench.open(machine);
        assert_eq!(lines(), 2);
        bench.window(machine, json!({"action": "open", "fullscreen": true}));
        assert_eq!(lines(), 3);
        // Two changes, one line.
        bench.window(machine, json!({"action": "close"}));
        assert_eq!(lines(), 4);
        assert_eq!(
            bench.helpers.window_events(machine.helper()),
            ["open", "fullscreen_enter", "fullscreen_exit", "close"]
        );
        assert_eq!(bench.ledger().last_record(), 0);
        for line in bench.history(machine.method()) {
            assert_eq!(line["actor"], "user", "{line}");
            assert_eq!(line["session"], "app", "{line}");
            assert_eq!(line["target"], "dev", "{line}");
        }
    }
}

#[test]
fn what_the_user_does_in_the_window_has_one_line_each_and_a_new_size_has_none() {
    for machine in BOTH {
        let bench = Bench::new(machine, "history-user");
        bench.open(machine);
        let done = [
            (
                json!({"kind": "fullscreen_enter", "cause": "window"}),
                "fullscreen entered",
            ),
            (
                json!({"kind": "fullscreen_exit", "cause": "window"}),
                "fullscreen left",
            ),
            (
                json!({"kind": "typed", "cause": "window", "chars": 312}),
                "typed 312 characters",
            ),
            (
                json!({"kind": "type_cancelled", "cause": "window", "chars": 40}),
                "typing cancelled after 40 characters",
            ),
            (
                json!({"kind": "close", "cause": "window"}),
                "window closed (close button)",
            ),
        ];
        for (event, _) in &done {
            in_the_window(&bench, machine, event.clone());
            in_the_window(
                &bench,
                machine,
                json!({"kind": "resize", "window": {"width": 1024, "height": 768}}),
            );
        }
        let lines = records(&bench, machine);
        assert_eq!(lines.len(), done.len(), "{lines:#?}");
        for (line, (event, sentence)) in lines.iter().zip(&done) {
            let kind = event["kind"].as_str().unwrap();
            assert_record(line, machine, kind, "window", sentence);
        }
        // The request's own line, and these: nothing is there twice.
        assert_eq!(bench.history(machine.method()).len(), done.len() + 1);
    }
}

#[test]
fn a_window_the_runtime_closes_has_one_line_that_says_why() {
    let bench = Bench::new(Peer, "history-system");
    let ways = [
        ("env.checkpoint", dev(), "window closed (checkpoint)"),
        (
            "env.restore",
            json!({"env": "dev", "checkpoint": "c1"}),
            "window closed (restore)",
        ),
        ("env.reset", dev(), "window closed (reset)"),
        ("env.handback", dev(), "window closed (handback)"),
        ("env.down", dev(), "window closed (machine stopping)"),
    ];
    for (index, (method, params, sentence)) in ways.into_iter().enumerate() {
        for machine in BOTH {
            // A replaced disk takes the target with it.
            if machine == Peer && bench.ledger().snapshot(&Peer.key()).is_none() {
                bench.target_up("t1", "peer.yaml");
            }
            bench.open(machine);
        }
        bench.call(method, params).unwrap();
        for machine in BOTH {
            let lines = records(&bench, machine);
            assert_eq!(lines.len(), index + 1, "{method}: {lines:#?}");
            assert_record(&lines[index], machine, "close", "system", sentence);
        }
        if method == "env.handback" {
            bench.take_over();
        }
    }
}

#[test]
fn the_history_finds_a_targets_window_by_the_workspace_and_by_the_method() {
    let bench = Bench::new(Peer, "history-query");
    bench.open(Peer);
    in_the_window(&bench, Peer, json!({"kind": "close", "cause": "window"}));
    let ledger = bench.ledger();
    assert!(ledger.wait_record(ledger.last_record(), LONG));
    for filter in [
        json!({"env": "dev"}),
        json!({"method": "target.window"}),
        json!({"env": "dev", "method": "target.window"}),
    ] {
        let found = bench.call("history.query", filter.clone()).unwrap();
        let ours = found["records"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|line| line["summary"] == "t1: window closed (close button)")
            .count();
        assert_eq!(ours, 1, "{filter}: {found}");
    }
    let other = bench
        .call("history.query", json!({"method": "env.window"}))
        .unwrap();
    assert_eq!(other["records"], json!([]));
}
