//! One shared directory: a virtiofsd without root, and what QEMU needs to
//! offer it to the guest (design 0037 §5).

use std::ffi::OsString;
use std::os::fd::RawFd;
use std::path::Path;
use std::time::Duration;

use crate::error::HelperError;
use crate::sys::Programs;

pub const REPO_TAG: &str = "sysemble-repo";
pub const CONTROL_TAG: &str = "sysemble-control";

#[derive(Debug)]
pub struct Share {}

impl Share {
    /// Files made by any user of the guest belong to the user who runs the
    /// helper. `read_only` is enforced here, on the host's side.
    pub fn start(
        _tag: &'static str,
        _directory: &Path,
        _read_only: bool,
        _programs: &Programs,
        _log: &Path,
    ) -> Result<Self, HelperError> {
        Err(HelperError::environment(
            "shared directories are not written yet",
        ))
    }

    pub fn qemu_arguments(&self) -> Vec<OsString> {
        Vec::new()
    }

    pub fn inherited(&self) -> Vec<RawFd> {
        Vec::new()
    }

    /// Why the share no longer works, if it does not. Never blocks.
    pub fn failure(&mut self) -> Option<String> {
        None
    }

    pub fn end(&mut self, _grace: Duration) {}
}
