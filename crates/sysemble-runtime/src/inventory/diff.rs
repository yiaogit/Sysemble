//! `evidence.sbom_diff`: the inventories of two pieces of evidence.
//!
//! Each is read from its evidence directory, which must still have the
//! digest it was registered with, and must be the file the step recorded.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use sysemble_api::{
    evidence_listing, ApiError, ErrorCode, EvidenceGetResult, EvidenceManifest,
    EvidenceSbomDiffParams, EvidenceSbomDiffResult, SbomChange, SbomPackage, SbomRecord, SbomSide,
    DEFAULT_TARGET_NAME, SBOM_STATEMENT,
};
use sysemble_verify::sha256_hex;

use crate::evidence::EvidenceStore;
use crate::oplog::Oplog;

/// The parts of the file that are compared.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Listed {
    pub name: String,
    pub version: String,
    pub purl: String,
}

#[derive(Deserialize)]
struct Document {
    components: Vec<Listed>,
}

impl Listed {
    fn kind(&self) -> &str {
        self.purl.split(['/', '?']).next().unwrap_or("")
    }

    fn arch(&self) -> Option<&str> {
        let (_, qualifiers) = self.purl.split_once('?')?;
        qualifiers
            .split('&')
            .find_map(|one| one.strip_prefix("arch="))
    }

    fn package(&self) -> SbomPackage {
        SbomPackage {
            name: self.name.clone(),
            version: self.version.clone(),
            purl: self.purl.clone(),
        }
    }
}

/// What two lists have apart.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Difference {
    pub added: Vec<SbomPackage>,
    pub removed: Vec<SbomPackage>,
    pub changed: Vec<SbomChange>,
    pub same: u32,
}

/// Compare by package manager, name and architecture. The distribution is
/// not part of it: an upgrade to its next release is a change of versions.
/// Several versions of one package side by side (kernels) are compared as a
/// set: a change is only what is one version on each side.
pub fn compare(base: &[Listed], head: &[Listed]) -> Difference {
    type Key<'a> = (&'a str, &'a str, Option<&'a str>);
    let mut both: BTreeMap<Key<'_>, [Vec<&Listed>; 2]> = BTreeMap::new();
    for (side, list) in [base, head].into_iter().enumerate() {
        for one in list {
            both.entry((&one.name, one.kind(), one.arch())).or_default()[side].push(one);
        }
    }
    let mut difference = Difference::default();
    for ((name, _, arch), [mut before, mut after]) in both {
        before.retain(|one| {
            let same = after.iter().position(|other| other.version == one.version);
            if let Some(at) = same {
                after.remove(at);
                difference.same += 1;
            }
            same.is_none()
        });
        if let ([one], [other]) = (&before[..], &after[..]) {
            difference.changed.push(SbomChange {
                name: name.to_string(),
                from: one.version.clone(),
                to: other.version.clone(),
                arch: arch.map(str::to_string),
            });
            continue;
        }
        difference
            .removed
            .extend(before.iter().map(|one| one.package()));
        difference
            .added
            .extend(after.iter().map(|one| one.package()));
    }
    difference
}

/// The inventories of a verdict, one for each target that has one: of its
/// first execution, when it had several. The name is the target's.
pub fn inventories(manifest: &EvidenceManifest) -> Vec<(String, SbomRecord)> {
    let mut found: Vec<(String, SbomRecord)> = Vec::new();
    for step in manifest.runs.iter().flat_map(|run| &run.steps) {
        let Some(record) = step.sbom.as_ref().filter(|record| record.file.is_some()) else {
            continue;
        };
        let target = step
            .target
            .clone()
            .unwrap_or_else(|| DEFAULT_TARGET_NAME.to_string());
        if !found.iter().any(|(name, _)| *name == target) {
            found.push((target, record.clone()));
        }
    }
    found
}

/// Whether the seal says it masked a credential's value in `file`: its
/// digest is then not the one that was taken before.
fn masked(manifest: &EvidenceManifest, file: &str) -> bool {
    manifest
        .limitations
        .iter()
        .any(|line| line.starts_with(&format!("{file}: ")) && line.contains("was masked"))
}

fn integrity(id: &str, why: &str) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleIntegrity,
        format!("the inventory of evidence `{id}` cannot be relied on: {why}"),
    )
    .with_next(format!("sysemble evidence verify {id}"))
}

fn read(got: &EvidenceGetResult, record: &SbomRecord) -> Result<(SbomSide, Vec<Listed>), ApiError> {
    let id = &got.manifest.id;
    let listed: Vec<(String, String)> = got
        .files
        .iter()
        .map(|file| (file.path.clone(), file.sha256.clone()))
        .collect();
    if sha256_hex(evidence_listing(&listed).as_bytes()) != got.digest {
        return Err(integrity(
            id,
            "the evidence does not have the digest that was registered",
        ));
    }
    let file = record.file.clone().unwrap_or_default();
    let bytes = std::fs::read(Path::new(&got.dir).join(&file))
        .map_err(|error| integrity(id, &format!("`{file}` cannot be read: {error}")))?;
    let sha256 = sha256_hex(&bytes);
    if sha256 != record.sha256 && !masked(&got.manifest, &file) {
        return Err(integrity(
            id,
            &format!("`{file}` is not the file that the step recorded"),
        ));
    }
    let document: Document = serde_json::from_slice(&bytes)
        .map_err(|error| integrity(id, &format!("`{file}` cannot be read: {error}")))?;
    Ok((
        SbomSide {
            evidence: id.clone(),
            file,
            sha256,
            components: record.components,
            os: record.os.clone(),
        },
        document.components,
    ))
}

/// The inventory of `target`, or the only one there is.
fn choose<'a>(
    id: &str,
    all: &'a [(String, SbomRecord)],
    target: Option<&str>,
) -> Result<&'a SbomRecord, ApiError> {
    let names: Vec<&str> = all.iter().map(|(name, _)| name.as_str()).collect();
    match (target, all) {
        (_, []) => Err(ApiError::new(
            ErrorCode::SysembleNotFound,
            format!(
                "evidence `{id}` has no software inventory: its check has no `sbom` step, or the step could not take one"
            ),
        )
        .with_next("add `- sbom: {}` to the check and run the verdict again")),
        (None, [(_, only)]) => Ok(only),
        (None, _) => Err(ApiError::invalid(format!(
            "target: evidence `{id}` has the inventories of several targets ({}); name one",
            names.join(", ")
        ))),
        (Some(target), _) => all
            .iter()
            .find(|(name, _)| name == target)
            .map(|(_, record)| record)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!(
                        "evidence `{id}` has no inventory of a target `{target}` (it has: {})",
                        names.join(", ")
                    ),
                )
            }),
    }
}

/// `evidence.sbom_diff`.
pub fn sbom_diff(
    store: &EvidenceStore,
    oplog: &Oplog,
    params: &EvidenceSbomDiffParams,
) -> Result<EvidenceSbomDiffResult, ApiError> {
    let side = |id: &str| {
        let got = store.get(oplog, id)?;
        let all = inventories(&got.manifest);
        read(&got, choose(id, &all, params.target.as_deref())?)
    };
    let (base, before) = side(&params.base)?;
    let (head, after) = side(&params.head)?;
    let difference = compare(&before, &after);
    Ok(EvidenceSbomDiffResult {
        base,
        head,
        added: difference.added,
        removed: difference.removed,
        changed: difference.changed,
        same: difference.same,
        statement: SBOM_STATEMENT.to_string(),
    })
}
