//! Acceptance tests for the closed validation machine (M1-9, K9).
//!
//! The guest lifecycle uses the runtime's fake helper; the executor is the
//! local one (connect/deliver are no-ops), just like the other supervisor
//! tests. No real virtual machine is started.

mod support;
mod val_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use support::{Client, Fixture};
use sysemble_runtime::runner::{active_count, Runner, RunnerConfig, RunnerSpec};
use sysemble_runtime::server::event::EventSink;
use sysemble_runtime::supervisor::{BudgetLimits, Supervisor};
use sysemble_runtime::RuntimeHandle;

fn start(
    fixture: &Fixture,
    mut config: sysemble_runtime::supervisor::SupervisorConfig,
) -> (RuntimeHandle, Arc<Supervisor>) {
    val_support::write_runtime_key(fixture.home.path());
    config.executor = val_support::ValExecutor::new("");
    let handle = fixture.start_with(config, true, false, None);
    let supervisor = handle.runtime().supervisor().expect("supervisor").clone();
    (handle, supervisor)
}

fn disks(fixture: &Fixture) -> Vec<PathBuf> {
    let first = fixture.home.path().join("disk-old.img");
    let second = fixture.home.path().join("disk-new.img");
    fs::write(&first, b"old-disk").unwrap();
    fs::write(&second, b"new-disk").unwrap();
    vec![first, second]
}

fn runner_dirs(fixture: &Fixture) -> Vec<String> {
    let directory = fixture.home.path().join("runners");
    fs::read_dir(&directory)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn lease_ids(fixture: &Fixture) -> Vec<String> {
    let value = val_support::leases(fixture.home.path());
    value["leases"]
        .as_object()
        .map(|leases| leases.keys().cloned().collect())
        .unwrap_or_default()
}

fn helper_pid(dir: &Path) -> Option<i32> {
    let text = fs::read_to_string(dir.join("state.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value["pid"].as_i64().map(|pid| pid as i32)
}

#[test]
fn runner_starts_with_runner_mode_no_repo_ordered_read_only_disks_and_only_the_runtime_key() {
    let fixture = Fixture::new("runner-args");
    let (runtime, supervisor) = start(&fixture, fixture.config());
    let extra = disks(&fixture);
    let runner = Runner::start(&supervisor, RunnerSpec::new(extra.clone())).expect("start runner");
    let dir = runner.paths().dir.clone();
    let args = fs::read_to_string(dir.join("helper-args.txt")).expect("helper args recorded");
    assert!(args.contains("--mode runner"), "{args}");
    assert!(args.contains("--no-repo"), "{args}");
    assert!(
        args.contains(&format!("state-dir={}", dir.display())),
        "{args}"
    );
    let passed = val_support::extra_disks_from_helper_args(&args);
    assert_eq!(
        passed,
        vec![
            format!("{}:ro", extra[0].display()),
            format!("{}:ro", extra[1].display()),
        ],
        "extra disks must keep their order and be read-only: {args}"
    );
    let authorized =
        fs::read_to_string(dir.join("control/authorized_keys")).expect("authorized_keys");
    assert_eq!(
        authorized.trim(),
        val_support::read_runtime_public(fixture.home.path()),
        "only the runtime key may be authorized"
    );
    assert_eq!(
        authorized.lines().count(),
        1,
        "authorized_keys must contain exactly one key: {authorized:?}"
    );
    let key_mode = fs::metadata(fixture.home.path().join("keys/runtime_ed25519"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(key_mode, 0o600, "runtime key must be mode 0600");
    let lease = val_support::leases(fixture.home.path());
    let leased = lease["leases"][runner.id()].as_str().expect("runner lease");
    let net = fs::read_to_string(dir.join("control/net")).expect("net input");
    assert!(
        net.contains(&format!("address={leased}/")),
        "net must use the leased address: {net}"
    );
    let uid_gid = fs::read_to_string(dir.join("control/uid_gid")).expect("uid_gid input");
    assert!(uid_gid.trim_end().ends_with(":dev"), "{uid_gid:?}");
    assert_eq!(active_count(fixture.home.path()), 1);
    let pid = helper_pid(&dir).expect("helper pid");
    runner.destroy();
    assert!(!dir.exists(), "runner directory must be removed");
    assert!(runner_dirs(&fixture).is_empty(), "no runner residue");
    assert!(lease_ids(&fixture).is_empty(), "lease must be released");
    assert!(
        val_support::wait_pid_gone(pid, Duration::from_secs(10)),
        "helper {pid} must be gone"
    );
    assert_eq!(active_count(fixture.home.path()), 0);
    drop(runtime);
}

fn start_with_executor(
    fixture: &Fixture,
) -> (
    RuntimeHandle,
    Arc<Supervisor>,
    Arc<val_support::ValExecutor>,
) {
    val_support::write_runtime_key(fixture.home.path());
    let executor = val_support::ValExecutor::new("");
    let mut config = fixture.config();
    config.executor = executor.clone();
    let handle = fixture.start_with(config, true, false, None);
    let supervisor = handle.runtime().supervisor().expect("supervisor").clone();
    (handle, supervisor, executor)
}

#[test]
fn a_runner_with_a_share_gets_it_read_only_and_mounts_it_itself() {
    let fixture = Fixture::new("runner-share");
    let (runtime, supervisor, executor) = start_with_executor(&fixture);
    let inputs = fixture.home.path().join("inputs");
    fs::create_dir_all(inputs.join("out")).unwrap();
    fs::write(inputs.join("out/disk.img"), b"image").unwrap();
    let mut spec = RunnerSpec::new(Vec::new());
    spec.share = Some(inputs.clone());
    let runner = Runner::start(&supervisor, spec).expect("start runner");
    let dir = runner.paths().dir.clone();
    let args = fs::read_to_string(dir.join("helper-args.txt")).expect("helper args recorded");
    // Still a closed machine; the share is the helper's read-only one.
    assert!(args.contains("--mode runner"), "{args}");
    assert!(
        args.contains(&format!("--repo {}", inputs.display())),
        "{args}"
    );
    assert!(args.contains("--repo-ro"), "{args}");
    assert!(!args.contains("--no-repo"), "{args}");
    // The start-up script of the machine leaves /work alone: the runtime
    // mounted it, once, read-only, at the path a workspace has it at.
    let mounts = executor.mounts.lock().unwrap().clone();
    assert_eq!(mounts.len(), 1, "{mounts:?}");
    for part in [
        "'sudo' '-n' 'mount' '-t' 'virtiofs'",
        "'-o' 'ro,nosuid,nodev'",
        "'sysemble-repo' '/work'",
    ] {
        assert!(mounts[0].contains(part), "{}", mounts[0]);
    }
    runner.destroy();
    assert!(!dir.exists());
    // Destroying the machine leaves what was shared with it alone.
    assert_eq!(fs::read(inputs.join("out/disk.img")).unwrap(), b"image");
    drop(runtime);
}

#[test]
fn a_share_that_cannot_be_mounted_or_is_no_directory_is_a_machine_that_did_not_start() {
    let fixture = Fixture::new("runner-share-fails");
    let (runtime, supervisor, executor) = start_with_executor(&fixture);
    let inputs = fixture.home.path().join("inputs");
    fs::create_dir_all(&inputs).unwrap();

    *executor.mount_exit.lock().unwrap() = 32;
    let mut spec = RunnerSpec::new(Vec::new());
    spec.share = Some(inputs.clone());
    let error = Runner::start(&supervisor, spec).expect_err("the mount fails");
    assert_eq!(
        error.code,
        sysemble_api::ErrorCode::SysembleGuestUnreachable,
        "{error:?}"
    );
    assert!(
        error.message.contains("read-only share"),
        "{}",
        error.message
    );
    assert!(error.message.contains("32"), "{}", error.message);
    // Nothing of the machine is left.
    assert!(runner_dirs(&fixture).is_empty());
    assert!(lease_ids(&fixture).is_empty());
    assert_eq!(active_count(fixture.home.path()), 0);

    // A file where the directory should be is refused before anything starts.
    *executor.mount_exit.lock().unwrap() = 0;
    let file = fixture.home.path().join("not-a-directory");
    fs::write(&file, b"x").unwrap();
    let mut spec = RunnerSpec::new(Vec::new());
    spec.share = Some(file);
    let error = Runner::start(&supervisor, spec).expect_err("not a directory");
    assert_eq!(
        error.code,
        sysemble_api::ErrorCode::SysembleInternal,
        "{error:?}"
    );
    assert!(runner_dirs(&fixture).is_empty());
    assert_eq!(executor.mounts.lock().unwrap().len(), 1);

    // And a runner without a share is as it always was: no mount at all.
    let runner = Runner::start(&supervisor, RunnerSpec::new(Vec::new())).expect("plain runner");
    assert_eq!(executor.mounts.lock().unwrap().len(), 1);
    runner.destroy();
    drop(runtime);
}

#[test]
fn runner_start_failures_leave_no_directory_or_lease() {
    let fixture = Fixture::new("runner-fail");
    let failing = fixture.home.path().join("failing-helper.sh");
    support::write_executable(&failing, b"#!/bin/sh\nexit 4\n");
    let mut config = fixture.config();
    config.helper_program = failing;
    let (runtime, supervisor) = start(&fixture, config);
    let error =
        Runner::start(&supervisor, RunnerSpec::new(disks(&fixture))).expect_err("start must fail");
    assert_eq!(
        error.code.as_str(),
        "SYSEMBLE_GUEST_UNREACHABLE",
        "{error:?}"
    );
    assert!(
        runner_dirs(&fixture).is_empty(),
        "runner dir must be cleaned"
    );
    assert!(lease_ids(&fixture).is_empty(), "lease must be released");
    assert_eq!(active_count(fixture.home.path()), 0);
    drop(runtime);
}

#[test]
fn runner_ready_timeout_is_bounded_and_cleans_up() {
    let fixture = Fixture::new("runner-timeout");
    let slow = fixture.home.path().join("slow-helper.sh");
    support::write_executable(&slow, b"#!/bin/sh\nsleep 5\n");
    let mut config = fixture.config();
    config.helper_program = slow;
    let (runtime, supervisor) = start(&fixture, config);
    let mut spec = RunnerSpec::new(disks(&fixture));
    spec.config.ready_timeout = Duration::from_millis(300);
    let started = std::time::Instant::now();
    let error = Runner::start(&supervisor, spec).expect_err("timeout");
    assert_eq!(
        error.code.as_str(),
        "SYSEMBLE_GUEST_UNREACHABLE",
        "{error:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(runner_dirs(&fixture).is_empty());
    assert!(lease_ids(&fixture).is_empty());
    drop(runtime);
}

#[test]
fn runner_command_exit_code_timeout_and_cancellation() {
    let fixture = Fixture::new("runner-command");
    let (runtime, supervisor) = start(&fixture, fixture.config());
    let runner = Runner::start(&supervisor, RunnerSpec::new(Vec::new())).expect("runner");

    let events = EventSink::discard("runner-cmd");
    let output = runner
        .run(
            &[
                "sh".to_string(),
                "-c".to_string(),
                "printf out; printf err >&2; exit 3".to_string(),
            ],
            Duration::from_secs(10),
            &events,
        )
        .expect("command");
    assert_eq!(output.exit_code, 3);
    assert_eq!(output.stdout, "out");
    assert_eq!(output.stderr, "err");

    let error = runner
        .run(
            &["sleep".to_string(), "5".to_string()],
            Duration::from_millis(150),
            &events,
        )
        .expect_err("timeout");
    assert_eq!(error.code.as_str(), "SYSEMBLE_TIMEOUT", "{error:?}");

    let events = EventSink::discard("runner-cancel");
    let closer = events.clone();
    let closed = Arc::new(AtomicBool::new(false));
    let closed_flag = Arc::clone(&closed);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        closer.close();
        closed_flag.store(true, Ordering::SeqCst);
    });
    let result = runner.run(
        &["sleep".to_string(), "30".to_string()],
        Duration::from_secs(5),
        &events,
    );
    let error = match result {
        Ok(output) => panic!(
            "expected cancellation, closer_ran={} exit={} stdout={:?} stderr={:?}",
            closed.load(Ordering::SeqCst),
            output.exit_code,
            output.stdout,
            output.stderr
        ),
        Err(error) => error,
    };
    assert_eq!(error.code.as_str(), "SYSEMBLE_CANCELLED", "{error:?}");
    let dir = runner.paths().dir.clone();
    runner.destroy();
    assert!(!dir.exists());
    drop(runtime);
}

#[test]
fn memory_budget_and_single_machine_concurrency() {
    let fixture = Fixture::new("runner-budget");
    val_support::write_runtime_key(fixture.home.path());
    let mut config = fixture.config();
    config.limits = BudgetLimits {
        max_count: 10,
        max_memory_mb: 3000,
    };
    let handle = fixture.start_with(config, true, false, None);
    let client = Client::new(handle.socket_path());
    let up = client.up("dev", &fixture.repo, serde_json::json!({"memory_mb": 2048}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let supervisor = handle.runtime().supervisor().unwrap().clone();
    let error =
        Runner::start(&supervisor, RunnerSpec::new(Vec::new())).expect_err("budget rejection");
    assert_eq!(error.code.as_str(), "SYSEMBLE_BUDGET_EXCEEDED", "{error:?}");
    assert!(runner_dirs(&fixture).is_empty());
    client.call("env.down", serde_json::json!({"env": "dev"}));
    client.call("env.rm", serde_json::json!({"env": "dev"}));
    drop(handle);

    // Enough memory for one runner; the second request is refused as busy.
    let mut config = fixture.config();
    config.limits = BudgetLimits {
        max_count: 10,
        max_memory_mb: 100_000,
    };
    let (runtime, supervisor) = start(&fixture, config);
    let first = Runner::start(&supervisor, RunnerSpec::new(Vec::new())).expect("first runner");
    let error = Runner::start(&supervisor, RunnerSpec::new(Vec::new())).expect_err("busy");
    assert_eq!(error.code.as_str(), "SYSEMBLE_BUSY", "{error:?}");
    first.destroy();
    let second = Runner::start(&supervisor, RunnerSpec::new(Vec::new())).expect("second runner");
    second.destroy();
    drop(runtime);
}

#[test]
fn runner_does_not_consume_a_workspace_slot() {
    let fixture = Fixture::new("runner-no-slot");
    let mut config = fixture.config();
    config.limits = BudgetLimits {
        max_count: 0,
        max_memory_mb: 100_000,
    };
    let (runtime, supervisor) = start(&fixture, config);
    let runner = Runner::start(&supervisor, RunnerSpec::new(Vec::new()))
        .expect("a validation machine does not need a workspace slot");
    runner.destroy();
    assert_eq!(active_count(fixture.home.path()), 0);
    drop(runtime);
}

#[test]
fn process_exit_cleanup_stops_the_helper_and_releases_the_lease() {
    let fixture = Fixture::new("runner-exit");
    let (runtime, supervisor) = start(&fixture, fixture.config());
    let runner = Runner::start(&supervisor, RunnerSpec::new(Vec::new())).expect("runner");
    let dir = runner.paths().dir.clone();
    let pid = helper_pid(&dir).expect("helper pid");
    // Simulate the atexit hook a normal runtime exit runs. The Runner object is
    // still alive; its Drop must be a harmless second pass.
    sysemble_runtime::runner::run_exit_cleanup_for(fixture.home.path());
    assert!(!dir.exists(), "directory must be removed at process exit");
    drop(runner);
    assert!(lease_ids(&fixture).is_empty(), "lease must be released");
    assert!(
        val_support::wait_pid_gone(pid, Duration::from_secs(10)),
        "helper {pid} must stop"
    );
    drop(runtime);
}

#[test]
fn errors_do_not_contain_the_runner_address_or_key_path() {
    let fixture = Fixture::new("runner-secrets");
    let failing = fixture.home.path().join("failing-helper.sh");
    support::write_executable(&failing, b"#!/bin/sh\nexit 4\n");
    let mut config = fixture.config();
    config.helper_program = failing;
    let (runtime, supervisor) = start(&fixture, config);
    let key = fixture
        .home
        .path()
        .join("keys/runtime_ed25519")
        .display()
        .to_string();
    let error =
        Runner::start(&supervisor, RunnerSpec::new(disks(&fixture))).expect_err("start must fail");
    let text = format!("{} {}", error.code.as_str(), error.message);
    assert!(!text.contains(&key), "key path leaked: {text}");
    assert!(!text.contains("192.168.64."), "address leaked: {text}");
    assert!(!text.contains("ssh -i"), "ssh command leaked: {text}");
    drop(runtime);
}

#[test]
fn runner_config_defaults_are_the_fixed_two_cpu_two_gib_spec() {
    let config = RunnerConfig::default();
    assert_eq!(config.cpus, 2);
    assert_eq!(config.memory_mb, 2048);
    assert_eq!(config.max_concurrent, 1);
}
