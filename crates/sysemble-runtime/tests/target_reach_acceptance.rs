//! `target.exec` and `target.copy` through the socket, with the stand-in
//! driver. Design 0011 §1.5 and §3.4; contract L5.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::{DriverError, DriverErrorKind, FakeTarget};

/// A string that appears nowhere by chance, so that finding it anywhere is
/// finding the password.
const PASSWORD: &str = "zq7-Kestrel-41-vx";

fn with_access(access: &str) -> String {
    format!(
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\n{access}"
    )
}

fn over_ssh() -> String {
    with_access(&format!(
        "access:\n  ssh:\n    user: dev\n    password: {PASSWORD}\n"
    ))
}

struct Bench {
    fixture: Fixture,
    _runtime: sysemble_runtime::RuntimeHandle,
    driver: Arc<FakeTarget>,
}

impl Bench {
    fn new(tag: &str) -> (Self, Client) {
        let (bench, client) = Self::new_with(tag, &over_ssh());
        bench.driver.set_login("dev", PASSWORD);
        (bench, client)
    }

    fn new_with(tag: &str, definition: &str) -> (Self, Client) {
        let fixture = Fixture::new(tag);
        let driver = Arc::new(FakeTarget::new());
        let config = fixture.config().with_target_driver(driver.clone());
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let waited = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::write(fixture.repo.join("target.yaml"), definition).unwrap();
        let up = client.call("target.up", json!({"env": "dev", "file": "target.yaml"}));
        assert!(up.get("result").is_some(), "{up}");
        (
            Self {
                fixture,
                _runtime: runtime,
                driver,
            },
            client,
        )
    }
}

fn exec(client: &Client, argv: &[&str]) -> Value {
    client.call("target.exec", json!({"env": "dev", "argv": argv}))
}

/// Every file under `root`, with its bytes.
fn files_under(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(kind) if kind.is_file() => {
                    let bytes = fs::read(&path).unwrap_or_default();
                    found.push((path, bytes));
                }
                _ => {}
            }
        }
    }
    found
}

fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

#[test]
fn a_command_returns_its_output_and_exit_code_and_files_go_both_ways() {
    let (bench, client) = Bench::new("reach-roundtrip");
    bench.driver.set_command(
        "echo hello",
        b"hello\n",
        b"warning\n",
        7,
        Duration::from_millis(20),
    );
    let ran = exec(&client, &["echo hello"]);
    let report = result(&ran);
    assert_eq!(report["exit_code"], 7, "{ran}");
    assert_eq!(report["stdout"], "hello\n");
    assert_eq!(report["stderr"], "warning\n");
    assert_eq!(report["stdout_dropped_bytes"], 0);
    assert_eq!(report["channel"], "ssh");

    // Several arguments: each quoted, so each stays one argument.
    bench
        .driver
        .set_command("'echo' 'a b'", b"quoted\n", b"", 0, Duration::ZERO);
    let quoted = exec(&client, &["echo", "a b"]);
    assert_eq!(result(&quoted)["stdout"], "quoted\n", "{quoted}");

    // More output than is kept: the end of it, and how much went.
    let long = vec![b'x'; 70_000];
    bench
        .driver
        .set_command("long", &long, b"", 0, Duration::ZERO);
    let cut = exec(&client, &["long"]);
    assert_eq!(result(&cut)["stdout"].as_str().unwrap().len(), 65_536);
    assert_eq!(result(&cut)["stdout_dropped_bytes"], 70_000 - 65_536);

    bench
        .driver
        .set_work_file("/work/tools/a.sh", b"from the workspace");
    let into = client.call(
        "target.copy",
        json!({"env": "dev", "src": "tools/a.sh", "to": "/tmp/inside"}),
    );
    assert_eq!(result(&into)["bytes"], 18, "{into}");
    let out = client.call(
        "target.copy",
        json!({"env": "dev", "from": "/tmp/inside", "dst": "tools/back.sh"}),
    );
    assert_eq!(result(&out)["sha256"], result(&into)["sha256"], "{out}");
    assert_eq!(
        bench.driver.work_file("/work/tools/back.sh").as_deref(),
        Some(&b"from the workspace"[..])
    );
}

#[test]
fn the_ways_a_copy_fails_are_told_apart_by_their_messages() {
    let (bench, client) = Bench::new("reach-copy-fails");
    bench.driver.set_file("/tmp/inside", b"x");
    let missing_source = client.call(
        "target.copy",
        json!({"env": "dev", "src": "missing.txt", "to": "/tmp/x"}),
    );
    assert_eq!(error_code(&missing_source), "SYSEMBLE_NOT_FOUND");
    let message = error_message(&missing_source);
    assert!(
        message.contains("in the workspace") && message.contains("missing.txt"),
        "{message}"
    );

    let missing_directory = client.call(
        "target.copy",
        json!({"env": "dev", "from": "/tmp/inside", "dst": "no/such/out"}),
    );
    assert_eq!(error_code(&missing_directory), "SYSEMBLE_NOT_FOUND");
    let message = error_message(&missing_directory);
    assert!(
        message.contains("in the workspace") && message.contains("no/such/out"),
        "{message}"
    );

    let unreadable = client.call(
        "target.copy",
        json!({"env": "dev", "from": "/tmp/none", "dst": "out"}),
    );
    assert_eq!(error_code(&unreadable), "SYSEMBLE_NOT_FOUND");
    let message = error_message(&unreadable);
    assert!(
        message.contains("in the target") && message.contains("/tmp/none"),
        "{message}"
    );

    bench.driver.set_work_file("/work/a", b"x");
    bench
        .driver
        .fail_next_put(DriverError::new(DriverErrorKind::Refused, "cannot create"));
    let unwritable = client.call(
        "target.copy",
        json!({"env": "dev", "src": "a", "to": "/no/dir/a"}),
    );
    assert_eq!(error_code(&unwritable), "SYSEMBLE_NOT_FOUND");
    let message = error_message(&unwritable);
    assert!(
        message.contains("in the target") && message.contains("/no/dir/a"),
        "{message}"
    );

    // Refused before anything is asked of the target.
    for params in [
        json!({"env": "dev", "src": "a", "to": "relative"}),
        json!({"env": "dev", "src": "../a", "to": "/tmp/a"}),
        json!({"env": "dev", "src": "/abs", "to": "/tmp/a"}),
        json!({"env": "dev", "src": "a", "to": "/tmp/a", "from": "/tmp/b"}),
        json!({"env": "dev", "to": "/tmp/a"}),
    ] {
        let before = bench.driver.calls().len();
        let refused = client.call("target.copy", params.clone());
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{params}"
        );
        assert_eq!(bench.driver.calls().len(), before, "{params}");
    }
}

#[test]
fn status_answers_while_a_command_runs_and_two_commands_run_together() {
    let (bench, client) = Bench::new("reach-together");
    for command in ["slow-a", "slow-b"] {
        bench
            .driver
            .set_command(command, b"done", b"", 0, Duration::from_millis(1500));
    }
    let started = Instant::now();
    let running: Vec<_> = ["slow-a", "slow-b"]
        .into_iter()
        .map(|command| {
            let client = Client::new(client.socket.as_path());
            std::thread::spawn(move || exec(&client, &[command]))
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let asked = Instant::now();
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(result(&status)["state"], "running", "{status}");
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "status waited {:?} for a running command",
        asked.elapsed()
    );
    for thread in running {
        let ran = thread.join().unwrap();
        assert_eq!(result(&ran)["stdout"], "done", "{ran}");
    }
    // One after the other would have taken twice as long.
    assert!(
        started.elapsed() < Duration::from_millis(2700),
        "the two commands took {:?}",
        started.elapsed()
    );
}

#[test]
fn a_target_taken_down_under_a_command_ends_it_with_target_exited() {
    let (bench, client) = Bench::new("reach-down");
    bench
        .driver
        .set_command("slow", b"", b"", 0, Duration::from_secs(20));
    let other = Client::new(client.socket.as_path());
    let running = std::thread::spawn(move || exec(&other, &["slow"]));
    std::thread::sleep(Duration::from_millis(300));
    let asked = Instant::now();
    let down = client.call("target.down", json!({"env": "dev"}));
    assert!(down.get("result").is_some(), "{down}");
    let ended = running.join().unwrap();
    assert_eq!(error_code(&ended), "SYSEMBLE_TARGET_EXITED", "{ended}");
    assert!(
        asked.elapsed() < Duration::from_secs(5),
        "taking the target down waited for the command"
    );
}

#[test]
fn no_way_in_a_stopped_target_and_a_failed_login_each_have_their_answer() {
    let (bench, client) = Bench::new_with("reach-no-access", &with_access(""));
    for refused in [
        exec(&client, &["true"]),
        client.call("target.copy", json!({"env": "dev", "src": "x", "to": "/x"})),
    ] {
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{refused}"
        );
        assert!(error_message(&refused).contains("access"), "{refused}");
    }
    assert!(bench
        .driver
        .calls()
        .iter()
        .all(|call| call != "exec" && call != "put"));
    drop(bench);

    let serial = with_access("access:\n  serial:\n    user: root\n    password: \"\"\n");
    let (bench, client) = Bench::new_with("reach-serial", &serial);
    let refused = exec(&client, &["true"]);
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
    assert!(error_message(&refused).contains("serial"), "{refused}");
    drop(bench);

    let (bench, client) = Bench::new("reach-login");
    bench
        .driver
        .set_login("dev", "not-what-the-definition-says");
    let unreachable = exec(&client, &["true"]);
    assert_eq!(
        error_code(&unreachable),
        "SYSEMBLE_GUEST_UNREACHABLE",
        "{unreachable}"
    );
    assert!(unreachable
        .to_string()
        .contains("target serial dev --tail 50"));

    bench.driver.set_login("dev", PASSWORD);
    bench.driver.print_serial(b"Power down.\r\n");
    let down = client.call("target.down", json!({"env": "dev", "keep": true}));
    assert!(down.get("result").is_some(), "{down}");
    let before = bench.driver.calls().len();
    let stopped = exec(&client, &["true"]);
    assert_eq!(error_code(&stopped), "SYSEMBLE_TARGET_EXITED", "{stopped}");
    assert!(error_message(&stopped).contains("Power down."), "{stopped}");
    assert!(
        error_message(&stopped).contains("stopped with `target down`"),
        "{stopped}"
    );
    assert!(bench.driver.calls()[before..]
        .iter()
        .all(|call| call != "exec"));

    let gone = client.call("target.down", json!({"env": "dev"}));
    assert!(gone.get("result").is_some(), "{gone}");
    let none = exec(&client, &["true"]);
    assert_eq!(error_code(&none), "SYSEMBLE_NOT_FOUND", "{none}");
}

#[test]
fn a_time_limit_and_an_answer_that_is_not_accepted_have_their_codes() {
    let (bench, client) = Bench::new("reach-limit");
    bench
        .driver
        .set_command("slow", b"", b"", 0, Duration::from_secs(20));
    let asked = Instant::now();
    let late = client.call(
        "target.exec",
        json!({"env": "dev", "argv": ["slow"], "timeout_s": 1}),
    );
    assert_eq!(error_code(&late), "SYSEMBLE_TIMEOUT", "{late}");
    assert!(
        error_message(&late).contains("may still be running"),
        "{late}"
    );
    assert!(asked.elapsed() < Duration::from_secs(5));

    bench.driver.fail_next_exec(DriverError::new(
        DriverErrorKind::Malformed,
        "not as agreed",
    ));
    let refused = exec(&client, &["true"]);
    assert_eq!(error_code(&refused), "SYSEMBLE_INTERNAL", "{refused}");

    let empty = client.call("target.exec", json!({"env": "dev", "argv": []}));
    assert_eq!(error_code(&empty), "SYSEMBLE_INVALID_ARGUMENT", "{empty}");
    let long = "x".repeat(65_537);
    let too_long = exec(&client, &[long.as_str()]);
    assert_eq!(
        error_code(&too_long),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{too_long}"
    );
}

/// Design 0011 §3.5, the host's side: the password is in the definition the
/// agent wrote and in the copy the host keeps of it, and nowhere else — not
/// in an answer, an error, the operation log, the target's record or status.
#[test]
fn the_password_is_in_the_definition_and_nowhere_else() {
    let (bench, client) = Bench::new("reach-password");
    bench
        .driver
        .set_command("ok", b"fine\n", b"", 0, Duration::ZERO);
    bench.driver.set_work_file("/work/a", b"x");
    let mut said = vec![
        exec(&client, &["ok"]),
        client.call(
            "target.copy",
            json!({"env": "dev", "src": "a", "to": "/tmp/a"}),
        ),
        client.call(
            "target.copy",
            json!({"env": "dev", "from": "/tmp/a", "dst": "b"}),
        ),
        client.call(
            "target.copy",
            json!({"env": "dev", "from": "/tmp/none", "dst": "b"}),
        ),
        client.call("target.status", json!({"env": "dev"})),
    ];
    // Each way a call can fail, with the login that was used at hand.
    bench
        .driver
        .set_login("dev", "not-what-the-definition-says");
    said.push(exec(&client, &["ok"]));
    bench.driver.set_login("dev", PASSWORD);
    bench
        .driver
        .set_command("slow", b"", b"", 0, Duration::from_secs(20));
    said.push(client.call(
        "target.exec",
        json!({"env": "dev", "argv": ["slow"], "timeout_s": 1}),
    ));
    for kind in [DriverErrorKind::Malformed, DriverErrorKind::Internal] {
        bench
            .driver
            .fail_next_exec(DriverError::new(kind, "not as agreed"));
        said.push(exec(&client, &["ok"]));
    }
    said.push(client.call("target.down", json!({"env": "dev", "keep": true})));
    said.push(exec(&client, &["ok"]));
    said.push(client.call("target.status", json!({"env": "dev"})));
    for answer in &said {
        assert!(!answer.to_string().contains(PASSWORD), "{answer}");
    }

    let kept = files_under(bench.fixture.home.path());
    assert!(!kept.is_empty());
    let mut definitions = 0;
    for (path, bytes) in &kept {
        if !holds(bytes, PASSWORD) {
            continue;
        }
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("target.yaml"),
            "the password is in {}",
            path.display()
        );
        definitions += 1;
    }
    // The one in the repository and the copy the host reads the login from.
    assert_eq!(definitions, 2, "{definitions} files hold the password");
    assert!(oplog(bench.fixture.home.path())
        .iter()
        .any(|record| record.to_string().contains("target.exec")));
}
