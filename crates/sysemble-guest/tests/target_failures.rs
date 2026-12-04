//! Start failures, cleanup and launch-specification rejection.
#![cfg(target_os = "linux")]

mod support;

use std::fs;

use serde_json::{json, Value};
use support::target::{error_code, json as json_run, Target};

fn launch_value(instance: &str, main: &std::path::Path, media: &str) -> Value {
    json!({
        "version": 1,
        "instance": instance,
        "arch": "x86_64",
        "firmware": "bios",
        "cpus": 2,
        "memory_mb": 2048,
        "display": true,
        "main": {"path": main.to_string_lossy(), "media": media},
        "disks": [],
    })
}

fn write_launch(target: &Target, value: &Value) -> std::path::PathBuf {
    let path = target.dir.join("bad-launch.json");
    fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
    path
}

fn expect_code(target: &Target, launch: &std::path::Path, code: &str) -> Value {
    let run = target.up_new(launch);
    assert_eq!(
        error_code(&run),
        code,
        "stdout={} stderr={}",
        run.stdout,
        run.stderr
    );
    assert_eq!(run.stdout.lines().count(), 1, "stdout={}", run.stdout);
    json_run(&run)
}

#[test]
fn group5_start_failures_and_cleanup() {
    let mut target = Target::new("target-start-immediate");
    target.set_mode("exit-immediately");
    let disk = target.write("disk.img", b"raw\n");
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    let failure = expect_code(&target, &launch, "start_failed");
    let tail = failure["error"]["stderr_tail"].as_array().unwrap();
    assert_eq!(tail.len(), 20, "{failure}");
    for line in tail {
        assert!(line.as_str().unwrap().chars().count() <= 400);
    }
    assert!(!target.state_dir.exists());

    let mut target = Target::new("target-start-no-qmp");
    target.set_env("SYSEMBLE_TARGET_UP_TIMEOUT_MS", "700");
    target.set_mode("no-qmp");
    let disk = target.write("disk.img", b"raw\n");
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    expect_code(&target, &launch, "start_failed");
    assert!(!target.state_dir.exists());

    let mut target = Target::new("target-start-cont");
    target.set_mode("reject-cont");
    let disk = target.write("disk.img", b"raw\n");
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    expect_code(&target, &launch, "start_failed");
    assert!(!target.state_dir.exists());

    let mut target = Target::new("target-resume-failure");
    let disk = target.write("disk.img", b"raw\n");
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    assert_eq!(target.up_new(&launch).code(), 0);
    assert_eq!(target.down(true, None).code(), 0);
    let before_state = fs::read(target.state_dir.join("state.json")).unwrap();
    let overlay = target.state_dir.join("overlay.qcow2");
    let before_overlay = fs::read(&overlay).unwrap();
    target.set_mode("reject-cont");
    let resumed = target.up_resume();
    assert_eq!(error_code(&resumed), "start_failed", "{}", resumed.stdout);
    assert_eq!(
        fs::read(target.state_dir.join("state.json")).unwrap(),
        before_state
    );
    assert_eq!(fs::read(&overlay).unwrap(), before_overlay);
    assert!(!target.state_dir.join("state.before.json").exists());
    assert!(!target.state_dir.join("emulator-2.stderr").exists());
    assert!(!target.state_dir.join("serial/boot-2.log").exists());
    let state: Value = serde_json::from_slice(&before_state).unwrap();
    assert_eq!(state["boot"], 1);
}

#[test]
fn group6_launch_validation() {
    let base = Target::new("target-launch-base");
    let disk = base.write("disk.img", b"raw\n");
    let good = launch_value(&base.instance, &disk, "disk");

    let mut version = good.clone();
    version["version"] = json!(2);
    let target = Target::new("target-launch-version");
    expect_code(&target, &write_launch(&target, &version), "invalid");

    let mut relative = good.clone();
    relative["main"]["path"] = json!("relative.img");
    let target = Target::new("target-launch-relative");
    expect_code(&target, &write_launch(&target, &relative), "invalid");

    let missing = std::path::Path::new("/tmp/sysemble-target-does-not-exist.img");
    let target = Target::new("target-launch-missing");
    expect_code(
        &target,
        &write_launch(&target, &launch_value(&target.instance, missing, "disk")),
        "not_found",
    );

    let mut mismatch = good.clone();
    mismatch["instance"] = json!("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let target = Target::new("target-launch-instance");
    expect_code(&target, &write_launch(&target, &mismatch), "usage");

    for (name, file) in [
        ("unknown", "bad-unknown.img"),
        ("backing", "bad-backing.img"),
        ("external", "bad-external.img"),
        ("encrypted", "bad-encrypted.img"),
    ] {
        let target = Target::new(&format!("target-launch-{name}"));
        let path = target.write(file, b"raw bytes\n");
        let value = launch_value(&target.instance, &path, "disk");
        expect_code(&target, &write_launch(&target, &value), "invalid");
    }

    let target = Target::new("target-resume-backing");
    let disk = target.write("disk.img", b"raw\n");
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    assert_eq!(target.up_new(&launch).code(), 0);
    assert_eq!(target.down(true, None).code(), 0);
    let sidecar = target.state_dir.join("overlay.qcow2.info.json");
    let mut info: Value = serde_json::from_slice(&fs::read(&sidecar).unwrap()).unwrap();
    info["backing-filename"] = json!("/tmp/other-backing.qcow2");
    info["full-backing-filename"] = json!("/tmp/other-backing.qcow2");
    fs::write(&sidecar, serde_json::to_vec(&info).unwrap()).unwrap();
    let resumed = target.up_resume();
    assert_eq!(error_code(&resumed), "invalid", "{}", resumed.stdout);
}
