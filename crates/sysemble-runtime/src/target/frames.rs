//! The frames of a target that the host keeps (design 0009 §2).
//!
//! One directory, one file a frame: `<sequence>-<start of digest>.png`. The
//! sequence counts from 1 within one start of the target; only the most
//! recent frames are kept. The directory lies under the host's own data
//! directory — nothing inside a workspace can write to it.

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use crate::supervisor::write_bytes_atomic;

/// How many frames are kept while testing by hand.
pub const KEEP_DEFAULT: usize = 50;

/// How much of a frame's digest is in its file name.
const DIGEST_IN_NAME: usize = 12;

/// A frame on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFrame {
    /// Its number within this start of the target, from 1.
    pub sequence: u64,
    /// The first twelve characters of its SHA-256.
    pub digest_start: String,
    pub path: PathBuf,
}

/// The directory of frames of one target.
#[derive(Debug, Clone)]
pub struct FrameStore {
    dir: PathBuf,
    keep: usize,
}

fn parse_name(name: &str) -> Option<(u64, String)> {
    let (sequence, digest) = name.strip_suffix(".png")?.split_once('-')?;
    let well_formed = sequence.len() >= 6
        && sequence.bytes().all(|b| b.is_ascii_digit())
        && digest.len() == DIGEST_IN_NAME
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !well_formed {
        return None;
    }
    Some((sequence.parse().ok()?, digest.to_string()))
}

impl FrameStore {
    /// The frames under `dir`, of which the most recent `keep` (at least
    /// one) are kept.
    pub fn new(dir: &Path, keep: usize) -> Self {
        FrameStore {
            dir: dir.to_path_buf(),
            keep: keep.max(1),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The frames that are there, oldest first. Files that are not frames
    /// are passed over.
    pub fn list(&self) -> Vec<StoredFrame> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut frames: Vec<StoredFrame> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name();
                let (sequence, digest_start) = parse_name(name.to_str()?)?;
                Some(StoredFrame {
                    sequence,
                    digest_start,
                    path: entry.path(),
                })
            })
            .collect();
        frames.sort_by_key(|frame| frame.sequence);
        frames
    }

    /// The most recent frame.
    pub fn latest(&self) -> Option<StoredFrame> {
        self.list().pop()
    }

    /// Keep a frame: it gets the next number, and the oldest frames beyond
    /// what is kept are removed. `digest` is the frame's SHA-256 in lower
    /// case hexadecimal; anything else is refused, since part of it becomes
    /// a file name.
    pub fn add(&self, digest: &str, png: &[u8]) -> io::Result<StoredFrame> {
        let is_digest = digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !is_digest {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a frame's digest must be 64 lower-case hexadecimal characters",
            ));
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let existing = self.list();
        let sequence = existing.last().map_or(1, |frame| frame.sequence + 1);
        let digest_start = digest[..DIGEST_IN_NAME].to_string();
        let path = self.dir.join(format!("{sequence:06}-{digest_start}.png"));
        write_bytes_atomic(&path, png)?;
        // One more than before is there now.
        let excess = (existing.len() + 1).saturating_sub(self.keep);
        for old in existing.iter().take(excess) {
            let _ = fs::remove_file(&old.path);
        }
        Ok(StoredFrame {
            sequence,
            digest_start,
            path,
        })
    }

    /// Remove every frame; the next one is number 1 again. For when the
    /// target is started anew.
    pub fn clear(&self) -> io::Result<()> {
        match fs::remove_dir_all(&self.dir) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sysemble-frames-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn digest(n: u64) -> String {
        format!("{n:064x}")
    }

    #[test]
    fn frames_are_numbered_from_one_and_named_by_number_and_digest() {
        let root = scratch("numbering");
        let store = FrameStore::new(&root.join("frames"), 50);
        assert!(store.list().is_empty());
        assert_eq!(store.latest(), None);
        let first = store
            .add(&format!("abcdef012345{}", "9".repeat(52)), b"one")
            .expect("add");
        assert_eq!(first.sequence, 1);
        assert_eq!(
            first.path.file_name().unwrap().to_str().unwrap(),
            "000001-abcdef012345.png"
        );
        assert_eq!(fs::read(&first.path).unwrap(), b"one");
        let second = store.add(&digest(2), b"two").expect("add");
        assert_eq!(second.sequence, 2);
        assert_eq!(store.latest(), Some(second.clone()));
        assert_eq!(store.list(), vec![first.clone(), second]);
        // Kept for the owner only, like everything else of a target.
        assert_eq!(
            fs::metadata(&first.path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(store.dir()).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_most_recent_are_kept_and_numbers_are_never_reused() {
        let root = scratch("keep");
        let store = FrameStore::new(&root.join("frames"), 3);
        for n in 1..=7 {
            let stored = store.add(&digest(n), &[n as u8]).expect("add");
            assert_eq!(stored.sequence, n);
            assert!(store.list().len() <= 3);
        }
        let kept: Vec<u64> = store.list().iter().map(|frame| frame.sequence).collect();
        assert_eq!(kept, [5, 6, 7]);
        assert_eq!(fs::read(&store.list()[0].path).unwrap(), [5]);
        // No temporary files are left behind.
        assert_eq!(fs::read_dir(store.dir()).unwrap().count(), 3);
        // Keeping "none" keeps the latest one.
        let single = FrameStore::new(&root.join("frames"), 0);
        single.add(&digest(8), b"x").expect("add");
        let kept: Vec<u64> = single.list().iter().map(|frame| frame.sequence).collect();
        assert_eq!(kept, [8]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn after_clearing_the_next_frame_is_number_one_again() {
        let root = scratch("clear");
        let store = FrameStore::new(&root.join("frames"), 50);
        // Clearing what is not there is fine.
        store.clear().expect("clear nothing");
        store.add(&digest(1), b"a").expect("add");
        store.add(&digest(2), b"b").expect("add");
        store.clear().expect("clear");
        assert!(store.list().is_empty());
        assert_eq!(store.add(&digest(3), b"c").expect("add").sequence, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn files_that_are_not_frames_are_passed_over() {
        let root = scratch("strangers");
        let store = FrameStore::new(&root.join("frames"), 2);
        store.add(&digest(1), b"a").expect("add");
        for name in [
            "notes.txt",
            "7-abcdef012345.png",
            "000009-ABCDEF012345.png",
            "000009-abcdef01234.png",
            "000009-abcdef0123456.png",
            "000009abcdef012345.png",
            "00000x-abcdef012345.png",
            "000009-abcdef012345.jpg",
            ".000009-abcdef012345.png.tmp-1-1",
        ] {
            fs::write(store.dir().join(name), b"?").unwrap();
        }
        assert_eq!(store.list().len(), 1);
        // The next number follows the last real frame, and pruning removes
        // frames only.
        assert_eq!(store.add(&digest(2), b"b").expect("add").sequence, 2);
        assert_eq!(store.add(&digest(3), b"c").expect("add").sequence, 3);
        let kept: Vec<u64> = store.list().iter().map(|frame| frame.sequence).collect();
        assert_eq!(kept, [2, 3]);
        assert!(store.dir().join("notes.txt").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_digest_that_is_not_one_never_becomes_a_file_name() {
        let root = scratch("digest");
        let store = FrameStore::new(&root.join("frames"), 50);
        for bad in [
            String::new(),
            "abc".to_string(),
            "A".repeat(64),
            "g".repeat(64),
            format!("../../../../x{}", "0".repeat(51)),
            format!("{}/", "0".repeat(63)),
            "0".repeat(65),
        ] {
            let error = store.add(&bad, b"x").expect_err("refused");
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{bad}");
        }
        assert!(!store.dir().exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_long_run_gets_longer_numbers_and_stays_in_order() {
        let root = scratch("long");
        let store = FrameStore::new(&root.join("frames"), 2);
        fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.dir().join("999999-000000000000.png"), b"old").unwrap();
        let next = store.add(&digest(1), b"new").expect("add");
        assert_eq!(next.sequence, 1_000_000);
        assert_eq!(
            next.path.file_name().unwrap().to_str().unwrap(),
            "1000000-000000000000.png"
        );
        let after = store.add(&digest(2), b"newer").expect("add");
        assert_eq!(after.sequence, 1_000_001);
        let kept: Vec<u64> = store.list().iter().map(|frame| frame.sequence).collect();
        assert_eq!(kept, [1_000_000, 1_000_001]);
        let _ = fs::remove_dir_all(&root);
    }
}
