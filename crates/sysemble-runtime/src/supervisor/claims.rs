//! Claims, a person's confirmation of a check, and what the evidence makes
//! of a claim now (MC contract, sections 4 to 6).
//!
//! Two files in the workspace's directory, which nothing in the workspace
//! can see: `claims.json` (what was claimed, what was confirmed) and
//! `comparisons.json` (which verdicts belong together, see
//! [`super::compare`]). What a claim comes to is never written down: it is
//! computed from these and from the registered evidence each time.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sysemble_api::{
    Actor, ApiError, CheckConfirmParams, CheckShowParams, CheckShowResult, CheckStatusParams,
    CheckStatusResult, ClaimAddParams, ClaimAddResult, ClaimCounts, ClaimEffect, ClaimInfo,
    ClaimListParams, ClaimListResult, ClaimWithdrawParams, ClaimWithdrawResult, CompareResult,
    ErrorCode, EvidenceListParams, EvidencePair, EvidenceSummary, PairRole, ProbeResult, Verdict,
    VerdictSide, CLAIM_TEXT_MAX,
};

use super::checks::parse_check;
use super::states::is_state_verdict;
use super::verdicts::hex;
use super::{now_timestamp, write_json_atomic, Supervisor, WorkspaceRecord};

pub(super) const CLAIMS_FILE: &str = "claims.json";
pub(super) const RUNS_FILE: &str = "comparisons.json";
/// The confirmed contents, each named by its digest.
pub(super) const CONFIRMED_DIR: &str = "confirmed-checks";
const VERSION: u32 = 1;

/// One reading and rewriting of these files at a time. They are small, and
/// written seldom; one lock for all workspaces is enough.
static FILES: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ClaimRecord {
    id: String,
    text: String,
    check: String,
    #[serde(default)]
    base: Option<String>,
    by: Actor,
    at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    withdrawn_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    withdrawn_by: Option<Actor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Confirmation {
    path: String,
    sha256: String,
    at: String,
    by: Actor,
    session: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ClaimsFile {
    version: u32,
    /// The number the next claim gets; numbers are not used twice.
    next: u64,
    claims: Vec<ClaimRecord>,
    /// Oldest first.
    confirmed: Vec<Confirmation>,
}

impl Default for ClaimsFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            next: 1,
            claims: Vec::new(),
            confirmed: Vec::new(),
        }
    }
}

impl ClaimsFile {
    fn confirms(&self, sha256: &str) -> bool {
        self.confirmed.iter().any(|one| one.sha256 == sha256)
    }

    fn status(&self, path: &str, sha256: String) -> CheckStatusResult {
        let confirmed = self.confirms(&sha256);
        let last = self
            .confirmed
            .iter()
            .rev()
            .find(|one| one.path == path && (!confirmed || one.sha256 == sha256))
            .or_else(|| {
                self.confirmed
                    .iter()
                    .rev()
                    .find(|one| confirmed && one.sha256 == sha256)
            });
        CheckStatusResult {
            confirmed,
            confirmed_sha256: last.map(|one| one.sha256.clone()),
            confirmed_at: last.map(|one| one.at.clone()),
            changed_since_confirmed: !confirmed && last.is_some(),
            sha256,
        }
    }
}

/// Where a comparison or a probe stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RunState {
    Running,
    Done,
    Failed,
    Cancelled,
    /// The runtime went away in the middle.
    Interrupted,
}

/// One comparison or probe: written before its first machine is made, so
/// that evidence it leaves is known for what it is whatever happens.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct RunEntry {
    pub(super) id: String,
    /// `verify.compare` or `verify.probe`.
    pub(super) kind: String,
    pub(super) job: String,
    pub(super) state: RunState,
    pub(super) at: String,
    #[serde(default)]
    pub(super) finished_at: Option<String>,
    pub(super) check: String,
    pub(super) check_sha256: String,
    /// The states compared; a probe has only `head`.
    #[serde(default)]
    pub(super) base: Option<String>,
    #[serde(default)]
    pub(super) head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) compare: Option<CompareResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) probe: Option<ProbeResult>,
}

impl RunEntry {
    /// The part of it that the evidence `id` was.
    fn pair(&self, id: &str) -> Option<EvidencePair> {
        let named = |side: &Option<VerdictSide>| side.as_ref().map(|side| side.evidence.clone());
        let (first, second, roles) = match (&self.compare, &self.probe) {
            (Some(pair), _) => (
                named(&pair.base),
                named(&pair.head),
                (PairRole::Base, PairRole::Head),
            ),
            (None, Some(probe)) => (
                named(&probe.control),
                probe.evidence.clone(),
                (PairRole::Control, PairRole::Defect),
            ),
            (None, None) => return None,
        };
        let (role, other) = if first.as_deref() == Some(id) {
            (roles.0, second)
        } else if second.as_deref() == Some(id) {
            (roles.1, first)
        } else {
            return None;
        };
        Some(EvidencePair {
            id: self.id.clone(),
            role,
            other,
            effect: self.compare.as_ref().map(|compare| compare.effect),
            sensitive: self.probe.as_ref().and_then(|probe| probe.sensitive),
        })
    }

    /// The one verdict of it that says what the state is like: the `head`
    /// side, or the run without the defect.
    fn ordinary(&self) -> Option<&str> {
        if self.state != RunState::Done {
            return None;
        }
        self.compare
            .as_ref()
            .and_then(|compare| compare.head.as_ref())
            .or_else(|| self.probe.as_ref().and_then(|probe| probe.control.as_ref()))
            .map(|side| side.evidence.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct RunsFile {
    version: u32,
    next: u64,
    /// Oldest first.
    pub(super) runs: Vec<RunEntry>,
}

impl Default for RunsFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            next: 1,
            runs: Vec::new(),
        }
    }
}

/// `None`: there is no file. A file that is there and cannot be read or
/// parsed is an error, never an empty one: it would be written over.
fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, ApiError> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ApiError::internal(format!(
                "cannot read {}: {error}",
                path.display()
            )))
        }
    };
    let damaged = |why: String| {
        ApiError::internal(format!(
            "{} cannot be used ({why}); nothing was changed",
            path.display()
        ))
    };
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| damaged(error.to_string()))?;
    if value.get("version").and_then(serde_json::Value::as_u64) != Some(u64::from(VERSION)) {
        return Err(damaged("it is of another version".to_string()));
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|error| damaged(error.to_string()))
}

fn write<T: Serialize>(path: &Path, value: &T) -> Result<(), ApiError> {
    write_json_atomic(path, value)
        .and_then(|()| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        })
        .map_err(|error| ApiError::internal(format!("cannot write {}: {error}", path.display())))
}

impl Supervisor {
    fn chain_file(&self, workspace: &str, name: &str) -> PathBuf {
        self.paths(workspace).dir.join(name)
    }

    fn claims_of(&self, workspace: &str) -> Result<ClaimsFile, ApiError> {
        Ok(read(&self.chain_file(workspace, CLAIMS_FILE))?.unwrap_or_default())
    }

    pub(super) fn runs_of(&self, workspace: &str) -> Result<RunsFile, ApiError> {
        Ok(read(&self.chain_file(workspace, RUNS_FILE))?.unwrap_or_default())
    }

    fn change_claims<T>(
        &self,
        workspace: &str,
        change: impl FnOnce(&mut ClaimsFile) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let _files = FILES.lock().unwrap_or_else(|p| p.into_inner());
        let mut file = self.claims_of(workspace)?;
        let done = change(&mut file)?;
        write(&self.chain_file(workspace, CLAIMS_FILE), &file)?;
        Ok(done)
    }

    /// Write down a comparison or probe that is about to begin; its id.
    pub(super) fn begin_run(
        &self,
        workspace: &str,
        mut entry: RunEntry,
    ) -> Result<String, ApiError> {
        let _files = FILES.lock().unwrap_or_else(|p| p.into_inner());
        let mut file = self.runs_of(workspace)?;
        entry.id = format!("x{}", file.next);
        file.next += 1;
        let id = entry.id.clone();
        file.runs.push(entry);
        write(&self.chain_file(workspace, RUNS_FILE), &file)?;
        Ok(id)
    }

    /// Write down how it ended; the entry as it is now.
    pub(super) fn end_run(
        &self,
        workspace: &str,
        id: &str,
        change: impl FnOnce(&mut RunEntry),
    ) -> Result<RunEntry, ApiError> {
        let _files = FILES.lock().unwrap_or_else(|p| p.into_inner());
        let mut file = self.runs_of(workspace)?;
        let entry = file
            .runs
            .iter_mut()
            .find(|entry| entry.id == id)
            .ok_or_else(|| ApiError::internal(format!("the record {id} is gone")))?;
        change(entry);
        entry.finished_at = Some(now_timestamp());
        let ended = entry.clone();
        write(&self.chain_file(workspace, RUNS_FILE), &file)?;
        Ok(ended)
    }

    /// At start-up: what was under way when the runtime went away is over.
    pub(super) fn settle_runs(&self) {
        let _files = FILES.lock().unwrap_or_else(|p| p.into_inner());
        let names: Vec<String> = self.records().keys().cloned().collect();
        for name in names {
            let Ok(mut file) = self.runs_of(&name) else {
                continue;
            };
            let mut changed = false;
            for entry in &mut file.runs {
                if entry.state == RunState::Running {
                    entry.state = RunState::Interrupted;
                    entry.finished_at = Some(now_timestamp());
                    changed = true;
                }
            }
            if changed {
                let _ = write(&self.chain_file(&name, RUNS_FILE), &file);
            }
        }
    }

    /// The jobs whose evidence is not, or not all, about the state as it
    /// was found, with the one piece of each that is.
    fn aside(runs: &RunsFile) -> (BTreeSet<&str>, BTreeSet<&str>) {
        (
            runs.runs.iter().map(|entry| entry.job.as_str()).collect(),
            runs.runs.iter().filter_map(RunEntry::ordinary).collect(),
        )
    }

    /// Whether the evidence `id` of `job` failed as it was meant to, or on
    /// a state that is past: the side before the work, or a known defect
    /// (MC contract item 20). `summary` does not speak of it.
    pub(super) fn is_a_control(&self, workspace: &str, job: Option<&str>, id: &str) -> bool {
        let (Some(job), Ok(runs)) = (job, self.runs_of(workspace)) else {
            return false;
        };
        let (jobs, ordinary) = Self::aside(&runs);
        jobs.contains(job) && !ordinary.contains(id)
    }

    /// Whether a person has confirmed this content of a check here.
    pub(super) fn check_is_confirmed(&self, workspace: &str, sha256: &str) -> bool {
        self.claims_of(workspace)
            .is_ok_and(|file| file.confirms(sha256))
    }

    fn known(&self, name: &str) -> Result<WorkspaceRecord, ApiError> {
        self.record(name).ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("there is no workspace `{name}`"),
            )
        })
    }

    /// `checkpoint` and everything it was made from, newest first; empty
    /// when it is not there.
    pub(super) fn line_of(&self, workspace: &str, checkpoint: &str) -> Vec<String> {
        let metas = self.checkpoint_metas(workspace);
        let mut line: Vec<String> = Vec::new();
        let mut next = Some(checkpoint.to_string());
        while let Some(id) = next.take() {
            let Some(meta) = metas.iter().find(|meta| meta.id == id) else {
                break;
            };
            if line.contains(&id) {
                break;
            }
            line.push(id);
            next = meta.parent.clone();
        }
        line
    }

    /// `claim.add`.
    pub fn claim_add(
        &self,
        params: &ClaimAddParams,
        session: &str,
        actor: Actor,
    ) -> Result<ClaimAddResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let record = self.known(&name)?;
        let text = params.text.trim();
        if text.is_empty() || text.chars().count() > CLAIM_TEXT_MAX {
            return Err(ApiError::invalid(format!(
                "text: 1 to {CLAIM_TEXT_MAX} characters"
            )));
        }
        parse_check(&self.read_definition(&record.repo.host, &params.check)?)?;
        if let Some(base) = &params.base {
            self.must_precede(&name, base, record.head.as_deref())?;
        }
        self.change_claims(&name, |file| {
            let id = format!("k{}", file.next);
            file.next += 1;
            file.claims.push(ClaimRecord {
                id: id.clone(),
                text: text.to_string(),
                check: params.check.clone(),
                base: params.base.clone(),
                by: actor,
                at: now_timestamp(),
                withdrawn_at: None,
                withdrawn_by: None,
            });
            Ok(ClaimAddResult { id })
        })
    }

    /// `base` is a checkpoint of `workspace` on the line that leads to
    /// `head`, or `head` itself.
    pub(super) fn must_precede(
        &self,
        workspace: &str,
        base: &str,
        head: Option<&str>,
    ) -> Result<(), ApiError> {
        if self.checkpoint_disk_path(workspace, base).is_none() {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("workspace `{workspace}` has no checkpoint `{base}`"),
            )
            .with_next(format!(
                "see them: sysemble env checkpoint list {workspace}"
            )));
        }
        let line = head
            .map(|head| self.line_of(workspace, head))
            .unwrap_or_default();
        if line.iter().any(|id| id == base) {
            return Ok(());
        }
        Err(ApiError::invalid(format!(
            "base: `{base}` is not on the line that leads to {}, so what differs between them is not the work done since `{base}`",
            head.unwrap_or("the workspace as it is now")
        ))
        .with_next(format!("see the line: sysemble env tree {workspace}")))
    }

    /// `claim.withdraw`.
    pub fn claim_withdraw(
        &self,
        params: &ClaimWithdrawParams,
        session: &str,
        actor: Actor,
    ) -> Result<ClaimWithdrawResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        self.change_claims(&name, |file| {
            let claim = file
                .claims
                .iter_mut()
                .find(|claim| claim.id == params.id)
                .ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::SysembleNotFound,
                        format!("workspace `{name}` has no claim `{}`", params.id),
                    )
                    .with_next(format!("see them: sysemble claim list {name}"))
                })?;
            if claim.withdrawn_at.is_none() {
                claim.withdrawn_at = Some(now_timestamp());
                claim.withdrawn_by = Some(actor);
            }
            Ok(ClaimWithdrawResult {
                id: claim.id.clone(),
                withdrawn_at: claim.withdrawn_at.clone().unwrap_or_default(),
            })
        })
    }

    /// `claim.list`.
    pub fn claim_list(
        &self,
        params: &ClaimListParams,
        session: &str,
    ) -> Result<ClaimListResult, ApiError> {
        let name = self.resolve(params.env.as_deref(), session)?;
        self.claims_now(&name)
    }

    /// The counts of the claims, for `env.status` and `env.handback`:
    /// absent when there is nothing to count, and when it cannot be told.
    pub(super) fn claim_counts(&self, workspace: &str) -> Option<ClaimCounts> {
        let any = self
            .claims_of(workspace)
            .ok()?
            .claims
            .iter()
            .any(|claim| claim.withdrawn_at.is_none());
        any.then(|| self.claims_now(workspace).ok().map(|now| now.counts))?
    }

    fn claims_now(&self, name: &str) -> Result<ClaimListResult, ApiError> {
        let record = self.known(name)?;
        let file = self.claims_of(name)?;
        let runs = self.runs_of(name)?;
        let line = record
            .head
            .as_deref()
            .map(|head| self.line_of(name, head))
            .unwrap_or_default();
        let mut counts = ClaimCounts::default();
        let mut claims = Vec::with_capacity(file.claims.len());
        for claim in &file.claims {
            let check_sha256 = self
                .read_definition(&record.repo.host, &claim.check)
                .ok()
                .map(|text| hex(Sha256::digest(text)));
            let (head, baseline) = match &check_sha256 {
                Some(digest) => self.sides_of(name, digest, claim.base.as_deref(), &runs, &line)?,
                None => (None, None),
            };
            let check_confirmed = check_sha256
                .as_deref()
                .is_some_and(|digest| file.confirms(digest));
            let result = |side: &Option<VerdictSide>| side.as_ref().map(|side| side.result);
            let effect = ClaimEffect::of(result(&head), result(&baseline), check_confirmed);
            if claim.withdrawn_at.is_none() {
                counts.add(effect);
            }
            let sensitive = runs
                .runs
                .iter()
                .rev()
                .filter(|run| {
                    run.state == RunState::Done && Some(&run.check_sha256) == check_sha256.as_ref()
                })
                .find_map(|run| run.probe.as_ref())
                .and_then(|probe| probe.sensitive);
            claims.push(ClaimInfo {
                id: claim.id.clone(),
                text: claim.text.clone(),
                check: claim.check.clone(),
                check_sha256,
                base: claim.base.clone(),
                by: claim.by,
                at: claim.at.clone(),
                effect,
                head,
                baseline,
                check_confirmed,
                sensitive,
                withdrawn: claim.withdrawn_at.is_some(),
                withdrawn_at: claim.withdrawn_at.clone(),
                withdrawn_by: claim.withdrawn_by,
            });
        }
        Ok(ClaimListResult { claims, counts })
    }

    /// The newest evidence of the check with this digest on the workspace
    /// as it is now, and on the state from before the work (MC contract
    /// item 24). `line`: the checkpoints the present state descends from.
    fn sides_of(
        &self,
        name: &str,
        digest: &str,
        base: Option<&str>,
        runs: &RunsFile,
        line: &[String],
    ) -> Result<(Option<VerdictSide>, Option<VerdictSide>), ApiError> {
        let listed = self.evidence().list_filtered(
            self.oplog()?,
            &EvidenceListParams {
                workspace: Some(name.to_string()),
                check: Some(digest.to_string()),
                limit: Some(500),
                ..EvidenceListParams::default()
            },
        )?;
        let (jobs, ordinary) = Self::aside(runs);
        let mut head = None;
        let mut baseline = None;
        for one in listed.evidence.iter().rev() {
            if head.is_some() && (baseline.is_some() || base.is_none()) {
                break;
            }
            // One side of a comparison or a run without a defect counts as
            // any verdict of that state does; the rest of a pair does not
            // say what the workspace is like now.
            let set_aside = jobs.contains(one.job.as_str()) && !ordinary.contains(one.id.as_str());
            let Some(manifest) = self.evidence().manifest_of(&one.id) else {
                continue;
            };
            if manifest.bisect.is_some() || manifest.matrix.is_some() || manifest.baseline.is_some()
            {
                continue;
            }
            let of_a_state = is_state_verdict(&manifest);
            let checkpoint = manifest.origin.and_then(|origin| origin.checkpoint);
            let side = VerdictSide {
                checkpoint: checkpoint.clone(),
                evidence: one.id.clone(),
                result: manifest.verdict,
                judged_at: None,
            };
            let on_the_line = checkpoint
                .as_ref()
                .is_some_and(|checkpoint| line.contains(checkpoint));
            if head.is_none() && !set_aside && (!of_a_state || on_the_line) {
                head = Some(side.clone());
            }
            // The state before the work: never one with a defect in it.
            let before = of_a_state
                && checkpoint.is_some()
                && checkpoint.as_deref() == base
                && !self.had_a_defect(runs, one.job.as_str(), &one.id);
            if baseline.is_none() && before {
                baseline = Some(side);
            }
        }
        if base.is_none() {
            baseline = runs
                .runs
                .iter()
                .rev()
                .filter(|run| run.state == RunState::Done && run.check_sha256 == digest)
                .filter(|run| run.base.as_ref().is_some_and(|base| line.contains(base)))
                .find_map(|run| run.compare.as_ref())
                .and_then(|compare| compare.base.clone());
        }
        // The same evidence cannot speak for before and for now.
        if let (Some(now), Some(before)) = (&head, &baseline) {
            if now.evidence == before.evidence {
                head = None;
            }
        }
        Ok((head, baseline))
    }

    fn had_a_defect(&self, runs: &RunsFile, job: &str, id: &str) -> bool {
        runs.runs
            .iter()
            .filter(|run| run.job == job && run.kind == super::probe::PROBE)
            .any(|run| run.ordinary() != Some(id))
    }

    /// Which comparison or probe of `workspace` the evidence `id` belongs
    /// to; nothing when that cannot be told.
    pub fn evidence_pair(&self, workspace: &str, id: &str) -> Option<EvidencePair> {
        self.runs_of(workspace)
            .ok()?
            .runs
            .iter()
            .rev()
            .find_map(|run| run.pair(id))
    }

    /// The rows of `evidence.list`, each with the pair it belongs to.
    pub fn with_pairs(&self, rows: &mut [EvidenceSummary]) {
        let mut read: BTreeMap<String, Option<RunsFile>> = BTreeMap::new();
        for row in rows {
            let runs = read
                .entry(row.workspace.clone())
                .or_insert_with(|| self.runs_of(&row.workspace).ok());
            row.pair = runs
                .as_ref()
                .and_then(|file| file.runs.iter().rev().find_map(|run| run.pair(&row.id)));
        }
    }

    fn check_now(&self, name: &str, path: &str) -> Result<(Vec<u8>, String), ApiError> {
        let record = self.known(name)?;
        let text = self.read_definition(&record.repo.host, path)?;
        let digest = hex(Sha256::digest(&text));
        Ok((text, digest))
    }

    /// `check.status`.
    pub fn check_status(
        &self,
        params: &CheckStatusParams,
        session: &str,
    ) -> Result<CheckStatusResult, ApiError> {
        let name = self.resolve(params.env.as_deref(), session)?;
        let (_, digest) = self.check_now(&name, &params.path)?;
        Ok(self.claims_of(&name)?.status(&params.path, digest))
    }

    /// `check.show`.
    pub fn check_show(
        &self,
        params: &CheckShowParams,
        session: &str,
    ) -> Result<CheckShowResult, ApiError> {
        let name = self.resolve(params.env.as_deref(), session)?;
        let (text, digest) = self.check_now(&name, &params.path)?;
        let content = as_shown(&params.path, &text)?.to_string();
        let status = self.claims_of(&name)?.status(&params.path, digest);
        let confirmed_content = status
            .confirmed_sha256
            .as_ref()
            .filter(|confirmed| **confirmed != status.sha256)
            .and_then(|confirmed| {
                let copy = self.chain_file(&name, CONFIRMED_DIR).join(confirmed);
                let bytes = std::fs::read(copy).ok()?;
                // Only what the confirmation was of.
                (hex(Sha256::digest(&bytes)) == *confirmed)
                    .then(|| String::from_utf8(bytes).ok())?
            });
        Ok(CheckShowResult {
            status,
            content,
            confirmed_content,
        })
    }

    /// `check.confirm`: only a person's call gets here (the dispatcher).
    pub fn check_confirm(
        &self,
        params: &CheckConfirmParams,
        session: &str,
        actor: Actor,
    ) -> Result<CheckStatusResult, ApiError> {
        let name = self.resolve_for_operation(Some(&params.env), session)?;
        let (text, digest) = self.check_now(&name, &params.path)?;
        // What cannot be run cannot be confirmed either, nor what cannot be
        // shown to a person as it is.
        parse_check(&text)?;
        let shown = as_shown(&params.path, &text)?.to_string();
        if params.sha256.as_ref().is_some_and(|seen| *seen != digest) {
            return Err(ApiError::invalid(format!(
                "`{}` has changed since it was shown; nothing was confirmed",
                params.path
            ))
            .with_next("look at it again, then confirm it"));
        }
        // The copy first: a confirmation whose content is not known would
        // leave nothing to compare a later version with.
        let copies = self.chain_file(&name, CONFIRMED_DIR);
        std::fs::create_dir_all(&copies)
            .and_then(|()| super::write_bytes_atomic(&copies.join(&digest), shown.as_bytes()))
            .map_err(|error| {
                ApiError::internal(format!(
                    "the confirmed content could not be kept, so nothing was confirmed: {error}"
                ))
            })?;
        self.change_claims(&name, |file| {
            if !file.confirms(&digest) {
                file.confirmed.push(Confirmation {
                    path: params.path.clone(),
                    sha256: digest.clone(),
                    at: now_timestamp(),
                    by: actor,
                    session: session.to_string(),
                });
            }
            Ok(file.status(&params.path, digest))
        })
    }
}

/// A check's text as a person is shown it: all of it, or not at all. What
/// would look like something else on the screen than what is run — control
/// characters, and those that turn the direction of writing — is refused.
fn as_shown<'t>(path: &str, text: &'t [u8]) -> Result<&'t str, ApiError> {
    let hidden = |character: char| {
        (character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
            || matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    match std::str::from_utf8(text) {
        Ok(text) if !text.contains(hidden) => Ok(text),
        _ => Err(ApiError::invalid(format!(
            "`{path}` is not plain text, or has characters that do not show; it cannot be read or confirmed by a person"
        ))),
    }
}

/// What a verdict came to, as a side of a pair.
pub(super) fn side(
    checkpoint: Option<&str>,
    evidence: Option<&String>,
    result: Verdict,
) -> VerdictSide {
    VerdictSide {
        checkpoint: checkpoint.map(str::to_string),
        evidence: evidence.cloned().unwrap_or_default(),
        result,
        judged_at: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn confirmed(all: &[(&str, &str)]) -> ClaimsFile {
        ClaimsFile {
            confirmed: all
                .iter()
                .enumerate()
                .map(|(index, (path, sha256))| Confirmation {
                    path: path.to_string(),
                    sha256: sha256.to_string(),
                    at: format!("t{index}"),
                    by: Actor::User,
                    session: "ui".to_string(),
                })
                .collect(),
            ..ClaimsFile::default()
        }
    }

    #[test]
    fn a_confirmation_is_of_the_content_and_ends_when_it_changes() {
        let file = confirmed(&[("a", "1"), ("a", "2"), ("b", "3")]);
        let of = |path: &str, sha: &str| {
            let status = file.status(path, sha.to_string());
            (
                status.confirmed,
                status.confirmed_sha256,
                status.confirmed_at,
                status.changed_since_confirmed,
            )
        };
        let some = |text: &str| Some(text.to_string());
        assert_eq!(of("a", "2"), (true, some("2"), some("t1"), false));
        // Back to what was confirmed before.
        assert_eq!(of("a", "1"), (true, some("1"), some("t0"), false));
        assert_eq!(of("a", "9"), (false, some("2"), some("t1"), true));
        // The same content under another name.
        assert_eq!(of("c", "3"), (true, some("3"), some("t2"), false));
        assert_eq!(of("c", "9"), (false, None, None, false));
    }

    #[test]
    fn what_a_person_could_not_see_is_not_shown() {
        assert_eq!(
            as_shown("a", "x: 1\n\t说\r\n".as_bytes()).unwrap(),
            "x: 1\n\t说\r\n"
        );
        for bad in ["a\0", "a\u{1b}[2K", "a\u{202e}b", "a\u{2066}b", "a\u{8}"] {
            assert!(as_shown("a", bad.as_bytes()).is_err(), "{bad:?}");
        }
        assert!(as_shown("a", b"\xff\xfe").is_err());
    }

    #[test]
    fn a_damaged_file_is_an_error_and_not_an_empty_one() {
        let dir = std::env::temp_dir().join(format!("sysemble-claims-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("claims.json");
        assert!(read::<ClaimsFile>(&path).unwrap().is_none());
        for text in [
            "{",
            "{}",
            r#"{"version":2,"next":1,"claims":[],"confirmed":[]}"#,
        ] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(
                read::<ClaimsFile>(&path).unwrap_err().code,
                ErrorCode::SysembleInternal,
                "{text}"
            );
        }
        write(&path, &confirmed(&[("a", "1")])).unwrap();
        assert!(read::<ClaimsFile>(&path).unwrap().unwrap().confirms("1"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
