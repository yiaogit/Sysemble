//! The text of `summary` (contract L12): what an agent needs to pick up where
//! things stand, in at most 40 lines, with no advice.
//!
//! Five parts, always in this order and always present, so a reader (and a
//! test) can rely on the shape:
//!
//! 1. the live workspaces and what they take of the budget;
//! 2. one line per live workspace: where it stands and the last milestone it
//!    passed;
//! 3. the jobs that are running;
//! 4. the most recent verdict that was not `pass`: which step, why, and the
//!    last lines of the serial console;
//! 5. the requests for the user's confirmation: how many wait, and the
//!    latest decisions with what the user wrote (M4 contract Q5 item 3).
//!
//! Each part has a fixed share of the 40 lines; what does not fit is counted
//! in a closing "另有 N …" line rather than dropped silently.

use std::collections::BTreeMap;

use sysemble_api::{CheckpointKind, EnvState, NodeRef, Verdict, SUMMARY_MAX_LINES};

use super::WorkspaceNodes;
use crate::i18n::{fill, tr};

/// Live workspaces listed before the rest is only counted.
pub const WORKSPACE_LINES: usize = 12;
/// Running jobs listed before the rest is only counted.
pub const JOB_LINES: usize = 8;
/// Serial lines quoted for the last verdict that was not `pass`.
pub const SERIAL_LINES: usize = 8;
/// Longest line written; longer text is cut and marked with `…`.
pub const LINE_WIDTH: usize = 160;
/// Share of the fifth part: decided requests for confirmation listed.
pub const REVIEW_LINES: usize = 3;

/// A live workspace's resources. Position and milestone come from the node
/// data, not from here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveWorkspace {
    pub name: String,
    pub memory_mb: u64,
}

/// The budget as `env.up` checks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetUse {
    pub count: usize,
    pub max_count: usize,
    pub memory_mb: u64,
    pub max_memory_mb: u64,
}

/// A job that is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningJob {
    pub id: String,
    /// The method that started it (`env.up`, `verify.run`, …).
    pub kind: String,
    pub env: Option<String>,
    /// Whole seconds since it started.
    pub running_s: u64,
}

/// The most recent verdict that was not `pass`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastVerdict {
    pub evidence: String,
    pub workspace: String,
    pub verdict: Verdict,
    /// 1-based index and kind of the step that decided it, when one did.
    pub step: Option<(usize, String)>,
    /// The `reason` of an inconclusive verdict, as written on the wire.
    pub reason: Option<String>,
    /// The step's own one-line account (expected and found), when it has one.
    pub detail: Option<String>,
    /// The end of the serial log, oldest line first.
    pub serial_tail: Vec<String>,
}

/// A request for confirmation the user decided (M4 contract Q5 item 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecidedReview {
    pub review: String,
    pub node: NodeRef,
    pub confirmed: bool,
    pub decided_at: String,
    /// What the user wrote, if anything.
    pub note: Option<String>,
}

/// The requests for confirmation, for the fifth part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewDigest {
    pub waiting: usize,
    /// Most recently decided first.
    pub decided: Vec<DecidedReview>,
}

/// Everything `summary` is written from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryInput {
    /// Every workspace on record, archived ones included.
    pub workspaces: Vec<WorkspaceNodes>,
    /// Resources of the ones that count against the budget.
    pub live: Vec<LiveWorkspace>,
    pub budget: BudgetUse,
    pub jobs: Vec<RunningJob>,
    pub last_not_pass: Option<LastVerdict>,
    pub reviews: ReviewDigest,
}

/// Write the summary. The result has no trailing newline and never more than
/// [`SUMMARY_MAX_LINES`] lines.
pub fn summary_text(input: &SummaryInput) -> String {
    let mut lines: Vec<String> = Vec::new();

    // 1. Budget.
    let archived = input
        .workspaces
        .iter()
        .filter(|workspace| workspace.state == EnvState::Archived)
        .count();
    let mut head = fill(
        "工位：{count} 台占着预算（上限 {max} 台），内存 {memory} / {max_memory} MiB",
        &[
            ("count", &input.budget.count),
            ("max", &input.budget.max_count),
            ("memory", &input.budget.memory_mb),
            ("max_memory", &input.budget.max_memory_mb),
        ],
    );
    if archived > 0 {
        head.push_str(&fill(
            "；另有 {archived} 台已归档",
            &[("archived", &archived)],
        ));
    }
    lines.push(head);

    // 2. One line per workspace that is not archived.
    let by_name: BTreeMap<&str, &WorkspaceNodes> = input
        .workspaces
        .iter()
        .map(|workspace| (workspace.name.as_str(), workspace))
        .collect();
    let memory: BTreeMap<&str, u64> = input
        .live
        .iter()
        .map(|live| (live.name.as_str(), live.memory_mb))
        .collect();
    let shown: Vec<&WorkspaceNodes> = by_name
        .values()
        .copied()
        .filter(|workspace| workspace.state != EnvState::Archived)
        .collect();
    if shown.is_empty() {
        lines.push(tr("  （没有工位）").to_string());
    }
    for workspace in shown.iter().take(WORKSPACE_LINES) {
        let position = position_of(workspace, &by_name);
        let place = match &position {
            Some(node) => fill("位置 {node}", &[("node", node)]),
            None => tr("还没有节点").to_string(),
        };
        let milestone = match position
            .as_ref()
            .and_then(|node| last_milestone(node, &by_name))
        {
            Some((node, stage)) => fill(
                "最近的里程碑 {stage}（{node}）",
                &[("stage", &stage), ("node", &node)],
            ),
            None => tr("还没有里程碑").to_string(),
        };
        let memory = match memory.get(workspace.name.as_str()) {
            Some(mb) => format!("{mb} MiB"),
            None => tr("不占内存").to_string(),
        };
        lines.push(fill(
            "  {name}  {state}  {memory}  {place}；{milestone}",
            &[
                ("name", &workspace.name),
                ("state", &workspace.state.as_str()),
                ("memory", &memory),
                ("place", &place),
                ("milestone", &milestone),
            ],
        ));
    }
    if shown.len() > WORKSPACE_LINES {
        lines.push(fill(
            "  另有 {n} 台没有列出",
            &[("n", &(shown.len() - WORKSPACE_LINES))],
        ));
    }

    // 3. Running jobs.
    if input.jobs.is_empty() {
        lines.push(tr("任务：没有正在运行的").to_string());
    } else {
        lines.push(fill("任务：{n} 个正在运行", &[("n", &input.jobs.len())]));
        for job in input.jobs.iter().take(JOB_LINES) {
            let env = job.env.as_deref().unwrap_or("-");
            lines.push(fill(
                "  {id}  {kind}  {env}  已运行 {seconds} 秒",
                &[
                    ("id", &job.id),
                    ("kind", &job.kind),
                    ("env", &env),
                    ("seconds", &job.running_s),
                ],
            ));
        }
        if input.jobs.len() > JOB_LINES {
            lines.push(fill(
                "  另有 {n} 个没有列出",
                &[("n", &(input.jobs.len() - JOB_LINES))],
            ));
        }
    }

    // 4. The last verdict that was not `pass`.
    match &input.last_not_pass {
        None => lines.push(tr("判定：没有不是 pass 的").to_string()),
        Some(last) => {
            let mut line = fill(
                "判定：最近一次不是 pass 的是 {evidence}（工位 {workspace}，{verdict}",
                &[
                    ("evidence", &last.evidence),
                    ("workspace", &last.workspace),
                    ("verdict", &verdict_text(last.verdict)),
                ],
            );
            if let Some(reason) = &last.reason {
                line.push_str(&fill("，reason={reason}", &[("reason", reason)]));
            }
            line.push_str(tr("）"));
            lines.push(line);
            match (&last.step, &last.detail) {
                (Some((index, kind)), Some(detail)) => {
                    lines.push(fill(
                        "  第 {index} 步 {kind}：{detail}",
                        &[("index", index), ("kind", kind), ("detail", detail)],
                    ));
                }
                (Some((index, kind)), None) => lines.push(fill(
                    "  第 {index} 步 {kind}",
                    &[("index", index), ("kind", kind)],
                )),
                (None, Some(detail)) => lines.push(format!("  {detail}")),
                (None, None) => {}
            }
            if last.serial_tail.is_empty() {
                lines.push(tr("  串口：没有输出").to_string());
            } else {
                let tail = &last.serial_tail[last.serial_tail.len().saturating_sub(SERIAL_LINES)..];
                lines.push(fill("  串口最后 {n} 行：", &[("n", &tail.len())]));
                for text in tail {
                    lines.push(format!("    {}", one_line(text)));
                }
            }
        }
    }

    // 5. Requests for confirmation (M4 contract Q5 item 3).
    let reviews = &input.reviews;
    match (reviews.waiting, reviews.decided.is_empty()) {
        (0, true) => lines.push(tr("确认：没有确认事项").to_string()),
        (waiting, true) => lines.push(fill(
            "确认：{waiting} 项等人确认；还没有决定过的",
            &[("waiting", &waiting)],
        )),
        (waiting, false) => {
            lines.push(fill(
                "确认：{waiting} 项等人确认；最近的确认与驳回（共 {decided} 项决定过）：",
                &[("waiting", &waiting), ("decided", &reviews.decided.len())],
            ));
            for decided in reviews.decided.iter().take(REVIEW_LINES) {
                let mut line = format!(
                    "  {}  {}  {}  {}",
                    decided.review,
                    decided.node,
                    if decided.confirmed {
                        tr("确认")
                    } else {
                        tr("驳回")
                    },
                    decided.decided_at
                );
                if let Some(note) = &decided.note {
                    line.push_str(&fill("  人写的：{note}", &[("note", &one_line(note))]));
                }
                lines.push(line);
            }
        }
    }

    finish(lines)
}

/// Clip every line and keep at most [`SUMMARY_MAX_LINES`] of them. The
/// shares of the five parts add up to less than the limit, so nothing is cut
/// here today; this is the guard that keeps the promise if the shares are
/// ever changed carelessly.
fn finish(lines: Vec<String>) -> String {
    let mut lines: Vec<String> = lines.iter().map(|line| clip(line)).collect();
    lines.truncate(SUMMARY_MAX_LINES);
    lines.join("\n")
}

fn verdict_text(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Pass => "pass",
        Verdict::Fail => "fail",
        Verdict::Inconclusive => "inconclusive",
    }
}

/// Where a workspace stands: the checkpoint last made or restored to; for a
/// workspace started from a node that has none of its own yet, that node.
pub fn position_of(
    workspace: &WorkspaceNodes,
    by_name: &BTreeMap<&str, &WorkspaceNodes>,
) -> Option<NodeRef> {
    match workspace.head.as_deref() {
        Some(head) if workspace.has(head) => Some(NodeRef::new(&workspace.name, head)),
        _ => {
            let origin = workspace.origin.as_ref()?;
            let source = by_name.get(origin.workspace.as_str())?;
            source.has(&origin.checkpoint).then(|| origin.clone())
        }
    }
}

/// The last milestone passed on the way to `node`: `node` itself if it is
/// one, otherwise the nearest milestone among its ancestors, following
/// parents inside a workspace and the origin across workspaces.
pub fn last_milestone(
    node: &NodeRef,
    by_name: &BTreeMap<&str, &WorkspaceNodes>,
) -> Option<(NodeRef, String)> {
    let mut at = node.clone();
    // Sound data cannot loop; the bound makes damaged data end too.
    let bound: usize = by_name.values().map(|w| w.checkpoints.len()).sum::<usize>() + 1;
    for _ in 0..bound {
        let workspace = by_name.get(at.workspace.as_str())?;
        let meta = workspace
            .checkpoints
            .iter()
            .find(|meta| meta.id == at.checkpoint)?;
        if meta.kind == CheckpointKind::Milestone {
            if let Some(stage) = &meta.stage {
                return Some((at, stage.clone()));
            }
        }
        at = match meta.parent.as_deref() {
            Some(parent) if parent != meta.id && workspace.has(parent) => {
                NodeRef::new(&workspace.name, parent)
            }
            _ => workspace.origin.clone()?,
        };
    }
    None
}

/// Serial text is whatever the machine under test printed. Keep it on one
/// line: control characters become spaces.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn clip(line: &str) -> String {
    if line.chars().count() <= LINE_WIDTH {
        return line.to_string();
    }
    let mut cut: String = line.chars().take(LINE_WIDTH - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::NodeMeta;
    use sysemble_api::{RepoPoint, SummaryResult};

    fn meta(id: &str, parent: Option<&str>, stage: Option<&str>) -> NodeMeta {
        NodeMeta {
            id: id.to_string(),
            parent: parent.map(str::to_string),
            kind: if stage.is_some() {
                CheckpointKind::Milestone
            } else {
                CheckpointKind::Manual
            },
            stage: stage.map(str::to_string),
            label: None,
            created_at: "2026-12-04T05:00:00.000Z".to_string(),
            repo: RepoPoint::UNKNOWN,
        }
    }

    fn workspace(
        name: &str,
        state: EnvState,
        origin: Option<(&str, &str)>,
        head: Option<&str>,
        checkpoints: Vec<NodeMeta>,
    ) -> WorkspaceNodes {
        WorkspaceNodes {
            name: name.to_string(),
            state,
            origin: origin.map(|(w, c)| NodeRef::new(w, c)),
            head: head.map(str::to_string),
            checkpoints,
        }
    }

    fn empty() -> SummaryInput {
        SummaryInput {
            workspaces: vec![],
            live: vec![],
            budget: BudgetUse {
                count: 0,
                max_count: 4,
                memory_mb: 0,
                max_memory_mb: 9830,
            },
            jobs: vec![],
            last_not_pass: None,
            reviews: ReviewDigest::default(),
        }
    }

    #[test]
    fn nothing_at_all_still_has_the_five_parts() {
        assert_eq!(
            summary_text(&empty()),
            "工位：0 台占着预算（上限 4 台），内存 0 / 9830 MiB\n  （没有工位）\n任务：没有正在运行的\n判定：没有不是 pass 的\n确认：没有确认事项"
        );
    }

    #[test]
    fn the_fifth_part_lists_the_latest_decisions() {
        let mut input = empty();
        input.reviews.waiting = 2;
        assert_eq!(
            summary_text(&input).lines().last(),
            Some("确认：2 项等人确认；还没有决定过的")
        );
        input.reviews.decided = (1..=5)
            .rev()
            .map(|n| DecidedReview {
                review: format!("r{n}"),
                node: NodeRef::new("dev", format!("c{n}")),
                confirmed: n % 2 == 1,
                decided_at: format!("2026-12-07T10:0{n}:00.000Z"),
                note: (n == 4).then(|| "screen\nis blank".to_string()),
            })
            .collect();
        let text = summary_text(&input);
        let tail: Vec<&str> = text.lines().skip(4).collect();
        assert_eq!(
            tail,
            [
                "确认：2 项等人确认；最近的确认与驳回（共 5 项决定过）：",
                "  r5  dev:c5  确认  2026-12-07T10:05:00.000Z",
                "  r4  dev:c4  驳回  2026-12-07T10:04:00.000Z  人写的：screen is blank",
                "  r3  dev:c3  确认  2026-12-07T10:03:00.000Z",
            ]
        );
    }

    fn full_input() -> SummaryInput {
        SummaryInput {
            workspaces: vec![
                workspace(
                    "dev",
                    EnvState::Ready,
                    None,
                    Some("c3"),
                    vec![
                        meta("c1", None, Some("rootfs")),
                        meta("c2", Some("c1"), Some("kernel")),
                        meta("c3", Some("c2"), None),
                    ],
                ),
                // Started from dev:c1, nothing of its own yet.
                workspace("exp", EnvState::Stopped, Some(("dev", "c1")), None, vec![]),
                // No checkpoint and no origin.
                workspace("fresh", EnvState::Starting, None, None, vec![]),
                workspace(
                    "old",
                    EnvState::Archived,
                    None,
                    Some("c1"),
                    vec![meta("c1", None, None)],
                ),
            ],
            live: vec![
                LiveWorkspace {
                    name: "dev".into(),
                    memory_mb: 4096,
                },
                LiveWorkspace {
                    name: "fresh".into(),
                    memory_mb: 2048,
                },
            ],
            budget: BudgetUse {
                count: 2,
                max_count: 4,
                memory_mb: 6144,
                max_memory_mb: 9830,
            },
            jobs: vec![RunningJob {
                id: "j0123456789".into(),
                kind: "verify.run".into(),
                env: Some("dev".into()),
                running_s: 42,
            }],
            last_not_pass: Some(LastVerdict {
                evidence: "e7".into(),
                workspace: "dev".into(),
                verdict: Verdict::Fail,
                step: Some((3, "assert".into())),
                reason: None,
                detail: Some("exec 的退出码是 1，期望 0".into()),
                serial_tail: vec!["[ OK ] Reached target".into(), "login: ".into()],
            }),
            reviews: ReviewDigest::default(),
        }
    }

    #[test]
    fn a_full_picture() {
        let text = summary_text(&full_input());
        let expected = [
            "工位：2 台占着预算（上限 4 台），内存 6144 / 9830 MiB；另有 1 台已归档",
            "  dev  ready  4096 MiB  位置 dev:c3；最近的里程碑 kernel（dev:c2）",
            "  exp  stopped  不占内存  位置 dev:c1；最近的里程碑 rootfs（dev:c1）",
            "  fresh  starting  2048 MiB  还没有节点；还没有里程碑",
            "任务：1 个正在运行",
            "  j0123456789  verify.run  dev  已运行 42 秒",
            "判定：最近一次不是 pass 的是 e7（工位 dev，fail）",
            "  第 3 步 assert：exec 的退出码是 1，期望 0",
            "  串口最后 2 行：",
            "    [ OK ] Reached target",
            "    login: ",
            "确认：没有确认事项",
        ];
        assert_eq!(text.lines().collect::<Vec<_>>(), expected);
    }

    #[test]
    fn the_same_picture_in_english() {
        let _en = crate::i18n::answer_in(sysemble_api::Lang::En);
        let mut input = full_input();
        input.last_not_pass.as_mut().unwrap().detail =
            Some("exec exited with 1, expected 0".into());
        input.reviews.waiting = 1;
        let text = summary_text(&input);
        let expected = [
            "Workspaces: 2 taking budget (at most 4), memory 6144 / 9830 MiB; 1 more archived",
            "  dev  ready  4096 MiB  at dev:c3; last milestone kernel (dev:c2)",
            "  exp  stopped  no memory taken  at dev:c1; last milestone rootfs (dev:c1)",
            "  fresh  starting  2048 MiB  no node yet; no milestone yet",
            "Jobs: 1 running",
            "  j0123456789  verify.run  dev  running for 42 s",
            "Verdicts: the last that was not a pass is e7 (workspace dev, fail)",
            "  step 3 assert: exec exited with 1, expected 0",
            "  last 2 serial lines:",
            "    [ OK ] Reached target",
            "    login: ",
            "Reviews: 1 waiting for a person; none decided yet",
        ];
        assert_eq!(text.lines().collect::<Vec<_>>(), expected);
        assert!(!sysemble_api::i18n::has_chinese(&text));
    }

    #[test]
    fn an_inconclusive_verdict_shows_its_reason_and_no_serial_says_so() {
        let mut input = empty();
        input.last_not_pass = Some(LastVerdict {
            evidence: "e2".into(),
            workspace: "dev".into(),
            verdict: Verdict::Inconclusive,
            step: None,
            reason: Some("verifier_memory".into()),
            detail: None,
            serial_tail: vec![],
        });
        let text = summary_text(&input);
        let tail: Vec<&str> = text.lines().skip(3).collect();
        assert_eq!(
            tail,
            [
                "判定：最近一次不是 pass 的是 e2（工位 dev，inconclusive，reason=verifier_memory）",
                "  串口：没有输出",
                "确认：没有确认事项",
            ]
        );
    }

    #[test]
    fn the_milestone_is_the_nearest_one_above_the_position() {
        let dev = workspace(
            "dev",
            EnvState::Ready,
            None,
            Some("c4"),
            vec![
                meta("c1", None, Some("rootfs")),
                meta("c2", Some("c1"), None),
                // A later milestone on another branch: not above c4.
                meta("c3", Some("c2"), Some("kernel")),
                meta("c4", Some("c2"), None),
            ],
        );
        let exp = workspace(
            "exp",
            EnvState::Ready,
            Some(("dev", "c3")),
            Some("c1"),
            vec![meta("c1", None, None)],
        );
        let all = [dev, exp];
        let by_name: BTreeMap<&str, &WorkspaceNodes> =
            all.iter().map(|w| (w.name.as_str(), w)).collect();
        let found = |workspace: &str, checkpoint: &str| {
            last_milestone(&NodeRef::new(workspace, checkpoint), &by_name)
                .map(|(node, stage)| (node.id(), stage))
        };
        assert_eq!(found("dev", "c4"), Some(("dev:c1".into(), "rootfs".into())));
        // A milestone is its own last milestone.
        assert_eq!(found("dev", "c3"), Some(("dev:c3".into(), "kernel".into())));
        // Across the origin.
        assert_eq!(found("exp", "c1"), Some(("dev:c3".into(), "kernel".into())));
        assert_eq!(found("dev", "c9"), None);
    }

    #[test]
    fn loops_in_damaged_data_end() {
        let all = [workspace(
            "dev",
            EnvState::Stopped,
            Some(("dev", "c1")),
            Some("c2"),
            vec![meta("c1", Some("c2"), None), meta("c2", Some("c1"), None)],
        )];
        let by_name: BTreeMap<&str, &WorkspaceNodes> =
            all.iter().map(|w| (w.name.as_str(), w)).collect();
        assert_eq!(last_milestone(&NodeRef::new("dev", "c2"), &by_name), None);
    }

    #[test]
    fn it_never_exceeds_forty_lines_and_says_what_it_left_out() {
        let mut input = empty();
        for index in 0..30 {
            input.workspaces.push(workspace(
                &format!("w{index:02}"),
                EnvState::Stopped,
                None,
                None,
                vec![],
            ));
        }
        for index in 0..25 {
            input.jobs.push(RunningJob {
                id: format!("j{index:010}"),
                kind: "env.exec".into(),
                env: None,
                running_s: index,
            });
        }
        input.last_not_pass = Some(LastVerdict {
            evidence: "e1".into(),
            workspace: "w00".into(),
            verdict: Verdict::Fail,
            step: Some((1, "assert".into())),
            reason: None,
            detail: Some("x".into()),
            serial_tail: (0..500).map(|n| format!("line {n}")).collect(),
        });
        input.reviews = ReviewDigest {
            waiting: 9,
            decided: (0..20)
                .map(|n| DecidedReview {
                    review: format!("r{n}"),
                    node: NodeRef::new("w00", "c1"),
                    confirmed: false,
                    decided_at: "2026-12-07T10:00:00.000Z".into(),
                    note: Some("n".repeat(400)),
                })
                .collect(),
        };
        let text = summary_text(&input);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), SUMMARY_MAX_LINES - 1, "{text}");
        assert!(SummaryResult { text: text.clone() }.is_well_formed());
        assert!(lines.contains(&"  另有 18 台没有列出"));
        assert!(lines.contains(&"  另有 17 个没有列出"));
        // The serial lines kept are the last ones.
        assert_eq!(lines[lines.len() - 5], "    line 499");
        assert!(lines[lines.len() - 4].starts_with("确认：9 项等人确认；"));
        assert!(lines.iter().all(|line| line.chars().count() <= LINE_WIDTH));
        assert!(lines.contains(&"  串口最后 8 行："));
        assert!(!text.contains("line 491"));
        // Every part is still there.
        for start in ["工位：", "任务：", "判定：", "确认："] {
            assert!(lines.iter().any(|line| line.starts_with(start)), "{start}");
        }
    }

    #[test]
    fn the_last_guard_cuts_at_forty_lines() {
        let many: Vec<String> = (1..=100).map(|n| format!("line {n}")).collect();
        let text = finish(many);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), SUMMARY_MAX_LINES);
        assert_eq!(lines.len(), 40);
        assert_eq!(lines[0], "line 1");
        assert_eq!(lines[39], "line 40");
        assert!(!text.ends_with('\n'));
        // Fewer lines are left alone.
        assert_eq!(finish(vec!["a".into(), "b".into()]), "a\nb");
        assert_eq!(finish(vec![]), "");
    }

    #[test]
    fn the_fixed_shares_fit_the_limit() {
        // header + workspaces + overflow + jobs header + jobs + overflow
        // + verdict + step + serial header + serial lines
        // + confirmation header + decisions
        let worst = 1
            + WORKSPACE_LINES
            + 1
            + 1
            + JOB_LINES
            + 1
            + 1
            + 1
            + 1
            + SERIAL_LINES
            + 1
            + REVIEW_LINES;
        assert!(worst <= SUMMARY_MAX_LINES, "{worst}");
    }

    #[test]
    fn serial_text_cannot_add_lines_or_run_on() {
        let mut input = empty();
        input.last_not_pass = Some(LastVerdict {
            evidence: "e1".into(),
            workspace: "dev".into(),
            verdict: Verdict::Fail,
            step: None,
            reason: None,
            detail: None,
            serial_tail: vec!["a\nb\rc\u{1b}[31md\te".into(), "x".repeat(500)],
        });
        let text = summary_text(&input);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 8, "{text}");
        assert_eq!(lines[5], "    a b c [31md e");
        assert_eq!(lines[6].chars().count(), LINE_WIDTH);
        assert!(lines[6].ends_with('…'));
    }

    #[test]
    fn there_is_no_advice() {
        // The summary states; it does not tell the reader what to do.
        let mut input = empty();
        input.last_not_pass = Some(LastVerdict {
            evidence: "e1".into(),
            workspace: "dev".into(),
            verdict: Verdict::Fail,
            step: Some((2, "wait".into())),
            reason: None,
            detail: None,
            serial_tail: vec![],
        });
        let text = summary_text(&input);
        for word in ["建议", "应该", "请", "可以试", "需要你"] {
            assert!(!text.contains(word), "{word} in:\n{text}");
        }
    }
}
