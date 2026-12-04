//! A detached command that ends on its own must stop showing as running
//! without anyone asking for that job's status.
//!
//! Found by hand on the desktop app: `job.list` answers from stored
//! records, and only `job.status` / `job.logs` / `job.wait` used to ask the
//! guest, so a finished command stayed `running` in the list (and kept the
//! host awake) until a client queried that one job.

mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::exec::UnitResult;
use sysemble_runtime::supervisor::{AwakeState, SleepAssertion, SleepGuard};

/// A sleep guard that can be told to refuse.
struct SwitchableSleep {
    refuse: Arc<AtomicBool>,
}
struct Held;
impl SleepAssertion for Held {}
impl SleepGuard for SwitchableSleep {
    fn acquire(&self) -> Result<Box<dyn SleepAssertion>, String> {
        if self.refuse.load(Ordering::SeqCst) {
            Err("refused by the test".to_string())
        } else {
            Ok(Box::new(Held))
        }
    }
}

/// The state `job.list` reports for one job; `job.status` is never called.
fn listed_state(client: &Client, job: &str) -> String {
    // While the runtime is still taking its recovery inventory the call is
    // refused; that reads as "no state yet".
    let list = client.call("job.list", json!({}));
    list["result"]["jobs"]
        .as_array()
        .and_then(|jobs| jobs.iter().find(|entry| entry["job"] == job))
        .and_then(|entry| entry["state"].as_str())
        .unwrap_or("")
        .to_string()
}

fn detach(client: &Client, argv: Value) -> String {
    let frame = client.call("env.exec", json!({"env":"dev","argv":argv,"detach":true}));
    assert_eq!(error_code(&frame), "", "{frame}");
    frame["result"]["job"].as_str().expect("job id").to_string()
}

#[test]
fn a_finished_detached_command_leaves_running_in_job_list_on_its_own() {
    let fixture = Fixture::new("job-watch-list");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");

    let failing = detach(&client, json!(["sh", "-c", "exit 3"]));
    let passing = detach(&client, json!(["true"]));

    assert!(
        wait_until(Duration::from_secs(30), || {
            listed_state(&client, &failing) == "failed"
                && listed_state(&client, &passing) == "succeeded"
        }),
        "job.list still reports failing={} passing={}",
        listed_state(&client, &failing),
        listed_state(&client, &passing),
    );

    // The record the watcher wrote is the same one a status query returns.
    let status = client.call("job.status", json!({"job":failing}));
    assert_eq!(result(&status)["state"], "failed", "{status}");
    assert_eq!(result(&status)["exit_code"], 3, "{status}");
}

#[test]
fn a_running_detached_command_is_left_alone() {
    let fixture = Fixture::new("job-watch-running");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");

    let job = detach(&client, json!(["sleep", "30"]));
    // Several watcher passes go by; the job must not be ended by them.
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(listed_state(&client, &job), "running");

    let cancel = client.call("job.cancel", json!({"job":job}));
    assert_eq!(result(&cancel)["state"], "cancelled", "{cancel}");
}

#[test]
fn the_host_may_sleep_again_once_the_command_has_ended() {
    let fixture = Fixture::new("job-watch-awake");
    let counters = SleepCounters::default();
    let sleep = Arc::new(AwakeState::new(Box::new(CountingSleep::new(
        counters.clone(),
    ))));
    let runtime = fixture.start_with(fixture.config(), true, false, Some(Arc::clone(&sleep)));
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    assert!(
        wait_until(Duration::from_secs(5), || sleep.active() == 0),
        "the sleep guard is still held after env.up: {}",
        sleep.active()
    );

    let job = detach(&client, json!(["sh", "-c", "sleep 1"]));
    assert_eq!(
        sleep.active(),
        1,
        "a running detached command holds the guard"
    );

    // Nobody asks for this job. The watcher alone must notice the end and
    // release the guard exactly once.
    assert!(
        wait_until(Duration::from_secs(30), || sleep.active() == 0),
        "the sleep guard is still held: active={}",
        sleep.active()
    );
    assert_eq!(counters.active.load(Ordering::SeqCst), 0);
    assert_eq!(listed_state(&client, &job), "succeeded");

    // Asking afterwards, several times and from several paths, must not
    // release it again: an extra release would wrap the counter.
    for _ in 0..3 {
        let _ = client.call("job.status", json!({"job":job}));
        let _ = client.call("job.logs", json!({"job":job}));
        let _ = client.call("job.cancel", json!({"job":job}));
    }
    assert_eq!(sleep.active(), 0);

    // The guard still works for the next command.
    let next = detach(&client, json!(["sleep", "30"]));
    assert_eq!(sleep.active(), 1);
    let cancel = client.call("job.cancel", json!({"job":next}));
    assert_eq!(result(&cancel)["state"], "cancelled", "{cancel}");
    assert_eq!(sleep.active(), 0);
}

#[test]
fn a_job_loaded_from_disk_does_not_release_a_guard_it_never_took() {
    // After a restart the sleep guard starts at zero, while the job records
    // of the previous run are still on disk. Ending such a job must not
    // release a reference this run never took: the counter is unsigned, so
    // one extra release wraps it and the guard is never acquired again.
    let fixture = Fixture::new("job-watch-recover");
    let dir = fixture.home.path().join("jobs").join("jleftover01");
    std::fs::create_dir_all(&dir).unwrap();
    let record = json!({
        "job":"jleftover01","kind":"env.exec --detach","state":"running",
        "env":"gone","created_at":"2026-12-01T00:00:00.000Z",
        "started_at":"2026-12-01T00:00:00.000Z","finished_at":null,
        "exit_code":null,"result":null,"error":null,
        "unit":"sysemble-job-jleftover01","guest":true,"session":"s-test"
    });
    std::fs::write(dir.join("job.json"), serde_json::to_vec(&record).unwrap()).unwrap();

    let counters = SleepCounters::default();
    let sleep = Arc::new(AwakeState::new(Box::new(CountingSleep::new(
        counters.clone(),
    ))));
    let mut config = fixture.config();
    config.sleep = Arc::clone(&sleep);
    let supervisor = sysemble_runtime::Supervisor::new(config).unwrap();
    supervisor.jobs.recover(&supervisor).unwrap();

    let status = supervisor.jobs.status("jleftover01", &supervisor).unwrap();
    assert_eq!(
        status.state,
        sysemble_api::JobState::Interrupted,
        "{status:?}"
    );
    assert_eq!(sleep.active(), 0, "the guard counter must not wrap");
    assert_eq!(supervisor.jobs.refresh_active(&supervisor), 0);
    assert_eq!(sleep.active(), 0);
}

#[test]
fn a_command_that_cannot_be_guarded_is_stopped_and_counts_nothing() {
    let fixture = Fixture::new("job-watch-noguard");
    let refuse = Arc::new(AtomicBool::new(false));
    let sleep = Arc::new(AwakeState::new(Box::new(SwitchableSleep {
        refuse: Arc::clone(&refuse),
    })));
    let scripted = Arc::new(ScriptedExecutor::new());
    let mut config = fixture.config();
    config.executor = scripted.clone();
    let runtime = fixture.start_with(config, true, false, Some(Arc::clone(&sleep)));
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    assert!(wait_until(Duration::from_secs(5), || sleep.active() == 0));

    // The command would leave a marker two seconds in. If it is really
    // stopped, the marker never appears.
    let marker = fixture.home.path().join("unguarded-ran");
    let script = format!("sleep 2; : > '{}'", marker.display());
    refuse.store(true, Ordering::SeqCst);
    let frame = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sh","-c",script],"detach":true}),
    );
    assert_eq!(error_code(&frame), "SYSEMBLE_INTERNAL", "{frame}");
    assert!(
        error_message(&frame).contains("cannot keep the host awake"),
        "{frame}"
    );
    assert!(
        error_message(&frame).contains("the command was stopped"),
        "{frame}"
    );
    // A refused guard is not counted, so there is nothing to release later.
    assert_eq!(sleep.active(), 0);
    // The runtime asked the guest to stop exactly this job's unit ...
    let cancelled = scripted.cancelled_units.lock().unwrap().clone();
    assert_eq!(cancelled.len(), 1, "{cancelled:?}");
    assert!(cancelled[0].starts_with("sysemble-job-"), "{cancelled:?}");
    // ... the record says so ...
    let list = client.call("job.list", json!({}));
    let unfinished: Vec<&Value> = result(&list)["jobs"]
        .as_array()
        .expect("jobs")
        .iter()
        .filter(|entry| entry["state"] == "running" || entry["state"] == "queued")
        .collect();
    assert!(unfinished.is_empty(), "{list}");
    // ... and the command did not go on running behind the error.
    std::thread::sleep(Duration::from_secs(4));
    assert!(
        !marker.exists(),
        "the unguarded command kept running and wrote its marker"
    );

    // When stopping it fails too, the error says so instead of claiming it
    // was stopped, and still nothing is counted.
    scripted.fail_cancel_unit.store(true, Ordering::SeqCst);
    let frame = client.call(
        "env.exec",
        json!({"env":"dev","argv":["sleep","1"],"detach":true}),
    );
    assert_eq!(error_code(&frame), "SYSEMBLE_INTERNAL", "{frame}");
    assert!(
        error_message(&frame).contains("stopping the command also failed"),
        "{frame}"
    );
    assert!(
        !error_message(&frame).contains("the command was stopped"),
        "{frame}"
    );
    assert_eq!(scripted.cancelled_units.lock().unwrap().len(), 2);
    assert_eq!(sleep.active(), 0);
    scripted.fail_cancel_unit.store(false, Ordering::SeqCst);

    // Once the guard works again, so does the next command.
    refuse.store(false, Ordering::SeqCst);
    let job = detach(&client, json!(["sleep", "30"]));
    assert_eq!(sleep.active(), 1);
    let cancel = client.call("job.cancel", json!({"job":job}));
    assert_eq!(result(&cancel)["state"], "cancelled", "{cancel}");
    assert_eq!(sleep.active(), 0);
}

#[test]
fn a_watcher_query_still_in_flight_at_shutdown_changes_nothing() {
    // Shutdown does not wait for the watcher, which may sit in a guest
    // query for a long time. This arranges exactly that: the first
    // runtime's watcher is held inside a query that will answer "exited
    // with status 3" three seconds later, by which time the runtime has
    // been stopped and a second one runs on the same directory. If the old
    // watcher still wrote, the job would read `failed`; the second
    // runtime's recovery wrote `interrupted`, and that must stand.
    let fixture = Fixture::new("job-watch-restart");
    let scripted = Arc::new(ScriptedExecutor::new());
    let mut config = fixture.config();
    config.executor = scripted.clone();
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");

    scripted.unit_result_delay_ms.store(3_000, Ordering::SeqCst);
    scripted
        .unit_result_sequence
        .lock()
        .unwrap()
        .push_back(Ok(Some(UnitResult {
            exit_code: 3,
            finished_at: None,
        })));
    let before = scripted.unit_result_calls.load(Ordering::SeqCst);
    let job = detach(&client, json!(["sleep", "30"]));
    assert!(
        wait_until(Duration::from_secs(30), || {
            scripted.unit_result_calls.load(Ordering::SeqCst) > before
        }),
        "the watcher never asked about the job"
    );
    // The watcher is now inside the slow query. Stop, and start again on
    // the same directory without any pause.
    drop(runtime);
    let sleep = Arc::new(AwakeState::new(Box::new(CountingSleep::new(
        SleepCounters::default(),
    ))));
    let runtime = fixture.start_with(fixture.config(), false, true, Some(Arc::clone(&sleep)));
    let client = Client::new(runtime.socket_path());
    assert!(
        wait_until(Duration::from_secs(30), || {
            listed_state(&client, &job) == "interrupted"
        }),
        "after the restart the job is {}",
        listed_state(&client, &job)
    );
    let record_path = fixture.home.path().join("jobs").join(&job).join("job.json");
    let after_recovery = std::fs::read(&record_path).unwrap();

    // Well past the moment the old query answers.
    std::thread::sleep(Duration::from_secs(6));
    let later = std::fs::read(&record_path).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&later),
        String::from_utf8_lossy(&after_recovery),
        "the stopped runtime's watcher rewrote the job record"
    );
    let on_disk: Value = serde_json::from_slice(&later).unwrap();
    assert_eq!(on_disk["state"], "interrupted", "{on_disk}");
    assert_eq!(listed_state(&client, &job), "interrupted");
    assert_eq!(sleep.active(), 0);
}
