//! Background jobs (contract K8, M1-6).

mod log;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sysemble_api::{
    ApiError, ErrorBody, ErrorCode, JobCancelResult, JobListResult, JobLogsResult, JobState,
    JobStatusResult, JobSummary, JobWaitResult,
};

use crate::exec::{Executor, UnitResult, UnitSpec, WorkspaceAccess};
use crate::oplog::now_timestamp;
use crate::supervisor::write_json_atomic;
use crate::supervisor::{access_for, Supervisor};

use log::CapturedLogs;

pub use log::CappedLog;

fn finish_with_unit_result(manager: &JobManager, origin: Origin, job: &str, result: UnitResult) {
    let success = result.exit_code == 0;
    manager.finish_from(origin, job, |record| {
        record.state = if success { "succeeded" } else { "failed" }.to_string();
        record.exit_code = Some(result.exit_code);
        record.finished_at = result.finished_at.clone().or_else(|| Some(now_timestamp()));
        if !success {
            record.error = Some(ErrorBody::new(
                ErrorCode::SysembleInternal,
                format!("command exited with status {}", result.exit_code),
            ));
        }
    });
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub job: String,
    pub kind: String,
    pub state: String,
    pub env: Option<String>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<ErrorBody>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub unit_out: Option<String>,
    #[serde(default)]
    pub unit_err: Option<String>,
    #[serde(default)]
    pub unit_result: Option<String>,
    #[serde(default)]
    pub guest: bool,
    #[serde(default)]
    pub session: String,
}

impl JobRecord {
    fn state(&self) -> JobState {
        match self.state.as_str() {
            "queued" => JobState::Queued,
            "running" => JobState::Running,
            "succeeded" => JobState::Succeeded,
            "failed" => JobState::Failed,
            "cancelled" => JobState::Cancelled,
            _ => JobState::Interrupted,
        }
    }

    fn terminal(&self) -> bool {
        matches!(
            self.state.as_str(),
            "succeeded" | "failed" | "cancelled" | "interrupted"
        )
    }
}

/// Context passed to a host job's closure.
pub struct HostJobContext {
    pub job: String,
    manager: Arc<JobManager>,
    cancelled: Arc<std::sync::atomic::AtomicBool>,
}

impl HostJobContext {
    pub fn progress(&self, message: &str) -> Result<(), ApiError> {
        self.manager
            .append_logs(&self.job, true, format!("{message}\n").as_bytes());
        Ok(())
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Who is ending a job: a client request (or the runtime's own lifecycle
/// steps), or the periodic watcher.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Request,
    Watcher,
}

pub struct JobManager {
    dir: PathBuf,
    records: Mutex<BTreeMap<String, JobRecord>>,
    changed: Condvar,
    logs: Mutex<BTreeMap<String, CapturedLogs>>,
    cancels: Mutex<BTreeMap<String, Arc<std::sync::atomic::AtomicBool>>>,
    executor: Arc<dyn Executor>,
    awake: Arc<crate::supervisor::AwakeState>,
    /// Jobs that currently hold one reference on `awake`. A reference is
    /// released exactly once, by whichever path ends the job first; a job
    /// loaded from disk after a restart holds none.
    awake_jobs: Mutex<BTreeSet<String>>,
    /// Set when the runtime is shutting down. From then on the watcher's
    /// passes change nothing; see `stop_watching`.
    watch_stopped: std::sync::atomic::AtomicBool,
}

impl JobManager {
    pub fn new(
        dir: impl Into<PathBuf>,
        executor: Arc<dyn Executor>,
        awake: Arc<crate::supervisor::AwakeState>,
    ) -> Result<Arc<Self>, ApiError> {
        let dir = dir.into();
        fs::create_dir_all(&dir).map_err(|error| {
            ApiError::internal(format!("cannot create {}: {error}", dir.display()))
        })?;
        let mut records = BTreeMap::new();
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path().join("job.json");
                if let Ok(bytes) = fs::read(&path) {
                    if let Ok(record) = serde_json::from_slice::<JobRecord>(&bytes) {
                        records.insert(record.job.clone(), record);
                    }
                }
            }
        }
        Ok(Arc::new(Self {
            dir,
            records: Mutex::new(records),
            changed: Condvar::new(),
            logs: Mutex::new(BTreeMap::new()),
            cancels: Mutex::new(BTreeMap::new()),
            executor,
            awake,
            awake_jobs: Mutex::new(BTreeSet::new()),
            watch_stopped: std::sync::atomic::AtomicBool::new(false),
        }))
    }

    /// Stop the watcher's passes from changing any job, now and for good.
    ///
    /// The watcher may be in the middle of a guest query that takes a long
    /// time to fail, so shutdown does not wait for its thread. Instead this
    /// sets the flag and then takes the records lock once: a watcher write
    /// that already passed the flag check holds that lock until its record
    /// is on disk, so when this returns no such write is in flight and none
    /// can start. A runtime started on the same directory right afterwards
    /// therefore never sees a record change underneath it.
    pub fn stop_watching(&self) {
        self.watch_stopped.store(true, Ordering::SeqCst);
        drop(self.records());
    }

    /// Take one reference on the sleep guard on behalf of `job`.
    fn hold_awake(&self, job: &str) -> Result<(), String> {
        self.awake.enter()?;
        self.awake_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(job.to_string());
        Ok(())
    }

    /// Give back the reference `job` holds, if it holds one. Safe to call
    /// from several paths: only the first call releases.
    fn release_awake(&self, job: &str) {
        let held = self
            .awake_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(job);
        if held {
            self.awake.leave();
        }
    }

    /// Move a job to a terminal state exactly once.
    ///
    /// `change` runs only when the job exists and is not terminal yet, under
    /// the records lock, so two paths that both observed "still running"
    /// (a status query and the watcher, say) cannot both end the job.
    /// Returns whether this call made the transition. A guest job's hold on
    /// the sleep guard is released here; a host job releases its own when
    /// its thread returns.
    fn finish(&self, job: &str, change: impl FnOnce(&mut JobRecord)) -> bool {
        self.finish_from(Origin::Request, job, change)
    }

    /// `finish`, on behalf of either a request or the watcher. A watcher
    /// write is dropped once `stop_watching` has been called; the check and
    /// the write to disk happen under the records lock, which is what lets
    /// `stop_watching` act as a barrier.
    fn finish_from(&self, origin: Origin, job: &str, change: impl FnOnce(&mut JobRecord)) -> bool {
        let mut records = self.records();
        if origin == Origin::Watcher && self.watch_stopped.load(Ordering::SeqCst) {
            return false;
        }
        let Some(record) = records.get_mut(job) else {
            return false;
        };
        if record.terminal() {
            return false;
        }
        change(record);
        let record = record.clone();
        if origin == Origin::Watcher {
            // On disk before the lock is released: this is what makes
            // `stop_watching` a barrier. Requests do not pay for it.
            self.write(&record);
            drop(records);
        } else {
            drop(records);
            self.write(&record);
        }
        self.changed.notify_all();
        if record.guest {
            self.release_awake(job);
        }
        true
    }

    fn records(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, JobRecord>> {
        self.records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write(&self, record: &JobRecord) {
        let dir = self.dir.join(&record.job);
        let _ = fs::create_dir_all(&dir);
        let _ = write_json_atomic(&dir.join("job.json"), record);
        let _ = write_json_atomic(
            &dir.join("log"),
            &serde_json::json!({"note": "see stdout.log / stderr.log"}),
        );
    }

    fn update(&self, job: &str, change: impl FnOnce(&mut JobRecord)) {
        let mut records = self.records();
        if let Some(record) = records.get_mut(job) {
            change(record);
            let record = record.clone();
            drop(records);
            self.write(&record);
            self.changed.notify_all();
        }
    }

    fn append_logs(&self, job: &str, stdout: bool, bytes: &[u8]) {
        let mut logs = self.logs.lock().unwrap_or_else(|p| p.into_inner());
        let entry = logs.entry(job.to_string()).or_default();
        entry.append(stdout, bytes);
    }

    pub fn spawn_host<F>(
        self: &Arc<Self>,
        kind: &str,
        env: Option<String>,
        session: &str,
        runner: F,
    ) -> Result<String, ApiError>
    where
        F: FnOnce(HostJobContext) -> Result<Value, ApiError> + Send + 'static,
    {
        let job = self.new_id()?;
        let record = JobRecord {
            job: job.clone(),
            kind: kind.to_string(),
            state: "queued".to_string(),
            env,
            created_at: now_timestamp(),
            started_at: None,
            finished_at: None,
            exit_code: None,
            result: None,
            error: None,
            unit: None,
            unit_out: None,
            unit_err: None,
            unit_result: None,
            guest: false,
            session: session.to_string(),
        };
        self.records().insert(job.clone(), record.clone());
        self.write(&record);
        self.logs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(job.clone(), CapturedLogs::default());
        let manager = Arc::clone(self);
        let thread_job = job.clone();
        let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.cancels
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(job.clone(), Arc::clone(&cancel_flag));
        std::thread::Builder::new()
            .name(format!("sysemble-job-{job}"))
            .spawn(move || {
                manager.update(&thread_job, |record| {
                    record.state = "running".to_string();
                    record.started_at = Some(now_timestamp());
                });
                if let Err(error) = manager.hold_awake(&thread_job) {
                    manager.finish(&thread_job, |record| {
                        record.state = "failed".to_string();
                        record.error = Some(ErrorBody::new(ErrorCode::SysembleInternal, error));
                        record.finished_at = Some(now_timestamp());
                    });
                    return;
                }
                let context = HostJobContext {
                    job: thread_job.clone(),
                    manager: Arc::clone(&manager),
                    cancelled: Arc::clone(&cancel_flag),
                };
                let result = runner(context);
                // A cancel may already have ended the job; `finish` then
                // leaves the record as the cancel wrote it.
                match result {
                    Ok(value) => manager.finish(&thread_job, |record| {
                        record.state = "succeeded".to_string();
                        record.finished_at = Some(now_timestamp());
                        record.result = Some(value);
                        record.exit_code = Some(0);
                    }),
                    Err(error) => manager.finish(&thread_job, |record| {
                        record.state = "failed".to_string();
                        record.finished_at = Some(now_timestamp());
                        record.error = Some(error.into_body());
                    }),
                };
                manager.release_awake(&thread_job);
                manager.persist_logs(&thread_job);
                manager
                    .cancels
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&thread_job);
            })
            .map_err(|error| ApiError::internal(error.to_string()))?;
        Ok(job)
    }

    pub fn start_guest_job(
        &self,
        env: &str,
        argv: &[String],
        environment: &BTreeMap<String, String>,
        _logs_dir: &Path,
        executor: &dyn Executor,
        access: WorkspaceAccess,
    ) -> Result<String, ApiError> {
        let job = self.new_id()?;
        let unit = format!("sysemble-job-{job}");
        let record = JobRecord {
            job: job.clone(),
            kind: "env.exec --detach".to_string(),
            state: "queued".to_string(),
            env: Some(env.to_string()),
            created_at: now_timestamp(),
            started_at: None,
            finished_at: None,
            exit_code: None,
            result: None,
            error: None,
            unit: Some(unit.clone()),
            unit_out: Some(format!("/var/tmp/sysemble-jobs/{job}.out")),
            unit_err: Some(format!("/var/tmp/sysemble-jobs/{job}.err")),
            unit_result: Some(format!("/var/tmp/sysemble-jobs/{job}.result")),
            guest: true,
            session: String::new(),
        };
        self.records().insert(job.clone(), record.clone());
        self.write(&record);
        let spec = UnitSpec {
            unit,
            argv: argv.to_vec(),
            env: environment.clone(),
            guest_out: format!("/var/tmp/sysemble-jobs/{job}.out"),
            guest_err: format!("/var/tmp/sysemble-jobs/{job}.err"),
            guest_result: format!("/var/tmp/sysemble-jobs/{job}.result"),
        };
        match executor.start_unit(&access, &spec) {
            Ok(()) => {
                // Take the sleep-guard reference before the job becomes
                // visible as running: from that moment the watcher or a
                // status query may end it and release the reference.
                if let Err(error) = self.hold_awake(&job) {
                    // Without the guard the host may sleep under a command
                    // meant to outlive this call. Do not leave it running
                    // unguarded behind an error: stop it and say so.
                    let stopped = executor.cancel_unit(&access, &spec.unit);
                    let message = match stopped {
                        Ok(()) => format!(
                            "cannot keep the host awake for the job: {error}; the command was stopped"
                        ),
                        Err(cancel) => format!(
                            "cannot keep the host awake for the job: {error}; stopping the command also failed: {cancel}"
                        ),
                    };
                    self.finish(&job, |record| {
                        record.state = "failed".to_string();
                        record.started_at = Some(now_timestamp());
                        record.finished_at = Some(now_timestamp());
                        record.error =
                            Some(ErrorBody::new(ErrorCode::SysembleInternal, message.clone()));
                    });
                    return Err(ApiError::internal(message));
                }
                self.update(&job, |record| {
                    record.state = "running".to_string();
                    record.started_at = Some(now_timestamp());
                });
                Ok(job)
            }
            Err(error) => {
                self.finish(&job, |record| {
                    record.state = "failed".to_string();
                    record.finished_at = Some(now_timestamp());
                    record.error = Some(ErrorBody::new(
                        ErrorCode::SysembleInternal,
                        format!("cannot start the job unit: {error}"),
                    ));
                });
                Err(ApiError::internal(format!(
                    "cannot start the job unit: {error}"
                )))
            }
        }
    }

    pub fn is_guest(&self, job: &str) -> bool {
        self.records()
            .get(job)
            .map(|record| record.guest)
            .unwrap_or(false)
    }

    pub fn job_env(&self, job: &str) -> Option<String> {
        self.records()
            .get(job)
            .and_then(|record| record.env.clone())
    }

    pub fn active_up_job(&self, env: &str) -> Option<String> {
        self.records()
            .values()
            .find(|record| {
                record.kind == "env.up" && record.env.as_deref() == Some(env) && !record.terminal()
            })
            .map(|record| record.job.clone())
    }

    /// The jobs that are running now, oldest first, for `summary`.
    pub fn running_for_summary(&self) -> Vec<crate::nodes::summary::RunningJob> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as i64)
            .unwrap_or(0);
        let records = self.records();
        let mut running: Vec<&JobRecord> = records
            .values()
            .filter(|record| record.state() == JobState::Running)
            .collect();
        running.sort_by(|a, b| {
            (a.created_at.as_str(), a.job.as_str()).cmp(&(b.created_at.as_str(), b.job.as_str()))
        });
        running
            .into_iter()
            .map(|record| {
                let since = record
                    .started_at
                    .as_deref()
                    .or(Some(record.created_at.as_str()))
                    .and_then(crate::oplog::parse_timestamp)
                    .unwrap_or(now_ms);
                crate::nodes::summary::RunningJob {
                    id: record.job.clone(),
                    kind: record.kind.clone(),
                    env: record.env.clone(),
                    running_s: (now_ms.saturating_sub(since).max(0) / 1000) as u64,
                }
            })
            .collect()
    }

    pub fn list(&self, env: Option<&str>) -> JobListResult {
        let records = self.records();
        let jobs = records
            .values()
            .filter(|record| env.is_none_or(|env| record.env.as_deref() == Some(env)))
            .map(|record| JobSummary {
                job: record.job.clone(),
                kind: record.kind.clone(),
                state: record.state(),
                env: record.env.clone(),
                created_at: record.created_at.clone(),
            })
            .collect();
        JobListResult { jobs }
    }

    pub fn status(&self, job: &str, supervisor: &Supervisor) -> Result<JobStatusResult, ApiError> {
        self.refresh_guest(job, supervisor)?;
        let record =
            self.records().get(job).cloned().ok_or_else(|| {
                ApiError::new(ErrorCode::SysembleNotFound, format!("job `{job}`"))
            })?;
        let dir = self.dir.join(job);
        let state = record.state();
        Ok(JobStatusResult {
            job: record.job,
            kind: record.kind,
            state,
            env: record.env,
            created_at: record.created_at,
            started_at: record.started_at,
            finished_at: record.finished_at,
            exit_code: record.exit_code,
            result: record.result,
            error: record.error,
            logs: sysemble_api::JobLogRefs {
                stdout: dir.join("stdout.log").display().to_string(),
                stderr: dir.join("stderr.log").display().to_string(),
            },
        })
    }

    pub fn logs(
        &self,
        job: &str,
        tail: Option<u32>,
        supervisor: &Supervisor,
    ) -> Result<JobLogsResult, ApiError> {
        self.refresh_guest(job, supervisor)?;
        let record =
            self.records().get(job).cloned().ok_or_else(|| {
                ApiError::new(ErrorCode::SysembleNotFound, format!("job `{job}`"))
            })?;
        if record.guest {
            let access = self.guest_access(&record, supervisor)?;
            let logs = self
                .executor
                .unit_logs(
                    &access,
                    record.unit.as_deref().unwrap_or(""),
                    &crate::exec::UnitLogPaths {
                        stdout: record.unit_out.clone().unwrap_or_default(),
                        stderr: record.unit_err.clone().unwrap_or_default(),
                    },
                    tail,
                )
                .map_err(|error| ApiError::internal(error.to_string()))?;
            let render = |bytes: &[u8]| {
                (
                    String::from_utf8_lossy(bytes).into_owned(),
                    std::str::from_utf8(bytes)
                        .is_err()
                        .then(|| sysemble_api::base64_encode(bytes)),
                )
            };
            let (stdout, stdout_b64) = render(&logs.stdout);
            let (stderr, stderr_b64) = render(&logs.stderr);
            return Ok(JobLogsResult {
                job: record.job,
                stdout,
                stderr,
                stdout_b64,
                stderr_b64,
                stdout_dropped_bytes: 0,
                stderr_dropped_bytes: 0,
            });
        }
        let logs = self.logs.lock().unwrap_or_else(|p| p.into_inner());
        let entry = logs.get(job);
        let (stdout, stdout_dropped) = entry
            .map(|logs| logs.stdout_view(tail))
            .unwrap_or_else(|| (String::new(), 0));
        let (stderr, stderr_dropped) = entry
            .map(|logs| logs.stderr_view(tail))
            .unwrap_or_else(|| (String::new(), 0));
        Ok(JobLogsResult {
            job: record.job,
            stdout,
            stderr,
            stdout_b64: None,
            stderr_b64: None,
            stdout_dropped_bytes: stdout_dropped,
            stderr_dropped_bytes: stderr_dropped,
        })
    }

    pub fn wait(
        &self,
        job: &str,
        timeout: Duration,
        supervisor: &Supervisor,
    ) -> Result<JobWaitResult, ApiError> {
        let deadline = Instant::now() + timeout;
        loop {
            self.refresh_guest(job, supervisor)?;
            let record = self.records().get(job).cloned().ok_or_else(|| {
                ApiError::new(ErrorCode::SysembleNotFound, format!("job `{job}`"))
            })?;
            if record.terminal() {
                let state = record.state();
                return Ok(JobWaitResult {
                    job: record.job,
                    state,
                    exit_code: record.exit_code,
                    result: record.result,
                    error: record.error,
                });
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(ApiError::new(
                    ErrorCode::SysembleTimeout,
                    format!("job `{job}` did not finish within {}s", timeout.as_secs()),
                ));
            }
            let records = self.records();
            let guard = self
                .changed
                .wait_timeout(records, (deadline - now).min(Duration::from_millis(100)))
                .unwrap_or_else(|p| p.into_inner());
            drop(guard);
        }
    }

    pub fn cancel(&self, job: &str, supervisor: &Supervisor) -> Result<JobCancelResult, ApiError> {
        self.refresh_guest(job, supervisor)?;
        let record =
            self.records().get(job).cloned().ok_or_else(|| {
                ApiError::new(ErrorCode::SysembleNotFound, format!("job `{job}`"))
            })?;
        if record.terminal() {
            let state = record.state();
            return Ok(JobCancelResult {
                job: record.job,
                state,
            });
        }
        if record.guest {
            let access = self.guest_access(&record, supervisor)?;
            self.executor
                .cancel_unit(&access, record.unit.as_deref().unwrap_or(""))
                .map_err(|error| ApiError::internal(error.to_string()))?;
        }
        let guest = record.guest;
        if !guest {
            if let Some(flag) = self
                .cancels
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(job)
            {
                flag.store(true, Ordering::SeqCst);
            }
        }
        self.finish(job, |record| {
            record.state = "cancelled".to_string();
            record.finished_at = Some(now_timestamp());
            record.error = Some(ErrorBody::new(
                ErrorCode::SysembleCancelled,
                "job cancelled by user",
            ));
        });
        let state = self
            .records()
            .get(job)
            .map(JobRecord::state)
            .unwrap_or(JobState::Cancelled);
        Ok(JobCancelResult {
            job: job.to_string(),
            state,
        })
    }

    fn guest_access(
        &self,
        record: &JobRecord,
        supervisor: &Supervisor,
    ) -> Result<WorkspaceAccess, ApiError> {
        let env = record
            .env
            .as_deref()
            .ok_or_else(|| ApiError::internal(format!("job `{}` has no workspace", record.job)))?;
        let record = supervisor.record(env).ok_or_else(|| {
            ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{env}`"))
        })?;
        Ok(access_for(supervisor.home(), &record))
    }

    fn refresh_guest(&self, job: &str, supervisor: &Supervisor) -> Result<(), ApiError> {
        self.refresh_guest_from(Origin::Request, job, supervisor)
    }

    fn refresh_guest_from(
        &self,
        origin: Origin,
        job: &str,
        supervisor: &Supervisor,
    ) -> Result<(), ApiError> {
        let record = match self.records().get(job).cloned() {
            Some(record) => record,
            None => return Ok(()),
        };
        // A queued guest job has no unit yet: `start_guest_job` is still
        // starting it. Asking the guest now would find neither a unit nor
        // a result and wrongly mark the job interrupted.
        if !record.guest || record.terminal() || record.state == "queued" {
            return Ok(());
        }
        let Some(env) = record.env.as_deref() else {
            return Ok(());
        };
        let Some(workspace) = supervisor.record(env) else {
            self.finish_from(origin, job, |record| {
                record.state = "interrupted".to_string();
                record.finished_at = Some(now_timestamp());
                record.error = Some(ErrorBody::new(
                    ErrorCode::SysembleCancelled,
                    "job interrupted: the workspace no longer exists",
                ));
            });
            return Ok(());
        };
        // A workspace that is still coming up, or paused for a checkpoint,
        // is asked again on a later pass instead of having its jobs written
        // off now: its units are not gone. (`checkpointing` is a state the
        // record format knows; the supervisor does not write it today.)
        // Every other state that is not `ready`, unknown ones included,
        // means the units are gone.
        if matches!(
            workspace.state.as_str(),
            "creating" | "starting" | "checkpointing"
        ) {
            return Ok(());
        }
        if workspace.state != "ready" {
            self.finish_from(origin, job, |record| {
                record.state = "interrupted".to_string();
                record.finished_at = Some(now_timestamp());
                record.error = Some(ErrorBody::new(
                    ErrorCode::SysembleCancelled,
                    format!("job interrupted: workspace `{env}` is {}", workspace.state),
                ));
            });
            return Ok(());
        }
        let access = access_for(supervisor.home(), &workspace);
        let result_path = record.unit_result.as_deref().unwrap_or("");
        let unit_result = if result_path.is_empty() {
            None
        } else {
            match self.executor.unit_result(&access, result_path) {
                Ok(result) => result,
                Err(_) => {
                    // The durable result could not be read; do not infer a
                    // terminal state from a failed query.
                    return Ok(());
                }
            }
        };
        if let Some(result) = unit_result {
            finish_with_unit_result(self, origin, job, result);
            return Ok(());
        }
        let status = match self
            .executor
            .unit_status(&access, record.unit.as_deref().unwrap_or(""))
        {
            Ok(status) => status,
            // A failed/empty query is not evidence that the unit ended.
            Err(_) => return Ok(()),
        };
        if status.running {
            return Ok(());
        }
        // The first read happened before the unit was observed as stopped.
        // Read the durable file once more now that the unit has definitely
        // ended; this closes the race where the wrapper writes the result
        // between the two remote calls.
        let confirmed = if result_path.is_empty() {
            None
        } else {
            match self.executor.unit_result(&access, result_path) {
                Ok(result) => result,
                // A failed confirmation read is not evidence of absence.
                Err(_) => return Ok(()),
            }
        };
        if let Some(result) = confirmed {
            finish_with_unit_result(self, origin, job, result);
            return Ok(());
        }
        if let Some(exit_code) = status.exit_code {
            let success = exit_code == 0 && status.result != "failed";
            self.finish_from(origin, job, |record| {
                record.state = if success { "succeeded" } else { "failed" }.to_string();
                record.exit_code = Some(exit_code);
                record.finished_at = Some(now_timestamp());
                if !success {
                    record.error = Some(ErrorBody::new(
                        ErrorCode::SysembleInternal,
                        format!("command exited with status {exit_code}"),
                    ));
                }
            });
            return Ok(());
        }
        // Unit and result are both absent, and systemd gave no exit status:
        // this is an interrupted job, not a command that ended with no code.
        let detail = format!(
            "unit state `{}`, systemd result `{}`, no durable result file",
            status.state, status.result
        );
        self.finish_from(origin, job, |record| {
            record.state = "interrupted".to_string();
            record.finished_at = Some(now_timestamp());
            record.error = Some(ErrorBody::new(
                ErrorCode::SysembleCancelled,
                format!("job interrupted: {detail}"),
            ));
        });
        Ok(())
    }

    /// Refresh every guest job that has not ended yet, and report how many
    /// are still running afterwards.
    ///
    /// `job.list` answers from the stored records without asking any guest,
    /// so without this pass a detached command that ended would keep
    /// showing as running, and keep the host awake, until someone asked for
    /// that one job's status. The runtime's watcher calls this on a timer.
    /// One job's failed query never stops the pass.
    pub fn refresh_active(&self, supervisor: &Supervisor) -> usize {
        let active: Vec<String> = self
            .records()
            .values()
            .filter(|record| record.guest && !record.terminal() && record.state != "queued")
            .map(|record| record.job.clone())
            .collect();
        for job in &active {
            if self.watch_stopped.load(Ordering::SeqCst) {
                break;
            }
            let _ = self.refresh_guest_from(Origin::Watcher, job, supervisor);
        }
        self.records()
            .values()
            .filter(|record| record.guest && !record.terminal())
            .count()
    }

    /// Mark all unfinished jobs of a workspace interrupted (checkpoint
    /// restore/reset stop the guest and its units).
    pub fn interrupt_env(&self, env: &str, reason: &str) -> Result<(), ApiError> {
        let jobs: Vec<JobRecord> = self
            .records()
            .values()
            .filter(|record| record.env.as_deref() == Some(env) && !record.terminal())
            .cloned()
            .collect();
        for record in jobs {
            self.finish(&record.job, |record| {
                record.state = "interrupted".to_string();
                record.finished_at = Some(now_timestamp());
                record.error = Some(ErrorBody::new(
                    ErrorCode::SysembleCancelled,
                    format!("job interrupted by {reason}"),
                ));
            });
        }
        Ok(())
    }

    pub fn recover(&self, supervisor: &Supervisor) -> Result<(), ApiError> {
        let jobs: Vec<JobRecord> = self.records().values().cloned().collect();
        for record in jobs {
            if record.terminal() {
                continue;
            }
            if record.guest {
                self.refresh_guest(&record.job, supervisor)?;
            } else {
                self.finish(&record.job, |record| {
                    record.state = "interrupted".to_string();
                    record.finished_at = Some(now_timestamp());
                    record.error = Some(ErrorBody::new(
                        ErrorCode::SysembleCancelled,
                        "job interrupted: the runtime restarted while the host job was running",
                    ));
                });
            }
        }
        Ok(())
    }

    fn persist_logs(&self, job: &str) {
        let logs = self.logs.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = logs.get(job) else {
            return;
        };
        let dir = self.dir.join(job);
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join("stdout.log"), entry.stdout_bytes());
        let _ = fs::write(dir.join("stderr.log"), entry.stderr_bytes());
        let _ = fs::write(
            dir.join("log"),
            format!(
                "== stdout ==\n{}\n== stderr ==\n{}\n",
                String::from_utf8_lossy(&entry.stdout_bytes()),
                String::from_utf8_lossy(&entry.stderr_bytes())
            ),
        );
    }

    fn new_id(&self) -> Result<String, ApiError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        for _ in 0..100 {
            let value = COUNTER.fetch_add(1, Ordering::SeqCst)
                ^ ((std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos() as u64)
                    << 17)
                ^ (std::process::id() as u64);
            let mut text = String::from("j");
            let mut value = value;
            const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
            for _ in 0..10 {
                text.push(ALPHABET[(value % ALPHABET.len() as u64) as usize] as char);
                value /= ALPHABET.len() as u64;
            }
            if !self.records().contains_key(&text) {
                return Ok(text);
            }
        }
        Err(ApiError::internal("cannot allocate a job id"))
    }

    /// Used by tests and the report; head/tail limits.
    pub fn tail_limits() -> (usize, usize) {
        (log::HEAD_BYTES, log::TAIL_BYTES)
    }
}

/// Test/status helper: the persisted job directory.
pub fn job_dir(home: &Path, job: &str) -> PathBuf {
    home.join("jobs").join(job)
}
