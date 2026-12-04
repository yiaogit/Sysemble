//! `sysemble-guest target` lifecycle, absence and pipe-release tests.
#![cfg(target_os = "linux")]

mod support;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::target::{error_code, json as json_run, run_with_pipe, Target};
use support::{bin, Run};

fn main_disk(target: &Target) -> std::path::PathBuf {
    target.write("disk.img", b"raw disk content\n")
}

fn launch_disk(target: &Target) -> std::path::PathBuf {
    let disk = main_disk(target);
    target.launch("x86_64", "uefi", true, &disk, "disk", json!([]), Some(22))
}

fn assert_ok(run: &Run) -> Value {
    assert_eq!(
        run.code(),
        0,
        "command failed: stdout={} stderr={}",
        run.stdout,
        run.stderr
    );
    assert_eq!(run.stdout.lines().count(), 1, "stdout: {}", run.stdout);
    json_run(run)
}

#[test]
fn group1_up_status_serial_frame_textbuf_keys_serial_write() {
    let target = Target::new("target-basic");
    let launch = launch_disk(&target);
    let up = assert_ok(&target.up_new(&launch));
    assert_eq!(up["state"], "running");
    assert_eq!(up["boot"], 1);
    let pid = up["pid"].as_i64().expect("pid");
    assert!(pid > 0);
    assert_eq!(up["ssh_port"], 2222);
    assert!(up["started_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        up["emulator"]["binary"],
        target.emulator_x86.to_string_lossy().as_ref()
    );
    assert_eq!(up["emulator"]["version"], "10.0.13");
    assert_eq!(up["emulator"]["machine"], "q35");
    assert_eq!(up["emulator"]["accel"], "tcg");
    assert!(up["emulator"]["argv"]
        .as_array()
        .unwrap()
        .contains(&json!("-S")));

    let status = assert_ok(&target.status());
    assert_eq!(status["state"], "running");
    assert_eq!(status["boot"], 1);
    assert_eq!(status["pid"], pid);
    assert_eq!(status["stopped_at"], Value::Null);
    assert_eq!(status["exit"], Value::Null);
    assert_eq!(status["serial_bytes"], 19);
    assert_eq!(status["ssh_port"], 2222);
    assert_eq!(status["saves"], json!([]));

    let out = target.dir.join("serial.bin");
    let serial = assert_ok(&target.serial(0, Some(4), &out));
    assert_eq!(serial["boot"], 1);
    assert_eq!(serial["since"], 0);
    assert_eq!(serial["next"], 4);
    assert_eq!(serial["size"], 19);
    assert_eq!(serial["bytes"], 4);
    assert_eq!(fs::read(&out).unwrap(), b"fake");
    assert_eq!(serial["sha256"].as_str().unwrap().len(), 64);

    let frame_path = target.dir.join("frame.png");
    let frame = assert_ok(&target.frame(&frame_path));
    assert_eq!(frame["width"], 2);
    assert_eq!(frame["height"], 2);
    let frame_bytes = fs::read(&frame_path).unwrap();
    assert_eq!(frame["bytes"], frame_bytes.len());
    assert_eq!(frame["sha256"], support::target::sha_hex(&frame_bytes));
    assert!(frame["taken_at"].as_str().unwrap().ends_with('Z'));

    let text_path = target.dir.join("textbuf.bin");
    let text = assert_ok(&target.textbuf(&text_path));
    assert_eq!(text["cols"], 80);
    assert_eq!(text["rows"], 25);
    assert_eq!(text["bytes"], 4000);
    let text_bytes = fs::read(&text_path).unwrap();
    assert_eq!(text_bytes.len(), 4000);
    assert_eq!(text["sha256"], support::target::sha_hex(&text_bytes));
    assert!(text["taken_at"].as_str().unwrap().ends_with('Z'));

    let keys_file = target.write("keys.json", br#"[["a"],["ret"]]"#);
    let keys = assert_ok(&target.keys(&keys_file, Some(80), Some(120)));
    assert_eq!(keys["sent"], 2);
    let recorded = fs::read_to_string(&target.keys_record).unwrap();
    let lines: Vec<Value> = recorded
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["keys"], json!(["a"]));
    assert_eq!(lines[1]["keys"], json!(["ret"]));
    let delta = lines[1]["ms"].as_f64().unwrap() - lines[0]["ms"].as_f64().unwrap();
    assert!(delta >= 180.0, "keys were only {delta} ms apart");

    let write_file = target.write("serial-input", b"abc");
    let written = assert_ok(&target.serial_write(&write_file));
    assert_eq!(written["bytes"], 3);
    assert!(
        target.wait_for(Duration::from_secs(2), || {
            fs::read_to_string(&target.serial_writes).ok().as_deref() == Some("abc")
        }),
        "the fake emulator did not record the serial write"
    );

    let out2 = target.dir.join("serial-2.bin");
    let next = assert_ok(&target.serial(19, Some(3), &out2));
    assert_eq!(next["since"], 19);
    assert_eq!(next["next"], 22);
    assert_eq!(next["size"], 22);
    assert_eq!(next["bytes"], 3);
    assert_eq!(fs::read(&out2).unwrap(), b"abc");

    let stopped = assert_ok(&target.down(true, None));
    assert_eq!(stopped["state"], "stopped");
    assert_eq!(stopped["was"], "running");
    assert_eq!(stopped["exit"]["signal"], 9);
    assert_eq!(stopped["exit"]["code"], Value::Null);
    assert_eq!(stopped["exit"]["by"], "down");
    let status = assert_ok(&target.status());
    assert_eq!(status["state"], "stopped");
    assert_eq!(status["exit"]["by"], "down");
    assert!(status["stopped_at"].as_str().unwrap().ends_with('Z'));
    assert!(!Path::new(
        &target.last_state()["pid"]
            .as_i64()
            .map(|pid| format!("/proc/{pid}"))
            .unwrap_or_default()
    )
    .exists());
}

#[test]
fn group2_down_keep_cut_resume_and_remove() {
    let target = Target::new("target-down");
    let launch = launch_disk(&target);
    assert_ok(&target.up_new(&launch));
    let first = assert_ok(&target.down(true, None));
    assert_eq!(first["state"], "stopped");
    assert_eq!(first["was"], "running");
    assert_eq!(first["exit"]["signal"], 9);
    assert_eq!(first["exit"]["by"], "down");

    let resumed = assert_ok(&target.up_resume());
    assert_eq!(resumed["state"], "running");
    assert_eq!(resumed["boot"], 2);
    let boot2 = target.dir.join("serial-boot2");
    let serial = assert_ok(&target.serial(0, None, &boot2));
    assert_eq!(serial["boot"], 2);
    assert_eq!(fs::read(&boot2).unwrap(), b"fake serial output\n");

    let cut = assert_ok(&target.down(true, Some("cut")));
    assert_eq!(cut["state"], "stopped");
    assert_eq!(cut["was"], "running");
    assert_eq!(cut["exit"]["signal"], 9);
    assert_eq!(cut["exit"]["by"], "cut");

    let removed = assert_ok(&target.down(false, None));
    assert_eq!(removed["state"], "absent");
    assert_eq!(removed["was"], "stopped");
    assert_eq!(removed["exit"], Value::Null);
    assert!(!target.state_dir.exists());
    assert_eq!(assert_ok(&target.status())["state"], "absent");
}

#[test]
fn group3_self_exit_and_unknown_exit() {
    let mut target = Target::new("target-self");
    target.set_env("FAKE_TARGET_MODE", "self-exit");
    target.set_env("FAKE_TARGET_SELF_EXIT_MS", "150");
    target.set_env("FAKE_TARGET_SELF_EXIT_CODE", "0");
    let launch = launch_disk(&target);
    assert_ok(&target.up_new(&launch));
    assert!(target.wait_for(Duration::from_secs(5), || {
        json_run(&target.status())["state"] == "stopped"
    }));
    let status = assert_ok(&target.status());
    assert_eq!(status["state"], "stopped");
    assert_eq!(
        status["exit"],
        json!({"code": 0, "signal": null, "by": "self"})
    );
    assert!(status["stopped_at"].as_str().unwrap().ends_with('Z'));

    let target = Target::new("target-unknown");
    let launch = launch_disk(&target);
    assert_ok(&target.up_new(&launch));
    let state = target.last_state();
    let watcher = state["watcher_pid"].as_i64().unwrap();
    let emulator = state["pid"].as_i64().unwrap();
    let _ = std::process::Command::new("kill")
        .args(["-9", &watcher.to_string()])
        .status();
    let _ = std::process::Command::new("kill")
        .args(["-9", &emulator.to_string()])
        .status();
    assert!(target.wait_for(Duration::from_secs(5), || {
        json_run(&target.status())["state"] == "stopped"
    }));
    let status = assert_ok(&target.status());
    assert_eq!(
        status["exit"],
        json!({"code": null, "signal": null, "by": "unknown"})
    );
    assert_eq!(status["stopped_at"], Value::Null);
}

#[test]
fn group4_other_instance_is_absent_for_every_command() {
    let target = Target::new("target-other");
    let launch = launch_disk(&target);
    assert_ok(&target.up_new(&launch));
    let other = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let mut args = target.args("status", &[]);
    let index = args.iter().position(|value| value == "--instance").unwrap() + 1;
    args[index] = other.to_string();
    let status = assert_ok(&target.run_os(&args));
    assert_eq!(status, json!({"state": "absent"}));
    for (subcommand, extra) in [
        ("serial", vec!["--since", "0", "--out", "/tmp/unused"]),
        ("frame", vec!["--out", "/tmp/unused"]),
        ("textbuf", vec!["--out", "/tmp/unused"]),
        ("keys", vec!["--from", "/tmp/unused"]),
        ("serial-write", vec!["--from", "/tmp/unused"]),
        ("up", vec!["--resume"]),
    ] {
        let mut args = target.args(subcommand, &extra);
        let index = args.iter().position(|value| value == "--instance").unwrap() + 1;
        args[index] = other.to_string();
        assert_eq!(
            error_code(&target.run_os(&args)),
            "not_found",
            "{subcommand}"
        );
    }

    let removed = {
        let mut args = target.args("down", &[]);
        let index = args.iter().position(|value| value == "--instance").unwrap() + 1;
        args[index] = other.to_string();
        assert_ok(&target.run_os(&args))
    };
    assert_eq!(removed["state"], "absent");
    assert_eq!(removed["was"], "absent");
    assert_eq!(removed["exit"], Value::Null);
    assert!(!target.state_dir.exists());

    let target = Target::new("target-other-keep");
    let launch = launch_disk(&target);
    assert_ok(&target.up_new(&launch));
    let keep = {
        let mut args = target.args("down", &["--keep"]);
        let index = args.iter().position(|value| value == "--instance").unwrap() + 1;
        args[index] = other.to_string();
        assert_ok(&target.run_os(&args))
    };
    assert_eq!(keep["state"], "absent");
    assert_eq!(keep["was"], "absent");
    assert_eq!(keep["exit"], Value::Null);
    assert!(target.state_dir.exists());
    assert_eq!(assert_ok(&target.status())["state"], "running");
    assert_ok(&target.down(false, None));
}

#[test]
fn group9_up_releases_its_standard_output_pipe() {
    let target = Target::new("target-pipe");
    let launch = launch_disk(&target);
    let args = target.args(
        "up",
        &["--launch", launch.to_str().expect("launch path UTF-8")],
    );
    let (code, stdout, finished) = run_with_pipe(&target, &args);
    assert!(finished, "up did not release its stdout pipe within 5 s");
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&stdout));
    let value: Value = serde_json::from_slice(&stdout).expect("one JSON line");
    assert_eq!(value["state"], "running");
    assert_ok(&target.down(false, None));
}

#[test]
fn group10_usage_errors_keep_one_json_line() {
    let target = Target::new("target-usage");
    let disk = main_disk(&target);
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    let launch_text = launch.to_str().unwrap();
    for args in [
        target.args("up", &[]),
        target.args("up", &["--launch", launch_text, "--resume"]),
        target.args("status", &["--keep"]),
        target.args("down", &["--reason", "other"]),
        target.args("serial", &["--since", "0"]),
        target.args("frame", &[]),
        target.args("textbuf", &[]),
        target.args("keys", &[]),
        target.args("serial-write", &[]),
        vec!["target".to_string(), "bogus".to_string()],
    ] {
        let run = target.run_os(&args);
        assert_eq!(
            run.code(),
            2,
            "args={args:?} stdout={} stderr={}",
            run.stdout,
            run.stderr
        );
        assert_eq!(run.stdout.lines().count(), 1, "stdout={}", run.stdout);
        assert_eq!(error_code(&run), "usage", "stdout={}", run.stdout);
    }
}

#[test]
fn non_linux_builds_are_not_expected_to_reach_this_file() {
    // The file itself is cfg(target_os = "linux"); this test keeps the binary
    // naming the platform requirement explicit.
    assert!(!bin().is_empty());
    let _ = Instant::now();
}
