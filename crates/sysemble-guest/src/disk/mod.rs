//! `sysemble-guest disk read`: what runs in the disk reader, the machine that
//! looks at the disk of a system from outside (docs/plan/AU-contract.md,
//! design 0038).
//!
//! It has three disks: its own, the one it looks at, and a small one on which
//! its job comes and its answer goes back. It mounts what is on the second
//! for reading only, holds the rules of `sysemble-audit` against it, and
//! examines the rules on a copy in its memory in which each of their defects
//! was planted. **No program of the system that is looked at is ever run.**
//! Whatever happens, there is an answer: a report, or why there is none.

// Elsewhere than on Linux only the tests of the parts that read bytes use
// them, and the tests do not use everything.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::ffi::OsString;

use crate::exit;

#[cfg(any(target_os = "linux", test))]
mod arf;
#[cfg(any(target_os = "linux", test))]
mod content;
#[cfg(target_os = "linux")]
mod device;
#[cfg(any(target_os = "linux", test))]
mod exchange;
#[cfg(target_os = "linux")]
mod find;
#[cfg(any(target_os = "linux", test))]
mod fstab;
#[cfg(any(target_os = "linux", test))]
mod menu;
#[cfg(target_os = "linux")]
mod mount;
#[cfg(target_os = "linux")]
mod read;
#[cfg(target_os = "linux")]
mod scap;
#[cfg(any(target_os = "linux", test))]
mod superblock;
#[cfg(any(target_os = "linux", test))]
mod table;
#[cfg(any(target_os = "linux", test))]
mod xml;

const USAGE: &str = "usage: sysemble-guest disk read --judged <DEVICE> --exchange <DEVICE>";
/// It is no disk to keep.
const COPY: &str =
    "The judged disk has to be a copy: what a journal on it still holds is put in its place.";

/// A line for a person who reads the console.
#[cfg(target_os = "linux")]
fn note(text: &str) {
    println!("sysemble-reader: {text}");
}

pub fn main(args: Vec<OsString>) -> u8 {
    #[cfg(target_os = "linux")]
    {
        // The tool calls itself so; nobody else does.
        if args.first().is_some_and(|first| first == "stand-in") {
            return scap::stand_in(args.into_iter().skip(1).collect());
        }
        match read::Options::parse(args) {
            Ok(options) => read::run(&options),
            Err(message) => {
                eprintln!("error: {message}");
                eprintln!("{USAGE}\n{COPY}");
                exit::USAGE
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = args;
        eprintln!("error: disk commands are only available in a Linux build");
        eprintln!("{USAGE}\n{COPY}");
        exit::UNSUPPORTED
    }
}
