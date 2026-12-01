//! Metadata comparison plus conditional content hashing.

use std::collections::BTreeSet;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Instant;

use crate::hash::sha256_file;
use crate::model::{Change, Entry, FileChange, FileStats, Kind};
use crate::scan::ScanResult;

pub struct DiffOptions {
    pub hash_all: bool,
}

pub fn compare(
    before: &ScanResult,
    after: &ScanResult,
    before_root: &Path,
    after_root: &Path,
    opts: &DiffOptions,
) -> (Vec<FileChange>, FileStats) {
    let start = Instant::now();
    let mut out = Vec::new();
    let mut stats = FileStats {
        added: 0,
        removed: 0,
        modified_content: 0,
        modified_metadata: 0,
        type_changed: 0,
        unchanged: 0,
        total_before: before.entries.len(),
        total_after: after.entries.len(),
        digests_computed: 0,
        digest_bytes: 0,
        digest_ms: 0.0,
        compare_ms: 0.0,
    };
    let b = &before.entries;
    let a = &after.entries;
    let (mut i, mut j) = (0usize, 0usize);
    while i < b.len() || j < a.len() {
        let ord = match (b.get(i), a.get(j)) {
            (Some(x), Some(y)) => x.path.cmp(&y.path),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => break,
        };
        match ord {
            std::cmp::Ordering::Less => {
                let old = &b[i];
                if old.kind != Kind::Dir {
                    if old.kind == Kind::File {
                        stats.removed += 1;
                    } else {
                        stats.removed += 1;
                    }
                    out.push(FileChange {
                        path: old.path.clone(),
                        change: Change::Removed,
                        reasons: vec!["removed"],
                        old: Some(old.clone()),
                        new: None,
                        digest_old: None,
                        digest_new: None,
                        trigger: None,
                        content_changed: false,
                        hardlink_siblings: before.hardlinks.siblings(old),
                        diff: None,
                    });
                }
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                let new = &a[j];
                if new.kind != Kind::Dir {
                    stats.added += 1;
                    out.push(FileChange {
                        path: new.path.clone(),
                        change: Change::Added,
                        reasons: vec!["added"],
                        old: None,
                        new: Some(new.clone()),
                        digest_old: None,
                        digest_new: None,
                        trigger: None,
                        content_changed: false,
                        hardlink_siblings: after.hardlinks.siblings(new),
                        diff: None,
                    });
                }
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                let old = &b[i];
                let new = &a[j];
                match compare_one(
                    old,
                    new,
                    before_root,
                    after_root,
                    opts,
                    &mut stats,
                    &before.hardlinks,
                    &after.hardlinks,
                ) {
                    Some(fc) => {
                        if fc.reasons.iter().any(|r| *r == "type") {
                            stats.type_changed += 1;
                        }
                        if fc.content_changed {
                            stats.modified_content += 1;
                        } else if !fc.reasons.is_empty() {
                            stats.modified_metadata += 1;
                        }
                        out.push(fc);
                    }
                    None => stats.unchanged += 1,
                }
                i += 1;
                j += 1;
            }
        }
    }
    stats.compare_ms = (start.elapsed().as_secs_f64() * 1000.0 - stats.digest_ms).max(0.0);
    (out, stats)
}

fn perms(mode: u32) -> u32 {
    mode & 0o7777
}

fn mtime_key(e: &Entry) -> (i64, i64) {
    (e.mtime, e.mtime_ns)
}

fn xattr_changes(old: &BTreeSet<Vec<u8>>, new: &BTreeSet<Vec<u8>>) -> Vec<Vec<u8>> {
    old.symmetric_difference(new).cloned().collect()
}

#[allow(clippy::too_many_arguments)]
fn compare_one(
    old: &Entry,
    new: &Entry,
    before_root: &Path,
    after_root: &Path,
    opts: &DiffOptions,
    stats: &mut FileStats,
    before_links: &crate::model::HardlinkGroups,
    after_links: &crate::model::HardlinkGroups,
) -> Option<FileChange> {
    let mut reasons: Vec<&'static str> = Vec::new();
    let mut digests: (Option<[u8; 32]>, Option<[u8; 32]>) = (None, None);
    let mut trigger: Option<&'static str> = None;
    let mut content_changed = false;

    if old.kind != new.kind {
        reasons.push("type");
    } else if old.kind == Kind::Dir {
        if perms(old.mode) != perms(new.mode) {
            reasons.push("mode");
        }
        if old.uid != new.uid {
            reasons.push("uid");
        }
        if old.gid != new.gid {
            reasons.push("gid");
        }
    } else if old.kind == Kind::Symlink {
        if old.target != new.target {
            reasons.push("symlink_target");
        }
        if old.uid != new.uid {
            reasons.push("uid");
        }
        if old.gid != new.gid {
            reasons.push("gid");
        }
    } else if old.kind.is_special() {
        if old.rdev != new.rdev {
            reasons.push("rdev");
        }
        if perms(old.mode) != perms(new.mode) {
            reasons.push("mode");
        }
        if old.uid != new.uid {
            reasons.push("uid");
        }
        if old.gid != new.gid {
            reasons.push("gid");
        }
    } else {
        // regular file
        if perms(old.mode) != perms(new.mode) {
            reasons.push("mode");
        }
        if old.uid != new.uid {
            reasons.push("uid");
        }
        if old.gid != new.gid {
            reasons.push("gid");
        }
        let old_x = old.xattrs.keys().cloned().collect::<BTreeSet<_>>();
        let new_x = new.xattrs.keys().cloned().collect::<BTreeSet<_>>();
        let mut changed_names: Vec<Vec<u8>> = Vec::new();
        for name in xattr_changes(&old_x, &new_x) {
            changed_names.push(name);
        }
        for (name, val) in &old.xattrs {
            match new.xattrs.get(name) {
                Some(nv) if nv != val => changed_names.push(name.clone()),
                None => {}
                _ => {}
            }
        }
        changed_names.sort();
        changed_names.dedup();
        if !changed_names.is_empty() {
            reasons.push("xattr");
            if changed_names
                .iter()
                .any(|n| n == b"security.capability")
            {
                reasons.push("capability");
            }
        }

        let size_diff = old.size != new.size;
        let mtime_diff = mtime_key(old) != mtime_key(new);
        let ctime_diff = (old.ctime, old.ctime_ns) != (new.ctime, new.ctime_ns);
        if opts.hash_all {
            trigger = Some("hash_all");
        } else if size_diff {
            trigger = Some("size");
        } else if mtime_diff {
            trigger = Some("mtime");
        } else if ctime_diff {
            trigger = Some("ctime");
        }
        if size_diff {
            reasons.push("size");
        }
        if mtime_diff {
            reasons.push("mtime");
        }
        if trigger.is_some() {
            let t0 = Instant::now();
            let old_path = join_root(before_root, &old.path);
            let new_path = join_root(after_root, &new.path);
            let d_old = sha256_file(&old_path).ok();
            let d_new = sha256_file(&new_path).ok();
            stats.digest_ms += t0.elapsed().as_secs_f64() * 1000.0;
            stats.digests_computed += 2;
            stats.digest_bytes += old.size + new.size;
            content_changed = match (d_old, d_new) {
                (Some(x), Some(y)) => x != y,
                _ => false,
            };
            digests = (d_old, d_new);
            if content_changed {
                reasons.push("content");
            } else if !mtime_diff && ctime_diff && reasons.is_empty() {
                reasons.push("ctime");
            }
        }
    }

    if reasons.is_empty() && !content_changed {
        return None;
    }

    let mut siblings = before_links.siblings(old);
    for s in after_links.siblings(new) {
        if !siblings.contains(&s) {
            siblings.push(s);
        }
    }

    Some(FileChange {
        path: new.path.clone(),
        change: Change::Modified,
        reasons,
        old: Some(old.clone()),
        new: Some(new.clone()),
        digest_old: digests.0,
        digest_new: digests.1,
        trigger,
        content_changed,
        hardlink_siblings: siblings,
        diff: None,
    })
}

pub fn join_root(root: &Path, path: &[u8]) -> std::path::PathBuf {
    if path.len() <= 1 {
        root.to_path_buf()
    } else {
        root.join(std::ffi::OsStr::from_bytes(&path[1..]))
    }
}
