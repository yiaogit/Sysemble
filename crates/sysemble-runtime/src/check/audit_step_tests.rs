//! The rules of the `audit` step, on a scripted bench.

use std::time::Duration;

use serde_json::{json, Value};
use sysemble_api::{
    AuditReader, CheckDefinition, CheckResult, ErrorCode, Protection, Reason, StepKind, StepRecord,
    Verdict,
};
use sysemble_audit::job::{AnswerFile, Job, OpenscapJob, JOB_VERSION, REPORT_FILE};
use sysemble_audit::report::Report;

use super::fake::{error, FakeBench, FakeClock, Reply};
use super::Executor;
use crate::audit::Look;
use crate::target::peer::reader::fake::{clean_report, finding};
use crate::target::peer::reader::NoAnswer;

fn run(bench: &FakeBench, repeat: u32, steps: Value) -> CheckResult {
    let definition: CheckDefinition = serde_json::from_value(json!({
        "apiVersion": sysemble_api::CHECK_API_VERSION, "target": "target.yaml", "steps": steps,
    }))
    .unwrap();
    Executor {
        bench,
        clock: &FakeClock::default(),
        cancelled: &|| false,
        progress: &|_| {},
    }
    .run_all(&definition, repeat, Protection::SelfTest)
}

/// A look whose report differs from a clean one by `change`.
fn look(change: impl Fn(&mut Report)) -> Look {
    let job = Job {
        version: JOB_VERSION,
        system: None,
        openscap: None,
        exam: true,
        draw: None,
        draft: false,
    };
    let mut report = clean_report(&job);
    change(&mut report);
    Look {
        answer: Ok(vec![AnswerFile {
            name: REPORT_FILE.to_string(),
            bytes: serde_json::to_vec(&report).unwrap(),
        }]),
        job,
        reader: AuditReader {
            name: "sysemble-reader".to_string(),
            version: "1.0.0".to_string(),
            sha256: "a".repeat(64),
        },
        took: Duration::from_secs(1),
        console: Vec::new(),
    }
}

fn seeing(look: Look) -> FakeBench {
    let bench = FakeBench::new();
    bench.on("look_at_disk", Reply::Looked(Box::new(look)));
    bench
}

fn step(result: &CheckResult, index: usize) -> &StepRecord {
    &result.runs[0].steps[index]
}

#[test]
fn what_is_found_is_judged_by_what_the_step_says() {
    let toor = |report: &mut Report| finding(report, "one-root-account", &[("toor", None)]);
    for (audit, change, verdict) in [
        (json!({}), None, Verdict::Pass),
        (json!({}), Some(()), Verdict::Fail),
        (json!({"fail_on": "critical"}), Some(()), Verdict::Pass),
    ] {
        let bench = seeing(look(|report| {
            if change.is_some() {
                toor(report);
            }
        }));
        let result = run(&bench, 1, json!([{"boot": {}}, {"audit": audit}]));
        let step = step(&result, 1);
        assert_eq!(step.kind, StepKind::Audit);
        assert_eq!(step.params, audit);
        assert_eq!((step.verdict, result.verdict), (verdict, verdict));
        // Recorded whatever came of it; and with no evidence to look in, the
        // report is in the result.
        let record = step.audit.as_ref().unwrap();
        assert_eq!(record.file, None);
        assert_eq!(record.report.as_ref().unwrap().disk.root, Some(2));
        assert_eq!(record.counts.fail, u32::from(change.is_some()));
        assert!(record.statement.contains("not what a running system does"));
    }
    // OpenSCAP's rules count only where the step says so.
    let with_openscap = || {
        let mut look = look(|_| {});
        look.job.openscap = Some(OpenscapJob::default());
        let report = clean_report(&look.job);
        look.answer = Ok(vec![AnswerFile {
            name: REPORT_FILE.to_string(),
            bytes: serde_json::to_vec(&report).unwrap(),
        }]);
        look
    };
    for (must_pass, verdict) in [
        (json!([]), Verdict::Pass),
        (json!(["accounts_no_uid_except_zero"]), Verdict::Pass),
        (json!(["package_telnetd_removed"]), Verdict::Fail),
        (json!(["not_there"]), Verdict::Inconclusive),
    ] {
        let bench = seeing(with_openscap());
        let audit = json!({"audit": {"openscap": {"must_pass": must_pass}}});
        let result = run(&bench, 1, json!([{"boot": {}}, audit]));
        assert_eq!(result.verdict, verdict, "{must_pass}");
    }
}

#[test]
fn it_needs_no_machine_that_runs() {
    let bench = seeing(look(|_| {}));
    let result = run(&bench, 1, json!([{"audit": {}}]));
    assert_eq!(result.verdict, Verdict::Pass);
    assert!(!bench.present(), "nothing was started for it");
    let bench = seeing(look(|_| {}));
    let result = run(&bench, 1, json!([{"audit": {}}, {"boot": {}}]));
    assert_eq!(result.verdict, Verdict::Pass);
    assert!(bench.running());
}

#[test]
fn where_evidence_is_kept_the_report_is_a_file_of_it() {
    let bench = seeing(look(|_| {}));
    bench.on("keep_look", Reply::Kept("audit.json".to_string()));
    let result = run(&bench, 1, json!([{"boot": {}}, {"audit": {}}]));
    let record = step(&result, 1).audit.as_ref().unwrap();
    assert_eq!(record.file.as_deref(), Some("audit.json"));
    assert_eq!(record.report, None);
    assert_eq!(record.sha256.len(), 64);
}

#[test]
fn what_keeps_a_disk_from_being_read_is_never_a_failure_of_the_system() {
    let broken = |why: &str| {
        let mut look = look(|_| {});
        look.answer = Err(NoAnswer::Broken(why.to_string()));
        Reply::Looked(Box::new(look))
    };
    for (reply, words) in [
        (
            broken("the reader machine did not start: no"),
            "did not start: no",
        ),
        (
            Reply::Error(error(ErrorCode::SysembleNotFound, "the image is gone")),
            "the image is gone",
        ),
    ] {
        let bench = FakeBench::new();
        bench.on("look_at_disk", reply);
        let result = run(
            &bench,
            1,
            json!([{"boot": {}}, {"audit": {}}, {"assert": {"exec": "true"}}]),
        );
        let looked = step(&result, 1);
        assert_eq!(looked.verdict, Verdict::Inconclusive);
        assert_eq!(looked.reason, Some(Reason::NotRead));
        assert!(looked.detail.as_ref().unwrap().contains(words));
        assert_eq!(looked.audit, None);
        // It does not stop the check.
        assert_eq!(step(&result, 2).verdict, Verdict::Pass);
        assert_eq!(result.reason, Some(Reason::NotRead));
    }
    // What the reader was and printed is kept without a report too.
    let bench = FakeBench::new();
    bench.on("look_at_disk", broken("the reader machine died"));
    run(&bench, 1, json!([{"audit": {}}]));
    assert!(bench
        .calls()
        .contains(&"keep_look(report: false)".to_string()));
    // A report that cannot be kept is not said to be there.
    let bench = seeing(look(|_| {}));
    bench.on(
        "keep_look",
        Reply::Error(error(ErrorCode::SysembleInternal, "the disk is full")),
    );
    let result = run(&bench, 1, json!([{"audit": {}}]));
    assert_eq!(step(&result, 0).reason, Some(Reason::NotRead));
    assert_eq!(step(&result, 0).audit, None);
}

#[test]
fn a_cancelled_look_ends_the_run() {
    let mut stopped = look(|_| {});
    stopped.answer = Err(NoAnswer::Cancelled);
    for reply in [
        Reply::Looked(Box::new(stopped)),
        Reply::Error(error(ErrorCode::SysembleCancelled, "cancelled")),
    ] {
        let bench = FakeBench::new();
        bench.on("look_at_disk", reply);
        let result = run(&bench, 1, json!([{"audit": {}}, {"boot": {}}]));
        assert_eq!(step(&result, 0).reason, Some(Reason::Cancelled));
        assert_eq!(step(&result, 1).reason, Some(Reason::NotRun));
    }
}

#[test]
fn of_many_executions_the_first_carries_the_report() {
    let bench = FakeBench::new();
    for _ in 0..3 {
        bench.on("look_at_disk", Reply::Looked(Box::new(look(|_| {}))));
    }
    let result = run(&bench, 3, json!([{"audit": {}}]));
    let reports: Vec<bool> = result
        .runs
        .iter()
        .map(|run| run.steps[0].audit.as_ref().unwrap().report.is_some())
        .collect();
    assert_eq!(reports, [true, false, false]);
    assert_eq!(result.verdict, Verdict::Pass);
}

#[test]
fn openscap_that_did_not_run_is_noted() {
    let mut without = look(|_| {});
    without.job.openscap = Some(OpenscapJob::default());
    let result = run(
        &seeing(without),
        1,
        json!([{"boot": {}}, {"audit": {"openscap": {}}}]),
    );
    assert_eq!(result.verdict, Verdict::Pass);
    assert!(
        result.limitations[0].starts_with("run 1 step 2: OpenSCAP was asked for"),
        "{:?}",
        result.limitations
    );
}
