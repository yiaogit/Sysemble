//! Workspace methods (`env.*`).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    BaseImageRef, Channels, CheckpointKind, EnvState, HelperStatus, MethodParams, NetworkMode,
    NodeRef, Owner, RepoMode, RepoStatus, SshAccess,
};
use crate::{is_env_var_name, ENV_VAR_PATTERN};

// ---------------------------------------------------------------------------
// env.up
// ---------------------------------------------------------------------------

/// Parameters of `env.up`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvUpParams {
    /// 工位名。省略时运行时从 `repo`（没给就用 `client.cwd`）的目录名规范化得到；这样得到的名字已经是另一个目录的工位时拒绝。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: Option<String>,
    /// 要挂载进工位的仓库目录（宿主路径，相对路径从 `client.cwd` 算）。省略时依次取 `env.yaml`、这台工位上次的设置、`client.cwd`。用户的家目录和它的上级目录一律拒绝。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// 可选的 `env.yaml` 路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// vCPU 数。省略时依次取 `env.yaml`、这台工位上次的设置、内置默认 4。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 8))]
    pub cpus: Option<u32>,
    /// 内存，单位 MiB。省略时依次取 `env.yaml`、这台工位上次的设置、内置默认 4096。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 2048, max = 16384))]
    pub memory_mb: Option<u64>,
    /// 仓库通道。省略时依次取这台工位上次的设置、内置默认 `rw`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_mode: Option<RepoMode>,
    /// 网络通道。省略时依次取这台工位上次的设置、内置默认 `on`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkMode>,
    /// 从一个节点另起一台，写成 `<工位>:<检查点>`（例如 `dev:c4`）。新工位的磁盘是那个检查点的写时复制克隆。
    /// 给了它：必须同时给 `name`；不能与 `file` 同用；`repo`、`cpus`、`memory_mb`、`repo_mode`、`network`
    /// 省略时取来源工位的；永远是新建，名字已被占用时拒绝（contract L12）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// 给工位一块显示（带桌面的工位，MH 契约 Q3）：`true` 是 1280×800，或写出
    /// `{width, height}`；`false` 是不要。省略时依次取 `env.yaml`、这台工位上次
    /// 的设置、关。`from` 另起的工位不沿用来源工位的：要就写出来。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayRequest>,
    /// 声音输出（设计 0029）：要有 `display`；没有麦克风。省略时依次取 `env.yaml`、这台工位上次的设置、关。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<bool>,
}

/// A display as it is asked for: the switch, or a size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DisplayRequest {
    /// `true`：1280×800；`false`：不要显示。
    Switch(bool),
    /// 写出大小。
    Size(DisplaySize),
}

/// The size of a workspace's display, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DisplaySize {
    /// 640 到 1920，偶数。
    #[schemars(range(min = 640, max = 1920))]
    pub width: u32,
    /// 480 到 1080，偶数。
    #[schemars(range(min = 480, max = 1080))]
    pub height: u32,
}

impl DisplaySize {
    /// What `display: true` means.
    pub const DEFAULT: DisplaySize = DisplaySize {
        width: 1280,
        height: 800,
    };

    /// Why this size is not taken, if it is not.
    pub fn problem(&self) -> Option<String> {
        let fits = (640..=1920).contains(&self.width) && (480..=1080).contains(&self.height);
        if fits && self.width.is_multiple_of(2) && self.height.is_multiple_of(2) {
            return None;
        }
        Some(format!(
            "a display of {}x{} is not offered: the width is an even number from 640 to 1920, \
             the height an even number from 480 to 1080",
            self.width, self.height
        ))
    }
}

impl DisplayRequest {
    /// The size asked for; `None`: no display.
    pub fn size(&self) -> Option<DisplaySize> {
        match self {
            DisplayRequest::Switch(false) => None,
            DisplayRequest::Switch(true) => Some(DisplaySize::DEFAULT),
            DisplayRequest::Size(size) => Some(*size),
        }
    }
}

/// The display of a workspace, in `env.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvDisplay {
    /// 起机时的画面宽度（基线），单位像素。
    pub width: u32,
    /// 起机时的画面高度（基线），单位像素。
    pub height: u32,
    /// 这台工位的窗口是否开着。先看 `window_known`：它是 `false` 时，这个值不代表现在。
    pub window_open: bool,
    /// 窗口是否全屏。
    pub fullscreen: bool,
    /// 客户机的分辨率是否跟随窗口的大小。现在恒为 `false`：窗口拉大时画面等比缩放。
    pub resizes: bool,
    /// 客户机当前画面的宽度，单位像素。
    pub current_width: u32,
    /// 客户机当前画面的高度，单位像素。
    pub current_height: u32,
    /// 窗口状态是否确认过。`false`：这一次没有问到，窗口的各项是最后一次收到的值。
    pub window_known: bool,
    /// 窗口的各项是什么时候的，UTC，毫秒精度。
    pub window_as_of: String,
}

impl EnvUpParams {
    /// The node named by `from`, when it is given and well formed.
    pub fn from_node(&self) -> Option<NodeRef> {
        self.from.as_deref().and_then(NodeRef::parse)
    }
}

impl MethodParams for EnvUpParams {
    fn example() -> Value {
        json!({"name": "dev"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(from) = params.get("from").and_then(Value::as_str) {
            if NodeRef::parse(from).is_none() {
                problems.push(
                    "/params/from: must be written <workspace>:<checkpoint>, for example dev:c4"
                        .to_string(),
                );
            }
            if params.get("file").is_some_and(|file| !file.is_null()) {
                problems.push(
                    "/params/from: cannot be combined with `file`; a workspace started from a \
                     node takes its configuration from the source workspace"
                        .to_string(),
                );
            }
            if params.get("name").is_none_or(Value::is_null) {
                problems.push(
                    "/params/from: needs `name`; a workspace started from a node is always a \
                     new one, and its name is not derived from a directory"
                        .to_string(),
                );
            }
        }
        // The switch or a size: the two shapes are told apart here, where
        // what is wrong with one can be said.
        match params.get("display") {
            None | Some(Value::Null) | Some(Value::Bool(_)) => {}
            Some(display @ Value::Object(_)) => {
                match serde_json::from_value::<DisplaySize>(display.clone()) {
                    Ok(size) => {
                        if let Some(problem) = size.problem() {
                            problems.push(format!("/params/display: {problem}"));
                        }
                    }
                    Err(_) => problems.push(
                        "/params/display: a size is written {\"width\": W, \"height\": H}, \
                         both whole numbers and nothing else"
                            .to_string(),
                    ),
                }
            }
            Some(_) => problems.push(
                "/params/display: must be true, false, or a size {\"width\": W, \"height\": H}"
                    .to_string(),
            ),
        }
        problems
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
pub struct EnvListParams {
    /// 把已归档的工位也列出来。默认不列（contract L12）。
    #[serde(default)]
    pub all: bool,
}

impl MethodParams for EnvListParams {
    fn example() -> Value {
        json!({})
    }

    fn defaults() -> Value {
        json!({"all": false})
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
    /// 是否挂起着（内存存在文件里）；没有挂起时没有这一项，`state` 是 `stopped`。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suspended: bool,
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
    /// 主盘的大小，字节（不是它占用的）；盘文件读不到时没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_bytes: Option<u64>,
    /// 主盘的文件在宿主上实际占了多少，字节；没写过的地方不占。与镜像、冻结点共用的块也算在内，所以几份加起来会比真占的多。盘文件读不到时没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_used_bytes: Option<u64>,
    pub repo: RepoStatus,
    pub channels: Channels,
    pub image: String,
    pub image_dir: String,
    pub mac: String,
    pub base: BaseImageRef,
    pub ssh: SshAccess,
    pub helper: HelperStatus,
    pub warnings: Vec<String>,
    /// 最近一次用户接管（与交还）；这台工位没有被接管过时为 `null`。冻结点
    /// 不含仓库目录：仓库动没动，看两个冻结点各自记下的提交号。
    #[serde(default)]
    pub handover: Option<HandoverInfo>,
    /// 这台工位的显示；没开 `display` 的工位没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<EnvDisplay>,
    /// 声明的计数（`claim.list` 的 `counts`）；没有未撤回的声明时没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claims: Option<super::ClaimCounts>,
    /// 这台工位有声音输出；没有时没有这一项。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sound: bool,
    /// 现在开着的、进这台工位的转发（不含它名下被测机的）；没有时没有这一项。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forwards: Vec<super::ForwardInfo>,
    /// 这台工位是否挂起着，以及能不能挂起。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspend: Option<super::SuspendStatus>,
}

// ---------------------------------------------------------------------------
// env.frame
// ---------------------------------------------------------------------------

/// Parameters of `env.frame`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvFrameParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 只取一块：`x,y,宽,高`，单位是帧的像素。不给就是整帧。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[0-9]+,[0-9]+,[0-9]+,[0-9]+$"))]
    pub region: Option<String>,
    /// 整数倍放大（最近邻），1 到 4，默认 1。先裁剪，再放大。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 4))]
    pub scale: Option<u32>,
}

impl MethodParams for EnvFrameParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `env.frame`: the same shape as `target.frame`'s.
pub type EnvFrameResult = super::TargetFrameResult;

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
    /// 环节名。给了它，这个检查点就是一个里程碑（`kind: milestone`）；规则同工位名（contract L12）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub stage: Option<String>,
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
    /// 这个检查点是怎么来的：带 `stage` 的是 `milestone`，不带的是 `manual`。
    pub kind: CheckpointKind,
    /// 环节名；只有里程碑有。
    pub stage: Option<String>,
    /// 打点时仓库的提交号；取不到时为 `null`（contract L12）。
    pub repo_commit: Option<String>,
    /// 打点时仓库有没有未提交的改动；取不到时为 `null`。
    pub repo_dirty: Option<bool>,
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
    /// 这个节点建立时记录的仓库提交号；当时没取到为 `null`。恢复不会把仓库退回到它。
    pub repo_commit: Option<String>,
    /// 这个节点建立时仓库有没有未提交的改动；当时没取到为 `null`。
    pub repo_dirty: Option<bool>,
    /// 固定的一句说明：恢复的是磁盘，仓库没有回退（`RESTORE_REPO_NOTE`）。
    pub repo_note: String,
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
    /// 较晚的一侧（命令行 `--to`）：一个已有的检查点。省略时比的是工位现在
    /// 的磁盘（先做一个临时检查点）；给了就只比较两个检查点，工位此刻是
    /// 什么样、在不在运行都不影响结果。只给它、不给 `from` 时，基准照省略
    /// `from` 的规则取（头，没有检查点时是基础镜像）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^c[0-9]+$"))]
    pub to: Option<String>,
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
    /// 较晚的一侧：`--to` 给出的检查点。没给时比的是工位现在的磁盘，运行时
    /// 为它做的临时快照不占检查点编号，因此这里是 `null`；差异结果里的
    /// `baseline` 说明实际比较的基准。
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
    /// 整体删除了才为 `true`。只归档时为 `false`。
    pub removed: bool,
    /// 这台工位有检查点仍被引用（被证据引用，或是别的工位的来源），所以只删了活盘和运行状态，
    /// 工位变为 `archived`（contract L12）。
    pub archived: bool,
    /// 归档时保留下来的检查点编号，按编号的数字顺序；整体删除时为空。
    pub kept_checkpoints: Vec<String>,
}

impl EnvRmResult {
    /// Everything is gone.
    pub fn removed(env: impl Into<String>) -> EnvRmResult {
        EnvRmResult {
            env: env.into(),
            removed: true,
            archived: false,
            kept_checkpoints: Vec::new(),
        }
    }

    /// Only the live disk and the running state are gone.
    pub fn archived(env: impl Into<String>, kept_checkpoints: Vec<String>) -> EnvRmResult {
        EnvRmResult {
            env: env.into(),
            removed: false,
            archived: true,
            kept_checkpoints,
        }
    }

    /// Exactly one of `removed` and `archived`; checkpoints are kept only
    /// when archiving, and archiving always keeps at least one.
    pub fn is_well_formed(&self) -> bool {
        self.removed != self.archived && self.archived != self.kept_checkpoints.is_empty()
    }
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
// env.window
// ---------------------------------------------------------------------------

/// What `env.window` and `target.window` do with the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowAction {
    Open,
    Close,
}

/// Parameters of `env.window` (MV contract 2.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvWindowParams {
    /// 工位名。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: String,
    /// `open`：打开窗口，已经开着就提到最前；`close`：收起窗口。
    pub action: WindowAction,
    /// 进入（`true`）或退出（`false`）全屏；只能和 `open` 一起给。不给时，新开的窗口不全屏，开着的窗口不变。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen: Option<bool>,
}

impl MethodParams for EnvWindowParams {
    fn example() -> Value {
        json!({"env": "dev", "action": "open"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        window_param_problems(params)
    }
}

/// The rule between the fields of `env.window` and `target.window`: closing
/// says nothing about full screen.
pub(super) fn window_param_problems(params: &Value) -> Vec<String> {
    let closing = params.get("action").and_then(Value::as_str) == Some("close");
    let fullscreen = params
        .get("fullscreen")
        .is_some_and(|value| !value.is_null());
    if closing && fullscreen {
        vec!["/params/fullscreen: only goes with `action: open`".to_string()]
    } else {
        Vec::new()
    }
}

/// Result of `env.window`: the window after the command, as the helper
/// reported it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvWindowResult {
    /// 窗口是否开着。
    pub open: bool,
    /// 窗口是否全屏。
    pub fullscreen: bool,
    /// 客户机的分辨率是否跟随窗口的大小。现在恒为 `false`：窗口拉大时画面等比缩放。
    pub resizes: bool,
    /// 客户机当前画面的宽度，单位像素。
    pub width: u32,
    /// 客户机当前画面的高度，单位像素。
    pub height: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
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

/// Result of `env.takeover` (design 0021 §2.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvTakeoverResult {
    pub env: String,
    pub owner: Owner,
    /// 接管前的冻结点：工具在把控制权交给用户之后打的检查点。没打成时为
    /// `null`，原因在 `warnings`；已经是用户在控制时再接管也为 `null`。
    #[serde(default)]
    pub checkpoint: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Parameters of `env.handback`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvHandbackParams {
    /// 工位名。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: String,
    /// 撤回：把工位的磁盘恢复到接管前的冻结点再交还（工位会重启；仓库
    /// 目录不回退）。用户在控制期间的改动留在交还时的冻结点里。
    #[serde(default)]
    pub discard: bool,
}

impl MethodParams for EnvHandbackParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `env.handback` (design 0021 §2.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvHandbackResult {
    pub env: String,
    pub owner: Owner,
    /// 交还时的冻结点；没打成、或者本来就不是用户在控制时为 `null`。
    #[serde(default)]
    pub checkpoint: Option<String>,
    /// 是否撤回了用户的改动。
    #[serde(default)]
    pub discarded: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// 声明的计数（`claim.list` 的 `counts`）；没有未撤回的声明时没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claims: Option<super::ClaimCounts>,
}

/// One time the user took a workspace over and (later) handed it back
/// (design 0021 §2.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoverInfo {
    /// 用户接管的时间，UTC，毫秒精度。
    pub taken_at: String,
    /// 交还的时间；还没交还时为 `null`。
    pub returned_at: Option<String>,
    /// 接管前的冻结点；没打成时为 `null`。
    pub before: Option<String>,
    /// 交还时的冻结点；还没交还、或没打成时为 `null`。
    pub after: Option<String>,
    /// 交还时是否把磁盘恢复到了接管前（用户的改动不在工位上，在 `after` 里）。
    pub discarded: bool,
    /// 想知道用户改了什么时该执行的命令；撤回了、还没交还、或没有接管前
    /// 的冻结点时为 `null`。
    pub next: Option<String>,
}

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
    /// 这个检查点是怎么来的。M2 之前打的检查点没有这一项，读作 `manual`。
    pub kind: CheckpointKind,
    /// 环节名；只有里程碑有。
    pub stage: Option<String>,
    /// 打点时仓库的提交号；取不到时为 `null`。
    pub repo_commit: Option<String>,
    /// 打点时仓库有没有未提交的改动；取不到时为 `null`。
    pub repo_dirty: Option<bool>,
}

#[cfg(test)]
mod node_param_tests {
    use super::*;

    #[test]
    fn a_display_is_asked_for_as_a_switch_or_a_size() {
        let on: EnvUpParams =
            serde_json::from_value(json!({"name": "dev", "display": true})).unwrap();
        assert_eq!(on.display.unwrap().size(), Some(DisplaySize::DEFAULT));
        let off: EnvUpParams = serde_json::from_value(json!({"display": false})).unwrap();
        assert_eq!(off.display.unwrap().size(), None);
        let sized: EnvUpParams =
            serde_json::from_value(json!({"display": {"width": 800, "height": 600}})).unwrap();
        assert_eq!(
            sized.display.unwrap().size(),
            Some(DisplaySize {
                width: 800,
                height: 600
            })
        );
        assert_eq!(
            serde_json::to_value(sized).unwrap()["display"],
            json!({"width": 800, "height": 600})
        );
        assert!(serde_json::from_value::<EnvUpParams>(json!({"display": "on"})).is_err());

        // What the checks say of each wrong shape and size.
        let said = |display: Value| EnvUpParams::semantic_checks(&json!({"display": display}));
        assert!(said(json!(true)).is_empty());
        assert!(said(json!({"width": 640, "height": 480})).is_empty());
        assert!(said(json!({"width": 1920, "height": 1080})).is_empty());
        for wrong in [
            json!({"width": 638, "height": 480}),
            json!({"width": 641, "height": 480}),
            json!({"width": 1280, "height": 1082}),
        ] {
            let problems = said(wrong.clone());
            assert_eq!(problems.len(), 1, "{wrong}");
            assert!(
                problems[0].starts_with("/params/display: a display of"),
                "{problems:?}"
            );
        }
        for wrong in [json!("on"), json!(1), json!([800, 600])] {
            assert!(
                said(wrong.clone())[0].contains("must be true, false, or a size"),
                "{wrong}"
            );
        }
        for wrong in [
            json!({"width": 800}),
            json!({"width": 800, "height": 600, "depth": 24}),
        ] {
            assert!(
                said(wrong.clone())[0].contains("a size is written"),
                "{wrong}"
            );
        }
    }

    fn up_problems(params: Value) -> Vec<String> {
        EnvUpParams::semantic_checks(&params)
    }

    #[test]
    fn up_from_needs_a_well_formed_node_a_name_and_no_file() {
        assert!(up_problems(json!({"name": "exp", "from": "dev:c4"})).is_empty());
        // Without `from` nothing changes for M1 callers.
        assert!(up_problems(json!({})).is_empty());
        assert!(up_problems(json!({"file": "env.yaml"})).is_empty());

        let malformed = up_problems(json!({"name": "exp", "from": "dev"}));
        assert_eq!(malformed.len(), 1, "{malformed:?}");
        assert!(malformed[0].starts_with("/params/from:"));

        let with_file = up_problems(json!({"name": "exp", "from": "dev:c4", "file": "env.yaml"}));
        assert_eq!(with_file.len(), 1, "{with_file:?}");
        assert!(with_file[0].contains("`file`"));

        let no_name = up_problems(json!({"from": "dev:c4"}));
        assert_eq!(no_name.len(), 1, "{no_name:?}");
        assert!(no_name[0].contains("`name`"));

        // All three at once are all reported.
        assert_eq!(
            up_problems(json!({"from": "nope", "file": "env.yaml"})).len(),
            3
        );
    }

    #[test]
    fn up_from_is_exposed_as_a_node() {
        let params: EnvUpParams =
            serde_json::from_value(json!({"name": "exp", "from": "dev:c4"})).unwrap();
        assert_eq!(params.from_node(), Some(NodeRef::new("dev", "c4")));
        let none: EnvUpParams = serde_json::from_value(json!({"name": "dev"})).unwrap();
        assert_eq!(none.from_node(), None);
        // Serialising a request without `from` does not add the key.
        assert!(serde_json::to_value(&none).unwrap().get("from").is_none());
    }

    #[test]
    fn list_all_defaults_to_false() {
        let params: EnvListParams = serde_json::from_value(json!({})).unwrap();
        assert!(!params.all);
        let all: EnvListParams = serde_json::from_value(json!({"all": true})).unwrap();
        assert!(all.all);
        assert_eq!(EnvListParams::defaults(), json!({"all": false}));
    }

    #[test]
    fn rm_results_are_either_removed_or_archived() {
        let removed = EnvRmResult::removed("dev");
        assert!(removed.is_well_formed());
        assert!(removed.removed && !removed.archived && removed.kept_checkpoints.is_empty());
        let archived = EnvRmResult::archived("dev", vec!["c1".into(), "c4".into()]);
        assert!(archived.is_well_formed());
        assert!(!archived.removed && archived.archived);
        // Neither, both, or archived with nothing kept are not results.
        for (removed, archived, kept) in [
            (false, false, vec![]),
            (true, true, vec!["c1".to_string()]),
            (false, true, vec![]),
            (true, false, vec!["c1".to_string()]),
        ] {
            let bad = EnvRmResult {
                env: "dev".into(),
                removed,
                archived,
                kept_checkpoints: kept,
            };
            assert!(!bad.is_well_formed(), "{bad:?}");
        }
    }

    #[test]
    fn a_checkpoint_stage_follows_the_workspace_name_rule() {
        let spec = crate::find("env.checkpoint").unwrap();
        assert!(
            crate::validate::check_params(spec, &json!({"env": "dev", "stage": "kernel"}))
                .is_empty()
        );
        let problems =
            crate::validate::check_params(spec, &json!({"env": "dev", "stage": "Kernel 6"}));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("/params/stage"), "{problems:?}");
    }
}

#[cfg(test)]
mod window_param_tests {
    use super::*;
    use crate::validate::check_params;

    fn problems(method: &str, params: &Value) -> Vec<String> {
        check_params(crate::find(method).expect(method), params)
    }

    #[test]
    fn both_window_methods_take_open_and_close_and_full_screen_only_with_open() {
        for (method, extra) in [
            ("env.window", json!({})),
            ("target.window", json!({})),
            ("target.window", json!({"name": "t1"})),
        ] {
            let with = |fields: Value| {
                let mut params = json!({"env": "dev"});
                for part in [&extra, &fields] {
                    for (key, value) in part.as_object().unwrap() {
                        params[key] = value.clone();
                    }
                }
                params
            };
            for good in [
                json!({"action": "open"}),
                json!({"action": "open", "fullscreen": true}),
                json!({"action": "open", "fullscreen": false}),
                json!({"action": "close"}),
            ] {
                let params = with(good);
                assert_eq!(problems(method, &params), Vec::<String>::new(), "{params}");
            }
            for (bad, word) in [
                (json!({}), "missing required field `action`"),
                (json!({"action": null}), "/params/action"),
                (json!({"action": "toggle"}), "/params/action"),
                (json!({"action": true}), "/params/action"),
                (
                    json!({"action": "open", "fullscreen": "yes"}),
                    "/params/fullscreen",
                ),
                (
                    json!({"action": "open", "fullscreen": 1}),
                    "/params/fullscreen",
                ),
                (
                    json!({"action": "close", "fullscreen": true}),
                    "/params/fullscreen",
                ),
                (
                    json!({"action": "close", "fullscreen": false}),
                    "/params/fullscreen",
                ),
                (json!({"action": "open", "title": "x"}), "/params/title"),
                (json!({"action": "open", "env": 3}), "/params/env"),
                (json!({"action": "open", "env": "No Such"}), "/params/env"),
            ] {
                let params = with(bad);
                let found = problems(method, &params);
                assert!(
                    found.iter().any(|problem| problem.contains(word)),
                    "{method} {params}: {found:?}"
                );
            }
            let found = problems(method, &json!({"action": "open"}));
            assert!(
                found.iter().any(|problem| problem.contains("`env`")),
                "{found:?}"
            );
        }
        // Only a target has a name, and it is text.
        assert!(!problems(
            "env.window",
            &json!({"env": "dev", "action": "open", "name": "t1"})
        )
        .is_empty());
        assert!(!problems(
            "target.window",
            &json!({"env": "dev", "action": "open", "name": 1})
        )
        .is_empty());
    }

    #[test]
    fn the_window_methods_are_the_users_own_and_have_no_command_line_entry() {
        for method in ["env.window", "target.window"] {
            let spec = crate::find(method).expect(method);
            assert!(spec.requires_user, "{method}");
            assert!(!spec.read_only, "{method}");
            assert!(spec.cli.is_none() && spec.cli_args.is_empty(), "{method}");
            assert_eq!(spec.target_param, Some("env"), "{method}");
        }
    }

    #[test]
    fn a_window_result_leaves_out_warnings_it_does_not_have() {
        let result = EnvWindowResult {
            open: true,
            fullscreen: false,
            resizes: false,
            width: 1280,
            height: 800,
            warnings: Vec::new(),
        };
        let value = serde_json::to_value(&result).unwrap();
        assert_eq!(
            value,
            json!({"open": true, "fullscreen": false, "resizes": false, "width": 1280, "height": 800})
        );
        assert_eq!(
            serde_json::from_value::<EnvWindowResult>(value).unwrap(),
            result
        );
    }
}
