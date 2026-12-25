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

/// The other direction, for port forwards (design 0029 §6): against an sshd
/// this test starts itself, on 127.0.0.1 and as the user who runs it.
///
/// ```text
/// cargo test -p sysemble-runtime --test real_ssh_executor -- \\
///     --ignored real_sshd_what_listens_on_localhost
/// ```
#[test]
#[ignore = "starts /usr/sbin/sshd on 127.0.0.1"]
fn real_sshd_what_listens_on_localhost_is_reached() {
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener};
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};

    let dir = std::env::temp_dir().join(format!("sysemble-lo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let run = |command: &mut Command| assert!(command.status().unwrap().success());
    for key in ["host", "id"] {
        run(Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(dir.join(key)));
    }
    std::fs::copy(dir.join("id.pub"), dir.join("authorized_keys")).unwrap();
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let at = |name: &str| dir.join(name).display().to_string();
    std::fs::write(
        dir.join("sshd_config"),
        format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\n\
             PidFile {}\nStrictModes no\nPasswordAuthentication no\nUsePAM no\n",
            at("host"),
            at("authorized_keys"),
            at("pid")
        ),
    )
    .unwrap();
    let mut server = Command::new("/usr/sbin/sshd")
        .args(["-D", "-e", "-f", &at("sshd_config")])
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let host_key = std::fs::read_to_string(dir.join("host.pub")).unwrap();
    std::fs::write(
        dir.join("known_hosts"),
        format!("[127.0.0.1]:{port} {host_key}"),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let user = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap();
    let access = WorkspaceAccess {
        name: "loopback".to_string(),
        address: "127.0.0.1".to_string(),
        connector: None,
        user: user.trim().to_string(),
        port,
        key: dir.join("id"),
        known_hosts: dir.join("known_hosts"),
        control_dir: dir.clone(),
        logs_dir: dir.clone(),
    };

    // One server on 127.0.0.1 alone and one on ::1 alone. Each reads to the
    // end of what it is sent, then answers and closes.
    for address in ["127.0.0.1:0", "[::1]:0"] {
        let Ok(listener) = TcpListener::bind(address) else {
            eprintln!("no {address} on this host");
            continue;
        };
        let service = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut said = Vec::new();
                    let _ = stream.read_to_end(&mut said);
                    let _ = stream.write_all(&said);
                });
            }
        });
        let socket = dir.join(format!("s{service}"));
        let mut forward = SshExecutor
            .loopback_socket(&access, service, &socket)
            .unwrap();
        let mode = std::fs::metadata(&socket).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "the socket file is the user's alone");
        let sent: Vec<u8> = (0..3_000_000u32).map(|n| (n % 251) as u8).collect();
        let rounds: Vec<_> = (0..4)
            .map(|_| {
                let (socket, sent) = (socket.clone(), sent.clone());
                std::thread::spawn(move || {
                    let mut stream = UnixStream::connect(socket).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(20)))
                        .unwrap();
                    stream.write_all(&sent).unwrap();
                    stream.shutdown(Shutdown::Write).unwrap();
                    let mut back = Vec::new();
                    stream.read_to_end(&mut back).unwrap();
                    assert!(back == sent, "{} of {} bytes", back.len(), sent.len());
                })
            })
            .collect();
        for round in rounds {
            round.join().unwrap();
        }
        assert!(forward.alive());
    }

    // Nothing listens there: the connection ends without a byte.
    let nobody = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let socket = dir.join("nobody");
    let mut forward = SshExecutor
        .loopback_socket(&access, nobody, &socket)
        .unwrap();
    let mut stream = UnixStream::connect(&socket).unwrap();
    let mut back = Vec::new();
    let _ = stream.read_to_end(&mut back);
    assert!(back.is_empty());
    assert!(forward.alive(), "a refusal does not end the connection");

    // No way in at all is said, not waited for.
    let _ = server.kill();
    let _ = server.wait();
    let error = SshExecutor
        .loopback_socket(&access, nobody, &dir.join("late"))
        .unwrap_err();
    assert!(error.to_string().contains("ended"), "{error}");
    drop(forward);
    let _ = std::fs::remove_dir_all(&dir);
}
