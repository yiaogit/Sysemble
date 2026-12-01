//! Black-box tests for the `sysemble` binary.
//!
//! These spawn the real executable so process exit codes and the split between
//! stdout and stderr are covered, not just the in-process logic.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

const BIN: &str = env!("CARGO_BIN_EXE_sysemble");

/// Smallest spec that parses and validates without findings.
const MINIMAL_SPEC: &str = "\
apiVersion: sysemble/v1
meta:
  name: cli-test
target:
  base:
    kind: debian
    release: trixie
  arch: x86_64
  output: [qcow2]
system:
  hostname: cli-test
";

/// Same spec without a pinned release: one warning, no errors.
const SPEC_WITHOUT_RELEASE: &str = "\
apiVersion: sysemble/v1
meta:
  name: cli-test
target:
  base:
    kind: debian
  arch: x86_64
  output: [qcow2]
system:
  hostname: cli-test
";

fn repo_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

/// A unique path under the system temporary directory.
fn temp_path(label: &str) -> PathBuf {
    static NEXT_ID: AtomicU32 = AtomicU32::new(0);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("sysemble-cli-{}-{id}-{label}", std::process::id()))
}

/// A temporary spec that removes itself when the test ends, panic or not.
struct TempSpec {
    path: PathBuf,
}

impl TempSpec {
    fn new(label: &str, contents: &str) -> Self {
        let path = temp_path(&format!("{label}.yaml"));
        std::fs::write(&path, contents).expect("write temporary spec");
        Self { path }
    }

    fn as_str(&self) -> &str {
        self.path.to_str().expect("temporary path must be UTF-8")
    }
}

impl Drop for TempSpec {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("failed to run {BIN}: {error}"))
}

fn exit_code(output: &Output) -> i32 {
    output
        .status
        .code()
        .expect("sysemble was terminated by a signal")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn path_str(path: &Path) -> &str {
    path.to_str().expect("test path must be UTF-8")
}

#[test]
fn examples_validate_without_errors() {
    for example in [
        "examples/debian-kde-dev.yaml",
        "examples/minimal-alpine.yaml",
    ] {
        let path = repo_path(example);
        let output = run(&["validate", path_str(&path)]);
        assert_eq!(
            exit_code(&output),
            0,
            "`{example}` should validate cleanly; stderr:\n{}",
            stderr(&output)
        );
        assert!(
            !stderr(&output).contains("error["),
            "`{example}` reported errors:\n{}",
            stderr(&output)
        );
    }
}

#[test]
fn unknown_field_is_rejected() {
    let spec = TempSpec::new("unknown-field", &format!("{MINIMAL_SPEC}bogus: 1\n"));
    let output = run(&["validate", spec.as_str()]);

    assert_eq!(exit_code(&output), 1, "stderr:\n{}", stderr(&output));
    assert!(
        stderr(&output).contains("bogus"),
        "stderr should name the unknown field:\n{}",
        stderr(&output)
    );
}

#[test]
fn plan_debian_kde_dev_contains_expected_packages() {
    let path = repo_path("examples/debian-kde-dev.yaml");
    let output = run(&["plan", path_str(&path)]);

    assert_eq!(exit_code(&output), 0, "stderr:\n{}", stderr(&output));

    let plan: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("stdout must contain only the plan JSON");
    assert_eq!(plan["apiVersion"], "sysemble/plan/v1");
    assert_eq!(plan["spec"], "debian-kde-dev");

    let packages: Vec<&str> = plan["packages"]
        .as_array()
        .expect("plan.packages must be an array")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    for expected in ["plasma-desktop", "sddm", "firefox-esr"] {
        assert!(
            packages.contains(&expected),
            "plan is missing `{expected}`; got {packages:?}"
        );
    }

    assert!(
        stderr(&output).starts_with("plan: "),
        "successful plan should print a summary to stderr, got:\n{}",
        stderr(&output)
    );
}

#[test]
fn plan_rejects_unsupported_base() {
    let path = repo_path("examples/minimal-alpine.yaml");
    let output = run(&["plan", path_str(&path)]);

    assert_eq!(exit_code(&output), 1, "stderr:\n{}", stderr(&output));
    assert!(
        stdout(&output).is_empty(),
        "stdout must stay empty when planning fails, got:\n{}",
        stdout(&output)
    );

    let message = stderr(&output);
    assert!(message.contains("alpine"), "stderr:\n{message}");
    assert!(message.contains("not supported"), "stderr:\n{message}");
}

#[test]
fn missing_file_exits_2_for_both_commands() {
    let path = temp_path("missing.yaml");
    let _ = std::fs::remove_file(&path);

    for command in ["validate", "plan"] {
        let output = run(&[command, path_str(&path)]);
        assert_eq!(
            exit_code(&output),
            2,
            "`{command}` on a missing file should exit 2; stderr:\n{}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains("missing.yaml"),
            "`{command}` error should name the path:\n{}",
            stderr(&output)
        );
    }
}

#[test]
fn unknown_command_exits_2() {
    let output = run(&["frobnicate"]);
    assert_eq!(exit_code(&output), 2);
    assert!(
        stderr(&output).contains("unknown command"),
        "stderr:\n{}",
        stderr(&output)
    );
}

#[test]
fn usage_errors_exit_2() {
    let cases: [&[&str]; 4] = [
        &["validate"],
        &["plan"],
        &["validate", "a.yaml", "b.yaml"],
        &["validate", "--bogus", "a.yaml"],
    ];
    for args in cases {
        let output = run(args);
        assert_eq!(
            exit_code(&output),
            2,
            "args {args:?} should be a usage error; stderr:\n{}",
            stderr(&output)
        );
    }
}

#[test]
fn validate_json_emits_a_diagnostics_array() {
    let spec = TempSpec::new("warning", SPEC_WITHOUT_RELEASE);
    let output = run(&["validate", spec.as_str(), "--json"]);

    assert_eq!(exit_code(&output), 0, "stderr:\n{}", stderr(&output));
    let diagnostics: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("stdout must be a JSON array");
    let diagnostics = diagnostics.as_array().expect("stdout must be a JSON array");
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic["severity"] == "warning"
                && diagnostic["code"] == "spec.target.base.release.missing"
        }),
        "missing release warning; got {diagnostics:?}"
    );
}

#[test]
fn validate_json_without_findings_is_an_empty_array() {
    let spec = TempSpec::new("clean", MINIMAL_SPEC);
    let output = run(&["validate", spec.as_str(), "--json"]);

    assert_eq!(exit_code(&output), 0, "stderr:\n{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), "[]");
}

#[test]
fn validate_json_parse_errors_keep_the_diagnostic_shape() {
    let spec = TempSpec::new("bad-json", &format!("{MINIMAL_SPEC}bogus: 1\n"));
    let output = run(&["validate", spec.as_str(), "--json"]);

    assert_eq!(exit_code(&output), 1, "stderr:\n{}", stderr(&output));
    let diagnostics: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("stdout must be a JSON array");
    let first = &diagnostics.as_array().expect("stdout must be a JSON array")[0];
    assert_eq!(first["severity"], "error");
    assert_eq!(first["code"], "spec.parse");
    assert!(
        first["message"]
            .as_str()
            .is_some_and(|message| message.contains("bogus")),
        "parse diagnostic should mention `bogus`: {first:?}"
    );
}

#[test]
fn plan_json_flag_matches_the_default_output() {
    let path = repo_path("examples/debian-kde-dev.yaml");
    let plain = run(&["plan", path_str(&path)]);
    let flagged = run(&["plan", path_str(&path), "--json"]);

    assert_eq!(exit_code(&plain), 0, "stderr:\n{}", stderr(&plain));
    assert_eq!(exit_code(&flagged), 0, "stderr:\n{}", stderr(&flagged));
    assert_eq!(stdout(&plain), stdout(&flagged));
}

#[test]
fn help_version_and_stages_succeed() {
    let help = run(&["--help"]);
    assert_eq!(exit_code(&help), 0);
    let help_text = stdout(&help);
    for command in ["validate", "plan", "version", "stages", "env"] {
        assert!(
            help_text.contains(command),
            "help should mention `{command}`:\n{help_text}"
        );
    }

    let validate_help = run(&["validate", "--help"]);
    assert_eq!(exit_code(&validate_help), 0);
    assert!(stdout(&validate_help).contains("sysemble validate"));

    let version = run(&["version"]);
    assert_eq!(exit_code(&version), 0);
    assert!(
        stdout(&version).contains("sysemble/v1"),
        "version output:\n{}",
        stdout(&version)
    );

    let stages = run(&["stages"]);
    assert_eq!(exit_code(&stages), 0);
    let stages_text = stdout(&stages);
    assert!(stages_text.contains("draft"), "stages:\n{stages_text}");
    assert!(stages_text.contains("ready"), "stages:\n{stages_text}");
}

// ---------------------------------------------------------------------------
// `sysemble env ...`
// ---------------------------------------------------------------------------

fn run_env(args: &[&str], envs_root: &Path) -> Output {
    Command::new(BIN)
        .args(args)
        .env("SYSEMBLE_ENVS_DIR", envs_root)
        .output()
        .unwrap_or_else(|error| panic!("failed to run {BIN}: {error}"))
}

fn env_state_dir(label: &str) -> PathBuf {
    let path = temp_path(label);
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("create env state root");
    path
}

/// Write a valid `env.json` so status/down can read it without a VM.
fn write_env_record(envs_root: &Path, name: &str, state: &str, pid: Option<i32>) {
    let dir = envs_root.join(name);
    std::fs::create_dir_all(dir.join("ssh")).expect("create env dir");
    let record = serde_json::json!({
        "apiVersion": "sysemble/env/v1",
        "name": name,
        "id": format!("{name}-1a2b3c"),
        "state": state,
        "runtime": "vm",
        "spec": null,
        "spec_sha256": null,
        "env_file": "/repo/env.yaml",
        "env_sha256": "b".repeat(64),
        "repo": {
            "host": "/repo",
            "guest": "/work",
            "access": "rw",
            "host_uid": 501,
            "host_gid": 20
        },
        "image": "sysemble-vm:0.3.0",
        "image_dir": "/images/0.3.0",
        "mac": "02:11:22:33:44:55",
        "base": {
            "ref": "sysemble-vm:0.3.0",
            "disk_sha256": "c".repeat(64)
        },
        "ssh": {
            "host": "192.168.64.5",
            "port": 22,
            "user": "dev",
            "key": dir.join("ssh/id_ed25519").to_string_lossy(),
            "known_hosts": dir.join("known_hosts").to_string_lossy(),
            "command": "ssh -i 'key' -o IdentitiesOnly=yes -o UserKnownHostsFile='kh' \
                        -o StrictHostKeyChecking=yes -p 22 dev@192.168.64.5"
        },
        "helper_pid": pid,
        "boot_id": "helper-boot",
        "started_at": "2026-11-30T00:00:00Z",
        "state_dir": dir.to_string_lossy(),
        "warnings": []
    });
    std::fs::write(
        dir.join("env.json"),
        serde_json::to_string_pretty(&record).unwrap(),
    )
    .expect("write env.json");
}

#[test]
fn env_help_lists_the_subcommands() {
    let help = run(&["env", "--help"]);
    assert_eq!(exit_code(&help), 0);
    let text = stdout(&help);
    for expected in ["env up", "env status", "env down", "sysemble env"] {
        assert!(
            text.contains(expected),
            "env help should mention `{expected}`:\n{text}"
        );
    }

    let up = run(&["env", "up", "--help"]);
    assert_eq!(exit_code(&up), 0);
    assert!(
        stdout(&up).contains("--image-dir"),
        "env up help:\n{}",
        stdout(&up)
    );
    assert!(stdout(&up).contains("--timeout"));

    let status = run(&["env", "status", "--help"]);
    assert_eq!(exit_code(&status), 0);
    assert!(stdout(&status).contains("--name"));

    let down = run(&["env", "down", "--help"]);
    assert_eq!(exit_code(&down), 0);
    assert!(stdout(&down).contains("SIGTERM"));
}

#[test]
fn env_status_reports_stopped_with_exit_3() {
    let root = env_state_dir("env-stopped");
    write_env_record(&root, "dev", "stopped", None);

    let output = run_env(&["env", "status", "--name", "dev", "--json"], &root);
    assert_eq!(exit_code(&output), 3, "stderr:\n{}", stderr(&output));
    let record: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(record["state"], "stopped");
    assert_eq!(record["name"], "dev");
    assert!(record["ssh"]["command"].as_str().is_some());
    assert_eq!(record["mac"], "02:11:22:33:44:55");
    assert_eq!(record["base"]["ref"], "sysemble-vm:0.3.0");
    assert!(record["spec"].is_null());
    assert!(record["spec_sha256"].is_null());
    assert!(record.get("ports").is_none());
    assert!(record.get("profile").is_none());

    // A single environment is selected without --name.
    let implicit = run_env(&["env", "status", "--json"], &root);
    assert_eq!(exit_code(&implicit), 3, "stderr:\n{}", stderr(&implicit));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&stdout(&implicit)).unwrap()["state"],
        "stopped"
    );
}

#[test]
fn env_status_reports_a_live_pid_as_running() {
    let root = env_state_dir("env-running");
    let dir = root.join("dev");

    // Spawn a process whose command line is a verifiable helper: the basename
    // is `sysemble-vm`, the subcommand is `serve`, and it names this state dir.
    let helper = root.join("sysemble-vm");
    // Keep the shell (not `exec sleep`): the command line must still contain
    // the script path, `serve`, and the state dir when `ps` reads it.
    std::fs::write(&helper, "#!/bin/sh\nsleep 30 &\nwait\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut child = Command::new(&helper)
        .args(["serve", "--state-dir", path_str(&dir), "--name", "dev"])
        .spawn()
        .expect("spawn fake helper");
    let pid = child.id() as i32;

    write_env_record(&root, "dev", "running", Some(pid));
    let state = serde_json::json!({
        "state": "running",
        "pid": pid,
        "boot_id": "helper-boot",
        "guest_ip": "192.168.64.5",
        "ssh_port": 22,
        "ready": true
    });
    std::fs::write(
        dir.join("state.json"),
        serde_json::to_string_pretty(&state).unwrap(),
    )
    .unwrap();

    let output = run_env(&["env", "status", "--name", "dev", "--json"], &root);
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(exit_code(&output), 0, "stderr:\n{}", stderr(&output));
    let record: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(record["state"], "running");
    assert_eq!(record["helper_pid"], pid);
}

#[test]
fn env_status_reports_stale_when_the_pid_is_gone() {
    let root = env_state_dir("env-stale");
    write_env_record(&root, "dev", "running", Some(i32::MAX - 1));

    let output = run_env(&["env", "status", "--name", "dev", "--json"], &root);
    assert_eq!(exit_code(&output), 3, "stderr:\n{}", stderr(&output));
    let record: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(record["state"], "stale");
    assert!(record["helper_pid"].is_null());
}

#[test]
fn env_status_with_several_environments_needs_a_selector() {
    let root = env_state_dir("env-many");
    write_env_record(&root, "alpha", "stopped", None);
    write_env_record(&root, "beta", "stopped", None);

    let output = run_env(&["env", "status"], &root);
    assert_eq!(exit_code(&output), 2, "stderr:\n{}", stderr(&output));
    assert!(stderr(&output).contains("--name"), "{}", stderr(&output));

    let empty = env_state_dir("env-empty");
    let output = run_env(&["env", "status"], &empty);
    assert_eq!(exit_code(&output), 2, "stderr:\n{}", stderr(&output));

    let unknown = run_env(&["env", "status", "--name", "nope"], &empty);
    assert_eq!(exit_code(&unknown), 1, "stderr:\n{}", stderr(&unknown));
    assert!(stderr(&unknown).contains("nope"));
}

#[test]
fn env_down_is_idempotent_and_reports_stopped() {
    let root = env_state_dir("env-down");
    write_env_record(&root, "dev", "stopped", None);

    let output = run_env(&["env", "down", "--name", "dev", "--json"], &root);
    assert_eq!(exit_code(&output), 0, "stderr:\n{}", stderr(&output));
    let record: serde_json::Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(record["state"], "stopped");
    assert!(record["helper_pid"].is_null());

    // The record on disk was updated too.
    let stored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("dev/env.json")).unwrap()).unwrap();
    assert_eq!(stored["state"], "stopped");

    let again = run_env(&["env", "down", "--name", "dev"], &root);
    assert_eq!(exit_code(&again), 0, "stderr:\n{}", stderr(&again));
    assert!(stdout(&again).contains("env dev is stopped"));
}

#[test]
fn env_down_unknown_name_exits_1() {
    let root = env_state_dir("env-down-missing");
    let output = run_env(&["env", "down", "--name", "nope"], &root);
    assert_eq!(exit_code(&output), 1, "stderr:\n{}", stderr(&output));
    assert!(stderr(&output).contains("nope"));
}

#[test]
fn env_usage_errors_exit_2() {
    let root = env_state_dir("env-usage");
    for args in [
        &["env"][..],
        &["env", "frobnicate"],
        &["env", "up", "--bogus"],
        &["env", "up", "--timeout", "0"],
        &["env", "up", "--env"],
        &["env", "status", "--name", "a", "--env", "b"],
        &["env", "down", "--bogus"],
    ] {
        let output = run_env(args, &root);
        if args.len() == 1 && args[0] == "env" {
            // `env` alone prints the env help and succeeds.
            assert_eq!(exit_code(&output), 0, "args {args:?}: {}", stderr(&output));
            continue;
        }
        assert_eq!(
            exit_code(&output),
            2,
            "args {args:?} should be a usage error; stderr:\n{}",
            stderr(&output)
        );
    }
}

#[test]
fn env_up_missing_file_exits_1_with_a_readable_error() {
    let root = env_state_dir("env-up-missing");
    let output = run_env(&["env", "up", "--env", "/nonexistent/env.yaml"], &root);
    assert_eq!(exit_code(&output), 1, "stderr:\n{}", stderr(&output));
    assert!(!stderr(&output).is_empty(), "the error must be readable");
}

/// Validation diagnostics are only reachable after the platform gate, so this
/// test runs on Apple Silicon macOS (where `env up` supports the vm runtime).
#[test]
fn env_up_validation_errors_are_reported_as_diagnostics() {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        eprintln!("skipping: env up validation requires macOS on Apple Silicon");
        return;
    }

    let root = env_state_dir("env-up-validation");
    let helper = root.join("sysemble-vm");
    std::fs::write(&helper, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("buildspec.yaml"),
        "apiVersion: sysemble/v1\nmeta:\n  name: cli-env\n",
    )
    .unwrap();
    std::fs::write(
        project.join("env.yaml"),
        "apiVersion: sysemble/env/v1\nname: Bad_Name\nrepo:\n  path: .\n",
    )
    .unwrap();

    let output = Command::new(BIN)
        .args([
            "env",
            "up",
            "--env",
            path_str(&project.join("env.yaml")),
            "--json",
        ])
        .env("SYSEMBLE_ENVS_DIR", &root)
        .env("SYSEMBLE_VM_HELPER", &helper)
        .output()
        .unwrap();
    assert_eq!(exit_code(&output), 1, "stderr:\n{}", stderr(&output));
    let diagnostics: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("stdout must be a diagnostics array");
    let diagnostics = diagnostics.as_array().expect("array");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "env.name.invalid"),
        "{diagnostics:?}"
    );
}

/// A helper that never reports ready must make `env up` exit 4 within the
/// `--timeout` budget. Runs on Apple Silicon macOS only (the vm runtime gate);
/// no real VM is started: the helper is a shell script that sleeps.
#[test]
fn env_up_timeout_exits_4() {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        eprintln!("skipping: env up needs the vm runtime (macOS on Apple Silicon)");
        return;
    }

    let root = env_state_dir("env-up-timeout");
    let helper = root.join("sysemble-vm");
    // A helper that never reports ready but stays alive until signalled. Its
    // command line still contains the script path (`sysemble-vm`), so `up` can
    // identify and stop it after the timeout.
    std::fs::write(
        &helper,
        "#!/bin/sh\ntrap 'exit 0' TERM INT\nwhile :; do sleep 0.2; done\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("buildspec.yaml"), "anything: true\n").unwrap();
    std::fs::write(
        project.join("env.yaml"),
        "apiVersion: sysemble/env/v1\nname: dev\nrepo:\n  path: .\n",
    )
    .unwrap();

    let image = root.join("image");
    std::fs::create_dir_all(&image).unwrap();
    std::fs::write(
        image.join("sysemble-vm.json"),
        "{\"schema\":1,\"name\":\"sysemble-vm\",\"version\":\"0.3.0\",\
          \"ref\":\"sysemble-vm:0.3.0\",\
          \"disk\":{\"path\":\"disk.img\",\"sha256\":\"abc123\",\"size_bytes\":512},\
          \"dev\":{\"modes\":[\"env\"],\"ssh\":{\"port\":22,\"user\":\"dev\"}}}",
    )
    .unwrap();
    for name in ["vmlinuz", "initrd.img", "disk.img"] {
        std::fs::write(image.join(name), vec![0u8; 512]).unwrap();
    }

    let started = std::time::Instant::now();
    let output = Command::new(BIN)
        .args([
            "env",
            "up",
            "--env",
            path_str(&project.join("env.yaml")),
            "--image-dir",
            path_str(&image),
            "--timeout",
            "1",
            "--json",
        ])
        .env("SYSEMBLE_ENVS_DIR", &root)
        .env("SYSEMBLE_VM_HELPER", &helper)
        .output()
        .unwrap();

    assert_eq!(exit_code(&output), 4, "stderr:\n{}", stderr(&output));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "the timeout must be enforced promptly, took {:?}",
        started.elapsed()
    );
    let record: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("dev/env.json")).expect("a timed-out up keeps a record"),
    )
    .unwrap();
    assert_eq!(record["state"], "failed");
    assert!(record["helper_pid"].is_null());
}
