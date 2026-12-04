//! Nodes and provenance (contract L12, design 0006).
//!
//! * [`repo`] reads the commit a shared repository is on, without `git`.
//! * [`tree`] assembles the tree a workspace belongs to.
//! * [`evidence`] reads which nodes the registered verdicts refer to.
//! * [`keep`] decides which checkpoints must outlive their workspace.
//! * [`summary`] writes the text of the `summary` method.
//!
//! Apart from the two readers ([`repo`], [`evidence`]) everything here is
//! plain data in, plain data out; the supervisor gathers the inputs from disk
//! and acts on the answers.

pub mod evidence;
pub mod keep;
pub mod repo;
pub mod summary;
pub mod tree;

use sysemble_api::{CheckpointKind, EnvState, NodeRef, RepoPoint, Verdict};

/// One checkpoint as the node rules see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeMeta {
    /// `c1`, `c2`, …
    pub id: String,
    /// The checkpoint this one was made on top of, in the same workspace.
    pub parent: Option<String>,
    pub kind: CheckpointKind,
    pub stage: Option<String>,
    pub label: Option<String>,
    /// UTC, millisecond precision; sorts as text.
    pub created_at: String,
    pub repo: RepoPoint,
}

/// One workspace and its checkpoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceNodes {
    pub name: String,
    pub state: EnvState,
    /// The node this workspace was started from (`env.up --from`).
    pub origin: Option<NodeRef>,
    /// The checkpoint last made or restored to.
    pub head: Option<String>,
    pub checkpoints: Vec<NodeMeta>,
}

impl WorkspaceNodes {
    pub fn has(&self, checkpoint: &str) -> bool {
        self.checkpoints.iter().any(|meta| meta.id == checkpoint)
    }
}

/// A verdict whose evidence names a node as its source. The list handed to
/// the functions here is in registration order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceLink {
    /// Evidence id (`e7`).
    pub id: String,
    pub verdict: Verdict,
    pub node: NodeRef,
}

/// Numeric order of checkpoint ids (`c10` after `c9`); ids that are not of
/// that form sort last, by their text.
pub fn checkpoint_order(id: &str) -> (u64, &str) {
    let number = id
        .strip_prefix('c')
        .and_then(|digits| digits.parse::<u64>().ok())
        .unwrap_or(u64::MAX);
    (number, id)
}
