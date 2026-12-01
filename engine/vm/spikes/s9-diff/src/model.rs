//! Data model shared by scanner, comparators and output.

use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Char,
    Block,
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
            Kind::Char => "char_device",
            Kind::Block => "block_device",
            Kind::Fifo => "fifo",
            Kind::Socket => "socket",
            Kind::Other => "other",
        }
    }

    pub fn is_special(self) -> bool {
        matches!(
            self,
            Kind::Char | Kind::Block | Kind::Fifo | Kind::Socket | Kind::Other
        )
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// Absolute path inside the mounted checkpoint, always starting with `/`.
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
    pub target: Option<Vec<u8>>,
    pub xattrs: BTreeMap<Vec<u8>, Vec<u8>>,
    /// Decoded `security.capability`, if present.
    pub caps: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Added,
    Removed,
    Modified,
}

impl Change {
    pub fn as_str(self) -> &'static str {
        match self {
            Change::Added => "added",
            Change::Removed => "removed",
            Change::Modified => "modified",
        }
    }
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
    /// Why the two entries differ; see `diff::reasons`.
    pub reasons: Vec<&'static str>,
    pub old: Option<Entry>,
    pub new: Option<Entry>,
    pub digest_old: Option<[u8; 32]>,
    pub digest_new: Option<[u8; 32]>,
    /// What made us read the contents: "size", "mtime", "ctime" or "hash_all".
    pub trigger: Option<&'static str>,
    pub content_changed: bool,
    pub hardlink_siblings: Vec<Vec<u8>>,
    pub diff: Option<TextDiff>,
}

impl FileChange {
    pub fn is_content(&self) -> bool {
        self.content_changed
    }
}

pub struct FileStats {
    pub added: usize,
    pub removed: usize,
    pub modified_content: usize,
    pub modified_metadata: usize,
    pub type_changed: usize,
    pub unchanged: usize,
    pub total_before: usize,
    pub total_after: usize,
    pub digests_computed: usize,
    pub digest_bytes: u64,
    pub digest_ms: f64,
    pub compare_ms: f64,
}

pub struct HardlinkGroups {
    /// (dev, ino) -> all paths sharing it, for regular files with nlink > 1.
    pub groups: BTreeMap<(u64, u64), Vec<Vec<u8>>>,
}

impl HardlinkGroups {
    pub fn siblings(&self, e: &Entry) -> Vec<Vec<u8>> {
        if e.kind != Kind::File || e.nlink <= 1 {
            return Vec::new();
        }
        match self.groups.get(&(e.dev, e.ino)) {
            Some(paths) => paths.iter().filter(|p| **p != e.path).cloned().collect(),
            None => Vec::new(),
        }
    }
}
