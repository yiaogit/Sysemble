//! `sysemble audit` against a scripted runtime: what is asked for, how the
//! answer is waited for and shown, and the draft this command line writes.

mod common;

use std::fs;
use std::path::Path;

use common::*;
use serde_json::{json, Value};

/// One rule with two places, the rest of the catalogue left out: what is not
/// there was not answered, but this command line does not judge.
fn look(verdict: &str, reason: Option<&str>, draft: Value) -> Value {
    json!({
        "image": "out/disk.raw", "verdict": verdict, "reason": reason,
        "detail": "does not hold: one-root-account (high): toor", "fail_on": "medium",
        "counts": {"pass": 0, "fail": 1, "not_applicable": 0, "not_answered": 0, "unexamined": 0},
        "report": {
            "version": 1,
            "disk": {"table": "gpt", "partitions": [], "root": 2, "root_filesystem": "ext4",
                "files": 12, "directories": 3, "bytes": 1},
            "system": {"id": null, "version_id": null, "pretty_name": "Fieldbox 0.3",
                "declared": "Fieldbox 0.3", "packages": null, "arch": "aarch64"},
            "rules": [{"id": "one-root-account", "outcome": "fail", "exam": "noticed",
                "count": 1, "accepted": 0,
                "findings": [{"what": "toor", "why": "Its user number is 0."}]}],
            "openscap": null, "limits": ["Partition 3 was not looked at."],
            "took_ms": {"mount": 1, "rules": 1, "exam": 1, "openscap": 0},
        },
        "draft": draft, "findings": null,
        "reader": {"name": "sysemble-reader", "version": "1.0.0", "sha256": "0"},
        "statement": "What this does not show.",
    })
}

/// A runtime whose look at a disk ends as `job` says, after one answer that
/// it is still running.
fn runtime(home: &Path, job: Value) -> FakeServer {
    FakeServer::start(home, move |index, request, stream| {
        let id = request_id(request).to_string();
        let answer = match (index, request["method"].as_str()) {
            (0, Some("audit.run")) => result_frame(&id, &json!({"job": "jlook"})),
            (1, _) => error_frame(&id, "SYSEMBLE_TIMEOUT", "still running", None),
            _ => result_frame(&id, &job),
        };
        send_frame(stream, &answer);
    })
}

fn ended(result: Value, exit_code: i64) -> Value {
    json!({"job": "jlook", "state": "succeeded", "exit_code": exit_code, "result": result})
}

const DRAFT: &str = "sysemble.dev/system/v1";

#[test]
fn it_waits_by_itself_and_shows_what_is_wrong() {
    let home = TempHome::new("audit-fail");
    let server = runtime(home.path(), ended(look("fail", None, Value::Null), 1));
    let output = run(
        home.path(),
        &[
            "audit",
            "dev",
            "out/disk.raw",
            "--system",
            "system.yaml",
            "--openscap",
            "--no-exam",
        ],
        &[],
    );
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let text = stdout(&output);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "audit: fail");
    assert_eq!(
        lines[1],
        "disk: Fieldbox 0.3 (aarch64): ext4 on partition 2 (gpt), 12 files in 3 directories; \
         held against the declaration of Fieldbox 0.3"
    );
    assert_eq!(
        lines[2],
        "rules: 0 pass, 1 fail, 0 not applicable, 0 not answered"
    );
    let rule = sysemble_audit::catalogue::find("one-root-account").unwrap();
    let title = format!("  high one-root-account: {}", rule.title.en);
    assert_eq!(
        lines[3..],
        [
            "does not hold:",
            &title,
            "    toor: Its user number is 0.",
            "not looked at:",
            "  Partition 3 was not looked at.",
            "What this does not show.",
        ]
    );
    let requests = server.requests();
    let asked: Vec<&str> = requests
        .iter()
        .filter_map(|request| request["method"].as_str())
        .collect();
    assert_eq!(asked, ["audit.run", "job.wait", "job.wait"]);
    assert_eq!(
        requests[0]["params"],
        json!({"env": "dev", "image": "out/disk.raw", "system": "system.yaml",
            "openscap": {}, "exam": false})
    );
}

/// The draft is this command line's to write: the runtime is only asked for
/// one, and no file of the person's is written over.
#[test]
fn a_draft_goes_into_a_file_that_was_not_there() {
    let home = TempHome::new("audit-draft");
    let file = home.join("system.yaml");
    let path = file.to_str().unwrap();
    let drafted = json!({"apiVersion": DRAFT, "name": "Fieldbox", "ports": [23]});
    let server = runtime(
        home.path(),
        ended(look("inconclusive", Some("not_read"), drafted), 2),
    );
    let args = ["audit", "out/disk.raw", "--draft", path];
    let output = run(home.path(), &args, &[]);
    assert_eq!(exit_code(&output), 2, "{}", stderr(&output));
    let last = stdout(&output).lines().last().unwrap_or("").to_string();
    assert!(
        last.starts_with(&format!("draft: written to {path}; read it ")),
        "{last}"
    );
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.starts_with("# Drafted from the disk out/disk.raw: ") && text.contains("- 23"),
        "{text}"
    );
    let requests = server.requests();
    assert_eq!(
        requests[0]["params"],
        json!({"image": "out/disk.raw", "draft": true})
    );
    assert!(!requests.iter().any(|one| one.to_string().contains(path)));
    drop(server);

    // The next one ends before there is a machine.
    let home = TempHome::new("audit-draft-there");
    let there = home.join("system.yaml");
    fs::write(&there, "name: mine\n").unwrap();
    let server = runtime(home.path(), Value::Null);
    let args = ["audit", "out/disk.raw", "--draft", there.to_str().unwrap()];
    let output = run(home.path(), &args, &[]);
    assert_eq!(exit_code(&output), 64);
    assert!(stderr(&output).contains("already there"));
    assert_eq!(server.request_count(), 0);
    assert_eq!(fs::read_to_string(&there).unwrap(), "name: mine\n");
}

#[test]
fn every_single_finding_goes_into_a_file() {
    let home = TempHome::new("audit-findings");
    let file = home.join("all.jsonl");
    let path = file.to_str().unwrap();
    let mut result = look("fail", None, Value::Null);
    let list = "{\"rule\":\"a\",\"what\":\"/x\"}\n{\"rule\":\"a\",\"not_listed\":7}\n";
    result["findings"] = json!(list);
    let server = runtime(home.path(), ended(result, 1));
    let args = ["audit", "out/disk.raw", "--findings", path];
    let output = run(home.path(), &args, &[]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    assert!(
        stdout(&output).ends_with(&format!("findings: written to {path}, 2 lines\n")),
        "{}",
        stdout(&output)
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), list);
    assert_eq!(
        server.requests()[0]["params"],
        json!({"image": "out/disk.raw", "findings": true})
    );
}

#[test]
fn with_json_there_is_one_object_and_the_draft_is_told_beside_it() {
    let home = TempHome::new("audit-json");
    let file = home.join("system.yaml");
    let path = file.to_str().unwrap();
    let drafted = json!({"apiVersion": DRAFT, "name": "Fieldbox"});
    let _server = runtime(home.path(), ended(look("fail", None, drafted), 1));
    let args = ["audit", "out/disk.raw", "--json", "--draft", path];
    let output = run(home.path(), &args, &[]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    let object = one_json_object(&output);
    assert_eq!(object["ok"], true);
    assert_eq!(object["data"]["result"]["report"]["rules"][0]["count"], 1);
    assert_eq!(object["data"]["result"]["draft"]["name"], "Fieldbox");
    assert!(stderr(&output).contains("draft: written to "));
    assert!(file.is_file());
}

#[test]
fn no_draft_no_file_and_what_was_in_the_way() {
    let home = TempHome::new("audit-unread");
    let file = home.join("system.yaml");
    let mut result = look("inconclusive", Some("not_read"), Value::Null);
    result["detail"] = json!("the disk was not read: no partition holds a root file system");
    result["report"] = Value::Null;
    result["counts"] = Value::Null;
    let _server = runtime(home.path(), ended(result, 2));
    let args = ["audit", "out/disk.raw", "--draft", file.to_str().unwrap()];
    let output = run(home.path(), &args, &[]);
    assert_eq!(exit_code(&output), 2, "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.starts_with(
            "audit: inconclusive (not_read): the disk was not read: no partition holds a root file system\n"
        ),
        "{text}"
    );
    assert!(text.contains("draft: none came back"), "{text}");
    assert!(!file.exists());
}

/// Whoever waits for the job by its number is shown the same.
#[test]
fn job_wait_knows_a_look_by_its_shape() {
    let home = TempHome::new("audit-job-wait");
    let job = ended(look("fail", None, Value::Null), 1);
    let _server = FakeServer::start(home.path(), move |_, request, stream| {
        send_frame(stream, &result_frame(request_id(request), &job));
    });
    let output = run(home.path(), &["job", "wait", "j0123456789"], &[]);
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    assert!(
        stdout(&output).starts_with("audit: fail\ndisk: "),
        "{}",
        stdout(&output)
    );
}

#[test]
fn a_bounded_wait_ends_and_a_cancelled_look_is_an_error() {
    let home = TempHome::new("audit-bounded");
    let file = home.join("system.yaml");
    let server = runtime(home.path(), Value::Null);
    let args = [
        "audit",
        "out/disk.raw",
        "--wait=1",
        "--draft",
        file.to_str().unwrap(),
    ];
    let output = run(home.path(), &args, &[]);
    assert_eq!(exit_code(&output), 70, "{}", stderr(&output));
    assert_eq!(server.requests()[1]["params"]["timeout_s"], 1);
    assert!(
        stderr(&output).contains("`draft` will be in its result"),
        "{}",
        stderr(&output)
    );
    assert!(!file.exists());
    drop(server);

    let home = TempHome::new("audit-cancelled");
    let job = json!({
        "job": "jlook", "state": "cancelled", "result": null,
        "error": {"code": "SYSEMBLE_CANCELLED", "message": "the job was cancelled",
            "retryable": false, "next": null},
    });
    let _server = runtime(home.path(), job);
    let output = run(home.path(), &["audit", "out/disk.raw"], &[]);
    assert_eq!(exit_code(&output), 77, "{}", stderr(&output));
    assert!(stderr(&output).contains("SYSEMBLE_CANCELLED"));
}

#[test]
fn the_rules_are_asked_for_and_listed() {
    let home = TempHome::new("audit-rules");
    let rules = json!({"rules": [
        {"id": "one-root-account", "group": "accounts", "severity": "high", "needs": "nothing",
            "title": "No account but root has the number 0", "why": "A second one is root too.",
            "references": ["NIST SP 800-53: AC-6(5)"]},
        {"id": "every-file-has-an-origin", "group": "files", "severity": "medium",
            "needs": "origins", "title": "Every file has an origin", "why": "Nobody knows it.",
            "references": []},
        {"id": "kernel-settings", "group": "kernel", "severity": "medium", "needs": "nothing",
            "title": "The kernel is built with its protections", "why": "They are missing.",
            "references": [], "rows": [{"id": "stack-guard", "severity": "medium",
                "title": "The kernel has a stack protector", "references": []}]},
    ]});
    let server = FakeServer::start(home.path(), move |_, request, stream| {
        send_frame(stream, &result_frame(request_id(request), &rules));
    });
    let output = run(home.path(), &["audit", "--rules"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(
        stdout(&output).lines().collect::<Vec<_>>(),
        [
            "accounts:",
            "  one-root-account (high)",
            "    No account but root has the number 0",
            "    A second one is root too.",
            "files:",
            "  every-file-has-an-origin (medium; needs the declaration's components or a package database)",
            "    Every file has an origin",
            "    Nobody knows it.",
            "kernel:",
            "  kernel-settings (medium)",
            "    The kernel is built with its protections",
            "    They are missing.",
            "      stack-guard (medium): The kernel has a stack protector",
        ]
    );
    assert_eq!(server.requests()[0]["method"], "audit.rules");
}

/// No runtime is needed to see whether a declaration is one.
#[test]
fn validate_knows_the_declaration_of_a_system() {
    let home = TempHome::new("audit-validate");
    let file = home.join("system.yaml");
    let path = file.to_str().unwrap();
    let good = "apiVersion: sysemble.dev/system/v1\nname: Fieldbox\nports: [8080]\n";
    fs::write(&file, good).unwrap();
    let output = run(home.path(), &["validate", path], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let output = run(home.path(), &["validate", path, "--json"], &[]);
    assert_eq!(stdout(&output).trim(), "[]");

    fs::write(&file, good.replace("8080", "0")).unwrap();
    let output = run(home.path(), &["validate", path], &[]);
    assert_eq!(exit_code(&output), 1);
    assert_eq!(
        stderr(&output).trim(),
        "error[system.invalid] /ports: 0 is not a port"
    );
    fs::write(&file, good.replace("ports", "prots")).unwrap();
    let output = run(home.path(), &["validate", path, "--json"], &[]);
    assert_eq!(exit_code(&output), 1);
    let found: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(found[0]["code"], "system.parse");
    assert!(found[0]["message"].as_str().unwrap().contains("prots"));
}
