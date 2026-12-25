//! Real-sshd execution tests for the runtime's own SSH executor.
//!
//! These are `#[ignore]` because they need a Docker sshd with a non-root `dev`
//! user, passwordless sudo and a writable `/run/sysemble` mount. See
//! target/reports/M1-R9.md for the exact container command and environment.

use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use sysemble_runtime::exec::ssh::SshExecutor;
use sysemble_runtime::exec::{ExecRequest, Executor, Step, WorkspaceAccess};
use sysemble_runtime::server::event::EventSink;

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name} (see M1-R9 report)"))
}

struct RealSsh {
    access: WorkspaceAccess,
    address: String,
    port: u16,
    key: PathBuf,
    known: PathBuf,
}

impl RealSsh {
    fn from_env() -> Self {
        let control_dir = PathBuf::from(env("R9_CONTROL_DIR"));
        std::fs::create_dir_all(&control_dir).unwrap();
        let access = WorkspaceAccess {
            name: "docker".to_string(),
            address: env("R9_SSH_ADDRESS"),
            connector: None,
            user: env("R9_SSH_USER"),
            port: env("R9_SSH_PORT").parse().unwrap(),
            key: PathBuf::from(env("R9_SSH_KEY")),
            known_hosts: PathBuf::from(env("R9_SSH_KNOWN_HOSTS")),
            control_dir: control_dir.clone(),
            logs_dir: std::env::temp_dir().join("r9-logs"),
        };
        Self {
            address: access.address.clone(),
            port: access.port,
            key: access.key.clone(),
            known: access.known_hosts.clone(),
            access,
        }
    }

    fn event_sink(&self) -> (EventSink, std::thread::JoinHandle<()>) {
        let (writer, reader) = UnixStream::pair().unwrap();
        let sink = EventSink::new("r9", writer);
        let handle = std::thread::spawn(move || {
            let mut reader = BufReader::new(reader);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                line.clear();
            }
        });
        (sink, handle)
    }

    fn direct(&self, command: &str) -> String {
        let output = std::process::Command::new("ssh")
            .arg("-i")
            .arg(&self.key)
            .args(["-p", &self.port.to_string()])
            .args(["-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes"])
            .arg("-o")
            .arg(format!("UserKnownHostsFile={}", self.known.display()))
            .arg("-o")
            .arg("ControlMaster=no")
            .arg("-o")
            .arg("ControlPath=none")
            .arg(format!("{}@{}", self.access.user, self.address))
            .arg(command)
            .output()
            .expect("direct ssh");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn records(&self) -> String {
        self.direct(
            "sudo find /run/sysemble-exec -maxdepth 1 -type f -printf '%f\\n' 2>/dev/null || true",
        )
    }
}

#[test]
#[ignore = "requires the Docker sshd described in target/reports/M1-R9.md"]
fn real_sshd_exec_inspect_run_timeout_disconnect_and_cleanup() {
    let fixture = RealSsh::from_env();
    let executor = SshExecutor;

    // Normal command: stdout/stderr split, exit code preserved.
    let (events, reader) = fixture.event_sink();
    let result = executor
        .exec(
            &fixture.access,
            &ExecRequest {
                argv: vec![
                    "sh".into(),
                    "-c".into(),
                    "printf out; printf err >&2; exit 7".into(),
                ],
                env: Default::default(),
                timeout: None,
            },
            &events,
        )
        .expect("normal exec");
    assert_eq!(result.exit_code, 7);
    drop(events);
    let _ = reader.join();

    // Timeout: process group killed and the runtime's own pgid record removed.
    let (events, reader) = fixture.event_sink();
    let error = executor
        .exec(
            &fixture.access,
            &ExecRequest {
                argv: vec!["sh".into(), "-c".into(), "sleep 20".into()],
                env: Default::default(),
                timeout: Some(Duration::from_secs(1)),
            },
            &events,
        )
        .unwrap_err();
    assert!(matches!(error, sysemble_runtime::exec::ExecError::Timeout));
    drop(events);
    let _ = reader.join();
    assert_eq!(fixture.records().trim(), "", "timeout left pgid records");

    // Client disconnect: same cleanup path.
    let (events, reader) = fixture.event_sink();
    let closer = events.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        closer.close();
    });
    let error = executor
        .exec(
            &fixture.access,
            &ExecRequest {
                argv: vec!["sh".into(), "-c".into(), "sleep 20".into()],
                env: Default::default(),
                timeout: None,
            },
            &events,
        )
        .unwrap_err();
    assert!(matches!(
        error,
        sysemble_runtime::exec::ExecError::Cancelled
    ));
    thread.join().unwrap();
    drop(events);
    let _ = reader.join();
    assert_eq!(fixture.records().trim(), "", "disconnect left pgid records");

    // Continuous output + disconnect must kill the group, not just the ssh
    // client (R41); the record must still be gone.
    let (events, reader) = fixture.event_sink();
    let closer = events.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        closer.close();
    });
    let error = executor
        .exec(
            &fixture.access,
            &ExecRequest {
                argv: vec![
                    "sh".into(),
                    "-c".into(),
                    "while true; do echo tick; sleep 0.05; done".into(),
                ],
                env: Default::default(),
                timeout: None,
            },
            &events,
        )
        .unwrap_err();
    assert!(matches!(
        error,
        sysemble_runtime::exec::ExecError::Cancelled
    ));
    thread.join().unwrap();
    drop(events);
    let _ = reader.join();
    assert_eq!(
        fixture.records().trim(),
        "",
        "continuous output disconnect left pgid records"
    );

    // Inspect writes its script into the shared control dir and must not be
    // killed by the wrapper's stdin watchdog.
    let (events, reader) = fixture.event_sink();
    let inspected = executor
        .inspect(&fixture.access, "printf 'os\\tDebian\\n'", &events)
        .expect("inspect");
    assert!(inspected.contains("os\tDebian"), "{inspected}");
    drop(events);
    let _ = reader.join();

    // Multi-step runner through the same wrapper.
    let (events, reader) = fixture.event_sink();
    let steps = vec![
        Step {
            name: "one".into(),
            script: "echo one".into(),
        },
        Step {
            name: "two".into(),
            script: "echo two >&2; exit 3".into(),
        },
    ];
    let results = executor
        .run_steps(
            &fixture.access,
            &steps,
            "r9-steps",
            &std::collections::BTreeMap::new(),
            &events,
        )
        .expect("run_steps");
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].stdout.trim(), "one");
    assert_eq!(results[1].exit_code, 3);
    assert_eq!(results[1].stderr.trim(), "two");
    drop(events);
    let _ = reader.join();
    assert_eq!(fixture.records().trim(), "", "run_steps left pgid records");
}

/// A socket carried into the workspace does not depend on the shared master
/// connection, which goes away a minute after its last command
/// (`ControlPersist`): ending the master leaves the carrying in place, and
/// dropping the carrying ends it (design 0016 §4–§5).
#[test]
#[ignore = "requires the Docker sshd described in target/reports/M1-R9.md"]
fn real_sshd_a_carried_socket_outlives_the_master_connection() {
    let fixture = RealSsh::from_env();
    let executor = SshExecutor;
    let dir = std::env::temp_dir().join(format!("r9-carry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let host = dir.join("host.sock");
    let listener = std::os::unix::net::UnixListener::bind(&host).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let _ = std::io::Write::write_all(&mut stream, b"from the host\n");
        }
    });
    let remote = "/tmp/sysemble-r9/carry.sock";
    let forward = executor
        .forward_socket(&fixture.access, remote, &host)
        .expect("forward");
    let read = |fixture: &RealSsh| {
        fixture.direct(&format!(
            "python3 -c \"import socket;s=socket.socket(socket.AF_UNIX);s.connect('{remote}');print(s.recv(64).decode().strip())\" 2>&1"
        ))
    };
    assert_eq!(read(&fixture).trim(), "from the host");

    // End the shared master: the carrying is a connection of its own.
    let control = sysemble_runtime::exec::ssh::control_path(&fixture.access).unwrap();
    let _ = std::process::Command::new("ssh")
        .arg("-o")
        .arg(format!("ControlPath={}", control.display()))
        .args(["-O", "exit"])
        .arg(format!("{}@{}", fixture.access.user, fixture.address))
        .output();
    std::thread::sleep(Duration::from_millis(500));
    assert!(!control.exists(), "the master is still there");
    assert_eq!(read(&fixture).trim(), "from the host");

    // Dropping it ends the carrying; cancelling removes the file.
    drop(forward);
    std::thread::sleep(Duration::from_millis(500));
    assert_ne!(read(&fixture).trim(), "from the host");
    executor
        .cancel_socket(&fixture.access, remote, &host)
        .unwrap();
    assert_eq!(
        fixture
            .direct(&format!("test -e {remote} && echo there || echo gone"))
            .trim(),
        "gone"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
