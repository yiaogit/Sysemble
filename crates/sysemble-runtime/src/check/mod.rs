//! The check executor: one definition, step by step, to a three-valued
//! verdict (contract L9, N9; design 0013, §10 for `check/v2`).
//!
//! What a definition may contain, how an error becomes a step's result and
//! how step results add up are the rules of `sysemble_api`'s `check` module;
//! nothing here restates them. This module only walks the steps on a
//! [`Bench`] and writes down what happened.

mod audit_step;
pub mod bench;
pub mod fake;
mod inventory_step;
mod outside;
pub mod site;
pub mod steps;

use serde_json::Value;
use sysemble_api::{
    run_outcome, runs_after, ByteRange, CheckDefinition, CheckResult, CheckStep, Outcome,
    Protection, Reason, RunRecord, StepRecord, Tally, Verdict,
};

pub use bench::{
    Bench, Clock, ClockChange, LinkChange, Lone, Probe, ProbeOutcome, Refusal, Rig, Stopped,
    WallClock,
};
use steps::Hands;

/// The longest detail a step record carries, in characters.
const DETAIL_MAX: usize = 500;

/// Everything an execution of a `check/v1` definition needs besides the
/// definition: its one bench. The work is [`RigExecutor`]'s.
pub struct Executor<'a> {
    pub bench: &'a dyn Bench,
    pub clock: &'a dyn Clock,
    /// Whether the run has been cancelled.
    pub cancelled: &'a dyn Fn() -> bool,
    /// One line per finished step, for whoever follows the job.
    pub progress: &'a dyn Fn(&str),
}

/// Everything an execution needs besides the definition: the targets of a
/// `check/v2` definition and the networks between them, or the one bench of
/// a `check/v1` one ([`Lone`]).
pub struct RigExecutor<'a> {
    pub rig: &'a dyn Rig,
    pub clock: &'a dyn Clock,
    pub cancelled: &'a dyn Fn() -> bool,
    pub progress: &'a dyn Fn(&str),
}

impl Executor<'_> {
    fn on_rig<T>(&self, work: impl FnOnce(&RigExecutor<'_>) -> T) -> T {
        let rig = Lone(self.bench);
        work(&RigExecutor {
            rig: &rig,
            clock: self.clock,
            cancelled: self.cancelled,
            progress: self.progress,
        })
    }

    /// See [`RigExecutor::run_once`].
    pub fn run_once(&self, definition: &CheckDefinition, run: u32) -> (RunRecord, Vec<String>) {
        self.on_rig(|executor| executor.run_once(definition, run))
    }

    /// See [`RigExecutor::run_all`].
    pub fn run_all(
        &self,
        definition: &CheckDefinition,
        repeat: u32,
        protection: Protection,
    ) -> CheckResult {
        self.on_rig(|executor| executor.run_all(definition, repeat, protection))
    }
}

/// The target a step acts on: the one it names, or the only one there is
/// (`main` for `check/v1`). The definition has been checked, so a step of a
/// definition with several targets names one.
fn target_of(definition: &CheckDefinition, step: &CheckStep) -> String {
    step.target().map(str::to_string).unwrap_or_else(|| {
        definition
            .target_paths()
            .into_keys()
            .next()
            .unwrap_or_else(|| sysemble_api::DEFAULT_TARGET_NAME.to_string())
    })
}

/// What a job hands back for a verdict (design 0013 §1.7).
pub fn exit_code_of(verdict: Verdict) -> i32 {
    match verdict {
        Verdict::Pass => 0,
        Verdict::Fail => 1,
        Verdict::Inconclusive => 2,
    }
}

/// `text`, or its beginning with a mark that it was cut: never more than
/// [`DETAIL_MAX`] characters, the mark included.
fn clipped(text: &str) -> String {
    if text.chars().count() <= DETAIL_MAX {
        return text.to_string();
    }
    let mut short: String = text.chars().take(DETAIL_MAX - 1).collect();
    short.push('…');
    short
}

/// The step as it was written, without the name of its kind around it.
fn params_of(step: &CheckStep) -> Value {
    let written = match step {
        CheckStep::Boot(step) => serde_json::to_value(step),
        CheckStep::Wait(step) => serde_json::to_value(step),
        CheckStep::Input(step) => serde_json::to_value(step),
        CheckStep::Copy(step) => serde_json::to_value(step),
        CheckStep::Fault(step) => serde_json::to_value(step),
        CheckStep::Assert(step) => serde_json::to_value(step),
        CheckStep::Sbom(step) => serde_json::to_value(step),
        CheckStep::Audit(step) => serde_json::to_value(step),
    };
    written.unwrap_or(Value::Null)
}

fn kind_text(step: &CheckStep) -> String {
    let kind = match step {
        CheckStep::Boot(_) => "boot",
        CheckStep::Wait(_) => "wait",
        CheckStep::Input(_) => "input",
        CheckStep::Copy(_) => "copy",
        CheckStep::Fault(_) => "fault",
        CheckStep::Assert(assert) => {
            return match assert.kind() {
                Some(sysemble_api::AssertKind::Serial) => "assert serial",
                Some(sysemble_api::AssertKind::Text) => "assert text",
                Some(sysemble_api::AssertKind::Stage) => "assert stage",
                Some(sysemble_api::AssertKind::Exec) => "assert exec",
                Some(sysemble_api::AssertKind::FileSha256) => "assert file_sha256",
                Some(sysemble_api::AssertKind::Port) => "assert port",
                Some(sysemble_api::AssertKind::Probe) => "assert probe",
                None => "assert",
            }
            .to_string()
        }
        CheckStep::Sbom(_) => "sbom",
        CheckStep::Audit(_) => "audit",
    };
    kind.to_string()
}

fn outcome_text(outcome: Outcome) -> String {
    match (outcome.verdict, outcome.reason) {
        (Verdict::Pass, _) => "pass".to_string(),
        (Verdict::Fail, _) => "fail".to_string(),
        (Verdict::Inconclusive, reason) => format!(
            "inconclusive ({})",
            reason
                .and_then(|reason| serde_json::to_value(reason).ok())
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_else(|| "tool_error".to_string())
        ),
    }
}

/// A step that was not executed.
fn unexecuted(index: u32, step: &CheckStep, reason: Reason, detail: Option<String>) -> StepRecord {
    StepRecord {
        index,
        kind: step.kind(),
        params: params_of(step),
        verdict: Verdict::Inconclusive,
        reason: Some(reason),
        detail,
        started_at: None,
        finished_at: None,
        source: None,
        frames: Vec::new(),
        serial_range: None,
        exit_code: None,
        target: None,
        fault: None,
        probe: None,
        sbom: None,
        audit: None,
    }
}

/// Of the reports that go with the result itself, only the first of each
/// target stays: every execution looks at the same disk, and a hundred
/// copies of what is on it help nobody.
fn one_report_each(runs: &mut [RunRecord]) {
    let mut told = std::collections::BTreeSet::new();
    for step in runs.iter_mut().flat_map(|run| &mut run.steps) {
        if let Some(audit) = step.audit.as_mut().filter(|audit| audit.report.is_some()) {
            if !told.insert(step.target.clone()) {
                audit.report = None;
            }
        }
    }
}

impl RigExecutor<'_> {
    /// Execute the definition once, from a new target (L9: every execution
    /// starts from a new overlay). Returns the record and what the reader of
    /// the whole result should know about it.
    pub fn run_once(&self, definition: &CheckDefinition, run: u32) -> (RunRecord, Vec<String>) {
        let mut steps: Vec<StepRecord> = Vec::with_capacity(definition.steps.len());
        let mut limitations = Vec::new();
        // The outcome that decides whether the next step is executed.
        let (mut previous, mut waited) = (Outcome::PASS, false);
        // Whatever an earlier execution, or an earlier self-test, left.
        let cleared = self.rig.begin_run(run);
        let v2 = definition.is_v2();
        for (position, step) in definition.steps.iter().enumerate() {
            let index = position as u32 + 1;
            let target = target_of(definition, step);
            let mut record = if let (0, Err(error)) = (position, &cleared) {
                // Nothing can be said on top of what an earlier run left.
                previous = Outcome::inconclusive(Reason::NotRun);
                unexecuted(
                    index,
                    step,
                    Reason::ToolError,
                    Some(clipped(&format!(
                        "what an earlier run left could not be removed, or this run's networks could not be made: {}",
                        error.message
                    ))),
                )
            } else if !runs_after(previous, waited) {
                previous = Outcome::inconclusive(Reason::NotRun);
                unexecuted(index, step, Reason::NotRun, None)
            } else if (self.cancelled)() {
                // Cancelled between two steps: this one carries the news,
                // the ones after it were simply not run.
                previous = Outcome::inconclusive(Reason::Cancelled);
                unexecuted(
                    index,
                    step,
                    Reason::Cancelled,
                    Some("cancelled before this step began".to_string()),
                )
            } else {
                let (record, limitation) = self.execute(run, index, step, &target);
                previous = Outcome {
                    verdict: record.verdict,
                    reason: record.reason,
                };
                waited = matches!(step, CheckStep::Wait(_));
                if let Some(limitation) = limitation {
                    limitations.push(format!("run {run} step {index}: {limitation}"));
                }
                record
            };
            // `check/v1` records stay as M2 wrote them (contract N11).
            if v2 && step.acts_on_a_target() {
                record.target = Some(target.clone());
            }
            (self.progress)(&format!(
                "run {run} step {index} {}{}: {}",
                kind_text(step),
                if v2 && step.acts_on_a_target() {
                    format!(" [{target}]")
                } else {
                    String::new()
                },
                outcome_text(Outcome {
                    verdict: record.verdict,
                    reason: record.reason,
                })
            ));
            steps.push(record);
        }
        let outcomes: Vec<Outcome> = steps
            .iter()
            .map(|step| Outcome {
                verdict: step.verdict,
                reason: step.reason,
            })
            .collect();
        let overall = run_outcome(&outcomes, definition.has_assert());
        self.rig.run_ended(run);
        (
            RunRecord {
                run,
                verdict: overall.verdict,
                reason: overall.reason,
                steps,
            },
            limitations,
        )
    }

    fn execute(
        &self,
        run: u32,
        index: u32,
        step: &CheckStep,
        target: &str,
    ) -> (StepRecord, Option<String>) {
        let Some(bench) = self.rig.bench(target) else {
            return (
                unexecuted(
                    index,
                    step,
                    Reason::ToolError,
                    Some(format!("there is no target called `{target}` on this rig")),
                ),
                None,
            );
        };
        // A port assertion is about a network: no target's log or frames
        // belong to it.
        let acts = step.acts_on_a_target();
        let about = if acts { target } else { "" };
        self.rig.step_began(run, index, step.kind(), about);
        let started_at = self.clock.now();
        let serial_start = if acts { bench.serial_offset() } else { None };
        let wanted = || !(self.cancelled)();
        let hands = Hands {
            rig: self.rig,
            bench,
            clock: self.clock,
            wanted: &wanted,
        };
        // What the step hands back is recorded as it is, cancelled or not.
        // A step that was waiting stops by itself and says `cancelled`. One
        // that ran a command or moved a file cannot be stopped half way: it
        // ran to its end, so it is judged as it ended — a `fail` that was
        // seen stays a `fail` (L9, rule 2). The cancel then takes effect
        // before the next step.
        let mut done = hands.step(step);
        // L8: where the target is not running although the step needs it —
        // it never came up, or it is gone — and the machine it runs in
        // killed the emulator for lack of memory, the reason is the
        // verifier's memory, not the target. That says nothing about what
        // is being tested, and nothing after it is executed.
        let not_running = done.outcome.reason == Some(Reason::TargetExited)
            || (matches!(step, CheckStep::Boot(_))
                && done.outcome.reason == Some(Reason::ToolError));
        if not_running {
            if let Some(shortage) = self.rig.out_of_memory() {
                done.outcome = Outcome::inconclusive(Reason::VerifierMemory);
                done.detail = Some(match done.detail.take() {
                    Some(detail) => format!("{shortage} ({detail})"),
                    None => shortage,
                });
            }
        }
        let serial_end = if acts { bench.serial_offset() } else { None };
        let serial_range = match (serial_start, serial_end) {
            (Some(start), Some(end)) if end >= start => Some(ByteRange { start, end }),
            _ => None,
        };
        // After the step is judged: what the bench keeps of it cannot change
        // what it came to.
        let frames = self.rig.step_ended(run, index, done.outcome, about);
        (
            StepRecord {
                index,
                kind: step.kind(),
                params: params_of(step),
                verdict: done.outcome.verdict,
                reason: done.outcome.reason,
                detail: done.detail.as_deref().map(clipped),
                started_at: Some(started_at),
                finished_at: Some(self.clock.now()),
                source: done.source,
                frames,
                serial_range,
                exit_code: done.exit_code,
                target: None,
                fault: done.fault,
                probe: done.probe,
                sbom: done.sbom,
                audit: done.audit,
            },
            done.limitation,
        )
    }

    /// Execute the definition `repeat` times and add the executions up
    /// (L9, "重复"). One execution's end has no bearing on the next; after a
    /// cancel the ones that did not begin are recorded as not run.
    pub fn run_all(
        &self,
        definition: &CheckDefinition,
        repeat: u32,
        protection: Protection,
    ) -> CheckResult {
        let mut runs = Vec::with_capacity(repeat as usize);
        let mut limitations = Vec::new();
        for run in 1..=repeat {
            if (self.cancelled)() {
                // The first execution was cancelled before any of its
                // steps; the executions after one that had begun are
                // simply not run.
                let reason = if runs.is_empty() {
                    Reason::Cancelled
                } else {
                    Reason::NotRun
                };
                runs.push(RunRecord {
                    run,
                    verdict: Verdict::Inconclusive,
                    reason: Some(reason),
                    steps: Vec::new(),
                });
                continue;
            }
            let (record, mut noted) = self.run_once(definition, run);
            limitations.append(&mut noted);
            runs.push(record);
        }
        one_report_each(&mut runs);
        let verdicts: Vec<Verdict> = runs.iter().map(|run| run.verdict).collect();
        let tally = Tally::of(&verdicts);
        let verdict = tally.verdict();
        let reason = match verdict {
            Verdict::Inconclusive => runs
                .iter()
                .find(|run| run.verdict == Verdict::Inconclusive)
                .and_then(|run| run.reason)
                .or(Some(Reason::NotRun)),
            _ => None,
        };
        CheckResult {
            protection,
            verdict,
            reason,
            tally,
            runs,
            evidence: None,
            limitations,
            cells: Vec::new(),
            baseline: None,
            check_confirmed: None,
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cells;

#[cfg(test)]
mod v2_tests;

#[cfg(test)]
mod inventory_step_tests;

#[cfg(test)]
mod audit_step_tests;
