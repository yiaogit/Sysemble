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

pub trait Executor: Send + Sync + 'static {
    fn connect(&self, access: &WorkspaceAccess) -> Result<(), ExecError>;

    fn exec(
        &self,
        access: &WorkspaceAccess,
        request: &ExecRequest,
        events: &EventSink,
    ) -> Result<ExecResult, ExecError>;

    /// Run `steps` in one shell session; results are written under
    /// `access.control_dir/<subdir>/` (the guest sees the same directory at
    /// `/run/sysemble/<subdir>`).
    fn run_steps(
        &self,
        access: &WorkspaceAccess,
        steps: &[Step],
        subdir: &str,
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
