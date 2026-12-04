//! Per-command state, display and architecture refusals.
#![cfg(target_os = "linux")]

mod support;

use serde_json::json;
use support::target::{error_code, json as json_run, Target};

fn make_disk(target: &Target) -> std::path::PathBuf {
    target.write("disk.img", b"raw\n")
}

#[test]
fn stopped_display_and_architecture_answers() {
    let target = Target::new("target-errors-stopped");
    let disk = make_disk(&target);
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    assert_eq!(target.up_new(&launch).code(), 0);
    assert_eq!(target.down(true, None).code(), 0);
    let out = target.dir.join("unused.bin");
    assert_eq!(error_code(&target.frame(&out)), "not_running");
    assert_eq!(error_code(&target.textbuf(&out)), "not_running");
    assert_eq!(
        error_code(&target.keys(&target.write("keys.json", b"[]"), None, None)),
        "not_running"
    );
    assert_eq!(
        error_code(&target.serial_write(&target.write("input", b"x"))),
        "not_running"
    );
    let serial = target.serial(0, None, &out);
    assert_eq!(
        serial.code(),
        0,
        "serial on a stopped target: {}",
        serial.stdout
    );

    let target = Target::new("target-errors-display");
    let disk = make_disk(&target);
    let launch = target.launch("x86_64", "bios", false, &disk, "disk", json!([]), None);
    assert_eq!(target.up_new(&launch).code(), 0);
    assert_eq!(error_code(&target.frame(&out)), "invalid");
    assert_eq!(error_code(&target.textbuf(&out)), "invalid");
    assert_eq!(
        error_code(&target.keys(&target.write("keys.json", b"[]"), None, None)),
        "invalid"
    );
    assert_eq!(target.down(false, None).code(), 0);

    let target = Target::new("target-errors-arm");
    let disk = make_disk(&target);
    let launch = target.launch("aarch64", "uefi", true, &disk, "disk", json!([]), None);
    assert_eq!(target.up_new(&launch).code(), 0);
    assert_eq!(error_code(&target.textbuf(&out)), "unsupported");
    assert_eq!(target.down(true, None).code(), 0);
    assert_eq!(error_code(&target.textbuf(&out)), "not_running");
    assert_eq!(target.down(false, None).code(), 0);

    let mut target = Target::new("target-errors-screendump");
    target.set_mode("screendump-error");
    let disk = make_disk(&target);
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    assert_eq!(target.up_new(&launch).code(), 0);
    let frame = target.frame(&out);
    assert_eq!(error_code(&frame), "not_ready", "{}", frame.stdout);
    assert!(json_run(&frame)["error"]["message"]
        .as_str()
        .unwrap()
        .contains("screendump failed"));
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn up_running_and_new_over_stopped_state() {
    let target = Target::new("target-errors-up");
    let disk = make_disk(&target);
    let launch = target.launch("x86_64", "bios", true, &disk, "disk", json!([]), None);
    assert_eq!(target.up_new(&launch).code(), 0);
    let again = target.up_new(&launch);
    assert_eq!(error_code(&again), "running");
    assert_eq!(target.down(true, None).code(), 0);
    // New `up --launch` treats a stopped same-instance directory as stale and
    // replaces it.
    let replaced = target.up_new(&launch);
    assert_eq!(replaced.code(), 0, "{}", replaced.stdout);
    assert_eq!(json_run(&replaced)["boot"], 1);
    assert_eq!(target.down(false, None).code(), 0);
    let absent = target.status();
    assert_eq!(absent.code(), 0);
    assert_eq!(json_run(&absent)["state"], "absent");
    let down = target.down(false, None);
    assert_eq!(down.code(), 0);
    assert_eq!(json_run(&down)["state"], "absent");
}
