//! The executor on a scripted bench. These are the first tests, written to
//! show the shape; the cell-by-cell tests of the contract's tables follow
//! the same pattern.

use std::cell::Cell;
use std::rc::Rc;

use serde_json::json;
use sysemble_api::{
    About, CheckDefinition, ErrorCode, Protection, Reason, Stage, TextSource, Verdict,
    CHECK_API_VERSION,
};

use super::fake::{error, ran, stage, FakeBench, FakeClock, Reply};
use super::*;

fn definition(steps: serde_json::Value) -> CheckDefinition {
    serde_json::from_value(json!({
        "apiVersion": CHECK_API_VERSION,
        "target": "target.yaml",
        "steps": steps,
    }))
    .unwrap()
}

/// Run `definition` once on `bench`; `cancel_after` cancels once that many
/// progress lines have been written.
fn run(bench: &FakeBench, definition: &CheckDefinition) -> RunRecord {
    let clock = FakeClock::new();
    let executor = Executor {
        bench,
        clock: &clock,
        cancelled: &|| false,
        progress: &|_| {},
    };
    executor.run_once(definition, 1).0
}

fn verdicts(record: &RunRecord) -> Vec<(Verdict, Option<Reason>)> {
    record
        .steps
        .iter()
        .map(|step| (step.verdict, step.reason))
        .collect()
}

const PASS: (Verdict, Option<Reason>) = (Verdict::Pass, None);
const FAIL: (Verdict, Option<Reason>) = (Verdict::Fail, None);

fn inconclusive(reason: Reason) -> (Verdict, Option<Reason>) {
    (Verdict::Inconclusive, Some(reason))
}

#[test]
fn the_example_of_the_contract_runs_to_a_pass() {
    let bench = FakeBench::new();
    bench.on("exec", Reply::Ran(ran(0, "running\n")));
    bench.on("exec", Reply::Ran(ran(0, "1.0\n")));
    let definition = definition(json!([
        {"boot": {}},
        {"wait": {"stage": "login"}},
        {"assert": {"exec": "systemctl is-system-running", "expect_exit": 0}},
        {"fault": {"power_cut": {"when_serial": "Applying update", "timeout": 120}}},
        {"boot": {}},
        {"wait": {"stage": "login"}},
        {"assert": {"exec": "cat /etc/version", "expect_stdout": "1.0"}},
    ]));
    let record = run(&bench, &definition);
    assert_eq!(record.verdict, Verdict::Pass, "{record:#?}");
    assert_eq!(record.reason, None);
    assert_eq!(verdicts(&record), vec![PASS; 7]);
    // Every execution starts by clearing the bench; the first boot creates
    // the target, the one after the power cut starts it again.
    let calls = bench.calls();
    assert_eq!(calls[0], "remove");
    assert_eq!(calls.iter().filter(|call| *call == "start_new").count(), 1);
    assert_eq!(
        calls.iter().filter(|call| *call == "start_again").count(),
        1
    );
    assert_eq!(calls.iter().filter(|call| *call == "cut_power").count(), 1);
    assert!(calls.contains(&"wait(serial \"Applying update\", 120)".to_string()));
    assert_eq!(record.steps[2].exit_code, Some(0));
    assert_eq!(record.steps[1].source, Some(TextSource::Serial));
    assert!(bench.running());
}

#[test]
fn nothing_runs_after_the_first_fail() {
    let bench = FakeBench::new();
    bench.on("exec", Reply::Ran(ran(3, "")));
    let definition = definition(json!([
        {"boot": {}},
        {"assert": {"exec": "false"}},
        {"wait": {"stage": "login"}},
        {"assert": {"serial": "never looked for"}},
    ]));
    let record = run(&bench, &definition);
    assert_eq!(record.verdict, Verdict::Fail);
    assert_eq!(
        verdicts(&record),
        vec![
            PASS,
            FAIL,
            inconclusive(Reason::NotRun),
            inconclusive(Reason::NotRun)
        ]
    );
    assert_eq!(
        record.steps[1].detail.as_deref(),
        Some("exit 3, expected 0")
    );
    assert_eq!(record.steps[1].exit_code, Some(3));
    assert_eq!(record.steps[2].started_at, None);
    assert!(!bench.calls().iter().any(|call| call.starts_with("wait")));
    // The target is left as it ended, for whoever wants to look.
    assert!(bench.present());
}

#[test]
fn without_access_the_run_goes_on_and_is_inconclusive() {
    let bench = FakeBench::new();
    bench.set(|state| state.serial = vec!["Welcome to the system".to_string()]);
    bench.on(
        "exec",
        Reply::Refused(
            error(
                ErrorCode::SysembleInvalidArgument,
                "the definition has no `access`",
            ),
            About::NoAccess,
        ),
    );
    let definition = definition(json!([
        {"boot": {}},
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "Welcome"}},
    ]));
    // `boot` clears the serial log of the boot before in the fake; put the
    // line there once it is running.
    let record = {
        bench.on_with("start_new", Reply::Fine, |state| {
            state.serial = vec!["Welcome to the system".to_string()]
        });
        run(&bench, &definition)
    };
    assert_eq!(
        verdicts(&record),
        vec![PASS, inconclusive(Reason::NoAccess), PASS]
    );
    assert_eq!(record.verdict, Verdict::Inconclusive);
    assert_eq!(record.reason, Some(Reason::NoAccess));
}

#[test]
fn a_target_that_exits_stops_the_run() {
    let bench = FakeBench::new();
    bench.on_with(
        "wait",
        Reply::Error(error(
            ErrorCode::SysembleTargetExited,
            "the target is not running",
        )),
        |state| state.running = false,
    );
    let definition = definition(json!([
        {"boot": {}},
        {"wait": {"stage": "login"}},
        {"assert": {"serial": "x"}},
    ]));
    let record = run(&bench, &definition);
    assert_eq!(
        verdicts(&record),
        vec![
            PASS,
            inconclusive(Reason::TargetExited),
            inconclusive(Reason::NotRun)
        ]
    );
    assert_eq!(record.reason, Some(Reason::TargetExited));
}

#[test]
fn only_synchronising_is_not_a_pass() {
    let bench = FakeBench::new();
    let definition = definition(json!([{"boot": {}}, {"wait": {"stage": "login"}}]));
    let record = run(&bench, &definition);
    assert_eq!(verdicts(&record), vec![PASS, PASS]);
    assert_eq!(record.verdict, Verdict::Inconclusive);
    assert_eq!(record.reason, Some(Reason::NoAssert));
}

#[test]
fn a_stage_seen_only_by_recognition_is_approximate() {
    let bench = FakeBench::new();
    bench.on_with("start_new", Reply::Fine, |state| {
        state.stages = vec![stage(Stage::Login, TextSource::Ocr)]
    });
    let definition = definition(json!([
        {"boot": {}},
        {"assert": {"stage": "kernel"}},
        {"assert": {"stage": "login"}},
    ]));
    let record = run(&bench, &definition);
    assert_eq!(
        verdicts(&record),
        vec![
            PASS,
            inconclusive(Reason::ApproximateOnly),
            inconclusive(Reason::ApproximateOnly)
        ]
    );
    assert_eq!(record.steps[1].source, Some(TextSource::Ocr));

    // The same stages with one exact witness at or after the one asked for.
    let bench = FakeBench::new();
    bench.on_with("start_new", Reply::Fine, |state| {
        state.stages = vec![
            stage(Stage::Kernel, TextSource::Ocr),
            stage(Stage::Login, TextSource::Serial),
        ]
    });
    let record = run(&bench, &definition);
    assert_eq!(verdicts(&record), vec![PASS, PASS, PASS]);
    assert_eq!(record.steps[1].source, Some(TextSource::Serial));
}

#[test]
fn a_power_cut_after_some_seconds_waits_on_the_clock_and_watches_the_target() {
    let bench = FakeBench::new();
    let clock = FakeClock::new();
    let executor = Executor {
        bench: &bench,
        clock: &clock,
        cancelled: &|| false,
        progress: &|_| {},
    };
    let definition = definition(json!([
        {"boot": {}},
        {"fault": {"power_cut": {"after_s": 3600}}},
        {"assert": {"serial": "x"}},
    ]));
    let (record, _) = executor.run_once(&definition, 1);
    assert_eq!(record.steps[1].verdict, Verdict::Pass, "{record:#?}");
    assert_eq!(clock.elapsed().as_secs(), 3600);
    assert_eq!(clock.slept.borrow().len(), 3600);
    assert!(!bench.running());
    assert!(bench.present());
}

#[test]
fn cancelling_between_steps_marks_the_next_one_and_keeps_what_was_done() {
    let bench = FakeBench::new();
    let clock = FakeClock::new();
    let lines = Cell::new(0u32);
    let executor = Executor {
        bench: &bench,
        clock: &clock,
        // Cancelled once two steps have been reported.
        cancelled: &|| lines.get() >= 2,
        progress: &|_| lines.set(lines.get() + 1),
    };
    let definition = definition(json!([
        {"boot": {}},
        {"wait": {"stage": "login"}},
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "x"}},
    ]));
    let result = executor.run_all(&definition, 3, Protection::SelfTest);
    assert_eq!(
        verdicts(&result.runs[0]),
        vec![
            PASS,
            PASS,
            inconclusive(Reason::Cancelled),
            inconclusive(Reason::NotRun)
        ]
    );
    assert_eq!(result.runs[0].reason, Some(Reason::Cancelled));
    // The repetitions that never began.
    for run in &result.runs[1..] {
        assert_eq!(run.verdict, Verdict::Inconclusive);
        assert_eq!(run.reason, Some(Reason::NotRun));
        assert!(run.steps.is_empty());
    }
    assert_eq!(result.verdict, Verdict::Inconclusive);
    assert_eq!(result.reason, Some(Reason::Cancelled));
    assert_eq!(result.tally.inconclusive, 3);
    assert_eq!(result.protection, Protection::SelfTest);
    assert_eq!(result.evidence, None);
    assert_eq!(exit_code_of(result.verdict), 2);
}

/// An executor whose cancel comes while the bench answers one call: the
/// scripted reply raises `flag` as it is given.
fn cancelled_by(flag: &Rc<Cell<bool>>) -> impl FnOnce(&mut super::fake::State) + 'static {
    let flag = Rc::clone(flag);
    move |_| flag.set(true)
}

#[test]
fn a_step_that_failed_while_the_cancel_came_stays_a_fail() {
    let bench = FakeBench::new();
    let cancelled = Rc::new(Cell::new(false));
    // The command was running when the cancel came, ran to its end, and
    // its exit code is not the expected one.
    bench.on_with("exec", Reply::Ran(ran(1, "")), cancelled_by(&cancelled));
    let clock = FakeClock::new();
    let executor = Executor {
        bench: &bench,
        clock: &clock,
        cancelled: &|| cancelled.get(),
        progress: &|_| {},
    };
    let definition = definition(json!([
        {"boot": {}},
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "x"}},
    ]));
    let result = executor.run_all(&definition, 2, Protection::SelfTest);
    assert!(cancelled.get());
    assert_eq!(
        verdicts(&result.runs[0]),
        vec![PASS, FAIL, inconclusive(Reason::NotRun)]
    );
    assert_eq!(result.runs[0].steps[1].exit_code, Some(1));
    assert_eq!(result.runs[0].verdict, Verdict::Fail);
    assert_eq!(result.runs[0].reason, None);
    // The repetition that never began does not turn the fail into anything
    // else (L9, rule 2: a fail that is there is a fail).
    assert!(result.runs[1].steps.is_empty());
    assert_eq!(result.runs[1].reason, Some(Reason::NotRun));
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.reason, None);
    assert_eq!((result.tally.fail, result.tally.inconclusive), (1, 1));
    assert_eq!(exit_code_of(result.verdict), 1);
}

#[test]
fn a_step_that_passed_while_the_cancel_came_stays_a_pass_and_the_next_one_is_cancelled() {
    let bench = FakeBench::new();
    let cancelled = Rc::new(Cell::new(false));
    bench.on_with("exec", Reply::Ran(ran(0, "")), cancelled_by(&cancelled));
    let clock = FakeClock::new();
    let executor = Executor {
        bench: &bench,
        clock: &clock,
        cancelled: &|| cancelled.get(),
        progress: &|_| {},
    };
    let definition = definition(json!([
        {"boot": {}},
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "x"}},
        {"assert": {"serial": "y"}},
    ]));
    let (record, _) = executor.run_once(&definition, 1);
    assert_eq!(
        verdicts(&record),
        vec![
            PASS,
            PASS,
            inconclusive(Reason::Cancelled),
            inconclusive(Reason::NotRun)
        ]
    );
    assert_eq!(record.steps[1].exit_code, Some(0));
    assert_eq!(
        record.steps[2].detail.as_deref(),
        Some("cancelled before this step began")
    );
    // The step that was not begun asked nothing of the bench.
    assert!(!bench
        .calls()
        .iter()
        .any(|call| call.starts_with("serial_has")));
    assert_eq!(record.verdict, Verdict::Inconclusive);
    assert_eq!(record.reason, Some(Reason::Cancelled));
}

#[test]
fn a_step_without_a_conclusion_keeps_its_own_reason_when_the_cancel_came_meanwhile() {
    let bench = FakeBench::new();
    let cancelled = Rc::new(Cell::new(false));
    bench.on_with(
        "exec",
        Reply::Refused(
            error(ErrorCode::SysembleInvalidArgument, "no way in"),
            About::NoAccess,
        ),
        cancelled_by(&cancelled),
    );
    let clock = FakeClock::new();
    let executor = Executor {
        bench: &bench,
        clock: &clock,
        cancelled: &|| cancelled.get(),
        progress: &|_| {},
    };
    let definition = definition(json!([
        {"boot": {}},
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "x"}},
    ]));
    let (record, _) = executor.run_once(&definition, 1);
    assert_eq!(
        verdicts(&record),
        vec![
            PASS,
            inconclusive(Reason::NoAccess),
            inconclusive(Reason::Cancelled)
        ]
    );
    // The first step without a conclusion names the reason of the whole.
    assert_eq!(record.reason, Some(Reason::NoAccess));
}

#[test]
fn a_cancel_during_the_last_step_leaves_that_execution_as_it_ended() {
    let bench = FakeBench::new();
    let cancelled = Rc::new(Cell::new(false));
    bench.on_with("exec", Reply::Ran(ran(0, "")), cancelled_by(&cancelled));
    let clock = FakeClock::new();
    let executor = Executor {
        bench: &bench,
        clock: &clock,
        cancelled: &|| cancelled.get(),
        progress: &|_| {},
    };
    let definition = definition(json!([
        {"boot": {}},
        {"assert": {"exec": "true"}},
    ]));
    let result = executor.run_all(&definition, 2, Protection::SelfTest);
    assert_eq!(verdicts(&result.runs[0]), vec![PASS, PASS]);
    assert_eq!(result.runs[0].verdict, Verdict::Pass);
    // The second execution never began; one pass is not "all passed".
    assert!(result.runs[1].steps.is_empty());
    assert_eq!(result.verdict, Verdict::Inconclusive);
    assert_eq!(result.reason, Some(Reason::NotRun));
    assert_eq!((result.tally.pass, result.tally.inconclusive), (1, 1));

    // With nothing left to do the cancel came too late to change anything.
    let bench = FakeBench::new();
    let cancelled = Rc::new(Cell::new(false));
    bench.on_with("exec", Reply::Ran(ran(0, "")), cancelled_by(&cancelled));
    let executor = Executor {
        bench: &bench,
        clock: &clock,
        cancelled: &|| cancelled.get(),
        progress: &|_| {},
    };
    let result = executor.run_all(&definition, 1, Protection::SelfTest);
    assert!(cancelled.get());
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.reason, None);
    assert!(result
        .runs
        .iter()
        .flat_map(|run| &run.steps)
        .all(|step| step.reason.is_none()));
}

#[test]
fn a_target_that_is_not_running_because_memory_ran_out_is_the_verifiers_memory() {
    let definition = definition(json!([
        {"boot": {}},
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "x"}},
    ]));

    // The target is gone when the command is to run, and the bench says the
    // emulator was killed for lack of memory.
    let bench = FakeBench::new();
    bench.on(
        "exec",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "not running")),
    );
    bench.set_shortage("the emulator was killed for lack of memory");
    let record = run(&bench, &definition);
    assert_eq!(
        verdicts(&record),
        vec![
            PASS,
            inconclusive(Reason::VerifierMemory),
            inconclusive(Reason::NotRun)
        ]
    );
    assert_eq!(record.reason, Some(Reason::VerifierMemory));
    let detail = record.steps[1].detail.as_deref().unwrap();
    assert!(
        detail.starts_with("the emulator was killed for lack of memory ("),
        "{detail}"
    );
    assert!(detail.contains("not running"), "{detail}");
    // Asked once, for the step that found the target gone.
    assert_eq!(bench.asked_about_memory(), 1);

    // It never came up at all.
    for code in [ErrorCode::SysembleTargetExited, ErrorCode::SysembleInternal] {
        let bench = FakeBench::new();
        bench.on("start_new", Reply::Error(error(code, "did not start")));
        bench.set_shortage("the emulator was killed for lack of memory");
        let record = run(&bench, &definition);
        assert_eq!(
            verdicts(&record)[..2],
            [
                inconclusive(Reason::VerifierMemory),
                inconclusive(Reason::NotRun)
            ],
            "{code:?}"
        );
    }

    // Without such a record in the machine, the reasons are the usual ones.
    let bench = FakeBench::new();
    bench.on(
        "exec",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "not running")),
    );
    let record = run(&bench, &definition);
    assert_eq!(verdicts(&record)[1], inconclusive(Reason::TargetExited));
    assert_eq!(bench.asked_about_memory(), 1);

    // A step that came to a result is not asked about, whatever the bench
    // would say: a fail stays a fail, and a tool error that is not a boot's
    // stays the tool's.
    let bench = FakeBench::new();
    bench.on("exec", Reply::Ran(ran(1, "")));
    bench.set_shortage("the emulator was killed for lack of memory");
    let record = run(&bench, &definition);
    assert_eq!(verdicts(&record)[1], FAIL);
    assert_eq!(bench.asked_about_memory(), 0);
    let bench = FakeBench::new();
    bench.on(
        "exec",
        Reply::Error(error(ErrorCode::SysembleInternal, "broken")),
    );
    bench.set_shortage("the emulator was killed for lack of memory");
    let record = run(&bench, &definition);
    assert_eq!(verdicts(&record)[1], inconclusive(Reason::ToolError));
    assert_eq!(bench.asked_about_memory(), 0);
}

#[test]
fn the_bench_is_told_where_the_run_is_and_its_frames_are_written_down() {
    let bench = FakeBench::new();
    // First execution: the command fails. Second: it passes.
    bench.on("exec", Reply::Ran(ran(1, "")));
    bench.on("exec", Reply::Ran(ran(0, "")));
    bench.set_frames(1, 2, vec![1, 2]);
    bench.set_frames(2, 3, vec![4]);
    let clock = FakeClock::new();
    let executor = Executor {
        bench: &bench,
        clock: &clock,
        cancelled: &|| false,
        progress: &|_| {},
    };
    let definition = definition(json!([
        {"boot": {}},
        {"assert": {"exec": "true"}},
        {"assert": {"serial": "x"}},
    ]));
    let result = executor.run_all(&definition, 2, Protection::SelfTest);
    assert_eq!(result.runs[0].verdict, Verdict::Fail);
    // Began and ended around every step that was executed, in order; a step
    // that was not executed is not mentioned; each execution is closed once,
    // after its last step, whether or not it came to an end by itself.
    assert_eq!(
        bench.told(),
        [
            "began 1.1",
            "ended 1.1 pass",
            "began 1.2",
            "ended 1.2 fail",
            "run-ended 1",
            "began 2.1",
            "ended 2.1 pass",
            "began 2.2",
            "ended 2.2 pass",
            "began 2.3",
            "ended 2.3 fail",
            "run-ended 2",
        ]
    );
    // What the bench kept for a step is in that step's record, and nowhere
    // else; it changes no result.
    assert_eq!(result.runs[0].steps[1].frames, [1, 2]);
    assert_eq!(result.runs[1].steps[2].frames, [4]);
    assert!(result.runs[0].steps[0].frames.is_empty());
    assert!(result.runs[0].steps[2].frames.is_empty());
    assert_eq!(result.runs[0].steps[1].verdict, Verdict::Fail);

    // A cancel before a step began: that step is recorded and never begun.
    let bench = FakeBench::new();
    let executor = Executor {
        bench: &bench,
        clock: &clock,
        cancelled: &|| true,
        progress: &|_| {},
    };
    let result = executor.run_all(&definition, 1, Protection::SelfTest);
    assert!(result.runs[0].steps.is_empty());
    assert!(bench.told().is_empty());
}

#[test]
fn every_repetition_starts_from_a_cleared_bench_and_one_fail_fails_the_lot() {
    let bench = FakeBench::new();
    bench.on("exec", Reply::Ran(ran(0, "")));
    bench.on("exec", Reply::Ran(ran(1, "")));
    bench.on("exec", Reply::Ran(ran(0, "")));
    let clock = FakeClock::new();
    let executor = Executor {
        bench: &bench,
        clock: &clock,
        cancelled: &|| false,
        progress: &|_| {},
    };
    let definition = definition(json!([{"boot": {}}, {"assert": {"exec": "probe"}}]));
    let result = executor.run_all(&definition, 3, Protection::SelfTest);
    let each: Vec<Verdict> = result.runs.iter().map(|run| run.verdict).collect();
    assert_eq!(each, [Verdict::Pass, Verdict::Fail, Verdict::Pass]);
    assert_eq!(result.verdict, Verdict::Fail);
    assert_eq!(result.reason, None);
    assert_eq!(
        (
            result.tally.pass,
            result.tally.fail,
            result.tally.inconclusive
        ),
        (2, 1, 0)
    );
    let calls = bench.calls();
    assert_eq!(calls.iter().filter(|call| *call == "remove").count(), 3);
    assert_eq!(calls.iter().filter(|call| *call == "start_new").count(), 3);
    assert_eq!(exit_code_of(result.verdict), 1);
}
