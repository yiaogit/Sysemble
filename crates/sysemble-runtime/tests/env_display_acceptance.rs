//! A workspace with a display, first package (design 0024 §4): the switch
//! in `env.up` and `env.yaml`, what `env.status` says, and `env.frame`.
//! The helper is the tests' stand-in: it records how it was started and
//! answers `frame` with the picture the test puts beside the repository.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::picture::Picture;

/// The image the fixture made, told to say whether it starts a desktop.
fn image_with_desktop(fixture: &Fixture, yes: bool) {
    let manifest = fixture.image_root.join("0.5.0/sysemble-vm.json");
    let mut value: Value = serde_json::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
    value["dev"]["display"] = json!(yes);
    fs::write(&manifest, serde_json::to_string(&value).unwrap()).unwrap();
}

fn bench(tag: &str) -> (Fixture, sysemble_runtime::RuntimeHandle, Client) {
    let fixture = Fixture::new(tag);
    image_with_desktop(&fixture, true);
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    (fixture, runtime, client)
}

fn up(client: &Client, fixture: &Fixture, extra: Value) -> Value {
    let job = client.up("dev", &fixture.repo, extra);
    assert_eq!(job["result"]["state"], "succeeded", "{job}");
    job
}

fn state_dir(fixture: &Fixture, name: &str) -> PathBuf {
    fixture.home.path().join("workspaces").join(name)
}

fn helper_args(fixture: &Fixture, name: &str) -> String {
    fs::read_to_string(state_dir(fixture, name).join("helper-args.txt"))
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_string()
}

/// What draws the windows goes to a helper whose machine has a screen, and to
/// no other (design 0037 §6.3).
#[test]
fn a_window_program_is_passed_on_with_a_display_only() {
    let fixture = Fixture::new("window-program");
    image_with_desktop(&fixture, true);
    let mut config = fixture.config();
    config.window_program = Some("/opt/app/window".into());
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    up(&client, &fixture, json!({"display": true}));
    let told = helper_args(&fixture, "dev");
    assert!(
        told.ends_with(" --display 1280x800 --window-program /opt/app/window"),
        "{told}"
    );
    let job = client.up("plain", &fixture.repo, json!({}));
    assert_eq!(job["result"]["state"], "succeeded", "{job}");
    let told = helper_args(&fixture, "plain");
    assert!(!told.contains("--window-program"), "{told}");
    drop(runtime);
}

fn status(client: &Client, name: &str) -> Value {
    client.call("env.status", json!({"env": name}))["result"].clone()
}

/// Put a picture where the stand-in helper finds it: `width`x`height`,
/// every pixel's red its column and green its row, blue `shade`.
fn show(repo: &Path, width: u32, height: u32, shade: u8, seed: &str) {
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            rgb.extend_from_slice(&[x as u8, y as u8, shade]);
        }
    }
    let png = Picture::from_rgb(width, height, rgb).unwrap().encode();
    fs::write(repo.join("fake-frame.png"), png).unwrap();
    fs::write(repo.join("fake-frame-seed"), seed).unwrap();
}

/// The time given is one the operation log could have written, and is from
/// the moment of the answer.
fn assert_as_of_is_now(as_of: &Value, before: &str) {
    let as_of = as_of.as_str().expect("a time");
    let after = sysemble_runtime::oplog::now_timestamp();
    assert_eq!(as_of.len(), before.len(), "{as_of}");
    assert!(as_of.ends_with('Z'), "{as_of}");
    assert!(before <= as_of && as_of <= after.as_str(), "{as_of}");
}

fn frames_written(fixture: &Fixture, name: &str) -> usize {
    fs::read_to_string(state_dir(fixture, name).join("frames-written.txt"))
        .map(|text| text.len())
        .unwrap_or(0)
}

fn picture(result: &Value) -> Picture {
    let png = base64::engine::general_purpose::STANDARD
        .decode(result["png_base64"].as_str().unwrap())
        .unwrap();
    Picture::decode(&png).unwrap()
}

#[test]
fn a_workspace_gets_a_display_only_when_asked_and_says_so() {
    let (fixture, _runtime, client) = bench("display-up");
    // Not asked: the helper is started as it always was, and nothing in
    // the status speaks of a display.
    up(&client, &fixture, json!({}));
    assert!(!helper_args(&fixture, "dev").contains("--display"));
    assert!(status(&client, "dev").get("display").is_none());
    let frame = client.call("env.frame", json!({"env": "dev"}));
    assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
    assert!(
        frame["error"]["message"]
            .as_str()
            .unwrap()
            .contains("has no display"),
        "{frame}"
    );
    assert!(frame["error"]["next"].as_str().unwrap().contains("display"));
    // The stand-in helper was never asked for a frame.
    assert!(!state_dir(&fixture, "dev")
        .join("frame-questions.txt")
        .exists());

    // Running without one, it cannot be given one in passing.
    let again = client
        .frames(
            "env.up",
            json!({"name": "dev", "repo": fixture.repo.display().to_string(), "display": true}),
            "s-test",
            "user",
        )
        .last()
        .unwrap()
        .clone();
    assert_eq!(error_code(&again), "SYSEMBLE_INVALID_ARGUMENT", "{again}");
    assert!(
        again["error"]["message"]
            .as_str()
            .unwrap()
            .contains("display none -> 1280x800"),
        "{again}"
    );

    // Stopped and started with the switch: the usual size.
    client.call("env.down", json!({"env": "dev"}));
    up(&client, &fixture, json!({"display": true}));
    assert!(helper_args(&fixture, "dev").contains("--display 1280x800"));
    let before = sysemble_runtime::oplog::now_timestamp();
    let mut display = status(&client, "dev")["display"].clone();
    let as_of = display.as_object_mut().unwrap().remove("window_as_of");
    assert_eq!(
        display,
        json!({
            "width": 1280, "height": 800, "window_open": false,
            "fullscreen": false, "resizes": false,
            "current_width": 1280, "current_height": 800, "window_known": true
        })
    );
    assert_as_of_is_now(&as_of.unwrap(), &before);

    // Started again without a word about it: it keeps what it had.
    client.call("env.down", json!({"env": "dev"}));
    up(&client, &fixture, json!({}));
    assert!(helper_args(&fixture, "dev").contains("--display 1280x800"));

    // Another size replaces it; `false` takes it away.
    client.call("env.down", json!({"env": "dev"}));
    up(
        &client,
        &fixture,
        json!({"display": {"width": 1024, "height": 768}}),
    );
    assert!(helper_args(&fixture, "dev").contains("--display 1024x768"));
    assert_eq!(status(&client, "dev")["display"]["width"], 1024);
    client.call("env.down", json!({"env": "dev"}));
    up(&client, &fixture, json!({"display": false}));
    assert!(!helper_args(&fixture, "dev").contains("--display"));
    assert!(status(&client, "dev").get("display").is_none());
}

#[test]
fn sizes_that_are_not_offered_and_images_without_a_desktop_are_refused() {
    let (fixture, _runtime, client) = bench("display-refuse");
    let ask = |display: Value| {
        client
            .frames(
                "env.up",
                json!({"name": "dev", "repo": fixture.repo.display().to_string(), "display": display}),
                "s-test",
                "user",
            )
            .last()
            .unwrap()
            .clone()
    };
    for (size, why) in [
        (json!({"width": 638, "height": 480}), "too narrow"),
        (json!({"width": 1922, "height": 1080}), "too wide"),
        (json!({"width": 1280, "height": 478}), "too low"),
        (json!({"width": 1280, "height": 1082}), "too high"),
        (json!({"width": 1281, "height": 800}), "odd"),
        (json!({"width": 1280, "height": 801}), "odd"),
    ] {
        let refused = ask(size.clone());
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{why}: {refused}"
        );
        let message = refused["error"]["message"].as_str().unwrap();
        assert!(
            message.contains("640") && message.contains("1920"),
            "{why}: {message}"
        );
    }
    // Neither a switch nor a size.
    for nonsense in [
        json!("on"),
        json!(1),
        json!({"width": 1280}),
        json!({"width": 1280, "height": 800, "depth": 32}),
    ] {
        let refused = ask(nonsense.clone());
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{nonsense}: {refused}"
        );
    }
    assert!(!state_dir(&fixture, "dev").exists());

    // The edges of what is offered are offered.
    image_with_desktop(&fixture, true);
    for size in [
        json!({"width": 640, "height": 480}),
        json!({"width": 1920, "height": 1080}),
    ] {
        up(&client, &fixture, json!({"display": size}));
        client.call("env.down", json!({"env": "dev"}));
    }
    let removed = client.call("env.rm", json!({"env": "dev"}));
    assert!(removed.get("result").is_some(), "{removed}");

    // An image that starts no desktop: said plainly, and nothing started.
    image_with_desktop(&fixture, false);
    let refused = ask(json!(true));
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("has no desktop"),
        "{refused}"
    );
    assert!(refused["error"]["next"]
        .as_str()
        .unwrap()
        .contains("without `display`"));
    // Without the switch the same image starts as ever.
    up(&client, &fixture, json!({}));

    // A workspace that had a display, on an image that has lost its
    // desktop: started again without a word, it is not quietly started
    // without the display it is recorded to have.
    client.call("env.down", json!({"env": "dev"}));
    image_with_desktop(&fixture, true);
    up(&client, &fixture, json!({"display": true}));
    client.call("env.down", json!({"env": "dev"}));
    image_with_desktop(&fixture, false);
    let refused = ask_again(&client, &fixture);
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
    assert!(refused["error"]["message"]
        .as_str()
        .unwrap()
        .contains("has no desktop"));
    // Said outright, it starts without.
    up(&client, &fixture, json!({"display": false}));
    assert!(!helper_args(&fixture, "dev").contains("--display"));
}

fn ask_again(client: &Client, fixture: &Fixture) -> Value {
    client
        .frames(
            "env.up",
            json!({"name": "dev", "repo": fixture.repo.display().to_string()}),
            "s-test",
            "user",
        )
        .last()
        .unwrap()
        .clone()
}

#[test]
fn env_yaml_can_ask_for_the_display_and_the_request_wins_over_it() {
    let (fixture, _runtime, client) = bench("display-file");
    let file = fixture.home.path().join("env.yaml");
    let write = |display: &str| {
        fs::write(
            &file,
            format!(
                "apiVersion: sysemble/env/v1\nname: dev\nrepo:\n  path: {}\n{display}",
                fixture.repo.display()
            ),
        )
        .unwrap();
    };
    let up_with_file = |extra: Value| {
        let mut params = json!({"name": "dev", "file": file.display().to_string()});
        for (key, value) in extra.as_object().unwrap() {
            params[key] = value.clone();
        }
        let started = client
            .frames("env.up", params, "s-test", "user")
            .last()
            .unwrap()
            .clone();
        let job = started["result"]["job"]
            .as_str()
            .unwrap_or_else(|| panic!("{started}"))
            .to_string();
        let done = client.wait_job(&job, 30);
        assert_eq!(done["result"]["state"], "succeeded", "{done}");
    };
    write("display: true\n");
    up_with_file(json!({}));
    assert!(helper_args(&fixture, "dev").contains("--display 1280x800"));
    client.call("env.down", json!({"env": "dev"}));

    write("display:\n  width: 800\n  height: 600\n");
    up_with_file(json!({}));
    assert!(helper_args(&fixture, "dev").contains("--display 800x600"));
    client.call("env.down", json!({"env": "dev"}));

    // What the request says wins over the file.
    up_with_file(json!({"display": false}));
    assert!(!helper_args(&fixture, "dev").contains("--display"));
    client.call("env.down", json!({"env": "dev"}));

    // A size the file may not name is an error of the file.
    write("display:\n  width: 801\n  height: 600\n");
    let refused = client
        .frames(
            "env.up",
            json!({"name": "dev", "file": file.display().to_string()}),
            "s-test",
            "user",
        )
        .last()
        .unwrap()
        .clone();
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("display 801x600"),
        "{refused}"
    );
}

#[test]
fn the_frame_is_the_helpers_picture_cut_and_enlarged_and_not_read_twice() {
    let (fixture, _runtime, client) = bench("display-frame");
    up(
        &client,
        &fixture,
        json!({"display": {"width": 640, "height": 480}}),
    );

    // Nothing to show yet: asked for two seconds, then told to come back.
    let started = std::time::Instant::now();
    let early = client.call("env.frame", json!({"env": "dev"}));
    assert_eq!(error_code(&early), "SYSEMBLE_BUSY", "{early}");
    assert!(early["error"]["message"]
        .as_str()
        .unwrap()
        .contains("no picture yet"));
    assert!(started.elapsed() >= std::time::Duration::from_millis(1900));
    assert!(started.elapsed() < std::time::Duration::from_secs(6));

    show(&fixture.repo, 64, 48, 7, "a:1");
    let whole = client.call("env.frame", json!({"env": "dev"}));
    let result = &whole["result"];
    assert_eq!(result["frame"]["width"], 64, "{whole}");
    assert_eq!(result["frame"]["height"], 48);
    assert_eq!(
        result["region"],
        json!({"x": 0, "y": 0, "width": 64, "height": 48})
    );
    assert_eq!(result["scale"], 1);
    let seen = picture(result);
    assert_eq!(seen.pixel(10, 20), Some([10, 20, 7]));
    let digest = result["frame"]["digest"].as_str().unwrap().to_string();
    assert_eq!(digest.len(), 64);
    assert_eq!(frames_written(&fixture, "dev"), 1);
    // The file the helper wrote is gone once it is read.
    assert!(!state_dir(&fixture, "dev").join("frame.png").exists());

    // The same picture again: the helper says so and writes nothing; the
    // answer is the same, picture and all.
    let again = client.call("env.frame", json!({"env": "dev"}));
    assert_eq!(again["result"]["frame"]["digest"], digest.as_str());
    assert_eq!(again["result"]["png_base64"], result["png_base64"]);
    assert_eq!(frames_written(&fixture, "dev"), 1);

    // A region, enlarged: first cut, then every pixel repeated.
    let part = client.call(
        "env.frame",
        json!({"env": "dev", "region": "10,20,4,2", "scale": 3}),
    );
    let part = &part["result"];
    assert_eq!(part["width"], 12, "{part}");
    assert_eq!(part["height"], 6);
    assert_eq!(part["frame"]["digest"], digest.as_str());
    let cut = picture(part);
    assert_eq!(cut.pixel(0, 0), Some([10, 20, 7]));
    assert_eq!(cut.pixel(2, 2), Some([10, 20, 7]));
    assert_eq!(cut.pixel(3, 3), Some([11, 21, 7]));
    assert_eq!(cut.pixel(11, 5), Some([13, 21, 7]));
    assert_eq!(frames_written(&fixture, "dev"), 1);

    // What reaches outside, and what is no region or scale, is refused.
    for (params, word) in [
        (json!({"env": "dev", "region": "60,40,10,10"}), "outside"),
        (json!({"env": "dev", "region": "0,0,0,5"}), "empty"),
        (json!({"env": "dev", "scale": 5}), ""),
        (json!({"env": "dev", "region": "1,2,3"}), ""),
    ] {
        let refused = client.call("env.frame", params.clone());
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{params}: {refused}"
        );
        assert!(
            refused["error"]["message"].as_str().unwrap().contains(word),
            "{refused}"
        );
    }

    // The picture changes: a new digest, and one more file written.
    show(&fixture.repo, 64, 48, 9, "a:2");
    let changed = client.call("env.frame", json!({"env": "dev"}));
    assert_ne!(changed["result"]["frame"]["digest"], digest.as_str());
    assert_eq!(picture(&changed["result"]).pixel(10, 20), Some([10, 20, 9]));
    assert_eq!(frames_written(&fixture, "dev"), 2);

    // Reading a frame is no act: the record of what was done has none.
    let history = client.call("history.query", json!({}));
    assert!(!history.to_string().contains("env.frame"), "{history}");

    // Stopped: no frame, and what was kept of the last one is not given.
    client.call("env.down", json!({"env": "dev"}));
    let stopped = client.call("env.frame", json!({"env": "dev"}));
    assert_eq!(error_code(&stopped), "SYSEMBLE_BUSY", "{stopped}");
    assert!(stopped["error"]["message"]
        .as_str()
        .unwrap()
        .contains("not running"));
    // Started again with the same picture on show: it is read anew.
    up(&client, &fixture, json!({}));
    let anew = client.call("env.frame", json!({"env": "dev"}));
    assert_eq!(picture(&anew["result"]).pixel(10, 20), Some([10, 20, 9]));
    // (The stand-in's count goes on across its starts: two before, one now.)
    assert_eq!(frames_written(&fixture, "dev"), 3);
}

#[test]
fn a_frame_of_another_size_is_taken_anew_though_the_helper_says_unchanged() {
    let (fixture, _runtime, client) = bench("display-frame-size");
    up(&client, &fixture, json!({"display": true}));
    let frame = || client.call("env.frame", json!({"env": "dev"}))["result"].clone();
    // The question of each `frame` the helper was asked, as whether it
    // named a known picture.
    let named = || -> Vec<bool> {
        fs::read_to_string(state_dir(&fixture, "dev").join("frame-questions.txt"))
            .unwrap()
            .lines()
            .map(|line| line.contains("\"known\""))
            .collect()
    };

    show(&fixture.repo, 64, 48, 7, "a:1");
    let first = frame();
    assert_eq!(first["frame"]["width"], 64, "{first}");
    // Unchanged and of the same size: the kept one, after one question.
    let same = frame();
    assert_eq!(same["png_base64"], first["png_base64"]);
    assert_eq!(same["frame"]["taken_at"], first["frame"]["taken_at"]);
    assert_eq!(named(), [false, true]);
    assert_eq!(frames_written(&fixture, "dev"), 1);

    // Another size under the same seed, in either direction: asked once
    // more without naming the kept one.
    for (count, (width, height)) in [(80, 48), (80, 60)].into_iter().enumerate() {
        show(&fixture.repo, width, height, 9, "a:1");
        let resized = frame();
        assert_eq!(resized["frame"]["width"], width, "{resized}");
        assert_eq!(resized["frame"]["height"], height, "{resized}");
        assert_eq!(picture(&resized).pixel(70, 20), Some([70, 20, 9]));
        assert_eq!(named()[2 + 2 * count..], [true, false]);
        assert_eq!(frames_written(&fixture, "dev"), 2 + count);
    }
    // The new one is the kept one now.
    assert_eq!(frame()["frame"]["height"], 60);
    assert_eq!(named().len(), 7);
    assert_eq!(frames_written(&fixture, "dev"), 3);
}

#[test]
fn the_agent_sees_the_screen_only_while_it_controls_and_the_user_always() {
    let (fixture, _runtime, client) = bench("display-who");
    up(&client, &fixture, json!({"display": true}));
    show(&fixture.repo, 32, 24, 1, "a:1");
    let frame = |actor: &str| client.call_as("env.frame", json!({"env": "dev"}), actor);

    // The agent controls: both see it.
    assert_eq!(frame("agent")["result"]["frame"]["width"], 32);
    assert_eq!(frame("user")["result"]["frame"]["width"], 32);

    let taken = client.call_as("env.takeover", json!({"env": "dev"}), "user");
    assert_eq!(taken["result"]["owner"], "user", "{taken}");
    let refused = frame("agent");
    assert_eq!(
        error_code(&refused),
        "SYSEMBLE_USER_IN_CONTROL",
        "{refused}"
    );
    assert!(refused["error"]["next"]
        .as_str()
        .unwrap()
        .contains("wait until the user hands control back"));
    assert_eq!(frame("user")["result"]["frame"]["width"], 32);
    // The other things an agent may read while the user controls stay so.
    let status = client.call_as("env.status", json!({"env": "dev"}), "agent");
    assert!(status.get("result").is_some(), "{status}");

    let back = client.call_as("env.handback", json!({"env": "dev"}), "user");
    assert_eq!(back["result"]["owner"], "agent", "{back}");
    assert_eq!(frame("agent")["result"]["frame"]["width"], 32);
}

#[test]
fn a_workspace_started_from_a_node_has_no_display_unless_asked_and_is_told_so() {
    let (fixture, _runtime, client) = bench("display-from");
    up(&client, &fixture, json!({"display": true}));
    let made = client.call("env.checkpoint", json!({"env": "dev", "label": "base"}));
    let node = made["result"]["checkpoint"]
        .as_str()
        .unwrap_or_else(|| panic!("{made}"))
        .to_string();

    let start = |name: &str, extra: Value| {
        let mut params = json!({"name": name, "from": format!("dev:{node}")});
        for (key, value) in extra.as_object().unwrap() {
            params[key] = value.clone();
        }
        let started = client
            .frames("env.up", params, "s-test", "user")
            .last()
            .unwrap()
            .clone();
        let job = started["result"]["job"]
            .as_str()
            .unwrap_or_else(|| panic!("{started}"))
            .to_string();
        let done = client.wait_job(&job, 30);
        assert_eq!(done["result"]["state"], "succeeded", "{done}");
    };
    start("plain", json!({}));
    assert!(!helper_args(&fixture, "plain").contains("--display"));
    let plain = status(&client, "plain");
    assert!(plain.get("display").is_none(), "{plain}");
    let warnings = plain["warnings"].to_string();
    assert!(
        warnings.contains("`dev` has a display and this one has none"),
        "{warnings}"
    );

    start("desk", json!({"display": true}));
    assert!(helper_args(&fixture, "desk").contains("--display 1280x800"));
    let desk = status(&client, "desk");
    assert_eq!(desk["display"]["height"], 800);
    assert!(
        !desk["warnings"].to_string().contains("has a display"),
        "{desk}"
    );

    // Said outright that none is wanted: nothing to be told.
    start("bare", json!({"display": false}));
    assert!(!status(&client, "bare")["warnings"]
        .to_string()
        .contains("has a display"));
}

#[test]
fn a_window_method_from_the_app_as_the_user_reaches_the_supervisor() {
    let (fixture, _runtime, client) = bench("display-window");
    up(&client, &fixture, json!({"display": true}));
    for (method, params, code) in [
        // The agent controls the workspace; and it has no such target.
        (
            "env.window",
            json!({"env": "dev", "action": "open"}),
            "SYSEMBLE_INVALID_ARGUMENT",
        ),
        (
            "target.window",
            json!({"env": "dev", "name": "t1", "action": "close"}),
            "SYSEMBLE_NOT_FOUND",
        ),
    ] {
        let answer = client.call_as(method, params.clone(), "user");
        assert_eq!(error_code(&answer), code, "{answer}");
        let refused = client.call_as(method, params, "agent");
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_USER_IN_CONTROL",
            "{refused}"
        );
    }
}
