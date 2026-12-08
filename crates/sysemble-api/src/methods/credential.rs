//! Credentials (M4 contract Q7, Q13): registered in the app, kept in the
//! system keychain, attached to a workspace by the agent. No answer ever
//! carries a value.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{Auth, MethodParams};

/// What a credential is.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    /// An SSH private key; it never enters the workspace.
    Ssh,
    /// An HTTPS token, given to `git` in the workspace for its hosts only.
    Token,
}

impl CredentialKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CredentialKind::Ssh => "ssh",
            CredentialKind::Token => "token",
        }
    }
}

/// The most hosts one credential may be used for.
pub const CREDENTIAL_HOSTS_MAX: usize = 16;
/// The shortest token that is masked; a shorter one is refused, since
/// masking it would hide ordinary text.
pub const TOKEN_MIN_BYTES: usize = 8;
/// The longest value either kind may have.
pub const CREDENTIAL_VALUE_MAX_BYTES: usize = 16 * 1024;

// ---------------------------------------------------------------------------
// credential.list
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CredentialListParams {}

impl MethodParams for CredentialListParams {
    fn example() -> Value {
        json!({})
    }
}

/// One credential as `credential.list` gives it: never the value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CredentialInfo {
    pub name: String,
    pub kind: CredentialKind,
    pub hosts: Vec<String>,
    /// Workspaces it is attached to now, by name.
    pub attached_to: Vec<String>,
    pub added_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CredentialListResult {
    /// By name.
    pub credentials: Vec<CredentialInfo>,
}

// ---------------------------------------------------------------------------
// credential.add (the user, in the app)
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CredentialAddParams {
    /// 名字，照工位名的规则。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
    pub kind: CredentialKind,
    /// 允许用于的主机名，一到 16 个，精确匹配。
    #[schemars(length(min = 1, max = 16))]
    pub hosts: Vec<String>,
    /// 值：`ssh` 是 OpenSSH 格式、没有口令保护的私钥全文；`token` 是一行文字。
    /// 只经过进程内调用；记录里的摘要不含它。
    pub value: String,
    /// 必须是 `device_owner`（Q3 第 3 条）。
    #[serde(default)]
    pub auth: Option<Auth>,
}

// The value must never reach a log line through `{:?}`.
impl std::fmt::Debug for CredentialAddParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialAddParams")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("hosts", &self.hosts)
            .field("value", &"<hidden>")
            .field("auth", &self.auth)
            .finish()
    }
}

impl MethodParams for CredentialAddParams {
    fn example() -> Value {
        json!({"name": "forge", "kind": "token", "hosts": ["git.example.com"], "value": "example-token-value", "auth": "device_owner"})
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CredentialAddResult {
    pub name: String,
    pub kind: CredentialKind,
    pub hosts: Vec<String>,
}

// ---------------------------------------------------------------------------
// credential.rm (the user, in the app)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CredentialRmParams {
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
}

impl MethodParams for CredentialRmParams {
    fn example() -> Value {
        json!({"name": "forge"})
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CredentialRmResult {
    pub name: String,
    /// The workspaces it was taken off first.
    pub detached_from: Vec<String>,
}

// ---------------------------------------------------------------------------
// credential.attach / credential.detach (the agent)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CredentialAttachParams {
    /// 工位；省略时同 M1 的规则取本会话唯一的工位。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
}

impl MethodParams for CredentialAttachParams {
    fn example() -> Value {
        json!({"env": "dev", "name": "forge"})
    }
}

/// `credential.detach` takes the same.
pub type CredentialDetachParams = CredentialAttachParams;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CredentialAttachResult {
    pub env: String,
    pub name: String,
    pub attached: bool,
}

/// What a host must look like: a lower-case name (letters, digits, hyphens
/// and dots, each label 1–63 characters, 253 in all), optionally with
/// `:<port>` — `git` names a port that is not the default in the host it
/// asks for. Matched exactly.
pub fn host_is_valid(host: &str) -> bool {
    match host.rsplit_once(':') {
        Some((name, port)) => {
            name_is_valid(name)
                && !port.starts_with('0')
                && port.parse::<u16>().is_ok_and(|port| port > 0)
        }
        None => name_is_valid(host),
    }
}

fn name_is_valid(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_value_never_shows_in_debug_output() {
        let params = CredentialAddParams {
            name: "forge".to_string(),
            kind: CredentialKind::Token,
            hosts: vec!["git.example.com".to_string()],
            value: "very-secret-value".to_string(),
            auth: None,
        };
        let text = format!("{params:?}");
        assert!(!text.contains("very-secret"), "{text}");
        assert!(text.contains("<hidden>"));
    }

    #[test]
    fn hosts_are_plain_lower_case_names() {
        for good in [
            "git.example.com",
            "localhost",
            "a-b.c1",
            "x",
            "localhost:8443",
            "git.example.com:1",
        ] {
            assert!(host_is_valid(good), "{good}");
        }
        for bad in [
            "",
            "Git.example.com",
            "*.example.com",
            "a..b",
            "-a.b",
            "a-.b",
            "a b",
            "é.com",
            "host:",
            "host:0",
            "host:08",
            "host:65536",
            "host:443:1",
            ":443",
        ] {
            assert!(!host_is_valid(bad), "{bad}");
        }
    }
}
