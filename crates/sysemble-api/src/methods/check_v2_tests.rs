//! Tests of the `check/v2` and `target/v2` rules (M3 contract N4, N9, N10).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::check::*;
use super::target::*;

fn target(extra: Value) -> TargetDefinition {
    let mut base = json!({
        "apiVersion": "sysemble.dev/target/v2",
        "image": "out/disk.qcow2",
        "arch": "x86_64",
        "memory_mb": 1024,
        "access": {"ssh": {"user": "dev", "key": "keys/id"}},
        "networks": [{"name": "lan"}],
    });
    for (key, value) in extra.as_object().unwrap() {
        if value.is_null() {
            base.as_object_mut().unwrap().remove(key);
        } else {
            base[key] = value.clone();
        }
    }
    serde_json::from_value(base).unwrap()
}

fn two() -> BTreeMap<String, TargetDefinition> {
    let mut map = BTreeMap::new();
    map.insert("client".to_string(), target(json!({})));
    map.insert("server".to_string(), target(json!({})));
    map
}

fn check(steps: Value, extra: Value) -> CheckDefinition {
    let mut base = json!({
        "apiVersion": "sysemble.dev/check/v2",
        "targets": {"server": "server.yaml", "client": "client.yaml"},
        "networks": {"lan": {"subnet": "10.80.0.0/24"}},
        "steps": steps,
    });
    for (key, value) in extra.as_object().unwrap() {
        base[key] = value.clone();
    }
    serde_json::from_value(base).unwrap()
}

fn problems(steps: Value) -> Vec<String> {
    check(steps, json!({})).problems_with(&two())
}

fn has(problems: &[String], needle: &str) -> bool {
    problems.iter().any(|problem| problem.contains(needle))
}

#[test]
fn the_contract_example_is_accepted() {
    let definition = check(
        json!([
            {"boot": {"target": "server"}},
            {"boot": {"target": "client"}},
            {"wait": {"target": "server", "stage": "login"}},
            {"wait": {"target": "client", "stage": "login"}},
            {"assert": {"port": {"net": "lan", "address": "10.80.0.2", "port": 8080}}},
            {"assert": {"target": "server", "exec": "sudo /opt/kv/upgrade.sh --background"}},
            {"fault": {"unplug": {"target": "client", "net": "lan"}}},
            {"fault": {"power_cut": {"target": "server", "when_serial": "kv: migrating", "timeout": 120}}},
            {"fault": {"plug": {"target": "client", "net": "lan"}}},
            {"boot": {"target": "server"}},
            {"wait": {"target": "server", "stage": "login"}},
            {"assert": {"target": "server", "exec": "cat /opt/kv/VERSION", "expect_stdout": "2"}},
        ]),
        json!({"matrix": {"server.memory_mb": [512, 1024]}}),
    );
    assert_eq!(definition.problems_with(&two()), Vec::<String>::new());
    assert_eq!(definition.matrix_cells().len(), 2);
}

#[test]
fn a_step_must_name_its_target_when_there_are_several() {
    let found = problems(json!([{"boot": {}}, {"assert": {"exec": "true"}}]));
    assert!(
        has(&found, "steps[0]: write `target`; there are 2 targets"),
        "{found:?}"
    );
    assert!(has(&found, "steps[1]: write `target`"), "{found:?}");
    let found = problems(json!([{"boot": {"target": "nobody"}}]));
    assert!(has(&found, "there is no target `nobody`"), "{found:?}");
}

#[test]
fn clock_steps_only_while_the_target_is_stopped() {
    // Before the first boot, even as the very first step: accepted.
    let ok = problems(json!([
        {"fault": {"clock": {"target": "server", "by_s": 31536000}}},
        {"boot": {"target": "server"}},
        {"boot": {"target": "client"}},
        {"fault": {"power_cut": {"target": "server", "after_s": 5}}},
        {"fault": {"clock": {"target": "server", "to": "2031-01-01T00:00:00Z"}}},
        {"boot": {"target": "server"}},
        {"assert": {"target": "server", "exec": "date"}},
    ]));
    assert_eq!(ok, Vec::<String>::new());
    // After a boot without a power cut in between: refused.
    let found = problems(json!([
        {"boot": {"target": "server"}},
        {"fault": {"clock": {"target": "server", "by_s": 10}}},
    ]));
    assert!(
        has(
            &found,
            "steps[1].fault.clock: the target `server` is running here"
        ),
        "{found:?}"
    );
    // A cut of another target does not count.
    let found = problems(json!([
        {"boot": {"target": "server"}},
        {"boot": {"target": "client"}},
        {"fault": {"power_cut": {"target": "client", "after_s": 1}}},
        {"fault": {"clock": {"target": "server", "by_s": 10}}},
    ]));
    assert!(
        has(&found, "the target `server` is running here"),
        "{found:?}"
    );
}

#[test]
fn the_first_step_that_is_not_a_clock_must_be_boot() {
    let found = problems(json!([
        {"fault": {"clock": {"target": "server", "by_s": 1}}},
        {"wait": {"target": "server", "stage": "login"}},
    ]));
    assert!(
        has(
            &found,
            "steps[1]: the first step that is not `clock` must be `boot`"
        ),
        "{found:?}"
    );
    let found = problems(json!([{"fault": {"clock": {"target": "server", "by_s": 1}}}]));
    assert!(has(&found, "nothing but `clock`"), "{found:?}");
    // check/v1 keeps its rule word for word.
    let v1: CheckDefinition = serde_json::from_value(json!({
        "apiVersion": "sysemble.dev/check/v1", "target": "t.yaml",
        "steps": [{"wait": {"stage": "login"}}]
    }))
    .unwrap();
    let only = target(json!({"apiVersion": "sysemble.dev/target/v1", "networks": null}));
    assert!(has(
        &v1.problems(&only),
        "steps[0]: the first step must be `boot`"
    ));
}

#[test]
fn port_assertions_name_a_declared_network_and_a_target_address() {
    let base = |address: &str, net: &str| {
        problems(json!([
            {"boot": {"target": "server"}},
            {"assert": {"port": {"net": net, "address": address, "port": 22}}},
        ]))
    };
    assert_eq!(base("10.80.0.2", "lan"), Vec::<String>::new());
    assert!(has(
        &base("10.80.0.253", "lan"),
        "is not a target's address"
    ));
    assert!(has(
        &base("10.80.0.254", "lan"),
        "is not a target's address"
    ));
    assert!(has(&base("10.81.0.2", "lan"), "is not a target's address"));
    assert!(has(&base("ten", "lan"), "is not an IPv4 address"));
    assert!(has(&base("10.80.0.2", "wan"), "declares no network `wan`"));
    let found = problems(json!([
        {"boot": {"target": "server"}},
        {"assert": {"target": "server", "port": {"net": "lan", "address": "10.80.0.2", "port": 22}}},
    ]));
    assert!(
        has(&found, "a port assertion is about a network"),
        "{found:?}"
    );
}

#[test]
fn links_need_the_interface_and_one_thing_to_do() {
    let mut targets = two();
    targets.insert(
        "client".to_string(),
        target(json!({"networks": [{"name": "lan"}, {"name": "wan"}]})),
    );
    let definition = check(
        json!([
            {"boot": {"target": "server"}},
            {"fault": {"link": {"target": "server", "net": "wan", "delay_ms": 100}}},
            {"fault": {"link": {"target": "server", "net": "lan"}}},
            {"fault": {"link": {"target": "server", "net": "lan", "clear": true, "delay_ms": 5}}},
            {"fault": {"link": {"target": "server", "net": "lan", "loss_pct": 10}}},
            {"fault": {"link": {"target": "server", "net": "lan", "delay_ms": 10, "jitter_ms": 20}}},
        ]),
        json!({"networks": {"lan": {"subnet": "10.80.0.0/24"}, "wan": {"subnet": "10.90.0.0/24"}}}),
    );
    let found = definition.problems_with(&targets);
    assert!(
        has(
            &found,
            "steps[1].fault.link.net: target `server` is not on network `wan`"
        ),
        "{found:?}"
    );
    assert!(
        has(&found, "steps[2].fault.link: give at least one of"),
        "{found:?}"
    );
    assert!(
        has(
            &found,
            "steps[3].fault.link: `clear` takes away every condition"
        ),
        "{found:?}"
    );
    assert!(!has(&found, "steps[4]"), "{found:?}");
    assert!(
        has(
            &found,
            "steps[5].fault.link.jitter_ms: 20 is more than the delay (10)"
        ),
        "{found:?}"
    );
}

#[test]
fn disk_errors_only_on_writable_disks() {
    let mut targets = two();
    targets.insert(
        "server".to_string(),
        target(json!({"disks": [{"size_gb": 1}, {"image": "seed.img", "readonly": true}]})),
    );
    let disk = |targets: &BTreeMap<String, TargetDefinition>, number: u32| {
        check(
            json!([
                {"boot": {"target": "server"}},
                {"fault": {"disk_error": {"target": "server", "disk": number}}},
            ]),
            json!({}),
        )
        .problems_with(targets)
    };
    assert_eq!(disk(&targets, 0), Vec::<String>::new());
    assert_eq!(disk(&targets, 1), Vec::<String>::new());
    assert!(has(&disk(&targets, 2), "is not a writable disk"));
    assert!(has(&disk(&targets, 3), "is not a writable disk"));
    targets.insert(
        "server".to_string(),
        target(json!({"image": "install.ISO"})),
    );
    assert!(has(&disk(&targets, 0), "is not a writable disk"));
}

#[test]
fn memory_is_checked_against_every_matrix_cell() {
    let definition = |mb: u64| {
        check(
            json!([
                {"boot": {"target": "server"}},
                {"fault": {"memory": {"target": "server", "mb": mb}}},
            ]),
            json!({"matrix": {"server.memory_mb": [2048, 512]}}),
        )
        .problems_with(&two())
    };
    assert_eq!(definition(256), Vec::<String>::new());
    let found = definition(1024);
    assert!(
        has(
            &found,
            "1024 is more than the target's memory_mb (512) in matrix cell 2"
        ),
        "{found:?}"
    );
    let found = problems(json!([
        {"boot": {"target": "server"}},
        {"fault": {"memory": {"target": "server"}}},
        {"fault": {"memory": {"target": "server", "mb": 512, "clear": true}}},
        {"fault": {"memory": {"target": "server", "mb": 100}}},
    ]));
    assert!(has(
        &found,
        "steps[1].fault.memory: write exactly one of `mb` and `clear`"
    ));
    assert!(has(
        &found,
        "steps[2].fault.memory: write exactly one of `mb` and `clear`"
    ));
    assert!(has(&found, "steps[3].fault.memory.mb: 100 is below 128"));
}

#[test]
fn matrices_are_checked_and_expanded_in_order() {
    // Order matters, so this one is read from text (a JSON value would sort
    // the keys; YAML and JSON text keep them as written).
    let definition: CheckDefinition = serde_json::from_str(
        r#"{"apiVersion": "sysemble.dev/check/v2",
            "targets": {"server": "server.yaml", "client": "client.yaml"},
            "networks": {"lan": {"subnet": "10.80.0.0/24"}},
            "steps": [{"boot": {"target": "server"}}, {"boot": {"target": "client"}}],
            "matrix": {"server.memory_mb": [512, 1024], "client.firmware": ["bios", "uefi"]}}"#,
    )
    .unwrap();
    assert_eq!(definition.problems_with(&two()), Vec::<String>::new());
    let cells = definition.matrix_cells();
    let text: Vec<String> = cells
        .iter()
        .map(|cell| {
            cell.iter()
                .map(|s| format!("{}.{}={}", s.target, s.field, s.value))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    assert_eq!(
        text,
        [
            "server.memory_mb=512 client.firmware=bios",
            "server.memory_mb=512 client.firmware=uefi",
            "server.memory_mb=1024 client.firmware=bios",
            "server.memory_mb=1024 client.firmware=uefi",
        ]
    );
    let bad = check(
        json!([{"boot": {"target": "server"}}]),
        json!({"matrix": {
            "memory_mb": [512],
            "server.display": [true],
            "server.cpus": [0, 9],
            "nobody.cpus": [1],
            "server.firmware": ["coreboot"],
        }}),
    );
    let found = bad.problems_with(&two());
    assert!(
        has(&found, "matrix.memory_mb: write `<target>.<field>`"),
        "{found:?}"
    );
    assert!(
        has(&found, "matrix.server.display: `display` cannot be varied"),
        "{found:?}"
    );
    assert!(
        has(&found, "matrix.server.cpus: 0 is outside 1–8"),
        "{found:?}"
    );
    assert!(
        has(&found, "matrix.server.cpus: 9 is outside 1–8"),
        "{found:?}"
    );
    assert!(
        has(&found, "matrix.nobody.cpus: there is no target `nobody`"),
        "{found:?}"
    );
    assert!(
        has(
            &found,
            "matrix.server.firmware: `coreboot` is not `uefi` or `bios`"
        ),
        "{found:?}"
    );
    // Too many cells, and too many runs.
    let values: Vec<u64> = (1..=16).map(|n| 128 * n).collect();
    let big = check(
        json!([{"boot": {"target": "server"}}]),
        json!({"matrix": {"server.memory_mb": values, "client.memory_mb": values}}),
    );
    assert!(has(
        &big.problems_with(&two()),
        "matrix: 256 cells; at most 64"
    ));
    let runs = check(
        json!([{"boot": {"target": "server"}}]),
        json!({"repeat": 5, "matrix": {"server.memory_mb": values, "client.cpus": [1, 2, 3, 4]}}),
    );
    assert!(has(&runs.problems_with(&two()), "is 320 runs; at most 256"));
}

#[test]
fn networks_must_be_declared_used_and_apart() {
    let mut targets = two();
    targets.insert(
        "client".to_string(),
        target(json!({"networks": [{"name": "wan"}]})),
    );
    let found = check(
        json!([{"boot": {"target": "server"}}]),
        json!({"networks": {
            "lan": {"subnet": "10.80.0.0/24"},
            "dmz": {"subnet": "10.80.0.0/16"},
            "mgmt": {"subnet": "10.0.0.0/16"},
        }}),
    )
    .problems_with(&targets);
    assert!(
        has(
            &found,
            "on network `wan`, which `networks` does not declare"
        ),
        "{found:?}"
    );
    assert!(
        has(&found, "networks.lan.subnet: overlaps network `dmz`"),
        "{found:?}"
    );
    assert!(
        has(
            &found,
            "networks.mgmt.subnet: overlaps the management network"
        ),
        "{found:?}"
    );
    assert!(
        has(&found, "networks.dmz: no target is on this network"),
        "{found:?}"
    );
    // Two interfaces with the same MAC on one network.
    let mut same = two();
    same.insert(
        "client".to_string(),
        target(json!({"networks": [{"name": "lan", "mac": "52:54:00:aa:bb:cc"}]})),
    );
    same.insert(
        "server".to_string(),
        target(json!({"networks": [{"name": "lan", "mac": "52:54:00:aa:bb:cc"}]})),
    );
    let found = check(json!([{"boot": {"target": "server"}}]), json!({})).problems_with(&same);
    assert!(
        has(&found, "both have MAC 52:54:00:aa:bb:cc on network `lan`"),
        "{found:?}"
    );
}

#[test]
fn check_v1_keeps_to_itself() {
    let only = target(json!({"apiVersion": "sysemble.dev/target/v1", "networks": null}));
    let v1: CheckDefinition = serde_json::from_value(json!({
        "apiVersion": "sysemble.dev/check/v1", "target": "t.yaml",
        "steps": [
            {"boot": {"target": "main"}},
            {"fault": {"memory": {"mb": 512}}},
            {"assert": {"exec": "true"}},
        ]
    }))
    .unwrap();
    let found = v1.problems(&only);
    assert!(
        has(
            &found,
            "steps[0]: `target` is only written in `sysemble.dev/check/v2`"
        ),
        "{found:?}"
    );
    assert!(has(&found, "steps[1].fault: only `power_cut`"), "{found:?}");
    assert_eq!(v1.v1_target(), Some("t.yaml"));
    assert_eq!(v1.target_paths().into_keys().collect::<Vec<_>>(), ["main"]);
}

#[test]
fn target_v2_fields_are_checked() {
    let found =
        target(json!({"clock": {"start": "2030-01-01T00:00:00Z", "offset_s": 5}})).problems();
    assert!(
        has(&found, "clock: write exactly one of `start` and `offset_s`"),
        "{found:?}"
    );
    let found = target(json!({"clock": {"start": "2030-02-30T00:00:00Z"}})).problems();
    assert!(has(&found, "is not an RFC 3339 time in UTC"), "{found:?}");
    let found = target(json!({"clock": {"start": "2100-01-01T00:00:00Z"}})).problems();
    assert!(
        has(&found, "is outside 1970-01-01 to 2099-12-31"),
        "{found:?}"
    );
    let found = target(json!({"clock": {"offset_s": 4_000_000_000i64}})).problems();
    assert!(has(&found, "100 years"), "{found:?}");
    assert!(target(json!({"clock": {"offset_s": -31536000}}))
        .problems()
        .is_empty());
    let found =
        target(json!({"networks": [{"name": "lan", "mac": "53:54:00:00:00:01"}, {"name": "lan"}]}))
            .problems();
    assert!(has(&found, "unicast"), "{found:?}");
    assert!(
        has(&found, "networks[1].name: `lan` is already on the list"),
        "{found:?}"
    );
    let found = target(json!({"apiVersion": "sysemble.dev/target/v1", "clock": {"offset_s": 1}}))
        .problems();
    assert!(
        has(
            &found,
            "networks: only a `sysemble.dev/target/v2` definition"
        ),
        "{found:?}"
    );
    assert!(
        has(&found, "clock: only a `sysemble.dev/target/v2` definition"),
        "{found:?}"
    );
    let five: Vec<Value> = ["a", "b", "c", "d", "e"]
        .iter()
        .map(|n| json!({"name": n}))
        .collect();
    assert!(has(
        &target(json!({"networks": five})).problems(),
        "at most 4"
    ));
}

#[test]
fn utc_times_and_macs() {
    assert_eq!(parse_utc_seconds("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        parse_utc_seconds("2030-01-01T00:00:00Z"),
        Some(1_893_456_000)
    );
    assert_eq!(
        parse_utc_seconds("2099-12-31T23:59:59Z"),
        Some(4_102_444_799)
    );
    assert_eq!(
        parse_utc_seconds("2000-02-29T12:34:56.789+00:00"),
        Some(951_827_696)
    );
    for bad in [
        "2030-01-01 00:00:00Z",
        "2030-01-01T00:00:00",
        "2030-01-01T00:00:00+01:00",
        "2031-02-29T00:00:00Z",
        "2030-13-01T00:00:00Z",
        "2030-01-01T24:00:00Z",
        "2030-01-01T00:00:00.Z",
    ] {
        assert_eq!(parse_utc_seconds(bad), None, "{bad}");
    }
    let mac = default_mac("server", "lan");
    assert_eq!(mac, default_mac("server", "lan"));
    assert_ne!(mac, default_mac("client", "lan"));
    assert!(
        mac.starts_with("52:54:00:") && is_unicast_mac(&mac),
        "{mac}"
    );
    assert!(!is_unicast_mac("01:00:5e:00:00:01"));
    assert!(!is_unicast_mac("52:54:00:00:00"));
}

#[test]
fn faults_and_ports_round_trip_through_json() {
    let definition = check(
        json!([
            {"boot": {"target": "server"}},
            {"fault": {"link": {"target": "server", "net": "lan", "loss_pct": 0.5, "direction": "to"}}},
            {"fault": {"memory": {"target": "server", "mb": 512, "timeout": 30}}},
            {"assert": {"port": {"net": "lan", "address": "10.80.0.2", "port": 22, "expect": "closed"}}},
        ]),
        json!({}),
    );
    let text = serde_json::to_value(&definition).unwrap();
    let back: CheckDefinition = serde_json::from_value(text.clone()).unwrap();
    assert_eq!(back, definition);
    assert_eq!(text["steps"][1]["fault"]["link"]["loss_pct"], json!(0.5));
    let fault = match &definition.steps[1] {
        CheckStep::Fault(fault) => fault,
        _ => unreachable!(),
    };
    assert_eq!(fault.kind(), Some(FaultKind::Link));
    assert_eq!(definition.steps[1].target(), Some("server"));
    assert_eq!(definition.steps[3].target(), None);
    assert!(!definition.steps[3].acts_on_a_target());
}

#[test]
fn a_memory_timeout_is_a_fault_not_brought_about() {
    use crate::ErrorCode;
    assert_eq!(
        outcome_of_error(
            StepAction::FaultMemory,
            ErrorCode::SysembleTimeout,
            About::Other
        ),
        Outcome::inconclusive(Reason::FaultNotApplied)
    );
    assert!(!Reason::FaultNotApplied.stops_the_run());
    assert!(runs_after(
        Outcome::inconclusive(Reason::FaultNotApplied),
        false
    ));
    assert_eq!(
        outcome_of_error(
            StepAction::FaultLink,
            ErrorCode::SysembleTargetExited,
            About::Other
        ),
        Outcome::inconclusive(Reason::TargetExited)
    );
    assert_eq!(
        outcome_of_error(
            StepAction::AssertPort,
            ErrorCode::SysembleInternal,
            About::Other
        ),
        Outcome::inconclusive(Reason::ToolError)
    );
}

#[test]
fn a_matrix_label_names_each_value_by_its_key() {
    let definition = check(
        json!([{"boot": {"target": "server"}}]),
        json!({"matrix": {"server.memory_mb": [512], "client.firmware": ["bios"]}}),
    );
    let cells = definition.matrix_cells();
    let label = super::evidence::MatrixLabel::of("j1", 1, 1, &cells[0]);
    let value = serde_json::to_value(&label).unwrap();
    assert_eq!(
        value,
        json!({"job": "j1", "cell": 1, "cells": 1,
               "values": {"client.firmware": "bios", "server.memory_mb": 512}})
    );
}

#[test]
fn a_cell_replaces_the_fields_it_names_and_nothing_else() {
    let base: TargetDefinition = serde_json::from_value(json!({
        "apiVersion": "sysemble.dev/target/v2",
        "image": "out/a.img",
        "arch": "x86_64",
        "memory_mb": 1024
    }))
    .unwrap();
    let targets: BTreeMap<String, TargetDefinition> = [
        ("server".to_string(), base.clone()),
        ("client".to_string(), base.clone()),
    ]
    .into_iter()
    .collect();
    let settings = vec![
        MatrixSetting {
            target: "server".into(),
            field: "memory_mb".into(),
            value: MatrixValue::Number(512),
        },
        MatrixSetting {
            target: "server".into(),
            field: "firmware".into(),
            value: MatrixValue::Text("bios".into()),
        },
        MatrixSetting {
            target: "client".into(),
            field: "image".into(),
            value: MatrixValue::Text("out/b.img".into()),
        },
        MatrixSetting {
            target: "client".into(),
            field: "cpus".into(),
            value: MatrixValue::Number(4),
        },
    ];
    let cell = definitions_of_cell(&targets, &settings);
    assert_eq!(cell["server"].memory_mb, Some(512));
    assert_eq!(cell["server"].firmware, Some(super::target::Firmware::Bios));
    assert_eq!(cell["server"].image, "out/a.img");
    assert_eq!(cell["client"].image, "out/b.img");
    assert_eq!(cell["client"].cpus, Some(4));
    assert_eq!(cell["client"].memory_mb, Some(1024));
    assert_eq!(definitions_of_cell(&targets, &[]), targets);
}

#[test]
fn a_matrix_passes_only_when_every_cell_does() {
    let cell = |verdict, reason| MatrixCellResult {
        cell: 1,
        settings: Vec::new(),
        verdict,
        reason,
        tally: Tally::default(),
        evidence: None,
        not_started: None,
        elapsed_ms: 0,
        verdict_ms: 0,
    };
    assert_eq!(
        matrix_verdict(&[cell(Verdict::Pass, None), cell(Verdict::Pass, None)]),
        (Verdict::Pass, None)
    );
    assert_eq!(
        matrix_verdict(&[
            cell(Verdict::Inconclusive, Some(Reason::TargetExited)),
            cell(Verdict::Fail, None)
        ]),
        (Verdict::Fail, None)
    );
    assert_eq!(
        matrix_verdict(&[
            cell(Verdict::Pass, None),
            cell(Verdict::Inconclusive, None),
            cell(Verdict::Inconclusive, Some(Reason::TargetExited))
        ]),
        (Verdict::Inconclusive, Some(Reason::NotRun))
    );
    assert_eq!(
        matrix_verdict(&[]),
        (Verdict::Inconclusive, Some(Reason::NotRun))
    );
}
