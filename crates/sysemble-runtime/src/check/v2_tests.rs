//! The executor on a rig of several scripted benches: the steps and
//! assertions `check/v2` adds (contract N9; design 0013 §10).

use std::cell::RefCell;

use serde_json::json;
use sysemble_api::{
    CheckDefinition, ErrorCode, FaultKind, Protection, Reason, StepRecord, Verdict,
    CHECK_API_VERSION_V2,
};

use super::fake::{error, FakeClock, FakeRig, Reply};
use super::*;

fn definition(targets: &[&str], steps: serde_json::Value) -> CheckDefinition {
    let mut named = serde_json::Map::new();
    for name in targets {
        named.insert(name.to_string(), json!(format!("{name}.yaml")));
    }
    serde_json::from_value(json!({
        "apiVersion": CHECK_API_VERSION_V2,
        "networks": {"lan": {"subnet": "10.80.0.0/24"}},
        "targets": named,
        "steps": steps,
    }))
    .unwrap()
}

fn run(rig: &FakeRig, definition: &CheckDefinition) -> (RunRecord, FakeClock) {
    let clock = FakeClock::new();
    let record = RigExecutor {
        rig,
        clock: &clock,
        cancelled: &|| false,
        progress: &|_| {},
    }
    .run_once(definition, 1)
    .0;
    (record, clock)
}

fn outcomes(record: &RunRecord) -> Vec<(Verdict, Option<Reason>)> {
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

fn step(record: &RunRecord, index: usize) -> &StepRecord {
    &record.steps[index - 1]
}

#[test]
fn each_step_acts_on_the_target_it_names_and_says_so() {
    let rig = FakeRig::of(&["server", "client"], 1024);
    let definition = definition(
        &["server", "client"],
        json!([
            {"boot": {"target": "server"}},
            {"boot": {"target": "client"}},
            {"assert": {"port": {"net": "lan", "address": "10.80.0.2", "port": 8080}}},
            {"assert": {"target": "client", "exec": "true"}}
        ]),
    );
    let (record, _) = run(&rig, &definition);
    assert_eq!(outcomes(&record), [PASS, PASS, PASS, PASS]);
    assert_eq!(record.verdict, Verdict::Pass);
    assert_eq!(step(&record, 1).target.as_deref(), Some("server"));
    assert_eq!(step(&record, 2).target.as_deref(), Some("client"));
    // A port assertion is about a network, not a target.
    assert_eq!(step(&record, 3).target, None);
    let Some(sysemble_api::StepProbe::Port(probe)) = &step(&record, 3).probe else {
        panic!("no probe in the record of a port assertion");
    };
    assert_eq!(
        (
            probe.net.as_str(),
            probe.address.as_str(),
            probe.port,
            probe.outcome.as_str()
        ),
        ("lan", "10.80.0.2", 8080, "open")
    );
    assert_eq!(rig.get("server").calls(), ["remove", "status", "start_new"]);
    assert_eq!(
        rig.get("client").calls(),
        ["remove", "status", "start_new", "exec(\"true\", 60)"]
    );
    assert_eq!(
        rig.told(),
        [
            "begin 1",
            "began 1.1 server",
            "began 1.2 client",
            "began 1.3 ",
            "probe lan 10.80.0.2:8080 10",
            "began 1.4 client",
            "run-ended 1"
        ]
    );
}

#[test]
fn one_target_that_exits_stops_every_step_after_it() {
    let rig = FakeRig::of(&["server", "client"], 1024);
    let definition = definition(
        &["server", "client"],
        json!([
            {"boot": {"target": "server"}},
            {"boot": {"target": "client"}},
            {"assert": {"target": "client", "exec": "true"}},
            {"assert": {"target": "server", "exec": "true"}}
        ]),
    );
    rig.get("client").on(
        "exec",
        Reply::Error(error(ErrorCode::SysembleTargetExited, "gone")),
    );
    let (record, _) = run(&rig, &definition);
    assert_eq!(
        outcomes(&record),
        [
            PASS,
            PASS,
            inconclusive(Reason::TargetExited),
            inconclusive(Reason::NotRun)
        ]
    );
}

#[test]
fn links_are_set_cleared_unplugged_and_plugged_on_a_running_target_only() {
    let rig = FakeRig::of(&["a", "b"], 1024);
    let definition = definition(
        &["a", "b"],
        json!([
            {"fault": {"link": {"target": "a", "net": "lan", "delay_ms": 100}}},
            {"boot": {"target": "a"}},
            {"boot": {"target": "b"}},
            {"fault": {"link": {"target": "a", "net": "lan", "delay_ms": 100, "direction": "to"}}},
            {"fault": {"unplug": {"target": "b", "net": "lan"}}},
            {"fault": {"plug": {"target": "b", "net": "lan"}}},
            {"fault": {"link": {"target": "a", "net": "lan", "clear": true}}},
            {"assert": {"target": "a", "exec": "true"}}
        ]),
    );
    // The first step is not checked here: a link before the boot is
    // refused when the definition is read; the executor still says what it
    // finds.
    let (record, _) = run(&rig, &definition);
    assert_eq!(outcomes(&record)[0], inconclusive(Reason::TargetExited));
    // Only the step that was refused counts: every other kind of step
    // stops after `target_exited`.
    assert!(outcomes(&record)[1..]
        .iter()
        .all(|outcome| *outcome == inconclusive(Reason::NotRun)));

    let definition = definition_without_first(&definition);
    let rig = FakeRig::of(&["a", "b"], 1024);
    let (record, _) = run(&rig, &definition);
    assert_eq!(outcomes(&record), [PASS; 7]);
    let kinds: Vec<Option<FaultKind>> = record
        .steps
        .iter()
        .map(|step| step.fault.as_ref().map(|fault| fault.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            None,
            None,
            Some(FaultKind::Link),
            Some(FaultKind::Unplug),
            Some(FaultKind::Plug),
            Some(FaultKind::Link),
            None
        ]
    );
    assert_eq!(
        step(&record, 6).fault.as_ref().unwrap().readback,
        ["unplugged false conditions false"]
    );
    assert!(rig
        .get("b")
        .calls()
        .contains(&"link(lan, Unplug)".to_string()));
}

fn definition_without_first(definition: &CheckDefinition) -> CheckDefinition {
    let mut copy = definition.clone();
    copy.steps.remove(0);
    copy
}

#[test]
fn a_disk_error_is_switched_on_and_off() {
    let rig = FakeRig::of(&["main"], 1024);
    let definition = definition(
        &["main"],
        json!([
            {"boot": {}},
            {"fault": {"disk_error": {"disk": 0}}},
            {"fault": {"disk_error": {"disk": 0, "clear": true}}},
            {"assert": {"exec": "true"}}
        ]),
    );
    let (record, _) = run(&rig, &definition);
    assert_eq!(outcomes(&record), [PASS; 4]);
    let switched: Vec<String> = rig
        .get("main")
        .calls()
        .into_iter()
        .filter(|call| call.starts_with("disk_error"))
        .collect();
    assert_eq!(switched, ["disk_error(0, true)", "disk_error(0, false)"]);
}

#[test]
fn memory_that_arrives_in_time_is_a_pass() {
    let rig = FakeRig::of(&["main"], 2048);
    rig.get("main").set(|state| state.balloon_step = Some(256));
    let definition = definition(
        &["main"],
        json!([
            {"boot": {}},
            {"fault": {"memory": {"mb": 512, "timeout": 30}}},
            {"fault": {"memory": {"clear": true, "timeout": 30}}},
            {"assert": {"exec": "true"}}
        ]),
    );
    let (record, clock) = run(&rig, &definition);
    assert_eq!(outcomes(&record), [PASS; 4]);
    // 2048 → 512 in steps of 256 takes six readings, five seconds apart
    // by one second each.
    assert_eq!(
        step(&record, 2).fault.as_ref().unwrap().readback,
        ["actual_mb 512"]
    );
    assert!(clock.elapsed() >= std::time::Duration::from_secs(5));
    assert_eq!(
        step(&record, 3).fault.as_ref().unwrap().readback,
        ["actual_mb 2048"]
    );
}

#[test]
fn memory_that_does_not_arrive_is_not_applied_released_and_the_run_goes_on() {
    let rig = FakeRig::of(&["main"], 2048);
    // No driver in the target: the balloon never moves.
    rig.get("main").set(|state| state.balloon_step = Some(0));
    let definition = definition(
        &["main"],
        json!([
            {"boot": {}},
            {"fault": {"memory": {"mb": 512, "timeout": 5}}},
            {"assert": {"exec": "true"}}
        ]),
    );
    let (record, clock) = run(&rig, &definition);
    assert_eq!(
        outcomes(&record),
        [PASS, inconclusive(Reason::FaultNotApplied), PASS]
    );
    assert_eq!(record.verdict, Verdict::Inconclusive);
    assert_eq!(record.reason, Some(Reason::FaultNotApplied));
    let fault = step(&record, 2).fault.as_ref().unwrap();
    let released = fault.released.as_ref().expect("released");
    assert_eq!(released.before_mb, Some(2048));
    assert_eq!(released.after_mb, Some(2048));
    assert_eq!(clock.elapsed(), std::time::Duration::from_secs(5));
    // Asked for 512, then let go back to the definition's 2048.
    let calls = rig.get("main").calls();
    assert!(calls.contains(&"balloon(Some(512))".to_string()));
    assert!(calls.contains(&"balloon(Some(2048))".to_string()));
}

#[test]
fn a_clock_is_moved_before_the_first_boot_and_after_a_power_cut() {
    let rig = FakeRig::of(&["main"], 1024);
    let definition = definition(
        &["main"],
        json!([
            {"fault": {"clock": {"to": "1970-01-01T01:00:00Z"}}},
            {"boot": {}},
            {"fault": {"power_cut": {"after_s": 1}}},
            {"fault": {"clock": {"by_s": 60}}},
            {"boot": {}},
            {"assert": {"exec": "true"}}
        ]),
    );
    let (record, _) = run(&rig, &definition);
    assert_eq!(outcomes(&record), [PASS; 6]);
    assert_eq!(
        step(&record, 1).fault.as_ref().unwrap().readback,
        ["clock_offset_ms 3600000"]
    );
    assert_eq!(
        step(&record, 4).fault.as_ref().unwrap().readback,
        ["clock_offset_ms 3660000"]
    );
}

#[test]
fn a_port_assertion_compares_what_the_probe_saw_with_what_was_expected() {
    let rig = FakeRig::of(&["main"], 1024);
    rig.answer(
        "lan",
        "10.80.0.2",
        22,
        Ok(Probe {
            outcome: ProbeOutcome::Refused,
            elapsed_ms: 1,
        }),
    );
    rig.answer(
        "lan",
        "10.80.0.3",
        22,
        Ok(Probe {
            outcome: ProbeOutcome::Unreachable,
            elapsed_ms: 3000,
        }),
    );
    rig.answer(
        "lan",
        "10.80.0.4",
        22,
        Err(error(ErrorCode::SysembleInternal, "the probe broke")),
    );
    let check = |address: &str, expect: &str| {
        let definition = definition(
            &["main"],
            json!([
                {"boot": {}},
                {"assert": {"port": {"net": "lan", "address": address, "port": 22, "expect": expect, "timeout": 3}}}
            ]),
        );
        outcomes(&run(&rig, &definition).0)[1]
    };
    assert_eq!(check("10.80.0.2", "open"), FAIL);
    assert_eq!(check("10.80.0.2", "closed"), PASS);
    assert_eq!(check("10.80.0.3", "closed"), PASS);
    assert_eq!(check("10.80.0.5", "closed"), FAIL);
    assert_eq!(check("10.80.0.4", "open"), inconclusive(Reason::ToolError));
    assert!(rig.told().contains(&"probe lan 10.80.0.2:22 3".to_string()));
}

#[test]
fn a_rig_that_cannot_begin_leaves_the_run_without_a_conclusion() {
    let rig = FakeRig::of(&["main"], 1024);
    rig.fail_next_begin(error(
        ErrorCode::SysembleInvalidArgument,
        "the network cannot be made",
    ));
    let definition = definition(
        &["main"],
        json!([{"boot": {}}, {"assert": {"exec": "true"}}]),
    );
    let (record, _) = run(&rig, &definition);
    assert_eq!(
        outcomes(&record),
        [
            inconclusive(Reason::ToolError),
            inconclusive(Reason::NotRun)
        ]
    );
    assert!(step(&record, 1)
        .detail
        .as_deref()
        .unwrap()
        .contains("the network cannot be made"));
}

#[test]
fn a_paused_target_counts_as_there_for_the_faults_and_the_boot() {
    let rig = FakeRig::of(&["main"], 1024);
    let definition = definition(
        &["main"],
        json!([
            {"boot": {}},
            {"boot": {}},
            {"fault": {"disk_error": {"disk": 0, "clear": true}}}
        ]),
    );
    rig.get("main").on("status", Reply::Fine);
    rig.get("main")
        .on_with("status", Reply::Fine, |state| state.paused = true);
    let (record, _) = run(&rig, &definition);
    assert_eq!(&outcomes(&record)[..3], [PASS, PASS, PASS]);
    assert_eq!(step(&record, 2).detail.as_deref(), Some("already running"));
}

#[test]
fn repeats_and_the_tally_are_the_same_as_for_one_target() {
    let rig = FakeRig::of(&["a", "b"], 1024);
    let definition = definition(
        &["a", "b"],
        json!([{"boot": {"target": "a"}}, {"assert": {"target": "a", "exec": "true"}}]),
    );
    let clock = FakeClock::new();
    let lines = RefCell::new(Vec::new());
    let progress = |line: &str| lines.borrow_mut().push(line.to_string());
    let result = RigExecutor {
        rig: &rig,
        clock: &clock,
        cancelled: &|| false,
        progress: &progress,
    }
    .run_all(&definition, 3, Protection::SelfTest);
    assert_eq!(result.verdict, Verdict::Pass);
    assert_eq!(result.tally.pass, 3);
    assert_eq!(
        rig.told()
            .iter()
            .filter(|line| line.starts_with("begin"))
            .count(),
        3
    );
    assert!(lines.borrow()[0].contains("[a]"), "{:?}", lines.borrow());
}
