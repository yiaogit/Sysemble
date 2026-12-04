//! Non-Linux builds must refuse every target subcommand with the existing
//! "this build does not support it" convention.
#![cfg(not(target_os = "linux"))]

mod support;

use support::run;

#[test]
fn target_subcommands_are_unsupported_outside_linux() {
    for subcommand in [
        "up",
        "status",
        "down",
        "serial",
        "frame",
        "textbuf",
        "keys",
        "serial-write",
    ] {
        let output = run([
            "target",
            subcommand,
            "--state-dir",
            "/tmp/sysemble-target-test",
            "--instance",
            "5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5f",
        ]);
        assert_eq!(output.code(), 3, "{subcommand}: {}", output.stderr);
        assert!(output.stdout.is_empty(), "{subcommand}: {}", output.stdout);
        assert_eq!(
            output.stderr.trim().lines().count(),
            1,
            "{subcommand}: {}",
            output.stderr
        );
    }
}
