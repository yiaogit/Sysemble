//! Exit codes shared by both subcommands.
//!
//! These values are part of the tool's interface: the runtime reads them, and
//! `freeze --help` / `diff --help` document them. Do not renumber.

/// The operation completed normally.
pub const OK: u8 = 0;
/// An unexpected I/O error (for example stdout closed while frozen).
pub const IO_ERROR: u8 = 1;
/// Invalid command line or invalid input path.
pub const USAGE: u8 = 2;
/// The operation needs a feature this build does not have (Linux-only paths).
pub const UNSUPPORTED: u8 = 3;
/// `freeze`: the filesystem could not be frozen.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const FREEZE_FAILED: u8 = 4;
/// `freeze`: the filesystem could not be thawed again.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const THAW_FAILED: u8 = 5;
/// `diff`: mounting or comparing the two filesystems failed.
pub const DIFF_FAILED: u8 = 6;

/// Conventional shell exit code for "terminated by signal N".
pub fn interrupted(signal: i32) -> u8 {
    (128 + signal) as u8
}
