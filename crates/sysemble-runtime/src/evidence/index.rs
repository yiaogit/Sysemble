//! The derived evidence index (`index/evidence.jsonl`, contract N12).
//!
//! It is built from the operation log's `evidence.seal` lines and the
//! manifests beside them. It is never evidence: losing or damaging it only
//! costs a rebuild.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sysemble_api::{ApiError, EvidenceSummary, Reason, Verdict};

use super::{from_summary, registrations, EvidenceStore, Registered};
use crate::oplog::{since_to_millis, Oplog};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct IndexEntry {
    pub id: String,
    pub seal_seq: u64,
    pub at: String,
    /// The manifest's creation time (may differ from the registration time).
    pub created_at: String,
    pub workspace: String,
    pub verdict: String,
    /// The overall reason, when the verdict is inconclusive.
    pub reason: Option<Reason>,
    #[serde(default)]
    pub check_sha256: Option<String>,
    /// The check file as the call named it (M4 revision 4).
    #[serde(default)]
    pub check_file: Option<String>,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub images: Vec<String>,
    pub job: String,
    #[serde(default)]
    pub matrix: Option<Value>,
    #[serde(default)]
    pub bisect: Option<Value>,
    #[serde(default)]
    pub problem: Option<String>,
}

#[derive(Default)]
pub(super) struct IndexState {
    pub entries: Option<Arc<Vec<IndexEntry>>>,
    pub dirty: bool,
}

pub(super) struct EvidenceIndex {
    pub path: PathBuf,
    pub state: Mutex<IndexState>,
}

impl EvidenceIndex {
    pub fn new(home: &Path) -> Self {
        Self {
            path: home.join("index/evidence.jsonl"),
            state: Mutex::new(IndexState::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, IndexState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Load the index if it exactly matches the registrations; otherwise
    /// rebuild it from them.
    pub fn sync(&self, store: &EvidenceStore, oplog: &Oplog) -> Result<(), ApiError> {
        let registered = registrations(oplog).map_err(|error| {
            ApiError::internal(format!(
                "the operation log cannot be read through, so evidence cannot be listed by index: {error}"
            ))
        })?;
        {
            let mut state = self.lock();
            if !state.dirty {
                if let Some(entries) = &state.entries {
                    if self.matches(entries, &registered) {
                        return Ok(());
                    }
                } else if let Ok(text) = fs::read_to_string(&self.path) {
                    if let Ok(entries) = text
                        .lines()
                        .filter(|line| !line.trim().is_empty())
                        .map(serde_json::from_str::<IndexEntry>)
                        .collect::<Result<Vec<_>, _>>()
                    {
                        if self.matches(&entries, &registered) {
                            state.entries = Some(Arc::new(entries));
                            return Ok(());
                        }
                    }
                }
            }
        }
        let entries = build_entries(store, &registered);
        self.write_all(&entries).map_err(|error| {
            ApiError::internal(format!("cannot rebuild the evidence index: {error}"))
        })?;
        let mut state = self.lock();
        state.entries = Some(Arc::new(entries));
        state.dirty = false;
        Ok(())
    }

    fn matches(&self, entries: &[IndexEntry], registered: &[Registered]) -> bool {
        entries.len() == registered.len()
            && entries
                .iter()
                .zip(registered)
                .all(|(entry, one)| entry.id == one.id && entry.seal_seq == one.seq)
    }

    fn write_all(&self, entries: &[IndexEntry]) -> std::io::Result<()> {
        let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let temporary = self
            .path
            .with_extension(format!("tmp-{}", std::process::id()));
        let written = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&temporary)?;
            for entry in entries {
                serde_json::to_writer(&mut file, entry)
                    .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
                file.write_all(b"\n")?;
            }
            file.sync_data()?;
            drop(file);
            fs::rename(&temporary, &self.path)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written
    }

    /// Append one entry after a registration. If the index is not loaded or
    /// the write fails, it is marked for rebuilding; the verdict itself is
    /// not affected.
    pub fn append(&self, manifest: &Value, seq: u64, at: &str) {
        let entry = entry_from_manifest(manifest, seq, at);
        let mut state = self.lock();
        let Some(entries) = state.entries.as_mut() else {
            state.dirty = true;
            return;
        };
        let mut next = entries.as_ref().clone();
        next.push(entry.clone());
        if let Err(error) = self.write_all(&next) {
            eprintln!("evidence index append failed; it will be rebuilt: {error}");
            state.dirty = true;
            return;
        }
        *entries = Arc::new(next);
    }

    /// Filter the index. Assumes `sync` has run.
    pub fn list(
        &self,
        params: &sysemble_api::EvidenceListParams,
    ) -> Result<Vec<EvidenceSummary>, ApiError> {
        let state = self.lock();
        let Some(entries) = state.entries.as_ref() else {
            return Err(ApiError::internal("the evidence index is not loaded"));
        };
        let image = prefix(&params.image)?;
        let check = prefix(&params.check)?;
        let since = params
            .since
            .as_deref()
            .map(|text| since_to_millis(text).map_err(ApiError::invalid))
            .transpose()?;
        let until = params
            .until
            .as_deref()
            .map(|text| since_to_millis(text).map_err(ApiError::invalid))
            .transpose()?;
        let mut matched: Vec<&IndexEntry> = entries
            .iter()
            .filter(|entry| {
                if entry.problem.is_some()
                    && (params.verdict.is_some() || image.is_some() || check.is_some())
                {
                    return false;
                }
                params
                    .workspace
                    .as_deref()
                    .is_none_or(|want| entry.workspace == want)
                    && params
                        .verdict
                        .as_deref()
                        .is_none_or(|want| entry.verdict == want)
                    && params.job.as_deref().is_none_or(|want| entry.job == want)
                    && image
                        .as_deref()
                        .is_none_or(|want| entry.images.iter().any(|image| image.starts_with(want)))
                    && check.as_deref().is_none_or(|want| {
                        entry
                            .check_sha256
                            .as_deref()
                            .is_some_and(|digest| digest.starts_with(want))
                    })
                    && since.is_none_or(|threshold| {
                        super::super::oplog::parse_timestamp(&entry.at)
                            .is_some_and(|at| at >= threshold)
                    })
                    && until.is_none_or(|threshold| {
                        super::super::oplog::parse_timestamp(&entry.at)
                            .is_some_and(|at| at <= threshold)
                    })
            })
            .collect();
        let limit = params.limit.unwrap_or(100) as usize;
        if matched.len() > limit {
            matched = matched.split_off(matched.len() - limit);
        }
        Ok(matched.iter().map(|entry| entry.summary()).collect())
    }
}

fn prefix(value: &Option<String>) -> Result<Option<String>, ApiError> {
    let Some(value) = value else { return Ok(None) };
    let lower = value.to_ascii_lowercase();
    if lower.len() < 12 || !lower.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ApiError::invalid(
            "an image or check prefix must be at least 12 hexadecimal digits",
        ));
    }
    Ok(Some(lower))
}

fn entry_from_manifest(manifest: &Value, seq: u64, at: &str) -> IndexEntry {
    let get = |path: &[&str]| -> Option<&Value> {
        path.iter().try_fold(manifest, |value, key| value.get(*key))
    };
    let inputs = get(&["inputs", "files"])
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut input_hashes = Vec::new();
    let mut images = Vec::new();
    for file in &inputs {
        if let Some(digest) = file.get("sha256").and_then(Value::as_str) {
            input_hashes.push(digest.to_string());
            if matches!(
                file.get("role").and_then(Value::as_str),
                Some("image") | Some("disk")
            ) {
                images.push(digest.to_string());
            }
        }
    }
    IndexEntry {
        id: get(&["id"])
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        seal_seq: seq,
        at: at.to_string(),
        created_at: get(&["created_at"])
            .and_then(Value::as_str)
            .unwrap_or(at)
            .to_string(),
        workspace: get(&["workspace"])
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        verdict: get(&["verdict"])
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        reason: get(&["reason"]).and_then(|value| serde_json::from_value(value.clone()).ok()),
        check_sha256: get(&["inputs", "check_sha256"])
            .and_then(Value::as_str)
            .map(str::to_string),
        check_file: get(&["inputs", "check_file"])
            .and_then(Value::as_str)
            .map(str::to_string),
        inputs: input_hashes,
        images,
        job: get(&["job"])
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        matrix: get(&["matrix"])
            .filter(|value| !value.is_null())
            .map(|value| {
                json!({
                    "job": value.get("job").cloned().unwrap_or(Value::Null),
                    "cell": value.get("cell").cloned().unwrap_or(Value::Null)
                })
            }),
        bisect: get(&["bisect"])
            .filter(|value| !value.is_null())
            .map(|value| {
                json!({
                    "job": value.get("job").cloned().unwrap_or(Value::Null),
                    "commit": value.get("commit").cloned().unwrap_or(Value::Null)
                })
            }),
        problem: None,
    }
}

fn build_entries(store: &EvidenceStore, registered: &[Registered]) -> Vec<IndexEntry> {
    registered
        .iter()
        .map(|one| {
            if let Some(manifest) = store.manifest_of(&one.id) {
                let value = serde_json::to_value(&manifest).unwrap_or(Value::Null);
                entry_from_manifest(&value, one.seq, &one.at)
            } else {
                let (verdict, workspace) = from_summary(&one.summary);
                IndexEntry {
                    id: one.id.clone(),
                    seal_seq: one.seq,
                    at: one.at.clone(),
                    created_at: one.at.clone(),
                    workspace,
                    verdict: serde_json::to_value(verdict)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_else(|| "inconclusive".to_string()),
                    reason: None,
                    check_sha256: None,
                    check_file: None,
                    inputs: Vec::new(),
                    images: Vec::new(),
                    job: one.job.clone().unwrap_or_default(),
                    matrix: None,
                    bisect: None,
                    problem: Some(
                        if store.dir_of(&one.id).is_dir() {
                            "the manifest cannot be read"
                        } else {
                            "the directory is not there"
                        }
                        .to_string(),
                    ),
                }
            }
        })
        .collect()
}

impl IndexEntry {
    fn summary(&self) -> EvidenceSummary {
        let verdict = match self.verdict.as_str() {
            "pass" => Verdict::Pass,
            "fail" => Verdict::Fail,
            _ => Verdict::Inconclusive,
        };
        EvidenceSummary {
            id: self.id.clone(),
            created_at: self.created_at.clone(),
            workspace: self.workspace.clone(),
            verdict,
            reason: self.reason,
            job: self.job.clone(),
            check_file: self.check_file.clone(),
            problem: self.problem.clone(),
            pair: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("sysemble-index-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_failed_index_write_leaves_no_temporary_file() {
        let dir = TempDir::new("write-temp");
        let index = EvidenceIndex::new(&dir.0);
        let index_dir = index.path.parent().unwrap().to_path_buf();
        fs::create_dir_all(&index_dir).unwrap();
        fs::create_dir(&index.path).unwrap();
        assert!(index.write_all(&[]).is_err());
        let names: Vec<String> = fs::read_dir(&index_dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(names.is_empty(), "temporary files left: {names:?}");

        fs::remove_dir(&index.path).unwrap();
        index.write_all(&[]).unwrap();
        assert_eq!(fs::read(&index.path).unwrap(), b"");
        assert!(fs::read_dir(&index_dir)
            .unwrap()
            .flatten()
            .all(|entry| !entry.file_name().to_string_lossy().contains(".tmp-")));
    }
}
