//! Locking, input and serial-offset behaviour.
#![cfg(target_os = "linux")]

mod support;

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::bin;
use support::target::{error_code, json as json_run, Target};

fn spawn(target: &Target, args: &[String]) -> Child {
    let mut command = Command::new(bin());
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in &target.env {
        command.env(key, value);
    }
    command.spawn().expect("spawn target command")
}

fn finish(mut child: Child, timeout: Duration) -> (i32, String, String) {
    let mut stdout = child.stdout.take().expect("stdout");
    let mut stderr = child.stderr.take().expect("stderr");
    let out_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let err_thread = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().expect("try_wait") {
            Some(status) => break status,
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            None => {
                let _ = child.kill();
                break child.wait().expect("wait after kill");
            }
        }
    };
    let out = out_thread.join().unwrap_or_default();
    let err = err_thread.join().unwrap_or_default();
    (
        status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

fn make_disk(target: &Target) -> std::path::PathBuf {
    target.write("disk.img", b"raw\n")
}

fn make_launch(target: &Target, disk: &Path) -> std::path::PathBuf {
    target.launch("x86_64", "bios", true, disk, "disk", json!([]), None)
}

#[test]
fn group8_locks_do_not_serialize_read_only_commands() {
    // up holds the state lock; a concurrent down must report busy.
    let mut target = Target::new("target-busy-up");
    target.set_mode("no-qmp");
    target.set_env("SYSEMBLE_TARGET_UP_TIMEOUT_MS", "3000");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    let args = target.args(
        "up",
        &["--launch", launch.to_str().expect("launch path UTF-8")],
    );
    let up_child = spawn(&target, &args);
    let lock = std::path::PathBuf::from(format!("{}.lock", target.state_dir.to_string_lossy()));
    assert!(
        target.wait_for(Duration::from_secs(2), || lock.exists()
            && target.state_dir.exists()),
        "up did not take the state lock"
    );
    let down = target.down(true, None);
    assert_eq!(error_code(&down), "busy", "{}", down.stdout);
    let (code, stdout, stderr) = finish(up_child, Duration::from_secs(10));
    assert_eq!(code, 28, "up={stdout} {stderr}");
    assert!(!target.state_dir.exists());

    // A long keys call holds the QMP lock; a frame must report busy.
    let target = Target::new("target-busy-qmp");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let many: Vec<Vec<String>> = (0..8).map(|_| vec!["a".to_string()]).collect();
    let many_path = target.dir.join("slow-keys.json");
    fs::write(&many_path, serde_json::to_vec(&many).unwrap()).unwrap();
    let slow = spawn(
        &target,
        &target.args(
            "keys",
            &[
                "--from",
                many_path.to_str().unwrap(),
                "--gap-ms",
                "1000",
                "--hold-ms",
                "0",
            ],
        ),
    );
    assert!(
        target.wait_for(Duration::from_secs(2), || {
            target.state_dir.join("qmp.lock").exists()
        }),
        "keys did not take the QMP lock"
    );
    std::thread::sleep(Duration::from_millis(100));
    let second_out = target.dir.join("second.png");
    let second = target.frame(&second_out);
    assert_eq!(error_code(&second), "busy", "{}", second.stdout);
    let (slow_code, slow_stdout, _) = finish(slow, Duration::from_secs(20));
    assert_eq!(slow_code, 0, "keys: {slow_stdout}");
    assert_eq!(target.down(false, None).code(), 0);

    // Two status calls run concurrently without locks.
    let target = Target::new("target-status-concurrent");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let one = spawn(&target, &target.args("status", &[]));
    let two = spawn(&target, &target.args("status", &[]));
    let (code_one, out_one, _) = finish(one, Duration::from_secs(5));
    let (code_two, out_two, _) = finish(two, Duration::from_secs(5));
    assert_eq!(code_one, 0, "{out_one}");
    assert_eq!(code_two, 0, "{out_two}");
    let status_one: Value = serde_json::from_str(&out_one).unwrap();
    assert_eq!(status_one["state"], "running");
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn group11_keys_limits_rejection_and_spacing() {
    let target = Target::new("target-keys-limit");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let many: Vec<Vec<String>> = (0..33).map(|_| vec!["a".to_string()]).collect();
    let many_path = target.dir.join("many.json");
    fs::write(&many_path, serde_json::to_vec(&many).unwrap()).unwrap();
    let run = target.keys(&many_path, None, None);
    assert_eq!(run.code(), 2, "{}", run.stdout);
    assert_eq!(error_code(&run), "usage");
    assert_eq!(target.down(false, None).code(), 0);

    let mut target = Target::new("target-keys-reject");
    target.set_mode("keys-reject");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let two = target.write("two.json", br#"[["a"],["ret"]]"#);
    let run = target.keys(&two, None, None);
    assert_eq!(error_code(&run), "invalid", "{}", run.stdout);
    let value = json_run(&run);
    assert_eq!(value["error"]["sent"], 1);
    assert_eq!(target.down(false, None).code(), 0);

    let target = Target::new("target-keys-spacing");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let two = target.write("two.json", br#"[["a"],["b"]]"#);
    let run = target.keys(&two, Some(100), Some(120));
    assert_eq!(run.code(), 0, "{}", run.stdout);
    assert_eq!(json_run(&run)["sent"], 2);
    let lines: Vec<Value> = fs::read_to_string(&target.keys_record)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let delta = lines[1]["ms"].as_f64().unwrap() - lines[0]["ms"].as_f64().unwrap();
    assert!(delta >= 210.0, "key spacing was only {delta} ms");
    assert_eq!(target.down(false, None).code(), 0);
}

/// A launch description of version 3: version 2 with a pointing device.
fn with_pointer(launch: &Path) -> std::path::PathBuf {
    let mut value: Value = serde_json::from_slice(&fs::read(launch).unwrap()).unwrap();
    value["version"] = json!(3);
    value["pointer"] = json!(true);
    value["nics"] = json!([]);
    let path = launch.with_file_name("launch-pointer.json");
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    path
}

fn recorded(target: &Target) -> Vec<Value> {
    fs::read_to_string(&target.keys_record)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn group11b_pointer_actions_become_events_and_a_position_outside_sends_nothing() {
    // The fake emulator's screen is 2 by 2 pixels.
    let target = Target::new("target-pointer");
    let disk = make_disk(&target);
    let launch = with_pointer(&make_launch(&target, &disk));
    assert_eq!(target.up_new(&launch).code(), 0);
    assert!(
        target
            .last_args()
            .iter()
            .any(|arg| arg == "virtio-tablet-pci"),
        "{:?}",
        target.last_args()
    );

    let actions = target.write(
        "actions.json",
        br#"[{"action":"move","x":1,"y":0},
             {"action":"click","x":0,"y":1,"button":"right"},
             {"action":"press","button":"left"},
             {"action":"release","button":"left"},
             {"action":"scroll","lines":2},
             {"action":"scroll","lines":-1}]"#,
    );
    let run = target.pointer(&actions);
    assert_eq!(run.code(), 0, "{}", run.stdout);
    let value = json_run(&run);
    assert_eq!(
        (
            value["sent"].clone(),
            value["width"].clone(),
            value["height"].clone()
        ),
        (json!(6), json!(2), json!(2))
    );
    let events: Vec<Value> = recorded(&target)
        .into_iter()
        .map(|line| {
            // No device is ever named.
            assert!(line["device"].is_null(), "{line}");
            line["events"].clone()
        })
        .collect();
    let abs = |x: u64, y: u64| {
        json!([{"type": "abs", "data": {"axis": "x", "value": x}},
               {"type": "abs", "data": {"axis": "y", "value": y}}])
    };
    let button =
        |name: &str, down: bool| json!([{"type": "btn", "data": {"down": down, "button": name}}]);
    assert_eq!(
        events,
        [
            abs(32767, 0),
            abs(0, 32767),
            button("right", true),
            button("right", false),
            button("left", true),
            button("left", false),
            button("wheel-down", true),
            button("wheel-down", false),
            button("wheel-down", true),
            button("wheel-down", false),
            button("wheel-up", true),
            button("wheel-up", false),
        ]
    );

    // One position outside the screen: the whole call is refused before
    // anything goes out.
    let before = recorded(&target).len();
    let outside = target.write(
        "outside.json",
        br#"[{"action":"move","x":0,"y":0},{"action":"click","x":2,"y":0,"button":"left"}]"#,
    );
    let run = target.pointer(&outside);
    assert_eq!(error_code(&run), "invalid", "{}", run.stdout);
    let value = json_run(&run);
    assert_eq!(value["error"]["sent"], 0);
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("outside the 2x2 screen"),
        "{value}"
    );
    assert_eq!(recorded(&target).len(), before);
    assert_eq!(target.down(false, None).code(), 0);

    // A target started without a pointing device has none, and its
    // emulator was not given one.
    let target = Target::new("target-pointer-none");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    assert!(!target
        .last_args()
        .iter()
        .any(|arg| arg == "virtio-tablet-pci"));
    let one = target.write("one.json", br#"[{"action":"move","x":0,"y":0}]"#);
    let run = target.pointer(&one);
    assert_eq!(error_code(&run), "invalid", "{}", run.stdout);
    assert!(recorded(&target).is_empty());
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn group11c_the_remote_display_is_served_only_when_asked_and_then_on_every_start() {
    let vnc = |target: &Target| -> Option<String> {
        let args = target.last_args();
        args.iter()
            .position(|arg| arg == "-vnc")
            .map(|at| args[at + 1].clone())
    };
    // Not asked for: the emulator is started as it always was.
    let target = Target::new("target-display-off");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    assert_eq!(vnc(&target), None);
    assert_eq!(target.down(true, None).code(), 0);
    assert_eq!(target.up_resume().code(), 0);
    assert_eq!(vnc(&target), None);
    assert_eq!(target.down(false, None).code(), 0);

    // Asked for: a socket file in the state directory, no network address;
    // a later start that does not ask again serves it too.
    let target = Target::new("target-display-on");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    let run = target.up_new_with_display_socket(&launch);
    assert_eq!(run.code(), 0, "{}", run.stdout);
    let expected = format!("unix:{}/display.sock", target.state_dir.to_string_lossy());
    assert_eq!(vnc(&target).as_deref(), Some(expected.as_str()));
    assert_eq!(target.down(true, None).code(), 0);
    assert_eq!(target.up_resume().code(), 0);
    assert_eq!(vnc(&target).as_deref(), Some(expected.as_str()));
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn group12_serial_offsets_and_bounds() {
    let target = Target::new("target-serial");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let full = b"fake serial output\n";
    let past = target.dir.join("past.bin");
    let run = target.serial(full.len() as u64 + 10, None, &past);
    assert_eq!(run.code(), 0, "{}", run.stdout);
    let value = json_run(&run);
    assert_eq!(value["bytes"], 0);
    assert_eq!(value["next"], full.len());
    assert_eq!(value["size"], full.len());
    assert_eq!(fs::read(&past).unwrap(), b"");

    let one = target.dir.join("one.bin");
    let two = target.dir.join("two.bin");
    let first = json_run(&target.serial(0, Some(5), &one));
    assert_eq!(first["next"], 5);
    let second = json_run(&target.serial(5, Some(100), &two));
    assert_eq!(second["next"], full.len());
    let mut joined = fs::read(&one).unwrap();
    joined.extend(fs::read(&two).unwrap());
    assert_eq!(joined, full);

    let too_big = target.serial(0, Some(16 * 1024 * 1024 + 1), &past);
    assert_eq!(too_big.code(), 2, "{}", too_big.stdout);
    assert_eq!(error_code(&too_big), "usage");

    let write_too_much = target.write("too-much", &vec![b'x'; 65_537]);
    let write = target.serial_write(&write_too_much);
    assert_eq!(write.code(), 2, "{}", write.stdout);
    assert_eq!(error_code(&write), "usage");
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn serial_input_reaches_a_target_that_takes_it_slowly() {
    // The receipt means the target's serial port has taken all of it, not
    // merely that it was handed over.
    let mut target = Target::new("target-serial-slow");
    target.set_env("FAKE_TARGET_SERIAL_SLOW_MS", "400");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let input = b"echo all of this has to arrive\r";
    let from = target.write("slow-input", input);
    let started = Instant::now();
    let run = target.serial_write(&from);
    assert_eq!(run.code(), 0, "{}", run.stdout);
    assert_eq!(json_run(&run)["bytes"], input.len());
    assert!(
        started.elapsed() >= Duration::from_millis(350),
        "returned before the target took the bytes: {:?}",
        started.elapsed()
    );
    assert!(target.wait_for(Duration::from_secs(2), || {
        fs::read(&target.serial_writes).ok().as_deref() == Some(&input[..])
    }));
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn serial_input_a_target_does_not_take_is_a_timeout_and_stays_queued() {
    let mut target = Target::new("target-serial-stuck");
    target.set_env("FAKE_TARGET_SERIAL_SLOW_MS", "12000");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let input = b"nobody reads this yet\r";
    let from = target.write("stuck-input", input);
    let started = Instant::now();
    let run = target.serial_write(&from);
    let took = started.elapsed();
    assert_eq!(run.code(), 27, "{}", run.stdout);
    assert_eq!(error_code(&run), "timeout");
    // None of it was taken, and the answer says so.
    assert_eq!(json_run(&run)["error"]["sent"], 0, "{}", run.stdout);
    assert!(
        took >= Duration::from_secs(9) && took < Duration::from_secs(12),
        "{took:?}"
    );
    assert!(!target.serial_writes.exists());
    // It was not thrown away either: when the target does read, it is there
    // — once, although whoever wrote it is long gone.
    assert!(target.wait_for(Duration::from_secs(8), || {
        fs::read(&target.serial_writes).ok().as_deref() == Some(&input[..])
    }));
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn the_largest_serial_input_arrives_whole_and_in_order() {
    let target = Target::new("target-serial-large");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let input: Vec<u8> = (0..65_536u32).map(|n| b'a' + (n % 26) as u8).collect();
    let from = target.write("large-input", &input);
    let run = target.serial_write(&from);
    assert_eq!(run.code(), 0, "{}", run.stdout);
    assert_eq!(json_run(&run)["bytes"], input.len());
    assert!(target.wait_for(Duration::from_secs(2), || {
        fs::read(&target.serial_writes).ok().as_deref() == Some(&input[..])
    }));
    // A second one right after it is not mixed into the first.
    let again = target.write("after-large", b"and then this\r");
    assert_eq!(target.serial_write(&again).code(), 0);
    let mut both = input.clone();
    both.extend(b"and then this\r");
    assert!(target.wait_for(Duration::from_secs(2), || {
        fs::read(&target.serial_writes).ok().as_deref() == Some(&both[..])
    }));
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn a_timeout_counts_only_what_this_call_handed_over() {
    // The target takes four bytes and then no more.
    let mut target = Target::new("target-serial-partial");
    target.set_env("FAKE_TARGET_SERIAL_TAKE_ONLY", "4");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let first = target.serial_write(&target.write("first", b"0123456789"));
    assert_eq!(error_code(&first), "timeout", "{}", first.stdout);
    assert_eq!(json_run(&first)["error"]["sent"], 4, "{}", first.stdout);
    // Six of the first call's bytes are still queued, ahead of these five:
    // none of these can have been taken, and the four taken earlier are not
    // counted again.
    let second = target.serial_write(&target.write("second", b"abcde"));
    assert_eq!(error_code(&second), "timeout", "{}", second.stdout);
    assert_eq!(json_run(&second)["error"]["sent"], 0, "{}", second.stdout);
    assert_eq!(fs::read(&target.serial_writes).unwrap(), b"0123");
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn input_left_over_from_one_start_does_not_reach_the_next() {
    let target = Target::new("target-serial-stale");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    assert_eq!(target.down(true, None).code(), 0);
    // Stopped: nobody reads the pipe. Put something into it and keep it
    // open, so that the bytes stay in it across the next start.
    let stale = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(target.state_dir.join("serial.in"))
        .expect("the pipe of the stopped target");
    {
        use std::io::Write;
        (&stale).write_all(b"typed before the restart\r").unwrap();
    }
    assert_eq!(target.up_resume().code(), 0);
    let run = target.serial_write(&target.write("fresh", b"fresh\r"));
    assert_eq!(run.code(), 0, "{}", run.stdout);
    assert!(target.wait_for(Duration::from_secs(2), || {
        fs::read(&target.serial_writes).ok().as_deref() == Some(&b"fresh\r"[..])
    }));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(fs::read(&target.serial_writes).unwrap(), b"fresh\r");
    drop(stale);
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn serial_input_to_a_target_whose_watcher_just_died_does_not_wait_out_the_clock() {
    let target = Target::new("target-serial-orphan");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let watcher = target.last_state()["watcher_pid"].as_i64().unwrap();
    let from = target.write("orphan-input", b"too late\r");
    let killed = Command::new("kill")
        .args(["-KILL", &watcher.to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let started = Instant::now();
    let run = target.serial_write(&from);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    // The emulator goes with its watcher. Either it was already gone, or it
    // went while the input was being written — or, now and then, it lived
    // just long enough to take the few bytes first. What must not happen is
    // waiting for a reader that will never come.
    if run.code() != 0 {
        assert_eq!(run.code(), 22, "{}", run.stdout);
        assert_eq!(error_code(&run), "not_running");
    }
    assert_eq!(target.down(false, None).code(), 0);
}
