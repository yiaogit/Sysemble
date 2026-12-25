//! Guest execution behind one interface.
//!
//! The product implementation speaks SSH (one multiplexed master per
//! workspace); the test implementation runs local subprocesses. Both return the
//! same streaming events and exit codes.

pub mod local;
pub mod process;
pub mod ssh;
pub mod wrapper;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::server::event::EventSink;

/// Everything the executor needs to reach one workspace.
#[derive(Debug, Clone)]
pub struct WorkspaceAccess {
    pub name: String,
    pub address: String,
    /// What carries a connection when `address` is a socket file: the helper,
    /// whose `connect <socket>` joins its standard streams to it. Without one
    /// it is `nc -U`, which macOS has and a Linux host need not have.
    pub connector: Option<PathBuf>,
    pub user: String,
    pub port: u16,
    pub key: PathBuf,
    pub known_hosts: PathBuf,
    /// Host path of the control directory (shared at `/run/sysemble`).
    pub control_dir: PathBuf,
    /// Host path of the logs directory.
    pub logs_dir: PathBuf,
}

impl WorkspaceAccess {
    pub fn guest_control(&self) -> &'static str {
        "/run/sysemble"
    }

    /// The socket file the machine is reached through, when `address` is
    /// one: a sealed machine made from a checkpoint has no address on any
    /// network of the host's (MC contract item 3), and on a Linux host no
    /// machine has one (design 0037 §4.2).
    pub fn socket(&self) -> Option<&str> {
        self.address
            .starts_with('/')
            .then_some(self.address.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct ExecRequest {
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub timeout: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct ExecResult {
    pub exit_code: i32,
    pub duration_ms: u64,
}

/// What a short command printed on its standard output, and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedOutput {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Step {
    pub name: String,
    pub script: String,
}

#[derive(Debug, Clone)]
pub struct StepResult {
    pub name: String,
    pub exit_code: i32,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
    /// The exact truncated bytes behind `stdout`/`stderr`.
    pub stdout_raw: Vec<u8>,
    pub stderr_raw: Vec<u8>,
    pub stdout_dropped_bytes: u64,
    pub stderr_dropped_bytes: u64,
}

/// A socket carried into a workspace (design 0016 §4, §5). Dropping it
/// ends the carrying.
///
/// Over SSH it is a connection of its own (`ssh -N -R`), not a forward on
/// the shared master connection: that one goes away a minute after its last
/// command (`ControlPersist`), and the forwards on it would go with it.
pub struct Forward {
    child: Option<std::process::Child>,
}

impl Forward {
    /// Nothing to keep: the carrying stands by itself (a link, in tests).
    pub fn standing() -> Self {
        Self { child: None }
    }

    /// Carried by this process, for as long as it runs.
    pub fn process(child: std::process::Child) -> Self {
        Self { child: Some(child) }
    }

    /// Whether it still carries: a process that has ended does not.
    pub fn alive(&mut self) -> bool {
        match self.child.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => true,
        }
    }
}

impl Drop for Forward {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl std::fmt::Debug for Forward {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Forward")
            .field("pid", &self.child.as_ref().map(std::process::Child::id))
            .finish()
    }
}

/// Bytes to and from a socket file inside a workspace (design 0023 §3).
/// `close` ends both directions from another thread.
pub struct SocketStream {
    pub reader: Box<dyn std::io::Read + Send>,
    pub writer: Box<dyn std::io::Write + Send>,
    pub close: Box<dyn Fn() + Send + Sync>,
}

#[derive(Debug, Clone)]
pub struct UnitSpec {
    pub unit: String,
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Guest-side log files (K8).
    pub guest_out: String,
    pub guest_err: String,
    /// Guest-side durable result file (`exit_code` + `finished_at`).
    pub guest_result: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitResult {
    pub exit_code: i32,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UnitStatus {
    pub state: String,
    pub running: bool,
    pub exit_code: Option<i32>,
    /// One word from systemd's `Result`; empty while running.
    pub result: String,
}

#[derive(Debug, Clone)]
pub struct UnitLogPaths {
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone)]
pub struct UnitLogs {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub dropped_bytes: u64,
}

/// A live freeze command. The runtime keeps its stdin open as the "thaw now"
/// signal and reads stdout until the tool prints `frozen`.
pub trait FreezeSession: Send {
    fn wait_frozen(&mut self, timeout: Duration) -> Result<(), ExecError>;
    /// Close the tool's stdin and wait (bounded) for it to exit. A non-zero
    /// exit or a timeout is an error: the filesystem may still be frozen.
    fn finish_thaw(&mut self) -> Result<(), ExecError>;
    fn close_stdin(&mut self) {
        let _ = self.finish_thaw();
    }
}

#[derive(Debug, Clone)]
pub enum ExecError {
    Timeout,
    Cancelled,
    GuestUnreachable(String),
    Failed(String),
}

impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExecError::Timeout => write!(f, "command timed out"),
            ExecError::Cancelled => write!(f, "client disconnected"),
            ExecError::GuestUnreachable(message) => write!(f, "guest unreachable: {message}"),
            ExecError::Failed(message) => write!(f, "{message}"),
        }
    }
}

/// Where forwarded sockets live in a real workspace (design 0016 §4).
pub const GUEST_SOCKET_DIR: &str = "/tmp/sysemble";

pub trait Executor: Send + Sync + 'static {
    fn connect(&self, access: &WorkspaceAccess) -> Result<(), ExecError>;

    fn exec(
        &self,
        access: &WorkspaceAccess,
        request: &ExecRequest,
        events: &EventSink,
    ) -> Result<ExecResult, ExecError>;

    /// Run a short command and hand back its standard output and exit code
    /// instead of streaming them to a client. `request.timeout` bounds it; a
    /// command that runs out of time is stopped and reported as
    /// [`ExecError::Timeout`]. Standard error is not returned.
    ///
    /// The default says the executor cannot do it, which callers treat as
    /// "no answer"; the executors that reach a real workspace implement it.
    fn capture(
        &self,
        _access: &WorkspaceAccess,
        _request: &ExecRequest,
    ) -> Result<CapturedOutput, ExecError> {
        Err(ExecError::Failed(
            "this executor cannot capture a command's output".to_string(),
        ))
    }

    /// Run `steps` in one shell session; results are written under
    /// `access.control_dir/<subdir>/` (the guest sees the same directory at
    /// `/run/sysemble/<subdir>`).
    /// `env` is added to the environment every step runs in (the
    /// credential channels, design 0016 §4–§5).
    fn run_steps(
        &self,
        access: &WorkspaceAccess,
        steps: &[Step],
        subdir: &str,
        env: &BTreeMap<String, String>,
        events: &EventSink,
    ) -> Result<Vec<StepResult>, ExecError>;

    /// Run the shipped collector once and return its raw stdout.
    fn inspect(
        &self,
        access: &WorkspaceAccess,
        script: &str,
        events: &EventSink,
    ) -> Result<String, ExecError>;

    /// `sudo date -u -s @<epoch>`.
    fn sync_clock(&self, access: &WorkspaceAccess) -> Result<(), ExecError>;

    fn start_unit(&self, access: &WorkspaceAccess, spec: &UnitSpec) -> Result<(), ExecError>;
    fn unit_status(&self, access: &WorkspaceAccess, unit: &str) -> Result<UnitStatus, ExecError>;
    /// Read the durable result the job wrapper wrote after the command ended.
    /// `None` means the file is absent (not an error); a failed/unparseable
    /// read is an error and must not be treated as a finished job.
    fn unit_result(
        &self,
        _access: &WorkspaceAccess,
        _path: &str,
    ) -> Result<Option<UnitResult>, ExecError> {
        Ok(None)
    }
    fn cancel_unit(&self, access: &WorkspaceAccess, unit: &str) -> Result<(), ExecError>;
    fn unit_logs(
        &self,
        access: &WorkspaceAccess,
        unit: &str,
        paths: &UnitLogPaths,
        tail: Option<u32>,
    ) -> Result<UnitLogs, ExecError>;

    /// Copy the guest tool to `guest_path` when its digest differs. Returns
    /// whether a copy happened.
    fn deliver_tool(
        &self,
        access: &WorkspaceAccess,
        local_tool: &Path,
        guest_path: &str,
    ) -> Result<bool, ExecError>;

    /// The directory in the workspace that the runtime's forwarded sockets
    /// live in (design 0016 §4, §5): `/tmp/sysemble` in a real guest.
    fn socket_dir(&self, _access: &WorkspaceAccess) -> String {
        GUEST_SOCKET_DIR.to_string()
    }

    /// Make `remote` in the workspace reach the host socket `local` (S24),
    /// for as long as the returned [`Forward`] is kept. A file left at
    /// `remote` by an earlier forward is removed first; the directory is
    /// created private to the workspace's user.
    fn forward_socket(
        &self,
        _access: &WorkspaceAccess,
        _remote: &str,
        _local: &Path,
    ) -> Result<Forward, ExecError> {
        Err(ExecError::Failed(
            "this executor cannot forward a socket into the workspace".to_string(),
        ))
    }

    /// Remove the file a forward left at `remote`, once its [`Forward`] is
    /// dropped. A workspace that cannot be reached is not an error.
    fn cancel_socket(
        &self,
        _access: &WorkspaceAccess,
        _remote: &str,
        _local: &Path,
    ) -> Result<(), ExecError> {
        Ok(())
    }

    /// Make the host socket `local` lead to `port` of the workspace's own
    /// loopback, for as long as the returned [`Forward`] is kept: what
    /// listens there on `localhost` alone is reached this way and no other
    /// (design 0029 §6). `local` must not exist yet; it is there when this
    /// returns, and whoever asked for it removes it.
    fn loopback_socket(
        &self,
        _access: &WorkspaceAccess,
        _port: u16,
        _local: &Path,
    ) -> Result<Forward, ExecError> {
        Err(ExecError::Failed(
            "this executor cannot reach the workspace's loopback".to_string(),
        ))
    }

    /// Connect to the socket file `guest_path` inside the workspace, as
    /// root there (the emulator's files are root's).
    fn open_socket(
        &self,
        _access: &WorkspaceAccess,
        _guest_path: &str,
    ) -> Result<SocketStream, ExecError> {
        Err(ExecError::Failed(
            "this executor cannot reach a socket in the workspace".to_string(),
        ))
    }

    /// Start `sysemble-guest freeze --thaw-after-ms`.
    fn start_freeze(
        &self,
        access: &WorkspaceAccess,
        guest_tool: &str,
        thaw_ms: u64,
    ) -> Result<Box<dyn FreezeSession>, ExecError>;
}

/// Split a script into `#@step <name>` steps. Content before the first marker
/// becomes `setup` unless it is empty. A marker without a name is an error.
pub fn split_steps(script: &str) -> Result<Vec<Step>, String> {
    if script.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut steps: Vec<Step> = Vec::new();
    let mut current = String::new();
    let mut current_name = "setup".to_string();
    for line in script.lines() {
        if let Some(rest) = line.strip_prefix("#@step") {
            let name = rest.trim();
            if name.is_empty() {
                return Err("`#@step` must be followed by a step name".to_string());
            }
            if !current.trim().is_empty() || !steps.is_empty() {
                steps.push(Step {
                    name: current_name,
                    script: current.clone(),
                });
            }
            current.clear();
            current_name = name.to_string();
        } else {
            current.push_str(line);
            current.push('\n');
        }
    }
    if !current.trim().is_empty() || steps.is_empty() {
        steps.push(Step {
            name: current_name,
            script: current,
        });
    }
    Ok(steps)
}

/// How long [`status_after_output_ended`] waits for a child to exit.
pub(crate) const EXIT_AFTER_OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// The exit status of a child whose output has just ended.
///
/// End of output and process exit are two events. A process can close its
/// streams, or leave them to something that exits first, a moment before it
/// exits itself; sampling the status once at end of output then finds nothing.
/// This waits a short, bounded time for the exit so the status is known. It
/// returns `None` if the child is still running when the grace is over, or if
/// the system cannot report its status.
pub(crate) fn status_after_output_ended(
    child: &mut std::process::Child,
    grace: Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = std::time::Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => return None,
        }
    }
}

/// Last at most 512 bytes of a freeze tool's stderr, lossy UTF-8.
pub fn stderr_tail(bytes: &[u8]) -> String {
    let start = bytes.len().saturating_sub(512);
    String::from_utf8_lossy(&bytes[start..]).trim().to_string()
}

pub fn truncate_bytes(bytes: &[u8]) -> (Vec<u8>, u64) {
    const LIMIT: usize = 256 * 1024;
    if bytes.len() <= LIMIT {
        return (bytes.to_vec(), 0);
    }
    let start = bytes.len() - LIMIT;
    (bytes[start..].to_vec(), start as u64)
}

pub fn truncate_output(bytes: &[u8]) -> (String, u64) {
    let (raw, dropped) = truncate_bytes(bytes);
    (String::from_utf8_lossy(&raw).into_owned(), dropped)
}

/// Helper for tests and the supervisor: wrap an executor in an `Arc`.
pub fn shared<E: Executor>(executor: E) -> Arc<dyn Executor> {
    Arc::new(executor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_is_known_when_output_ends_before_the_process_does() {
        use std::io::Read;
        use std::process::{Command, Stdio};
        // Streams are closed first; the exit comes 300 ms later.
        let mut child = Command::new("sh")
            .args(["-c", "exec >&- 2>&-; sleep 0.3; exit 7"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("sh");
        let mut sink = Vec::new();
        child.stdout.take().unwrap().read_to_end(&mut sink).unwrap();
        child.stderr.take().unwrap().read_to_end(&mut sink).unwrap();
        // A single sample at this point is what used to report "unknown".
        let status = status_after_output_ended(&mut child, EXIT_AFTER_OUTPUT_GRACE);
        assert_eq!(status.and_then(|status| status.code()), Some(7));
    }

    #[test]
    fn status_is_unknown_only_after_the_grace_for_a_process_that_stays() {
        use std::process::{Command, Stdio};
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("sleep");
        let started = std::time::Instant::now();
        let status = status_after_output_ended(&mut child, Duration::from_millis(200));
        assert!(status.is_none());
        assert!(started.elapsed() >= Duration::from_millis(200));
        child.kill().ok();
        child.wait().ok();
    }

    #[test]
    fn splits_steps_and_skips_empty_setup() {
        let steps = split_steps("#@step one\necho 1\n#@step two\necho 2\n").unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].name, "one");
        assert!(steps[1].script.contains("echo 2"));

        let setup = split_steps("cd /tmp\necho setup\n#@step one\necho 1\n").unwrap();
        assert_eq!(setup[0].name, "setup");
        assert!(setup[0].script.contains("cd /tmp"));
        assert_eq!(setup.len(), 2);

        let plain = split_steps("echo hi\n").unwrap();
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].name, "setup");
        assert!(split_steps("#@step\n").is_err());
    }

    #[test]
    fn truncates_to_the_tail() {
        let bytes = vec![b'x'; 300 * 1024];
        let (text, dropped) = truncate_output(&bytes);
        assert_eq!(text.len(), 256 * 1024);
        assert_eq!(dropped, 44 * 1024);
    }
}
