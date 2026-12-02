//! System methods: `hello`, `gc`, `doctor`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::MethodParams;

// ---------------------------------------------------------------------------
// hello
// ---------------------------------------------------------------------------

/// Parameters of `hello` (empty).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelloParams {}

impl MethodParams for HelloParams {
    fn example() -> Value {
        json!({})
    }
}

/// Result of `hello`. `ready` is false until the recovery inventory is done;
/// every other method then returns `SYSEMBLE_NOT_READY` (contract K3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelloResult {
    /// 协议版本；当前为 1。
    pub protocol: u32,
    /// 运行时版本。
    pub app_version: String,
    /// 是否已经恢复完清单，可以处理 `hello` 以外的方法。
    pub ready: bool,
}

// ---------------------------------------------------------------------------
// gc
// ---------------------------------------------------------------------------

/// Parameters of `gc` (design 0005 §11.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GcParams {
    /// 只列出会删什么，不真的删。
    #[serde(default)]
    pub dry_run: bool,
}

impl MethodParams for GcParams {
    fn example() -> Value {
        json!({"dry_run": true})
    }

    fn defaults() -> Value {
        json!({"dry_run": false})
    }
}

/// What kind of object `gc` reclaimed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GcKind {
    Runner,
    Job,
    Checkpoint,
    Artifact,
    /// An entry removed from `net/leases.json`.
    Lease,
    /// A temporary file or directory left by an interrupted operation.
    Temp,
    /// A `workspaces/<name>/` directory without `workspace.json`.
    WorkspaceDir,
    /// A stale SSH control socket.
    Socket,
}

/// One reclaimed (or reclaimable) object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GcItem {
    pub kind: GcKind,
    /// 对象标识（目录名、任务号或摘要）。
    pub id: String,
    pub bytes: u64,
    /// 被删除（或将被删除）的路径；`--dry-run` 时也给出。
    pub path: Option<String>,
}

/// Something `gc` deliberately left alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GcSkipped {
    /// Object identifier (workspace name, runner id, ...).
    pub id: String,
    /// Why it was not touched.
    pub reason: String,
}

/// Result of `gc`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GcResult {
    pub dry_run: bool,
    pub removed: Vec<GcItem>,
    pub bytes_freed: u64,
    /// Objects that looked reclaimable but were left alone, with the reason.
    #[serde(default)]
    pub skipped: Vec<GcSkipped>,
}

// ---------------------------------------------------------------------------
// doctor
// ---------------------------------------------------------------------------

/// Parameters of `doctor` (empty).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoctorParams {}

impl MethodParams for DoctorParams {
    fn example() -> Value {
        json!({})
    }
}

/// One runtime-side check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoctorCheck {
    pub name: String,
    pub ok: bool,
    /// 人可读的细节；正常时也可以为空字符串。
    pub detail: String,
}

/// Result of the runtime half of `doctor`. The command line runs its local
/// checks itself and appends these (contract K4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoctorResult {
    pub checks: Vec<DoctorCheck>,
}
