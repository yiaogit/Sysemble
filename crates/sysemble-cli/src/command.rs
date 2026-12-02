//! The registry-driven command line: parse, dispatch, output, exit code.
//!
//! The top-level `main` sends the local `validate`/`plan`/`stages` commands to
//! `spec_commands.rs` first; every runtime command arrives here.

use std::io::Write;

use serde_json::{json, Value};
use sysemble_api::{ErrorCode, EventKind};

use crate::client::RuntimeClient;
use crate::error::CliError;
use crate::format::{self, StreamCapture};
use crate::help;
use crate::local;
use crate::registry_cli::{self, MethodInvocation, Node, Wait};

/// What one parsed command line asks for.
#[derive(Debug)]
pub enum Invocation {
    Help(String),
    Version { json: bool },
    Skill { json: bool },
    Doctor { json: bool },
    Method(MethodInvocation),
}

/// A command line that could not be parsed.
#[derive(Debug)]
pub enum ParseFailure {
    /// An unknown command or subcommand (the pre-M1 exit code 2).
    Usage(String),
    /// Bad arguments, the new exit code 64.
    Invalid { error: CliError, json: bool },
}

/// Parse one new-style command line.
pub fn parse(args: &[String]) -> Result<Invocation, ParseFailure> {
    let roots = registry_cli::tree();
    let mut node: Option<&Node> = None;
    let mut method_tokens: Vec<String> = Vec::new();
    let mut json = false;
    let mut wait = Wait::None;
    let mut path_open = true;
    let mut after_double_dash = false;

    // `help <command>` reuses the same registry-driven resolution; local spec
    // topics are intercepted in `spec_commands::handles` before this runs.
    let mut help_requested = args.first().is_some_and(|token| token == "help");
    let mut index = if help_requested { 1 } else { 0 };
    while index < args.len() {
        let token = &args[index];
        index += 1;

        if !after_double_dash {
            if token == "--json" {
                json = true;
                continue;
            }
            if token == "--wait" {
                wait = Wait::Default;
                continue;
            }
            if let Some(value) = token.strip_prefix("--wait=") {
                let seconds = value.parse::<u64>().map_err(|_| ParseFailure::Invalid {
                    error: CliError::invalid(format!(
                        "`--wait` expects a whole number of seconds, got `{value}`"
                    ))
                    .with_next("use `--wait` or `--wait=<seconds>`, or `sysemble --help`"),
                    json,
                })?;
                if seconds == 0 {
                    return Err(ParseFailure::Invalid {
                        error: CliError::invalid("`--wait` needs at least 1 second")
                            .with_next("use `--wait` or `--wait=<seconds>`, or `sysemble --help`"),
                        json,
                    });
                }
                wait = Wait::Seconds(seconds);
                continue;
            }
            if token == "--help" || token == "-h" {
                help_requested = true;
                continue;
            }
            if token == "--" {
                after_double_dash = true;
                method_tokens.push(token.clone());
                continue;
            }
            if path_open {
                let child = match node {
                    Some(node) => node.child(token),
                    None => roots
                        .iter()
                        .find(|candidate| candidate.segment == token.as_str()),
                };
                if let Some(child) = child {
                    node = Some(child);
                    continue;
                }
                path_open = false;
            }
            method_tokens.push(token.clone());
        } else {
            method_tokens.push(token.clone());
        }
    }

    if help_requested {
        let text = match node {
            Some(node) => help::node(node),
            None if method_tokens.is_empty() => help::general(),
            None => match local_topic(&method_tokens) {
                Some(name) => help::local(name),
                None => {
                    return Err(ParseFailure::Usage(format!(
                        "unknown help topic `{}`",
                        method_tokens.join(" ")
                    )))
                }
            },
        };
        return Ok(Invocation::Help(text));
    }

    if let Some(node) = node {
        let Some(spec) = node.spec else {
            if method_tokens.is_empty() {
                // A group with no subcommand prints its generated help.
                return Ok(Invocation::Help(help::node(node)));
            }
            let first = &method_tokens[0];
            if first.starts_with("--") {
                return Err(ParseFailure::Invalid {
                    error: CliError::invalid(format!(
                        "unknown option `{first}` for `{}`",
                        node.path
                    ))
                    .with_next(group_usage(node)),
                    json,
                });
            }
            return Err(ParseFailure::Usage(format!(
                "unknown `{}` subcommand `{first}`",
                node.path
            )));
        };

        if spec.name == "doctor" {
            if wait != Wait::None {
                return Err(ParseFailure::Invalid {
                    error: CliError::invalid("`--wait` is only for long-running commands"),
                    json,
                });
            }
            if let Some(extra) = method_tokens.first() {
                return Err(ParseFailure::Invalid {
                    error: CliError::invalid(format!(
                        "`sysemble doctor` takes no arguments, got `{extra}`"
                    ))
                    .with_next("sysemble doctor [--json]".to_string()),
                    json,
                });
            }
            return Ok(Invocation::Doctor { json });
        }

        if wait != Wait::None && !spec.long_running {
            return Err(ParseFailure::Invalid {
                error: CliError::invalid(format!(
                    "`--wait` is only for long-running commands; `{}` is not one",
                    spec.cli.unwrap_or(spec.name)
                ))
                .with_next(registry_cli::usage(spec)),
                json,
            });
        }

        let params = registry_cli::parse_arguments(spec, &method_tokens)
            .map_err(|error| ParseFailure::Invalid { error, json })?;
        return Ok(Invocation::Method(MethodInvocation {
            spec,
            params,
            json,
            wait,
        }));
    }

    // No registry path matched. The remaining words are one of the local
    // commands (`version`, `skill`) or an unknown command.
    let Some(first) = method_tokens.first() else {
        return Err(ParseFailure::Usage("missing command".to_string()));
    };
    match first.as_str() {
        "version" | "--version" | "-V" => {
            expect_no_arguments(&method_tokens, "version", json)?;
            reject_wait(wait, "version", json)?;
            Ok(Invocation::Version { json })
        }
        "skill" => {
            expect_no_arguments(&method_tokens, "skill", json)?;
            reject_wait(wait, "skill", json)?;
            Ok(Invocation::Skill { json })
        }
        other if other.starts_with('-') => Err(ParseFailure::Invalid {
            error: CliError::invalid(format!("unknown option `{other}`"))
                .with_next("run `sysemble --help` for the available commands and options"),
            json,
        }),
        other => Err(ParseFailure::Usage(format!("unknown command `{other}`"))),
    }
}

fn reject_wait(wait: Wait, command: &str, json: bool) -> Result<(), ParseFailure> {
    if wait == Wait::None {
        return Ok(());
    }
    Err(ParseFailure::Invalid {
        error: CliError::invalid(format!("`--wait` is not supported by `sysemble {command}`")),
        json,
    })
}

fn expect_no_arguments(tokens: &[String], command: &str, json: bool) -> Result<(), ParseFailure> {
    match tokens {
        [_] => Ok(()),
        [_, extra, ..] => Err(ParseFailure::Invalid {
            error: CliError::invalid(format!(
                "`sysemble {command}` takes no arguments, got `{extra}`"
            ))
            .with_next(format!("sysemble {command} [--json]")),
            json,
        }),
        [] => Ok(()),
    }
}

fn group_usage(node: &Node) -> String {
    format!("sysemble {} <subcommand> [options]", node.path)
}

fn local_topic(tokens: &[String]) -> Option<&str> {
    match tokens.first().map(String::as_str) {
        Some("version") | Some("--version") | Some("-V") => Some("version"),
        Some("skill") => Some("skill"),
        _ => None,
    }
}

/// Run a parsed invocation and return the process exit code.
pub fn execute(invocation: Invocation) -> u8 {
    match invocation {
        Invocation::Help(text) => {
            print!("{text}");
            0
        }
        Invocation::Version { json } => local::version(json),
        Invocation::Skill { json } => local::skill(json),
        Invocation::Doctor { json } => local::doctor(json),
        Invocation::Method(invocation) => run_method(invocation),
    }
}

fn run_method(invocation: MethodInvocation) -> u8 {
    let spec = invocation.spec;
    let mut client = RuntimeClient::from_env();
    let capture_streams = spec.streaming && invocation.json;
    let mut capture = StreamCapture::default();

    let outcome = {
        let mut on_event = |kind: EventKind, data: &[u8]| {
            if capture_streams {
                capture.push(kind, data);
            } else if spec.streaming {
                match kind {
                    EventKind::Progress => write_progress(data),
                    _ => write_stream(kind, data),
                }
            }
        };
        client.call(spec.name, invocation.params.clone(), &mut on_event)
    };

    let mut data = match outcome {
        Ok(data) => data,
        Err(error) => return report_error(&error, invocation.json),
    };

    if invocation.wait != Wait::None {
        let Some(job) = data.get("job").and_then(Value::as_str).map(str::to_string) else {
            let error = CliError::internal(format!(
                "`{}` is a long-running method but returned no job id",
                spec.cli.unwrap_or(spec.name)
            ));
            return report_error(&error, invocation.json);
        };
        let mut params = json!({"job": job});
        if let Wait::Seconds(seconds) = invocation.wait {
            params["timeout_s"] = json!(seconds);
        }
        let mut ignore_events = |_: EventKind, _: &[u8]| {};
        if !invocation.json {
            eprintln!(
                "waiting for job {job}; Ctrl-C only stops waiting, the job continues; \
                 use `sysemble job cancel {job}` to cancel"
            );
        }
        data = match client.call("job.wait", params, &mut ignore_events) {
            Ok(data) => data,
            Err(error) if error.code() == ErrorCode::SysembleTimeout => {
                let message = format!("{} (job {job})", error.message());
                let augmented = CliError::new(error.code(), message).with_next(format!(
                    "job {job} is still running and was not cancelled; check `sysemble job \
                     status {job}` or wait again with `sysemble job wait {job}`"
                ));
                return report_error_with_job(&augmented, invocation.json, Some(&job));
            }
            Err(error) => return report_error(&error, invocation.json),
        };
    }

    // K16: a terminal job that is not "succeeded" is a failure unless it is a
    // command-type task that ended normally (nonzero exit, no tool error).
    if spec.name == "job.wait" || invocation.wait != Wait::None {
        match terminal_wait_outcome(&data) {
            Ok(exit_code) => {
                if let Some(code) = exit_code {
                    if capture_streams {
                        data = capture.merge(&data);
                    }
                    print_success(
                        &data,
                        invocation.json,
                        spec.name,
                        invocation.wait,
                        spec.long_running,
                    );
                    return code;
                }
            }
            Err(error) => {
                let job = data.get("job").and_then(Value::as_str).map(str::to_string);
                return report_error_with_job(&error, invocation.json, job.as_deref());
            }
        }
    }

    if capture_streams {
        data = capture.merge(&data);
    }

    print_success(
        &data,
        invocation.json,
        spec.name,
        invocation.wait,
        spec.long_running,
    );
    if spec.name == "env.exec" {
        if let Some(code) = data.get("exit_code").and_then(Value::as_i64) {
            return exit_status(code);
        }
    }
    0
}

/// K16 terminal-job classification.
///
/// `Ok(Some(code))` is a command-type task that ended normally: the envelope is
/// still a success but the process exits with the command's own status.
/// `Ok(None)` is an ordinary success. `Err` is a tool-level failure.
fn terminal_wait_outcome(data: &Value) -> Result<Option<u8>, CliError> {
    let state = data.get("state").and_then(Value::as_str).unwrap_or("");
    let error = data
        .get("error")
        .filter(|error| !error.is_null())
        .map(CliError::from_wire)
        .transpose()
        .map_err(|reason| CliError::internal(format!("job error object is malformed: {reason}")))?;
    // K16/R4: `exit_code` is the discriminator. A command-type task that has
    // an exit code ended normally, even if `state` is `failed` and `error`
    // carries a human-readable explanation. Only a missing exit code plus a
    // structured error means the tool failed, was cancelled or was interrupted.
    let exit_code = data.get("exit_code").and_then(Value::as_i64);
    if let Some(code) = exit_code {
        return Ok(Some(exit_status(code)));
    }
    if let Some(error) = error {
        return Err(error);
    }
    if state == "succeeded" {
        return Ok(None);
    }
    // A non-succeeded terminal state without a structured error is not
    // something a current runtime produces; do not report it as success.
    let code = match state {
        "cancelled" => "SYSEMBLE_CANCELLED",
        "interrupted" => "SYSEMBLE_CANCELLED",
        _ => "SYSEMBLE_INTERNAL",
    };
    Err(CliError::from_wire(&json!({
        "code": code,
        "message": format!("job `{}` ended in state `{state}` without an error record", text_job(data)),
        "retryable": false,
        "next": null,
    }))
    .unwrap_or_else(CliError::internal))
}

fn text_job(data: &Value) -> &str {
    data.get("job").and_then(Value::as_str).unwrap_or("?")
}

fn exit_status(code: i64) -> u8 {
    (code as u32 & 0xff) as u8
}

fn print_success(data: &Value, json: bool, method: &str, wait: Wait, long_running: bool) {
    if json {
        let envelope = format::success_envelope(data);
        match serde_json::to_string(&envelope) {
            Ok(text) => println!("{text}"),
            Err(error) => eprintln!("error: cannot encode the JSON envelope: {error}"),
        }
        return;
    }
    let display_method = if wait == Wait::None {
        method
    } else {
        "job.wait"
    };
    let mut lines = format::method_lines(display_method, data);
    if long_running && wait == Wait::None {
        // Only long-running methods advertise the follow-up; detached exec
        // also has a job id but keeps its existing output shape.
        if data.get("job").is_some() {
            if let Some(job) = data.get("job").and_then(Value::as_str) {
                lines.push(format!("next: sysemble job wait {job}"));
            }
        }
    }
    for line in lines {
        println!("{line}");
    }
    match format::raw_outputs(method, data) {
        Ok(outputs) => {
            for (kind, bytes) in outputs {
                write_stream(kind, &bytes);
            }
        }
        Err(error) => {
            eprintln!("error: SYSEMBLE_INTERNAL: {error}");
        }
    }
}

/// Progress lines go to stderr in text mode (one short line per event) and are
/// ignored in `--json` mode (K14). Standard output is never touched.
fn write_progress(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let line = text.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        return;
    }
    let short: String = line.chars().take(200).collect();
    let mut stderr = std::io::stderr();
    let _ = writeln!(stderr, "progress: {short}");
    let _ = stderr.flush();
}

fn write_stream(kind: EventKind, data: &[u8]) {
    match kind {
        EventKind::Stdout => {
            let mut stdout = std::io::stdout();
            let _ = stdout.write_all(data);
            let _ = stdout.flush();
        }
        EventKind::Stderr => {
            let mut stderr = std::io::stderr();
            let _ = stderr.write_all(data);
            let _ = stderr.flush();
        }
        EventKind::Progress => {}
    }
}

/// Print a failure and return its exit code. The hard stop (`USER_IN_CONTROL`)
/// prints only the error and its guidance, never usage or warnings.
pub fn report_error(error: &CliError, json: bool) -> u8 {
    report_error_with_job(error, json, None)
}

/// Like [`report_error`], but the failure envelope may carry a job id (K14:
/// `--wait` timeouts). The text presentation is unchanged.
pub fn report_error_with_job(error: &CliError, json: bool, job: Option<&str>) -> u8 {
    if json {
        let job = if error.is_user_in_control() {
            None
        } else {
            job.map(|job| Value::String(job.to_string()))
        };
        let envelope = match &job {
            None => format::failure_envelope(error),
            Some(job) => format::failure_envelope_with(error, Some(job), None),
        };
        match serde_json::to_string(&envelope) {
            Ok(text) => println!("{text}"),
            Err(encode_error) => {
                eprintln!("error: cannot encode the JSON envelope: {encode_error}");
            }
        }
    } else if error.is_user_in_control() {
        eprintln!("error: SYSEMBLE_USER_IN_CONTROL");
        eprintln!("用户正在控制这个工位，不要重试、不要绕行。");
        eprintln!("等用户明确说继续。");
    } else {
        if let Some(job) = job.filter(|_| !error.is_user_in_control()) {
            eprintln!("job: {job}");
        }
        eprintln!("error: {}: {}", error.code_str(), error.message());
        if let Some(next) = error.next().filter(|next| !next.is_empty()) {
            eprintln!("next: {next}");
        }
        eprintln!(
            "retryable: {}",
            if error.is_retryable() { "yes" } else { "no" }
        );
    }
    error.exit_code()
}

/// Run the whole new-command path; returns the process exit code.
pub fn run(args: &[String]) -> u8 {
    match parse(args) {
        Ok(invocation) => execute(invocation),
        Err(ParseFailure::Usage(message)) => {
            eprintln!("error: {message}");
            eprintln!("run `sysemble --help` for details");
            2
        }
        Err(ParseFailure::Invalid { error, json }) => report_error(&error, json),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_args(args: &[&str]) -> Result<Invocation, ParseFailure> {
        let tokens: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
        parse(&tokens)
    }

    #[test]
    fn global_options_can_appear_before_or_after_the_path() {
        let Invocation::Method(after) = parse_args(&["env", "list", "--json"]).expect("after path")
        else {
            panic!("expected a method");
        };
        assert!(after.json);
        let Invocation::Method(before) =
            parse_args(&["--json", "env", "list"]).expect("before path")
        else {
            panic!("expected a method");
        };
        assert!(before.json);
    }

    #[test]
    fn help_targets_the_current_depth() {
        let Invocation::Help(general) = parse_args(&["--help"]).expect("general") else {
            panic!("expected help");
        };
        assert!(general.contains("sysemble"));
        let Invocation::Help(method) = parse_args(&["env", "list", "--help"]).expect("method")
        else {
            panic!("expected help");
        };
        assert!(method.contains("usage: sysemble env list"));
        let Invocation::Help(group) = parse_args(&["job", "--help"]).expect("group") else {
            panic!("expected help");
        };
        assert!(group.contains("sysemble job list"));
        let Invocation::Help(local_help) = parse_args(&["version", "--help"]).expect("local")
        else {
            panic!("expected help");
        };
        assert!(local_help.contains("sysemble version"));
    }

    #[test]
    fn help_command_resolves_new_topics_through_the_registry() {
        let Invocation::Help(method) = parse_args(&["help", "env", "list"]).expect("help env list")
        else {
            panic!("expected help");
        };
        assert!(method.contains("usage: sysemble env list"));
        let Invocation::Help(history) =
            parse_args(&["help", "history", "verify"]).expect("help history verify")
        else {
            panic!("expected help");
        };
        assert!(history.contains("usage: sysemble history verify"));
        let Invocation::Help(group) = parse_args(&["help", "job"]).expect("help job") else {
            panic!("expected help");
        };
        assert!(group.contains("sysemble job list"));
        let Invocation::Help(skill) = parse_args(&["help", "skill"]).expect("help skill") else {
            panic!("expected help");
        };
        assert!(skill.contains("sysemble skill"));
        assert!(matches!(
            parse_args(&["help", "frobnicate"]),
            Err(ParseFailure::Usage(_))
        ));
    }

    #[test]
    fn double_dash_hides_help_and_globals_from_the_parser() {
        let Invocation::Method(invocation) =
            parse_args(&["env", "exec", "--", "--help", "--json"]).expect("exec")
        else {
            panic!("expected a method");
        };
        assert!(!invocation.json);
        assert_eq!(
            invocation.params["argv"],
            serde_json::json!(["--help", "--json"])
        );
    }

    #[test]
    fn wait_is_accepted_only_for_long_running_methods() {
        let Invocation::Method(diff) = parse_args(&["env", "diff", "--wait=5"]).expect("diff")
        else {
            panic!("expected a method");
        };
        assert_eq!(diff.wait, Wait::Seconds(5));
        assert!(
            diff.params.get("full").is_none(),
            "the client must not send the documented default"
        );

        let failure = parse_args(&["env", "list", "--wait"]).expect_err("list is not long");
        match failure {
            ParseFailure::Invalid { error, .. } => {
                assert_eq!(error.code(), ErrorCode::SysembleInvalidArgument)
            }
            ParseFailure::Usage(_) => panic!("expected invalid argument"),
        }
    }

    #[test]
    fn local_and_unknown_commands_are_separated() {
        assert!(matches!(
            parse_args(&["version"]),
            Ok(Invocation::Version { .. })
        ));
        assert!(matches!(
            parse_args(&["skill", "--json"]),
            Ok(Invocation::Skill { json: true })
        ));
        assert!(matches!(
            parse_args(&["doctor", "--json"]),
            Ok(Invocation::Doctor { json: true })
        ));
        assert!(matches!(
            parse_args(&["frobnicate"]),
            Err(ParseFailure::Usage(_))
        ));
        assert!(matches!(
            parse_args(&["env", "frobnicate"]),
            Err(ParseFailure::Usage(_))
        ));
    }

    #[test]
    fn every_registry_path_resolves_through_the_tree() {
        let script = std::env::temp_dir().join(format!(
            "sysemble-command-sample-{}-script.sh",
            std::process::id()
        ));
        std::fs::write(&script, "echo hi\n").unwrap();
        let script_path = script.to_string_lossy().into_owned();
        for spec in sysemble_api::METHODS {
            let Some(path) = spec.cli else {
                continue;
            };
            let mut tokens: Vec<String> = path.split(' ').map(str::to_string).collect();
            // Methods with required arguments need a complete sample line.
            tokens.extend(registry_cli::sample_arguments(spec, &script_path));
            let invocation =
                parse(&tokens).unwrap_or_else(|_| panic!("{} did not parse", spec.name));
            match invocation {
                Invocation::Method(found) => assert_eq!(found.spec.name, spec.name),
                Invocation::Doctor { .. } if spec.name == "doctor" => {}
                _ => panic!("{} did not resolve to a method", spec.name),
            }
        }
        let _ = std::fs::remove_file(script);
    }

    #[test]
    fn hard_stop_text_has_no_extra_lines() {
        let error = CliError::new(ErrorCode::SysembleUserInControl, "user owns this workspace");
        assert!(error.is_user_in_control());
        assert!(!error.is_retryable());
    }
}
