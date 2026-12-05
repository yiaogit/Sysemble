//! The `target.*` methods (M2 contract L5; design 0008 §5.4).
//!
//! Before the driver is asked anything, the workspace is checked the way M1
//! checks it for a command: it has to exist (`SYSEMBLE_NOT_FOUND`), must not
//! be archived (`SYSEMBLE_PROTECTED`) and has to be ready (`SYSEMBLE_BUSY`).
//! One `target.*` call runs per workspace at a time; a second one is told to
//! retry rather than made to wait behind a start that can take many seconds.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use sysemble_api::{
    About, AccessChannel, ApiError, CopyDirection, ErrorCode, InputSink, TargetCheckpointResult,
    TargetCopyParams, TargetCopyResult, TargetDiffParams, TargetDiffResult, TargetDownParams,
    TargetDownResult, TargetExecParams, TargetExecResult, TargetFrameParams, TargetFrameResult,
    TargetInputParams, TargetInputResult, TargetQueryParams, TargetRestoreParams,
    TargetRestoreResult, TargetSerialParams, TargetSerialResult, TargetStatusResult,
    TargetUiResult, TargetUpParams, TargetUpResult, TargetWaitParams, TargetWaitResult,
};

use super::{checkpoint, Supervisor};
use crate::exec::{CapturedOutput, ExecError, ExecRequest, Executor, WorkspaceAccess};
use crate::nodes::repo::{open_root, read_small};
use crate::server::event::EventSink;
use crate::target::exchange::Exchange;
use crate::target::guest::{GuestDriver, ToolRunner, EXCHANGE_NAME, GUEST_EXCHANGE_DIR};
use crate::target::launch::in_workspace;
use crate::target::reach::{self, Outcome, Reach, Reaching};
use crate::target::recognize::{HelperRecognizer, Recognizer};
use crate::target::saves::Keeping;
use crate::target::screen::LastReading;
use crate::target::service::{Target, DEFINITION_MAX_BYTES};
use crate::target::store::TargetStore;
use crate::target::wait::{timed_out_without_scene, wait_loop, Condition, WaitEnd, WaitState};
use crate::target::{DriverError, Instance, TargetDriver};

/// What a failed call into the target was about, for a check to judge it by.
pub(super) fn about_of(outcome: &Outcome, reaching: Reaching<'_>) -> About {
    match outcome {
        Outcome::NoAccess(_) => About::NoAccess,
        // Of everything `Invalid` covers, a check can only meet one thing
        // once it is running: a file coming out that is larger than a copy
        // may move. (What goes in was looked at before the run began.)
        Outcome::Invalid(_) if matches!(reaching, Reaching::OutOf { .. }) => About::FileTooLarge,
        Outcome::ReadRefused(_) | Outcome::WriteRefused(_) => About::TargetFile,
        Outcome::SourceMissing(_) | Outcome::DestinationMissing(_) => About::WorkspaceFile,
        _ => About::Other,
    }
}

/// How long a `target.*` call waits for another one in the same workspace to
/// finish before it answers "busy". A wait holds the workspace for one short
/// round at a time, so whoever comes in between is served within moments.
const TARGET_CALL_WAIT: Duration = Duration::from_secs(5);

/// The time limit of `target.exec` and `target.copy` when none is given
/// (contract L5).
const REACH_TIMEOUT_S: u64 = 60;

/// Runs the delivered tool in a workspace through the executor.
struct ExecutorRunner {
    executor: Arc<dyn Executor>,
    access: WorkspaceAccess,
    /// The tool on the host, for putting it back (see `run`).
    tool: std::path::PathBuf,
}

/// The command line that runs `sysemble-guest target <args…>` in a workspace.
///
/// As root, like every other use of the delivered tool: it is installed for
/// root only (`exec::ssh::guest_tool_install_script`), and the workspace's
/// own user must not be able to disturb a target's state directory by
/// accident. `-n`: never wait for a password that nobody will type. (Found
/// on the first run in a real workspace: started as the workspace's user,
/// the tool could not even be executed.)
fn tool_argv(args: &[String]) -> Vec<String> {
    let mut argv = vec![
        "sudo".to_string(),
        "-n".to_string(),
        checkpoint::GUEST_TOOL.to_string(),
        "target".to_string(),
    ];
    argv.extend_from_slice(args);
    argv
}

/// The command line that asks whether the tool is in the workspace at all.
/// It prints one word, so that an answer can be told from no answer.
fn tool_presence_argv() -> Vec<String> {
    vec![
        "sudo".to_string(),
        "-n".to_string(),
        "sh".to_string(),
        "-c".to_string(),
        format!(
            "test -e {tool} && echo present || echo absent",
            tool = checkpoint::GUEST_TOOL
        ),
    ]
}

/// How long the question "is the tool there" may take.
const TOOL_PRESENCE_TIMEOUT: Duration = Duration::from_secs(10);

/// Run the tool once; put it back and run it once more only when it is
/// known not to have been there.
///
/// The tool always prints a line. Nothing at all, and a failure, has two
/// very different causes. The tool was not there — it lives on a memory file
/// system and is gone if the machine was restarted underneath without the
/// runtime noticing; then nothing was done, and running the command again
/// repeats nothing. Or the tool was started and ended without a word —
/// killed, out of memory — after doing part of its work; running `up`,
/// `keys` or `serial-write` again then would start, press or send twice. The
/// exit code cannot tell the two apart (the command that raises the tool to
/// root reports a missing program with a plain failure). So the workspace is
/// asked: only the answer "absent" allows a second run. Any other answer, or
/// none, and the first result stands and is reported as it is.
fn run_tool(
    capture: &dyn Fn(&ExecRequest) -> Result<CapturedOutput, ExecError>,
    put_back: &dyn Fn() -> Result<bool, ExecError>,
    args: &[String],
    timeout: Duration,
) -> Result<CapturedOutput, ExecError> {
    let request = ExecRequest {
        argv: tool_argv(args),
        env: BTreeMap::new(),
        timeout: Some(timeout),
    };
    let answer = capture(&request)?;
    if answer.exit_code == 0 || !answer.stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok(answer);
    }
    let presence = capture(&ExecRequest {
        argv: tool_presence_argv(),
        env: BTreeMap::new(),
        timeout: Some(TOOL_PRESENCE_TIMEOUT),
    });
    let absent = matches!(
        &presence,
        Ok(found) if found.exit_code == 0
            && String::from_utf8_lossy(&found.stdout).trim() == "absent"
    );
    if absent && put_back().is_ok() {
        return capture(&request);
    }
    Ok(answer)
}

impl ToolRunner for ExecutorRunner {
    fn run(&self, args: &[String], timeout: Duration) -> Result<CapturedOutput, ExecError> {
        run_tool(
            &|request| self.executor.capture(&self.access, request),
            &|| {
                self.executor
                    .deliver_tool(&self.access, &self.tool, checkpoint::GUEST_TOOL)
            },
            args,
            timeout,
        )
    }
}

/// Put `name` among the workspaces with a call in progress, waiting up to
/// `patience` for a call that is in progress there to end. `false`: it did
/// not end in time, and nothing was claimed.
fn claim_within(
    calls: &std::sync::Mutex<std::collections::BTreeSet<String>>,
    name: &str,
    patience: Duration,
) -> bool {
    let started = std::time::Instant::now();
    loop {
        let claimed = calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(name.to_string());
        if claimed {
            return true;
        }
        if started.elapsed() >= patience {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Marks a workspace as having a `target.*` call in progress.
struct TargetCall<'a> {
    supervisor: &'a Supervisor,
    name: String,
}

impl Drop for TargetCall<'_> {
    fn drop(&mut self) {
        self.supervisor
            .target_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.name);
    }
}

impl Supervisor {
    pub(super) fn targets_root(&self) -> std::path::PathBuf {
        self.config.home.join("targets")
    }

    /// Drop what the host knows about the target of `name`. Called whenever
    /// the workspace's machine goes away or its disk is replaced: the target
    /// ran inside it and is gone with it. A state directory the disk may
    /// still carry is cleared by the driver the next time one is created.
    pub(crate) fn forget_target(&self, name: &str) {
        let _ = TargetStore::new(&self.targets_root(), name).remove();
        // The machine is going away or coming back: the tool has to be
        // looked at again before it is next used.
        self.target_tool_ready
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(name);
        self.target_readings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(name);
    }

    fn begin_target_call(&self, name: &str) -> Result<TargetCall<'_>, ApiError> {
        if claim_within(&self.target_calls, name, TARGET_CALL_WAIT) {
            Ok(TargetCall {
                supervisor: self,
                name: name.to_string(),
            })
        } else {
            Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("another target operation is in progress in workspace `{name}`"),
            )
            .with_next("retry in a moment"))
        }
    }

    /// What reads text off frames on this host: the helper's `recognize`,
    /// where there is a helper.
    pub(super) fn recognizer(&self) -> Arc<dyn Recognizer> {
        if let Some(recognizer) = &self.config.recognizer {
            return Arc::clone(recognizer);
        }
        let helper = &self.config.helper_program;
        Arc::new(HelperRecognizer::new(
            (cfg!(target_os = "macos") && helper.is_file()).then(|| helper.clone()),
        ))
    }

    /// The remembered reading of the last frame of the target of `name`.
    pub(super) fn reading_of(&self, name: &str) -> Arc<LastReading> {
        Arc::clone(
            self.target_readings
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .entry(name.to_string())
                .or_default(),
        )
    }

    /// The driver for a target in the machine behind `access`, with the
    /// delivered tool checked first. For a machine that is not a workspace
    /// (a sealed verifier): nothing is remembered about it.
    pub(super) fn driver_in(
        &self,
        access: &WorkspaceAccess,
    ) -> Result<Arc<dyn TargetDriver>, ApiError> {
        if let Some(driver) = &self.config.target_driver {
            return Ok(Arc::clone(driver));
        }
        self.ensure_guest_tool(access)?;
        self.driver_on(access)
    }

    fn target_driver(
        &self,
        name: &str,
        access: &WorkspaceAccess,
    ) -> Result<Arc<dyn TargetDriver>, ApiError> {
        if let Some(driver) = &self.config.target_driver {
            return Ok(Arc::clone(driver));
        }
        let ready = self
            .target_tool_ready
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(name);
        if !ready {
            self.ensure_guest_tool(access)?;
            self.target_tool_ready
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(name.to_string());
        }
        self.driver_on(access)
    }

    /// The driver itself: the delivered tool run through the executor, and
    /// the exchange directory inside the machine's control directory.
    fn driver_on(&self, access: &WorkspaceAccess) -> Result<Arc<dyn TargetDriver>, ApiError> {
        let control = access.control_dir.as_path();
        let opened = match (
            control.parent(),
            control.file_name().and_then(|name| name.to_str()),
        ) {
            (Some(root), Some(shared)) => {
                Exchange::open(root, shared, EXCHANGE_NAME, GUEST_EXCHANGE_DIR)
            }
            _ => Err(crate::target::DriverError::malformed(
                "the workspace has no control directory",
            )),
        };
        let exchange = opened.map_err(|error| ApiError::internal(error.message))?;
        Ok(Arc::new(GuestDriver::new(
            Box::new(ExecutorRunner {
                executor: Arc::clone(&self.config.executor),
                access: access.clone(),
                tool: self.guest_tool()?,
            }),
            exchange,
        )))
    }

    /// The text of the definition file `relative` (a path under the
    /// workspace's `/work`), read from the shared directory on the host.
    /// That directory is writable from inside the workspace, so the file is
    /// read like the files under `.git` are: no symbolic link is followed on
    /// the way, only a regular file with one name is read, and never more
    /// than a definition can be.
    pub(super) fn read_definition(
        &self,
        repo_host: &str,
        relative: &str,
    ) -> Result<Vec<u8>, ApiError> {
        let unreadable = || {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!(
                    "`{relative}` cannot be read from the workspace's shared directory: it is missing, is (or lies behind) a symbolic link, is not a regular file with a single name, or is larger than {DEFINITION_MAX_BYTES} bytes"
                ),
            )
        };
        if repo_host.is_empty() {
            return Err(ApiError::invalid(
                "this workspace shares no directory, so there is nowhere to read a definition from",
            ));
        }
        let components: Vec<&str> = relative.split('/').collect();
        if components
            .iter()
            .any(|part| part.is_empty() || *part == "." || *part == "..")
        {
            return Err(ApiError::invalid(format!(
                "`{relative}` is not a plain path under /work"
            )));
        }
        let root = open_root(Path::new(repo_host)).ok_or_else(unreadable)?;
        read_small(&root, &components, DEFINITION_MAX_BYTES).ok_or_else(unreadable)
    }

    /// Run `action` on the target of the workspace `env` names.
    pub(super) fn with_target<T>(
        &self,
        env: Option<&str>,
        session: &str,
        kind: &str,
        action: impl FnOnce(&Target<'_>, &super::WorkspaceRecord) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let name = self.resolve_for_operation(env, session)?;
        let (record, access) = self.ready_access(&name)?;
        // Keeps the workspace from being stopped or replaced underneath.
        let _reservation = self.reserve_shared(&name, kind)?;
        let _call = self.begin_target_call(&name)?;
        let driver = self.target_driver(&name, &access)?;
        let target = Target {
            name: &name,
            store: TargetStore::new(&self.targets_root(), &name),
            driver: driver.as_ref(),
        };
        action(&target, &record)
    }

    pub fn target_up(
        &self,
        params: &TargetUpParams,
        session: &str,
    ) -> Result<TargetUpResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.up",
            |target, record| match &params.file {
                Some(file) => {
                    let text = self.read_definition(&record.repo.host, file)?;
                    target.up_new(&text, record.memory_mb, &in_workspace)
                }
                None => target.up_again(),
            },
        )
    }

    pub fn target_status(
        &self,
        params: &TargetQueryParams,
        session: &str,
    ) -> Result<TargetStatusResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.status",
            |target, _| target.status(),
        )
    }

    pub fn target_down(
        &self,
        params: &TargetDownParams,
        session: &str,
    ) -> Result<TargetDownResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.down",
            |target, _| target.down(params.keep),
        )
    }

    pub fn target_serial(
        &self,
        params: &TargetSerialParams,
        session: &str,
    ) -> Result<TargetSerialResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.serial",
            |target, _| target.serial(params.since, params.tail),
        )
    }

    pub fn target_ui(
        &self,
        params: &TargetQueryParams,
        session: &str,
    ) -> Result<TargetUiResult, ApiError> {
        let recognizer = self.recognizer();
        self.with_target(params.env.as_deref(), session, "target.ui", |target, _| {
            target.ui(recognizer.as_ref(), &self.reading_of(target.name))
        })
    }

    pub fn target_frame(
        &self,
        params: &TargetFrameParams,
        session: &str,
    ) -> Result<TargetFrameResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.frame",
            |target, _| target.frame(params.region.as_deref(), params.scale),
        )
    }

    /// `target.input`. Typing a long text takes minutes; the workspace is
    /// held for all of it, and nothing more is sent once the caller is gone.
    pub fn target_input(
        &self,
        params: &TargetInputParams,
        session: &str,
        events: &EventSink,
    ) -> Result<TargetInputResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.input",
            |target, _| {
                target.input(
                    params.text.as_deref(),
                    &params.keys,
                    params.to.unwrap_or(InputSink::Keyboard),
                    &|| !events.is_closed(),
                )
            },
        )
    }

    /// A call into the target (design 0011 §1.5). The workspace stays
    /// reserved from start to end, so it cannot be stopped or replaced
    /// underneath. The one-target-call-at-a-time lock is held only while the
    /// call is prepared, and again briefly to word a failure: the driver call
    /// in between lasts as long as the command does, and status, the screen
    /// and other commands have to be served meanwhile.
    fn reach_target<T>(
        &self,
        env: Option<&str>,
        session: &str,
        kind: &str,
        reaching: Reaching<'_>,
        run: impl FnOnce(&Target<'_>, &Reach) -> Result<T, Outcome>,
    ) -> Result<T, ApiError> {
        self.reach_target_told(env, session, kind, reaching, run)
            .map_err(|(error, _)| error)
    }

    /// [`reach_target`](Self::reach_target), with what a failure was about:
    /// the same error code stands for different things, and a check gives
    /// them different results (contract L9, amendment 9). Only here is it
    /// still known which it was.
    pub(super) fn reach_target_told<T>(
        &self,
        env: Option<&str>,
        session: &str,
        kind: &str,
        reaching: Reaching<'_>,
        run: impl FnOnce(&Target<'_>, &Reach) -> Result<T, Outcome>,
    ) -> Result<T, (ApiError, About)> {
        let plain = |error: ApiError| (error, About::Other);
        let name = self.resolve_for_operation(env, session).map_err(plain)?;
        let (_record, access) = self.ready_access(&name).map_err(plain)?;
        let _reservation = self.reserve_shared(&name, kind).map_err(plain)?;
        let (driver, reach) = {
            let _call = self.begin_target_call(&name).map_err(plain)?;
            let driver = self.target_driver(&name, &access).map_err(plain)?;
            let target = Target {
                name: &name,
                store: TargetStore::new(&self.targets_root(), &name),
                driver: driver.as_ref(),
            };
            let reach = target.reach_prepare().map_err(|outcome| {
                let about = about_of(&outcome, reaching);
                (target.reach_error(outcome, reaching), about)
            })?;
            (driver, reach)
        };
        let target = Target {
            name: &name,
            store: TargetStore::new(&self.targets_root(), &name),
            driver: driver.as_ref(),
        };
        run(&target, &reach).map_err(|outcome| {
            // Nothing held the target still while the driver was at work, so
            // what a failure means is settled by looking at it again; that
            // writes its record and needs the lock. If the lock cannot be
            // had, the failure is reported as the tool gave it rather than
            // replaced by "busy".
            let outcome = match self.begin_target_call(&name) {
                Ok(_call) => target.reach_settle(&reach, outcome),
                Err(_) => outcome,
            };
            let about = about_of(&outcome, reaching);
            (target.reach_error(outcome, reaching), about)
        })
    }

    /// `target.exec`. A command that returns non-zero is not an error: the
    /// result carries its exit code.
    pub fn target_exec(
        &self,
        params: &TargetExecParams,
        session: &str,
    ) -> Result<TargetExecResult, ApiError> {
        let timeout = Duration::from_secs(params.timeout_s.unwrap_or(REACH_TIMEOUT_S));
        let reaching = Reaching::Exec { timeout };
        let command = match reach::command_line(&params.argv) {
            Ok(command) => command,
            Err(Outcome::Invalid(message)) => return Err(ApiError::invalid(message)),
            Err(other) => return Err(ApiError::internal(format!("{other:?}"))),
        };
        let report = self.reach_target(
            params.env.as_deref(),
            session,
            "target.exec",
            reaching,
            |target, reach| target.reach_exec(reach, &command, timeout),
        )?;
        Ok(TargetExecResult {
            exit_code: report.exit_code,
            stdout: String::from_utf8_lossy(&report.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&report.stderr).into_owned(),
            stdout_dropped_bytes: report.stdout_dropped,
            stderr_dropped_bytes: report.stderr_dropped,
            duration_ms: report.duration_ms,
            channel: AccessChannel::Ssh,
        })
    }

    /// `target.copy`. The workspace's side of the copy is read or written
    /// inside the workspace; the host hands over two paths and gets back a
    /// length and a digest.
    pub fn target_copy(
        &self,
        params: &TargetCopyParams,
        session: &str,
    ) -> Result<TargetCopyResult, ApiError> {
        let timeout = Duration::from_secs(params.timeout_s.unwrap_or(REACH_TIMEOUT_S));
        let invalid = |outcome: Outcome| match outcome {
            Outcome::Invalid(message) => ApiError::invalid(message),
            other => ApiError::internal(format!("{other:?}")),
        };
        let moved = match params.direction().map_err(ApiError::invalid)? {
            CopyDirection::Into { to, src } => {
                reach::target_path("to", to).map_err(invalid)?;
                let work = reach::work_path("src", src).map_err(invalid)?;
                self.reach_target(
                    params.env.as_deref(),
                    session,
                    "target.copy",
                    Reaching::Into { src, to, timeout },
                    |target, reach| target.reach_put(reach, &work, to, timeout),
                )?
            }
            CopyDirection::OutOf { from, dst } => {
                reach::target_path("from", from).map_err(invalid)?;
                let work = reach::work_path("dst", dst).map_err(invalid)?;
                self.reach_target(
                    params.env.as_deref(),
                    session,
                    "target.copy",
                    Reaching::OutOf { from, dst, timeout },
                    |target, reach| target.reach_get(reach, from, &work, timeout),
                )?
            }
        };
        Ok(TargetCopyResult {
            bytes: moved.bytes,
            sha256: moved.sha256,
        })
    }

    /// The target's driver and which target is meant, found with the
    /// one-target-call-at-a-time lock held and handed back without it
    /// (design 0012 §3.2). `prepare` decides what "which target" takes.
    fn kept_target(
        &self,
        name: &str,
        prepare: impl FnOnce(&Target<'_>) -> Result<Instance, ApiError>,
    ) -> Result<(Arc<dyn TargetDriver>, Instance), ApiError> {
        let (_record, access) = self.ready_access(name)?;
        let _call = self.begin_target_call(name)?;
        let driver = self.target_driver(name, &access)?;
        let instance = prepare(&Target {
            name,
            store: TargetStore::new(&self.targets_root(), name),
            driver: driver.as_ref(),
        })?;
        Ok((driver, instance))
    }

    /// Word a failed driver call of the save-point family. The target is
    /// looked at again for that — which needs the lock; when it cannot be
    /// had, the failure is reported as the tool gave it rather than replaced
    /// by "busy".
    fn kept_failure(
        &self,
        name: &str,
        driver: &dyn TargetDriver,
        instance: &Instance,
        keeping: Keeping<'_>,
        error: DriverError,
    ) -> ApiError {
        let target = Target {
            name,
            store: TargetStore::new(&self.targets_root(), name),
            driver,
        };
        let call = self.begin_target_call(name).ok();
        target.saves_error(error, instance, keeping, call.is_some())
    }

    /// `target.checkpoint` and `target.restore` (design 0012 §3.2). The
    /// workspace stays reserved from start to end; the driver call — a copy
    /// of the target's disks — runs without the target-call lock, so status
    /// and the serial log are served meanwhile.
    fn keep_target<T>(
        &self,
        env: Option<&str>,
        session: &str,
        kind: &str,
        keeping: Keeping<'_>,
        run: impl FnOnce(&Target<'_>, &Instance) -> Result<T, DriverError>,
    ) -> Result<T, ApiError> {
        let name = self.resolve_for_operation(env, session)?;
        let _reservation = self.reserve_shared(&name, kind)?;
        let (driver, instance) = self.kept_target(&name, |target| target.saves_prepare())?;
        let target = Target {
            name: &name,
            store: TargetStore::new(&self.targets_root(), &name),
            driver: driver.as_ref(),
        };
        run(&target, &instance)
            .map_err(|error| self.kept_failure(&name, driver.as_ref(), &instance, keeping, error))
    }

    /// `target.checkpoint`.
    pub fn target_checkpoint(
        &self,
        params: &TargetQueryParams,
        session: &str,
    ) -> Result<TargetCheckpointResult, ApiError> {
        self.keep_target(
            params.env.as_deref(),
            session,
            "target.checkpoint",
            Keeping::Checkpoint,
            |target, instance| target.checkpoint(instance),
        )
    }

    /// `target.restore`.
    pub fn target_restore(
        &self,
        params: &TargetRestoreParams,
        session: &str,
    ) -> Result<TargetRestoreResult, ApiError> {
        let id = params.checkpoint.as_str();
        self.keep_target(
            params.env.as_deref(),
            session,
            "target.restore",
            Keeping::Restore { id },
            |target, instance| target.restore(instance, id),
        )
    }

    /// `target.diff` (design 0012 §3.3): answers at once what can be seen at
    /// once — no target, a running target, a save point that is not there —
    /// and hands the comparison to a job.
    pub fn target_diff(
        self: &Arc<Self>,
        params: &TargetDiffParams,
        session: &str,
    ) -> Result<TargetDiffResult, ApiError> {
        if params.to.as_deref() == Some(params.from.as_str()) {
            return Err(ApiError::invalid(format!(
                "`from` and `to` are the same save point (`{}`); leave `to` out to compare with the disks as they are now",
                params.from
            )));
        }
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        {
            let _reservation = self.reserve_shared(&name, "target.diff")?;
            let (from, to) = (params.from.as_str(), params.to.as_deref());
            self.kept_target(&name, |target| target.diff_check(from, to))?;
        }
        let supervisor = Arc::clone(self);
        let (env, from, to) = (name.clone(), params.from.clone(), params.to.clone());
        let job = self
            .jobs
            .spawn_host("target.diff", Some(name), session, move |job| {
                supervisor.run_target_diff(&env, &from, to.as_deref(), &job)
            })?;
        Ok(TargetDiffResult { job })
    }

    /// The job behind `target.diff`. What was checked when the job was made
    /// is checked again by the tool: the target may have been started, or
    /// taken down, since.
    fn run_target_diff(
        &self,
        name: &str,
        from: &str,
        to: Option<&str>,
        job: &crate::jobs::HostJobContext,
    ) -> Result<serde_json::Value, ApiError> {
        let cancelled =
            || ApiError::new(ErrorCode::SysembleCancelled, "the diff job was cancelled");
        if job.cancelled() {
            return Err(cancelled());
        }
        let started = std::time::Instant::now();
        let _reservation = self.reserve_shared(name, "target.diff")?;
        let (driver, instance) = self.kept_target(name, |target| target.saves_prepare())?;
        job.progress("comparing")?;
        let target = Target {
            name,
            store: TargetStore::new(&self.targets_root(), name),
            driver: driver.as_ref(),
        };
        let keeping = Keeping::Diff { from, to };
        let mut report = target
            .diff(&instance, from, to)
            .map_err(|error| self.kept_failure(name, driver.as_ref(), &instance, keeping, error))?;
        // The tool's call cannot be interrupted from here; a cancellation
        // that came meanwhile takes effect now (design 0012 §3.3).
        if job.cancelled() {
            return Err(cancelled());
        }
        if let Some(timings) = report
            .get_mut("timings_ms")
            .and_then(serde_json::Value::as_object_mut)
        {
            timings.insert(
                "host_total".to_string(),
                serde_json::json!(started.elapsed().as_millis() as u64),
            );
        }
        Ok(report)
    }

    /// `target.wait`. The workspace is held for one round at a time, not for
    /// the whole wait: other `target.*` calls are served in between.
    pub fn target_wait(
        &self,
        params: &TargetWaitParams,
        session: &str,
        events: &EventSink,
    ) -> Result<TargetWaitResult, ApiError> {
        let condition = Condition::from_params(
            params.serial.as_deref(),
            params.text.as_deref(),
            params.stage,
        )?;
        let recognizer = self.recognizer();
        let env = params.env.as_deref();
        let unless_told = self.with_target(env, session, "target.wait", |target, _| {
            target.wait_begin(&condition)
        })?;
        let limit = params.timeout_s.map_or(unless_told, Duration::from_secs);
        let state = std::cell::RefCell::new(WaitState::default());
        let started = std::time::Instant::now();
        wait_loop(
            condition.interval(),
            limit,
            &mut || {
                self.with_target(env, session, "target.wait", |target, _| {
                    target.wait_round(
                        &condition,
                        recognizer.as_ref(),
                        &self.reading_of(target.name),
                        &mut state.borrow_mut(),
                    )
                })
            },
            &mut |waited| {
                self.with_target(env, session, "target.wait", |target, _| {
                    Ok(target.wait_timed_out(
                        &condition,
                        waited,
                        recognizer.as_ref(),
                        &self.reading_of(target.name),
                        &mut state.borrow_mut(),
                    ))
                })
                // The time is up whether or not the scene can be had.
                .unwrap_or_else(|error| timed_out_without_scene(&condition, waited, &error))
            },
            &|| !events.is_closed(),
            &|| started.elapsed(),
            &std::thread::sleep,
        )
        .map_err(|end| match end {
            WaitEnd::Failed(error) => error,
            WaitEnd::CallerGone => ApiError::internal("client disconnected"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_is_run_as_root_without_ever_asking_for_a_password() {
        let argv = tool_argv(&[
            "status".to_string(),
            "--state-dir".to_string(),
            "/d".to_string(),
        ]);
        assert_eq!(
            argv,
            [
                "sudo",
                "-n",
                "/run/sysemble-tools/sysemble-guest",
                "target",
                "status",
                "--state-dir",
                "/d"
            ]
        );
    }

    /// What the workspace is scripted to say, and what was asked of it.
    struct Scripted {
        answers: std::cell::RefCell<Vec<Result<CapturedOutput, ExecError>>>,
        asked: std::cell::RefCell<Vec<Vec<String>>>,
        put_back: std::cell::Cell<usize>,
        put_back_fails: bool,
    }

    impl Scripted {
        fn new(answers: Vec<Result<CapturedOutput, ExecError>>) -> Self {
            Scripted {
                answers: std::cell::RefCell::new(answers),
                asked: std::cell::RefCell::new(Vec::new()),
                put_back: std::cell::Cell::new(0),
                put_back_fails: false,
            }
        }

        fn run(&self, command: &str) -> Result<CapturedOutput, ExecError> {
            run_tool(
                &|request| {
                    self.asked.borrow_mut().push(request.argv.clone());
                    self.answers.borrow_mut().remove(0)
                },
                &|| {
                    self.put_back.set(self.put_back.get() + 1);
                    if self.put_back_fails {
                        Err(ExecError::Failed("cannot install".to_string()))
                    } else {
                        Ok(true)
                    }
                },
                &[
                    command.to_string(),
                    "--state-dir".to_string(),
                    "/d".to_string(),
                ],
                Duration::from_secs(5),
            )
        }

        fn tool_runs(&self) -> usize {
            self.asked
                .borrow()
                .iter()
                .filter(|argv| argv.get(2).map(String::as_str) == Some(checkpoint::GUEST_TOOL))
                .count()
        }
    }

    fn said(exit_code: i32, stdout: &str) -> Result<CapturedOutput, ExecError> {
        Ok(CapturedOutput {
            exit_code,
            stdout: stdout.as_bytes().to_vec(),
        })
    }

    /// Every command that must not be done twice, and one that may.
    const COMMANDS: [&str; 5] = ["up", "keys", "serial-write", "down", "status"];

    #[test]
    fn a_tool_that_was_started_and_ended_without_a_word_is_never_run_again() {
        // Killed (137), out of memory, crashed (139), or a plain failure: the
        // tool is there, so it may have done part of the work.
        for command in COMMANDS {
            for exit_code in [1, 137, 139, 143] {
                let scripted = Scripted::new(vec![said(exit_code, ""), said(0, "present\n")]);
                let answer = scripted.run(command).expect("the first result stands");
                assert_eq!(answer.exit_code, exit_code, "{command}");
                assert!(answer.stdout.is_empty(), "{command}");
                assert_eq!(scripted.tool_runs(), 1, "{command} was run again");
                assert_eq!(scripted.put_back.get(), 0, "{command}");
                assert_eq!(scripted.asked.borrow()[1], tool_presence_argv());
            }
        }
    }

    #[test]
    fn a_tool_that_is_not_there_is_put_back_and_run_once_more() {
        for command in COMMANDS {
            let scripted = Scripted::new(vec![
                said(1, ""),
                said(0, "absent\n"),
                said(0, "{\"ok\":true}\n"),
            ]);
            let answer = scripted.run(command).expect("second run");
            assert_eq!(answer.exit_code, 0, "{command}");
            assert_eq!(scripted.tool_runs(), 2, "{command}");
            assert_eq!(scripted.put_back.get(), 1, "{command}");
            let asked = scripted.asked.borrow();
            assert_eq!(asked[0], asked[2], "the same command line both times");
        }
    }

    #[test]
    fn without_a_clear_answer_that_the_tool_is_absent_nothing_is_run_again() {
        // The question itself fails, cannot be asked, or answers something
        // else: not knowing is not a licence to repeat.
        let unclear: Vec<Result<CapturedOutput, ExecError>> = vec![
            said(1, ""),
            said(1, "absent\n"),
            said(0, ""),
            said(0, "absent present\n"),
            said(0, "sudo: a password is required\n"),
            Err(ExecError::Failed("connection lost".to_string())),
        ];
        for presence in unclear {
            let scripted = Scripted::new(vec![said(127, " \n"), presence]);
            let answer = scripted.run("up").expect("the first result stands");
            assert_eq!(answer.exit_code, 127);
            assert_eq!(scripted.tool_runs(), 1);
            assert_eq!(scripted.put_back.get(), 0);
        }
    }

    #[test]
    fn a_tool_that_answers_is_asked_once_and_nothing_else_is_asked() {
        // A failure the tool reports in its own words is an answer.
        for (exit_code, stdout) in [(0, "{\"ok\":true}\n"), (1, "{\"error\":{}}\n")] {
            let scripted = Scripted::new(vec![said(exit_code, stdout)]);
            let answer = scripted.run("keys").expect("answer");
            assert_eq!(answer.stdout, stdout.as_bytes());
            assert_eq!(scripted.asked.borrow().len(), 1);
            assert_eq!(scripted.put_back.get(), 0);
        }
    }

    #[test]
    fn a_tool_that_cannot_be_put_back_leaves_the_first_result() {
        let mut scripted = Scripted::new(vec![said(1, ""), said(0, "absent\n")]);
        scripted.put_back_fails = true;
        let answer = scripted.run("up").expect("the first result stands");
        assert_eq!(answer.exit_code, 1);
        assert_eq!(scripted.tool_runs(), 1);
        assert_eq!(scripted.put_back.get(), 1);
    }

    #[test]
    fn a_first_call_that_cannot_be_made_is_an_error_and_nothing_follows() {
        let scripted = Scripted::new(vec![Err(ExecError::Failed("unreachable".to_string()))]);
        assert!(scripted.run("up").is_err());
        assert_eq!(scripted.asked.borrow().len(), 1);
        assert_eq!(scripted.put_back.get(), 0);
    }

    #[test]
    fn a_call_waits_for_the_one_before_it_and_gives_up_after_a_while() {
        use std::collections::BTreeSet;
        use std::sync::Mutex;
        let calls = Arc::new(Mutex::new(BTreeSet::new()));
        assert!(claim_within(&calls, "dev", Duration::ZERO));
        // Another workspace is not held up.
        assert!(claim_within(&calls, "other", Duration::ZERO));
        // The same one is: not at once, and not after a while either.
        let started = std::time::Instant::now();
        assert!(!claim_within(&calls, "dev", Duration::ZERO));
        assert!(!claim_within(&calls, "dev", Duration::from_millis(150)));
        assert!(started.elapsed() >= Duration::from_millis(150));
        assert_eq!(calls.lock().unwrap().len(), 2, "a failed claim left a mark");
        // Released in time, the waiting call gets its turn.
        let release = {
            let calls = Arc::clone(&calls);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                calls.lock().unwrap().remove("dev");
            })
        };
        let started = std::time::Instant::now();
        assert!(claim_within(&calls, "dev", Duration::from_secs(5)));
        assert!(started.elapsed() < Duration::from_secs(2));
        release.join().unwrap();
    }
}
