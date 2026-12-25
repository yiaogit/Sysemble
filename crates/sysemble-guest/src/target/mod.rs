//! `sysemble-guest target`: run and drive a test target inside a guest.
//!
//! The interface is defined by `docs/design/0008-target-driver.md` sections
//! 2, 3 and 4. On non-Linux builds every target subcommand reports that the
//! build does not support it; the rest of the crate still compiles there.

use std::ffi::OsString;
use std::process::ExitCode;

#[cfg(target_os = "linux")]
mod checker;
#[cfg(target_os = "linux")]
pub(crate) mod cli;
#[cfg(target_os = "linux")]
mod commands;
#[cfg(target_os = "linux")]
mod compare;
#[cfg(target_os = "linux")]
mod error;
#[cfg(target_os = "linux")]
mod launch;
#[cfg(target_os = "linux")]
mod lock;
#[cfg(target_os = "linux")]
mod m3;
#[cfg(target_os = "linux")]
mod outside;
#[cfg(target_os = "linux")]
mod probe;
#[cfg(target_os = "linux")]
mod qmp;
#[cfg(target_os = "linux")]
mod reach;
#[cfg(target_os = "linux")]
mod saves;
#[cfg(target_os = "linux")]
mod state;
#[cfg(target_os = "linux")]
mod util;
#[cfg(target_os = "linux")]
mod watcher;

/// Entry point called from `main`.
pub fn main(args: Vec<OsString>) -> ExitCode {
    #[cfg(target_os = "linux")]
    {
        if args.first().is_some_and(|first| first == "checker") {
            return checker::main(args.into_iter().skip(1).collect());
        }
        cli::main(args)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = args;
        eprintln!("error: target commands are only available in a Linux build");
        ExitCode::from(crate::exit::UNSUPPORTED)
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn global_help() -> String {
    format!(
        "sysemble-guest {version} target -- in-guest test-target driver

usage:
  sysemble-guest target up --state-dir <DIR> --instance <ID> --launch <launch.json>
  sysemble-guest target up --state-dir <DIR> --instance <ID> --resume
  sysemble-guest target status --state-dir <DIR> --instance <ID>
  sysemble-guest target down --state-dir <DIR> --instance <ID> [--keep] [--reason down|cut]
  sysemble-guest target serial --state-dir <DIR> --instance <ID> --since <OFFSET> [--max-bytes <N>] --out <FILE>
  sysemble-guest target frame --state-dir <DIR> --instance <ID> --out <FILE>
  sysemble-guest target textbuf --state-dir <DIR> --instance <ID> --out <FILE>
  sysemble-guest target keys --state-dir <DIR> --instance <ID> --from <FILE> [--gap-ms <N>] [--hold-ms <N>]
  sysemble-guest target serial-write --state-dir <DIR> --instance <ID> --from <FILE>
  sysemble-guest target exec --state-dir <DIR> --instance <ID> --login <FILE> --timeout-s <N> --command <FILE> --stdout <FILE> --stderr <FILE>
  sysemble-guest target put --state-dir <DIR> --instance <ID> --login <FILE> --timeout-s <N> --from <FILE> --to <TARGET-PATH>
  sysemble-guest target get --state-dir <DIR> --instance <ID> --login <FILE> --timeout-s <N> --from <TARGET-PATH> --to <FILE> [--max-bytes <N>]
  sysemble-guest target sha256 --state-dir <DIR> --instance <ID> --login <FILE> --timeout-s <N> --path <TARGET-PATH>
  sysemble-guest target save --state-dir <DIR> --instance <ID> [--timeout-s <N>]
  sysemble-guest target load --state-dir <DIR> --instance <ID> --id <t<N>> [--timeout-s <N>]
  sysemble-guest target diff --state-dir <DIR> --instance <ID> --from <t<N>> [--to <t<N>>] --out <FILE> [--timeout-s <N>]
  sysemble-guest target probe --work-root <DIR> --file <RELATIVE-PATH> [--file <RELATIVE-PATH> ...]
  sysemble-guest target link --state-dir <DIR> --instance <ID> --nic <i> (--set <JSON> | --clear | --unplug | --plug)
  sysemble-guest target disk-error --state-dir <DIR> --instance <ID> --disk <k> (--on | --off)
  sysemble-guest target balloon --state-dir <DIR> --instance <ID> (--mb <N> | --query)
  sysemble-guest target clock --state-dir <DIR> --instance <ID> --offset-ms <N>
  sysemble-guest target connect --socket <PATH>

A peer target is reached with `--via <SOCKET>` instead of `--instance <ID>`
(exec, put, get, sha256 only); its SSH client's ProxyCommand is `target
connect`, which carries standard input and output to the socket file and
prints nothing of its own.

Every other subcommand prints exactly one JSON object on success or failure.
See docs/design/0008-target-driver.md section 4 for the fields and exit codes.",
        version = env!("CARGO_PKG_VERSION")
    )
}
