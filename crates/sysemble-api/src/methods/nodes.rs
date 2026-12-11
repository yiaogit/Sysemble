//! Nodes and provenance (contract L12, design 0006 §3–§4).
//!
//! A *node* is a checkpoint of a workspace, seen as a point in a tree. Inside
//! one workspace the tree follows each checkpoint's `parent`; across
//! workspaces it follows `origin`, the checkpoint a workspace was started
//! from (`env.up --from`). The types here name nodes, describe them, and
//! carry the two read-only views built on them: `env.tree` and `summary`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{EnvState, MethodParams, Verdict};
use crate::is_env_name;

/// How many lines `summary` may print at most (L12).
pub const SUMMARY_MAX_LINES: usize = 40;

/// How many of the most recent nodes of each branch the command line draws
/// for `env tree`; the JSON output is always complete (L12).
pub const TREE_FRONTIER_DEPTH: usize = 5;

/// The sentence every `env.restore` result carries (L12): what was restored
/// and what was not.
pub const RESTORE_REPO_NOTE: &str =
    "恢复的是工位的磁盘；仓库目录没有回退，它仍是现在的内容。下面是这个节点建立时记录的仓库提交号。";

/// Why a checkpoint exists (design 0006 §3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckpointKind {
    /// `env.checkpoint --stage <环节名>`.
    Milestone,
    /// `env.checkpoint` without a stage. Checkpoints written before M2 have
    /// no `kind` and are read as this.
    #[default]
    Manual,
    /// Taken by the tool itself before a verdict (`verify.run`).
    Auto,
    /// Taken by the tool itself when the user takes a workspace over and
    /// when they hand it back (design 0021).
    Handover,
}

impl CheckpointKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckpointKind::Milestone => "milestone",
            CheckpointKind::Manual => "manual",
            CheckpointKind::Auto => "auto",
            CheckpointKind::Handover => "handover",
        }
    }

    /// The kind `env.checkpoint` writes for a request with or without
    /// `--stage`.
    pub fn of_request(stage: Option<&str>) -> CheckpointKind {
        if stage.is_some() {
            CheckpointKind::Milestone
        } else {
            CheckpointKind::Manual
        }
    }
}

/// Whether `id` is a workspace checkpoint id: `c` and a positive number
/// without leading zeros (`c1`, `c12`).
pub fn is_checkpoint_id(id: &str) -> bool {
    let Some(digits) = id.strip_prefix('c') else {
        return false;
    };
    !digits.is_empty()
        && digits.len() <= 18
        && digits.bytes().all(|b| b.is_ascii_digit())
        && !digits.starts_with('0')
}

/// A node, written `<工位>:<检查点>` (for example `dev:c4`). This is the form
/// `env.up --from` takes and the form `env.tree` uses for ids and parents.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeRef {
    pub workspace: String,
    pub checkpoint: String,
}

impl NodeRef {
    pub fn new(workspace: impl Into<String>, checkpoint: impl Into<String>) -> NodeRef {
        NodeRef {
            workspace: workspace.into(),
            checkpoint: checkpoint.into(),
        }
    }

    /// Parse `<工位>:<检查点>`. Both halves must be well formed; nothing is
    /// trimmed or lower-cased.
    pub fn parse(text: &str) -> Option<NodeRef> {
        let (workspace, checkpoint) = text.split_once(':')?;
        if is_env_name(workspace) && is_checkpoint_id(checkpoint) {
            Some(NodeRef::new(workspace, checkpoint))
        } else {
            None
        }
    }

    /// The written form, `<工位>:<检查点>`.
    pub fn id(&self) -> String {
        format!("{}:{}", self.workspace, self.checkpoint)
    }
}

impl std::fmt::Display for NodeRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.workspace, self.checkpoint)
    }
}

/// The repository state recorded when a node was made (L12). The two fields
/// are read separately and either may be `null`: the commit is read from the
/// repository's files by the runtime itself, whether there were uncommitted
/// changes is asked inside the running workspace. The runtime never runs
/// `git` on the host against the shared directory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RepoPoint {
    /// 仓库当时的提交号（完整的十六进制串）。
    pub commit: Option<String>,
    /// 当时有没有未提交的改动（没被跟踪的新文件也算，被忽略的不算）。
    pub dirty: Option<bool>,
}

impl RepoPoint {
    /// Nothing could be read.
    pub const UNKNOWN: RepoPoint = RepoPoint {
        commit: None,
        dirty: None,
    };

    /// Both were read.
    pub fn at(commit: impl Into<String>, dirty: bool) -> RepoPoint {
        RepoPoint {
            commit: Some(commit.into()),
            dirty: Some(dirty),
        }
    }

    /// A commit, when there is one, is 40 or 64 lower-case hex digits.
    pub fn is_well_formed(&self) -> bool {
        self.commit.as_deref().is_none_or(is_commit_id)
    }
}

/// Whether `text` looks like a full git object name (SHA-1 or SHA-256).
pub fn is_commit_id(text: &str) -> bool {
    (text.len() == 40 || text.len() == 64)
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// ---------------------------------------------------------------------------
// env.tree
// ---------------------------------------------------------------------------

/// Parameters of `env.tree`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvTreeParams {
    /// 工位名；省略规则同 `env.status`。已归档的工位也可以问。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
}

impl MethodParams for EnvTreeParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// A verdict tied to a node: the evidence names this node as its source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeEvidence {
    /// 证据编号。
    pub id: String,
    /// 那一次判定的整体结果。
    pub verdict: Verdict,
}

/// One node of the tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TreeNode {
    /// 节点编号，`<工位>:<检查点>`。
    pub id: String,
    /// 所属的工位。
    pub workspace: String,
    /// 在那台工位里的检查点编号。
    pub checkpoint: String,
    /// 父节点的编号；树根为 `null`。一台另起的工位里最早的节点，父节点是它的来源，在另一台工位里。
    pub parent: Option<String>,
    pub kind: CheckpointKind,
    /// 环节名；只有里程碑有。
    pub stage: Option<String>,
    /// 打点时给的说明。
    pub label: Option<String>,
    /// 创建时间，UTC，毫秒精度。
    pub created_at: String,
    /// 打点时仓库的提交号；取不到时为 `null`。
    pub repo_commit: Option<String>,
    /// 打点时仓库有没有未提交的改动；取不到时为 `null`。
    pub repo_dirty: Option<bool>,
    /// 以这个节点为来源的判定，按登记的先后。
    pub evidence: Vec<NodeEvidence>,
    /// 当前位置在这个节点上的工位（可以不止一台，也可以不是它所属的那一台）。
    pub current_of: Vec<String>,
    /// 最近一次请人确认这个节点的事项与它的结果；没有请求过时为 `null`（M4 契约 Q5）。
    #[serde(default)]
    pub review: Option<super::NodeReview>,
}

/// One workspace that takes part in the tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TreeWorkspace {
    pub name: String,
    pub state: EnvState,
    /// 它是从哪个节点另起的；不是另起的为 `null`。
    pub origin: Option<String>,
    /// 它当前所在的节点：最近一次打点或恢复到的那一个；还没有打过点的另起工位是它的来源；都没有为 `null`。
    pub position: Option<String>,
}

/// Result of `env.tree`: the whole tree the asked workspace belongs to.
/// `nodes` is ordered by creation time, then by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvTreeResult {
    /// 问的是哪一台工位。
    pub env: String,
    pub nodes: Vec<TreeNode>,
    /// 这棵树上的全部工位，按名字排序；还没有节点的工位也在里面。
    pub workspaces: Vec<TreeWorkspace>,
}

// ---------------------------------------------------------------------------
// summary
// ---------------------------------------------------------------------------

/// Parameters of `summary`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SummaryParams {}

impl MethodParams for SummaryParams {
    fn example() -> Value {
        json!({})
    }
}

/// Result of `summary`: plain text for an agent to read once, at most
/// [`SUMMARY_MAX_LINES`] lines, no advice (L12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SummaryResult {
    /// 正文；行与行之间是一个换行符，末尾没有换行。
    pub text: String,
}

impl SummaryResult {
    /// Not more than [`SUMMARY_MAX_LINES`] lines and no trailing newline.
    pub fn is_well_formed(&self) -> bool {
        !self.text.ends_with('\n') && self.text.lines().count() <= SUMMARY_MAX_LINES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_ids_are_c_and_a_positive_number() {
        for good in ["c1", "c9", "c10", "c123456"] {
            assert!(is_checkpoint_id(good), "{good}");
        }
        for bad in [
            "",
            "c",
            "c0",
            "c01",
            "C1",
            "c-1",
            "c1a",
            "t1",
            "1",
            " c1",
            "c1 ",
            "c१",
            "c1234567890123456789",
        ] {
            assert!(!is_checkpoint_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn node_refs_parse_and_print_the_same_text() {
        let node = NodeRef::parse("dev:c4").unwrap();
        assert_eq!(node, NodeRef::new("dev", "c4"));
        assert_eq!(node.id(), "dev:c4");
        assert_eq!(node.to_string(), "dev:c4");
        assert_eq!(NodeRef::parse(&node.id()), Some(node));
        let longest = format!("{}:c7", "a".repeat(32));
        assert!(NodeRef::parse(&longest).is_some());
    }

    #[test]
    fn node_refs_reject_everything_else() {
        for bad in [
            "",
            "dev",
            "dev:",
            ":c4",
            "dev:4",
            "dev:c0",
            "Dev:c4",
            "dev:C4",
            "dev c4",
            "dev:c4:c5",
            "dev:c4 ",
            " dev:c4",
            "dev/c4",
            "dev:t1",
            "2dev:c1",
            "dev_x:c1",
        ] {
            assert_eq!(NodeRef::parse(bad), None, "{bad:?}");
        }
        let too_long = format!("{}:c7", "a".repeat(33));
        assert_eq!(NodeRef::parse(&too_long), None);
    }

    #[test]
    fn kind_follows_the_request() {
        assert_eq!(
            CheckpointKind::of_request(Some("kernel")),
            CheckpointKind::Milestone
        );
        assert_eq!(CheckpointKind::of_request(None), CheckpointKind::Manual);
        assert_eq!(CheckpointKind::default(), CheckpointKind::Manual);
        for kind in [
            CheckpointKind::Milestone,
            CheckpointKind::Manual,
            CheckpointKind::Auto,
            CheckpointKind::Handover,
        ] {
            let text = serde_json::to_value(kind).unwrap();
            assert_eq!(text, json!(kind.as_str()));
            assert_eq!(
                serde_json::from_value::<CheckpointKind>(text).unwrap(),
                kind
            );
        }
    }

    #[test]
    fn repo_point_checks_only_the_commit_format() {
        assert!(RepoPoint::UNKNOWN.is_well_formed());
        assert!(RepoPoint::default().is_well_formed());
        assert_eq!(RepoPoint::default(), RepoPoint::UNKNOWN);
        let sha1 = "0123456789abcdef0123456789abcdef01234567";
        assert!(RepoPoint::at(sha1, true).is_well_formed());
        assert!(RepoPoint::at("a".repeat(64), false).is_well_formed());
        assert!(!RepoPoint::at("abc123", false).is_well_formed());
        assert!(!RepoPoint::at(sha1.to_uppercase(), false).is_well_formed());
        // The two are read separately (a stopped workspace cannot be asked
        // about changes), so one may be known without the other.
        let commit_only = RepoPoint {
            commit: Some(sha1.to_string()),
            dirty: None,
        };
        assert!(commit_only.is_well_formed());
        let dirty_only = RepoPoint {
            commit: None,
            dirty: Some(false),
        };
        assert!(dirty_only.is_well_formed());
    }

    #[test]
    fn summary_shape_is_checked() {
        let ok = SummaryResult {
            text: vec!["x"; SUMMARY_MAX_LINES].join("\n"),
        };
        assert!(ok.is_well_formed());
        let too_long = SummaryResult {
            text: vec!["x"; SUMMARY_MAX_LINES + 1].join("\n"),
        };
        assert!(!too_long.is_well_formed());
        let trailing = SummaryResult {
            text: "a\nb\n".to_string(),
        };
        assert!(!trailing.is_well_formed());
        assert!(SummaryResult {
            text: String::new()
        }
        .is_well_formed());
    }

    #[test]
    fn a_tree_node_round_trips_with_every_field_present() {
        let node = TreeNode {
            id: "exp:c1".into(),
            workspace: "exp".into(),
            checkpoint: "c1".into(),
            parent: Some("dev:c4".into()),
            kind: CheckpointKind::Milestone,
            stage: Some("kernel".into()),
            label: None,
            created_at: "2026-12-04T05:00:00.000Z".into(),
            repo_commit: None,
            repo_dirty: None,
            evidence: vec![NodeEvidence {
                id: "e7".into(),
                verdict: Verdict::Inconclusive,
            }],
            current_of: vec!["exp".into()],
            review: None,
        };
        let value = serde_json::to_value(&node).unwrap();
        // Absent things are written as null, never left out: a reader can
        // tell "no stage" from "an older runtime that does not know stages".
        for key in [
            "parent",
            "stage",
            "label",
            "repo_commit",
            "repo_dirty",
            "review",
        ] {
            assert!(value.get(key).is_some(), "{key} must be present");
        }
        assert_eq!(value["label"], Value::Null);
        assert_eq!(value["evidence"][0]["verdict"], json!("inconclusive"));
        assert_eq!(serde_json::from_value::<TreeNode>(value).unwrap(), node);
    }
}
