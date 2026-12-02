//! File-level classification (acceptance rows 1 and 2).

mod support;

use std::os::unix::fs::PermissionsExt;

use support::*;

fn modified<'a>(json: &'a serde_json::Value, path: &str) -> &'a serde_json::Value {
    json["files"]["modified"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["path"] == path)
        .unwrap_or_else(|| panic!("no modified entry for {path} in {json}"))
}

#[test]
fn added_removed_and_content_changes_are_classified() {
    let old = TempDir::new("files-old");
    let new = TempDir::new("files-new");
    let common_old = old.write("etc/common.txt", b"same\n");
    let common_new = new.write("etc/common.txt", b"same\n");
    // Same size, mtime and contents; only ctime differs between the two trees,
    // which must not be reported as a change on its own.
    set_mtime(&common_old, "202001010000");
    set_mtime(&common_new, "202001010000");
    old.write("etc/gone.txt", b"bye\n");
    old.write("etc/change.txt", b"aaa\n");
    new.write("etc/change.txt", b"bbbb\n");
    new.write("etc/new.txt", b"hi\n");

    let json = diff_json(old.path(), new.path());
    assert_eq!(paths(&json, "files", "added"), vec!["/etc/new.txt"]);
    assert_eq!(paths(&json, "files", "removed"), vec!["/etc/gone.txt"]);
    let change = modified(&json, "/etc/change.txt");
    assert_eq!(change["content_changed"], true);
    assert!(change["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason == "content"));
    assert!(change["sha256_old"].is_string());
    assert_ne!(change["sha256_old"], change["sha256_new"]);
    assert!(json["stats"]["digests_computed"].as_u64().unwrap() > 0);
    // The unchanged file is not reported.
    let all: Vec<String> = ["added", "removed", "modified"]
        .iter()
        .flat_map(|list| paths(&json, "files", list))
        .collect();
    assert!(!all.contains(&"/etc/common.txt".to_string()));
}

#[test]
fn mode_change_is_metadata_only() {
    let old = TempDir::new("mode-old");
    let new = TempDir::new("mode-new");
    let old_file = old.write("etc/hostname", b"host\n");
    let new_file = new.write("etc/hostname", b"host\n");
    // Same mtime on both sides; only the permission bits differ.
    set_mtime(&old_file, "202001010000");
    set_mtime(&new_file, "202001010000");
    std::fs::set_permissions(&new_file, std::fs::Permissions::from_mode(0o600)).unwrap();

    let json = diff_json(old.path(), new.path());
    let change = modified(&json, "/etc/hostname");
    let reasons: Vec<&str> = change["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reason| reason.as_str().unwrap())
        .collect();
    assert_eq!(reasons, vec!["mode"], "entry: {change}");
    assert_eq!(change["content_changed"], false);
    assert_eq!(change["before"]["mode"], "0644");
    assert_eq!(change["after"]["mode"], "0600");
}

#[test]
fn symlink_target_change_is_reported() {
    let old = TempDir::new("symlink-old");
    let new = TempDir::new("symlink-new");
    for tree in [&old, &new] {
        tree.write("a/one", b"one");
        tree.write("a/two", b"two");
    }
    old.symlink("one", "a/link");
    new.symlink("two", "a/link");

    let json = diff_json(old.path(), new.path());
    let change = modified(&json, "/a/link");
    assert_eq!(change["kind"], "symlink");
    assert!(change["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason == "symlink_target"));
    assert_eq!(change["before"]["symlink_target"], "one");
    assert_eq!(change["after"]["symlink_target"], "two");
}

#[test]
fn type_change_is_reported() {
    let old = TempDir::new("type-old");
    let new = TempDir::new("type-new");
    old.write("thing", b"regular file\n");
    new.write("target", b"target\n");
    new.symlink("target", "thing");

    let json = diff_json(old.path(), new.path());
    let change = modified(&json, "/thing");
    let reasons: Vec<&str> = change["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reason| reason.as_str().unwrap())
        .collect();
    assert!(reasons.contains(&"type"), "reasons: {reasons:?}");
    assert_eq!(change["before"]["kind"], "file");
    assert_eq!(change["after"]["kind"], "symlink");
    assert_eq!(json["stats"]["unchanged_entries"], 0);
}

#[test]
fn hidden_content_change_is_found_through_ctime() {
    let old = TempDir::new("ctime-old");
    let new = TempDir::new("ctime-new");
    let old_file = old.write("hidden.txt", b"AAAA\n");
    let new_file = new.write("hidden.txt", b"AAAA\n");
    set_mtime(&old_file, "202001010000");
    set_mtime(&new_file, "202001010000");
    let before = std::fs::metadata(&new_file).unwrap();
    // Rewrite the same number of bytes and put mtime back: only ctime moves.
    // Wait for the filesystem's coarse timestamp clock to advance so the
    // rewrite gets a later ctime than the original write (ext4 timestamps can
    // have a whole-tick granularity; two writes in one tick would be
    // indistinguishable without --full).
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&new_file, b"BBBB\n").unwrap();
    set_mtime(&new_file, "202001010000");
    let after = std::fs::metadata(&new_file).unwrap();
    assert_eq!(before.len(), after.len());
    assert_eq!(
        before.modified().unwrap(),
        std::fs::metadata(&new_file).unwrap().modified().unwrap()
    );

    let json = diff_json(old.path(), new.path());
    let change = modified(&json, "/hidden.txt");
    assert_eq!(change["content_changed"], true);
    assert_eq!(change["trigger"], "ctime");
    assert_eq!(change["before"]["size"], change["after"]["size"]);
    assert_eq!(change["before"]["mtime"], change["after"]["mtime"]);
    assert_ne!(change["sha256_old"], change["sha256_new"]);
}

#[test]
fn ownership_change_is_classified() {
    let old = TempDir::new("owner-old");
    let new = TempDir::new("owner-new");
    let old_file = old.write("etc/owned", b"same\n");
    let new_file = new.write("etc/owned", b"same\n");
    set_mtime(&old_file, "202001010000");
    set_mtime(&new_file, "202001010000");
    if std::os::unix::fs::chown(&new_file, Some(12345), Some(23456)).is_err() {
        eprintln!("skipping ownership test: chown needs root (covered by the privileged script)");
        return;
    }
    let json = diff_json(old.path(), new.path());
    let change = modified(&json, "/etc/owned");
    let reasons: Vec<&str> = change["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reason| reason.as_str().unwrap())
        .collect();
    assert!(reasons.contains(&"uid"), "reasons: {reasons:?}");
    assert!(reasons.contains(&"gid"), "reasons: {reasons:?}");
    assert_eq!(change["before"]["uid"], 0);
    assert_eq!(change["after"]["uid"], 12345);
}

#[test]
fn hardlinks_are_reported() {
    let old = TempDir::new("hardlink-old");
    let new = TempDir::new("hardlink-new");
    for tree in [&old, &new] {
        tree.write("a", b"hello\n");
        std::fs::hard_link(tree.join("a"), tree.join("b")).unwrap();
    }
    // Same length, different contents: both names must report the change and
    // each must name the other as a hardlink sibling.
    std::fs::write(new.join("a"), b"HELLO, LONGER\n").unwrap();

    let json = diff_json(old.path(), new.path());
    for path in ["/a", "/b"] {
        let change = modified(&json, path);
        assert_eq!(change["content_changed"], true, "{path}: {change}");
        let siblings: Vec<&str> = change["hardlinks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect();
        assert_eq!(siblings, vec![if path == "/a" { "/b" } else { "/a" }]);
    }
}

#[test]
fn nothing_changed_is_empty() {
    let tree = TempDir::new("nothing");
    tree.write("etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    tree.write("usr/bin/tool", b"#!/bin/sh\n");
    let run = diff(tree.path(), tree.path(), &["--json"]);
    assert_eq!(run.code(), 0, "{}", run.stderr);
    let json: serde_json::Value = serde_json::from_str(&run.stdout).unwrap();
    for list in ["added", "removed", "modified"] {
        assert_eq!(paths(&json, "files", list).len(), 0, "{list} is not empty");
    }
    assert_eq!(json["packages"]["installed"].as_array().unwrap().len(), 0);
    assert_eq!(json["services"]["enabled"].as_array().unwrap().len(), 0);
    assert!(json["accounts"]["users_added"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(json["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason.as_str().unwrap().contains("package database")));
}

#[test]
fn same_input_twice_is_byte_identical() {
    let old = TempDir::new("determinism-old");
    let new = TempDir::new("determinism-new");
    for index in 0..20 {
        old.write(&format!("etc/conf-{index}.conf"), b"old\n");
        new.write(&format!("etc/conf-{index}.conf"), b"new\n");
    }
    new.write("etc/added", b"x\n");
    old.write("var/log/syslog", b"quiet\n");
    new.write("var/log/syslog", b"noisy\n");

    let first = diff(old.path(), new.path(), &["--json"]);
    let second = diff(old.path(), new.path(), &["--json"]);
    assert_eq!(first.code(), 0);
    assert_eq!(second.code(), 0);
    assert_eq!(normalized_json(&first), normalized_json(&second));

    let first_text = diff(old.path(), new.path(), &[]);
    let second_text = diff(old.path(), new.path(), &[]);
    assert_eq!(normalized_text(&first_text), normalized_text(&second_text));
}

#[test]
fn empty_side_is_handled() {
    let empty = TempDir::new("empty-side");
    let full = TempDir::new("full-side");
    full.write("etc/one", b"1\n");
    full.write("etc/two", b"2\n");

    let json = diff_json(empty.path(), full.path());
    let added = paths(&json, "files", "added");
    assert!(added.contains(&"/etc/one".to_string()));
    assert!(added.contains(&"/etc/two".to_string()));

    let reverse = diff_json(full.path(), empty.path());
    let removed = paths(&reverse, "files", "removed");
    assert!(removed.contains(&"/etc/one".to_string()));
}
