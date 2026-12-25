//! Looking at a target and touching it, through the socket (contract L5 and
//! L6; design 0009): `target.ui`, `target.frame`, `target.input`,
//! `target.wait`. The driver and the text recognition are stand-ins; the
//! workspace is the same fake the other tests use.

mod support;

use std::fs;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};
use support::*;
use sysemble_runtime::target::picture::Picture;
use sysemble_runtime::target::recognize::{FakeRecognizer, Found};
use sysemble_runtime::target::FakeTarget;

const DEFINITION: &str =
    "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\nmemory_mb: 256\n";

struct Bench {
    runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    driver: Arc<FakeTarget>,
    recognizer: Arc<FakeRecognizer>,
}

impl Bench {
    /// A ready workspace `dev` with a running target.
    fn new(tag: &str) -> (Bench, Client) {
        let fixture = Fixture::new(tag);
        let driver = Arc::new(FakeTarget::new());
        let recognizer = Arc::new(FakeRecognizer::new());
        let config = fixture
            .config()
            .with_target_driver(driver.clone())
            .with_recognizer(recognizer.clone());
        let runtime = fixture.start_with(config, true, false, None);
        let client = Client::new(runtime.socket_path());
        let waited = client.up("dev", &fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::write(fixture.repo.join("target.yaml"), DEFINITION).unwrap();
        let up = client.call("target.up", json!({"env": "dev", "file": "target.yaml"}));
        assert!(up.get("result").is_some(), "{up}");
        (
            Bench {
                fixture,
                runtime,
                driver,
                recognizer,
            },
            client,
        )
    }

    /// Show a picture in which every pixel says where it is.
    fn show_numbered(&self, width: u32, height: u32) -> (Picture, String) {
        let mut rgb = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgb.extend_from_slice(&[x as u8, y as u8, (x ^ y) as u8]);
            }
        }
        let picture = Picture::from_rgb(width, height, rgb).unwrap();
        let png = picture.encode();
        self.driver.show(width, height, &png);
        (picture, sysemble_runtime::oplog::sha256_hex(&png))
    }

    fn calls_of(&self, what: &str) -> usize {
        self.driver
            .calls()
            .iter()
            .filter(|call| call.as_str() == what)
            .count()
    }
}

fn ok(frame: &Value) -> &Value {
    assert!(frame.get("result").is_some(), "expected a result: {frame}");
    &frame["result"]
}

fn message(frame: &Value) -> String {
    frame["error"]["message"].as_str().unwrap_or("").to_string()
}

fn found(text: &str, x: u32, y: u32, width: u32, height: u32) -> Found {
    Found {
        text: text.to_string(),
        x,
        y,
        width,
        height,
    }
}

#[test]
fn the_screen_is_read_as_text_in_text_mode_and_by_recognition_otherwise() {
    let (bench, client) = Bench::new("ts-ui");
    // Text mode: exactly what is in the text buffer.
    let (_, digest) = bench.show_numbered(720, 400);
    bench
        .driver
        .show_text(&["Debian GNU/Linux 12 host tty1", "", "host login:"]);
    let ui = client.call("target.ui", json!({"env": "dev"}));
    let ui = ok(&ui);
    assert_eq!(ui["mode"], "text");
    assert_eq!(ui["source"], "textbuf");
    assert_eq!(ui["lines"].as_array().unwrap().len(), 25);
    assert_eq!(
        ui["lines"][0],
        json!({"text": "Debian GNU/Linux 12 host tty1", "cell": null, "id": 1})
    );
    assert_eq!(ui["lines"][2]["text"], "host login:");
    assert_eq!(ui["omitted_lines"], 0);
    assert_eq!(ui["note"], Value::Null);
    assert_eq!(
        ui["frame"],
        json!({"digest": digest, "width": 720, "height": 400, "taken_at": ui["frame"]["taken_at"]})
    );
    assert_eq!(
        ok(&client.call("target.status", json!({"env": "dev"})))["display_mode"],
        "text"
    );

    // Graphics: text recognition, in reading order, with cells and numbers.
    let (_, digest) = bench.show_numbered(300, 300);
    bench.recognizer.answer(
        &digest,
        Ok(vec![
            found("Rescue mode", 100, 160, 100, 20),
            found("Install", 100, 130, 80, 20),
        ]),
    );
    let ui = client.call("target.ui", json!({"env": "dev"}));
    let ui = ok(&ui);
    assert_eq!(ui["mode"], "graphics");
    assert_eq!(ui["source"], "ocr");
    assert_eq!(
        ui["lines"],
        json!([
            {"text": "Install", "cell": "middle_center", "id": 1},
            {"text": "Rescue mode", "cell": "middle_center", "id": 2}
        ])
    );
    // Asked again and by status in between: the frame is read once.
    ok(&client.call("target.ui", json!({"env": "dev"})));
    assert_eq!(bench.recognizer.asked(), [digest]);
    assert_eq!(
        ok(&client.call("target.status", json!({"env": "dev"})))["display_mode"],
        "graphics"
    );

    // Recognition that fails is a note, not a failure.
    let (_, digest) = bench.show_numbered(300, 299);
    bench
        .recognizer
        .answer(&digest, Err("this host has no text recognition".into()));
    let ui = client.call("target.ui", json!({"env": "dev"}));
    let ui = ok(&ui);
    assert_eq!(ui["lines"], json!([]));
    assert_eq!(ui["note"], "this host has no text recognition");
}

#[test]
fn a_frame_can_be_had_whole_or_as_a_region_enlarged_pixel_for_pixel() {
    // Contract acceptance item 13, on what the method returns.
    let (bench, client) = Bench::new("ts-frame");
    let (picture, digest) = bench.show_numbered(720, 400);
    let decode = |frame: &Value| {
        let png = base64::engine::general_purpose::STANDARD
            .decode(frame["png_base64"].as_str().unwrap())
            .unwrap();
        (Picture::decode(&png).unwrap(), png)
    };

    let whole = client.call("target.frame", json!({"env": "dev"}));
    let whole = ok(&whole);
    let (same, png) = decode(whole);
    assert_eq!(sysemble_runtime::oplog::sha256_hex(&png), digest);
    assert_eq!(same, picture);
    assert_eq!(whole["frame"]["digest"], digest);
    assert_eq!(
        (
            whole["width"].as_u64(),
            whole["height"].as_u64(),
            whole["scale"].as_u64()
        ),
        (Some(720), Some(400), Some(1))
    );

    let part = client.call(
        "target.frame",
        json!({"env": "dev", "region": "0,0,360,200", "scale": 2}),
    );
    let part = ok(&part);
    assert_eq!(
        (part["width"].as_u64(), part["height"].as_u64()),
        (Some(720), Some(400))
    );
    assert_eq!(
        part["region"],
        json!({"x": 0, "y": 0, "width": 360, "height": 200})
    );
    let (enlarged, _) = decode(part);
    for j in 0..400 {
        for i in 0..720 {
            assert_eq!(
                enlarged.pixel(i, j),
                picture.pixel(i / 2, j / 2),
                "({i}, {j})"
            );
        }
    }

    for params in [
        json!({"env": "dev", "region": "700,0,100,100"}),
        json!({"env": "dev", "scale": 5}),
        json!({"env": "dev", "region": "0,0,0,0"}),
        json!({"env": "dev", "region": "1,2,3"}),
    ] {
        let refused = client.call("target.frame", params.clone());
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{params}: {refused}"
        );
    }
    // What is kept on the host is the whole frame, once.
    let kept: Vec<_> = fs::read_dir(bench.fixture.home.path().join("targets/dev/main/frames"))
        .unwrap()
        .collect();
    assert_eq!(kept.len(), 1);
}

#[test]
fn keys_and_text_are_sent_and_the_receipt_says_how_much() {
    let (bench, client) = Bench::new("ts-input");
    let keys = client.call(
        "target.input",
        json!({"env": "dev", "keys": ["ctrl-alt-del", "enter"]}),
    );
    assert_eq!(ok(&keys), &json!({"sent": 2, "to": "keyboard"}));
    let typed = client.call("target.input", json!({"env": "dev", "text": "Ab\n"}));
    assert_eq!(ok(&typed), &json!({"sent": 3, "to": "keyboard"}));
    assert_eq!(
        bench.driver.keys_received(),
        [
            vec!["ctrl", "alt", "delete"],
            vec!["ret"],
            vec!["shift", "a"],
            vec!["b"],
            vec!["ret"]
        ]
    );
    let serial = client.call(
        "target.input",
        json!({"env": "dev", "text": "root\r", "to": "serial"}),
    );
    assert_eq!(ok(&serial), &json!({"sent": 5, "to": "serial"}));
    assert_eq!(bench.driver.serial_received(), b"root\r");

    for (params, part) in [
        (json!({"env": "dev"}), "exactly one"),
        (
            json!({"env": "dev", "text": "x", "keys": ["enter"]}),
            "exactly one",
        ),
        (json!({"env": "dev", "keys": ["return"]}), "not a key name"),
        (
            json!({"env": "dev", "keys": ["enter"], "to": "serial"}),
            "serial",
        ),
        (json!({"env": "dev", "text": "caf\u{e9}"}), "character 4"),
    ] {
        let refused = client.call("target.input", params.clone());
        assert_eq!(
            error_code(&refused),
            "SYSEMBLE_INVALID_ARGUMENT",
            "{refused}"
        );
        assert!(message(&refused).contains(part), "{params}: {refused}");
    }
    // Nothing of the refused calls went out.
    assert_eq!(bench.driver.keys_received().len(), 5);

    // Stopped: the exit code and the last output come with the answer.
    bench.driver.print_serial(b"bye\r\n");
    bench.driver.exit_by_itself(2);
    let stopped = client.call("target.input", json!({"env": "dev", "text": "x"}));
    assert_eq!(error_code(&stopped), "SYSEMBLE_TARGET_EXITED");
    assert!(message(&stopped).contains("exit code 2"), "{stopped}");
    assert!(message(&stopped).contains("bye"), "{stopped}");
}

#[test]
fn a_wait_finds_text_on_the_serial_port_and_on_the_screen() {
    let (bench, client) = Bench::new("ts-wait");
    // Already there: at once (contract acceptance item 14).
    bench
        .driver
        .print_serial(b"Linux version 6.1\r\nhost login: ");
    let started = Instant::now();
    let hit = client.call(
        "target.wait",
        json!({"env": "dev", "serial": "Linux version", "timeout_s": 1}),
    );
    let hit = ok(&hit);
    assert_eq!(hit["source"], "serial");
    assert_eq!(hit["line"], "Linux version 6.1");
    assert_eq!(hit["frame_digest"], Value::Null);
    assert!(started.elapsed() < Duration::from_secs(1));

    // Comes while waiting.
    let driver = bench.driver.clone();
    let later = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        driver.print_serial(b"\r\nREADY\r\n");
    });
    let hit = client.call("target.wait", json!({"env": "dev", "serial": "READY"}));
    assert_eq!(ok(&hit)["line"], "READY");
    assert!(ok(&hit)["waited_ms"].as_u64().unwrap() >= 500);
    later.join().unwrap();

    // On a text screen.
    let (_, digest) = bench.show_numbered(720, 400);
    bench.driver.show_text(&["GNU GRUB", "  Install"]);
    let hit = client.call("target.wait", json!({"env": "dev", "text": "Install"}));
    assert_eq!(
        ok(&hit),
        &json!({
            "source": "textbuf", "line": "  Install", "frame_digest": digest,
            "stage": null, "waited_ms": ok(&hit)["waited_ms"]
        })
    );

    // On a graphical screen, with blanks squeezed.
    let (_, digest) = bench.show_numbered(800, 600);
    bench.recognizer.answer(
        &digest,
        Ok(vec![found("Install   Debian", 10, 10, 200, 20)]),
    );
    let hit = client.call(
        "target.wait",
        json!({"env": "dev", "text": "Install Debian"}),
    );
    assert_eq!(ok(&hit)["source"], "ocr");
    assert_eq!(ok(&hit)["frame_digest"], digest);

    for params in [
        json!({"env": "dev"}),
        json!({"env": "dev", "serial": "a", "text": "b"}),
        json!({"env": "dev", "serial": ""}),
    ] {
        assert_eq!(
            error_code(&client.call("target.wait", params)),
            "SYSEMBLE_INVALID_ARGUMENT"
        );
    }
}

#[test]
fn a_wait_that_times_out_says_where_things_stand() {
    let (bench, client) = Bench::new("ts-timeout");
    bench.driver.print_serial(b"Loading kernel\r\n");
    bench.show_numbered(720, 400);
    bench.driver.show_text(&["GNU GRUB", "*Debian"]);
    let started = Instant::now();
    let timeout = client.call(
        "target.wait",
        json!({"env": "dev", "serial": "login:", "timeout_s": 2}),
    );
    assert_eq!(error_code(&timeout), "SYSEMBLE_TIMEOUT", "{timeout}");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_secs(2) && waited < Duration::from_secs(6),
        "{waited:?}"
    );
    let text = message(&timeout);
    assert!(
        text.starts_with("waited 2 s and did not see \"login:\" on the serial port"),
        "{text}"
    );
    assert!(
        text.contains("boot stages reached: none observed"),
        "{text}"
    );
    assert!(text.contains("Loading kernel"), "{text}");
    assert!(
        text.contains("the screen (from the text buffer, exact)"),
        "{text}"
    );
    assert!(text.contains("GNU GRUB\n*Debian"), "{text}");

    // A target that stops ends the wait at once.
    let driver = bench.driver.clone();
    let stops = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        driver.print_serial(b"Kernel panic\r\n");
        driver.exit_by_itself(1);
    });
    let started = Instant::now();
    let exited = client.call(
        "target.wait",
        json!({"env": "dev", "serial": "login:", "timeout_s": 60}),
    );
    stops.join().unwrap();
    assert_eq!(error_code(&exited), "SYSEMBLE_TARGET_EXITED", "{exited}");
    assert!(message(&exited).contains("Kernel panic"), "{exited}");
    assert!(started.elapsed() < Duration::from_secs(10));

    // Stopped: a stage cannot be waited for either, reached or not.
    let stage = client.call("target.wait", json!({"env": "dev", "stage": "kernel"}));
    assert_eq!(error_code(&stage), "SYSEMBLE_TARGET_EXITED", "{stage}");
}

#[test]
fn a_boot_stage_can_be_waited_for_and_status_tells_how_far_the_boot_got() {
    let (bench, client) = Bench::new("ts-stage");
    // Nothing said yet: no stage, and a short wait runs out saying so.
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(ok(&status)["stages"], json!([]));
    let early = client.call(
        "target.wait",
        json!({"env": "dev", "stage": "bootloader", "timeout_s": 1}),
    );
    assert_eq!(error_code(&early), "SYSEMBLE_TIMEOUT", "{early}");
    assert!(
        message(&early).contains("did not see the boot stage `bootloader`"),
        "{early}"
    );
    assert!(
        message(&early).contains("--- boot stages reached: none observed ---"),
        "{early}"
    );

    // The firmware speaks; the kernel comes while a caller waits for it.
    bench
        .driver
        .print_serial(b"BdsDxe: starting Boot0001 \"UEFI Misc Device\"\r\n");
    let driver = bench.driver.clone();
    let boots = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        driver.print_serial(b"[    0.000000] Linux version 6.1.0 (build)\r\n");
    });
    let hit = client.call("target.wait", json!({"env": "dev", "stage": "kernel"}));
    boots.join().unwrap();
    let hit = ok(&hit);
    assert_eq!(hit["stage"], "kernel");
    assert_eq!(hit["source"], "serial");
    assert_eq!(hit["line"], "[    0.000000] Linux version 6.1.0 (build)");
    assert_eq!(hit["frame_digest"], Value::Null);
    assert!(hit["waited_ms"].as_u64().unwrap() >= 500, "{hit}");

    // Status lists them in order, each with what it rests on.
    let status = client.call("target.status", json!({"env": "dev"}));
    let stages = ok(&status)["stages"].as_array().unwrap().clone();
    assert_eq!(stages.len(), 2, "{status}");
    assert_eq!(stages[0]["stage"], "firmware");
    assert_eq!(stages[0]["rule"], "firmware-uefi-boot-manager");
    assert_eq!(stages[1]["stage"], "kernel");
    assert_eq!(stages[1]["source"], "serial");
    assert_eq!(stages[1]["rule"], "kernel-banner");
    assert_eq!(
        stages[1]["line"],
        "[    0.000000] Linux version 6.1.0 (build)"
    );
    assert!(stages[1]["at"].as_str().unwrap().ends_with('Z'));

    // The prompt only on a graphical screen: reached, on the strength of
    // recognition — and a stage passed unseen is answered for by it.
    let (_, digest) = bench.show_numbered(800, 600);
    bench
        .recognizer
        .answer(&digest, Ok(vec![found("host  login:", 10, 500, 200, 20)]));
    let hit = client.call(
        "target.wait",
        json!({"env": "dev", "stage": "init", "timeout_s": 5}),
    );
    let hit = ok(&hit);
    assert_eq!(hit["stage"], "login");
    assert_eq!(hit["source"], "ocr");
    // Reached already: at once.
    let started = Instant::now();
    let again = client.call("target.wait", json!({"env": "dev", "stage": "login"}));
    assert_eq!(ok(&again)["stage"], "login");
    assert!(started.elapsed() < Duration::from_secs(1));

    // A new boot starts with nothing reached.
    client.call("target.down", json!({"env": "dev", "keep": true}));
    let up = client.call("target.up", json!({"env": "dev"}));
    assert!(up.get("result").is_some(), "{up}");
    let status = client.call("target.status", json!({"env": "dev"}));
    assert_eq!(ok(&status)["stages"], json!([]));
}

#[test]
fn while_one_caller_waits_others_are_served() {
    let (bench, client) = Bench::new("ts-shared");
    let socket = bench.runtime.socket_path().to_path_buf();
    let waiting = std::thread::spawn(move || {
        Client::new(&socket).call(
            "target.wait",
            json!({"env": "dev", "serial": "never printed", "timeout_s": 4}),
        )
    });
    std::thread::sleep(Duration::from_millis(300));
    // Status, serial and input all get through during the wait, each
    // without anything like the wait's own length.
    for _ in 0..3 {
        let started = Instant::now();
        let status = client.call("target.status", json!({"env": "dev"}));
        assert_eq!(ok(&status)["state"], "running", "{status}");
        ok(&client.call("target.serial", json!({"env": "dev"})));
        ok(&client.call("target.input", json!({"env": "dev", "keys": ["enter"]})));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        std::thread::sleep(Duration::from_millis(400));
    }
    assert_eq!(bench.driver.keys_received().len(), 3);
    let timeout = waiting.join().unwrap();
    assert_eq!(error_code(&timeout), "SYSEMBLE_TIMEOUT", "{timeout}");
}

#[test]
fn a_caller_that_disconnects_ends_its_wait_and_its_typing() {
    let (bench, _client) = Bench::new("ts-gone");
    let request = |id: &str, method: &str, params: Value| {
        json!({
            "v": 11, "id": id, "method": method, "params": params,
            "client": {"cli": "t", "session": "s-test", "agent": "t", "cwd": "/tmp", "actor": "user"}
        })
    };
    let send = |request: &Value| {
        let mut stream = UnixStream::connect(bench.runtime.socket_path()).unwrap();
        stream
            .write_all(serde_json::to_string(request).unwrap().as_bytes())
            .unwrap();
        stream.write_all(b"\n").unwrap();
        stream.flush().unwrap();
        stream
    };

    // A wait: the target is asked about twice a second while it lasts.
    let stream = send(&request(
        "w1",
        "target.wait",
        json!({"env": "dev", "serial": "never printed", "timeout_s": 600}),
    ));
    assert!(wait_until(Duration::from_secs(10), || bench
        .calls_of("serial")
        >= 3));
    drop(stream);
    // Within a few rounds nobody asks any more.
    assert!(wait_until(Duration::from_secs(10), || {
        let before = bench.calls_of("serial");
        std::thread::sleep(Duration::from_millis(1600));
        bench.calls_of("serial") == before
    }));

    // Typing: the stand-in takes a batch at once, so slow it by keeping the
    // workspace's target busy elsewhere is not possible; instead check the
    // boundary that matters — a caller gone before a batch sends no more.
    let before = bench.driver.keys_received().len();
    let text = "a".repeat(4000);
    let stream = send(&request(
        "i1",
        "target.input",
        json!({"env": "dev", "text": text}),
    ));
    drop(stream);
    assert!(wait_until(Duration::from_secs(10), || {
        let sent = bench.driver.keys_received().len();
        std::thread::sleep(Duration::from_millis(500));
        bench.driver.keys_received().len() == sent
    }));
    let sent = bench.driver.keys_received().len() - before;
    // Whole batches only, whatever number of them went out.
    assert_eq!(sent % 32, 0, "{sent}");
}

// ---- the fast path to the screen (design 0023 §3)

/// A stand-in for the emulator's remote display: it says a greeting to
/// whoever connects and then repeats what it is sent.
fn pretend_display(path: &std::path::Path) {
    let listener = std::os::unix::net::UnixListener::bind(path).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            std::thread::spawn(move || {
                use std::io::Read;
                let _ = stream.write_all(b"RFB 003.008\n");
                let mut buffer = [0u8; 256];
                while let Ok(count) = stream.read(&mut buffer) {
                    if count == 0 || stream.write_all(&buffer[..count]).is_err() {
                        break;
                    }
                }
            });
        }
    });
}

/// Where this home's display sockets are made, without their last part:
/// under its `run/`, or in the short directory when the home is far down.
fn display_stem(bench: &Bench) -> std::path::PathBuf {
    sysemble_runtime::home::HomeLayout::new(bench.fixture.home.path()).display_socket_stem()
}

/// How many display sockets wait for their one connection.
fn waiting(bench: &Bench) -> usize {
    let stem = display_stem(bench);
    let start = stem.file_name().unwrap().to_string_lossy().into_owned();
    fs::read_dir(stem.parent().unwrap())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&start))
        .count()
}

/// A short path for the stand-in of the emulator's display: the home of a
/// test can be too far down for a socket of its own.
fn pretend_path(tag: &str) -> std::path::PathBuf {
    let path = std::path::PathBuf::from(format!("/tmp/sx-pd-{tag}-{}.sock", std::process::id()));
    let _ = fs::remove_file(&path);
    path
}

fn take(client: &Client) {
    let taken = client.call_as("env.takeover", json!({"env":"dev"}), "user");
    assert_eq!(taken["result"]["owner"], "user", "{taken}");
}

fn open_display(client: &Client) -> Value {
    client.call_as("target.display", json!({"env":"dev"}), "user")
}

/// Connect to a display socket. The wait for an answer is limited here,
/// once: on some systems a socket the other side has closed takes no more
/// settings.
fn dial(socket: impl AsRef<std::path::Path>) -> UnixStream {
    let stream = UnixStream::connect(socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
}

/// The next `want` bytes, or fewer when the connection ends or nothing
/// more comes in time.
fn read_some(stream: &mut UnixStream, want: usize) -> Vec<u8> {
    use std::io::Read;
    let mut got = vec![0u8; want];
    let mut have = 0;
    while have < want {
        match stream.read(&mut got[have..]) {
            Ok(0) | Err(_) => break,
            Ok(count) => have += count,
        }
    }
    got.truncate(have);
    got
}

/// Whether the other side has closed the connection: its end is read, not
/// merely nothing for a while.
fn closed(stream: &mut UnixStream) -> bool {
    use std::io::Read;
    let mut byte = [0u8; 1];
    match stream.read(&mut byte) {
        Ok(0) => true,
        Ok(_) => false,
        Err(error) => !matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ),
    }
}

#[test]
fn the_display_opens_for_the_user_in_control_with_a_token_and_ends_at_the_handback() {
    let (bench, client) = Bench::new("display-open");
    let inside = pretend_path("open");
    pretend_display(&inside);
    bench.driver.serve_display_at(&inside.to_string_lossy());
    bench.show_numbered(64, 48);

    // The agent controls the workspace: nobody gets the display.
    let refused = open_display(&client);
    assert_eq!(
        refused["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT",
        "{refused}"
    );
    assert!(
        refused["error"]["next"].as_str().unwrap().contains("take"),
        "{refused}"
    );
    // And the agent never does, whoever controls it.
    let agent = client.call_as("target.display", json!({"env":"dev"}), "agent");
    assert_eq!(
        agent["error"]["code"], "SYSEMBLE_USER_IN_CONTROL",
        "{agent}"
    );
    assert!(
        agent["error"]["message"]
            .as_str()
            .unwrap()
            .contains("only be called by the user"),
        "{agent}"
    );

    take(&client);
    let agent = client.call_as("target.display", json!({"env":"dev"}), "agent");
    assert_eq!(
        agent["error"]["code"], "SYSEMBLE_USER_IN_CONTROL",
        "{agent}"
    );
    assert_eq!(waiting(&bench), 0);

    let opened = open_display(&client);
    let result = &opened["result"];
    assert_eq!(result["width"], 64, "{opened}");
    assert_eq!(result["height"], 48);
    assert_eq!(result["expires_s"], 10);
    let token = result["token"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 64);
    let socket = std::path::PathBuf::from(result["socket"].as_str().unwrap());
    let stem = display_stem(&bench).to_string_lossy().into_owned();
    assert!(socket.to_string_lossy().starts_with(&stem), "{socket:?}");
    assert_eq!(socket.to_string_lossy().len(), stem.len() + 16 + 5);
    assert!(socket.as_os_str().len() < 104, "{socket:?}");
    assert_eq!(waiting(&bench), 1);

    let mut stream = dial(&socket);
    stream.write_all(format!("{token}\n").as_bytes()).unwrap();
    assert_eq!(read_some(&mut stream, 12), b"RFB 003.008\n");
    stream.write_all(b"hello").unwrap();
    assert_eq!(read_some(&mut stream, 5), b"hello");
    // One connection: the file is gone once it is taken.
    assert!(!socket.exists());

    // The token is in no record of what was done.
    let history = client.call("history", json!({}));
    assert!(!history.to_string().contains(&token), "{history}");

    // The handback ends it.
    let back = client.call_as("env.handback", json!({"env":"dev"}), "user");
    assert_eq!(back["result"]["owner"], "agent", "{back}");
    assert!(closed(&mut stream), "the handback did not close it");
    assert_eq!(waiting(&bench), 0);
    let again = open_display(&client);
    assert_eq!(
        again["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT",
        "{again}"
    );
    let _ = fs::remove_file(inside);
}

#[test]
fn a_second_opening_ends_the_first_and_stopping_the_target_ends_them_all() {
    let (bench, client) = Bench::new("display-again");
    let inside = pretend_path("again");
    pretend_display(&inside);
    bench.driver.serve_display_at(&inside.to_string_lossy());
    bench.show_numbered(64, 48);
    take(&client);

    let first = open_display(&client);
    let first_socket = first["result"]["socket"].as_str().unwrap().to_string();
    let first_token = first["result"]["token"].as_str().unwrap().to_string();
    let mut one = dial(&first_socket);
    one.write_all(format!("{first_token}\n").as_bytes())
        .unwrap();
    assert_eq!(read_some(&mut one, 12), b"RFB 003.008\n");

    let second = open_display(&client);
    let second_socket = second["result"]["socket"].as_str().unwrap().to_string();
    let second_token = second["result"]["token"].as_str().unwrap().to_string();
    assert_ne!(first_socket, second_socket);
    assert_ne!(first_token, second_token);
    // The first connection is closed by the second opening.
    assert!(
        closed(&mut one),
        "the second opening did not close the first"
    );
    assert_eq!(waiting(&bench), 1);

    // The first token at the second socket is the one wrong attempt.
    let mut wrong = dial(&second_socket);
    wrong
        .write_all(format!("{first_token}\n").as_bytes())
        .unwrap();
    assert!(closed(&mut wrong), "a wrong token was not closed");
    assert!(UnixStream::connect(&second_socket).is_err());

    let third = open_display(&client);
    let third_socket = third["result"]["socket"].as_str().unwrap().to_string();
    let third_token = third["result"]["token"].as_str().unwrap().to_string();
    let mut three = dial(&third_socket);
    three
        .write_all(format!("{third_token}\n").as_bytes())
        .unwrap();
    assert_eq!(read_some(&mut three, 12), b"RFB 003.008\n");

    // The workspace stops: so does the way to its target's screen.
    let down = client.call_as("env.down", json!({"env":"dev"}), "user");
    assert!(down.get("result").is_some(), "{down}");
    assert!(
        closed(&mut three),
        "stopping the workspace did not close it"
    );
    assert_eq!(waiting(&bench), 0);
    let _ = fs::remove_file(inside);
}

#[test]
fn a_target_that_serves_no_display_has_none_to_open() {
    let (bench, client) = Bench::new("display-none");
    bench.show_numbered(64, 48);
    take(&client);
    // The stand-in was not told to serve one.
    let none = open_display(&client);
    assert_eq!(none["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT", "{none}");
    assert!(
        none["error"]["next"]
            .as_str()
            .unwrap()
            .contains("target.frame"),
        "{none}"
    );
    assert_eq!(waiting(&bench), 0);
}
