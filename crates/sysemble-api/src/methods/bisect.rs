//! Regression bisection (`bisect.run`, M3 contract N13).
//!
//! Given a good and a bad commit, a build command and a check definition,
//! the tool finds the first commit on the first-parent line between them
//! whose sealed verdict fails. The check definition and its target
//! definitions are read once and held fixed; what each step builds is read
//! from that step's source directory. Registered with its handler in work
//! package M3-8.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::target::is_work_relative_path;
use super::{MethodParams, Reason, Verdict};

/// At most this many candidates between the good and the bad commit (N13).
pub const BISECT_CANDIDATES_MAX: usize = 10_000;

/// At most this many verdicts in one bisection, the two ends included
/// (N13).
pub const BISECT_VERDICTS_MAX: u32 = 64;

/// Default limit of one build, in seconds; the range is 1 to
/// [`BISECT_BUILD_TIMEOUT_MAX_S`] (N13).
pub const BISECT_BUILD_TIMEOUT_DEFAULT_S: u64 = 3600;
pub const BISECT_BUILD_TIMEOUT_MAX_S: u64 = 86_400;

/// The last bytes of a build's output kept in the result (N13).
pub const BISECT_BUILD_OUTPUT_MAX: usize = 64 * 1024;

/// Where each step's source directory is, under the shared directory:
/// `.sysemble/bisect/<job>/src` (N13).
pub const BISECT_DIR: &str = ".sysemble/bisect";

/// Parameters of `bisect.run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BisectRunParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 好的提交（工位里 `git` 认得的写法）。
    pub good: String,
    /// 坏的提交；必须是好的那个的后代。
    pub bad: String,
    /// 构建命令，在工位里、在每一步的源码目录里用 `sh -c` 执行。
    pub build: String,
    /// 检验定义的路径，相对于工位的 `/work`；开始时读一次，此后不变。
    pub file: String,
    /// 每一步判定时的重复次数，1 到 100。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 100))]
    pub repeat: Option<u32>,
    /// 一次构建的时限，单位秒，1 到 86400，默认 3600。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 86400))]
    pub build_timeout: Option<u64>,
}

impl MethodParams for BisectRunParams {
    fn example() -> Value {
        json!({"env": "dev", "good": "v1.0", "bad": "main", "build": "make image", "file": "check.yaml"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(file) = params.get("file").and_then(Value::as_str) {
            if !is_work_relative_path(file) {
                problems.push(format!(
                    "/params/file: `{file}` must be a path under /work (not absolute, no `..`)"
                ));
            }
        }
        for field in ["good", "bad", "build"] {
            if params.get(field).and_then(Value::as_str) == Some("") {
                problems.push(format!("/params/{field}: must not be empty"));
            }
        }
        problems
    }
}

/// How one tested commit was classed (N13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BisectClass {
    Good,
    Bad,
    /// The build failed or timed out, or the verdict was inconclusive.
    Skipped,
}

/// One tested commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BisectStep {
    /// 工位里报上来的提交号；工具只当标签用。
    pub commit: String,
    /// 提交说明的第一行，工位里取的，至多 200 个字符。
    pub subject: String,
    /// 构建的退出码；超时或被信号结束时是 `null`。
    pub build_exit: Option<i32>,
    pub build_ms: u64,
    /// 构建输出的最后 64 KiB。
    pub build_output_tail: String,
    /// 判定的证据；没有判定（构建失败）时是 `null`。
    pub evidence: Option<String>,
    pub verdict: Option<Verdict>,
    pub reason: Option<Reason>,
    pub class: BisectClass,
    /// 这一步从开始（取提交说明）到归类的毫秒数（契约 N13 修订 4）。
    #[serde(default)]
    pub elapsed_ms: u64,
    /// 其中判定用的毫秒数：从等检验机到证据封存；没有判定时是 0。
    /// `elapsed_ms - build_ms - verdict_ms` 是二分在构建与判定之外的开销。
    #[serde(default)]
    pub verdict_ms: u64,
}

/// How a bisection ended (N13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BisectStatus {
    /// `first_bad` is the first bad commit, `last_good` the one before it.
    Found,
    /// Skipped commits are in the way; `first_bad` is the earliest that may
    /// be the first bad one and `last_good` the last known good.
    Ambiguous,
    /// The good end is not good, or the bad end is not bad.
    EndpointsInvalid,
    Cancelled,
}

/// The result of `bisect.run`, delivered as the job's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BisectResult {
    pub status: BisectStatus,
    pub first_bad: Option<String>,
    pub last_good: Option<String>,
    /// 还可能是第一个坏的那一段（`ambiguous` 时），按提交的先后。
    pub remaining: Vec<String>,
    /// 候选的个数（不含好的那个、含坏的那个）。
    pub candidates: u32,
    /// 按执行的先后。
    pub steps: Vec<BisectStep>,
    /// 源码目录没能删掉时写明原因；删掉了是 `null`。
    pub leftover: Option<String>,
}
