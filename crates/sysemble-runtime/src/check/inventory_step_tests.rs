//! The rules of the `sbom` step, on a scripted bench.

use serde_json::{json, Value};
use sysemble_api::{
    About, CheckDefinition, ErrorCode, Outcome, Protection, Reason, SbomVia, StepKind, Verdict,
};

use super::fake::{error, ran, FakeBench, FakeClock, Reply};
use super::Executor;
use crate::inventory::fake::answers;

const LIST: &str =
    "bash\t5.2-1\tarm64\tinstall ok installed\ntelnetd\t0.17\tarm64\tinstall ok installed\n";
const OS: &str = "ID=debian\nVERSION_ID=12\n";

fn definition(steps: Value) -> CheckDefinition {
    serde_json::from_value(json!({
        "apiVersion": sysemble_api::CHECK_API_VERSION, "target": "target.yaml", "steps": steps,
    }))
    .unwrap()
}

fn run(bench: &FakeBench, steps: Value) -> sysemble_api::CheckResult {
    Executor {
        bench,
        clock: &FakeClock::default(),
        cancelled: &|| false,
        progress: &|_| {},
    }
    .run_all(&definition(steps), 1, Protection::SelfTest)
}

/// A bench whose next answers are those of a system with these packages.
fn answering(os: Option<&str>, lists: &[(&str, &str)]) -> FakeBench {
    let bench = FakeBench::new();
    for (_, stdout) in answers(os, lists) {
        bench.on(
            "exec",
            Reply::Ran(ran(0, &String::from_utf8(stdout).unwrap())),
        );
    }
    bench
}

#[test]
fn it_records_and_fails_only_what_was_expected() {
    for (expect, verdict, words) in [
        (
            Value::Null,
            Verdict::Pass,
            "2 packages (dpkg 2) of debian 12",
        ),
        (
            json!({"absent": ["ftpd"], "present": ["bash"]}),
            Verdict::Pass,
            "2 packages",
        ),
        (
            json!({"absent": ["telnetd"], "present": ["auditd"]}),
            Verdict::Fail,
            "telnetd is installed (0.17); auditd is not installed; 2 packages",
        ),
    ] {
        let bench = answering(Some(OS), &[("dpkg", LIST)]);
        let mut sbom = json!({});
        if !expect.is_null() {
            sbom["expect"] = expect.clone();
        }
        let result = run(&bench, json!([{"boot": {}}, {"sbom": sbom}]));
        let step = &result.runs[0].steps[1];
        assert_eq!(step.kind, StepKind::Sbom);
        assert_eq!(step.verdict, verdict, "{expect}: {step:?}");
        assert!(step.detail.as_ref().unwrap().contains(words), "{step:?}");
        // The record is there whatever came of the expectations. A
        // self-test keeps no file.
        let record = step.sbom.as_ref().unwrap();
        assert_eq!((record.components, record.via), (2, SbomVia::Guest));
        assert_eq!(record.file, None);
        assert!(record.statement.contains("Files copied in by hand"));
        // Only one with an expectation makes a check that shows something.
        let overall = Outcome {
            verdict: result.verdict,
            reason: result.reason,
        };
        if expect.is_null() {
            assert_eq!(overall, Outcome::inconclusive(Reason::NoAssert));
        } else {
            assert_eq!(overall.verdict, verdict);
        }
    }
}

#[test]
fn what_keeps_it_from_being_taken_is_never_a_failure_of_the_system() {
    // Nothing found; and the steps after it are carried out.
    let bench = answering(Some(OS), &[]);
    let result = run(
        &bench,
        json!([{"boot": {}}, {"sbom": {"expect": {"absent": ["telnetd"]}}}, {"assert": {"exec": "true"}}]),
    );
    let steps = &result.runs[0].steps;
    assert_eq!(steps[1].reason, Some(Reason::NoInventory));
    assert_eq!(steps[1].sbom, None);
    assert!(steps[1]
        .detail
        .as_ref()
        .unwrap()
        .starts_with("no inventory: no package manager"));
    assert_eq!(steps[2].verdict, Verdict::Pass);
    assert_eq!(result.verdict, Verdict::Inconclusive);
    assert_eq!(result.reason, Some(Reason::NoInventory));

    for (code, about, reason) in [
        // In an `exec` assertion this one is a `fail`.
        (
            ErrorCode::SysembleTimeout,
            About::Other,
            Reason::NoInventory,
        ),
        (
            ErrorCode::SysembleGuestUnreachable,
            About::Other,
            Reason::NoAccess,
        ),
        (
            ErrorCode::SysembleTargetExited,
            About::Other,
            Reason::TargetExited,
        ),
        (ErrorCode::SysembleInternal, About::Other, Reason::ToolError),
    ] {
        let bench = FakeBench::new();
        bench.on("exec", Reply::Refused(error(code, "the words"), about));
        let result = run(
            &bench,
            json!([{"boot": {}}, {"sbom": {"expect": {"present": ["bash"]}}}]),
        );
        let step = &result.runs[0].steps[1];
        assert_eq!(step.verdict, Verdict::Inconclusive, "{code:?}");
        assert_eq!(step.reason, Some(reason), "{code:?}");
        assert_eq!(step.detail.as_deref(), Some("no inventory: the words"));
    }
}

#[test]
fn a_system_without_a_name_is_said_to_have_none() {
    let bench = answering(None, &[("pacman", "zstd 1.5.6-1\n")]);
    let result = run(&bench, json!([{"boot": {}}, {"sbom": {}}]));
    let record = result.runs[0].steps[1].sbom.as_ref().unwrap();
    assert_eq!(record.os, None);
    assert!(
        result.limitations[0].contains("no os-release"),
        "{result:?}"
    );
}
