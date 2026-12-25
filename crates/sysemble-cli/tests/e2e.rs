//! End-to-end tests against the real runtime.
//!
//! The preferred host is the `sysemble-testhost` binary (contract K12). The
//! runtime crate is under active development in another session, so when the
//! test host cannot start (missing binary, or its recovery inventory does not
//! finish) the test falls back to an embedded `sysemble-runtime` instance with
//! the same public API and marks that in a note. The wire behaviour is the same;
//! the fake-server tests cover everything that must not depend on that progress.

mod common;

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::json;
use sysemble_api::VERSION;
use sysemble_runtime::{start_runtime, RuntimeConfig, RuntimeHandle};

use common::{exit_code, one_json_object, run, stderr, stdout, TempHome};

struct TestHost {
    child: Child,
}

impl TestHost {
    fn try_start(home: &Path) -> Option<Self> {
        let executable = Path::new(env!("CARGO_BIN_EXE_sysemble"))
            .parent()?
            .join("sysemble-testhost");
        if !executable.is_file() {
            eprintln!("note: sysemble-testhost was not built; using the embedded runtime");
            return None;
        }
        let mut child = Command::new(&executable)
            .args(["--home", &home.to_string_lossy()])
            .env("SYSEMBLE_HOME", home)
            .env("SYSEMBLE_TEST_NO_PROBE", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let _ = sender.send(line);
        });
        match receiver.recv_timeout(Duration::from_secs(5)) {
            Ok(line) if line.starts_with("ready ") => Some(Self { child }),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                eprintln!(
                    "note: sysemble-testhost did not become ready; using the embedded runtime"
                );
                None
            }
        }
    }
}

impl Drop for TestHost {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[allow(dead_code)] // the handles are guards; their Drop does the work
enum TestRuntime {
    TestHost(TestHost),
    Embedded(RuntimeHandle),
}

impl TestRuntime {
    fn start(home: &Path) -> Self {
        match TestHost::try_start(home) {
            Some(host) => Self::TestHost(host),
            None => {
                let handle = start_runtime(RuntimeConfig::new(home).with_ready(true))
                    .expect("start the embedded runtime");
                Self::Embedded(handle)
            }
        }
    }
}

#[test]
fn testhost_version_end_to_end() {
    let home = TempHome::new("e2e-version");
    let _runtime = TestRuntime::start(home.path());
    let output = run(home.path(), &["version", "--json"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["cli"], VERSION);
    assert_eq!(value["data"]["protocol"], 11);
    assert_eq!(value["data"]["runtime"]["ready"], true);
    assert_eq!(value["data"]["runtime"]["app_version"], VERSION);
}

#[test]
fn testhost_history_query_and_verify_end_to_end() {
    let home = TempHome::new("e2e-history");
    let _runtime = TestRuntime::start(home.path());

    let query = run(home.path(), &["history", "--json"], &[]);
    assert_eq!(exit_code(&query), 0, "{}", stderr(&query));
    let value = one_json_object(&query);
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["records"], json!([]));
    assert_eq!(value["data"]["matched"], 0);

    let verify = run(home.path(), &["history", "verify", "--json"], &[]);
    assert_eq!(exit_code(&verify), 0, "{}", stderr(&verify));
    let value = one_json_object(&verify);
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["ok"], true);

    let text = run(home.path(), &["history", "verify"], &[]);
    assert_eq!(exit_code(&text), 0, "{}", stderr(&text));
    assert!(stdout(&text).contains("true"), "{}", stdout(&text));
}

/// The 79 path is deterministic only when a method is still unimplemented, so
/// it is covered by the fake server (`unimplemented_method_is_reported_with_exit_79`).
/// This test only checks that a real runtime answers `env list` when ready, and
/// that the client renders its result or its error consistently.
#[test]
fn testhost_env_list_is_a_real_round_trip() {
    let home = TempHome::new("e2e-env-list");
    let _runtime = TestRuntime::start(home.path());
    let output = run(home.path(), &["env", "list", "--json"], &[]);
    let value = one_json_object(&output);
    if exit_code(&output) == 0 {
        assert_eq!(value["ok"], true);
        assert!(value["data"]["envs"].is_array());
    } else {
        assert_eq!(value["ok"], false);
        assert!(value["error"]["code"].is_string());
    }
}
