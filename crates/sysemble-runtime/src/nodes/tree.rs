//! Assembling the tree a workspace belongs to (`env.tree`, contract L12).
//!
//! Inside a workspace a node's parent is the checkpoint it was made on top
//! of. A workspace started from a node (`env.up --from`) hangs under that
//! node: its earliest checkpoints, the ones with no parent of their own, get
//! the origin as parent. All workspaces that reach the same root this way
//! form one tree.
//!
//! What is on disk can be incomplete: a parent checkpoint may have been
//! reclaimed, an origin may name something that is gone. A node whose parent
//! is missing is attached to the nearest ancestor still known — the origin,
//! for a workspace that has one — or becomes a root. Nothing here fails on
//! such data.

use std::collections::{BTreeMap, BTreeSet};

use sysemble_api::{EnvTreeResult, NodeEvidence, NodeRef, TreeNode, TreeWorkspace};

use super::{checkpoint_order, EvidenceLink, WorkspaceNodes};

/// The tree `asked` belongs to, or `None` when there is no such workspace.
pub fn tree_of(
    asked: &str,
    workspaces: &[WorkspaceNodes],
    evidence: &[EvidenceLink],
) -> Option<EnvTreeResult> {
    let by_name: BTreeMap<&str, &WorkspaceNodes> = workspaces
        .iter()
        .map(|workspace| (workspace.name.as_str(), workspace))
        .collect();
    by_name.get(asked)?;

    let root = root_of(asked, &by_name);
    let members: Vec<&WorkspaceNodes> = by_name
        .values()
        .copied()
        .filter(|workspace| root_of(&workspace.name, &by_name) == root)
        .collect();
    let member_names: BTreeSet<&str> = members.iter().map(|w| w.name.as_str()).collect();

    // The origin of a member, when the node it names is really there.
    let origin_node = |workspace: &WorkspaceNodes| -> Option<NodeRef> {
        let origin = workspace.origin.as_ref()?;
        let source = by_name.get(origin.workspace.as_str())?;
        (member_names.contains(source.name.as_str()) && source.has(&origin.checkpoint))
            .then(|| origin.clone())
    };

    let mut current: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut tree_workspaces = Vec::new();
    for workspace in &members {
        let position = match workspace.head.as_deref() {
            Some(head) if workspace.has(head) => Some(NodeRef::new(&workspace.name, head)),
            _ => origin_node(workspace),
        };
        if let Some(position) = &position {
            current
                .entry(position.id())
                .or_default()
                .push(workspace.name.clone());
        }
        tree_workspaces.push(TreeWorkspace {
            name: workspace.name.clone(),
            state: workspace.state,
            // The pointer is reported as recorded, even when what it names is
            // gone: a reader can then see that the link is broken.
            origin: workspace.origin.as_ref().map(NodeRef::id),
            position: position.as_ref().map(NodeRef::id),
        });
    }

    let mut nodes = Vec::new();
    for workspace in &members {
        let origin = origin_node(workspace);
        for meta in &workspace.checkpoints {
            let id = NodeRef::new(&workspace.name, &meta.id).id();
            let parent = match meta.parent.as_deref() {
                Some(parent) if parent != meta.id && workspace.has(parent) => {
                    Some(NodeRef::new(&workspace.name, parent).id())
                }
                _ => origin.as_ref().map(NodeRef::id),
            };
            let node_evidence = evidence
                .iter()
                .filter(|link| {
                    link.node.workspace == workspace.name && link.node.checkpoint == meta.id
                })
                .map(|link| NodeEvidence {
                    id: link.id.clone(),
                    verdict: link.verdict,
                })
                .collect();
            nodes.push(TreeNode {
                current_of: current.remove(&id).unwrap_or_default(),
                id,
                workspace: workspace.name.clone(),
                checkpoint: meta.id.clone(),
                parent,
                kind: meta.kind,
                stage: meta.stage.clone(),
                label: meta.label.clone(),
                created_at: meta.created_at.clone(),
                repo_commit: meta.repo.commit.clone(),
                repo_dirty: meta.repo.dirty,
                evidence: node_evidence,
                review: None,
            });
        }
    }
    cut_loops(&mut nodes);
    nodes.sort_by(|a, b| {
        (
            a.created_at.as_str(),
            a.workspace.as_str(),
            checkpoint_order(&a.checkpoint),
        )
            .cmp(&(
                b.created_at.as_str(),
                b.workspace.as_str(),
                checkpoint_order(&b.checkpoint),
            ))
    });

    Some(EnvTreeResult {
        env: asked.to_string(),
        nodes,
        workspaces: tree_workspaces,
    })
}

/// Make sure following `parent` from any node ends: the result is a forest.
/// Sound data never has a loop; damaged origins can make one (workspace A
/// from B, B from A). Each loop is cut at its smallest id, which becomes a
/// root.
fn cut_loops(nodes: &mut [TreeNode]) {
    let parent_of: BTreeMap<String, Option<String>> = nodes
        .iter()
        .map(|node| (node.id.clone(), node.parent.clone()))
        .collect();
    let mut roots: BTreeSet<String> = BTreeSet::new();
    for start in parent_of.keys() {
        let mut path: Vec<&str> = vec![start.as_str()];
        let mut at = start.as_str();
        while let Some(Some(parent)) = parent_of.get(at) {
            if let Some(first) = path.iter().position(|seen| *seen == parent.as_str()) {
                if let Some(smallest) = path[first..].iter().copied().min() {
                    roots.insert(smallest.to_string());
                }
                break;
            }
            path.push(parent.as_str());
            at = parent.as_str();
        }
    }
    for node in nodes.iter_mut() {
        if roots.contains(&node.id) {
            node.parent = None;
        }
    }
}

/// The workspace at the top of `name`'s chain of origins. A chain that leads
/// to a workspace that is gone stops at the last one that exists; a chain
/// that loops (which only damaged data can produce) stops where it would
/// repeat, at the smallest name on the loop, so every member of the loop
/// gets the same root.
fn root_of<'a>(name: &'a str, by_name: &BTreeMap<&'a str, &'a WorkspaceNodes>) -> &'a str {
    let mut seen: Vec<&str> = vec![name];
    let mut at = name;
    loop {
        let Some(workspace) = by_name.get(at) else {
            return at;
        };
        let Some(origin) = workspace.origin.as_ref() else {
            return at;
        };
        let Some(source) = by_name.get(origin.workspace.as_str()) else {
            return at;
        };
        let next: &'a str = source.name.as_str();
        if let Some(start) = seen.iter().position(|visited| *visited == next) {
            return seen[start..].iter().copied().min().unwrap_or(at);
        }
        seen.push(next);
        at = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::NodeMeta;
    use sysemble_api::{CheckpointKind, EnvState, RepoPoint, Verdict};

    fn meta(id: &str, parent: Option<&str>, at: &str) -> NodeMeta {
        NodeMeta {
            id: id.to_string(),
            parent: parent.map(str::to_string),
            kind: CheckpointKind::Manual,
            stage: None,
            label: None,
            created_at: format!("2026-12-04T05:00:{at}.000Z"),
            repo: RepoPoint::UNKNOWN,
        }
    }

    fn workspace(
        name: &str,
        origin: Option<(&str, &str)>,
        head: Option<&str>,
        checkpoints: Vec<NodeMeta>,
    ) -> WorkspaceNodes {
        WorkspaceNodes {
            name: name.to_string(),
            state: EnvState::Stopped,
            origin: origin.map(|(w, c)| NodeRef::new(w, c)),
            head: head.map(str::to_string),
            checkpoints,
        }
    }

    fn parents(tree: &EnvTreeResult) -> Vec<(String, Option<String>)> {
        tree.nodes
            .iter()
            .map(|node| (node.id.clone(), node.parent.clone()))
            .collect()
    }

    fn node<'a>(tree: &'a EnvTreeResult, id: &str) -> &'a TreeNode {
        tree.nodes.iter().find(|node| node.id == id).unwrap()
    }

    #[test]
    fn an_unknown_workspace_has_no_tree() {
        let all = vec![workspace("dev", None, None, vec![])];
        assert_eq!(tree_of("nope", &all, &[]), None);
    }

    #[test]
    fn a_workspace_without_checkpoints_is_a_tree_of_no_nodes() {
        let all = vec![workspace("dev", None, None, vec![])];
        let tree = tree_of("dev", &all, &[]).unwrap();
        assert_eq!(tree.env, "dev");
        assert!(tree.nodes.is_empty());
        assert_eq!(tree.workspaces.len(), 1);
        assert_eq!(tree.workspaces[0].position, None);
        assert_eq!(tree.workspaces[0].origin, None);
    }

    #[test]
    fn a_line_and_a_branch_inside_one_workspace() {
        // c1 - c2 - c3, then restored to c2 and c4 made on top of it.
        let all = vec![workspace(
            "dev",
            None,
            Some("c4"),
            vec![
                meta("c1", None, "01"),
                meta("c2", Some("c1"), "02"),
                meta("c3", Some("c2"), "03"),
                meta("c4", Some("c2"), "04"),
            ],
        )];
        let tree = tree_of("dev", &all, &[]).unwrap();
        assert_eq!(
            parents(&tree),
            vec![
                ("dev:c1".to_string(), None),
                ("dev:c2".to_string(), Some("dev:c1".to_string())),
                ("dev:c3".to_string(), Some("dev:c2".to_string())),
                ("dev:c4".to_string(), Some("dev:c2".to_string())),
            ]
        );
        assert_eq!(node(&tree, "dev:c4").current_of, vec!["dev".to_string()]);
        assert!(node(&tree, "dev:c3").current_of.is_empty());
        assert_eq!(tree.workspaces[0].position.as_deref(), Some("dev:c4"));
    }

    fn two_workspaces() -> Vec<WorkspaceNodes> {
        vec![
            workspace(
                "dev",
                None,
                Some("c2"),
                vec![meta("c1", None, "01"), meta("c2", Some("c1"), "02")],
            ),
            // Started from dev:c1; one checkpoint of its own so far.
            workspace(
                "exp",
                Some(("dev", "c1")),
                Some("c1"),
                vec![meta("c1", None, "03")],
            ),
            // Started from exp:c1, nothing of its own yet.
            workspace("try", Some(("exp", "c1")), None, vec![]),
            // An unrelated workspace.
            workspace("other", None, Some("c1"), vec![meta("c1", None, "00")]),
        ]
    }

    #[test]
    fn workspaces_started_from_a_node_hang_under_it() {
        let all = two_workspaces();
        // Asking from any member gives the same tree.
        let from_dev = tree_of("dev", &all, &[]).unwrap();
        for asked in ["exp", "try"] {
            let tree = tree_of(asked, &all, &[]).unwrap();
            assert_eq!(tree.nodes, from_dev.nodes, "{asked}");
            assert_eq!(tree.workspaces, from_dev.workspaces, "{asked}");
            assert_eq!(tree.env, asked);
        }
        assert_eq!(
            parents(&from_dev),
            vec![
                ("dev:c1".to_string(), None),
                ("dev:c2".to_string(), Some("dev:c1".to_string())),
                ("exp:c1".to_string(), Some("dev:c1".to_string())),
            ]
        );
        let names: Vec<&str> = from_dev
            .workspaces
            .iter()
            .map(|w| w.name.as_str())
            .collect();
        assert_eq!(names, ["dev", "exp", "try"]);
        // `try` has no checkpoint yet: it stands on its origin, in `exp`.
        let exp_c1 = node(&from_dev, "exp:c1");
        assert_eq!(
            exp_c1.current_of,
            vec!["exp".to_string(), "try".to_string()]
        );
        let try_row = from_dev
            .workspaces
            .iter()
            .find(|w| w.name == "try")
            .unwrap();
        assert_eq!(try_row.origin.as_deref(), Some("exp:c1"));
        assert_eq!(try_row.position.as_deref(), Some("exp:c1"));
        // The unrelated workspace is its own tree.
        let other = tree_of("other", &all, &[]).unwrap();
        assert_eq!(parents(&other), vec![("other:c1".to_string(), None)]);
        assert_eq!(other.workspaces.len(), 1);
    }

    #[test]
    fn evidence_is_attached_in_registration_order() {
        let all = two_workspaces();
        let evidence = vec![
            EvidenceLink {
                id: "e3".into(),
                verdict: Verdict::Fail,
                node: NodeRef::new("dev", "c2"),
            },
            EvidenceLink {
                id: "e1".into(),
                verdict: Verdict::Pass,
                node: NodeRef::new("other", "c1"),
            },
            EvidenceLink {
                id: "e4".into(),
                verdict: Verdict::Pass,
                node: NodeRef::new("dev", "c2"),
            },
            // Evidence naming a node that is gone is simply not shown.
            EvidenceLink {
                id: "e5".into(),
                verdict: Verdict::Inconclusive,
                node: NodeRef::new("dev", "c9"),
            },
        ];
        let tree = tree_of("dev", &all, &evidence).unwrap();
        let ids: Vec<(&str, Verdict)> = node(&tree, "dev:c2")
            .evidence
            .iter()
            .map(|e| (e.id.as_str(), e.verdict))
            .collect();
        assert_eq!(ids, [("e3", Verdict::Fail), ("e4", Verdict::Pass)]);
        assert!(node(&tree, "dev:c1").evidence.is_empty());
        assert!(node(&tree, "exp:c1").evidence.is_empty());
    }

    #[test]
    fn nodes_carry_what_was_recorded() {
        let mut milestone = meta("c1", None, "01");
        milestone.kind = CheckpointKind::Milestone;
        milestone.stage = Some("kernel".into());
        milestone.label = Some("before the upgrade".into());
        milestone.repo = RepoPoint::at("a".repeat(40), true);
        let all = vec![workspace("dev", None, Some("c1"), vec![milestone])];
        let tree = tree_of("dev", &all, &[]).unwrap();
        let node = node(&tree, "dev:c1");
        assert_eq!(node.workspace, "dev");
        assert_eq!(node.checkpoint, "c1");
        assert_eq!(node.kind, CheckpointKind::Milestone);
        assert_eq!(node.stage.as_deref(), Some("kernel"));
        assert_eq!(node.label.as_deref(), Some("before the upgrade"));
        assert_eq!(node.created_at, "2026-12-04T05:00:01.000Z");
        assert_eq!(node.repo_commit, Some("a".repeat(40)));
        assert_eq!(node.repo_dirty, Some(true));
    }

    #[test]
    fn nodes_are_ordered_by_time_then_workspace_then_number() {
        let all = vec![
            workspace(
                "dev",
                None,
                None,
                vec![
                    meta("c10", Some("c9"), "05"),
                    meta("c9", None, "05"),
                    meta("c2", None, "01"),
                ],
            ),
            workspace(
                "exp",
                Some(("dev", "c2")),
                None,
                vec![meta("c1", None, "05")],
            ),
        ];
        let tree = tree_of("exp", &all, &[]).unwrap();
        let ids: Vec<&str> = tree.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["dev:c2", "dev:c9", "dev:c10", "exp:c1"]);
    }

    #[test]
    fn a_missing_parent_falls_back_to_the_nearest_known_ancestor() {
        let all = vec![
            // c1 was reclaimed; c2 still names it.
            workspace("dev", None, Some("c2"), vec![meta("c2", Some("c1"), "02")]),
            // In a workspace with an origin, the nearest known ancestor of a
            // checkpoint whose parent is gone is the origin.
            workspace(
                "exp",
                Some(("dev", "c2")),
                Some("c3"),
                vec![meta("c3", Some("c2"), "04")],
            ),
            // A checkpoint naming itself as parent is treated the same way.
            workspace(
                "odd",
                Some(("dev", "c2")),
                None,
                vec![meta("c1", Some("c1"), "05")],
            ),
        ];
        let tree = tree_of("dev", &all, &[]).unwrap();
        assert_eq!(
            parents(&tree),
            vec![
                ("dev:c2".to_string(), None),
                ("exp:c3".to_string(), Some("dev:c2".to_string())),
                ("odd:c1".to_string(), Some("dev:c2".to_string())),
            ]
        );
    }

    #[test]
    fn a_broken_origin_is_reported_but_not_followed() {
        let all = vec![
            workspace("dev", None, Some("c1"), vec![meta("c1", None, "01")]),
            // The source workspace exists, the checkpoint does not.
            workspace(
                "exp",
                Some(("dev", "c7")),
                None,
                vec![meta("c1", None, "02")],
            ),
            // The source workspace does not exist at all.
            workspace(
                "lost",
                Some(("gone", "c1")),
                Some("c9"),
                vec![meta("c1", None, "03")],
            ),
        ];
        let tree = tree_of("exp", &all, &[]).unwrap();
        // `exp` still belongs to dev's tree: its origin names that workspace.
        let names: Vec<&str> = tree.workspaces.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["dev", "exp"]);
        assert_eq!(node(&tree, "exp:c1").parent, None);
        let exp = tree.workspaces.iter().find(|w| w.name == "exp").unwrap();
        assert_eq!(exp.origin.as_deref(), Some("dev:c7"));
        assert_eq!(exp.position, None);

        let lost = tree_of("lost", &all, &[]).unwrap();
        assert_eq!(lost.workspaces.len(), 1);
        assert_eq!(lost.workspaces[0].origin.as_deref(), Some("gone:c1"));
        // Its head names a checkpoint that is gone, and so does its origin.
        assert_eq!(lost.workspaces[0].position, None);
        assert_eq!(parents(&lost), vec![("lost:c1".to_string(), None)]);
    }

    #[test]
    fn a_loop_of_origins_ends_and_is_one_tree() {
        let all = vec![
            workspace("b", Some(("a", "c1")), None, vec![meta("c1", None, "02")]),
            workspace("a", Some(("c", "c1")), None, vec![meta("c1", None, "01")]),
            workspace("c", Some(("b", "c1")), None, vec![meta("c1", None, "03")]),
            // Hangs off the loop.
            workspace("d", Some(("b", "c1")), None, vec![]),
        ];
        let from_a = tree_of("a", &all, &[]).unwrap();
        for asked in ["b", "c", "d"] {
            let tree = tree_of(asked, &all, &[]).unwrap();
            assert_eq!(tree.nodes, from_a.nodes, "{asked}");
        }
        let names: Vec<&str> = from_a.workspaces.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "c", "d"]);
        assert_eq!(from_a.nodes.len(), 3);
        // The loop a:c1 -> c:c1 -> b:c1 -> a:c1 is cut at its smallest id.
        assert_eq!(
            parents(&from_a),
            vec![
                ("a:c1".to_string(), None),
                ("b:c1".to_string(), Some("a:c1".to_string())),
                ("c:c1".to_string(), Some("b:c1".to_string())),
            ]
        );
        assert_ends(&from_a);
        // A workspace naming itself is a tree of its own, and its node does
        // not become its own parent.
        let own = vec![workspace(
            "self",
            Some(("self", "c1")),
            None,
            vec![meta("c1", None, "01")],
        )];
        let tree = tree_of("self", &own, &[]).unwrap();
        assert_eq!(tree.workspaces.len(), 1);
        assert_eq!(parents(&tree), vec![("self:c1".to_string(), None)]);
        assert_ends(&tree);
    }

    /// Following `parent` from every node reaches a root within as many steps
    /// as there are nodes, and every parent named is a node of the tree.
    fn assert_ends(tree: &EnvTreeResult) {
        let parent_of: BTreeMap<&str, Option<&str>> = tree
            .nodes
            .iter()
            .map(|node| (node.id.as_str(), node.parent.as_deref()))
            .collect();
        for start in parent_of.keys() {
            let mut at = *start;
            let mut steps = 0;
            while let Some(parent) = parent_of[at] {
                assert!(parent_of.contains_key(parent), "{parent} is not a node");
                at = parent;
                steps += 1;
                assert!(steps <= parent_of.len(), "loop from {start}");
            }
        }
    }

    #[test]
    fn every_tree_in_these_tests_is_a_forest() {
        for asked in ["dev", "exp", "try", "other"] {
            assert_ends(&tree_of(asked, &two_workspaces(), &[]).unwrap());
        }
        // A loop inside one workspace: c1 on c2, c2 on c1.
        let all = vec![workspace(
            "dev",
            None,
            None,
            vec![meta("c1", Some("c2"), "01"), meta("c2", Some("c1"), "02")],
        )];
        let tree = tree_of("dev", &all, &[]).unwrap();
        assert_ends(&tree);
        assert_eq!(
            parents(&tree),
            vec![
                ("dev:c1".to_string(), None),
                ("dev:c2".to_string(), Some("dev:c1".to_string())),
            ]
        );
    }
}
