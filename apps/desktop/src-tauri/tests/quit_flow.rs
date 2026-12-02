//! Quit-flow integration test (task item 6).
//!
//! The parent spawns this same test binary with `--exact quit_child_process`.
//! The child starts the real runtime on a temporary home with the fake helper,
//! confirms a quit and shuts down. The parent then verifies the child exited 0,
//! the socket is gone and the helper process no longer exists.

mod support;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use serde_json::{json, Value};
use sysemble_desktop_lib::host::quit::{QuitAction, QuitState};

#[test]
fn confirmed_quit_stops_helpers_and_exits_zero() {
    let out = support::TempDir::new("quit-out");
    let exe = std::env::current_exe().expect("the test binary path");
    let status = Command::new(&exe)
        .args([
            "--exact",
            "quit_child_process",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("SYSEMBLE_DESKTOP_QUIT_OUT", out.path())
        .status()
        .expect("run the quit child");
    assert!(status.success(), "the quit child exited with {status}");

    let text =
        fs::read_to_string(out.path().join("info.json")).expect("the child wrote its report");
    let info: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(info["socket_exists"], false, "info: {info}");
    let helper_pid = info["helper_pid"].as_i64().expect("helper pid") as i32;
    assert!(
        support::wait_until(Duration::from_secs(5), || !support::pid_alive(helper_pid)),
        "the helper process {helper_pid} survived the quit"
    );
}

/// Runs when the parent passes `SYSEMBLE_DESKTOP_QUIT_OUT`. A normal `cargo
/// test` invocation runs it too and returns immediately.
#[test]
fn quit_child_process() {
    let Some(out) = std::env::var_os("SYSEMBLE_DESKTOP_QUIT_OUT") else {
        return;
    };
    let out = PathBuf::from(out);

    let fixture = support::Fixture::new("quit-child");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    support::up(&host, "dev", &fixture.repo);
    let helper_pid = support::helper_pid(fixture.home(), "dev").expect("helper state pid");
    assert!(support::pid_alive(helper_pid));

    let action = host.request_quit();
    match &action {
        QuitAction::Confirm(plan) => {
            assert!(
                plan.message.contains("dev"),
                "the confirmation must name the workspace: {}",
                plan.message
            );
        }
        other => panic!("a ready workspace must ask first, got {other:?}"),
    }
    // Cancelling keeps the app running; a later request asks again.
    assert!(host.cancel_quit(), "cancel should be accepted");
    assert_eq!(host.quit_state(), QuitState::Running);
    assert!(
        matches!(host.request_quit(), QuitAction::Confirm(_)),
        "after cancelling, the next request asks again"
    );
    assert!(host.confirm_quit(), "the confirmation should be accepted");
    host.shutdown();

    let socket_exists = support::socket_exists(fixture.home());
    let helper_stopped =
        support::wait_until(Duration::from_secs(10), || !support::pid_alive(helper_pid));
    let state = fs::read_to_string(
        fixture
            .home()
            .join("workspaces")
            .join("dev")
            .join("state.json"),
    )
    .unwrap_or_default();
    fs::write(
        out.join("info.json"),
        serde_json::to_vec(&json!({
            "helper_pid": helper_pid,
            "socket_exists": socket_exists,
            "helper_stopped_after_shutdown": helper_stopped,
            "state_json": state,
        }))
        .unwrap(),
    )
    .unwrap();

    assert!(!socket_exists, "the socket file survived shutdown");
    assert!(
        helper_stopped,
        "the fake helper was not stopped by shutdown; state.json={state}"
    );
    // The helper wrote the normal shutdown result before exiting.
    let state: Value = serde_json::from_str(&state).expect("state.json is JSON");
    assert_eq!(state["state"], "stopped", "state: {state}");
    assert_eq!(
        state["stop_reason"], "stop-command",
        "the runtime should send an explicit stop before closing stdin: {state}"
    );
    assert_eq!(
        state["shutdown_graceful"], true,
        "the helper should report a graceful shutdown: {state}"
    );
}
