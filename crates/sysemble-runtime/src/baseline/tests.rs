use super::*;
use sysemble_api::{Protection, RunRecord, StepKind, StepRecord, Tally};

fn root(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "sysemble-baseline-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

const LOGIN: &str = "apiVersion: sysemble.dev/check/v2\ntargets: [main]\nsteps:\n  - boot: {}\n  - wait: {stage: login, timeout: 300}\n";

fn write(root: &Path, name: &str, checks: &[(&str, &str)]) {
    let dir = root.join(name);
    fs::create_dir_all(dir.join("checks")).unwrap();
    let list: Vec<&str> = checks.iter().map(|(check, _)| *check).collect();
    fs::write(
        dir.join("baseline.yaml"),
        format!(
            "apiVersion: sysemble.dev/baseline/v1\nname: {name}\ndescription: the least\nchecks: [{}]\n",
            list.join(", ")
        ),
    )
    .unwrap();
    for (check, text) in checks {
        fs::write(dir.join("checks").join(format!("{check}.yaml")), text).unwrap();
    }
}

#[test]
fn a_baseline_reads_and_shows_its_checks_word_for_word() {
    let root = root("read");
    write(&root, "minimal", &[("login", LOGIN)]);
    let baseline = load(Some(&root), "minimal").unwrap();
    assert_eq!(baseline.checks[0].targets, ["main"]);
    let shown = baseline.show();
    assert_eq!(shown.checks[0].text, LOGIN);
    assert_eq!(shown.checks[0].sha256.len(), 64);
    assert_eq!(list(Some(&root))[0].checks, ["login"]);
    // Only by name: no paths, no such baseline, no directory at all.
    for name in ["../minimal", "Minimal", "nope", ""] {
        assert_eq!(
            load(Some(&root), name).unwrap_err().code,
            ErrorCode::SysembleNotFound,
            "{name}"
        );
    }
    assert_eq!(
        load(None, "minimal").unwrap_err().code,
        ErrorCode::SysembleNotFound
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_damaged_baseline_is_the_tools_fault_and_is_not_listed() {
    let root = root("damaged");
    for (name, text) in [
        ("matrix", "apiVersion: sysemble.dev/check/v2\ntargets: [main]\nmatrix: {memory_mb: [256]}\nsteps:\n  - boot: {}\n"),
        ("paths", "apiVersion: sysemble.dev/check/v2\ntargets: {main: target.yaml}\nsteps:\n  - boot: {}\n"),
        ("v1", "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n"),
        ("steps", "apiVersion: sysemble.dev/check/v2\ntargets: [main]\nsteps:\n  - fly: {}\n"),
        ("unknown", "apiVersion: sysemble.dev/check/v2\ntargets: [main]\nsteps:\n  - boot: {target: other}\n"),
    ] {
        write(&root, name, &[("one", text)]);
        let error = load(Some(&root), name).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleInternal, "{name}: {error:?}");
    }
    write(&root, "good", &[("login", LOGIN)]);
    assert_eq!(
        list(Some(&root))
            .iter()
            .map(|summary| summary.name.as_str())
            .collect::<Vec<_>>(),
        ["good"]
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_check_takes_the_agents_target_of_the_same_name() {
    let root = root("inst");
    write(&root, "minimal", &[("login", LOGIN)]);
    let check = &load(Some(&root), "minimal").unwrap().checks[0];
    let paths = BTreeMap::from([("main".to_string(), "images/target.yaml".to_string())]);
    let (text, definition) = instantiate(check, &paths).unwrap();
    assert_eq!(definition.targets["main"], "images/target.yaml");
    assert!(String::from_utf8(text)
        .unwrap()
        .contains("images/target.yaml"));
    let other = BTreeMap::from([("web".to_string(), "web.yaml".to_string())]);
    assert_eq!(
        instantiate(check, &other).unwrap_err(),
        Instantiation::Missing("main".to_string())
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_check_takes_the_networks_its_borrowed_targets_are_on() {
    let root = root("nets");
    let own = "apiVersion: sysemble.dev/check/v2\ntargets: [main]\nnetworks:\n  lan: {subnet: 10.77.0.0/24}\nsteps:\n  - boot: {}\n";
    write(&root, "minimal", &[("login", LOGIN), ("own", own)]);
    let baseline = load(Some(&root), "minimal").unwrap();
    let paths = BTreeMap::from([("main".to_string(), "server.yaml".to_string())]);
    let networks = BTreeMap::from([
        (
            "lan".to_string(),
            sysemble_api::NetworkSpec {
                subnet: "10.60.0.0/24".to_string(),
            },
        ),
        (
            "wan".to_string(),
            sysemble_api::NetworkSpec {
                subnet: "10.61.0.0/24".to_string(),
            },
        ),
    ]);
    // The agent's declarations come with its targets.
    let login = baseline.checks.iter().find(|c| c.name == "login").unwrap();
    let (text, definition) = instantiate_with(login, &paths, &networks).unwrap();
    assert_eq!(definition.networks["lan"].subnet, "10.60.0.0/24");
    assert_eq!(definition.networks["wan"].subnet, "10.61.0.0/24");
    assert!(String::from_utf8(text).unwrap().contains("10.60.0.0/24"));
    // A network the baseline declares itself must be declared the same: the
    // borrowed target was made for the agent's subnet.
    let own = baseline.checks.iter().find(|c| c.name == "own").unwrap();
    match instantiate_with(own, &paths, &networks).unwrap_err() {
        Instantiation::Conflict(why) => {
            assert!(
                why.contains("10.77.0.0/24") && why.contains("10.60.0.0/24"),
                "{why}"
            )
        }
        other => panic!("{other:?}"),
    }
    let same = BTreeMap::from([(
        "lan".to_string(),
        sysemble_api::NetworkSpec {
            subnet: "10.77.0.0/24".to_string(),
        },
    )]);
    let (_, definition) = instantiate_with(own, &paths, &same).unwrap();
    assert_eq!(definition.networks["lan"].subnet, "10.77.0.0/24");
    // Without any, nothing is added.
    let (_, definition) = instantiate(login, &paths).unwrap();
    assert!(definition.networks.is_empty());
    let _ = fs::remove_dir_all(&root);
}

fn step(index: u32, verdict: Verdict, reason: Option<Reason>) -> StepRecord {
    StepRecord {
        index,
        kind: StepKind::Assert,
        params: serde_json::json!({}),
        verdict,
        reason,
        detail: None,
        started_at: None,
        finished_at: None,
        source: None,
        frames: Vec::new(),
        serial_range: None,
        exit_code: None,
        target: None,
        fault: None,
        probe: None,
        sbom: None,
        audit: None,
    }
}

fn result(verdict: Verdict, reason: Option<Reason>, runs: Vec<Vec<StepRecord>>) -> CheckResult {
    CheckResult {
        protection: Protection::Sealed,
        verdict,
        reason,
        tally: Tally::default(),
        runs: runs
            .into_iter()
            .enumerate()
            .map(|(index, steps)| RunRecord {
                run: index as u32 + 1,
                verdict,
                reason,
                steps,
            })
            .collect(),
        evidence: Some("e2".into()),
        limitations: Vec::new(),
        cells: Vec::new(),
        baseline: None,
        check_confirmed: None,
    }
}

#[test]
fn deviations_are_the_steps_that_neither_passed_nor_were_not_run() {
    use Verdict::*;
    let judged = result(
        Fail,
        None,
        vec![
            vec![
                step(1, Pass, None),
                step(2, Inconclusive, Some(Reason::ToolError)),
                step(3, Fail, None),
                step(4, Inconclusive, Some(Reason::NotRun)),
            ],
            // Step 2 failed outright the second time: once, at its worst.
            vec![
                step(1, Pass, None),
                step(2, Fail, None),
                step(3, Fail, None),
            ],
        ],
    );
    let found = deviations("listeners", &judged);
    assert_eq!(
        found
            .iter()
            .map(|d| (d.id.as_str(), d.verdict))
            .collect::<Vec<_>>(),
        [("listeners:2", Fail), ("listeners:3", Fail)]
    );
    // Passed: none.
    assert!(deviations(
        "login",
        &result(Pass, None, vec![vec![step(1, Pass, None)]])
    )
    .is_empty());
    // Not passed with no step to show for it: the whole check, step 0.
    let whole = deviations(
        "login",
        &result(
            Inconclusive,
            Some(Reason::NoAssert),
            vec![vec![step(1, Pass, None)]],
        ),
    );
    assert_eq!(whole[0].id, "login:0");
    assert_eq!(whole[0].reason, Some(Reason::NoAssert));
    let (outcome, deviation) = not_judged("web", Reason::BaselineTargetMissing);
    assert_eq!(outcome.evidence, None);
    assert_eq!(deviation.id, "web:0");
    assert_eq!(deviation.verdict, Inconclusive);
}

#[test]
fn waivers_are_per_job_and_the_overall_result_is_worked_out_each_time() {
    let home = root("waive");
    let waivers = Waivers::new(&home);
    let run = BaselineRun {
        name: "minimal".into(),
        checks: Vec::new(),
        deviations: vec![deviation("listeners", 3, Verdict::Fail, None)],
    };
    let now = result_now("j1", Verdict::Pass, &run, &waivers.of("j1"));
    assert_eq!(now.overall, Verdict::Fail);
    waivers
        .add(
            "j1",
            "listeners:3",
            WaiverRecord {
                reason: "the service under test".into(),
                note: Some("ok".into()),
                approved_at: "2026-12-07T10:00:00.000Z".into(),
                approval: "jwaiting0001".into(),
            },
        )
        .unwrap();
    let now = result_now("j1", Verdict::Pass, &run, &waivers.of("j1"));
    assert_eq!(now.overall, Verdict::Pass);
    assert_eq!(
        now.deviations[0].waiver.as_ref().unwrap().reason,
        "the service under test"
    );
    // Another job's deviation of the same id is not waived.
    assert_eq!(
        result_now("j2", Verdict::Pass, &run, &waivers.of("j2")).overall,
        Verdict::Fail
    );
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn the_baseline_shipped_with_the_app_reads() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/baselines");
    let minimal = load(Some(&root), "minimal").unwrap();
    assert_eq!(
        minimal.summary().checks,
        ["login", "listeners", "world-writable"]
    );
    let paths = BTreeMap::from([("main".to_string(), "main.yaml".to_string())]);
    for check in &minimal.checks {
        assert_eq!(check.targets, ["main"], "{}", check.name);
        // Each one can come to a verdict: a check without an assertion is
        // always `no_assert` (the first real run of `login` was).
        let (_, definition) = instantiate(check, &paths).unwrap();
        assert!(
            definition
                .steps
                .iter()
                .any(|step| matches!(step, sysemble_api::CheckStep::Assert(_))),
            "{} has no assertion",
            check.name
        );
    }
    assert_eq!(list(Some(&root)).len(), 1);
}

/// `line` without what stands in `sh -c '…'`.
fn outside_sh(line: &str) -> String {
    let mut outside = String::new();
    let mut rest = line;
    while let Some((before, inside)) = rest.split_once("sh -c '") {
        outside.push_str(before);
        rest = inside.split_once('\'').map_or("", |(_, after)| after);
    }
    outside + rest
}

#[test]
fn no_shipped_check_leaves_the_splitting_of_a_variable_to_the_login_shell() {
    // zsh does not split `$as` into `sudo` and `-n`.
    assert!(outside_sh("exec: \"as=; $as find /\"").contains("$as "));
    assert!(outside_sh("exec: \"sh -c 'as=; $as id'; $as id\"").contains("$as "));
    assert!(!outside_sh("exec: \"sh -c 'as=; $as find /'\"").contains("$as "));

    fn look(dir: &Path, seen: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                look(&path, seen);
            } else if path.extension().is_some_and(|end| end == "yaml") {
                let text = fs::read_to_string(&path).unwrap();
                for (number, line) in text.lines().enumerate() {
                    let code = !line.trim_start().starts_with('#');
                    assert!(
                        !(code && outside_sh(line).contains("$as ")),
                        "{}:{}: {line}",
                        path.display(),
                        number + 1
                    );
                }
                seen.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut seen = Vec::new();
    for dir in ["checks", "apps/desktop/baselines"] {
        look(&root.join(dir), &mut seen);
    }
    for name in ["world-writable.yaml", "check.workspace.yaml"] {
        assert!(seen.iter().any(|one| one == name), "{name}: {seen:?}");
    }
}
