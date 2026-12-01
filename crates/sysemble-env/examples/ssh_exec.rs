//! Tiny end-to-end driver for [`sysemble_env::SshExecBackend`].
//!
//! `sysemble env` does not expose an `exec` command yet (P2-b), so the real-VM
//! end-to-end script uses this example to exercise the exact SSH command
//! wrapper, timeout handling, and disconnect behaviour:
//!
//! ```text
//! cargo run -q -p sysemble-env --example ssh_exec -- \
//!   --host 192.168.64.5 --port 22 --user dev \
//!   --key <id_ed25519> --known-hosts <known_hosts> --timeout-secs 2 \
//!   -- sh -c 'trap "" TERM; sleep 300'
//! ```
//!
//! Exit code: the remote command's exit code on success, otherwise the
//! [`sysemble_env::EnvError`] exit code (4 for a timeout).

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use sysemble_env::{ExecBackend, ExecRequest, SshExecBackend};

fn usage() -> ! {
    eprintln!(
        "usage: ssh_exec --host <ip> --port <port> --user <name> --key <path> \
         --known-hosts <path> [--timeout-secs 120] -- <argv>..."
    );
    std::process::exit(2);
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut host: Option<String> = None;
    let mut port: Option<u16> = None;
    let mut user: Option<String> = None;
    let mut key: Option<PathBuf> = None;
    let mut known_hosts: Option<PathBuf> = None;
    let mut timeout_secs = 120u64;
    let mut argv: Vec<String> = Vec::new();

    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--host" => host = args.next(),
            "--port" => port = args.next().and_then(|value| value.parse().ok()),
            "--user" => user = args.next(),
            "--key" => key = args.next().map(PathBuf::from),
            "--known-hosts" => known_hosts = args.next().map(PathBuf::from),
            "--timeout-secs" => {
                timeout_secs = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(120);
            }
            "--" => {
                argv.extend(args);
                break;
            }
            other => {
                // Allow `-- sh -c ...` to be omitted for simple cases.
                argv.push(other.to_string());
                argv.extend(args);
                break;
            }
        }
    }

    let (Some(host), Some(port), Some(user), Some(key), Some(known_hosts)) =
        (host, port, user, key, known_hosts)
    else {
        usage();
    };
    if argv.is_empty() {
        usage();
    }

    let backend = SshExecBackend::new("ssh", host, port, user, key, known_hosts);
    let mut request = ExecRequest::new(argv);
    request.timeout = Duration::from_secs(timeout_secs.max(1));

    match backend.exec(request) {
        Ok(result) => {
            print!("{}", String::from_utf8_lossy(&result.stdout));
            eprint!("{}", String::from_utf8_lossy(&result.stderr));
            ExitCode::from(result.exit_code.clamp(0, 255) as u8)
        }
        Err(error) => {
            eprintln!("ssh_exec: {error}");
            ExitCode::from(error.exit_code())
        }
    }
}
