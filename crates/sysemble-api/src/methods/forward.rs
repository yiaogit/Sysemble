//! Port forwards from the host's loopback into a machine (design 0029):
//! `env.forward`, `target.forward`, `forward.list`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::MethodParams;

/// The one address a forward listens on. There is no parameter for it.
pub const FORWARD_HOST: &str = "127.0.0.1";

/// The lowest host port a forward may ask for: below it the host wants
/// privileges.
pub const FORWARD_HOST_PORT_MIN: u16 = 1024;

/// At most this many forwards into one machine.
pub const FORWARDS_PER_MACHINE: usize = 16;

/// Whether to open a forward or to close one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ForwardAction {
    Add,
    Remove,
}

/// Parameters of `env.forward` (design 0029 §2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvForwardParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// `add`：开一条转发；`remove`：收掉一条。
    pub action: ForwardAction,
    /// 客户机里的 TCP 端口；`add` 必须给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 65535))]
    pub guest_port: Option<u16>,
    /// 宿主 `127.0.0.1` 上的端口：0 或不写由系统分配，否则 1024 到 65535。`remove` 必须给，按它找是哪一条。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 65535))]
    pub host_port: Option<u16>,
}

impl MethodParams for EnvForwardParams {
    fn example() -> Value {
        json!({"env": "dev", "action": "add", "guest_port": 8000, "host_port": 18000})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        forward_param_problems(params)
    }
}

/// Parameters of `target.forward`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetForwardParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `add`：开一条转发；`remove`：收掉一条。
    pub action: ForwardAction,
    /// 客户机里的 TCP 端口；`add` 必须给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 65535))]
    pub guest_port: Option<u16>,
    /// 宿主 `127.0.0.1` 上的端口：0 或不写由系统分配，否则 1024 到 65535。`remove` 必须给，按它找是哪一条。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0, max = 65535))]
    pub host_port: Option<u16>,
}

impl MethodParams for TargetForwardParams {
    fn example() -> Value {
        json!({"env": "dev", "name": "main", "action": "add", "guest_port": 80})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        forward_param_problems(params)
    }
}

/// The rules between the fields of the two methods.
fn forward_param_problems(params: &Value) -> Vec<String> {
    let port = |field: &str| params.get(field).and_then(Value::as_u64);
    let mut problems = Vec::new();
    match params.get("action").and_then(Value::as_str) {
        Some("add") => {
            if port("guest_port").is_none() {
                problems.push("/params/guest_port: needed with `action: add`".to_string());
            }
            if port("host_port")
                .is_some_and(|port| port != 0 && port < u64::from(FORWARD_HOST_PORT_MIN))
            {
                problems.push(format!(
                    "/params/host_port: 0 (assigned) or {FORWARD_HOST_PORT_MIN} to 65535"
                ));
            }
        }
        Some("remove") if port("host_port").is_none_or(|port| port == 0) => {
            problems.push(
                "/params/host_port: needed with `action: remove`, to say which forward".to_string(),
            );
        }
        _ => {}
    }
    problems
}

/// Who asked for a forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ForwardBy {
    Agent,
    User,
}

/// One forward that is open now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ForwardInfo {
    pub env: String,
    /// 被测机名；工位自己的转发是 `null`。
    pub target: Option<String>,
    /// 恒为 `127.0.0.1`。
    pub host: String,
    pub host_port: u16,
    pub guest_port: u16,
    /// 什么时候开的，UTC。
    pub since: String,
    /// 谁要的。
    pub by: ForwardBy,
}

/// Result of `env.forward` and `target.forward`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ForwardResult {
    /// 开的（或收掉的）那一条。
    pub forward: ForwardInfo,
    /// `false`：`add` 时已经有完全相同的一条，什么也没做。
    pub changed: bool,
}

/// Parameters of `forward.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ForwardListParams {
    /// 只列这台工位（和它名下被测机）的；省略时列全部。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

impl MethodParams for ForwardListParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `forward.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ForwardListResult {
    pub forwards: Vec<ForwardInfo>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ports_each_action_needs() {
        let problems = |value: Value| forward_param_problems(&value).len();
        assert_eq!(problems(json!({"action": "add", "guest_port": 80})), 0);
        assert_eq!(
            problems(json!({"action": "add", "guest_port": 80, "host_port": 0})),
            0
        );
        assert_eq!(problems(json!({"action": "add"})), 1);
        assert_eq!(
            problems(json!({"action": "add", "guest_port": 80, "host_port": 80})),
            1
        );
        assert_eq!(problems(json!({"action": "remove", "host_port": 18000})), 0);
        assert_eq!(problems(json!({"action": "remove"})), 1);
        assert_eq!(problems(json!({"action": "remove", "host_port": 0})), 1);
    }

    #[test]
    fn there_is_no_way_to_name_an_address() {
        for field in ["host", "address", "bind"] {
            let mut params = EnvForwardParams::example();
            params[field] = json!("0.0.0.0");
            assert!(
                serde_json::from_value::<EnvForwardParams>(params).is_err(),
                "{field}"
            );
        }
    }
}
