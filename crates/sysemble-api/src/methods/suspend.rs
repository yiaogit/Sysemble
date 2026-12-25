//! `env.suspend` and `target.suspend` (design 0028): a machine kept with its
//! memory, and what the status methods say of it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::MethodParams;

/// What `env.suspend` and `target.suspend` do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SuspendAction {
    /// Keep the memory in a file and end the machine.
    Suspend,
    /// Go on from the kept memory.
    Resume,
    /// Drop the kept memory: the machine is stopped.
    Discard,
}

/// Parameters of `env.suspend` (design 0028 §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvSuspendParams {
    /// 工位名。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: String,
    /// `suspend`：把内存存进文件，机器结束；`resume`：从存下的内存继续；`discard`：丢弃存下的内存，机器成为停着的。
    pub action: SuspendAction,
}

impl MethodParams for EnvSuspendParams {
    fn example() -> Value {
        json!({"env": "dev", "action": "suspend"})
    }
}

/// Parameters of `target.suspend` (design 0028 §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetSuspendParams {
    /// 工位名。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: String,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `suspend`：把内存存进文件，机器结束；`resume`：从存下的内存继续；`discard`：丢弃存下的内存，机器成为停着的。
    pub action: SuspendAction,
}

impl MethodParams for TargetSuspendParams {
    fn example() -> Value {
        json!({"env": "dev", "action": "suspend"})
    }
}

/// Result of `env.suspend`: the machine after the action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvSuspendResult {
    /// 这台机器现在是否挂起着。
    pub suspended: bool,
    /// 挂起的时刻，UTC，毫秒精度；没有挂起时没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// 存下的内存文件的大小，单位字节；没有挂起时没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// 这次操作用了多少毫秒。
    pub ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Result of `target.suspend`: the same shape as `env.suspend`'s.
pub type TargetSuspendResult = EnvSuspendResult;

/// Whether a machine is suspended, and whether it can be, in `env.status`
/// and `target.status`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SuspendStatus {
    /// 这台机器现在是否挂起着。
    pub suspended: bool,
    /// 挂起的时刻，UTC，毫秒精度；没有挂起时没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// 存下的内存文件的大小，单位字节；没有挂起时没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// 这台机器能不能挂起。没有这一项表示不知道：机器没在运行，只有运行着的辅助进程能回答。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported: Option<bool>,
    /// 只在挂起着时有：能不能在这里继续。`false`：宿主、系统、辅助进程或机器的配置变了，只能丢弃。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumable: Option<bool>,
    /// 不能挂起、不能继续或不知道的原因；其他时候没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
