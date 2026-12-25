//! `assert: {probe: …}` (MP2b contract item 22 and revision 1, design 0035):
//! every row of the outcome table through `verify.run` with a stand-in
//! checker, what the evidence says, what the checker is given, and where the
//! step is refused.

mod checker_support;
mod support;

use checker_support::*;
use serde_json::{json, Value};
use support::*;

fn probe(steps: &[&str]) -> String {
    steps
        .iter()
        .map(|step| format!("  - assert: {{probe: {{{step}}}}}\n"))
        .collect()
}

#[test]
fn every_row_of_the_outcome_table_of_a_port() {
    let bench = Bench::new("probe-tcp");
    bench.host.with(|state| {
        state
            .ports
            .insert(443, json!({"seen": "open", "by": "syn_ack"}));
        state.ports.insert(80, json!({"seen": "no_answer"}));
        state
            .ports
            .insert(24, json!({"seen": "closed", "by": "icmp_3_13"}));
        state.ports.insert(81, json!({"seen": "nobody"}));
        state.ports.insert(82, json!({"seen": "a rumour"}));
    });
    for (step, verdict, reason, seen, by, words) in [
        (
            "tcp: 443, expect: open",
            "pass",
            None,
            "open",
            Some("syn_ack"),
            "took the connection",
        ),
        (
            "tcp: 23, expect: open",
            "fail",
            None,
            "closed",
            Some("reset"),
            "expected open",
        ),
        (
            "tcp: 80, expect: open",
            "inconclusive",
            Some("no_access"),
            "no_answer",
            None,
            "neither open nor refused",
        ),
        (
            "tcp: 443, expect: closed",
            "fail",
            None,
            "open",
            Some("syn_ack"),
            "expected closed",
        ),
        (
            "tcp: 23, expect: closed",
            "pass",
            None,
            "closed",
            Some("reset"),
            "refused the connection",
        ),
        (
            "tcp: 24, expect: closed",
            "pass",
            None,
            "closed",
            Some("icmp_3_13"),
            "icmp 3 13",
        ),
        (
            "tcp: 80, expect: closed",
            "inconclusive",
            Some("no_access"),
            "no_answer",
            None,
            "or_silent",
        ),
        (
            "tcp: 443, expect: closed, or_silent: true",
            "fail",
            None,
            "open",
            Some("syn_ack"),
            "expected closed",
        ),
        (
            "tcp: 23, expect: closed, or_silent: true",
            "pass",
            None,
            "closed",
            Some("reset"),
            "refused the connection",
        ),
        (
            "tcp: 80, expect: closed, or_silent: true",
            "pass",
            None,
            "no_answer",
            None,
            "no answer within",
        ),
    ] {
        let judged = bench.judge(&probe(&[step]));
        assert_eq!(judged.verdict(), verdict, "{step}: {}", judged.result);
        let record = &judged.steps[1];
        assert_eq!(record["reason"].as_str(), reason, "{step}");
        assert_eq!(record["probe"]["from"], "checker", "{step}");
        assert_eq!(record["probe"]["seen"], seen, "{step}");
        assert_eq!(record["probe"]["by"].as_str(), by, "{step}");
        assert_eq!(record["probe"]["elapsed_ms"], 12, "{step}");
        let detail = record["detail"].as_str().unwrap();
        assert!(detail.starts_with("from the checker: port "), "{detail}");
        assert!(detail.contains(words), "{step}: {detail}");
        // The same in the sealed evidence, and what was asked beside it.
        assert_eq!(
            judged.manifest["runs"][0]["steps"][1]["probe"],
            record["probe"]
        );
        let transcript = judged.json("steps/2/checker.json");
        assert_eq!(transcript["from"], "checker", "{step}");
        assert_eq!(transcript["request"]["op"], "probe_tcp");
        assert_eq!(transcript["request"]["port"], record["probe"]["tcp"]);
        assert_eq!(transcript["answer"]["seen"], seen, "{step}");
    }

    // Nothing at the machine's address answered: that is no silent port,
    // whatever the step would take.
    for step in [
        "tcp: 81, expect: closed, or_silent: true",
        "tcp: 81, expect: open",
    ] {
        let judged = bench.judge(&probe(&[step]));
        let record = &judged.steps[1];
        assert_eq!(judged.verdict(), "inconclusive", "{}", judged.result);
        assert_eq!(record["reason"], "no_access", "{record}");
        assert_eq!(record["probe"], Value::Null);
        let detail = record["detail"].as_str().unwrap();
        assert!(detail.contains("looked at from outside"), "{detail}");
        assert!(!detail.contains("log in"), "{detail}");
        assert_eq!(
            judged.json("steps/2/checker.json")["answer"]["seen"],
            "nobody"
        );
    }
    // An answer there cannot be is the tool's error.
    let judged = bench.judge(&probe(&["tcp: 82, expect: closed, or_silent: true"]));
    assert_eq!(judged.verdict(), "inconclusive");
    assert_eq!(judged.steps[1]["reason"], "tool_error", "{}", judged.result);
}

#[test]
fn every_row_of_the_outcome_table_of_the_ssh_service() {
    let bench = Bench::new("probe-ssh");
    for (offered, verdict, words) in [
        (Some(vec!["publickey"]), "pass", "offers publickey"),
        (Some(vec!["publickey", "hostbased"]), "pass", "hostbased"),
        (
            Some(vec!["publickey", "password"]),
            "fail",
            "publickey, password",
        ),
        (
            Some(vec!["keyboard-interactive"]),
            "fail",
            "takes something typed",
        ),
        (None, "fail", "without any credentials"),
        (Some(vec![]), "inconclusive", ""),
    ] {
        bench.host.with(|state| {
            state.logins = offered
                .clone()
                .map(|names| names.into_iter().map(str::to_string).collect())
        });
        let judged = bench.judge(&probe(&["ssh_password: refused"]));
        assert_eq!(judged.verdict(), verdict, "{offered:?}: {}", judged.result);
        let record = &judged.steps[1];
        assert!(
            record["detail"].as_str().unwrap().contains(words),
            "{record}"
        );
        if verdict == "inconclusive" {
            assert_eq!(record["reason"], "tool_error", "{record}");
            continue;
        }
        assert_eq!(record["probe"]["from"], "checker");
        match &offered {
            Some(names) => assert_eq!(record["probe"]["offered"], json!(names)),
            None => assert_eq!(record["probe"]["seen"], "let_in"),
        }
        let transcript = judged.json("steps/2/checker.json");
        assert_eq!(transcript["from"], "checker");
        assert_eq!(transcript["request"]["op"], "probe_ssh");
        assert_eq!(
            transcript["host_keys"],
            json!(["ssh-ed25519 SHA256:boot-1"])
        );
    }
    // Cannot connect, or the service said nothing that can be used.
    bench.host.with(|state| {
        state.refuse = Some((
            "unreachable".to_string(),
            29,
            "said nothing more".to_string(),
        ))
    });
    let judged = bench.judge(&probe(&["ssh_password: refused"]));
    assert_eq!(judged.verdict(), "inconclusive");
    assert_eq!(judged.steps[1]["reason"], "no_access", "{}", judged.result);
}

#[test]
fn a_check_that_only_looks_gives_the_checker_no_secret_and_names_its_ports() {
    let bench = Bench::new("probe-only");
    bench.write("key", "a private key\n");
    bench.write(
        "peer.yaml",
        &TARGET.replace("password: only-for-this-verdict", "key: key"),
    );
    bench
        .host
        .with(|state| state.logins = Some(vec!["publickey".to_string()]));
    let steps = probe(&[
        "tcp: 443, expect: closed",
        "tcp: 23, expect: closed",
        "ssh_password: refused",
    ]);
    let judged = bench.judge(&steps);
    assert_eq!(judged.verdict(), "pass", "{}", judged.result);
    let index = bench.host.with(|state| state.payload.clone()).unwrap();
    assert_eq!(index.login, json!({"version": 1, "user": "root"}));
    assert!(index.key.is_none() && index.commands.is_empty() && index.files.is_empty());
    let files = judged.manifest["inputs"]["files"].as_array().unwrap();
    assert!(files.iter().all(|file| file["role"] != "key"), "{files:?}");
    // The machine has its card, on the internal link only.
    assert!(bench.host.others.with(|state| state.launched[0].network));
    assert_eq!(
        judged.manifest["machine"]["devices"]["network"],
        "virtio-net, internal link to the checker only"
    );
    let record = judged.json("checker/checker.json");
    assert_eq!(record["protocol"], 2);
    assert_eq!(record["link"]["ports"]["named"], json!([23, 443]));

    // With a step that goes in, the login goes along; without a named port
    // the record is as it was before there were probes.
    let judged = bench.judge(EXEC);
    assert_eq!(
        judged.json("checker/checker.json")["link"].get("ports"),
        None
    );
    assert_eq!(judged.json("steps/2/checker.json").get("from"), None);
    let index = bench.host.with(|state| state.payload.clone()).unwrap();
    assert!(index.key.is_some());

    // The machine is off: neither open, nor closed, nor silent.
    let judged = bench.judge(&format!(
        "  - fault: {{power_cut: {{when_serial: \"host login:\"}}}}\n{}",
        probe(&["tcp: 23, expect: closed, or_silent: true"])
    ));
    assert_eq!(judged.verdict(), "inconclusive");
    assert_eq!(
        judged.steps[2]["reason"], "target_exited",
        "{}",
        judged.result
    );
}

#[test]
fn a_probe_is_refused_where_there_is_no_checker_and_says_what_to_do() {
    let bench = Bench::new("probe-refused");
    bench.write("check.yaml", &check_of(&probe(&["tcp: 443, expect: open"])));
    let call = |method: &str| {
        bench
            .client
            .call(method, json!({"env": "dev", "file": "check.yaml"}))
    };
    // A self-test of a peer target.
    let frame = call("check.run");
    assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
    let details = &frame["error"]["details"];
    assert_eq!(
        (&details["backend"], &details["step"]),
        (&json!("peer"), &json!(2))
    );
    assert_eq!(details["method"], "check.run");
    let next = frame["error"]["next"].as_str().unwrap();
    assert!(next.contains("sysemble verify"), "{next}");

    // No way in: no card to look at.
    bench.write(
        "peer.yaml",
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\nnetwork: none\n",
    );
    let frame = call("verify.run");
    assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
    assert_eq!(frame["error"]["details"]["step"], 2, "{frame}");

    // The workspace itself: judged on a copy of its disk, without a checker.
    bench.write(
        "peer.yaml",
        "apiVersion: sysemble.dev/target/v1\nimage: checkpoint\narch: aarch64\nbackend: workspace\n",
    );
    let frame = call("verify.run");
    assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
    assert!(error_message(&frame).contains("`assert probe`"), "{frame}");

    // An emulated target, in either method.
    bench.write(
        "peer.yaml",
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: aarch64\nmemory_mb: 512\n",
    );
    for method in ["check.run", "verify.run"] {
        let frame = call(method);
        assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
        assert_eq!(frame["error"]["details"]["backend"], "emulated", "{frame}");
        let next = frame["error"]["next"].as_str().unwrap();
        assert!(next.contains("backend: peer"), "{next}");
    }

    // Written wrongly: told by its field, before anything else.
    bench.write("peer.yaml", TARGET);
    bench.write("check.yaml", &check_of(&probe(&["tcp: 443"])));
    let frame = call("verify.run");
    assert!(
        error_message(&frame).contains("steps[1].assert.probe.expect"),
        "{frame}"
    );
    assert_eq!(bench.host.with(|state| state.launched.len()), 0);
}

/// `verify.probe` on a check that only looks: the defect goes into the
/// machine, so that verdict has the login the first one does without.
#[test]
fn a_defect_can_be_planted_under_a_check_that_only_looks() {
    let bench = Bench::new("probe-defect");
    bench.write("key", "a private key\n");
    bench.write(
        "peer.yaml",
        &TARGET.replace("password: only-for-this-verdict", "key: key"),
    );
    bench.write(
        "check.yaml",
        &check_of(&probe(&["tcp: 23, expect: closed"])),
    );
    bench.write(
        "defect.sh",
        "#!/bin/sh\n# defect: open-port\n# breaks: something listens on port 23\ntrue\n",
    );
    let started = bench.client.call(
        "verify.probe",
        json!({"env": "dev", "check": "check.yaml", "defect": "defect.sh"}),
    );
    let job = started["result"]["job"]
        .as_str()
        .unwrap_or_else(|| panic!("{started}"))
        .to_string();
    let waited = bench.client.wait_job(&job, 60);
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    // The stand-in machine is the same with it: the check did not notice.
    let result = &waited["result"]["result"];
    assert_eq!(result["sensitive"], false, "{result}");
    let ops: Vec<String> = bench.host.with(|state| {
        state
            .requests
            .iter()
            .map(|one| one["op"].as_str().unwrap().to_string())
            .collect()
    });
    assert_eq!(ops, ["probe_tcp", "exec", "probe_tcp"]);
    assert_eq!(bench.host.with(|state| state.launched.len()), 2);
    assert_eq!(
        bench.host.with(|state| state.key.clone()).unwrap(),
        b"a private key\n"
    );
}
