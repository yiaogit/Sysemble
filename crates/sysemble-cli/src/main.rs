//! Sysemble command line interface.
//!
//! The client is a thin front end for the desktop app's runtime (contract K3):
//! the command tree, parser and help come from `sysemble-api`'s method registry.
//! `validate`/`plan`/`stages`/`version` and their help pages remain local
//! (`spec_commands.rs`); every runtime command, including `env up/status/down`,
//! goes through the registry-driven client.

mod args;
mod client;
mod command;
mod config;
mod error;
mod format;
mod help;
mod kept;
mod lang;
mod launcher;
mod local;
mod output;
mod registry_cli;
mod spec_commands;
mod tree;

use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::from(run())
}

fn run() -> u8 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The language comes first: every page, message and request uses it.
    let (args, flag) = match lang::take_flag(&args) {
        Ok(taken) => taken,
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!("run `sysemble --help` for details");
            return 2;
        }
    };
    lang::init(lang::resolve(flag).lang);
    if args.is_empty() {
        // Preserve the pre-M1 "missing command" usage error (exit 2).
        return spec_commands::run(&args);
    }
    if spec_commands::handles(&args) {
        spec_commands::run(&args)
    } else {
        command::run(&args)
    }
}
