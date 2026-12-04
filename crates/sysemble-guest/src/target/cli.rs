//! Command-line parsing for `sysemble-guest target`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::exit;
use crate::target::commands;
use crate::target::error::{print_failure, print_success, Failure};

#[derive(Debug)]
pub struct Common {
    pub state_dir: PathBuf,
    pub instance: String,
}

#[derive(Debug)]
pub enum Action {
    Up {
        launch: Option<PathBuf>,
        resume: bool,
    },
    Status,
    Down {
        keep: bool,
        reason: Reason,
    },
    Serial {
        since: u64,
        max_bytes: u64,
        out: PathBuf,
    },
    Frame {
        out: PathBuf,
    },
    Textbuf {
        out: PathBuf,
    },
    Keys {
        from: PathBuf,
        gap_ms: u64,
        hold_ms: u64,
    },
    SerialWrite {
        from: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Down,
    Cut,
}

pub fn main(args: Vec<OsString>) -> ExitCode {
    if args.is_empty() {
        let failure = Failure::usage("missing target subcommand");
        return ExitCode::from(print_failure(&failure));
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{}", crate::target::global_help());
        return ExitCode::from(exit::OK);
    }
    let parsed = match parse(args) {
        Ok(parsed) => parsed,
        Err(failure) => return ExitCode::from(print_failure(&failure)),
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        commands::run(&parsed.0, &parsed.1)
    }));
    match result {
        Ok(Ok(value)) => ExitCode::from(print_success(&value)),
        Ok(Err(failure)) => ExitCode::from(print_failure(&failure)),
        Err(_) => ExitCode::from(print_failure(&Failure::internal(
            "target driver panicked; see standard error",
        ))),
    }
}

fn parse(args: Vec<OsString>) -> Result<(Common, Action), Failure> {
    let mut iter = args.into_iter();
    let command = iter
        .next()
        .and_then(|value| value.to_str().map(str::to_string))
        .ok_or_else(|| Failure::usage("missing target subcommand"))?;
    let mut state_dir: Option<PathBuf> = None;
    let mut instance: Option<String> = None;
    let mut launch: Option<PathBuf> = None;
    let mut resume = false;
    let mut keep = false;
    let mut reason = Reason::Down;
    let mut since: Option<u64> = None;
    let mut max_bytes = 1_048_576u64;
    let mut out: Option<PathBuf> = None;
    let mut from: Option<PathBuf> = None;
    let mut gap_ms = 50u64;
    let mut hold_ms = 50u64;
    let mut saw_launch = false;
    let mut seen: Vec<&'static str> = Vec::new();

    let mut remaining = iter.peekable();
    while let Some(argument) = remaining.next() {
        let text = argument
            .to_str()
            .ok_or_else(|| Failure::usage("arguments must be valid UTF-8"))?;
        if text == "--" {
            if remaining.next().is_some() {
                return Err(Failure::usage("unexpected positional argument"));
            }
            break;
        }
        let (name, inline) = match text.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (text, None),
        };
        let mut value = |what: &str| -> Result<OsString, Failure> {
            if let Some(inline) = inline {
                return Ok(OsString::from(inline));
            }
            remaining
                .next()
                .ok_or_else(|| Failure::usage(format!("{what} requires a value")))
        };
        match name {
            "--state-dir" => {
                seen.push("--state-dir");
                state_dir = Some(path_value(value("--state-dir")?, "--state-dir")?);
            }
            "--instance" => {
                seen.push("--instance");
                let raw = value("--instance")?;
                let text = raw
                    .to_str()
                    .ok_or_else(|| Failure::usage("--instance must be valid UTF-8"))?;
                if text.is_empty() {
                    return Err(Failure::usage("--instance must not be empty"));
                }
                instance = Some(text.to_string());
            }
            "--launch" => {
                seen.push("--launch");
                launch = Some(path_value(value("--launch")?, "--launch")?);
                saw_launch = true;
            }
            "--resume" => {
                if inline.is_some() {
                    return Err(Failure::usage("--resume does not take a value"));
                }
                seen.push("--resume");
                resume = true;
            }
            "--keep" => {
                if inline.is_some() {
                    return Err(Failure::usage("--keep does not take a value"));
                }
                seen.push("--keep");
                keep = true;
            }
            "--reason" => {
                seen.push("--reason");
                let raw = value("--reason")?;
                reason = match raw.to_str() {
                    Some("down") => Reason::Down,
                    Some("cut") => Reason::Cut,
                    _ => return Err(Failure::usage("--reason must be `down` or `cut`")),
                };
            }
            "--since" => {
                seen.push("--since");
                since = Some(parse_u64(value("--since")?, "--since")?);
            }
            "--max-bytes" => {
                seen.push("--max-bytes");
                max_bytes = parse_u64(value("--max-bytes")?, "--max-bytes")?;
            }
            "--out" => {
                seen.push("--out");
                out = Some(path_value(value("--out")?, "--out")?);
            }
            "--from" => {
                seen.push("--from");
                from = Some(path_value(value("--from")?, "--from")?);
            }
            "--gap-ms" => {
                seen.push("--gap-ms");
                gap_ms = parse_u64(value("--gap-ms")?, "--gap-ms")?;
            }
            "--hold-ms" => {
                seen.push("--hold-ms");
                hold_ms = parse_u64(value("--hold-ms")?, "--hold-ms")?;
            }
            other => {
                let _ = other;
                return Err(Failure::usage(format!("unknown argument: {text}")));
            }
        }
    }

    let state_dir = state_dir.ok_or_else(|| Failure::usage("--state-dir is required"))?;
    let instance = instance.ok_or_else(|| Failure::usage("--instance is required"))?;
    let action = match command.as_str() {
        "up" => {
            if saw_launch == resume {
                return Err(Failure::usage(
                    "--launch and --resume are mutually exclusive and one is required",
                ));
            }
            check_options(&seen, &["--launch", "--resume"], "up")?;
            Action::Up { launch, resume }
        }
        "status" => {
            check_options(&seen, &[], "status")?;
            Action::Status
        }
        "down" => {
            check_options(&seen, &["--keep", "--reason"], "down")?;
            Action::Down { keep, reason }
        }
        "serial" => {
            check_options(&seen, &["--since", "--max-bytes", "--out"], "serial")?;
            let since = since.ok_or_else(|| Failure::usage("--since is required"))?;
            let out = out.ok_or_else(|| Failure::usage("--out is required"))?;
            Action::Serial {
                since,
                max_bytes,
                out,
            }
        }
        "frame" | "textbuf" => {
            check_options(&seen, &["--out"], &command)?;
            let out = out.ok_or_else(|| Failure::usage("--out is required"))?;
            if command == "frame" {
                Action::Frame { out }
            } else {
                Action::Textbuf { out }
            }
        }
        "keys" => {
            check_options(&seen, &["--from", "--gap-ms", "--hold-ms"], "keys")?;
            let from = from.ok_or_else(|| Failure::usage("--from is required"))?;
            Action::Keys {
                from,
                gap_ms,
                hold_ms,
            }
        }
        "serial-write" => {
            check_options(&seen, &["--from"], "serial-write")?;
            let from = from.ok_or_else(|| Failure::usage("--from is required"))?;
            Action::SerialWrite { from }
        }
        other => {
            return Err(Failure::usage(format!(
                "unknown target subcommand: {other}"
            )))
        }
    };
    Ok((
        Common {
            state_dir,
            instance,
        },
        action,
    ))
}

fn check_options(seen: &[&str], allowed: &[&str], command: &str) -> Result<(), Failure> {
    for option in seen {
        if *option == "--state-dir" || *option == "--instance" {
            continue;
        }
        if !allowed.contains(option) {
            return Err(Failure::usage(format!(
                "unexpected option for target {command}: {option}"
            )));
        }
    }
    Ok(())
}

fn path_value(value: OsString, option: &str) -> Result<PathBuf, Failure> {
    if value.is_empty() {
        return Err(Failure::usage(format!("{option} must not be empty")));
    }
    Ok(PathBuf::from(value))
}

fn parse_u64(value: OsString, option: &str) -> Result<u64, Failure> {
    let text = value
        .to_str()
        .ok_or_else(|| Failure::usage(format!("{option} must be a decimal integer")))?;
    text.parse::<u64>()
        .map_err(|_| Failure::usage(format!("{option} must be a decimal integer")))
}
