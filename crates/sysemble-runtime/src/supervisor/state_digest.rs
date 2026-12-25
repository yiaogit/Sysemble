//! The digest of a disk that is judged (design 0034 §10): SHA-256 of the
//! whole disk, holes counted as zeros, the digest `checkpoint.export` gives
//! it too.
//!
//! Every byte counts, those of a hole included, so a large disk takes a
//! while however little is in it. It is therefore worked out beside the
//! verdict and not before it, and remembered for as long as the runtime
//! runs: a checkpoint's disk is not written again, and a probe judges the
//! same one twice.

use std::collections::VecDeque;
use std::fs::{File, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Mutex;

use sysemble_api::{ApiError, ErrorCode};

use crate::archive::{self, ArchiveError};

/// How many digests are remembered.
const KEPT: usize = 64;

/// What tells one content of a file from another without reading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Seen {
    device: u64,
    inode: u64,
    size: u64,
    written: (i64, i64),
}

impl Seen {
    fn of(metadata: &Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            written: (metadata.mtime(), metadata.mtime_nsec()),
        }
    }

    pub(super) fn is_still(&self, path: &Path) -> bool {
        path.metadata()
            .is_ok_and(|metadata| Self::of(&metadata) == *self)
    }
}

struct Known {
    seen: Seen,
    /// When the file was last touched in any way, by which one whose other
    /// times were set back is told apart.
    touched: (i64, i64),
    sha256: String,
}

#[derive(Default)]
pub(super) struct DiskDigests {
    known: Mutex<VecDeque<Known>>,
}

impl DiskDigests {
    /// The digest of the disk `path`, and what the file was then. `None`
    /// when `keep_going` said no.
    pub(super) fn of(
        &self,
        path: &Path,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<Option<(String, Seen)>, ApiError> {
        let failed = |error: &dyn std::fmt::Display| {
            ApiError::internal(format!(
                "the digest of the disk that is judged cannot be worked out: {error}"
            ))
        };
        let file = File::open(path).map_err(|error| failed(&error))?;
        let metadata = file.metadata().map_err(|error| failed(&error))?;
        let seen = Seen::of(&metadata);
        let touched = (metadata.ctime(), metadata.ctime_nsec());
        let known = || {
            self.known
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        let found = known()
            .iter()
            .find(|one| one.seen == seen && one.touched == touched)
            .map(|one| one.sha256.clone());
        if let Some(sha256) = found {
            return Ok(Some((sha256, seen)));
        }
        let sha256 = match archive::digest_of("disk.img", file, keep_going) {
            Ok(sha256) => sha256,
            Err(ArchiveError::Stopped) => return Ok(None),
            Err(error) => return Err(failed(&error)),
        };
        if !seen.is_still(path) {
            return Err(changed());
        }
        let mut known = known();
        known.push_front(Known {
            seen,
            touched,
            sha256: sha256.clone(),
        });
        known.truncate(KEPT);
        Ok(Some((sha256, seen)))
    }
}

/// What is said when the disk is not what it was: which content a machine
/// was made from is then not known.
pub(super) fn changed() -> ApiError {
    ApiError::new(
        ErrorCode::SysembleIntegrity,
        "the disk that was judged changed meanwhile, so there is no evidence",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_disk_is_read_once_and_again_when_it_was_written() {
        let path =
            std::env::temp_dir().join(format!("sysemble-disk-digest-{}", std::process::id()));
        std::fs::write(&path, "one").unwrap();
        let digests = DiskDigests::default();
        let asked = Cell::new(0);
        let go = || {
            asked.set(asked.get() + 1);
            true
        };
        let (first, seen) = digests.of(&path, &go).unwrap().unwrap();
        assert_eq!(first, crate::oplog::sha256_hex(b"one"));
        let once = asked.get();
        assert!(once > 0 && seen.is_still(&path));
        assert_eq!(digests.of(&path, &go).unwrap().unwrap().0, first);
        assert_eq!(asked.get(), once, "read again");
        std::fs::write(&path, "other").unwrap();
        assert!(!seen.is_still(&path));
        let (second, _) = digests.of(&path, &go).unwrap().unwrap();
        assert_eq!(second, crate::oplog::sha256_hex(b"other"));
        std::fs::write(&path, "a third").unwrap();
        assert!(digests.of(&path, &|| false).unwrap().is_none());
        std::fs::remove_file(&path).unwrap();
        assert!(digests.of(&path, &go).is_err());
    }
}
