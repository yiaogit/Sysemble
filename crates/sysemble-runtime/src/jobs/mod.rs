//! Background jobs (contract K8, M1-6).

mod log;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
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
use crate::supervisor::{access_for, Supervisor};
use crate::supervisor::{write_bytes_atomic, write_json_atomic};

use log::CapturedLogs;

pub use log::CappedLog;

/// How many bytes the cap had dropped when the logs were written; a runtime
/// started on the same directory answers `job.logs` with the same count.
#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedLogCounts {
    #[serde(default)]
    stdout_dropped_bytes: u64,
    #[serde(default)]
    stderr_dropped_bytes: u64,
}

/// The largest persisted log file `logs_from_disk` reads whole. Masking
/// replaces a credential value with the longer `[credential:<name>]` text,
/// so a normal file written after masking can be much larger than the
/// in-memory head plus tail and has no fixed upper bound. This is only a
/// guard against a file somebody put in the directory: it is 64 capture
/// windows (about 80 MiB); larger files are read by their head and tail.
const LOG_FILE_READ_GUARD_BYTES: u64 = 64 * (log::HEAD_BYTES as u64 + log::TAIL_BYTES as u64);

fn log_write_failure_message(job: &str, dir: &Path, error: &std::io::Error) -> String {
    format!(
        "job `{job}`: its logs could not be written in {}: {error}",
        dir.display()
    )
}

/// Read at most the head and tail the in-memory capture would keep. A file
/// no larger than the guard is read whole; above it the skipped middle is
/// not read and counts as dropped on top of the recorded count.
fn read_persisted_log(
    path: &Path,
    tail_lines: Option<u32>,
    counted_dropped: u64,
    guard_bytes: u64,
) -> (String, u64) {
    fn read(
        path: &Path,
        counted_dropped: u64,
        guard_bytes: u64,
    ) -> std::io::Result<(Vec<u8>, u64)> {
        let mut file = fs::File::open(path)?;
        let length = file.metadata()?.len();
        let window = (log::HEAD_BYTES + log::TAIL_BYTES) as u64;
        if length <= guard_bytes.max(window) {
            let mut bytes = Vec::with_capacity(length as usize);
            file.read_to_end(&mut bytes)?;
            Ok((bytes, counted_dropped))
        } else {
            let mut bytes = vec![0u8; log::HEAD_BYTES];
            file.read_exact(&mut bytes)?;
            file.seek(SeekFrom::End(-(log::TAIL_BYTES as i64)))?;
            let start = bytes.len();
            bytes.resize(start + log::TAIL_BYTES, 0);
            file.read_exact(&mut bytes[start..])?;
            Ok((bytes, counted_dropped.saturating_add(length - window)))
        }
    }
    match read(path, counted_dropped, guard_bytes) {
        Ok((bytes, dropped)) => (log::view_bytes(&bytes, tail_lines), dropped),
        Err(_) => (String::new(), 0),
    }
}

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
    /// A request held for the user's approval (design 0017 §3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<crate::approval::Held>,
    /// A failure to write this job's logs: the state and result still stand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_error: Option<String>,
}

impl JobRecord {
    fn host(
        job: &str,
        kind: &str,
        env: Option<String>,
        session: &str,
        state: &str,
        approval: Option<crate::approval::Held>,
    ) -> Self {
        JobRecord {
            job: job.to_string(),
            kind: kind.to_string(),
            state: state.to_string(),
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
            approval,
            log_error: None,
        }
    }

    fn state(&self) -> JobState {
        match self.state.as_str() {
            "queued" => JobState::Queued,
            "awaiting_approval" => JobState::AwaitingApproval,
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

/// Kinds of job that go on when their workspace is restored, reset or
/// stopped.
const OUTLIVES_ITS_WORKSPACE: &[&str] = &["verify.run", "audit.run"];

/// Starts the thread a host job runs on, under the given name.
type StartThread = fn(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>;

/// Test hook: called at a point around a terminal change with the job id,
/// the point's name, and the record's state there.
#[cfg(test)]
type TerminalHook = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

fn start_thread(name: String, body: Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name(name)
        .spawn(body)
        .map(|_| ())
}

/// How a host job that is running is told to stop.
#[derive(Clone)]
struct CancelHandle {
    flag: Arc<std::sync::atomic::AtomicBool>,
    /// The job ends itself: a cancel only raises the flag, and the terminal
    /// state is written when the job's function has returned, together with
    /// what it returned ([`JobManager::spawn_host_judged`]).
    ends_itself: bool,
}

/// What a job that judges something hands back: the result, and the exit
/// code that stands for its verdict.
pub struct Judged {
    pub result: Value,
    pub exit_code: i32,
    /// The job stopped because it was asked to, and what it hands back is
    /// what it had by then. A job that was asked too late and went on to its
    /// end says `false`, and is recorded as it ended.
    pub stopped_on_request: bool,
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
    cancels: Mutex<BTreeMap<String, CancelHandle>>,
    executor: Arc<dyn Executor>,
    awake: Arc<crate::supervisor::AwakeState>,
    /// Jobs that currently hold one reference on `awake`. A reference is
    /// released exactly once, by whichever path ends the job first; a job
    /// loaded from disk after a restart holds none.
    awake_jobs: Mutex<BTreeSet<String>>,
    /// Set when the runtime is shutting down. From then on the watcher's
    /// passes change nothing; see `stop_watching`.
    watch_stopped: std::sync::atomic::AtomicBool,
    /// The file exit of the masking of credential values (M4 contract Q7
    /// item 4): job records and job logs pass it on their way to disk.
    masker: std::sync::OnceLock<Arc<crate::credential::mask::Masker>>,
    /// The last record-write failure reported on stderr for each job. A
    /// repeated reason is not printed twice; a successful write removes
    /// the entry. Where both locks are held, records comes first.
    last_write_error: Mutex<BTreeMap<String, String>>,
    #[cfg(test)]
    terminal_hook: Mutex<Option<TerminalHook>>,
    #[cfg(test)]
    write_error_lines: Mutex<Vec<String>>,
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
            masker: std::sync::OnceLock::new(),
            last_write_error: Mutex::new(BTreeMap::new()),
            #[cfg(test)]
            terminal_hook: Mutex::new(None),
            #[cfg(test)]
            write_error_lines: Mutex::new(Vec::new()),
        }))
    }

    /// Give the jobs the masking; set once, by the supervisor.
    pub fn set_masker(&self, masker: Arc<crate::credential::mask::Masker>) {
        let _ = self.masker.set(masker);
    }

    fn masked_bytes<'a>(&self, bytes: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
        match self.masker.get() {
            Some(masker) => masker.mask_bytes(bytes),
            None => std::borrow::Cow::Borrowed(bytes),
        }
    }

    #[cfg(test)]
    fn terminal_point(&self, job: &str, point: &str, state: &str) {
        let hook = self
            .terminal_hook
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        if let Some(hook) = hook {
            hook(job, point, state);
        }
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

    /// (a) When a job is shown as terminal, the logs it had written up to
    /// that moment are already on disk.
    /// (b) A cancelled or interrupted host job may keep printing while its
    /// thread winds down; those bytes are written when the thread ends, so
    /// after the thread ends the file and the in-memory log agree.
    ///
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
            // The thread's final finish lands here after `cancel` or
            // `interrupt_env` already closed a host job: write the tail it
            // printed since then, without touching the terminal record.
            if !record.guest && self.persist_logs_or_note(record) {
                let record = record.clone();
                self.write_reported(&record);
            }
            return false;
        }
        if !record.guest {
            self.persist_logs_or_note(record);
        }
        #[cfg(test)]
        self.terminal_point(job, "logs-persisted", &record.state);
        change(record);
        let record = record.clone();
        // On disk before the lock is released: once anyone can see the
        // terminal state, its record and its logs are both there. This is
        // also what makes `stop_watching` a barrier.
        self.write_reported(&record);
        drop(records);
        self.changed.notify_all();
        if record.guest {
            self.release_awake(job);
        }
        #[cfg(test)]
        self.terminal_point(job, "terminal-written", &record.state);
        true
    }

    fn records(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, JobRecord>> {
        self.records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write(&self, record: &JobRecord) -> std::io::Result<()> {
        let dir = self.dir.join(&record.job);
        fs::create_dir_all(&dir)?;
        match self.masker.get().filter(|masker| masker.active()) {
            Some(masker) => {
                let mut value = serde_json::to_value(record).unwrap_or(Value::Null);
                masker.mask_value(&mut value);
                write_json_atomic(&dir.join("job.json"), &value)?;
            }
            None => {
                write_json_atomic(&dir.join("job.json"), record)?;
            }
        }
        if !record.terminal() {
            // This file is only a hint for a reader; the record above is the
            // state, so a failed note write is not an error.
            let _ = write_json_atomic(
                &dir.join("log"),
                &serde_json::json!({"note": "see stdout.log / stderr.log"}),
            );
        }
        Ok(())
    }

    fn write_reported(&self, record: &JobRecord) {
        match self.write(record) {
            Ok(()) => {
                self.last_write_error
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&record.job);
            }
            Err(error) => {
                let reason = error.to_string();
                let changed = {
                    let mut last = self
                        .last_write_error
                        .lock()
                        .unwrap_or_else(|p| p.into_inner());
                    if last.get(&record.job) == Some(&reason) {
                        false
                    } else {
                        last.insert(record.job.clone(), reason.clone());
                        true
                    }
                };
                if changed {
                    let line = format!(
                        "sysemble-runtime: job {}: cannot write {}: {reason}",
                        record.job,
                        self.dir.join(&record.job).join("job.json").display()
                    );
                    eprintln!("{line}");
                    #[cfg(test)]
                    self.write_error_lines
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push(line);
                }
            }
        }
    }

    fn update(&self, job: &str, change: impl FnOnce(&mut JobRecord)) {
        let mut records = self.records();
        if let Some(record) = records.get_mut(job) {
            change(record);
            let record = record.clone();
            drop(records);
            self.write_reported(&record);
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
        self.spawn_host_job(kind, env, session, false, move |context| {
            runner(context).map(|result| Judged {
                result,
                exit_code: 0,
                stopped_on_request: false,
            })
        })
    }

    /// A host job that runs to its own end and then says how it went.
    ///
    /// Two things differ from [`spawn_host`](Self::spawn_host). The job
    /// gives its exit code itself. And a cancel does not close the job over
    /// its head: `job.cancel` only raises the flag and returns while the job
    /// is still `running`; the function sees [`HostJobContext::cancelled`],
    /// stops where it can, and hands back what it has. Only then is the job
    /// written as `cancelled` — with that result — so whoever waits for it
    /// gets the result along with the news (design 0013 §3.5).
    pub fn spawn_host_judged<F>(
        self: &Arc<Self>,
        kind: &str,
        env: Option<String>,
        session: &str,
        runner: F,
    ) -> Result<String, ApiError>
    where
        F: FnOnce(HostJobContext) -> Result<Judged, ApiError> + Send + 'static,
    {
        self.spawn_host_job(kind, env, session, true, runner)
    }

    fn spawn_host_job<F>(
        self: &Arc<Self>,
        kind: &str,
        env: Option<String>,
        session: &str,
        ends_itself: bool,
        runner: F,
    ) -> Result<String, ApiError>
    where
        F: FnOnce(HostJobContext) -> Result<Judged, ApiError> + Send + 'static,
    {
        self.spawn_host_job_on(kind, env, session, ends_itself, runner, start_thread)
    }

    /// [`spawn_host_job`](Self::spawn_host_job) with the way its thread is
    /// started handed in, so that a test can make the start fail.
    fn spawn_host_job_on<F>(
        self: &Arc<Self>,
        kind: &str,
        env: Option<String>,
        session: &str,
        ends_itself: bool,
        runner: F,
        start: StartThread,
    ) -> Result<String, ApiError>
    where
        F: FnOnce(HostJobContext) -> Result<Judged, ApiError> + Send + 'static,
    {
        let job = self.new_id()?;
        let record = JobRecord::host(&job, kind, env, session, "queued", None);
        self.records().insert(job.clone(), record.clone());
        self.write_reported(&record);
        self.launch(job, ends_itself, runner, start)
    }

    /// Hold a request for the user's approval (M4 contract Q4, design 0017
    /// §3): a job in `awaiting_approval` that runs nothing until it is let
    /// go. The same request from the same session, already waiting, gives
    /// back that job instead of a second one.
    pub fn hold(
        &self,
        kind: &str,
        env: Option<String>,
        session: &str,
        held: crate::approval::Held,
    ) -> Result<String, ApiError> {
        // The id first (taking it needs the lock); then looking for the same
        // request and inserting under one hold of the lock, so that two at
        // once cannot both find none (Q4 item 5).
        let job = self.new_id()?;
        let mut records = self.records();
        if let Some(existing) = records.values().find(|record| {
            record.state == "awaiting_approval"
                && record.session == session
                && record
                    .approval
                    .as_ref()
                    .is_some_and(|other| other.same_request(&held))
        }) {
            return Ok(existing.job.clone());
        }
        let record = JobRecord::host(&job, kind, env, session, "awaiting_approval", Some(held));
        records.insert(job.clone(), record.clone());
        drop(records);
        self.write_reported(&record);
        Ok(job)
    }

    /// Close every request whose wait is over (M4 contract Q4 item 9): as a
    /// denial, with the fixed note. Returns how many it closed.
    pub fn expire_held(&self, now_ms: i64) -> usize {
        let due: Vec<String> = self
            .records()
            .values()
            .filter(|record| {
                record.state == "awaiting_approval"
                    && record
                        .approval
                        .as_ref()
                        .is_some_and(|held| held.expired_at(now_ms))
            })
            .map(|record| record.job.clone())
            .collect();
        let mut closed = 0;
        for job in due {
            let closed_now = self
                .close_held(
                    &job,
                    "failed",
                    ErrorBody::new(ErrorCode::SysembleApprovalDenied, "expired"),
                    crate::approval::HeldDecision::expired(),
                )
                .is_ok();
            if closed_now {
                closed += 1;
            }
        }
        closed
    }

    /// Take back every request still waiting on workspace `env`, which was
    /// removed or archived (M4 contract Q4 item 10).
    pub fn withdraw_held_for(&self, env: &str) {
        let waiting: Vec<String> = self
            .records()
            .values()
            .filter(|record| {
                record.state == "awaiting_approval" && record.env.as_deref() == Some(env)
            })
            .map(|record| record.job.clone())
            .collect();
        for job in waiting {
            let _ = self.close_held(
                &job,
                "cancelled",
                ErrorBody::new(
                    ErrorCode::SysembleCancelled,
                    format!("workspace `{env}` was removed or archived before the user decided"),
                ),
                crate::approval::HeldDecision::withdrawn(
                    crate::approval::DecidedBy::WorkspaceRemoved,
                ),
            );
        }
    }

    /// One job's record, as kept.
    pub fn record_of(&self, job: &str) -> Option<JobRecord> {
        self.records().get(job).cloned()
    }

    /// The jobs holding a request for approval, decided or not.
    pub fn held(&self) -> Vec<JobRecord> {
        self.records()
            .values()
            .filter(|record| record.approval.is_some())
            .cloned()
            .collect()
    }

    /// Close a held request that will not run: denied, expired or taken
    /// back. `state` is `failed` or `cancelled`.
    pub fn close_held(
        &self,
        job: &str,
        state: &str,
        error: ErrorBody,
        decision: crate::approval::HeldDecision,
    ) -> Result<(), ApiError> {
        let mut closed = false;
        self.finish(job, |record| {
            if record.state != "awaiting_approval" {
                return;
            }
            record.state = state.to_string();
            record.finished_at = Some(now_timestamp());
            record.error = Some(error.clone());
            if let Some(held) = record.approval.as_mut() {
                held.decision = Some(decision.clone());
            }
            closed = true;
        });
        if closed {
            Ok(())
        } else {
            Err(ApiError::invalid(format!(
                "job `{job}` is not waiting for approval"
            )))
        }
    }

    /// Let a held request go: it runs in the same job, which keeps its id
    /// (M4 contract Q4 item 7).
    pub fn start_held<F>(
        self: &Arc<Self>,
        job: &str,
        decision: crate::approval::HeldDecision,
        ends_itself: bool,
        runner: F,
    ) -> Result<String, ApiError>
    where
        F: FnOnce(HostJobContext) -> Result<Judged, ApiError> + Send + 'static,
    {
        let mut released = false;
        self.update(job, |record| {
            if record.state == "awaiting_approval" {
                record.state = "queued".to_string();
                if let Some(held) = record.approval.as_mut() {
                    held.decision = Some(decision.clone());
                }
                released = true;
            }
        });
        if !released {
            return Err(ApiError::invalid(format!(
                "job `{job}` is not waiting for approval"
            )));
        }
        self.launch(job.to_string(), ends_itself, runner, start_thread)
    }

    /// [`start_held`](Self::start_held) for a method that answers at once:
    /// its answer is the job's result.
    pub fn start_held_call<F>(
        self: &Arc<Self>,
        job: &str,
        decision: crate::approval::HeldDecision,
        call: F,
    ) -> Result<String, ApiError>
    where
        F: FnOnce(HostJobContext) -> Result<Value, ApiError> + Send + 'static,
    {
        self.start_held(job, decision, false, move |context| {
            call(context).map(|result| Judged {
                result,
                exit_code: 0,
                stopped_on_request: false,
            })
        })
    }

    /// Run `runner` for a job whose record is already written and `queued`.
    fn launch<F>(
        self: &Arc<Self>,
        job: String,
        ends_itself: bool,
        runner: F,
        start: StartThread,
    ) -> Result<String, ApiError>
    where
        F: FnOnce(HostJobContext) -> Result<Judged, ApiError> + Send + 'static,
    {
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
            .insert(
                job.clone(),
                CancelHandle {
                    flag: Arc::clone(&cancel_flag),
                    ends_itself,
                },
            );
        let started = start(
            format!("sysemble-job-{job}"),
            Box::new(move || {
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
                // A cancel (of a job that does not end itself) or an
                // interruption may already have ended the job; `finish` then
                // leaves the record as that wrote it.
                match result {
                    // Asked to stop, and it did: cancelled now, keeping what
                    // it handed back. One that went on to its end regardless
                    // is recorded as it ended.
                    Ok(judged) if judged.stopped_on_request => {
                        manager.finish(&thread_job, |record| {
                            record.state = "cancelled".to_string();
                            record.finished_at = Some(now_timestamp());
                            // Stopped before there was anything to hand
                            // back: cancelled, with no result.
                            record.result = Some(judged.result).filter(|result| !result.is_null());
                            record.error = Some(ErrorBody::new(
                                ErrorCode::SysembleCancelled,
                                "job cancelled by user",
                            ));
                        })
                    }
                    Ok(judged) => manager.finish(&thread_job, |record| {
                        record.state = "succeeded".to_string();
                        record.finished_at = Some(now_timestamp());
                        record.result = Some(judged.result);
                        record.exit_code = Some(judged.exit_code);
                    }),
                    Err(error) => manager.finish(&thread_job, |record| {
                        record.state = "failed".to_string();
                        record.finished_at = Some(now_timestamp());
                        record.error = Some(error.into_body());
                    }),
                };
                manager.release_awake(&thread_job);
                manager
                    .cancels
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&thread_job);
            }),
        );
        if let Err(error) = started {
            // Nobody was told this job's id and no thread will ever end it:
            // close it here, or it would stay `queued` for good.
            let message = format!("the job could not be started: {error}");
            self.cancels
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&job);
            self.logs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&job);
            self.finish(&job, |record| {
                record.state = "failed".to_string();
                record.finished_at = Some(now_timestamp());
                record.error = Some(ErrorBody::new(ErrorCode::SysembleInternal, message.clone()));
            });
            return Err(ApiError::internal(message));
        }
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
            approval: None,
            log_error: None,
        };
        self.records().insert(job.clone(), record.clone());
        self.write_reported(&record);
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
        let state = record.state();
        let logs = if record.guest {
            sysemble_api::JobLogRefs {
                stdout: record
                    .unit_out
                    .clone()
                    .unwrap_or_else(|| format!("/var/tmp/sysemble-jobs/{job}.out")),
                stderr: record
                    .unit_err
                    .clone()
                    .unwrap_or_else(|| format!("/var/tmp/sysemble-jobs/{job}.err")),
            }
        } else {
            let dir = self.dir.join(job);
            sysemble_api::JobLogRefs {
                stdout: dir.join("stdout.log").display().to_string(),
                stderr: dir.join("stderr.log").display().to_string(),
            }
        };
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
            logs,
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
        if let Some(entry) = logs.get(job) {
            let (stdout, stdout_dropped) = entry.stdout_view(tail);
            let (stderr, stderr_dropped) = entry.stderr_view(tail);
            return Ok(JobLogsResult {
                job: record.job,
                stdout,
                stderr,
                stdout_b64: None,
                stderr_b64: None,
                stdout_dropped_bytes: stdout_dropped,
                stderr_dropped_bytes: stderr_dropped,
            });
        }
        drop(logs);
        if record.terminal() {
            return Ok(self.logs_from_disk(&record.job, tail));
        }
        Ok(JobLogsResult {
            job: record.job,
            stdout: String::new(),
            stderr: String::new(),
            stdout_b64: None,
            stderr_b64: None,
            stdout_dropped_bytes: 0,
            stderr_dropped_bytes: 0,
        })
    }

    /// Logs of a terminal host job with no in-memory capture (a runtime
    /// started on this home after the job's own runtime went away): read
    /// what `persist_logs` wrote, with the same tail and dropped semantics.
    ///
    /// The text on disk was already masked when it was written. The
    /// response exit masks it once more, which changes nothing in text that
    /// was already masked unless a token's value is itself part of a
    /// placeholder; such a value does the same to any text the runtime
    /// hands out. `tail` takes lines, and a token is one word on one line,
    /// so taking lines before masking and masking before taking lines yield
    /// the same text.
    fn logs_from_disk(&self, job: &str, tail: Option<u32>) -> JobLogsResult {
        self.logs_from_disk_with_guard(job, tail, LOG_FILE_READ_GUARD_BYTES)
    }

    fn logs_from_disk_with_guard(
        &self,
        job: &str,
        tail: Option<u32>,
        guard_bytes: u64,
    ) -> JobLogsResult {
        let dir = self.dir.join(job);
        let counts: PersistedLogCounts = fs::read(dir.join("log-counts.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let (stdout, stdout_dropped) = read_persisted_log(
            &dir.join("stdout.log"),
            tail,
            counts.stdout_dropped_bytes,
            guard_bytes,
        );
        let (stderr, stderr_dropped) = read_persisted_log(
            &dir.join("stderr.log"),
            tail,
            counts.stderr_dropped_bytes,
            guard_bytes,
        );
        JobLogsResult {
            job: job.to_string(),
            stdout,
            stderr,
            stdout_b64: None,
            stderr_b64: None,
            stdout_dropped_bytes: stdout_dropped,
            stderr_dropped_bytes: stderr_dropped,
        }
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
                // Where it stands, so that a request waiting for the user is
                // told apart from one still running (M4 contract Q4 item 6).
                let mut error = ApiError::new(
                    ErrorCode::SysembleTimeout,
                    format!("job `{job}` did not finish within {}s", timeout.as_secs()),
                )
                .with_details(serde_json::json!({"state": record.state}));
                if record.state == "awaiting_approval" {
                    error = error.with_next(format!(
                        "the request waits for the user's approval; `sysemble approval list` shows it, `sysemble job wait {job}` waits on"
                    ));
                }
                return Err(error);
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
        // A request waiting for approval is taken back (M4 contract Q4
        // item 10): nothing ran, nothing to stop.
        if record.state == "awaiting_approval" {
            let _ = self.close_held(
                job,
                "cancelled",
                ErrorBody::new(
                    ErrorCode::SysembleCancelled,
                    "the request was taken back before the user decided",
                ),
                crate::approval::HeldDecision::withdrawn(crate::approval::DecidedBy::Agent),
            );
            let state = self
                .records()
                .get(job)
                .map(JobRecord::state)
                .unwrap_or(JobState::Cancelled);
            return Ok(JobCancelResult {
                job: job.to_string(),
                state,
            });
        }
        if record.guest {
            let access = self.guest_access(&record, supervisor)?;
            self.executor
                .cancel_unit(&access, record.unit.as_deref().unwrap_or(""))
                .map_err(|error| ApiError::internal(error.to_string()))?;
        }
        if !record.guest {
            let handle = self
                .cancels
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(job)
                .cloned();
            if let Some(handle) = handle {
                handle.flag.store(true, Ordering::SeqCst);
                if handle.ends_itself {
                    // The job writes its own end, with its result, once its
                    // function has returned; until then it is still running
                    // and whoever waits for it goes on waiting.
                    return Ok(JobCancelResult {
                        job: record.job.clone(),
                        state: record.state(),
                    });
                }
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
            // A sealed verdict names the workspace it was asked for, but it
            // runs in a machine of its own on inputs taken beforehand: what
            // happens to the workspace does not stop it (contract L8). A look
            // at a disk is the same.
            .filter(|record| !OUTLIVES_ITS_WORKSPACE.contains(&record.kind.as_str()))
            .cloned()
            .collect();
        for record in jobs {
            // A host job is told to stop as well; what it hands back after
            // this is dropped, the record being closed already.
            if let Some(handle) = self
                .cancels
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&record.job)
            {
                handle.flag.store(true, Ordering::SeqCst);
            }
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

    /// The jobs of a workspace that have not ended and would not outlive it,
    /// oldest first. A request that is held for approval has not begun.
    pub fn unfinished_in(&self, env: &str) -> Vec<String> {
        let records = self.records();
        let mut jobs: Vec<&JobRecord> = records
            .values()
            .filter(|record| record.env.as_deref() == Some(env) && !record.terminal())
            .filter(|record| !OUTLIVES_ITS_WORKSPACE.contains(&record.kind.as_str()))
            .filter(|record| record.state() != JobState::AwaitingApproval)
            .collect();
        jobs.sort_by(|a, b| (&a.created_at, &a.job).cmp(&(&b.created_at, &b.job)));
        jobs.into_iter().map(|record| record.job.clone()).collect()
    }

    pub fn recover(&self, supervisor: &Supervisor) -> Result<(), ApiError> {
        let jobs: Vec<JobRecord> = self.records().values().cloned().collect();
        for record in jobs {
            if record.terminal() {
                continue;
            }
            // A request waiting for the user was not running: it waits on
            // (M4 contract Q4 item 11); one past its time is expired by the
            // next sweep.
            if record.state == "awaiting_approval" {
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

    /// Write a host job's logs; a failure is noted on stderr and in the
    /// record, not allowed to change the job's outcome. Returns whether the
    /// write failed.
    fn persist_logs_or_note(&self, record: &mut JobRecord) -> bool {
        let Err(error) = self.persist_logs(&record.job) else {
            return false;
        };
        let message = log_write_failure_message(&record.job, &self.dir.join(&record.job), &error);
        eprintln!("sysemble-runtime: {message}");
        record.log_error = Some(message);
        true
    }

    fn persist_logs(&self, job: &str) -> std::io::Result<()> {
        let (stdout, stderr, stdout_dropped, stderr_dropped) = {
            let logs = self.logs.lock().unwrap_or_else(|p| p.into_inner());
            let Some(entry) = logs.get(job) else {
                return Ok(());
            };
            (
                entry.stdout_bytes(),
                entry.stderr_bytes(),
                entry.stdout.dropped(),
                entry.stderr.dropped(),
            )
        };
        let stdout = self.masked_bytes(&stdout).into_owned();
        let stderr = self.masked_bytes(&stderr).into_owned();
        let dir = self.dir.join(job);
        let path_error = |name: &str, error: std::io::Error| {
            std::io::Error::new(
                error.kind(),
                format!("{}: {error}", dir.join(name).display()),
            )
        };
        write_bytes_atomic(&dir.join("stdout.log"), &stdout)
            .map_err(|error| path_error("stdout.log", error))?;
        write_bytes_atomic(&dir.join("stderr.log"), &stderr)
            .map_err(|error| path_error("stderr.log", error))?;
        let counts = PersistedLogCounts {
            stdout_dropped_bytes: stdout_dropped,
            stderr_dropped_bytes: stderr_dropped,
        };
        write_json_atomic(&dir.join("log-counts.json"), &counts)
            .map_err(|error| path_error("log-counts.json", error))?;
        let summary = format!(
            "== stdout ==\n{}\n== stderr ==\n{}\n",
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&stderr)
        );
        write_bytes_atomic(&dir.join("log"), summary.as_bytes())
            .map_err(|error| path_error("log", error))?;
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::local::LocalExecutor;
    use crate::supervisor::{AwakeState, SleepAssertion, SleepGuard};

    struct Held;
    impl SleepAssertion for Held {}
    struct NoSleepGuard;
    impl SleepGuard for NoSleepGuard {
        fn acquire(&self) -> Result<Box<dyn SleepAssertion>, String> {
            Ok(Box::new(Held))
        }
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("sysemble-jobs-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn manager(dir: &TempDir) -> Arc<JobManager> {
        JobManager::new(
            dir.0.join("jobs"),
            Arc::new(LocalExecutor::new()),
            Arc::new(AwakeState::new(Box::new(NoSleepGuard))),
        )
        .unwrap()
    }

    fn supervisor(dir: &TempDir) -> Arc<Supervisor> {
        Supervisor::new(crate::supervisor::SupervisorConfig::new(
            dir.0.join("supervisor"),
        ))
        .unwrap()
    }

    /// Stands in for `start_thread`, the one call that asks the system for
    /// a thread. What the tests below see is everything `spawn_host_job_on`
    /// does around that call; that the system can refuse a thread at all is
    /// taken on trust.
    fn no_thread(_: String, _: Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()> {
        Err(std::io::Error::other("no more threads"))
    }

    fn judged() -> Result<Judged, ApiError> {
        Ok(Judged {
            result: Value::Null,
            exit_code: 0,
            stopped_on_request: false,
        })
    }

    fn eventually(mut look: impl FnMut() -> bool, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !look() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Runs the job's body at once, on the calling thread.
    fn same_thread(_: String, body: Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()> {
        body();
        Ok(())
    }

    #[test]
    fn what_a_job_writes_down_has_attached_credential_values_masked() {
        let dir = TempDir::new("masked");
        let jobs = manager(&dir);
        let masker = Arc::new(crate::credential::mask::Masker::new());
        masker.set(&[("gh".to_string(), b"ghp_JOB0123456789".to_vec())]);
        jobs.set_masker(masker);
        let job = jobs
            .spawn_host_job_on(
                "check.run",
                Some("dev".to_string()),
                "s",
                true,
                |context| {
                    context.progress("said ghp_JOB0123456789 once")?;
                    Ok(Judged {
                        result: serde_json::json!({"note": "and ghp_JOB0123456789 again"}),
                        exit_code: 0,
                        stopped_on_request: false,
                    })
                },
                same_thread,
            )
            .unwrap();
        let place = dir.0.join("jobs").join(&job);
        let mut seen = 0;
        for name in ["job.json", "stdout.log", "log"] {
            let text = fs::read_to_string(place.join(name)).unwrap();
            assert!(!text.contains("ghp_JOB"), "{name}: {text}");
            seen += text.matches("[credential:gh]").count();
        }
        assert_eq!(seen, 3, "the result once, the log line twice");
        // In memory the job is as it was: the answer's exit masks it.
        let record = jobs.records().get(&job).cloned().unwrap();
        assert_eq!(
            record.result.unwrap()["note"],
            "and ghp_JOB0123456789 again"
        );
    }

    #[test]
    fn a_job_whose_thread_cannot_be_started_is_closed_not_left_queued() {
        let dir = TempDir::new("no-thread");
        let jobs = manager(&dir);
        for ends_itself in [false, true] {
            let error = jobs
                .spawn_host_job_on(
                    "check.run",
                    Some("dev".to_string()),
                    "s",
                    ends_itself,
                    |_| judged(),
                    no_thread,
                )
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::SysembleInternal);
            assert!(
                error.message.contains("no more threads"),
                "{}",
                error.message
            );
        }

        // Nothing is left that waits for a thread that will never come.
        let listed = jobs.list(None);
        assert_eq!(listed.jobs.len(), 2);
        for job in &listed.jobs {
            assert_eq!(
                job.state,
                sysemble_api::methods::JobState::Failed,
                "{}",
                job.job
            );
        }
        let records = jobs.records();
        for record in records.values() {
            assert!(record.terminal());
            assert!(record.finished_at.is_some());
            assert_eq!(record.exit_code, None);
            let error = record.error.as_ref().unwrap();
            assert!(error.message.contains("could not be started"));
            // And on disk the same, for a runtime that starts later.
            let text =
                fs::read_to_string(dir.0.join("jobs").join(&record.job).join("job.json")).unwrap();
            assert!(text.contains("\"failed\""), "{text}");
        }
        drop(records);
        assert!(jobs.cancels.lock().unwrap().is_empty());
        assert!(jobs.logs.lock().unwrap().is_empty());
    }

    #[test]
    fn a_job_whose_thread_starts_still_runs_to_its_end() {
        let dir = TempDir::new("thread");
        let jobs = manager(&dir);
        let job = jobs
            .spawn_host_job_on("check.run", None, "s", true, |_| judged(), start_thread)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let state = jobs.records().get(&job).map(|record| record.state.clone());
            if state.as_deref() == Some("succeeded") {
                break;
            }
            assert!(Instant::now() < deadline, "still {state:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_host_job_writes_its_logs_before_the_terminal_state() {
        let dir = TempDir::new("log-order");
        let jobs = manager(&dir);
        let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate_rx));
        let points = Arc::new(Mutex::new(Vec::<(String, String, String)>::new()));
        let hook_gate = Arc::clone(&gate);
        let hook_points = Arc::clone(&points);
        *jobs.terminal_hook.lock().unwrap() = Some(Arc::new(move |job, point, state| {
            hook_points.lock().unwrap().push((
                job.to_string(),
                point.to_string(),
                state.to_string(),
            ));
            if point == "logs-persisted" || point == "terminal-written" {
                let _ = hook_gate
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10));
            }
        }));
        let job = jobs
            .spawn_host_job_on(
                "check.run",
                None,
                "s",
                true,
                |context| {
                    context.progress("first line")?;
                    context.progress("second line")?;
                    Ok(Judged {
                        result: Value::Null,
                        exit_code: 0,
                        stopped_on_request: false,
                    })
                },
                start_thread,
            )
            .unwrap();
        let seen = |needle: &str| {
            points
                .lock()
                .unwrap()
                .iter()
                .find(|(_, point, _)| point == needle)
                .map(|(_, _, state)| state.clone())
        };
        eventually(
            || seen("logs-persisted").is_some(),
            "the logs were never persisted",
        );
        assert_eq!(seen("logs-persisted").as_deref(), Some("running"));
        let job_dir = dir.0.join("jobs").join(&job);
        assert_eq!(
            fs::read(job_dir.join("stdout.log")).unwrap(),
            b"first line\nsecond line\n"
        );
        assert_eq!(fs::read(job_dir.join("stderr.log")).unwrap(), b"");
        assert!(fs::read_to_string(job_dir.join("log"))
            .unwrap()
            .contains("first line\nsecond line\n"));
        let running: Value =
            serde_json::from_slice(&fs::read(job_dir.join("job.json")).unwrap()).unwrap();
        assert_eq!(running["state"], "running", "{running}");

        gate_tx.send(()).unwrap();
        eventually(
            || seen("terminal-written").is_some(),
            "the terminal state was never written",
        );
        assert_eq!(seen("terminal-written").as_deref(), Some("succeeded"));
        assert_eq!(jobs.record_of(&job).unwrap().state, "succeeded");
        assert_eq!(
            fs::read(job_dir.join("stdout.log")).unwrap(),
            b"first line\nsecond line\n"
        );
        gate_tx.send(()).unwrap();
    }

    #[test]
    fn logs_that_cannot_be_written_do_not_change_the_jobs_outcome() {
        let dir = TempDir::new("log-failure");
        let jobs = manager(&dir);
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let outcome = serde_json::json!({"kept": "value"});
        let expected_outcome = outcome.clone();
        let job = jobs
            .spawn_host_job_on(
                "check.run",
                None,
                "s",
                true,
                move |context| {
                    context.progress("a line that cannot be saved")?;
                    entered_tx.send(()).unwrap();
                    go_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                    Ok(Judged {
                        result: outcome,
                        exit_code: 0,
                        stopped_on_request: false,
                    })
                },
                start_thread,
            )
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let job_dir = dir.0.join("jobs").join(&job);
        fs::create_dir(job_dir.join("stdout.log")).unwrap();
        go_tx.send(()).unwrap();
        eventually(
            || jobs.record_of(&job).is_some_and(|record| record.terminal()),
            "the job never became terminal",
        );
        let record = jobs.record_of(&job).unwrap();
        assert_eq!(record.state, "succeeded");
        assert_eq!(record.exit_code, Some(0));
        assert_eq!(record.result, Some(expected_outcome));
        assert!(record.error.is_none(), "{:?}", record.error);
        let warning = record
            .log_error
            .as_deref()
            .expect("the failed log write left a trace");
        assert!(warning.contains("stdout.log"), "{warning}");
        let line = format!("sysemble-runtime: {warning}");
        assert!(!line.contains("a line that cannot be saved"), "{line}");
        assert!(job_dir.join("stdout.log").is_dir());
        let on_disk: Value =
            serde_json::from_slice(&fs::read(job_dir.join("job.json")).unwrap()).unwrap();
        assert_eq!(on_disk["log_error"], warning);
    }

    #[test]
    fn a_log_write_failure_message_does_not_include_log_bytes() {
        let error = std::io::Error::other("the log file could not be renamed");
        let message =
            log_write_failure_message("j0123456789", Path::new("/tmp/jobs/j0123456789"), &error);
        assert!(message.contains("j0123456789"), "{message}");
        assert!(
            !message.contains("a line that cannot be saved"),
            "{message}"
        );
    }

    fn forced_end_writes_the_thread_tail(tag: &str, interrupt: bool) {
        let dir = TempDir::new(tag);
        let jobs = manager(&dir);
        let supervisor = supervisor(&dir);
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (saw_cancel_tx, saw_cancel_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let job = jobs
            .spawn_host_job_on(
                "test.forced-end",
                Some("dev".to_string()),
                "s",
                false,
                move |context| {
                    context.progress("before")?;
                    started_tx.send(()).unwrap();
                    while !context.cancelled() {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    saw_cancel_tx.send(()).unwrap();
                    go_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                    context.progress("after cancel")?;
                    Ok(Judged {
                        result: Value::Null,
                        exit_code: 0,
                        stopped_on_request: false,
                    })
                },
                start_thread,
            )
            .unwrap();
        started_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if interrupt {
            jobs.interrupt_env("dev", "test").unwrap();
        } else {
            let cancelled = jobs.cancel(&job, &supervisor).unwrap();
            assert_eq!(cancelled.state, JobState::Cancelled);
        }
        let terminal_state = if interrupt {
            "interrupted"
        } else {
            "cancelled"
        };
        assert_eq!(jobs.record_of(&job).unwrap().state, terminal_state);
        let job_dir = dir.0.join("jobs").join(&job);
        assert_eq!(fs::read(job_dir.join("stdout.log")).unwrap(), b"before\n");
        saw_cancel_rx.recv_timeout(Duration::from_secs(10)).unwrap();

        // Let the thread print its last line and return. Its final finish
        // finds the terminal record and must still write the tail to disk.
        go_tx.send(()).unwrap();
        eventually(
            || jobs.cancels.lock().unwrap().is_empty(),
            "the job thread did not finish",
        );
        let record = jobs.record_of(&job).unwrap();
        assert_eq!(record.state, terminal_state);
        assert!(record.result.is_none());
        assert_eq!(
            fs::read(job_dir.join("stdout.log")).unwrap(),
            b"before\nafter cancel\n"
        );
        let live = jobs.logs(&job, None, &supervisor).unwrap();
        assert_eq!(live.stdout, "before\nafter cancel\n");
        assert_eq!(live.stderr, "");

        drop(jobs);
        let restarted = manager(&dir);
        let read_back = restarted.logs(&job, None, &supervisor).unwrap();
        assert_eq!(read_back, live);
    }

    #[test]
    fn a_cancelled_host_jobs_thread_tail_is_written_when_the_thread_ends() {
        forced_end_writes_the_thread_tail("cancel-tail", false);
    }

    #[test]
    fn an_interrupted_host_jobs_thread_tail_is_written_when_the_thread_ends() {
        forced_end_writes_the_thread_tail("interrupt-tail", true);
    }

    #[test]
    fn a_capped_host_job_logs_the_same_before_and_after_a_restart() {
        let dir = TempDir::new("capped-restart");
        let jobs = manager(&dir);
        let blob = "x".repeat(300_000);
        let job = jobs
            .spawn_host_job_on(
                "check.run",
                None,
                "s",
                true,
                move |context| {
                    for _ in 0..5 {
                        context.progress(&blob)?;
                    }
                    judged()
                },
                same_thread,
            )
            .unwrap();
        let supervisor = supervisor(&dir);
        let before = jobs.logs(&job, None, &supervisor).unwrap();
        assert!(before.stdout_dropped_bytes > 0);
        assert_eq!(
            before.stdout.len(),
            log::HEAD_BYTES + log::TAIL_BYTES,
            "the in-memory answer is the capped capture"
        );
        let before_tail = jobs.logs(&job, Some(2), &supervisor).unwrap();

        drop(jobs);
        let restarted = manager(&dir);
        let after = restarted.logs(&job, None, &supervisor).unwrap();
        assert_eq!(after, before);
        assert_eq!(
            restarted.logs(&job, Some(2), &supervisor).unwrap(),
            before_tail
        );
    }

    #[test]
    fn masked_log_growth_over_the_capture_window_survives_a_restart() {
        let dir = TempDir::new("masked-restart");
        let jobs = manager(&dir);
        let token = "tok_ABCDEFGH";
        let name = "credential-name-abcdefghijklmnop";
        assert_eq!(token.len(), 12);
        assert_eq!(name.len(), 32);
        crate::credential::store::check_value(
            sysemble_api::CredentialKind::Token,
            token.as_bytes(),
        )
        .unwrap();
        let placeholder = crate::credential::mask::placeholder(name);
        assert_eq!(placeholder.len(), 45);
        let masker = Arc::new(crate::credential::mask::Masker::new());
        masker.set(&[(name.to_string(), token.as_bytes().to_vec())]);
        jobs.set_masker(Arc::clone(&masker));
        let line = token.repeat(30_000);
        assert_eq!(line.len(), 360_000);
        assert!(line.len() <= log::HEAD_BYTES + log::TAIL_BYTES);
        let job = jobs
            .spawn_host_job_on(
                "check.run",
                None,
                "s",
                true,
                move |context| {
                    context.progress(&line)?;
                    Ok(Judged {
                        result: Value::Null,
                        exit_code: 0,
                        stopped_on_request: false,
                    })
                },
                same_thread,
            )
            .unwrap();
        let supervisor = supervisor(&dir);
        let before = jobs.logs(&job, None, &supervisor).unwrap();
        assert_eq!(before.stdout.len(), 360_001);
        let before_stdout = masker.mask_str(&before.stdout).into_owned();
        assert_eq!(before_stdout.len(), 1_350_001);
        assert_eq!(before_stdout.matches(&placeholder).count(), 30_000);
        assert!(!before_stdout.contains(token));
        assert_eq!(
            fs::read(dir.0.join("jobs").join(&job).join("stdout.log"))
                .unwrap()
                .len(),
            1_350_001
        );
        assert_eq!(before.stdout_dropped_bytes, 0);
        let before_tail = jobs.logs(&job, Some(1), &supervisor).unwrap();
        let before_tail_stdout = masker.mask_str(&before_tail.stdout).into_owned();
        assert_eq!(before_tail_stdout.len(), 1_350_000);
        assert_eq!(before_tail_stdout.matches(&placeholder).count(), 30_000);
        assert!(!before_tail_stdout.contains(token));

        drop(jobs);
        let restarted = manager(&dir);
        let after = restarted.logs(&job, None, &supervisor).unwrap();
        let after_stdout = after.stdout.as_str();
        assert!(!after_stdout.contains(token));
        assert_eq!(after_stdout.matches(&placeholder).count(), 30_000);
        assert!(!after_stdout.contains("[credential:[credential:"));
        let mut before_value = serde_json::to_value(&before).unwrap();
        before_value["stdout"] = Value::String(before_stdout);
        assert_eq!(serde_json::to_value(&after).unwrap(), before_value);
        let after_tail = restarted.logs(&job, Some(1), &supervisor).unwrap();
        let mut before_tail_value = serde_json::to_value(&before_tail).unwrap();
        before_tail_value["stdout"] = Value::String(before_tail_stdout);
        assert_eq!(
            serde_json::to_value(&after_tail).unwrap(),
            before_tail_value
        );
    }

    #[test]
    fn reading_an_oversized_log_file_keeps_only_its_head_and_tail() {
        let dir = TempDir::new("oversized-log");
        let jobs = manager(&dir);
        let job = jobs.new_id().unwrap();
        let place = dir.0.join("jobs").join(&job);
        fs::create_dir_all(&place).unwrap();
        let window = (log::HEAD_BYTES + log::TAIL_BYTES) as u64;
        let gap = 64 * 1024usize;
        let guard = window + gap as u64;
        let middle = 2 * gap;
        let mut bytes = vec![b'h'; log::HEAD_BYTES];
        bytes.extend(std::iter::repeat_n(b'm', middle));
        bytes.extend(std::iter::repeat_n(b't', log::TAIL_BYTES));
        assert!(bytes.len() as u64 > guard);
        fs::write(place.join("stdout.log"), &bytes).unwrap();
        fs::write(
            place.join("log-counts.json"),
            serde_json::json!({"stdout_dropped_bytes": 7, "stderr_dropped_bytes": 0}).to_string(),
        )
        .unwrap();

        let logs = jobs.logs_from_disk_with_guard(&job, None, guard);
        assert_eq!(logs.stdout_dropped_bytes, 7 + middle as u64);
        assert_eq!(logs.stdout.len(), window as usize);
        assert!(logs.stdout.bytes().all(|byte| byte == b'h' || byte == b't'));
        assert!(logs.stdout.starts_with("hhhh"));
        assert!(logs.stdout.ends_with("tttt"));
        assert_eq!(logs.stderr, "");
        assert_eq!(logs.stderr_dropped_bytes, 0);
    }

    #[test]
    fn log_read_guard_boundaries_keep_the_counts_semantics() {
        let dir = TempDir::new("log-guard-boundaries");
        let jobs = manager(&dir);
        let job = jobs.new_id().unwrap();
        let place = dir.0.join("jobs").join(&job);
        fs::create_dir_all(&place).unwrap();
        let window = (log::HEAD_BYTES + log::TAIL_BYTES) as u64;
        let guard = window + 64 * 1024;
        let counted = 41u64;
        fs::write(
            place.join("log-counts.json"),
            serde_json::json!({"stdout_dropped_bytes": counted, "stderr_dropped_bytes": 0})
                .to_string(),
        )
        .unwrap();
        let at_guard = vec![b'a'; guard as usize];
        fs::write(place.join("stdout.log"), &at_guard).unwrap();
        let exact = jobs.logs_from_disk_with_guard(&job, None, guard);
        assert_eq!(exact.stdout.len(), guard as usize);
        assert_eq!(exact.stdout.as_bytes(), at_guard.as_slice());
        assert_eq!(exact.stdout_dropped_bytes, counted);

        let mut over = at_guard;
        over.push(b'z');
        fs::write(place.join("stdout.log"), &over).unwrap();
        let plus_one = jobs.logs_from_disk_with_guard(&job, None, guard);
        assert_eq!(plus_one.stdout.len(), window as usize);
        assert_eq!(plus_one.stdout.as_bytes()[0], b'a');
        assert_eq!(*plus_one.stdout.as_bytes().last().unwrap(), b'z');
        assert_eq!(plus_one.stdout_dropped_bytes, counted + guard + 1 - window);

        fs::remove_file(place.join("log-counts.json")).unwrap();
        fs::write(place.join("stdout.log"), b"").unwrap();
        let empty = jobs.logs_from_disk_with_guard(&job, None, guard);
        assert_eq!(empty.stdout, "");
        assert_eq!(empty.stderr, "");
        assert_eq!(empty.stdout_dropped_bytes, 0);
        assert_eq!(empty.stderr_dropped_bytes, 0);
    }

    #[test]
    fn logs_from_disk_tolerates_bad_counts_and_truncated_invalid_utf8() {
        let dir = TempDir::new("bad-counts");
        let jobs = manager(&dir);
        let job = jobs.new_id().unwrap();
        let place = dir.0.join("jobs").join(&job);
        fs::create_dir_all(&place).unwrap();
        let broken = b"ok\n\xe2\x82";
        fs::write(place.join("stdout.log"), broken).unwrap();

        let missing = jobs.logs_from_disk(&job, None);
        assert_eq!(missing.stdout, String::from_utf8_lossy(broken));
        assert!(missing.stdout.contains('\u{fffd}'));
        assert_eq!(missing.stdout_dropped_bytes, 0);
        assert_eq!(missing.stderr, "");

        fs::write(place.join("log-counts.json"), b"{not json").unwrap();
        let corrupt = jobs.logs_from_disk(&job, None);
        assert_eq!(corrupt.stdout, missing.stdout);
        assert_eq!(corrupt.stdout_dropped_bytes, 0);
        assert_eq!(corrupt.stderr_dropped_bytes, 0);
    }

    #[test]
    fn a_guest_jobs_status_reports_the_log_paths_inside_the_guest() {
        let dir = TempDir::new("guest-status-paths");
        let jobs = manager(&dir);
        let supervisor = supervisor(&dir);
        let job = jobs.new_id().unwrap();
        let out = format!("/var/tmp/sysemble-jobs/{job}.out");
        let err = format!("/var/tmp/sysemble-jobs/{job}.err");
        let mut record = JobRecord::host(
            &job,
            "env.exec --detach",
            Some("dev".to_string()),
            "s",
            "succeeded",
            None,
        );
        record.guest = true;
        record.unit_out = Some(out.clone());
        record.unit_err = Some(err.clone());
        jobs.records().insert(job.clone(), record.clone());

        let status = jobs.status(&job, &supervisor).unwrap();
        assert_eq!(status.logs.stdout, out);
        assert_eq!(status.logs.stderr, err);

        record.unit_out = None;
        record.unit_err = None;
        jobs.records().insert(job.clone(), record);
        let status = jobs.status(&job, &supervisor).unwrap();
        assert_eq!(
            status.logs.stdout,
            format!("/var/tmp/sysemble-jobs/{job}.out")
        );
        assert_eq!(
            status.logs.stderr,
            format!("/var/tmp/sysemble-jobs/{job}.err")
        );
    }

    #[test]
    fn a_host_jobs_status_reports_the_files_the_job_wrote() {
        let dir = TempDir::new("host-status-paths");
        let jobs = manager(&dir);
        let supervisor = supervisor(&dir);
        let job = jobs
            .spawn_host_job_on(
                "check.run",
                None,
                "s",
                true,
                |context| {
                    context.progress("a host line")?;
                    judged()
                },
                same_thread,
            )
            .unwrap();
        let status = jobs.status(&job, &supervisor).unwrap();
        assert_eq!(
            status.logs.stdout,
            dir.0
                .join("jobs")
                .join(&job)
                .join("stdout.log")
                .display()
                .to_string()
        );
        assert_eq!(
            status.logs.stderr,
            dir.0
                .join("jobs")
                .join(&job)
                .join("stderr.log")
                .display()
                .to_string()
        );
        assert_eq!(
            fs::read_to_string(&status.logs.stdout).unwrap(),
            "a host line\n"
        );
        assert!(fs::metadata(&status.logs.stderr).unwrap().is_file());
    }

    #[test]
    fn a_job_record_write_failure_is_reported_once_and_does_not_change_the_job() {
        let dir = TempDir::new("record-write-failure");
        let jobs = manager(&dir);
        let supervisor = supervisor(&dir);
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let job = jobs
            .spawn_host_job_on(
                "check.run",
                None,
                "s",
                true,
                move |context| {
                    context.progress("before the record is blocked")?;
                    entered_tx.send(()).unwrap();
                    go_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                    context.progress("after the record is blocked")?;
                    Ok(Judged {
                        result: serde_json::json!({"kept": true}),
                        exit_code: 0,
                        stopped_on_request: false,
                    })
                },
                start_thread,
            )
            .unwrap();
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let job_dir = dir.0.join("jobs").join(&job);
        let record_path = job_dir.join("job.json");
        let assert_no_tmp = |place: &Path| {
            let Ok(entries) = fs::read_dir(place) else {
                return;
            };
            let names: Vec<String> = entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.contains(".tmp-"))
                .collect();
            assert!(names.is_empty(), "temporary files left: {names:?}");
        };
        fs::remove_file(&record_path).unwrap();
        fs::create_dir(&record_path).unwrap();
        go_tx.send(()).unwrap();
        eventually(
            || jobs.record_of(&job).is_some_and(|record| record.terminal()),
            "the job never became terminal",
        );
        eventually(
            || jobs.cancels.lock().unwrap().is_empty(),
            "the job thread did not finish",
        );
        let record = jobs.record_of(&job).unwrap();
        assert_eq!(record.state, "succeeded");
        assert_eq!(record.exit_code, Some(0));
        assert_eq!(record.result, Some(serde_json::json!({"kept": true})));
        assert!(record.error.is_none());
        assert!(record.log_error.is_none());
        let status = jobs.status(&job, &supervisor).unwrap();
        assert_eq!(status.state, JobState::Succeeded);
        let logs = jobs.logs(&job, None, &supervisor).unwrap();
        assert_eq!(
            logs.stdout,
            "before the record is blocked\nafter the record is blocked\n"
        );
        {
            let lines = jobs.write_error_lines.lock().unwrap();
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert!(
                lines[0].starts_with(&format!("sysemble-runtime: job {job}: cannot write ")),
                "{}",
                lines[0]
            );
            assert!(lines[0].contains("job.json"), "{}", lines[0]);
        }
        assert_no_tmp(&job_dir);

        // A repeated failure with the same reason does not print again.
        jobs.update(&job, |_| {});
        assert_eq!(jobs.write_error_lines.lock().unwrap().len(), 1);
        assert_no_tmp(&job_dir);

        // Restore the path: the next write succeeds and forgets the reason.
        fs::remove_dir(&record_path).unwrap();
        jobs.update(&job, |_| {});
        assert!(record_path.is_file());
        let on_disk: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        assert_eq!(on_disk["state"], "succeeded");
        assert_eq!(jobs.write_error_lines.lock().unwrap().len(), 1);

        // A success lets the same reason be reported again later.
        fs::remove_file(&record_path).unwrap();
        fs::create_dir(&record_path).unwrap();
        jobs.update(&job, |_| {});
        assert_eq!(jobs.write_error_lines.lock().unwrap().len(), 2);
        assert_no_tmp(&job_dir);

        // A different reason is reported even without an intervening success.
        fs::remove_dir(&record_path).unwrap();
        jobs.update(&job, |_| {});
        assert!(record_path.is_file());
        let aside = dir.0.join("jobs").join(format!("{job}.aside"));
        fs::rename(&job_dir, &aside).unwrap();
        fs::write(&job_dir, b"not a directory").unwrap();
        jobs.update(&job, |_| {});
        {
            let lines = jobs.write_error_lines.lock().unwrap();
            assert_eq!(lines.len(), 3, "{lines:?}");
            assert_ne!(lines[1], lines[2]);
        }
        assert_no_tmp(&dir.0.join("jobs"));
        assert_no_tmp(&aside);

        fs::remove_file(&job_dir).unwrap();
        fs::rename(&aside, &job_dir).unwrap();
        jobs.update(&job, |_| {});
        assert!(record_path.is_file());
        let on_disk: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        assert_eq!(on_disk["state"], "succeeded");
        assert_no_tmp(&job_dir);
    }
}
