//! `sysemble-vm` for Linux: starts one virtual machine on QEMU and KVM and
//! keeps the contract of the macOS helper (`engine/vm/macos/README.md`): the
//! same arguments, the same JSON lines on stdin and stdout, the same
//! `state.json`, the same exit codes. Design: `docs/design/0037-linux-host.md`.
//!
//! Who does what:
//!
//! | module | task |
//! |---|---|
//! | `cli` | arguments to [`options::Command`]; every usage error exits 2 before anything is touched |
//! | `serve` | the life of one machine: validate, prepare, launch, wait, serve, tear down |
//! | `control`, `state` | the stdin/stdout JSON lines; `state.json` |
//! | `probe`, `kvm` | what this host can do |
//! | `machine` | the interface between `serve` and whatever runs the guest |
//! | `qemu`, `qmp` | the QEMU process and its monitor |
//! | `share`, `disk` | virtiofsd; the machine's disk |
//! | `net`, `connect` | the two user-mode networks, the SSH socket; the `connect` subcommand |
//! | `target` | `serve --mode target`: a machine under test, with a screen, a keyboard and a pointer |
//! | `options`, `error`, `sys` | shared types, errors, processes and small system calls |

mod cli;
mod connect;
mod control;
mod disk;
mod error;
mod kvm;
mod machine;
mod net;
mod options;
mod probe;
mod qemu;
mod qmp;
mod screen;
mod serve;
mod share;
mod state;
mod sys;
mod target;
mod window;

use error::HelperError;
use options::Command;

fn main() {
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let code = match run(&arguments) {
        Ok(code) => code,
        Err(error) => {
            sys::write_stderr(&format!("sysemble-vm: error: {error}"));
            error.code
        }
    };
    std::process::exit(code);
}

fn run(arguments: &[std::ffi::OsString]) -> Result<i32, HelperError> {
    match cli::parse(arguments)? {
        Command::Help => {
            // Not `print!`, which panics when the reader has gone (`--help | head`).
            sys::write_ignoring_errors(libc::STDOUT_FILENO, cli::USAGE.as_bytes());
            Ok(0)
        }
        Command::Probe { json, image_dir } => probe::run(json, image_dir.as_deref()),
        Command::Connect { socket } => connect::run(&socket),
        Command::Serve(options) => {
            let programs = sys::Programs::find();
            Ok(serve::run(&options, &qemu::QemuLauncher::new(programs)))
        }
        Command::Target(options) => Ok(target::run(&options, &sys::Programs::find())),
        Command::Unavailable { what } => Err(HelperError::environment(format!(
            "{what} is not available on Linux"
        ))),
    }
}
