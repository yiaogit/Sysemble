//! Command-line parsing for `sysemble-guest target`.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::exit;
use crate::target::commands;
use crate::target::error::{print_failure, print_success, Failure};
use crate::target::m3::{BalloonAction, LinkAction};

#[derive(Debug)]
pub struct Common {
    pub state_dir: PathBuf,
    pub instance: String,
    /// `exec`, `put`, `get`, `sha256` of a peer target: the socket file it
    /// is reached through, instead of an instance (MP contract item 11,
    /// revision 2).
    pub via: Option<String>,
}

impl Common {
    /// Which target a call into a target reaches.
    pub fn way(&self) -> crate::target::reach::Way<'_> {
        match &self.via {
            Some(socket) => crate::target::reach::Way::Via(socket),
            None => crate::target::reach::Way::Instance(&self.instance),
        }
    }
}

#[derive(Debug)]
pub enum Action {
    Up {
        launch: Option<PathBuf>,
        resume: bool,
        /// Have the emulator serve its remote display on a socket file in
        /// the state directory, from this start on.
        display_socket: bool,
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
    Pointer {
        from: PathBuf,
        gap_ms: u64,
    },
    SerialWrite {
        from: PathBuf,
    },
    Exec {
        login: PathBuf,
        timeout_s: u64,
        command: PathBuf,
        stdout: PathBuf,
        stderr: PathBuf,
    },
    Put {
        login: PathBuf,
        timeout_s: u64,
        from: PathBuf,
        to: String,
    },
    Get {
        login: PathBuf,
        timeout_s: u64,
        from: String,
        to: PathBuf,
        max_bytes: u64,
    },
    Sha256 {
        login: PathBuf,
        timeout_s: u64,
        path: String,
    },
    Save {
        timeout_s: u64,
    },
    Load {
        id: String,
        timeout_s: u64,
    },
    Diff {
        from: String,
        to: Option<String>,
        out: PathBuf,
        timeout_s: u64,
    },
    Probe {
        work_root: PathBuf,
        files: Vec<String>,
    },
    Link {
        nic: u64,
        action: LinkAction,
    },
    DiskError {
        disk: u64,
        on: bool,
    },
    Balloon {
        action: BalloonAction,
    },
    Clock {
        offset_ms: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Down,
    Cut,
}

pub fn main(args: Vec<OsString>) -> ExitCode {
    announce_test_hooks();
    if args.is_empty() {
        let failure = Failure::usage("missing target subcommand");
        return ExitCode::from(print_failure(&failure));
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{}", crate::target::global_help());
        return ExitCode::from(exit::OK);
    }
    // `connect` is the `ProxyCommand` of a call into a peer target: its
    // standard input and output are the connection, so it answers nothing.
    if args.first().is_some_and(|first| first == "connect") {
        return connect_main(&args[1..]);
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

/// `target connect --socket <path>`: carry standard input to the socket
/// file and what comes back to standard output, until the far end closes.
fn connect_main(args: &[OsString]) -> ExitCode {
    let socket = match args {
        [flag, path] if flag == "--socket" => path.to_str().map(str::to_string),
        _ => None,
    };
    let Some(socket) = socket.filter(|socket| crate::target::reach::plain_socket_path(socket))
    else {
        eprintln!(
            "sysemble-guest: usage: target connect --socket <absolute path of plain characters>"
        );
        return ExitCode::from(exit::USAGE);
    };
    match crate::target::reach::connect(std::path::Path::new(&socket)) {
        Ok(()) => ExitCode::from(exit::OK),
        Err(error) => {
            eprintln!("sysemble-guest: cannot connect to {socket}: {error}");
            ExitCode::from(1)
        }
    }
}

pub(crate) fn announce_test_hooks() {
    let mut active = Vec::new();
    if std::env::var_os("SYSEMBLE_TARGET_STOP_AFTER").is_some() {
        active.push("SYSEMBLE_TARGET_STOP_AFTER");
    }
    if std::env::var_os("SYSEMBLE_TARGET_SPACE_RESERVE_BYTES").is_some() {
        active.push("SYSEMBLE_TARGET_SPACE_RESERVE_BYTES");
    }
    for name in [
        "SYSEMBLE_TARGET_NET_DIR",
        "SYSEMBLE_TARGET_IP_FORWARD",
        "SYSEMBLE_TARGET_IP",
        "SYSEMBLE_TARGET_TC",
    ] {
        if std::env::var_os(name).is_some() {
            active.push(name);
        }
    }
    if !active.is_empty() {
        eprintln!("sysemble-guest: test hook active: {}", active.join(", "));
    }
}

fn parse(args: Vec<OsString>) -> Result<(Common, Action), Failure> {
    let mut iter = args.into_iter();
    let subcommand = iter
        .next()
        .and_then(|value| value.to_str().map(str::to_string))
        .ok_or_else(|| Failure::usage("missing target subcommand"))?;
    let mut state_dir: Option<PathBuf> = None;
    let mut instance: Option<String> = None;
    let mut via: Option<String> = None;
    let mut launch: Option<PathBuf> = None;
    let mut resume = false;
    let mut display_socket = false;
    let mut keep = false;
    let mut reason = Reason::Down;
    let mut since: Option<u64> = None;
    let mut max_bytes: Option<u64> = None;
    let mut out: Option<PathBuf> = None;
    let mut from: Option<PathBuf> = None;
    let mut gap_ms = 50u64;
    let mut hold_ms = 50u64;
    let mut login: Option<PathBuf> = None;
    let mut timeout_s: Option<u64> = None;
    let mut command: Option<PathBuf> = None;
    let mut stdout_path: Option<PathBuf> = None;
    let mut stderr_path: Option<PathBuf> = None;
    let mut to: Option<PathBuf> = None;
    let mut path: Option<PathBuf> = None;
    let mut id: Option<PathBuf> = None;
    let mut work_root: Option<PathBuf> = None;
    let mut files: Vec<String> = Vec::new();
    let mut nic: Option<u64> = None;
    let mut disk: Option<u64> = None;
    let mut offset_ms: Option<i64> = None;
    let mut link_set: Option<String> = None;
    let mut link_clear = false;
    let mut unplug = false;
    let mut plug = false;
    let mut disk_on = false;
    let mut disk_off = false;
    let mut balloon_query = false;
    let mut balloon_mb: Option<u64> = None;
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
            "--clear" | "--unplug" | "--plug" | "--on" | "--off" | "--query" => {
                if inline.is_some() {
                    return Err(Failure::usage(format!("{name} does not take a value")));
                }
                seen.push(match name {
                    "--clear" => "--clear",
                    "--unplug" => "--unplug",
                    "--plug" => "--plug",
                    "--on" => "--on",
                    "--off" => "--off",
                    _ => "--query",
                });
                match name {
                    "--clear" => link_clear = true,
                    "--unplug" => unplug = true,
                    "--plug" => plug = true,
                    "--on" => disk_on = true,
                    "--off" => disk_off = true,
                    _ => balloon_query = true,
                }
            }
            "--state-dir" => {
                seen.push("--state-dir");
                state_dir = Some(path_value(value("--state-dir")?, "--state-dir")?);
            }
            "--via" => {
                seen.push("--via");
                let raw = value("--via")?;
                let text = raw
                    .to_str()
                    .filter(|text| crate::target::reach::plain_socket_path(text))
                    .ok_or_else(|| {
                        Failure::usage("--via must be an absolute socket path of plain characters")
                    })?;
                via = Some(text.to_string());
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
            "--display-socket" => {
                if inline.is_some() {
                    return Err(Failure::usage("--display-socket does not take a value"));
                }
                seen.push("--display-socket");
                display_socket = true;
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
                max_bytes = Some(parse_u64(value("--max-bytes")?, "--max-bytes")?);
            }
            "--login" => {
                seen.push("--login");
                login = Some(path_value(value("--login")?, "--login")?);
            }
            "--timeout-s" => {
                seen.push("--timeout-s");
                timeout_s = Some(parse_u64(value("--timeout-s")?, "--timeout-s")?);
            }
            "--command" => {
                seen.push("--command");
                command = Some(path_value(value("--command")?, "--command")?);
            }
            "--stdout" => {
                seen.push("--stdout");
                stdout_path = Some(path_value(value("--stdout")?, "--stdout")?);
            }
            "--stderr" => {
                seen.push("--stderr");
                stderr_path = Some(path_value(value("--stderr")?, "--stderr")?);
            }
            "--to" => {
                seen.push("--to");
                to = Some(path_value(value("--to")?, "--to")?);
            }
            "--path" => {
                seen.push("--path");
                path = Some(path_value(value("--path")?, "--path")?);
            }
            "--id" => {
                seen.push("--id");
                id = Some(path_value(value("--id")?, "--id")?);
            }
            "--work-root" => {
                seen.push("--work-root");
                work_root = Some(path_value(value("--work-root")?, "--work-root")?);
            }
            "--file" => {
                seen.push("--file");
                let raw = value("--file")?;
                let text = raw
                    .to_str()
                    .ok_or_else(|| Failure::usage("--file must be valid UTF-8"))?;
                files.push(text.to_string());
            }
            "--nic" => {
                seen.push("--nic");
                nic = Some(parse_u64(value("--nic")?, "--nic")?);
            }
            "--disk" => {
                seen.push("--disk");
                disk = Some(parse_u64(value("--disk")?, "--disk")?);
            }
            "--offset-ms" => {
                seen.push("--offset-ms");
                offset_ms = Some(parse_i64(value("--offset-ms")?, "--offset-ms")?);
            }
            "--set" => {
                seen.push("--set");
                let raw = value("--set")?;
                link_set = Some(
                    raw.to_str()
                        .ok_or_else(|| Failure::usage("--set must be valid UTF-8"))?
                        .to_string(),
                );
            }
            "--mb" => {
                seen.push("--mb");
                balloon_mb = Some(parse_u64(value("--mb")?, "--mb")?);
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

    let probe = subcommand == "probe";
    let state_dir = if probe {
        state_dir.unwrap_or_default()
    } else {
        state_dir.ok_or_else(|| Failure::usage("--state-dir is required"))?
    };
    // A peer target is reached through its socket file, and only for a
    // command, a file or a digest.
    let reaching = matches!(subcommand.as_str(), "exec" | "put" | "get" | "sha256");
    if via.is_some() && (!reaching || instance.is_some()) {
        return Err(Failure::usage(
            "--via goes with exec, put, get and sha256 only, and instead of --instance",
        ));
    }
    let instance = if probe || via.is_some() {
        instance.unwrap_or_default()
    } else {
        instance.ok_or_else(|| Failure::usage("--instance is required"))?
    };
    let action = match subcommand.as_str() {
        "up" => {
            if saw_launch == resume {
                return Err(Failure::usage(
                    "--launch and --resume are mutually exclusive and one is required",
                ));
            }
            check_options(&seen, &["--launch", "--resume", "--display-socket"], "up")?;
            Action::Up {
                launch,
                resume,
                display_socket,
            }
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
                max_bytes: max_bytes.unwrap_or(1_048_576),
                out,
            }
        }
        "frame" | "textbuf" => {
            check_options(&seen, &["--out"], &subcommand)?;
            let out = out.ok_or_else(|| Failure::usage("--out is required"))?;
            if subcommand == "frame" {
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
        "pointer" => {
            check_options(&seen, &["--from", "--gap-ms"], "pointer")?;
            let from = from.ok_or_else(|| Failure::usage("--from is required"))?;
            Action::Pointer { from, gap_ms }
        }
        "serial-write" => {
            check_options(&seen, &["--from"], "serial-write")?;
            let from = from.ok_or_else(|| Failure::usage("--from is required"))?;
            Action::SerialWrite { from }
        }
        "exec" => {
            check_options(
                &seen,
                &[
                    "--login",
                    "--timeout-s",
                    "--command",
                    "--stdout",
                    "--stderr",
                ],
                "exec",
            )?;
            let login = required_path(login, "--login")?;
            let timeout_s = required_timeout(timeout_s)?;
            let command = required_path(command, "--command")?;
            let stdout = required_path(stdout_path, "--stdout")?;
            let stderr = required_path(stderr_path, "--stderr")?;
            Action::Exec {
                login,
                timeout_s,
                command,
                stdout,
                stderr,
            }
        }
        "put" => {
            check_options(&seen, &["--login", "--timeout-s", "--from", "--to"], "put")?;
            let login = required_path(login, "--login")?;
            let timeout_s = required_timeout(timeout_s)?;
            let from = required_path(from, "--from")?;
            let to = required_string(to, "--to")?;
            Action::Put {
                login,
                timeout_s,
                from,
                to,
            }
        }
        "get" => {
            check_options(
                &seen,
                &["--login", "--timeout-s", "--from", "--to", "--max-bytes"],
                "get",
            )?;
            let login = required_path(login, "--login")?;
            let timeout_s = required_timeout(timeout_s)?;
            let from = required_string(from, "--from")?;
            let to = required_path(to, "--to")?;
            Action::Get {
                login,
                timeout_s,
                from,
                to,
                max_bytes: max_bytes_for_get(max_bytes),
            }
        }
        "probe" => {
            check_options(&seen, &["--work-root", "--file"], "probe")?;
            let work_root = work_root.ok_or_else(|| Failure::usage("--work-root is required"))?;
            Action::Probe { work_root, files }
        }
        "link" => {
            check_options(
                &seen,
                &["--nic", "--set", "--clear", "--unplug", "--plug"],
                "link",
            )?;
            let nic = nic.ok_or_else(|| Failure::usage("--nic is required"))?;
            let count = usize::from(link_set.is_some())
                + usize::from(link_clear)
                + usize::from(unplug)
                + usize::from(plug);
            if count != 1 {
                return Err(Failure::usage(
                    "exactly one of --set, --clear, --unplug, --plug is required",
                ));
            }
            let action = if let Some(set) = link_set {
                LinkAction::Set(set)
            } else if link_clear {
                LinkAction::Clear
            } else if unplug {
                LinkAction::Unplug
            } else {
                LinkAction::Plug
            };
            Action::Link { nic, action }
        }
        "disk-error" => {
            check_options(&seen, &["--disk", "--on", "--off"], "disk-error")?;
            let disk = disk.ok_or_else(|| Failure::usage("--disk is required"))?;
            if disk_on == disk_off {
                return Err(Failure::usage("exactly one of --on and --off is required"));
            }
            Action::DiskError { disk, on: disk_on }
        }
        "balloon" => {
            check_options(&seen, &["--mb", "--query"], "balloon")?;
            let action = match (balloon_mb, balloon_query) {
                (Some(mb), false) => BalloonAction::Set(mb),
                (None, true) => BalloonAction::Query,
                _ => {
                    return Err(Failure::usage(
                        "exactly one of --mb and --query is required",
                    ))
                }
            };
            Action::Balloon { action }
        }
        "clock" => {
            check_options(&seen, &["--offset-ms"], "clock")?;
            let offset_ms = offset_ms.ok_or_else(|| Failure::usage("--offset-ms is required"))?;
            Action::Clock { offset_ms }
        }
        "save" => {
            check_options(&seen, &["--timeout-s"], "save")?;
            Action::Save {
                timeout_s: timeout_or_default(timeout_s)?,
            }
        }
        "load" => {
            check_options(&seen, &["--timeout-s", "--id"], "load")?;
            let id = required_string(id, "--id")?;
            Action::Load {
                id,
                timeout_s: timeout_or_default(timeout_s)?,
            }
        }
        "diff" => {
            check_options(&seen, &["--timeout-s", "--from", "--to", "--out"], "diff")?;
            let from = required_string(from.take(), "--from")?;
            let to = match to.take() {
                Some(value) => Some(
                    value
                        .into_os_string()
                        .into_string()
                        .map_err(|_| Failure::usage("--to must be valid UTF-8"))?,
                ),
                None => None,
            };
            let out = required_path(out, "--out")?;
            Action::Diff {
                from,
                to,
                out,
                timeout_s: timeout_or_default(timeout_s)?,
            }
        }
        "sha256" => {
            check_options(&seen, &["--login", "--timeout-s", "--path"], "sha256")?;
            let login = required_path(login, "--login")?;
            let timeout_s = required_timeout(timeout_s)?;
            let path = required_string(path, "--path")?;
            Action::Sha256 {
                login,
                timeout_s,
                path,
            }
        }
        _ => {
            return Err(Failure::usage(format!(
                "unknown target subcommand: {subcommand}"
            )))
        }
    };
    Ok((
        Common {
            state_dir,
            instance,
            via,
        },
        action,
    ))
}

fn check_options(seen: &[&str], allowed: &[&str], command: &str) -> Result<(), Failure> {
    for option in seen {
        if *option == "--state-dir" || *option == "--instance" || *option == "--via" {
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

fn required_path(value: Option<PathBuf>, option: &str) -> Result<PathBuf, Failure> {
    value.ok_or_else(|| Failure::usage(format!("{option} is required")))
}

fn required_string(value: Option<PathBuf>, option: &str) -> Result<String, Failure> {
    let value = required_path(value, option)?;
    value
        .into_os_string()
        .into_string()
        .map_err(|_| Failure::usage(format!("{option} must be valid UTF-8")))
}

fn timeout_or_default(value: Option<u64>) -> Result<u64, Failure> {
    let value = value.unwrap_or(300);
    if !(1..=3600).contains(&value) {
        return Err(Failure::usage("--timeout-s must be between 1 and 3600"));
    }
    Ok(value)
}

fn required_timeout(value: Option<u64>) -> Result<u64, Failure> {
    let value = value.ok_or_else(|| Failure::usage("--timeout-s is required"))?;
    if !(1..=3600).contains(&value) {
        return Err(Failure::usage("--timeout-s must be between 1 and 3600"));
    }
    Ok(value)
}

fn max_bytes_for_get(value: Option<u64>) -> u64 {
    value.unwrap_or(67_108_864)
}

fn path_value(value: OsString, option: &str) -> Result<PathBuf, Failure> {
    if value.is_empty() {
        return Err(Failure::usage(format!("{option} must not be empty")));
    }
    Ok(PathBuf::from(value))
}

fn parse_i64(value: OsString, option: &str) -> Result<i64, Failure> {
    let text = value
        .to_str()
        .ok_or_else(|| Failure::usage(format!("{option} must be a decimal integer")))?;
    text.parse::<i64>()
        .map_err(|_| Failure::usage(format!("{option} must be a decimal integer")))
}

fn parse_u64(value: OsString, option: &str) -> Result<u64, Failure> {
    let text = value
        .to_str()
        .ok_or_else(|| Failure::usage(format!("{option} must be a decimal integer")))?;
    text.parse::<u64>()
        .map_err(|_| Failure::usage(format!("{option} must be a decimal integer")))
}
