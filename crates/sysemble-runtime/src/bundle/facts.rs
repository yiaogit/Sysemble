//! Everything an export says about one piece of evidence, gathered once.

use std::path::PathBuf;

use serde_json::{json, Value};
use sysemble_api::{
    ApiError, ErrorCode, EvidenceFile, EvidenceManifest, HistoryRecord, InputRole,
    SecurityBaseline, StepRecord,
};
use sysemble_verify as bundle;

use super::Sources;
use crate::evidence::{registrations, Registered};

/// Where a verdict with a checker machine keeps its record.
const CHECKER_RECORD: &str = "checker/checker.json";

/// What a claim or a pair can come to; anything else is not passed on.
const EFFECTS: [&str; 6] = [
    "caused",
    "already_true",
    "refuted",
    "regressed",
    "no_evidence",
    "unconfirmed_check",
];

pub(crate) struct Facts {
    pub manifest: EvidenceManifest,
    pub files: Vec<EvidenceFile>,
    pub dir: PathBuf,
    /// The digest and the line under which the evidence is registered.
    pub registered: Registered,
    pub registered_hash: String,
    pub history: Vec<String>,
    /// The digest of the copy of the check file.
    pub check_file_sha256: String,
    /// The record of the machine that reached into the system under test,
    /// when the verdict had one.
    pub checker: Option<Value>,
    /// The check file's `security_baseline`, when it has one.
    pub requirement: Option<SecurityBaseline>,
    /// Whether a person confirmed this very content of the check file;
    /// `None` when there is no record to look in.
    pub confirmed: Option<bool>,
    pub confirmed_at: Option<String>,
    /// The verdicts on the states before and after, as `verdict.json` has
    /// them.
    pub comparison: Option<Value>,
    /// The claims that point at this evidence, as `claim.list` gives them.
    pub claims: Vec<Value>,
    /// The software inventories, and what they have apart in a pair.
    pub inventories: super::inventory::Inventories,
    /// What was found on the disks that were looked at from outside.
    pub looks: super::audit::Looks,
}

impl Facts {
    pub fn gather(sources: &Sources<'_>, id: &str) -> Result<Facts, ApiError> {
        let got = sources.store.get(sources.oplog, id)?;
        let (digest, files) = (got.digest, got.files);
        let listed = files
            .iter()
            .map(|file| (file.path.clone(), file.sha256.clone()))
            .collect();
        if bundle::sha256_hex(bundle::listing(&listed).as_bytes()) != digest {
            return Err(ApiError::new(
                ErrorCode::SysembleIntegrity,
                format!(
                    "evidence `{id}` does not have the digest that was registered, so it is not exported"
                ),
            )
            .with_next(format!("sysemble evidence verify {id}")));
        }
        let manifest = got.manifest;
        let registered = registrations(sources.oplog)
            .map_err(ApiError::internal)?
            .into_iter()
            .rev()
            .find(|one| one.id == id)
            .ok_or_else(|| ApiError::internal("the registration is gone"))?;
        let history = sources
            .oplog
            .excerpt(&manifest.job, registered.seq)
            .map_err(|error| {
                ApiError::new(
                    ErrorCode::SysembleIntegrity,
                    format!("the operation log cannot be excerpted: {error}"),
                )
                .with_next("look at the log itself: sysemble history verify")
            })?;
        let registered_hash = history
            .last()
            .and_then(|line| serde_json::from_str::<HistoryRecord>(line).ok())
            .map(|record| record.hash)
            .unwrap_or_default();
        let dir = PathBuf::from(got.dir);
        let check_file_sha256 = files
            .iter()
            .find(|file| file.path == "check.yaml")
            .map(|file| file.sha256.clone())
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleIntegrity,
                    format!("evidence `{id}` has no copy of its check file"),
                )
            })?;
        let checker = std::fs::read(dir.join(CHECKER_RECORD))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok());
        let requirement = std::fs::read(dir.join("check.yaml"))
            .ok()
            .and_then(|text| serde_yaml::from_slice::<serde_yaml::Value>(&text).ok())
            .and_then(|check| check.get("security_baseline").cloned())
            .and_then(|mark| serde_yaml::from_value(mark).ok());

        let claims = claims_on(sources, &manifest);
        let (confirmed, confirmed_at) = confirmation(sources, &manifest);
        let comparison = pair_of_job(sources, &manifest)
            .or_else(|| claims.iter().find_map(|claim| pair_of_claim(claim, id)));
        let inventories =
            super::inventory::Inventories::gather(sources, &manifest, comparison.as_ref());
        let looks = super::audit::Looks::gather(&dir, &manifest);
        Ok(Facts {
            manifest,
            files,
            dir,
            registered,
            registered_hash,
            history,
            check_file_sha256,
            checker,
            requirement,
            confirmed,
            confirmed_at,
            comparison,
            claims,
            inventories,
            looks,
        })
    }

    pub fn history_text(&self) -> String {
        self.history
            .iter()
            .map(|line| format!("{line}\n"))
            .collect()
    }

    pub fn has_file(&self, path: &str) -> bool {
        self.files.iter().any(|file| file.path == path)
    }

    /// The files that a step left, by their paths in the bundle.
    pub fn files_of_step(&self, run: u32, step: &StepRecord) -> Vec<String> {
        let repeated = format!("steps/run-{run}/{}/", step.index);
        let once = format!("steps/{}/", step.index);
        let several = self.manifest.runs.len() > 1
            || self
                .files
                .iter()
                .any(|file| file.path.starts_with("steps/run-"));
        let mut found: Vec<String> = self
            .files
            .iter()
            .filter(|file| {
                file.path
                    .starts_with(if several { &repeated } else { &once })
            })
            .map(|file| file.path.clone())
            .collect();
        // The inventory stands at the top of the evidence, not with the step;
        // so does the report on a disk.
        found.extend(step.sbom.as_ref().and_then(|record| record.file.clone()));
        found.extend(step.audit.as_ref().and_then(|record| record.file.clone()));
        let whose = step
            .target
            .as_ref()
            .map(|name| format!("targets/{name}/"))
            .unwrap_or_default();
        for frame in &step.frames {
            found.extend(
                [
                    format!("{whose}frames/run-{run}/{frame}.png"),
                    format!("{whose}frames/{frame}.png"),
                ]
                .into_iter()
                .find(|path| self.has_file(path)),
            );
        }
        found
            .into_iter()
            .map(|path| format!("{}/{path}", bundle::EVIDENCE_DIR))
            .collect()
    }

    /// Whether a credential's value was masked in the copy of the check
    /// file, as the evidence says itself.
    pub fn check_was_masked(&self) -> bool {
        self.check_file_sha256 != self.manifest.inputs.check_sha256
    }

    pub fn steps(&self) -> impl Iterator<Item = (u32, &StepRecord)> {
        self.manifest
            .runs
            .iter()
            .flat_map(|run| run.steps.iter().map(move |step| (run.run, step)))
    }

    pub fn started_at(&self) -> Option<&str> {
        self.steps()
            .filter_map(|(_, step)| step.started_at.as_deref())
            .min()
    }

    pub fn finished_at(&self) -> Option<&str> {
        self.steps()
            .filter_map(|(_, step)| step.finished_at.as_deref())
            .max()
    }

    /// The machine state in one word: `dev:c3`, or `dev` when no checkpoint
    /// was taken.
    pub fn state(&self) -> String {
        match self.checkpoint() {
            Some(checkpoint) => format!("{}:{checkpoint}", self.manifest.workspace),
            None => self.manifest.workspace.clone(),
        }
    }

    pub fn checkpoint(&self) -> Option<&str> {
        self.manifest
            .origin
            .as_ref()
            .and_then(|origin| origin.checkpoint.as_deref())
    }

    /// The digest of the disk that was judged, when it was a workspace's
    /// own.
    pub fn checkpoint_sha256(&self) -> Option<&str> {
        self.manifest
            .machine
            .as_ref()
            .and_then(|machine| machine.checkpoint_sha256.as_deref())
    }

    /// `verdict.json` (design 0032 §2.1).
    pub fn verdict(&self) -> Value {
        let manifest = &self.manifest;
        let inputs = &manifest.inputs;
        let images: Vec<_> = inputs
            .files
            .iter()
            .filter(|file| matches!(file.role, InputRole::Image | InputRole::Disk))
            .collect();
        let mut targets: Vec<&str> = manifest
            .targets
            .iter()
            .map(|target| target.name.as_str())
            .collect();
        if targets.is_empty() {
            targets.push(sysemble_api::DEFAULT_TARGET_NAME);
        }
        let runs: Vec<Value> = manifest
            .runs
            .iter()
            .map(|run| {
                let steps: Vec<Value> = run
                    .steps
                    .iter()
                    .map(|step| {
                        json!({
                            "index": step.index,
                            "kind": step.kind,
                            "target": step.target,
                            "verdict": step.verdict,
                            "reason": step.reason,
                            "detail": step.detail,
                            "started_at": step.started_at,
                            "finished_at": step.finished_at,
                            "exit_code": step.exit_code,
                            "sbom": step.sbom,
                            "audit": step.audit,
                            "files": self.files_of_step(run.run, step),
                        })
                    })
                    .collect();
                json!({
                    "run": run.run,
                    "verdict": run.verdict,
                    "reason": run.reason,
                    "steps": steps,
                })
            })
            .collect();
        json!({
            "format": bundle::FORMAT,
            "evidence": manifest.id,
            "job": manifest.job,
            "created_at": manifest.created_at,
            "exported_at": crate::oplog::now_timestamp(),
            "runtime_version": inputs.runtime_version,
            "verdict": manifest.verdict,
            "reason": manifest.reason,
            "tally": manifest.tally,
            "started_at": self.started_at(),
            "finished_at": self.finished_at(),
            "machine": {
                "workspace": manifest.workspace,
                "checkpoint": self.checkpoint(),
                "checkpoint_sha256": self.checkpoint_sha256(),
                "stage": manifest.origin.as_ref().and_then(|origin| origin.stage.clone()),
                "environment": manifest.environment,
                "base_image": inputs.base_image,
                "base_image_sha256": inputs.base_image_sha256,
                "images": images,
                "targets": targets,
                "checker": self.checker.as_ref().map(|checker| json!({
                    "image": checker["image"],
                    "broken": checker["broken"],
                    "file": format!("{}/{CHECKER_RECORD}", bundle::EVIDENCE_DIR),
                })),
            },
            "check": {
                "path": inputs.check_file,
                "sha256": inputs.check_sha256,
                "file": format!("{}/check.yaml", bundle::EVIDENCE_DIR),
                "file_sha256": self.check_file_sha256,
                "masked": self.check_was_masked(),
                "confirmed": self.confirmed,
                "confirmed_at": self.confirmed_at,
                "security_baseline": self.requirement,
            },
            "runs": runs,
            "comparison": self.comparison,
            "sbom_diff": self.inventories.difference(),
            "limitations": manifest.limitations,
            "registered": {
                "seq": self.registered.seq,
                "at": self.registered.at,
                "digest": self.registered.digest,
                "hash": self.registered_hash,
            },
        })
    }

    /// `claims.json`, when there is a claim.
    pub fn claims_file(&self) -> Option<Value> {
        (!self.claims.is_empty()).then(|| {
            json!({
                "format": bundle::CLAIMS_FORMAT,
                "evidence": self.manifest.id,
                "claims": self.claims,
            })
        })
    }
}

fn result_text(manifest: &EvidenceManifest) -> Value {
    serde_json::to_value(manifest.verdict).unwrap_or(Value::Null)
}

/// The claims whose verdict, now or before the work, is this evidence.
fn claims_on(sources: &Sources<'_>, manifest: &EvidenceManifest) -> Vec<Value> {
    let Some(listed) = (sources.ask)("claim.list", json!({"env": manifest.workspace})) else {
        return Vec::new();
    };
    let result = result_text(manifest);
    listed["claims"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|claim| {
            let sides = [&claim["head"], &claim["baseline"]];
            let here = |side: &Value| side["evidence"] == manifest.id.as_str();
            sides.iter().any(|side| here(side))
                // One that says something else about this evidence is not
                // about what is being exported.
                && sides.iter().all(|side| !here(side) || side["result"] == result)
        })
        .cloned()
        .collect()
}

/// Whether a person confirmed the content of the check that was run. The
/// file may have been edited since: only the digest of the confirmed content
/// counts.
fn confirmation(
    sources: &Sources<'_>,
    manifest: &EvidenceManifest,
) -> (Option<bool>, Option<String>) {
    let Some(path) = &manifest.inputs.check_file else {
        return (None, None);
    };
    let Some(status) = (sources.ask)(
        "check.status",
        json!({"env": manifest.workspace, "path": path}),
    ) else {
        return (None, None);
    };
    if status["confirmed_sha256"] == manifest.inputs.check_sha256.as_str() {
        (
            Some(true),
            status["confirmed_at"].as_str().map(str::to_string),
        )
    } else {
        (Some(false), None)
    }
}

/// A before/after pair in the shape of `verdict.json`, when `pair` is one
/// and this evidence, with this result, is one of its sides.
fn pair(base: &Value, head: &Value, effect: &Value, id: &str) -> Option<Value> {
    let side = |side: &Value| {
        Some(json!({
            "evidence": side["evidence"].as_str()?,
            "result": side["result"].as_str()?,
        }))
    };
    let (base, head) = (side(base)?, side(head)?);
    let role = if head["evidence"] == id {
        "head"
    } else if base["evidence"] == id {
        "base"
    } else {
        return None;
    };
    let effect = effect.as_str().filter(|effect| EFFECTS.contains(effect))?;
    Some(json!({"role": role, "base": base, "head": head, "effect": effect}))
}

/// The pair that `verify.compare` recorded as its job's result.
fn pair_of_job(sources: &Sources<'_>, manifest: &EvidenceManifest) -> Option<Value> {
    let status = (sources.ask)("job.status", json!({"job": manifest.job}))?;
    if status["kind"] != "verify.compare" {
        return None;
    }
    let result = &status["result"];
    let found = pair(
        &result["base"],
        &result["head"],
        &result["effect"],
        &manifest.id,
    )?;
    let own = found["role"].as_str()?.to_string();
    (found[own.as_str()]["result"] == result_text(manifest)).then_some(found)
}

fn pair_of_claim(claim: &Value, id: &str) -> Option<Value> {
    pair(&claim["baseline"], &claim["head"], &claim["effect"], id)
}
