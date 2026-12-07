//! The baseline methods on the supervisor: `baseline.list`, `baseline.show`,
//! `baseline.result`, and the checks `baseline.waive` makes before it waits
//! for the user (design 0019 §4).

use sysemble_api::{
    ApiError, BaselineListResult, BaselineResultResult, BaselineRun, BaselineShowResult,
    CheckResult, ErrorCode, Verdict,
};

use crate::supervisor::Supervisor;

impl Supervisor {
    pub fn baseline_list(&self) -> BaselineListResult {
        BaselineListResult {
            baselines: super::list(self.baselines_dir().as_deref()),
        }
    }

    pub fn baseline_show(&self, name: &str) -> Result<BaselineShowResult, ApiError> {
        Ok(super::load(self.baselines_dir().as_deref(), name)?.show())
    }

    /// A finished `verify.run` with a baseline: its own verdict, its
    /// baseline part, and its workspace.
    fn baseline_job(&self, job: &str) -> Result<(Verdict, BaselineRun, Option<String>), ApiError> {
        let record = self
            .jobs
            .record_of(job)
            .ok_or_else(|| ApiError::new(ErrorCode::SysembleNotFound, format!("job `{job}`")))?;
        let not_one = || {
            ApiError::invalid(format!(
                "job `{job}` is not a verdict with a baseline (`verify.run --baseline`)"
            ))
        };
        if record.kind != "verify.run" {
            return Err(not_one());
        }
        let result: CheckResult = record
            .result
            .clone()
            .and_then(|value| serde_json::from_value(value).ok())
            .ok_or_else(|| {
                if record.finished_at.is_none() {
                    ApiError::invalid(format!("job `{job}` has not finished"))
                        .with_next(format!("sysemble job wait {job}"))
                } else {
                    not_one()
                }
            })?;
        let run = result.baseline.ok_or_else(not_one)?;
        Ok((result.verdict, run, record.env))
    }

    /// `baseline.result` (Q8 item 4): worked out again on every call.
    pub fn baseline_result(&self, job: &str) -> Result<BaselineResultResult, ApiError> {
        let (own, run, _) = self.baseline_job(job)?;
        Ok(super::result_now(job, own, &run, &self.waivers().of(job)))
    }

    /// What `baseline.waive` checks before it waits for the user: the job,
    /// the deviation, no waiver yet. Answers the verdict's workspace.
    pub(crate) fn waive_checks(
        &self,
        job: &str,
        deviation: &str,
    ) -> Result<Option<String>, ApiError> {
        let (_, run, env) = self.baseline_job(job)?;
        if !run.deviations.iter().any(|found| found.id == deviation) {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("job `{job}` has no deviation `{deviation}`"),
            )
            .with_next(format!("sysemble baseline result {job}")));
        }
        if self.waivers().of(job).contains_key(deviation) {
            return Err(ApiError::invalid(format!(
                "deviation `{deviation}` of job `{job}` is waived already"
            )));
        }
        Ok(env)
    }

    pub(crate) fn waivers(&self) -> super::Waivers {
        super::Waivers::new(self.home())
    }
}
