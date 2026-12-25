//! The piece of the chain that covers one verdict, for the evidence that
//! leaves the app (design 0032 §2.2).

use std::collections::BTreeMap;
use std::fs;

use serde_json::{json, Value};

use super::{canonical_json, corrupt, io_error, list_files, sha256_hex, Oplog, OplogError};

impl Oplog {
    /// The lines from the one before the first line of `job` to line `seal`,
    /// none left out. A line of `job` is given as it was written; any other
    /// is given by its place in the chain only. The chain is recomputed on
    /// the way: an excerpt of a broken chain is an error.
    pub fn excerpt(&self, job: &str, seal: u64) -> Result<Vec<String>, OplogError> {
        let _state = self.lock();
        let mut lines: Vec<String> = Vec::new();
        // The line before the current one, for as long as the job has not
        // begun.
        let mut before: Option<String> = None;
        let mut begun = false;
        let mut previous: Option<String> = None;
        for path in list_files(&self.dir)? {
            let text = fs::read_to_string(&path).map_err(|error| io_error(&path, error))?;
            for (index, line) in text.lines().enumerate() {
                let number = index as u64 + 1;
                let wrong = |message: &str| corrupt(&path, number, message);
                let row: BTreeMap<String, Value> = serde_json::from_str(line)
                    .map_err(|error| wrong(&format!("not valid JSON: {error}")))?;
                let field = |name: &str| row.get(name).cloned().unwrap_or(Value::Null);
                let (Some(seq), Some(prev), Some(hash)) = (
                    field("seq").as_u64(),
                    field("prev").as_str().map(str::to_string),
                    field("hash").as_str().map(str::to_string),
                ) else {
                    return Err(wrong("a field of the chain is missing"));
                };
                let mut body = row.clone();
                body.remove("hash");
                if sha256_hex(canonical_json(&body)?.as_bytes()) != hash
                    || previous.as_ref().is_some_and(|previous| *previous != prev)
                {
                    return Err(wrong("the chain is broken here"));
                }
                let whole = field("job") == job || seq == seal;
                let given = if whole {
                    line.to_string()
                } else {
                    json!({"seq": seq, "prev": prev, "hash": hash, "withheld": true}).to_string()
                };
                previous = Some(hash);
                if whole && !begun {
                    begun = true;
                    lines.extend(before.take());
                }
                if begun {
                    lines.push(given);
                } else {
                    // Only its place in the chain, whatever it is.
                    before = Some(given);
                }
                if seq == seal {
                    return Ok(lines);
                }
            }
        }
        Err(OplogError::Clock(format!(
            "line {seal} of the operation log is not there"
        )))
    }
}
