//! Checkpoint metadata and disk cloning.

#[cfg(target_os = "macos")]
use std::ffi::CString;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sysemble_api::BaseImageRef;

pub const GUEST_TOOL: &str = "/run/sysemble-tools/sysemble-guest";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointMs {
    pub freeze: u64,
    pub pause: u64,
    pub clone: u64,
    pub thaw: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointMeta {
    pub id: String,
    pub label: Option<String>,
    pub parent: Option<String>,
    pub created_at: String,
    pub base: BaseImageRef,
    pub clean: bool,
    pub ms: CheckpointMs,
}

/// Clone `src` to `dst`. macOS uses `clonefile(2)` and falls back to a copy;
/// other hosts copy. `dst` must not exist.
pub fn clone_disk(src: &Path, dst: &Path) -> io::Result<()> {
    if !src.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("disk {} does not exist", src.display()),
        ));
    }
    if dst.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("destination {} already exists", dst.display()),
        ));
    }
    #[cfg(target_os = "macos")]
    {
        if let (Ok(source), Ok(destination)) = (
            CString::new(src.as_os_str().as_encoded_bytes()),
            CString::new(dst.as_os_str().as_encoded_bytes()),
        ) {
            // SAFETY: both paths are valid NUL-terminated C strings.
            let result = unsafe { clonefile(source.as_ptr(), destination.as_ptr(), 0) };
            if result == 0 {
                return Ok(());
            }
            // clonefile is unavailable on some filesystems; fall back.
        }
    }
    fs::copy(src, dst)?;
    Ok(())
}

#[cfg(target_os = "macos")]
extern "C" {
    fn clonefile(
        src: *const std::os::raw::c_char,
        dst: *const std::os::raw::c_char,
        flags: i32,
    ) -> i32;
}

/// Numeric checkpoint id ordering (`c10` after `c9`).
pub fn checkpoint_number(id: &str) -> Option<u64> {
    id.strip_prefix('c')?.parse().ok()
}
