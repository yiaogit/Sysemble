//! Evidence on disk and in the chain (M2 contract L10, design 0014 §1.5,
//! §4).
//!
//! One sealed verdict leaves one directory, `evidence/e<N>/`, and one line
//! in the operation log that carries the digest of that directory. The
//! line is what makes the directory evidence: everything that reads
//! evidence starts from the lines, not from the directories.
//!
//! How a directory gets there:
//!
//! 1. While the verdict runs, its files are written into
//!    `evidence/.staging-<job>/` ([`Staging`]).
//! 2. [`Staging::seal`], under one lock: the number is taken, the manifest
//!    is written, everything is made read-only, the directory is renamed to
//!    `e<N>`, its digest is computed, and the line is appended.
//!
//! Renamed first, registered second: whatever interrupts this leaves at
//! most a directory nobody registered — never a line without a directory,
//! which is what `evidence.verify` exists to report. A directory nobody
//! registered is not evidence; [`EvidenceStore::sweep`] removes the ones an
//! interrupted seal left when the runtime starts, and only those.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

mod index;

use serde_json::Value;
use sha2::{Digest, Sha256};
use sysemble_api::{
    evidence_listing, evidence_seal_summary, is_evidence_id, Actor, ApiError, ErrorCode,
    EvidenceFile, EvidenceGetResult, EvidenceListResult, EvidenceManifest, EvidenceSummary,
    EvidenceVerifyResult, PreviousEvidence, Verdict, EVIDENCE_MANIFEST_FILE, EVIDENCE_SEAL_METHOD,
};

use crate::oplog::{Oplog, OplogEntry, QueryFilters};

/// A manifest larger than this is not a manifest.
const MANIFEST_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// What the staging directory of a job is called.
const STAGING_PREFIX: &str = ".staging-";

/// The method under which the request for a verdict is in the operation
/// log. A directory nobody registered is only removed when the log shows
/// the verdict it belongs to was asked for here.
const VERDICT_METHOD: &str = "verify.run";

/// One `evidence.seal` line of the operation log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    /// The `seq` of the registration line.
    pub seq: u64,
    pub id: String,
    /// The digest of the directory, as registered.
    pub digest: String,
    /// When the line was written.
    pub at: String,
    pub job: Option<String>,
    /// `verdict=… workspace=…`, for people.
    pub summary: String,
}

fn number_of(id: &str) -> Option<u64> {
    is_evidence_id(id).then(|| id[1..].parse().ok()).flatten()
}

/// Every registration in the operation log, in the order they were made.
/// An error when the log cannot be read through: then it is not known what
/// is registered, and the caller must not take that for "nothing".
pub fn registrations(oplog: &Oplog) -> Result<Vec<Registered>, String> {
    oplog
        .registered_evidence()
        .map(|registered| registered.as_ref().clone())
        .ok_or_else(|| "the operation log cannot be read through".to_string())
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn sha256_of_file(path: &Path) -> io::Result<(String, u64)> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut block = vec![0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut block)?;
        if read == 0 {
            break;
        }
        hasher.update(&block[..read]);
        total += read as u64;
    }
    Ok((hex(hasher.finalize()), total))
}

/// Every file below `dir`, with its path relative to `dir` (`/` between the
/// parts), its size and its digest. Anything that is neither a directory
/// nor a regular file is an error: an evidence directory has no links.
fn files_of(dir: &Path) -> io::Result<Vec<EvidenceFile>> {
    fn walk(dir: &Path, prefix: &str, files: &mut Vec<EvidenceFile>) -> io::Result<()> {
        let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir)?.collect::<io::Result<_>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "a file name that is not text")
            })?;
            let relative = if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}/{name}")
            };
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(&entry.path(), &relative, files)?;
            } else if kind.is_file() {
                let (sha256, size) = sha256_of_file(&entry.path())?;
                files.push(EvidenceFile {
                    path: relative,
                    size,
                    sha256,
                });
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("`{relative}` is neither a file nor a directory"),
                ));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(dir, "", &mut files)?;
    Ok(files)
}

/// The digest of an evidence directory (L10, "摘要怎么算"), with the files
/// it was computed from.
pub fn digest_of(dir: &Path) -> io::Result<(String, Vec<EvidenceFile>)> {
    let files = files_of(dir)?;
    let listing = evidence_listing(
        &files
            .iter()
            .map(|file| (file.path.clone(), file.sha256.clone()))
            .collect::<Vec<_>>(),
    );
    Ok((hex(Sha256::digest(listing.as_bytes())), files))
}

/// Make everything below `dir`, and `dir` itself, read-only (or writable
/// again, to remove it).
fn set_mode(dir: &Path, read_only: bool) -> io::Result<()> {
    let (for_files, for_dirs) = if read_only {
        (0o444, 0o555)
    } else {
        (0o644, 0o755)
    };
    // On the way down a directory must be listable and, to be emptied
    // later, writable; so directories are changed after their contents when
    // protecting and before them when opening up.
    if !read_only {
        fs::set_permissions(dir, fs::Permissions::from_mode(for_dirs))?;
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            set_mode(&entry.path(), read_only)?;
        } else if kind.is_file() {
            fs::set_permissions(entry.path(), fs::Permissions::from_mode(for_files))?;
        }
    }
    if read_only {
        fs::set_permissions(dir, fs::Permissions::from_mode(for_dirs))?;
    }
    Ok(())
}

/// Remove a directory tree that may be read-only.
fn remove_tree(dir: &Path) {
    let _ = set_mode(dir, false);
    let _ = fs::remove_dir_all(dir);
}

fn read_manifest(dir: &Path) -> Option<EvidenceManifest> {
    let path = dir.join(EVIDENCE_MANIFEST_FILE);
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MANIFEST_MAX_BYTES {
        return None;
    }
    serde_json::from_slice(&fs::read(&path).ok()?).ok()
}

fn integrity(message: String) -> ApiError {
    ApiError::new(ErrorCode::SysembleIntegrity, message)
}

/// The steps of sealing, for a test to fail one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Manifest,
    Protect,
    Rename,
    Digest,
    Register,
}

/// What a seal produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seal {
    pub id: String,
    pub digest: String,
    pub dir: PathBuf,
}

/// The evidence directory of one runtime home.
pub struct EvidenceStore {
    dir: PathBuf,
    /// Held from taking a number to registering it.
    sealing: Mutex<()>,
    index: index::EvidenceIndex,
}

impl EvidenceStore {
    pub fn open(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        let index = index::EvidenceIndex::new(dir.parent().unwrap_or_else(|| Path::new(".")));
        Ok(Self {
            dir,
            sealing: Mutex::new(()),
            index,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Make the derived index match the registrations (rebuilding if needed).
    pub fn sync_index(&self, oplog: &Oplog) -> Result<(), ApiError> {
        self.index.sync(self, oplog)
    }

    /// `evidence.list` with filters; uses the derived index.
    pub fn list_filtered(
        &self,
        oplog: &Oplog,
        params: &sysemble_api::EvidenceListParams,
    ) -> Result<EvidenceListResult, ApiError> {
        self.sync_index(oplog)?;
        Ok(EvidenceListResult {
            evidence: self.index.list(params)?,
        })
    }

    /// Where the evidence `id` is, whether or not it is there.
    pub fn dir_of(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    /// A fresh staging directory for the verdict of `job`.
    pub fn staging(&self, job: &str) -> io::Result<Staging> {
        let dir = self.dir.join(format!("{STAGING_PREFIX}{job}"));
        if dir.exists() {
            remove_tree(&dir);
        }
        fs::create_dir_all(&dir)?;
        Ok(Staging { dir, sealed: false })
    }

    /// The `e<N>` directories that are there, by number.
    fn numbered(&self) -> Vec<(u64, String)> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut found: Vec<(u64, String)> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_string();
                Some((number_of(&name)?, name))
            })
            .collect();
        found.sort();
        found
    }

    /// Clean up after a runtime that was stopped in the middle of a verdict.
    ///
    /// Staging directories are always removed: they are never evidence. A
    /// numbered directory nobody registered is removed only when the
    /// operation log reads through from end to end **and** shows that the
    /// verdict it belongs to was asked for here (a `verify.run` line with
    /// the job its manifest names) — that is what an interrupted seal
    /// leaves, and nothing else is. When the log cannot be read through, or
    /// knows nothing of that job (a log that was replaced or lost, say), the
    /// directory is left alone: it is not this code's to judge.
    pub fn sweep(&self, oplog: &Oplog) {
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let is_staging = entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with(STAGING_PREFIX));
                if is_staging {
                    remove_tree(&entry.path());
                }
            }
        }
        let numbered = self.numbered();
        if numbered.is_empty() {
            return;
        }
        let reads_through = oplog.verify().map(|result| result.ok).unwrap_or(false);
        if !reads_through {
            return;
        }
        let Ok(registered) = registrations(oplog) else {
            return;
        };
        let registered: BTreeSet<&str> = registered.iter().map(|one| one.id.as_str()).collect();
        let Ok(asked) = oplog.query(&QueryFilters {
            method: Some(VERDICT_METHOD.to_string()),
            ..QueryFilters::default()
        }) else {
            return;
        };
        let asked: BTreeSet<&str> = asked
            .records
            .iter()
            .filter_map(|record| record.job.as_deref())
            .collect();
        for (_, id) in &numbered {
            if registered.contains(id.as_str()) {
                continue;
            }
            let dir = self.dir_of(id);
            let ours = read_manifest(&dir).is_some_and(|manifest| {
                manifest.id == *id && asked.contains(manifest.job.as_str())
            });
            if ours {
                remove_tree(&dir);
            }
        }
    }

    /// The manifest of `id`, when its directory is there and the manifest
    /// is one. Says nothing about whether `id` is registered.
    pub fn manifest_of(&self, id: &str) -> Option<EvidenceManifest> {
        read_manifest(&self.dir_of(id)).filter(|manifest| manifest.id == id)
    }

    /// `evidence.list`: every registration, oldest first. One whose
    /// directory is gone or whose manifest cannot be read is still listed,
    /// from what its line says, with the problem named.
    pub fn list(&self, oplog: &Oplog) -> Result<EvidenceListResult, ApiError> {
        let registered = registrations(oplog).map_err(unreadable_log)?;
        let evidence = registered
            .into_iter()
            .map(|one| {
                let dir = self.dir_of(&one.id);
                match read_manifest(&dir).filter(|manifest| manifest.id == one.id) {
                    Some(manifest) => EvidenceSummary {
                        id: one.id,
                        created_at: manifest.created_at,
                        workspace: manifest.workspace,
                        verdict: manifest.verdict,
                        reason: manifest.reason,
                        job: manifest.job,
                        check_file: manifest.inputs.check_file,
                        problem: None,
                    },
                    None => {
                        let (verdict, workspace) = from_summary(&one.summary);
                        EvidenceSummary {
                            id: one.id,
                            created_at: one.at,
                            workspace,
                            verdict,
                            reason: None,
                            job: one.job.unwrap_or_default(),
                            check_file: None,
                            problem: Some(
                                if dir.is_dir() {
                                    "the manifest cannot be read"
                                } else {
                                    "the directory is not there"
                                }
                                .to_string(),
                            ),
                        }
                    }
                }
            })
            .collect();
        Ok(EvidenceListResult { evidence })
    }

    /// `evidence.get`.
    pub fn get(&self, oplog: &Oplog, id: &str) -> Result<EvidenceGetResult, ApiError> {
        let registered = registrations(oplog).map_err(unreadable_log)?;
        let one = registered
            .into_iter()
            .rev()
            .find(|one| one.id == id)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("there is no evidence `{id}`"),
                )
                .with_next("list what there is: sysemble evidence list")
            })?;
        let dir = self.dir_of(id);
        if !dir.is_dir() {
            return Err(integrity(format!(
                "evidence `{id}` is registered and its directory is not there"
            )));
        }
        let manifest = read_manifest(&dir)
            .filter(|manifest| manifest.id == id)
            .ok_or_else(|| integrity(format!("the manifest of evidence `{id}` cannot be read")))?;
        let (_, files) = digest_of(&dir).map_err(|error| {
            integrity(format!("evidence `{id}` cannot be read through: {error}"))
        })?;
        Ok(EvidenceGetResult {
            manifest,
            files,
            digest: one.digest,
            dir: dir.to_string_lossy().into_owned(),
        })
    }

    /// `evidence.verify`: the directory of every registration (or of one)
    /// still has the digest that was registered.
    pub fn verify(
        &self,
        oplog: &Oplog,
        id: Option<&str>,
    ) -> Result<EvidenceVerifyResult, ApiError> {
        let registered = registrations(oplog).map_err(|error| {
            integrity(format!(
                "the operation log cannot be read through, so what is registered is not known: {error}"
            ))
            .with_next("look at the log itself: sysemble history verify")
        })?;
        let wanted: Vec<&Registered> = match id {
            Some(id) => {
                let one = registered
                    .iter()
                    .rev()
                    .find(|one| one.id == id)
                    .ok_or_else(|| {
                        ApiError::new(
                            ErrorCode::SysembleNotFound,
                            format!("there is no evidence `{id}`"),
                        )
                    })?;
                vec![one]
            }
            None => registered.iter().collect(),
        };
        let mut checked = Vec::new();
        let mut wrong = Vec::new();
        for one in wanted {
            let dir = self.dir_of(&one.id);
            if !dir.is_dir() {
                wrong.push(format!(
                    "{}: registered, and the directory is not there",
                    one.id
                ));
                continue;
            }
            match digest_of(&dir) {
                Ok((digest, _)) if digest == one.digest => checked.push(one.id.clone()),
                Ok(_) => wrong.push(format!(
                    "{}: the directory does not have the digest that was registered",
                    one.id
                )),
                Err(error) => wrong.push(format!("{}: cannot be read through: {error}", one.id)),
            }
        }
        if wrong.is_empty() {
            Ok(EvidenceVerifyResult { checked })
        } else {
            Err(integrity(wrong.join("; ")))
        }
    }
}

fn unreadable_log(error: String) -> ApiError {
    ApiError::internal(format!(
        "the operation log cannot be read through, so what is registered is not known: {error}"
    ))
    .with_next("look at the log itself: sysemble history verify")
}

/// The verdict and the workspace a seal line's summary names; a line that
/// does not say is read as "inconclusive" and no workspace.
fn from_summary(summary: &str) -> (Verdict, String) {
    let mut verdict = Verdict::Inconclusive;
    let mut workspace = String::new();
    for part in summary.split(' ') {
        match part.split_once('=') {
            Some(("verdict", "pass")) => verdict = Verdict::Pass,
            Some(("verdict", "fail")) => verdict = Verdict::Fail,
            Some(("workspace", name)) => workspace = name.to_string(),
            _ => {}
        }
    }
    (verdict, workspace)
}

/// The directory a verdict writes into while it runs. Dropped without
/// being sealed, it is removed.
pub struct Staging {
    dir: PathBuf,
    sealed: bool,
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.sealed {
            remove_tree(&self.dir);
        }
    }
}

fn plain_relative(relative: &str) -> io::Result<()> {
    let plain = !relative.is_empty()
        && !relative.contains('\0')
        && relative
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..");
    if plain {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a plain relative path",
        ))
    }
}

impl Staging {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where `relative` is in the staging directory, its parents created.
    pub fn place(&self, relative: &str) -> io::Result<PathBuf> {
        plain_relative(relative)?;
        let path = self.dir.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        Ok(path)
    }

    /// Write one file.
    pub fn write(&self, relative: &str, bytes: &[u8]) -> io::Result<()> {
        fs::write(self.place(relative)?, bytes)
    }

    /// Append to one file, creating it.
    pub fn append(&self, relative: &str, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.place(relative)?)?
            .write_all(bytes)
    }

    /// Seal: number it, write the manifest `build` makes for that number,
    /// protect it, put it in place, register it.
    pub fn seal(
        self,
        store: &EvidenceStore,
        oplog: &Oplog,
        build: impl FnOnce(String, Option<PreviousEvidence>) -> EvidenceManifest,
    ) -> Result<Seal, ApiError> {
        self.seal_failing(store, oplog, build, &mut |_| Ok(()))
    }

    /// [`seal`](Self::seal), with `before` called ahead of every step; an
    /// error from it is that step failing.
    pub fn seal_failing(
        mut self,
        store: &EvidenceStore,
        oplog: &Oplog,
        build: impl FnOnce(String, Option<PreviousEvidence>) -> EvidenceManifest,
        before: &mut dyn FnMut(Step) -> io::Result<()>,
    ) -> Result<Seal, ApiError> {
        let failed = |what: &str, error: &dyn std::fmt::Display| {
            ApiError::internal(format!(
                "the evidence could not be {what}, so none was registered: {error}"
            ))
        };
        let _sealing = store.sealing.lock().unwrap_or_else(|p| p.into_inner());
        let registered = registrations(oplog).map_err(|error| {
            failed(
                "numbered (the operation log cannot be read through)",
                &error,
            )
        })?;
        let highest = registered
            .iter()
            .filter_map(|one| number_of(&one.id))
            .chain(store.numbered().into_iter().map(|(number, _)| number))
            .max()
            .unwrap_or(0);
        let id = format!("e{}", highest + 1);
        let previous = registered.last().map(|one| PreviousEvidence {
            id: one.id.clone(),
            digest: one.digest.clone(),
        });
        let manifest = build(id.clone(), previous);
        let (verdict, workspace, job) = (
            manifest.verdict,
            manifest.workspace.clone(),
            manifest.job.clone(),
        );

        // Until the rename, a failure leaves the staging directory, which
        // dropping `self` removes.
        before(Step::Manifest)
            .and_then(|()| {
                let mut text = serde_json::to_vec_pretty(&manifest)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                text.push(b'\n');
                fs::write(self.dir.join(EVIDENCE_MANIFEST_FILE), text)
            })
            .map_err(|error| failed("written", &error))?;
        before(Step::Protect)
            .and_then(|()| set_mode(&self.dir, true))
            .map_err(|error| failed("protected", &error))?;
        let place = store.dir_of(&id);
        before(Step::Rename)
            .and_then(|()| fs::rename(&self.dir, &place))
            .map_err(|error| failed("put in place", &error))?;
        // From here on the directory has its final name; a failure removes
        // it under that name.
        self.sealed = true;
        let digest = match before(Step::Digest).and_then(|()| digest_of(&place)) {
            Ok((digest, _)) => digest,
            Err(error) => {
                remove_tree(&place);
                return Err(failed("read back", &error));
            }
        };
        let appended = before(Step::Register)
            .map_err(|error| error.to_string())
            .and_then(|()| {
                oplog
                    .append(OplogEntry {
                        session: "system".to_string(),
                        actor: Actor::System,
                        method: EVIDENCE_SEAL_METHOD.to_string(),
                        target: id.clone(),
                        params_sha256: digest.clone(),
                        summary: evidence_seal_summary(verdict, &workspace),
                        result: "ok".to_string(),
                        duration_ms: 0,
                        job: Some(job),
                    })
                    .map_err(|error| error.to_string())
            });
        let record = match appended {
            Ok(record) => record,
            Err(error) => {
                remove_tree(&place);
                return Err(failed("registered", &error));
            }
        };
        let value = serde_json::to_value(&manifest).unwrap_or(Value::Null);
        store.index.append(&value, record.seq, &record.ts);
        Ok(Seal {
            id,
            digest,
            dir: place,
        })
    }
}

#[cfg(test)]
mod tests;
