//! The `audit` step of a check through the socket (docs/plan/AU-contract.md),
//! on stand-in machines: in a self-test and in a verdict, on a peer target
//! and an emulated one. Verdicts on a workspace's state are in
//! `audit_state_acceptance.rs`, `audit.run` in `audit_run_acceptance.rs`.

mod audit_support;
mod support;
mod val_support;

use std::fs;
use std::time::Duration;

use audit_support::*;
use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::peer::reader::fake::{finding, Trouble};
use sysemble_runtime::target::peer::reader::{self, image};

/// The step's record without what every look says the same.
fn record(step: &Value) -> Value {
    let mut record = step["audit"].clone();
    assert!(record.is_object(), "{step}");
    let statement = record.as_object_mut().unwrap().remove("statement");
    assert_eq!(statement.unwrap(), sysemble_api::AUDIT_STATEMENT);
    record
}

/// Item 1 of the contract: the disk that was handed in, whether the system
/// on it can start or not; and items 16 and 17: what is left of it.
#[test]
fn a_verdict_has_the_disk_looked_at_as_it_was_handed_in() {
    for (target, boots) in TARGETS {
        let bench = Bench::new("audit-verdict");
        bench.reader.finds(|report| {
            finding(report, "every-owner-exists", &[("/srv", None)]);
            finding(
                report,
                "one-root-account",
                &[("toor", Some("the old name of root"))],
            );
        });
        let audit = "  - audit: {system: system.yaml}\n";
        bench.check(target, &format!("{audit}{boots}"));
        let judged = bench.judged();
        assert_eq!(judged.result["verdict"], "pass", "{}", judged.result);

        // What the reader was given: the clone of the image, and the job.
        let (jobs, looked_at, launched) = bench.reader.with(|state| {
            (
                state.jobs.clone(),
                state.looked_at.clone(),
                state.launched.clone(),
            )
        });
        assert_eq!(looked_at, [sha256(DISK)], "{target}");
        let job = &jobs[0];
        assert!(job.exam && !job.draft && job.openscap.is_none(), "{job:?}");
        assert_eq!(job.system.as_ref().unwrap().name, "Fieldbox");
        // The number was drawn for this verdict, and the report has it.
        let draw = job.draw.clone().unwrap();
        assert!(draw.parse::<u64>().unwrap() > 1 << 32, "{draw}");
        assert_eq!(launched[0].memory_mb, reader::MEMORY_MB);
        assert_eq!(launched[0].cpus, reader::CPUS);
        assert!(!launched[0].network && launched[0].window.is_none());

        // The report is kept as it came, byte for byte.
        let bytes = judged.bytes("audit.json");
        let report: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(report["system"]["declared"], "Fieldbox 0.3");
        assert_eq!(report["exam"]["draw"], json!(draw));
        let step = &judged.steps[0];
        assert_eq!(step["kind"], "audit");
        let all = report["rules"].as_array().unwrap().len();
        assert_eq!(
            record(step),
            json!({
                "file": "audit.json", "sha256": sha256(&bytes),
                "counts": {"pass": all - 2, "fail": 2, "not_applicable": 0,
                    "not_answered": 0, "unexamined": 0},
                "declared": "Fieldbox 0.3", "root": 2, "openscap": null,
                "open": [
                    {"id": "one-root-account", "severity": "high", "outcome": "fail",
                        "exam": "noticed", "planted": 59, "noticed": 59,
                        "count": 1, "accepted": 1, "first": []},
                    {"id": "every-owner-exists", "severity": "low", "outcome": "fail",
                        "exam": "noticed", "planted": 59, "noticed": 59,
                        "count": 1, "accepted": 0, "first": ["/srv"]},
                ],
            }),
            "{target}"
        );
        assert_eq!(
            judged.manifest["runs"][0]["steps"][0]["audit"],
            step["audit"]
        );
        assert_eq!(
            judged.names("steps/1/audit"),
            [
                "steps/1/audit/console.log",
                "steps/1/audit/findings.jsonl",
                "steps/1/audit/reader.json",
                "steps/1/audit/system.json",
            ]
        );
        assert!(judged
            .bytes("steps/1/audit/console.log")
            .ends_with(b"Booting Linux\n"));
        let kept: Value = judged.json("steps/1/audit/reader.json");
        let took = kept["took_ms"].clone();
        assert!(took.is_u64(), "{kept}");
        assert_eq!(
            kept,
            json!({
                "version": 1, "took_ms": took, "broken": null, "protocol": reader::PROTOCOL,
                "cpus": reader::CPUS, "memory_mb": reader::MEMORY_MB,
                "image": {"name": image::IMAGE_NAME, "version": image::IMAGE_VERSION,
                    "sha256": sha256(&[6u8; 4096])},
            })
        );
        assert_eq!(
            judged.json("steps/1/audit/system.json"),
            json!({"apiVersion": "sysemble.dev/system/v1", "name": "Fieldbox", "version": "0.3",
                "accounts": {"root": {"uid": 0, "login": "none"}}, "ports": [8080]})
        );

        // The declaration is an input like the others.
        let inputs = judged.manifest["inputs"]["files"].as_array().unwrap();
        let system = inputs
            .iter()
            .find(|input| input["role"] == "system")
            .unwrap_or_else(|| panic!("{inputs:?}"));
        assert_eq!(system["path"], "system.yaml");
        assert_eq!(system["sha256"], sha256(SYSTEM.as_bytes()));
    }
}

/// The machine under test need not start for it: a check may be this alone.
#[test]
fn a_check_may_be_a_look_at_the_disk_and_nothing_else() {
    for (target, _) in TARGETS {
        let bench = Bench::new("audit-alone");
        bench.check(target, "  - audit: {}\n");
        let judged = bench.judged();
        assert_eq!(judged.result["verdict"], "pass", "{}", judged.result);
        assert_eq!(record(&judged.steps[0])["declared"], Value::Null);
        assert_eq!(judged.result["limitations"], judged.manifest["limitations"]);
        assert!(bench.peers.with(|state| state.launched.is_empty()));
        // A self-test goes the same way and keeps nothing: the report goes
        // with its result.
        let tested = bench.tested();
        assert_eq!(tested["verdict"], "pass", "{tested}");
        assert_eq!(tested["evidence"], Value::Null);
        let step = &tested["runs"][0]["steps"][0];
        assert_eq!(step["audit"]["file"], Value::Null);
        assert_eq!(step["audit"]["report"]["disk"]["root"], 2);
        let evidence = fs::read_dir(bench.home().join("evidence")).unwrap();
        assert_eq!(
            evidence
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().starts_with('e'))
                .count(),
            1,
        );
        assert_eq!(bench.launched(), 2);
        assert_eq!(
            bench.reader.with(|state| state.looked_at.clone()),
            [sha256(DISK), sha256(DISK)]
        );
    }
}

/// Item 13, as a check meets it. Each line of the table is a test of the
/// function itself.
#[test]
fn what_is_found_decides_the_step_by_how_grave_it_is() {
    let bench = Bench::new("audit-found");
    bench.reader.finds(|report| {
        finding(report, "one-root-account", &[("toor", None), ("x", None)]);
    });
    for (step, verdict, detail) in [
        (
            "{}",
            "fail",
            "does not hold: one-root-account (high): toor and 1 more",
        ),
        ("{fail_on: high}", "fail", "does not hold: "),
        (
            "{fail_on: critical}",
            "pass",
            "1 do not hold and are accepted or below `critical`",
        ),
    ] {
        let (target, boots) = TARGETS[0];
        bench.check(target, &format!("  - audit: {step}\n{boots}"));
        let judged = bench.judged();
        assert_eq!(judged.result["verdict"], verdict, "{}", judged.result);
        assert_eq!(judged.steps[0]["verdict"], verdict);
        let said = judged.steps[0]["detail"].as_str().unwrap();
        assert!(said.contains(detail), "{said}");
        // It is an assertion like the others: after one that fails, nothing
        // more is done.
        let after = &judged.steps[2];
        match verdict {
            "pass" => assert_eq!(after["verdict"], "pass", "{after}"),
            _ => assert_eq!(after["reason"], "not_run", "{after}"),
        }
    }
    // It found nothing, and missed what was planted for it: no answer.
    bench.reader.finds(|report| {
        use sysemble_audit::report::{Exam, Outcome};
        let rule = &mut report.rules[0];
        (rule.outcome, rule.exam) = (Outcome::NotAnswered, Exam::Missed);
    });
    bench.check("peer.yaml", "  - audit: {}\n");
    let judged = bench.judged();
    assert_eq!(judged.result["verdict"], "inconclusive");
    assert_eq!(judged.result["reason"], "not_read", "{}", judged.result);
    // The disk was read, so the report is there.
    let counts = &judged.steps[0]["audit"]["counts"];
    assert_eq!(
        (&counts["not_answered"], &counts["fail"]),
        (&json!(1), &json!(0))
    );
    assert_eq!(judged.steps[0]["audit"]["open"][0]["exam"], "missed");
}

#[test]
fn a_reader_that_breaks_is_no_conclusion_on_the_disk() {
    let bench = Bench::with("audit-broken", |config| {
        config.reader.limit = Duration::from_millis(300);
    });
    let (target, boots) = TARGETS[0];
    bench.check(target, &format!("  - audit: {{}}\n{boots}"));
    for (trouble, words) in [
        (Trouble::NoStart, "did not start: "),
        (Trouble::Hangs, "was not done within 0 s and was stopped"),
        (
            Trouble::Dies,
            "the last it printed: Kernel panic - not syncing: ",
        ),
        (Trouble::Torn, "ended with "),
        (Trouble::Boasts, "ended with "),
        (
            Trouble::Unreadable,
            "the disk was not read: no partition holds a root file system",
        ),
        (Trouble::Empty, "answered without a report"),
        (Trouble::Garbled, "is not a report"),
    ] {
        bench.trouble(trouble);
        let judged = bench.judged();
        let step = &judged.steps[0];
        assert_eq!(
            judged.result["verdict"], "inconclusive",
            "{}",
            judged.result
        );
        assert_eq!(judged.result["reason"], "not_read", "{trouble:?}: {step}");
        assert_eq!(step["reason"], "not_read", "{step}");
        let detail = step["detail"].as_str().unwrap();
        assert!(detail.contains(words), "{trouble:?}: {detail}");
        assert!(!detail.contains('\u{1b}'), "{detail:?}");
        assert!(step.get("audit").is_none_or(Value::is_null), "{step}");
        // It says nothing of the target: that was started and looked at.
        assert_eq!(judged.steps[2]["verdict"], "pass", "{trouble:?}");
        let names = judged.names("steps/1/audit");
        assert!(
            names.contains(&"steps/1/audit/reader.json".to_string()),
            "{names:?}"
        );
        assert!(judged.names("").iter().all(|name| name != "audit.json"));
        let broken = &judged.json("steps/1/audit/reader.json")["broken"];
        assert_eq!(
            names.contains(&"steps/1/audit/error.json".to_string()),
            trouble == Trouble::Unreadable
        );
        assert_eq!(
            broken.is_string(),
            matches!(
                trouble,
                Trouble::NoStart | Trouble::Hangs | Trouble::Dies | Trouble::Torn | Trouble::Boasts
            ),
            "{trouble:?}: {broken}"
        );
        // The same in a self-test.
        let tested = bench.tested();
        assert_eq!(tested["reason"], "not_read", "{trouble:?}: {tested}");
    }
}

#[test]
fn cancelling_stops_the_reader() {
    let bench = Bench::new("audit-cancel");
    let (target, boots) = TARGETS[0];
    bench.check(target, &format!("  - audit: {{}}\n{boots}"));
    for method in ["verify.run", "check.run"] {
        bench.trouble(Trouble::Hangs);
        let before = bench
            .reader
            .with(|state| (state.launched.len(), state.stopped));
        let job = bench.start(method);
        assert!(wait_until(Duration::from_secs(20), || {
            bench.launched() > before.0
        }));
        // Its memory is counted, and it is no machine of the workspace's.
        let occupants = bench.occupants();
        assert!(
            occupants.contains(&format!("reader:{job}")),
            "{method}: {occupants}"
        );
        result(&bench.client.call("job.cancel", json!({"job": job})));
        let ended = bench.ended(&job);
        assert_eq!(ended["state"], "cancelled", "{method}: {ended}");
        assert_eq!(ended["result"]["reason"], "cancelled", "{ended}");
        assert_eq!(
            bench.reader.with(|state| state.stopped),
            before.1 + 1,
            "{method}"
        );
    }
}

/// Said before anything starts: no job, no machine, no evidence.
#[test]
fn what_cannot_be_looked_at_is_refused_at_once() {
    let bench = Bench::new("audit-refused");
    let both = ["check.run", "verify.run"];

    // The declaration: not there, not one, and one with mistakes.
    bench.check("peer.yaml", "  - audit: {system: none.yaml}\n");
    for method in both {
        let error = bench.refused(method, "SYSEMBLE_NOT_FOUND");
        assert!(
            error["message"].as_str().unwrap().contains("none.yaml"),
            "{error}"
        );
    }
    bench.check("peer.yaml", "  - audit: {system: wrong.yaml}\n");
    for (text, words) in [
        ("name: x\n", "apiVersion"),
        ("apiVersion: sysemble.dev/system/v1\nname: x\nprots: [1]\n", "prots"),
        (
            "apiVersion: sysemble.dev/system/v1\nname: x\nports: [0]\naccept: [{rule: none, because: x}]\n",
            "ports: 0 is not a port; accept[0].rule: ",
        ),
    ] {
        bench.write("wrong.yaml", text);
        for method in both {
            let error = bench.refused(method, "SYSEMBLE_INVALID_ARGUMENT");
            let message = error["message"].as_str().unwrap();
            assert!(message.starts_with("steps[0].audit.system: `wrong.yaml`"), "{message}");
            assert!(message.contains(words), "{message}");
            assert!(error["next"].as_str().unwrap().contains("sysemble validate"));
        }
    }

    // The disk: only a raw one can be looked at.
    bench.check("peer.yaml", "  - audit: {}\n");
    let mut iso = vec![0u8; 64 * 1024];
    iso[0x8001..0x8006].copy_from_slice(b"CD001");
    let mut qcow2 = DISK.to_vec();
    qcow2[..4].copy_from_slice(b"QFI\xfb");
    let mut vmdk = DISK.to_vec();
    vmdk[..4].copy_from_slice(b"KDMV");
    let mut vhdx = DISK.to_vec();
    vhdx[..8].copy_from_slice(b"vhdxfile");
    for (bytes, name) in [
        (qcow2, "qcow2"),
        (vmdk, "VMDK"),
        (vhdx, "VHDX"),
        (iso, "ISO 9660"),
    ] {
        bench.write("out/disk.img", bytes);
        for method in both {
            let error = bench.refused(method, "SYSEMBLE_INVALID_ARGUMENT");
            let text = error.to_string();
            assert!(
                text.to_lowercase().contains(&name.to_lowercase()),
                "{method}: {text}"
            );
        }
    }
    bench.write("out/disk.img", DISK);

    // No image of a reader on this host.
    let there = bench.image_dir();
    let away = bench.home().join("away");
    fs::rename(&there, &away).unwrap();
    for method in both {
        let error = bench.refused(method, "SYSEMBLE_HOST_UNSUPPORTED");
        let message = error["message"].as_str().unwrap();
        for part in [
            format!("`{}`", image::KIND.reference()),
            there.display().to_string(),
            bench.home().join("images").display().to_string(),
        ] {
            assert!(message.contains(&part), "{message}");
        }
        assert!(error["next"]
            .as_str()
            .unwrap()
            .contains(image::BUILD_SCRIPT));
    }
    // One that is for another machine, and one of another version.
    fs::rename(&away, &there).unwrap();
    for (extra, words) in [
        (json!({"arch": "amd64"}), "for x86_64 hosts"),
        (json!({"version": "9.0.0"}), "9.0.0"),
        (json!({"protocol": 9}), "protocol 9"),
    ] {
        write_reader_image(&there, 6, extra);
        let error = bench.refused("verify.run", "SYSEMBLE_HOST_UNSUPPORTED");
        assert!(
            error["message"].as_str().unwrap().contains(words),
            "{error}"
        );
    }
    assert_eq!(bench.launched(), 0);
    bench.nothing_left();
    assert!(!bench.home().join("evidence/e1").exists());
}

/// The disk of the image is not the one its manifest names: found when it is
/// taken, and no fault of the disk that is judged.
#[test]
fn an_image_that_is_not_what_its_manifest_says_is_not_started() {
    let bench = Bench::new("audit-other-image");
    fs::write(bench.image_dir().join("reader.img"), [9u8; 4096]).unwrap();
    bench.check("peer.yaml", "  - audit: {}\n");
    let job = bench.ended(&bench.start("verify.run"));
    assert_eq!(job["state"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "SYSEMBLE_INTERNAL", "{job}");
    assert!(job["error"]["message"]
        .as_str()
        .unwrap()
        .contains("is not the one its manifest names"));
    assert_eq!(bench.launched(), 0);
    assert!(!bench.home().join("evidence/e1").exists());
}

/// Its memory is in the budget like that of every machine the runtime
/// starts, and asked for before there is a job.
#[test]
fn without_room_for_a_reader_there_is_no_job() {
    let bench = Bench::with("audit-budget", |config| {
        // The workspace has 4096 MB of it.
        config.limits.max_memory_mb = 4096 + reader::MEMORY_MB - 1;
    });
    bench.check("peer.yaml", "  - audit: {}\n");
    for method in ["check.run", "verify.run"] {
        let error = bench.refused(method, "SYSEMBLE_BUDGET_EXCEEDED");
        let message = error["message"].as_str().unwrap();
        let needed = format!("would become {} MiB", 4096 + reader::MEMORY_MB);
        assert!(message.contains(&needed), "{method}: {message}");
    }
    assert_eq!(bench.launched(), 0);
}
