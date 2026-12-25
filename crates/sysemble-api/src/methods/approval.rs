//! Approval points (M4 contract Q4, design 0017): `gate.*` and `approval.*`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::MethodParams;

/// The gates (Q4), signing evidence (design 0032) and port forwards (design
/// 0029). `waiver`, `release` and `evidence_sign` are always on.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    /// `env.rm` that would remove a workspace entirely.
    Rm,
    /// `env.up` of a workspace with its network on; `target.up` of a peer
    /// target that may reach out (design 0029 §3).
    Network,
    /// `credential.attach`.
    Credential,
    /// `baseline.waive`.
    Waiver,
    /// `release.run`.
    Release,
    /// `evidence.sign`. Always on, like the two before it.
    EvidenceSign,
    /// `env.forward` and `target.forward` opening a way into a machine.
    Forward,
}

impl Gate {
    pub fn as_str(self) -> &'static str {
        match self {
            Gate::Rm => "rm",
            Gate::Network => "network",
            Gate::Credential => "credential",
            Gate::Waiver => "waiver",
            Gate::Release => "release",
            Gate::EvidenceSign => "evidence_sign",
            Gate::Forward => "forward",
        }
    }
}

/// The marker the app adds to a decision it says the device owner verified
/// (Q3). The runtime cannot check it; it records it as the app's own claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    DeviceOwner,
}

/// The gates the user may switch off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GateSwitches {
    pub rm: bool,
    pub network: bool,
    pub credential: bool,
    /// 转发（设计 0029）。没写就是开。
    #[serde(default = "on")]
    pub forward: bool,
}

/// Rules saved before there were forwards say nothing of them: on.
fn on() -> bool {
    true
}

impl Default for GateSwitches {
    fn default() -> Self {
        Self {
            rm: false,
            network: false,
            credential: true,
            forward: true,
        }
    }
}

impl GateSwitches {
    /// Every gate on: what holds when the rules were changed outside the app.
    pub fn all_on() -> Self {
        Self {
            rm: true,
            network: true,
            credential: true,
            forward: true,
        }
    }

    pub fn is_on(&self, gate: Gate) -> bool {
        match gate {
            Gate::Rm => self.rm,
            Gate::Network => self.network,
            Gate::Credential => self.credential,
            Gate::Waiver | Gate::Release | Gate::EvidenceSign => true,
            Gate::Forward => self.forward,
        }
    }
}

/// Default wait for a decision: a day.
pub const DEFAULT_APPROVAL_TIMEOUT_S: u64 = 86_400;
/// Shortest wait the user may set: an hour.
pub const MIN_APPROVAL_TIMEOUT_S: u64 = 3_600;
/// Longest wait the user may set: a week.
pub const MAX_APPROVAL_TIMEOUT_S: u64 = 604_800;

fn default_timeout() -> u64 {
    DEFAULT_APPROVAL_TIMEOUT_S
}

// ---------------------------------------------------------------------------
// gate.get / gate.set
// ---------------------------------------------------------------------------

/// Parameters of `gate.get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GateGetParams {}

impl MethodParams for GateGetParams {
    fn example() -> Value {
        json!({})
    }
}

/// Parameters of `gate.set`: the whole of the rules (Q4 item 1). The file
/// the runtime keeps is exactly these parameters, as the operation record
/// hashes them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GateSetParams {
    pub gates: GateSwitches,
    /// 等批准的时限，3600 到 604800 秒。
    #[serde(default = "default_timeout")]
    #[schemars(range(min = 3600, max = 604800))]
    pub approval_timeout_s: u64,
    /// 改松（关掉一个闸门或把时限改长）时必须是 `device_owner`。
    #[serde(default)]
    pub auth: Option<Auth>,
}

impl MethodParams for GateSetParams {
    fn example() -> Value {
        json!({"gates": {"rm": true, "network": false, "credential": true}, "approval_timeout_s": 86400, "auth": null})
    }
}

/// Where the rules in force came from (Q4 item 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PolicySource {
    /// The file matches the last `gate.set` in the operation record.
    Ok,
    /// Neither file nor record: the defaults.
    Defaults,
    /// The file and the record disagree, or the file cannot be read: every
    /// gate is on until the user saves the rules again in the app.
    ChangedOutside,
}

/// Result of `gate.get` and `gate.set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GateState {
    /// 各个闸门是否开着（`waiver`、`release` 恒为开）。
    pub gates: GateStateSwitches,
    pub approval_timeout_s: u64,
    pub source: PolicySource,
    /// 最后一次保存时 App 自报的标注；不是现在做过的验证（Q4 第 3 条）。
    pub saved_with: Option<Auth>,
}

/// All the gates, for reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GateStateSwitches {
    pub rm: bool,
    pub network: bool,
    pub credential: bool,
    pub waiver: bool,
    pub release: bool,
    pub forward: bool,
}

impl From<GateSwitches> for GateStateSwitches {
    fn from(switches: GateSwitches) -> Self {
        Self {
            rm: switches.rm,
            network: switches.network,
            credential: switches.credential,
            waiver: true,
            release: true,
            forward: switches.forward,
        }
    }
}

// ---------------------------------------------------------------------------
// approval.list / approval.decide
// ---------------------------------------------------------------------------

/// Which approvals to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalFilter {
    #[default]
    Waiting,
    Decided,
    All,
}

fn default_list_limit() -> u32 {
    50
}

/// Parameters of `approval.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApprovalListParams {
    #[serde(default)]
    pub state: ApprovalFilter,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    #[serde(default = "default_list_limit")]
    #[schemars(range(min = 1, max = 500))]
    pub limit: u32,
}

impl MethodParams for ApprovalListParams {
    fn example() -> Value {
        json!({"state": "waiting"})
    }
}

/// Where an approval stands (Q4 item 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Waiting,
    Approved,
    Denied,
    Expired,
    /// Taken back by the agent, or its workspace was removed or archived.
    Withdrawn,
}

/// One approval, as `approval.list` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApprovalInfo {
    pub job: String,
    pub gate: Gate,
    pub method: String,
    pub env: Option<String>,
    /// 工具写的一句话，不含参数原文。
    pub summary: String,
    pub requested_at: String,
    pub expires_at: String,
    pub state: ApprovalState,
    pub decided_at: Option<String>,
    /// 人写的说明（拒绝、批准时可以有）；撤回与过期时是工具的一句话。
    pub note: Option<String>,
    pub auth: Option<Auth>,
}

/// Result of `approval.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApprovalListResult {
    /// 新的在前。
    pub approvals: Vec<ApprovalInfo>,
}

/// approve or deny.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approve,
    Deny,
}

/// Parameters of `approval.decide` (only the user, Q3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApprovalDecideParams {
    pub job: String,
    pub decision: Decision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 2000))]
    pub note: Option<String>,
    /// `waiver`、`release` 与 `evidence_sign` 的批准必须是 `device_owner`（Q3 第 3 条）。
    #[serde(default)]
    pub auth: Option<Auth>,
}

impl MethodParams for ApprovalDecideParams {
    fn example() -> Value {
        json!({"job": "j1", "decision": "deny", "note": "not now"})
    }
}

/// Result of `approval.decide`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApprovalDecideResult {
    pub job: String,
    /// 任务的新状态（`queued`、`failed`）。
    pub state: super::JobState,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_those_of_the_contract() {
        let switches = GateSwitches::default();
        assert!(!switches.is_on(Gate::Rm));
        assert!(!switches.is_on(Gate::Network));
        assert!(switches.is_on(Gate::Credential));
        assert!(switches.is_on(Gate::Waiver));
        assert!(switches.is_on(Gate::Release));
        let all = GateSwitches::all_on();
        assert!(switches.is_on(Gate::Forward));
        for gate in [Gate::Rm, Gate::Network, Gate::Credential, Gate::Forward] {
            assert!(all.is_on(gate));
        }
    }

    #[test]
    fn gate_set_takes_the_whole_rules_and_nothing_else() {
        let parsed: GateSetParams =
            serde_json::from_value(GateSetParams::example()).expect("example");
        assert_eq!(parsed.approval_timeout_s, 86_400);
        // Not named: on.
        assert!(parsed.gates.forward);
        assert!(serde_json::from_value::<GateSetParams>(json!({
            "gates": {"rm": true, "network": true, "credential": true},
            "waiver": false
        }))
        .is_err());
        assert!(serde_json::from_value::<GateSetParams>(json!({
            "gates": {"rm": true, "network": true}
        }))
        .is_err());
    }
}
