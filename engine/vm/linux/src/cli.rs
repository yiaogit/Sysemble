//! Arguments to [`Command`]. Unknown options, missing values, values out of
//! form and options that exclude each other all exit 2 here, before anything is
//! touched. The grammar and the wording are the macOS helper's (`CLI.swift`).

use std::ffi::OsString;

use crate::error::HelperError;
use crate::options::Command;

pub const USAGE: &str = "sysemble-vm - Linux VM helper for Sysemble (QEMU and KVM)\n";

pub fn parse(_arguments: &[OsString]) -> Result<Command, HelperError> {
    Err(HelperError::usage("the command line is not written yet"))
}
