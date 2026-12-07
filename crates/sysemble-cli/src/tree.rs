//! The text drawing of `env tree` (contract L12).
//!
//! `--json` gives every node. The text shows the frontier: for every branch
//! — every path from a leaf up to its root — the few nodes nearest to the
//! leaf. Whatever lies above them is not drawn, and each place where
//! something was left out says how many nodes. A footer gives the totals, so
//! nothing disappears without a count.
//!
//! One line per node:
//!
//! ```text
//! dev:c7  milestone:kernel  2026-12-04T05:00:01.000Z  @0123456789ab+  [e7 fail]  <- dev, exp
//! ```
//!
//! the id; the kind (with the stage of a milestone); the label, quoted, when
//! there is one; when it was made; the repository commit, shortened, with a
//! `+` when there were uncommitted changes; the verdicts that name the node
//! as their source; and after `<-` the workspaces standing on it. Parts that
//! are not known are left out. Children are indented under their parent.

use std::collections::{BTreeMap, BTreeSet};

use sysemble_api::{EnvTreeResult, TreeNode, TREE_FRONTIER_DEPTH};

/// Characters of a commit shown in the text.
const COMMIT_CHARS: usize = 12;

/// Draw `tree` with the contract's frontier depth.
pub fn lines(tree: &EnvTreeResult) -> Vec<String> {
    lines_with_depth(tree, TREE_FRONTIER_DEPTH)
}

fn lines_with_depth(tree: &EnvTreeResult, depth: usize) -> Vec<String> {
    let mut out = vec![format!(
        "tree of {}: {} node(s), {} workspace(s)",
        tree.env,
        tree.nodes.len(),
        tree.workspaces.len()
    )];

    let by_id: BTreeMap<&str, &TreeNode> = tree
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    // Children in the order the runtime gave the nodes (by creation time).
    let mut children: BTreeMap<&str, Vec<&TreeNode>> = BTreeMap::new();
    let mut roots: Vec<&TreeNode> = Vec::new();
    for node in &tree.nodes {
        match node.parent.as_deref() {
            Some(parent) if by_id.contains_key(parent) && parent != node.id => {
                children.entry(parent).or_default().push(node)
            }
            _ => roots.push(node),
        }
    }

    // The nodes drawn: from every leaf, `depth` nodes going up.
    let mut shown: BTreeSet<&str> = BTreeSet::new();
    let mut reached: BTreeSet<&str> = BTreeSet::new();
    for node in &tree.nodes {
        if children.contains_key(node.id.as_str()) {
            continue;
        }
        let mut at = Some(node);
        let mut steps = 0;
        while let Some(current) = at {
            // A loop cannot come from the runtime; the bound ends one anyway.
            if steps > tree.nodes.len() {
                break;
            }
            if steps < depth {
                shown.insert(current.id.as_str());
            }
            reached.insert(current.id.as_str());
            steps += 1;
            at = current
                .parent
                .as_deref()
                .filter(|parent| *parent != current.id)
                .and_then(|parent| by_id.get(parent).copied());
        }
    }
    // A node no leaf leads to sits on a loop of parents. Sound data has
    // none; if there is one, its nodes are drawn rather than lost.
    for node in &tree.nodes {
        if !reached.contains(node.id.as_str()) {
            shown.insert(node.id.as_str());
        }
    }

    let mut visited: BTreeSet<&str> = BTreeSet::new();
    for root in &roots {
        draw(root, 0, 0, &children, &shown, &mut visited, &mut out);
    }
    // Nodes not reachable from a root (only a loop in the data could do
    // that) are still listed rather than dropped.
    for node in &tree.nodes {
        if !visited.contains(node.id.as_str()) {
            draw(node, 0, 0, &children, &shown, &mut visited, &mut out);
        }
    }

    let drawn = tree
        .nodes
        .iter()
        .filter(|node| shown.contains(node.id.as_str()))
        .count();
    if drawn < tree.nodes.len() {
        out.push(format!(
            "{drawn} of {} nodes drawn (the last {depth} of each branch); --json lists all",
            tree.nodes.len()
        ));
    }

    if !tree.workspaces.is_empty() {
        out.push("workspaces:".to_string());
        for workspace in &tree.workspaces {
            let mut line = format!("  {}  {}", workspace.name, workspace.state.as_str());
            match &workspace.position {
                Some(position) => line.push_str(&format!("  at {position}")),
                None => line.push_str("  no node yet"),
            }
            if let Some(origin) = &workspace.origin {
                line.push_str(&format!("  (started from {origin})"));
            }
            out.push(line);
        }
    }
    out
}

fn draw<'a>(
    node: &'a TreeNode,
    indent: usize,
    hidden_above: usize,
    children: &BTreeMap<&'a str, Vec<&'a TreeNode>>,
    shown: &BTreeSet<&'a str>,
    visited: &mut BTreeSet<&'a str>,
    out: &mut Vec<String>,
) {
    if !visited.insert(node.id.as_str()) {
        return;
    }
    let kids = children
        .get(node.id.as_str())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if shown.contains(node.id.as_str()) {
        let pad = "  ".repeat(indent);
        if hidden_above > 0 {
            out.push(format!("{pad}... {hidden_above} earlier node(s) not drawn"));
        }
        out.push(format!("{pad}{}", node_line(node)));
        for kid in kids {
            draw(kid, indent + 1, 0, children, shown, visited, out);
        }
    } else {
        for kid in kids {
            draw(kid, indent, hidden_above + 1, children, shown, visited, out);
        }
    }
}

fn node_line(node: &TreeNode) -> String {
    let mut parts = vec![node.id.clone()];
    parts.push(match &node.stage {
        Some(stage) => format!("{}:{stage}", node.kind.as_str()),
        None => node.kind.as_str().to_string(),
    });
    if let Some(label) = &node.label {
        parts.push(format!("{label:?}"));
    }
    parts.push(node.created_at.clone());
    if let Some(commit) = &node.repo_commit {
        let short: String = commit.chars().take(COMMIT_CHARS).collect();
        let mark = if node.repo_dirty == Some(true) {
            "+"
        } else {
            ""
        };
        parts.push(format!("@{short}{mark}"));
    }
    for evidence in &node.evidence {
        let verdict = serde_json::to_value(evidence.verdict)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_default();
        parts.push(format!("[{} {verdict}]", evidence.id));
    }
    if !node.current_of.is_empty() {
        parts.push(format!("<- {}", node.current_of.join(", ")));
    }
    parts.join("  ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sysemble_api::{CheckpointKind, EnvState, NodeEvidence, TreeWorkspace, Verdict};

    fn node(id: &str, parent: Option<&str>) -> TreeNode {
        let (workspace, checkpoint) = id.split_once(':').unwrap();
        TreeNode {
            id: id.to_string(),
            workspace: workspace.to_string(),
            checkpoint: checkpoint.to_string(),
            parent: parent.map(str::to_string),
            kind: CheckpointKind::Manual,
            stage: None,
            label: None,
            created_at: "T".to_string(),
            repo_commit: None,
            repo_dirty: None,
            evidence: vec![],
            current_of: vec![],
            review: None,
        }
    }

    fn tree(nodes: Vec<TreeNode>) -> EnvTreeResult {
        EnvTreeResult {
            env: "dev".to_string(),
            nodes,
            workspaces: vec![],
        }
    }

    #[test]
    fn an_empty_tree_says_so_in_its_header() {
        assert_eq!(
            lines(&tree(vec![])),
            ["tree of dev: 0 node(s), 0 workspace(s)"]
        );
    }

    #[test]
    fn a_node_line_shows_what_is_known_and_leaves_out_what_is_not() {
        let mut full = node("dev:c7", None);
        full.kind = CheckpointKind::Milestone;
        full.stage = Some("kernel".into());
        full.label = Some("before the upgrade".into());
        full.created_at = "2026-12-04T05:00:01.000Z".into();
        full.repo_commit = Some("0123456789abcdef0123456789abcdef01234567".into());
        full.repo_dirty = Some(true);
        full.evidence = vec![
            NodeEvidence {
                id: "e7".into(),
                verdict: Verdict::Fail,
            },
            NodeEvidence {
                id: "e9".into(),
                verdict: Verdict::Inconclusive,
            },
        ];
        full.current_of = vec!["dev".into(), "exp".into()];
        assert_eq!(
            node_line(&full),
            "dev:c7  milestone:kernel  \"before the upgrade\"  2026-12-04T05:00:01.000Z  \
             @0123456789ab+  [e7 fail]  [e9 inconclusive]  <- dev, exp"
        );
        assert_eq!(node_line(&node("dev:c1", None)), "dev:c1  manual  T");
        // A clean repository has no mark; an unknown one neither.
        let mut clean = node("dev:c2", None);
        clean.repo_commit = Some("a".repeat(40));
        clean.repo_dirty = Some(false);
        assert_eq!(node_line(&clean), "dev:c2  manual  T  @aaaaaaaaaaaa");
        clean.repo_dirty = None;
        assert_eq!(node_line(&clean), "dev:c2  manual  T  @aaaaaaaaaaaa");
        let mut auto = node("dev:c3", None);
        auto.kind = CheckpointKind::Auto;
        assert_eq!(node_line(&auto), "dev:c3  auto  T");
    }

    #[test]
    fn children_are_indented_under_their_parent() {
        // c1 - c2 - c3, a branch c4 off c2, and another workspace under c1.
        let drawn = lines(&tree(vec![
            node("dev:c1", None),
            node("dev:c2", Some("dev:c1")),
            node("dev:c3", Some("dev:c2")),
            node("dev:c4", Some("dev:c2")),
            node("exp:c1", Some("dev:c1")),
        ]));
        assert_eq!(
            drawn,
            [
                "tree of dev: 5 node(s), 0 workspace(s)",
                "dev:c1  manual  T",
                "  dev:c2  manual  T",
                "    dev:c3  manual  T",
                "    dev:c4  manual  T",
                "  exp:c1  manual  T",
            ]
        );
    }

    #[test]
    fn only_the_frontier_is_drawn_and_what_is_left_out_is_counted() {
        // A line of eight, depth three: the last three are drawn.
        let mut nodes = vec![node("dev:c1", None)];
        for index in 2..=8 {
            nodes.push(node(
                &format!("dev:c{index}"),
                Some(&format!("dev:c{}", index - 1)),
            ));
        }
        let drawn = lines_with_depth(&tree(nodes.clone()), 3);
        assert_eq!(
            drawn,
            [
                "tree of dev: 8 node(s), 0 workspace(s)",
                "... 5 earlier node(s) not drawn",
                "dev:c6  manual  T",
                "  dev:c7  manual  T",
                "    dev:c8  manual  T",
                "3 of 8 nodes drawn (the last 3 of each branch); --json lists all",
            ]
        );
        // Exactly as deep as the limit: everything is drawn, no footer.
        let all = lines_with_depth(&tree(nodes.clone()), 8);
        assert_eq!(all.len(), 9);
        assert!(!all.iter().any(|line| line.contains("not drawn")));
        // The contract's depth is five.
        let five = lines(&tree(nodes));
        assert!(five.contains(&"... 3 earlier node(s) not drawn".to_string()));
        assert_eq!(
            five.last().unwrap(),
            "5 of 8 nodes drawn (the last 5 of each branch); --json lists all"
        );
    }

    #[test]
    fn every_branch_keeps_its_own_frontier() {
        // c1 - c2 - c3 - c4 - c5 and a branch c6 - c7 off c2; depth two.
        let drawn = lines_with_depth(
            &tree(vec![
                node("dev:c1", None),
                node("dev:c2", Some("dev:c1")),
                node("dev:c3", Some("dev:c2")),
                node("dev:c4", Some("dev:c3")),
                node("dev:c5", Some("dev:c4")),
                node("dev:c6", Some("dev:c2")),
                node("dev:c7", Some("dev:c6")),
            ]),
            2,
        );
        assert_eq!(
            drawn,
            [
                "tree of dev: 7 node(s), 0 workspace(s)",
                "... 3 earlier node(s) not drawn",
                "dev:c4  manual  T",
                "  dev:c5  manual  T",
                "... 2 earlier node(s) not drawn",
                "dev:c6  manual  T",
                "  dev:c7  manual  T",
                "4 of 7 nodes drawn (the last 2 of each branch); --json lists all",
            ]
        );
    }

    #[test]
    fn a_node_drawn_for_one_branch_is_not_repeated_for_another() {
        // Depth two; c2 is drawn as the parent of both leaves, once.
        let drawn = lines_with_depth(
            &tree(vec![
                node("dev:c1", None),
                node("dev:c2", Some("dev:c1")),
                node("dev:c3", Some("dev:c2")),
                node("dev:c4", Some("dev:c2")),
            ]),
            2,
        );
        assert_eq!(
            drawn,
            [
                "tree of dev: 4 node(s), 0 workspace(s)",
                "... 1 earlier node(s) not drawn",
                "dev:c2  manual  T",
                "  dev:c3  manual  T",
                "  dev:c4  manual  T",
                "3 of 4 nodes drawn (the last 2 of each branch); --json lists all",
            ]
        );
    }

    #[test]
    fn workspaces_are_listed_with_where_they_stand() {
        let mut result = tree(vec![node("dev:c1", None)]);
        result.workspaces = vec![
            TreeWorkspace {
                name: "dev".into(),
                state: EnvState::Archived,
                origin: None,
                position: Some("dev:c1".into()),
            },
            TreeWorkspace {
                name: "exp".into(),
                state: EnvState::Ready,
                origin: Some("dev:c1".into()),
                position: Some("dev:c1".into()),
            },
            TreeWorkspace {
                name: "new".into(),
                state: EnvState::Starting,
                origin: None,
                position: None,
            },
        ];
        let drawn = lines(&result);
        assert_eq!(
            &drawn[2..],
            [
                "workspaces:",
                "  dev  archived  at dev:c1",
                "  exp  ready  at dev:c1  (started from dev:c1)",
                "  new  starting  no node yet",
            ]
        );
    }

    #[test]
    fn damaged_input_is_still_drawn_and_ends() {
        // A parent that is not in the list: the node is a root.
        let orphan = lines(&tree(vec![node("dev:c2", Some("dev:c1"))]));
        assert_eq!(orphan[1], "dev:c2  manual  T");
        // A loop (the runtime never sends one): every node appears once.
        let looped = lines(&tree(vec![
            node("dev:c1", Some("dev:c2")),
            node("dev:c2", Some("dev:c1")),
        ]));
        assert_eq!(
            looped
                .iter()
                .filter(|line| line.contains("dev:c1  "))
                .count(),
            1
        );
        assert_eq!(
            looped
                .iter()
                .filter(|line| line.contains("dev:c2  "))
                .count(),
            1
        );
        // A node that is its own parent.
        let own = lines(&tree(vec![node("dev:c1", Some("dev:c1"))]));
        assert_eq!(own[1], "dev:c1  manual  T");
    }
}
