//! Integration tests for the desktop runtime host (task items 1–8).
//!
//! The host is assembled exactly as the app assembles it, on a temporary
//! `SYSEMBLE_HOME`, with the fake helper and the local executor from
//! `sysemble-testhost`. No virtual machine is started.

mod support;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde_json::json;
use sysemble_api::i18n::has_chinese;
use sysemble_api::Lang;
use sysemble_desktop_lib::host::quit::{QuitAction, QuitPlan};
use sysemble_desktop_lib::host::{DesktopApp, StartOutcome};

fn repo_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repository root")
}

#[test]
fn app_assembly_starts_a_runtime_the_cli_can_see() {
    let fixture = support::Fixture::new("cli");
    let host = fixture.start();
    assert!(
        support::wait_until(Duration::from_secs(15), || fixture.socket().exists()),
        "the socket did not appear at {}",
        fixture.socket().display()
    );
    assert!(support::wait_ready(&host), "the runtime never became ready");

    let hello = support::socket_frame(&fixture.socket(), "hello", json!({}), "agent");
    assert_eq!(hello["result"]["ready"], true, "hello: {hello}");
    assert_eq!(hello["result"]["protocol"], 11);

    let cli = repo_root().join("target/debug/sysemble");
    if !cli.is_file() {
        // The desktop workspace is its own Cargo workspace; CI's desktop job
        // does not build the root workspace. The check still runs on a
        // developer machine and in the root workspace job.
        eprintln!(
            "skipping the CLI check: {} has not been built",
            cli.display()
        );
    } else {
        let output = Command::new(&cli)
            .arg("version")
            .env("SYSEMBLE_HOME", fixture.home())
            .env("SYSEMBLE_NO_AUTOSTART", "1")
            .output()
            .expect("run the repository command line");
        assert!(
            output.status.success(),
            "sysemble version failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("runtime:"), "CLI output:\n{stdout}");
        assert!(stdout.contains("(ready)"), "CLI output:\n{stdout}");
    }

    host.shutdown();
}

#[test]
fn in_process_calls_are_user_and_socket_calls_are_agent() {
    let fixture = support::Fixture::new("control");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    support::up(&host, "dev", &fixture.repo);

    // The app's own calls act as the user.
    let takeover = host.takeover("dev");
    assert!(takeover.ok, "{:?}", takeover.error);
    assert_eq!(takeover.data.unwrap()["owner"], "user");

    // A socket request that claims `actor: user` is still an agent (revised
    // K3): the runtime does not trust the declared actor.
    let blocked = support::socket_frame(
        &fixture.socket(),
        "env.exec",
        json!({"env": "dev", "argv": ["true"]}),
        "user",
    );
    assert_eq!(
        support::socket_error_code(&blocked),
        "SYSEMBLE_USER_IN_CONTROL",
        "blocked frame: {blocked}"
    );

    let handback = host.handback("dev");
    assert!(handback.ok, "{:?}", handback.error);
    assert_eq!(handback.data.unwrap()["owner"], "agent");

    // Control is really back: the same socket call now runs.
    let allowed = support::socket_frame(
        &fixture.socket(),
        "env.exec",
        json!({"env": "dev", "argv": ["true"]}),
        "agent",
    );
    assert_eq!(
        allowed["result"]["exit_code"], 0,
        "allowed frame: {allowed}"
    );

    host.shutdown();
}

#[test]
fn a_socket_takeover_is_rejected() {
    let fixture = support::Fixture::new("socket-takeover");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    support::up(&host, "dev", &fixture.repo);

    let rejected = support::socket_frame(
        &fixture.socket(),
        "env.takeover",
        json!({"env": "dev"}),
        "user",
    );
    assert_eq!(
        support::socket_error_code(&rejected),
        "SYSEMBLE_USER_IN_CONTROL",
        "rejected frame: {rejected}"
    );

    // The workspace is still owned by the agent.
    let list = host.call("env.list", json!({})).expect("env.list");
    assert_eq!(list["envs"][0]["owner"], "agent");

    host.shutdown();
}

#[test]
fn a_second_instance_does_not_start_a_second_runtime() {
    let fixture = support::Fixture::new("second");
    let host = fixture.start();
    assert!(support::wait_ready(&host));

    let lock_before = fs::read_to_string(fixture.home().join("run/app.lock"))
        .expect("the runtime writes its lock");
    let activation = fixture.home().join("run/app.activate");

    // A normal second launch asks the running instance for its window.
    let second = DesktopApp::start(fixture.options()).expect("second start");
    assert!(
        matches!(second, StartOutcome::SecondInstance { .. }),
        "the second instance must not own a runtime"
    );
    assert!(second.activate_existing().expect("activation request"));
    assert!(
        activation.exists(),
        "the activation request was not written"
    );
    fs::remove_file(&activation).unwrap();

    // A background second launch does nothing at all.
    let mut background = fixture.options();
    background.background = true;
    let second = DesktopApp::start(background).expect("background second start");
    assert!(matches!(second, StartOutcome::SecondInstance { .. }));
    assert!(!second.activate_existing().unwrap());
    assert!(
        !activation.exists(),
        "a background launch must not activate"
    );

    // The first runtime is untouched and still answers.
    let lock_after =
        fs::read_to_string(fixture.home().join("run/app.lock")).expect("the lock still exists");
    assert_eq!(lock_before, lock_after);
    let hello = support::socket_frame(&fixture.socket(), "hello", json!({}), "agent");
    assert_eq!(hello["result"]["ready"], true, "hello: {hello}");

    host.shutdown();
}

#[test]
fn missing_components_are_reported_and_errors_are_clear() {
    // --- helper missing ---------------------------------------------------
    let helper_fixture = support::Fixture::new("missing-helper");
    let mut options = helper_fixture.options();
    let missing_helper = helper_fixture.home().join("no-such-helper");
    options.overrides.helper = Some(missing_helper.clone());
    let host = match DesktopApp::start(options).expect("assembly must not fail") {
        StartOutcome::Running(host) => *host,
        other => panic!("expected a running host, got {}", other.is_running()),
    };
    assert!(support::wait_ready(&host));
    let snapshot = serde_json::to_value(host.snapshot()).unwrap();
    assert!(
        support::missing_component_kinds(&snapshot).contains(&"helper".to_string()),
        "snapshot: {snapshot}"
    );
    let up = host
        .call(
            "env.up",
            json!({"name": "broken", "repo": helper_fixture.repo.display().to_string()}),
        )
        .expect("env.up is accepted");
    let job = up["job"].as_str().unwrap().to_string();
    let waited = host
        .call("job.wait", json!({"job": job, "timeout_s": 20}))
        .expect("job.wait");
    assert_eq!(waited["state"], "failed", "job: {waited}");
    let message = waited["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("no-such-helper") || message.contains("No such file"),
        "the helper failure should name the program: {waited}"
    );
    host.shutdown();

    // --- base image missing ----------------------------------------------
    let image_fixture = support::Fixture::new("missing-image");
    // The fixture starts with a valid image in the temp home; remove it so the
    // explicit missing root really leaves no image anywhere.
    fs::remove_dir_all(&image_fixture.image_root).expect("remove fixture image");
    let mut options = image_fixture.options();
    options.overrides.image_root = Some(image_fixture.home().join("no-images"));
    let host = match DesktopApp::start(options).expect("assembly must not fail") {
        StartOutcome::Running(host) => *host,
        _ => panic!("expected a running host"),
    };
    assert!(support::wait_ready(&host));
    let snapshot = serde_json::to_value(host.snapshot()).unwrap();
    assert!(support::missing_component_kinds(&snapshot).contains(&"base_image".to_string()));
    let error = host
        .call(
            "env.up",
            json!({"name": "broken", "repo": image_fixture.repo.display().to_string()}),
        )
        .expect_err("env.up must reject a missing image");
    assert_eq!(error.code.as_str(), "SYSEMBLE_HOST_UNSUPPORTED");
    assert!(
        error.message.contains("image") || error.message.contains("no-images"),
        "message: {}",
        error.message
    );
    host.shutdown();

    // --- sysemble-guest missing ------------------------------------------
    let guest_fixture = support::Fixture::new("missing-guest");
    let mut options = guest_fixture.options();
    options.overrides.guest_tool = Some(guest_fixture.home().join("no-such-guest"));
    let host = match DesktopApp::start(options).expect("assembly must not fail") {
        StartOutcome::Running(host) => *host,
        _ => panic!("expected a running host"),
    };
    assert!(support::wait_ready(&host));
    let snapshot = serde_json::to_value(host.snapshot()).unwrap();
    assert!(support::missing_component_kinds(&snapshot).contains(&"guest_tool".to_string()));
    // `env.up` does not need the guest tool and still works.
    support::up(&host, "dev", &guest_fixture.repo);
    let error = host
        .call("env.checkpoint", json!({"env": "dev"}))
        .expect_err("checkpoint needs sysemble-guest");
    assert_eq!(error.code.as_str(), "SYSEMBLE_INTERNAL");
    assert!(
        error.message.contains("sysemble-guest"),
        "message: {}",
        error.message
    );
    host.shutdown();
}

#[test]
fn the_dashboard_keeps_runtime_fields_and_shows_action_errors() {
    let fixture = support::Fixture::new("dashboard");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    let status = support::up(&host, "dev", &fixture.repo);

    let list = host.call("env.list", json!({})).expect("env.list");
    let item = list["envs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "dev")
        .cloned()
        .expect("dev in env.list");
    let jobs = host.call("job.list", json!({})).expect("job.list");
    let history = host
        .call("history.query", json!({"limit": 50}))
        .expect("history.query");

    let snapshot = serde_json::to_value(host.snapshot()).unwrap();
    let station = snapshot["stations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|view| view["list"]["name"] == "dev")
        .expect("dev row");
    assert_eq!(station["list"], item, "the env.list row lost no fields");
    assert_eq!(
        station["status"], status,
        "the env.status result lost no fields"
    );
    assert_eq!(
        snapshot["jobs"].as_array().unwrap().len(),
        jobs["jobs"].as_array().unwrap().len()
    );
    assert_eq!(
        snapshot["history"].as_array().unwrap().len(),
        history["records"].as_array().unwrap().len()
    );
    assert!(
        history["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|record| record["method"] == "env.up"),
        "the env.up job should be in the operation log: {history}"
    );

    // A runtime error reaches the window data with its code and message.
    let error = host.takeover("no-such-workspace");
    assert!(!error.ok);
    let ui_error = error.error.expect("an error object");
    assert_eq!(ui_error.code, "SYSEMBLE_NOT_FOUND");
    assert!(!ui_error.message.is_empty());
    assert_eq!(ui_error.method, "env.takeover");

    host.shutdown();
}

/// The page redraws whenever two snapshots differ, and a redraw closes an
/// open menu and drops focus. So a snapshot of an unchanged runtime must be
/// identical one poll later, with or without a workspace running, and a real
/// change must still show.
#[test]
fn a_snapshot_changes_only_when_something_it_shows_changes() {
    let fixture = support::Fixture::new("stable-snapshot");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    let poll = Duration::from_millis(1600);
    let text = |host: &DesktopApp| serde_json::to_string(&host.snapshot()).unwrap();

    // Nothing running. Setup work started at launch may still be finishing,
    // so wait for it to settle before comparing.
    let idle = host.snapshot();
    let settled = support::wait_until(Duration::from_secs(20), || {
        let now = host.snapshot();
        now.setup == idle.setup && now.errors.is_empty()
    });
    assert!(settled, "setup never settled");
    let first = text(&host);
    std::thread::sleep(poll);
    let second = text(&host);
    assert_eq!(
        first, second,
        "an idle runtime produced two different snapshots"
    );

    // One workspace running, nobody doing anything.
    support::up(&host, "dev", &fixture.repo);
    std::thread::sleep(Duration::from_millis(300));
    let running = text(&host);
    assert_ne!(second, running, "starting a workspace did not show");
    std::thread::sleep(poll);
    let still_running = text(&host);
    assert_eq!(
        running, still_running,
        "a running, idle workspace produced two different snapshots"
    );

    // A real change is visible.
    assert!(host.takeover("dev").ok);
    let taken = text(&host);
    assert_ne!(still_running, taken, "a takeover did not show");

    support::down(&host, "dev");
    host.shutdown();
}

#[test]
fn a_takeover_can_be_undone_and_a_terminal_is_only_for_a_workspace_the_user_controls() {
    let fixture = support::Fixture::new("handover");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    support::up(&host, "dev", &fixture.repo);
    let disk = fixture.home().join("workspaces/dev/vm-disk.img");

    // Not the user's yet: no terminal.
    let refused = host.station_action("dev", "terminal");
    assert!(!refused.ok);
    assert_eq!(
        refused.error.as_ref().unwrap().code,
        "SYSEMBLE_INVALID_ARGUMENT"
    );
    assert!(!fixture.home().join("run/terminal-dev.command").exists());

    // Never taken over: no changes of the user's to compare.
    let nothing = host.station_action("dev", "changes");
    assert_eq!(nothing.error.as_ref().unwrap().code, "SYSEMBLE_NOT_FOUND");

    std::fs::write(&disk, b"before").unwrap();
    let takeover = host.station_action("dev", "takeover");
    assert!(takeover.ok, "{:?}", takeover.error);
    let taken = takeover.data.unwrap();
    assert_eq!(taken["owner"], "user");
    assert_eq!(taken["checkpoint"], "c1");

    // The script is written; nothing is started, because this host does
    // not run for a person.
    let terminal = host.station_action("dev", "terminal");
    assert!(terminal.ok, "{:?}", terminal.error);
    assert_eq!(terminal.data.unwrap()["opened"], false);
    let script = std::fs::read_to_string(fixture.home().join("run/terminal-dev.command")).unwrap();
    // On Linux the script goes on after a login that failed: the terminal
    // would close on what ssh says of it.
    let (start, lines) = if cfg!(target_os = "macos") {
        ("#!/bin/sh\nexec ssh -i '", 2)
    } else {
        ("#!/bin/sh\nssh -i '", 5)
    };
    assert!(script.starts_with(start), "{script}");
    assert_eq!(script.lines().count(), lines, "{script}");
    assert!(script.contains("StrictHostKeyChecking=yes"), "{script}");
    assert!(script.lines().nth(1).unwrap().ends_with("'"), "{script}");

    std::fs::write(&disk, b"user-broke-it").unwrap();
    let discard = host.station_action("dev", "discard");
    assert!(discard.ok, "{:?}", discard.error);
    let back = discard.data.unwrap();
    assert_eq!(back["owner"], "agent");
    assert_eq!(back["discarded"], true);
    assert_eq!(back["checkpoint"], "c2");
    assert_eq!(std::fs::read(&disk).unwrap(), b"before");

    // What the window shows afterwards comes from the status.
    let status = host.call("env.status", json!({"env": "dev"})).unwrap();
    assert_eq!(status["handover"]["before"], "c1");
    assert_eq!(status["handover"]["after"], "c2");
    assert_eq!(status["handover"]["discarded"], true);

    // Handed back: no terminal again. Undone: nothing to compare either.
    assert!(!host.station_action("dev", "terminal").ok);
    assert_eq!(
        host.station_action("dev", "changes").error.unwrap().code,
        "SYSEMBLE_NOT_FOUND"
    );

    host.shutdown();
}

#[test]
fn the_screen_of_a_target_takes_input_only_while_the_user_controls_the_workspace() {
    let fixture = support::Fixture::new("screen");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    support::up(&host, "dev", &fixture.repo);

    // The agent controls it: the window sends nothing, whatever is typed.
    for input in [
        json!({"text": "ls"}),
        json!({"keys": ["enter"]}),
        json!({"pointer": ["click:1,1"]}),
    ] {
        let refused = host.target_input("dev", None, input);
        let error = refused.error.expect("refused");
        assert_eq!(error.code, "SYSEMBLE_INVALID_ARGUMENT");
        assert!(
            error.message.contains("agent's control"),
            "{}",
            error.message
        );
    }

    assert!(host.station_action("dev", "takeover").ok);
    // Now it goes to the runtime. There is no target in this workspace, and
    // that is the runtime's answer, not the window's.
    let sent = host.target_input("dev", None, json!({"keys": ["enter"]}));
    assert_eq!(sent.error.expect("no target").code, "SYSEMBLE_NOT_FOUND");
    // One kind of input a call, and only the three kinds there are.
    for wrong in [
        json!({}),
        json!({"text": "a", "keys": ["enter"]}),
        json!({"text": "a", "to": "serial"}),
        json!({"argv": ["sh"]}),
    ] {
        let refused = host.target_input("dev", None, wrong);
        let error = refused.error.expect("refused");
        assert_eq!(error.code, "SYSEMBLE_INVALID_ARGUMENT");
        assert!(error.message.contains("exactly one"), "{}", error.message);
    }

    // Looking needs no control; without a target there is nothing to see.
    let frame = host.target_frame("dev", None, None);
    assert_eq!(frame.error.expect("no target").code, "SYSEMBLE_NOT_FOUND");
    assert!(host.station_action("dev", "handback").ok);
    let frame = host.target_frame("dev", Some("main"), Some("0000"));
    assert_eq!(frame.error.expect("no target").code, "SYSEMBLE_NOT_FOUND");

    host.shutdown();
}

#[test]
fn the_desktop_of_a_workspace_is_read_for_the_page_and_not_sent_twice() {
    use sysemble_runtime::target::picture::Picture;

    let fixture = support::Fixture::new("desk");
    // An image that starts a desktop (0.5.0 and later say so).
    let manifest = fixture
        .image_root
        .join("sysemble-vm-0.4.0/sysemble-vm.json");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace(r#""dev":{"#, r#""dev":{"display":true,"#),
    )
    .unwrap();
    // What the stand-in helper shows: 64x48, every pixel its own colour.
    let show = |shade: u8, seed: &str| {
        let mut rgb = Vec::new();
        for y in 0..48u32 {
            for x in 0..64u32 {
                rgb.extend_from_slice(&[x as u8, y as u8, shade]);
            }
        }
        let png = Picture::from_rgb(64, 48, rgb).unwrap().encode();
        std::fs::write(fixture.repo.join("fake-frame.png"), png).unwrap();
        std::fs::write(fixture.repo.join("fake-frame-seed"), seed).unwrap();
    };
    show(1, "1");

    let host = fixture.start();
    assert!(support::wait_ready(&host));
    let up = host
        .call(
            "env.up",
            json!({"name": "dev", "repo": fixture.repo.display().to_string(), "display": true}),
        )
        .expect("env.up with a display");
    let job = up["job"].as_str().expect("a job").to_string();
    let waited = host
        .call("job.wait", json!({"job": job, "timeout_s": 30}))
        .expect("job.wait");
    assert_eq!(waited["state"], "succeeded", "{waited}");
    let status = host.call("env.status", json!({"env": "dev"})).unwrap();
    assert_eq!(status["display"]["width"], 1280, "{status}");
    assert_eq!(status["display"]["window_open"], false);

    // The agent controls the workspace and the window can look all the same.
    let first = host.env_frame("dev", None);
    assert!(first.ok, "{:?}", first.error);
    let data = first.data.expect("a picture");
    assert_eq!(data["frame"]["width"], 64);
    assert_eq!(data["frame"]["height"], 48);
    let digest = data["frame"]["digest"].as_str().unwrap().to_string();
    assert!(data["png_base64"]
        .as_str()
        .is_some_and(|png| !png.is_empty()));

    // The page says which picture it has: the same one is not sent again.
    let same = host
        .env_frame("dev", Some(&digest))
        .data
        .expect("an answer");
    assert_eq!(same["unchanged"], true);
    assert_eq!(same["frame"]["digest"], digest.as_str());
    assert!(same.get("png_base64").is_none());

    // The desktop changed: the new picture comes, whatever the page has.
    show(2, "2");
    let next = host
        .env_frame("dev", Some(&digest))
        .data
        .expect("a picture");
    assert!(next.get("unchanged").is_none());
    assert_ne!(next["frame"]["digest"], digest.as_str());
    assert!(next["png_base64"]
        .as_str()
        .is_some_and(|png| !png.is_empty()));

    // In the user's hands it is the same.
    assert!(host.station_action("dev", "takeover").ok);
    assert!(host.env_frame("dev", None).ok);
    assert!(host.station_action("dev", "handback").ok);

    // A workspace without a display has no desktop to read.
    support::up(&host, "plain", &fixture.repo);
    let refused = host.env_frame("plain", None).error.expect("refused");
    assert_eq!(refused.code, "SYSEMBLE_INVALID_ARGUMENT");
    assert!(
        refused.message.contains("has no display"),
        "{}",
        refused.message
    );

    host.shutdown();
}

#[test]
fn the_fast_path_to_a_screen_opens_only_while_the_user_controls_the_workspace() {
    let fixture = support::Fixture::new("display");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    support::up(&host, "dev", &fixture.repo);

    // The agent controls it: the runtime opens nothing.
    let refused = host.display_open("dev", None);
    let error = refused.error.expect("refused");
    assert_eq!(error.code, "SYSEMBLE_INVALID_ARGUMENT");
    assert!(
        error.message.contains("agent's control"),
        "{}",
        error.message
    );

    assert!(host.station_action("dev", "takeover").ok);
    // Now the runtime looks for the target; this workspace has none.
    let none = host.display_open("dev", None);
    assert_eq!(none.error.expect("no target").code, "SYSEMBLE_NOT_FOUND");

    // With nothing open there is nothing to ask, touch or close.
    let packet = host.display_poll(1, None, 0);
    assert_eq!(packet[0], 2);
    assert_eq!(&packet[20..], b"not open");
    let touched = host.display_touch(1, json!([{"kind": "key", "code": "KeyA", "down": true}]));
    assert!(touched.error.expect("refused").message.contains("not open"));
    let wrong = host.display_touch(1, json!([{"kind": "text", "text": "ls"}]));
    assert!(wrong
        .error
        .expect("refused")
        .message
        .contains("not something done at a display"));
    let closed = host.display_close(None);
    assert_eq!(closed.data.expect("data")["closed"], false);

    // No way in was left behind in the run directory.
    let stem = sysemble_runtime::home::HomeLayout::new(host.home()).display_socket_stem();
    let start = stem
        .file_name()
        .expect("a stem")
        .to_string_lossy()
        .into_owned();
    let left: Vec<String> = std::fs::read_dir(stem.parent().expect("its directory"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(&start))
        .collect();
    assert_eq!(left, Vec::<String>::new());

    host.shutdown();
}

#[test]
fn the_app_opens_and_closes_a_workspace_window_in_the_language_of_the_interface() {
    let mut fixture = support::Fixture::new("window");
    let helper = support::ScriptedHelper::install(fixture.home());
    fixture.helper = helper.program();
    let manifest = fixture
        .image_root
        .join("sysemble-vm-0.4.0/sysemble-vm.json");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace(r#""dev":{"#, r#""dev":{"display":true,"#),
    )
    .unwrap();

    let host = fixture.start();
    assert!(support::wait_ready(&host));
    host.set_lang(Lang::En);
    let up = host
        .call(
            "env.up",
            json!({"name": "dev", "repo": fixture.repo.display().to_string(), "display": true}),
        )
        .expect("env.up with a display");
    let job = up["job"].as_str().expect("a job").to_string();
    let waited = host
        .call("job.wait", json!({"job": job, "timeout_s": 30}))
        .expect("job.wait");
    assert_eq!(waited["state"], "succeeded", "{waited}");

    // Not in the user's hands yet: refused, with what to do about it.
    let refused = host.env_window("dev", "open", None).error.expect("refused");
    assert_eq!(refused.method, "env.window");
    assert_eq!(refused.code, "SYSEMBLE_INVALID_ARGUMENT");
    assert!(!has_chinese(&refused.message), "{}", refused.message);
    assert!(refused.next.is_some_and(|next| !has_chinese(&next)));
    host.set_lang(Lang::Zh);
    let refused = host.env_window("dev", "open", None).error.expect("refused");
    assert!(has_chinese(&refused.message), "{}", refused.message);
    host.set_lang(Lang::En);

    // Nobody else may, whoever they say they are.
    let frame = support::socket_frame(
        &fixture.socket(),
        "env.window",
        json!({"env": "dev", "action": "open"}),
        "user",
    );
    assert_eq!(
        support::socket_error_code(&frame),
        "SYSEMBLE_USER_IN_CONTROL",
        "{frame}"
    );

    assert!(host.takeover("dev").ok);
    let opened = host.env_window("dev", "open", None);
    assert!(opened.ok, "{:?}", opened.error);
    let opened = opened.data.unwrap();
    assert_eq!(opened["open"], true);
    assert_eq!(opened["fullscreen"], false);
    let full = host.env_window("dev", "open", Some(true)).data.unwrap();
    assert_eq!(full["fullscreen"], true);
    let status = host.call("env.status", json!({"env": "dev"})).unwrap();
    assert_eq!(status["display"]["window_open"], true, "{status}");
    assert_eq!(status["display"]["window_known"], true);

    // Closed in the window itself: the history has it in the same language.
    helper.script(
        "dev",
        "events",
        &json!({"kind": "close", "cause": "window"}),
    );
    let row = |host: &DesktopApp| {
        let history = host.call("history.query", json!({"limit": 50})).unwrap();
        history["records"]
            .as_array()
            .unwrap()
            .iter()
            .find(|record| record["session"] == "ui:window")
            .cloned()
    };
    assert!(support::wait_until(Duration::from_secs(10), || row(&host).is_some()));
    let row = row(&host).unwrap();
    assert_eq!(row["method"], "env.window");
    assert_eq!(row["target"], "dev");
    assert_eq!(row["summary"], "window closed (close button)");

    // The next one is opened in Chinese and closed from the page.
    host.set_lang(Lang::Zh);
    assert!(host.env_window("dev", "open", None).ok);
    let closed = host.env_window("dev", "close", None).data.unwrap();
    assert_eq!(closed["open"], false);
    let commands: Vec<_> = helper
        .window_commands("dev")
        .into_iter()
        .filter(|command| command["cause"] == "app")
        .collect();
    let said: Vec<_> = commands
        .iter()
        .map(|command| {
            (
                command["action"].as_str().unwrap(),
                command["lang"].as_str(),
                command["fullscreen"].as_bool(),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            ("open", Some("en"), None),
            ("open", Some("en"), Some(true)),
            ("open", Some("zh"), None),
            ("close", None, None),
        ],
        "{commands:?}"
    );

    // A target that is not there; `close` with `fullscreen`.
    let missing = host.target_window("dev", Some("t1"), "open", None);
    let missing = missing.error.expect("no such target");
    assert_eq!(missing.method, "target.window");
    assert_eq!(missing.code, "SYSEMBLE_NOT_FOUND");
    let wrong = host.env_window("dev", "close", Some(true));
    assert_eq!(
        wrong.error.expect("refused").code,
        "SYSEMBLE_INVALID_ARGUMENT"
    );

    host.shutdown();
}

#[test]
fn the_user_opens_a_port_of_a_workspace_from_the_app_and_closes_it() {
    let fixture = support::Fixture::new("forward");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    host.set_lang(Lang::En);
    let up = host
        .call(
            "env.up",
            json!({"name": "dev", "repo": fixture.repo.display().to_string(), "network": "off"}),
        )
        .expect("env.up");
    let waited = host
        .call("job.wait", json!({"job": up["job"], "timeout_s": 30}))
        .expect("job.wait");
    assert_eq!(waited["state"], "succeeded", "{waited}");

    // The gate is on, and the user is not held by it: asking here is the yes.
    let opened = host.env_forward("dev", "add", Some(8000), None);
    assert!(opened.ok, "{:?}", opened.error);
    let opened = opened.data.unwrap();
    assert_eq!(opened["changed"], true);
    let forward = opened["forward"].clone();
    assert_eq!(forward["host"], "127.0.0.1");
    assert_eq!(forward["by"], "user");
    let port = u16::try_from(forward["host_port"].as_u64().unwrap()).unwrap();
    assert!(host.pending().approvals.is_empty());

    // It is in the snapshot the window draws from, whole.
    let shown = || {
        let snapshot = serde_json::to_value(host.snapshot()).unwrap();
        snapshot["stations"][0]["status"]["forwards"].clone()
    };
    assert_eq!(shown(), json!([forward]));

    // What the runtime refuses says what is wrong and what to do about it.
    let taken = host.env_forward("dev", "add", Some(9000), Some(port));
    let taken = taken.error.expect("the port is taken");
    assert_eq!(taken.method, "env.forward");
    assert_eq!(taken.code, "SYSEMBLE_BUSY");
    assert!(
        taken.message.contains(&port.to_string()),
        "{}",
        taken.message
    );
    assert!(taken.next.is_some());
    let missing = host.target_forward("dev", "t1", "add", Some(80), None);
    let missing = missing.error.expect("no such target");
    assert_eq!(missing.method, "target.forward");
    assert_eq!(missing.code, "SYSEMBLE_NOT_FOUND");

    let closed = host.env_forward("dev", "remove", None, Some(port));
    assert!(closed.ok, "{:?}", closed.error);
    assert!(shown().is_null(), "{}", shown());

    host.shutdown();
}

/// The machines go in the order the page sends them in: the peer target
/// before its workspace, and after it on the way back.
#[test]
fn the_user_suspends_a_workspace_with_its_target_from_the_app_and_goes_on() {
    let mut fixture = support::Fixture::new("suspend");
    fixture.helper = support::ScriptedHelper::install(fixture.home()).program();
    let manifest = fixture
        .image_root
        .join("sysemble-vm-0.4.0/sysemble-vm.json");
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        text.replace(r#""dev":{"#, r#""dev":{"display":true,"#),
    )
    .unwrap();
    fs::create_dir_all(fixture.repo.join("images")).unwrap();
    fs::write(fixture.repo.join("images/a.img"), vec![7u8; 8192]).unwrap();
    fs::write(
        fixture.repo.join("peer.yaml"),
        format!(
            "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: {}\n\
             backend: peer\nmemory_mb: 512\nnetwork: none\n",
            std::env::consts::ARCH
        ),
    )
    .unwrap();

    let host = fixture.start();
    assert!(support::wait_ready(&host));
    host.set_lang(Lang::En);
    let up = host
        .call(
            "env.up",
            json!({
                "name": "dev", "repo": fixture.repo.display().to_string(),
                "display": true, "memory_mb": 2048
            }),
        )
        .expect("env.up with a display");
    let waited = host
        .call("job.wait", json!({"job": up["job"], "timeout_s": 30}))
        .expect("job.wait");
    assert_eq!(waited["state"], "succeeded", "{waited}");
    host.call(
        "target.up",
        json!({"env": "dev", "name": "t1", "file": "peer.yaml"}),
    )
    .expect("target.up");

    // What the window draws from: the workspace's from the snapshot, the
    // target's from the read of its own.
    let workspace = || {
        let snapshot = serde_json::to_value(host.snapshot()).unwrap();
        let view = snapshot["stations"][0].clone();
        assert_eq!(snapshot["errors"], json!([]), "{snapshot}");
        (
            view["list"]["state"].clone(),
            view["list"]["suspended"].clone(),
            view["status"]["suspend"].clone(),
        )
    };
    let target = || {
        let read = host.read("target.status", json!({"env": "dev", "name": "t1"}));
        read.data.expect("target.status")["suspend"].clone()
    };
    assert_eq!(workspace().2["supported"], true);
    assert_eq!(target()["supported"], true);

    // In the agent's hands: refused, with what to do about it.
    let refused = host.env_suspend("dev", "suspend").error.expect("refused");
    assert_eq!(refused.method, "env.suspend");
    assert_eq!(refused.code, "SYSEMBLE_INVALID_ARGUMENT");
    assert_eq!(refused.next.as_deref(), Some("take over first"));
    assert!(host.takeover("dev").ok);

    // The workspace waits for its target.
    let early = host.env_suspend("dev", "suspend").error.expect("t1 runs");
    assert_eq!(early.code, "SYSEMBLE_BUSY");
    assert!(early.message.contains("t1"), "{}", early.message);
    assert!(early.next.is_some());

    let kept = host.target_suspend("dev", "t1", "suspend");
    assert!(kept.ok, "{:?}", kept.error);
    let kept = kept.data.unwrap();
    assert_eq!(target()["suspended"], true);
    assert_eq!(target()["bytes"], kept["bytes"]);
    let back = host.handback("dev").error.expect("t1 is suspended");
    assert_eq!(back.code, "SYSEMBLE_BUSY");

    let kept = host.env_suspend("dev", "suspend");
    assert!(kept.ok, "{:?}", kept.error);
    let kept = kept.data.unwrap();
    assert_eq!(kept["suspended"], true);
    let (state, listed, suspend) = workspace();
    assert_eq!((state, listed), (json!("stopped"), json!(true)));
    assert_eq!(
        suspend,
        json!({
            "suspended": true, "since": kept["since"], "bytes": kept["bytes"],
            "supported": true, "resumable": true
        })
    );
    // Read of a workspace that does not run.
    assert_eq!(target()["suspended"], true);
    let listed = host.read("target.list", json!({"env": "dev"}));
    assert_eq!(listed.data.unwrap()["targets"][0]["state"], "stopped");
    // Nothing runs, so quitting asks nothing and stops nothing.
    let listed = host.call("env.list", json!({})).unwrap();
    let listed: sysemble_api::EnvListResult = serde_json::from_value(listed).unwrap();
    let plan = QuitPlan::evaluate(&listed.envs, &[], None, None);
    assert_eq!(plan, QuitPlan::direct());

    let early = host.target_suspend("dev", "t1", "resume");
    assert_eq!(early.error.expect("dev does not run").code, "SYSEMBLE_BUSY");
    let resumed = host.env_suspend("dev", "resume");
    assert!(resumed.ok, "{:?}", resumed.error);
    assert_eq!(resumed.data.unwrap()["suspended"], false);
    let resumed = host.target_suspend("dev", "t1", "resume");
    assert!(resumed.ok, "{:?}", resumed.error);
    let (state, listed, suspend) = workspace();
    assert_eq!(state, "ready");
    assert!(listed.is_null(), "{listed}");
    assert_eq!(suspend, json!({"suspended": false, "supported": true}));
    assert_eq!(target(), json!({"suspended": false, "supported": true}));

    // Dropped, the target is stopped and the workspace can go back.
    assert!(host.target_suspend("dev", "t1", "suspend").ok);
    let dropped = host.target_suspend("dev", "t1", "discard");
    assert_eq!(dropped.data.unwrap()["suspended"], false);
    assert_eq!(target()["suspended"], false);
    let back = host.handback("dev");
    assert!(back.ok, "{:?}", back.error);

    // The rows Records words: `logic.suspendRecord` reads these sentences.
    let history = host
        .call("history.query", json!({"env": "dev", "limit": 100}))
        .unwrap();
    let said: Vec<_> = history["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            row["result"] == "ok" && row["method"].as_str().unwrap().ends_with(".suspend")
        })
        .map(|row| row["summary"].as_str().unwrap())
        .collect();
    assert_eq!(
        said,
        [
            "suspend: t1 suspend with its memory",
            "suspend: suspend with its memory",
            "suspend: resume",
            "suspend: t1 resume",
            "suspend: t1 suspend with its memory",
            "suspend: t1 discard the suspended memory",
        ]
    );

    host.shutdown();
}

/// From the disc to a local image, as the page asks for it. A GB of a disk
/// is a MiB in the test runtime.
#[test]
fn a_person_installs_from_a_disc_in_the_app_and_makes_a_local_image_of_it() {
    const MB: u64 = 1024 * 1024;
    let mut fixture = support::Fixture::new("install");
    let helper = support::ScriptedHelper::install(fixture.home());
    fixture.helper = helper.program();
    // The runtime takes no file from its own directory.
    let own = support::TempDir::new("install-files");
    let disc = own.path().join("debian.iso");
    fs::write(&disc, vec![0x5a; 4096]).unwrap();
    let stick = own.path().join("stick.img");
    fs::write(&stick, vec![0x33; 1024]).unwrap();
    let (disc, stick) = (disc.to_str().unwrap(), stick.to_str().unwrap());

    let host = fixture.start();
    assert!(support::wait_ready(&host));
    host.set_lang(Lang::En);
    let shown = || host.install_list().data.expect("install.list")["installs"].clone();

    // What the runtime refuses says what is wrong and what to do about it.
    let missing = host.install_start("deb", "/nowhere/a.iso", 2, None, None);
    let missing = missing.error.expect("no such disc");
    assert_eq!(missing.method, "install.start");
    assert_eq!(missing.code, "SYSEMBLE_INVALID_ARGUMENT");
    assert!(!has_chinese(&missing.message), "{}", missing.message);
    assert_eq!(shown(), json!([]));

    let made = host.install_start("deb", disc, 2, None, None);
    assert!(made.ok, "{:?}", made.error);
    let made = made.data.unwrap();
    assert_eq!(made["state"], "running");
    // Left out: the runtime's own.
    assert_eq!(made["cpus"], sysemble_api::INSTALL_CPUS_DEFAULT);
    assert_eq!(made["memory_mb"], sysemble_api::INSTALL_MEMORY_MB_DEFAULT);
    assert_eq!(made["disk_bytes"], 2 * MB);
    assert_eq!(shown()[0]["name"], "deb");
    assert_eq!(shown()[0]["disc"]["file"], "debian.iso");

    // Not a workspace, and not to be reached any other way: neither by the
    // page's reading path nor by the socket, whoever asks there.
    assert!(host.snapshot().stations.is_empty());
    assert!(!host.read("install.list", json!({})).ok);
    assert!(!host.read("image.list", json!({})).ok);
    for spec in sysemble_api::METHODS {
        let ours = spec.name.starts_with("install.")
            || ["image.list", "image.rm", "image.grow", "env.grow"].contains(&spec.name);
        if !ours {
            continue;
        }
        let params = (spec.example_params)();
        let frame = support::socket_frame(&fixture.socket(), spec.name, params, "user");
        assert_eq!(
            support::socket_error_code(&frame),
            "SYSEMBLE_USER_IN_CONTROL",
            "{}: {frame}",
            spec.name
        );
    }

    // Quitting would cut its power, so it is asked about by name.
    let QuitAction::Confirm(plan) = host.request_quit() else {
        panic!("a running installation must be asked about");
    };
    assert_eq!(plan.running_installs, vec!["deb"]);
    assert!(plan.running_envs.is_empty());
    assert!(host.cancel_quit());

    let window = host.install_window("deb", "open", None);
    assert!(window.ok, "{:?}", window.error);
    assert_eq!(window.data.unwrap()["open"], true);
    assert_eq!(shown()[0]["window"]["open"], true);
    let window = host.install_window("deb", "open", Some(true)).data.unwrap();
    assert_eq!(window["fullscreen"], true);
    let window = host.install_window("deb", "close", None).data.unwrap();
    assert_eq!(window["open"], false);

    // Its disks are left alone while it runs.
    let early = host.install_attach("deb", Some(1), None, None);
    assert_eq!(early.error.expect("it runs").code, "SYSEMBLE_BUSY");
    let early = host.install_grow("deb", 3).error.expect("it runs");
    assert_eq!(early.code, "SYSEMBLE_BUSY");
    assert!(early.next.is_some());

    // A guest that takes no notice of the power button stays as it is.
    let who = helper
        .window_commands_by()
        .into_iter()
        .next()
        .expect("the window commands went to its helper");
    helper.script(&who, "rules", &json!({"cmd": "shutdown", "stay": true}));
    let stays = host.install_stop("deb", false).error.expect("it stays");
    assert_eq!(stays.code, "SYSEMBLE_BUSY");
    assert!(stays.next.is_some());
    assert_eq!(shown()[0]["state"], "running");
    let stopped = host.install_stop("deb", false);
    assert!(stopped.ok, "{:?}", stopped.error);
    assert_eq!(stopped.data.unwrap()["state"], "stopped");

    // An empty disk and a stick; the stick's file stays what it was.
    let with = host.install_attach("deb", Some(1), None, None);
    assert_eq!(with.data.expect("an empty disk")["disks"][0]["bytes"], MB);
    let neither = host.install_attach("deb", None, Some(stick), None);
    assert_eq!(
        neither.error.expect("writable or not?").code,
        "SYSEMBLE_INVALID_ARGUMENT"
    );
    let with = host.install_attach("deb", None, Some(stick), Some(false));
    let disks = with.data.expect("a stick")["disks"].clone();
    assert_eq!(disks[1]["kind"], "removable");
    assert_eq!(disks[1]["readonly"], false);
    let grown = host.install_grow("deb", 3).data.expect("install.grow");
    assert_eq!(grown["disk_bytes"], 3 * MB);

    // Not while an empty disk is on it, and not when nothing was installed.
    let refused = host.install_finish("deb").error.expect("an empty disk");
    assert_eq!(refused.code, "SYSEMBLE_INVALID_ARGUMENT");
    let left = host.install_detach("deb", disks[0]["id"].as_str().unwrap());
    let left = left.data.expect("install.detach")["disks"].clone();
    assert_eq!(left.as_array().unwrap().len(), 1);
    let refused = host.install_finish("deb").error.expect("nothing installed");
    assert_eq!(refused.code, "SYSEMBLE_INVALID_ARGUMENT");

    let again = host.install_resume("deb", false);
    assert!(again.ok, "{:?}", again.error);
    let again = again.data.unwrap();
    assert_eq!(again["boots"], 2);
    assert_eq!(again["disc"]["attached"], false);
    let cut = host.install_stop("deb", true).data.expect("a cut");
    assert_eq!(cut["state"], "stopped");
    let disk = fixture.home().join("installs/deb/peer/disk.img");
    let mut system = fs::OpenOptions::new().write(true).open(disk).unwrap();
    std::io::Write::write_all(&mut system, &[7; 4096]).unwrap();
    drop(system);
    let image = host.install_finish("deb");
    assert!(image.ok, "{:?}", image.error);
    let image = image.data.unwrap();
    assert_eq!(image["reference"], "local:deb");
    assert_eq!(image["bytes"], 3 * MB);
    assert_eq!(shown(), json!([]));
    assert_eq!(fs::read(stick).unwrap(), vec![0x33; 1024]);

    let images = || host.image_list().data.expect("image.list")["images"].clone();
    assert_eq!(images(), json!([image]));
    let grown = host.image_grow("deb", 4).data.expect("image.grow");
    assert_eq!(grown["bytes"], 4 * MB);
    assert_ne!(grown["sha256"], image["sha256"]);
    let gone = host.image_rm("deb").data.expect("image.rm");
    assert_eq!(gone, json!({"name": "deb", "removed": true}));
    assert_eq!(images(), json!([]));

    // Given up: nothing is left, and the disc is where it was.
    assert!(host.install_start("deb", disc, 1, Some(1), Some(512)).ok);
    let gone = host.install_abandon("deb").data.expect("install.abandon");
    assert_eq!(gone["removed"], true);
    assert_eq!(shown(), json!([]));
    assert!(Path::new(disc).is_file());

    // The rows Records words: `logic.installRecord` reads these sentences.
    let history = host
        .call("history.query", json!({"env": "install:deb", "limit": 100}))
        .unwrap();
    let said: Vec<_> = history["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["result"] == "ok" && row["method"] != "install.window")
        .map(|row| row["summary"].as_str().unwrap().to_string())
        .collect();
    let finished = format!(
        "finish installation deb as a local image, sha256 {}",
        image["sha256"].as_str().unwrap()
    );
    assert_eq!(
        said,
        [
            "start installing deb: disc debian.iso, disk 2 GB",
            "ask installation machine deb to shut down",
            "add an empty disk of 1 GB to installation machine deb",
            "attach USB stick image stick.img to installation machine deb (writable)",
            "grow the main disk of installation machine deb to 3 GB",
            "take disk d1 away from installation machine deb",
            "start installation machine deb again, without the disc",
            "cut the power of installation machine deb",
            finished.as_str(),
            "start installing deb: disc debian.iso, disk 1 GB",
            "give up installation deb and delete it",
        ]
    );

    host.shutdown();
}

#[test]
fn the_disk_of_a_stopped_workspace_is_grown_from_the_app_and_says_what_is_left_to_do() {
    let fixture = support::Fixture::new("grow");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    host.set_lang(Lang::En);
    support::up(&host, "dev", &fixture.repo);
    let early = host.env_grow("dev", 8).error.expect("it runs");
    assert_eq!(early.method, "env.grow");
    assert_eq!(early.code, "SYSEMBLE_BUSY");
    assert!(early.next.is_some());

    assert!(host.down("dev").ok);
    let grown = host.env_grow("dev", 8);
    assert!(grown.ok, "{:?}", grown.error);
    let grown = grown.data.unwrap();
    assert_eq!(grown["disk_bytes"], 8 * 1024 * 1024);
    assert!(grown["disk_bytes_before"].as_u64().unwrap() < grown["disk_bytes"].as_u64().unwrap());
    let note = grown["note"].as_str().unwrap();
    assert!(note.contains("sudo resize2fs /dev/vda"), "{note}");
    // Never smaller.
    let smaller = host.env_grow("dev", 8).error.expect("not larger");
    assert_eq!(smaller.code, "SYSEMBLE_INVALID_ARGUMENT");

    host.shutdown();
}

#[test]
fn a_person_goes_back_to_a_checkpoint_and_starts_a_stopped_workspace_as_it_was() {
    let fixture = support::Fixture::new("restore");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    // Not the defaults of `env.up`, which are the network on and 4096 MiB.
    let up = host
        .call(
            "env.up",
            json!({
                "name": "dev", "repo": fixture.repo.display().to_string(),
                "repo_mode": "ro", "network": "off", "memory_mb": 2048, "cpus": 2
            }),
        )
        .expect("env.up");
    let wait = |job: &serde_json::Value| {
        host.call("job.wait", json!({"job": job, "timeout_s": 30}))
            .expect("job.wait")["state"]
            .clone()
    };
    assert_eq!(wait(&up["job"]), "succeeded");
    let before = host.call("env.status", json!({"env": "dev"})).unwrap();

    let disk = fixture.home().join("workspaces/dev/vm-disk.img");
    fs::write(&disk, b"kept").unwrap();
    assert!(host.station_action("dev", "takeover").ok);
    fs::write(&disk, b"changed").unwrap();
    let restored = host.env_restore("dev", "c1");
    assert!(restored.ok, "{:?}", restored.error);
    assert_eq!(restored.data.unwrap()["checkpoint"], "c1");
    assert_eq!(fs::read(&disk).unwrap(), b"kept");
    // Going back does not hand the machine back.
    let status = host.call("env.status", json!({"env": "dev"})).unwrap();
    assert_eq!(status["owner"], "user", "{status}");
    assert_eq!(status["state"], "ready", "{status}");

    let missing = host.env_restore("dev", "c99").error.expect("no such one");
    assert_eq!(missing.method, "env.restore");
    assert_eq!(missing.code, "SYSEMBLE_NOT_FOUND");
    let history = host.call("history.query", json!({"env": "dev"})).unwrap();
    let row = history["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["method"] == "env.restore" && record["result"] == "ok")
        .cloned()
        .expect("a history row");
    assert_eq!(row["actor"], "user");

    // Stopped, then started again: the same network, repository and size.
    assert!(host.station_action("dev", "handback").ok);
    assert!(host.station_action("dev", "down").ok);
    let started = host.station_action("dev", "start");
    assert!(started.ok, "{:?}", started.error);
    assert_eq!(wait(&started.data.unwrap()["job"]), "succeeded");
    let after = host.call("env.status", json!({"env": "dev"})).unwrap();
    for field in ["state", "cpus", "memory_mb", "channels", "repo", "image"] {
        assert_eq!(after[field], before[field], "{field}");
    }

    // What is not there is refused under the runtime's own code.
    assert_eq!(
        host.station_action("nobody", "start").error.unwrap().code,
        "SYSEMBLE_NOT_FOUND"
    );
    let unknown = host.attach_credential("dev", "gh").error.expect("refused");
    assert_eq!(unknown.method, "credential.attach");
    assert_eq!(unknown.code, "SYSEMBLE_NOT_FOUND");
    let nothing = host.review_changes("dev", "c99").error.expect("refused");
    assert_eq!(nothing.method, "review.diff");
    assert_eq!(nothing.code, "SYSEMBLE_NOT_FOUND");

    host.shutdown();
}

/// The commands behind the claims of a machine's page: what each hands to
/// the page, under the names the page reads.
#[test]
fn the_app_lists_claims_shows_a_check_and_confirms_what_was_shown() {
    let fixture = support::Fixture::new("claims");
    let host = fixture.start();
    assert!(support::wait_ready(&host));
    let up = host
        .call(
            "env.up",
            json!({"name": "dev", "repo": fixture.repo.display().to_string()}),
        )
        .expect("env.up");
    let job = up["job"].as_str().expect("a job").to_string();
    host.call("job.wait", json!({"job": job, "timeout_s": 30}))
        .expect("job.wait");
    std::fs::write(
        fixture.repo.join("target.yaml"),
        "apiVersion: sysemble.dev/target/v1\nbackend: workspace\nimage: checkpoint\n",
    )
    .unwrap();
    let text = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - assert: {exec: \"true\"}\n";
    std::fs::write(fixture.repo.join("check.yaml"), text).unwrap();

    assert_eq!(host.claim_list("dev").data.unwrap()["claims"], json!([]));
    host.call(
        "claim.add",
        json!({"env": "dev", "text": "it boots", "check": "check.yaml"}),
    )
    .expect("claim.add");
    let listed = host.claim_list("dev").data.unwrap();
    let claim = &listed["claims"][0];
    assert_eq!(claim["effect"], "no_evidence");
    assert_eq!(claim["withdrawn"], false);
    assert_eq!(claim["check_confirmed"], false);
    assert_eq!(listed["counts"]["no_evidence"], 1);

    let shown = host.check_show("dev", "check.yaml").data.unwrap();
    assert_eq!(shown["content"], text);
    let status = host.check_status("dev", "check.yaml").data.unwrap();
    assert_eq!(status["confirmed"], false);
    assert_eq!(status["sha256"], shown["sha256"]);
    let another = host.check_confirm("dev", "check.yaml", Some(&"0".repeat(64)));
    assert_eq!(
        another.error.expect("refused").code,
        "SYSEMBLE_INVALID_ARGUMENT"
    );
    let confirmed = host.check_confirm("dev", "check.yaml", shown["sha256"].as_str());
    assert_eq!(confirmed.data.unwrap()["confirmed"], true);
    // Without the digest it is what is there now.
    assert!(host.check_confirm("dev", "check.yaml", None).ok);

    let refused = host.verify_compare("dev", "check.yaml", "c9");
    let error = refused.error.expect("no such checkpoint");
    assert_eq!(error.method, "verify.compare");
    assert_eq!(error.code, "SYSEMBLE_NOT_FOUND");
    host.shutdown();
}
