//! `audit.run` and `audit.rules` through the socket (docs/plan/AU-contract.md,
//! items 5 to 9 and 17), on a stand-in reader: what comes back, what is
//! refused, and that nothing stays behind, not even after the runtime was
//! killed.

mod audit_support;
mod install_support;
mod support;
mod val_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use audit_support::*;
use serde_json::{json, Value};
use support::*;
use sysemble_api::{AuditRulesResult, AuditRunResult, Lang};
use sysemble_runtime::target::peer::fake::FakePeerHost;
use sysemble_runtime::target::peer::reader::fake::{finding, FakeReaderHost, Trouble};
use sysemble_runtime::target::peer::reader::{self, image};

fn asked(change: Value) -> Value {
    let mut params = json!({"env": "dev", "image": "out/disk.img"});
    for (field, value) in change.as_object().unwrap() {
        params[field] = value.clone();
    }
    params
}

/// The job of `audit.run`, begun.
fn begin(bench: &Bench, change: Value) -> String {
    let started = bench.client.call("audit.run", asked(change));
    result(&started)["job"].as_str().unwrap().to_string()
}

fn look(bench: &Bench, change: Value) -> Value {
    bench.ended(&begin(bench, change))
}

#[test]
fn a_look_brings_the_report_and_leaves_nothing() {
    let bench = Bench::new("audit-run");
    bench.reader.finds(|report| {
        finding(
            report,
            "one-root-account",
            &[("toor", None), ("admin", Some("the old name"))],
        );
        report
            .limits
            .push("Partition 3 was not looked at.".to_string());
    });
    let job = look(
        &bench,
        json!({"system": "system.yaml", "draft": true, "findings": true}),
    );
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["exit_code"], 1);
    let said = job["result"].clone();
    // It is what the interface promises, in every field.
    let typed: AuditRunResult = serde_json::from_value(said.clone()).unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), said);
    let report = &said["report"];
    let mut rest = said.clone();
    // One a line, each with its rule.
    let list = said["findings"].as_str().unwrap();
    let list: Vec<Value> = list
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let rules = list.iter().map(|one| one["rule"].as_str().unwrap());
    assert_eq!(
        rules.collect::<Vec<_>>(),
        ["one-root-account", "one-root-account"]
    );
    for field in ["report", "statement", "findings"] {
        rest.as_object_mut().unwrap().remove(field);
    }
    let all = report["rules"].as_array().unwrap().len();
    assert_eq!(
        rest,
        json!({
            "image": "out/disk.img", "verdict": "fail", "reason": null, "fail_on": "medium",
            "detail": "does not hold: one-root-account (high): toor",
            "counts": {"pass": all - 1, "fail": 1, "not_applicable": 0, "not_answered": 0,
                "unexamined": 0},
            "draft": {"apiVersion": "sysemble.dev/system/v1", "name": "Fieldbox",
                "accounts": {"root": {"uid": 0, "login": "password"}}, "ports": [23]},
            "reader": {"name": image::IMAGE_NAME, "version": image::IMAGE_VERSION,
                "sha256": sha256(&[6u8; 4096])},
        })
    );
    let rule = &rules_of(report)["one-root-account"];
    assert_eq!(rule["accepted"], 1);
    assert_eq!(rule["findings"][1]["accepted"], "the old name");
    assert_eq!(report["limits"][0], "Partition 3 was not looked at.");
    assert_eq!(said["statement"], sysemble_api::AUDIT_STATEMENT);

    let (jobs, looked_at) = bench
        .reader
        .with(|state| (state.jobs.clone(), state.looked_at.clone()));
    assert_eq!(looked_at, [sha256(DISK)]);
    assert!(jobs[0].exam && jobs[0].draft && jobs[0].openscap.is_none());
    assert_eq!(jobs[0].system.as_ref().unwrap().name, "Fieldbox");
    // The file of the person's is as it was, and there is no evidence.
    assert_eq!(
        fs::read(bench.fixture.repo.join("out/disk.img")).unwrap(),
        DISK
    );
    let listed = bench.client.call("evidence.list", json!({}));
    assert_eq!(result(&listed)["evidence"], json!([]), "{listed}");
    // One line of the history says who asked for a look at what.
    let rows: Vec<Value> = oplog(bench.home())
        .into_iter()
        .filter(|row| row["method"] == "audit.run")
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0]["summary"]
        .as_str()
        .unwrap()
        .contains("out/disk.img"));
}

#[test]
fn what_is_left_out_is_left_out() {
    let bench = Bench::new("audit-run-options");
    let job = look(
        &bench,
        json!({"exam": false, "openscap": {"profile": "cis"}}),
    );
    // Without an exam nothing stands behind a pass.
    assert_eq!(job["exit_code"], 2, "{job}");
    let said = &job["result"];
    assert_eq!(said["verdict"], "inconclusive");
    assert_eq!(said["detail"], "cannot be relied on: no rule was examined");
    assert_eq!(said["draft"], Value::Null);
    assert_eq!(said["findings"], Value::Null);
    assert_eq!(said["report"]["openscap"]["profile"], "cis");
    assert_eq!(said["report"]["rules"][0]["exam"], "not_examined");
    let taken = bench.reader.with(|state| state.jobs[0].clone());
    assert!(!taken.exam && !taken.draft && taken.system.is_none() && taken.draw.is_none());

    // A number somebody names is the one that is drawn with.
    let job = look(&bench, json!({"draw": "2026-12-26 04:20"}));
    let drawn = &job["result"]["report"]["exam"]["draw"];
    assert_eq!(drawn, "2026-12-26 04:20", "{job}");

    // A rule of others that has to pass, and does not.
    let must = json!({"openscap": {"must_pass": ["package_telnetd_removed"]}});
    let job = look(&bench, must);
    assert_eq!(job["exit_code"], 1, "{job}");
    assert_eq!(
        job["result"]["detail"],
        "does not hold: package_telnetd_removed (must_pass) failed"
    );
    write_reader_image(&bench.image_dir(), 6, json!({}));
    let refused = bench.client.call(
        "audit.run",
        asked(json!({"openscap": {"must_pass": ["package_telnetd_removed"]}})),
    );
    assert_eq!(error_code(&refused), "SYSEMBLE_HOST_UNSUPPORTED");
    assert!(refused.to_string().contains("--with-openscap"), "{refused}");
}

/// A disk that cannot be read is a result, not a failed job: exit code 2.
#[test]
fn a_look_that_came_to_nothing_says_why() {
    let bench = Bench::with("audit-run-broken", |config| {
        config.reader.limit = Duration::from_millis(300);
    });
    for (trouble, words) in [
        (Trouble::NoStart, "did not start: "),
        (Trouble::Hangs, "and was stopped"),
        (Trouble::Dies, "Kernel panic"),
        (Trouble::Torn, "the reader machine ended with "),
        (Trouble::Unreadable, "no partition holds a root file system"),
        (Trouble::Garbled, "is not a report"),
    ] {
        bench.trouble(trouble);
        let job = look(&bench, json!({"draft": true}));
        assert_eq!(job["state"], "succeeded", "{trouble:?}: {job}");
        assert_eq!(job["exit_code"], 2, "{trouble:?}: {job}");
        let said = &job["result"];
        assert_eq!(said["reason"], "not_read", "{trouble:?}: {said}");
        let detail = said["detail"].as_str().unwrap();
        assert!(
            detail.starts_with("the disk was not read: ") && detail.contains(words),
            "{trouble:?}: {detail}"
        );
        for field in ["report", "counts", "draft", "findings"] {
            assert_eq!(said[field], Value::Null, "{trouble:?}: {field}");
        }
        serde_json::from_value::<AuditRunResult>(said.clone()).unwrap();
        // The end of the console is in the job's log, for a person.
        if trouble == Trouble::Dies {
            let id = job["job"].as_str().unwrap();
            let logs = bench
                .client
                .call("job.logs", json!({"job": id, "tail": 50}));
            let text = result(&logs)["stdout"].as_str().unwrap();
            assert!(
                text.contains("reader: Kernel panic - not syncing"),
                "{text}"
            );
            assert!(!text.contains('\u{1b}'), "{text:?}");
        }
    }
}

#[test]
fn cancelling_stops_the_reader_and_frees_its_memory() {
    let bench = Bench::with("audit-run-cancel", |config| {
        // Room for one reader beside the workspace.
        config.limits.max_memory_mb = 4096 + reader::MEMORY_MB;
    });
    bench.trouble(Trouble::Hangs);
    let job = begin(&bench, json!({}));
    bench.a_reader_runs();
    let second = bench.client.call("audit.run", asked(json!({})));
    assert_eq!(error_code(&second), "SYSEMBLE_BUDGET_EXCEEDED", "{second}");
    assert!(
        error_message(&second).contains(&format!("reader:{job}")),
        "{second}"
    );
    assert!(
        second["error"]["next"]
            .as_str()
            .unwrap()
            .contains(&reader::MEMORY_MB.to_string()),
        "{second}"
    );
    result(&bench.client.call("job.cancel", json!({"job": job})));
    let ended = bench.ended(&job);
    assert_eq!(ended["state"], "cancelled", "{ended}");
    assert_eq!(ended["error"]["code"], "SYSEMBLE_CANCELLED", "{ended}");
    assert_eq!(ended["result"]["reason"], "cancelled", "{ended}");
    assert_eq!(bench.reader.with(|state| state.stopped), 1);
    bench.trouble(Trouble::None);
    assert_eq!(look(&bench, json!({}))["exit_code"], 0);
}

#[test]
fn what_cannot_be_looked_at_is_refused_before_there_is_a_job() {
    let bench = Bench::new("audit-run-refused");
    let refused = |change: Value, code: &str, words: &str| {
        let frame = bench.client.call("audit.run", asked(change));
        assert_eq!(error_code(&frame), code, "{frame}");
        assert!(frame.to_string().contains(words), "{words}: {frame}");
    };
    let invalid = "SYSEMBLE_INVALID_ARGUMENT";
    refused(
        json!({"image": "/etc/passwd"}),
        invalid,
        "must be a path under /work",
    );
    refused(
        json!({"image": "../disk.img"}),
        invalid,
        "must be a path under /work",
    );
    refused(json!({"image": "none.img"}), invalid, "none.img");
    refused(
        json!({"image": "local:No Name"}),
        invalid,
        "does not name a local image",
    );
    refused(json!({"image": "local:none"}), "SYSEMBLE_NOT_FOUND", "none");
    refused(
        json!({"system": "none.yaml"}),
        "SYSEMBLE_NOT_FOUND",
        "none.yaml",
    );
    refused(json!({"openscap": false}), invalid, "openscap");
    refused(json!({"draw": "1\n2"}), invalid, "/params/draw: ");
    refused(json!({"no_such_field": 1}), invalid, "no_such_field");
    bench.write(
        "wrong.yaml",
        "apiVersion: sysemble.dev/system/v2\nname: x\n",
    );
    refused(
        json!({"system": "wrong.yaml"}),
        invalid,
        "system: `wrong.yaml` is not a declaration",
    );
    // Through a link that leads out of the shared directory: neither.
    std::os::unix::fs::symlink("/etc/passwd", bench.fixture.repo.join("link.yaml")).unwrap();
    refused(
        json!({"system": "link.yaml"}),
        "SYSEMBLE_NOT_FOUND",
        "link.yaml",
    );
    let mut qcow2 = DISK.to_vec();
    qcow2[..4].copy_from_slice(b"QFI\xfb");
    bench.write("disk.qcow2", qcow2);
    refused(json!({"image": "disk.qcow2"}), invalid, "qemu-img convert");
    let mut iso = vec![0u8; 64 * 1024];
    iso[0x8001..0x8006].copy_from_slice(b"CD001");
    bench.write("live.iso", iso);
    refused(json!({"image": "live.iso"}), invalid, "is an ISO 9660 disc");
    bench.write("short.img", [1u8; 100]);
    refused(json!({"image": "short.img"}), invalid, "short.img");
    fs::rename(bench.image_dir(), bench.home().join("away")).unwrap();
    refused(json!({}), "SYSEMBLE_HOST_UNSUPPORTED", image::BUILD_SCRIPT);
    assert_eq!(bench.launched(), 0);
    let jobs = bench.client.call("job.list", json!({}));
    assert!(!result(&jobs).to_string().contains("audit.run"), "{jobs}");
}

/// The disk is a file of the shared directory, and the reader a machine of
/// its own: the workspace need not run, and what becomes of it meanwhile does
/// not end the look.
#[test]
fn the_workspace_need_not_run() {
    let bench = Bench::new("audit-run-stopped");
    bench.trouble(Trouble::Hangs);
    let job = begin(&bench, json!({}));
    bench.a_reader_runs();
    let down = bench.client.call("env.down", json!({"env": "dev"}));
    assert!(down.get("error").is_none(), "{down}");
    let status = bench.client.call("job.status", json!({"job": job}));
    assert_eq!(result(&status)["state"], "running", "{status}");
    result(&bench.client.call("job.cancel", json!({"job": job})));
    let ended = bench.client.wait_job(&job, 60);
    assert_eq!(result(&ended)["state"], "cancelled", "{ended}");

    bench.trouble(Trouble::None);
    let job = begin(&bench, json!({}));
    let done = bench.client.wait_job(&job, 60);
    assert_eq!(result(&done)["result"]["verdict"], "pass", "{done}");
}

/// The app and an agent ask in their own language; no workspace is needed.
#[test]
fn the_rules_are_told_in_the_language_of_the_one_who_asks() {
    let bench = Bench::on(Fixture::new("audit-rules"), false, |_| {});
    for (lang, name) in [(Lang::En, "en"), (Lang::Zh, "zh")] {
        let frame = bench.client.call_in_lang("audit.rules", json!({}), name);
        let told: AuditRulesResult = serde_json::from_value(result(&frame).clone()).unwrap();
        assert_eq!(told, AuditRulesResult::in_language(lang), "{name}");
    }
    assert!(oplog(bench.home())
        .iter()
        .all(|row| row["method"] != "audit.rules"));
}

/// A system that was installed here is looked at by its name.
#[test]
fn a_local_image_is_looked_at_as_it_is() {
    let host = FakeReaderHost::new(Arc::new(FakePeerHost::new()));
    let bench = install_support::Bench::with("audit-local", &|config| {
        write_reader_image(&config.home.join("reader-image"), 6, json!({}));
        config.reader.image_dir = Some(config.home.join("reader-image"));
        config.peer_host = Some(Arc::new(host.clone()));
    });
    bench.up("dev", json!({}));
    let (_, disk) = bench.image("deb");
    let started = bench
        .call("audit.run", json!({"env": "dev", "image": "local:deb"}))
        .unwrap();
    let job = bench.client.wait_job(started["job"].as_str().unwrap(), 60);
    let said = &result(&job)["result"];
    assert_eq!(said["verdict"], "pass", "{job}");
    assert_eq!(said["image"], "local:deb");
    assert_eq!(host.with(|state| state.looked_at.clone()), [sha256(&disk)]);
    let kept = bench.home().join("local-images/deb/disk.img");
    assert_eq!(fs::read(kept).unwrap(), disk);

    // As a check's target, both ways.
    bench.share(
        "target.yaml",
        "apiVersion: sysemble.dev/target/v1\nimage: local:deb\narch: aarch64\nbackend: peer\nmemory_mb: 512\nnetwork: none\n",
    );
    bench.share(
        "check.yaml",
        "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - audit: {}\n",
    );
    for method in ["check.run", "verify.run"] {
        let started = bench
            .call(method, json!({"env": "dev", "file": "check.yaml"}))
            .unwrap();
        let job = bench.client.wait_job(started["job"].as_str().unwrap(), 60);
        assert_eq!(result(&job)["result"]["verdict"], "pass", "{method}: {job}");
    }
    assert_eq!(
        host.with(|state| state.looked_at.clone()),
        vec![sha256(&disk); 3]
    );
}

fn runner_dirs(home: &Path) -> Vec<PathBuf> {
    fs::read_dir(home.join("runners"))
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

/// Item 5: used once and thrown away, also when the runtime was killed while
/// the reader was at work.
#[test]
fn what_a_killed_runtime_left_of_a_look_is_gone_at_the_next_start() {
    use std::process::{Command, Stdio};

    let marker = std::env::temp_dir().join(format!("sysemble-audit-{}.json", std::process::id()));
    let _ = fs::remove_file(&marker);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_runtime_with_a_look_that_does_not_end",
            "--nocapture",
        ])
        .env("SYSEMBLE_AUDIT_CRASH_MARKER", &marker)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let begun = wait_until(Duration::from_secs(60), || marker.is_file());
    let killed = child.kill();
    let _ = child.wait();
    assert!(begun, "the child runtime never had a reader");
    killed.unwrap();
    let said: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    let _ = fs::remove_file(&marker);
    let home = PathBuf::from(said["home"].as_str().unwrap());
    let left = runner_dirs(&home);
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].join("judged").is_dir(), "{left:?}");

    let bench = Bench::on(Fixture::adopt(home), true, |_| {});
    assert!(wait_until(Duration::from_secs(30), || {
        bench.client.call("hello", json!({}))["result"]["ready"] == true
    }));
    assert_eq!(runner_dirs(bench.home()), Vec::<PathBuf>::new());
    let job = bench.client.call("job.status", json!({"job": said["job"]}));
    assert_eq!(result(&job)["state"], "interrupted", "{job}");
}

/// The other half of the test above: killed by it.
#[test]
fn a_runtime_with_a_look_that_does_not_end() {
    let Some(marker) = std::env::var_os("SYSEMBLE_AUDIT_CRASH_MARKER") else {
        return;
    };
    let marker = PathBuf::from(marker);
    let bench = Bench::new("audit-run-killed");
    bench.trouble(Trouble::Hangs);
    let job = begin(&bench, json!({}));
    bench.a_reader_runs();
    let said = json!({"home": bench.home(), "job": job});
    let written = marker.with_extension("tmp");
    fs::write(&written, said.to_string()).unwrap();
    fs::rename(&written, &marker).unwrap();
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}
