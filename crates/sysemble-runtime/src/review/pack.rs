//! The review pack (M4 contract Q6 item 1, revision 2): gathered from the
//! node records, the evidence, the operation log and the metadata of files
//! in the shared directory; the rules are in `rules.rs`.
//!
//! Read-only. Nothing here runs anything in a workspace, opens a file in the
//! shared directory, or follows a link there: images are looked at with
//! `lstat` one level at a time (contract L12, everything a workspace can
//! write is untrusted).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use sysemble_api::{
    ApiError, BaseIs, CheckStep, CheckpointKind, ErrorCode, EvidenceManifest, InputRole, NodeName,
    NodeRef, PackBase, PackCheck, PackOperation, PackSide, PackVerdict, Quoted, QuotedFrom,
    ReviewDiffParams, ReviewDiffResult, ReviewPack, ReviewPackParams, ReviewPackResult,
    ReviewState, StepKind, TextSource, Verdict, PACK_OPERATIONS_MAX,
};

use serde_json::json;

use super::rules::{self, ImageFacts, ImageNow, RuleInput, SideFacts, VerdictFacts};
use crate::i18n::{fill, tr};
use crate::nodes::{NodeMeta, WorkspaceNodes};
use crate::oplog::{parse_timestamp, QueryFilters};
use crate::supervisor::Supervisor;

/// `review.pack`.
pub fn pack(
    supervisor: &Supervisor,
    params: &ReviewPackParams,
    session: &str,
) -> Result<ReviewPack, ApiError> {
    let problems = ReviewPackParams::which_problems(
        &serde_json::to_value(params).map_err(|error| ApiError::internal(error.to_string()))?,
    );
    if let Some(problem) = problems.into_iter().next() {
        return Err(ApiError::invalid(problem));
    }
    let reviews = supervisor.reviews().all();
    let (node, review, agent_note) = match (&params.review, &params.node) {
        (Some(id), _) => {
            let record = reviews
                .iter()
                .find(|record| &record.review == id)
                .ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::SysembleNotFound,
                        format!("no request for confirmation `{id}`"),
                    )
                })?;
            if let Some(env) = params.env.as_deref().filter(|env| *env != record.env) {
                return Err(ApiError::invalid(format!(
                    "request `{id}` is about workspace `{}`, not `{env}`",
                    record.env
                )));
            }
            (
                NodeRef::new(&record.env, &record.node),
                Some(record.review.clone()),
                record
                    .agent_note
                    .as_ref()
                    .map(|note| Quoted::new(note, QuotedFrom::AgentNote)),
            )
        }
        (None, Some(checkpoint)) => {
            let env = supervisor.resolve(params.env.as_deref(), session)?;
            (NodeRef::new(&env, checkpoint), None, None)
        }
        (None, None) => unreachable!("checked above"),
    };

    let workspaces = supervisor.node_data();
    let Some(meta) = meta_of(&workspaces, &node) else {
        return Err(ApiError::new(
            ErrorCode::SysembleNotFound,
            format!(
                "workspace `{}` has no checkpoint `{}`",
                node.workspace, node.checkpoint
            ),
        )
        .with_next(format!("sysemble env tree {}", node.workspace)));
    };

    // The line, nearest first, and the node compared with.
    let line = ancestors(&workspaces, &node);
    let confirmed = line.iter().position(|ancestor| {
        crate::review::ReviewStore::mark_of(&reviews, &ancestor.workspace, &ancestor.checkpoint)
            .is_some_and(|mark| mark.state == ReviewState::Confirmed)
    });
    let base = match confirmed {
        Some(index) => Some((index, BaseIs::Confirmed)),
        None if line.is_empty() => None,
        None => Some((line.len() - 1, BaseIs::LineStart)),
    };
    let base_node = base.map(|(index, _)| line[index].clone());

    // What was done in between.
    let mut on_the_way: BTreeSet<String> = BTreeSet::new();
    on_the_way.insert(node.workspace.clone());
    for ancestor in &line[..base.map_or(line.len(), |(index, _)| index + 1)] {
        on_the_way.insert(ancestor.workspace.clone());
    }
    let kind_of = |node: &NodeRef| {
        meta_of(&workspaces, node).map_or(CheckpointKind::Manual, |meta| meta.kind)
    };
    let (between, between_omitted, between_note) = operations(
        supervisor,
        (&node, meta.kind),
        base_node.as_ref().map(|base| (base, kind_of(base))),
        &on_the_way,
    );

    // The two sides.
    let links = supervisor.evidence_links();
    let unreadable: Vec<String> = links
        .unreadable
        .iter()
        .filter(|id| id.as_str() != ".")
        .cloned()
        .collect();
    let (node_side, node_facts, node_manifests) =
        side(supervisor, &node, meta, &links.links, &unreadable);
    let base_sides = base_node.as_ref().and_then(|base| {
        meta_of(&workspaces, base).map(|meta| side(supervisor, base, meta, &links.links, &[]))
    });

    let images = images_of(supervisor, node_manifests.last());
    let input = RuleInput {
        node: node_facts,
        base: base_sides.as_ref().map(|(_, facts, _)| facts.clone()),
        images,
    };
    let checks = checks_of(&input);
    let results = rules::evaluate(&input);
    let statement = rules::statement(&results);

    Ok(ReviewPack {
        node: name_of(&node),
        review,
        agent_note,
        base: base.map(|(index, is)| PackBase {
            node: name_of(&line[index]),
            is,
        }),
        between,
        between_omitted,
        between_note,
        node_side,
        base_side: base_sides.map(|(side, _, _)| side),
        checks,
        rules: results,
        statement,
        diff: None,
    })
}

/// `review.diff`: the pack, worked out now, and in a job the comparison of
/// the two nodes' disks in a closed validation machine (revision 2, item 1).
/// With no node to compare with, the node's disk is compared with its
/// workspace's base image.
pub fn start_diff(
    supervisor: &Arc<Supervisor>,
    params: &ReviewDiffParams,
    session: &str,
) -> Result<ReviewDiffResult, ApiError> {
    let mut pack = pack(supervisor, &params.which(), session)?;
    if supervisor.guest_tool_path().is_none() {
        return Err(ApiError::new(
            ErrorCode::SysembleInternal,
            "sysemble-guest is missing; build it with tools/build-guest.sh \
             (or set SYSEMBLE_GUEST_TOOL / install it in the app bundle)",
        ));
    }
    if crate::runner::active_count(supervisor.home()) > 0 {
        return Err(ApiError::new(
            ErrorCode::SysembleBusy,
            "the validation machine is in use (a verdict or a comparison); there is one at a time",
        )
        .with_next("try again when it has finished: sysemble job list"));
    }
    let disk_of = |node: &NodeName| {
        supervisor
            .checkpoint_disk_path(&node.env, &node.checkpoint)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("the disk of {node} is not there"),
                )
            })
    };
    let new = disk_of(&pack.node)?;
    let (old, baseline) = match &pack.base {
        Some(base) => (
            disk_of(&base.node)?,
            json!({"kind": "checkpoint", "env": base.node.env, "checkpoint": base.node.checkpoint}),
        ),
        None => {
            let record = supervisor.record(&pack.node.env).ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("workspace `{}` does not exist", pack.node.env),
                )
            })?;
            let reference = Some(record.image.reference.as_str()).filter(|r| !r.is_empty());
            let image = supervisor.resolve_image(reference)?;
            let disk = image.dir.join("disk.img");
            if !disk.is_file() {
                return Err(ApiError::internal(format!(
                    "the base image disk {} is missing",
                    disk.display()
                )));
            }
            (
                disk,
                json!({"kind": "base_image", "image": image.reference}),
            )
        }
    };
    let job_supervisor = Arc::clone(supervisor);
    let job = supervisor.jobs.spawn_host(
        "review.diff",
        Some(pack.node.env.clone()),
        session,
        move |job| {
            let job = Arc::new(job);
            let started = std::time::Instant::now();
            let compared =
                crate::diff::compare_disks(&job_supervisor, &old, &new, false, &job, started)?;
            let mut diff = compared.payload;
            if let Some(object) = diff.as_object_mut() {
                object.insert("baseline".to_string(), baseline);
                object.insert(
                    "timings_ms".to_string(),
                    json!({
                        "runner_start": compared.runner_start_ms,
                        "deliver": compared.deliver_ms,
                        "compare": compared.compare_ms,
                        "destroy": compared.destroy_ms,
                        "total": started.elapsed().as_millis() as u64,
                    }),
                );
            }
            pack.diff = Some(diff);
            serde_json::to_value(ReviewPackResult { pack })
                .map_err(|error| ApiError::internal(error.to_string()))
        },
    )?;
    Ok(ReviewDiffResult { job })
}

fn name_of(node: &NodeRef) -> NodeName {
    NodeName::new(&node.workspace, &node.checkpoint)
}

fn meta_of<'a>(workspaces: &'a [WorkspaceNodes], node: &NodeRef) -> Option<&'a NodeMeta> {
    workspaces
        .iter()
        .find(|workspace| workspace.name == node.workspace)?
        .checkpoints
        .iter()
        .find(|meta| meta.id == node.checkpoint)
}

/// The nodes before `node` on its line, nearest first: the parent in the
/// same workspace, and from a workspace's first checkpoint the node it was
/// started from. Ends where a node is gone or a loop in damaged data would
/// begin.
pub(crate) fn ancestors(workspaces: &[WorkspaceNodes], node: &NodeRef) -> Vec<NodeRef> {
    let mut line = Vec::new();
    let mut seen: BTreeSet<NodeRef> = BTreeSet::new();
    seen.insert(node.clone());
    let mut current = node.clone();
    while let Some(workspace) = workspaces
        .iter()
        .find(|workspace| workspace.name == current.workspace)
    {
        let Some(meta) = workspace
            .checkpoints
            .iter()
            .find(|meta| meta.id == current.checkpoint)
        else {
            break;
        };
        let next = match (&meta.parent, &workspace.origin) {
            (Some(parent), _) => NodeRef::new(&workspace.name, parent),
            (None, Some(origin)) => origin.clone(),
            (None, None) => break,
        };
        if meta_of(workspaces, &next).is_none() || !seen.insert(next.clone()) {
            break;
        }
        line.push(next.clone());
        current = next;
    }
    line
}

/// The operations on the line's workspaces after `base` was made, up to
/// `node`; the newest [`PACK_OPERATIONS_MAX`] of them.
fn operations(
    supervisor: &Supervisor,
    (node, node_kind): (&NodeRef, CheckpointKind),
    base: Option<(&NodeRef, CheckpointKind)>,
    workspaces: &BTreeSet<String>,
) -> (Vec<PackOperation>, u64, Option<String>) {
    let Some(until) = supervisor.oplog_seq_of(&node.workspace, &node.checkpoint) else {
        return (
            Vec::new(),
            0,
            Some(
                tr("这个节点没有记下当时操作记录的位置（M2 之前打的），列不出中间的操作")
                    .to_string(),
            ),
        );
    };
    let (after, note) = match base {
        None => (0, None),
        Some((base, _)) => match supervisor.oplog_seq_of(&base.workspace, &base.checkpoint) {
            Some(seq) => (seq, None),
            None => (
                0,
                Some(fill(
                    "比较的节点 {node} 没有记下操作记录的位置，从记录的开头列起",
                    &[("node", &base.id())],
                )),
            ),
        },
    };
    let Ok(oplog) = supervisor.oplog() else {
        return (Vec::new(), 0, Some(tr("操作记录不可用").to_string()));
    };
    let found = match oplog.query(&QueryFilters::default()) {
        Ok(found) => found,
        Err(error) => {
            return (
                Vec::new(),
                0,
                Some(fill("操作记录读不出：{error}", &[("error", &error)])),
            )
        }
    };
    // Where the log stood is recorded when a checkpoint is made (L12). An
    // `env.checkpoint` is recorded when it has answered, so after that:
    // its own record is the first `env.checkpoint` for its workspace after
    // it. A verdict's automatic checkpoint is made inside the verdict's job,
    // after `verify.run` was recorded: its own record is already counted.
    // Between two nodes is from after the first one's own record up to the
    // second one's.
    let own = |workspace: &str, seq: u64, kind: CheckpointKind| {
        if kind == CheckpointKind::Auto {
            return seq;
        }
        found
            .records
            .iter()
            .find(|record| {
                record.seq > seq && record.target == workspace && record.method == "env.checkpoint"
            })
            .map_or(seq, |record| record.seq)
    };
    let until = own(&node.workspace, until, node_kind);
    let after = match base {
        Some((base, kind)) if note.is_none() => own(&base.workspace, after, kind),
        _ => after,
    };
    let mut between: Vec<PackOperation> = found
        .records
        .into_iter()
        .filter(|record| record.seq > after && record.seq <= until)
        .filter(|record| workspaces.contains(&record.target))
        .map(|record| PackOperation {
            seq: record.seq,
            ts: record.ts,
            actor: record.actor,
            method: record.method,
            target: record.target,
            result: record.result,
        })
        .collect();
    let omitted = between.len().saturating_sub(PACK_OPERATIONS_MAX);
    between.drain(..omitted);
    (between, omitted as u64, note)
}

/// One side: its record, its verdicts as the pack shows them, the facts the
/// rules need, and the manifests (oldest first).
fn side(
    supervisor: &Supervisor,
    node: &NodeRef,
    meta: &NodeMeta,
    links: &[crate::nodes::EvidenceLink],
    unreadable: &[String],
) -> (PackSide, SideFacts, Vec<EvidenceManifest>) {
    let mut ids: Vec<&str> = links
        .iter()
        .filter(|link| &link.node == node)
        .map(|link| link.id.as_str())
        .collect();
    ids.sort_by_key(|id| evidence_number(id));
    let mut manifests = Vec::new();
    let mut lost = unreadable.to_vec();
    for id in ids {
        match supervisor.evidence().manifest_of(id) {
            Some(manifest) => manifests.push(manifest),
            None => lost.push(id.to_string()),
        }
    }
    let mut verdicts = Vec::new();
    let mut facts = Vec::new();
    for manifest in &manifests {
        let asserts = asserts_in(supervisor, &manifest.id);
        let check_file = manifest.inputs.check_file.clone();
        verdicts.push(PackVerdict {
            evidence: manifest.id.clone(),
            created_at: manifest.created_at.clone(),
            verdict: manifest.verdict,
            reason: manifest.reason,
            tally: manifest.tally,
            check_file: check_file
                .as_ref()
                .map(|file| Quoted::new(file, QuotedFrom::CheckFile)),
            check_sha256: manifest.inputs.check_sha256.clone(),
            asserts,
        });
        let steps = || manifest.runs.iter().flat_map(|run| run.steps.iter());
        facts.push(VerdictFacts {
            evidence: manifest.id.clone(),
            verdict: manifest.verdict,
            check_file,
            check_sha256: manifest.inputs.check_sha256.clone(),
            asserts,
            runs: manifest.runs.iter().map(|run| run.verdict).collect(),
            passed_on_recognition: steps()
                .any(|step| step.verdict == Verdict::Pass && step.source == Some(TextSource::Ocr)),
            assert_passed: steps().any(|step| {
                let asserts = matches!(step.kind, StepKind::Assert | StepKind::Audit)
                        // An inventory that something was expected of.
                        || (step.kind == StepKind::Sbom && !step.params["expect"].is_null());
                asserts && step.verdict == Verdict::Pass
            }),
        });
    }
    let side = PackSide {
        node: name_of(node),
        kind: meta.kind,
        stage: meta.stage.clone(),
        label: meta
            .label
            .as_ref()
            .map(|label| Quoted::new(label, QuotedFrom::CheckpointLabel)),
        created_at: meta.created_at.clone(),
        repo_commit: meta.repo.commit.clone(),
        repo_dirty: meta.repo.dirty,
        verdicts,
        unreadable: lost.clone(),
    };
    let facts = SideFacts {
        verdicts: facts,
        unreadable: lost,
        repo_dirty: meta.repo.dirty,
    };
    (side, facts, manifests)
}

fn evidence_number(id: &str) -> (u64, String) {
    let number = id
        .strip_prefix('e')
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(u64::MAX);
    (number, id.to_string())
}

/// `assert` and `audit` steps, and inventories that something is expected of,
/// in the copy of the check definition kept with the evidence.
fn asserts_in(supervisor: &Supervisor, id: &str) -> Option<u32> {
    let text = fs::read(supervisor.evidence().dir_of(id).join("check.yaml")).ok()?;
    let definition = Supervisor::parse_check_definition(&text).ok()?;
    Some(
        definition
            .steps
            .iter()
            .filter(|step| match step {
                CheckStep::Assert(_) | CheckStep::Audit(_) => true,
                CheckStep::Sbom(sbom) => sbom.asserts(),
                _ => false,
            })
            .count() as u32,
    )
}

/// Each definition name on either side, with each side's latest verdict of
/// that name.
fn checks_of(input: &RuleInput) -> Vec<PackCheck> {
    let latest = |side: &SideFacts, name: &str| -> Option<VerdictFacts> {
        side.verdicts
            .iter()
            .rev()
            .find(|verdict| verdict.check_file.as_deref() == Some(name))
            .cloned()
    };
    let mut names: BTreeSet<String> = BTreeSet::new();
    for side in std::iter::once(&input.node).chain(input.base.iter()) {
        for verdict in &side.verdicts {
            if let Some(name) = &verdict.check_file {
                names.insert(name.clone());
            }
        }
    }
    names
        .into_iter()
        .map(|name| {
            let mine = latest(&input.node, &name);
            let theirs = input.base.as_ref().and_then(|base| latest(base, &name));
            PackCheck {
                check_file: Quoted::new(&name, QuotedFrom::CheckFile),
                node: mine.as_ref().map(|v| v.evidence.clone()),
                base: theirs.as_ref().map(|v| v.evidence.clone()),
                same_definition: match (&mine, &theirs) {
                    (Some(a), Some(b)) => Some(a.check_sha256 == b.check_sha256),
                    _ => None,
                },
                node_asserts: mine.and_then(|v| v.asserts),
                base_asserts: theirs.and_then(|v| v.asserts),
            }
        })
        .collect()
}

/// The images the node's latest verdict took, and what the shared directory
/// says about each now (revision 2, item 4).
fn images_of(supervisor: &Supervisor, latest: Option<&EvidenceManifest>) -> Vec<ImageFacts> {
    let Some(manifest) = latest else {
        return Vec::new();
    };
    let images = manifest
        .inputs
        .files
        .iter()
        .filter(|file| file.role == InputRole::Image);
    let root = supervisor
        .record(&manifest.workspace)
        .map(|record| record.repo.host)
        .filter(|host| !host.is_empty());
    let verdict_ms = parse_timestamp(&manifest.created_at);
    images
        .map(|file| {
            let now = if manifest.bisect.is_some() {
                ImageNow::NotCompared(
                    tr("二分的证据：输入取自某一步的源目录，不是共享目录本身，不比").to_string(),
                )
            } else if sysemble_api::local_image_name(&file.path).is_some() {
                ImageNow::NotCompared(
                    tr("本机镜像由运行时自己保管，不在共享目录里，不比").to_string(),
                )
            } else {
                match (&root, verdict_ms) {
                    (None, _) => ImageNow::NotCompared(fill(
                        "工位 {env} 的共享目录已不知道在哪里，不比",
                        &[("env", &manifest.workspace)],
                    )),
                    (_, None) => ImageNow::NotCompared(tr("证据的时刻读不出，不比").to_string()),
                    (Some(root), Some(verdict_ms)) => {
                        look(Path::new(root), &file.path, file.size, verdict_ms)
                    }
                }
            };
            ImageFacts {
                path: file.path.clone(),
                now,
            }
        })
        .collect()
}

/// `path` under `root`, each level by `lstat`: a link anywhere, or anything
/// but a plain file at the end, is "not a file".
pub(crate) fn look(root: &Path, path: &str, size_then: u64, verdict_ms: i64) -> ImageNow {
    let relative = Path::new(path);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return ImageNow::NotCompared(tr("路径不是共享目录里的相对路径，不比").to_string());
    }
    let mut at = PathBuf::from(root);
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        at.push(component);
        let Ok(metadata) = fs::symlink_metadata(&at) else {
            return ImageNow::NotAFile;
        };
        let last = components.peek().is_none();
        if metadata.file_type().is_symlink()
            || (last && !metadata.is_file())
            || (!last && !metadata.is_dir())
        {
            return ImageNow::NotAFile;
        }
        if last {
            if metadata.len() != size_then {
                return ImageNow::Resized {
                    then: size_then,
                    now: metadata.len(),
                };
            }
            let modified_ms = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|since| since.as_millis() as i64);
            return match modified_ms {
                Some(modified) if modified > verdict_ms => ImageNow::ModifiedAfter,
                Some(_) => ImageNow::Unchanged,
                None => ImageNow::NotCompared(tr("文件的修改时间读不出，不比").to_string()),
            };
        }
    }
    ImageNow::NotAFile
}

#[cfg(test)]
mod tests {
    use super::*;
    use sysemble_api::{EnvState, RepoPoint};

    fn meta(id: &str, parent: Option<&str>) -> NodeMeta {
        NodeMeta {
            id: id.to_string(),
            parent: parent.map(str::to_string),
            kind: CheckpointKind::Manual,
            stage: None,
            label: None,
            created_at: "2026-12-07T10:00:00.000Z".to_string(),
            repo: RepoPoint::UNKNOWN,
        }
    }

    fn workspace(name: &str, origin: Option<(&str, &str)>, metas: Vec<NodeMeta>) -> WorkspaceNodes {
        WorkspaceNodes {
            name: name.to_string(),
            state: EnvState::Ready,
            origin: origin.map(|(w, c)| NodeRef::new(w, c)),
            head: None,
            checkpoints: metas,
        }
    }

    #[test]
    fn the_line_goes_through_parents_and_origins_and_stops_at_loops() {
        let all = vec![
            workspace("dev", None, vec![meta("c1", None), meta("c2", Some("c1"))]),
            workspace(
                "exp",
                Some(("dev", "c2")),
                vec![meta("c1", None), meta("c2", Some("c1"))],
            ),
        ];
        let line = ancestors(&all, &NodeRef::new("exp", "c2"));
        assert_eq!(
            line.iter().map(NodeRef::id).collect::<Vec<_>>(),
            ["exp:c1", "dev:c2", "dev:c1"]
        );
        assert!(ancestors(&all, &NodeRef::new("dev", "c1")).is_empty());
        let looped = vec![workspace(
            "dev",
            Some(("dev", "c2")),
            vec![meta("c1", None), meta("c2", Some("c1"))],
        )];
        assert_eq!(
            ancestors(&looped, &NodeRef::new("dev", "c2"))
                .iter()
                .map(NodeRef::id)
                .collect::<Vec<_>>(),
            ["dev:c1"]
        );
    }

    #[test]
    fn an_image_is_looked_at_without_following_links() {
        let root = std::env::temp_dir().join(format!(
            "sysemble-pack-look-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("out")).unwrap();
        fs::write(root.join("out/disk.img"), b"0123456789").unwrap();
        let later = i64::MAX;
        assert_eq!(look(&root, "out/disk.img", 10, later), ImageNow::Unchanged);
        assert_eq!(
            look(&root, "out/disk.img", 9, later),
            ImageNow::Resized { then: 9, now: 10 }
        );
        assert_eq!(look(&root, "out/disk.img", 10, 0), ImageNow::ModifiedAfter);
        assert_eq!(look(&root, "out/gone.img", 10, later), ImageNow::NotAFile);
        assert_eq!(look(&root, "out", 10, later), ImageNow::NotAFile);
        std::os::unix::fs::symlink(root.join("out"), root.join("via")).unwrap();
        assert_eq!(look(&root, "via/disk.img", 10, later), ImageNow::NotAFile);
        std::os::unix::fs::symlink(root.join("out/disk.img"), root.join("link.img")).unwrap();
        assert_eq!(look(&root, "link.img", 10, later), ImageNow::NotAFile);
        assert!(matches!(
            look(&root, "../x", 10, later),
            ImageNow::NotCompared(_)
        ));
        let _ = fs::remove_dir_all(&root);
    }
}
