//! Background job methods (`job.*`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::MethodParams;

/// Job lifecycle state. Host-side jobs become `interrupted` after a runtime
/// restart (contract K8). A job waiting for the user's approval is
/// `awaiting_approval` (M4 contract Q4): not final, and a restart keeps it so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    AwaitingApproval,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
}

fn default_wait_seconds() -> u64 {
    60
}

// ---------------------------------------------------------------------------
// job.list
// ---------------------------------------------------------------------------

/// Parameters of `job.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobListParams {}

impl MethodParams for JobListParams {
    fn example() -> Value {
        json!({})
    }
}

/// One row of `job.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobSummary {
    pub job: String,
    /// Job kind, e.g. `env.up` or `env.exec --detach`.
    pub kind: String,
    pub state: JobState,
    /// Owning workspace, when the job belongs to one.
    pub env: Option<String>,
    pub created_at: String,
}

/// Result of `job.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobListResult {
    pub jobs: Vec<JobSummary>,
}

// ---------------------------------------------------------------------------
// job.status
// ---------------------------------------------------------------------------

/// Parameters of `job.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobStatusParams {
    /// 任务号。
    #[schemars(regex(pattern = "^j[a-z0-9]{10}$"))]
    pub job: String,
}

impl MethodParams for JobStatusParams {
    fn example() -> Value {
        json!({"job": "j0123456789"})
    }
}

/// Log locations for a job (contract K8). For a job that runs in a
/// workspace, both paths are inside the guest. For a host job, they are
/// files in the runtime directory written when the job ends (they may not
/// exist before then); their content is the same as `job.logs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobLogRefs {
    pub stdout: String,
    pub stderr: String,
}

/// Result of `job.status` (`job.list` rows plus timings, result and logs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobStatusResult {
    pub job: String,
    pub kind: String,
    pub state: JobState,
    pub env: Option<String>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    /// Command exit code once a command job finished; `null` otherwise.
    /// A failed command has `exit_code: Some(n)` plus an `error` whose message
    /// names the status; a tool failure has no exit code. Clients can therefore
    /// distinguish a normally finished non-zero command from a tool error.
    pub exit_code: Option<i32>,
    /// Opaque job payload (for example the diff object produced by `env.diff`).
    pub result: Option<Value>,
    /// Structured failure when the job failed or was cancelled/interrupted.
    /// Command jobs that exit non-zero also carry `exit_code`.
    pub error: Option<crate::ErrorBody>,
    pub logs: JobLogRefs,
}

// ---------------------------------------------------------------------------
// job.logs
// ---------------------------------------------------------------------------

/// Parameters of `job.logs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobLogsParams {
    /// 任务号。
    #[schemars(regex(pattern = "^j[a-z0-9]{10}$"))]
    pub job: String,
    /// 每路输出保留的最后多少行；省略时用运行时默认上限。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub tail: Option<u32>,
}

impl MethodParams for JobLogsParams {
    fn example() -> Value {
        json!({"job": "j0123456789", "tail": 50})
    }
}

/// Result of `job.logs`. Both streams are always returned separately.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobLogsResult {
    pub job: String,
    /// 标准输出的尾部（非法 UTF-8 用替换字符呈现）。
    pub stdout: String,
    /// 标准错误的尾部（非法 UTF-8 用替换字符呈现）。
    pub stderr: String,
    /// 原始 stdout 不是合法 UTF-8 时，尾部那一段的 base64。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_b64: Option<String>,
    /// 原始 stderr 不是合法 UTF-8 时，尾部那一段的 base64。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_b64: Option<String>,
    /// 标准输出被截掉的字节数。
    pub stdout_dropped_bytes: u64,
    /// 标准错误被截掉的字节数。
    pub stderr_dropped_bytes: u64,
}

// ---------------------------------------------------------------------------
// job.wait
// ---------------------------------------------------------------------------

/// Parameters of `job.wait`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobWaitParams {
    /// 任务号。
    #[schemars(regex(pattern = "^j[a-z0-9]{10}$"))]
    pub job: String,
    /// 最多等多少秒；超时不取消任务（contract K8）。
    #[serde(default = "default_wait_seconds")]
    #[schemars(range(min = 1))]
    pub timeout_s: u64,
}

impl MethodParams for JobWaitParams {
    fn example() -> Value {
        json!({"job": "j0123456789"})
    }

    fn defaults() -> Value {
        json!({"timeout_s": 60})
    }
}

/// Result of `job.wait`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobWaitResult {
    pub job: String,
    pub state: JobState,
    pub exit_code: Option<i32>,
    /// 任务自己的结果对象；种类不同，内容不同。
    pub result: Option<Value>,
    /// 失败、取消或中断时的错误对象；命令型任务另有 `exit_code`。
    pub error: Option<crate::ErrorBody>,
}

// ---------------------------------------------------------------------------
// job.cancel
// ---------------------------------------------------------------------------

/// Parameters of `job.cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobCancelParams {
    /// 任务号。
    #[schemars(regex(pattern = "^j[a-z0-9]{10}$"))]
    pub job: String,
}

impl MethodParams for JobCancelParams {
    fn example() -> Value {
        json!({"job": "j0123456789"})
    }
}

/// Result of `job.cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobCancelResult {
    pub job: String,
    pub state: JobState,
}
