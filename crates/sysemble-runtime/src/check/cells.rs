//! The contract's step-result table, cell by cell: what one definition does
//! on a scripted bench, one test per row of L9 and design 0013 §2.3.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{json, Value};
use sysemble_api::{
    About, CheckDefinition, CheckResult, DisplayMode, ErrorCode, Protection, Reason, RunRecord,
    Stage, TextSource, Verdict, CHECK_API_VERSION,
};

use super::fake::{error, hit, ran, stage, FakeBench, FakeClock, Reply};
use super::*;
use crate::target::wait::Sight;

const PASS: (Verdict, Option<Reason>) = (Verdict::Pass, None);
const FAIL: (Verdict, Option<Reason>) = (Verdict::Fail, None);

fn inconclusive(reason: Reason) -> (Verdict, Option<Reason>) {
    (Verdict::Inconclusive, Some(reason))
}

fn definition(steps: Value) -> CheckDefinition {
    serde_json::from_value(json!({
        "apiVersion": CHECK_API_VERSION,
        "target": "target.yaml",
        "steps": steps,
    }))
    .unwrap()
}

fn one(step: Value) -> CheckDefinition {
    definition(json!([step]))
}

fn run_once(bench: &FakeBench, definition: &CheckDefinition) -> RunRecord {
    let clock = FakeClock::new();
    let executor = Executor {
        bench,
        clock: &clock,
        cancelled: &|| false,
        progress: &|_| {},
    };
    executor.run_once(definition, 1).0
}

fn run_once_notes(bench: &FakeBench, definition: &CheckDefinition) -> (RunRecord, Vec<String>) {
    let clock = FakeClock::new();
    let executor = Executor {
        bench,
        clock: &clock,
        cancelled: &|| false,
        progress: &|_| {},
    };
    executor.run_once(definition, 1)
}

fn run_with(
    bench: &FakeBench,
    definition: &CheckDefinition,
    clock: &FakeClock,
    cancelled: &dyn Fn() -> bool,
    progress: &dyn Fn(&str),
) -> RunRecord {
    let executor = Executor {
        bench,
        clock,
        cancelled,
        progress,
    };
    executor.run_once(definition, 1).0
}

fn run_all(bench: &FakeBench, definition: &CheckDefinition, repeat: u32) -> CheckResult {
    let clock = FakeClock::new();
    let executor = Executor {
        bench,
        clock: &clock,
        cancelled: &|| false,
        progress: &|_| {},
    };
    executor.run_all(definition, repeat, Protection::SelfTest)
}

fn verdicts(record: &RunRecord) -> Vec<(Verdict, Option<Reason>)> {
    record
        .steps
        .iter()
        .map(|step| (step.verdict, step.reason))
        .collect()
}

fn step(record: &RunRecord, index: usize) -> (Verdict, Option<Reason>) {
    let item = &record.steps[index];
    (item.verdict, item.reason)
}

fn calls(bench: &FakeBench) -> Vec<String> {
    bench.calls()
}

fn called(bench: &FakeBench, prefix: &str) -> bool {
    calls(bench).iter().any(|call| call.starts_with(prefix))
}

fn refused(code: ErrorCode, about: About) -> Reply {
    Reply::Refused(error(code, "scripted refusal"), about)
}

fn ran_with(exit_code: i32, stdout: &str) -> Reply {
    Reply::Ran(ran(exit_code, stdout))
}

fn ran_dropped(exit_code: i32, stdout: &str, dropped: u64) -> Reply {
    let mut result = ran(exit_code, stdout);
    result.stdout_dropped_bytes = dropped;
    Reply::Ran(result)
}

fn set_running(running: bool) -> impl FnOnce(&mut super::fake::State) + 'static {
    move |state| {
        state.present = true;
        state.running = running;
    }
}

// ---------------------------------------------------------------------------
// boot
// ---------------------------------------------------------------------------

#[test]
fn boot_without_a_target_starts_a_new_one() {
    let bench = FakeBench::new();
    let record = run_once(&bench, &one(json!({"boot": {}})));
    assert_eq!(step(&record, 0), PASS);
    assert!(called(&bench, "start_new"));
    assert!(!called(&bench, "start_again"));
}

#[test]
fn boot_with_a_stopped_target_starts_it_again() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(false));
    let record = run_once(&bench, &one(json!({"boot": {}})));
    assert_eq!(step(&record, 0), PASS);
    assert!(called(&bench, "start_again"));
    assert!(!called(&bench, "start_new"));
}

#[test]
fn boot_with_a_running_target_does_not_start_it() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(true));
    let record = run_once(&bench, &one(json!({"boot": {}})));
    assert_eq!(step(&record, 0), PASS);
    assert!(!called(&bench, "start_new"));
    assert!(!called(&bench, "start_again"));
}

#[test]
fn boot_start_new_target_exited_is_target_exited() {
    let bench = FakeBench::new();
    bench.on(
        "start_new",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "gone")),
    );
    let record = run_once(&bench, &one(json!({"boot": {}})));
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
}

#[test]
fn boot_start_new_other_error_is_tool_error() {
    let bench = FakeBench::new();
    bench.on(
        "start_new",
        Reply::Error(error(ErrorCode::SysembleInternal, "broken")),
    );
    let record = run_once(&bench, &one(json!({"boot": {}})));
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

#[test]
fn boot_status_error_is_tool_error() {
    let bench = FakeBench::new();
    bench.on(
        "status",
        Reply::Error(error(ErrorCode::SysembleInternal, "broken")),
    );
    let record = run_once(&bench, &one(json!({"boot": {}})));
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

// ---------------------------------------------------------------------------
// wait
// ---------------------------------------------------------------------------

#[test]
fn wait_on_serial_passes_with_the_serial_source() {
    let bench = FakeBench::new();
    bench.on(
        "wait",
        Reply::Hit(hit(TextSource::Serial, Some("ok"), None)),
    );
    let record = run_once(&bench, &one(json!({"wait": {"serial": "ok"}})));
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(record.steps[0].source, Some(TextSource::Serial));
}

#[test]
fn wait_on_text_passes_with_the_textbuf_source() {
    let bench = FakeBench::new();
    bench.on(
        "wait",
        Reply::Hit(hit(TextSource::Textbuf, Some("ok"), None)),
    );
    let record = run_once(&bench, &one(json!({"wait": {"text": "ok"}})));
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(record.steps[0].source, Some(TextSource::Textbuf));
}

#[test]
fn wait_on_stage_passes_with_the_serial_source() {
    let bench = FakeBench::new();
    bench.on(
        "wait",
        Reply::Hit(hit(TextSource::Serial, None, Some(Stage::Login))),
    );
    let record = run_once(&bench, &one(json!({"wait": {"stage": "login"}})));
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(record.steps[0].source, Some(TextSource::Serial));
}

#[test]
fn a_wait_satisfied_by_recognition_passes_and_notes_a_limitation() {
    let bench = FakeBench::new();
    bench.on("wait", Reply::Hit(hit(TextSource::Ocr, Some("ok"), None)));
    let definition = one(json!({"wait": {"text": "ok"}}));
    let (record, limitations) = run_once_notes(&bench, &definition);
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(record.steps[0].source, Some(TextSource::Ocr));
    assert_eq!(limitations.len(), 1);
    assert!(
        limitations[0].starts_with("run 1 step 1:"),
        "{limitations:?}"
    );
}

#[test]
fn wait_timeout_is_a_fail() {
    let bench = FakeBench::new();
    bench.on(
        "wait",
        Reply::Error(error(ErrorCode::SysembleTimeout, "too late")),
    );
    let record = run_once(&bench, &one(json!({"wait": {"serial": "x"}})));
    assert_eq!(step(&record, 0), FAIL);
}

/// A wait in vain, after what was seen of the screen last: the step's result,
/// its source and what it says.
type InVain = ((Verdict, Option<Reason>), Option<TextSource>, String);

fn in_vain(condition: Value, sight: Sight) -> InVain {
    let bench = FakeBench::new();
    bench.set(|state| state.present = true);
    bench.on("wait", Reply::OutOfTime(sight));
    let record = run_once(&bench, &one(json!({ "wait": condition })));
    let said = record.steps[0].detail.clone().unwrap_or_default();
    (step(&record, 0), record.steps[0].source, said)
}

#[test]
fn wait_text_in_vain_on_a_text_screen_is_a_fail() {
    let (outcome, _, said) = in_vain(json!({"text": "ok"}), Sight::Text);
    assert_eq!(outcome, FAIL);
    assert!(
        said.starts_with("waited 9 s and did not see text \"ok\""),
        "{said}"
    );
}

/// Recognition misses characters: not to have read the text does not prove
/// that it was not there. What was read is said.
#[test]
fn wait_text_in_vain_on_a_picture_is_approximate() {
    let read = Sight::Picture(Ok(vec!["Press any".to_string(), "key".to_string()]));
    let (outcome, source, said) = in_vain(json!({"text": "ok"}), read);
    assert_eq!(outcome, inconclusive(Reason::ApproximateOnly));
    assert_eq!(source, Some(TextSource::Ocr));
    assert!(said.starts_with("waited 9 s and did not see"), "{said}");
    assert!(said.contains("Press any | key"), "{said}");
    assert!(said.contains("where things stand"), "{said}");
    let (outcome, _, said) = in_vain(json!({"text": "ok"}), Sight::Picture(Ok(Vec::new())));
    assert_eq!(outcome, inconclusive(Reason::ApproximateOnly));
    assert!(said.contains("read nothing"), "{said}");
}

#[test]
fn wait_text_on_a_picture_that_cannot_be_read_is_approximate_and_says_why() {
    let unread = Sight::Picture(Err("this host has no text recognition".to_string()));
    let (outcome, source, said) = in_vain(json!({"text": "ok"}), unread);
    assert_eq!(outcome, inconclusive(Reason::ApproximateOnly));
    assert_eq!(source, Some(TextSource::Ocr));
    assert!(said.contains("this host has no text recognition"), "{said}");
}

#[test]
fn wait_text_without_a_single_picture_is_a_tool_error() {
    let (outcome, _, said) = in_vain(json!({"text": "ok"}), Sight::Nothing);
    assert_eq!(outcome, inconclusive(Reason::ToolError));
    assert!(said.contains("not one picture"), "{said}");
}

#[test]
fn wait_serial_in_vain_is_a_fail_whatever_the_screen() {
    for sight in [Sight::Nothing, Sight::Text, Sight::Picture(Ok(Vec::new()))] {
        assert_eq!(in_vain(json!({"serial": "ok"}), sight).0, FAIL);
    }
}

/// A stage in vain: whether anything exact spoke in this boot, and what the
/// screen was last.
#[test]
fn wait_stage_in_vain_is_approximate_only_when_nothing_exact_spoke() {
    let picture = || Sight::Picture(Ok(vec!["Press any key".to_string()]));
    let approximate = inconclusive(Reason::ApproximateOnly);
    for (stages, sight, expected) in [
        (vec![], picture(), approximate),
        (
            vec![stage(Stage::Bootloader, TextSource::Ocr)],
            picture(),
            approximate,
        ),
        (vec![], Sight::Text, FAIL),
        (vec![], Sight::Nothing, FAIL),
        (
            vec![stage(Stage::Firmware, TextSource::Serial)],
            picture(),
            FAIL,
        ),
        (
            vec![
                stage(Stage::Firmware, TextSource::Textbuf),
                stage(Stage::Bootloader, TextSource::Ocr),
            ],
            picture(),
            FAIL,
        ),
    ] {
        let bench = FakeBench::new();
        let what = format!("{stages:?} {sight:?}");
        bench.on_with("status", Reply::Fine, status_stages(stages));
        bench.on("wait", Reply::OutOfTime(sight));
        let record = run_once(&bench, &one(json!({"wait": {"stage": "login"}})));
        assert_eq!(step(&record, 0), expected, "{what}");
    }
}

/// Without the synchronisation the steps after it would judge a target that
/// is not where they expect it.
#[test]
fn nothing_runs_after_a_wait_in_vain_whatever_the_reason() {
    for (reply, expected) in [
        (
            Reply::OutOfTime(Sight::Picture(Ok(Vec::new()))),
            inconclusive(Reason::ApproximateOnly),
        ),
        (
            Reply::OutOfTime(Sight::Nothing),
            inconclusive(Reason::ToolError),
        ),
        (
            Reply::Error(error(ErrorCode::SysembleInternal, "broken")),
            inconclusive(Reason::ToolError),
        ),
        (Reply::OutOfTime(Sight::Text), FAIL),
    ] {
        let bench = FakeBench::new();
        bench.on("wait", reply);
        let definition = definition(json!([
            {"boot": {}},
            {"wait": {"text": "ok"}},
            {"assert": {"exec": "true"}},
        ]));
        let record = run_once(&bench, &definition);
        assert_eq!(step(&record, 1), expected);
        assert_eq!(step(&record, 2), inconclusive(Reason::NotRun));
        assert_eq!((record.verdict, record.reason), expected);
    }
}

#[test]
fn wait_target_exited_is_target_exited() {
    let bench = FakeBench::new();
    bench.on(
        "wait",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "gone")),
    );
    let record = run_once(&bench, &one(json!({"wait": {"serial": "x"}})));
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
}

#[test]
fn wait_other_error_is_tool_error() {
    let bench = FakeBench::new();
    bench.on(
        "wait",
        Reply::Error(error(ErrorCode::SysembleInternal, "broken")),
    );
    let record = run_once(&bench, &one(json!({"wait": {"serial": "x"}})));
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

#[test]
fn wait_without_a_timeout_passes_default() {
    let bench = FakeBench::new();
    run_once(&bench, &one(json!({"wait": {"stage": "login"}})));
    assert!(
        calls(&bench)
            .iter()
            .any(|call| call == "wait(stage login, default)"),
        "{:?}",
        calls(&bench)
    );
}

#[test]
fn wait_with_a_timeout_passes_seven_seconds() {
    let bench = FakeBench::new();
    run_once(
        &bench,
        &one(json!({"wait": {"stage": "login", "timeout": 7}})),
    );
    assert!(
        calls(&bench)
            .iter()
            .any(|call| call == "wait(stage login, 7)"),
        "{:?}",
        calls(&bench)
    );
}

// ---------------------------------------------------------------------------
// input
// ---------------------------------------------------------------------------

#[test]
fn input_type_passes() {
    let bench = FakeBench::new();
    let record = run_once(&bench, &one(json!({"input": {"type": "hello"}})));
    assert_eq!(step(&record, 0), PASS);
    assert!(called(&bench, "input(Some(\"hello\"), [], Keyboard)"));
}

#[test]
fn input_one_key_presses_it() {
    let bench = FakeBench::new();
    let record = run_once(&bench, &one(json!({"input": {"key": "enter"}})));
    assert_eq!(step(&record, 0), PASS);
    assert!(called(&bench, "input(None, [\"enter\"], Keyboard)"));
}

#[test]
fn input_a_group_of_keys_presses_all_in_order() {
    let bench = FakeBench::new();
    let record = run_once(&bench, &one(json!({"input": {"key": ["esc", "enter"]}})));
    assert_eq!(step(&record, 0), PASS);
    assert!(called(
        &bench,
        "input(None, [\"esc\", \"enter\"], Keyboard)"
    ));
}

#[test]
fn input_to_serial_uses_the_serial_sink() {
    let bench = FakeBench::new();
    let record = run_once(
        &bench,
        &one(json!({"input": {"type": "hello", "to": "serial"}})),
    );
    assert_eq!(step(&record, 0), PASS);
    assert!(called(&bench, "input(Some(\"hello\"), [], Serial)"));
}

#[test]
fn input_target_exited_is_target_exited() {
    let bench = FakeBench::new();
    bench.on(
        "input",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "gone")),
    );
    let record = run_once(&bench, &one(json!({"input": {"type": "x"}})));
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
}

#[test]
fn input_other_error_is_tool_error() {
    let bench = FakeBench::new();
    bench.on(
        "input",
        Reply::Error(error(ErrorCode::SysembleInternal, "broken")),
    );
    let record = run_once(&bench, &one(json!({"input": {"type": "x"}})));
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

// ---------------------------------------------------------------------------
// copy into the target
// ---------------------------------------------------------------------------

#[test]
fn copy_in_passes() {
    let bench = FakeBench::new();
    let record = run_once(
        &bench,
        &one(json!({"copy": {"to": "/tmp/x", "src": "in.txt"}})),
    );
    assert_eq!(step(&record, 0), PASS);
    assert!(
        called(&bench, "put(in.txt, /tmp/x, 60)"),
        "{:?}",
        calls(&bench)
    );
}

#[test]
fn copy_in_timeout_is_a_fail() {
    let bench = FakeBench::new();
    bench.on(
        "put",
        Reply::Refused(error(ErrorCode::SysembleTimeout, "slow"), About::Other),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"to": "/tmp/x", "src": "in.txt"}})),
    );
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn copy_in_target_file_not_found_is_a_fail() {
    let bench = FakeBench::new();
    bench.on(
        "put",
        refused(ErrorCode::SysembleNotFound, About::TargetFile),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"to": "/tmp/x", "src": "in.txt"}})),
    );
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn copy_in_workspace_file_not_found_is_tool_error() {
    let bench = FakeBench::new();
    bench.on(
        "put",
        refused(ErrorCode::SysembleNotFound, About::WorkspaceFile),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"to": "/tmp/x", "src": "in.txt"}})),
    );
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

#[test]
fn copy_in_no_access_is_no_access() {
    let bench = FakeBench::new();
    bench.on(
        "put",
        refused(ErrorCode::SysembleInvalidArgument, About::NoAccess),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"to": "/tmp/x", "src": "in.txt"}})),
    );
    assert_eq!(step(&record, 0), inconclusive(Reason::NoAccess));
}

#[test]
fn copy_in_guest_unreachable_is_no_access() {
    let bench = FakeBench::new();
    bench.on(
        "put",
        Reply::Error(error(ErrorCode::SysembleGuestUnreachable, "unreachable")),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"to": "/tmp/x", "src": "in.txt"}})),
    );
    assert_eq!(step(&record, 0), inconclusive(Reason::NoAccess));
}

#[test]
fn copy_in_target_exited_is_target_exited() {
    let bench = FakeBench::new();
    bench.on(
        "put",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "gone")),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"to": "/tmp/x", "src": "in.txt"}})),
    );
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
}

#[test]
fn copy_in_defaults_to_sixty_seconds() {
    let bench = FakeBench::new();
    run_once(
        &bench,
        &one(json!({"copy": {"to": "/tmp/x", "src": "in.txt"}})),
    );
    assert!(called(&bench, "put(in.txt, /tmp/x, 60)"));
}

#[test]
fn copy_in_uses_a_given_timeout() {
    let bench = FakeBench::new();
    run_once(
        &bench,
        &one(json!({"copy": {"to": "/tmp/x", "src": "in.txt", "timeout": 7}})),
    );
    assert!(
        called(&bench, "put(in.txt, /tmp/x, 7)"),
        "{:?}",
        calls(&bench)
    );
}

// ---------------------------------------------------------------------------
// copy out of the target
// ---------------------------------------------------------------------------

#[test]
fn copy_out_passes() {
    let bench = FakeBench::new();
    let record = run_once(
        &bench,
        &one(json!({"copy": {"from": "/etc/x", "dst": "out.txt"}})),
    );
    assert_eq!(step(&record, 0), PASS);
    assert!(
        called(&bench, "get(/etc/x, out.txt, 60)"),
        "{:?}",
        calls(&bench)
    );
}

#[test]
fn copy_out_timeout_is_a_fail() {
    let bench = FakeBench::new();
    bench.on(
        "get",
        Reply::Refused(error(ErrorCode::SysembleTimeout, "slow"), About::Other),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"from": "/etc/x", "dst": "out.txt"}})),
    );
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn copy_out_target_file_not_found_is_a_fail() {
    let bench = FakeBench::new();
    bench.on(
        "get",
        refused(ErrorCode::SysembleNotFound, About::TargetFile),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"from": "/etc/x", "dst": "out.txt"}})),
    );
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn copy_out_workspace_file_not_found_is_tool_error() {
    let bench = FakeBench::new();
    bench.on(
        "get",
        refused(ErrorCode::SysembleNotFound, About::WorkspaceFile),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"from": "/etc/x", "dst": "out.txt"}})),
    );
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

#[test]
fn copy_out_file_too_large_is_tool_error() {
    let bench = FakeBench::new();
    bench.on(
        "get",
        refused(ErrorCode::SysembleInvalidArgument, About::FileTooLarge),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"from": "/etc/x", "dst": "out.txt"}})),
    );
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

#[test]
fn copy_out_no_access_is_no_access() {
    let bench = FakeBench::new();
    bench.on(
        "get",
        refused(ErrorCode::SysembleInvalidArgument, About::NoAccess),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"from": "/etc/x", "dst": "out.txt"}})),
    );
    assert_eq!(step(&record, 0), inconclusive(Reason::NoAccess));
}

#[test]
fn copy_out_guest_unreachable_is_no_access() {
    let bench = FakeBench::new();
    bench.on(
        "get",
        Reply::Error(error(ErrorCode::SysembleGuestUnreachable, "unreachable")),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"from": "/etc/x", "dst": "out.txt"}})),
    );
    assert_eq!(step(&record, 0), inconclusive(Reason::NoAccess));
}

#[test]
fn copy_out_target_exited_is_target_exited() {
    let bench = FakeBench::new();
    bench.on(
        "get",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "gone")),
    );
    let record = run_once(
        &bench,
        &one(json!({"copy": {"from": "/etc/x", "dst": "out.txt"}})),
    );
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
}

// ---------------------------------------------------------------------------
// fault: after_s
// ---------------------------------------------------------------------------

fn fault_after(seconds: u64) -> CheckDefinition {
    one(json!({"fault": {"power_cut": {"after_s": seconds}}}))
}

#[test]
fn fault_after_waits_the_whole_interval_and_cuts_power() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(true));
    let clock = FakeClock::new();
    let record = run_with(&bench, &fault_after(3), &clock, &|| false, &|_| {});
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(clock.elapsed().as_secs(), 3);
    assert!(called(&bench, "cut_power"));
    assert!(!bench.running());
    assert!(bench.present());
}

#[test]
fn fault_after_without_running_target_is_target_exited_and_does_not_cut() {
    let bench = FakeBench::new();
    let clock = FakeClock::new();
    let record = run_with(&bench, &fault_after(3), &clock, &|| false, &|_| {});
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
    assert!(!called(&bench, "cut_power"));
}

#[test]
fn fault_after_target_that_exits_while_waiting_is_target_exited_and_does_not_cut() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(true));
    bench.on_with("status", Reply::Fine, |state| state.running = false);
    let clock = FakeClock::new();
    let record = run_with(&bench, &fault_after(10), &clock, &|| false, &|_| {});
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
    assert!(!called(&bench, "cut_power"));
}

#[test]
fn fault_after_cancelled_while_waiting_is_cancelled_and_does_not_cut() {
    let bench = FakeBench::new();
    let flag = Rc::new(Cell::new(false));
    bench.on_with("status", Reply::Fine, set_running(true));
    let flag_for_status = flag.clone();
    bench.on_with("status", Reply::Fine, move |_| flag_for_status.set(true));
    let clock = FakeClock::new();
    let executed = run_with(&bench, &fault_after(10), &clock, &|| flag.get(), &|_| {});
    assert_eq!(step(&executed, 0), inconclusive(Reason::Cancelled));
    assert!(!called(&bench, "cut_power"));
}

#[test]
fn fault_after_cut_power_error_is_tool_error() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(true));
    bench.on(
        "cut_power",
        Reply::Error(error(ErrorCode::SysembleInternal, "broken")),
    );
    let clock = FakeClock::new();
    let record = run_with(&bench, &fault_after(1), &clock, &|| false, &|_| {});
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

#[test]
fn fault_after_success_still_running_is_tool_error() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(true));
    bench.on("status", Reply::Fine);
    bench.on("cut_power", Reply::Fine);
    bench.on_with("status", Reply::Fine, |state| state.running = true);
    let clock = FakeClock::new();
    let record = run_with(&bench, &fault_after(1), &clock, &|| false, &|_| {});
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

// ---------------------------------------------------------------------------
// fault: when_serial
// ---------------------------------------------------------------------------

fn fault_when(timeout: Option<u64>) -> CheckDefinition {
    let mut cut = json!({"when_serial": "go"});
    if let Some(timeout) = timeout {
        cut["timeout"] = json!(timeout);
    }
    one(json!({"fault": {"power_cut": cut}}))
}

#[test]
fn fault_when_serial_passes_and_defaults_the_wait_to_300() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(true));
    let clock = FakeClock::new();
    let record = run_with(&bench, &fault_when(None), &clock, &|| false, &|_| {});
    assert_eq!(step(&record, 0), PASS);
    assert!(
        calls(&bench)
            .iter()
            .any(|call| call == "wait(serial \"go\", 300)"),
        "{:?}",
        calls(&bench)
    );
    assert!(called(&bench, "cut_power"));
}

#[test]
fn fault_when_serial_uses_a_given_timeout() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(true));
    let clock = FakeClock::new();
    run_with(&bench, &fault_when(Some(7)), &clock, &|| false, &|_| {});
    assert!(
        calls(&bench)
            .iter()
            .any(|call| call == "wait(serial \"go\", 7)"),
        "{:?}",
        calls(&bench)
    );
}

#[test]
fn fault_when_serial_timeout_is_a_fail() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(true));
    bench.on(
        "wait",
        Reply::Error(error(ErrorCode::SysembleTimeout, "too late")),
    );
    let clock = FakeClock::new();
    let record = run_with(&bench, &fault_when(None), &clock, &|| false, &|_| {});
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn fault_when_serial_without_running_target_is_target_exited() {
    let bench = FakeBench::new();
    let clock = FakeClock::new();
    let record = run_with(&bench, &fault_when(None), &clock, &|| false, &|_| {});
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
    assert!(!called(&bench, "cut_power"));
}

#[test]
fn fault_when_serial_hit_but_target_stopped_is_target_exited_and_does_not_cut() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(true));
    bench.on_with(
        "wait",
        Reply::Hit(hit(TextSource::Serial, Some("go"), None)),
        |state| state.running = false,
    );
    let clock = FakeClock::new();
    let record = run_with(&bench, &fault_when(None), &clock, &|| false, &|_| {});
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
    assert!(!called(&bench, "cut_power"));
}

#[test]
fn fault_when_serial_not_wanted_is_cancelled() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, set_running(true));
    bench.on("wait", Reply::NotWanted);
    let clock = FakeClock::new();
    let record = run_with(&bench, &fault_when(None), &clock, &|| false, &|_| {});
    assert_eq!(step(&record, 0), inconclusive(Reason::Cancelled));
}

// ---------------------------------------------------------------------------
// assert serial
// ---------------------------------------------------------------------------

fn serial_assert(text: &str) -> CheckDefinition {
    one(json!({"assert": {"serial": text}}))
}

#[test]
fn assert_serial_finds_the_text() {
    let bench = FakeBench::new();
    bench.on_with("serial_has", Reply::Fine, |state| {
        state.serial = vec!["ready for input".to_string()]
    });
    let record = run_once(&bench, &serial_assert("ready"));
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(record.steps[0].source, Some(TextSource::Serial));
}

#[test]
fn assert_serial_missing_text_fails() {
    let bench = FakeBench::new();
    let record = run_once(&bench, &serial_assert("ready"));
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn assert_serial_judges_a_stopped_target() {
    let bench = FakeBench::new();
    bench.on_with("serial_has", Reply::Fine, |state| {
        state.present = true;
        state.running = false;
        state.serial = vec!["ready".to_string()];
    });
    let record = run_once(&bench, &serial_assert("ready"));
    assert_eq!(step(&record, 0), PASS);
}

#[test]
fn assert_serial_missing_text_fails_for_a_stopped_target() {
    let bench = FakeBench::new();
    bench.on_with("serial_has", Reply::Fine, |state| {
        state.present = true;
        state.running = false;
    });
    let record = run_once(&bench, &serial_assert("ready"));
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn assert_serial_error_is_tool_error() {
    let bench = FakeBench::new();
    bench.on(
        "serial_has",
        Reply::Error(error(ErrorCode::SysembleInternal, "broken")),
    );
    let record = run_once(&bench, &serial_assert("ready"));
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

// ---------------------------------------------------------------------------
// assert text
// ---------------------------------------------------------------------------

fn text_assert(text: &str) -> CheckDefinition {
    one(json!({"assert": {"text": text}}))
}

fn screen(mode: DisplayMode, lines: &[&str]) -> impl FnOnce(&mut super::fake::State) + 'static {
    let lines: Vec<String> = lines.iter().map(|line| (*line).to_string()).collect();
    move |state| {
        state.screen_mode = Some(mode);
        state.screen = lines;
    }
}

#[test]
fn assert_text_present_in_text_mode_passes() {
    let bench = FakeBench::new();
    bench.on_with(
        "screen",
        Reply::Fine,
        screen(DisplayMode::Text, &["welcome"]),
    );
    let record = run_once(&bench, &text_assert("wel"));
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(record.steps[0].source, Some(TextSource::Textbuf));
}

#[test]
fn assert_text_absent_in_text_mode_fails() {
    let bench = FakeBench::new();
    let record = run_once(&bench, &text_assert("wel"));
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn assert_text_in_graphics_mode_with_the_text_is_approximate() {
    let bench = FakeBench::new();
    bench.on_with(
        "screen",
        Reply::Fine,
        screen(DisplayMode::Graphics, &["welcome"]),
    );
    let record = run_once(&bench, &text_assert("wel"));
    assert_eq!(step(&record, 0), inconclusive(Reason::ApproximateOnly));
    assert_eq!(record.steps[0].source, Some(TextSource::Ocr));
}

#[test]
fn assert_text_in_graphics_mode_without_the_text_is_approximate() {
    let bench = FakeBench::new();
    bench.on_with("screen", Reply::Fine, screen(DisplayMode::Graphics, &[]));
    let record = run_once(&bench, &text_assert("wel"));
    assert_eq!(step(&record, 0), inconclusive(Reason::ApproximateOnly));
}

#[test]
fn assert_text_target_exited_is_target_exited() {
    let bench = FakeBench::new();
    bench.on(
        "screen",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "gone")),
    );
    let record = run_once(&bench, &text_assert("x"));
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
}

#[test]
fn assert_text_other_error_is_tool_error() {
    let bench = FakeBench::new();
    bench.on(
        "screen",
        Reply::Error(error(ErrorCode::SysembleInternal, "broken")),
    );
    let record = run_once(&bench, &text_assert("x"));
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
}

// ---------------------------------------------------------------------------
// assert stage
// ---------------------------------------------------------------------------

fn stage_assert(stage: Stage) -> CheckDefinition {
    let name = match stage {
        Stage::Firmware => "firmware",
        Stage::Bootloader => "bootloader",
        Stage::Kernel => "kernel",
        Stage::Initrd => "initrd",
        Stage::Init => "init",
        Stage::Login => "login",
    };
    one(json!({"assert": {"stage": name}}))
}

fn status_stages(
    stages: Vec<sysemble_api::StageReached>,
) -> impl FnOnce(&mut super::fake::State) + 'static {
    move |state| {
        state.present = true;
        state.stages = stages;
    }
}

#[test]
fn assert_stage_not_reached_fails() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, status_stages(Vec::new()));
    let record = run_once(&bench, &stage_assert(Stage::Login));
    assert_eq!(step(&record, 0), FAIL);
}

/// The same as for a wait: a picture nobody could read exactly, and nothing
/// exact from anywhere else.
#[test]
fn assert_stage_not_reached_on_a_picture_is_approximate_unless_something_exact_spoke() {
    for (stages, mode, expected) in [
        (
            vec![],
            DisplayMode::Graphics,
            inconclusive(Reason::ApproximateOnly),
        ),
        (
            vec![stage(Stage::Bootloader, TextSource::Ocr)],
            DisplayMode::Graphics,
            inconclusive(Reason::ApproximateOnly),
        ),
        (
            vec![stage(Stage::Bootloader, TextSource::Serial)],
            DisplayMode::Graphics,
            FAIL,
        ),
        (vec![], DisplayMode::Text, FAIL),
        (vec![], DisplayMode::None, FAIL),
    ] {
        let bench = FakeBench::new();
        let what = format!("{stages:?} {mode:?}");
        bench.on_with("status", Reply::Fine, move |state| {
            state.present = true;
            state.stages = stages;
            state.screen_mode = Some(mode);
        });
        let record = run_once(&bench, &stage_assert(Stage::Login));
        assert_eq!(step(&record, 0), expected, "{what}");
    }
}

#[test]
fn assert_stage_reached_with_serial_basis_passes() {
    let bench = FakeBench::new();
    bench.on_with(
        "status",
        Reply::Fine,
        status_stages(vec![stage(Stage::Login, TextSource::Serial)]),
    );
    let record = run_once(&bench, &stage_assert(Stage::Login));
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(record.steps[0].source, Some(TextSource::Serial));
}

#[test]
fn assert_stage_only_a_later_stage_reached_with_textbuf_basis_passes() {
    let bench = FakeBench::new();
    bench.on_with(
        "status",
        Reply::Fine,
        status_stages(vec![stage(Stage::Login, TextSource::Textbuf)]),
    );
    let record = run_once(&bench, &stage_assert(Stage::Kernel));
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(record.steps[0].source, Some(TextSource::Textbuf));
}

#[test]
fn assert_stage_reached_only_by_ocr_is_approximate() {
    let bench = FakeBench::new();
    bench.on_with(
        "status",
        Reply::Fine,
        status_stages(vec![stage(Stage::Login, TextSource::Ocr)]),
    );
    let record = run_once(&bench, &stage_assert(Stage::Kernel));
    assert_eq!(step(&record, 0), inconclusive(Reason::ApproximateOnly));
}

#[test]
fn assert_stage_judges_a_stopped_target() {
    let bench = FakeBench::new();
    bench.on_with("status", Reply::Fine, |state| {
        state.present = true;
        state.running = false;
        state.stages = vec![stage(Stage::Login, TextSource::Serial)];
    });
    let record = run_once(&bench, &stage_assert(Stage::Login));
    assert_eq!(step(&record, 0), PASS);
}

// ---------------------------------------------------------------------------
// assert exec
// ---------------------------------------------------------------------------

fn exec_assert(command: &str, fields: Value) -> CheckDefinition {
    let mut step = json!({"assert": {"exec": command}});
    for (key, value) in fields.as_object().unwrap() {
        step["assert"][key] = value.clone();
    }
    one(step)
}

fn exec_reply(reply: Reply) -> FakeBench {
    let bench = FakeBench::new();
    bench.on("exec", reply);
    bench
}

fn assert_exec_exit(
    definition: &CheckDefinition,
    bench: &FakeBench,
    expected: (Verdict, Option<Reason>),
    exit_code: Option<i32>,
) {
    let record = run_once(bench, definition);
    assert_eq!(step(&record, 0), expected);
    assert_eq!(record.steps[0].exit_code, exit_code);
}

#[test]
fn assert_exec_with_no_expectations_accepts_exit_zero() {
    let bench = exec_reply(ran_with(0, ""));
    let definition = exec_assert("true", json!({}));
    assert_exec_exit(&definition, &bench, PASS, Some(0));
}

#[test]
fn assert_exec_with_no_expectations_fails_on_exit_two() {
    let bench = exec_reply(ran_with(2, ""));
    let definition = exec_assert("false", json!({}));
    assert_exec_exit(&definition, &bench, FAIL, Some(2));
}

#[test]
fn assert_exec_accepts_the_expected_exit_two() {
    let bench = exec_reply(ran_with(2, ""));
    let definition = exec_assert("false", json!({"expect_exit": 2}));
    assert_exec_exit(&definition, &bench, PASS, Some(2));
}

#[test]
fn assert_exec_stdout_equality_accepts_one_trailing_newline() {
    let bench = exec_reply(ran_with(0, "1.0\n"));
    let definition = exec_assert("cat version", json!({"expect_stdout": "1.0"}));
    assert_exec_exit(&definition, &bench, PASS, Some(0));
}

#[test]
fn assert_exec_stdout_equality_rejects_two_trailing_newlines() {
    let bench = exec_reply(ran_with(0, "1.0\n\n"));
    let definition = exec_assert("cat version", json!({"expect_stdout": "1.0"}));
    assert_exec_exit(&definition, &bench, FAIL, Some(0));
}

#[test]
fn assert_exec_stdout_equality_accepts_no_trailing_newline() {
    let bench = exec_reply(ran_with(0, "1.0"));
    let definition = exec_assert("cat version", json!({"expect_stdout": "1.0"}));
    assert_exec_exit(&definition, &bench, PASS, Some(0));
}

#[test]
fn assert_exec_stdout_contains_accepts_a_substring() {
    let bench = exec_reply(ran_with(0, "the value is 1.0\n"));
    let definition = exec_assert("cat version", json!({"expect_stdout_contains": "1.0"}));
    assert_exec_exit(&definition, &bench, PASS, Some(0));
}

#[test]
fn assert_exec_stdout_contains_rejects_an_absent_substring() {
    let bench = exec_reply(ran_with(0, "something else\n"));
    let definition = exec_assert("cat version", json!({"expect_stdout_contains": "1.0"}));
    assert_exec_exit(&definition, &bench, FAIL, Some(0));
}

#[test]
fn assert_exec_timeout_is_a_fail() {
    let bench = exec_reply(Reply::Error(error(ErrorCode::SysembleTimeout, "too slow")));
    let definition = exec_assert("true", json!({}));
    assert_exec_exit(&definition, &bench, FAIL, None);
}

#[test]
fn assert_exec_no_access_is_no_access() {
    let bench = exec_reply(refused(ErrorCode::SysembleInvalidArgument, About::NoAccess));
    let definition = exec_assert("true", json!({}));
    assert_exec_exit(&definition, &bench, inconclusive(Reason::NoAccess), None);
}

#[test]
fn assert_exec_guest_unreachable_is_no_access() {
    let bench = exec_reply(Reply::Error(error(
        ErrorCode::SysembleGuestUnreachable,
        "unreachable",
    )));
    let definition = exec_assert("true", json!({}));
    assert_exec_exit(&definition, &bench, inconclusive(Reason::NoAccess), None);
}

#[test]
fn assert_exec_target_exited_is_target_exited() {
    let bench = exec_reply(Reply::Error(error(ErrorCode::SysembleTargetExited, "gone")));
    let definition = exec_assert("true", json!({}));
    assert_exec_exit(
        &definition,
        &bench,
        inconclusive(Reason::TargetExited),
        None,
    );
}

#[test]
fn assert_exec_truncated_stdout_with_an_output_expectation_is_tool_error() {
    let bench = FakeBench::new();
    bench.on("exec", ran_dropped(0, "cut", 5));
    let definition = exec_assert("cat version", json!({"expect_stdout_contains": "1.0"}));
    assert_exec_exit(
        &definition,
        &bench,
        inconclusive(Reason::ToolError),
        Some(0),
    );
}

#[test]
fn assert_exec_truncated_stdout_with_only_exit_expectation_passes() {
    let bench = FakeBench::new();
    bench.on("exec", ran_dropped(0, "cut", 5));
    let definition = exec_assert("true", json!({"expect_exit": 0}));
    assert_exec_exit(&definition, &bench, PASS, Some(0));
}

#[test]
fn assert_exec_truncated_stdout_with_wrong_exit_still_fails() {
    let bench = FakeBench::new();
    bench.on("exec", ran_dropped(3, "cut", 5));
    let definition = exec_assert("false", json!({"expect_exit": 0}));
    assert_exec_exit(&definition, &bench, FAIL, Some(3));
}

#[test]
fn assert_exec_defaults_to_sixty_seconds() {
    let bench = FakeBench::new();
    let record = run_once(&bench, &exec_assert("true", json!({})));
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(record.steps[0].exit_code, Some(0));
    assert!(called(&bench, "exec(\"true\", 60)"), "{:?}", calls(&bench));
}

#[test]
fn assert_exec_uses_a_given_timeout() {
    let bench = FakeBench::new();
    let record = run_once(&bench, &exec_assert("true", json!({"timeout": 7})));
    assert_eq!(step(&record, 0), PASS);
    assert_eq!(record.steps[0].exit_code, Some(0));
    assert!(called(&bench, "exec(\"true\", 7)"), "{:?}", calls(&bench));
}

// ---------------------------------------------------------------------------
// assert file_sha256
// ---------------------------------------------------------------------------

fn file_assert(digest: &str) -> CheckDefinition {
    one(json!({"assert": {
        "file_sha256": {"path": "/etc/x", "sha256": digest}
    }}))
}

#[test]
fn assert_file_sha256_same_digest_passes() {
    let digest = "a".repeat(64);
    let bench = FakeBench::new();
    bench.on("sha256", Reply::Digest(digest.clone()));
    let record = run_once(&bench, &file_assert(&digest));
    assert_eq!(step(&record, 0), PASS);
    assert!(called(&bench, "sha256(/etc/x, 60)"), "{:?}", calls(&bench));
}

#[test]
fn assert_file_sha256_different_digest_fails() {
    let bench = FakeBench::new();
    bench.on("sha256", Reply::Digest("b".repeat(64)));
    let record = run_once(&bench, &file_assert(&"a".repeat(64)));
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn assert_file_sha256_target_file_not_found_fails() {
    let bench = FakeBench::new();
    bench.on(
        "sha256",
        refused(ErrorCode::SysembleNotFound, About::TargetFile),
    );
    let record = run_once(&bench, &file_assert(&"a".repeat(64)));
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn assert_file_sha256_timeout_fails() {
    let bench = FakeBench::new();
    bench.on(
        "sha256",
        Reply::Error(error(ErrorCode::SysembleTimeout, "slow")),
    );
    let record = run_once(&bench, &file_assert(&"a".repeat(64)));
    assert_eq!(step(&record, 0), FAIL);
}

#[test]
fn assert_file_sha256_no_access_is_no_access() {
    let bench = FakeBench::new();
    bench.on(
        "sha256",
        refused(ErrorCode::SysembleInvalidArgument, About::NoAccess),
    );
    let record = run_once(&bench, &file_assert(&"a".repeat(64)));
    assert_eq!(step(&record, 0), inconclusive(Reason::NoAccess));
}

#[test]
fn assert_file_sha256_guest_unreachable_is_no_access() {
    let bench = FakeBench::new();
    bench.on(
        "sha256",
        Reply::Error(error(ErrorCode::SysembleGuestUnreachable, "unreachable")),
    );
    let record = run_once(&bench, &file_assert(&"a".repeat(64)));
    assert_eq!(step(&record, 0), inconclusive(Reason::NoAccess));
}

#[test]
fn assert_file_sha256_target_exited_is_target_exited() {
    let bench = FakeBench::new();
    bench.on(
        "sha256",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "gone")),
    );
    let record = run_once(&bench, &file_assert(&"a".repeat(64)));
    assert_eq!(step(&record, 0), inconclusive(Reason::TargetExited));
}

// ---------------------------------------------------------------------------
// one execution: stopping and continuing
// ---------------------------------------------------------------------------

#[test]
fn a_fail_stops_the_steps_after_it() {
    let bench = FakeBench::new();
    bench.on("exec", ran_with(1, ""));
    let definition = definition(json!([
        {"assert": {"exec": "false"}},
        {"assert": {"serial": "never"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(verdicts(&record), vec![FAIL, inconclusive(Reason::NotRun)]);
    assert!(!called(&bench, "serial_has"));
    assert!(record.steps[1].started_at.is_none());
    assert!(record.steps[1].finished_at.is_none());
}

#[test]
fn target_exited_stops_the_steps_after_it() {
    let bench = FakeBench::new();
    bench.on(
        "exec",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "gone")),
    );
    let definition = definition(json!([
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "never"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(
        verdicts(&record),
        vec![
            inconclusive(Reason::TargetExited),
            inconclusive(Reason::NotRun)
        ]
    );
    assert!(!called(&bench, "serial_has"));
}

#[test]
fn no_access_continues_with_the_next_step() {
    let bench = FakeBench::new();
    bench.on(
        "exec",
        refused(ErrorCode::SysembleInvalidArgument, About::NoAccess),
    );
    let definition = definition(json!([
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "x"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(record.steps[0].reason, Some(Reason::NoAccess));
    assert_ne!(record.steps[1].reason, Some(Reason::NotRun));
    assert!(called(&bench, "serial_has"));
}

#[test]
fn approximate_only_continues_with_the_next_step() {
    let bench = FakeBench::new();
    bench.on_with("screen", Reply::Fine, screen(DisplayMode::Graphics, &[]));
    let definition = definition(json!([
        {"assert": {"text": "x"}},
        {"assert": {"serial": "x"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(record.steps[0].reason, Some(Reason::ApproximateOnly));
    assert_ne!(record.steps[1].reason, Some(Reason::NotRun));
    assert!(called(&bench, "serial_has"));
}

#[test]
fn tool_error_continues_with_the_next_step() {
    let bench = FakeBench::new();
    bench.on(
        "exec",
        Reply::Error(error(ErrorCode::SysembleInternal, "broken")),
    );
    let definition = definition(json!([
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "x"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(record.steps[0].reason, Some(Reason::ToolError));
    assert_ne!(record.steps[1].reason, Some(Reason::NotRun));
    assert!(called(&bench, "serial_has"));
}

#[test]
fn cancelled_marks_the_current_step_and_the_rest_not_run() {
    let bench = FakeBench::new();
    bench.on_with("serial_has", Reply::Fine, |state| {
        state.serial = vec!["x".to_string()]
    });
    let cancelled = Cell::new(false);
    let executor = Executor {
        bench: &bench,
        clock: &FakeClock::new(),
        cancelled: &|| cancelled.get(),
        progress: &|_| cancelled.set(true),
    };
    let definition = definition(json!([
        {"assert": {"serial": "x"}},
        {"assert": {"serial": "x"}},
        {"assert": {"serial": "x"}}
    ]));
    let record = executor.run_once(&definition, 1).0;
    assert_eq!(
        verdicts(&record),
        vec![
            PASS,
            inconclusive(Reason::Cancelled),
            inconclusive(Reason::NotRun)
        ]
    );
}

#[test]
fn a_remove_error_makes_the_first_step_tool_error_and_the_rest_not_run() {
    let bench = FakeBench::new();
    bench.on(
        "remove",
        Reply::Error(error(ErrorCode::SysembleInternal, "busy")),
    );
    let definition = definition(json!([
        {"boot": {}},
        {"assert": {"serial": "x"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(
        verdicts(&record),
        vec![
            inconclusive(Reason::ToolError),
            inconclusive(Reason::NotRun)
        ]
    );
    assert_eq!(record.verdict, Verdict::Inconclusive);
    assert_eq!(record.reason, Some(Reason::ToolError));
}

#[test]
fn a_definition_with_no_assertion_is_no_assert() {
    let bench = FakeBench::new();
    let definition = definition(json!([
        {"boot": {}},
        {"wait": {"stage": "login"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(verdicts(&record), vec![PASS, PASS]);
    assert_eq!(record.verdict, Verdict::Inconclusive);
    assert_eq!(record.reason, Some(Reason::NoAssert));
}

#[test]
fn the_overall_reason_is_the_first_inconclusive_reason() {
    let bench = FakeBench::new();
    bench.on(
        "exec",
        refused(ErrorCode::SysembleInvalidArgument, About::NoAccess),
    );
    bench.on_with("screen", Reply::Fine, screen(DisplayMode::Graphics, &[]));
    let definition = definition(json!([
        {"assert": {"exec": "true"}},
        {"assert": {"text": "x"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(record.steps[0].reason, Some(Reason::NoAccess));
    assert_eq!(record.steps[1].reason, Some(Reason::ApproximateOnly));
    assert_eq!(record.reason, Some(Reason::NoAccess));
}

#[test]
fn a_step_record_keeps_the_parameters_as_written() {
    let bench = FakeBench::new();
    bench.on_with("serial_has", Reply::Fine, |state| {
        state.serial = vec!["ready".to_string()]
    });
    let definition = definition(json!([
        {"wait": {"stage": "login", "timeout": 7}},
        {"assert": {"serial": "ready"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(verdicts(&record), vec![PASS, PASS]);
    assert_eq!(
        record.steps[0].params,
        json!({"stage": "login", "timeout": 7})
    );
    assert_eq!(record.steps[1].params, json!({"serial": "ready"}));
}

#[test]
fn only_executed_steps_have_start_and_finish_times() {
    let bench = FakeBench::new();
    bench.on("exec", ran_with(1, ""));
    let definition = definition(json!([
        {"assert": {"exec": "false"}},
        {"assert": {"serial": "x"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(verdicts(&record), vec![FAIL, inconclusive(Reason::NotRun)]);
    assert!(record.steps[0].started_at.is_some());
    assert!(record.steps[0].finished_at.is_some());
    assert!(record.steps[1].started_at.is_none());
    assert!(record.steps[1].finished_at.is_none());
}

#[test]
fn detail_is_at_most_500_characters() {
    let bench = FakeBench::new();
    let long = "x".repeat(2000);
    bench.on(
        "serial_has",
        Reply::Error(error(ErrorCode::SysembleInternal, &long)),
    );
    let record = run_once(&bench, &serial_assert("x"));
    assert_eq!(step(&record, 0), inconclusive(Reason::ToolError));
    let detail = record.steps[0].detail.as_deref().unwrap_or("");
    assert!(
        detail.chars().count() <= 500,
        "detail has {} characters: {detail:?}",
        detail.chars().count()
    );
}

#[test]
fn serial_range_comes_from_the_offsets_around_the_step() {
    let bench = FakeBench::new();
    bench.on_with("start_new", Reply::Fine, |state| {
        state.serial_offset = Some(10)
    });
    bench.on_with("wait", Reply::Fine, |state| state.serial_offset = Some(20));
    let definition = definition(json!([
        {"boot": {}},
        {"wait": {"stage": "login"}}
    ]));
    let record = run_once(&bench, &definition);
    assert_eq!(verdicts(&record), vec![PASS, PASS]);
    assert_eq!(record.steps[0].serial_range, None);
    assert_eq!(
        record.steps[1].serial_range,
        Some(sysemble_api::ByteRange { start: 10, end: 20 })
    );
}

#[test]
fn progress_lines_name_the_run_step_kind_and_outcome() {
    let bench = FakeBench::new();
    bench.on(
        "exec",
        refused(ErrorCode::SysembleInvalidArgument, About::NoAccess),
    );
    let lines = RefCell::new(Vec::new());
    let executor = Executor {
        bench: &bench,
        clock: &FakeClock::new(),
        cancelled: &|| false,
        progress: &|line| lines.borrow_mut().push(line.to_string()),
    };
    let definition = definition(json!([
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "x"}}
    ]));
    let record = executor.run_once(&definition, 1).0;
    assert_eq!(
        verdicts(&record),
        vec![inconclusive(Reason::NoAccess), FAIL]
    );
    assert_eq!(
        *lines.borrow(),
        vec![
            "run 1 step 1 assert exec: inconclusive (no_access)".to_string(),
            "run 1 step 2 assert serial: fail".to_string(),
        ]
    );
}

// ---------------------------------------------------------------------------
// repetition
// ---------------------------------------------------------------------------

#[test]
fn repeat_all_pass_is_a_pass_with_no_reason() {
    let bench = FakeBench::new();
    let definition = definition(json!([{"assert": {"exec": "true"}}]));
    let result = run_all(&bench, &definition, 3);
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.reason, None);
    assert_eq!(
        (
            result.tally.pass,
            result.tally.fail,
            result.tally.inconclusive
        ),
        (3, 0, 0)
    );
}

/// Acceptance item 8 of the M2 contract (L13), the half a real machine
/// cannot show: every repetition starts from a new overlay there, so a
/// target cannot fail on one repetition only.
#[test]
fn one_fail_among_five_does_not_stop_the_others_and_fails_the_lot() {
    let bench = FakeBench::new();
    for exit in [0, 0, 1, 0, 0] {
        bench.on("exec", Reply::Ran(ran(exit, "")));
    }
    let definition = definition(json!([{"assert": {"exec": "probe"}}]));
    let result = run_all(&bench, &definition, 5);
    assert_eq!(
        result
            .runs
            .iter()
            .map(|run| (run.run, run.verdict))
            .collect::<Vec<_>>(),
        [
            (1, Verdict::Pass),
            (2, Verdict::Pass),
            (3, Verdict::Fail),
            (4, Verdict::Pass),
            (5, Verdict::Pass),
        ]
    );
    // All five were executed: each has its step, judged.
    assert!(result
        .runs
        .iter()
        .all(|run| run.steps.len() == 1 && run.steps[0].started_at.is_some()));
    assert_eq!(
        (
            result.tally.pass,
            result.tally.fail,
            result.tally.inconclusive
        ),
        (4, 1, 0)
    );
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.reason, None);
}

#[test]
fn repeat_with_inconclusive_but_no_fail_is_inconclusive_with_the_first_reason() {
    let bench = FakeBench::new();
    bench.on(
        "exec",
        refused(ErrorCode::SysembleInvalidArgument, About::NoAccess),
    );
    let definition = definition(json!([{"assert": {"exec": "true"}}]));
    let result = run_all(&bench, &definition, 2);
    assert_eq!(result.verdict, Verdict::Inconclusive);
    assert_eq!(result.reason, Some(Reason::NoAccess));
    assert_eq!(result.runs[0].verdict, Verdict::Inconclusive);
    assert_eq!(result.runs[1].verdict, Verdict::Pass);
}

#[test]
fn every_repetition_starts_by_removing_the_previous_target() {
    let bench = FakeBench::new();
    let definition = definition(json!([{"assert": {"exec": "true"}}]));
    let result = run_all(&bench, &definition, 3);
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.reason, None);
    assert_eq!(
        calls(&bench)
            .iter()
            .filter(|call| *call == "remove")
            .count(),
        3
    );
}

#[test]
fn repeat_limits_carry_the_run_and_step_prefix() {
    let bench = FakeBench::new();
    bench.on("wait", Reply::Hit(hit(TextSource::Ocr, Some("ok"), None)));
    bench.on("wait", Reply::Hit(hit(TextSource::Ocr, Some("ok"), None)));
    let definition = definition(json!([
        {"assert": {"exec": "true"}},
        {"wait": {"text": "ok"}}
    ]));
    let result = run_all(&bench, &definition, 2);
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.reason, None);
    assert_eq!(result.limitations.len(), 2);
    assert!(
        result.limitations[0].starts_with("run 1 step 2:"),
        "{:?}",
        result.limitations
    );
    assert!(
        result.limitations[1].starts_with("run 2 step 2:"),
        "{:?}",
        result.limitations
    );
}
