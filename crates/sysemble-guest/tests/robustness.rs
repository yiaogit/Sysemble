//! Robustness cases from acceptance row 9: bytes that are not UTF-8, spaces,
//! newlines, symlink loops, special files, hardlinks, very long paths,
//! unreadable directories and an empty side.

mod support;

use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};

use support::*;

fn all_paths(json: &serde_json::Value) -> Vec<String> {
    ["added", "removed", "modified"]
        .iter()
        .flat_map(|list| paths(json, "files", list))
        .collect()
}

fn entry_with_path<'a>(json: &'a serde_json::Value, path: &str) -> &'a serde_json::Value {
    let lists = ["added", "removed", "modified"];
    for list in lists {
        for entry in json["files"][list].as_array().unwrap() {
            if entry["path"] == path {
                return entry;
            }
        }
    }
    panic!("no entry for {path} in {json}");
}

#[test]
fn spaces_and_newlines_in_names() {
    let old = TempDir::new("names-old");
    let new = TempDir::new("names-new");
    old.write("space name.txt", b"old\n");
    new.write("space name.txt", b"new content\n");
    old.try_write_bytes(b"newline\nname.txt", b"old\n")
        .expect("control characters are allowed in names");
    new.try_write_bytes(b"newline\nname.txt", b"new content\n")
        .expect("control characters are allowed in names");

    let json = diff_json(old.path(), new.path());
    assert!(all_paths(&json).contains(&"/space name.txt".to_string()));
    let entry = entry_with_path(&json, "/newline\\nname.txt");
    assert_eq!(entry["path_hex"], "2f6e65776c696e650a6e616d652e747874");
}

#[test]
fn non_utf8_names_have_a_reversible_hex_form() {
    let old = TempDir::new("bytes-old");
    let new = TempDir::new("bytes-new");
    // APFS refuses names that are not valid UTF-8; Linux filesystems allow
    // them, so this test is skipped on macOS and runs in the Linux container.
    if old.try_write_bytes(b"nonutf8-\xff.txt", b"old\n").is_err() {
        eprintln!("skipping non-UTF-8 name test: this filesystem rejects such names");
        return;
    }
    // Different lengths: two writes can share the same inode timestamp tick.
    new.try_write_bytes(b"nonutf8-\xff.txt", b"new content\n")
        .expect("the filesystem accepted the name on the other side");

    let json = diff_json(old.path(), new.path());
    let entry = entry_with_path(&json, "/nonutf8-\\xff.txt");
    assert_eq!(entry["path_hex"], "2f6e6f6e757466382dff2e747874");
}

#[test]
fn symlink_loops_do_not_hang_or_recurse() {
    let old = TempDir::new("loop-old");
    let new = TempDir::new("loop-new");
    for tree in [&old, &new] {
        std::os::unix::fs::symlink("self", tree.join("self")).unwrap();
        std::os::unix::fs::symlink("other", tree.join("one")).unwrap();
        std::os::unix::fs::symlink("one", tree.join("other")).unwrap();
        std::os::unix::fs::symlink("/", tree.join("root-link")).unwrap();
    }
    // Change one target so there is a reported change; the loop itself must
    // simply be scanned as two symlinks.
    std::fs::remove_file(new.join("one")).unwrap();
    std::os::unix::fs::symlink("elsewhere", new.join("one")).unwrap();

    let json = diff_json(old.path(), new.path());
    let entry = entry_with_path(&json, "/one");
    assert_eq!(entry["kind"], "symlink");
    assert_eq!(entry["before"]["symlink_target"], "other");
    assert_eq!(entry["after"]["symlink_target"], "elsewhere");
    assert_eq!(json["stats"]["skipped_entries"], 0);
}

#[test]
fn special_files_are_described_never_opened() {
    let old = TempDir::new("special-old");
    let new = TempDir::new("special-new");
    // FIFO: create with mkfifo so the test does not depend on libc in tests.
    let status = std::process::Command::new("mkfifo")
        .arg(new.join("pipe"))
        .status()
        .expect("run mkfifo");
    assert!(status.success());
    // UNIX socket: binding creates the socket inode; keep the listener alive
    // until the comparison is done (the tool must not connect to it).
    let listener = std::os::unix::net::UnixListener::bind(new.join("socket")).unwrap();
    // A device node is not created here (needs root); the privileged script
    // covers device nodes together with the block-device tests.

    let json = diff_json(old.path(), new.path());
    assert_eq!(entry_with_path(&json, "/pipe")["kind"], "fifo");
    assert_eq!(entry_with_path(&json, "/socket")["kind"], "socket");
    drop(listener);

    // Change a FIFO into a regular file: reported as a type change.
    let old2 = TempDir::new("special-old2");
    let new2 = TempDir::new("special-new2");
    std::process::Command::new("mkfifo")
        .arg(old2.join("thing"))
        .status()
        .expect("run mkfifo");
    new2.write("thing", b"now a regular file\n");
    let json = diff_json(old2.path(), new2.path());
    let entry = entry_with_path(&json, "/thing");
    assert_eq!(entry["before"]["kind"], "fifo");
    assert_eq!(entry["after"]["kind"], "file");
    assert!(entry["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason == "type"));
}

#[test]
fn very_long_paths_are_reported() {
    let old = TempDir::new("long-old");
    let new = TempDir::new("long-new");
    let mut relative = String::from("deep");
    for _ in 0..120 {
        relative.push('/');
        relative.push('d');
    }
    relative.push_str("/leaf.txt");
    old.write(&relative, b"old\n");
    new.write(&relative, b"new content\n");
    let long_name = "n".repeat(250);
    old.write(&format!("names/{long_name}"), b"old\n");
    new.write(&format!("names/{long_name}"), b"new content\n");

    let json = diff_json(old.path(), new.path());
    let file_paths = all_paths(&json);
    assert!(file_paths.iter().any(|path| path.ends_with("/leaf.txt")));
    assert!(file_paths
        .iter()
        .any(|path| path.ends_with(&format!("/{long_name}"))));
}

#[test]
fn unreadable_directory_is_skipped_and_reported() {
    if is_root() {
        // root can read mode-000 directories, so this case cannot be simulated
        // in the privileged container; it runs in the macOS test run (and in
        // any non-root Linux run).
        eprintln!("skipping unreadable-directory test: running as root");
        return;
    }
    let old = TempDir::new("unreadable-old");
    let new = TempDir::new("unreadable-new");
    old.write("locked/inside", b"x\n");
    new.write("locked/inside", b"x\n");
    std::fs::set_permissions(old.join("locked"), std::fs::Permissions::from_mode(0o000)).unwrap();
    std::fs::set_permissions(new.join("locked"), std::fs::Permissions::from_mode(0o000)).unwrap();

    let json = diff_json(old.path(), new.path());
    let reasons = skipped(&json);
    assert!(
        reasons
            .iter()
            .any(|reason| reason.contains("cannot read directory /locked")),
        "skipped: {reasons:?}"
    );
    assert!(json["stats"]["skipped_entries"].as_u64().unwrap() >= 2);

    // Restore permissions so the temporary directory can be removed.
    std::fs::set_permissions(old.join("locked"), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(new.join("locked"), std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn hardlink_metadata_is_preserved_in_the_json() {
    let old = TempDir::new("hard-old");
    let new = TempDir::new("hard-new");
    for tree in [&old, &new] {
        tree.write("a", b"one\n");
        std::fs::hard_link(tree.join("a"), tree.join("b")).unwrap();
    }
    std::fs::write(new.join("a"), b"two, and longer\n").unwrap();
    let json = diff_json(old.path(), new.path());
    let entry = entry_with_path(&json, "/a");
    assert_eq!(entry["before"]["nlink"], 2);
    assert!(entry["hardlinks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|sibling| sibling == "/b"));
}

#[test]
fn empty_directory_is_a_directory() {
    let empty = TempDir::new("empty-dir");
    let other = TempDir::new("empty-dir-other");
    let run = diff(empty.path(), other.path(), &["--json"]);
    assert_eq!(run.code(), 0, "{}", run.stderr);
    let json: serde_json::Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(json["files"]["added"].as_array().unwrap().len(), 0);
    assert_eq!(json["files"]["removed"].as_array().unwrap().len(), 0);
    assert_eq!(json["files"]["modified"].as_array().unwrap().len(), 0);
}

#[test]
fn file_type_bits_are_classified() {
    // A dangling symlink is still a symlink, not a missing file.
    let old = TempDir::new("dangling-old");
    let new = TempDir::new("dangling-new");
    old.symlink("missing-target", "dangling");
    new.symlink("other-target", "dangling");
    new.write("missing-target", b"now exists\n");
    let json = diff_json(old.path(), new.path());
    let entry = entry_with_path(&json, "/dangling");
    assert_eq!(entry["kind"], "symlink");
    assert_eq!(entry["before"]["symlink_target"], "missing-target");
    assert_eq!(entry["after"]["symlink_target"], "other-target");
    // The scanner's file-type helpers must agree with lstat.
    let file = new.write("f", b"x");
    assert!(!std::fs::metadata(&file).unwrap().file_type().is_fifo());
    assert!(std::fs::symlink_metadata(old.join("dangling"))
        .unwrap()
        .file_type()
        .is_symlink());
    // Keep OsStrExt used on both platforms.
    assert_eq!(std::ffi::OsStr::from_bytes(b"f"), std::ffi::OsStr::new("f"));
}
