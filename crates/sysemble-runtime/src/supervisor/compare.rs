//! `verify.compare` (MC contract, section 2): the same sealed check on the
//! state before the work and on the state after it. Also what it shares with
//! [`super::probe`]: the entry that ties pieces of evidence together.
//!
//! Each machine is judged by [`Supervisor::judge_state`] and leaves the
//! evidence any verdict leaves; one entry in the workspace's
//! `comparisons.json` says which belong together, and a line of the
//! operation log carries the digest of that entry.

use std::sync::Arc;

use sysemble_api::{
    Actor, ApiError, CheckResult, CheckRunStarted, CompareEffect, CompareResult, ErrorCode,
    Verdict, VerdictSide, VerifyCompareParams,
};

use super::claims::{side, RunEntry, RunState};
use super::states::{cut_short, Judging, StatePlan};
use super::verdicts::{DefinitionsEntry, SpokenFor};
use super::{now_timestamp, Supervisor};
use crate::jobs::{HostJobContext, Judged};
use crate::oplog::OplogEntry;

pub(super) const COMPARE: &str = "verify.compare";

pub(super) fn json<T: serde::Serialize>(value: &T) -> Result<serde_json::Value, ApiError> {
    serde_json::to_value(value).map_err(|error| ApiError::internal(error.to_string()))
}

/// The text a verdict's result is written as.
pub(super) fn verdict_name(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Pass => "pass",
        Verdict::Fail => "fail",
        Verdict::Inconclusive => "inconclusive",
    }
}

pub(super) fn side_text(side: Option<&VerdictSide>) -> String {
    side.map_or_else(
        || "not judged".to_string(),
        |side| {
            let judged = side
                .judged_at
                .as_ref()
                .map_or_else(String::new, |at| format!(", judged {at}"));
            format!(
                "{} {} on {}{judged}",
                side.evidence,
                verdict_name(side.result),
                side.checkpoint.as_deref().unwrap_or("-")
            )
        },
    )
}

pub(super) fn side_of(checkpoint: Option<&str>, result: &CheckResult) -> VerdictSide {
    side(checkpoint, result.evidence.as_ref(), result.verdict)
}

impl Supervisor {
    /// The check `file` of workspace `name`, read once, for a verdict on
    /// the workspace's own state; what is wrong with it otherwise.
    fn state_check(&self, name: &str, file: &str) -> Result<StatePlan, ApiError> {
        let host = self
            .record(name)
            .map(|record| record.repo.host)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("there is no workspace `{name}`"),
                )
            })?;
        let read = self.read_definitions(&host, file, DefinitionsEntry::VerifyRun)?;
        self.state_plan(name, file, None, read)?.ok_or_else(|| {
            ApiError::invalid(format!(
                "`{file}` judges an image from the shared directory, which no checkpoint holds: it would be the same image before and after the work"
            ))
            .with_next(format!(
                "write its target as the workspace itself: `backend: workspace`, `image: checkpoint`, `arch: {}`",
                self.config
                    .arch
                    .unwrap_or(sysemble_api::Arch::Aarch64)
                    .as_str()
            ))
        })
    }

    /// `verify.compare`.
    pub fn verify_compare(
        self: &Arc<Self>,
        params: &VerifyCompareParams,
        session: &str,
    ) -> Result<CheckRunStarted, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let plan = self.state_check(&name, &params.check)?;
        let now = self.record(&name).and_then(|record| record.head);
        if let Some(head) = &params.head {
            if self.checkpoint_disk_path(&name, head).is_none() {
                return Err(ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("workspace `{name}` has no checkpoint `{head}`"),
                ));
            }
            if *head == params.base {
                return Err(ApiError::invalid(
                    "head: the same checkpoint as `base`; there is no work between them",
                ));
            }
        }
        self.must_precede(
            &name,
            &params.base,
            params.head.as_deref().or(now.as_deref()),
        )?;
        let (base, head, fresh) = (params.base.clone(), params.head.clone(), params.fresh);
        self.start_state_job(COMPARE, plan, session, move |supervisor, plan, job| {
            supervisor.compare(plan, &base, head, fresh, job)
        })
    }

    fn compare(
        self: &Arc<Self>,
        plan: &StatePlan,
        base: &str,
        head: Option<String>,
        fresh: bool,
        job: &HostJobContext,
    ) -> Result<Judged, ApiError> {
        // Both save points are spoken for until both pieces of evidence
        // that name them are registered.
        let _spoken_for = SpokenFor::new(self, &plan.workspace);
        // The state the question was asked about, not the one some minutes
        // later when the first side has been judged.
        let head = match head {
            Some(head) => head,
            None => self.state_now(plan, job)?,
        };
        let entry = self.begin_run(
            &plan.workspace,
            RunEntry {
                id: String::new(),
                kind: COMPARE.to_string(),
                job: job.job.clone(),
                state: RunState::Running,
                at: now_timestamp(),
                finished_at: None,
                check: plan.check_file.clone(),
                check_sha256: plan.check_sha256.clone(),
                base: Some(base.to_string()),
                head: Some(head.clone()),
                compare: None,
                probe: None,
            },
        )?;
        let judged = (|| {
            let inputs = self.state_inputs(plan, job)?;
            let mut sides = [None, None];
            let mut stopped = false;
            for (place, (which, checkpoint)) in sides
                .iter_mut()
                .zip([("base", base), ("head", head.as_str())])
            {
                if job.cancelled() {
                    stopped = true;
                    break;
                }
                let _ = job.progress(&format!("{which}: {checkpoint}"));
                // The state before the work is the same for as long as the
                // work goes on; the one after it is what is asked about.
                if which == "base" && !fresh {
                    if let Some(before) = self.judged_before(plan, checkpoint, &inputs, job) {
                        let _ = job.progress(&format!(
                            "{which}: nothing has changed since {}",
                            side_text(Some(&before))
                        ));
                        *place = Some(before);
                        continue;
                    }
                }
                let one = Judging {
                    name: format!("{}-{which}", job.job),
                    repeat: plan.repeat,
                    inputs: &inputs,
                    definition: &plan.definition,
                    note: None,
                };
                match self.judge_state(plan, checkpoint, &one, job) {
                    Ok(result) => {
                        stopped |= job.cancelled() && cut_short(&result);
                        *place = Some(side_of(Some(checkpoint), &result));
                    }
                    // Cancelled between the two: what there is stays.
                    Err(error) if error.code == ErrorCode::SysembleCancelled && job.cancelled() => {
                        stopped = true;
                        break;
                    }
                    Err(error) => return Err(error),
                }
            }
            let [base, head] = sides;
            let result = |side: &Option<VerdictSide>| side.as_ref().map(|side| side.result);
            let effect = CompareEffect::of(result(&base), result(&head));
            Ok((
                CompareResult {
                    check: plan.check_file.clone(),
                    check_sha256: plan.check_sha256.clone(),
                    check_confirmed: self.check_is_confirmed(&plan.workspace, &plan.check_sha256),
                    base,
                    head,
                    effect,
                },
                stopped,
            ))
        })();
        let (result, stopped) = self.failed_if_error(&plan.workspace, &entry, judged)?;
        let ended = self.end_run(&plan.workspace, &entry, |entry| {
            entry.state = if stopped {
                RunState::Cancelled
            } else {
                RunState::Done
            };
            entry.compare = Some(result.clone());
        })?;
        self.link(
            &plan.workspace,
            &ended,
            &format!(
                "compare: {} ({} -> {})",
                result.effect.as_str(),
                side_text(result.base.as_ref()),
                side_text(result.head.as_ref())
            ),
        )?;
        Ok(Judged {
            exit_code: result.effect.exit_code(),
            result: json(&result)?,
            stopped_on_request: stopped,
        })
    }

    /// An error ends the job with it, and the entry says so.
    pub(super) fn failed_if_error<T>(
        &self,
        workspace: &str,
        entry: &str,
        judged: Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        judged.inspect_err(|error| {
            let state = if error.code == ErrorCode::SysembleCancelled {
                RunState::Cancelled
            } else {
                RunState::Failed
            };
            let _ = self.end_run(workspace, entry, |entry| entry.state = state);
        })
    }

    /// The line of the operation log that ties the pieces of evidence
    /// together: its digest is that of the entry as written.
    pub(super) fn link(
        &self,
        workspace: &str,
        entry: &RunEntry,
        summary: &str,
    ) -> Result<(), ApiError> {
        let value = json(entry)?;
        self.oplog()?
            .append(OplogEntry {
                session: "system".to_string(),
                actor: Actor::System,
                method: entry.kind.clone(),
                target: workspace.to_string(),
                params_sha256: crate::oplog::params_sha256(&value),
                summary: summary.chars().take(200).collect(),
                result: "ok".to_string(),
                duration_ms: 0,
                job: Some(entry.job.clone()),
            })
            .map(|_| ())
            .map_err(|error| ApiError::internal(format!("the pair was not recorded: {error}")))
    }
}
