//! A bench made of a real target, wherever that target is (design 0014
//! §1.3).
//!
//! The target of a self-test runs in a workspace; the target of a sealed
//! verdict runs in a machine no agent can enter. What is done to it is the
//! same in both — the function behind the `target.*` method of that name —
//! and is written once, here, as [`SiteBench`]. What differs is how one gets
//! hold of the target for a call, and that is a [`Site`]: one for a
//! workspace, one for a verifier.

use std::sync::Arc;
use std::time::Duration;

use sysemble_api::{
    About, ApiError, AuditStep, ErrorCode, InputSink, Outcome, OutsideProbeRecord, SbomVia,
    TargetCopyResult, TargetExecResult, TargetStatusResult, TargetUiResult, TargetWaitResult,
};

use super::bench::{not_here, Asked, Bench, Refusal, Stopped};
use crate::audit::Look;
use crate::target::change::{ClockChange, LinkChange};
use crate::target::driver::{ExecReport, Moved};
use crate::target::launch::in_workspace;
use crate::target::launch::{clock_offset_ms, now_ms};
use crate::target::outside::Question;
use crate::target::reach::{self, Reach, Reaching};
use crate::target::recognize::Recognizer;
use crate::target::screen::LastReading;
use crate::target::service::Target;
use crate::target::service::{parse_definition, Placement};
use crate::target::store::{MadeBy, TargetStore};
use crate::target::wait::{timed_out_without_scene, wait_loop, Condition, WaitEnd, WaitState};

/// Where the target of a bench is, and what is kept of a run there.
pub trait Site {
    /// Do one thing with the target. Whatever must hold still for the call
    /// (a workspace that must not be stopped underneath, say) is held for
    /// its length. `action` is also given the memory, in MiB, of the machine
    /// the emulator runs in.
    fn with<T>(
        &self,
        action: impl FnOnce(&Target<'_>, u64) -> Result<T, ApiError>,
    ) -> Result<T, ApiError>;

    /// Go into the target: log in the way its definition says, then `run`.
    /// A failure comes back with what it was about.
    fn reach<T>(
        &self,
        reaching: Reaching<'_>,
        run: impl FnOnce(&Target<'_>, &Reach) -> Result<T, reach::Outcome>,
    ) -> Result<T, (ApiError, About)>;

    /// What reads text off a picture of the screen.
    fn recognizer(&self) -> Arc<dyn Recognizer>;
    /// The remembered reading of the last frame.
    fn reading(&self) -> Arc<LastReading>;
    /// The host's record of the target.
    fn store(&self) -> TargetStore;
    /// Where, in the machine the emulator runs in, the file a `copy … from`
    /// brings out as `dst` is written.
    fn out_path(&self, dst: &str) -> Result<String, reach::Outcome>;

    /// Create the target from `text` and start it, its clock moved by
    /// `clocks` first (0013 §10.3). A target alone in its machine, with no
    /// networks, unless the site knows better (a workspace's targets and
    /// networks; a verifier's networks).
    fn start(
        &self,
        target: &Target<'_>,
        hosting_memory_mb: u64,
        text: &[u8],
        clocks: Vec<ClockChange>,
    ) -> Result<(), ApiError> {
        let mut placement = Placement::alone(hosting_memory_mb, &in_workspace);
        placement.clocks = clocks;
        target
            .up_placed(text, &placement, MadeBy::Check)
            .map(|_| ())
    }

    /// Start the stopped target again, on its own disks (a `boot` after a
    /// power cut). As for [`start`](Self::start): a target alone in its
    /// machine, with no networks, unless the site knows better — a site with
    /// named networks must give them, or a target on one cannot come back
    /// (its networks are made again first, contract N5).
    fn start_again(&self, target: &Target<'_>, hosting_memory_mb: u64) -> Result<(), ApiError> {
        let _ = hosting_memory_mb;
        target.up_again_for(None).map(|_| ())
    }

    /// See [`Bench::out_of_memory`].
    fn out_of_memory(&self) -> Option<String> {
        None
    }
    /// A command has run in the target. For a site that keeps its output.
    fn ran(&self, _report: &ExecReport) {}
    /// A file has been brought out to `path` (what [`out_path`](Self::out_path)
    /// gave for `dst`). For a site that collects such files.
    fn brought_out(&self, _dst: &str, _path: &str, _moved: &Moved) {}
    /// See [`Bench::step_began`].
    fn step_began(&self, _run: u32, _index: u32, _kind: sysemble_api::StepKind) {}
    /// See [`Bench::step_ended`].
    fn step_ended(&self, _run: u32, _index: u32, _outcome: Outcome) -> Vec<u32> {
        Vec::new()
    }
    /// See [`Bench::run_ended`].
    fn run_ended(&self, _run: u32) {}
    /// See [`Bench::via`].
    fn via(&self) -> SbomVia {
        SbomVia::Guest
    }
    /// See [`Bench::keep_inventory`].
    fn keep_inventory(
        &self,
        _document: &[u8],
        _raw: &[(String, Vec<u8>)],
    ) -> std::io::Result<Option<String>> {
        Ok(None)
    }
    /// See [`Bench::look_at_disk`].
    fn look_at_disk(
        &self,
        _step: &AuditStep,
        _wanted: &dyn Fn() -> bool,
    ) -> Result<Look, ApiError> {
        Err(not_here("have a disk looked at"))
    }
    /// See [`Bench::keep_look`].
    fn keep_look(&self, _look: &Look, _report: Option<&[u8]>) -> std::io::Result<Option<String>> {
        Ok(None)
    }
}

/// The target at a [`Site`], as a bench. Every method is the function behind
/// the `target.*` method of that name: nothing is checked less here than
/// when an agent calls it.
pub struct SiteBench<'a, S: Site> {
    pub site: &'a S,
    /// The definition every execution creates its target from.
    pub target_text: &'a [u8],
    /// Clock moves made before the target of this execution was created
    /// (0013 §10.3), in order: taken when it is.
    pub pending_clock: std::cell::RefCell<Vec<ClockChange>>,
}

impl<'a, S: Site> SiteBench<'a, S> {
    pub fn new(site: &'a S, target_text: &'a [u8]) -> Self {
        SiteBench {
            site,
            target_text,
            pending_clock: std::cell::RefCell::new(Vec::new()),
        }
    }
}

fn told<T>((error, about): (ApiError, About)) -> Result<T, Refusal> {
    Err(Refusal { error, about })
}

fn invalid(outcome: reach::Outcome) -> Refusal {
    Refusal::from(match outcome {
        reach::Outcome::Invalid(message) => ApiError::invalid(message),
        other => ApiError::internal(format!("{other:?}")),
    })
}

impl<S: Site> Bench for SiteBench<'_, S> {
    fn status(&self) -> Result<Option<TargetStatusResult>, ApiError> {
        match self.site.with(|target, _| target.status()) {
            Ok(status) => Ok(Some(status)),
            // "No target" is an answer here, not a failure.
            Err(error) if error.code == ErrorCode::SysembleNotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn remove(&self) -> Result<(), ApiError> {
        self.pending_clock.borrow_mut().clear();
        self.site.with(|target, _| target.down(false)).map(|_| ())
    }

    fn start_new(&self) -> Result<(), ApiError> {
        let clock = std::mem::take(&mut *self.pending_clock.borrow_mut());
        self.site.with(|target, hosting_memory_mb| {
            self.site
                .start(target, hosting_memory_mb, self.target_text, clock)
        })
    }

    fn start_again(&self) -> Result<(), ApiError> {
        self.site
            .with(|target, hosting_memory_mb| self.site.start_again(target, hosting_memory_mb))
    }

    fn cut_power(&self) -> Result<(), ApiError> {
        self.site.with(|target, _| target.down(true)).map(|_| ())
    }

    fn wait(
        &self,
        condition: &Condition,
        limit: Option<Duration>,
        wanted: &dyn Fn() -> bool,
    ) -> Result<TargetWaitResult, Stopped> {
        let site = self.site;
        let recognizer = site.recognizer();
        let reading = site.reading();
        let unless_told = site
            .with(|target, _| target.wait_begin(condition))
            .map_err(Stopped::Failed)?;
        let limit = limit.unwrap_or(unless_told);
        let state = std::cell::RefCell::new(WaitState::default());
        let started = std::time::Instant::now();
        wait_loop(
            condition.interval(),
            limit,
            &mut || {
                site.with(|target, _| {
                    target.wait_round(
                        condition,
                        recognizer.as_ref(),
                        &reading,
                        &mut state.borrow_mut(),
                    )
                })
            },
            &mut |waited| {
                site.with(|target, _| {
                    Ok(target.wait_timed_out(
                        condition,
                        waited,
                        recognizer.as_ref(),
                        &reading,
                        &mut state.borrow_mut(),
                    ))
                })
                .unwrap_or_else(|error| timed_out_without_scene(condition, waited, &error))
            },
            wanted,
            &|| started.elapsed(),
            &std::thread::sleep,
        )
        .map_err(|end| match end {
            WaitEnd::Failed(error) => Stopped::Failed(error),
            WaitEnd::OutOfTime(error) => Stopped::OutOfTime(error, state.take().sight),
            WaitEnd::CallerGone => Stopped::NotWanted,
        })
    }

    fn serial_has(&self, text: &str) -> Result<Option<String>, ApiError> {
        let condition = Condition::Serial(text.to_string());
        let recognizer = self.site.recognizer();
        let reading = self.site.reading();
        let looked = self.site.with(|target, _| {
            target.wait_round(
                &condition,
                recognizer.as_ref(),
                &reading,
                &mut WaitState::default(),
            )
        });
        match looked {
            Ok(Some(hit)) => Ok(Some(hit.line.unwrap_or_else(|| text.to_string()))),
            Ok(None) => Ok(None),
            // A stopped target whose log does not have the text: it is not
            // there, and that is the whole answer.
            Err(error) if error.code == ErrorCode::SysembleTargetExited => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn screen(&self) -> Result<TargetUiResult, ApiError> {
        let recognizer = self.site.recognizer();
        let reading = self.site.reading();
        self.site
            .with(|target, _| target.ui(recognizer.as_ref(), &reading))
    }

    fn input(
        &self,
        text: Option<&str>,
        keys: &[String],
        to: InputSink,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(), Stopped> {
        let sent = self
            .site
            .with(|target, _| target.input(text, keys, &[], to, wanted));
        match sent {
            Ok(_) => Ok(()),
            Err(_) if !wanted() => Err(Stopped::NotWanted),
            Err(error) => Err(Stopped::Failed(error)),
        }
    }

    fn exec(&self, command: &str, timeout: Duration) -> Result<TargetExecResult, Refusal> {
        let command = reach::command_line(&[command.to_string()]).map_err(invalid)?;
        let report = self
            .site
            .reach(Reaching::Exec { timeout }, |target, reach| {
                target.reach_exec(reach, &command, timeout)
            })
            .or_else(told)?;
        self.site.ran(&report);
        Ok(TargetExecResult {
            exit_code: report.exit_code,
            stdout: String::from_utf8_lossy(&report.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&report.stderr).into_owned(),
            stdout_dropped_bytes: report.stdout_dropped,
            stderr_dropped_bytes: report.stderr_dropped,
            duration_ms: report.duration_ms,
            channel: sysemble_api::AccessChannel::Ssh,
        })
    }

    fn put(&self, src: &str, to: &str, timeout: Duration) -> Result<TargetCopyResult, Refusal> {
        reach::target_path("to", to).map_err(invalid)?;
        let work = reach::work_path("src", src).map_err(invalid)?;
        let moved = self
            .site
            .reach(Reaching::Into { src, to, timeout }, |target, reach| {
                target.reach_put(reach, &work, to, timeout)
            })
            .or_else(told)?;
        Ok(TargetCopyResult {
            bytes: moved.bytes,
            sha256: moved.sha256,
        })
    }

    fn get(&self, from: &str, dst: &str, timeout: Duration) -> Result<TargetCopyResult, Refusal> {
        reach::target_path("from", from).map_err(invalid)?;
        // `dst` is checked as a path under `/work` wherever the file ends up:
        // a definition means the same thing in a self-test and in a verdict.
        reach::work_path("dst", dst).map_err(invalid)?;
        let out = self.site.out_path(dst).map_err(invalid)?;
        let moved = self
            .site
            .reach(Reaching::OutOf { from, dst, timeout }, |target, reach| {
                target.reach_get(reach, from, &out, timeout)
            })
            .or_else(told)?;
        self.site.brought_out(dst, &out, &moved);
        Ok(TargetCopyResult {
            bytes: moved.bytes,
            sha256: moved.sha256,
        })
    }

    fn sha256(&self, path: &str, timeout: Duration) -> Result<String, Refusal> {
        reach::target_path("path", path).map_err(invalid)?;
        let moved = self
            .site
            .reach(Reaching::Digest { path, timeout }, |target, reach| {
                target.reach_sha256(reach, path, timeout)
            })
            .or_else(told)?;
        Ok(moved.sha256)
    }

    fn look_from_outside(&self, question: Question) -> Result<OutsideProbeRecord, Refusal> {
        let timeout = question.limit();
        self.site
            .reach(Reaching::Outside { timeout }, |target, reach| {
                target.reach_look(reach, question)
            })
            .or_else(told)
    }

    fn memory_mb(&self) -> u64 {
        parse_definition(self.target_text).map_or(0, |definition| definition.memory_mb())
    }

    fn link(&self, net: &str, change: &LinkChange) -> Result<Vec<String>, ApiError> {
        let changed = self
            .site
            .with(|target, _| target.link_change(net, change))?;
        let mut readback = vec![format!(
            "unplugged {}; conditions {}",
            changed.interface.unplugged,
            changed
                .interface
                .conditions
                .as_ref()
                .and_then(|conditions| serde_json::to_string(conditions).ok())
                .unwrap_or_else(|| "none".to_string())
        )];
        readback.extend(changed.qdisc);
        Ok(readback)
    }

    fn disk_error(&self, disk: u32, on: bool) -> Result<Vec<String>, ApiError> {
        let failing = self.site.with(|target, _| target.disk_error(disk, on))?;
        Ok(vec![format!("disks whose writes fail: {failing:?}")])
    }

    fn balloon(&self, mb: Option<u64>) -> Result<u64, ApiError> {
        self.site.with(|target, _| target.balloon(mb))
    }

    fn clock(&self, change: &ClockChange) -> Result<i64, ApiError> {
        match self.site.with(|target, _| target.clock_change(change)) {
            // Not created yet in this execution: it starts with the clock
            // moved (the definition was checked: the next step on it is its
            // first `boot`).
            Err(error) if error.code == ErrorCode::SysembleNotFound => {
                let from_definition = parse_definition(self.target_text)
                    .map(|definition| clock_offset_ms(&definition, now_ms()))
                    .unwrap_or(0);
                let mut pending = self.pending_clock.borrow_mut();
                pending.push(change.clone());
                let now = now_ms();
                pending
                    .iter()
                    .try_fold(from_definition, |offset, change| {
                        change.applied_to(offset, now)
                    })
                    .ok_or_else(|| {
                        ApiError::invalid("the clock is to be moved to a time that is not one")
                    })
            }
            other => other,
        }
    }

    fn serial_offset(&self) -> Option<u64> {
        // What has been fetched of this boot's log so far. Read from the
        // record on the host; no call into the machine for it.
        self.site
            .store()
            .load()
            .ok()
            .flatten()
            .map(|record| record.serial.fetched)
    }

    fn out_of_memory(&self) -> Option<String> {
        self.site.out_of_memory()
    }

    fn step_began(&self, run: u32, index: u32, kind: sysemble_api::StepKind) {
        self.site.step_began(run, index, kind);
    }

    fn step_ended(&self, run: u32, index: u32, outcome: Outcome) -> Vec<u32> {
        self.site.step_ended(run, index, outcome)
    }

    fn run_ended(&self, run: u32) {
        self.site.run_ended(run);
    }

    fn ask(&self, command: &str, timeout: Duration) -> Result<Asked, Refusal> {
        let command = reach::command_line(&[command.to_string()]).map_err(invalid)?;
        let report = self
            .site
            .reach(Reaching::Exec { timeout }, |target, reach| {
                target.reach_exec(reach, &command, timeout)
            })
            .or_else(told)?;
        Ok(Asked {
            exit_code: report.exit_code,
            stdout: report.stdout,
            stdout_dropped: report.stdout_dropped,
        })
    }

    fn via(&self) -> SbomVia {
        self.site.via()
    }

    fn keep_inventory(
        &self,
        document: &[u8],
        raw: &[(String, Vec<u8>)],
    ) -> std::io::Result<Option<String>> {
        self.site.keep_inventory(document, raw)
    }

    fn look_at_disk(&self, step: &AuditStep, wanted: &dyn Fn() -> bool) -> Result<Look, ApiError> {
        self.site.look_at_disk(step, wanted)
    }

    fn keep_look(&self, look: &Look, report: Option<&[u8]>) -> std::io::Result<Option<String>> {
        self.site.keep_look(look, report)
    }
}
