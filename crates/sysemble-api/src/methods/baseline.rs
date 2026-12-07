//! Baselines (M4 contract Q8, revision 3; design 0019): checks shipped with
//! the app that a verdict runs after the agent's own, by name only.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::check::{Reason, Verdict};
use super::MethodParams;

/// `apiVersion` of a baseline's `baseline.yaml`.
pub const BASELINE_API_VERSION: &str = "sysemble.dev/baseline/v1";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineListParams {}

impl MethodParams for BaselineListParams {
    fn example() -> Value {
        json!({})
    }
}

/// One baseline, as `baseline.list` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineSummary {
    pub name: String,
    pub description: String,
    /// The names of its checks, in the order they are judged.
    pub checks: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineListResult {
    pub baselines: Vec<BaselineSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineShowParams {
    /// 基线的名字（照工位名的规则）。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
}

impl MethodParams for BaselineShowParams {
    fn example() -> Value {
        json!({"name": "minimal"})
    }
}

/// One check of a baseline, word for word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineCheckText {
    pub name: String,
    pub sha256: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineShowResult {
    pub name: String,
    pub description: String,
    pub checks: Vec<BaselineCheckText>,
}

/// One baseline check's verdict in a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineCheckOutcome {
    pub name: String,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
    /// `None` when the check was not judged (revision 3).
    pub evidence: Option<String>,
}

/// A step of a baseline check that was neither `pass` nor `not_run`; step 0
/// is a whole check that was not judged (revision 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineDeviation {
    /// `<check>:<step>`.
    pub id: String,
    pub check: String,
    pub step: u32,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
}

/// What a verdict with a baseline adds to its result (Q8 item 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineRun {
    pub name: String,
    pub checks: Vec<BaselineCheckOutcome>,
    pub deviations: Vec<BaselineDeviation>,
}

/// On a baseline check's evidence: which job and baseline it was for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineLabel {
    pub job: String,
    pub name: String,
    pub check: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineResultParams {
    pub job: String,
}

impl MethodParams for BaselineResultParams {
    fn example() -> Value {
        json!({"job": "j0123456789"})
    }
}

/// An approved waiver of one deviation, for that one job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineWaiver {
    /// The agent's reason.
    pub reason: String,
    /// What the user wrote when approving.
    pub note: Option<String>,
    pub approved_at: String,
}

/// A deviation with its waiver, if it has one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineDeviationNow {
    pub id: String,
    pub check: String,
    pub step: u32,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
    pub waiver: Option<BaselineWaiver>,
}

/// `baseline.result`: the job's overall result now (Q8 item 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineResultResult {
    pub job: String,
    pub own_verdict: Verdict,
    pub checks: Vec<BaselineCheckOutcome>,
    pub deviations: Vec<BaselineDeviationNow>,
    pub overall: Verdict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineWaiveParams {
    pub job: String,
    /// 偏离的编号（`<基线检验名>:<步骤序号>`）。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}:[0-9]+$"))]
    pub deviation: String,
    /// 为什么这条偏离可以不算（至多 2000 字符）。
    #[schemars(length(min = 1, max = 2000))]
    pub reason: String,
}

impl MethodParams for BaselineWaiveParams {
    fn example() -> Value {
        json!({"job": "j0123456789", "deviation": "listeners:3", "reason": "the port is the service under test"})
    }
}

/// What an approved `baseline.waive` leaves as its job's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaselineWaiveResult {
    pub job: String,
    pub deviation: String,
    pub waived: bool,
}

/// The overall result (Q8 item 4): `pass` only when the agent's own check
/// passed and every deviation is waived; `fail` when it failed or a
/// deviation that failed is not waived; otherwise `inconclusive`.
pub fn overall_of(own: Verdict, deviations: &[BaselineDeviationNow]) -> Verdict {
    let open: Vec<&BaselineDeviationNow> = deviations
        .iter()
        .filter(|deviation| deviation.waiver.is_none())
        .collect();
    if own == Verdict::Fail || open.iter().any(|d| d.verdict == Verdict::Fail) {
        Verdict::Fail
    } else if own == Verdict::Pass && open.is_empty() {
        Verdict::Pass
    } else {
        Verdict::Inconclusive
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deviation(verdict: Verdict, waived: bool) -> BaselineDeviationNow {
        BaselineDeviationNow {
            id: "login:2".into(),
            check: "login".into(),
            step: 2,
            verdict,
            reason: None,
            waiver: waived.then(|| BaselineWaiver {
                reason: "r".into(),
                note: None,
                approved_at: "2026-12-07T10:00:00.000Z".into(),
            }),
        }
    }

    #[test]
    fn the_overall_result_follows_q8_item_4() {
        use Verdict::*;
        assert_eq!(overall_of(Pass, &[]), Pass);
        assert_eq!(overall_of(Pass, &[deviation(Fail, true)]), Pass);
        assert_eq!(overall_of(Pass, &[deviation(Fail, false)]), Fail);
        assert_eq!(
            overall_of(Pass, &[deviation(Inconclusive, false)]),
            Inconclusive
        );
        assert_eq!(overall_of(Fail, &[]), Fail);
        assert_eq!(overall_of(Fail, &[deviation(Fail, true)]), Fail);
        assert_eq!(overall_of(Inconclusive, &[]), Inconclusive);
        assert_eq!(overall_of(Inconclusive, &[deviation(Fail, false)]), Fail);
        assert_eq!(
            overall_of(
                Pass,
                &[deviation(Inconclusive, true), deviation(Fail, true)]
            ),
            Pass
        );
    }
}
