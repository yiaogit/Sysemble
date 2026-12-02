//! Workspace methods (`env.*`).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    BaseImageRef, Channels, EnvState, HelperStatus, MethodParams, NetworkMode, Owner, RepoMode,
    RepoStatus, SshAccess,
};
use crate::{is_env_var_name, ENV_VAR_PATTERN};

// ---------------------------------------------------------------------------
// env.up
// ---------------------------------------------------------------------------

/// Parameters of `env.up`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvUpParams {
    /// 工位名。省略时运行时从 `repo`（没给就用 `client.cwd`）的目录名规范化得到。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: Option<String>,
    /// 要挂载进工位的仓库目录（宿主路径）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// 可选的 `env.yaml` 路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// vCPU 数。省略时依次取 `env.yaml`、内置默认 4。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 8))]
    pub cpus: Option<u32>,
    /// 内存，单位 MiB。省略时依次取 `env.yaml`、内置默认 4096。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 2048, max = 16384))]
    pub memory_mb: Option<u64>,
    /// 仓库通道。省略时依次取 `env.yaml`、内置默认 `rw`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_mode: Option<RepoMode>,
    /// 网络通道。省略时依次取 `env.yaml`、内置默认 `on`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkMode>,
}

impl MethodParams for EnvUpParams {
    fn example() -> Value {
        json!({"name": "dev"})
    }
}

/// Result of `env.up`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvUpResult {
    /// 耗时操作的任务号；命令行 `--wait` 通过 `job.wait` 等待它。
    pub job: String,
    /// 工位名；名字留给运行时推导时可能是 `null`，以任务结果为准。
    pub name: Option<String>,
}

// ---------------------------------------------------------------------------
// env.list
// ---------------------------------------------------------------------------

/// Parameters of `env.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvListParams {}

impl MethodParams for EnvListParams {
    fn example() -> Value {
        json!({})
    }
}

/// One row of `env.list` (contract K4: name, state, address, control,
/// creating session, memory).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvListItem {
    pub name: String,
    pub state: EnvState,
    /// 固定网卡地址；未分配时为 `null`。
    pub address: Option<String>,
    pub owner: Owner,
    /// 创建它的会话标识。
    pub session: String,
    pub memory_mb: u64,
}

/// Result of `env.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvListResult {
    pub envs: Vec<EnvListItem>,
    /// 只读查询遇到 helper 暂时无响应时的说明；状态来自最近一次记录。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// env.status
// ---------------------------------------------------------------------------

/// Workspace selector: omitted means "this session's only workspace".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvStatusParams {
    /// 工位名；省略时如果本会话只有一个工位就用它，否则报参数错误并列出候选。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
}

impl MethodParams for EnvStatusParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `env.status`: M0 `env.json`/`state.json` fields plus the K2
/// workspace fields (`address`, `channels`, `session`, `created_at`, `owner`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvStatusResult {
    pub name: String,
    pub id: String,
    pub state: EnvState,
    pub ready: bool,
    /// 固定网卡地址；未分配时为 `null`（contract K6）。
    pub address: Option<String>,
    pub owner: Owner,
    pub session: String,
    pub created_at: Option<String>,
    pub cpus: u32,
    pub memory_mb: u64,
    pub repo: RepoStatus,
    pub channels: Channels,
    pub image: String,
    pub image_dir: String,
    pub mac: String,
    pub base: BaseImageRef,
    pub ssh: SshAccess,
    pub helper: HelperStatus,
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// env.inspect
// ---------------------------------------------------------------------------

/// Parameters of `env.inspect`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvInspectParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
}

impl MethodParams for EnvInspectParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// System and architecture part of `env.inspect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectSystem {
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub hostname: String,
}

/// One listening socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectPort {
    pub address: String,
    pub port: u16,
    /// Owning process when the guest can tell; otherwise `null`.
    pub process: Option<String>,
}

/// One mounted filesystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectDisk {
    pub mount: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// Memory summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectMemory {
    pub total_mb: u64,
    pub available_mb: u64,
}

/// A target machine and its boot stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectTarget {
    pub id: String,
    pub stage: String,
}

/// The most recent assertion result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectAssertion {
    pub ok: bool,
    pub at: String,
    pub summary: String,
}

/// Result of `env.inspect` (the fixed structure from design 0004 §5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvInspectResult {
    pub system: InspectSystem,
    pub uptime_s: u64,
    /// Units in a failed state; empty when the guest has no systemd or none failed.
    pub failed_units: Vec<String>,
    pub listening: Vec<InspectPort>,
    pub disks: Vec<InspectDisk>,
    pub memory: InspectMemory,
    pub targets: Vec<InspectTarget>,
    pub last_assertion: Option<InspectAssertion>,
    pub collected_at: String,
}

// ---------------------------------------------------------------------------
// env.exec
// ---------------------------------------------------------------------------

/// Parameters of `env.exec`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvExecParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
    /// 要执行的命令和参数。命令行写在 `--` 之后，但运行时只看到这个数组。
    #[schemars(length(min = 1))]
    pub argv: Vec<String>,
    /// 超时秒数；到点后由运行时计时并返回 `SYSEMBLE_TIMEOUT`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub timeout_s: Option<u64>,
    /// 额外环境变量。命令行 `--env K=V` 在这里是一个映射，不是键值对列表。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env_vars: BTreeMap<String, String>,
    /// `--detach`：创建任务并立刻返回任务号，而不是随连接结束。
    #[serde(default)]
    pub detach: bool,
}

impl MethodParams for EnvExecParams {
    fn example() -> Value {
        json!({"env": "dev", "argv": ["true"]})
    }

    fn defaults() -> Value {
        json!({"detach": false, "env_vars": {}})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(map) = params.get("env_vars").and_then(Value::as_object) {
            for key in map.keys() {
                if !is_env_var_name(key) {
                    problems.push(format!(
                        "/params/env_vars/{key}: key does not match pattern `{ENV_VAR_PATTERN}`"
                    ));
                }
            }
        }
        problems
    }
}

/// Result of `env.exec`. Output is delivered as `stdout`/`stderr` events
/// (contract K3, K7); the result carries the exit status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvExecResult {
    /// 远端命令的退出码；`detach` 时为 `null`。
    pub exit_code: Option<i32>,
    /// 执行耗时，毫秒。
    pub duration_ms: u64,
    /// `detach` 时创建的任务号；否则为 `null`。
    pub job: Option<String>,
}

// ---------------------------------------------------------------------------
// env.run
// ---------------------------------------------------------------------------

/// Parameters of `env.run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvRunParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
    /// 脚本内容。命令行读取文件或标准输入后把内容放在这里。
    /// 空脚本合法，结果是零步。
    pub script: String,
    /// 脚本来源，仅用于记录和报错：宿主路径或 `-`（标准输入）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

impl MethodParams for EnvRunParams {
    fn example() -> Value {
        json!({
            "env": "dev",
            "script": "#!/bin/sh\n#@step one\ntrue\n",
            "origin": "check.sh"
        })
    }
}

/// One step of an `env.run` script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunStep {
    /// `#@step <名字>` 里的名字。
    pub name: String,
    /// 这一步的退出码。
    pub exit_code: i32,
    /// 耗时，毫秒。
    pub duration_ms: u64,
    /// 标准输出的尾部（有上限）。
    pub stdout: String,
    /// 标准错误的尾部（有上限）。
    pub stderr: String,
    /// 原始标准输出不是合法 UTF-8 时，截断后那一段的 base64。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_b64: Option<String>,
    /// 原始标准错误不是合法 UTF-8 时，截断后那一段的 base64。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_b64: Option<String>,
    /// 标准输出被截掉的字节数。
    pub stdout_dropped_bytes: u64,
    /// 标准错误被截掉的字节数。
    pub stderr_dropped_bytes: u64,
}

/// Result of `env.run`. Steps run in order and stop at the first failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvRunResult {
    pub steps: Vec<RunStep>,
    /// 是否有一步失败；为真时后面的步骤没有执行。
    pub failed: bool,
}

// ---------------------------------------------------------------------------
// env.checkpoint / env.checkpoints
// ---------------------------------------------------------------------------

/// Parameters of `env.checkpoint`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvCheckpointParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
    /// 可选的说明文字。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl MethodParams for EnvCheckpointParams {
    fn example() -> Value {
        json!({"env": "dev", "label": "before-upgrade"})
    }
}

/// Result of `env.checkpoint`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvCheckpointResult {
    /// 检查点编号，`c` 加递增整数（contract K8）。
    pub checkpoint: String,
    /// 总耗时，毫秒。
    pub duration_ms: u64,
    /// 冻结阶段耗时，毫秒。
    pub freeze_ms: u64,
    /// 暂停阶段耗时，毫秒。
    pub pause_ms: u64,
    /// 克隆阶段耗时，毫秒。
    pub clone_ms: u64,
    /// 解冻（关闭冻结工具 stdin 并等它退出）阶段耗时，毫秒。
    pub thaw_ms: u64,
    /// 父检查点编号；第一个检查点为 `null`。
    pub parent: Option<String>,
}

/// Parameters of `env.checkpoints` (CLI: `env checkpoint list`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvCheckpointsParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
}

impl MethodParams for EnvCheckpointsParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `env.checkpoints`. The flat list carries `parent`, so callers can
/// render the tree; `checkpoints` is ordered by creation time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvCheckpointsResult {
    pub checkpoints: Vec<CheckpointInfo>,
}

// ---------------------------------------------------------------------------
// env.restore
// ---------------------------------------------------------------------------

/// Parameters of `env.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvRestoreParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
    /// 要恢复到的检查点编号。
    #[schemars(regex(pattern = "^c[0-9]+$"))]
    pub checkpoint: String,
}

impl MethodParams for EnvRestoreParams {
    fn example() -> Value {
        json!({"env": "dev", "checkpoint": "c1"})
    }
}

/// Result of `env.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvRestoreResult {
    pub env: String,
    pub checkpoint: String,
    pub state: EnvState,
    /// 恒为 `false`：恢复不保存内存，进程和运行中的服务都不会继续。
    pub memory_preserved: bool,
    /// 给人和 agent 看的一句话，命令行原样输出。
    pub note: String,
}

// ---------------------------------------------------------------------------
// env.reset
// ---------------------------------------------------------------------------

/// Parameters of `env.reset`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvResetParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
}

impl MethodParams for EnvResetParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `env.reset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvResetResult {
    pub env: String,
    pub state: EnvState,
}

// ---------------------------------------------------------------------------
// env.diff
// ---------------------------------------------------------------------------

/// Parameters of `env.diff`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvDiffParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
    /// 作为比较基准的检查点（命令行 `--from`）；省略时先做一个临时检查点。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^c[0-9]+$"))]
    pub from: Option<String>,
    /// `--full`：全量计算摘要。
    #[serde(default)]
    pub full: bool,
}

impl MethodParams for EnvDiffParams {
    fn example() -> Value {
        json!({"env": "dev", "from": "c1"})
    }
}

/// Result of `env.diff`: a job id; the diff payload is the job's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvDiffResult {
    pub job: String,
    /// 较早的检查点（命令行 `--from`）；基准是头或基础镜像时为 `null`。
    pub from: Option<String>,
    /// 较晚的一侧。运行时为这次差异做的临时快照不占检查点编号，因此这里
    /// 是 `null`；差异结果里的 `baseline` 说明实际比较的基准。
    pub to: Option<String>,
}

// ---------------------------------------------------------------------------
// env.down
// ---------------------------------------------------------------------------

/// Parameters of `env.down`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvDownParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
}

impl MethodParams for EnvDownParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `env.down` (idempotent).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvDownResult {
    pub env: String,
    pub state: EnvState,
}

// ---------------------------------------------------------------------------
// env.rm
// ---------------------------------------------------------------------------

/// Parameters of `env.rm`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvRmParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
}

impl MethodParams for EnvRmParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `env.rm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvRmResult {
    pub env: String,
    pub removed: bool,
}

// ---------------------------------------------------------------------------
// env.finish
// ---------------------------------------------------------------------------

/// Parameters of `env.finish`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvFinishParams {
    /// 要保留的工位名；其余本会话创建的工位会被关掉。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<String>,
}

impl MethodParams for EnvFinishParams {
    fn example() -> Value {
        json!({"keep": ["dev"]})
    }

    fn defaults() -> Value {
        json!({"keep": []})
    }
}

/// What `env.finish` did to one workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FinishAction {
    Kept,
    Stopped,
    Removed,
    Skipped,
    Failed,
}

/// One outcome of `env.finish`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FinishOutcome {
    pub env: String,
    pub action: FinishAction,
    /// 失败时的错误信息；其他情况为 `null`。
    pub error: Option<String>,
}

/// Result of `env.finish`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvFinishResult {
    pub outcomes: Vec<FinishOutcome>,
}

// ---------------------------------------------------------------------------
// env.takeover / env.handback
// ---------------------------------------------------------------------------

/// Parameters of `env.takeover`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvTakeoverParams {
    /// 工位名。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: String,
}

impl MethodParams for EnvTakeoverParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `env.takeover` / `env.handback`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvTakeoverResult {
    pub env: String,
    pub owner: Owner,
}

/// Parameters of `env.handback`; same shape as `env.takeover`.
pub type EnvHandbackParams = EnvTakeoverParams;
/// Result of `env.handback`; same shape as `env.takeover`.
pub type EnvHandbackResult = EnvTakeoverResult;

/// Checkpoint metadata (contract K8 `meta.json`, plus the parent link).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckpointInfo {
    /// 编号：`c` 加递增整数。
    pub id: String,
    /// 可选的说明。
    pub label: Option<String>,
    /// 父检查点编号；树根为 `null`。
    pub parent: Option<String>,
    /// 创建时间，UTC，毫秒精度。
    pub created_at: String,
    /// 是否是当前的头（最近一次做或恢复到的检查点）。
    pub head: bool,
    /// disk.img 的实占字节数。
    pub disk_bytes: u64,
}
