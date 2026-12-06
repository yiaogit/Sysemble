//! Reading back the operation log: `history.query` and `history.verify`.

use std::collections::BTreeMap;
use std::fs;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;
use sysemble_api::{HistoryBreak, HistoryRecord, HistoryVerifyResult};

use super::{
    canonical_json, corrupt, io_error, is_month_file, list_files, sha256_hex, zero_hash, Oplog,
    OplogError, QueryFilters, QueryOutcome,
};

impl Oplog {
    /// Scan the log and return matching records. The newest `limit` matches
    /// are returned in chronological order (contract K11; the exact
    /// `--limit` semantics are not fixed by the contract).
    pub fn query(&self, filters: &QueryFilters) -> Result<QueryOutcome, OplogError> {
        let _state = self.lock();
        let files = list_files(&self.dir)?;
        let since_month = filters
            .since_ms
            .map(Self::month_of_millis)
            .transpose()?
            .map(|month| month.to_string());
        let until_month = filters
            .until_ms
            .map(Self::month_of_millis)
            .transpose()?
            .map(|month| month.to_string());
        let mut matched: Vec<HistoryRecord> = Vec::new();
        for path in &files {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if is_month_file(name) {
                let month = &name[..7];
                if since_month.as_deref().is_some_and(|since| month < since)
                    || until_month.as_deref().is_some_and(|until| month > until)
                {
                    continue;
                }
            }
            let text = fs::read_to_string(path).map_err(|error| io_error(path, error))?;
            for (index, line) in text.lines().enumerate() {
                if line.trim().is_empty() {
                    continue;
                }
                let record: HistoryRecord = serde_json::from_str(line).map_err(|error| {
                    corrupt(
                        path,
                        index as u64 + 1,
                        format!("not a valid operation record: {error}"),
                    )
                })?;
                if filters
                    .env
                    .as_deref()
                    .is_some_and(|env| record.target != env)
                {
                    continue;
                }
                if filters
                    .method
                    .as_deref()
                    .is_some_and(|method| record.method != method)
                {
                    continue;
                }
                let timestamp = if filters.since_ms.is_some() || filters.until_ms.is_some() {
                    Some(super::time::parse_timestamp(&record.ts).ok_or_else(|| {
                        corrupt(
                            path,
                            index as u64 + 1,
                            format!("invalid timestamp {:?}", record.ts),
                        )
                    })?)
                } else {
                    None
                };
                if let (Some(timestamp), Some(threshold)) = (timestamp, filters.since_ms) {
                    if timestamp < threshold {
                        continue;
                    }
                }
                if let (Some(timestamp), Some(threshold)) = (timestamp, filters.until_ms) {
                    if timestamp > threshold {
                        continue;
                    }
                }
                if filters
                    .result
                    .is_some_and(|want_ok| (record.result == "ok") != want_ok)
                {
                    continue;
                }
                matched.push(record);
            }
        }

        let total = matched.len() as u64;
        if filters.limit == 0 {
            matched.clear();
        } else if matched.len() > filters.limit {
            matched = matched.split_off(matched.len() - filters.limit);
        }
        Ok(QueryOutcome {
            records: matched,
            matched: total,
        })
    }

    /// The `YYYY-MM` a timestamp falls in.
    fn month_of_millis(ms: i64) -> Result<String, OplogError> {
        let time = UNIX_EPOCH
            .checked_add(Duration::from_millis(ms.max(0) as u64))
            .ok_or_else(|| OplogError::Clock("timestamp out of range".to_string()))?;
        let text = super::time::format_timestamp(time);
        Ok(text.chars().take(7).collect())
    }

    /// Recompute the whole chain, across month files, and report the first
    /// break. A break carries the file name, 1-based line number and reason.
    pub fn verify(&self) -> Result<HistoryVerifyResult, OplogError> {
        let _state = self.lock();
        let files = list_files(&self.dir)?;
        let mut expected_prev = zero_hash();
        let mut verified_lines = 0u64;
        let mut first_break: Option<HistoryBreak> = None;

        'files: for path in &files {
            let file_name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("")
                .to_string();
            let text = fs::read_to_string(path).map_err(|error| io_error(path, error))?;
            for (index, line) in text.lines().enumerate() {
                let line_number = index as u64 + 1;
                if line.trim().is_empty() {
                    first_break = Some(HistoryBreak {
                        file: file_name.clone(),
                        line: line_number,
                        reason: "empty line".to_string(),
                    });
                    break 'files;
                }
                let map: BTreeMap<String, Value> = match serde_json::from_str(line) {
                    Ok(map) => map,
                    Err(error) => {
                        first_break = Some(HistoryBreak {
                            file: file_name.clone(),
                            line: line_number,
                            reason: format!("not valid JSON: {error}"),
                        });
                        break 'files;
                    }
                };

                let Some(prev) = map.get("prev").and_then(Value::as_str) else {
                    first_break = Some(HistoryBreak {
                        file: file_name.clone(),
                        line: line_number,
                        reason: "missing field `prev`".to_string(),
                    });
                    break 'files;
                };
                if prev != expected_prev {
                    first_break = Some(HistoryBreak {
                        file: file_name.clone(),
                        line: line_number,
                        reason: format!("prev mismatch: expected {expected_prev}, found {prev}"),
                    });
                    break 'files;
                }

                let Some(recorded_hash) = map.get("hash").and_then(Value::as_str) else {
                    first_break = Some(HistoryBreak {
                        file: file_name.clone(),
                        line: line_number,
                        reason: "missing field `hash`".to_string(),
                    });
                    break 'files;
                };
                let mut body = map.clone();
                body.remove("hash");
                let canonical = canonical_json(&body)?;
                let computed = sha256_hex(canonical.as_bytes());
                if computed != recorded_hash {
                    first_break = Some(HistoryBreak {
                        file: file_name.clone(),
                        line: line_number,
                        reason: format!(
                            "hash mismatch: computed {computed}, recorded {recorded_hash}"
                        ),
                    });
                    break 'files;
                }

                if let Err(error) = serde_json::from_str::<HistoryRecord>(line) {
                    first_break = Some(HistoryBreak {
                        file: file_name.clone(),
                        line: line_number,
                        reason: format!("not a valid operation record: {error}"),
                    });
                    break 'files;
                }

                expected_prev = recorded_hash.to_string();
                verified_lines += 1;
            }
        }

        Ok(HistoryVerifyResult {
            ok: first_break.is_none(),
            files: files.len() as u64,
            lines: verified_lines,
            first_break,
        })
    }
}
