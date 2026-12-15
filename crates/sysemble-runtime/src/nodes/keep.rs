//! Which checkpoints must outlive their workspace (contract L12, design 0006
//! rule 2).
//!
//! A checkpoint is *referred to* when a verdict's evidence names it as its
//! source, or when another workspace was started from it. `env.rm` on a
//! workspace with such a checkpoint only archives it: the live disk and the
//! running state go, every checkpoint and the record stay. `gc` never
//! reclaims a checkpoint that is referred to.

use std::collections::BTreeMap;

use sysemble_api::NodeRef;

use super::{checkpoint_order, EvidenceLink, WorkspaceNodes};
use crate::i18n::fill;

/// Why a checkpoint is kept.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeepReason {
    /// The evidence with this id names the checkpoint as its source.
    Evidence(String),
    /// The workspace with this name was started from the checkpoint.
    OriginOf(String),
    /// The user confirmed or rejected it in the request with this id (M4
    /// contract Q5 item 4).
    Reviewed(String),
}

impl KeepReason {
    /// One short phrase, for `gc --dry-run` and messages.
    pub fn describe(&self) -> String {
        match self {
            KeepReason::Evidence(id) => fill("被证据 {id} 引用", &[("id", id)]),
            KeepReason::OriginOf(name) => fill("是工位 {name} 的来源", &[("name", name)]),
            KeepReason::Reviewed(id) => fill("在确认事项 {id} 里被确认或驳回过", &[("id", id)]),
        }
    }
}

/// Every checkpoint that is referred to, with the reasons, sorted. A
/// reference to a checkpoint that no longer exists is listed all the same:
/// the callers only ever ask about checkpoints that do.
pub fn references(
    workspaces: &[WorkspaceNodes],
    evidence: &[EvidenceLink],
    reviewed: &[(String, NodeRef)],
) -> BTreeMap<NodeRef, Vec<KeepReason>> {
    let mut kept: BTreeMap<NodeRef, Vec<KeepReason>> = BTreeMap::new();
    for (id, node) in reviewed {
        kept.entry(node.clone())
            .or_default()
            .push(KeepReason::Reviewed(id.clone()));
    }
    for link in evidence {
        kept.entry(link.node.clone())
            .or_default()
            .push(KeepReason::Evidence(link.id.clone()));
    }
    for workspace in workspaces {
        if let Some(origin) = &workspace.origin {
            // A workspace cannot keep itself alive by naming itself.
            if origin.workspace != workspace.name {
                kept.entry(origin.clone())
                    .or_default()
                    .push(KeepReason::OriginOf(workspace.name.clone()));
            }
        }
    }
    for reasons in kept.values_mut() {
        reasons.sort();
        reasons.dedup();
    }
    kept
}

/// What `env.rm` does to a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RmPlan {
    /// Nothing refers to any of its checkpoints: remove everything.
    Remove,
    /// Something does: keep every checkpoint and the record, remove the live
    /// disk and the running state.
    Archive {
        /// All checkpoints of the workspace, in numeric order.
        kept: Vec<String>,
        /// The ones that are referred to, and why.
        because: Vec<(String, Vec<KeepReason>)>,
    },
}

/// Decide between removing and archiving `name`.
///
/// `references_unknown` says the evidence could not be read completely (a
/// manifest is damaged or unreadable). Then it is not known what the
/// unreadable evidence refers to, and a workspace that has checkpoints is
/// archived rather than removed: keeping too much can be undone, removing a
/// checkpoint a verdict rests on cannot.
///
/// A workspace without checkpoints is removed whatever is or is not known:
/// there is nothing in it a verdict could rest on. (The caller holds the
/// workspace's reservation, so no checkpoint is being made meanwhile; a
/// verdict under way that has not taken its save point yet will find the
/// workspace gone and take none.)
pub fn rm_plan(
    name: &str,
    workspaces: &[WorkspaceNodes],
    evidence: &[EvidenceLink],
    reviewed: &[(String, NodeRef)],
    references_unknown: bool,
) -> RmPlan {
    let Some(workspace) = workspaces.iter().find(|workspace| workspace.name == name) else {
        return RmPlan::Remove;
    };
    let mut kept: Vec<String> = workspace
        .checkpoints
        .iter()
        .map(|meta| meta.id.clone())
        .collect();
    kept.sort_by(|a, b| checkpoint_order(a).cmp(&checkpoint_order(b)));
    if kept.is_empty() {
        return RmPlan::Remove;
    }
    let all = references(workspaces, evidence, reviewed);
    let because: Vec<(String, Vec<KeepReason>)> = kept
        .iter()
        .filter_map(|id| {
            all.get(&NodeRef::new(name, id.as_str()))
                .map(|reasons| (id.clone(), reasons.clone()))
        })
        .collect();
    if because.is_empty() && !references_unknown {
        RmPlan::Remove
    } else {
        RmPlan::Archive { kept, because }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::NodeMeta;
    use sysemble_api::{CheckpointKind, EnvState, RepoPoint, Verdict};

    fn workspace(name: &str, origin: Option<(&str, &str)>, ids: &[&str]) -> WorkspaceNodes {
        WorkspaceNodes {
            name: name.to_string(),
            state: EnvState::Stopped,
            origin: origin.map(|(w, c)| NodeRef::new(w, c)),
            head: None,
            checkpoints: ids
                .iter()
                .map(|id| NodeMeta {
                    id: id.to_string(),
                    parent: None,
                    kind: CheckpointKind::Manual,
                    stage: None,
                    label: None,
                    created_at: "2026-12-04T05:00:00.000Z".to_string(),
                    repo: RepoPoint::UNKNOWN,
                })
                .collect(),
        }
    }

    fn link(id: &str, workspace: &str, checkpoint: &str) -> EvidenceLink {
        EvidenceLink {
            id: id.to_string(),
            verdict: Verdict::Pass,
            node: NodeRef::new(workspace, checkpoint),
        }
    }

    #[test]
    fn nothing_refers_to_it_so_it_is_removed() {
        let all = vec![
            workspace("dev", None, &["c1", "c2"]),
            workspace("other", None, &["c1"]),
        ];
        assert_eq!(rm_plan("dev", &all, &[], &[], false), RmPlan::Remove);
        // Evidence about another workspace does not hold this one.
        assert_eq!(
            rm_plan("dev", &all, &[link("e1", "other", "c1")], &[], false),
            RmPlan::Remove
        );
        // A workspace the rules do not know is removed like one without
        // checkpoints: there is nothing to keep.
        assert_eq!(rm_plan("nope", &all, &[], &[], false), RmPlan::Remove);
        assert_eq!(
            rm_plan("empty", &[workspace("empty", None, &[])], &[], &[], false),
            RmPlan::Remove
        );
    }

    #[test]
    fn evidence_keeps_every_checkpoint_of_the_workspace() {
        let all = vec![workspace("dev", None, &["c10", "c2", "c9"])];
        let evidence = vec![link("e4", "dev", "c9"), link("e2", "dev", "c9")];
        assert_eq!(
            rm_plan("dev", &all, &evidence, &[], false),
            RmPlan::Archive {
                // All of them, in numeric order, not only the one referred to.
                kept: vec!["c2".into(), "c9".into(), "c10".into()],
                because: vec![(
                    "c9".into(),
                    vec![
                        KeepReason::Evidence("e2".into()),
                        KeepReason::Evidence("e4".into())
                    ]
                )],
            }
        );
    }

    #[test]
    fn being_an_origin_keeps_it_and_the_reasons_add_up() {
        let all = vec![
            workspace("dev", None, &["c1", "c4"]),
            workspace("exp", Some(("dev", "c4")), &[]),
            workspace("try", Some(("dev", "c4")), &["c1"]),
        ];
        let evidence = vec![link("e1", "dev", "c4"), link("e2", "dev", "c1")];
        let RmPlan::Archive { kept, because } = rm_plan("dev", &all, &evidence, &[], false) else {
            panic!("dev must be archived");
        };
        assert_eq!(kept, ["c1", "c4"]);
        assert_eq!(
            because,
            vec![
                ("c1".to_string(), vec![KeepReason::Evidence("e2".into())]),
                (
                    "c4".to_string(),
                    vec![
                        KeepReason::Evidence("e1".into()),
                        KeepReason::OriginOf("exp".into()),
                        KeepReason::OriginOf("try".into()),
                    ]
                ),
            ]
        );
        // The workspaces started from it are not held by that.
        assert_eq!(rm_plan("exp", &all, &evidence, &[], false), RmPlan::Remove);
        assert_eq!(rm_plan("try", &all, &evidence, &[], false), RmPlan::Remove);
        // Once they are gone and the evidence is not counted, so is the hold.
        let alone = vec![workspace("dev", None, &["c1", "c4"])];
        assert_eq!(rm_plan("dev", &alone, &[], &[], false), RmPlan::Remove);
    }

    #[test]
    fn a_reference_to_a_checkpoint_that_is_gone_holds_nothing() {
        let all = vec![
            workspace("dev", None, &["c1"]),
            workspace("exp", Some(("dev", "c7")), &[]),
        ];
        assert_eq!(
            rm_plan("dev", &all, &[link("e1", "dev", "c7")], &[], false),
            RmPlan::Remove
        );
    }

    #[test]
    fn naming_itself_as_origin_holds_nothing() {
        let all = vec![workspace("dev", Some(("dev", "c1")), &["c1"])];
        assert!(references(&all, &[], &[]).is_empty());
        assert_eq!(rm_plan("dev", &all, &[], &[], false), RmPlan::Remove);
    }

    #[test]
    fn unreadable_evidence_means_keep() {
        let all = vec![
            workspace("dev", None, &["c1"]),
            workspace("empty", None, &[]),
        ];
        assert_eq!(
            rm_plan("dev", &all, &[], &[], true),
            RmPlan::Archive {
                kept: vec!["c1".into()],
                because: vec![],
            }
        );
        // With no checkpoint there is nothing a verdict could rest on.
        assert_eq!(rm_plan("empty", &all, &[], &[], true), RmPlan::Remove);
    }

    #[test]
    fn reasons_read_as_phrases() {
        assert_eq!(
            KeepReason::Evidence("e7".into()).describe(),
            "被证据 e7 引用"
        );
        assert_eq!(
            KeepReason::OriginOf("exp".into()).describe(),
            "是工位 exp 的来源"
        );
    }
}
