//! Checkpoint metadata and disk cloning.

#[cfg(target_os = "macos")]
use std::ffi::CString;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sysemble_api::{BaseImageRef, CheckpointKind, RepoPoint};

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
    /// Why the checkpoint exists (design 0006 §3). Checkpoints written
    /// before M2 have no `kind` and are read as `manual`.
    #[serde(default)]
    pub kind: CheckpointKind,
    /// The stage name; only milestones have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The repository state when the checkpoint was made. Either field may
    /// be unknown.
    #[serde(default)]
    pub repo: RepoPoint,
    /// The number of the last record in the operation log when the
    /// checkpoint was made. For `env.checkpoint`, its own record is the
    /// first `env.checkpoint` record for this workspace after it; an
    /// automatic one is taken inside a verdict's job, after the `verify.run`
    /// it is for was recorded. Absent when the log could not be asked
    /// (automatic checkpoints before M4 never asked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oplog_seq: Option<u64>,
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
