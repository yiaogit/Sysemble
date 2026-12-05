//! `sysemble-guest target probe`, exercised through the real binary.
#![cfg(target_os = "linux")]

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::Value;
use support::target::Target;
use support::{Run, TempDir};

fn probe(work_root: &Path, files: &[&str]) -> Run {
    let runner = Target::new("probe");
    let mut args = vec![
        "target".to_string(),
        "probe".to_string(),
        "--work-root".to_string(),
        work_root.to_string_lossy().into_owned(),
    ];
    for file in files {
        args.push("--file".to_string());
        args.push((*file).to_string());
    }
    runner.run_os(&args)
}

fn answer(work_root: &Path, files: &[&str]) -> Value {
    let run = probe(work_root, files);
    assert_eq!(
        run.code(),
        0,
        "probe failed: stdout={} stderr={}",
        run.stdout,
        run.stderr
    );
    assert_eq!(run.stdout.lines().count(), 1, "stdout: {}", run.stdout);
    serde_json::from_str(&run.stdout).unwrap_or_else(|error| {
        panic!("invalid JSON ({error}): {}", run.stdout);
    })
}

fn usage(work_root: &Path, files: &[&str]) -> Value {
    let run = probe(work_root, files);
    assert_eq!(run.code(), 2, "stdout={} stderr={}", run.stdout, run.stderr);
    assert_eq!(run.stdout.lines().count(), 1, "stdout: {}", run.stdout);
    let value: Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(value["error"]["code"], "usage");
    value
}

fn entry(value: &Value, index: usize) -> &Value {
    &value["files"][index]
}

fn assert_other(value: &Value, index: usize, path: &str) {
    let item = entry(value, index);
    assert_eq!(item["path"], path);
    assert_eq!(item["kind"], "other", "{item}");
    assert!(item.get("bytes").is_none(), "{item}");
    assert!(item.get("readable").is_none(), "{item}");
}

#[test]
fn regular_files_report_bytes_and_readability() {
    let root = TempDir::new("probe-file");
    root.write("out/disk.img", b"abcdefghij");
    let value = answer(root.path(), &["out/disk.img"]);
    let item = entry(&value, 0);
    assert_eq!(item["path"], "out/disk.img");
    assert_eq!(item["kind"], "file");
    assert_eq!(item["bytes"], 10);
    assert_eq!(item["readable"], true);
}

#[test]
fn directories_are_directories() {
    let root = TempDir::new("probe-dir");
    root.mkdir("out/nested");
    let value = answer(root.path(), &["out", "out/nested"]);
    assert_eq!(entry(&value, 0)["kind"], "dir");
    assert_eq!(entry(&value, 1)["kind"], "dir");
    assert!(entry(&value, 0).get("bytes").is_none());
    assert!(entry(&value, 1).get("readable").is_none());
}

#[test]
fn missing_files_and_missing_parents_are_missing() {
    let root = TempDir::new("probe-missing");
    root.write("present", b"x");
    let value = answer(root.path(), &["absent", "absent/child"]);
    assert_eq!(entry(&value, 0)["kind"], "missing");
    assert_eq!(entry(&value, 1)["kind"], "missing");
}

#[test]
fn symlinks_inside_the_root_are_followed() {
    let root = TempDir::new("probe-link-inside");
    root.write("real/file", b"twelve bytes");
    root.symlink("real/file", "link");
    let value = answer(root.path(), &["link"]);
    assert_eq!(entry(&value, 0)["kind"], "file");
    assert_eq!(entry(&value, 0)["bytes"], 12);
    assert_eq!(entry(&value, 0)["readable"], true);
}

#[test]
fn symlinks_outside_the_root_are_other() {
    let root = TempDir::new("probe-link-outside");
    let outside = TempDir::new("probe-outside");
    outside.write("file", b"outside");
    outside.mkdir("dir");
    outside.write("dir/child", b"child");
    root.symlink(outside.path().join("file").to_str().unwrap(), "file-link");
    root.symlink(outside.path().to_str().unwrap(), "dir-link");
    let value = answer(root.path(), &["file-link", "dir-link/child"]);
    assert_other(&value, 0, "file-link");
    assert_other(&value, 1, "dir-link/child");
}

#[test]
fn dangling_and_looping_symlinks_are_other() {
    let root = TempDir::new("probe-link-bad");
    root.symlink("not/there", "dangling");
    root.symlink("loop-b", "loop-a");
    root.symlink("loop-a", "loop-b");
    let value = answer(root.path(), &["dangling", "loop-a"]);
    assert_other(&value, 0, "dangling");
    assert_other(&value, 1, "loop-a");
}

#[test]
fn a_file_in_the_middle_of_the_path_is_other() {
    let root = TempDir::new("probe-mid-file");
    root.write("a.txt", b"file");
    let value = answer(root.path(), &["a.txt/b"]);
    assert_other(&value, 0, "a.txt/b");
}

#[test]
fn a_symlinked_work_root_is_canonicalised() {
    let base = TempDir::new("probe-root-link");
    let real = base.mkdir("real");
    fs::write(real.join("file"), b"inside").unwrap();
    let link = base.path().join("root-link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let value = answer(&link, &["file"]);
    assert_eq!(entry(&value, 0)["kind"], "file");
    assert_eq!(entry(&value, 0)["bytes"], 6);
}

#[test]
fn a_sibling_with_the_same_string_prefix_is_outside() {
    let base = TempDir::new("probe-prefix");
    let work = base.mkdir("work");
    let other = base.mkdir("work2");
    fs::write(other.join("x"), b"not under work").unwrap();
    std::os::unix::fs::symlink(other.join("x"), work.join("link")).unwrap();
    let value = answer(&work, &["link"]);
    assert_other(&value, 0, "link");
}

#[test]
fn an_unreadable_file_is_a_file_but_not_readable() {
    let root = TempDir::new("probe-unreadable");
    let path = root.write("secret", b"cannot read");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let value = answer(root.path(), &["secret"]);
    assert_eq!(entry(&value, 0)["kind"], "file");
    assert_eq!(entry(&value, 0)["bytes"], 11);
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipping the readable=false assertion: running as root");
    } else {
        assert_eq!(entry(&value, 0)["readable"], false);
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn duplicates_keep_order_and_sixty_four_is_the_limit() {
    let root = TempDir::new("probe-order");
    root.write("a", b"a");
    root.write("b", b"b");
    let value = answer(root.path(), &["b", "a", "b"]);
    let paths: Vec<&str> = value["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, vec!["b", "a", "b"]);

    let mut names = Vec::new();
    for index in 0..64 {
        let name = format!("f{index}");
        root.write(&name, b"x");
        names.push(name);
    }
    let borrowed: Vec<&str> = names.iter().map(String::as_str).collect();
    let value = answer(root.path(), &borrowed);
    assert_eq!(value["files"].as_array().unwrap().len(), 64);
    assert_eq!(entry(&value, 0)["path"], "f0");
    assert_eq!(entry(&value, 63)["path"], "f63");

    names.push("f64".to_string());
    let too_many: Vec<&str> = names.iter().map(String::as_str).collect();
    let error = usage(root.path(), &too_many);
    assert!(error["error"]["message"].as_str().unwrap().contains("64"));
}

#[test]
fn every_usage_error_is_one_json_line() {
    let root = TempDir::new("probe-usage");
    root.write("a", b"a");

    let empty = usage(root.path(), &[""]);
    assert!(empty["error"]["message"]
        .as_str()
        .unwrap()
        .contains("file 1"));
    usage(root.path(), &["/absolute"]);
    usage(root.path(), &["a/../b"]);
    usage(root.path(), &["a/./b"]);
    usage(root.path(), &["a//b"]);
    usage(root.path(), &["a/"]);
    let long = "x".repeat(4097);
    usage(root.path(), &[&long]);
    usage(root.path(), &[]);

    let relative = usage(Path::new("relative"), &["a"]);
    assert!(relative["error"]["message"]
        .as_str()
        .unwrap()
        .contains("absolute"));
    let missing = root.path().join("no-such-work-root");
    let absent = usage(&missing, &["a"]);
    assert!(absent["error"]["message"]
        .as_str()
        .unwrap()
        .contains("directory"));
    let as_file = root.write("not-a-directory", b"x");
    let not_a_dir = usage(&as_file, &["a"]);
    assert!(not_a_dir["error"]["message"]
        .as_str()
        .unwrap()
        .contains("directory"));
}

#[test]
fn probing_does_not_change_the_tree() {
    let root = TempDir::new("probe-read-only");
    root.write("a/file", b"contents");
    root.mkdir("a/empty");
    root.symlink("a/file", "a/link");
    let outside = TempDir::new("probe-read-only-outside");
    outside.write("file", b"outside");
    root.symlink(outside.path().to_str().unwrap(), "outside");

    let before = tree(root.path());
    let value = answer(
        root.path(),
        &[
            "a/file",
            "a/empty",
            "a/link",
            "outside/file",
            "absent",
            "a/link/child",
        ],
    );
    assert_eq!(entry(&value, 0)["kind"], "file");
    assert_eq!(entry(&value, 3)["kind"], "other");
    let after = tree(root.path());
    assert_eq!(before, after);
}

fn tree(root: &Path) -> Vec<(String, String, u64)> {
    fn walk(root: &Path, current: &Path, out: &mut Vec<(String, String, u64)>) {
        let mut entries: Vec<_> = fs::read_dir(current)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        entries.sort();
        for path in entries {
            let metadata = fs::symlink_metadata(&path).unwrap();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let kind = if metadata.file_type().is_symlink() {
                "symlink".to_string()
            } else if metadata.is_dir() {
                "dir".to_string()
            } else if metadata.is_file() {
                "file".to_string()
            } else {
                "other".to_string()
            };
            let size = if metadata.is_file() {
                metadata.len()
            } else {
                0
            };
            out.push((relative, kind, size));
            if metadata.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}
