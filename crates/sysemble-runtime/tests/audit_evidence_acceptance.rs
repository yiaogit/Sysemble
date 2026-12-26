//! What a look at a disk leaves, through the socket (docs/plan/AU-contract.md,
//! items 12 and 16 to 18): with several targets, several executions and a
//! matrix, with the ready-made rules of OpenSCAP, and as a bundle that is
//! handed on. On stand-in machines.

mod audit_support;
mod support;
mod val_support;

use std::fs;

use audit_support::*;
use serde_json::{json, Value};
use support::*;
use sysemble_audit::report::{Exam, Outcome};
use sysemble_runtime::target::peer::reader::fake::finding;
use sysemble_runtime::target::peer::reader::image;

const LOGIN: &str = "access:\n  ssh:\n    user: root\n    password: test-only-password\n";
const ONE: &[u8] = &[1u8; 4096];
const TWO: &[u8] = &[2u8; 4096];

/// Targets `one` and `two`, each with a disk of its own.
fn two_disks(tag: &str) -> Bench {
    let bench = Bench::new(tag);
    for (name, disk) in [("one", ONE), ("two", TWO)] {
        let file = format!("out/{name}.img");
        bench.write(&file, disk);
        bench.emulated.set_work_file(&format!("/work/{file}"), disk);
        bench.write(
            &format!("{name}.yaml"),
            format!("apiVersion: sysemble.dev/target/v2\nimage: {file}\narch: x86_64\nmemory_mb: 256\n{LOGIN}"),
        );
    }
    bench
}

fn looked_at(bench: &Bench) -> Vec<String> {
    bench.reader.with(|state| state.looked_at.clone())
}

#[test]
fn several_targets_and_several_executions_have_a_report_each() {
    let bench = two_disks("audit-several");
    bench.write(
        "check.yaml",
        "apiVersion: sysemble.dev/check/v2\nrepeat: 2\ntargets: {one: one.yaml, two: two.yaml}\nsteps:\n  - audit: {target: two, system: system.yaml}\n  - audit: {target: one}\n  - boot: {target: one}\n",
    );
    let judged = bench.judged();
    assert_eq!(judged.result["verdict"], "pass", "{}", judged.result);
    assert_eq!(
        looked_at(&bench),
        [TWO, ONE, TWO, ONE].map(sha256),
        "each target's own disk, once in every execution"
    );
    for run in 1..=2 {
        let steps = &judged.manifest["runs"][run - 1]["steps"];
        for (index, target) in [(0, "two"), (1, "one")] {
            let record = &steps[index]["audit"];
            let file = format!("run-{run}/audit.{target}.json");
            assert_eq!(record["file"], json!(file));
            let bytes = judged.bytes(&file);
            assert_eq!(record["sha256"], json!(sha256(&bytes)));
            let step = index + 1;
            assert!(judged
                .names(&format!("steps/run-{run}/{step}/audit"))
                .contains(&format!("steps/run-{run}/{step}/audit/reader.json")));
        }
        assert_eq!(steps[0]["audit"]["declared"], "Fieldbox 0.3");
        assert_eq!(steps[1]["audit"]["declared"], Value::Null);
    }
    assert!(judged.names("").iter().all(|name| name != "audit.json"));

    // The page shows each target's disk once.
    let place = TempHome::new("audit-out");
    let out = place.path().join("bundle");
    let export = json!({"id": judged.id, "out": out, "lang": "en"});
    result(&bench.client.call("evidence.export", export));
    let page = fs::read_to_string(out.join("report.html")).unwrap();
    assert_eq!(page.matches(">Partition table ").count(), 2, "{page}");
    assert!(page.contains("evidence/run-1/audit.one.json"));

    // In a self-test the report goes with the result, once for each disk:
    // every execution has the same one before it.
    let tested = bench.tested();
    for (run, there) in [(0, true), (1, false)] {
        let steps = &tested["runs"][run]["steps"];
        for index in 0..2 {
            let record = &steps[index]["audit"];
            assert_eq!(record["report"].is_object(), there, "{run} {index}");
            assert_eq!(record["counts"]["fail"], 0);
        }
    }
}

/// A matrix may give a target one disk after the other: each is taken and
/// looked at, and one that cannot be looked at is told before anything runs.
#[test]
fn every_disk_of_a_matrix_is_looked_at() {
    let bench = two_disks("audit-matrix");
    let check = "apiVersion: sysemble.dev/check/v2\ntargets: {vm: one.yaml}\nmatrix:\n  vm.image: [out/one.img, out/two.img]\nsteps:\n  - audit: {}\n";
    bench.write("check.yaml", check);
    let job = bench.ended(&bench.start("verify.run"));
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(looked_at(&bench), [ONE, TWO].map(sha256), "{job}");

    let mut qcow2 = TWO.to_vec();
    qcow2[..4].copy_from_slice(b"QFI\xfb");
    bench.write("out/two.img", qcow2);
    let error = bench.refused("verify.run", "SYSEMBLE_INVALID_ARGUMENT");
    assert!(error["message"].as_str().unwrap().contains("out/two.img"));
    assert_eq!(looked_at(&bench).len(), 2);
}

/// Item 12: an extra that runs when it is asked for, is recorded, and takes
/// part in the result where the check names a rule of it.
#[test]
fn the_ready_made_rules_run_when_they_are_asked_for() {
    let bench = Bench::new("audit-openscap");
    let look = |audit: &str| {
        bench.check("peer.yaml", &format!("  - audit: {audit}\n"));
        bench.judged()
    };
    let last_job = || {
        bench
            .reader
            .with(|state| state.jobs.last().unwrap().clone())
    };

    // One of its rules fails in the stand-in: that is recorded, no more.
    let judged = look("{openscap: {}}");
    assert_eq!(judged.result["verdict"], "pass", "{}", judged.result);
    assert_eq!(last_job().openscap.unwrap().profile, None);
    assert_eq!(
        judged.steps[0]["audit"]["openscap"],
        json!({
            "content": "ssg-linux-general-ds.xml", "content_version": "0.1.80",
            "profile": "general",
            "counts": {"pass": 1, "fail": 1, "not_applicable": 0, "not_answered": 0, "unexamined": 0},
        })
    );
    assert_eq!(
        judged.names("steps/1/audit/openscap"),
        [
            "steps/1/audit/openscap/arf.xml.gz",
            "steps/1/audit/openscap/results.txt",
        ]
    );
    assert_eq!(
        judged.result["limitations"]
            .to_string()
            .matches("OpenSCAP")
            .count(),
        0
    );

    for (audit, verdict, detail) in [
        (
            "{openscap: {profile: cis_level1_server, must_pass: [accounts_no_uid_except_zero]}}",
            "pass",
            "1 of must_pass hold",
        ),
        (
            "{openscap: {must_pass: [package_telnetd_removed]}}",
            "fail",
            "package_telnetd_removed (must_pass) failed",
        ),
        (
            "{openscap: {must_pass: [no_such_rule]}}",
            "inconclusive",
            "no_such_rule (must_pass) is not in what was evaluated",
        ),
    ] {
        let judged = look(audit);
        assert_eq!(
            judged.result["verdict"], verdict,
            "{audit}: {}",
            judged.result
        );
        let said = judged.steps[0]["detail"].as_str().unwrap();
        assert!(said.contains(detail), "{said}");
    }
    bench.reader.finds(|report| {
        let openscap = report.openscap.as_mut().unwrap();
        openscap.rules[0].outcome = Outcome::NotApplicable;
        openscap.rules[1].outcome = Outcome::NotAnswered;
        openscap.rules[1].exam = Exam::Missed;
    });
    let judged =
        look("{openscap: {must_pass: [accounts_no_uid_except_zero, package_telnetd_removed]}}");
    assert_eq!(judged.result["reason"], "not_read", "{}", judged.result);
    let said = judged.steps[0]["detail"].as_str().unwrap();
    assert!(
        said.contains(
            "accounts_no_uid_except_zero (must_pass) is `not_applicable`, which is no pass"
        ) && said.contains(
            "package_telnetd_removed (must_pass) did not notice the defect planted for it"
        ),
        "{said}"
    );

    // The names are looked at before anything starts.
    for (openscap, words) in [
        (
            "{profile: xccdf_org.ssgproject.content_profile_cis}",
            "write `cis`, without the prefix",
        ),
        ("{must_pass: [a, a]}", "is written twice"),
        ("false", "a map"),
    ] {
        bench.check(
            "peer.yaml",
            &format!("  - audit: {{openscap: {openscap}}}\n"),
        );
        let error = bench.refused("verify.run", "SYSEMBLE_INVALID_ARGUMENT");
        assert!(
            error["message"].as_str().unwrap().contains(words),
            "{error}"
        );
    }
}

/// An image may be without OpenSCAP: the rules of our own are all in it.
#[test]
fn an_image_without_openscap_does_everything_else() {
    let bench = Bench::new("audit-plain-image");
    write_reader_image(&bench.image_dir(), 6, json!({}));
    bench.reader.finds(|report| {
        if report.openscap.take().is_some() {
            report
                .limits
                .push("There is no OpenSCAP in this image.".to_string());
        }
    });
    bench.check("peer.yaml", "  - audit: {}\n");
    assert_eq!(bench.judged().result["verdict"], "pass");
    // Asked for and not there: the result says so.
    bench.check("peer.yaml", "  - audit: {openscap: {}}\n");
    let judged = bench.judged();
    assert_eq!(judged.result["verdict"], "pass", "{}", judged.result);
    let limitations = judged.result["limitations"].as_array().unwrap();
    assert!(
        limitations.iter().any(|one| one
            .as_str()
            .unwrap()
            .contains("OpenSCAP was asked for and evaluated nothing")),
        "{limitations:?}"
    );
    // A rule of it has to pass: no look with this image could come to that.
    bench.check("peer.yaml", "  - audit: {openscap: {must_pass: [x]}}\n");
    let launched = bench.launched();
    for method in ["check.run", "verify.run"] {
        let error = bench.refused(method, "SYSEMBLE_HOST_UNSUPPORTED");
        let next = error["next"].as_str().unwrap();
        assert!(
            next.contains(&format!("{} --with-openscap", image::BUILD_SCRIPT)),
            "{method}: {error}"
        );
    }
    assert_eq!(bench.launched(), launched);
}

/// The evidence goes as a folder to somebody who has none of this: it holds
/// together, and what was changed in it is found.
#[test]
fn a_bundle_holds_the_report_and_shows_a_change_of_it() {
    let bench = Bench::new("audit-bundle");
    bench.reader.finds(|report| {
        finding(report, "one-root-account", &[("toor<b>", None)]);
    });
    bench.check("peer.yaml", "  - audit: {system: system.yaml}\n");
    let judged = bench.judged();
    assert_eq!(judged.result["verdict"], "fail");
    let place = TempHome::new("audit-out");
    let out = place.path().join("bundle");
    let export = json!({"id": judged.id, "out": out, "lang": "zh"});
    result(&bench.client.call("evidence.export", export));
    let checked = sysemble_verify::check(&out, None);
    assert!(
        checked.holds(),
        "{}",
        checked.render(sysemble_verify::Lang::En)
    );
    let page = fs::read_to_string(out.join("report.html")).unwrap();
    for part in ["从外面看系统的盘", "toor&lt;b&gt;", "不等于系统安全"] {
        assert!(page.contains(part), "{part}");
    }
    let file = out.join("evidence/audit.json");
    assert_eq!(fs::read(&file).unwrap(), judged.bytes("audit.json"));
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replace("toor", "root")).unwrap();
    assert!(!sysemble_verify::check(&out, None).holds());

    // And here, where it was made.
    let kept = judged.dir.join("audit.json");
    let status = std::process::Command::new("chmod")
        .arg("u+w")
        .arg(&kept)
        .status()
        .unwrap();
    assert!(status.success());
    fs::write(&kept, text.replace("toor", "root")).unwrap();
    let verified = bench
        .client
        .call("evidence.verify", json!({"id": judged.id}));
    assert_eq!(error_code(&verified), "SYSEMBLE_INTEGRITY", "{verified}");
}
