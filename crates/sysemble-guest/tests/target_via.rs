//! Reaching a peer target through a socket file (MP contract item 11,
//! revision 2): `--via` instead of `--instance`, and `target connect`, the
//! `ProxyCommand` it puts on the SSH command line. The SSH client is the
//! fake one; the real one, against a real network stack, is the runtime's
//! `peer_net_root` test.
#![cfg(target_os = "linux")]

mod support;

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;
use support::target::{json as json_run, Target};
use support::{bin, Run};

fn fake_ssh() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-ssh.sh")
}

fn via_args(target: &Target, subcommand: &str, via: &str, extra: &[&str]) -> Vec<String> {
    let mut args = vec![
        "target".to_string(),
        subcommand.to_string(),
        "--state-dir".to_string(),
        target.state_dir.to_string_lossy().into_owned(),
        "--via".to_string(),
        via.to_string(),
    ];
    args.extend(extra.iter().map(|value| (*value).to_string()));
    args
}

fn login(target: &Target) -> PathBuf {
    let dir = target.dir.join("exchange");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.join("login.json");
    fs::write(
        &path,
        br#"{"version":1,"user":"dev","password":"only-for-this-test"}"#,
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    path
}

fn usage(run: &Run) -> String {
    assert_eq!(run.code(), 2, "stdout={} stderr={}", run.stdout, run.stderr);
    let value: Value = json_run(run);
    value["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn via_goes_with_the_calls_into_a_target_only_and_instead_of_an_instance() {
    let target = Target::new("target-via-usage");
    let login = login(&target);
    let login = login.to_str().unwrap();
    // Not with a subcommand that is not a call into the target.
    let message = usage(&target.run_os(&via_args(
        &target,
        "status",
        "/tmp/sysemble/peer-x.sock",
        &[],
    )));
    assert!(message.contains("--via goes with"), "{message}");
    // Not together with an instance.
    let mut both = via_args(
        &target,
        "sha256",
        "/tmp/sysemble/peer-x.sock",
        &[
            "--login",
            login,
            "--timeout-s",
            "5",
            "--path",
            "/etc/hostname",
        ],
    );
    both.extend(["--instance".to_string(), "i".to_string()]);
    let message = usage(&target.run_os(&both));
    assert!(message.contains("--via goes with"), "{message}");
    // Only an absolute path of plain characters: it stands in a command line.
    for bad in [
        "relative.sock",
        "/tmp/a b.sock",
        "/tmp/$(id).sock",
        "/tmp/../etc/x.sock",
        "/tmp/%h.sock",
        "/tmp/a;b.sock",
    ] {
        let run = target.run_os(&via_args(
            &target,
            "sha256",
            bad,
            &[
                "--login",
                login,
                "--timeout-s",
                "5",
                "--path",
                "/etc/hostname",
            ],
        ));
        let message = usage(&run);
        assert!(message.contains("--via must be"), "{bad}: {message}");
    }
}

#[test]
fn through_a_socket_file_the_ssh_command_line_has_the_tools_own_connect() {
    let mut target = Target::new("target-via-argv");
    target.set_env("SYSEMBLE_TARGET_SSH", fake_ssh());
    fs::create_dir_all(&target.state_dir).unwrap();
    let login = login(&target);
    let command = target.dir.join("command");
    fs::write(&command, "true").unwrap();
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let via = "/tmp/sysemble/peer-0123456789abcdef.sock";
    let run = target.run_os(&via_args(
        &target,
        "exec",
        via,
        &[
            "--login",
            login.to_str().unwrap(),
            "--timeout-s",
            "10",
            "--command",
            command.to_str().unwrap(),
            "--stdout",
            out.to_str().unwrap(),
            "--stderr",
            err.to_str().unwrap(),
        ],
    ));
    assert_eq!(run.code(), 0, "stdout={} stderr={}", run.stdout, run.stderr);
    let log = fs::read_to_string(target.state_dir.join("fake-ssh.log")).unwrap();
    let master: Vec<String> = log
        .split("BEGIN\n")
        .map(|block| {
            block
                .lines()
                .filter_map(|line| line.strip_prefix("ARG=").map(str::to_string))
                .collect::<Vec<_>>()
        })
        .find(|args| args.iter().any(|arg| arg == "ControlMaster=yes"))
        .expect("the master's command line");
    let tool = fs::canonicalize(bin()).unwrap();
    let proxy = format!(
        "ProxyCommand={} target connect --socket {via}",
        tool.display()
    );
    assert!(master.contains(&proxy), "{master:?}");
    assert_eq!(master.last().unwrap(), "dev@sysemble-peer");
    // No port, no address of the workspace's own, no proxy turned off.
    assert!(!master.iter().any(|arg| arg == "-p"), "{master:?}");
    assert!(!log.contains("127.0.0.1"), "{log}");
    assert!(!log.contains("ProxyCommand=none"), "{log}");
    for option in [
        "StrictHostKeyChecking=no",
        "UserKnownHostsFile=/dev/null",
        "GlobalKnownHostsFile=/dev/null",
        "ProxyJump=none",
    ] {
        assert!(
            master.iter().any(|arg| arg == option),
            "{option}: {master:?}"
        );
    }
    // The password went where it goes for an emulated target, not on the
    // command line.
    assert!(!log.contains("only-for-this-test"), "{log}");
}

#[test]
fn connect_carries_both_ways_and_ends_when_the_far_end_closes() {
    let target = Target::new("target-via-connect");
    let socket = PathBuf::from(format!("/tmp/sx-vc-{}.sock", std::process::id()));
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        // Everything until the other side has finished sending…
        stream.read_to_end(&mut got).unwrap();
        // …then an answer, and this end closes.
        stream.write_all(b"pong:").unwrap();
        stream.write_all(&got).unwrap();
    });
    let mut child = Command::new(bin())
        .args(["target", "connect", "--socket", socket.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"ping").unwrap();
    let output = child.wait_with_output().unwrap();
    server.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"pong:ping");
    let _ = fs::remove_file(&socket);

    // Nothing there to connect to: an error, not a hang.
    let missing = Command::new(bin())
        .args(["target", "connect", "--socket", socket.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("cannot connect"));
    // A path that cannot be one.
    for bad in ["relative", "/tmp/a b"] {
        let refused = Command::new(bin())
            .args(["target", "connect", "--socket", bad])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(refused.status.code(), Some(2), "{bad}");
    }
    let _ = (&target, Path::new("/"));
}
