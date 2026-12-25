//! `verify.run` on a peer target with steps that go into it: the checker
//! machine, what it is asked, what becomes of it and the evidence (MP2b
//! contract).

mod checker_support;
mod support;

use std::fs;
use std::time::Duration;

use checker_support::*;
use serde_json::{json, Value};
use support::*;
use sysemble_runtime::supervisor::BudgetLimits;
use sysemble_runtime::target::peer::checker::fake::Trouble;
use sysemble_runtime::target::peer::checker::{image, MEMORY_MB};

#[test]
fn each_step_goes_through_the_checker_and_leaves_its_evidence() {
    let bench = Bench::new("checker-pass");
    let tool: Vec<u8> = (0..20_000u32).flat_map(u32::to_le_bytes).collect();
    fs::write(bench.fixture.repo.join("tool.bin"), &tool).unwrap();
    let report: Vec<u8> = (0..100_000u32).map(|n| (n % 251) as u8).collect();
    bench.command("id -un", 0, b"root\n");
    bench.host.with(|state| {
        state
            .files
            .insert("/var/report".to_string(), report.clone())
    });
    let judged = bench.judge(&format!(
        "  - copy: {{to: /tmp/tool, src: tool.bin}}\n{EXEC}  - assert: {{file_sha256: {{path: /tmp/tool, sha256: \"{}\"}}}}\n  - copy: {{from: /var/report, dst: out/report}}\n",
        sha256(&tool)
    ));
    assert_eq!(judged.verdict(), "pass", "{}", judged.result);
    assert_eq!(judged.steps[2]["exit_code"], 0);

    // Two machines, neither with a window; the judged one's only card and
    // the checker's are the ends of the link.
    let judged_one = bench.host.others.with(|state| state.launched.clone());
    let checkers = bench.host.with(|state| state.launched.clone());
    assert_eq!((judged_one.len(), checkers.len()), (1, 1));
    assert!(judged_one[0].network && checkers[0].network);
    assert!(judged_one[0].window.is_none() && checkers[0].window.is_none());
    assert_eq!(checkers[0].memory_mb, MEMORY_MB);
    assert!(checkers[0].disk.ends_with("checker/peer/disk.img"));
    assert_eq!(bench.host.with(|state| state.stopped), 1);

    // What it was asked over the console has neither the command nor a
    // secret in it.
    let requests = bench.host.with(|state| state.requests.clone());
    let ops: Vec<&str> = requests
        .iter()
        .map(|one| one["op"].as_str().unwrap())
        .collect();
    assert_eq!(ops, ["put", "exec", "sha256", "get"]);
    assert!(requests.iter().all(|one| one["boot"] == "1"));
    assert_eq!(requests[1]["command"], sha256(b"id -un"));
    assert_eq!(requests[1]["timeout_s"], 60);
    let index = bench.host.with(|state| state.payload.clone()).unwrap();
    assert_eq!(index.login["password"], PASSWORD);

    // The evidence: the same files as from a verifier, and the checker's.
    let files = judged.files();
    assert_eq!(files["steps/3/stdout"], b"root\n");
    assert_eq!(files["steps/3/stderr"], b"to stderr\n");
    assert_eq!(files["steps/5/files/out/report"], report);
    let transcript = judged.json("steps/3/checker.json");
    assert_eq!(transcript["request"]["op"], "exec");
    assert_eq!(transcript["answer"]["exit_code"], 0);
    assert_eq!(transcript["asked_again"], 0);
    assert_eq!(
        transcript["host_keys"],
        json!(["ssh-ed25519 SHA256:boot-1"])
    );
    let record = judged.json("checker/checker.json");
    assert_eq!(record["image"]["sha256"], sha256(&[6u8; 4096]));
    assert_eq!(record["requests"], 4);
    assert_eq!(record["broken"], Value::Null);
    assert_eq!(record["link"]["target"]["port"], 2200);
    assert_eq!(record["link"]["checker"]["port"], 2222);
    assert_eq!(
        record["boots"],
        json!([{"boot": 1, "host_keys": ["ssh-ed25519 SHA256:boot-1"]}])
    );
    assert!(files["checker/console.log"].starts_with(b"[    0.000000] Booting Linux\n"));

    let manifest = &judged.manifest;
    assert_eq!(
        manifest["machine"]["devices"]["network"],
        "virtio-net, internal link to the checker only"
    );
    let limitations = manifest["limitations"].to_string();
    assert!(limitations.contains("另起了一台检验机"), "{limitations}");
    assert!(!limitations.contains("没有检验机"), "{limitations}");
    assert!(!limitations.contains("没有网卡"), "{limitations}");

    // No secret anywhere that stays: the evidence, the job's log, the disk.
    let logs = bench
        .client
        .call("job.list", json!({}))
        .to_string()
        .into_bytes();
    for (name, bytes) in files.iter().chain([(&"the jobs".to_string(), &logs)]) {
        for secret in [PASSWORD, index.nonce.as_str()] {
            assert!(
                !bytes
                    .windows(secret.len())
                    .any(|part| part == secret.as_bytes()),
                "a secret is in {name}"
            );
        }
    }
}

#[test]
fn each_step_fails_when_what_is_judged_is_not_as_it_should_be() {
    let bench = Bench::new("checker-fail");
    bench.write("tool.sh", "true\n");
    bench.command("id -un", 0, b"nobody\n");
    bench.command("false", 3, b"");
    bench
        .host
        .with(|state| state.files.insert("/etc/x".to_string(), b"x".to_vec()));
    let zero = "0".repeat(64);
    for (steps, detail) in [
        (EXEC.to_string(), "nobody"),
        ("  - assert: {exec: \"false\"}\n".to_string(), "exit 3"),
        (
            format!("  - assert: {{file_sha256: {{path: /etc/x, sha256: \"{zero}\"}}}}\n"),
            "expected",
        ),
        (
            format!("  - assert: {{file_sha256: {{path: /none, sha256: \"{zero}\"}}}}\n"),
            "/none",
        ),
        (
            "  - copy: {from: /none, dst: none}\n  - assert: {exec: \"true\"}\n".to_string(),
            "/none",
        ),
    ] {
        let judged = bench.judge(&steps);
        assert_eq!(judged.verdict(), "fail", "{steps}: {}", judged.result);
        assert_eq!(judged.steps[1]["verdict"], "fail", "{steps}");
        let said = judged.steps[1]["detail"].as_str().unwrap();
        assert!(said.contains(detail), "{steps}: {said}");
        assert_eq!(judged.json("checker/checker.json")["broken"], Value::Null);
    }

    // What the tool in the checker says of the machine being judged means
    // what it means everywhere: a refused write and a command that takes too
    // long are its failures, a login that does not work is neither.
    for (code, exit_code, steps, verdict, reason) in [
        (
            "refused",
            30,
            "  - copy: {to: /ro/x, src: tool.sh}\n  - assert: {exec: \"true\"}\n",
            "fail",
            Value::Null,
        ),
        ("timeout", 27, EXEC, "fail", Value::Null),
        ("unreachable", 29, EXEC, "inconclusive", json!("no_access")),
    ] {
        bench.host.with(|state| {
            state.refuse = Some((code.to_string(), exit_code, format!("said {code}")))
        });
        let judged = bench.judge(steps);
        assert_eq!(judged.verdict(), verdict, "{code}: {}", judged.result);
        assert_eq!(judged.steps[1]["reason"], reason, "{code}");
        let transcript = judged.json("steps/2/checker.json");
        assert_eq!(transcript["answer"]["error"]["code"], code);
    }
}

#[test]
fn a_checker_that_fails_is_never_a_verdict_on_the_target() {
    for (trouble, words) in [
        (Trouble::NoStart, "cannot start the checker"),
        (Trouble::Silent, "said nothing within"),
        (Trouble::OtherProtocol, "another protocol"),
        (Trouble::Deaf, "stopped answering"),
        (Trouble::Dies, "stopped while it was at work"),
        (Trouble::NeverDone, "did not answer within"),
        (Trouble::BreaksAlways, "whole answer"),
        (Trouble::WrongBytes, "not what it said"),
    ] {
        let bench = Bench::with(&format!("checker-{trouble:?}"), |config| {
            if trouble == Trouble::Silent {
                config.checker.patience.hello = Duration::from_millis(300);
            }
            config.checker.patience.grace = Duration::from_millis(300);
        });
        bench.command("id -un", 0, b"root\n");
        bench.host.with(|state| state.trouble = trouble);
        // The boot and the serial assertion do not need it and are judged.
        let judged = bench.judge(
            "  - assert: {serial: \"host login:\"}\n  - assert: {exec: \"id -un\", expect_stdout: \"root\", timeout: 1}\n",
        );
        assert_eq!(judged.steps[1]["verdict"], "pass", "{trouble:?}");
        judged.assert_broke(2, words);
        assert_eq!(judged.state, "succeeded", "{trouble:?}");
        assert_eq!(bench.host.with(|state| state.launched.len()), 1);
    }

    let bench = Bench::new("checker-too-much");
    bench.host.with(|state| {
        state.trouble = Trouble::TooMuch;
        state.files.insert("/x".to_string(), b"x".to_vec());
    });
    let judged = bench.judge("  - copy: {from: /x, dst: x}\n  - assert: {exec: \"true\"}\n");
    judged.assert_broke(1, "more than it was asked for");
}

#[test]
fn chunks_broken_on_the_way_are_asked_for_again() {
    let bench = Bench::new("checker-again");
    // More chunks than are asked for in one go.
    let large: Vec<u8> = (0..1_000_000u32).map(|n| (n / 7) as u8).collect();
    bench.host.with(|state| {
        state.trouble = Trouble::BreaksOnce;
        state.files.insert("/large".to_string(), large.clone())
    });
    let judged =
        bench.judge("  - copy: {from: /large, dst: large}\n  - assert: {exec: \"true\"}\n");
    assert_eq!(judged.verdict(), "pass", "{}", judged.result);
    assert_eq!(judged.files()["steps/2/files/large"], large);
    let transcript = judged.json("steps/2/checker.json");
    assert!(
        transcript["asked_again"].as_u64().unwrap() >= 2,
        "{transcript}"
    );
    // Answered again, not done again.
    assert_eq!(bench.host.with(|state| state.requests.len()), 2);
    let noise = String::from_utf8(judged.files()["checker/console.log"].clone()).unwrap();
    assert!(noise.contains("printk"));
    let nonce = bench
        .host
        .with(|state| state.payload.clone())
        .unwrap()
        .nonce;
    assert!(!noise.contains(&nonce));
}

#[test]
fn cancelling_while_the_checker_starts_ends_the_step_at_once() {
    let bench = Bench::new("checker-cancel");
    bench.host.with(|state| state.trouble = Trouble::Silent);
    let job = bench.start(&format!("{EXEC}{EXEC}"));
    for _ in 0..2_000 {
        if bench.host.with(|state| state.launched.len()) == 1
            && bench.host.others.with(|state| state.launched.len()) == 1
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // It is in the budget by a name of its own, and from before it was
    // launched: the first look finds both.
    let both = |occupants: &str| {
        occupants.contains(&format!("checker:{job}"))
            && occupants.contains(&format!("verdict:{job}"))
    };
    let mut occupants = bench.occupants();
    let at_first = both(&occupants);
    for _ in 0..200 {
        if both(&occupants) {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
        occupants = bench.occupants();
    }
    assert!(both(&occupants), "{occupants}");
    assert!(at_first, "not counted from before the launch: {occupants}");
    for method in ["env.list", "target.list"] {
        let params = if method == "env.list" {
            json!({})
        } else {
            json!({"env": "dev"})
        };
        let listed = bench.client.call(method, params).to_string();
        assert!(!listed.contains("checker"), "{method}: {listed}");
    }
    std::thread::sleep(Duration::from_millis(200));
    let began = std::time::Instant::now();
    bench.client.call("job.cancel", json!({"job": job}));
    let judged = bench.finished(&job);
    assert!(began.elapsed() < Duration::from_secs(10));
    assert_eq!(judged.state, "cancelled");
    assert_eq!(judged.verdict(), "inconclusive");
    assert_eq!(judged.steps[1]["reason"], "cancelled", "{}", judged.result);
    assert_eq!(judged.json("checker/checker.json")["broken"], Value::Null);
}

#[test]
fn one_checker_serves_every_execution_and_every_boot() {
    let bench = Bench::new("checker-repeat");
    bench.write("key", "a private key\n");
    bench.write(
        "peer.yaml",
        &TARGET
            .replace("password: only-for-this-verdict", "key: key")
            .replace("    port: 2200\n", ""),
    );
    bench.command("id -un", 0, b"root\n");
    bench.write(
        "check.yaml",
        &check_of(&format!(
            "{EXEC}  - fault: {{power_cut: {{when_serial: \"host login:\"}}}}\n  - boot: {{}}\n{EXEC}"
        ))
        .replace("steps:", "repeat: 2\nsteps:"),
    );
    let started = bench
        .client
        .call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    let judged = bench.finished(started["result"]["job"].as_str().unwrap());
    assert_eq!(judged.verdict(), "pass", "{}", judged.result);
    assert_eq!(bench.host.with(|state| state.launched.len()), 1);
    assert_eq!(bench.host.others.with(|state| state.launched.len()), 4);
    assert!(bench
        .host
        .others
        .with(|state| state.launched.iter().all(|spec| spec.network)));
    // Each boot of the judged machine has host keys of its own.
    let boots: Vec<String> = bench.host.with(|state| {
        state
            .requests
            .iter()
            .map(|one| one["boot"].as_str().unwrap().to_string())
            .collect()
    });
    assert_eq!(boots, ["1", "2", "3", "4"]);
    assert_eq!(
        judged.json("checker/checker.json")["boots"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert!(judged.files().contains_key("steps/run-2/5/checker.json"));
    // The key is an input again, and went along.
    assert_eq!(
        bench.host.with(|state| state.key.clone()).unwrap(),
        b"a private key\n"
    );
    let files = judged.manifest["inputs"]["files"].as_array().unwrap();
    assert!(files.iter().any(|file| file["role"] == "key"), "{files:?}");
    let port = &judged.json("checker/checker.json")["link"]["target"]["port"];
    assert_eq!(port, 22);
}

#[test]
fn a_check_that_does_not_go_in_has_no_checker_and_the_evidence_it_always_had() {
    // Not even an image of one is needed.
    let bench = Bench::with("checker-none", |config| {
        config.checker.image_dir = Some(config.home.join("nowhere"));
    });
    let judged = bench.judge("  - assert: {serial: \"host login:\"}\n");
    assert_eq!(judged.verdict(), "pass");
    assert_eq!(bench.host.with(|state| state.launched.len()), 0);
    assert!(!bench.host.others.with(|state| state.launched[0].network));
    assert_eq!(
        judged.manifest["machine"]["devices"]["network"],
        Value::Null
    );
    let names: Vec<String> = judged.files().into_keys().collect();
    assert!(
        names
            .iter()
            .all(|name| !name.contains("checker") && !name.starts_with("steps/")),
        "{names:?}"
    );
    let limitations = judged.manifest["limitations"].as_array().unwrap();
    for text in [
        "这次判定没有检验机，被测机是平级虚拟机",
        "判定时被测机没有网卡（定义的网络是 ssh）",
    ] {
        assert!(limitations.iter().any(|one| one == text), "{limitations:?}");
    }
}

#[test]
fn what_keeps_a_checker_from_starting_is_told_before_anything_begins() {
    // No image, one that is not whole, and no room for the two machines.
    let bench = Bench::with("checker-refused", |config| {
        config.limits = BudgetLimits {
            max_count: 4,
            max_memory_mb: 4096 + 512 + MEMORY_MB - 1,
        };
    });
    let images = bench.home().join("checker-image");
    bench.write("check.yaml", &check_of(EXEC));
    let call = || {
        bench
            .client
            .call("verify.run", json!({"env": "dev", "file": "check.yaml"}))
    };
    let frame = call();
    assert_eq!(error_code(&frame), "SYSEMBLE_BUDGET_EXCEEDED", "{frame}");

    fs::write(images.join("checker.img"), [6u8; 512]).unwrap();
    let frame = call();
    assert_eq!(error_code(&frame), "SYSEMBLE_HOST_UNSUPPORTED", "{frame}");
    assert!(error_message(&frame).contains("512 bytes"), "{frame}");
    fs::remove_file(images.join(image::MANIFEST_FILE)).unwrap();
    let frame = call();
    assert_eq!(error_code(&frame), "SYSEMBLE_HOST_UNSUPPORTED", "{frame}");
    assert!(
        error_message(&frame).contains(&images.display().to_string()),
        "{frame}"
    );
    assert_eq!(bench.host.with(|state| state.launched.len()), 0);

    // An image of the right size with other bytes: known once it is taken,
    // before there is evidence.
    let bench = Bench::new("checker-other-bytes");
    fs::write(bench.home().join("checker-image/checker.img"), [8u8; 4096]).unwrap();
    let job = bench.start(EXEC);
    let waited = bench.client.wait_job(&job, 60);
    assert_eq!(waited["result"]["state"], "failed", "{waited}");
    let message = waited["result"]["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("not the one its manifest names"),
        "{message}"
    );
    assert_eq!(bench.host.with(|state| state.launched.len()), 0);
    bench.assert_torn_down();
}

#[test]
fn cancelling_while_the_checker_is_at_work_ends_with_the_limit_of_the_step() {
    let bench = Bench::with("checker-cancel-work", |config| {
        config.checker.patience.grace = Duration::from_millis(300);
    });
    bench.host.with(|state| state.trouble = Trouble::NeverDone);
    let job = bench.start(&format!(
        "  - assert: {{exec: \"sleep 9\", timeout: 1}}\n{EXEC}"
    ));
    for _ in 0..2_000 {
        if bench.host.with(|state| state.asked) > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let began = std::time::Instant::now();
    bench.client.call("job.cancel", json!({"job": job}));
    let judged = bench.finished(&job);
    assert!(began.elapsed() < Duration::from_secs(10));
    assert_eq!(judged.state, "cancelled");
    assert_eq!(judged.verdict(), "inconclusive");
    assert_ne!(judged.steps[1]["verdict"], "pass");
    assert_ne!(judged.steps[1]["verdict"], "fail");
    assert_eq!(judged.steps[2]["verdict"], "inconclusive");
}
