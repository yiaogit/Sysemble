//! Black-box tests for the thin-client protocol surface (M1-7 items 1–17).
//!
//! Most tests use the scripted [`common::FakeServer`] so they can drive every
//! wire shape (events, errors, close-mid-reply, wrong id, not-ready, autostart)
//! without a VM. The testhost/embedded-runtime end-to-end tests live in
//! `e2e.rs`.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_api::{ErrorCode, METHODS, VERSION};

use common::{
    empty_env_list, error_frame, event_frame, exec_result, exit_code, one_json_object, request_id,
    result_frame, run, run_with_stdin, send_frame, send_raw, stderr, stdout, TempHome,
};

const STREAM_CAP: usize = 256 * 1024;

fn method_args(spec: &sysemble_api::MethodSpec) -> Vec<String> {
    spec.cli
        .unwrap_or(spec.name)
        .split(' ')
        .map(str::to_string)
        .collect()
}

fn as_refs(values: &[String]) -> Vec<&str> {
    values.iter().map(String::as_str).collect()
}

// ---------------------------------------------------------------------------
// Item 1: the tree and help
// ---------------------------------------------------------------------------

#[test]
fn every_cli_method_help_works() {
    let home = TempHome::new("help-every");
    for spec in METHODS.iter().filter(|spec| spec.cli.is_some()) {
        let mut args = method_args(spec);
        args.push("--help".to_string());
        let refs = as_refs(&args);
        let output = run(home.path(), &refs, &[]);
        assert_eq!(
            exit_code(&output),
            0,
            "{} --help failed: {}",
            spec.cli.unwrap(),
            stderr(&output)
        );
        let expected = format!("sysemble {}", spec.cli.unwrap());
        assert!(
            stdout(&output).contains(&expected),
            "{} --help should start with `{expected}`:\n{}",
            spec.cli.unwrap(),
            stdout(&output)
        );
    }
}

#[test]
fn general_help_lists_the_registry_and_globals() {
    let home = TempHome::new("help-general");
    let output = run(home.path(), &["--help"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    for expected in [
        "sysemble env list",
        "sysemble env exec",
        "sysemble job wait",
        "sysemble gc",
        "sysemble doctor",
        "validate",
        "plan",
        "version",
        "skill",
        "--json",
        "--wait",
        "SYSEMBLE_USER_IN_CONTROL",
    ] {
        assert!(
            text.contains(expected),
            "help is missing `{expected}`:\n{text}"
        );
    }
}

#[test]
fn group_help_lists_subcommands() {
    let home = TempHome::new("help-group");
    let output = run(home.path(), &["job", "--help"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    for expected in [
        "sysemble job list",
        "sysemble job status",
        "sysemble job wait",
    ] {
        assert!(text.contains(expected), "job help is missing `{expected}`");
    }
}

// ---------------------------------------------------------------------------
// Item 2: argument shapes and invalid input
// ---------------------------------------------------------------------------

#[test]
fn invalid_arguments_exit_64_with_usage() {
    let home = TempHome::new("invalid");
    let cases: &[&[&str]] = &[
        &["env", "list", "--bogus"],
        &["job", "status"],
        &["job", "logs", "j0123456789", "--tail", "abc"],
        &["job", "wait", "j0123456789", "--timeout", "-1"],
        &["env", "exec", "--env", "1BAD=x", "--", "true"],
        &["env", "exec"],
        &["env", "run", "/nonexistent/script"],
        &["env", "list", "--wait"],
        &["env", "diff", "--wait=abc"],
        &["env", "inspect", "a", "b"],
        &["env", "restore"],
        &["doctor", "extra"],
        &["version", "extra"],
    ];
    for args in cases {
        let output = run(home.path(), args, &[]);
        assert_eq!(
            exit_code(&output),
            64,
            "args {args:?} should be INVALID_ARGUMENT; stderr:\n{}",
            stderr(&output)
        );
        let message = stderr(&output);
        assert!(
            message.contains("SYSEMBLE_INVALID_ARGUMENT"),
            "args {args:?} should name the code:\n{message}"
        );
        assert!(
            message.contains("usage:") || message.contains("sysemble "),
            "args {args:?} should show the correct usage:\n{message}"
        );
    }
}

#[test]
fn invalid_arguments_json_is_one_failure_object() {
    let home = TempHome::new("invalid-json");
    let output = run(home.path(), &["--json", "env", "list", "--bogus"], &[]);
    assert_eq!(exit_code(&output), 64, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT");
    assert_eq!(value["error"]["retryable"], false);
}

// ---------------------------------------------------------------------------
// Item 3: `env exec -- <argv…>`
// ---------------------------------------------------------------------------

#[test]
fn exec_preserves_argv_after_double_dash() {
    let home = TempHome::new("exec-argv");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &exec_result(0)));
    });
    let output = run(
        home.path(),
        &["env", "exec", "dev", "--", "-flag", "a b", "", "--json"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["method"], "env.exec");
    assert_eq!(
        requests[0]["params"]["argv"],
        json!(["-flag", "a b", "", "--json"])
    );
    assert_eq!(requests[0]["params"]["env"], "dev");
}

// ---------------------------------------------------------------------------
// Item 4: `env run <file>` and `env run -`
// ---------------------------------------------------------------------------

#[test]
fn env_run_reads_a_file_and_stdin() {
    let home = TempHome::new("env-run");
    let script = home.join("steps.sh");
    let contents = "#!/bin/sh\n#@step one\ntrue\n";
    std::fs::write(&script, contents).unwrap();
    let path = script.to_string_lossy().into_owned();

    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &result_frame(&id, &json!({"steps": [], "failed": false})),
        );
    });
    let output = run(home.path(), &["env", "run", &path], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    {
        let requests = server.requests();
        assert_eq!(requests[0]["method"], "env.run");
        assert_eq!(requests[0]["params"]["script"], contents);
        assert_eq!(requests[0]["params"]["origin"], path);
    }

    let stdin_server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &result_frame(&id, &json!({"steps": [], "failed": false})),
        );
    });
    let stdin_script = "#!/bin/sh\n#@step from-stdin\ntrue\n";
    let output = run_with_stdin(
        home.path(),
        &["env", "run", "-"],
        &[],
        stdin_script.as_bytes(),
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let requests = stdin_server.requests();
    assert_eq!(requests[0]["params"]["script"], stdin_script);
    assert_eq!(requests[0]["params"]["origin"], "-");
}

// ---------------------------------------------------------------------------
// Item 5: streaming
// ---------------------------------------------------------------------------

#[test]
fn exec_streams_stdout_and_stderr_separately() {
    let home = TempHome::new("exec-streams");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &event_frame(&id, "stdout", "out1"));
        send_frame(stream, &event_frame(&id, "stderr", "err1"));
        send_frame(stream, &event_frame(&id, "stdout", "out2"));
        send_frame(stream, &result_frame(&id, &exec_result(0)));
    });
    let output = run(home.path(), &["env", "exec", "--", "true"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(stdout(&output), "out1out2");
    assert_eq!(stderr(&output), "err1");
}

#[test]
fn exec_large_output_is_not_lost_or_reordered() {
    let home = TempHome::new("exec-large");
    let chunk = 64 * 1024;
    let chunks = 16;
    let one = "A".repeat(chunk);
    let two = "B".repeat(chunk);
    let expected_stdout = one.repeat(chunks);
    let expected_stderr = two.repeat(chunks);
    let _server = common::FakeServer::start(home.path(), move |_, request, stream| {
        let id = request_id(request).to_string();
        for _ in 0..chunks {
            send_frame(stream, &event_frame(&id, "stdout", &one));
            send_frame(stream, &event_frame(&id, "stderr", &two));
        }
        send_frame(stream, &result_frame(&id, &exec_result(0)));
    });
    let output = run(home.path(), &["env", "exec", "--", "yes"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(output.stdout, expected_stdout.as_bytes());
    assert_eq!(output.stderr, expected_stderr.as_bytes());
}

#[test]
fn exec_json_keeps_the_last_256_kib_and_counts_dropped_bytes() {
    let home = TempHome::new("exec-json-cap");
    let chunk = "x".repeat(1024);
    let chunks = 299;
    let tail = "TAIL-END";
    let total = chunk.len() * chunks + tail.len();
    let _server = common::FakeServer::start(home.path(), move |_, request, stream| {
        let id = request_id(request).to_string();
        for _ in 0..chunks {
            send_frame(stream, &event_frame(&id, "stdout", &chunk));
        }
        send_frame(stream, &event_frame(&id, "stdout", tail));
        send_frame(stream, &event_frame(&id, "stderr", "err"));
        send_frame(stream, &result_frame(&id, &exec_result(3)));
    });
    let output = run(home.path(), &["env", "exec", "--json", "--", "yes"], &[]);
    assert_eq!(exit_code(&output), 3, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], true);
    let data = &value["data"];
    let captured = data["stdout"].as_str().unwrap();
    assert_eq!(captured.len(), STREAM_CAP);
    assert!(
        captured.ends_with(tail),
        "K14 keeps the tail of each stream, ending bytes: {:?}",
        &captured[captured.len().saturating_sub(40)..]
    );
    assert_eq!(
        data["stdout_dropped_bytes"].as_u64().unwrap(),
        (total - STREAM_CAP) as u64
    );
    assert_eq!(data["stderr"], "err");
    assert_eq!(data["stderr_dropped_bytes"], 0);
    assert_eq!(data["exit_code"], 3);
    let mut keys: Vec<&str> = data
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "duration_ms",
            "exit_code",
            "stderr",
            "stderr_dropped_bytes",
            "stdout",
            "stdout_dropped_bytes"
        ],
        "K14 lists exactly these six exec fields"
    );
}

#[test]
fn exec_passes_the_remote_exit_code_through() {
    for code in [0_i64, 3, 137] {
        let home = TempHome::new(&format!("exec-exit-{code}"));
        let server = common::FakeServer::start(home.path(), move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &result_frame(&id, &exec_result(code)));
        });
        let output = run(home.path(), &["env", "exec", "--", "false"], &[]);
        assert_eq!(
            exit_code(&output),
            code as i32,
            "remote exit code {code} was not passed through; stderr:\n{}",
            stderr(&output)
        );
        drop(server);
    }
}

#[test]
fn exec_tool_errors_use_the_tool_exit_code() {
    let home = TempHome::new("exec-tool-error");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_NOT_FOUND", "no such workspace", None),
        );
    });
    let output = run(home.path(), &["env", "exec", "--", "true"], &[]);
    assert_eq!(exit_code(&output), 68, "{}", stderr(&output));
    assert!(stderr(&output).contains("SYSEMBLE_NOT_FOUND"));
}

// ---------------------------------------------------------------------------
// Item 7: every error code maps to the 0005 §4.5 exit code
// ---------------------------------------------------------------------------

#[test]
fn every_error_code_maps_to_its_exit_code() {
    for code in ErrorCode::ALL {
        let home = TempHome::new(&format!("code-{}", code.as_str()));
        let name = code.as_str();
        let _server = common::FakeServer::start(home.path(), move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &error_frame(&id, name, "scripted failure", None));
        });
        let envs: &[(&str, &str)] = if code == ErrorCode::SysembleNotReady {
            &[("SYSEMBLE_CONNECT_TIMEOUT", "0")]
        } else {
            &[]
        };
        let output = run(home.path(), &["env", "list", "--json"], envs);
        assert_eq!(
            exit_code(&output),
            i32::from(code.exit_code()),
            "{} mapped to the wrong exit code; stderr:\n{}",
            code.as_str(),
            stderr(&output)
        );
        let value = one_json_object(&output);
        assert_eq!(value["ok"], false, "{}", code.as_str());
        assert_eq!(value["error"]["code"], code.as_str());
    }
}

// ---------------------------------------------------------------------------
// Item 8: hard stop
// ---------------------------------------------------------------------------

#[test]
fn user_in_control_is_a_hard_stop_in_text_and_json() {
    let home = TempHome::new("hard-stop-text");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(
                &id,
                "SYSEMBLE_USER_IN_CONTROL",
                "user owns this workspace",
                Some("/should-not-be-printed"),
            ),
        );
    });
    let output = run(home.path(), &["env", "exec", "--", "true"], &[]);
    assert_eq!(exit_code(&output), 66, "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "hard stop must not write stdout");
    assert_eq!(
        output.stderr,
        "error: SYSEMBLE_USER_IN_CONTROL\nThe user is in control of this workspace; do not retry and do not work around it.\nWait until the user explicitly says to go on.\n"
            .as_bytes(),
        "hard stop text must match K14 byte for byte (in English)"
    );
    let output = run(
        home.path(),
        &["env", "exec", "--", "true"],
        &[("SYSEMBLE_LANG", "zh")],
    );
    assert_eq!(exit_code(&output), 66, "{}", stderr(&output));
    assert_eq!(
        output.stderr,
        "error: SYSEMBLE_USER_IN_CONTROL\n用户正在控制这个工位，不要重试、不要绕行。\n等用户明确说继续。\n"
            .as_bytes(),
        "hard stop text must match K14 byte for byte (in Chinese)"
    );
    drop(server);

    let home = TempHome::new("hard-stop-json");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(
                &id,
                "SYSEMBLE_USER_IN_CONTROL",
                "user owns this workspace",
                Some("/should-not-be-printed"),
            ),
        );
    });
    let output = run(home.path(), &["env", "list", "--json"], &[]);
    assert_eq!(exit_code(&output), 66, "{}", stderr(&output));
    assert!(output.stderr.is_empty(), "JSON hard stop wrote stderr");
    let value = one_json_object(&output);
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["error", "ok"], "hard stop object has extra keys");
    let mut error_keys: Vec<&str> = value["error"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    error_keys.sort_unstable();
    assert_eq!(
        error_keys,
        ["code", "message", "next", "retryable"],
        "hard stop error object has extra keys"
    );
    assert_eq!(value["error"]["code"], "SYSEMBLE_USER_IN_CONTROL");
}

// ---------------------------------------------------------------------------
// Item 9: not-ready
// ---------------------------------------------------------------------------

#[test]
fn not_ready_is_retried_until_the_runtime_becomes_ready() {
    let home = TempHome::new("not-ready-retry");
    let server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index < 2 {
            send_frame(
                stream,
                &error_frame(
                    &id,
                    "SYSEMBLE_NOT_READY",
                    "still restoring",
                    Some("poll hello"),
                ),
            );
        } else {
            send_frame(stream, &result_frame(&id, &empty_env_list()));
        }
    });
    let started = Instant::now();
    let output = run(home.path(), &["env", "list", "--json"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(
        started.elapsed() >= Duration::from_millis(150),
        "retries should be about 100 ms apart"
    );
    assert_eq!(server.request_count(), 3, "expected two retries");
    assert_eq!(one_json_object(&output)["ok"], true);
}

#[test]
fn not_ready_forever_exits_65_after_the_deadline() {
    let home = TempHome::new("not-ready-timeout");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_NOT_READY", "still restoring", None),
        );
    });
    let started = Instant::now();
    let output = run(
        home.path(),
        &["env", "list"],
        &[("SYSEMBLE_CONNECT_TIMEOUT", "1")],
    );
    assert_eq!(exit_code(&output), 65, "{}", stderr(&output));
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "the deadline must be enforced"
    );
    assert!(stderr(&output).contains("SYSEMBLE_NOT_READY"));
}

/// The `target` commands end to end through the command line: what is sent,
/// and how an answer and the one error code only they use come back.
#[test]
fn target_commands_send_their_options_and_show_their_answers() {
    let home = TempHome::new("target-commands");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        let frame = match request["method"].as_str().unwrap_or_default() {
            "target.up" => result_frame(
                &id,
                &json!({"created": true, "arch": "x86_64", "memory_mb": 2048, "display": true, "access": "ssh", "backend": "emulated"}),
            ),
            "target.status" => result_frame(
                &id,
                &json!({
                    "state": "running", "exit_code": null, "stopped_at": null,
                    "started_at": "2026-12-04T06:00:00.000Z", "stages": [],
                    "display_mode": "graphics", "last_frame_at": null, "access": "ssh",
                    "checkpoints": []
                }),
            ),
            "target.down" => result_frame(&id, &json!({"was": "running", "kept": true})),
            "target.serial" => result_frame(
                &id,
                &json!({"text": "[  OK  ] Reached target\ndebian login: ", "offset": 46}),
            ),
            other => error_frame(&id, "SYSEMBLE_INTERNAL", other, None),
        };
        send_frame(stream, &frame);
    });

    let up = run(
        home.path(),
        &["target", "up", "dev", "--file", "target.yaml"],
        &[],
    );
    assert_eq!(exit_code(&up), 0, "{}", stderr(&up));
    let has = |text: &str, key: &str, value: &str| {
        text.lines()
            .any(|line| line.split_whitespace().collect::<Vec<_>>() == [key, value])
    };
    assert!(has(&stdout(&up), "created", "true"), "{}", stdout(&up));
    let status = run(home.path(), &["target", "status", "dev"], &[]);
    assert_eq!(exit_code(&status), 0, "{}", stderr(&status));
    assert!(
        has(&stdout(&status), "state", "running"),
        "{}",
        stdout(&status)
    );
    assert!(
        stdout(&status).contains("stages: none reached yet"),
        "{}",
        stdout(&status)
    );
    let down = run(home.path(), &["target", "down", "dev", "--keep"], &[]);
    assert_eq!(exit_code(&down), 0, "{}", stderr(&down));
    let serial = run(
        home.path(),
        &["target", "serial", "dev", "--since", "10", "--tail", "5"],
        &[],
    );
    assert_eq!(exit_code(&serial), 0, "{}", stderr(&serial));
    assert_eq!(
        stdout(&serial),
        "[  OK  ] Reached target\ndebian login: \n-- offset 46\n"
    );

    let requests = server.requests();
    assert_eq!(
        requests[0]["params"],
        json!({"env": "dev", "file": "target.yaml"})
    );
    assert_eq!(requests[1]["params"], json!({"env": "dev"}));
    assert_eq!(requests[2]["params"], json!({"env": "dev", "keep": true}));
    assert_eq!(
        requests[3]["params"],
        json!({"env": "dev", "since": 10, "tail": 5})
    );
}

/// `SYSEMBLE_TARGET_EXITED` is new with these commands. It is not something
/// to wait on: it comes back at once, with exit code 78, and the emulator's
/// last lines — which arrive inside the message — are shown as they are.
#[test]
fn an_emulator_that_did_not_start_is_reported_at_once_with_its_last_lines() {
    let home = TempHome::new("target-exited");
    let message = "the emulator did not start: it exited at once\n--- last 1 line(s) of the \
                   emulator's standard error ---\nqemu-system-x86_64: Could not set up host \
                   forwarding rule 'tcp:127.0.0.1:2222-:22'";
    let server = common::FakeServer::start(home.path(), move |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(
                &id,
                "SYSEMBLE_TARGET_EXITED",
                message,
                Some("fix what the emulator complains about, then: sysemble target up dev --file target.yaml"),
            ),
        );
    });
    let started = Instant::now();
    let output = run(
        home.path(),
        &["target", "up", "dev", "--file", "target.yaml", "--json"],
        &[],
    );
    assert_eq!(
        exit_code(&output),
        i32::from(ErrorCode::SysembleTargetExited.exit_code()),
        "{}",
        stderr(&output)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(server.request_count(), 1);
    let value = one_json_object(&output);
    assert_eq!(value["error"]["code"], "SYSEMBLE_TARGET_EXITED");
    assert_eq!(value["error"]["retryable"], false);
    assert_eq!(value["error"]["message"], message);

    let plain = run(
        home.path(),
        &["target", "up", "dev", "--file", "target.yaml"],
        &[],
    );
    assert_eq!(exit_code(&plain), 78);
    assert!(
        stderr(&plain).contains("SYSEMBLE_TARGET_EXITED"),
        "{}",
        stderr(&plain)
    );
    assert!(
        stderr(&plain).contains("Could not set up host forwarding rule"),
        "{}",
        stderr(&plain)
    );
}

/// A workspace that has been archived answers `SYSEMBLE_PROTECTED` (M2
/// contract L12). The command line hands that back at once and in the
/// runtime's own words: it waits and asks again only for "the runtime is not
/// ready". (An earlier draft used `SYSEMBLE_NOT_READY` for an archived
/// workspace; on a real machine every such command then waited out the
/// connect timeout and reported the runtime as not ready.)
#[test]
fn an_archived_workspace_is_reported_at_once_and_in_its_own_words() {
    let home = TempHome::new("archived-passthrough");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(
                &id,
                "SYSEMBLE_PROTECTED",
                "workspace `dev` is archived: it was removed and only its checkpoints are kept; \
                 it cannot be started or changed",
                Some(
                    "start a new one from one of its checkpoints: sysemble env up --from \
                     dev:<checkpoint> --name <new-name>",
                ),
            ),
        );
    });
    let started = Instant::now();
    let output = run(home.path(), &["env", "checkpoint", "dev", "--json"], &[]);
    let elapsed = started.elapsed();
    assert_eq!(
        exit_code(&output),
        i32::from(ErrorCode::SysembleProtected.exit_code()),
        "{}",
        stderr(&output)
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "the answer must not be waited on: took {elapsed:?}"
    );
    assert_eq!(
        server.request_count(),
        1,
        "the request must not be repeated"
    );
    let value = one_json_object(&output);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "SYSEMBLE_PROTECTED");
    assert_eq!(value["error"]["retryable"], false);
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap()
            .contains("is archived"),
        "{value}"
    );
    assert!(
        value["error"]["next"]
            .as_str()
            .unwrap()
            .contains("env up --from dev:"),
        "{value}"
    );
}

// ---------------------------------------------------------------------------
// Item 10: no runtime, autostart interface
// ---------------------------------------------------------------------------

#[test]
fn no_autostart_fails_immediately() {
    let home = TempHome::new("no-autostart");
    let started = Instant::now();
    let output = run(
        home.path(),
        &["env", "list"],
        &[("SYSEMBLE_CONNECT_TIMEOUT", "15")],
    );
    assert_eq!(exit_code(&output), 65, "{}", stderr(&output));
    assert!(started.elapsed() < Duration::from_secs(2));
    let message = stderr(&output);
    assert!(message.contains("SYSEMBLE_APP_NOT_RUNNING"), "{message}");
    assert!(message.contains("next:"), "{message}");
}

/// An agent without the app gets the next step in one line, in its language,
/// in both output forms; saying it starts nothing.
#[test]
fn without_the_app_the_next_step_is_one_line_in_both_languages() {
    let home = TempHome::new("app-not-running-next");
    let expected = if cfg!(target_os = "linux") {
        [
            "open Sysemble from the desktop (set SYSEMBLE_APP to its path if it is installed \
             elsewhere), then retry",
            "先从桌面打开 Sysemble（装在别处时把 SYSEMBLE_APP 设成它的路径），再重试",
        ]
    } else {
        [
            "start the app with `open -a Sysemble` (set SYSEMBLE_APP to its path if it is \
             installed elsewhere), then retry",
            "先启动 App：`open -a Sysemble`（装在别处时把 SYSEMBLE_APP 设成它的路径），再重试",
        ]
    };
    for (lang, expected) in ["en", "zh"].into_iter().zip(expected) {
        let output = run(home.path(), &["--lang", lang, "env", "list"], &[]);
        assert_eq!(exit_code(&output), 65, "{}", stderr(&output));
        let message = stderr(&output);
        assert!(
            message
                .lines()
                .any(|line| line == format!("next: {expected}")),
            "{lang}: {message}"
        );

        let output = run(home.path(), &["--lang", lang, "env", "list", "--json"], &[]);
        assert_eq!(exit_code(&output), 65, "{}", stderr(&output));
        let value = one_json_object(&output);
        assert_eq!(value["error"]["code"], "SYSEMBLE_APP_NOT_RUNNING");
        assert_eq!(value["error"]["next"], expected, "{lang}");
    }
}

fn fake_open(home: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let open = bin.join("open");
    common::write_executable(
        &open,
        b"#!/bin/sh\n: > \"$SYSEMBLE_OPEN_MARKER\"\nprintf '%s\\n' \"$@\" > \"$SYSEMBLE_OPEN_ARGS\"\nexit 0\n",
    );
    let args = home.join("open-args.txt");
    let marker = home.join("open-marker");
    (bin, args, marker)
}

fn autostart_command(
    home: &Path,
    app: &Path,
    bin: &Path,
    args: &Path,
    marker: &Path,
    timeout: &str,
) -> Command {
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut command = Command::new(common::BIN);
    command
        .args(["env", "list"])
        .env("SYSEMBLE_HOME", home)
        .env("HOME", home)
        .env_remove("SYSEMBLE_NO_AUTOSTART")
        .env("SYSEMBLE_APP", app)
        .env("SYSEMBLE_CONNECT_TIMEOUT", timeout)
        .env("PATH", path)
        .env("SYSEMBLE_OPEN_ARGS", args)
        .env("SYSEMBLE_OPEN_MARKER", marker)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn wait_for_file(path: &Path) -> bool {
    for _ in 0..500 {
        if path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn autostart_runs_open_with_the_contract_command_and_then_succeeds() {
    let home = TempHome::new("autostart-ok");
    let app = home.join("Applications").join("Sysemble.app");
    std::fs::create_dir_all(&app).unwrap();
    let (bin, args, marker) = fake_open(home.path());

    let child = autostart_command(home.path(), &app, &bin, &args, &marker, "5")
        .spawn()
        .expect("spawn sysemble");
    assert!(wait_for_file(&marker), "the fake open was never called");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &empty_env_list()));
    });
    let output = child.wait_with_output().expect("wait sysemble");
    assert_eq!(
        exit_code(&output),
        0,
        "stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let recorded = std::fs::read_to_string(&args).expect("open arguments");
    let lines: Vec<&str> = recorded.lines().collect();
    assert_eq!(
        lines,
        [
            "-g",
            "-a",
            app.to_str().unwrap(),
            "--env",
            &format!("SYSEMBLE_HOME={}", home.path().display()),
            "--args",
            "--background"
        ],
        "the app launch command must forward SYSEMBLE_HOME (K15)"
    );
}

#[test]
fn symlinked_cli_autostart_finds_the_real_app_bundle() {
    let installed = if cfg!(target_os = "linux") {
        "/usr/lib/sysemble/bin/Sysemble"
    } else {
        "/Applications/Sysemble.app"
    };
    if Path::new(installed).exists() {
        eprintln!("skipping: a real {installed} would win the fallback");
        return;
    }
    for two_level in [false, true] {
        let home = TempHome::new(if two_level {
            "symlink-two-level"
        } else {
            "symlink-relative"
        });
        let app = home.path().join("X.app");
        let helpers = app.join("Contents/Helpers");
        std::fs::create_dir_all(&helpers).unwrap();
        let cli = helpers.join("sysemble");
        common::copy_executable(&cli, Path::new(common::BIN));
        let (open_bin, args, marker) = fake_open(home.path());
        let links = home.path().join("links");
        std::fs::create_dir_all(&links).unwrap();
        let link = links.join("sysemble");
        let relative = "../X.app/Contents/Helpers/sysemble";
        if two_level {
            let alias = links.join("alias");
            std::os::unix::fs::symlink(relative, &alias).unwrap();
            std::os::unix::fs::symlink("alias", &link).unwrap();
        } else {
            std::os::unix::fs::symlink(relative, &link).unwrap();
        }
        let path = format!(
            "{}:{}",
            open_bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let output = Command::new(&link)
            .args(["env", "list"])
            .env("HOME", home.path())
            .env("SYSEMBLE_HOME", home.path())
            .env_remove("SYSEMBLE_APP")
            .env_remove("SYSEMBLE_NO_AUTOSTART")
            .env("SYSEMBLE_CONNECT_TIMEOUT", "1")
            .env("PATH", path)
            .env("SYSEMBLE_OPEN_ARGS", &args)
            .env("SYSEMBLE_OPEN_MARKER", &marker)
            .output()
            .expect("run symlinked sysemble");
        assert_eq!(
            exit_code(&output),
            65,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(marker.exists(), "the fake open was never called");
        let recorded = std::fs::read_to_string(&args).expect("open arguments");
        let lines: Vec<&str> = recorded.lines().collect();
        assert_eq!(
            lines[2],
            std::fs::canonicalize(&app).unwrap().to_str().unwrap(),
            "the symlink must resolve to its real .app"
        );
    }
}

#[test]
fn explicit_sysemble_app_still_wins_over_the_enclosing_bundle() {
    let home = TempHome::new("explicit-app-priority");
    let app = home.path().join("Explicit.app");
    std::fs::create_dir_all(&app).unwrap();
    let (open_bin, args, marker) = fake_open(home.path());
    let path = format!(
        "{}:{}",
        open_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new(common::BIN)
        .args(["env", "list"])
        .env("HOME", home.path())
        .env("SYSEMBLE_HOME", home.path())
        .env("SYSEMBLE_APP", &app)
        .env_remove("SYSEMBLE_NO_AUTOSTART")
        .env("SYSEMBLE_CONNECT_TIMEOUT", "1")
        .env("PATH", path)
        .env("SYSEMBLE_OPEN_ARGS", &args)
        .env("SYSEMBLE_OPEN_MARKER", &marker)
        .output()
        .expect("run sysemble");
    assert_eq!(
        exit_code(&output),
        65,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let recorded = std::fs::read_to_string(&args).expect("open arguments");
    assert_eq!(
        recorded.lines().nth(2),
        Some(app.to_str().unwrap()),
        "{recorded}"
    );
}

#[test]
fn autostart_omits_env_when_sysemble_home_is_unset() {
    let home = TempHome::new("autostart-no-home");
    let app = home.join("Sysemble.app");
    std::fs::create_dir_all(&app).unwrap();
    let (bin, args, marker) = fake_open(home.path());
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new(common::BIN)
        .args(["env", "list"])
        .env("HOME", home.path())
        .env_remove("SYSEMBLE_HOME")
        .env_remove("SYSEMBLE_NO_AUTOSTART")
        .env("SYSEMBLE_APP", &app)
        .env("SYSEMBLE_CONNECT_TIMEOUT", "1")
        .env("PATH", path)
        .env("SYSEMBLE_OPEN_ARGS", &args)
        .env("SYSEMBLE_OPEN_MARKER", &marker)
        .output()
        .expect("run sysemble");
    assert_eq!(
        exit_code(&output),
        65,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(marker.exists(), "the fake open was never called");
    let recorded = std::fs::read_to_string(&args).expect("open arguments");
    let lines: Vec<&str> = recorded.lines().collect();
    assert_eq!(
        lines,
        ["-g", "-a", app.to_str().unwrap(), "--args", "--background"],
        "no --env may be passed when SYSEMBLE_HOME is unset"
    );
}

/// The app of a Linux package is a program, started by the command line itself:
/// with the way into the user's session, and with nothing of the caller's that
/// says which programs to use.
#[cfg(target_os = "linux")]
#[test]
fn the_app_of_a_linux_package_is_started_as_a_program_of_its_own() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempHome::new("autostart-program");
    let app = home.join("Sysemble");
    let told = home.join("told");
    std::fs::write(
        &app,
        format!(
            "#!/bin/sh\n{{ echo \"$@\"; pwd; cut -d' ' -f5,6 /proc/$$/stat; echo $$; env; }} > {0}.part\nmv {0}.part {0}\n",
            told.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
    let run = |display: &str| {
        Command::new(common::BIN)
            .args(["env", "list"])
            .env("HOME", home.path())
            .env("SYSEMBLE_HOME", home.path())
            .env_remove("SYSEMBLE_NO_AUTOSTART")
            .env_remove("WAYLAND_DISPLAY")
            .env("DISPLAY", display)
            .env("SYSEMBLE_APP", &app)
            .env("SYSEMBLE_CONNECT_TIMEOUT", "2")
            .env("SYSEMBLE_VM_HELPER", "/tmp/not-the-helper")
            .env("LD_LIBRARY_PATH", "/tmp/not-the-libraries")
            .output()
            .expect("run sysemble")
    };
    let output = run("");
    assert_eq!(exit_code(&output), 65);
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("needs a graphical session"), "{message}");
    assert!(!told.exists(), "it was started all the same");

    let output = run(":77");
    assert_eq!(exit_code(&output), 65);
    let told = std::fs::read_to_string(&told).expect("it was never started");
    let lines: Vec<&str> = told.lines().collect();
    assert_eq!(lines[..2], ["--background", "/"]);
    // It leads a process group and a session of its own.
    assert_eq!(lines[2], format!("{0} {0}", lines[3]));
    let environment = &lines[4..];
    assert!(environment.contains(&"DISPLAY=:77"), "{told}");
    assert!(
        environment.contains(&format!("SYSEMBLE_HOME={}", home.path().display()).as_str()),
        "{told}"
    );
    for foreign in ["SYSEMBLE_VM_HELPER", "LD_LIBRARY_PATH", "SYSEMBLE_APP"] {
        assert!(!told.contains(foreign), "{told}");
    }
    let path = environment.iter().find(|line| line.starts_with("PATH="));
    assert_eq!(
        path,
        Some(&"PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
    );
}

#[test]
fn autostart_that_never_comes_up_reports_app_not_running() {
    let home = TempHome::new("autostart-timeout");
    let app = home.join("Sysemble.app");
    std::fs::create_dir_all(&app).unwrap();
    let (bin, args, marker) = fake_open(home.path());
    let started = Instant::now();
    let output = autostart_command(home.path(), &app, &bin, &args, &marker, "1")
        .output()
        .expect("run sysemble");
    assert_eq!(
        exit_code(&output),
        65,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the total deadline must cover the launch and the polling"
    );
    assert!(marker.exists(), "the fake open was never called");
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("SYSEMBLE_APP_NOT_RUNNING"), "{message}");
}

// ---------------------------------------------------------------------------
// Item 11: `--wait`
// ---------------------------------------------------------------------------

const JOB: &str = "j0123456789";

fn diff_result() -> Value {
    json!({"job": JOB, "from": "c1", "to": "c2"})
}

fn wait_result() -> Value {
    json!({
        "job": JOB,
        "state": "succeeded",
        "exit_code": 0,
        "result": {"files": {"added": ["a"], "removed": [], "modified": []}}
    })
}

#[test]
fn long_running_without_wait_prints_the_job_and_how_to_query_it() {
    let home = TempHome::new("wait-none");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &diff_result()));
    });
    let output = run(home.path(), &["env", "diff"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains(JOB), "{text}");
    assert!(text.contains(&format!("sysemble job wait {JOB}")), "{text}");
    assert_eq!(server.request_count(), 1);
}

#[test]
fn wait_waits_for_the_job_and_prints_its_result() {
    let home = TempHome::new("wait-ok");
    let server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(stream, &result_frame(&id, &diff_result()));
        } else {
            send_frame(stream, &result_frame(&id, &wait_result()));
        }
    });
    let output = run(home.path(), &["env", "diff", "--wait=5"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["method"], "env.diff");
    assert_eq!(requests[1]["method"], "job.wait");
    assert_eq!(requests[1]["params"]["job"], JOB);
    assert_eq!(requests[1]["params"]["timeout_s"], 5);
    let text = stdout(&output);
    assert!(text.contains("succeeded"), "{text}");
}

#[test]
fn wait_without_a_value_omits_the_timeout() {
    let home = TempHome::new("wait-default");
    let server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(stream, &result_frame(&id, &diff_result()));
        } else {
            send_frame(stream, &result_frame(&id, &wait_result()));
        }
    });
    let output = run(home.path(), &["env", "diff", "--wait"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let requests = server.requests();
    assert!(
        requests[1]["params"].get("timeout_s").is_none(),
        "wait without a value should use the runtime's default: {}",
        requests[1]["params"]
    );
}

#[test]
fn wait_timeout_keeps_the_job_and_does_not_cancel_it() {
    let home = TempHome::new("wait-timeout");
    let server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(stream, &result_frame(&id, &diff_result()));
        } else {
            send_frame(
                stream,
                &error_frame(&id, "SYSEMBLE_TIMEOUT", "still running", None),
            );
        }
    });
    let output = run(home.path(), &["env", "diff", "--wait=1"], &[]);
    assert_eq!(exit_code(&output), 70, "{}", stderr(&output));
    let text = stderr(&output);
    assert!(text.contains("SYSEMBLE_TIMEOUT"), "{text}");
    assert!(text.contains(JOB), "the job id must be reported:\n{text}");
    assert!(
        text.contains(&format!("sysemble job status {JOB}")),
        "the next step must be reported:\n{text}"
    );
    assert_eq!(server.request_count(), 2, "timeout must not cancel the job");
}

// ---------------------------------------------------------------------------
// Item 12: `--json` is exactly one object
// ---------------------------------------------------------------------------

#[test]
fn json_success_is_exactly_one_object() {
    let home = TempHome::new("json-success");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &empty_env_list()));
    });
    let output = run(home.path(), &["env", "list", "--json"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(output.stderr.is_empty(), "success JSON wrote stderr");
    let value = one_json_object(&output);
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["envs"], json!([]));
    assert_eq!(value["warnings"], json!([]));
    assert_eq!(value["job"], Value::Null);
}

#[test]
fn json_failure_is_exactly_one_object() {
    let home = TempHome::new("json-failure");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(
                &id,
                "SYSEMBLE_NOT_FOUND",
                "no such workspace",
                Some("sysemble env list"),
            ),
        );
    });
    let output = run(home.path(), &["env", "inspect", "--json"], &[]);
    assert_eq!(exit_code(&output), 68, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "SYSEMBLE_NOT_FOUND");
    assert_eq!(value["error"]["message"], "no such workspace");
    assert_eq!(value["error"]["retryable"], false);
    assert_eq!(value["error"]["next"], "sysemble env list");
}

// ---------------------------------------------------------------------------
// Item 13: client information
// ---------------------------------------------------------------------------

#[test]
fn client_info_is_sent_and_actor_is_not() {
    let home = TempHome::new("client-info");
    let work = home.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &empty_env_list()));
    });
    let mut command = common::cli_command(
        home.path(),
        &["env", "list"],
        &[
            ("SYSEMBLE_SESSION", "s-42"),
            ("SYSEMBLE_AGENT", "claude-code"),
        ],
    );
    command.current_dir(&work);
    let output = command.output().expect("run sysemble");
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let request = &server.requests()[0];
    assert_eq!(request["v"], 11);
    assert_eq!(request["method"], "env.list");
    // Protocol 8: the language goes with every request; English by default.
    assert_eq!(request["client"]["lang"], "en");
    assert!(request["id"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(request["client"]["cli"], VERSION);
    assert_eq!(request["client"]["session"], "s-42");
    assert_eq!(request["client"]["agent"], "claude-code");
    let expected_cwd = std::fs::canonicalize(&work).unwrap();
    assert_eq!(
        request["client"]["cwd"],
        expected_cwd.to_string_lossy().into_owned()
    );
    assert!(
        request["client"].get("actor").is_none(),
        "the client must not send actor: {}",
        request["client"]
    );
}

// ---------------------------------------------------------------------------
// Item 14: `skill`
// ---------------------------------------------------------------------------

#[test]
fn skill_has_the_contract_markers_conventions_and_every_method() {
    let home = TempHome::new("skill");
    let output = run(home.path(), &["skill"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    let first = text.lines().next().unwrap_or_default();
    assert_eq!(first, format!("sysemble skill v{VERSION}"));
    assert_eq!(text.lines().last(), Some("<!-- sysemble-skill-end -->"));
    for convention in [
        "Do a set of actions in one turn",
        "Use the cheapest observation",
        "Wait for conditions, not for time",
        "An acknowledgement is not a result",
        "When stuck, recover in place",
        "A person taking over is a hard stop",
        "Finish.",
        "## When to use Sysemble",
    ] {
        assert!(text.contains(convention), "skill misses `{convention}`");
    }
    assert!(
        !sysemble_api::i18n::has_chinese(&text),
        "the English guide has Chinese in it"
    );
    for spec in METHODS.iter().filter(|spec| spec.cli.is_some()) {
        assert!(
            text.contains(&format!("## `{}`", spec.name)),
            "skill misses method `{}`",
            spec.name
        );
    }

    // The same guide in Chinese, by the environment.
    let output = run(home.path(), &["skill"], &[("SYSEMBLE_LANG", "zh")]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    assert_eq!(
        text.lines().next().unwrap_or_default(),
        format!("sysemble skill v{VERSION}")
    );
    assert_eq!(text.lines().last(), Some("<!-- sysemble-skill-end -->"));
    for convention in [
        "一轮做完一组动作",
        "最便宜的观察",
        "等条件，不等时间",
        "动作回执不等于结果",
        "卡住时在原地恢复",
        "人接管就是硬停",
        "收尾",
        "## 什么时候用 Sysemble",
    ] {
        assert!(text.contains(convention), "skill misses `{convention}`");
    }
}

#[test]
fn the_language_comes_from_the_flag_the_environment_the_setting_then_english() {
    let home = TempHome::new("language-order");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &empty_env_list()));
    });
    let lang_of = |args: &[&str], envs: &[(&str, &str)]| {
        let output = run(home.path(), args, envs);
        assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
        server.requests().last().unwrap()["client"]["lang"].clone()
    };
    assert_eq!(lang_of(&["env", "list"], &[]), "en");
    let set = run(home.path(), &["config", "set", "language", "zh"], &[]);
    assert_eq!(exit_code(&set), 0, "{}", stderr(&set));
    assert_eq!(lang_of(&["env", "list"], &[]), "zh");
    assert_eq!(lang_of(&["env", "list"], &[("SYSEMBLE_LANG", "en")]), "en");
    assert_eq!(
        lang_of(&["env", "list", "--lang", "en"], &[("SYSEMBLE_LANG", "zh")]),
        "en"
    );
    // A value that is not a language is ignored where it was found.
    assert_eq!(lang_of(&["env", "list"], &[("SYSEMBLE_LANG", "fr")]), "zh");
    let unset = run(home.path(), &["config", "unset", "language"], &[]);
    assert_eq!(exit_code(&unset), 0, "{}", stderr(&unset));
    assert_eq!(lang_of(&["env", "list"], &[]), "en");

    // `--lang` after `--` belongs to the remote command.
    let output = run(
        home.path(),
        &["env", "exec", "--json", "--", "tool", "--lang", "zh"],
        &[],
    );
    let request = server.requests().last().unwrap().clone();
    assert_eq!(request["client"]["lang"], "en", "{}", stderr(&output));
    assert_eq!(request["params"]["argv"], json!(["tool", "--lang", "zh"]));

    // A language the tool does not know is a usage error, before any request.
    let before = server.request_count();
    let output = run(home.path(), &["--lang", "es", "env", "list"], &[]);
    assert_eq!(exit_code(&output), 2, "{}", stderr(&output));
    assert_eq!(server.request_count(), before);
}

// ---------------------------------------------------------------------------
// Item 15: `doctor` (per-check pass/fail is unit-tested; this is the real run)
// ---------------------------------------------------------------------------

#[test]
fn doctor_failure_is_one_object_with_all_checks() {
    let home = TempHome::new("doctor");
    let output = run(home.path(), &["doctor", "--json"], &[]);
    // A fresh temporary home always misses the base image and the socket, so
    // at least two checks fail.
    assert_eq!(exit_code(&output), 71, "stderr:\n{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "SYSEMBLE_HOST_UNSUPPORTED");
    assert_eq!(value["error"]["retryable"], false);
    let message = value["error"]["message"].as_str().unwrap();
    assert!(message.contains("base-image"), "{message}");
    assert!(message.contains("socket"), "{message}");
    let checks = value["data"]["checks"].as_array().expect("checks array");
    assert_eq!(checks.len(), 7, "expected seven local checks: {checks:?}");
    for check in checks {
        assert!(check["name"].is_string());
        assert!(check["ok"].is_boolean());
        assert!(check["detail"].is_string());
    }
    assert_eq!(value["data"]["passed"], false);
    assert!(value["data"]["runtime"]["available"].is_boolean());
}

#[test]
fn version_without_a_runtime_is_not_an_error() {
    let home = TempHome::new("version-offline");
    let output = run(home.path(), &["version"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("sysemble"), "{text}");
    assert!(text.contains("runtime: not running"), "{text}");
    assert!(output.stderr.is_empty());
}

#[test]
fn version_reports_the_runtime_when_it_is_running() {
    let home = TempHome::new("version-online");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &result_frame(
                &id,
                &json!({"protocol": 11, "app_version": "9.9.9", "ready": true}),
            ),
        );
    });
    let output = run(home.path(), &["version"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("9.9.9"), "{text}");
    assert!(text.contains("ready"), "{text}");

    let json_output = run(home.path(), &["version", "--json"], &[]);
    let value = one_json_object(&json_output);
    assert_eq!(value["data"]["runtime"]["app_version"], "9.9.9");
    assert_eq!(value["data"]["runtime"]["ready"], true);
}

// ---------------------------------------------------------------------------
// Item 17: malformed peer behaviour becomes SYSEMBLE_INTERNAL
// ---------------------------------------------------------------------------

fn assert_internal(output: &std::process::Output) {
    assert_eq!(exit_code(output), 79, "{}", stderr(output));
    assert!(
        stderr(output).contains("SYSEMBLE_INTERNAL"),
        "{}",
        stderr(output)
    );
    assert!(!stderr(output).contains("panicked"));
}

#[test]
fn peer_closing_before_the_result_is_internal() {
    let home = TempHome::new("peer-close");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &event_frame(&id, "stdout", "partial"));
        // Drop the stream without a result.
    });
    let output = run(home.path(), &["env", "exec", "--", "true"], &[]);
    assert_internal(&output);
}

#[test]
fn non_json_reply_is_internal() {
    let home = TempHome::new("peer-garbage");
    let _server = common::FakeServer::start(home.path(), |_, _request, stream| {
        send_raw(stream, b"this is not json\n");
    });
    let output = run(home.path(), &["env", "list"], &[]);
    assert_internal(&output);
}

#[test]
fn reply_for_another_request_id_is_internal() {
    let home = TempHome::new("peer-wrong-id");
    let _server = common::FakeServer::start(home.path(), |_, _request, stream| {
        send_frame(stream, &result_frame("someone-else", &empty_env_list()));
    });
    let output = run(home.path(), &["env", "list"], &[]);
    assert_internal(&output);
}

// ---------------------------------------------------------------------------
// Item 9 (contract K4): an omitted `[N]` is simply not sent
// ---------------------------------------------------------------------------

#[test]
fn omitted_workspace_selector_is_not_sent() {
    let home = TempHome::new("selector");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &json!({})));
    });
    let output = run(home.path(), &["env", "inspect"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(
        server.requests()[0]["params"].get("env").is_none(),
        "the client must not choose a workspace: {}",
        server.requests()[0]["params"]
    );
    drop(server);

    let explicit = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &json!({})));
    });
    let output = run(home.path(), &["env", "inspect", "dev"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(explicit.requests()[0]["params"]["env"], "dev");
    drop(explicit);
}

#[test]
fn unimplemented_method_is_reported_with_exit_79() {
    for json in [false, true] {
        let home = TempHome::new(if json {
            "unimplemented-json"
        } else {
            "unimplemented-text"
        });
        let _server = common::FakeServer::start(home.path(), |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(
                stream,
                &error_frame(
                    &id,
                    "SYSEMBLE_INTERNAL",
                    "not implemented in this build: env.diff",
                    None,
                ),
            );
        });
        let args: &[&str] = if json {
            &["env", "diff", "--json"]
        } else {
            &["env", "diff"]
        };
        let output = run(home.path(), args, &[]);
        assert_eq!(exit_code(&output), 79, "{}", stderr(&output));
        if json {
            let value = one_json_object(&output);
            assert_eq!(value["error"]["code"], "SYSEMBLE_INTERNAL");
            assert!(value["error"]["message"]
                .as_str()
                .unwrap()
                .contains("not implemented in this build"));
        } else {
            let text = stderr(&output);
            assert!(text.contains("SYSEMBLE_INTERNAL"), "{text}");
            assert!(text.contains("not implemented in this build"), "{text}");
            assert!(text.contains("retryable: no"), "{text}");
        }
    }
}

#[test]
fn oversized_event_is_forwarded_intact() {
    let home = TempHome::new("oversized-event");
    let payload = "z".repeat(100 * 1024);
    let expected = payload.clone();
    let _server = common::FakeServer::start(home.path(), move |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &event_frame(&id, "stdout", &payload));
        send_frame(stream, &result_frame(&id, &exec_result(0)));
    });
    let output = run(home.path(), &["env", "exec", "--", "yes"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(output.stdout, expected.as_bytes());
    assert!(output.stderr.is_empty());
}

#[test]
fn autostart_that_answers_not_ready_forever_reports_app_not_running() {
    let home = TempHome::new("autostart-not-ready");
    let app = home.join("Sysemble.app");
    std::fs::create_dir_all(&app).unwrap();
    let (bin, args, marker) = fake_open(home.path());
    let child = autostart_command(home.path(), &app, &bin, &args, &marker, "1")
        .spawn()
        .expect("spawn sysemble");
    assert!(wait_for_file(&marker), "the fake open was never called");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_NOT_READY", "still restoring", None),
        );
    });
    let output = child.wait_with_output().expect("wait sysemble");
    assert_eq!(
        exit_code(&output),
        65,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(
        message.contains("SYSEMBLE_APP_NOT_RUNNING"),
        "an app we launched that never becomes ready is APP_NOT_RUNNING:\n{message}"
    );
}

// ---------------------------------------------------------------------------
// M1-7b / K14 additions
// ---------------------------------------------------------------------------

use sysemble_api::REQUEST_LINE_MAX_BYTES;

#[test]
fn defaults_are_not_sent_on_the_wire() {
    let home = TempHome::new("no-defaults-wire");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &result_frame(
                &id,
                &json!({"records": [], "matched": 0, "returned": 0, "truncated": false}),
            ),
        );
    });
    let output = run(home.path(), &["history", "--json"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let params = &server.requests()[0]["params"];
    assert!(
        params.get("limit").is_none(),
        "the documented default must not be sent: {params}"
    );
    assert_eq!(params, &json!({}));
}

#[test]
fn wait_timeout_json_carries_the_job_without_cancelling_it() {
    let home = TempHome::new("wait-timeout-json");
    let server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(stream, &result_frame(&id, &diff_result()));
        } else {
            send_frame(
                stream,
                &error_frame(&id, "SYSEMBLE_TIMEOUT", "still running", None),
            );
        }
    });
    let output = run(home.path(), &["env", "diff", "--json", "--wait=1"], &[]);
    assert_eq!(exit_code(&output), 70, "stderr:\n{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "SYSEMBLE_TIMEOUT");
    assert_eq!(value["job"], JOB);
    assert!(value.get("data").is_none(), "only doctor may carry data");
    let message = value["error"]["message"].as_str().unwrap();
    let next = value["error"]["next"].as_str().unwrap();
    assert!(message.contains(JOB), "{message}");
    assert!(
        next.contains(&format!("sysemble job status {JOB}")),
        "{next}"
    );
    assert_eq!(server.request_count(), 2);
}

#[test]
fn progress_goes_to_stderr_in_text_and_is_ignored_in_json() {
    let home = TempHome::new("progress-text");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &event_frame(&id, "progress", "step 1/2"));
        send_frame(stream, &event_frame(&id, "stdout", "hello"));
        send_frame(stream, &event_frame(&id, "stderr", "err"));
        send_frame(stream, &result_frame(&id, &exec_result(0)));
    });
    let output = run(home.path(), &["env", "exec", "--", "true"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(stdout(&output), "hello");
    let err = stderr(&output);
    assert!(err.contains("progress: step 1/2"), "{err}");
    assert!(err.contains("err"), "{err}");

    let json_home = TempHome::new("progress-json");
    let json_server = common::FakeServer::start(json_home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &event_frame(&id, "progress", "step 1/2"));
        send_frame(stream, &event_frame(&id, "stdout", "hello"));
        send_frame(stream, &event_frame(&id, "stderr", "err"));
        send_frame(stream, &result_frame(&id, &exec_result(0)));
    });
    let output = run(
        json_home.path(),
        &["env", "exec", "--json", "--", "true"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["data"]["stdout"], "hello");
    assert_eq!(value["data"]["stderr"], "err");
    assert!(
        !stdout(&output).contains("step 1/2"),
        "JSON mode must ignore progress events"
    );
    assert_eq!(json_server.request_count(), 1);
}

#[test]
fn oversized_request_is_rejected_before_it_is_sent() {
    let home = TempHome::new("request-limit");
    let script = home.join("huge.sh");
    std::fs::write(&script, "a".repeat(2 * REQUEST_LINE_MAX_BYTES)).unwrap();
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &result_frame(&id, &json!({"steps": [], "failed": false})),
        );
    });
    let path = script.to_string_lossy().into_owned();
    let output = run(home.path(), &["env", "run", &path], &[]);
    assert_eq!(exit_code(&output), 64, "stderr:\n{}", stderr(&output));
    let message = stderr(&output);
    assert!(message.contains("exceeds"), "{message}");
    assert!(
        message.contains(&REQUEST_LINE_MAX_BYTES.to_string()),
        "the message must name the limit: {message}"
    );
    assert_eq!(
        server.request_count(),
        0,
        "an oversized request must not reach the socket"
    );

    let json_output = run(home.path(), &["env", "run", "--json", &path], &[]);
    assert_eq!(exit_code(&json_output), 64);
    let value = one_json_object(&json_output);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT");
}

#[test]
fn missing_sysemble_app_is_reported_without_fallback() {
    let home = TempHome::new("app-missing");
    let missing = home.join("Nowhere.app");
    let (bin, args, marker) = fake_open(home.path());
    let output = autostart_command(home.path(), &missing, &bin, &args, &marker, "5")
        .output()
        .expect("run sysemble");
    assert_eq!(
        exit_code(&output),
        65,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("SYSEMBLE_APP"), "{message}");
    assert!(message.contains(missing.to_str().unwrap()), "{message}");
    assert!(message.contains("does not exist"), "{message}");
    assert!(
        !marker.exists(),
        "a missing SYSEMBLE_APP must not fall back to another bundle"
    );
}

#[test]
fn help_works_for_new_commands_and_keeps_old_topics() {
    let home = TempHome::new("help-topics");
    for spec in METHODS.iter().filter(|spec| spec.cli.is_some()) {
        let path = spec.cli.unwrap();
        let mut args = vec!["help".to_string()];
        args.extend(path.split(' ').map(str::to_string));
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = run(home.path(), &refs, &[]);
        assert_eq!(
            exit_code(&output),
            0,
            "help {path} failed: {}",
            stderr(&output)
        );
        assert!(
            stdout(&output).contains(&format!("usage: sysemble {path}")),
            "help {path} is not the registry help:\n{}",
            stdout(&output)
        );
    }

    let group = run(home.path(), &["help", "job"], &[]);
    assert_eq!(exit_code(&group), 0);
    assert!(stdout(&group).contains("sysemble job list"));

    for (args, expected) in [
        (vec!["help", "env", "up"], "usage: sysemble env up"),
        (
            vec!["env", "status", "--help"],
            "usage: sysemble env status",
        ),
    ] {
        let output = run(home.path(), &args, &[]);
        assert_eq!(exit_code(&output), 0, "args {args:?}: {}", stderr(&output));
        let text = stdout(&output);
        assert!(text.contains(expected), "args {args:?}:\n{text}");
        assert!(!text.contains("--image-dir"), "args {args:?}:\n{text}");
    }

    for (topic, expected) in [
        ("validate", "sysemble validate"),
        ("plan", "sysemble plan"),
        ("env", "sysemble env"),
        ("skill", "sysemble skill"),
    ] {
        let output = run(home.path(), &["help", topic], &[]);
        assert_eq!(exit_code(&output), 0, "help {topic}: {}", stderr(&output));
        assert!(
            stdout(&output).contains(expected),
            "help {topic}:\n{}",
            stdout(&output)
        );
    }

    let unknown = run(home.path(), &["help", "frobnicate"], &[]);
    assert_eq!(exit_code(&unknown), 2);
}

#[test]
fn help_and_config_outputs_switch_to_chinese_with_the_language_flag() {
    let home = TempHome::new("help-config-zh");
    for (args, expected) in [
        (
            vec!["--lang", "zh", "--help"],
            "用法：sysemble <命令> [选项]",
        ),
        (
            vec!["--lang", "zh", "env", "--help"],
            "用法：sysemble env <子命令>",
        ),
        (vec!["--lang", "zh", "env", "up", "--help"], "参数："),
        (
            vec!["--lang", "zh", "version", "--help"],
            "打印命令行的版本",
        ),
        (vec!["--lang", "zh", "skill", "--help"], "打印由方法登记表"),
        (
            vec!["--lang", "zh", "config", "--help"],
            "查看或修改命令行的设置",
        ),
        (
            vec!["--lang", "zh", "validate", "--help"],
            "解析一个构建规格",
        ),
        (
            vec!["--lang", "zh", "plan", "--help"],
            "把构建规格解析成构建计划",
        ),
        (
            vec!["--lang", "zh", "stages", "--help"],
            "用法：sysemble <命令> [参数]",
        ),
    ] {
        let output = run(home.path(), &args, &[]);
        assert_eq!(exit_code(&output), 0, "{args:?}: {}", stderr(&output));
        let text = stdout(&output);
        assert!(text.contains(expected), "{args:?}:\n{text}");
        for english in [
            "usage: sysemble",
            "global options:",
            "arguments:",
            "exit codes:",
            "retryable:",
        ] {
            assert!(!text.contains(english), "{args:?} has `{english}`:\n{text}");
        }
    }

    let show = run(home.path(), &["--lang", "zh", "config"], &[]);
    assert_eq!(exit_code(&show), 0, "{}", stderr(&show));
    let text = stdout(&show);
    assert!(text.contains("语言："), "{text}");
    assert!(text.contains("设置："), "{text}");
    assert!(text.contains("没有设置；英文是默认"), "{text}");
    assert!(text.contains("文件："), "{text}");
    for english in ["language:", "setting:", "file:"] {
        assert!(!text.contains(english), "{text}");
    }

    let set = run(
        home.path(),
        &["--lang", "zh", "config", "set", "language", "zh"],
        &[],
    );
    assert_eq!(exit_code(&set), 0, "{}", stderr(&set));
    let text = stdout(&set);
    assert!(text.contains("写入了"), "{text}");
    assert!(!text.contains("wrote"), "{text}");
    assert!(text.contains("来自设置"), "{text}");

    let env = run(
        home.path(),
        &["--lang", "zh", "config"],
        &[("SYSEMBLE_LANG", "en")],
    );
    assert_eq!(exit_code(&env), 0, "{}", stderr(&env));
    let text = stdout(&env);
    assert!(text.contains("来自环境变量"), "{text}");
    assert!(text.contains("提示："), "{text}");
    assert!(text.contains("SYSEMBLE_LANG 已设置"), "{text}");
    assert!(!text.contains("note:"), "{text}");

    let ignored = run(
        home.path(),
        &["--lang", "zh", "config"],
        &[("SYSEMBLE_LANG", "fr")],
    );
    assert_eq!(exit_code(&ignored), 0, "{}", stderr(&ignored));
    let text = stdout(&ignored);
    assert!(text.contains("忽略："), "{text}");
    assert!(text.contains("不是已知语言"), "{text}");
    assert!(!text.contains("ignored:"), "{text}");
}

#[test]
fn retryable_is_derived_from_the_error_code_only() {
    let home = TempHome::new("retryable-code");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        // Deliberately inconsistent with SYSEMBLE_NOT_FOUND's real retryability.
        send_frame(
            stream,
            &json!({
                "id": id,
                "error": {
                    "code": "SYSEMBLE_NOT_FOUND",
                    "message": "missing",
                    "retryable": true,
                    "next": null
                }
            }),
        );
    });
    let text = run(home.path(), &["env", "list"], &[]);
    assert_eq!(exit_code(&text), 68);
    assert!(stderr(&text).contains("retryable: no"), "{}", stderr(&text));

    let json_output = run(home.path(), &["env", "list", "--json"], &[]);
    assert_eq!(exit_code(&json_output), 68);
    assert_eq!(one_json_object(&json_output)["error"]["retryable"], false);
}

#[test]
fn json_ok_matches_the_exit_code_on_every_path() {
    // Each case: home, args, extra env, expected exit, and whether this is the
    // `env exec` exception (delivered command, remote exit code).
    type Case = (
        TempHome,
        Vec<String>,
        Vec<(&'static str, &'static str)>,
        i32,
        bool,
    );
    let cases: Vec<Case> = vec![
        (
            TempHome::new("invariant-version"),
            vec!["version".to_string(), "--json".to_string()],
            Vec::new(),
            0,
            false,
        ),
        (
            TempHome::new("invariant-skill"),
            vec!["skill".to_string(), "--json".to_string()],
            Vec::new(),
            0,
            false,
        ),
        (
            TempHome::new("invariant-invalid"),
            vec![
                "--json".to_string(),
                "env".to_string(),
                "list".to_string(),
                "--bogus".to_string(),
            ],
            Vec::new(),
            64,
            false,
        ),
        (
            TempHome::new("invariant-doctor"),
            vec!["doctor".to_string(), "--json".to_string()],
            Vec::new(),
            71,
            false,
        ),
    ];

    let run_case = |home: TempHome,
                    args: Vec<String>,
                    envs: Vec<(&str, &str)>,
                    expected_exit: i32,
                    exec_exception: bool| {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = run(home.path(), &refs, &envs);
        assert_eq!(
            exit_code(&output),
            expected_exit,
            "{args:?}: {}",
            stderr(&output)
        );
        let value = one_json_object(&output);
        let ok = value["ok"].as_bool().expect("ok is a boolean");
        if exec_exception {
            assert!(ok, "{args:?}: env exec delivery must be ok:true");
        } else {
            assert_eq!(
                ok,
                expected_exit == 0,
                "{args:?}: ok must match the exit code ({}): {value}",
                expected_exit
            );
        }
        if !ok {
            assert!(value["error"]["code"].is_string(), "{value}");
            assert!(
                value["job"].is_null() || value.get("job").is_none() || args[0] == "env",
                "only --wait timeouts carry a job on failure: {value}"
            );
            assert!(
                value.get("data").is_none() || args[0] == "doctor",
                "only doctor may carry data on failure: {value}"
            );
        }
    };

    for (home, args, envs, exit, exception) in cases {
        run_case(home, args, envs, exit, exception);
    }

    // Success through a fake runtime.
    let home = TempHome::new("invariant-list");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &empty_env_list()));
    });
    run_case(
        home,
        vec!["env".to_string(), "list".to_string(), "--json".to_string()],
        Vec::new(),
        0,
        false,
    );

    // Runtime error.
    let home = TempHome::new("invariant-error");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_NOT_FOUND", "missing", None),
        );
    });
    run_case(
        home,
        vec![
            "env".to_string(),
            "inspect".to_string(),
            "--json".to_string(),
        ],
        Vec::new(),
        68,
        false,
    );

    // Hard stop.
    let home = TempHome::new("invariant-hard-stop");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_USER_IN_CONTROL", "user", None),
        );
    });
    run_case(
        home,
        vec!["env".to_string(), "list".to_string(), "--json".to_string()],
        Vec::new(),
        66,
        false,
    );

    // --wait timeout, which is allowed to carry the job id.
    let home = TempHome::new("invariant-wait-timeout");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(stream, &result_frame(&id, &diff_result()));
        } else {
            send_frame(
                stream,
                &error_frame(&id, "SYSEMBLE_TIMEOUT", "still running", None),
            );
        }
    });
    run_case(
        home,
        vec![
            "env".to_string(),
            "diff".to_string(),
            "--json".to_string(),
            "--wait=1".to_string(),
        ],
        Vec::new(),
        70,
        false,
    );

    // `env exec` delivery with a non-zero remote exit code is the exception.
    let home = TempHome::new("invariant-exec-ok");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &exec_result(3)));
    });
    run_case(
        home,
        vec![
            "env".to_string(),
            "exec".to_string(),
            "--json".to_string(),
            "--".to_string(),
            "false".to_string(),
        ],
        Vec::new(),
        3,
        true,
    );

    // Not-ready at the deadline.
    let home = TempHome::new("invariant-not-ready");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_NOT_READY", "restoring", None),
        );
    });
    run_case(
        home,
        vec!["env".to_string(), "list".to_string(), "--json".to_string()],
        vec![("SYSEMBLE_CONNECT_TIMEOUT", "0")],
        65,
        false,
    );

    // Malformed reply.
    let home = TempHome::new("invariant-malformed");
    let _server = common::FakeServer::start(home.path(), |_, _request, stream| {
        send_raw(stream, b"not json\n");
    });
    run_case(
        home,
        vec!["env".to_string(), "list".to_string(), "--json".to_string()],
        Vec::new(),
        79,
        false,
    );

    // `env exec` tool error is a normal failure.
    let home = TempHome::new("invariant-exec-error");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_GUEST_UNREACHABLE", "no guest", None),
        );
    });
    run_case(
        home,
        vec![
            "env".to_string(),
            "exec".to_string(),
            "--json".to_string(),
            "--".to_string(),
            "true".to_string(),
        ],
        Vec::new(),
        72,
        false,
    );
}

// ---------------------------------------------------------------------------
// M1-14: runtime doctor merge and gc presentation
// ---------------------------------------------------------------------------

#[test]
fn doctor_merges_local_and_runtime_checks_without_duplicates() {
    let home = TempHome::new("doctor-runtime-half");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({"protocol": 11, "app_version": "9.9.9", "ready": true}),
                ),
            );
        } else {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({"checks": [
                        {"name": "runtime-helper", "ok": false, "detail": "no entitlement"},
                        {"name": "runtime-oplog", "ok": true, "detail": "ok"}
                    ]}),
                ),
            );
        }
    });
    let output = run(home.path(), &["doctor", "--json"], &[]);
    assert_eq!(exit_code(&output), 71, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "SYSEMBLE_HOST_UNSUPPORTED");
    let message = value["error"]["message"].as_str().unwrap();
    assert!(message.contains("runtime-helper"), "{message}");
    let checks = value["data"]["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 7);
    assert_eq!(
        value["data"]["runtime"]["checks"].as_array().unwrap().len(),
        2
    );
    assert_eq!(value["data"]["runtime"]["available"], true);

    let mut names: Vec<String> = value["data"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .chain(value["data"]["runtime"]["checks"].as_array().unwrap())
        .map(|check| check["name"].as_str().unwrap().to_string())
        .collect();
    let count = names.len();
    names.sort();
    names.dedup();
    assert_eq!(count, names.len(), "doctor check names must be unique");
    assert!(names.iter().any(|name| name == "runtime-helper"));
    assert!(names.iter().any(|name| !name.starts_with("runtime-")));

    // Text mode shows the same two halves; the runtime check fails and the
    // local checks do too in a fresh temporary home.
    let text_home = TempHome::new("doctor-runtime-half-text");
    let _text_server = common::FakeServer::start(text_home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({"protocol": 11, "app_version": "9.9.9", "ready": true}),
                ),
            );
        } else {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({"checks": [
                        {"name": "runtime-helper", "ok": false, "detail": "no entitlement"}
                    ]}),
                ),
            );
        }
    });
    let text = run(text_home.path(), &["doctor"], &[]);
    assert_eq!(exit_code(&text), 71, "{}", stderr(&text));
    let printed = stdout(&text);
    assert!(printed.contains("runtime-helper"), "{printed}");
    assert!(printed.contains("FAIL"), "{printed}");
    assert!(printed.contains("runtime half:"), "{printed}");
    assert!(printed.contains("helper"), "{printed}");
}

#[test]
fn doctor_offline_says_the_runtime_half_is_unavailable() {
    let home = TempHome::new("doctor-offline");
    let output = run(home.path(), &["doctor"], &[]);
    assert_eq!(exit_code(&output), 71, "{}", stderr(&output));
    let printed = stdout(&output);
    assert!(
        printed.contains("unavailable"),
        "offline doctor must mark the runtime half:\n{printed}"
    );
    assert!(
        printed.contains("start the Sysemble app"),
        "offline doctor must say how to start the app:\n{printed}"
    );
    let json_output = run(home.path(), &["doctor", "--json"], &[]);
    let value = one_json_object(&json_output);
    assert_eq!(value["data"]["runtime"]["available"], false);
    let checked = value["data"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|check| check["detail"].as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(
        checked.contains("start the Sysemble app"),
        "offline doctor details must mention starting the app: {checked}"
    );
}

#[test]
fn gc_text_and_json_show_removed_and_skipped_items() {
    let result = json!({
        "dry_run": true,
        "removed": [
            {"kind": "job", "id": "j0123456789", "bytes": 5, "path": "/tmp/jobs/j0123456789"},
            {"kind": "temp", "id": "dev/.workspace.json.tmp-1-2", "bytes": 0, "path": "/tmp/w/dev/.workspace.json.tmp-1-2"},
            {"kind": "lease", "id": "lease:ghost", "bytes": 0, "path": "/tmp/net/leases.json"},
            {"kind": "workspace_dir", "id": "old", "bytes": 0, "path": "/tmp/w/old"},
            {"kind": "socket", "id": "dev/ssh/control.sock", "bytes": 0, "path": "/tmp/w/dev/ssh/control.sock"}
        ],
        "bytes_freed": 5,
        "skipped": [
            {"id": "dev", "reason": "workspace is controlled by the user; gc does not touch it"}
        ]
    });
    let home = TempHome::new("gc-json");
    let _server = common::FakeServer::start(home.path(), {
        let result = result.clone();
        move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &result_frame(&id, &result));
        }
    });
    let output = run(home.path(), &["gc", "--dry-run", "--json"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["data"]["removed"][0]["id"], "j0123456789");
    assert_eq!(value["data"]["skipped"][0]["id"], "dev");
    assert_eq!(value["data"]["bytes_freed"], 5);

    let text_home = TempHome::new("gc-text");
    let _text_server = common::FakeServer::start(text_home.path(), {
        let result = result.clone();
        move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &result_frame(&id, &result));
        }
    });
    let text = run(text_home.path(), &["gc", "--dry-run"], &[]);
    assert_eq!(exit_code(&text), 0, "{}", stderr(&text));
    let printed = stdout(&text);
    assert!(printed.contains("dry_run: true"), "{printed}");
    assert!(printed.contains("j0123456789"), "{printed}");
    for kind in ["temp", "lease", "workspace_dir", "socket"] {
        assert!(
            printed.contains(kind),
            "gc text should show kind `{kind}`:\n{printed}"
        );
    }
    assert!(printed.contains("skipped:"), "{printed}");
    assert!(
        printed.contains("workspace is controlled by the user"),
        "{printed}"
    );
}

#[test]
fn env_commands_route_through_the_registry_by_default() {
    let home = TempHome::new("env-via-runtime");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        let result = match request["method"].as_str().unwrap_or_default() {
            "env.up" => json!({"job": JOB, "name": "dev"}),
            "env.status" => json!({"env": "dev", "state": "stopped"}),
            "env.down" => json!({"env": "dev", "state": "stopped"}),
            _ => json!({}),
        };
        send_frame(stream, &result_frame(&id, &result));
    });
    let up = run(
        home.path(),
        &[
            "env",
            "up",
            "--name",
            "dev",
            "--repo",
            "/tmp/repo",
            "--file",
            "/tmp/env.yaml",
        ],
        &[],
    );
    assert_eq!(exit_code(&up), 0, "{}", stderr(&up));
    let status = run(home.path(), &["env", "status", "dev"], &[]);
    assert_eq!(exit_code(&status), 0, "{}", stderr(&status));
    let down = run(home.path(), &["env", "down", "dev"], &[]);
    assert_eq!(exit_code(&down), 0, "{}", stderr(&down));

    let requests = server.requests();
    assert_eq!(requests.len(), 3, "{requests:?}");
    assert_eq!(requests[0]["method"], "env.up");
    assert_eq!(requests[0]["params"]["name"], "dev");
    assert_eq!(requests[0]["params"]["repo"], "/tmp/repo");
    assert_eq!(requests[0]["params"]["file"], "/tmp/env.yaml");
    assert_eq!(requests[0]["params"].get("cpus"), None);
    assert_eq!(requests[1]["method"], "env.status");
    assert_eq!(requests[1]["params"]["env"], "dev");
    assert_eq!(requests[2]["method"], "env.down");
    assert_eq!(requests[2]["params"]["env"], "dev");

    // Under the switch, the help for these three comes from the registry.
    for args in [vec!["env", "up", "--help"], vec!["help", "env", "up"]] {
        let output = run(home.path(), &args, &[]);
        assert_eq!(exit_code(&output), 0, "args {args:?}: {}", stderr(&output));
        let text = stdout(&output);
        assert!(
            text.contains("--name") && text.contains("--file"),
            "args {args:?} should show the registry shape:\n{text}"
        );
        assert!(
            !text.contains("--image-dir"),
            "args {args:?} still shows the direct help:\n{text}"
        );
    }
    for (args, expected) in [
        (
            vec!["env", "status", "--help"],
            "usage: sysemble env status [<N>]",
        ),
        (
            vec!["help", "env", "down"],
            "usage: sysemble env down [<N>]",
        ),
    ] {
        let output = run(home.path(), &args, &[]);
        assert_eq!(exit_code(&output), 0, "args {args:?}: {}", stderr(&output));
        let text = stdout(&output);
        assert!(text.contains(expected), "args {args:?}:\n{text}");
        assert!(
            !text.contains("--image-dir") && !text.contains("--name <env>"),
            "args {args:?} still shows the direct help:\n{text}"
        );
    }
}

#[test]
fn env_up_supports_wait_on_the_default_path() {
    let home = TempHome::new("env-via-runtime-wait");
    let server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        let result = if index == 0 {
            json!({"job": JOB, "name": "dev"})
        } else {
            json!({
                "job": JOB,
                "state": "succeeded",
                "exit_code": 0,
                "result": {"env": "dev", "state": "ready"}
            })
        };
        send_frame(stream, &result_frame(&id, &result));
    });
    let output = run(
        home.path(),
        &["env", "up", "--name", "dev", "--wait=1"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let notice = stderr(&output);
    assert!(notice.contains(JOB), "{notice}");
    assert!(notice.contains("Ctrl-C only stops waiting"), "{notice}");
    assert!(notice.contains("job cancel"), "{notice}");
    let requests = server.requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(requests[0]["method"], "env.up");
    assert_eq!(requests[1]["method"], "job.wait");
    assert_eq!(requests[1]["params"]["job"], JOB);
    assert_eq!(requests[1]["params"]["timeout_s"], 1);
}

#[test]
fn json_wait_has_no_stderr_notice_and_one_result_object() {
    let home = TempHome::new("env-wait-json-notice");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        let result = if index == 0 {
            json!({"job": JOB, "name": "dev"})
        } else {
            json!({
                "job": JOB,
                "state": "succeeded",
                "exit_code": 0,
                "result": {"env": "dev", "state": "ready"}
            })
        };
        send_frame(stream, &result_frame(&id, &result));
    });
    let output = run(
        home.path(),
        &["env", "up", "--name", "dev", "--wait=1", "--json"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(stderr(&output).is_empty(), "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["state"], "succeeded");
}

#[test]
fn cli_doctor_passes_on_a_fresh_home_with_all_components() {
    // The local half checks the system, so everything passes only on a
    // supported host. Others still run the other doctor tests (including the
    // offline failure path).
    if !cfg!(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64")
    )) {
        eprintln!("skipping: this host is not a supported one");
        return;
    }
    let home = TempHome::new("doctor-fresh-pass");
    let default_ref = sysemble_runtime::DEFAULT_IMAGE_REF;
    let (image_name, image_version) = default_ref.split_once(':').expect("name:version");
    let image = home.path().join("dev-image");
    std::fs::create_dir_all(&image).unwrap();
    for name in ["vmlinuz", "initrd.img", "disk.img"] {
        std::fs::write(image.join(name), b"x").unwrap();
    }
    std::fs::write(
        image.join("sysemble-vm.json"),
        format!(
            r#"{{"schema":1,"name":"{image_name}","version":"{image_version}","ref":"{default_ref}","disk":{{"path":"disk.img","sha256":"x","size_bytes":1}},"dev":{{"modes":["env"],"ssh":{{"port":22,"user":"dev"}}}}}}"#
        ),
    )
    .unwrap();
    let helper = home.join("fake-sysemble-vm");
    common::write_executable(
        &helper,
        b"#!/bin/sh\nif [ \"$1\" = probe ]; then\n  echo '{\"entitled\":true,\"supported\":true,\"reason\":\"ok\"}'\n  exit 0\nfi\nexit 1\n",
    );

    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({"protocol": 11, "app_version": "9.9.9", "ready": true}),
                ),
            );
        } else {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({"checks": [
                        {"name": "runtime-helper", "ok": true, "detail": "ok"},
                        {"name": "runtime-budget", "ok": true, "detail": "0/4"}
                    ]}),
                ),
            );
        }
    });
    let helper_env = helper.to_string_lossy().into_owned();
    let image_env = image.to_string_lossy().into_owned();
    let output = run(
        home.path(),
        &["doctor", "--json"],
        &[
            ("SYSEMBLE_VM_HELPER", helper_env.as_str()),
            ("SYSEMBLE_VM_IMAGE_DIR", image_env.as_str()),
        ],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], true, "{value}");
    assert_eq!(value["data"]["passed"], true, "{value}");
    let checks = value["data"]["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 7);
    let detail = |name: &str| {
        checks
            .iter()
            .find(|check| check["name"] == name)
            .and_then(|check| check["detail"].as_str())
            .unwrap_or_default()
    };
    assert!(
        detail("helper").contains("development override"),
        "{}",
        detail("helper")
    );
    assert!(
        detail("base-image").contains("development override"),
        "{}",
        detail("base-image")
    );
    assert_eq!(
        value["data"]["runtime"]["checks"].as_array().unwrap().len(),
        2
    );
}

// ---------------------------------------------------------------------------
// M1-7c: job wait/--wait terminal semantics (K16)
// ---------------------------------------------------------------------------

fn terminal_data(state: &str, exit_code: Option<i64>, error: Option<Value>) -> Value {
    json!({
        "job": JOB,
        "state": state,
        "exit_code": exit_code,
        "result": null,
        "error": error,
    })
}

fn termination_server(home: &Path, terminal: Value) -> common::FakeServer {
    common::FakeServer::start(home, {
        move |index, request, stream| {
            let id = request_id(request).to_string();
            let value = match request["method"].as_str().unwrap_or_default() {
                "env.up" => json!({"job": JOB, "name": "dev"}),
                "job.wait" => {
                    if index == 0 {
                        json!({"job": JOB, "name": "dev"})
                    } else {
                        terminal.clone()
                    }
                }
                _ => json!({}),
            };
            send_frame(stream, &result_frame(&id, &value));
        }
    })
}

#[test]
fn env_up_wait_failure_is_ok_false_and_keeps_the_job() {
    let error = json!({
        "code": "SYSEMBLE_HOST_UNSUPPORTED",
        "message": "cannot start the helper",
        "retryable": false,
        "next": "install the helper"
    });
    let home = TempHome::new("up-wait-failure-json");
    let _server = termination_server(
        home.path(),
        terminal_data("failed", None, Some(error.clone())),
    );
    let output = run(
        home.path(),
        &["env", "up", "--name", "dev", "--wait=1", "--json"],
        &[],
    );
    assert_eq!(exit_code(&output), 71, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], false);
    assert_eq!(value["job"], JOB);
    assert_eq!(value["error"]["code"], "SYSEMBLE_HOST_UNSUPPORTED");
    assert_eq!(value["error"]["message"], "cannot start the helper");
    assert!(value.get("data").is_none());

    let text_home = TempHome::new("up-wait-failure-text");
    let _text_server =
        termination_server(text_home.path(), terminal_data("failed", None, Some(error)));
    let text = run(
        text_home.path(),
        &["env", "up", "--name", "dev", "--wait=1"],
        &[],
    );
    assert_eq!(exit_code(&text), 71, "{}", stderr(&text));
    assert!(stdout(&text).is_empty());
    let printed = stderr(&text);
    assert!(printed.contains(&format!("job: {JOB}")), "{printed}");
    assert!(printed.contains("SYSEMBLE_HOST_UNSUPPORTED"), "{printed}");
    assert!(printed.contains("cannot start the helper"), "{printed}");
}

#[test]
fn command_tasks_keep_their_exit_code_and_stay_ok() {
    for (state, code) in [("succeeded", 0_i64), ("failed", 5_i64)] {
        let json_home = TempHome::new(&format!("command-exit-{code}-json"));
        let _json_server = common::FakeServer::start(json_home.path(), {
            let terminal = terminal_data(state, Some(code), None);
            move |_, request, stream| {
                let id = request_id(request).to_string();
                send_frame(stream, &result_frame(&id, &terminal));
            }
        });
        let output = run(json_home.path(), &["job", "wait", JOB, "--json"], &[]);
        assert_eq!(exit_code(&output), code as i32, "{}", stderr(&output));
        let value = one_json_object(&output);
        assert_eq!(value["ok"], true);
        assert_eq!(value["data"]["job"], JOB);
        assert_eq!(value["data"]["exit_code"], code);

        let text_home = TempHome::new(&format!("command-exit-{code}-text"));
        let _text_server = common::FakeServer::start(text_home.path(), {
            let terminal = terminal_data(state, Some(code), None);
            move |_, request, stream| {
                let id = request_id(request).to_string();
                send_frame(stream, &result_frame(&id, &terminal));
            }
        });
        let text = run(text_home.path(), &["job", "wait", JOB], &[]);
        assert_eq!(exit_code(&text), code as i32, "{}", stderr(&text));
        let printed = stdout(&text);
        assert!(
            printed
                .lines()
                .any(|line| line.trim_start().starts_with("exit_code")
                    && line.trim_end().ends_with(&code.to_string())),
            "{printed}"
        );
    }
}

#[test]
fn a_failed_state_with_an_exit_code_is_a_command_result() {
    // R4/K16: exit_code is the discriminator. `failed` may carry an explanatory
    // error for a non-zero command; the task still counts as a command result.
    let terminal = terminal_data(
        "failed",
        Some(5),
        Some(json!({
            "code": "SYSEMBLE_INTERNAL",
            "message": "command exited with status 5",
            "retryable": false,
            "next": null
        })),
    );
    let home = TempHome::new("command-legacy-error");
    let _server = common::FakeServer::start(home.path(), {
        let terminal = terminal.clone();
        move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &result_frame(&id, &terminal));
        }
    });
    let output = run(home.path(), &["job", "wait", JOB, "--json"], &[]);
    assert_eq!(exit_code(&output), 5, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["exit_code"], 5);
}

#[test]
fn cancelled_interrupted_and_tool_errors_are_failures() {
    let cases = [
        (
            "cancelled",
            json!({"code": "SYSEMBLE_CANCELLED", "message": "job was cancelled", "retryable": false, "next": null}),
            "job was cancelled",
            77,
        ),
        (
            "interrupted",
            json!({"code": "SYSEMBLE_CANCELLED", "message": "interrupted by runtime restart", "retryable": false, "next": null}),
            "interrupted by runtime restart",
            77,
        ),
        (
            "failed",
            json!({"code": "SYSEMBLE_INTERNAL", "message": "cannot start the unit", "retryable": false, "next": null}),
            "cannot start the unit",
            79,
        ),
        (
            "failed",
            json!({"code": "SYSEMBLE_FROM_THE_FUTURE", "message": "future job error", "retryable": false, "next": null}),
            "future job error",
            79,
        ),
    ];
    for (state, error, message, expected_code) in cases {
        let home = TempHome::new(&format!("terminal-{state}"));
        let _server = common::FakeServer::start(home.path(), {
            let terminal = terminal_data(state, None, Some(error.clone()));
            move |_, request, stream| {
                let id = request_id(request).to_string();
                send_frame(stream, &result_frame(&id, &terminal));
            }
        });
        let output = run(home.path(), &["job", "wait", JOB, "--json"], &[]);
        let code = exit_code(&output);
        assert_eq!(code, expected_code, "state {state}: {}", stderr(&output));
        let value = one_json_object(&output);
        assert_eq!(value["ok"], false);
        assert_eq!(value["job"], JOB);
        assert_eq!(value["error"]["code"], error["code"]);
        assert_eq!(value["error"]["message"], message);

        let text_home = TempHome::new(&format!("terminal-{state}-text"));
        let _text_server = common::FakeServer::start(text_home.path(), {
            let terminal = terminal_data(state, None, Some(error.clone()));
            move |_, request, stream| {
                let id = request_id(request).to_string();
                send_frame(stream, &result_frame(&id, &terminal));
            }
        });
        let text = run(text_home.path(), &["job", "wait", JOB], &[]);
        assert_eq!(exit_code(&text), expected_code, "{}", stderr(&text));
        assert!(stderr(&text).contains(message), "{}", stderr(&text));
        assert!(
            stderr(&text).contains(&format!("job: {JOB}")),
            "{}",
            stderr(&text)
        );
    }
}

#[test]
fn unknown_wire_error_codes_are_preserved_with_a_nonzero_exit() {
    let home = TempHome::new("unknown-error");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_FROM_THE_FUTURE", "newer runtime", None),
        );
    });
    let json = run(home.path(), &["job", "wait", JOB, "--json"], &[]);
    assert_eq!(exit_code(&json), 79, "{}", stderr(&json));
    let value = one_json_object(&json);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "SYSEMBLE_FROM_THE_FUTURE");
    assert_eq!(value["error"]["message"], "newer runtime");

    let home = TempHome::new("unknown-error-text");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_FROM_THE_FUTURE", "newer runtime", None),
        );
    });
    let text = run(home.path(), &["job", "wait", JOB], &[]);
    assert_eq!(exit_code(&text), 79);
    assert!(
        stderr(&text).contains("SYSEMBLE_FROM_THE_FUTURE"),
        "{}",
        stderr(&text)
    );
}

#[test]
fn job_status_is_a_successful_query_and_shows_the_failure_reason() {
    let status = json!({
        "job": JOB,
        "kind": "env.up",
        "state": "failed",
        "env": "dev",
        "created_at": "2026-01-01T00:00:00.000Z",
        "started_at": "2026-01-01T00:00:01.000Z",
        "finished_at": "2026-01-01T00:00:02.000Z",
        "exit_code": null,
        "result": null,
        "error": {
            "code": "SYSEMBLE_HOST_UNSUPPORTED",
            "message": "cannot start the helper",
            "retryable": false,
            "next": "install the helper"
        },
        "logs": {"stdout": "/tmp/out", "stderr": "/tmp/err"}
    });
    let home = TempHome::new("job-status-failed");
    let _server = common::FakeServer::start(home.path(), {
        let status = status.clone();
        move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &result_frame(&id, &status));
        }
    });
    let json_output = run(home.path(), &["job", "status", JOB, "--json"], &[]);
    assert_eq!(exit_code(&json_output), 0, "{}", stderr(&json_output));
    let value = one_json_object(&json_output);
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["state"], "failed");
    assert_eq!(value["data"]["error"]["code"], "SYSEMBLE_HOST_UNSUPPORTED");

    let home = TempHome::new("job-status-failed-text");
    let _server = common::FakeServer::start(home.path(), {
        let status = status.clone();
        move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &result_frame(&id, &status));
        }
    });
    let text = run(home.path(), &["job", "status", JOB], &[]);
    assert_eq!(exit_code(&text), 0, "{}", stderr(&text));
    let printed = stdout(&text);
    assert!(
        printed.contains("state") && printed.contains("failed"),
        "{printed}"
    );
    assert!(
        printed.contains("error: SYSEMBLE_HOST_UNSUPPORTED"),
        "{printed}"
    );
    assert!(printed.contains("cannot start the helper"), "{printed}");
}

// ---------------------------------------------------------------------------
// M1-7c: hard stop without a selector must be identical
// ---------------------------------------------------------------------------

#[test]
fn env_exec_without_a_selector_has_the_same_hard_stop_output() {
    let home = TempHome::new("hard-stop-no-selector");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_USER_IN_CONTROL", "user", None),
        );
    });
    let named = run(home.path(), &["env", "exec", "dev", "--", "true"], &[]);
    let unnamed = run(home.path(), &["env", "exec", "--", "true"], &[]);
    assert_eq!(exit_code(&named), 66);
    assert_eq!(exit_code(&unnamed), 66);
    assert!(stdout(&named).is_empty());
    assert!(stdout(&unnamed).is_empty());
    assert_eq!(stderr(&named), stderr(&unnamed));
    let unnamed_stderr = stderr(&unnamed);
    let lines: Vec<&str> = unnamed_stderr.lines().collect();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0], "error: SYSEMBLE_USER_IN_CONTROL");
    let requests = server.requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert_eq!(requests[0]["params"]["env"], "dev", "{requests:?}");
    assert!(
        requests[1]["params"].get("env").is_none_or(Value::is_null),
        "{requests:?}"
    );
}

// ---------------------------------------------------------------------------
// M1-7c: streaming integrity in text mode
// ---------------------------------------------------------------------------

#[test]
fn text_streaming_is_byte_exact_for_large_output() {
    let home = TempHome::new("stream-large");
    let chunk = format!("{}\u{FFFD}é", "a".repeat(64 * 1024 - 5));
    let chunks = 80;
    let mut expected_stdout = String::new();
    for _ in 0..chunks {
        expected_stdout.push_str(&chunk);
    }
    expected_stdout.push_str("tail-without-newline");
    let expected_stderr = "e".repeat(128 * 1024);
    let expected_stdout_for_server = expected_stdout.clone();
    let expected_stderr_for_server = expected_stderr.clone();
    let _server = common::FakeServer::start(home.path(), move |_, request, stream| {
        let id = request_id(request).to_string();
        for _ in 0..chunks {
            send_frame(
                stream,
                &event_frame(&id, "stdout", &expected_stdout_for_server[..chunk.len()]),
            );
        }
        // Send the final partial chunk through the event stream exactly as the
        // runtime would: no trailing newline.
        let sent: usize = chunk.len() * chunks;
        let tail = &expected_stdout_for_server[sent..];
        send_frame(stream, &event_frame(&id, "stdout", tail));
        send_frame(
            stream,
            &event_frame(&id, "stderr", &expected_stderr_for_server),
        );
        send_frame(stream, &result_frame(&id, &exec_result(0)));
    });
    let output = run(home.path(), &["env", "exec", "--", "cat"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(output.stdout, expected_stdout.as_bytes());
    assert_eq!(output.stderr, expected_stderr.as_bytes());
    assert!(
        expected_stdout.len() > 5 * 1024 * 1024,
        "the test must exercise more than 5 MiB"
    );
}

// ---------------------------------------------------------------------------
// M1-7d: data_b64 events, raw result bytes, write-half-close
// ---------------------------------------------------------------------------

fn raw_event(id: &str, kind: &str, fields: Value) -> Value {
    let mut object = serde_json::Map::new();
    object.insert("id".to_string(), Value::String(id.to_string()));
    object.insert("event".to_string(), Value::String(kind.to_string()));
    for (key, value) in fields.as_object().unwrap() {
        object.insert(key.clone(), value.clone());
    }
    Value::Object(object)
}

#[test]
fn text_events_accept_data_and_data_b64_in_order() {
    let home = TempHome::new("data-b64-order");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &raw_event(&id, "stdout", json!({"data": "A"})));
        send_frame(
            stream,
            &raw_event(&id, "stdout", json!({"data_b64": "/w=="})),
        );
        send_frame(stream, &raw_event(&id, "stdout", json!({"data": "B"})));
        send_frame(
            stream,
            &raw_event(&id, "stderr", json!({"data_b64": "eA=="})),
        );
        send_frame(stream, &result_frame(&id, &exec_result(0)));
    });
    let output = run(home.path(), &["env", "exec", "--", "cat"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(output.stdout, b"A\xffB");
    assert_eq!(output.stderr, b"x");
}

#[test]
fn invalid_event_payloads_are_internal_errors() {
    let cases = [
        json!({"data": "x", "data_b64": "eA=="}),
        json!({}),
        json!({"data_b64": "!!!"}),
        json!({"data": 7}),
    ];
    for (index, fields) in cases.into_iter().enumerate() {
        let home = TempHome::new(&format!("bad-event-{index}"));
        let _server = common::FakeServer::start(home.path(), {
            let fields = fields.clone();
            move |_, request, stream| {
                let id = request_id(request).to_string();
                send_frame(stream, &raw_event(&id, "stdout", fields.clone()));
                send_frame(stream, &result_frame(&id, &exec_result(0)));
            }
        });
        let output = run(home.path(), &["env", "exec", "--", "cat"], &[]);
        assert_eq!(exit_code(&output), 79, "case {index}: {}", stderr(&output));
        assert!(
            stderr(&output).contains("SYSEMBLE_INTERNAL"),
            "case {index}: {}",
            stderr(&output)
        );
        assert!(stdout(&output).is_empty(), "case {index}");
    }
}

#[test]
fn json_capture_uses_b64_only_for_invalid_utf8() {
    let home = TempHome::new("json-b64-invalid");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &raw_event(&id, "stdout", json!({"data": "ok"})));
        send_frame(
            stream,
            &raw_event(&id, "stdout", json!({"data_b64": "/w=="})),
        );
        send_frame(stream, &raw_event(&id, "stderr", json!({"data": "err"})));
        send_frame(stream, &result_frame(&id, &exec_result(0)));
    });
    let output = run(home.path(), &["env", "exec", "--json", "--", "cat"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["data"]["stdout"], "ok\u{FFFD}");
    assert_eq!(value["data"]["stdout_b64"], "b2v/");
    assert_eq!(value["data"]["stderr"], "err");
    assert!(value["data"].get("stderr_b64").is_none());
}

#[test]
fn json_capture_valid_utf8_has_no_b64_and_keeps_six_fields() {
    let home = TempHome::new("json-b64-valid");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &raw_event(&id, "stdout", json!({"data": "out"})));
        send_frame(stream, &raw_event(&id, "stderr", json!({"data": "err"})));
        send_frame(stream, &result_frame(&id, &exec_result(0)));
    });
    let output = run(home.path(), &["env", "exec", "--json", "--", "cat"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["data"]["stdout"], "out");
    assert_eq!(value["data"]["stderr"], "err");
    assert!(value["data"].get("stdout_b64").is_none());
    assert!(value["data"].get("stderr_b64").is_none());
    let object = value["data"].as_object().unwrap();
    assert_eq!(object.len(), 6, "{object:?}");
}

#[test]
fn env_run_and_job_logs_write_b64_result_bytes_to_the_right_streams() {
    let run_result = json!({
        "failed": false,
        "steps": [{
            "name": "build",
            "exit_code": 0,
            "duration_ms": 1,
            "stdout": "\u{FFFD}",
            "stderr": "err",
            "stdout_b64": "/w==",
            "stdout_dropped_bytes": 0,
            "stderr_dropped_bytes": 0
        }]
    });
    let home = TempHome::new("run-b64-text");
    let _server = common::FakeServer::start(home.path(), {
        let result = run_result.clone();
        move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &result_frame(&id, &result));
        }
    });
    let script = home.path().join("script.sh");
    std::fs::write(&script, "echo hi\n").unwrap();
    let output = run(home.path(), &["env", "run", &script.to_string_lossy()], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(
        output.stdout.windows(1).any(|window| window == [0xff]),
        "raw stdout byte missing: {:?}",
        output.stdout
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("stdout:"));
    assert_eq!(output.stderr, b"");

    let logs_result = json!({
        "job": JOB,
        "stdout": "\u{FFFD}",
        "stderr": "",
        "stdout_dropped_bytes": 0,
        "stderr_dropped_bytes": 0,
        "stdout_b64": "/w=="
    });
    let home = TempHome::new("logs-b64-text");
    let _server = common::FakeServer::start(home.path(), {
        let result = logs_result.clone();
        move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &result_frame(&id, &result));
        }
    });
    let output = run(home.path(), &["job", "logs", JOB], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(
        output.stdout.windows(1).any(|window| window == [0xff]),
        "raw logs byte missing: {:?}",
        output.stdout
    );

    // --json passes the b64 fields through unchanged.
    let home = TempHome::new("logs-b64-json");
    let _server = common::FakeServer::start(home.path(), {
        let result = logs_result.clone();
        move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &result_frame(&id, &result));
        }
    });
    let output = run(home.path(), &["job", "logs", JOB, "--json"], &[]);
    let value = one_json_object(&output);
    assert_eq!(value["data"]["stdout_b64"], "/w==");
    assert_eq!(value["data"]["stdout"], "\u{FFFD}");
}

#[test]
fn client_keeps_the_write_half_open_until_the_result() {
    use std::io::Read;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let home = TempHome::new("half-close");
    let observed_closed = Arc::new(AtomicBool::new(false));
    let closed = Arc::clone(&observed_closed);
    let _server = common::FakeServer::start(home.path(), move |_, request, stream| {
        stream
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let mut byte = [0u8; 1];
        // The write half must still be open: reading with no more data has to
        // time out rather than return EOF.
        if matches!(stream.read(&mut byte), Ok(0)) {
            closed.store(true, Ordering::SeqCst);
        }
        let id = request_id(request).to_string();
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        send_frame(stream, &result_frame(&id, &empty_env_list()));
    });
    let output = run(home.path(), &["env", "list"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(
        !observed_closed.load(Ordering::SeqCst),
        "the CLI half-closed its write end before the result"
    );
}

// ---------------------------------------------------------------------------
// K10: env commands always use the runtime path (no direct fork)
// ---------------------------------------------------------------------------

#[test]
fn env_help_is_the_registry_group_help() {
    let home = TempHome::new("env-help-registry");
    let output = run(home.path(), &["env", "--help"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    for expected in ["env up", "env status", "env down"] {
        assert!(text.contains(expected), "{text}");
    }
    for option in ["--image-dir", "--env <env.yaml>", "--timeout"] {
        assert!(
            !text.contains(option),
            "stale direct help `{option}`:\n{text}"
        );
    }
    let output = run(home.path(), &["env", "up", "--help"], &[]);
    assert!(stdout(&output).contains("--file"), "{}", stdout(&output));
}

#[test]
fn env_status_stopped_is_a_successful_query() {
    let home = TempHome::new("env-status-stopped");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &result_frame(&id, &json!({"env": "dev", "state": "stopped"})),
        );
    });
    let output = run(home.path(), &["env", "status", "dev", "--json"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["state"], "stopped");
}

#[test]
fn env_unknown_names_and_selectors_use_api_exit_codes() {
    for (args, expected) in [
        (vec!["env", "status", "missing"], 68),
        (vec!["env", "down", "missing"], 68),
        (vec!["env", "status"], 68),
    ] {
        let home = TempHome::new("env-api-codes");
        let _server = common::FakeServer::start(home.path(), move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(
                stream,
                &error_frame(
                    &id,
                    "SYSEMBLE_NOT_FOUND",
                    "workspace does not exist or the selector is ambiguous",
                    None,
                ),
            );
        });
        let output = run(home.path(), &args, &[]);
        assert_eq!(
            exit_code(&output),
            expected,
            "args {args:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains("SYSEMBLE_NOT_FOUND"),
            "args {args:?}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn env_usage_and_env_yaml_failures_use_api_exit_codes() {
    let home = TempHome::new("env-usage-64");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &error_frame(
                &id,
                "SYSEMBLE_INVALID_ARGUMENT",
                "cannot read env.yaml",
                None,
            ),
        );
    });
    let usage = run(home.path(), &["env", "status", "--nope"], &[]);
    assert_eq!(exit_code(&usage), 64, "{}", stderr(&usage));

    let file = run(
        home.path(),
        &["env", "up", "--file", "/missing/env.yaml", "--json"],
        &[],
    );
    assert_eq!(exit_code(&file), 64, "{}", stderr(&file));
    let value = one_json_object(&file);
    assert_eq!(value["error"]["code"], "SYSEMBLE_INVALID_ARGUMENT");
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("env.yaml"));
}

#[test]
fn env_up_wait_timeout_is_seventy_and_keeps_the_job() {
    let home = TempHome::new("env-up-wait-timeout");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(
                stream,
                &result_frame(&id, &json!({"job": JOB, "name": "dev"})),
            );
        } else {
            send_frame(
                stream,
                &error_frame(&id, "SYSEMBLE_TIMEOUT", "still running", None),
            );
        }
    });
    let output = run(
        home.path(),
        &["env", "up", "--name", "dev", "--wait=1", "--json"],
        &[],
    );
    assert_eq!(exit_code(&output), 70, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["error"]["code"], "SYSEMBLE_TIMEOUT");
    assert_eq!(value["job"], JOB);
}

// ---------------------------------------------------------------------------
// M1-16k: help entry points and the generated guide
// ---------------------------------------------------------------------------

#[test]
fn help_and_global_help_are_the_same_page() {
    let home = TempHome::new("help-entry");
    let short = run(home.path(), &["help"], &[]);
    let global = run(home.path(), &["--help"], &[]);
    assert_eq!(exit_code(&short), 0, "{}", stderr(&short));
    assert_eq!(exit_code(&global), 0, "{}", stderr(&global));
    assert_eq!(stdout(&short), stdout(&global));
    for expected in [
        "sysemble env",
        "sysemble job",
        "sysemble doctor",
        "validate <file>",
    ] {
        assert!(stdout(&short).contains(expected), "{}", stdout(&short));
    }
}

#[test]
fn env_help_lists_every_env_method_from_the_registry() {
    let home = TempHome::new("env-help-complete");
    let output = run(home.path(), &["env", "--help"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    let mut expected: Vec<String> = METHODS
        .iter()
        .filter_map(|spec| spec.cli)
        .filter(|cli| cli.starts_with("env "))
        .map(str::to_string)
        .collect();
    expected.sort();
    let mut listed: Vec<String> = text
        .lines()
        .filter_map(|line| line.strip_prefix("  sysemble "))
        .filter_map(|line| line.split("  ").next())
        .map(|line| line.trim().to_string())
        .collect();
    listed.sort();
    assert_eq!(
        listed, expected,
        "{text}\nlisted={listed:?}\nexpected={expected:?}"
    );
    assert!(text.contains("sysemble env checkpoint list"), "{text}");
}

#[test]
fn skill_guide_only_mentions_commands_that_exist() {
    let home = TempHome::new("skill-commands");
    let mut known: Vec<Vec<String>> = METHODS
        .iter()
        .filter_map(|spec| spec.cli)
        .map(|cli| cli.split_whitespace().map(str::to_string).collect())
        .collect();
    for local in [
        "validate", "plan", "stages", "version", "skill", "config", "help",
    ] {
        known.push(vec![local.to_string()]);
    }
    known.sort_by_key(|path| std::cmp::Reverse(path.len()));

    let check_command = |rest: &str, strict: bool| {
        let mut tokens: Vec<String> = Vec::new();
        let line = rest.lines().next().unwrap_or("");
        for raw in line.split_whitespace().take(8) {
            let raw = raw.split(['`', '、']).next().unwrap_or("");
            let token = raw.trim_matches(|character: char| {
                matches!(character, ',' | ';' | ':' | ')' | '（' | '）' | '。')
            });
            if token.is_empty()
                || token.starts_with('-')
                || token.starts_with('<')
                || token.contains('=')
            {
                break;
            }
            tokens.push(token.to_string());
        }
        assert!(!tokens.is_empty(), "bare `sysemble` in guide near: {rest}");
        let path = known
            .iter()
            .find(|path| tokens.len() >= path.len() && tokens[..path.len()] == path[..])
            .unwrap_or_else(|| panic!("unknown command in guide: sysemble {}", tokens.join(" ")));
        if strict && path.len() == 1 {
            match path[0].as_str() {
                "help" if tokens.len() > 1 => {
                    let topic = &tokens[1];
                    assert!(
                        known.iter().any(|known| known[0] == *topic),
                        "`sysemble help {topic}` names no current command or help topic"
                    );
                }
                "version" | "stages" | "skill" if tokens.len() > 1 => {
                    panic!(
                        "`sysemble {}` takes no subcommand/argument here: {}",
                        path[0],
                        tokens.join(" ")
                    );
                }
                _ => {}
            }
        }
    };

    // Both languages: the English guide (the default) and the Chinese one.
    for (envs, conventions_heading, protocol_heading) in [
        (&[][..], "## Usage conventions", "## Local protocol"),
        (&[("SYSEMBLE_LANG", "zh")][..], "## 使用约定", "## 本机协议"),
    ] {
        let output = run(home.path(), &["skill"], envs);
        assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
        let text = stdout(&output);
        let mut rest = text.as_str();
        let mut checked = 0;
        while let Some(index) = rest.find("sysemble ") {
            rest = &rest[index + "sysemble ".len()..];
            check_command(rest, false);
            checked += 1;
        }
        assert!(checked >= 5, "guide has too few commands: {checked}");

        // The hand-written conventions are what an agent follows. Every code span
        // there must be a full command, an option, or one of the few explicitly
        // non-command words. This catches a bare `wait --text` style instruction
        // that the whole-guide `sysemble ` scan above cannot see.
        let conventions = text
            .split(conventions_heading)
            .nth(1)
            .expect("conventions section")
            .split(protocol_heading)
            .next()
            .expect("conventions end");
        // Non-command nouns used in prose, with the reason they are not commands.
        const NON_COMMANDS: &[&str] = &[
            "sleep", // a shell/OS operation, not a Sysemble command
        ];
        for (index, span) in conventions.split('`').enumerate() {
            if index % 2 == 0 {
                continue; // text outside backticks
            }
            let span = span.trim();
            if let Some(command) = span.strip_prefix("sysemble ") {
                check_command(command, true);
            } else if span.starts_with('-') {
                // A CLI option, e.g. --json / --wait / --detach.
            } else {
                assert!(
                    NON_COMMANDS.contains(&span),
                    "non-command backtick in conventions: `{span}`"
                );
            }
        }

        for stale in ["wait --text", "wait --serial"] {
            assert!(!text.contains(stale), "stale guide command `{stale}`");
        }
        for stale in ["`input`", "`ui`"] {
            assert!(!text.contains(stale), "stale guide command {stale}");
        }
    }
}

// ---------------------------------------------------------------------------
// M2-2: target screen commands
// ---------------------------------------------------------------------------

fn frame_result(png: &[u8]) -> Value {
    json!({
        "png_base64": sysemble_api::base64_encode(png),
        "frame": {
            "digest": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "width": 720,
            "height": 400,
            "taken_at": "2026-12-04T12:00:00Z"
        },
        "region": {"x": 10, "y": 20, "width": 100, "height": 50},
        "scale": 2,
        "width": 200,
        "height": 100
    })
}

#[test]
fn target_frame_writes_the_png_and_keeps_out_off_the_wire() {
    let home = TempHome::new("target-frame");
    let out = home.join("frame.png");
    let out_text = out.to_string_lossy().into_owned();
    let png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];
    let served_png = png.clone();
    let server = common::FakeServer::start(home.path(), move |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &frame_result(&served_png)));
    });
    let output = run(
        home.path(),
        &["target", "frame", "dev", "--out", &out_text, "--json"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["ok"], true, "{value}");
    assert!(value["data"].get("png_base64").is_none(), "{value}");
    assert_eq!(value["data"]["out"], out_text);
    assert_eq!(value["data"]["bytes"], png.len());
    assert_eq!(value["data"]["width"], 200);
    assert_eq!(std::fs::read(&out).unwrap(), png);
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["method"], "target.frame");
    assert!(
        requests[0]["params"].get("out").is_none(),
        "{}",
        requests[0]
    );
    assert_eq!(requests[0]["params"]["env"], "dev");
}

#[test]
fn target_frame_text_line_replaces_files_and_rejects_missing_parent() {
    let home = TempHome::new("target-frame-files");
    let out = home.join("frame.png");
    let out_text = out.to_string_lossy().into_owned();
    std::fs::write(&out, b"old").unwrap();
    let png = vec![9, 8, 7];
    let served_png = png.clone();
    let _server = common::FakeServer::start(home.path(), move |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &frame_result(&served_png)));
    });
    let output = run(
        home.path(),
        &["target", "frame", "dev", "--out", &out_text],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        format!(
            "wrote {out_text}: 200x100 PNG, 3 bytes (frame 0123456789ab, region 10,20,100,50, scale 2)\n"
        )
    );
    assert_eq!(std::fs::read(&out).unwrap(), png);

    let missing = home.join("no-such-dir/frame.png");
    let missing_text = missing.to_string_lossy().into_owned();
    let output = run(
        home.path(),
        &["target", "frame", "dev", "--out", &missing_text],
        &[],
    );
    assert_ne!(exit_code(&output), 0);
    let message = stderr(&output);
    assert!(message.contains("parent directory"), "{message}");
    assert!(!missing.exists());
    let leftovers: Vec<_> = std::fs::read_dir(home.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn target_frame_requires_out_and_help_documents_it() {
    let home = TempHome::new("target-frame-out-required");
    let output = run(home.path(), &["target", "frame", "dev"], &[]);
    assert_eq!(exit_code(&output), 64, "{}", stderr(&output));
    assert!(stderr(&output).contains("--out"), "{}", stderr(&output));
    let help = run(home.path(), &["target", "frame", "--help"], &[]);
    assert_eq!(exit_code(&help), 0);
    assert!(stdout(&help).contains("--out"), "{}", stdout(&help));
}

#[test]
fn target_input_unescapes_type_but_not_keys() {
    let home = TempHome::new("target-input-escape");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &result_frame(&id, &json!({"sent": 1, "to": "keyboard"})),
        );
    });
    for (raw, expected) in [
        ("a\\nb", "a\nb"),
        ("a\\\\nb", "a\\nb"),
        ("\\t", "\t"),
        ("\\r", "\r"),
        ("\\x41", "\\x41"),
        ("tail\\", "tail\\"),
        ("", ""),
    ] {
        let output = run(home.path(), &["target", "input", "dev", "--type", raw], &[]);
        assert_eq!(exit_code(&output), 0, "{raw:?}: {}", stderr(&output));
        let requests = server.requests();
        let request = requests.last().expect("request");
        assert_eq!(request["params"]["text"], expected, "raw {raw:?}");
    }
    let output = run(
        home.path(),
        &["target", "input", "dev", "--key", "enter"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let requests = server.requests();
    let request = requests.last().expect("request");
    assert_eq!(request["params"]["keys"], json!(["enter"]));
    assert!(request["params"].get("text").is_none());
}

#[test]
fn target_ui_text_and_graphics_output() {
    let home = TempHome::new("target-ui-output");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        let result = if index == 0 {
            json!({
                "mode": "text", "source": "serial",
                "lines": [
                    {"id": 1, "text": "one", "cell": null},
                    {"id": 2, "text": "", "cell": null},
                    {"id": 3, "text": "", "cell": null}
                ],
                "omitted_lines": 0,
                "frame": {"digest": "0123456789abcdef", "width": 720, "height": 400, "taken_at": "T"},
                "note": null
            })
        } else {
            json!({
                "mode": "graphics", "source": "ocr",
                "lines": [{"id": 7, "text": "hello", "cell": "top_left"}],
                "omitted_lines": 2,
                "frame": {"digest": "fedcba9876543210", "width": 800, "height": 600, "taken_at": "T"},
                "note": "approximate"
            })
        };
        send_frame(stream, &result_frame(&id, &result));
    });
    let output = run(home.path(), &["target", "ui", "dev"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "text (serial) 720x400 frame 0123456789ab T\none\n"
    );
    let output = run(home.path(), &["target", "ui", "dev"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "graphics (ocr) 800x600 frame fedcba987654 T\n[7] top_left hello\n(2 more line(s) not shown)\nnote: approximate\n"
    );
}

#[test]
fn target_wait_and_input_human_output() {
    let home = TempHome::new("target-wait-input-output");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        let result = if index == 0 {
            json!({"source": "textbuf", "line": "login:", "frame_digest": "0123456789abcdef", "stage": null, "waited_ms": 1234})
        } else if index == 1 {
            json!({"sent": 3, "to": "serial"})
        } else {
            json!({"sent": 1, "to": "keyboard"})
        };
        send_frame(stream, &result_frame(&id, &result));
    });
    let output = run(
        home.path(),
        &["target", "wait", "dev", "--text", "login:"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "found on textbuf after 1.2 s: login: (frame 0123456789ab)\n"
    );
    let output = run(
        home.path(),
        &["target", "input", "dev", "--type", "x", "--to", "serial"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(stdout(&output), "sent 3 byte(s) to the serial port\n");
    let output = run(home.path(), &["target", "input", "dev", "--type", "x"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(stdout(&output), "sent 1 key press(es) to the keyboard\n");
}

#[test]
fn target_errors_keep_multiline_messages() {
    let home = TempHome::new("target-multiline-error");
    let _server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &common::error_frame(
                &id,
                "SYSEMBLE_TIMEOUT",
                "serial tail:\nline one\nline two",
                None,
            ),
        );
    });
    let output = run(home.path(), &["target", "wait", "dev", "--text", "x"], &[]);
    assert_eq!(exit_code(&output), 70, "{}", stderr(&output));
    let message = stderr(&output);
    assert!(message.contains("line one"), "{message}");
    assert!(message.contains("line two"), "{message}");
}

#[test]
fn target_wait_stage_request_and_text_and_json() {
    let home = TempHome::new("target-wait-stage");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &result_frame(
                &id,
                &json!({
                    "source": "serial",
                    "line": "[    0.000000] Linux version 6.1.0 (build)",
                    "frame_digest": null,
                    "stage": "kernel",
                    "waited_ms": 3000
                }),
            ),
        );
    });
    let output = run(
        home.path(),
        &["target", "wait", "dev", "--stage", "kernel"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "reached kernel after 3.0 s (serial): [    0.000000] Linux version 6.1.0 (build)\n"
    );
    let output = run(
        home.path(),
        &["target", "wait", "dev", "--stage", "kernel", "--json"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["data"]["stage"], "kernel");
    let requests = server.requests();
    assert_eq!(
        requests[0]["params"],
        json!({"env": "dev", "stage": "kernel"})
    );
    assert_eq!(
        requests[1]["params"],
        json!({"env": "dev", "stage": "kernel"})
    );
}

#[test]
fn target_wait_stage_can_be_skipped_and_timeout_is_forwarded() {
    let home = TempHome::new("target-wait-skipped");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        if request["params"]["timeout_s"] == 5 {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({
                        "source": "serial", "line": null, "frame_digest": null,
                        "stage": "kernel", "waited_ms": 5000
                    }),
                ),
            );
        } else {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({
                        "source": "ocr", "line": "", "frame_digest": null,
                        "stage": "login", "waited_ms": 4200
                    }),
                ),
            );
        }
    });
    let output = run(
        home.path(),
        &["target", "wait", "dev", "--stage", "login"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(stdout(&output), "reached login after 4.2 s (ocr)\n");
    let output = run(
        home.path(),
        &[
            "target",
            "wait",
            "dev",
            "--stage",
            "login",
            "--timeout",
            "5",
        ],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let requests = server.requests();
    assert_eq!(
        requests[0]["params"],
        json!({"env": "dev", "stage": "login"})
    );
    assert_eq!(
        requests[1]["params"],
        json!({"env": "dev", "stage": "login", "timeout_s": 5})
    );
}

#[test]
fn target_wait_stage_rejects_bad_values_and_combinations() {
    let home = TempHome::new("target-wait-invalid");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &json!({})));
    });
    let output = run(
        home.path(),
        &["target", "wait", "dev", "--stage", "nonsense"],
        &[],
    );
    assert_eq!(exit_code(&output), 64, "{}", stderr(&output));
    let output = run(
        home.path(),
        &["target", "wait", "dev", "--stage", "login", "--serial", "x"],
        &[],
    );
    assert_eq!(exit_code(&output), 64, "{}", stderr(&output));
    assert_eq!(server.request_count(), 0);
}

#[test]
fn target_wait_stage_timeout_and_exited_errors() {
    let home = TempHome::new("target-wait-stage-errors");
    let timeout = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &common::error_frame(
                &id,
                "SYSEMBLE_TIMEOUT",
                "waited 60 s and did not see the boot stage `bootloader`\n--- boot stages reached: firmware (serial) ---",
                None,
            ),
        );
    });
    let output = run(
        home.path(),
        &["target", "wait", "dev", "--stage", "bootloader"],
        &[],
    );
    assert_eq!(exit_code(&output), 70, "{}", stderr(&output));
    assert!(
        stderr(&output).contains("boot stages reached: firmware (serial)"),
        "{}",
        stderr(&output)
    );
    drop(timeout);

    let _exited = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &common::error_frame(&id, "SYSEMBLE_TARGET_EXITED", "target is stopped", None),
        );
    });
    let output = run(
        home.path(),
        &["target", "wait", "dev", "--stage", "login"],
        &[],
    );
    assert_eq!(exit_code(&output), 78, "{}", stderr(&output));
}

#[test]
fn target_status_prints_stages_with_rule_and_line() {
    let home = TempHome::new("target-status-stages");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &result_frame(
                &id,
                &json!({
                    "state": "running",
                    "exit_code": null,
                    "stopped_at": null,
                    "started_at": "2026-12-04T06:00:00.000Z",
                    "stages": [
                        {"stage": "firmware", "source": "serial", "at": "T1", "rule": "fw", "line": "firmware line"},
                        {"stage": "kernel", "source": "serial", "at": "T2", "rule": "kern", "line": "kernel line"}
                    ],
                    "display_mode": "graphics",
                    "last_frame_at": null,
                    "access": "ssh",
                    "checkpoints": []
                }),
            ),
        );
    });
    let output = run(home.path(), &["target", "status", "dev"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(
        stdout(&output).contains("stages: firmware (serial, T1) -> kernel (serial, T2)"),
        "{}",
        stdout(&output)
    );
    let output = run(home.path(), &["target", "status", "dev", "--json"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["data"]["stages"][0]["rule"], "fw");
    assert_eq!(value["data"]["stages"][0]["line"], "firmware line");
    assert_eq!(value["data"]["stages"][1]["rule"], "kern");
    assert_eq!(value["data"]["stages"][1]["line"], "kernel line");
    assert_eq!(server.request_count(), 2);
}

#[test]
fn target_up_file_with_a_stopped_target_prints_both_paths_in_both_languages() {
    let home = TempHome::new("target-up-file-stopped");
    const MESSAGE: &str = "工位 `{env}` 里已经有一台停着的被测机：要原样再启动，用不带 `file` 的 `target up`；要按新定义换掉，先 `target down`。";
    const NEXT: &str = "原样再启动：sysemble target up {env}（不带 `file`）；按新定义换掉：先 sysemble target down {env}，再 sysemble target up {env} --file target.yaml";
    let server = common::FakeServer::start(home.path(), move |_, request, stream| {
        let id = request_id(request).to_string();
        let lang = if request["client"]["lang"] == "zh" {
            sysemble_api::Lang::Zh
        } else {
            sysemble_api::Lang::En
        };
        let message = sysemble_api::i18n::fill(lang, MESSAGE, &[("env", &"dev")]);
        let next = sysemble_api::i18n::fill(lang, NEXT, &[("env", &"dev")]);
        send_frame(
            stream,
            &error_frame(&id, "SYSEMBLE_BUSY", &message, Some(&next)),
        );
    });
    for (lang, again, replace, without_file) in [
        ("zh", "原样再启动", "按新定义换掉", "不带 `file`"),
        (
            "en",
            "start it again as it is",
            "replace it",
            "without `file`",
        ),
    ] {
        let output = run(
            home.path(),
            &[
                "--lang",
                lang,
                "target",
                "up",
                "dev",
                "--file",
                "target.yaml",
            ],
            &[],
        );
        assert_eq!(exit_code(&output), 75, "{}", stderr(&output));
        let text = stderr(&output);
        let catalog = if lang == "zh" {
            sysemble_api::Lang::Zh
        } else {
            sysemble_api::Lang::En
        };
        let message = sysemble_api::i18n::fill(catalog, MESSAGE, &[("env", &"dev")]);
        let next = sysemble_api::i18n::fill(catalog, NEXT, &[("env", &"dev")]);
        assert!(
            text.contains(&format!("error: SYSEMBLE_BUSY: {message}")),
            "{text}"
        );
        assert!(text.contains(&format!("next: {next}")), "{text}");
        assert!(text.contains(again), "{text}");
        assert!(text.contains(replace), "{text}");
        assert!(text.contains(without_file), "{text}");
    }
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["client"]["lang"], "zh");
    assert_eq!(requests[1]["client"]["lang"], "en");
}

#[test]
fn target_status_for_a_stopped_workspace_prints_the_warning_in_both_languages() {
    let home = TempHome::new("target-status-stopped-warning");
    const WARNING: &str = "工位停着，这是记录里最后的状态（`{name}`）";
    let server = common::FakeServer::start(home.path(), move |_, request, stream| {
        let id = request_id(request).to_string();
        let lang = if request["client"]["lang"] == "zh" {
            sysemble_api::Lang::Zh
        } else {
            sysemble_api::Lang::En
        };
        let warning = sysemble_api::i18n::fill(lang, WARNING, &[("name", &"dev")]);
        send_frame(
            stream,
            &result_frame(
                &id,
                &json!({
                    "state": "stopped",
                    "exit_code": null,
                    "stopped_at": "2026-12-04T06:00:09.000Z",
                    "started_at": "2026-12-04T06:00:00.000Z",
                    "stages": [],
                    "display_mode": "graphics",
                    "last_frame_at": null,
                    "access": null,
                    "checkpoints": [],
                    "backend": "emulated",
                    "warnings": [warning]
                }),
            ),
        );
    });
    for lang in ["zh", "en"] {
        let output = run(
            home.path(),
            &["--lang", lang, "target", "status", "dev"],
            &[],
        );
        assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
        let catalog = if lang == "zh" {
            sysemble_api::Lang::Zh
        } else {
            sysemble_api::Lang::En
        };
        let warning = sysemble_api::i18n::fill(catalog, WARNING, &[("name", &"dev")]);
        let text = stdout(&output);
        assert!(text.contains("state"), "{text}");
        assert!(text.contains("stopped"), "{text}");
        assert!(text.contains(&format!("warning: {warning}")), "{text}");
    }
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["client"]["lang"], "zh");
    assert_eq!(requests[1]["client"]["lang"], "en");
}

// ---------------------------------------------------------------------------
// M2-7: target exec / target copy
// ---------------------------------------------------------------------------

fn target_exec_receipt(
    exit_code: i64,
    stdout: &str,
    stderr: &str,
    stdout_dropped: u64,
    stderr_dropped: u64,
) -> Value {
    json!({
        "exit_code": exit_code,
        "stdout": stdout,
        "stderr": stderr,
        "stdout_dropped_bytes": stdout_dropped,
        "stderr_dropped_bytes": stderr_dropped,
        "duration_ms": 1,
        "channel": "ssh"
    })
}

#[test]
fn target_exec_streams_and_uses_the_remote_exit_code() {
    let home = TempHome::new("target-exec");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        let first = request["params"]["argv"][0].as_str().unwrap_or("");
        let result = match first {
            "zero" => target_exec_receipt(0, "out", "err", 0, 0),
            "three" => target_exec_receipt(3, "three\n", "", 0, 0),
            "signal" => target_exec_receipt(255, "", "boom", 0, 0),
            "drop" => target_exec_receipt(0, "ok", "bad", 5, 7),
            _ => target_exec_receipt(0, "", "", 0, 0),
        };
        send_frame(stream, &result_frame(&id, &result));
    });
    let output = run(home.path(), &["target", "exec", "dev", "--", "zero"], &[]);
    assert_eq!(exit_code(&output), 0);
    assert_eq!(output.stdout, b"out");
    assert_eq!(output.stderr, b"err");

    let output = run(
        home.path(),
        &["target", "exec", "dev", "--timeout", "5", "--", "three"],
        &[],
    );
    assert_eq!(exit_code(&output), 3);
    assert_eq!(output.stdout, b"three\n");
    assert!(output.stderr.is_empty());

    let output = run(home.path(), &["target", "exec", "dev", "--", "signal"], &[]);
    assert_eq!(exit_code(&output), 255);
    assert_eq!(output.stderr, b"boom");

    let output = run(home.path(), &["target", "exec", "dev", "--", "drop"], &[]);
    assert_eq!(exit_code(&output), 0);
    assert_eq!(output.stdout, b"ok");
    assert_eq!(
        output.stderr,
        b"bad\nstdout dropped: 5 bytes\nstderr dropped: 7 bytes\n"
    );

    let output = run(
        home.path(),
        &["target", "exec", "dev", "--", "echo", "a b"],
        &[],
    );
    assert_eq!(exit_code(&output), 0);
    assert_eq!(output.stdout, b"");
    assert_eq!(output.stderr, b"");

    let output = run(
        home.path(),
        &["target", "exec", "dev", "--json", "--", "three"],
        &[],
    );
    assert_eq!(exit_code(&output), 3);
    let value = one_json_object(&output);
    assert_eq!(value["data"]["exit_code"], 3);
    assert_eq!(value["data"]["stdout"], "three\n");
    assert_eq!(value["data"]["stderr"], "");

    let requests = server.requests();
    assert_eq!(
        requests[0]["params"],
        json!({"env": "dev", "argv": ["zero"]})
    );
    assert_eq!(
        requests[1]["params"],
        json!({"env": "dev", "timeout_s": 5, "argv": ["three"]})
    );
    assert_eq!(
        requests[4]["params"],
        json!({"env": "dev", "argv": ["echo", "a b"]})
    );
}

#[test]
fn target_exec_errors_keep_their_codes_and_text() {
    for (code, expected) in [
        ("SYSEMBLE_GUEST_UNREACHABLE", 72),
        ("SYSEMBLE_TARGET_EXITED", 78),
        ("SYSEMBLE_TIMEOUT", 70),
    ] {
        let home = TempHome::new(&format!("target-exec-error-{code}"));
        let _server = common::FakeServer::start(home.path(), |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(
                stream,
                &common::error_frame(&id, code, "first line\nsecond line", None),
            );
        });
        let output = run(home.path(), &["target", "exec", "dev", "--", "true"], &[]);
        assert_eq!(exit_code(&output), expected, "{code}: {}", stderr(&output));
        let message = stderr(&output);
        assert!(message.contains("first line\nsecond line"), "{message}");
    }
}

#[test]
fn target_copy_prints_size_and_digest_for_both_directions() {
    let home = TempHome::new("target-copy");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &result_frame(
                &id,
                &json!({"bytes": 42, "sha256": "0123456789abcdef0123456789abcdef"}),
            ),
        );
    });
    let output = run(
        home.path(),
        &[
            "target",
            "copy",
            "dev",
            "--to",
            "/tmp/inside",
            "--src",
            "inside",
        ],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(stdout(&output), "copied 42 bytes, sha256 0123456789ab\n");
    let output = run(
        home.path(),
        &[
            "target",
            "copy",
            "dev",
            "--from",
            "/tmp/inside",
            "--dst",
            "outside",
        ],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(stdout(&output), "copied 42 bytes, sha256 0123456789ab\n");
    let output = run(
        home.path(),
        &[
            "target",
            "copy",
            "dev",
            "--to",
            "/tmp/inside",
            "--src",
            "inside",
            "--json",
        ],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let value = one_json_object(&output);
    assert_eq!(value["data"]["bytes"], 42);
    assert_eq!(value["data"]["sha256"], "0123456789abcdef0123456789abcdef");
    let requests = server.requests();
    assert_eq!(
        requests[0]["params"],
        json!({"env": "dev", "to": "/tmp/inside", "src": "inside"})
    );
    assert_eq!(
        requests[1]["params"],
        json!({"env": "dev", "from": "/tmp/inside", "dst": "outside"})
    );
}

#[test]
fn target_copy_rejects_bad_pairs_before_sending() {
    let home = TempHome::new("target-copy-invalid");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &json!({})));
    });
    for args in [
        vec![
            "target", "copy", "dev", "--to", "/tmp/a", "--src", "a", "--from", "/tmp/b",
        ],
        vec!["target", "copy", "dev", "--to", "/tmp/a"],
    ] {
        let output = run(home.path(), &args, &[]);
        assert_eq!(exit_code(&output), 64, "{args:?}: {}", stderr(&output));
    }
    assert_eq!(server.request_count(), 0);
}

#[test]
fn target_exec_help_documents_exit_code_caveats() {
    let home = TempHome::new("target-exec-help");
    let output = run(home.path(), &["target", "exec", "--help"], &[]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let help = stdout(&output);
    for expected in ["exit code", "--json", "`ok`", "255", "timeout", "redirect"] {
        assert!(help.contains(expected), "missing {expected}:\n{help}");
    }
    let output = run(
        home.path(),
        &["--lang", "zh", "target", "exec", "--help"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let help = stdout(&output);
    for expected in ["退出码", "--json", "`ok`", "255", "超时", "重定向"] {
        assert!(help.contains(expected), "missing {expected}:\n{help}");
    }
}

// ---------------------------------------------------------------------------
// M2-8: target checkpoint / restore / diff
// ---------------------------------------------------------------------------

fn target_saves_diff_payload(path: &str) -> Value {
    json!({
        "version": 1,
        "from": "t1",
        "to": null,
        "firmware_vars": "same",
        "disks": [{
            "disk": "main",
            "partitions": [{
                "number": 1,
                "filesystem": "ext4",
                "system": true,
                "report": {
                    "files": {
                        "added": [{"path": path}],
                        "removed": [],
                        "modified": []
                    }
                }
            }]
        }],
        "skipped": []
    })
}

#[test]
fn target_checkpoint_and_restore_human_output() {
    let home = TempHome::new("target-checkpoint-restore");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(stream, &result_frame(&id, &json!({"checkpoint": "t1"})));
    });
    let checkpoint = run(home.path(), &["target", "checkpoint", "dev"], &[]);
    assert_eq!(exit_code(&checkpoint), 0, "{}", stderr(&checkpoint));
    assert_eq!(stdout(&checkpoint), "t1\n");
    let restore = run(home.path(), &["target", "restore", "dev", "t1"], &[]);
    assert_eq!(exit_code(&restore), 0, "{}", stderr(&restore));
    assert_eq!(
        stdout(&restore),
        "restored t1\nthe disks are back to t1; boot numbers and logs continue\n"
    );
    let requests = server.requests();
    assert_eq!(requests[0]["method"], "target.checkpoint");
    assert_eq!(requests[1]["method"], "target.restore");
    assert_eq!(requests[1]["params"]["checkpoint"], "t1");
}

#[test]
fn target_diff_wait_renders_its_report() {
    let home = TempHome::new("target-diff-wait");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(stream, &result_frame(&id, &json!({"job": "jtarget"})));
        } else {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({
                        "job": "jtarget",
                        "state": "succeeded",
                        "exit_code": 0,
                        "result": target_saves_diff_payload("new-file")
                    }),
                ),
            );
        }
    });
    let output = run(
        home.path(),
        &["target", "diff", "dev", "--from", "t1", "--wait"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() <= 60, "{}", lines.len());
    assert!(lines[0].contains("jtarget"), "{}", lines[0]);
    assert_eq!(lines[3], "target diff: t1 -> now");
    assert!(stdout(&output).contains("new-file"), "{}", stdout(&output));
}

#[test]
fn target_saves_errors_keep_their_codes() {
    let home = TempHome::new("target-saves-errors");
    let busy = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &common::error_frame(
                &id,
                "SYSEMBLE_BUSY",
                "the target is running; run `target down dev --keep`",
                None,
            ),
        );
    });
    let output = run(home.path(), &["target", "checkpoint", "dev"], &[]);
    assert_eq!(exit_code(&output), 75, "{}", stderr(&output));
    assert!(
        stderr(&output).contains("target down dev --keep"),
        "{}",
        stderr(&output)
    );
    drop(busy);

    let missing = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &common::error_frame(&id, "SYSEMBLE_NOT_FOUND", "no save point t9", None),
        );
    });
    let output = run(home.path(), &["target", "restore", "dev", "t9"], &[]);
    assert_eq!(exit_code(&output), 68, "{}", stderr(&output));
    assert!(stderr(&output).contains("t9"), "{}", stderr(&output));
    drop(missing);

    let invalid = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &common::error_frame(&id, "SYSEMBLE_INVALID_ARGUMENT", "same save point", None),
        );
    });
    let output = run(
        home.path(),
        &["target", "diff", "dev", "--from", "t1", "--to", "t1"],
        &[],
    );
    assert_eq!(exit_code(&output), 64, "{}", stderr(&output));
    drop(invalid);

    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        send_frame(
            stream,
            &common::error_frame(&id, "SYSEMBLE_INVALID_ARGUMENT", "bad checkpoint", None),
        );
    });
    let output = run(home.path(), &["target", "restore", "dev", "c1"], &[]);
    assert_eq!(exit_code(&output), 64, "{}", stderr(&output));
    // The registry's pattern rejects this before the socket.
    assert_eq!(server.request_count(), 0);
}

// ---------------------------------------------------------------------------
// M2-4: check run human output
// ---------------------------------------------------------------------------

fn check_step_json(
    index: u64,
    kind: &str,
    params: Value,
    verdict: &str,
    reason: Option<&str>,
    detail: Option<&str>,
) -> Value {
    json!({
        "index": index,
        "kind": kind,
        "params": params,
        "verdict": verdict,
        "reason": reason,
        "detail": detail
    })
}

fn check_result_json(
    verdict: &str,
    reason: Option<&str>,
    pass: u64,
    fail: u64,
    inconclusive: u64,
    runs: Vec<Value>,
) -> Value {
    json!({
        "protection": "self_test",
        "verdict": verdict,
        "reason": reason,
        "tally": {"pass": pass, "fail": fail, "inconclusive": inconclusive},
        "runs": runs,
        "evidence": null,
        "limitations": []
    })
}

fn check_wait_server(
    home: &Path,
    result: Value,
    state: &'static str,
    exit_code: Option<i64>,
    error: Option<Value>,
) -> common::FakeServer {
    common::FakeServer::start(home, move |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(stream, &result_frame(&id, &json!({"job": "jcheck"})));
        } else {
            let mut frame = json!({
                "job": "jcheck",
                "state": state,
                "result": result
            });
            if let Some(code) = exit_code {
                frame["exit_code"] = json!(code);
            }
            if let Some(error) = &error {
                frame["error"] = error.clone();
            }
            send_frame(stream, &result_frame(&id, &frame));
        }
    })
}

#[test]
fn check_run_wait_renders_a_passing_result() {
    let home = TempHome::new("check-run-pass");
    let result = check_result_json(
        "pass",
        None,
        1,
        0,
        0,
        vec![json!({
            "run": 1, "verdict": "pass", "reason": null,
            "steps": [check_step_json(1, "boot", json!({}), "pass", None, None)]
        })],
    );
    let server = check_wait_server(home.path(), result, "succeeded", Some(0), None);
    let output = run(
        home.path(),
        &["check", "run", "dev", "--file", "check.yaml", "--wait"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.starts_with("check: pass  (self-test; 1 run: 1 pass, 0 fail, 0 inconclusive)\n"),
        "{text}"
    );
    assert!(text.contains("run 1: pass"), "{text}");
    assert!(text.contains("boot"), "{text}");
    assert!(text.contains("  (none)"), "{text}");
    let requests = server.requests();
    assert_eq!(requests[0]["method"], "check.run");
    assert_eq!(
        requests[0]["params"],
        json!({"env": "dev", "file": "check.yaml"})
    );
}

#[test]
fn check_run_wait_fail_and_inconclusive_exit_codes() {
    let home = TempHome::new("check-run-verdicts");
    let fail_result = check_result_json(
        "fail",
        None,
        0,
        1,
        0,
        vec![json!({
            "run": 1, "verdict": "fail", "reason": null,
            "steps": [
                check_step_json(1, "assert", json!({"exec": "false"}), "fail", None, Some("exit 1, expected 0")),
                check_step_json(2, "boot", json!({}), "inconclusive", Some("not_run"), Some("hidden"))
            ]
        })],
    );
    let _server = check_wait_server(home.path(), fail_result, "succeeded", Some(1), None);
    let output = run(
        home.path(),
        &["check", "run", "dev", "--file", "check.yaml", "--wait"],
        &[],
    );
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    assert!(
        stdout(&output).contains("check: fail"),
        "{}",
        stdout(&output)
    );
    assert!(stdout(&output).contains("not run"), "{}", stdout(&output));
    assert!(!stdout(&output).contains("hidden"), "{}", stdout(&output));
    drop(_server);

    let inconclusive_result = check_result_json(
        "inconclusive",
        Some("no_access"),
        0,
        0,
        1,
        vec![json!({
            "run": 1, "verdict": "inconclusive", "reason": "no_access",
            "steps": [check_step_json(1, "assert", json!({"serial": "x"}),
                                      "inconclusive", Some("no_access"), None)]
        })],
    );
    let _server = check_wait_server(home.path(), inconclusive_result, "succeeded", Some(2), None);
    let output = run(
        home.path(),
        &["check", "run", "dev", "--file", "check.yaml", "--wait"],
        &[],
    );
    assert_eq!(exit_code(&output), 2, "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.starts_with("check: inconclusive (no_access)  "),
        "{text}"
    );
    assert!(text.contains("no access"), "{text}");
}

#[test]
fn check_run_cancelled_prints_result_then_error() {
    let home = TempHome::new("check-run-cancelled");
    let result = check_result_json(
        "inconclusive",
        Some("cancelled"),
        0,
        0,
        1,
        vec![json!({
            "run": 1, "verdict": "inconclusive", "reason": "cancelled",
            "steps": [check_step_json(1, "boot", json!({}), "inconclusive",
                                      Some("cancelled"), None)]
        })],
    );
    let error = json!({
        "code": "SYSEMBLE_CANCELLED",
        "message": "the check was cancelled",
        "retryable": false,
        "next": null
    });
    let _server = check_wait_server(home.path(), result, "cancelled", None, Some(error));
    let output = run(
        home.path(),
        &["check", "run", "dev", "--file", "check.yaml", "--wait"],
        &[],
    );
    assert_eq!(exit_code(&output), 77, "{}", stderr(&output));
    assert!(
        stdout(&output).starts_with("check: inconclusive (cancelled)"),
        "{}",
        stdout(&output)
    );
    assert!(
        stderr(&output).contains("SYSEMBLE_CANCELLED"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn a_cancelled_check_hands_its_result_over_in_json_too_and_to_job_wait() {
    let result = || {
        check_result_json(
            "inconclusive",
            Some("cancelled"),
            0,
            0,
            1,
            vec![json!({
                "run": 1, "verdict": "inconclusive", "reason": "cancelled",
                "steps": [check_step_json(1, "boot", json!({}), "inconclusive",
                                          Some("cancelled"), None)]
            })],
        )
    };
    let error = || {
        json!({
            "code": "SYSEMBLE_CANCELLED",
            "message": "job cancelled by user",
            "retryable": false,
            "next": null
        })
    };

    // `check run --wait --json`: one envelope, a failure, with the record.
    let home = TempHome::new("check-run-cancelled-json");
    let _server = check_wait_server(home.path(), result(), "cancelled", None, Some(error()));
    let output = run(
        home.path(),
        &[
            "check",
            "run",
            "dev",
            "--file",
            "check.yaml",
            "--wait",
            "--json",
        ],
        &[],
    );
    assert_eq!(exit_code(&output), 77, "{}", stderr(&output));
    let text = stdout(&output);
    assert_eq!(text.lines().count(), 1, "{text}");
    let envelope: Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["error"]["code"], "SYSEMBLE_CANCELLED");
    assert_eq!(envelope["job"], "jcheck");
    assert_eq!(envelope["data"]["state"], "cancelled");
    assert_eq!(envelope["data"]["result"]["verdict"], "inconclusive");
    assert_eq!(
        envelope["data"]["result"]["runs"][0]["steps"][0]["reason"],
        "cancelled"
    );

    // `job wait` on that job, with and without `--json`.
    let record = move || {
        // What `job.wait` returns: no `kind`, so the result has to be
        // recognised for what it is.
        json!({
            "job": "jcheck", "state": "cancelled", "exit_code": null,
            "result": result(), "error": error()
        })
    };
    for json_output in [true, false] {
        let home = TempHome::new(if json_output {
            "job-wait-cancelled-check-json"
        } else {
            "job-wait-cancelled-check"
        });
        let record = record();
        let _server = common::FakeServer::start(home.path(), move |_, request, stream| {
            let id = request_id(request).to_string();
            send_frame(stream, &result_frame(&id, &record));
        });
        let mut args = vec!["job", "wait", "jcheck"];
        if json_output {
            args.push("--json");
        }
        let output = run(home.path(), &args, &[]);
        assert_eq!(exit_code(&output), 77, "{}", stderr(&output));
        if json_output {
            let envelope: Value = serde_json::from_str(stdout(&output).trim()).unwrap();
            assert_eq!(envelope["ok"], false);
            assert_eq!(envelope["data"]["result"]["reason"], "cancelled");
        } else {
            assert!(
                stdout(&output).starts_with("check: inconclusive (cancelled)"),
                "{}",
                stdout(&output)
            );
            assert!(stderr(&output).contains("SYSEMBLE_CANCELLED"));
        }
    }
}

#[test]
fn check_run_interrupted_has_no_result_text_and_no_wait_shows_only_job() {
    let home = TempHome::new("check-run-interrupted");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(stream, &result_frame(&id, &json!({"job": "jcheck"})));
        } else {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({
                        "job": "jcheck", "state": "interrupted",
                        "error": {"code": "SYSEMBLE_CANCELLED",
                                  "message": "interrupted", "retryable": false, "next": null}
                    }),
                ),
            );
        }
    });
    let output = run(
        home.path(),
        &["check", "run", "dev", "--file", "check.yaml", "--wait"],
        &[],
    );
    assert_eq!(exit_code(&output), 77, "{}", stderr(&output));
    assert!(!stdout(&output).contains("check:"), "{}", stdout(&output));
    assert!(
        stderr(&output).contains("SYSEMBLE_CANCELLED"),
        "{}",
        stderr(&output)
    );

    let no_wait = run(
        home.path(),
        &["check", "run", "dev", "--file", "check.yaml"],
        &[],
    );
    assert_eq!(exit_code(&no_wait), 0, "{}", stderr(&no_wait));
    assert!(!stdout(&no_wait).contains("check:"), "{}", stdout(&no_wait));
    assert!(stdout(&no_wait).contains("jcheck"), "{}", stdout(&no_wait));
}

// ---------------------------------------------------------------------------
// M2-5: sealed verdicts and evidence
// ---------------------------------------------------------------------------

fn evidence_manifest_json() -> Value {
    json!({
        "id": "e1",
        "created_at": "2026-12-05T15:34:56Z",
        "job": "jverify",
        "workspace": "dev",
        "inputs": {
            "files": [{
                "role": "image",
                "path": "out/disk.img",
                "sha256": "3b1f0c0000000000000000000000000000000000000000000000000000000000",
                "size": 2147483648u64
            }],
            "check_sha256": "303d92c719510000000000000000000000000000000000000000000000000000",
            "target_sha256": "a89077fc05360000000000000000000000000000000000000000000000000000",
            "base_image": "sysemble-vm:0.5.0",
            "base_image_sha256": "abc0000000000000000000000000000000000000000000000000000000000000",
            "runtime_version": "0.0.1",
            "emulator": {
                "version": "9.2.0", "machine": "pc-q35", "accel": "hvf", "arch": "x86_64"
            }
        },
        "environment": "simulated",
        "protection": "sealed",
        "origin": {"workspace": "dev", "checkpoint": "c2", "stage": null},
        "verdict": "pass",
        "reason": null,
        "tally": {"pass": 1, "fail": 0, "inconclusive": 0},
        "runs": [{
            "run": 1, "verdict": "pass", "reason": null,
            "steps": [check_step_json(1, "boot", json!({}), "pass", None, None)]
        }],
        "limitations": [],
        "previous": {
            "id": "e0",
            "digest": "a68182fc612c0000000000000000000000000000000000000000000000000000"
        }
    })
}

fn evidence_get_json() -> Value {
    json!({
        "manifest": evidence_manifest_json(),
        "files": [
            {"path": "check.yaml", "size": 344, "sha256": "303d92c719510000000000000000000000000000000000000000000000000000"},
            {"path": "manifest.json", "size": 5381, "sha256": "5fdd382d00190000000000000000000000000000000000000000000000000000"}
        ],
        "digest": "a41f970e2b1f0000000000000000000000000000000000000000000000000000",
        "dir": "/tmp/sysemble-evidence/e1"
    })
}

fn sealed_result(
    verdict: &str,
    reason: Option<&str>,
    pass: u64,
    fail: u64,
    inconclusive: u64,
) -> Value {
    let mut result = check_result_json(
        verdict,
        reason,
        pass,
        fail,
        inconclusive,
        vec![json!({
            "run": 1, "verdict": verdict, "reason": reason,
            "steps": [check_step_json(1, "boot", json!({}), verdict, reason, None)]
        })],
    );
    result["protection"] = json!("sealed");
    result["evidence"] = json!("e1");
    result
}

#[test]
fn verify_wait_prints_sealed_result_and_evidence_inputs() {
    let home = TempHome::new("verify-wait");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        let result = sealed_result("pass", None, 1, 0, 0);
        match index {
            0 => send_frame(stream, &result_frame(&id, &json!({"job": "jverify"}))),
            1 => send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({
                        "job": "jverify", "state": "succeeded", "exit_code": 0,
                        "result": result
                    }),
                ),
            ),
            _ => send_frame(stream, &result_frame(&id, &evidence_get_json())),
        };
    });
    let output = run(
        home.path(),
        &["verify", "dev", "--file", "check.yaml", "--wait"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.starts_with("verdict: pass  (sealed; evidence e1;"),
        "{text}"
    );
    assert!(text.contains("inputs:"), "{text}");
    assert!(text.contains("out/disk.img"), "{text}");
    assert!(
        text.contains("evidence: e1  /tmp/sysemble-evidence/e1"),
        "{text}"
    );
}

#[test]
fn verify_wait_failure_exits_one() {
    let home = TempHome::new("verify-wait-fail");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        match index {
            0 => send_frame(stream, &result_frame(&id, &json!({"job": "jverify"}))),
            1 => send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({
                        "job": "jverify", "state": "succeeded", "exit_code": 1,
                        "result": sealed_result("fail", None, 0, 1, 0)
                    }),
                ),
            ),
            _ => send_frame(stream, &result_frame(&id, &evidence_get_json())),
        };
    });
    let output = run(
        home.path(),
        &["verify", "dev", "--file", "check.yaml", "--wait"],
        &[],
    );
    assert_eq!(exit_code(&output), 1, "{}", stderr(&output));
    assert!(stdout(&output).starts_with("verdict: fail"));
}

#[test]
fn evidence_list_show_and_verify_commands() {
    let home = TempHome::new("evidence-commands");
    let server = common::FakeServer::start(home.path(), |_, request, stream| {
        let id = request_id(request).to_string();
        let method = request["method"].as_str().unwrap_or("");
        let response = match method {
            "evidence.list" => result_frame(
                &id,
                &json!({"evidence": [{
                    "id": "e1", "created_at": "2026-12-05T15:34:56Z",
                    "workspace": "dev", "verdict": "pass", "reason": null,
                    "job": "jverify", "problem": null
                }]}),
            ),
            "evidence.get" if request["params"]["id"] == "e1" => {
                result_frame(&id, &evidence_get_json())
            }
            "evidence.get" => {
                common::error_frame(&id, "SYSEMBLE_NOT_FOUND", "no evidence e9", None)
            }
            "evidence.verify" => {
                if request["params"].get("id").is_some() {
                    result_frame(&id, &json!({"checked": ["e1"]}))
                } else {
                    result_frame(&id, &json!({"checked": ["e1", "e2"]}))
                }
            }
            other => common::error_frame(&id, "SYSEMBLE_INTERNAL", other, None),
        };
        send_frame(stream, &response);
    });
    let list = run(home.path(), &["evidence", "list"], &[]);
    assert_eq!(exit_code(&list), 0, "{}", stderr(&list));
    assert!(stdout(&list).contains("e1"), "{}", stdout(&list));
    let show = run(home.path(), &["evidence", "show", "e1"], &[]);
    assert_eq!(exit_code(&show), 0, "{}", stderr(&show));
    assert!(stdout(&show).contains("evidence e1"), "{}", stdout(&show));
    for command in [vec!["evidence", "verify"], vec!["evidence", "verify", "e1"]] {
        let output = run(home.path(), &command, &[]);
        assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
        assert!(stdout(&output).starts_with("ok:"), "{}", stdout(&output));
    }
    let missing = run(home.path(), &["evidence", "show", "e9"], &[]);
    assert_eq!(exit_code(&missing), 68, "{}", stderr(&missing));
    assert!(server.request_count() >= 4);
}

#[test]
fn check_run_default_wait_retries_a_job_timeout() {
    let home = TempHome::new("check-run-indefinite-wait");
    let result = check_result_json(
        "pass",
        None,
        1,
        0,
        0,
        vec![json!({
            "run": 1, "verdict": "pass", "reason": null,
            "steps": [check_step_json(1, "boot", json!({}), "pass", None, None)]
        })],
    );
    let server = common::FakeServer::start(home.path(), move |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(stream, &result_frame(&id, &json!({"job": "jcheck"})));
        } else if index == 1 {
            send_frame(
                stream,
                &common::error_frame(&id, "SYSEMBLE_TIMEOUT", "still running", None),
            );
        } else {
            send_frame(
                stream,
                &result_frame(
                    &id,
                    &json!({
                        "job": "jcheck", "state": "succeeded", "exit_code": 0,
                        "result": result
                    }),
                ),
            );
        }
    });
    let output = run(
        home.path(),
        &["check", "run", "dev", "--file", "check.yaml", "--wait"],
        &[],
    );
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert!(
        stdout(&output).starts_with("check: pass"),
        "{}",
        stdout(&output)
    );
    let requests = server.requests();
    assert_eq!(requests.len(), 3, "{requests:?}");
    assert_eq!(requests[1]["method"], "job.wait");
    assert_eq!(requests[1]["params"]["timeout_s"], 60);
}

#[test]
fn check_run_explicit_wait_timeout_does_not_retry() {
    let home = TempHome::new("check-run-explicit-timeout");
    let _server = common::FakeServer::start(home.path(), |index, request, stream| {
        let id = request_id(request).to_string();
        if index == 0 {
            send_frame(stream, &result_frame(&id, &json!({"job": "jcheck"})));
        } else {
            send_frame(
                stream,
                &common::error_frame(&id, "SYSEMBLE_TIMEOUT", "still running", None),
            );
        }
    });
    let output = run(
        home.path(),
        &["check", "run", "dev", "--file", "check.yaml", "--wait=1"],
        &[],
    );
    assert_eq!(exit_code(&output), 70, "{}", stderr(&output));
}
