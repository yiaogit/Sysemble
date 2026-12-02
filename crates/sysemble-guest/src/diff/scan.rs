//! Read-only tree walk.
//!
//! The walk never follows symbolic links, never opens a non-regular file and
//! never writes; a symlink loop is therefore just a symlink. Iteration is
//! iterative (an explicit stack), so very deep trees cannot overflow the stack.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Instant;

use crate::diff::exclude::Exclusions;
use crate::diff::model::{Entry, HardlinkGroups, Kind};
use crate::diff::xattr;
use crate::util::escape_bytes;

#[derive(Debug)]
pub enum ScanError {
    Interrupted(i32),
    Panicked,
}

pub struct ScanResult {
    pub entries: Vec<Entry>,
    pub skipped: Vec<String>,
    pub excluded: usize,
    pub elapsed_ms: f64,
    pub hardlinks: HardlinkGroups,
}

pub fn scan(
    root: &Path,
    exclusions: &Exclusions,
    cancel: &AtomicI32,
) -> Result<ScanResult, ScanError> {
    let started = Instant::now();
    let mut entries: Vec<Entry> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut excluded = 0usize;

    // (path relative to root, filesystem path). The relative path always
    // starts with `/` (or is empty for the root itself).
    let mut stack: Vec<(Vec<u8>, PathBuf)> = vec![(Vec::new(), root.to_path_buf())];
    let mut visited = 0usize;

    while let Some((relative, directory)) = stack.pop() {
        if let Some(signal) = check_cancel(cancel) {
            return Err(ScanError::Interrupted(signal));
        }
        let reader = match fs::read_dir(&directory) {
            Ok(reader) => reader,
            Err(err) => {
                skipped.push(format!(
                    "cannot read directory {}: {err}",
                    display_path(&relative)
                ));
                continue;
            }
        };
        let mut names: Vec<OsString> = Vec::new();
        for item in reader {
            match item {
                Ok(item) => names.push(item.file_name()),
                Err(err) => skipped.push(format!(
                    "cannot read an entry of {}: {err}",
                    display_path(&relative)
                )),
            }
        }
        names.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));

        for name in names {
            visited += 1;
            if visited.is_multiple_of(1024) {
                if let Some(signal) = check_cancel(cancel) {
                    return Err(ScanError::Interrupted(signal));
                }
            }
            let mut child = Vec::with_capacity(relative.len() + 1 + name.as_bytes().len());
            child.extend_from_slice(&relative);
            child.push(b'/');
            child.extend_from_slice(name.as_bytes());

            if exclusions.is_excluded(&child) {
                excluded += 1;
                continue;
            }

            let full = directory.join(&name);
            let metadata = match fs::symlink_metadata(&full) {
                Ok(metadata) => metadata,
                Err(err) => {
                    skipped.push(format!("cannot stat {}: {err}", display_path(&child)));
                    continue;
                }
            };
            let kind = kind_of(&metadata);
            let symlink_target = if kind == Kind::Symlink {
                fs::read_link(&full)
                    .ok()
                    .map(|target| target.as_os_str().as_bytes().to_vec())
            } else {
                None
            };
            let xattrs = if matches!(kind, Kind::File | Kind::Dir) {
                xattr::list_xattrs(&full)
            } else {
                BTreeMap::new()
            };
            let size = if kind == Kind::Dir {
                0
            } else {
                metadata.size()
            };

            entries.push(Entry {
                path: child.clone(),
                kind,
                mode: metadata.mode(),
                uid: metadata.uid(),
                gid: metadata.gid(),
                size,
                mtime: metadata.mtime(),
                mtime_ns: metadata.mtime_nsec(),
                ctime: metadata.ctime(),
                ctime_ns: metadata.ctime_nsec(),
                nlink: metadata.nlink(),
                ino: metadata.ino(),
                dev: metadata.dev(),
                rdev: metadata.rdev(),
                symlink_target,
                xattrs,
            });

            if kind == Kind::Dir {
                stack.push((child, full));
            }
        }
    }

    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let hardlinks = HardlinkGroups::build(&entries);
    Ok(ScanResult {
        entries,
        skipped,
        excluded,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        hardlinks,
    })
}

pub fn check_cancel(cancel: &AtomicI32) -> Option<i32> {
    let signal = cancel.load(Ordering::Relaxed);
    if signal == 0 {
        None
    } else {
        Some(signal)
    }
}

fn display_path(path: &[u8]) -> String {
    if path.is_empty() {
        "/".to_string()
    } else {
        escape_bytes(path)
    }
}

fn kind_of(metadata: &fs::Metadata) -> Kind {
    let file_type = metadata.file_type();
    if file_type.is_file() {
        Kind::File
    } else if file_type.is_dir() {
        Kind::Dir
    } else if file_type.is_symlink() {
        Kind::Symlink
    } else {
        match metadata.mode() & 0o170000 {
            0o020000 => Kind::CharDevice,
            0o060000 => Kind::BlockDevice,
            0o010000 => Kind::Fifo,
            0o140000 => Kind::Socket,
            _ => Kind::Other,
        }
    }
}
