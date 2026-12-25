//! Real login-service checks for the four target commands.
//!
//! The service is a temporary sshd listening only on a loopback high port. It
//! uses temporary host and user keys, a temporary configuration, and a
//! temporary authorized-keys file. Nothing is installed and no system user is
//! created. If the programs are unavailable, the test prints one skipped line
//! and passes. SYSEMBLE_REQUIRE_REAL_SSHD=1 turns those skips into failures.
#![cfg(target_os = "linux")]

mod support;

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::target::{json as json_run, sha_hex, Target};
use support::Run;

const REQUIRE_ENV: &str = "SYSEMBLE_REQUIRE_REAL_SSHD";

fn random_hex() -> String {
    let mut bytes = [0u8; 8];
    if let Ok(mut file) = File::open("/dev/urandom") {
        if file.read_exact(&mut bytes).is_ok() {
            let mut text = String::with_capacity(16);
            for byte in bytes {
                let _ = write!(&mut text, "{byte:02x}");
            }
            return text;
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{:016x}", (std::process::id() as u128) ^ nanos)
}

fn one_line(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_string()
}

fn required() -> bool {
    std::env::var(REQUIRE_ENV).ok().as_deref() == Some("1")
}

fn skip(reason: &str) {
    let line = format!("skipped: {}", one_line(reason));
    if required() {
        panic!("{line}");
    }
    eprintln!("{line}");
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in path.to_string_lossy().split(':') {
        if directory.is_empty() {
            continue;
        }
        let candidate = Path::new(directory).join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_sshd() -> Option<PathBuf> {
    let absolute = PathBuf::from("/usr/sbin/sshd");
    if absolute.is_file() {
        Some(absolute)
    } else {
        find_on_path("sshd")
    }
}

fn current_user() -> Option<String> {
    let output = Command::new("id").arg("-un").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let user = String::from_utf8(output.stdout).ok()?;
    let user = user.trim();
    if user.is_empty() {
        None
    } else {
        Some(user.to_string())
    }
}

/// What sshd has `user`'s commands run by, as in `/etc/passwd` or wherever
/// this system has it.
fn login_shell(user: &str) -> Option<String> {
    let output = Command::new("getent")
        .args(["passwd", user])
        .output()
        .ok()?;
    let line = String::from_utf8(output.stdout).ok()?;
    let shell = line.trim_end().split(':').nth(6)?;
    (!shell.is_empty()).then(|| shell.to_string())
}

fn is_posix(shell: &str) -> bool {
    let name = shell.rsplit('/').next().unwrap_or(shell);
    ["sh", "ash", "bash", "dash", "ksh", "mksh", "zsh"].contains(&name)
}

fn free_port() -> Option<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    listener.local_addr().ok().map(|address| address.port())
}

fn tail_lines(path: &Path, limit: usize) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<&str> = text.lines().collect();
    if lines.len() > limit {
        lines.drain(..lines.len() - limit);
    }
    lines.join(" | ")
}

struct RealSshd {
    dir: PathBuf,
    child: Option<Child>,
    stderr_path: PathBuf,
}

impl RealSshd {
    fn new() -> Result<RealSshd, String> {
        let dir = std::env::temp_dir().join(format!(
            "sysemble-real-sshd-{}-{}",
            std::process::id(),
            random_hex()
        ));
        fs::create_dir(&dir)
            .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("cannot protect {}: {error}", dir.display()))?;
        Ok(RealSshd {
            stderr_path: dir.join("sshd.stderr"),
            dir,
            child: None,
        })
    }

    /// `shell`: the user's login shell when it is not one the commands of
    /// this test are written for. It then hands each of them to `/bin/sh`,
    /// in whose place it is, so that their ends reach sshd unchanged.
    fn start(
        &mut self,
        sshd: &Path,
        keygen: &Path,
        port: u16,
        shell: Option<&str>,
    ) -> Result<(), String> {
        let host_key = self.dir.join("host_key");
        let user_key = self.dir.join("user_key");
        for key in [&host_key, &user_key] {
            let output = Command::new(keygen)
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(key)
                .stdin(Stdio::null())
                .output()
                .map_err(|error| format!("cannot run the key generator: {error}"))?;
            if !output.status.success() {
                return Err(format!(
                    "key generation failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
        }
        let public_key = fs::read(user_key.with_extension("pub"))
            .map_err(|error| format!("cannot read the user public key: {error}"))?;
        let authorized_keys = self.dir.join("authorized_keys");
        fs::write(&authorized_keys, public_key)
            .map_err(|error| format!("cannot write authorized_keys: {error}"))?;
        fs::set_permissions(&authorized_keys, fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("cannot protect authorized_keys: {error}"))?;
        let config = self.dir.join("sshd_config");
        let mut contents = format!(
            "ListenAddress 127.0.0.1\n\
             Port {port}\n\
             HostKey {host}\n\
             PidFile {pid}\n\
             AuthorizedKeysFile {authorized}\n\
             StrictModes no\n\
             UsePAM no\n\
             PasswordAuthentication no\n\
             KbdInteractiveAuthentication no\n\
             PubkeyAuthentication yes\n\
             LogLevel ERROR\n",
            host = host_key.display(),
            pid = self.dir.join("sshd.pid").display(),
            authorized = authorized_keys.display(),
        );
        if let Some(shell) = shell {
            eprintln!("the login shell here is {shell}: the commands go through /bin/sh");
            contents.push_str("ForceCommand exec /bin/sh -c \"$SSH_ORIGINAL_COMMAND\"\n");
        }
        fs::write(&config, contents)
            .map_err(|error| format!("cannot write sshd_config: {error}"))?;
        fs::set_permissions(&config, fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("cannot protect sshd_config: {error}"))?;
        let stderr = File::create(&self.stderr_path)
            .map_err(|error| format!("cannot create sshd stderr: {error}"))?;
        let child = Command::new(sshd)
            .args(["-D", "-e", "-f"])
            .arg(&config)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr))
            .spawn()
            .map_err(|error| format!("cannot start sshd: {error}"))?;
        self.child = Some(child);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(child) = self.child.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    self.child = None;
                    return Err(format!(
                        "sshd exited ({status}): {}",
                        tail_lines(&self.stderr_path, 8)
                    ));
                }
            }
            if TcpStream::connect_timeout(
                &format!("127.0.0.1:{port}")
                    .parse()
                    .expect("loopback address"),
                Duration::from_millis(200),
            )
            .is_ok()
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "sshd did not listen within 5 seconds: {}",
                    tail_lines(&self.stderr_path, 8)
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            unsafe {
                libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
            }
            let deadline = Instant::now() + Duration::from_secs(1);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    _ => {
                        unsafe {
                            libc::kill(child.id() as libc::pid_t, libc::SIGKILL);
                        }
                        break;
                    }
                }
            }
            let _ = child.wait();
        }
    }

    fn sshd_error(&self) -> String {
        tail_lines(&self.stderr_path, 8)
    }
}

impl Drop for RealSshd {
    fn drop(&mut self) {
        self.stop();
        support::remove_tree(&self.dir);
    }
}

fn command_file(target: &Target, name: &str, command: &str) -> PathBuf {
    let path = target.dir.join(name);
    fs::write(&path, command).unwrap();
    path
}

fn key_login(target: &Target, service: &RealSshd, user: &str, name: &str) -> PathBuf {
    let exchange = target.dir.join("exchange");
    fs::create_dir_all(&exchange).unwrap();
    fs::set_permissions(&exchange, fs::Permissions::from_mode(0o700)).unwrap();
    let path = exchange.join(format!("{name}.json"));
    let body = json!({
        "version": 1,
        "user": user,
        "key": service.dir.join("user_key").to_string_lossy(),
    });
    fs::write(&path, serde_json::to_vec(&body).unwrap()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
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

fn running_target(port: u16) -> Target {
    let target = Target::new("real-sshd-target");
    let disk = target.write("disk.img", b"raw disk content\n");
    let launch = target.launch("x86_64", "uefi", true, &disk, "disk", json!([]), Some(port));
    let run = target.up_new(&launch);
    assert_eq!(run.code(), 0, "up failed: {} {}", run.stdout, run.stderr);
    let mut state = target.last_state();
    state["ssh_port"] = json!(port);
    fs::write(
        target.state_dir.join("state.json"),
        serde_json::to_vec(&state).unwrap(),
    )
    .unwrap();
    target
}

fn random_bytes(count: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(count);
    let mut file = File::open("/dev/urandom").expect("random source");
    let mut buffer = [0u8; 8192];
    while bytes.len() < count {
        let take = buffer.len().min(count - bytes.len());
        let read = file.read(&mut buffer[..take]).expect("random bytes");
        assert!(read > 0, "random source ended");
        bytes.extend_from_slice(&buffer[..read]);
    }
    bytes
}

fn control_socket_processes(state_dir: &Path) -> Vec<String> {
    let prefix = format!("ControlPath={}", state_dir.join("ssh").display());
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return found;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let path = entry.path().join("cmdline");
        let Ok(bytes) = fs::read(path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes).replace('\0', " ");
        if text.contains(&prefix) {
            found.push(format!("{}: {text}", entry.path().display()));
        }
    }
    found
}

fn wait_no_control_processes(state_dir: &Path) {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let found = control_socket_processes(state_dir);
        if found.is_empty() {
            return;
        }
        if Instant::now() >= deadline {
            panic!("leftover ssh processes: {found:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn real_sshd_private_key_flow() {
    eprintln!("skipped (password login): needs a system user with a password");

    let Some(sshd) = find_sshd() else {
        skip("sshd not found at /usr/sbin/sshd or on PATH");
        return;
    };
    let Some(_ssh) = find_on_path("ssh") else {
        skip("ssh not found on PATH");
        return;
    };
    let Some(keygen) = find_on_path("ssh-keygen") else {
        skip("ssh-keygen not found on PATH");
        return;
    };
    let Some(user) = current_user() else {
        skip("cannot determine the current user with id -un");
        return;
    };
    let Some(port) = free_port() else {
        skip("cannot allocate a loopback high port");
        return;
    };
    let mut service = match RealSshd::new() {
        Ok(service) => service,
        Err(error) => {
            skip(&error);
            return;
        }
    };
    let shell = login_shell(&user).filter(|shell| !is_posix(shell));
    if let Err(error) = service.start(&sshd, &keygen, port, shell.as_deref()) {
        skip(&format!("{error}; {}", service.sshd_error()));
        return;
    }
    let target = running_target(port);

    let command = command_file(
        &target,
        "exit3.txt",
        "printf hello; printf oops >&2; exit 3",
    );
    let out = target.dir.join("exit3.out");
    let err = target.dir.join("exit3.err");
    let login = key_login(&target, &service, &user, "exit3");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    let value = assert_ok(&run);
    assert_eq!(value["exit_code"], 3);
    assert_eq!(value["stdout_bytes"], 5);
    assert_eq!(value["stderr_bytes"], 4);
    assert_eq!(fs::read(&out).unwrap(), b"hello");
    assert_eq!(fs::read(&err).unwrap(), b"oops");
    assert_eq!(value["stdout_sha256"], sha_hex(b"hello"));
    assert_eq!(value["stderr_sha256"], sha_hex(b"oops"));

    let command = command_file(&target, "exit255.txt", "exit 255");
    let login = key_login(&target, &service, &user, "exit255");
    let run = exec_run(
        &target,
        &login,
        "10",
        &command,
        &target.dir.join("exit255.out"),
        &target.dir.join("exit255.err"),
    );
    assert_ok(&run);
    assert_eq!(json_run(&run)["exit_code"], 255);

    let command = command_file(&target, "killed.txt", "kill -9 $$");
    let login = key_login(&target, &service, &user, "killed");
    let run = exec_run(
        &target,
        &login,
        "10",
        &command,
        &target.dir.join("killed.out"),
        &target.dir.join("killed.err"),
    );
    assert_ok(&run);
    assert_eq!(json_run(&run)["exit_code"], 255);

    let remote_dir = service.dir.join("remote work");
    fs::create_dir(&remote_dir).unwrap();
    fs::set_permissions(&remote_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let remote_file = remote_dir.join("it's a payload.bin");
    let local_file = target.dir.join("payload.bin");
    let payload = random_bytes(1_048_576);
    fs::write(&local_file, &payload).unwrap();
    let login = key_login(&target, &service, &user, "put");
    let run = run_command(
        &target,
        "put",
        &put_extra(&login, "20", &local_file, remote_file.to_str().unwrap()),
    );
    let value = assert_ok(&run);
    assert_eq!(value["bytes"], 1_048_576);
    assert_eq!(value["sha256"], sha_hex(&payload));
    let login = key_login(&target, &service, &user, "sha");
    let run = run_command(
        &target,
        "sha256",
        &sha_extra(&login, "20", remote_file.to_str().unwrap()),
    );
    let value = assert_ok(&run);
    assert_eq!(value["bytes"], 1_048_576);
    assert_eq!(value["sha256"], sha_hex(&payload));
    let local_back = target.dir.join("payload.back");
    let login = key_login(&target, &service, &user, "get");
    let run = run_command(
        &target,
        "get",
        &get_extra(&login, "20", remote_file.to_str().unwrap(), &local_back),
    );
    assert_ok(&run);
    assert_eq!(fs::read(&local_back).unwrap(), payload);

    let missing = remote_dir.join("missing");
    let login = key_login(&target, &service, &user, "missing");
    let run = run_command(
        &target,
        "get",
        &get_extra(
            &login,
            "10",
            missing.to_str().unwrap(),
            &target.dir.join("missing.out"),
        ),
    );
    let value = assert_error(&run, "refused");
    assert!(value["error"]["message"].as_str().unwrap().contains("cat"));

    let no_dir = remote_dir.join("no-such-directory").join("file");
    let login = key_login(&target, &service, &user, "no-dir");
    let run = run_command(
        &target,
        "put",
        &put_extra(&login, "10", &local_file, no_dir.to_str().unwrap()),
    );
    assert_error(&run, "refused");

    let command = command_file(&target, "large-output.txt", "head -c 200000 /dev/zero");
    let out = target.dir.join("large.out");
    let err = target.dir.join("large.err");
    let login = key_login(&target, &service, &user, "large");
    let run = exec_run(&target, &login, "10", &command, &out, &err);
    let value = assert_ok(&run);
    assert_eq!(value["exit_code"], 0);
    assert_eq!(value["stdout_bytes"], 65_536);
    assert_eq!(value["stdout_dropped"], 134_464);
    assert_eq!(fs::read(&out).unwrap().len(), 65_536);
    assert_eq!(value["stderr_bytes"], 0);

    let command = command_file(&target, "sleep.txt", "sleep 30");
    let login = key_login(&target, &service, &user, "timeout");
    let started = Instant::now();
    let run = exec_run(
        &target,
        &login,
        "2",
        &command,
        &target.dir.join("sleep.out"),
        &target.dir.join("sleep.err"),
    );
    assert_error(&run, "timeout");
    assert!(
        started.elapsed() < Duration::from_millis(3_500),
        "timeout took {:?}",
        started.elapsed()
    );
    wait_no_control_processes(&target.state_dir);

    let unauthorized = service.dir.join("unauthorized_key");
    let output = Command::new(&keygen)
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&unauthorized)
        .stdin(Stdio::null())
        .output()
        .expect("generate an unauthorized key");
    assert!(output.status.success());
    let login = key_login(&target, &service, &user, "unauthorized");
    let body = json!({
        "version": 1,
        "user": user,
        "key": unauthorized.to_string_lossy(),
    });
    fs::write(&login, serde_json::to_vec(&body).unwrap()).unwrap();
    fs::set_permissions(&login, fs::Permissions::from_mode(0o600)).unwrap();
    let command = command_file(&target, "true.txt", "true");
    let run = exec_run(
        &target,
        &login,
        "10",
        &command,
        &target.dir.join("unauthorized.out"),
        &target.dir.join("unauthorized.err"),
    );
    let value = assert_error(&run, "unreachable");
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Permission denied"),
        "reply: {value}"
    );

    service.stop();
    let login = key_login(&target, &service, &user, "stopped");
    let run = exec_run(
        &target,
        &login,
        "10",
        &command,
        &target.dir.join("stopped.out"),
        &target.dir.join("stopped.err"),
    );
    assert_error(&run, "unreachable");
}
