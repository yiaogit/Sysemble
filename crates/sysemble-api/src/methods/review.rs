//! The queue of nodes the agent asks the user to confirm (M4 contract Q5):
//! `review.request`, `review.list`, `review.decide`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::MethodParams;

/// Where a request for confirmation stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Waiting,
    Confirmed,
    Rejected,
}

/// confirm or reject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision {
    Confirm,
    Reject,
}

/// Parameters of `review.request`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequestParams {
    /// 工位；省略时同 M1 的规则取本会话唯一的工位。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 检查点编号（`c3`）。
    pub node: String,
    /// agent 的话，界面上标明“agent 说”。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 2000))]
    pub note: Option<String>,
}

impl MethodParams for ReviewRequestParams {
    fn example() -> Value {
        json!({"env": "dev", "node": "c1", "note": "the installer works now"})
    }
}

/// Result of `review.request`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequestResult {
    /// `r1`, `r2`, …
    pub review: String,
    pub env: String,
    pub node: String,
    pub state: ReviewState,
}

/// Which requests to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewFilter {
    #[default]
    Waiting,
    Decided,
    All,
}

/// Parameters of `review.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewListParams {
    #[serde(default)]
    pub state: ReviewFilter,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

impl MethodParams for ReviewListParams {
    fn example() -> Value {
        json!({"state": "waiting"})
    }
}

/// One request for confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewInfo {
    pub review: String,
    pub env: String,
    pub node: String,
    pub requested_at: String,
    /// agent 说的话。
    pub agent_note: Option<String>,
    pub state: ReviewState,
    pub decided_at: Option<String>,
    /// 人写的说明。
    pub note: Option<String>,
}

/// Result of `review.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewListResult {
    /// 新的在前。
    pub reviews: Vec<ReviewInfo>,
}

/// Parameters of `review.decide` (only the user, Q3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewDecideParams {
    pub review: String,
    pub decision: ReviewDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 2000))]
    pub note: Option<String>,
}

impl MethodParams for ReviewDecideParams {
    fn example() -> Value {
        json!({"review": "r1", "decision": "confirm"})
    }
}

/// Result of `review.decide`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewDecideResult {
    pub review: String,
    pub state: ReviewState,
}

/// The confirmation mark on a node of `env.tree` (Q5 item 3): the latest
/// request for that node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeReview {
    pub review: String,
    pub state: ReviewState,
    pub note: Option<String>,
    pub decided_at: Option<String>,
}

// ---------------------------------------------------------------------------
// review.pack, review.diff (M4 contract Q6, revision 2)
// ---------------------------------------------------------------------------

/// Which node a review pack is about: a request, or a node named directly.
/// Exactly one of `review` and `node`. With `node`, `env` omitted is the
/// session's only workspace, as in M1; with `review`, an `env` given must be
/// the request's own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewPackParams {
    /// 确认事项的编号（r1）；与 `node` 二选一。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    /// 工位；和 `node` 一起用；和 `review` 一起时必须是那个事项的工位。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 检查点（c3）；与 `review` 二选一。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^c[0-9]+$"))]
    pub node: Option<String>,
}

impl ReviewPackParams {
    /// The problems with which node is meant, as the registry reports them.
    pub fn which_problems(params: &Value) -> Vec<String> {
        let has = |key: &str| params.get(key).is_some_and(|value| !value.is_null());
        match (has("review"), has("node")) {
            (true, true) => vec!["/params: give `review`, or `node`, not both".to_string()],
            (false, false) => vec!["/params: give `review`, or `node` (with `env`)".to_string()],
            _ => Vec::new(),
        }
    }
}

impl MethodParams for ReviewPackParams {
    fn example() -> Value {
        json!({"review": "r1"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        Self::which_problems(params)
    }
}

/// Parameters of `review.diff`: the same choice of node.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewDiffParams {
    /// 确认事项的编号（r1）；与 `node` 二选一。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
    /// 工位；和 `node` 一起用；和 `review` 一起时必须是那个事项的工位。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 检查点（c3）；与 `review` 二选一。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^c[0-9]+$"))]
    pub node: Option<String>,
}

impl ReviewDiffParams {
    pub fn which(&self) -> ReviewPackParams {
        ReviewPackParams {
            review: self.review.clone(),
            env: self.env.clone(),
            node: self.node.clone(),
        }
    }
}

impl MethodParams for ReviewDiffParams {
    fn example() -> Value {
        json!({"env": "dev", "node": "c3"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        ReviewPackParams::which_problems(params)
    }
}

/// What `review.diff` returns at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewDiffResult {
    pub job: String,
}

/// Result of `review.pack`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewPackResult {
    pub pack: ReviewPack,
}

/// A node on the wire: a workspace and one of its checkpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeName {
    pub env: String,
    pub checkpoint: String,
}

impl NodeName {
    pub fn new(env: impl Into<String>, checkpoint: impl Into<String>) -> Self {
        NodeName {
            env: env.into(),
            checkpoint: checkpoint.into(),
        }
    }
}

impl std::fmt::Display for NodeName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.env, self.checkpoint)
    }
}

/// Where a piece of text in a pack came from, when it is not the tool's own
/// words (Q6 item 1: what is quoted from the thing reviewed says so).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuotedFrom {
    /// `review.request`'s `note`.
    AgentNote,
    /// A checkpoint's label, as the agent gave it.
    CheckpointLabel,
    /// The check definition's file, as the call named it.
    CheckFile,
    /// An input's path in the shared directory, as the check definition
    /// named it.
    InputPath,
}

/// Text from the thing reviewed, marked as such.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Quoted {
    pub text: String,
    pub from: QuotedFrom,
}

impl Quoted {
    pub fn new(text: impl Into<String>, from: QuotedFrom) -> Self {
        Quoted {
            text: text.into(),
            from,
        }
    }
}

/// Why the other side of the comparison is the node it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BaseIs {
    /// The nearest node before it on its line that the user confirmed.
    Confirmed,
    /// No node before it was confirmed: the first node of its line.
    LineStart,
}

/// The node a pack compares with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackBase {
    pub node: NodeName,
    pub is: BaseIs,
}

/// One line of the operation log between the two nodes. No command output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackOperation {
    pub seq: u64,
    pub ts: String,
    pub actor: crate::Actor,
    pub method: String,
    pub target: String,
    pub result: String,
}

/// One verdict on a node, as its evidence says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackVerdict {
    pub evidence: String,
    pub created_at: String,
    pub verdict: super::Verdict,
    pub reason: Option<super::Reason>,
    pub tally: super::Tally,
    pub check_file: Option<Quoted>,
    pub check_sha256: String,
    /// `assert` steps in the check definition the verdict used; `None` when
    /// the copy in the evidence could not be read.
    pub asserts: Option<u32>,
}

/// One side of the comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackSide {
    pub node: NodeName,
    pub kind: super::CheckpointKind,
    pub stage: Option<String>,
    pub label: Option<Quoted>,
    pub created_at: String,
    pub repo_commit: Option<String>,
    pub repo_dirty: Option<bool>,
    /// Oldest first; the last one is the node's latest verdict.
    pub verdicts: Vec<PackVerdict>,
    /// Evidence whose manifest could not be read: whether it is about this
    /// node is not known.
    pub unreadable: Vec<String>,
}

/// One check definition, by name, on both sides: each side's latest verdict
/// with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackCheck {
    pub check_file: Quoted,
    pub node: Option<String>,
    pub base: Option<String>,
    /// Whether the two definitions are byte for byte the same; `None` when
    /// one side has no verdict with it.
    pub same_definition: Option<bool>,
    pub node_asserts: Option<u32>,
    pub base_asserts: Option<u32>,
}

/// The rules (Q6 item 2), each with a fixed id.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewRule {
    FewerAsserts,
    CheckChanged,
    NoVerdict,
    Inconclusive,
    Unstable,
    ApproxOnly,
    ImageMoved,
    DirtyRepo,
}

impl ReviewRule {
    pub const ALL: [ReviewRule; 8] = [
        ReviewRule::FewerAsserts,
        ReviewRule::CheckChanged,
        ReviewRule::NoVerdict,
        ReviewRule::Inconclusive,
        ReviewRule::Unstable,
        ReviewRule::ApproxOnly,
        ReviewRule::ImageMoved,
        ReviewRule::DirtyRepo,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ReviewRule::FewerAsserts => "fewer-asserts",
            ReviewRule::CheckChanged => "check-changed",
            ReviewRule::NoVerdict => "no-verdict",
            ReviewRule::Inconclusive => "inconclusive",
            ReviewRule::Unstable => "unstable",
            ReviewRule::ApproxOnly => "approx-only",
            ReviewRule::ImageMoved => "image-moved",
            ReviewRule::DirtyRepo => "dirty-repo",
        }
    }
}

/// One finding of a rule, or one thing it could not compare: the tool's own
/// words, and what they are about when that is quoted text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleFinding {
    pub detail: String,
    pub about: Option<Quoted>,
}

/// What one rule found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleResult {
    pub rule: ReviewRule,
    pub hit: bool,
    pub hits: Vec<RuleFinding>,
    pub not_compared: Vec<RuleFinding>,
}

/// The review pack (Q6 item 1): what changed between a node and the node it
/// is compared with, and which rules hit. It says what hit, never that
/// something is fine (Q6 item 3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewPack {
    pub node: NodeName,
    /// The request the pack was asked for by, with the agent's words.
    pub review: Option<String>,
    pub agent_note: Option<Quoted>,
    /// `None` when the node is the first of its line.
    pub base: Option<PackBase>,
    /// Oldest first, at most [`PACK_OPERATIONS_MAX`]; the newest are kept.
    pub between: Vec<PackOperation>,
    /// Operations between the two nodes that are not listed.
    pub between_omitted: u64,
    /// Why the operations could not be listed, or not all of them, when
    /// that is so.
    pub between_note: Option<String>,
    pub node_side: PackSide,
    pub base_side: Option<PackSide>,
    pub checks: Vec<PackCheck>,
    /// All eight, in the table's order.
    pub rules: Vec<RuleResult>,
    /// One sentence: which rules hit, or that none did and that this does
    /// not mean there is no problem.
    pub statement: String,
    /// Only from `review.diff`: the workspace disk's changes between the two
    /// nodes, as `env.diff` gives them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<Value>,
}

/// How many operations a pack lists.
pub const PACK_OPERATIONS_MAX: usize = 200;

/// The sentence when no rule hit (Q6 item 3).
pub const NO_RULE_HIT: &str = "这些规则都没有命中，不代表没有问题";
