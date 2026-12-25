//! Checkpoint metadata and disk cloning.

#[cfg(target_os = "macos")]
use std::ffi::CString;
#[cfg(not(target_os = "linux"))]
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sysemble_api::{BaseImageRef, CheckpointKind, RepoPoint};

use crate::target::peer::clone::Placed;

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
/// Linux uses `FICLONE` and falls back to a copy that keeps the holes; other
/// hosts copy. `dst` must not exist. The result says which of the two it came
/// to: a copy takes time and room, and the user should learn of it.
pub fn clone_disk(src: &Path, dst: &Path) -> io::Result<Placed> {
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
                return Ok(Placed::Cloned);
            }
            // clonefile is unavailable on some filesystems; fall back.
        }
    }
    #[cfg(target_os = "linux")]
    {
        crate::reflink::clone_or_copy(src, dst)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(Placed::Copied(fs::copy(src, dst)?))
    }
}

/// On a Linux host, whose file system may well be one that cannot share
/// blocks, a workspace says so in its warnings: once, also when the helper has
/// said it already of the disk it made.
pub(super) fn say_if_copied(warnings: &mut Vec<String>, placed: Placed) {
    const CANNOT_SHARE: &str = "cannot share blocks between files";
    const COPIED: &str = "the file system of the Sysemble home cannot share blocks between files, \
         so the disk was copied: every checkpoint, restore and reset takes the time and the room \
         of a whole copy";
    if cfg!(target_os = "linux")
        && matches!(placed, Placed::Copied(_))
        && !warnings
            .iter()
            .any(|warning| warning.contains(CANNOT_SHARE))
    {
        warnings.push(COPIED.to_string());
    }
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::reflink::tests::{assert_same_disk, can_clone, sparse_disk, Dir};

    #[test]
    fn a_disk_keeps_its_holes_and_it_is_told_whether_it_was_cloned() {
        let dir = Dir::new("checkpoint");
        let disk = dir.0.join("disk.img");
        sparse_disk(&disk);
        let how = clone_disk(&disk, &dir.0.join("c1.img")).unwrap();
        assert_eq!(how == Placed::Cloned, can_clone(&dir.0));
        assert_same_disk(&disk, &dir.0.join("c1.img"));
        clone_disk(&disk, &dir.0.join("c2.img")).unwrap();
        assert_same_disk(&disk, &dir.0.join("c2.img"));
    }

    #[test]
    fn a_copy_is_said_once_and_a_clone_not_at_all() {
        let mut warnings = vec!["another".to_string()];
        say_if_copied(&mut warnings, Placed::Cloned);
        assert_eq!(warnings.len(), 1);
        say_if_copied(&mut warnings, Placed::Copied(1));
        say_if_copied(&mut warnings, Placed::Copied(2));
        assert_eq!(warnings.len(), 2);
        assert!(warnings[1].contains("copied"));

        let helper = "the file system cannot share blocks between files, so the disk was copied";
        let mut warnings = vec![helper.to_string()];
        say_if_copied(&mut warnings, Placed::Copied(1));
        assert_eq!(warnings, [helper]);
    }

    #[test]
    fn a_missing_source_and_a_taken_destination_are_named() {
        let dir = Dir::new("checkpoint-refused");
        let (disk, taken) = (dir.0.join("disk.img"), dir.0.join("taken.img"));
        std::fs::write(&taken, b"kept").unwrap();
        let error = clone_disk(&disk, &dir.0.join("new.img")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(error.to_string().contains("disk.img does not exist"));
        std::fs::write(&disk, b"disk").unwrap();
        let error = clone_disk(&disk, &taken).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(error.to_string().contains("taken.img already exists"));
        assert_eq!(std::fs::read(&taken).unwrap(), b"kept");
    }
}
