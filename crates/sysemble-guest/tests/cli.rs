//! Command-line behaviour: help, version, argument validation and the
//! platform-specific refusals (row 13 of the acceptance table).

mod support;

use support::*;

#[test]
fn version_and_help() {
    let version = run(["--version"]);
    assert_eq!(version.code(), 0);
    assert!(
        version.stdout.starts_with("sysemble-guest 0."),
        "{}",
        version.stdout
    );
    assert_eq!(version.stdout.trim().lines().count(), 1);

    let help = run(["--help"]);
    assert_eq!(help.code(), 0);
    assert!(help.stdout.contains("freeze"));
    assert!(help.stdout.contains("diff"));

    let freeze_help = run(["freeze", "--help"]);
    assert_eq!(freeze_help.code(), 0);
    assert!(freeze_help.stdout.contains("--thaw-after-ms"));
    assert!(freeze_help.stdout.contains("exit codes"));

    let diff_help = run(["diff", "--help"]);
    assert_eq!(diff_help.code(), 0);
    assert!(diff_help.stdout.contains("--exclude-file"));
    assert!(diff_help.stdout.contains("exit codes"));
}

#[test]
fn usage_errors_exit_2() {
    let missing = run(["freeze"]);
    assert_eq!(missing.code(), 2);
    assert!(missing.stderr.contains("--thaw-after-ms is required"));

    for value in ["99", "60001", "0", "abc"] {
        let out = run(["freeze", "--thaw-after-ms", value]);
        assert_eq!(
            out.code(),
            2,
            "value {value} should be rejected: {}",
            out.stderr
        );
        assert!(!out.stderr.is_empty());
    }

    let no_command = run(Vec::<&str>::new());
    assert_eq!(no_command.code(), 2);

    let unknown = run(["frobnicate"]);
    assert_eq!(unknown.code(), 2);

    let diff_missing = run(["diff"]);
    assert_eq!(diff_missing.code(), 2);
    assert!(diff_missing.stderr.contains("--old is required"));

    let diff_unknown = run(["diff", "--old", "/tmp", "--new", "/tmp", "--wat"]);
    assert_eq!(diff_unknown.code(), 2);
    assert!(diff_unknown.stderr.contains("unknown argument"));

    let directory = TempDir::new("cli-empty");
    let missing_old = run([
        "diff",
        "--old",
        directory.join("does-not-exist").to_str().unwrap(),
        "--new",
        directory.path().to_str().unwrap(),
    ]);
    assert_eq!(missing_old.code(), 2);
    assert!(missing_old.stderr.contains("cannot access"));
}

#[test]
fn freeze_range_is_checked_before_platform() {
    // Even on macOS, an out-of-range duration is a usage error (2), not the
    // platform error (3).
    let out = run(["freeze", "--thaw-after-ms", "50"]);
    assert_eq!(out.code(), 2);
    assert!(out.stderr.contains("between 100 and 60000"));
}

#[cfg(not(target_os = "linux"))]
#[test]
fn non_linux_freeze_and_block_devices_are_refused() {
    let freeze = run(["freeze", "--thaw-after-ms", "1000"]);
    assert_eq!(freeze.code(), 3);
    assert!(
        freeze.stderr.contains("only available on Linux"),
        "{}",
        freeze.stderr
    );
    assert!(freeze.stderr.contains(std::env::consts::OS));

    let tree = TempDir::new("cli-non-linux");
    tree.write("file", b"x");
    let out = diff(&tree.join("file"), tree.path(), &[]);
    assert_eq!(out.code(), 3);
    assert!(
        out.stderr
            .contains("comparing block devices requires Linux"),
        "{}",
        out.stderr
    );

    // Directory diff must work on every platform.
    tree.write("a/one.txt", b"one");
    tree.write("b/one.txt", b"one");
    let ok = diff(&tree.join("a"), &tree.join("b"), &["--json"]);
    assert_eq!(ok.code(), 0, "stderr={}", ok.stderr);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_refuses_regular_files_as_diff_inputs() {
    let tree = TempDir::new("cli-linux-file");
    tree.write("file", b"x");
    let out = diff(&tree.join("file"), tree.path(), &[]);
    assert_eq!(out.code(), 2);
    assert!(
        out.stderr
            .contains("neither a directory nor a block device"),
        "{}",
        out.stderr
    );
}

#[cfg(target_os = "linux")]
#[test]
fn linux_freeze_on_a_non_directory_fails_with_4() {
    let tree = TempDir::new("cli-linux-freeze");
    let file = tree.write("file", b"x");
    let out = run([
        "freeze",
        "--thaw-after-ms",
        "100",
        "--path",
        file.to_str().unwrap(),
    ]);
    assert_eq!(out.code(), 4);
    assert!(out.stderr.contains("not a directory"), "{}", out.stderr);
}
