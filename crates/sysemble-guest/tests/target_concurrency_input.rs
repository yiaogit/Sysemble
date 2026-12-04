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
    // A real emulator drops what the serial port has not yet taken when the
    // writer disconnects; the stand-in does the same. The tool therefore has
    // to stay connected until everything is taken.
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
    // It has returned, so the bytes are with the target already.
    assert_eq!(fs::read(&target.serial_writes).unwrap(), input);
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn serial_input_a_target_never_takes_is_a_timeout_not_a_success() {
    let mut target = Target::new("target-serial-stuck");
    target.set_env("FAKE_TARGET_SERIAL_SLOW_MS", "60000");
    let disk = make_disk(&target);
    let launch = make_launch(&target, &disk);
    assert_eq!(target.up_new(&launch).code(), 0);
    let from = target.write("stuck-input", b"nobody reads this\r");
    let started = Instant::now();
    let run = target.serial_write(&from);
    let took = started.elapsed();
    assert_eq!(run.code(), 27, "{}", run.stdout);
    assert_eq!(error_code(&run), "timeout");
    assert!(
        took >= Duration::from_secs(9) && took < Duration::from_secs(15),
        "{took:?}"
    );
    assert!(!target.serial_writes.exists());
    assert_eq!(target.down(false, None).code(), 0);
}
