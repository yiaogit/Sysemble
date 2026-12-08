//! Test doubles for the validation-machine / diff acceptance tests.
//!
//! The runtime tests use a fake helper for the guest lifecycle and a fake
//! executor for the two guest commands the diff job runs (freeze and the
//! `sysemble-guest diff ... --json` comparison). The comparison command is
//! intercepted here: it records the runner's helper arguments (the two extra
//! disks) and writes the configured stdout/stderr/exit status into the shared
//! control directory exactly like `Runner::run` expects.

#![allow(dead_code)]

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sysemble_runtime::exec::local::LocalExecutor;
use sysemble_runtime::exec::{
    ExecError, ExecRequest, ExecResult, Executor, FreezeSession, Step, StepResult, UnitLogs,
    UnitSpec, UnitStatus, WorkspaceAccess,
};
use sysemble_runtime::server::event::EventSink;

#[derive(Clone, Default)]
pub struct CompareMode {
    /// What the fake comparison does when the diff job runs it.
    pub behavior: Behavior,
    /// Set when the comparison command starts.
    pub started: Arc<AtomicBool>,
    /// The test sets this to let a blocking comparison finish.
    pub release: Arc<AtomicBool>,
    pub last_starter_args: Arc<Mutex<String>>,
    pub calls: Arc<Mutex<Vec<String>>>,
}

#[derive(Clone, Default)]
pub enum Behavior {
    #[default]
    Ok,
    Exit {
        code: i32,
        stderr: String,
    },
    InvalidJson,
    Timeout,
    Block,
}

impl CompareMode {
    pub fn with(behavior: Behavior) -> Self {
        Self {
            behavior,
            ..Self::default()
        }
    }
}

pub struct ValExecutor {
    local: Arc<LocalExecutor>,
    pub mode: Arc<Mutex<CompareMode>>,
    pub guest_args: Arc<Mutex<String>>,
    pub compare_script: Arc<Mutex<String>>,
    pub diff_json: Arc<Mutex<String>>,
    pub compare_calls: Arc<Mutex<usize>>,
    pub freeze_calls: Arc<Mutex<usize>>,
    /// Contents of the two extra disks observed at comparison time.
    pub disk_contents: Arc<Mutex<Vec<Vec<u8>>>>,
    /// Every `mount` the runtime asked for in the machine, as the script it
    /// sent. The test host never runs them: it answers with `mount_exit`.
    pub mounts: Arc<Mutex<Vec<String>>>,
    pub mount_exit: Arc<Mutex<i32>>,
    /// What the machine's kernel log says when the runtime asks for it
    /// (`dmesg`), and how often it asked. Never the test host's own log.
    pub kernel_log: Arc<Mutex<String>>,
    pub kernel_log_asked: Arc<Mutex<usize>>,
}

impl ValExecutor {
    pub fn new(json: &str) -> Arc<Self> {
        Arc::new(Self {
            local: Arc::new(LocalExecutor::new()),
            mode: Arc::new(Mutex::new(CompareMode::default())),
            guest_args: Arc::new(Mutex::new(String::new())),
            compare_script: Arc::new(Mutex::new(String::new())),
            diff_json: Arc::new(Mutex::new(json.to_string())),
            compare_calls: Arc::new(Mutex::new(0)),
            freeze_calls: Arc::new(Mutex::new(0)),
            disk_contents: Arc::new(Mutex::new(Vec::new())),
            mounts: Arc::new(Mutex::new(Vec::new())),
            mount_exit: Arc::new(Mutex::new(0)),
            kernel_log: Arc::new(Mutex::new(String::new())),
            kernel_log_asked: Arc::new(Mutex::new(0)),
        })
    }

    fn is_kernel_log(script: &str) -> bool {
        script.contains("'dmesg'")
    }

    /// Answer `dmesg` with the log a test chose, without running anything.
    fn answer_kernel_log(&self, access: &WorkspaceAccess, script: &str) -> ExecResult {
        *self.kernel_log_asked.lock().unwrap() += 1;
        let log = self.kernel_log.lock().unwrap().clone();
        let names = Self::output_names(script);
        if names.len() >= 3 {
            let _ = fs::write(access.control_dir.join(&names[0]), log.as_bytes());
            let _ = fs::write(access.control_dir.join(&names[1]), b"");
            let _ = fs::write(access.control_dir.join(&names[2]), b"0");
        }
        ExecResult {
            exit_code: 0,
            duration_ms: 1,
        }
    }

    fn is_mount(script: &str) -> bool {
        script.contains("'mount'") && script.contains("'virtiofs'")
    }

    /// Answer a `mount` without running it: the three files the runner
    /// reads back, with the exit code a test chose.
    fn answer_mount(&self, access: &WorkspaceAccess, script: &str) -> ExecResult {
        self.mounts.lock().unwrap().push(script.to_string());
        let code = *self.mount_exit.lock().unwrap();
        let names = Self::output_names(script);
        if names.len() >= 3 {
            let message: &[u8] = if code == 0 {
                b""
            } else {
                b"mount: /work: unknown filesystem type 'virtiofs'.\n"
            };
            let _ = fs::write(access.control_dir.join(&names[0]), b"");
            let _ = fs::write(access.control_dir.join(&names[1]), message);
            let _ = fs::write(access.control_dir.join(&names[2]), code.to_string());
        }
        ExecResult {
            exit_code: 0,
            duration_ms: 1,
        }
    }

    pub fn set_mode(&self, mode: CompareMode) {
        *self.mode.lock().unwrap() = mode;
    }

    fn is_compare(script: &str) -> bool {
        script.contains("sysemble-guest") && script.contains("diff") && script.contains("--old")
    }

    fn output_names(script: &str) -> Vec<String> {
        let mut names = Vec::new();
        let mut rest = script;
        while let Some(index) = rest.find("/run/sysemble/") {
            rest = &rest[index + "/run/sysemble/".len()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_'))
                .unwrap_or(rest.len());
            names.push(rest[..end].to_string());
            rest = &rest[end..];
        }
        names
    }

    fn simulate(
        &self,
        access: &WorkspaceAccess,
        script: &str,
        events: &EventSink,
    ) -> Result<ExecResult, ExecError> {
        *self.compare_calls.lock().unwrap() += 1;
        *self.compare_script.lock().unwrap() = script.to_string();
        // Capture the helper arguments while the runner's directory exists.
        let state_dir = access.control_dir.parent().unwrap_or(Path::new("."));
        let args = fs::read_to_string(state_dir.join("helper-args.txt")).unwrap_or_default();
        *self.guest_args.lock().unwrap() = args.clone();
        let disks = extra_disks_from_helper_args(&args);
        *self.disk_contents.lock().unwrap() = disks
            .iter()
            .map(|disk| {
                let path = disk.trim_end_matches(":ro");
                fs::read(path).unwrap_or_default()
            })
            .collect();
        let names = Self::output_names(script);
        let mode = self.mode.lock().unwrap().clone();
        if matches!(mode.behavior, Behavior::Block) {
            mode.started.store(true, Ordering::SeqCst);
            while !mode.release.load(Ordering::SeqCst) {
                if events.is_closed() {
                    return Err(ExecError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        match mode.behavior {
            Behavior::Timeout => return Err(ExecError::Timeout),
            Behavior::Exit { code, stderr } => {
                if names.len() >= 3 {
                    let _ = fs::write(access.control_dir.join(&names[0]), b"");
                    let _ = fs::write(access.control_dir.join(&names[1]), stderr.as_bytes());
                    let _ = fs::write(access.control_dir.join(&names[2]), code.to_string());
                }
                return Ok(ExecResult {
                    exit_code: 0,
                    duration_ms: 1,
                });
            }
            Behavior::InvalidJson => {
                if names.len() >= 3 {
                    let _ = fs::write(access.control_dir.join(&names[0]), b"{not json");
                    let _ = fs::write(access.control_dir.join(&names[1]), b"");
                    let _ = fs::write(access.control_dir.join(&names[2]), b"0");
                }
                return Ok(ExecResult {
                    exit_code: 0,
                    duration_ms: 1,
                });
            }
            Behavior::Ok | Behavior::Block => {}
        }
        let json = self.diff_json.lock().unwrap().clone();
        if names.len() < 3 {
            return Err(ExecError::Failed(
                "fake diff could not find the output file names".to_string(),
            ));
        }
        fs::write(access.control_dir.join(&names[0]), json.as_bytes())
            .map_err(|error| ExecError::Failed(error.to_string()))?;
        fs::write(access.control_dir.join(&names[1]), b"")
            .map_err(|error| ExecError::Failed(error.to_string()))?;
        fs::write(access.control_dir.join(&names[2]), b"0")
            .map_err(|error| ExecError::Failed(error.to_string()))?;
        Ok(ExecResult {
            exit_code: 0,
            duration_ms: 1,
        })
    }
}

impl Executor for ValExecutor {
    fn connect(&self, access: &WorkspaceAccess) -> Result<(), ExecError> {
        self.local.connect(access)
    }

    fn exec(
        &self,
        access: &WorkspaceAccess,
        request: &ExecRequest,
        events: &EventSink,
    ) -> Result<ExecResult, ExecError> {
        if let Some(script) = request.argv.get(2) {
            if Self::is_compare(script) {
                return self.simulate(access, script, events);
            }
            if Self::is_mount(script) {
                return Ok(self.answer_mount(access, script));
            }
            if Self::is_kernel_log(script) {
                return Ok(self.answer_kernel_log(access, script));
            }
            // The local executor runs on the host; point the guest control
            // path at the real control directory so output redirection works.
            let rewritten = script.replace(
                "/run/sysemble/",
                &format!("{}/", access.control_dir.display()),
            );
            let mut request = request.clone();
            request.argv = vec!["sh".to_string(), "-c".to_string(), rewritten];
            return self.local.exec(access, &request, events);
        }
        self.local.exec(access, request, events)
    }

    fn run_steps(
        &self,
        access: &WorkspaceAccess,
        steps: &[Step],
        subdir: &str,
        env: &std::collections::BTreeMap<String, String>,
        events: &EventSink,
    ) -> Result<Vec<StepResult>, ExecError> {
        self.local.run_steps(access, steps, subdir, env, events)
    }

    fn inspect(
        &self,
        access: &WorkspaceAccess,
        script: &str,
        events: &EventSink,
    ) -> Result<String, ExecError> {
        self.local.inspect(access, script, events)
    }

    fn sync_clock(&self, access: &WorkspaceAccess) -> Result<(), ExecError> {
        self.local.sync_clock(access)
    }

    fn start_unit(&self, access: &WorkspaceAccess, spec: &UnitSpec) -> Result<(), ExecError> {
        self.local.start_unit(access, spec)
    }

    fn unit_status(&self, access: &WorkspaceAccess, unit: &str) -> Result<UnitStatus, ExecError> {
        self.local.unit_status(access, unit)
    }

    fn cancel_unit(&self, access: &WorkspaceAccess, unit: &str) -> Result<(), ExecError> {
        self.local.cancel_unit(access, unit)
    }

    fn unit_logs(
        &self,
        access: &WorkspaceAccess,
        unit: &str,
        paths: &sysemble_runtime::exec::UnitLogPaths,
        tail: Option<u32>,
    ) -> Result<UnitLogs, ExecError> {
        self.local.unit_logs(access, unit, paths, tail)
    }

    fn deliver_tool(
        &self,
        access: &WorkspaceAccess,
        local_tool: &Path,
        guest_path: &str,
    ) -> Result<bool, ExecError> {
        self.local.deliver_tool(access, local_tool, guest_path)
    }

    fn start_freeze(
        &self,
        access: &WorkspaceAccess,
        guest_tool: &str,
        thaw_ms: u64,
    ) -> Result<Box<dyn FreezeSession>, ExecError> {
        *self.freeze_calls.lock().unwrap() += 1;
        self.local.start_freeze(access, guest_tool, thaw_ms)
    }
}

/// The real `sysemble-guest diff --json` sample from the M1-10a report.
pub fn sample_diff_json() -> String {
    include_str!("../fixtures/guest-diff-sample.json").to_string()
}

/// A JSON document with no changes (for the "nothing changed" case).
pub fn empty_diff_json() -> String {
    serde_json::json!({
        "files": {"added": [], "removed": [], "modified": []},
        "packages": {"manager": "dpkg", "status": "ok", "detail": "1 -> 1",
                     "installed": [], "removed": [], "changed": []},
        "services": {"manager": "systemd", "status": "ok", "detail": "",
                     "enabled": [], "disabled": []},
        "accounts": {"status": "ok", "detail": "1 user",
                     "users_added": [], "users_removed": [], "users_modified": [],
                     "groups_added": [], "groups_removed": [], "groups_modified": [],
                     "id_ranges": []},
        "skipped": [],
        "stats": {"old_entries": 1, "new_entries": 1, "unchanged_entries": 1,
                  "excluded_entries": 0, "skipped_entries": 0, "files_digested": 0,
                  "digests_computed": 0, "digest_bytes": 0, "files_folded": 0,
                  "package_state_files_suppressed": 0, "service_links_suppressed": 0,
                  "account_files_suppressed": 0, "content_diffs": 0,
                  "timings_ms": {"total": 0.1, "scan_old": 0.0, "scan_new": 0.0,
                                 "compare": 0.0, "digest": 0.0, "packages": 0.0,
                                 "services": 0.0, "accounts": 0.0, "content": 0.0}}
    })
    .to_string()
}

/// Write the runtime key pair so tests never need `ssh-keygen`.
pub fn write_runtime_key(home: &Path) {
    let dir = home.join("keys");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("runtime_ed25519"),
        "-----BEGIN OPENSSH PRIVATE KEY-----\ntest\n-----END OPENSSH PRIVATE KEY-----\n",
    )
    .unwrap();
    fs::write(
        dir.join("runtime_ed25519.pub"),
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIRunnerTestKey sysemble-runtime\n",
    )
    .unwrap();
}

pub fn read_runtime_public(home: &Path) -> String {
    fs::read_to_string(home.join("keys/runtime_ed25519.pub"))
        .unwrap()
        .trim()
        .to_string()
}

/// Whether a process id is gone, waiting with an upper bound.
pub fn wait_pid_gone(pid: i32, timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if (unsafe { libc::kill(pid, 0) }) != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    (unsafe { libc::kill(pid, 0) }) != 0
}

/// Bounded polling helper.
pub fn wait_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    predicate()
}

/// Read `net/leases.json` as a JSON value (missing file → null).
pub fn leases(home: &Path) -> serde_json::Value {
    let path = home.join("net/leases.json");
    fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(serde_json::Value::Null)
}

pub fn extra_disks_from_helper_args(args: &str) -> Vec<String> {
    let mut disks = Vec::new();
    let mut rest = args;
    while let Some(index) = rest.find("--extra-disk ") {
        rest = &rest[index + "--extra-disk ".len()..];
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        disks.push(rest[..end].trim_matches('\'').to_string());
        rest = &rest[end..];
    }
    disks
}
