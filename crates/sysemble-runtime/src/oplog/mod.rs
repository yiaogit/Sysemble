//! The operation log (contract K11).
//!
//! `oplog/<YYYY-MM>.jsonl`, one JSON object per completed request, chained by
//! `prev`/`hash`. Each line is written and `fsync`ed before the request's reply
//! leaves the runtime. The first line of the whole chain has 64 zeros in
//! `prev`; the first line of a new month links to the last line of the
//! previous month.
//!
//! Only requests that change something (plus queries such as `history.query`)
//! are recorded; `hello` and the read-only polling methods listed in
//! [`crate::server::dispatch::should_record`] are not.

mod excerpt;
mod read;
mod time;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use crate::evidence::Registered;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sysemble_api::{Actor, HistoryRecord};

use self::time::parse_since;

pub use self::time::{format_timestamp, now_millis, parse_timestamp};

/// Current UTC timestamp in the operation-log format.
pub fn now_timestamp() -> String {
    format_timestamp(SystemTime::now())
}

/// The time since the Unix epoch as `date -s @` takes it, to the microsecond: a
/// guest set to whole seconds is up to one behind, and what the host has just
/// written into the shared directory comes from its future.
pub fn epoch_time() -> String {
    let since = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:06}", since.as_secs(), since.subsec_micros())
}

/// One request to append. `seq`, `ts`, `prev` and `hash` are assigned here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OplogEntry {
    pub session: String,
    pub actor: Actor,
    pub method: String,
    pub target: String,
    pub params_sha256: String,
    pub summary: String,
    /// `ok` or a stable error code.
    pub result: String,
    pub duration_ms: u64,
    pub job: Option<String>,
}

/// Filters for `history.query`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryFilters {
    pub env: Option<String>,
    pub method: Option<String>,
    /// Absolute threshold in epoch milliseconds.
    pub since_ms: Option<i64>,
    /// Inclusive upper threshold in epoch milliseconds.
    pub until_ms: Option<i64>,
    /// `Some(true)` for `ok`, `Some(false)` for anything else.
    pub result: Option<bool>,
    /// Return at most this many of the newest matches.
    pub limit: usize,
}

impl Default for QueryFilters {
    fn default() -> Self {
        Self {
            env: None,
            method: None,
            since_ms: None,
            until_ms: None,
            result: None,
            limit: usize::MAX,
        }
    }
}

/// What a query found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryOutcome {
    pub records: Vec<HistoryRecord>,
    pub matched: u64,
}

/// Anything that can go wrong while reading or extending the log.
#[derive(Debug)]
pub enum OplogError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Corrupt {
        path: PathBuf,
        line: u64,
        message: String,
    },
    Clock(String),
}

impl std::fmt::Display for OplogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OplogError::Io { path, source } => {
                write!(f, "cannot access {}: {source}", path.display())
            }
            OplogError::Corrupt {
                path,
                line,
                message,
            } => write!(f, "{}:{line}: {message}", path.display()),
            OplogError::Clock(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for OplogError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            OplogError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

fn io_error(path: impl Into<PathBuf>, source: std::io::Error) -> OplogError {
    OplogError::Io {
        path: path.into(),
        source,
    }
}

fn corrupt(path: impl Into<PathBuf>, line: u64, message: impl Into<String>) -> OplogError {
    OplogError::Corrupt {
        path: path.into(),
        line,
        message: message.into(),
    }
}

/// The zero hash that starts the chain.
pub fn zero_hash() -> String {
    "0".repeat(64)
}

/// Hexadecimal SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

/// SHA-256 of the canonical JSON of a parameter object (sorted keys, compact).
pub fn params_sha256(params: &Value) -> String {
    let canonical = serde_json::to_string(params).unwrap_or_else(|_| "null".to_string());
    sha256_hex(canonical.as_bytes())
}

#[derive(Debug, Clone)]
struct FileStamp {
    path: PathBuf,
    length: u64,
    modified: Option<std::time::SystemTime>,
    device: u64,
    inode: u64,
}

#[derive(Debug, Clone)]
struct Derived {
    evidence: std::sync::Arc<Vec<Registered>>,
    last_not_pass: Option<Registered>,
    /// File identity, size and modification time when the snapshot was
    /// built or last updated. An externally changed log makes the snapshot
    /// unknown again.
    stamps: Vec<FileStamp>,
}

#[derive(Debug)]
struct State {
    month: String,
    seq: u64,
    prev: String,
    /// `None` when the log could not be read through at open: then nothing
    /// is known, which is not the same as "nothing is registered".
    derived: Option<Derived>,
}

/// The append-only operation log of one runtime home.
pub struct Oplog {
    dir: PathBuf,
    state: Mutex<State>,
}

impl Oplog {
    /// Open (or create) the log directory and continue the chain from the
    /// latest line found on disk.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, OplogError> {
        let dir = dir.into();
        fs::create_dir_all(&dir).map_err(|error| io_error(&dir, error))?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
            .map_err(|error| io_error(&dir, error))?;

        let files = list_files(&dir)?;
        let derived = derive_from_files(&files);
        let mut state = State {
            month: String::new(),
            seq: 0,
            prev: zero_hash(),
            derived,
        };
        for path in files.iter().rev() {
            let Some((seq, hash)) = read_file_tail(path)? else {
                continue;
            };
            state = State {
                month: month_of(path),
                seq,
                prev: hash,
                derived: state.derived.clone(),
            };
            break;
        }
        Ok(Self {
            dir,
            state: Mutex::new(state),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The number of the last record written, 0 for an empty log.
    pub fn last_seq(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .seq
    }

    /// Append with the current wall-clock time.
    pub fn append(&self, entry: OplogEntry) -> Result<HistoryRecord, OplogError> {
        self.append_at(entry, SystemTime::now())
    }

    /// Append at an explicit time. Used by tests to cross a month boundary
    /// without waiting for one.
    pub fn append_at(
        &self,
        entry: OplogEntry,
        time: SystemTime,
    ) -> Result<HistoryRecord, OplogError> {
        let ts = format_timestamp(time);
        let month = ts.get(0..7).unwrap_or("0000-00").to_string();
        let mut state = self.lock();

        if state.month != month {
            let path = self.month_path(&month);
            if let Some((seq, hash)) = read_file_tail(&path)? {
                state.seq = seq;
                state.prev = hash;
            }
            state.month = month.clone();
        }

        let seq = state.seq.saturating_add(1);
        let prev = state.prev.clone();
        let mut line = BTreeMap::new();
        line.insert(
            "actor".to_string(),
            Value::String(entry.actor.as_str().to_string()),
        );
        line.insert("duration_ms".to_string(), Value::from(entry.duration_ms));
        line.insert(
            "job".to_string(),
            entry.job.clone().map(Value::String).unwrap_or(Value::Null),
        );
        line.insert("method".to_string(), Value::String(entry.method.clone()));
        line.insert(
            "params_sha256".to_string(),
            Value::String(entry.params_sha256.clone()),
        );
        line.insert("prev".to_string(), Value::String(prev.clone()));
        line.insert("result".to_string(), Value::String(entry.result.clone()));
        line.insert("seq".to_string(), Value::from(seq));
        line.insert("session".to_string(), Value::String(entry.session.clone()));
        line.insert("summary".to_string(), Value::String(entry.summary.clone()));
        line.insert("target".to_string(), Value::String(entry.target.clone()));
        line.insert("ts".to_string(), Value::String(ts.clone()));

        let canonical = canonical_json(&line)?;
        let hash = sha256_hex(canonical.as_bytes());
        line.insert("hash".to_string(), Value::String(hash.clone()));
        let serialized = canonical_json(&line)?;

        let path = self.month_path(&month);
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|error| io_error(&path, error))?;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
        let previous_len = file
            .metadata()
            .map_err(|error| io_error(&path, error))?
            .len();
        let write_result = (|| -> std::io::Result<()> {
            file.write_all(serialized.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_data()
        })();
        if let Err(error) = write_result {
            // Do not leave a half-written line that would corrupt the chain.
            let _ = file.set_len(previous_len);
            return Err(io_error(&path, error));
        }

        state.seq = seq;
        state.prev = hash.clone();
        state.month = month;
        let record = HistoryRecord {
            seq,
            ts,
            session: entry.session,
            actor: entry.actor,
            method: entry.method,
            target: entry.target,
            params_sha256: entry.params_sha256,
            summary: entry.summary,
            result: entry.result,
            duration_ms: entry.duration_ms,
            job: entry.job,
            prev,
            hash,
        };
        if let Some(derived) = state.derived.as_mut() {
            if let Ok(metadata) = fs::metadata(&path) {
                let stamp = file_stamp(path.clone(), &metadata);
                if let Some(entry) = derived.stamps.iter_mut().find(|known| known.path == path) {
                    *entry = stamp;
                } else {
                    derived.stamps.push(stamp);
                }
            }
            if record.method == "evidence.seal"
                && record.result == "ok"
                && sysemble_api::is_evidence_id(&record.target)
            {
                let registered = Registered {
                    seq: record.seq,
                    id: record.target.clone(),
                    digest: record.params_sha256.clone(),
                    at: record.ts.clone(),
                    job: record.job.clone(),
                    summary: record.summary.clone(),
                };
                let mut evidence = derived.evidence.as_ref().clone();
                evidence.push(registered.clone());
                derived.evidence = std::sync::Arc::new(evidence);
                if last_not_pass_verdict(&registered).is_some() {
                    derived.last_not_pass = Some(registered);
                }
            }
        }
        drop(state);
        Ok(record)
    }

    /// The registration snapshot. `None` when the log could not be read
    /// through when it was opened.
    pub(crate) fn registered_evidence(&self) -> Option<std::sync::Arc<Vec<Registered>>> {
        let mut state = self.lock();
        if !self.still_matches(&state) {
            state.derived = None;
            return None;
        }
        state
            .derived
            .as_ref()
            .map(|derived| std::sync::Arc::clone(&derived.evidence))
    }

    /// The latest registration whose verdict was not `pass`.
    pub(crate) fn last_not_pass(&self) -> Option<Registered> {
        let mut state = self.lock();
        if !self.still_matches(&state) {
            state.derived = None;
            return None;
        }
        state
            .derived
            .as_ref()
            .and_then(|derived| derived.last_not_pass.clone())
    }

    /// The snapshot stamp is length, modification time (nanoseconds), device
    /// number and inode. An external change that restores the length, the
    /// modification time and the inode cannot be seen here; `history.verify`
    /// re-reading the chain is the backstop for that case.
    fn still_matches(&self, state: &State) -> bool {
        let Some(derived) = state.derived.as_ref() else {
            return false;
        };
        let Ok(files) = list_files(&self.dir) else {
            return false;
        };
        files.len() == derived.stamps.len()
            && files.iter().all(|path| {
                fs::metadata(path)
                    .ok()
                    .zip(derived.stamps.iter().find(|known| known.path == *path))
                    .is_some_and(|(metadata, stamp)| {
                        metadata.len() == stamp.length
                            && metadata.dev() == stamp.device
                            && metadata.ino() == stamp.inode
                            && metadata.modified().ok() == stamp.modified
                    })
            })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn month_path(&self, month: &str) -> PathBuf {
        self.dir.join(format!("{month}.jsonl"))
    }
}

fn last_not_pass_verdict(registered: &Registered) -> Option<bool> {
    let mut verdict = None;
    for part in registered.summary.split(' ') {
        if let Some((key, value)) = part.split_once('=') {
            if key == "verdict" {
                verdict = Some(value != "pass");
            }
        }
    }
    verdict.filter(|not_pass| *not_pass)
}

fn file_stamp(path: PathBuf, metadata: &fs::Metadata) -> FileStamp {
    FileStamp {
        path,
        length: metadata.len(),
        modified: metadata.modified().ok(),
        device: metadata.dev(),
        inode: metadata.ino(),
    }
}

/// Build the derived snapshots from the log files once, at open. Any
/// unreadable or malformed line makes the whole snapshot unknown.
fn derive_from_files(files: &[PathBuf]) -> Option<Derived> {
    let mut evidence = Vec::new();
    let mut last_not_pass = None;
    let mut stamps = Vec::new();
    for path in files {
        let metadata = fs::metadata(path).ok()?;
        stamps.push(file_stamp(path.clone(), &metadata));
        let text = fs::read_to_string(path).ok()?;
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let record: HistoryRecord = serde_json::from_str(line).ok()?;
            if record.method != "evidence.seal"
                || record.result != "ok"
                || !sysemble_api::is_evidence_id(&record.target)
            {
                continue;
            }
            let registered = Registered {
                seq: record.seq,
                id: record.target,
                digest: record.params_sha256,
                at: record.ts,
                job: record.job,
                summary: record.summary,
            };
            if last_not_pass_verdict(&registered).is_some() {
                last_not_pass = Some(registered.clone());
            }
            evidence.push(registered);
        }
    }
    Some(Derived {
        evidence: std::sync::Arc::new(evidence),
        last_not_pass,
        stamps,
    })
}

fn canonical_json(line: &BTreeMap<String, Value>) -> Result<String, OplogError> {
    serde_json::to_string(line)
        .map_err(|error| OplogError::Clock(format!("cannot encode operation log line: {error}")))
}

fn month_of(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
        .to_string()
}

fn is_month_file(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 13
        && bytes[4] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && name
            .get(5..7)
            .and_then(|month| month.parse::<u8>().ok())
            .is_some_and(|month| (1..=12).contains(&month))
        && name.ends_with(".jsonl")
}

/// All `YYYY-MM.jsonl` files, oldest first.
pub(crate) fn list_files(dir: &Path) -> Result<Vec<PathBuf>, OplogError> {
    let entries = fs::read_dir(dir).map_err(|error| io_error(dir, error))?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| io_error(dir, error))?;
        let file_type = entry
            .file_type()
            .map_err(|error| io_error(entry.path(), error))?;
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.ends_with(".jsonl") {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

/// The last non-empty line's `(seq, hash)`, or `None` for a missing/empty file.
fn read_file_tail(path: &Path) -> Result<Option<(u64, String)>, OplogError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(path, error)),
    };
    let lines: Vec<&str> = text.lines().collect();
    for (index, line) in lines.iter().enumerate().rev() {
        if line.trim().is_empty() {
            continue;
        }
        let map: BTreeMap<String, Value> = serde_json::from_str(line)
            .map_err(|error| corrupt(path, index as u64 + 1, format!("not valid JSON: {error}")))?;
        let seq = map
            .get("seq")
            .and_then(Value::as_u64)
            .ok_or_else(|| corrupt(path, index as u64 + 1, "missing field `seq`"))?;
        let hash = map
            .get("hash")
            .and_then(Value::as_str)
            .ok_or_else(|| corrupt(path, index as u64 + 1, "missing field `hash`"))?;
        return Ok(Some((seq, hash.to_string())));
    }
    Ok(None)
}

/// Parse a `--since` value (exposed for the runtime's request handler).
pub(crate) fn since_to_millis(text: &str) -> Result<i64, String> {
    parse_since(text, now_millis())
}
