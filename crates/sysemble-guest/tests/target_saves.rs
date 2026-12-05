//! `sysemble-guest target save/load/diff` without a real block device.
#![cfg(target_os = "linux")]

mod support;

use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use support::target::{json as json_run, sha_hex, Target};
use support::{bin, diff, paths, skipped, Run};

fn main_disk(target: &Target) -> PathBuf {
    target.write("images/main.img", b"main image\n")
}

fn stopped_target(label: &str, firmware: &str, media: &str, disks: Value) -> Target {
    let target = Target::new(label);
    let disk = main_disk(&target);
    let launch = target.launch("x86_64", firmware, true, &disk, media, disks, None);
    let up = target.up_new(&launch);
    assert_eq!(up.code(), 0, "up failed: {} {}", up.stdout, up.stderr);
    let down = target.down(true, None);
    assert_eq!(
        down.code(),
        0,
        "down failed: {} {}",
        down.stdout,
        down.stderr
    );
    target
}

fn normal_target(label: &str) -> Target {
    stopped_target(label, "uefi", "disk", json!([{"blank_gb": 1}]))
}

fn save(target: &Target) -> Run {
    target.run_os(&target.args("save", &[]))
}

fn load(target: &Target, id: &str) -> Run {
    target.run_os(&target.args("load", &["--id", id]))
}

fn diff_from(target: &Target, from: &str, to: Option<&str>, out: &Path) -> Run {
    let mut extra = vec!["--from", from, "--out"];
    let out_text = out.to_str().unwrap();
    if let Some(to) = to {
        extra.extend(["--to", to]);
    }
    extra.push(out_text);
    target.run_os(&target.args("diff", &extra))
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

fn assert_error(run: &Run, code: &str) -> Value {
    assert!(
        run.code() != 0,
        "expected failure, got {} {}",
        run.stdout,
        run.stderr
    );
    assert_eq!(run.stdout.lines().count(), 1, "stdout: {}", run.stdout);
    let value = json_run(run);
    assert_eq!(value["error"]["code"], code, "reply: {value}");
    value
}

fn file_hashes(target: &Target, names: &[&str]) -> Vec<(String, String)> {
    names
        .iter()
        .map(|name| {
            let bytes = fs::read(target.state_dir.join(name)).unwrap();
            ((*name).to_string(), sha_hex(&bytes))
        })
        .collect()
}

fn assert_files_equal(target: &Target, save_id: &str, names: &[&str]) {
    for name in names {
        let current = fs::read(target.state_dir.join(name)).unwrap();
        let saved = fs::read(target.state_dir.join("saves").join(save_id).join(name)).unwrap();
        assert_eq!(current, saved, "{name} differs from {save_id}");
    }
}

fn save_dir_entries(target: &Target, id: &str) -> Vec<String> {
    let mut entries: Vec<String> = fs::read_dir(target.state_dir.join("saves").join(id))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    entries
}

fn save_json(target: &Target, id: &str) -> Value {
    serde_json::from_slice(
        &fs::read(target.state_dir.join("saves").join(id).join("save.json")).unwrap(),
    )
    .unwrap()
}

fn status_saves(target: &Target) -> Vec<String> {
    let status = assert_ok(&target.status());
    status["saves"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn saves_are_whole_complete_and_numbered() {
    let target = stopped_target(
        "saves-basic",
        "uefi",
        "disk",
        json!([{"blank_gb": 1}, {"blank_gb": 2}]),
    );
    let names = ["overlay.qcow2", "disk-1.qcow2", "disk-2.qcow2", "vars.fd"];
    let first = assert_ok(&save(&target));
    assert_eq!(first["id"], "t1");
    assert_eq!(first["boot"], 1);
    let files = first["files"].as_array().unwrap();
    let ordered: Vec<&str> = files
        .iter()
        .map(|file| file["name"].as_str().unwrap())
        .collect();
    assert_eq!(ordered, names);
    let mut expected = names
        .iter()
        .map(|name| (*name).to_string())
        .collect::<Vec<_>>();
    expected.push("save.json".to_string());
    expected.sort();
    assert_eq!(save_dir_entries(&target, "t1"), expected);
    let json = save_json(&target, "t1");
    assert_eq!(json["version"], 1);
    assert_eq!(json["id"], "t1");
    assert_eq!(json["instance"], target.instance);
    let records = json["files"].as_array().unwrap();
    for (record, name) in records.iter().zip(names) {
        let bytes = fs::read(target.state_dir.join(name)).unwrap();
        assert_eq!(record["name"], name);
        assert_eq!(record["bytes"], bytes.len());
        assert_eq!(record["sha256"], sha_hex(&bytes));
        assert_eq!(
            fs::read(target.state_dir.join("saves/t1").join(name)).unwrap(),
            bytes
        );
    }
    let second = assert_ok(&save(&target));
    assert_eq!(second["id"], "t2");
    assert_eq!(status_saves(&target), vec!["t1", "t2"]);
    for _ in 3..=10 {
        assert_ok(&save(&target));
    }
    let listed = status_saves(&target);
    assert_eq!(listed.len(), 10);
    assert_eq!(&listed[0..2], &["t1", "t2"]);
    let t9 = listed.iter().position(|id| id == "t9").unwrap();
    let t10 = listed.iter().position(|id| id == "t10").unwrap();
    assert!(t9 < t10, "saves are not in numeric order: {listed:?}");
}

#[test]
fn a_mostly_zero_vars_file_is_stored_sparse() {
    let target = stopped_target("saves-sparse", "uefi", "disk", json!([]));
    let vars = target.state_dir.join("vars.fd");
    let length = 4 * 1024 * 1024usize;
    let mut file = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&vars)
        .unwrap();
    file.set_len(length as u64).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file.write_all(b"head").unwrap();
    file.seek(SeekFrom::End(-4)).unwrap();
    file.write_all(b"tail").unwrap();
    drop(file);

    let report = assert_ok(&save(&target));
    let record = report["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["name"] == "vars.fd")
        .unwrap();
    assert_eq!(record["bytes"], length);
    let copy = target.state_dir.join("saves/t1/vars.fd");
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&vars).unwrap());
    let blocks = fs::metadata(&copy).unwrap().blocks() * 512;
    assert!(
        blocks < length as u64 - 1024 * 1024,
        "the copy is not sparse: {blocks} bytes for {length}"
    );
}

#[test]
fn running_and_absent_targets_are_rejected() {
    let running = Target::new("saves-running");
    let disk = main_disk(&running);
    let launch = running.launch("x86_64", "uefi", true, &disk, "disk", json!([]), None);
    assert_eq!(running.up_new(&launch).code(), 0);
    let out = running.dir.join("running-diff.json");
    assert_eq!(
        assert_error(&save(&running), "running")["error"]["code"],
        "running"
    );
    assert_error(&load(&running, "t1"), "running");
    assert_error(&diff_from(&running, "t1", None, &out), "running");

    let absent = Target::new("saves-absent");
    assert_error(&save(&absent), "not_found");
    assert_error(&load(&absent, "t1"), "not_found");
    assert_error(&diff_from(&absent, "t1", None, &out), "not_found");

    let stopped = normal_target("saves-wrong-instance");
    let wrong = "0".repeat(32);
    let mut args = stopped.args("save", &[]);
    args[5] = wrong;
    assert_error(&stopped.run_os(&args), "not_found");
}

#[test]
fn a_target_without_mutable_files_refuses_save_but_uefi_vars_count() {
    let bios = stopped_target("saves-cdrom-bios", "bios", "cdrom", json!([]));
    assert_error(&save(&bios), "invalid");

    let uefi = stopped_target("saves-cdrom-uefi", "uefi", "cdrom", json!([]));
    let report = assert_ok(&save(&uefi));
    let names: Vec<&str> = report["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["vars.fd"]);
    assert_eq!(
        save_dir_entries(&uefi, "t1"),
        vec!["save.json".to_string(), "vars.fd".to_string()]
    );
    let out = uefi.dir.join("vars-only-diff.json");
    let diff = assert_ok(&diff_from(&uefi, "t1", None, &out));
    assert_eq!(diff["compared"], 0);
    let report: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(report["disks"], json!([]));
    assert_eq!(report["firmware_vars"], "same");
    assert_eq!(report["skipped"], json!([]));
}

#[test]
fn no_space_leaves_the_current_files_and_no_half_built_directories() {
    let mut target = normal_target("saves-space");
    assert_ok(&save(&target));
    let before = file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
    target.set_env(
        "SYSEMBLE_TARGET_SPACE_RESERVE_BYTES",
        "18446744073709551615",
    );
    let report = assert_error(&save(&target), "no_space");
    let message = report["error"]["message"].as_str().unwrap();
    let numbers = message
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    assert!(
        numbers.len() >= 2,
        "no_space message has no two numbers: {message}"
    );
    assert_error(&load(&target, "t1"), "no_space");
    assert_eq!(
        before,
        file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"])
    );
    let new_entries = fs::read_dir(target.state_dir.join("saves"))
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".new-"))
        .count();
    assert_eq!(new_entries, 0);
    assert!(!target.state_dir.join("restore.tmp").exists());
}

#[test]
fn load_restores_one_point_and_keeps_the_others_and_the_boot_number() {
    let target = normal_target("saves-load");
    assert_ok(&save(&target));
    assert_ok(&save(&target));
    let boot = target.last_state()["boot"].clone();
    for name in ["overlay.qcow2", "disk-1.qcow2", "vars.fd"] {
        fs::write(target.state_dir.join(name), b"changed after the saves").unwrap();
    }
    assert_error(&load(&target, "t9"), "not_found");
    assert_ok(&load(&target, "t1"));
    assert_files_equal(&target, "t1", &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
    assert!(target.state_dir.join("saves/t2").is_dir());
    assert_eq!(target.last_state()["boot"], boot);
    assert!(!target.state_dir.join("restore.json").exists());
    assert!(!target.state_dir.join("restore.tmp").exists());
}

#[test]
fn a_tampered_save_point_is_a_mismatch_and_changes_nothing() {
    for mode in ["file", "missing-entry", "instance"] {
        let target = normal_target(&format!("saves-tamper-{mode}"));
        assert_ok(&save(&target));
        let before = file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
        match mode {
            "file" => {
                let path = target.state_dir.join("saves/t1/vars.fd");
                let mut bytes = fs::read(&path).unwrap();
                bytes[0] ^= 0x40;
                fs::write(&path, bytes).unwrap();
            }
            "missing-entry" => {
                let path = target.state_dir.join("saves/t1/save.json");
                let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                value["files"].as_array_mut().unwrap().pop();
                fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
            }
            "instance" => {
                let path = target.state_dir.join("saves/t1/save.json");
                let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                value["instance"] = json!("someone-else");
                fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
            }
            _ => unreachable!(),
        }
        let report = assert_error(&load(&target, "t1"), "mismatch");
        if mode == "file" {
            assert!(report["error"]["message"]
                .as_str()
                .unwrap()
                .contains("vars.fd"));
        }
        assert_eq!(
            before,
            file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"])
        );
        assert!(!target.state_dir.join("restore.json").exists());
        assert!(!target.state_dir.join("restore.tmp").exists());
    }
}

#[test]
fn an_overlay_that_would_not_restart_is_a_mismatch() {
    let target = normal_target("saves-bad-backing");
    assert_ok(&save(&target));
    let overlay = target.state_dir.join("saves/t1/overlay.qcow2");
    let bad = b"fake-bad-backing\n";
    fs::write(&overlay, bad).unwrap();
    let path = target.state_dir.join("saves/t1/save.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for file in value["files"].as_array_mut().unwrap() {
        if file["name"] == "overlay.qcow2" {
            file["bytes"] = json!(bad.len());
            file["sha256"] = json!(sha_hex(bad));
        }
    }
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let before = file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
    let report = assert_error(&load(&target, "t1"), "mismatch");
    assert!(report["error"]["message"]
        .as_str()
        .unwrap()
        .contains("overlay"));
    assert_eq!(
        before,
        file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"])
    );
    let out = target.dir.join("bad-backing-diff.json");
    assert_error(&diff_from(&target, "t1", None, &out), "mismatch");
    assert_eq!(
        before,
        file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"])
    );
    assert!(!target.state_dir.join("diff.tmp").exists());
}

fn set_stop(target: &mut Target, step: &str) {
    target
        .env
        .retain(|(key, _)| key != "SYSEMBLE_TARGET_STOP_AFTER");
    target.set_env("SYSEMBLE_TARGET_STOP_AFTER", step);
}

fn clear_stop(target: &mut Target) {
    target
        .env
        .retain(|(key, _)| key != "SYSEMBLE_TARGET_STOP_AFTER");
}

fn no_new_dirs(target: &Target) -> bool {
    fs::read_dir(target.state_dir.join("saves"))
        .map(|entries| {
            entries
                .flatten()
                .all(|entry| !entry.file_name().to_string_lossy().starts_with(".new-"))
        })
        .unwrap_or(true)
}

fn prepare_interrupted_load(label: &str, step: &str) -> Target {
    let mut target = normal_target(label);
    assert_ok(&save(&target));
    assert_ok(&save(&target));
    for name in ["overlay.qcow2", "disk-1.qcow2", "vars.fd"] {
        fs::write(target.state_dir.join(name), b"current contents").unwrap();
    }
    set_stop(&mut target, step);
    assert_eq!(load(&target, "t1").code(), 99);
    clear_stop(&mut target);
    assert!(target.state_dir.join("restore.json").is_file());
    target
}

#[test]
fn the_seven_stop_points_are_safe_and_the_next_command_finishes_the_work() {
    // save-copied-1 and save-json: the half-built .new directory is not a save
    // point, and the next save removes it.
    for step in ["save-copied-1", "save-json"] {
        let mut target = normal_target(&format!("saves-stop-{step}"));
        set_stop(&mut target, step);
        assert_eq!(save(&target).code(), 99);
        assert!(!no_new_dirs(&target), "no .new directory after {step}");
        clear_stop(&mut target);
        let report = assert_ok(&save(&target));
        assert_eq!(report["id"], "t1");
        assert!(no_new_dirs(&target));
        assert_eq!(status_saves(&target), vec!["t1"]);
    }

    // load-copied: the disks have not started to change; the next save removes
    // restore.tmp and does not see a marker.
    let mut target = normal_target("saves-stop-load-copied");
    assert_ok(&save(&target));
    let before = file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
    set_stop(&mut target, "load-copied");
    assert_eq!(load(&target, "t1").code(), 99);
    assert!(!target.state_dir.join("restore.json").exists());
    assert!(target.state_dir.join("restore.tmp").is_dir());
    clear_stop(&mut target);
    let report = assert_ok(&save(&target));
    assert_eq!(report["id"], "t2");
    assert_eq!(
        before,
        file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"])
    );
    assert!(!target.state_dir.join("restore.tmp").exists());

    // load-marker and a following save.
    let target = prepare_interrupted_load("saves-stop-marker-save", "load-marker");
    assert_ok(&save(&target));
    assert_files_equal(&target, "t1", &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
    assert!(!target.state_dir.join("restore.json").exists());
    assert!(!target.state_dir.join("restore.tmp").exists());

    // load-marker and a following load of another point.
    let target = prepare_interrupted_load("saves-stop-marker-load", "load-marker");
    assert_ok(&load(&target, "t2"));
    assert_files_equal(&target, "t2", &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
    assert!(!target.state_dir.join("restore.json").exists());

    // load-rename-1 and a following diff (which has no block device here).
    let target = prepare_interrupted_load("saves-stop-rename-diff", "load-rename-1");
    let out = target.dir.join("stop-diff.json");
    let run = diff_from(&target, "t1", None, &out);
    assert_ne!(run.code(), 0);
    assert_files_equal(&target, "t1", &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
    assert!(!target.state_dir.join("restore.json").exists());
    assert!(!target.state_dir.join("restore.tmp").exists());

    // load-rename-1 and a following resume.
    let target = prepare_interrupted_load("saves-stop-rename-resume", "load-rename-1");
    assert_eq!(target.up_resume().code(), 0);
    assert_files_equal(&target, "t1", &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
    assert!(!target.state_dir.join("restore.json").exists());
    let _ = target.down(true, None);

    // load-renamed and a following down --keep.
    let target = prepare_interrupted_load("saves-stop-renamed-down", "load-renamed");
    assert_eq!(target.down(true, None).code(), 0);
    assert_files_equal(&target, "t1", &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
    assert!(!target.state_dir.join("restore.json").exists());

    // no --keep down and a new up accept an interrupted restore and delete it.
    let target = prepare_interrupted_load("saves-stop-rename-down", "load-rename-1");
    assert_eq!(target.down(false, None).code(), 0);
    assert!(!target.state_dir.exists());

    let target = prepare_interrupted_load("saves-stop-rename-up", "load-rename-1");
    let disk = main_disk(&target);
    let launch = target.launch(
        "x86_64",
        "uefi",
        true,
        &disk,
        "disk",
        json!([{"blank_gb": 1}]),
        None,
    );
    assert_eq!(target.up_new(&launch).code(), 0);
    assert!(target.state_dir.is_dir());
    assert!(!target.state_dir.join("restore.json").exists());

    // A malformed marker is internal for save but does not block deletion or a
    // replacement.
    let target = normal_target("saves-stop-bad-marker");
    fs::write(target.state_dir.join("restore.json"), b"not json").unwrap();
    assert_error(&save(&target), "internal");
    assert_eq!(target.down(false, None).code(), 0);
    assert!(!target.state_dir.exists());

    let target = normal_target("saves-stop-bad-marker-up");
    fs::write(target.state_dir.join("restore.json"), b"not json").unwrap();
    let disk = main_disk(&target);
    let launch = target.launch(
        "x86_64",
        "uefi",
        true,
        &disk,
        "disk",
        json!([{"blank_gb": 1}]),
        None,
    );
    assert_eq!(target.up_new(&launch).code(), 0);
    assert!(target.state_dir.is_dir());
}

/// After the marker is written, `restore.tmp` holds the only copy of what has
/// not been put in place yet. A step that fails from then on (here: one file
/// cannot be renamed into place) must leave the marker and those files where
/// they are, so that a later command can finish the restore.
#[test]
fn a_failure_after_the_marker_keeps_what_is_not_in_place_yet() {
    let names = ["overlay.qcow2", "disk-1.qcow2", "vars.fd"];
    let target = normal_target("saves-fail-after-marker");
    assert_ok(&save(&target));
    for name in names {
        fs::write(target.state_dir.join(name), b"current contents").unwrap();
    }
    // Something in the way of the second file: a file cannot be renamed onto
    // a directory that is not empty, whoever runs this.
    let blocked = target.state_dir.join("disk-1.qcow2");
    fs::remove_file(&blocked).unwrap();
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("in-the-way"), b"x").unwrap();

    let reply = assert_error(&load(&target, "t1"), "internal");
    let message = reply["error"]["message"].as_str().unwrap();
    assert!(message.contains("disk-1.qcow2"), "message: {message}");
    let restore = target.state_dir.join("restore.tmp");
    assert!(target.state_dir.join("restore.json").is_file());
    assert!(
        !restore.join("overlay.qcow2").exists(),
        "the first file was put in place before the failure"
    );
    for name in ["disk-1.qcow2", "vars.fd"] {
        assert!(
            restore.join(name).is_file(),
            "{name} is the only copy of what is still to be put in place"
        );
    }

    // While the obstacle is there the next command cannot finish either, and
    // it does not throw anything away.
    assert_error(&save(&target), "internal");
    assert!(target.state_dir.join("restore.json").is_file());
    for name in ["disk-1.qcow2", "vars.fd"] {
        assert!(
            restore.join(name).is_file(),
            "{name} after a second failure"
        );
    }
    assert_eq!(status_saves(&target), vec!["t1"]);

    // Once it is gone, the next command finishes the restore before its own work.
    fs::remove_file(blocked.join("in-the-way")).unwrap();
    fs::remove_dir(&blocked).unwrap();
    let second = assert_ok(&save(&target));
    assert_eq!(second["id"], "t2");
    assert!(!target.state_dir.join("restore.json").exists());
    assert!(!restore.exists());
    assert_files_equal(&target, "t1", &names);
    assert_files_equal(&target, "t2", &names);
}

#[test]
fn a_broken_restore_marker_stops_save_before_doing_work() {
    // missing both the temporary copy and the file in place
    let target = prepare_interrupted_load("saves-broken-missing", "load-marker");
    let overlay = target.state_dir.join("restore.tmp/overlay.qcow2");
    fs::remove_file(&overlay).unwrap();
    fs::remove_file(target.state_dir.join("overlay.qcow2")).unwrap();
    assert_error(&save(&target), "internal");
    assert!(target.state_dir.join("restore.json").is_file());
    assert!(!target.state_dir.join("saves/t3").exists());

    // in place, but not the length the marker recorded
    let target = prepare_interrupted_load("saves-broken-length", "load-marker");
    fs::remove_file(target.state_dir.join("restore.tmp/overlay.qcow2")).unwrap();
    OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(target.state_dir.join("overlay.qcow2"))
        .unwrap();
    assert_error(&save(&target), "internal");
    assert!(target.state_dir.join("restore.json").is_file());
    assert!(!target.state_dir.join("saves/t3").exists());

    // in place with the right length, but not the recorded content
    let target = prepare_interrupted_load("saves-broken-content", "load-marker");
    fs::remove_file(target.state_dir.join("restore.tmp/overlay.qcow2")).unwrap();
    let expected = fs::metadata(target.state_dir.join("saves/t1/overlay.qcow2"))
        .unwrap()
        .len() as usize;
    fs::write(target.state_dir.join("overlay.qcow2"), vec![b'x'; expected]).unwrap();
    assert_error(&save(&target), "internal");
    assert!(target.state_dir.join("restore.json").is_file());
    assert!(!target.state_dir.join("saves/t3").exists());
}

#[test]
fn two_saves_at_once_either_serialize_or_leave_one_busy() {
    let target = normal_target("saves-concurrent");
    let args = target.args("save", &[]);
    let spawn = || {
        let mut command = Command::new(bin());
        command
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in &target.env {
            command.env(key, value);
        }
        command.spawn().unwrap()
    };
    let first = spawn();
    let second = spawn();
    let first = first.wait_with_output().unwrap();
    let second = second.wait_with_output().unwrap();
    let mut ids = Vec::new();
    let mut busy = false;
    for output in [first, second] {
        let run = Run {
            status: output.status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        };
        match run.code() {
            0 => ids.push(json_run(&run)["id"].as_str().unwrap().to_string()),
            26 => busy = true,
            code => panic!("unexpected save exit {code}: {} {}", run.stdout, run.stderr),
        }
    }
    assert!(!ids.is_empty(), "neither concurrent save succeeded");
    assert_eq!(
        ids.len(),
        ids.iter().collect::<std::collections::HashSet<_>>().len()
    );
    if !busy {
        assert_eq!(ids.len(), 2);
    }
    let listed = status_saves(&target);
    for id in &ids {
        assert!(listed.contains(id), "status {listed:?} misses {id}");
    }
}

#[test]
fn diff_arguments_are_rejected_before_touching_disks() {
    let target = normal_target("saves-diff-args");
    let out = target.dir.join("diff-args.json");
    assert_error(&diff_from(&target, "t1", Some("t1"), &out), "usage");
    let no_out = target.run_os(&target.args("diff", &["--from", "t1"]));
    assert_error(&no_out, "usage");
    assert_error(&diff_from(&target, "t9", None, &out), "not_found");
}

#[test]
fn files_only_keeps_semantic_changes_in_the_file_section() {
    let old = support::TempDir::new("files-only-old");
    let new = support::TempDir::new("files-only-new");
    old.write("etc/os-release", b"NAME=old\n");
    new.write("etc/os-release", b"NAME=files-only-new\n");
    let status_old =
        "Package: base-files\nStatus: install ok installed\nVersion: 1\nArchitecture: amd64\n";
    let status_new =
        "Package: base-files\nStatus: install ok installed\nVersion: 200\nArchitecture: amd64\n";
    old.write("var/lib/dpkg/status", status_old.as_bytes());
    new.write("var/lib/dpkg/status", status_new.as_bytes());

    let plain = diff(old.path(), new.path(), &["--json"]);
    assert_eq!(plain.code(), 0, "{}", plain.stderr);
    let plain: Value = serde_json::from_str(&plain.stdout).unwrap();
    assert_eq!(plain["packages"]["manager"], "dpkg");
    let files_only = diff(old.path(), new.path(), &["--json", "--files-only"]);
    assert_eq!(files_only.code(), 0, "{}", files_only.stderr);
    let value: Value = serde_json::from_str(&files_only.stdout).unwrap();
    assert!(value["packages"]["manager"].is_null());
    assert_eq!(value["packages"]["status"], "skipped");
    assert!(value["services"]["manager"].is_null());
    assert_eq!(value["services"]["status"], "skipped");
    assert_eq!(value["accounts"]["status"], "skipped");
    let skipped_lines = skipped(&value);
    assert!(!skipped_lines
        .iter()
        .any(|line| line.starts_with("packages:")));
    assert!(!skipped_lines
        .iter()
        .any(|line| line.starts_with("services:")));
    assert!(!skipped_lines
        .iter()
        .any(|line| line.starts_with("accounts:")));
    let files: Vec<String> = ["added", "removed", "modified"]
        .iter()
        .flat_map(|list| paths(&value, "files", list))
        .collect();
    assert!(
        files.iter().any(|path| path == "/etc/os-release"),
        "{files:?}"
    );
    assert!(
        files.iter().any(|path| path == "/var/lib/dpkg/status"),
        "{files:?}"
    );
    assert_eq!(value["stats"]["files_folded"], 0);
}

#[test]
fn restoration_checks_every_digest_before_renaming_anything() {
    // A bad copy in restore.tmp: nothing in place may move, and the next save
    // must stop before creating a save point.
    let target = prepare_interrupted_load("saves-broken-tmp", "load-marker");
    let before = file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"]);
    let temporary = target.state_dir.join("restore.tmp/overlay.qcow2");
    let mut bytes = fs::read(&temporary).unwrap();
    bytes[0] ^= 0x20;
    fs::write(&temporary, bytes).unwrap();
    let report = assert_error(&save(&target), "internal");
    assert!(report["error"]["message"]
        .as_str()
        .unwrap()
        .contains("overlay.qcow2"));
    assert_eq!(
        before,
        file_hashes(&target, &["overlay.qcow2", "disk-1.qcow2", "vars.fd"])
    );
    assert!(target.state_dir.join("restore.json").is_file());
    assert!(temporary.is_file());
    assert_eq!(target.down(false, None).code(), 0);
    assert!(!target.state_dir.exists());

    // The first file was already renamed when the load stopped.  Changing it
    // by one byte must stop the next save without touching the other files.
    let target = prepare_interrupted_load("saves-broken-renamed", "load-rename-1");
    let disk_before = file_hashes(&target, &["disk-1.qcow2", "vars.fd"]);
    assert!(target.state_dir.join("restore.tmp/disk-1.qcow2").is_file());
    assert!(target.state_dir.join("restore.tmp/vars.fd").is_file());
    let renamed = target.state_dir.join("overlay.qcow2");
    let mut bytes = fs::read(&renamed).unwrap();
    bytes[0] ^= 0x20;
    fs::write(&renamed, bytes).unwrap();
    assert_error(&save(&target), "internal");
    assert_eq!(
        disk_before,
        file_hashes(&target, &["disk-1.qcow2", "vars.fd"])
    );
    assert!(target.state_dir.join("restore.tmp/disk-1.qcow2").is_file());
    assert!(target.state_dir.join("restore.tmp/vars.fd").is_file());
    assert!(target.state_dir.join("restore.json").is_file());
    assert_eq!(target.down(false, None).code(), 0);
    assert!(!target.state_dir.exists());

    // A bad last copy proves the tool checks all of them before the first
    // rename: the two files before it must still be in restore.tmp.
    let target = prepare_interrupted_load("saves-broken-last", "load-rename-1");
    let disk_before = file_hashes(&target, &["disk-1.qcow2", "vars.fd"]);
    let last = target.state_dir.join("restore.tmp/vars.fd");
    let mut bytes = fs::read(&last).unwrap();
    bytes[0] ^= 0x20;
    fs::write(&last, bytes).unwrap();
    assert_error(&save(&target), "internal");
    assert_eq!(
        disk_before,
        file_hashes(&target, &["disk-1.qcow2", "vars.fd"])
    );
    assert!(target.state_dir.join("restore.tmp/disk-1.qcow2").is_file());
    assert!(target.state_dir.join("restore.tmp/vars.fd").is_file());
}

#[test]
fn test_hooks_are_announced_on_stderr_without_their_values() {
    let mut target = Target::new("saves-hook-announcement");
    let clean = target.status();
    assert_eq!(clean.code(), 0, "status failed: {}", clean.stderr);
    assert!(
        !clean.stderr.contains("test hook active"),
        "a clean status announced a hook: {}",
        clean.stderr
    );

    target.set_env("SYSEMBLE_TARGET_STOP_AFTER", "hook-value-stop");
    let stop = target.status();
    assert_eq!(stop.code(), 0);
    assert_eq!(
        stop.stdout, clean.stdout,
        "the hook changed standard output"
    );
    assert!(
        stop.stderr
            .contains("test hook active: SYSEMBLE_TARGET_STOP_AFTER"),
        "missing hook line: {}",
        stop.stderr
    );
    assert!(!stop.stderr.contains("hook-value-stop"));

    target
        .env
        .retain(|(key, _)| key != "SYSEMBLE_TARGET_STOP_AFTER");
    target.set_env("SYSEMBLE_TARGET_SPACE_RESERVE_BYTES", "987654321");
    let space = target.status();
    assert_eq!(space.code(), 0);
    assert_eq!(space.stdout, clean.stdout);
    assert!(
        space
            .stderr
            .contains("test hook active: SYSEMBLE_TARGET_SPACE_RESERVE_BYTES"),
        "missing hook line: {}",
        space.stderr
    );
    assert!(!space.stderr.contains("987654321"));

    target.set_env("SYSEMBLE_TARGET_STOP_AFTER", "another-value");
    let both = target.status();
    assert_eq!(both.code(), 0);
    assert_eq!(both.stdout, clean.stdout);
    assert!(both.stderr.contains("SYSEMBLE_TARGET_STOP_AFTER"));
    assert!(both.stderr.contains("SYSEMBLE_TARGET_SPACE_RESERVE_BYTES"));
    assert!(!both.stderr.contains("another-value"));
    assert_eq!(
        both.stderr
            .lines()
            .filter(|line| line.contains("test hook active"))
            .count(),
        1
    );
}
