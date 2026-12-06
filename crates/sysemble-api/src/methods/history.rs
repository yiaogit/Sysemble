//! Operation-log query methods (`history.*`).
//!
//! These are the first two methods actually implemented by the runtime
//! skeleton, together with `hello`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::MethodParams;
use crate::envelope::Actor;

fn default_limit() -> u32 {
    100
}

// ---------------------------------------------------------------------------
// history.query
// ---------------------------------------------------------------------------

/// Parameters of `history.query`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryQueryParams {
    /// 只看某个工位的记录（匹配记录的 `target`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 只看某个方法的记录，例如 `env.exec`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// 只看这个时间之后的记录。接受 UTC 时间戳（`2026-12-01T00:00:00Z`）、
    /// 日期（`2026-12-01`）或相对时长（`90s`、`15m`、`2h`、`7d`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// 只看这个时间之前的记录（含这一刻）；写法同 `since`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// `ok` 只看成功的记录，`error` 只看不是 `ok` 的记录。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// 最多返回多少条（最近的在前，结果按时间升序排列）。默认 100，上限 1000。
    #[serde(default = "default_limit")]
    #[schemars(range(min = 1, max = 1000))]
    pub limit: u32,
}

impl MethodParams for HistoryQueryParams {
    fn example() -> Value {
        json!({"env": "dev", "limit": 10})
    }

    fn defaults() -> Value {
        json!({"limit": 100})
    }
}

/// One operation-log line (contract K11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryRecord {
    /// 全局递增序号。
    pub seq: u64,
    /// UTC 时间戳，毫秒精度。
    pub ts: String,
    pub session: String,
    pub actor: Actor,
    pub method: String,
    /// 受影响的工位名；没有则为空字符串。
    pub target: String,
    /// 参数规范化 JSON 的 SHA-256。
    pub params_sha256: String,
    /// 不含敏感内容的一句话。
    pub summary: String,
    /// `ok` 或错误码。
    pub result: String,
    pub duration_ms: u64,
    /// 请求返回的任务号；没有则为 `null`。
    pub job: Option<String>,
    /// 上一行的 `hash`；链首为 64 个 `0`。
    pub prev: String,
    /// 本行去掉 `hash` 后按字典序、无多余空白的 JSON 的 SHA-256。
    pub hash: String,
}

/// Result of `history.query`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryQueryResult {
    /// 匹配的记录，按 `seq` 升序。
    pub records: Vec<HistoryRecord>,
    /// 满足筛选条件的总数。
    pub matched: u64,
    /// 实际返回的条数。
    pub returned: u64,
    /// 是否因为 `limit` 截掉了较早的记录。
    pub truncated: bool,
}

// ---------------------------------------------------------------------------
// history.verify
// ---------------------------------------------------------------------------

/// Parameters of `history.verify`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryVerifyParams {}

impl MethodParams for HistoryVerifyParams {
    fn example() -> Value {
        json!({})
    }
}

/// The first place the chain breaks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryBreak {
    /// 操作记录文件名，例如 `2026-12.jsonl`。
    pub file: String,
    /// 行号，从 1 开始。
    pub line: u64,
    /// 人类可读的原因。
    pub reason: String,
}

/// Result of `history.verify`; the first break is reported, not every break.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryVerifyResult {
    pub ok: bool,
    /// 扫描的文件数。
    pub files: u64,
    /// 验证通过的行数（遇到断点则为断点之前的行数）。
    pub lines: u64,
    /// 第一处断点；链完好时为 `null`。
    pub first_break: Option<HistoryBreak>,
}
