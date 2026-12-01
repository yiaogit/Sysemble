//! The `ExecBackend` interface and the SSH implementation.
//!
//! P2-a ships exactly one backend: [`SshExecBackend`], which runs the host's
//! `ssh` client against the guest's `sshd` over the VZ NAT network. The backend
//! never builds a shell string from raw user input: every remote argv element,
//! environment assignment, and working directory is POSIX single-quote quoted
//! before it is joined into the single command ssh receives.
//!
//! Every request uses `ssh -tt`: the pty makes a connection drop deliver a
//! hangup to the remote `timeout`/command, so a command that ignores SIGTERM
//! cannot survive the SSH client. The tradeoff is that the guest's stdout and
//! stderr share the pty; `stdout` carries both streams and `stderr` is empty
//! for remote output (local ssh diagnostics still go to stderr).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::EnvError;

/// A request to run one argv command in the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecRequest {
    pub argv: Vec<String>,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    pub timeout: Duration,
    pub max_bytes: usize,
    pub stdin: Option<Vec<u8>>,
}

impl ExecRequest {
    /// A request with the P2-b defaults: no cwd/env/stdin, a 120 s timeout, and
    /// a 1 MiB per-stream limit.
    pub fn new(argv: Vec<String>) -> Self {
        Self {
            argv,
            cwd: None,
            env: Vec::new(),
            timeout: Duration::from_secs(120),
            max_bytes: 1024 * 1024,
            stdin: None,
        }
    }
}

/// The result of one remote command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecResult {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub duration: Duration,
    pub truncated: bool,
}

/// The outcome of a backend health probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    /// Reserved for a future authenticated banner probe; currently empty.
    pub banner: String,
    /// Whether a trivial `true` command ran successfully.
    pub exec_ok: bool,
}

/// How `env exec` (P2-b) will talk to a running environment.
pub trait ExecBackend: Send + Sync {
    fn exec(&self, req: ExecRequest) -> Result<ExecResult, EnvError>;
    fn health(&self) -> Result<Health, EnvError>;
}

/// Quote one value for a POSIX shell by wrapping it in single quotes.
///
/// Embedded single quotes are escaped as `'\''`, so spaces, `$()`, backticks,
/// and newlines all stay literal data. Every remote argv element, environment
/// assignment, and working directory goes through this function.
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Seconds between the remote `timeout` TERM and its follow-up KILL.
///
/// The local SSH client is stopped after `request.timeout`, and the remote
/// `timeout` fires at the same duration; this grace covers shells that need a
/// moment to reap the TERM-ed process tree (M0-L8).
pub const REMOTE_KILL_AFTER_SECS: u64 = 5;

/// `^[A-Za-z_][A-Za-z0-9_]*$`
pub fn is_env_name(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Reject an environment variable name that a POSIX shell would not treat as
/// one assignment. Without this, a key containing spaces or `;` would escape
/// `env KEY=VALUE` and run arbitrary commands in the guest (M0-L7).
pub fn validate_env_name(key: &str) -> Result<(), EnvError> {
    if is_env_name(key) {
        Ok(())
    } else {
        Err(EnvError::usage(format!(
            "environment variable name `{key}` is invalid; it must match              ^[A-Za-z_][A-Za-z0-9_]*$"
        )))
    }
}

/// The single command string sent to the remote shell.
///
/// The command runs under `timeout --kill-after` so that a local deadline kills
/// the remote process tree even if the SSH transport stays up. The remote
/// timeout fires at the same deadline as the local one; if the connection drops
/// first, sshd sends SIGHUP to `timeout`, which forwards it to the command
/// group. `exec` makes `timeout` the direct child of sshd so that hangup
/// reaches it (M0-L8).
pub fn remote_command(request: &ExecRequest) -> Result<String, EnvError> {
    if request.argv.is_empty() {
        return Err(EnvError::usage(
            "exec requires at least one argv element (an empty argv has nothing to run)",
        ));
    }
    for (key, _) in &request.env {
        validate_env_name(key)?;
    }

    let mut parts: Vec<String> = Vec::new();
    if let Some(cwd) = &request.cwd {
        parts.push(format!("cd {} &&", shell_quote(cwd)));
    }
    if !request.env.is_empty() {
        let mut env_parts = vec!["env".to_string()];
        for (key, value) in &request.env {
            env_parts.push(shell_quote(&format!("{key}={value}")));
        }
        parts.push(env_parts.join(" "));
    }
    parts.extend(request.argv.iter().map(|argument| shell_quote(argument)));
    let inner = parts.join(" ");
    let seconds = request.timeout.as_secs().max(1);
    // `-tt` gives the remote command a controlling terminal. Without it sshd
    // does not send a hangup when the connection closes, and a remote command
    // that ignores SIGTERM (e.g. a supervised build) would outlive `env`. The
    // pty is put in raw-output mode so LF is not turned into CRLF.
    Ok(format!(
        "stty -onlcr 2>/dev/null; exec timeout --kill-after={REMOTE_KILL_AFTER_SECS}s \
         --signal=TERM {seconds}s sh -c {}",
        shell_quote(&inner)
    ))
}

/// Build the full `ssh` argv for one request. Index 0 is the program path.
#[allow(clippy::too_many_arguments)]
pub fn ssh_argv(
    ssh_program: &Path,
    host: &str,
    port: u16,
    user: &str,
    key: &Path,
    known_hosts: &Path,
    connect_timeout_secs: u64,
    request: &ExecRequest,
) -> Result<Vec<String>, EnvError> {
    ssh_argv_with_tty(
        ssh_program,
        host,
        port,
        user,
        key,
        known_hosts,
        connect_timeout_secs,
        request,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn ssh_argv_with_tty(
    ssh_program: &Path,
    host: &str,
    port: u16,
    user: &str,
    key: &Path,
    known_hosts: &Path,
    connect_timeout_secs: u64,
    request: &ExecRequest,
    request_tty: bool,
) -> Result<Vec<String>, EnvError> {
    let remote = remote_command(request)?;
    let mut argv = vec![ssh_program.to_string_lossy().into_owned()];
    if request_tty {
        argv.push("-tt".to_string());
    }
    argv.extend([
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "IdentitiesOnly=yes".to_string(),
        "-o".to_string(),
        "StrictHostKeyChecking=yes".to_string(),
        "-o".to_string(),
        format!("UserKnownHostsFile={}", known_hosts.to_string_lossy()),
        "-o".to_string(),
        format!("ConnectTimeout={connect_timeout_secs}"),
        "-i".to_string(),
        key.to_string_lossy().into_owned(),
        "-p".to_string(),
        port.to_string(),
        format!("{user}@{host}"),
        "--".to_string(),
        remote,
    ]);
    Ok(argv)
}

/// SSH transport to one guest.
#[derive(Debug, Clone)]
pub struct SshExecBackend {
    ssh_program: PathBuf,
    host: String,
    port: u16,
    user: String,
    key: PathBuf,
    known_hosts: PathBuf,
    connect_timeout_secs: u64,
}

impl SshExecBackend {
    pub fn new(
        ssh_program: impl Into<PathBuf>,
        host: impl Into<String>,
        port: u16,
        user: impl Into<String>,
        key: impl Into<PathBuf>,
        known_hosts: impl Into<PathBuf>,
    ) -> Self {
        Self {
            ssh_program: ssh_program.into(),
            host: host.into(),
            port,
            user: user.into(),
            key: key.into(),
            known_hosts: known_hosts.into(),
            connect_timeout_secs: 5,
        }
    }

    /// Override `-o ConnectTimeout` (default 5 seconds).
    pub fn with_connect_timeout(mut self, seconds: u64) -> Self {
        self.connect_timeout_secs = seconds.max(1);
        self
    }

    /// The exact argv this backend runs (index 0 is the ssh program).
    pub fn argv_for(&self, request: &ExecRequest) -> Result<Vec<String>, EnvError> {
        ssh_argv(
            &self.ssh_program,
            &self.host,
            self.port,
            &self.user,
            &self.key,
            &self.known_hosts,
            self.connect_timeout_secs,
            request,
        )
    }

    fn exec_inner(&self, request: ExecRequest) -> Result<ExecResult, EnvError> {
        if request.argv.is_empty() {
            return Err(EnvError::usage(
                "exec requires at least one argv element (an empty argv has nothing to run)",
            ));
        }

        let argv = self.argv_for(&request)?;
        self.exec_argv(argv, &request)
    }

    /// Spawn an already-built ssh argv and enforce the request deadline.
    fn exec_argv(&self, argv: Vec<String>, request: &ExecRequest) -> Result<ExecResult, EnvError> {
        let started = Instant::now();
        let max_bytes = request.max_bytes;

        let mut command = Command::new(&argv[0]);
        command.args(&argv[1..]);
        command.stdin(if request.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());

        let mut child = command.spawn().map_err(|source| EnvError::Io {
            path: PathBuf::from(&argv[0]),
            source,
        })?;

        let stdin_writer = request.stdin.clone().map(|bytes| {
            let mut handle = child.stdin.take().expect("stdin was piped");
            std::thread::spawn(move || {
                let _ = handle.write_all(&bytes);
                let _ = handle.flush();
            })
        });

        let stdout = child.stdout.take().expect("stdout was piped");
        let stderr = child.stderr.take().expect("stderr was piped");
        let stdout_reader = std::thread::spawn(move || read_capped(stdout, max_bytes));
        let stderr_reader = std::thread::spawn(move || read_capped(stderr, max_bytes));

        let deadline = started + request.timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let (stdout, stdout_truncated) = join_reader(stdout_reader);
                    let (stderr, stderr_truncated) = join_reader(stderr_reader);
                    if let Some(writer) = stdin_writer {
                        let _ = writer.join();
                    }
                    let exit_code = status.code().unwrap_or(-1);
                    if exit_code == 255 {
                        // ssh(1) uses 255 for its own failures (connection,
                        // authentication, host-key verification). A remote
                        // command cannot be distinguished from this, which is
                        // the documented OpenSSH convention.
                        return Err(EnvError::ssh(format!(
                            "ssh exited 255 running `{}`: {}",
                            request.argv.join(" "),
                            String::from_utf8_lossy(&stderr).trim()
                        )));
                    }
                    return Ok(ExecResult {
                        exit_code,
                        stdout,
                        stderr,
                        duration: started.elapsed(),
                        truncated: stdout_truncated || stderr_truncated,
                    });
                }
                Ok(None) => {}
                Err(source) => {
                    return Err(EnvError::Io {
                        path: PathBuf::from(&argv[0]),
                        source,
                    })
                }
            }

            if Instant::now() >= deadline {
                // SIGTERM, two seconds of grace, then SIGKILL.
                #[cfg(unix)]
                {
                    let _ = crate::process::terminate(child.id() as i32);
                }
                let grace = Instant::now() + Duration::from_secs(2);
                while Instant::now() < grace {
                    match child.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                        Err(_) => break,
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                if let Some(writer) = stdin_writer {
                    let _ = writer.join();
                }
                return Err(EnvError::timeout(
                    request.timeout.as_secs().max(1),
                    format!(
                        "ssh exec `{}` against {}@{}:{} did not finish",
                        request.argv.join(" "),
                        self.user,
                        self.host,
                        self.port
                    ),
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn join_reader(handle: std::thread::JoinHandle<(Vec<u8>, bool)>) -> (Vec<u8>, bool) {
    handle.join().unwrap_or_default()
}

fn read_capped<R: Read>(mut reader: R, max_bytes: usize) -> (Vec<u8>, bool) {
    let mut collected = Vec::new();
    let mut buffer = [0u8; 16 * 1024];
    let mut truncated = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                let remaining = max_bytes.saturating_sub(collected.len());
                if read > remaining {
                    truncated = true;
                }
                if remaining > 0 {
                    collected.extend_from_slice(&buffer[..read.min(remaining)]);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    (collected, truncated)
}

impl ExecBackend for SshExecBackend {
    fn exec(&self, req: ExecRequest) -> Result<ExecResult, EnvError> {
        self.exec_inner(req)
    }

    fn health(&self) -> Result<Health, EnvError> {
        // Do not open an unauthenticated TCP connection just to read the
        // banner: modern OpenSSH (PerSourcePenalties) penalises "connections
        // without attempting authentication", and `env up` polls health while
        // the guest boots. A successful authenticated `true` is the health
        // signal that matters; the banner is intentionally not collected.
        let request = ExecRequest {
            argv: vec!["true".to_string()],
            cwd: None,
            env: Vec::new(),
            timeout: Duration::from_secs(10),
            max_bytes: 4096,
            stdin: None,
        };
        // Health deliberately does not request a pty: an authenticated,
        // non-interactive connection is enough, and keeping the health probe
        // pty-free avoids perturbing sshd's per-source accounting in the guest.
        let argv = ssh_argv_with_tty(
            &self.ssh_program,
            &self.host,
            self.port,
            &self.user,
            &self.key,
            &self.known_hosts,
            self.connect_timeout_secs,
            &request,
            false,
        )?;
        let result = self.exec_argv(argv, &request)?;
        if result.exit_code != 0 {
            return Err(EnvError::ssh(format!(
                "`true` over ssh exited {} (stdout/stderr: {})",
                result.exit_code,
                String::from_utf8_lossy(&result.stdout).trim()
            )));
        }
        Ok(Health {
            banner: String::new(),
            exec_ok: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(argv: &[&str]) -> ExecRequest {
        ExecRequest {
            argv: argv.iter().map(|value| value.to_string()).collect(),
            cwd: None,
            env: Vec::new(),
            timeout: Duration::from_secs(5),
            max_bytes: 1024,
            stdin: None,
        }
    }

    fn temp_dir(label: &str) -> PathBuf {
        static NEXT_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("sysemble-exec-{}-{id}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A fake `ssh` that behaves according to `<dir>/mode`.
    fn fake_ssh(dir: &Path, mode: &str) -> PathBuf {
        let path = dir.join("fake-ssh");
        std::fs::write(
            &path,
            r#"#!/bin/sh
DIR=$(dirname "$0")
MODE=$(cat "$DIR/mode")
case "$MODE" in
  zero)
    printf 'ok\n'
    exit 0
    ;;
  nonzero)
    printf 'out\n'
    printf 'err\n' >&2
    exit 7
    ;;
  sshfail)
    printf 'ssh: connect to host 192.168.64.5 port 22: Connection refused\n' >&2
    exit 255
    ;;
  truncate)
    dd if=/dev/zero bs=1000 count=100 2>/dev/null | tr '\000' 'a'
    dd if=/dev/zero bs=1000 count=50 2>/dev/null | tr '\000' 'b' >&2
    exit 0
    ;;
  sleep)
    exec sleep 30
    ;;
  stdin)
    cat
    exit 0
    ;;
esac
exit 1
"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(dir.join("mode"), mode).unwrap();
        path
    }

    fn backend(dir: &Path, mode: &str) -> SshExecBackend {
        let ssh = fake_ssh(dir, mode);
        SshExecBackend::new(
            ssh,
            "192.168.64.5",
            22,
            "dev",
            dir.join("id_ed25519"),
            dir.join("known_hosts"),
        )
    }

    #[test]
    fn quotes_shell_arguments() {
        assert_eq!(shell_quote("plain"), "'plain'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("hello world"), "'hello world'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote("$(rm -rf /)"), "'$(rm -rf /)'");
        assert_eq!(shell_quote("`id`"), "'`id`'");
        assert_eq!(shell_quote("a\nb"), "'a\nb'");
        assert_eq!(shell_quote("semi;colon"), "'semi;colon'");
    }

    /// The exact string [`remote_command`] wraps around one shell command.
    fn wrapped(seconds: u64, inner: &str) -> String {
        format!(
            "stty -onlcr 2>/dev/null; exec timeout --kill-after={REMOTE_KILL_AFTER_SECS}s \
             --signal=TERM {seconds}s sh -c {}",
            shell_quote(inner)
        )
    }

    #[test]
    fn builds_the_remote_command() {
        let mut req = request(&["echo", "hello world"]);
        assert_eq!(
            remote_command(&req).unwrap(),
            wrapped(5, "'echo' 'hello world'")
        );

        req.cwd = Some("/work dir".to_string());
        assert_eq!(
            remote_command(&req).unwrap(),
            wrapped(5, "cd '/work dir' && 'echo' 'hello world'")
        );

        req.env = vec![
            ("A".to_string(), "1".to_string()),
            ("B".to_string(), "two words".to_string()),
        ];
        assert_eq!(
            remote_command(&req).unwrap(),
            wrapped(
                5,
                "cd '/work dir' && env 'A=1' 'B=two words' 'echo' 'hello world'"
            )
        );

        let injected = request(&["echo", "x'; touch /tmp/pwn; '"]);
        assert_eq!(
            remote_command(&injected).unwrap(),
            wrapped(5, "'echo' 'x'\\''; touch /tmp/pwn; '\\'''")
        );
    }

    #[test]
    fn l8_remote_commands_are_wrapped_in_timeout() {
        let mut req = request(&["sleep", "30"]);
        req.timeout = Duration::from_secs(42);
        let command = remote_command(&req).unwrap();
        assert!(
            command.starts_with("stty -onlcr 2>/dev/null; exec timeout "),
            "{command}"
        );
        assert!(
            command.contains("--kill-after=5s"),
            "a TERM-ignoring command must still be KILLed: {command}"
        );
        assert!(command.contains("--signal=TERM 42s "), "{command}");
        assert!(command.contains("sh -c "), "{command}");
        assert!(command.contains(&shell_quote("'sleep' '30'")), "{command}");

        // A sub-second timeout still gets a positive duration.
        req.timeout = Duration::from_millis(1);
        let command = remote_command(&req).unwrap();
        assert!(command.contains("--signal=TERM 1s "), "{command}");
    }

    #[test]
    fn l8_ssh_argv_requests_a_pty_for_disconnect_termination() {
        let dir = temp_dir("l8-pty");
        let req = request(&["sleep", "300"]);
        let argv = ssh_argv(
            &dir.join("ssh"),
            "192.168.64.5",
            22,
            "dev",
            &dir.join("key"),
            &dir.join("known_hosts"),
            5,
            &req,
        )
        .unwrap();
        assert!(argv.iter().any(|arg| arg == "-tt"), "{argv:?}");
        assert!(
            argv.last()
                .unwrap()
                .starts_with("stty -onlcr 2>/dev/null; exec timeout "),
            "{}",
            argv.last().unwrap()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn l7_rejects_invalid_env_names() {
        for key in [
            "", " A", "A B", "A;B", "A=B", "1A", "A-B", "A$B", "A\nB", "é",
        ] {
            let mut req = request(&["true"]);
            req.env = vec![(key.to_string(), "x".to_string())];
            let error = remote_command(&req).expect_err("invalid env name must be rejected");
            assert_eq!(error.exit_code(), 2, "`{key}`: {error}");
            assert!(
                error.to_string().contains("environment variable name"),
                "`{key}`: {error}"
            );
        }
    }

    #[test]
    fn l7_invalid_env_names_do_not_spawn_ssh() {
        for key in ["A B", "A;id", "A=B", "", "1A"] {
            let dir = temp_dir("l7-spawn");
            let marker = dir.join("ssh-ran");
            let ssh = dir.join("ssh");
            std::fs::write(&ssh, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let backend = SshExecBackend::new(
                ssh,
                "192.168.64.5",
                22,
                "dev",
                dir.join("key"),
                dir.join("known_hosts"),
            );
            let mut req = request(&["true"]);
            req.env = vec![(key.to_string(), "x".to_string())];
            let error = backend
                .exec(req)
                .expect_err("invalid env name must stop exec");
            assert_eq!(error.exit_code(), 2);
            assert!(!marker.exists(), "ssh must not run for env name `{key}`");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn accepts_valid_env_names() {
        for key in ["A", "_A", "A1", "PATH", "a_b_c", "_1"] {
            let mut req = request(&["true"]);
            req.env = vec![(key.to_string(), "value".to_string())];
            assert!(
                remote_command(&req).is_ok(),
                "`{key}` should be a valid env name"
            );
        }
    }

    #[test]
    fn builds_the_fixed_ssh_argv() {
        let dir = temp_dir("argv");
        let ssh = dir.join("ssh");
        let key = dir.join("key");
        let known_hosts = dir.join("known_hosts");
        let req = request(&["rustc", "--version"]);
        let argv = ssh_argv(&ssh, "192.168.64.5", 22, "dev", &key, &known_hosts, 5, &req).unwrap();

        assert_eq!(argv[0], ssh.to_string_lossy());
        let joined = argv.join(" ");
        for expected in [
            "-tt",
            "BatchMode=yes",
            "IdentitiesOnly=yes",
            "StrictHostKeyChecking=yes",
            "UserKnownHostsFile=",
            "ConnectTimeout=5",
            "-i",
            "-p 22",
            "dev@192.168.64.5",
            "--",
        ] {
            assert!(
                joined.contains(expected),
                "missing `{expected}` in {joined}"
            );
        }
        assert_eq!(argv[argv.len() - 1], wrapped(5, "'rustc' '--version'"));
        assert_eq!(argv[argv.len() - 2], "--");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn returns_a_successful_result() {
        let dir = temp_dir("zero");
        let backend = backend(&dir, "zero");
        let result = backend.exec(request(&["echo", "hi"])).unwrap();
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.stdout, b"ok\n");
        assert!(result.stderr.is_empty());
        assert!(!result.truncated);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn returns_a_remote_non_zero_exit_as_a_result() {
        let dir = temp_dir("nonzero");
        let backend = backend(&dir, "nonzero");
        let result = backend.exec(request(&["false"])).unwrap();
        assert_eq!(result.exit_code, 7);
        assert_eq!(result.stdout, b"out\n");
        assert_eq!(result.stderr, b"err\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn distinguishes_ssh_failures() {
        let dir = temp_dir("sshfail");
        let backend = backend(&dir, "sshfail");
        let error = backend
            .exec(request(&["true"]))
            .expect_err("255 must be an SSH error");
        assert!(matches!(error, EnvError::Ssh { .. }));
        assert_eq!(error.exit_code(), 1);
        assert!(error.to_string().contains("255"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncates_each_stream_independently() {
        let dir = temp_dir("truncate");
        let backend = backend(&dir, "truncate");
        let mut req = request(&["cat", "big"]);
        req.max_bytes = 10;
        let result = backend.exec(req).unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(result.truncated, "truncation must be reported");
        assert_eq!(result.stdout.len(), 10);
        assert_eq!(result.stderr.len(), 10);
        assert!(result.stdout.iter().all(|byte| *byte == b'a'));
        assert!(result.stderr.iter().all(|byte| *byte == b'b'));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_the_timeout() {
        let dir = temp_dir("timeout");
        let backend = backend(&dir, "sleep");
        let mut req = request(&["sleep", "30"]);
        req.timeout = Duration::from_millis(200);
        let started = Instant::now();
        let error = backend.exec(req).expect_err("a sleeping ssh must time out");
        assert!(matches!(error, EnvError::Timeout { .. }), "{error:?}");
        assert_eq!(error.exit_code(), 4);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "timeout should be enforced promptly, took {:?}",
            started.elapsed()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn forwards_stdin() {
        let dir = temp_dir("stdin");
        let backend = backend(&dir, "stdin");
        let mut req = request(&["cat"]);
        req.stdin = Some(b"payload".to_vec());
        let result = backend.exec(req).unwrap();
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.stdout, b"payload");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_an_empty_argv() {
        let dir = temp_dir("empty");
        let backend = backend(&dir, "zero");
        let error = backend
            .exec(request(&[]))
            .expect_err("empty argv must be rejected");
        assert_eq!(error.exit_code(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn health_runs_true_over_authenticated_ssh() {
        let dir = temp_dir("health");
        let backend = backend(&dir, "zero");
        let health = backend.health().unwrap();
        assert!(health.exec_ok);
        assert!(health.banner.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn health_reports_ssh_failures() {
        let dir = temp_dir("health-fail");
        let backend = backend(&dir, "sshfail");
        let error = backend.health().expect_err("a failed ssh must fail health");
        assert!(matches!(error, EnvError::Ssh { .. }), "{error:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
