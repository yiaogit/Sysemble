use super::*;
use crate::target::peer::reader::fake::{clean_report, finding};
use sysemble_api::Verdict;
use sysemble_audit::job::{OpenscapJob, JOB_VERSION};
use sysemble_audit::system::SYSTEM_API_VERSION;

fn job() -> Job {
    Job {
        version: JOB_VERSION,
        system: Some(
            serde_json::from_value(json!({
                "apiVersion": SYSTEM_API_VERSION, "name": "Fieldbox", "version": "0.3",
            }))
            .unwrap(),
        ),
        openscap: None,
        exam: true,
        draw: None,
        draft: false,
    }
}

fn look(answer: Result<Vec<(&str, Vec<u8>)>, NoAnswer>) -> Look {
    Look {
        job: job(),
        reader: AuditReader {
            name: "sysemble-reader".to_string(),
            version: "1.0.0".to_string(),
            sha256: "a".repeat(64),
        },
        took: Duration::from_millis(1234),
        console: b"Booting\nKernel panic: \x1b[31mno init\x07\n\n".to_vec(),
        answer: answer.map(|files| {
            files
                .into_iter()
                .map(|(name, bytes)| AnswerFile {
                    name: name.to_string(),
                    bytes,
                })
                .collect()
        }),
    }
}

fn reported(change: impl Fn(&mut Report)) -> Look {
    let mut report = clean_report(&job());
    change(&mut report);
    look(Ok(vec![(
        REPORT_FILE,
        serde_json::to_vec(&report).unwrap(),
    )]))
}

#[test]
fn a_report_is_judged_and_kept_as_it_came() {
    let look = reported(|_| {});
    let judged = look.judge(Severity::Medium, &[]);
    assert_eq!(judged.outcome, Outcome::PASS, "{}", judged.detail);
    let seen = judged.seen.unwrap();
    assert_eq!(look.file(REPORT_FILE), Some(seen.bytes.as_slice()));
    let record = look.record(&seen);
    assert_eq!(record.sha256, sysemble_verify::sha256_hex(&seen.bytes));
    assert_eq!(record.declared.as_deref(), Some("Fieldbox 0.3"));
    assert_eq!((record.root, record.openscap), (Some(2), None));
    assert_eq!(look.limitation(&seen), None);

    let failing = reported(|report| finding(report, "one-root-account", &[("toor", None)]));
    let judged = failing.judge(Severity::Medium, &[]);
    assert_eq!(judged.outcome.verdict, Verdict::Fail);
    assert_eq!(failing.record(&judged.seen.unwrap()).counts.fail, 1);
}

#[test]
fn no_report_is_no_conclusion_and_says_why() {
    let broken = "the reader machine ended with no answer: nothing was written there";
    for (look, words) in [
        (
            look(Err(NoAnswer::Broken(broken.to_string()))),
            "nothing was written there; the last it printed: Kernel panic:  [31mno init",
        ),
        (
            look(Ok(vec![(
                ERROR_FILE,
                br#"{"error":"no partition\u001b[2J holds a root file system"}"#.to_vec(),
            )])),
            "the disk was not read: no partition [2J holds a root file system",
        ),
        (
            look(Ok(vec![(ERROR_FILE, b"{}".to_vec())])),
            "does not say why",
        ),
        (look(Ok(vec![])), "without a report"),
        (
            look(Ok(vec![(REPORT_FILE, b"{\"version\":1}".to_vec())])),
            "is not a report",
        ),
        (
            reported(|report| report.version = 2),
            "a report of version 2",
        ),
        (
            look(Ok(vec![(REPORT_FILE, vec![b' '; REPORT_MAX + 1])])),
            "bytes, and none has more than",
        ),
    ] {
        let judged = look.judge(Severity::Low, &[]);
        assert_eq!(judged.outcome, Outcome::inconclusive(Reason::NotRead));
        assert!(judged.detail.contains(words), "{words}: {}", judged.detail);
        assert!(judged.seen.is_none());
        assert!(!judged.detail.chars().any(char::is_control));
    }
    let judged = look(Err(NoAnswer::Cancelled)).judge(Severity::Low, &[]);
    assert_eq!(judged.outcome, Outcome::inconclusive(Reason::Cancelled));
}

#[test]
fn what_goes_into_the_evidence_beside_the_report() {
    let names =
        |look: &Look| -> Vec<String> { look.files().into_iter().map(|(name, _)| name).collect() };
    let whole = look(Ok(vec![
        (REPORT_FILE, b"{}".to_vec()),
        (SCAP_ARF_FILE, b"arf".to_vec()),
        (SCAP_RESULTS_FILE, b"lines".to_vec()),
        ("surprise.sh", b"exit".to_vec()),
    ]));
    assert_eq!(
        names(&whole),
        [
            "system.json",
            SCAP_ARF_FILE,
            SCAP_RESULTS_FILE,
            "console.log",
            "reader.json"
        ]
    );
    let files = whole.files();
    let system: Value = serde_json::from_slice(&files[0].1).unwrap();
    assert_eq!(system["name"], "Fieldbox");
    let reader: Value = serde_json::from_slice(&files[4].1).unwrap();
    assert_eq!(reader["image"]["version"], "1.0.0");
    assert_eq!(reader["took_ms"], 1234);
    assert_eq!(reader["broken"], Value::Null);

    let mut broken = look(Err(NoAnswer::Broken("the reader machine died".to_string())));
    broken.job.system = None;
    assert_eq!(names(&broken), ["console.log", "reader.json"]);
    let reader: Value = serde_json::from_slice(&broken.files()[1].1).unwrap();
    assert_eq!(reader["broken"], "the reader machine died");
    let unread = look(Ok(vec![(ERROR_FILE, b"{\"error\":\"x\"}".to_vec())]));
    assert!(names(&unread).contains(&ERROR_FILE.to_string()));
}

#[test]
fn openscap_that_was_asked_for_and_is_not_there_is_said() {
    let mut look = reported(|_| {});
    look.job.openscap = Some(OpenscapJob::default());
    let seen = look.judge(Severity::Medium, &[]).seen.unwrap();
    assert!(look.limitation(&seen).unwrap().contains("OpenSCAP"));
}

#[test]
fn a_draft_is_taken_only_when_it_is_a_declaration() {
    let good = json!({"apiVersion": SYSTEM_API_VERSION, "name": "Fieldbox", "ports": [23]});
    let with = |draft: Value| look(Ok(vec![(DRAFT_FILE, draft.to_string().into_bytes())])).draft();
    assert_eq!(with(good.clone()).unwrap().name, "Fieldbox");
    let mut wrong = good;
    wrong["ports"] = json!([0]);
    assert_eq!(with(wrong), None);
    assert_eq!(with(json!({"name": "x"})), None);
    assert_eq!(look(Ok(vec![])).draft(), None);
}

#[test]
fn a_line_is_one_line() {
    assert_eq!(plain_line(" a\n\tb\u{1b}[0m ", 40), "a  b [0m");
    assert_eq!(plain_line("abcdef", 4), "abc…");
}
