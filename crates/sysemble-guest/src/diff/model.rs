//! Data model shared by the scanner, comparators and output builders.

use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    CharDevice,
    BlockDevice,
    Fifo,
    Socket,
    Other,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Dir => "dir",
            Kind::Symlink => "symlink",
            Kind::CharDevice => "char_device",
            Kind::BlockDevice => "block_device",
            Kind::Fifo => "fifo",
            Kind::Socket => "socket",
            Kind::Other => "other",
        }
    }

    pub fn is_special(self) -> bool {
        matches!(
            self,
            Kind::CharDevice | Kind::BlockDevice | Kind::Fifo | Kind::Socket | Kind::Other
        )
    }
}

/// One directory entry, captured with lstat(2). Paths are absolute inside the
/// compared root and always start with `/`.
#[derive(Clone, Debug)]
pub struct Entry {
    pub path: Vec<u8>,
    pub kind: Kind,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub mtime: i64,
    pub mtime_ns: i64,
    pub ctime: i64,
    pub ctime_ns: i64,
    pub nlink: u64,
    pub ino: u64,
    pub dev: u64,
    pub rdev: u64,
    pub symlink_target: Option<Vec<u8>>,
    pub xattrs: BTreeMap<Vec<u8>, Vec<u8>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Added,
    Removed,
    Modified,
}

#[derive(Clone, Debug)]
pub struct TextDiff {
    pub lines: Vec<(char, String)>,
    pub omitted_lines: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub struct FileChange {
    pub path: Vec<u8>,
    pub change: Change,
    /// Why the two entries differ; "content" means the digests differ.
    pub reasons: Vec<&'static str>,
    pub old: Option<Entry>,
    pub new: Option<Entry>,
    pub digest_old: Option<[u8; 32]>,
    pub digest_new: Option<[u8; 32]>,
    /// What made us read the file: "size", "mtime", "ctime" or "full".
    pub trigger: Option<&'static str>,
    pub content_changed: bool,
    pub hardlink_siblings: Vec<Vec<u8>>,
    pub diff: Option<TextDiff>,
}

/// All paths that share an inode, for regular files with `nlink > 1`.
#[derive(Debug, Default)]
pub struct HardlinkGroups {
    groups: BTreeMap<(u64, u64), Vec<Vec<u8>>>,
}

impl HardlinkGroups {
    pub fn build(entries: &[Entry]) -> Self {
        let mut groups: BTreeMap<(u64, u64), Vec<Vec<u8>>> = BTreeMap::new();
        for entry in entries {
            if entry.kind == Kind::File && entry.nlink > 1 {
                groups
                    .entry((entry.dev, entry.ino))
                    .or_default()
                    .push(entry.path.clone());
            }
        }
        groups.retain(|_, paths| paths.len() > 1);
        HardlinkGroups { groups }
    }

    pub fn siblings(&self, entry: &Entry) -> Vec<Vec<u8>> {
        if entry.kind != Kind::File || entry.nlink <= 1 {
            return Vec::new();
        }
        match self.groups.get(&(entry.dev, entry.ino)) {
            Some(paths) => paths
                .iter()
                .filter(|path| path.as_slice() != entry.path.as_slice())
                .cloned()
                .collect(),
            None => Vec::new(),
        }
    }
}

#[derive(Debug, Default)]
pub struct FileStats {
    pub added: usize,
    pub removed: usize,
    pub modified_content: usize,
    pub modified_metadata: usize,
    pub type_changed: usize,
    pub unchanged: usize,
    pub old_entries: usize,
    pub new_entries: usize,
    pub files_digested: usize,
    pub digests_computed: usize,
    pub digest_bytes: u64,
    pub digest_ms: f64,
    pub compare_ms: f64,
}
