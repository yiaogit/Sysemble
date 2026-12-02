//! Metadata comparison and conditional content hashing.
//!
//! The decision rule (from the S9 experiment): two regular files are compared
//! by contents when their size, mtime (nanosecond granularity) or ctime differs
//! -- or for every file with `--full`. ctime is what catches a content change
//! whose size and mtime were restored: an ordinary process cannot set ctime
//! back, so a hidden rewrite still triggers one SHA-256. Only files that have
//! a metadata difference are read, so the common case costs one walk per tree.
//!
//! ctime is a *trigger*, not a reported attribute: if the contents are equal
//! and nothing else differs, the entry is not reported. Otherwise copying a
//! tree with `cp -a` (which cannot preserve ctime) would report every file.

use std::collections::BTreeSet;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicI32;
use std::time::Instant;

use crate::diff::digest::sha256_file;
use crate::diff::model::{Change, Entry, FileChange, FileStats, HardlinkGroups, Kind};
use crate::diff::scan::{check_cancel, ScanResult};
use crate::util::escape_bytes;

#[derive(Clone, Copy, Debug)]
pub struct CompareOptions {
    pub full: bool,
}

pub struct CompareResult {
    pub changes: Vec<FileChange>,
    pub stats: FileStats,
    pub skipped: Vec<String>,
}

/// Borrowed view of one scan.
struct ScanRef<'a> {
    entries: &'a [Entry],
    hardlinks: &'a HardlinkGroups,
    root: &'a Path,
}

pub fn compare(
    old: &ScanResult,
    new: &ScanResult,
    old_root: &Path,
    new_root: &Path,
    options: CompareOptions,
    cancel: &AtomicI32,
) -> Result<CompareResult, i32> {
    let started = Instant::now();
    let old_ref = ScanRef {
        entries: &old.entries,
        hardlinks: &old.hardlinks,
        root: old_root,
    };
    let new_ref = ScanRef {
        entries: &new.entries,
        hardlinks: &new.hardlinks,
        root: new_root,
    };
    let mut state = State {
        changes: Vec::new(),
        stats: FileStats {
            old_entries: old.entries.len(),
            new_entries: new.entries.len(),
            ..FileStats::default()
        },
        skipped: Vec::new(),
        options,
    };

    let mut i = 0usize;
    let mut j = 0usize;
    while i < old_ref.entries.len() || j < new_ref.entries.len() {
        if let Some(signal) = check_cancel(cancel) {
            return Err(signal);
        }
        let ordering = match (old_ref.entries.get(i), new_ref.entries.get(j)) {
            (Some(a), Some(b)) => a.path.cmp(&b.path),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => break,
        };
        match ordering {
            std::cmp::Ordering::Less => {
                state.record_removed(&old_ref, i);
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                state.record_added(&new_ref, j, cancel)?;
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                state.compare_pair(&old_ref, &new_ref, i, j, cancel)?;
                i += 1;
                j += 1;
            }
        }
    }
    state.stats.compare_ms =
        (started.elapsed().as_secs_f64() * 1000.0 - state.stats.digest_ms).max(0.0);
    Ok(CompareResult {
        changes: state.changes,
        stats: state.stats,
        skipped: state.skipped,
    })
}

struct State {
    changes: Vec<FileChange>,
    stats: FileStats,
    skipped: Vec<String>,
    options: CompareOptions,
}

impl State {
    fn record_removed(&mut self, old: &ScanRef<'_>, index: usize) {
        let entry = &old.entries[index];
        if entry.kind == Kind::Dir {
            return;
        }
        let digest = if self.options.full && entry.kind == Kind::File {
            self.hash_side(old.root, entry)
        } else {
            None
        };
        self.stats.removed += 1;
        self.changes.push(FileChange {
            path: entry.path.clone(),
            change: Change::Removed,
            reasons: vec!["removed"],
            old: Some(entry.clone()),
            new: None,
            digest_old: digest,
            digest_new: None,
            trigger: None,
            content_changed: false,
            hardlink_siblings: old.hardlinks.siblings(entry),
            diff: None,
        });
    }

    fn record_added(
        &mut self,
        new: &ScanRef<'_>,
        index: usize,
        cancel: &AtomicI32,
    ) -> Result<(), i32> {
        let entry = &new.entries[index];
        if entry.kind == Kind::Dir {
            return Ok(());
        }
        let digest = if self.options.full && entry.kind == Kind::File {
            if let Some(signal) = check_cancel(cancel) {
                return Err(signal);
            }
            self.hash_side(new.root, entry)
        } else {
            None
        };
        self.stats.added += 1;
        self.changes.push(FileChange {
            path: entry.path.clone(),
            change: Change::Added,
            reasons: vec!["added"],
            old: None,
            new: Some(entry.clone()),
            digest_old: None,
            digest_new: digest,
            trigger: None,
            content_changed: false,
            hardlink_siblings: new.hardlinks.siblings(entry),
            diff: None,
        });
        Ok(())
    }

    fn compare_pair(
        &mut self,
        old: &ScanRef<'_>,
        new: &ScanRef<'_>,
        old_index: usize,
        new_index: usize,
        cancel: &AtomicI32,
    ) -> Result<(), i32> {
        let old_entry = &old.entries[old_index];
        let new_entry = &new.entries[new_index];
        let mut change = Changed::default();

        if old_entry.kind != new_entry.kind {
            change.reasons.push("type");
        } else if old_entry.kind == Kind::Dir {
            compare_mode_and_ownership(old_entry, new_entry, &mut change);
        } else if old_entry.kind == Kind::Symlink {
            if old_entry.symlink_target != new_entry.symlink_target {
                change.reasons.push("symlink_target");
            }
            compare_ownership(old_entry, new_entry, &mut change);
        } else if old_entry.kind.is_special() {
            if old_entry.rdev != new_entry.rdev {
                change.reasons.push("rdev");
            }
            compare_mode_and_ownership(old_entry, new_entry, &mut change);
        } else {
            compare_mode_and_ownership(old_entry, new_entry, &mut change);
            if xattrs_differ(old_entry, new_entry) {
                change.reasons.push("xattr");
            }

            let size_diff = old_entry.size != new_entry.size;
            let mtime_diff =
                (old_entry.mtime, old_entry.mtime_ns) != (new_entry.mtime, new_entry.mtime_ns);
            let ctime_diff =
                (old_entry.ctime, old_entry.ctime_ns) != (new_entry.ctime, new_entry.ctime_ns);
            if size_diff {
                change.reasons.push("size");
            }
            if mtime_diff {
                change.reasons.push("mtime");
            }
            let trigger = if self.options.full {
                Some("full")
            } else if size_diff {
                Some("size")
            } else if mtime_diff {
                Some("mtime")
            } else if ctime_diff {
                Some("ctime")
            } else {
                None
            };
            if let Some(trigger) = trigger {
                if let Some(signal) = check_cancel(cancel) {
                    return Err(signal);
                }
                let digest_started = Instant::now();
                let old_path = join_root(old.root, &old_entry.path);
                let new_path = join_root(new.root, &new_entry.path);
                let digest_old = hash_or_report(&mut self.skipped, &old_path, &old_entry.path);
                let digest_new = hash_or_report(&mut self.skipped, &new_path, &new_entry.path);
                self.stats.digest_ms += digest_started.elapsed().as_secs_f64() * 1000.0;
                self.stats.files_digested += 1;
                self.stats.digests_computed += 2;
                self.stats.digest_bytes += old_entry.size + new_entry.size;
                change.content_changed =
                    matches!((digest_old, digest_new), (Some(a), Some(b)) if a != b);
                change.digest_old = digest_old;
                change.digest_new = digest_new;
                change.trigger = Some(trigger);
                if change.content_changed {
                    change.reasons.push("content");
                }
            }
        }

        let reasons = change.reasons;
        if reasons.is_empty() {
            self.stats.unchanged += 1;
            return Ok(());
        }

        let mut siblings = old.hardlinks.siblings(old_entry);
        for sibling in new.hardlinks.siblings(new_entry) {
            if !siblings.contains(&sibling) {
                siblings.push(sibling);
            }
        }
        if change.content_changed {
            self.stats.modified_content += 1;
        } else {
            self.stats.modified_metadata += 1;
        }
        if reasons.contains(&"type") {
            self.stats.type_changed += 1;
        }
        self.changes.push(FileChange {
            path: new_entry.path.clone(),
            change: Change::Modified,
            reasons,
            old: Some(old_entry.clone()),
            new: Some(new_entry.clone()),
            digest_old: change.digest_old,
            digest_new: change.digest_new,
            trigger: change.trigger,
            content_changed: change.content_changed,
            hardlink_siblings: siblings,
            diff: None,
        });
        Ok(())
    }

    /// Hash one side of an added/removed entry for `--full`.
    fn hash_side(&mut self, root: &Path, entry: &Entry) -> Option<[u8; 32]> {
        let path = join_root(root, &entry.path);
        let started = Instant::now();
        let digest = hash_or_report(&mut self.skipped, &path, &entry.path);
        self.stats.digest_ms += started.elapsed().as_secs_f64() * 1000.0;
        self.stats.files_digested += 1;
        self.stats.digests_computed += 1;
        self.stats.digest_bytes += entry.size;
        digest
    }
}

#[derive(Default)]
struct Changed {
    reasons: Vec<&'static str>,
    digest_old: Option<[u8; 32]>,
    digest_new: Option<[u8; 32]>,
    trigger: Option<&'static str>,
    content_changed: bool,
}

fn compare_mode_and_ownership(old: &Entry, new: &Entry, change: &mut Changed) {
    if (old.mode & 0o7777) != (new.mode & 0o7777) {
        change.reasons.push("mode");
    }
    compare_ownership(old, new, change);
}

fn compare_ownership(old: &Entry, new: &Entry, change: &mut Changed) {
    if old.uid != new.uid {
        change.reasons.push("uid");
    }
    if old.gid != new.gid {
        change.reasons.push("gid");
    }
}

fn xattrs_differ(old: &Entry, new: &Entry) -> bool {
    if old.xattrs.len() != new.xattrs.len() {
        return true;
    }
    let old_names: BTreeSet<&Vec<u8>> = old.xattrs.keys().collect();
    let new_names: BTreeSet<&Vec<u8>> = new.xattrs.keys().collect();
    if old_names != new_names {
        return true;
    }
    old.xattrs.iter().any(|(name, value)| {
        new.xattrs
            .get(name)
            .map(|other| other != value)
            .unwrap_or(true)
    })
}

fn hash_or_report(skipped: &mut Vec<String>, path: &Path, display: &[u8]) -> Option<[u8; 32]> {
    match sha256_file(path) {
        Ok(digest) => Some(digest),
        Err(err) => {
            skipped.push(format!(
                "cannot read contents of {}: {err} (metadata still compared)",
                escape_bytes(display)
            ));
            None
        }
    }
}

pub fn join_root(root: &Path, path: &[u8]) -> PathBuf {
    if path.len() <= 1 {
        root.to_path_buf()
    } else {
        root.join(std::ffi::OsStr::from_bytes(&path[1..]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::model::Kind;

    fn entry(path: &str, kind: Kind, mode: u32, uid: u32, gid: u32) -> Entry {
        Entry {
            path: path.as_bytes().to_vec(),
            kind,
            mode,
            uid,
            gid,
            size: 1,
            mtime: 100,
            mtime_ns: 0,
            ctime: 100,
            ctime_ns: 0,
            nlink: 1,
            ino: 1,
            dev: 1,
            rdev: 0,
            symlink_target: None,
            xattrs: Default::default(),
        }
    }

    /// Unit-level classification of ownership changes: the filesystem half
    /// (a real chown) needs root and lives in the privileged test script.
    #[test]
    fn ownership_and_mode_changes_are_classified() {
        let mut change = Changed::default();
        compare_ownership(
            &entry("/a", Kind::File, 0o100644, 0, 0),
            &entry("/a", Kind::File, 0o100644, 1000, 0),
            &mut change,
        );
        assert_eq!(change.reasons, vec!["uid"]);

        let mut change = Changed::default();
        compare_mode_and_ownership(
            &entry("/d", Kind::Dir, 0o040755, 0, 0),
            &entry("/d", Kind::Dir, 0o040750, 0, 0),
            &mut change,
        );
        assert_eq!(change.reasons, vec!["mode"]);

        let mut change = Changed::default();
        compare_ownership(
            &entry("/d", Kind::Dir, 0o040755, 0, 0),
            &entry("/d", Kind::Dir, 0o040755, 0, 10),
            &mut change,
        );
        assert_eq!(change.reasons, vec!["gid"]);
    }
}
