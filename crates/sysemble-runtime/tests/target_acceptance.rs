//! The first `target.*` methods through the socket (contract L5; design 0008
//! §5.4–§5.6): up, status, down, serial. The driver is the in-memory
//! stand-in; the workspace is the same fake the other tests use.

mod support;

use std::fs;
use std::sync::Arc;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::{DriverError, DriverErrorKind, FakeTarget};

const DEFINITION: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\naccess:\n  ssh:\n    user: root\n    password: test-only-password\n";

struct Bench {
    fixture: Fixture,
    runtime: sysemble_runtime::RuntimeHandle,
    driver: Arc<FakeTarget>,
}

impl Bench {
    fn new(tag: &str) -> Bench {
        let fixture = Fixture::new(tag);
        let driver = Arc::new(FakeTarget::new());
        let config = fixture.config().with_target_driver(driver.clone());
        let runtime = fixture.start_with(config, true, false, None);
        Bench {
            fixture,
            runtime,
            driver,
        }
    }

    fn client(&self) -> Client {
        Client::new(self.runtime.socket_path())
    }

    /// A ready workspace `dev` with `target.yaml` in its shared directory.
    fn with_workspace(tag: &str) -> (Bench, Client) {
        let bench = Bench::new(tag);
        let client = bench.client();
        let waited = client.up("dev", &bench.fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::write(bench.fixture.repo.join("target.yaml"), DEFINITION).unwrap();
        (bench, client)
    }

    /// Where the host keeps the target `main` of workspace `dev` (design
    /// 0008 §8.6: one directory per target).
    fn target_dir(&self) -> std::path::PathBuf {
        self.fixture.home.path().join("targets/dev/main")
    }
}

fn ok(frame: &Value) -> &Value {
    assert!(frame.get("result").is_some(), "expected a result: {frame}");
    &frame["result"]
}

fn up_new(client: &Client) -> Value {
    client.call("target.up", json!({"env": "dev", "file": "target.yaml"}))
}

#[test]
fn a_target_is_started_watched_stopped_started_again_and_removed() {
    let (bench, client) = Bench::with_workspace("tg-life");
    assert_eq!(
        error_code(&client.call("target.status", json!({"env": "dev"}))),
        "SYSEMBLE_NOT_FOUND"
    );

    let up = up_new(&client);
    assert_eq!(
        ok(&up),
        &json!({"created": true, "arch": "x86_64", "memory_mb": 256, "display": true, "access": "ssh", "backend": "emulated"})
    );
    // The definition reached the driver translated, without the password.
    let launch = bench.driver.launch().unwrap();
    assert_eq!(launch.main.path, "/work/out/disk.img");
    assert_eq!(launch.ssh_guest_port, Some(22));
    assert!(!serde_json::to_string(&launch)
        .unwrap()
        .contains("test-only-password"));

    let status = client.call("target.status", json!({"env": "dev"}));
    let status = ok(&status);
    assert_eq!(status["state"], "running");
    assert_eq!(status["exit_code"], Value::Null);
    assert_eq!(status["display_mode"], "graphics");
    assert_eq!(status["access"], "ssh");
    assert_eq!(status["stages"], json!([]));
    assert_eq!(status["checkpoints"], json!([]));

    bench
        .driver
        .print_serial(b"\x1b[32m[  OK  ]\x1b[0m Reached target\r\ndebian login: ");
    let serial = client.call("target.serial", json!({"env": "dev"}));
    assert_eq!(
        ok(&serial)["text"],
        "[  OK  ] Reached target\ndebian login: "
    );
    let offset = ok(&serial)["offset"].as_u64().unwrap();
    let nothing_new = client.call("target.serial", json!({"env": "dev", "since": offset}));
    assert_eq!(ok(&nothing_new), &json!({"text": "", "offset": offset}));
    let tail = client.call("target.serial", json!({"env": "dev", "tail": 1}));
    assert_eq!(ok(&tail)["text"], "debian login: ");

    let kept = client.call("target.down", json!({"env": "dev", "keep": true}));
    assert_eq!(ok(&kept), &json!({"was": "running", "kept": true}));
    let stopped = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(ok(&stopped)["state"], "stopped");
    assert!(ok(&stopped)["stopped_at"].is_string());
    // The log of the last boot is still answered.
    assert_eq!(
        ok(&client.call("target.serial", json!({"env": "dev", "tail": 1})))["text"],
        "debian login: "
    );

    let again = client.call("target.up", json!({"env": "dev"}));
    assert_eq!(ok(&again)["created"], false);
    assert_eq!(ok(&again)["access"], "ssh");

    let gone = client.call("target.down", json!({"env": "dev"}));
    assert_eq!(ok(&gone), &json!({"was": "running", "kept": false}));
    assert!(
        !bench.target_dir().exists(),
        "frames, logs and record go with it"
    );
    assert_eq!(
        error_code(&client.call("target.status", json!({"env": "dev"}))),
        "SYSEMBLE_NOT_FOUND"
    );
    // Stopping what is not there succeeds.
    let nothing = client.call("target.down", json!({"env": "dev"}));
    assert_eq!(ok(&nothing), &json!({"was": null, "kept": false}));
    let without = client.call("target.up", json!({"env": "dev"}));
    assert_eq!(error_code(&without), "SYSEMBLE_NOT_FOUND");
    assert!(without["error"]["next"].to_string().contains("--file"));
}

#[test]
fn a_workspace_holds_one_target_whether_running_or_stopped() {
    let (_bench, client) = Bench::with_workspace("tg-one");
    ok(&up_new(&client));
    for params in [
        json!({"env": "dev", "file": "target.yaml"}),
        json!({"env": "dev"}),
    ] {
        let second = client.call("target.up", params);
        assert_eq!(error_code(&second), "SYSEMBLE_BUSY", "{second}");
        assert!(second["error"]["next"]
            .to_string()
            .contains("target down dev"));
    }
    ok(&client.call("target.down", json!({"env": "dev", "keep": true})));
    let onto_stopped = up_new(&client);
    assert_eq!(error_code(&onto_stopped), "SYSEMBLE_BUSY", "{onto_stopped}");
}

#[test]
fn the_workspace_is_checked_before_the_target() {
    let bench = Bench::new("tg-workspace");
    let client = bench.client();
    for (method, params) in [
        ("target.up", json!({"env": "nope", "file": "target.yaml"})),
        ("target.status", json!({"env": "nope"})),
        ("target.down", json!({"env": "nope"})),
        ("target.serial", json!({"env": "nope"})),
    ] {
        assert_eq!(
            error_code(&client.call(method, params)),
            "SYSEMBLE_NOT_FOUND",
            "{method}"
        );
    }
    let waited = client.up("dev", &bench.fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    fs::write(bench.fixture.repo.join("target.yaml"), DEFINITION).unwrap();
    ok(&up_new(&client));
    ok(&client.call("env.down", json!({"env": "dev"})));
    // A stopped workspace: the answer M1 gives a command, not "not ready".
    for (method, params) in [
        ("target.up", json!({"env": "dev", "file": "target.yaml"})),
        ("target.down", json!({"env": "dev"})),
        ("target.serial", json!({"env": "dev"})),
    ] {
        let frame = client.call(method, params);
        assert_eq!(error_code(&frame), "SYSEMBLE_BUSY", "{method}: {frame}");
    }
    assert!(
        bench.driver.calls().iter().all(|call| call == "up"),
        "{:?}",
        bench.driver.calls()
    );
}

#[test]
fn target_status_answers_from_the_record_while_the_workspace_is_stopped() {
    let (bench, client) = Bench::with_workspace("tg-stopped-status");
    ok(&client.call("env.down", json!({"env": "dev"})));
    // No target is still not found, stopped workspace or not.
    let missing = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND", "{missing}");
    let waited = client.up("dev", &bench.fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    ok(&up_new(&client));
    ok(&client.call("env.down", json!({"env": "dev"})));
    bench.driver.lose_the_emulator();
    let no_frame = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(ok(&no_frame)["display_mode"], "graphics", "{no_frame}");

    // Take a text-mode frame while the target runs, then stop the
    // workspace: the record's last mode is still the one to report.
    let waited = client.up("dev", &bench.fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    ok(&client.call("target.up", json!({"env": "dev"})));
    bench.driver.show(720, 400, b"text-screen-picture");
    bench.driver.show_text(&["host login:"]);
    let running = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(ok(&running)["display_mode"], "text", "{running}");
    ok(&client.call("env.down", json!({"env": "dev"})));
    for (lang, warning) in [
        ("zh", "工位停着，这是记录里最后的状态（`dev`）"),
        (
            "en",
            "the workspace is stopped; this is the last state on record (`dev`)",
        ),
    ] {
        let status = client.call_in_lang("target.status", json!({"env": "dev"}), lang);
        let status = ok(&status);
        assert_eq!(status["state"], "stopped", "{status}");
        assert_eq!(status["stages"], json!([]), "{status}");
        assert_eq!(status["display_mode"], "text", "{status}");
        assert_eq!(status["access"], Value::Null, "{status}");
        assert_eq!(status["last_frame_at"], Value::Null, "{status}");
        assert_eq!(status["warnings"], json!([warning]), "{status}");
    }
}

#[test]
fn target_status_is_busy_while_the_workspace_is_starting_or_stopping() {
    let fixture = Fixture::new("tg-status-transition");
    let driver = Arc::new(FakeTarget::new());
    let runtime = fixture.start_with(
        fixture.config().with_target_driver(driver.clone()),
        true,
        false,
        None,
    );
    let client = Client::new(runtime.socket_path());
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    fs::write(fixture.repo.join("target.yaml"), DEFINITION).unwrap();
    ok(&up_new(&client));
    drop(runtime);

    let record_path = fixture.home.path().join("workspaces/dev/workspace.json");
    for state in ["starting", "stopping"] {
        let mut record: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        record["state"] = json!(state);
        fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
        let runtime = fixture.start_with(
            fixture.config().with_target_driver(driver.clone()),
            true,
            false,
            None,
        );
        let client = Client::new(runtime.socket_path());
        let frame = client.call("target.status", json!({"env": "dev"}));
        assert_eq!(error_code(&frame), "SYSEMBLE_BUSY", "{state}: {frame}");
        assert!(
            frame["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains(&format!("state {state}"))),
            "{state}: {frame}"
        );
        drop(runtime);
    }
}

#[test]
fn target_up_file_with_a_stopped_target_names_both_ways() {
    let (_bench, client) = Bench::with_workspace("tg-up-file-stopped");
    ok(&up_new(&client));
    let running = up_new(&client);
    assert_eq!(error_code(&running), "SYSEMBLE_BUSY", "{running}");
    assert!(
        running["error"]["message"]
            .as_str()
            .is_some_and(|text| text.contains("already has a target") && text.contains("(running)")),
        "{running}"
    );
    assert!(
        running["error"]["next"]
            .as_str()
            .is_some_and(|text| text.contains("stop and remove it first: sysemble target down dev")),
        "{running}"
    );
    ok(&client.call("target.down", json!({"env": "dev", "keep": true})));
    for (lang, again, replace, without_file) in [
        ("zh", "原样再启动", "按新定义换掉", "不带 `file`"),
        (
            "en",
            "start it again as it is",
            "replace it",
            "without `file`",
        ),
    ] {
        let busy = client.call_in_lang(
            "target.up",
            json!({"env": "dev", "file": "target.yaml"}),
            lang,
        );
        assert_eq!(error_code(&busy), "SYSEMBLE_BUSY", "{busy}");
        let message = busy["error"]["message"].as_str().unwrap_or("");
        let next = busy["error"]["next"].as_str().unwrap_or("");
        for text in [message, next] {
            assert!(text.contains(again), "{busy}");
            assert!(text.contains(replace), "{busy}");
            assert!(text.contains(without_file), "{busy}");
            assert!(
                text.contains("target up") && text.contains("target down"),
                "{busy}"
            );
        }
        assert!(
            next.contains("sysemble target up dev") && next.contains("sysemble target down dev"),
            "{busy}"
        );
    }
}

#[test]
fn stopping_the_workspace_stops_its_target_and_keeps_it() {
    // M3 contract N5 and N14 item 15: the target stops with the machine it
    // runs in and is started again, without its definition, once the
    // workspace is back. (In M2 the host forgot it; design 0008 §8.6.)
    let (bench, client) = Bench::with_workspace("tg-stop");
    ok(&up_new(&client));
    assert!(bench.target_dir().join("target.json").is_file());
    ok(&client.call("env.down", json!({"env": "dev"})));
    assert!(
        bench.target_dir().join("target.json").is_file(),
        "the host keeps the target"
    );
    // While the workspace is stopped the list answers from the record.
    let listed = ok(&client.call("target.list", json!({"env": "dev"}))).clone();
    assert_eq!(
        listed["targets"],
        json!([{"name": "main", "state": "stopped", "memory_mb": 256, "display": true, "pointer": false, "networks": [], "made_by": "agent"}]),
        "{listed}"
    );
    // The stand-in driver does not know its machine stopped: told here.
    bench.driver.lose_the_emulator();
    let waited = client.up("dev", &bench.fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    assert_eq!(
        ok(&client.call("target.status", json!({"env": "dev"})))["state"],
        "stopped"
    );
    let calls_before = bench.driver.calls().len();
    ok(&client.call("target.up", json!({"env": "dev"})));
    assert_eq!(
        bench.driver.calls()[calls_before..]
            .iter()
            .filter(|call| *call == "resume")
            .count(),
        1,
        "{:?}",
        bench.driver.calls()
    );
    assert_eq!(
        ok(&client.call("target.status", json!({"env": "dev"})))["state"],
        "running"
    );
}

#[test]
fn restoring_resetting_and_removing_the_workspace_take_its_target_too() {
    let (bench, client) = Bench::with_workspace("tg-disk");
    let gone = |after: &str| {
        assert!(
            !bench.target_dir().exists(),
            "the host still has the target after {after}"
        );
    };

    // A checkpoint of the workspace leaves the target alone.
    ok(&up_new(&client));
    ok(&client.call("env.checkpoint", json!({"env": "dev"})));
    assert!(bench.target_dir().join("target.json").is_file());

    // Going back to it does not: the disk under the target is another one.
    ok(&client.call("env.restore", json!({"env": "dev", "checkpoint": "c1"})));
    gone("env.restore");
    assert_eq!(
        error_code(&client.call("target.status", json!({"env": "dev"}))),
        "SYSEMBLE_NOT_FOUND"
    );

    ok(&up_new(&client));
    ok(&client.call("env.reset", json!({"env": "dev"})));
    gone("env.reset");
    assert_eq!(
        error_code(&client.call("target.serial", json!({"env": "dev"}))),
        "SYSEMBLE_NOT_FOUND"
    );

    // Removing the workspace (archiving it goes the same way) removes what
    // the host knows of its target.
    ok(&up_new(&client));
    let removed = client.call("env.rm", json!({"env": "dev"}));
    assert_eq!(ok(&removed)["removed"], true, "{removed}");
    gone("env.rm");
    assert_eq!(
        error_code(&client.call("target.status", json!({"env": "dev"}))),
        "SYSEMBLE_NOT_FOUND"
    );
}

#[test]
fn a_runtime_restart_leaves_no_target_behind() {
    let (bench, client) = Bench::with_workspace("tg-restart");
    ok(&up_new(&client));
    assert!(bench.target_dir().join("target.json").is_file());
    let Bench {
        fixture,
        runtime,
        driver,
    } = bench;
    drop(client);
    runtime.shutdown();
    drop(runtime);
    // Whatever way the runtime went away, recovery finds no workspace
    // running, and so no target: a record left on disk is removed.
    fs::create_dir_all(fixture.home.path().join("targets/dev")).unwrap();
    fs::write(fixture.home.path().join("targets/dev/target.json"), b"{}").unwrap();
    let config = fixture.config().with_target_driver(driver);
    let runtime = fixture.start_with(config, true, true, None);
    let client = Client::new(runtime.socket_path());
    assert!(wait_until(std::time::Duration::from_secs(10), || {
        client.call("hello", json!({}))["result"]["ready"] == true
    }));
    assert!(!fixture.home.path().join("targets/dev").exists());
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    assert_eq!(
        error_code(&client.call("target.status", json!({"env": "dev"}))),
        "SYSEMBLE_NOT_FOUND"
    );
}

#[test]
fn the_definition_file_is_read_with_suspicion() {
    let (bench, client) = Bench::with_workspace("tg-file");
    let repo = &bench.fixture.repo;

    let missing = client.call("target.up", json!({"env": "dev", "file": "nope.yaml"}));
    assert_eq!(error_code(&missing), "SYSEMBLE_NOT_FOUND", "{missing}");

    // A link to a file of the host: not followed, and nothing of it leaks.
    let secret = bench.fixture.home.path().join("host-secret");
    fs::write(&secret, "HOST-SECRET-CONTENT: 1\n").unwrap();
    std::os::unix::fs::symlink(&secret, repo.join("link.yaml")).unwrap();
    let linked = client.call("target.up", json!({"env": "dev", "file": "link.yaml"}));
    assert_eq!(error_code(&linked), "SYSEMBLE_NOT_FOUND", "{linked}");
    assert!(
        !linked.to_string().contains("HOST-SECRET-CONTENT"),
        "{linked}"
    );
    // A directory on the way that is a link.
    std::os::unix::fs::symlink(bench.fixture.home.path(), repo.join("out")).unwrap();
    let through = client.call(
        "target.up",
        json!({"env": "dev", "file": "out/host-secret"}),
    );
    assert_eq!(error_code(&through), "SYSEMBLE_NOT_FOUND", "{through}");
    assert!(
        !through.to_string().contains("HOST-SECRET-CONTENT"),
        "{through}"
    );

    for bad in ["../target.yaml", "/etc/passwd", "a/../b.yaml"] {
        let frame = client.call("target.up", json!({"env": "dev", "file": bad}));
        assert_eq!(
            error_code(&frame),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{bad}: {frame}"
        );
    }

    fs::write(repo.join("broken.yaml"), "image: [unclosed\n").unwrap();
    let broken = client.call("target.up", json!({"env": "dev", "file": "broken.yaml"}));
    assert_eq!(error_code(&broken), "SYSEMBLE_INVALID_ARGUMENT", "{broken}");

    fs::write(
        repo.join("wrong.yaml"),
        DEFINITION.replace("x86_64", "aarch64\nfirmware: bios"),
    )
    .unwrap();
    let wrong = client.call("target.up", json!({"env": "dev", "file": "wrong.yaml"}));
    assert_eq!(error_code(&wrong), "SYSEMBLE_INVALID_ARGUMENT", "{wrong}");
    assert!(
        wrong["error"]["message"].to_string().contains("firmware"),
        "{wrong}"
    );

    fs::write(
        repo.join("big.yaml"),
        DEFINITION.replace("memory_mb: 256", "memory_mb: 999999"),
    )
    .unwrap();
    let big = client.call("target.up", json!({"env": "dev", "file": "big.yaml"}));
    assert_eq!(error_code(&big), "SYSEMBLE_INVALID_ARGUMENT", "{big}");
    assert!(
        big["error"]["message"].to_string().contains("memory_mb"),
        "{big}"
    );

    // None of these reached the driver.
    assert!(
        bench.driver.calls().is_empty(),
        "{:?}",
        bench.driver.calls()
    );
    assert!(!bench.target_dir().exists());
}

#[test]
fn an_emulator_that_does_not_start_is_reported_with_what_it_said() {
    let (bench, client) = Bench::with_workspace("tg-startfail");
    let mut failure = DriverError::new(DriverErrorKind::StartFailed, "the emulator exited at once");
    failure.stderr_tail =
        vec!["qemu-system-x86_64: -netdev user: Could not set up host forwarding rule".to_string()];
    bench.driver.fail_next_start(failure);
    let failed = up_new(&client);
    assert_eq!(error_code(&failed), "SYSEMBLE_TARGET_EXITED", "{failed}");
    assert_eq!(failed["error"]["retryable"], false);
    assert!(
        failed["error"]["message"]
            .to_string()
            .contains("host forwarding rule"),
        "{failed}"
    );
    assert_eq!(
        error_code(&client.call("target.status", json!({"env": "dev"}))),
        "SYSEMBLE_NOT_FOUND"
    );
    assert!(!bench.target_dir().join("target.json").exists());
}

#[test]
fn a_target_that_stops_or_vanishes_is_noticed_when_asked() {
    let (bench, client) = Bench::with_workspace("tg-observed");
    ok(&up_new(&client));
    bench.driver.exit_by_itself(0);
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(ok(&status)["state"], "stopped");
    assert_eq!(ok(&status)["exit_code"], 0);
    ok(&client.call("target.up", json!({"env": "dev"})));

    bench.driver.vanish();
    assert_eq!(
        error_code(&client.call("target.serial", json!({"env": "dev"}))),
        "SYSEMBLE_NOT_FOUND"
    );
    assert!(!bench.target_dir().exists());
    // With the record gone the request is handled as "there is none".
    ok(&up_new(&client));
    bench.driver.vanish();
    let down = client.call("target.down", json!({"env": "dev"}));
    assert_eq!(ok(&down), &json!({"was": null, "kept": false}));
}

#[test]
fn the_password_stays_out_of_what_the_tool_writes() {
    let (bench, client) = Bench::with_workspace("tg-secret");
    ok(&up_new(&client));
    bench.driver.print_serial(b"boot\n");
    ok(&client.call("target.serial", json!({"env": "dev"})));
    ok(&client.call("target.status", json!({"env": "dev"})));
    let record = fs::read_to_string(bench.target_dir().join("target.json")).unwrap();
    assert!(!record.contains("test-only-password"), "{record}");
    // The operation log records the calls, not the definition's contents.
    let mut logged = String::new();
    for entry in fs::read_dir(bench.fixture.home.path().join("oplog"))
        .unwrap()
        .flatten()
    {
        logged.push_str(&fs::read_to_string(entry.path()).unwrap_or_default());
    }
    assert!(logged.contains("target.up"), "the call is logged");
    assert!(!logged.contains("test-only-password"));
}

// ---------------------------------------------------------------------------
// the real driver, through the executor
// ---------------------------------------------------------------------------

#[test]
fn the_real_driver_runs_the_tool_as_root_and_puts_it_back_only_when_it_is_gone() {
    // No stand-in driver here: the runtime builds its own, which runs the
    // tool through the executor. The executor's answers are scripted.
    let fixture = Fixture::new("tg-real-driver");
    let scripted = Arc::new(ScriptedExecutor::new());
    let mut config = fixture.config();
    config.executor = scripted.clone();
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let seen = || scripted.capture_requests.lock().unwrap().len();
    const NOTHING_THERE: &str = "{\"state\":\"absent\",\"was\":\"absent\",\"exit\":null}\n";

    // The tool prints nothing and fails, and the workspace says it is not
    // there (the machine was restarted underneath). It is put back and the
    // command is run once more.
    let before = seen();
    scripted.answer_capture(1, "");
    scripted.answer_capture(0, "absent\n");
    scripted.answer_capture(0, NOTHING_THERE);
    let down = client.call("target.down", json!({"env": "dev"}));
    assert_eq!(ok(&down)["was"], Value::Null, "{down}");
    let requests = scripted.capture_requests.lock().unwrap()[before..].to_vec();
    assert_eq!(requests.len(), 3, "{requests:?}");
    for request in [&requests[0], &requests[2]] {
        // As root, never waiting for a password, and the one tool.
        assert_eq!(
            request.argv[..5],
            [
                "sudo",
                "-n",
                "/run/sysemble-tools/sysemble-guest",
                "target",
                "down"
            ],
            "{:?}",
            request.argv
        );
    }
    // In between, the one question; it is asked as root too.
    assert_eq!(
        requests[1].argv,
        [
            "sudo",
            "-n",
            "sh",
            "-c",
            "test -e /run/sysemble-tools/sysemble-guest && echo present || echo absent"
        ]
    );

    // A tool that answers is asked once.
    let before = seen();
    scripted.answer_capture(0, NOTHING_THERE);
    ok(&client.call("target.down", json!({"env": "dev"})));
    assert_eq!(seen() - before, 1);

    // The tool is there and ended without a word (killed, say): it may have
    // done part of the work, so it is not run again. Said as it is, with the
    // one fact there is.
    let before = seen();
    scripted.answer_capture(137, "");
    scripted.answer_capture(0, "present\n");
    let failed = client.call("target.down", json!({"env": "dev"}));
    assert_eq!(error_code(&failed), "SYSEMBLE_INTERNAL", "{failed}");
    let message = failed["error"]["message"].as_str().unwrap();
    assert!(message.contains("exit code 137"), "{message}");
    assert_eq!(seen() - before, 2, "the command was run again");

    // Put back and still nothing: the second result, as it is.
    scripted.answer_capture(1, "");
    scripted.answer_capture(0, "absent\n");
    scripted.answer_capture(126, "");
    let failed = client.call("target.down", json!({"env": "dev"}));
    assert_eq!(error_code(&failed), "SYSEMBLE_INTERNAL", "{failed}");
    let message = failed["error"]["message"].as_str().unwrap();
    assert!(message.contains("exit code 126"), "{message}");
}
