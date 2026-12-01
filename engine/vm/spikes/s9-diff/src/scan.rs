//! Read-only tree walk. Never opens non-regular files.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::exclude::Exclusions;
use crate::model::{Entry, HardlinkGroups, Kind};
use crate::util::bytes_display;
use crate::xattr;

pub struct ScanResult {
    pub entries: Vec<Entry>,
    pub warnings: Vec<String>,
    pub excluded_boundaries: usize,
    pub elapsed_ms: f64,
    pub hardlinks: HardlinkGroups,
}

impl ScanResult {
    pub fn files(&self) -> usize {
        self.entries.iter().filter(|e| e.kind == Kind::File).count()
    }
}

pub fn scan_tree(root: &Path, ex: &Exclusions) -> ScanResult {
    let start = Instant::now();
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let mut excluded = 0usize;
    let mut rel = Vec::new();
    walk(root, &mut rel, ex, &mut entries, &mut warnings, &mut excluded);
    entries.sort_by(|a, b| a.path.cmp(&b.path));

    let mut groups: BTreeMap<(u64, u64), Vec<Vec<u8>>> = BTreeMap::new();
    for e in &entries {
        if e.kind == Kind::File && e.nlink > 1 {
            groups
                .entry((e.dev, e.ino))
                .or_default()
                .push(e.path.clone());
        }
    }
    groups.retain(|_, v| v.len() > 1);

    ScanResult {
        entries,
        warnings,
        excluded_boundaries: excluded,
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        hardlinks: HardlinkGroups { groups },
    }
}

fn walk(
    root: &Path,
    rel: &mut Vec<u8>,
    ex: &Exclusions,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<String>,
    excluded: &mut usize,
) {
    let io_path: PathBuf = if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(std::ffi::OsStr::from_bytes(&rel[1..]))
    };
    let rd = match fs::read_dir(&io_path) {
        Ok(rd) => rd,
        Err(e) => {
            warnings.push(format!(
                "read_dir {}: {}",
                bytes_display(rel),
                e
            ));
            return;
        }
    };
    let mut names: Vec<OsString> = Vec::new();
    for item in rd {
        match item {
            Ok(item) => names.push(item.file_name()),
            Err(e) => warnings.push(format!("read_dir entry {}: {}", bytes_display(rel), e)),
        }
    }
    names.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));

    for name in names {
        let mut child = Vec::with_capacity(rel.len() + 1 + name.as_bytes().len());
        child.extend_from_slice(rel);
        child.push(b'/');
        child.extend_from_slice(name.as_bytes());

        if ex.is_excluded(&child) {
            *excluded += 1;
            continue;
        }

        let full = io_path.join(&name);
        let md = match fs::symlink_metadata(&full) {
            Ok(md) => md,
            Err(e) => {
                warnings.push(format!(
                    "lstat {}: {}",
                    bytes_display(&child),
                    e
                ));
                continue;
            }
        };
        let ft = md.file_type();
        let kind = if ft.is_file() {
            Kind::File
        } else if ft.is_dir() {
            Kind::Dir
        } else if ft.is_symlink() {
            Kind::Symlink
        } else {
            let fmt = md.mode() & 0o170000;
            match fmt {
                0o020000 => Kind::Char,
                0o060000 => Kind::Block,
                0o010000 => Kind::Fifo,
                0o140000 => Kind::Socket,
                _ => Kind::Other,
            }
        };
        let target = if kind == Kind::Symlink {
            fs::read_link(&full)
                .ok()
                .map(|p| p.as_os_str().as_bytes().to_vec())
        } else {
            None
        };
        let xattrs = if kind == Kind::File || kind == Kind::Dir {
            xattr::list_xattrs(&full)
        } else {
            BTreeMap::new()
        };
        let caps = xattrs
            .get(b"security.capability".as_slice())
            .and_then(|v| xattr::decode_caps(v))
            .map(|c| xattr::caps_string(&c));
        let is_dir = kind == Kind::Dir;
        entries.push(Entry {
            path: child.clone(),
            kind,
            mode: md.mode(),
            uid: md.uid(),
            gid: md.gid(),
            size: if is_dir { 0 } else { md.size() },
            mtime: md.mtime(),
            mtime_ns: md.mtime_nsec(),
            ctime: md.ctime(),
            ctime_ns: md.ctime_nsec(),
            nlink: md.nlink(),
            ino: md.ino(),
            dev: md.dev(),
            rdev: md.rdev(),
            target,
            xattrs,
            caps,
        });
        if is_dir {
            walk(root, &mut child, ex, entries, warnings, excluded);
        }
    }
}
