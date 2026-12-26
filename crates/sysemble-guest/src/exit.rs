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
/// `disk read`: there is no report; the answer says why.
#[cfg(target_os = "linux")]
pub const DISK_NOT_READ: u8 = 7;

// `target` codes from the target-driver design (0008 section 4.1).
/// Unexpected target-driver failure.
#[cfg(target_os = "linux")]
pub const TARGET_INTERNAL: u8 = 1;
/// Invalid target-driver argument.
#[cfg(target_os = "linux")]
pub const TARGET_USAGE: u8 = 2;
/// Invalid launch specification or request content.
#[cfg(target_os = "linux")]
pub const TARGET_INVALID: u8 = 20;
/// The target or a launch-referenced file does not exist.
#[cfg(target_os = "linux")]
pub const TARGET_NOT_FOUND: u8 = 21;
/// The target is stopped but the command needs it running.
#[cfg(target_os = "linux")]
pub const TARGET_NOT_RUNNING: u8 = 22;
/// The target is running but the command needs it stopped or absent.
#[cfg(target_os = "linux")]
pub const TARGET_RUNNING: u8 = 23;
/// The emulator is running but cannot provide the requested data now.
#[cfg(target_os = "linux")]
pub const TARGET_NOT_READY: u8 = 24;
/// This architecture cannot do the operation.
#[cfg(target_os = "linux")]
pub const TARGET_UNSUPPORTED: u8 = 25;
/// A lock could not be acquired.
#[cfg(target_os = "linux")]
pub const TARGET_BUSY: u8 = 26;
/// The operation's own deadline expired.
#[cfg(target_os = "linux")]
pub const TARGET_TIMEOUT: u8 = 27;
/// The emulator did not start or answer in time.
#[cfg(target_os = "linux")]
pub const TARGET_START_FAILED: u8 = 28;
/// The target could not be reached or logged into.
#[cfg(target_os = "linux")]
pub const TARGET_UNREACHABLE: u8 = 29;
/// The target-side operation (`cat`) failed while the connection was healthy.
#[cfg(target_os = "linux")]
pub const TARGET_REFUSED: u8 = 30;
/// The state directory's filesystem has too little free space.
#[cfg(target_os = "linux")]
pub const TARGET_NO_SPACE: u8 = 31;
/// A save point or a current disk does not match what was recorded.
#[cfg(target_os = "linux")]
pub const TARGET_MISMATCH: u8 = 32;

/// Conventional shell exit code for "terminated by signal N".
pub fn interrupted(signal: i32) -> u8 {
    (128 + signal) as u8
}
