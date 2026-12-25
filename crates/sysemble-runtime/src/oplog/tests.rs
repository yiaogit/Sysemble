//! Unit tests for the operation log. The acceptance table in the session
//! report maps items 9–11 and 13 to these test names.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use sysemble_api::Actor;

use super::time::{format_timestamp, parse_timestamp};
use super::{is_month_file, params_sha256, sha256_hex, zero_hash, Oplog, OplogEntry, QueryFilters};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let counter = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "sysemble-oplog-test-{}-{counter}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn at(text: &str) -> SystemTime {
    let millis = parse_timestamp(text).unwrap_or_else(|| panic!("parse {text}"));
    UNIX_EPOCH + Duration::from_millis(millis as u64)
}

fn entry(method: &str, target: &str, result: &str) -> OplogEntry {
    OplogEntry {
        session: "s-test".to_string(),
        actor: Actor::Agent,
        method: method.to_string(),
        target: target.to_string(),
        params_sha256: params_sha256(&json!({"name": target})),
        summary: format!("{method}: {target}"),
        result: result.to_string(),
        duration_ms: 7,
        job: None,
    }
}

fn lines_in(path: &std::path::Path) -> Vec<Value> {
    fs::read_to_string(path)
        .expect("read oplog file")
        .lines()
        .map(|line| serde_json::from_str(line).expect("parse oplog line"))
        .collect()
}

/// Acceptance 9: a hand-computed fixed sample pins the hash algorithm and the
/// canonical JSON spelling.
#[test]
fn oplog_fixed_sample_pins_chain_hash() {
    let temp = TempDir::new("fixed");
    let oplog = Oplog::open(temp.path()).expect("open oplog");
    let params_hash = params_sha256(&json!({"name": "dev"}));
    assert_eq!(
        params_hash,
        "121b72f43766ff10542204df69560cd3bdac707281993330d37c5c7d1d133e42"
    );

    let record = oplog
        .append_at(
            OplogEntry {
                session: "s-test".to_string(),
                actor: Actor::Agent,
                method: "env.up".to_string(),
                target: "dev".to_string(),
                params_sha256: params_hash.clone(),
                summary: "up: dev".to_string(),
                result: "ok".to_string(),
                duration_ms: 7,
                job: None,
            },
            at("2026-12-01T00:00:00.000Z"),
        )
        .expect("append");

    // Computed independently with `printf ... | shasum -a 256`:
    // the canonical JSON (sorted keys, no whitespace) minus the hash field.
    let canonical = concat!(
        r#"{"actor":"agent","duration_ms":7,"job":null,"method":"env.up","#,
        r#""params_sha256":"121b72f43766ff10542204df69560cd3bdac707281993330d37c5c7d1d133e42","#,
        r#""prev":"0000000000000000000000000000000000000000000000000000000000000000","#,
        r#""result":"ok","seq":1,"session":"s-test","summary":"up: dev","target":"dev","#,
        r#""ts":"2026-12-01T00:00:00.000Z"}"#
    );
    assert_eq!(
        record.hash,
        "a3dc616cca0d80f0ade92149b5d3dc3c97b3fa3dad66a95bba66e74588f67937"
    );
    assert_eq!(zero_hash(), "0".repeat(64));
    assert_eq!(record.prev, zero_hash());
    assert_eq!(sha256_hex(canonical.as_bytes()), record.hash);

    let file = temp.path().join("2026-12.jsonl");
    let text = fs::read_to_string(&file).expect("read file");
    assert!(text.ends_with('\n'));
    let expected_line = format!(
        r#"{{"actor":"agent","duration_ms":7,"hash":"{}","job":null,"method":"env.up","params_sha256":"{}","prev":"{}","result":"ok","seq":1,"session":"s-test","summary":"up: dev","target":"dev","ts":"2026-12-01T00:00:00.000Z"}}"#,
        record.hash,
        params_hash,
        zero_hash()
    );
    assert_eq!(text.trim_end_matches('\n'), expected_line);
}

/// Acceptance 9: every line's `prev` is the previous line's `hash`; the first
/// line starts from 64 zeros.
#[test]
fn oplog_chain_links_prev_to_previous_hash() {
    let temp = TempDir::new("chain");
    let oplog = Oplog::open(temp.path()).expect("open oplog");
    for index in 0..3 {
        oplog
            .append(entry("env.up", "dev", "ok"))
            .unwrap_or_else(|error| panic!("append {index}: {error}"));
    }
    let file = temp.path().join(format!(
        "{}.jsonl",
        format_timestamp(SystemTime::now()).get(0..7).unwrap()
    ));
    let lines = lines_in(&file);
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["prev"], zero_hash());
    assert_eq!(lines[0]["seq"], 1);
    for index in 1..lines.len() {
        assert_eq!(lines[index]["prev"], lines[index - 1]["hash"]);
        assert_eq!(
            lines[index]["seq"].as_u64().unwrap(),
            lines[index - 1]["seq"].as_u64().unwrap() + 1
        );
    }

    let verify = oplog.verify().expect("verify");
    assert!(verify.ok, "chain should verify: {verify:?}");
    assert_eq!(verify.lines, 3);
}

/// Acceptance 10: changing any field of any line is reported at that line.
#[test]
fn history_verify_detects_any_modified_field() {
    let temp = TempDir::new("modified");
    let oplog = Oplog::open(temp.path()).expect("open oplog");
    for target in ["one", "two", "three"] {
        oplog
            .append(entry("env.exec", target, "ok"))
            .expect("append");
    }
    let file = temp.path().join(format!(
        "{}.jsonl",
        format_timestamp(SystemTime::now()).get(0..7).unwrap()
    ));
    let original = fs::read_to_string(&file).expect("read");
    let original_lines: Vec<&str> = original.lines().collect();

    for line_index in 0..original_lines.len() {
        let cases: Vec<(&str, Value, &str)> = vec![
            ("actor", json!("user"), "hash mismatch"),
            ("duration_ms", json!(99), "hash mismatch"),
            ("job", json!("j0123456789"), "hash mismatch"),
            ("method", json!("env.up"), "hash mismatch"),
            ("params_sha256", json!("f".repeat(64)), "hash mismatch"),
            ("prev", json!("f".repeat(64)), "prev mismatch"),
            ("result", json!("SYSEMBLE_INTERNAL"), "hash mismatch"),
            ("seq", json!(99), "hash mismatch"),
            ("session", json!("s-other"), "hash mismatch"),
            ("summary", json!("tampered"), "hash mismatch"),
            ("target", json!("other"), "hash mismatch"),
            ("ts", json!("2026-01-01T00:00:00.000Z"), "hash mismatch"),
            ("hash", json!("f".repeat(64)), "hash mismatch"),
        ];
        for (field, replacement, expected_reason) in cases {
            let mut line: Value =
                serde_json::from_str(original_lines[line_index]).expect("parse line");
            line[field] = replacement;
            let mut mutated: Vec<String> = original_lines.iter().map(|l| l.to_string()).collect();
            mutated[line_index] = serde_json::to_string(&line).expect("encode line");
            fs::write(&file, format!("{}\n", mutated.join("\n"))).expect("write mutation");

            let report = oplog.verify().expect("verify");
            assert!(!report.ok, "{field} on line {line_index} was not detected");
            let first = report.first_break.expect("break");
            assert_eq!(
                first.line,
                line_index as u64 + 1,
                "wrong line for {field}: {first:?}"
            );
            assert!(
                first.reason.contains(expected_reason),
                "wrong reason for {field}: {first:?}"
            );
        }
        fs::write(&file, &original).expect("restore");
    }
    assert!(oplog.verify().expect("verify").ok);
}

/// Acceptance 10: deleting a middle line makes the next line's `prev` dangle.
#[test]
fn history_verify_detects_deleted_middle_line() {
    let temp = TempDir::new("deleted");
    let oplog = Oplog::open(temp.path()).expect("open oplog");
    for target in ["one", "two", "three"] {
        oplog.append(entry("env.up", target, "ok")).expect("append");
    }
    let file = temp.path().join(format!(
        "{}.jsonl",
        format_timestamp(SystemTime::now()).get(0..7).unwrap()
    ));
    let original = fs::read_to_string(&file).expect("read");
    let mut lines: Vec<&str> = original.lines().collect();
    lines.remove(1);
    fs::write(&file, format!("{}\n", lines.join("\n"))).expect("write");

    let report = oplog.verify().expect("verify");
    assert!(!report.ok);
    let first = report.first_break.expect("break");
    assert_eq!(first.line, 2);
    assert!(
        first.reason.contains("prev mismatch"),
        "reason: {}",
        first.reason
    );
}

/// Acceptance 10: swapping two lines is reported at the first swapped line.
#[test]
fn history_verify_detects_swapped_lines() {
    let temp = TempDir::new("swapped");
    let oplog = Oplog::open(temp.path()).expect("open oplog");
    for target in ["one", "two", "three"] {
        oplog.append(entry("env.up", target, "ok")).expect("append");
    }
    let file = temp.path().join(format!(
        "{}.jsonl",
        format_timestamp(SystemTime::now()).get(0..7).unwrap()
    ));
    let original = fs::read_to_string(&file).expect("read");
    let mut lines: Vec<&str> = original.lines().collect();
    lines.swap(1, 2);
    fs::write(&file, format!("{}\n", lines.join("\n"))).expect("write");

    let report = oplog.verify().expect("verify");
    assert!(!report.ok);
    let first = report.first_break.expect("break");
    assert_eq!(first.line, 2);
    assert!(
        first.reason.contains("prev mismatch"),
        "reason: {}",
        first.reason
    );
}

/// Acceptance 11: the first line of a new month links to the previous month's
/// last line, and verify walks across the file boundary.
#[test]
fn oplog_cross_month_links_and_verifies() {
    let temp = TempDir::new("cross-month");
    let oplog = Oplog::open(temp.path()).expect("open oplog");
    let november = oplog
        .append_at(entry("env.up", "dev", "ok"), at("2026-11-30T23:59:59.999Z"))
        .expect("append november");
    let december = oplog
        .append_at(
            entry("env.exec", "dev", "ok"),
            at("2026-12-01T00:00:00.000Z"),
        )
        .expect("append december");

    let november_file = temp.path().join("2026-11.jsonl");
    let december_file = temp.path().join("2026-12.jsonl");
    assert!(november_file.exists());
    assert!(december_file.exists());
    let december_lines = lines_in(&december_file);
    assert_eq!(december_lines[0]["prev"], november.hash);
    assert_eq!(december.seq, november.seq + 1);

    let report = oplog.verify().expect("verify");
    assert!(report.ok, "cross-month chain should verify: {report:?}");
    assert_eq!(report.files, 2);
    assert_eq!(report.lines, 2);
}

/// Reopening the log continues the existing chain instead of starting over.
#[test]
fn oplog_reopen_continues_the_chain() {
    let temp = TempDir::new("reopen");
    {
        let oplog = Oplog::open(temp.path()).expect("open");
        oplog.append(entry("env.up", "dev", "ok")).expect("append");
    }
    let oplog = Oplog::open(temp.path()).expect("reopen");
    let record = oplog
        .append(entry("env.down", "dev", "ok"))
        .expect("append after reopen");
    assert_eq!(record.seq, 2);
    assert!(oplog.verify().expect("verify").ok);
}

/// Acceptance 13: every `history.query` filter, and the limit semantics.
#[test]
fn history_query_filters_and_limit() {
    let temp = TempDir::new("query");
    let oplog = Oplog::open(temp.path()).expect("open");
    oplog
        .append_at(entry("env.up", "dev", "ok"), at("2026-12-01T00:00:00.000Z"))
        .unwrap();
    oplog
        .append_at(
            entry("env.exec", "dev", "ok"),
            at("2026-12-01T01:00:00.000Z"),
        )
        .unwrap();
    oplog
        .append_at(
            entry("env.exec", "other", "SYSEMBLE_INVALID_ARGUMENT"),
            at("2026-12-01T02:00:00.000Z"),
        )
        .unwrap();

    let all = oplog.query(&QueryFilters::default()).expect("query all");
    assert_eq!(all.matched, 3);
    assert_eq!(all.records.len(), 3);
    assert!(all.records.windows(2).all(|pair| pair[0].seq < pair[1].seq));

    let dev = oplog
        .query(&QueryFilters {
            env: Some("dev".to_string()),
            ..QueryFilters::default()
        })
        .expect("query env");
    assert_eq!(dev.matched, 2);
    assert!(dev.records.iter().all(|record| record.target == "dev"));

    let exec = oplog
        .query(&QueryFilters {
            method: Some("env.exec".to_string()),
            ..QueryFilters::default()
        })
        .expect("query method");
    assert_eq!(exec.matched, 2);

    let since = oplog
        .query(&QueryFilters {
            since_ms: Some(parse_timestamp("2026-12-01T01:30:00Z").unwrap()),
            ..QueryFilters::default()
        })
        .expect("query since");
    assert_eq!(since.matched, 1);
    assert_eq!(since.records[0].target, "other");

    let limited = oplog
        .query(&QueryFilters {
            limit: 2,
            ..QueryFilters::default()
        })
        .expect("query limit");
    assert_eq!(limited.matched, 3);
    assert_eq!(limited.records.len(), 2);
    assert_eq!(limited.records[0].target, "dev");
    assert_eq!(limited.records[1].target, "other");

    let combined = oplog
        .query(&QueryFilters {
            env: Some("dev".to_string()),
            method: Some("env.exec".to_string()),
            limit: 1,
            ..QueryFilters::default()
        })
        .expect("query combined");
    assert_eq!(combined.matched, 1);
    assert_eq!(combined.records.len(), 1);
}

#[test]
fn history_query_until_result_and_month_skipping() {
    let temp = TempDir::new("history-range");
    let oplog = Oplog::open(temp.path()).unwrap();
    for (when, target, result) in [
        ("2026-11-30T23:00:00.000Z", "nov", "ok"),
        ("2026-12-01T00:00:00.000Z", "one", "ok"),
        ("2026-12-15T12:00:00.000Z", "two", "SYSEMBLE_INTERNAL"),
        ("2027-01-01T00:00:00.000Z", "jan", "ok"),
    ] {
        oplog
            .append_at(entry("env.exec", target, result), at(when))
            .unwrap();
    }
    let filters = QueryFilters {
        since_ms: Some(parse_timestamp("2026-12-01").unwrap()),
        until_ms: Some(parse_timestamp("2026-12-31").unwrap()),
        ..QueryFilters::default()
    };
    let december = oplog.query(&filters).unwrap();
    assert_eq!(
        december
            .records
            .iter()
            .map(|record| record.target.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );
    let errors = oplog
        .query(&QueryFilters {
            result: Some(false),
            ..QueryFilters::default()
        })
        .unwrap();
    assert_eq!(errors.matched, 1);
    assert_eq!(errors.records[0].target, "two");
    let oks = oplog
        .query(&QueryFilters {
            result: Some(true),
            ..QueryFilters::default()
        })
        .unwrap();
    assert_eq!(oks.matched, 3);

    // The November and January files are outside the range; making them
    // unreadable must not affect the December-only query.
    for month in ["2026-11.jsonl", "2027-01.jsonl"] {
        fs::write(temp.path().join(month), "not an operation record\n").unwrap();
    }
    let december = oplog.query(&filters).unwrap();
    assert_eq!(december.matched, 2);
}

#[test]
fn evidence_registrations_are_updated_by_append_without_a_rescan() {
    let temp = TempDir::new("incremental");
    let oplog = Oplog::open(temp.path()).unwrap();
    assert!(oplog.registered_evidence().unwrap().is_empty());
    for (id, verdict) in [("e1", "pass"), ("e2", "fail")] {
        oplog
            .append(OplogEntry {
                session: "system".to_string(),
                actor: Actor::System,
                method: "evidence.seal".to_string(),
                target: id.to_string(),
                params_sha256: "a".repeat(64),
                summary: format!("verdict={verdict} workspace=dev"),
                result: "ok".to_string(),
                duration_ms: 0,
                job: Some("j1".to_string()),
            })
            .unwrap();
    }
    let registered = oplog.registered_evidence().unwrap();
    assert_eq!(
        registered
            .iter()
            .map(|one| one.id.as_str())
            .collect::<Vec<_>>(),
        ["e1", "e2"]
    );
    assert_eq!(oplog.last_not_pass().unwrap().id, "e2");
}

#[test]
fn unreadable_history_makes_the_derived_snapshot_unknown() {
    let temp = TempDir::new("unknown");
    {
        let oplog = Oplog::open(temp.path()).unwrap();
        oplog.append(entry("env.up", "dev", "ok")).unwrap();
    }
    let file = fs::read_dir(temp.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let valid = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("not json\n{valid}")).unwrap();
    let oplog = Oplog::open(temp.path()).unwrap();
    assert!(oplog.registered_evidence().is_none());
    assert!(oplog.last_not_pass().is_none());
}

/// Performance data for N12. Not part of the normal suite:
/// `M3_7_RECORDS=1000000 M3_7_EVIDENCE=10000 cargo test -p sysemble-runtime --lib m3_7_scale -- --ignored --nocapture`
#[test]
#[ignore]
fn m3_7_scale() {
    use std::io::Write;
    use std::time::Instant;

    let records: u64 = std::env::var("M3_7_RECORDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1_000_000);
    let evidence_count: u64 = std::env::var("M3_7_EVIDENCE")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(10_000);
    let temp = TempDir::new("scale");

    let history_dir = temp.path().join("history");
    fs::create_dir_all(&history_dir).unwrap();
    let months: Vec<String> = (0..36)
        .map(|index| {
            let year = 2024 + index / 12;
            let month = index % 12 + 1;
            format!("{year}-{month:02}")
        })
        .collect();
    let months: Vec<&str> = months.iter().map(String::as_str).collect();
    let mut seq = 0u64;
    for (index, month) in months.iter().enumerate() {
        let file = fs::File::create(history_dir.join(format!("{month}.jsonl"))).unwrap();
        let mut out = std::io::BufWriter::new(file);
        let count = records / months.len() as u64
            + u64::from(index == 0 && !records.is_multiple_of(months.len() as u64));
        for in_month in 0..count {
            seq += 1;
            let day = 1 + in_month % 28;
            let ts = if *month == "2026-12" && in_month + 15 >= count {
                format!("2026-12-{:02}T12:00:00.000Z", day.min(15))
            } else {
                format!("{month}-{day:02}T12:00:00.000Z")
            };
            let record = json!({
                "seq": seq, "ts": ts, "session": "s", "actor": "agent",
                "method": "env.exec", "target": "dev",
                "params_sha256": "0".repeat(64), "summary": "exec: dev",
                "result": "ok", "duration_ms": 1, "job": null,
                "prev": "0".repeat(64), "hash": "0".repeat(64)
            });
            writeln!(out, "{record}").unwrap();
        }
    }
    let start = Instant::now();
    let oplog = Oplog::open(&history_dir).unwrap();
    let open_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let found = oplog
        .query(&QueryFilters {
            since_ms: Some(parse_timestamp("2026-12-17").unwrap()),
            until_ms: Some(parse_timestamp("2026-12-31").unwrap()),
            ..QueryFilters::default()
        })
        .unwrap();
    let query_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let _last = oplog.last_not_pass();
    let last_ms = start.elapsed().as_secs_f64() * 1000.0;

    let evidence_dir = temp.path().join("evidence-home");
    let evidence_log = evidence_dir.join("oplog");
    fs::create_dir_all(&evidence_log).unwrap();
    {
        let file = fs::File::create(evidence_log.join("2026-12.jsonl")).unwrap();
        let mut out = std::io::BufWriter::new(file);
        for number in 1..=evidence_count {
            let record = json!({
                "seq": number, "ts": "2026-12-05T15:34:56.000Z", "session": "system",
                "actor": "system", "method": "evidence.seal", "target": format!("e{number}"),
                "params_sha256": "a".repeat(64), "summary": "verdict=pass workspace=dev",
                "result": "ok", "duration_ms": 0, "job": "j1",
                "prev": "0".repeat(64), "hash": "0".repeat(64)
            });
            writeln!(out, "{record}").unwrap();
        }
    }
    let evidence_oplog = Arc::new(Oplog::open(&evidence_log).unwrap());
    let store = crate::evidence::EvidenceStore::open(evidence_dir.join("evidence")).unwrap();
    let start = Instant::now();
    store.sync_index(&evidence_oplog).unwrap();
    let index_sync_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let listed = store
        .list_filtered(
            &evidence_oplog,
            &sysemble_api::EvidenceListParams {
                workspace: Some("dev".to_string()),
                verdict: None,
                image: None,
                check: None,
                job: None,
                since: None,
                until: None,
                limit: Some(100),
            },
        )
        .unwrap();
    let list_ms = start.elapsed().as_secs_f64() * 1000.0;
    let index = evidence_dir.join("index/evidence.jsonl");
    fs::remove_file(&index).unwrap();
    let reopened = crate::evidence::EvidenceStore::open(evidence_dir.join("evidence")).unwrap();
    let start = Instant::now();
    reopened.sync_index(&evidence_oplog).unwrap();
    let rebuild_ms = start.elapsed().as_secs_f64() * 1000.0;
    let supervisor =
        crate::supervisor::Supervisor::new(crate::supervisor::SupervisorConfig::new(&evidence_dir))
            .unwrap();
    supervisor.attach_oplog(Arc::clone(&evidence_oplog));
    let start = Instant::now();
    let summary = supervisor.summary();
    let summary_ms = start.elapsed().as_secs_f64() * 1000.0;
    assert!(summary.is_well_formed());
    println!(
        "M3-7 records={records} evidence={evidence_count} open={open_ms:.1}ms query={query_ms:.1}ms last_not_pass={last_ms:.1}ms index_sync={index_sync_ms:.1}ms list={list_ms:.1}ms rebuild={rebuild_ms:.1}ms summary={summary_ms:.1}ms records_found={} evidence_listed={}",
        found.records.len(),
        listed.evidence.len()
    );
}

#[test]
fn same_length_external_changes_are_not_answered_from_the_old_snapshot() {
    let temp = TempDir::new("same-length");
    let oplog = Oplog::open(temp.path()).unwrap();
    oplog
        .append(OplogEntry {
            session: "system".to_string(),
            actor: Actor::System,
            method: "evidence.seal".to_string(),
            target: "e1".to_string(),
            params_sha256: "a".repeat(64),
            summary: "verdict=pass workspace=dev".to_string(),
            result: "ok".to_string(),
            duration_ms: 0,
            job: Some("j1".to_string()),
        })
        .unwrap();
    assert_eq!(oplog.registered_evidence().unwrap().len(), 1);
    let file = fs::read_dir(temp.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut bytes = fs::read(&file).unwrap();
    let last_json = bytes.iter().rposition(|byte| *byte != b'\n').unwrap();
    bytes[last_json] = b' ';
    fs::write(&file, &bytes).unwrap();
    let file_handle = fs::File::options().write(true).open(&file).unwrap();
    file_handle
        .set_times(
            fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1_800_000_000)),
        )
        .unwrap();
    assert!(oplog.registered_evidence().is_none());

    let temp = TempDir::new("same-length-inode");
    let oplog = Oplog::open(temp.path()).unwrap();
    oplog
        .append(OplogEntry {
            session: "system".to_string(),
            actor: Actor::System,
            method: "evidence.seal".to_string(),
            target: "e1".to_string(),
            params_sha256: "a".repeat(64),
            summary: "verdict=pass workspace=dev".to_string(),
            result: "ok".to_string(),
            duration_ms: 0,
            job: Some("j1".to_string()),
        })
        .unwrap();
    let file = fs::read_dir(temp.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let replacement = temp.path().join("replacement");
    fs::write(&replacement, fs::read(&file).unwrap()).unwrap();
    fs::rename(&replacement, &file).unwrap();
    assert!(oplog.registered_evidence().is_none());
}

#[test]
fn month_file_names_must_name_a_real_month() {
    assert!(is_month_file("2026-01.jsonl"));
    assert!(is_month_file("2026-12.jsonl"));
    assert!(!is_month_file("2026-00.jsonl"));
    assert!(!is_month_file("2026-13.jsonl"));
    assert!(!is_month_file("2026-99.jsonl"));
    assert!(!is_month_file("notes.jsonl"));
}

#[test]
fn a_guest_is_told_the_time_with_its_fraction() {
    let told = super::epoch_time();
    let (seconds, fraction) = told.split_once('.').unwrap();
    assert_eq!(fraction.len(), 6, "{told}");
    assert!(fraction.bytes().all(|byte| byte.is_ascii_digit()), "{told}");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert!(
        (0..=1).contains(&(now - seconds.parse::<u64>().unwrap())),
        "{told}"
    );
}
