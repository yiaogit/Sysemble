//! The check executor: one definition, step by step, to a three-valued
//! verdict (contract L9, design 0013).
//!
//! What a definition may contain, how an error becomes a step's result and
//! how step results add up are the rules of `sysemble_api`'s `check` module;
//! nothing here restates them. This module only walks the steps on a
//! [`Bench`] and writes down what happened.

pub mod bench;
pub mod fake;
pub mod site;
pub mod steps;

use serde_json::Value;
use sysemble_api::{
    run_outcome, runs_after, ByteRange, CheckDefinition, CheckResult, CheckStep, Outcome,
    Protection, Reason, RunRecord, StepRecord, Tally, Verdict,
};

pub use bench::{Bench, Clock, Refusal, Stopped, WallClock};
use steps::Hands;

/// The longest detail a step record carries, in characters.
const DETAIL_MAX: usize = 500;

/// Everything an execution needs besides the definition.
pub struct Executor<'a> {
    pub bench: &'a dyn Bench,
    pub clock: &'a dyn Clock,
    /// Whether the run has been cancelled.
    pub cancelled: &'a dyn Fn() -> bool,
    /// One line per finished step, for whoever follows the job.
    pub progress: &'a dyn Fn(&str),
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
                None => "assert",
            }
            .to_string()
        }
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
    }
}

impl Executor<'_> {
    /// Execute the definition once, from a new target (L9: every execution
    /// starts from a new overlay). Returns the record and what the reader of
    /// the whole result should know about it.
    pub fn run_once(&self, definition: &CheckDefinition, run: u32) -> (RunRecord, Vec<String>) {
        let mut steps: Vec<StepRecord> = Vec::with_capacity(definition.steps.len());
        let mut limitations = Vec::new();
        // The outcome that decides whether the next step is executed.
        let mut previous = Outcome::PASS;
        // Whatever an earlier execution, or an earlier self-test, left.
        let cleared = self.bench.remove();
        for (position, step) in definition.steps.iter().enumerate() {
            let index = position as u32 + 1;
            let record = if let (0, Err(error)) = (position, &cleared) {
                // Nothing can be said on top of what an earlier run left.
                previous = Outcome::inconclusive(Reason::NotRun);
                unexecuted(
                    index,
                    step,
                    Reason::ToolError,
                    Some(clipped(&format!(
                        "the target left by an earlier run could not be removed: {}",
                        error.message
                    ))),
                )
            } else if !runs_after(previous) {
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
                let (record, limitation) = self.execute(run, index, step);
                previous = Outcome {
                    verdict: record.verdict,
                    reason: record.reason,
                };
                if let Some(limitation) = limitation {
                    limitations.push(format!("run {run} step {index}: {limitation}"));
                }
                record
            };
            (self.progress)(&format!(
                "run {run} step {index} {}: {}",
                kind_text(step),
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
        self.bench.run_ended(run);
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

    fn execute(&self, run: u32, index: u32, step: &CheckStep) -> (StepRecord, Option<String>) {
        self.bench.step_began(run, index, step.kind());
        let started_at = self.clock.now();
        let serial_start = self.bench.serial_offset();
        let wanted = || !(self.cancelled)();
        let hands = Hands {
            bench: self.bench,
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
            if let Some(shortage) = self.bench.out_of_memory() {
                done.outcome = Outcome::inconclusive(Reason::VerifierMemory);
                done.detail = Some(match done.detail.take() {
                    Some(detail) => format!("{shortage} ({detail})"),
                    None => shortage,
                });
            }
        }
        let serial_end = self.bench.serial_offset();
        let serial_range = match (serial_start, serial_end) {
            (Some(start), Some(end)) if end >= start => Some(ByteRange { start, end }),
            _ => None,
        };
        // After the step is judged: what the bench keeps of it cannot change
        // what it came to.
        let frames = self.bench.step_ended(run, index, done.outcome);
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
                fault: None,
                probe: None,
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
                runs.push(RunRecord {
                    run,
                    verdict: Verdict::Inconclusive,
                    reason: Some(Reason::NotRun),
                    steps: Vec::new(),
                });
                continue;
            }
            let (record, mut noted) = self.run_once(definition, run);
            limitations.append(&mut noted);
            runs.push(record);
        }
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
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cells;
