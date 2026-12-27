//! sysemble-guest: the small tool that Sysemble copies into a guest.
//!
//! It has these jobs, all of which must run inside the virtual machine:
//!
//! * `freeze` -- freeze a filesystem so that the host can clone a clean disk
//!   for a checkpoint, then thaw it again (the host pauses the VM in between);
//! * `diff` -- compare two root filesystems (two block devices mounted
//!   read-only, or two ordinary directory trees) and report what changed;
//! * `target` -- start, inspect, drive and stop a test target (Linux only);
//! * `credential` -- the `git` credential helper that asks the runtime's
//!   credential channel for an attached token;
//! * `disk` -- in the disk reader, a machine of its own: look at the disk of a
//!   system that is not running (Linux only).
//!
//! The binary is built for aarch64 Linux (musl, fully static) so it runs on any
//! distribution. This crate is also a normal workspace member: on macOS the
//! directory diff works unchanged and the Linux-only subcommands report that
//! they need Linux with a non-zero exit code.

mod credential;
mod diff;
mod disk;
mod exit;
mod freeze;
#[cfg(target_os = "linux")]
mod net;
mod target;
mod util;

use std::ffi::OsString;
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// musl has one heap for all threads, and waiting for it took most of the time
/// of an exam. Only the reader has work for several threads; all else goes on
/// with the heap of musl.
#[cfg(target_env = "musl")]
#[global_allocator]
static HEAP: sysemble_audit::heap::Heap = sysemble_audit::heap::Heap::new();

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else {
        eprintln!("error: missing command");
        eprintln!("{}", global_help());
        return ExitCode::from(exit::USAGE);
    };
    let rest: Vec<OsString> = args.collect();
    let code = match first.to_str() {
        Some("--version") | Some("-V") => {
            println!("sysemble-guest {VERSION}");
            exit::OK
        }
        Some("--help") | Some("-h") => {
            println!("{}", global_help());
            exit::OK
        }
        Some("freeze") => freeze::main(rest),
        Some("diff") => diff::cli(rest),
        Some("disk") => {
            #[cfg(target_env = "musl")]
            HEAP.has_many_threads();
            disk::main(rest)
        }
        Some("credential") => credential::main(rest),
        Some("target") => return target::main(rest),
        #[cfg(target_os = "linux")]
        Some("net") => return std::process::ExitCode::from(net::main(rest)),
        #[cfg(not(target_os = "linux"))]
        Some("net") => {
            eprintln!("error: net commands are only available in a Linux build");
            exit::UNSUPPORTED
        }
        Some(other) => {
            if other.starts_with('-') {
                eprintln!("error: unknown option: {other}");
            } else {
                eprintln!("error: unknown command: {other}");
            }
            eprintln!("{}", global_help());
            exit::USAGE
        }
        None => {
            eprintln!("error: command name is not valid UTF-8");
            exit::USAGE
        }
    };
    ExitCode::from(code)
}

fn global_help() -> String {
    format!(
        "sysemble-guest {VERSION} -- in-guest helper for Sysemble

usage:
  sysemble-guest freeze --thaw-after-ms <N> [--path <MOUNTPOINT>]
  sysemble-guest diff --old <DEVICE|DIR> --new <DEVICE|DIR> [--json] [--full]
                      [--exclude-file <FILE>]
  sysemble-guest disk read --judged <DEVICE> --exchange <DEVICE>
  sysemble-guest target <up|status|down|serial|frame|textbuf|keys|serial-write> ...
  sysemble-guest net <up|down|probe|probe-connect> ...
  sysemble-guest credential <get|store|erase>
  sysemble-guest --help | --version

commands:
  freeze   Freeze a filesystem for a checkpoint, hold it for N milliseconds,
           then thaw it and exit. Linux only.
  diff     Compare two root filesystems and report added/removed/modified
           files, package changes, service enablement and account changes.
           Block devices are mounted read-only without journal replay (Linux
           only); directories are compared in place on any platform.
  disk     In the disk reader: mount a copy of another system's disk for
           reading only, its journals replayed, hold the rules against it,
           answer on the exchange disk. Linux only.
  target   Start, inspect, drive and stop a test target inside this guest.
           Linux only; see `sysemble-guest target --help`.
  net      Create, remove and probe the named networks that targets use.
           Linux only.
  credential
           The git credential helper: asks the channel the runtime
           forwarded into this workspace for an attached token.

Run `sysemble-guest <command> --help` for the options of one command."
    )
}
