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

mod read;
mod time;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde_json::Value;
use sha2::{Digest, Sha256};
use sysemble_api::{Actor, HistoryRecord};

use self::time::{format_timestamp, now_millis, parse_since};

pub use self::time::parse_timestamp;

/// Current UTC timestamp in the operation-log format.
pub fn now_timestamp() -> String {
    format_timestamp(SystemTime::now())
}

/// Seconds since the Unix epoch (for guest clock synchronisation).
pub fn epoch_seconds() -> u64 {
    SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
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
    /// Return at most this many of the newest matches.
    pub limit: usize,
}

impl Default for QueryFilters {
    fn default() -> Self {
        Self {
            env: None,
            method: None,
            since_ms: None,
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

#[derive(Debug)]
struct State {
    month: String,
    seq: u64,
    prev: String,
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
        let mut state = State {
            month: String::new(),
            seq: 0,
            prev: zero_hash(),
        };
        for path in files.iter().rev() {
            let Some((seq, hash)) = read_file_tail(path)? else {
                continue;
            };
            state = State {
                month: month_of(path),
                seq,
                prev: hash,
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
        drop(state);

        Ok(HistoryRecord {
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
        if is_month_file(name) {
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
