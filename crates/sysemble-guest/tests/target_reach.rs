//! `sysemble-guest target exec/put/get/sha256` against a fake SSH client.
#![cfg(target_os = "linux")]

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::target::{json as json_run, sha_hex, Target};
use support::{bin, Run};

fn fake_ssh() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-ssh.sh")
}

fn running_target(label: &str) -> Target {
    let mut target = Target::new(label);
    target.set_env("SYSEMBLE_TARGET_SSH", fake_ssh());
    let disk = target.write("disk.img", b"raw disk content\n");
    let launch = target.launch("x86_64", "uefi", true, &disk, "disk", json!([]), Some(2222));
    let run = target.up_new(&launch);
    assert_eq!(run.code(), 0, "up failed: {} {}", run.stdout, run.stderr);
    target
}

fn running_without_ssh(label: &str) -> Target {
    let mut target = Target::new(label);
    target.set_env("SYSEMBLE_TARGET_SSH", fake_ssh());
    let disk = target.write("disk.img", b"raw disk content\n");
    let launch = target.launch("x86_64", "uefi", true, &disk, "disk", json!([]), None);
    let run = target.up_new(&launch);
    assert_eq!(run.code(), 0, "up failed: {} {}", run.stdout, run.stderr);
    target
}

fn configure(target: &Target, lines: &[String]) {
    fs::write(
        target.state_dir.join("fake-ssh.conf"),
        lines.join("\n") + "\n",
    )
    .unwrap();
    let _ = fs::remove_file(target.state_dir.join("fake-ssh.log"));
}

fn cfg(target: &Target, lines: &[&str]) {
    configure(
        target,
        &lines
            .iter()
            .map(|line| (*line).to_string())
            .collect::<Vec<_>>(),
    );
}

fn make_login(target: &Target, name: &str, body: &str) -> PathBuf {
    let dir = target.dir.join("exchange");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.join(format!("{name}.json"));
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    path
}

fn command_file(target: &Target, name: &str, command: &str) -> PathBuf {
    let path = target.dir.join(name);
    fs::write(&path, command).unwrap();
    path
}

fn exec_extra<'a>(
    login: &'a Path,
    timeout_s: &'a str,
    command: &'a Path,
    stdout: &'a Path,
    stderr: &'a Path,
) -> Vec<&'a str> {
    vec![
        "--login",
        login.to_str().unwrap(),
        "--timeout-s",
        timeout_s,
        "--command",
        command.to_str().unwrap(),
        "--stdout",
        stdout.to_str().unwrap(),
        "--stderr",
        stderr.to_str().unwrap(),
    ]
}

fn extend_args(args: &mut Vec<String>, extra: &[&str]) {
    args.extend(extra.iter().map(|value| (*value).to_string()));
}

fn run_command(target: &Target, subcommand: &str, extra: &[&str]) -> Run {
    target.run_os(&target.args(subcommand, extra))
}

fn assert_ok(run: &Run) -> Value {
    assert_eq!(
        run.code(),
        0,
        "command failed: stdout={} stderr={}",
        run.stdout,
        run.stderr
    );
    assert_eq!(run.stdout.lines().count(), 1, "stdout: {}", run.stdout);
    json_run(run)
}

fn assert_error(run: &Run, code: &str) -> Value {
    assert!(
        run.code() != 0,
        "expected failure, got {} {}",
        run.stdout,
        run.stderr
    );
    assert_eq!(run.stdout.lines().count(), 1, "stdout: {}", run.stdout);
    let value = json_run(run);
    assert_eq!(value["error"]["code"], code, "reply: {value}");
    value
}

fn exec_run(
    target: &Target,
    login: &Path,
    timeout_s: &str,
    command: &Path,
    stdout: &Path,
    stderr: &Path,
) -> Run {
    target.run_os(&target.args(
        "exec",
        &exec_extra(login, timeout_s, command, stdout, stderr),
    ))
}

fn put_extra<'a>(login: &'a Path, timeout_s: &'a str, from: &'a Path, to: &'a str) -> Vec<&'a str> {
    vec![
        "--login",
        login.to_str().unwrap(),
        "--timeout-s",
        timeout_s,
        "--from",
        from.to_str().unwrap(),
        "--to",
        to,
    ]
}

fn get_extra<'a>(login: &'a Path, timeout_s: &'a str, from: &'a str, to: &'a Path) -> Vec<&'a str> {
    vec![
        "--login",
        login.to_str().unwrap(),
        "--timeout-s",
        timeout_s,
        "--from",
        from,
        "--to",
        to.to_str().unwrap(),
    ]
}

fn sha_extra<'a>(login: &'a Path, timeout_s: &'a str, path: &'a str) -> Vec<&'a str> {
    vec![
        "--login",
        login.to_str().unwrap(),
        "--timeout-s",
        timeout_s,
        "--path",
        path,
    ]
}

fn read_log(target: &Target) -> String {
    fs::read_to_string(target.state_dir.join("fake-ssh.log")).unwrap_or_default()
}

fn call_blocks(log: &str) -> Vec<Vec<String>> {
    let mut blocks = Vec::new();
    for block in log.split("BEGIN\n") {
        let args: Vec<String> = block
            .lines()
            .filter_map(|line| line.strip_prefix("ARG=").map(str::to_string))
            .collect();
        if !args.is_empty() {
            blocks.push(args);
        }
    }
    blocks
}

struct CallRecord {
    args: Vec<String>,
    env: Vec<String>,
}

fn call_records(log: &str) -> Vec<CallRecord> {
    let mut records = Vec::new();
    for block in log.split("BEGIN\n") {
        let args: Vec<String> = block
            .lines()
            .filter_map(|line| line.strip_prefix("ARG=").map(str::to_string))
            .collect();
        if args.is_empty() {
            continue;
        }
        let env = block
            .lines()
            .filter_map(|line| line.strip_prefix("ENV=").map(str::to_string))
            .collect();
        records.push(CallRecord { args, env });
    }
    records
}

fn environment_names(env: &[String]) -> Vec<&str> {
    let mut names: Vec<&str> = env
        .iter()
        .filter_map(|line| line.split_once('=').map(|(name, _)| name))
        .filter(|name| *name != "PWD")
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

fn master_block(target: &Target) -> Vec<String> {
    call_blocks(&read_log(target))
        .into_iter()
        .find(|args| args.iter().any(|arg| arg == "ControlMaster=yes"))
        .expect("master invocation")
}

fn ssh_entries(target: &Target) -> Vec<PathBuf> {
    fs::read_dir(target.state_dir.join("ssh"))
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

fn assert_cleanup(target: &Target, login: &Path) {
    assert!(!login.exists(), "login file was not removed");
    let entries = ssh_entries(target);
    assert!(
        entries.is_empty(),
        "leftover SSH call directories: {entries:?}"
    );
}

fn find_call_marker(target: &Target) -> Option<PathBuf> {
    ssh_entries(target)
        .into_iter()
        .map(|dir| dir.join("ctl.fake"))
        .find(|path| path.exists())
}

fn wait_for_marker(target: &Target, timeout: Duration) -> PathBuf {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(path) = find_call_marker(target) {
            return path;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the fake master did not start");
}

fn spawn_tool(target: &Target, args: &[String]) -> std::process::Child {
    let mut command = Command::new(bin());
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in &target.env {
        command.env(key, value);
    }
    command.spawn().expect("spawn target command")
}

fn wait_output(child: std::process::Child) -> Run {
    let output = child.wait_with_output().expect("target command output");
    Run {
        status: output.status,
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

// ---------------------------------------------------------------------------
// State, login, and usage
// ---------------------------------------------------------------------------

#[test]
fn state_and_port_requirements_are_checked_before_connecting() {
    let absent = Target::new("reach-absent");
    let login = make_login(
        &absent,
        "missing",
        r#"{"version":1,"user":"dev","password":"secret"}"#,
    );
    let command = command_file(&absent, "command.txt", "true");
    let out = absent.dir.join("out");
    let err = absent.dir.join("err");
    let timeout_s = "10";
    let run = exec_run(&absent, &login, timeout_s, &command, &out, &err);
    assert_eq!(
        assert_error(&run, "not_found")["error"]["code"],
        "not_found"
    );

    let stopped = running_target("reach-stopped");
    let _ = stopped.down(true, None);
    let login = make_login(
        &stopped,
        "stopped",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&stopped, "command.txt", "true");
    let run = exec_run(&stopped, &login, timeout_s, &command, &out, &err);
    assert_error(&run, "not_running");

    let no_ssh = running_without_ssh("reach-no-ssh");
    let login = make_login(
        &no_ssh,
        "no-ssh",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&no_ssh, "command.txt", "true");
    let run = exec_run(&no_ssh, &login, timeout_s, &command, &out, &err);
    assert_error(&run, "invalid");

    let running = running_target("reach-wrong-instance");
    let login = make_login(
        &running,
        "wrong",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let mut args = running.args("exec", &[]);
    args[5] = "0".repeat(32);
    extend_args(
        &mut args,
        &exec_extra(&login, timeout_s, &command, &out, &err),
    );
    let run = running.run_os(&args);
    assert_error(&run, "not_found");
}

#[test]
fn login_validation_rejects_bad_shapes_without_leaking_contents() {
    let target = running_target("reach-login-invalid");
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let cases = [
        ("json", "not json", 0o600),
        (
            "version",
            r#"{"version":2,"user":"dev","password":"secret"}"#,
            0o600,
        ),
        ("user", r#"{"version":1,"password":"secret"}"#, 0o600),
        (
            "both",
            r#"{"version":1,"user":"dev","password":"secret","key":"/tmp/k"}"#,
            0o600,
        ),
        ("neither", r#"{"version":1,"user":"dev"}"#, 0o600),
        (
            "password-type",
            r#"{"version":1,"user":"dev","password":3}"#,
            0o600,
        ),
        (
            "key-relative",
            r#"{"version":1,"user":"dev","key":"relative"}"#,
            0o600,
        ),
        (
            "key-missing",
            r#"{"version":1,"user":"dev","key":"/does/not/exist"}"#,
            0o600,
        ),
        (
            "mode",
            r#"{"version":1,"user":"dev","password":"secret"}"#,
            0o644,
        ),
    ];
    for (name, body, mode) in cases {
        let path = make_login(&target, name, body);
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        let run = exec_run(&target, &path, "10", &command, &out, &err);
        let value = assert_error(&run, "invalid");
        assert!(
            !value["error"]["message"]
                .as_str()
                .unwrap()
                .contains("secret"),
            "error leaked the login contents: {value}"
        );
        assert!(!path.exists(), "the login file was not removed for {name}");
    }

    let oversized = format!(
        r#"{{"version":1,"user":"dev","password":"{}"}}"#,
        "x".repeat(65_537)
    );
    let path = make_login(&target, "too-large", &oversized);
    let run = exec_run(&target, &path, "10", &command, &out, &err);
    assert_error(&run, "invalid");
    assert!(!path.exists(), "the oversized login file was not removed");
}

#[test]
fn usage_errors_are_reported_before_state_access() {
    let target = Target::new("reach-usage");
    let run = target.run_os(&target.args("exec", &[]));
    assert_error(&run, "usage");

    let login = make_login(
        &target,
        "usage",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let mut args = target.args("exec", &[]);
    extend_args(&mut args, &exec_extra(&login, "0", &command, &out, &err));
    let run = target.run_os(&args);
    assert_error(&run, "usage");

    let run = target.run_os(&target.args("exec", &["--bogus"]));
    assert_error(&run, "usage");
}

// ---------------------------------------------------------------------------
// Master connection and exec
// ---------------------------------------------------------------------------

#[test]
fn master_failure_is_unreachable_with_the_last_five_stderr_lines() {
    let target = running_target("reach-master-fail");
    cfg(&target, &["master_fail=1"]);
    let login = make_login(
        &target,
        "master",
        r#"{"version":1,"user":"dev","password":"secret"}"#,
    );
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    let value = assert_error(&run, "unreachable");
    let message = value["error"]["message"].as_str().unwrap();
    assert!(message.contains("two"), "{message}");
    assert!(message.contains("six"), "{message}");
    assert!(!message.contains("one"), "{message}");
    assert!(!message.contains("secret"), "{message}");
    assert!(!read_log(&target).contains("secret"));
    assert!(!run.stdout.contains("secret"));
    assert!(!run.stderr.contains("secret"));
    assert_cleanup(&target, &login);
}

#[test]
fn exec_reports_zero_one_and_255_as_command_exit_codes() {
    let target = running_target("reach-exec-codes");
    let command = command_file(&target, "command.txt", "true");
    for code in [0, 1, 255] {
        cfg(&target, &[&format!("exit_code={code}")]);
        let login = make_login(
            &target,
            &format!("code-{code}"),
            r#"{"version":1,"user":"dev","password":"secret"}"#,
        );
        let out = target.dir.join(&format!("out-{code}"));
        let err = target.dir.join(&format!("err-{code}"));
        let run = exec_run(&target, &login, "10", &command, &out, &err);
        let value = assert_ok(&run);
        assert_eq!(value["exit_code"], code);
        assert_eq!(value["stdout_bytes"], 0);
        assert!(!read_log(&target).contains("secret"));
        assert_cleanup(&target, &login);
    }
}

#[test]
fn session_255_is_a_command_exit_when_the_probe_succeeds() {
    let target = running_target("reach-probe-good");
    cfg(&target, &["exit_code=255", "probe_fail=0"]);
    let login = make_login(
        &target,
        "probe",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "exit 255");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    let value = assert_ok(&run);
    assert_eq!(value["exit_code"], 255);
    let log = read_log(&target);
    assert_eq!(
        log.matches("ARG=exit 0").count(),
        1,
        "expected one probe: {log}"
    );
}

#[test]
fn session_255_with_a_failed_probe_is_unreachable() {
    let target = running_target("reach-probe-bad");
    cfg(&target, &["exit_code=255", "probe_fail=1"]);
    let login = make_login(
        &target,
        "probe",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "exit 255");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    assert_error(&run, "unreachable");
    assert_cleanup(&target, &login);
}

#[test]
fn exec_keeps_the_last_64k_and_counts_raw_bytes() {
    let target = running_target("reach-tail");
    let large: Vec<u8> = (0..70_000u32).map(|index| (index % 251) as u8).collect();
    let binary = vec![0xff, 0xfe, 0x00, 0x80, b'x'];
    let stdout_file = target.dir.join("stdout.raw");
    let stderr_file = target.dir.join("stderr.raw");
    fs::write(&stdout_file, &large).unwrap();
    fs::write(&stderr_file, &binary).unwrap();
    configure(
        &target,
        &[
            "exit_code=1".to_string(),
            format!("stdout_file={}", stdout_file.display()),
            format!("stderr_file={}", stderr_file.display()),
        ],
    );
    let login = make_login(
        &target,
        "tail",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "run");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    let value = assert_ok(&run);
    assert_eq!(value["exit_code"], 1);
    assert_eq!(value["stdout_bytes"], 65_536);
    assert_eq!(value["stdout_dropped"], 4_464);
    assert_eq!(value["stderr_bytes"], 5);
    assert_eq!(value["stderr_dropped"], 0);
    assert_eq!(fs::read(&out).unwrap(), &large[large.len() - 65_536..]);
    assert_eq!(fs::read(&err).unwrap(), binary);
    assert_eq!(
        value["stdout_sha256"],
        sha_hex(&large[large.len() - 65_536..])
    );
    assert_eq!(value["stderr_sha256"], sha_hex(&binary));
}

#[test]
fn timeout_kills_the_session_and_master_process_groups() {
    let target = running_target("reach-timeout");
    let pids = target.dir.join("fake-pids");
    configure(
        &target,
        &[
            "sleep_ms=5".to_string(),
            format!("pid_file={}", pids.display()),
        ],
    );
    let login = make_login(
        &target,
        "timeout",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "sleep 5");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let started = Instant::now();
    let run = exec_run(&target, &login, "1", &command, &out, &err);
    assert_error(&run, "timeout");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "timeout took {:?}",
        started.elapsed()
    );
    assert!(!read_log(&target).contains("timeout-secret-value"));
    assert!(!run.stdout.contains("timeout-secret-value"));
    assert!(!run.stderr.contains("timeout-secret-value"));
    assert_cleanup(&target, &login);
    let recorded = fs::read_to_string(&pids).unwrap_or_default();
    for pid in recorded.lines().filter_map(|line| line.parse::<u32>().ok()) {
        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "ssh process {pid} survived timeout"
        );
    }
}

#[test]
fn master_dying_during_a_running_target_is_unreachable() {
    let target = running_target("reach-master-dies");
    cfg(&target, &["exit_code=255", "kill_master=1", "sleep_ms=0.2"]);
    let login = make_login(
        &target,
        "dies",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "exit 255");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    assert_error(&run, "unreachable");
    assert_cleanup(&target, &login);
}

#[test]
fn master_dying_after_the_target_record_disappeared_is_not_running() {
    let target = running_target("reach-record-gone");
    cfg(
        &target,
        &["exit_code=255", "kill_master_after_sleep=1", "sleep_ms=1"],
    );
    let login = make_login(
        &target,
        "record-gone",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "exit 255");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let args = target.args("exec", &[]);
    let mut args = args;
    extend_args(&mut args, &exec_extra(&login, "10", &command, &out, &err));
    let child = spawn_tool(&target, &args);
    let _marker = wait_for_marker(&target, Duration::from_secs(3));
    let saved_state = fs::read(target.state_dir.join("state.json")).unwrap();
    fs::remove_file(target.state_dir.join("state.json")).unwrap();
    let run = wait_output(child);
    // Restore the record so the harness can reap the emulator it started.
    fs::write(target.state_dir.join("state.json"), &saved_state).unwrap();
    assert_error(&run, "not_running");
    assert_cleanup(&target, &login);
}

#[test]
fn master_dying_after_the_target_stopped_is_not_running() {
    let target = running_target("reach-stops");
    cfg(
        &target,
        &["exit_code=255", "kill_master_after_sleep=1", "sleep_ms=1"],
    );
    let login = make_login(
        &target,
        "stops",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "exit 255");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let args = target.args("exec", &[]);
    let mut args = args;
    extend_args(&mut args, &exec_extra(&login, "10", &command, &out, &err));
    let child = spawn_tool(&target, &args);
    let _marker = wait_for_marker(&target, Duration::from_secs(3));
    let mut state = target.last_state();
    state["exit"] = json!({"code": 0, "signal": null, "by": "down"});
    fs::write(
        target.state_dir.join("state.json"),
        serde_json::to_vec(&state).unwrap(),
    )
    .unwrap();
    let run = wait_output(child);
    assert_error(&run, "not_running");
    assert_cleanup(&target, &login);
}

// ---------------------------------------------------------------------------
// put, get, sha256, and path handling
// ---------------------------------------------------------------------------

#[test]
fn put_and_get_round_trip_and_replace_a_symlink() {
    let target = running_target("reach-copy");
    let source = target.dir.join("source.bin");
    let content: Vec<u8> = (0..1024u32).map(|index| (index % 251) as u8).collect();
    fs::write(&source, &content).unwrap();
    let captured = target.dir.join("captured.bin");
    configure(&target, &[format!("capture_stdin={}", captured.display())]);
    let login = make_login(
        &target,
        "copy",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(
        &target,
        "put",
        &put_extra(&login, "10", &source, "/tmp/remote file"),
    );
    let value = assert_ok(&run);
    assert_eq!(value["bytes"], 1024);
    assert_eq!(value["sha256"], sha_hex(&content));
    assert_eq!(fs::read(&captured).unwrap(), content);
    assert_cleanup(&target, &login);

    let old = target.dir.join("old.bin");
    let link = target.dir.join("link.bin");
    fs::write(&old, b"old").unwrap();
    std::os::unix::fs::symlink(&old, &link).unwrap();
    fs::write(
        target.state_dir.join("fake-ssh.conf"),
        format!("stdout_file={}\n", source.display()),
    )
    .unwrap();
    let _ = fs::remove_file(target.state_dir.join("fake-ssh.log"));
    let login = make_login(
        &target,
        "copy-get",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(
        &target,
        "get",
        &get_extra(&login, "10", "/tmp/remote file", &link),
    );
    let value = assert_ok(&run);
    assert_eq!(value["bytes"], 1024);
    assert_eq!(value["sha256"], sha_hex(&content));
    assert!(!fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read(&link).unwrap(), content);
    assert_eq!(fs::read(&old).unwrap(), b"old");
    assert_cleanup(&target, &login);
}

#[test]
fn get_limit_leaves_the_original_and_no_temporary_file() {
    let target = running_target("reach-get-limit");
    let output = target.dir.join("output.bin");
    fs::write(&output, b"original").unwrap();
    let source = target.dir.join("remote.bin");
    fs::write(&source, vec![7u8; 100]).unwrap();
    configure(&target, &[format!("stdout_file={}", source.display())]);
    let login = make_login(
        &target,
        "limit",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let mut extra = get_extra(&login, "10", "/tmp/remote", &output);
    extra.extend(["--max-bytes", "10"]);
    let run = run_command(&target, "get", &extra);
    assert_error(&run, "invalid");
    assert_eq!(fs::read(&output).unwrap(), b"original");
    let leftovers: Vec<_> = fs::read_dir(target.dir.path())
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".tmp-get-"))
        .collect();
    assert!(leftovers.is_empty(), "temporary files: {leftovers:?}");
    assert_cleanup(&target, &login);
}

#[test]
fn copy_failures_are_refused_and_bad_paths_are_invalid() {
    let target = running_target("reach-refused");
    let source = target.dir.join("source.bin");
    fs::write(&source, b"data").unwrap();
    let stderr_file = target.dir.join("cat.err");
    fs::write(&stderr_file, b"cat: no such file\n").unwrap();
    configure(
        &target,
        &[
            "exit_code=1".to_string(),
            format!("stderr_file={}", stderr_file.display()),
        ],
    );
    let login = make_login(
        &target,
        "refused",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(&target, "put", &put_extra(&login, "10", &source, "/tmp/x"));
    let value = assert_error(&run, "refused");
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("cat: no such file"));
    assert_cleanup(&target, &login);

    let output = target.dir.join("get-output");
    fs::write(&output, b"unchanged").unwrap();
    let login = make_login(
        &target,
        "refused-get",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(&target, "get", &get_extra(&login, "10", "/tmp/x", &output));
    let value = assert_error(&run, "refused");
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("cat: no such file"));
    assert_eq!(fs::read(&output).unwrap(), b"unchanged");
    assert_cleanup(&target, &login);

    let login = make_login(
        &target,
        "bad-path",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(
        &target,
        "put",
        &put_extra(&login, "10", &source, "relative"),
    );
    assert_error(&run, "invalid");
    let login = make_login(
        &target,
        "newline",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let bad = "/tmp/a\nb";
    let run = run_command(&target, "put", &put_extra(&login, "10", &source, bad));
    assert_error(&run, "invalid");

    let missing = target.dir.join("missing");
    let login = make_login(
        &target,
        "missing",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(&target, "put", &put_extra(&login, "10", &missing, "/tmp/x"));
    assert_error(&run, "not_found");

    let link = target.dir.join("source-link");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    let login = make_login(
        &target,
        "link",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(&target, "put", &put_extra(&login, "10", &link, "/tmp/x"));
    assert_error(&run, "invalid");
}

#[test]
fn put_paths_are_shell_quoted() {
    let target = running_target("reach-quote");
    let source = target.dir.join("source.bin");
    fs::write(&source, b"quote data").unwrap();
    let paths = ["/tmp/a b", "/tmp/a'b", "/tmp/a$b", "/tmp/a`b", "/tmp/-dash"];
    configure(&target, &[]);
    for (index, path) in paths.iter().enumerate() {
        let login = make_login(
            &target,
            &format!("quote-{index}"),
            r#"{"version":1,"user":"dev","password":"s"}"#,
        );
        let run = run_command(&target, "put", &put_extra(&login, "10", &source, path));
        assert_ok(&run);
        assert_cleanup(&target, &login);
    }
    let log = read_log(&target);
    for path in &paths {
        let expected = format!("ARG=cat > '{}'", path.replace('\'', "'\\''"));
        assert!(log.contains(&expected), "missing {expected:?} in {log}");
    }
}

#[test]
fn sha256_streams_without_a_destination_file_and_refuses_remote_errors() {
    let target = running_target("reach-sha");
    let source = target.dir.join("source.bin");
    let content: Vec<u8> = (0..90_000u32).map(|index| (index % 256) as u8).collect();
    fs::write(&source, &content).unwrap();
    configure(&target, &[format!("stdout_file={}", source.display())]);
    let login = make_login(
        &target,
        "sha",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(
        &target,
        "sha256",
        &sha_extra(&login, "10", "/tmp/file with space"),
    );
    let value = assert_ok(&run);
    assert_eq!(value["bytes"], 90_000);
    assert_eq!(value["sha256"], sha_hex(&content));
    assert_cleanup(&target, &login);

    let stderr_file = target.dir.join("sha.err");
    fs::write(&stderr_file, b"cat: gone\n").unwrap();
    configure(
        &target,
        &[
            "exit_code=1".to_string(),
            format!("stderr_file={}", stderr_file.display()),
        ],
    );
    let login = make_login(
        &target,
        "sha-fail",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(&target, "sha256", &sha_extra(&login, "10", "/tmp/gone"));
    let value = assert_error(&run, "refused");
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("cat: gone"));
}

// ---------------------------------------------------------------------------
// Invocation shape, secrets, concurrency, and leftovers
// ---------------------------------------------------------------------------

#[test]
fn master_and_session_arguments_match_the_documented_table() {
    let target = running_target("reach-args");
    cfg(&target, &[]);
    let login = make_login(
        &target,
        "args",
        r#"{"version":1,"user":"dev","password":"secret"}"#,
    );
    let command = command_file(&target, "command.txt", "printf hi");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    assert_ok(&run);
    let log = read_log(&target);
    let master = master_block(&target);
    let control = master
        .iter()
        .find_map(|arg| arg.strip_prefix("ControlPath="))
        .expect("control path");
    let expected = vec![
        "-F",
        "/dev/null",
        "-p",
        "2222",
        "-o",
        "CONTROL",
        "-o",
        "StrictHostKeyChecking=no",
        "-o",
        "UserKnownHostsFile=/dev/null",
        "-o",
        "GlobalKnownHostsFile=/dev/null",
        "-o",
        "UpdateHostKeys=no",
        "-o",
        "LogLevel=ERROR",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ConnectionAttempts=1",
        "-o",
        "AddressFamily=inet",
        "-o",
        "ServerAliveInterval=5",
        "-o",
        "ServerAliveCountMax=3",
        "-o",
        "ProxyCommand=none",
        "-o",
        "ProxyJump=none",
        "-o",
        "PermitLocalCommand=no",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ForwardX11=no",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "Tunnel=no",
        "-o",
        "EscapeChar=none",
        "-o",
        "RequestTTY=no",
        "-T",
        "-o",
        "ControlMaster=yes",
        "-o",
        "ControlPersist=no",
        "-N",
        "-o",
        "NumberOfPasswordPrompts=1",
        "-o",
        "PreferredAuthentications=password,keyboard-interactive",
        "-o",
        "PubkeyAuthentication=no",
        "dev@127.0.0.1",
    ];
    let expected: Vec<String> = expected
        .into_iter()
        .map(|item| {
            if item == "CONTROL" {
                format!("ControlPath={control}")
            } else {
                item.to_string()
            }
        })
        .collect();
    assert_eq!(master, expected);

    let blocks = call_blocks(&log);
    let check = blocks
        .iter()
        .find(|args| args.iter().any(|arg| arg == "check"))
        .expect("control check");
    assert_eq!(check.last().map(String::as_str), Some("dev@127.0.0.1"));
    let session = blocks
        .iter()
        .find(|args| args.iter().any(|arg| arg == "ControlMaster=no"))
        .expect("session");
    assert!(session
        .windows(2)
        .any(|pair| pair == ["-o", "ControlMaster=no"]));
    assert!(session.windows(2).any(|pair| pair == ["--", "printf hi"]));

    let records = call_records(&log);
    for record in &records {
        let names = environment_names(&record.env);
        if record.args.iter().any(|arg| arg == "ControlMaster=yes") {
            assert_eq!(
                names,
                vec!["HOME", "PATH", "SSH_ASKPASS", "SSH_ASKPASS_REQUIRE"]
            );
            assert!(record
                .env
                .iter()
                .any(|line| line == "SSH_ASKPASS_REQUIRE=force"));
        } else {
            assert_eq!(names, vec!["HOME", "PATH"]);
        }
        assert!(record.env.iter().any(|line| line.starts_with("HOME=")));
        assert!(record.env.iter().any(|line| line.starts_with("PATH=")));
    }
    assert!(!log.contains("secret"), "password appeared in the fake log");
}

#[test]
fn password_exists_only_in_the_private_file_during_the_call() {
    let target = running_target("reach-secret");
    cfg(&target, &["sleep_ms=1"]);
    let secret = "correct horse battery staple";
    let login = make_login(
        &target,
        "secret",
        &format!(r#"{{"version":1,"user":"dev","password":"{secret}"}}"#),
    );
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let args = target.args("exec", &[]);
    let mut args = args;
    extend_args(&mut args, &exec_extra(&login, "10", &command, &out, &err));
    let child = spawn_tool(&target, &args);
    let _marker = wait_for_marker(&target, Duration::from_secs(3));
    let call = ssh_entries(&target)
        .into_iter()
        .find(|dir| dir.join("password").exists())
        .expect("call directory");
    let password = call.join("password");
    assert_eq!(fs::read_to_string(&password).unwrap(), secret);
    assert_eq!(
        fs::metadata(&call).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&password).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let askpass = call.join("askpass");
    assert_eq!(
        fs::metadata(&askpass).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(!fs::read_to_string(&askpass).unwrap().contains(secret));
    assert!(!read_log(&target).contains(secret));
    let run = wait_output(child);
    assert_ok(&run);
    assert!(!run.stdout.contains(secret));
    assert!(!run.stderr.contains(secret));
    assert_cleanup(&target, &login);
}

#[test]
fn two_calls_use_separate_control_sockets() {
    let target = running_target("reach-concurrent");
    cfg(&target, &["sleep_ms=0.3"]);
    let command = command_file(&target, "command.txt", "true");
    let login_a = make_login(&target, "a", r#"{"version":1,"user":"dev","password":"a"}"#);
    let login_b = make_login(&target, "b", r#"{"version":1,"user":"dev","password":"b"}"#);
    let out_a = target.dir.join("a.out");
    let err_a = target.dir.join("a.err");
    let out_b = target.dir.join("b.out");
    let err_b = target.dir.join("b.err");
    let mut args_a = target.args("exec", &[]);
    extend_args(
        &mut args_a,
        &exec_extra(&login_a, "10", &command, &out_a, &err_a),
    );
    let mut args_b = target.args("exec", &[]);
    extend_args(
        &mut args_b,
        &exec_extra(&login_b, "10", &command, &out_b, &err_b),
    );
    let child_a = spawn_tool(&target, &args_a);
    let child_b = spawn_tool(&target, &args_b);
    let run_a = wait_output(child_a);
    let run_b = wait_output(child_b);
    assert_ok(&run_a);
    assert_ok(&run_b);
    let paths: Vec<String> = call_blocks(&read_log(&target))
        .into_iter()
        .filter(|args| args.iter().any(|arg| arg == "ControlMaster=yes"))
        .filter_map(|args| {
            args.into_iter()
                .find_map(|arg| arg.strip_prefix("ControlPath=").map(str::to_string))
        })
        .collect();
    let unique: std::collections::HashSet<_> = paths.iter().collect();
    assert_eq!(unique.len(), 2, "control paths: {paths:?}");
    assert_cleanup(&target, &login_a);
    assert_cleanup(&target, &login_b);
}

#[test]
fn stale_call_directories_are_removed_but_live_ones_are_kept() {
    let target = running_target("reach-stale");
    let root = target.state_dir.join("ssh");
    fs::create_dir_all(&root).unwrap();
    let dead = root.join("999999-0123456789abcdef");
    let live = root.join(format!("{}-0123456789abcdef", std::process::id()));
    fs::create_dir_all(dead.join("nested")).unwrap();
    fs::create_dir_all(&live).unwrap();
    cfg(&target, &[]);
    let login = make_login(
        &target,
        "stale",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    assert_ok(&run);
    assert!(!dead.exists(), "dead call directory survived");
    assert!(live.exists(), "live call directory was removed");
    let _ = fs::remove_dir_all(&live);
}

#[test]
fn down_keep_and_up_remove_stale_call_directories() {
    let target = running_target("reach-up-down-stale");
    let root = target.state_dir.join("ssh");
    fs::create_dir_all(&root).unwrap();
    let dead = root.join("999998-0123456789abcdef");
    fs::create_dir_all(&dead).unwrap();
    let run = target.down(true, None);
    assert_eq!(run.code(), 0, "{} {}", run.stdout, run.stderr);
    assert!(!dead.exists(), "down --keep left a stale call directory");
    std::fs::create_dir_all(&dead).unwrap();
    let run = target.up_resume();
    assert_eq!(run.code(), 0, "{} {}", run.stdout, run.stderr);
    assert!(!dead.exists(), "up left a stale call directory");
}

#[test]
fn get_requires_an_existing_destination_directory() {
    let target = running_target("reach-get-parent");
    let missing = target.dir.join("no-such-directory").join("file");
    let login = make_login(
        &target,
        "parent",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(
        &target,
        "get",
        &get_extra(&login, "10", "/tmp/file", &missing),
    );
    let value = assert_error(&run, "not_found");
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("no-such-directory"));
    assert_cleanup(&target, &login);
}

#[test]
fn put_rejects_a_source_larger_than_64_mib() {
    let target = running_target("reach-put-large");
    let source = target.dir.join("large.bin");
    let file = fs::File::create(&source).unwrap();
    file.set_len(67_108_865).unwrap();
    let login = make_login(
        &target,
        "large",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(
        &target,
        "put",
        &put_extra(&login, "10", &source, "/tmp/large"),
    );
    assert_error(&run, "invalid");
    assert_cleanup(&target, &login);
}

#[test]
fn a_master_that_never_answers_times_out_and_cleans_up() {
    let target = running_target("reach-master-hang");
    cfg(&target, &["master_hang=1"]);
    let login = make_login(
        &target,
        "hang",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let started = Instant::now();
    let run = exec_run(&target, &login, "1", &command, &out, &err);
    assert_error(&run, "timeout");
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_cleanup(&target, &login);
}

#[test]
fn a_key_login_is_copied_and_uses_public_key_options() {
    let target = running_target("reach-key");
    let key = target.dir.join("id_test");
    fs::write(&key, b"not a real key\n").unwrap();
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
    cfg(&target, &["sleep_ms=0.5"]);
    let login = make_login(
        &target,
        "key",
        &format!(r#"{{"version":1,"user":"dev","key":"{}"}}"#, key.display()),
    );
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let args = target.args("exec", &[]);
    let mut args = args;
    extend_args(&mut args, &exec_extra(&login, "10", &command, &out, &err));
    let child = spawn_tool(&target, &args);
    let _marker = wait_for_marker(&target, Duration::from_secs(3));
    let call = ssh_entries(&target)
        .into_iter()
        .find(|dir| dir.join("key").exists())
        .expect("key copy");
    assert_eq!(
        fs::metadata(call.join("key")).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let run = wait_output(child);
    assert_ok(&run);
    let master = master_block(&target);
    assert!(master
        .windows(2)
        .any(|pair| pair == ["-o", "PreferredAuthentications=publickey"]));
    assert!(master
        .windows(2)
        .any(|pair| pair == ["-o", "PasswordAuthentication=no"]));
    assert!(master
        .windows(2)
        .any(|pair| pair == ["-o", "IdentitiesOnly=yes"]));
    assert!(master.iter().any(|arg| arg.ends_with("/key")));
    assert!(!read_log(&target).contains("not a real key"));
    assert_cleanup(&target, &login);
}

#[test]
fn command_and_path_size_limits_are_enforced() {
    let target = running_target("reach-limits");
    let login = make_login(
        &target,
        "limits",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = target.dir.join("too-long");
    fs::write(&command, vec![b'x'; 65_537]).unwrap();
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    assert_error(&run, "invalid");

    let login = make_login(
        &target,
        "limits-path",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let source = target.dir.join("source");
    fs::write(&source, b"x").unwrap();
    let run = run_command(
        &target,
        "put",
        &put_extra(&login, "10", &source, "relative"),
    );
    assert_error(&run, "invalid");
}

#[test]
fn a_login_file_that_cannot_be_read_is_invalid() {
    let target = running_target("reach-login-missing");
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let missing = target.dir.join("no-login.json");
    let run = exec_run(&target, &missing, "10", &command, &out, &err);
    assert_error(&run, "invalid");
}

#[test]
fn exec_streams_eight_mib_without_large_capture_files() {
    let target = running_target("reach-stream");
    let marker = target.dir.join("stream-tail");
    let marker_bytes = b"tail-marker";
    fs::write(&marker, marker_bytes).unwrap();
    configure(
        &target,
        &[
            "exit_code=0".to_string(),
            format!("stream_bytes={}", 8_388_608 - marker_bytes.len()),
            "stream_sleep=0.01".to_string(),
            format!("stdout_file={}", marker.display()),
        ],
    );
    let login = make_login(
        &target,
        "stream",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "stream");
    let out = target.dir.join("stream.out");
    let err = target.dir.join("stream.err");
    let args = target.args("exec", &[]);
    let mut args = args;
    extend_args(&mut args, &exec_extra(&login, "20", &command, &out, &err));
    let child = spawn_tool(&target, &args);
    let streaming = target.state_dir.join("fake-ssh.streaming");
    assert!(
        target.wait_for(Duration::from_secs(4), || streaming.exists()),
        "the fake session did not start streaming"
    );
    let call = ssh_entries(&target)
        .into_iter()
        .find(|dir| dir.join("ctl.fake").exists())
        .expect("call directory");
    assert!(
        !call.join("password").exists() && !call.join("askpass").exists(),
        "the password stayed on disk after the master connection was up"
    );
    for entry in fs::read_dir(&call).unwrap().flatten() {
        let size = entry.metadata().unwrap().len();
        assert!(
            size <= 1_048_576,
            "capture file {} grew to {size} bytes",
            entry.path().display()
        );
    }
    let run = wait_output(child);
    let value = assert_ok(&run);
    assert_eq!(value["stdout_bytes"], 65_536);
    assert_eq!(value["stdout_dropped"], 8_388_608 - 65_536);
    assert_eq!(value["stderr_bytes"], 0);
    let output = fs::read(&out).unwrap();
    assert_eq!(output.len(), 65_536);
    assert!(output.ends_with(b"tail-marker"));
    assert_cleanup(&target, &login);
}

#[test]
fn connection_lines_on_session_stderr_skip_the_probe() {
    let target = running_target("reach-connection-stderr");
    let cases = [
        ("mux_client_send: broken\n", "mux_client_"),
        ("channel 2: open failed\n", "channel"),
    ];
    for (index, (line, marker)) in cases.iter().enumerate() {
        let stderr_file = target.dir.join(&format!("conn-stderr-{index}"));
        fs::write(&stderr_file, line).unwrap();
        configure(
            &target,
            &[
                "exit_code=255".to_string(),
                format!("stderr_file={}", stderr_file.display()),
            ],
        );
        let login = make_login(
            &target,
            &format!("conn-{index}"),
            r#"{"version":1,"user":"dev","password":"s"}"#,
        );
        let command = command_file(&target, "command.txt", "exit 255");
        let out = target.dir.join(&format!("conn-out-{index}"));
        let err = target.dir.join(&format!("conn-err-{index}"));
        let run = exec_run(&target, &login, "10", &command, &out, &err);
        assert_error(&run, "unreachable");
        let log = read_log(&target);
        assert!(
            !log.contains("ARG=exit 0"),
            "{marker} case unexpectedly probed: {log}"
        );
        assert_cleanup(&target, &login);
    }
}

#[test]
fn a_stuck_probe_is_unreachable_at_the_probe_limit() {
    let mut target = running_target("reach-probe-stuck");
    target.set_env("SYSEMBLE_TARGET_SSH_PROBE_MS", "200");
    cfg(&target, &["exit_code=255", "probe_sleep=5"]);
    let login = make_login(
        &target,
        "probe-stuck",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "exit 255");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let started = Instant::now();
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    assert_error(&run, "unreachable");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "probe took {:?}",
        started.elapsed()
    );
    assert_cleanup(&target, &login);
}

#[test]
fn a_missing_ssh_program_is_internal() {
    let mut target = running_target("reach-no-program");
    let missing = target.dir.join("no-such-ssh");
    target.set_env("SYSEMBLE_TARGET_SSH", &missing);
    let login = make_login(
        &target,
        "no-program",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    let value = assert_error(&run, "internal");
    assert!(value["error"]["message"].as_str().unwrap().contains("ssh"));
    assert_cleanup(&target, &login);
}

#[test]
fn get_leaves_no_extra_files_on_success_or_failure() {
    let target = running_target("reach-get-files");
    let destination_dir = target.dir.join("get-destination");
    fs::create_dir(&destination_dir).unwrap();
    let source = target.dir.join("remote-file");
    fs::write(&source, b"payload").unwrap();
    configure(&target, &[format!("stdout_file={}", source.display())]);
    let login = make_login(
        &target,
        "get-files",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let destination = destination_dir.join("file");
    let run = run_command(
        &target,
        "get",
        &get_extra(&login, "10", "/tmp/remote", &destination),
    );
    assert_ok(&run);
    assert_eq!(fs::read(&destination).unwrap(), b"payload");
    let entries: Vec<String> = fs::read_dir(&destination_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["file".to_string()]);
    assert_cleanup(&target, &login);

    let stderr_file = target.dir.join("get-failure.err");
    fs::write(&stderr_file, b"cat: no\n").unwrap();
    configure(
        &target,
        &[
            "exit_code=1".to_string(),
            format!("stderr_file={}", stderr_file.display()),
        ],
    );
    let login = make_login(
        &target,
        "get-files-fail",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let failed = destination_dir.join("failed");
    let run = run_command(
        &target,
        "get",
        &get_extra(&login, "10", "/tmp/remote", &failed),
    );
    assert_error(&run, "refused");
    let entries: Vec<String> = fs::read_dir(&destination_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["file".to_string()]);
    assert!(!failed.exists());
    assert_cleanup(&target, &login);
}

#[test]
fn a_login_file_that_is_a_link_is_refused_and_only_the_link_is_removed() {
    let target = running_target("reach-login-link");
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let real = make_login(
        &target,
        "real",
        r#"{"version":1,"user":"dev","password":"link-secret"}"#,
    );
    let link = real.with_file_name("link.json");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let run = exec_run(&target, &link, "10", &command, &out, &err);
    let value = assert_error(&run, "invalid");
    assert!(!value.to_string().contains("link-secret"));
    assert!(
        fs::symlink_metadata(&link).is_err(),
        "the link was left behind"
    );
    assert!(real.exists(), "the file behind the link was removed");
    assert!(
        !read_log(&target).contains("ControlMaster=yes"),
        "a connection was attempted with a login file that is a link"
    );
}

#[test]
fn a_login_key_larger_than_the_limit_is_invalid() {
    let target = running_target("reach-key-large");
    let command = command_file(&target, "command.txt", "true");
    let out = target.dir.join("out");
    let err = target.dir.join("err");
    let key = target.dir.join("big-key");
    fs::write(&key, vec![b'k'; 65_537]).unwrap();
    let login = make_login(
        &target,
        "key-large",
        &format!(r#"{{"version":1,"user":"dev","key":"{}"}}"#, key.display()),
    );
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    assert_error(&run, "invalid");
    assert!(key.exists(), "the key itself must not be removed");
    assert_cleanup(&target, &login);
}

#[test]
fn put_does_not_follow_a_link_and_refuses_what_is_not_a_regular_file() {
    let target = running_target("reach-put-source");
    let real = target.dir.join("real.bin");
    fs::write(&real, b"content").unwrap();
    let link = target.dir.join("link.bin");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let directory = target.dir.join("a-directory");
    fs::create_dir(&directory).unwrap();
    for (name, source, code) in [
        ("link", &link, "invalid"),
        ("directory", &directory, "invalid"),
        ("missing", &target.dir.join("none.bin"), "not_found"),
    ] {
        let login = make_login(
            &target,
            name,
            r#"{"version":1,"user":"dev","password":"s"}"#,
        );
        let run = run_command(&target, "put", &put_extra(&login, "10", source, "/tmp/x"));
        assert_error(&run, code);
        assert!(
            !read_log(&target).contains("ControlMaster=yes"),
            "a connection was made for a source that is {name}"
        );
        assert_cleanup(&target, &login);
    }
    assert_eq!(fs::read(&real).unwrap(), b"content");
}

/// The digest in the answer is of the bytes that went to the target: it is
/// taken while they are sent, from the one file that was opened.
#[test]
fn put_reports_the_bytes_it_sent() {
    let target = running_target("reach-put-sent");
    let source = target.dir.join("payload.bin");
    let payload: Vec<u8> = (0..300_000u32).map(|n| (n % 251) as u8).collect();
    fs::write(&source, &payload).unwrap();
    let received = target.dir.join("received.bin");
    configure(&target, &[format!("capture_stdin={}", received.display())]);
    let login = make_login(
        &target,
        "sent",
        r#"{"version":1,"user":"dev","password":"s"}"#,
    );
    let run = run_command(
        &target,
        "put",
        &put_extra(&login, "10", &source, "/tmp/payload"),
    );
    let value = assert_ok(&run);
    let arrived = fs::read(&received).unwrap();
    assert_eq!(arrived, payload);
    assert_eq!(value["bytes"], payload.len());
    assert_eq!(value["sha256"], sha_hex(&arrived));
    assert_cleanup(&target, &login);
}
