//! Small systems for tests, made by an ordinary user in a temporary directory.
//!
//! An ordinary user cannot give files away or make device files. What a test
//! says of an entry is therefore kept beside the tree and stands in for what
//! the file system says; everything a test does not speak of is root's.

use std::collections::HashMap;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::look::{Look, StartSoFar};
use crate::report::RuleResult;
use crate::system::SystemDeclaration;
use crate::tree::{split, within, Kind, Meta, Tree};

#[derive(Default, Clone)]
struct Gift {
    owner: Option<(u32, u32)>,
    mode: Option<u32>,
    device: Option<(Kind, u64)>,
    capabilities: Option<Vec<u8>>,
    list: Option<Vec<u8>>,
    damage: Option<Damage>,
}

/// What Linux says of a damaged disk: "Structure needs cleaning". Another
/// system has other words for this number.
pub(crate) fn damaged() -> std::io::Error {
    std::io::Error::from_raw_os_error(117)
}

/// Where a disk gives an error for something that is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Damage {
    /// Asked what it is.
    Entry,
    /// Asked where it leads to, or what is in it.
    Inside,
    Open,
    Read,
}

/// Something the rules do wrong, for a test of the exam. It stands between the
/// disk and the rules, never between the disk and the exam, and only tests have
/// it at all.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Fault {
    /// These directories are missing in every list.
    NotListed(fn(&[u8]) -> bool),
    /// These are listed, and what is in them is not.
    NotEntered(fn(&[u8]) -> bool),
    /// That strangers may write is only seen where the group may, too.
    Misread,
    /// The rule about owners no longer knows two of the system's places.
    LostPlace,
    /// Findings are counted, and get lost on the way to the report.
    Dropped,
    /// The same for these rules only.
    Blind(fn(&str) -> bool),
}

/// What tests say of entries. Off for a tree that is read as it is.
#[derive(Default)]
pub(crate) struct Given {
    on: bool,
    of: Mutex<HashMap<Vec<u8>, Gift>>,
    fault: Option<Fault>,
    /// Directories on a file system that keeps no rights: everything there is
    /// root's, and nobody else gets at it, whatever it was given.
    plain: Vec<Vec<u8>>,
    /// The rules an exam is about; all of them when it is empty.
    pub about: Mutex<Vec<&'static str>>,
    /// So many kinds of defects are planted in every directory there is, and also
    /// what no rule notices yet.
    pub everywhere: AtomicUsize,
}

/// Where the [`Fault`]s are built in.
impl Given {
    pub fn lost(&self, directory: &[u8]) -> bool {
        matches!(self.fault, Some(Fault::NotListed(lost)) if lost(directory))
    }

    pub fn not_entered(&self, directory: &[u8]) -> bool {
        matches!(self.fault, Some(Fault::NotEntered(shut)) if shut(directory))
    }

    pub fn misread(&self, mut meta: Meta) -> Meta {
        if matches!(self.fault, Some(Fault::Misread)) && meta.mode & 0o020 == 0 {
            meta.mode &= !0o002;
        }
        meta
    }

    pub fn shortened<'a>(&self, places: &'a [&'a str]) -> Vec<&'a str> {
        let lost = matches!(self.fault, Some(Fault::LostPlace));
        let left = places.iter().copied();
        left.filter(|place| !lost || !["/usr", "/etc"].contains(place))
            .collect()
    }

    pub fn on_the_way(&self, mut result: RuleResult) -> RuleResult {
        let lost = match self.fault {
            Some(Fault::Dropped) => true,
            Some(Fault::Blind(blind)) => blind(&result.id),
            _ => false,
        };
        if lost {
            result.findings.clear();
        }
        result
    }
}

impl Given {
    pub fn on(&self) -> bool {
        self.on
    }

    pub fn instead(&self, path: &[u8], mut meta: Meta) -> Meta {
        if !self.on {
            return meta;
        }
        (meta.uid, meta.gid) = (0, 0);
        if let Some(gift) = self.of.lock().unwrap().get(path) {
            if let Some((uid, gid)) = gift.owner {
                (meta.uid, meta.gid) = (uid, gid);
            }
            if let Some(mode) = gift.mode {
                meta.mode = mode;
            }
            if let Some((kind, number)) = gift.device {
                (meta.kind, meta.stands_for, meta.size) = (kind, number, 0);
            }
        }
        if self.is_plain(path) {
            (meta.uid, meta.gid, meta.mode) = (0, 0, meta.mode & !0o7077);
        }
        meta
    }

    pub fn is_about(&self, rule: &str) -> bool {
        let about = self.about.lock().unwrap();
        about.is_empty() || about.contains(&rule)
    }

    pub fn is_everywhere(&self) -> bool {
        self.everywhere.load(Ordering::Relaxed) > 0
    }

    pub fn is_plain(&self, path: &[u8]) -> bool {
        self.plain
            .iter()
            .any(|place| crate::tree::within(path, place))
    }

    /// The same for whoever looks at it without the reading of the rules.
    pub fn as_it_is(&self, path: &[u8], is: (u32, u32, u32)) -> (u32, u32, u32) {
        if !self.on {
            return is;
        }
        let of = self.of.lock().unwrap();
        let gift = of.get(path);
        let mode = gift.and_then(|gift| gift.mode).unwrap_or(is.0) & 0o7777;
        let (uid, gid) = gift.and_then(|gift| gift.owner).unwrap_or((0, 0));
        match self.is_plain(path) {
            true => (mode & !0o7077, 0, 0),
            false => (mode, uid, gid),
        }
    }

    pub fn capabilities(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.of.lock().unwrap().get(path)?.capabilities.clone()
    }

    pub fn access_list(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.of.lock().unwrap().get(path)?.list.clone()
    }

    /// The error a disk gives when it is damaged there.
    pub fn damage(&self, path: &[u8], at: Damage) -> std::io::Result<()> {
        let of = self.of.lock().unwrap();
        let gives = of.get(path).is_some_and(|gift| gift.damage == Some(at));
        match gives {
            true => Err(damaged()),
            false => Ok(()),
        }
    }

    fn give(&self, path: &[u8], change: impl FnOnce(&mut Gift)) {
        change(self.of.lock().unwrap().entry(path.to_vec()).or_default());
    }

    pub fn owner(&self, path: &[u8], uid: u32, gid: u32) {
        self.give(path, |gift| gift.owner = Some((uid, gid)));
    }

    pub fn mode(&self, path: &[u8], mode: u32) {
        self.give(path, |gift| gift.mode = Some(mode));
    }

    pub fn device(&self, path: &[u8], kind: Kind, number: u64) {
        self.give(path, |gift| gift.device = Some((kind, number)));
    }

    pub fn list(&self, path: &[u8], value: &[u8]) {
        self.give(path, |gift| gift.list = Some(value.to_vec()));
    }

    pub fn gives(&self, path: &[u8], value: &[u8]) {
        self.give(path, |gift| gift.capabilities = Some(value.to_vec()));
    }

    /// One is another name of the other.
    pub fn same(&self, of: &[u8], name: &[u8]) {
        let mut all = self.of.lock().unwrap();
        if let Some(gift) = all.get(of).cloned() {
            all.insert(name.to_vec(), gift);
        }
    }

    /// Something else is there now under this name.
    pub fn forget(&self, path: &[u8]) {
        self.of.lock().unwrap().remove(path);
    }

    pub fn rename(&self, from: &[u8], to: &[u8]) {
        let mut all = self.of.lock().unwrap();
        if let Some(gift) = all.remove(from) {
            all.insert(to.to_vec(), gift);
        }
    }

    /// The same for all that is below a directory.
    pub fn moved(&self, from: &[u8], to: &[u8]) {
        let mut all = self.of.lock().unwrap();
        let below: Vec<Vec<u8>> = all.keys().filter(|at| within(at, from)).cloned().collect();
        for at in below {
            let gift = all.remove(&at).unwrap();
            all.insert([to, &at[from.len()..]].concat(), gift);
        }
    }
}

static COUNT: AtomicU32 = AtomicU32::new(0);

/// A directory that goes away with the test.
pub(crate) struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Scratch {
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("sysemble-audit-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct Little {
    pub tree: Tree,
    // Dropped after the tree.
    _scratch: Scratch,
}

impl Little {
    /// An empty root.
    pub fn new() -> Little {
        let scratch = Scratch::new();
        let mut tree = Tree::at(&scratch.0);
        tree.given.on = true;
        let little = Little {
            tree,
            _scratch: scratch,
        };
        little.mode("/", 0o755);
        little
    }

    /// The same once more, to be written to, with all that was said of it.
    pub fn copy(&self) -> Little {
        fn all(from: &Path, to: &Path) {
            for one in std::fs::read_dir(from).unwrap() {
                let one = one.unwrap();
                let (from, to) = (one.path(), to.join(one.file_name()));
                let kind = one.file_type().unwrap();
                if kind.is_dir() {
                    std::fs::create_dir(&to).unwrap();
                    all(&from, &to);
                } else if kind.is_symlink() {
                    symlink(std::fs::read_link(&from).unwrap(), &to).unwrap();
                } else if kind.is_file() {
                    std::fs::copy(&from, &to).unwrap();
                }
            }
        }
        let mut copy = Little::new();
        all(&self.path("/"), &copy.path("/"));
        copy.tree.given.of = Mutex::new(self.tree.given.of.lock().unwrap().clone());
        copy.tree.given.fault = self.tree.given.fault;
        copy.tree.given.plain = self.tree.given.plain.clone();
        copy
    }

    pub fn broken_by(mut self, fault: Fault) -> Little {
        self.tree.given.fault = Some(fault);
        self
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.tree.outside(path.as_bytes())
    }

    /// The same, for something that is written there. To whoever runs the test
    /// a link with a whole path leads to a file of their own system: nothing is
    /// written through a link.
    fn written(&self, path: &[u8]) -> PathBuf {
        let there = self.tree.outside(path);
        let root = self.path("/").canonicalize().unwrap();
        let above = there.parent().unwrap().canonicalize().unwrap();
        let is_link = std::fs::symlink_metadata(&there).is_ok_and(|meta| meta.is_symlink());
        assert!(
            above.starts_with(root) && !is_link,
            "{} leads somewhere else",
            there.display()
        );
        there
    }

    pub fn dir(&self, path: &str, mode: u32) -> &Little {
        let mut above = PathBuf::new();
        for part in Path::new(path).components() {
            above.push(part);
            let there = self.path(above.to_str().unwrap());
            if std::fs::symlink_metadata(&there).is_err() {
                std::fs::create_dir(self.written(above.to_str().unwrap().as_bytes())).unwrap();
                self.mode(above.to_str().unwrap(), 0o755);
            }
        }
        self.tree.forget();
        self.mode(path, mode)
    }

    pub fn file(&self, path: &str, mode: u32, says: impl AsRef<[u8]>) -> &Little {
        self.file_named(path.as_bytes(), mode, says.as_ref())
    }

    pub fn file_named(&self, path: &[u8], mode: u32, says: &[u8]) -> &Little {
        let above = std::str::from_utf8(split(path).0).unwrap().to_string();
        if std::fs::symlink_metadata(self.path(&above)).is_err() {
            self.dir(&above, 0o755);
        }
        let there = self.written(path);
        std::fs::write(&there, says).unwrap();
        // Whoever runs the test has to be able to read it again.
        let own = std::fs::Permissions::from_mode(0o600 | mode & 0o111);
        std::fs::set_permissions(&there, own).unwrap();
        self.tree.given.forget(path);
        self.tree.given.mode(path, mode);
        self
    }

    /// The programs that scripts use, where they are not there: a command that is
    /// nowhere on the disk does nothing.
    pub fn tools(&self) -> &Little {
        const NAMES: &str = "awk basename cat chmod chown cmp cp crontab curl cut date dd deluser \
            dirname ex find gawk gpasswd grep groupadd head id install ln ls mkdir mktemp mount \
            mv newusers own-tool patch perl printf python3 readlink rm rsync sed sort systemctl \
            tail tar tee touch tr umount uname unsquashfs unzip useradd userdel usermod wget \
            xargs crond chpasswd passwd adduser addgroup rc-update update-rc.d insserv chkconfig \
            sleep hostname sync cpio";
        for name in NAMES.split_whitespace() {
            let is_there = ["/bin/", "/usr/bin/", "/sbin/", "/usr/sbin/"]
                .iter()
                .any(|place| {
                    let path = self.path(&format!("{place}{name}"));
                    path.symlink_metadata().is_ok()
                });
            if !is_there {
                self.file(&format!("/usr/bin/{name}"), 0o755, "\x7fELF\x02\x01\x01");
            }
        }
        self
    }

    pub fn link(&self, path: &str, target: &str) -> &Little {
        let above = split(path.as_bytes()).0;
        let above = std::str::from_utf8(above).unwrap();
        if std::fs::symlink_metadata(self.path(above)).is_err() {
            self.dir(above, 0o755);
        }
        let _ = std::fs::remove_file(self.path(path));
        symlink(target, self.written(path.as_bytes())).unwrap();
        self.tree.forget();
        self
    }

    /// Another name for a file that is there.
    pub fn also(&self, path: &str, of: &str) -> &Little {
        let above = std::str::from_utf8(split(path.as_bytes()).0).unwrap();
        if std::fs::symlink_metadata(self.path(above)).is_err() {
            self.dir(above, 0o755);
        }
        std::fs::hard_link(self.path(of), self.written(path.as_bytes())).unwrap();
        self.tree.forget();
        self
    }

    /// A directory is somewhere else, and its name is a link that says so.
    pub fn leads(&self, name: &str, says: &str, real: &str) -> &Little {
        let above = std::str::from_utf8(split(real.as_bytes()).0).unwrap();
        if std::fs::symlink_metadata(self.path(above)).is_err() {
            self.dir(above, 0o755);
        }
        if self.path(name).exists() {
            std::fs::rename(self.path(name), self.path(real)).unwrap();
            self.tree.given.moved(name.as_bytes(), real.as_bytes());
        } else {
            self.dir(real, 0o755);
        }
        self.link(name, says);
        assert_eq!(
            self.tree.directory(name.as_bytes()).as_deref(),
            Some(real.as_bytes())
        );
        self
    }

    pub fn remove(&self, path: &str) -> &Little {
        let there = self.path(path);
        if std::fs::symlink_metadata(&there).is_ok_and(|meta| meta.is_dir()) {
            std::fs::remove_dir_all(there).unwrap();
        } else {
            std::fs::remove_file(there).unwrap();
        }
        self.tree.given.forget(path.as_bytes());
        self.tree.forget();
        self
    }

    /// What is in this directory keeps neither rights nor owners from now on, as
    /// on the partition firmware starts from.
    pub fn keeps_no_rights(&mut self, path: &str) {
        self.tree.given.plain.push(path.as_bytes().to_vec());
    }

    pub fn mode(&self, path: &str, mode: u32) -> &Little {
        self.tree.given.mode(path.as_bytes(), mode);
        self
    }

    pub fn owner(&self, path: &str, uid: u32, gid: u32) -> &Little {
        self.tree.given.owner(path.as_bytes(), uid, gid);
        self
    }

    pub fn device(&self, path: &str, kind: Kind, number: u64) -> &Little {
        self.file(path, 0o666, "");
        self.tree.given.device(path.as_bytes(), kind, number);
        self
    }

    pub fn capabilities(&self, path: &str, value: &[u8]) -> &Little {
        self.tree.given.gives(path.as_bytes(), value);
        self
    }

    /// A list of further names, as [`make`](crate::facts::access::make) makes
    /// one.
    pub fn list(&self, path: &str, value: &[u8]) -> &Little {
        self.tree.given.list(path.as_bytes(), value);
        self
    }

    /// A directory nobody can look into.
    pub fn unreadable(&self, path: &str) -> &Little {
        self.damaged(path, Damage::Inside)
    }

    /// Something the disk gives an error for, though it is there.
    pub fn damaged(&self, path: &str, at: Damage) -> &Little {
        let give = |gift: &mut Gift| gift.damage = Some(at);
        self.tree.given.give(path.as_bytes(), give);
        self.tree.forget();
        self
    }

    /// A pipe: whoever opened it would wait for ever.
    pub fn pipe(&self, path: &str) -> &Little {
        let there = std::ffi::CString::new(self.path(path).as_os_str().as_bytes()).unwrap();
        // SAFETY: the path ends with NUL.
        assert_eq!(unsafe { libc::mkfifo(there.as_ptr(), 0o644) }, 0);
        self
    }

    /// Hold it against every rule.
    pub fn look(&self, system: Option<&SystemDeclaration>) -> Vec<RuleResult> {
        self.look_with(system, &[], &[])
    }

    /// What a report says that was not looked at.
    pub fn limits(&self) -> Vec<String> {
        let root = self.path("/");
        let look = Look {
            root: &root,
            system: None,
            partitions: &[],
            partition_ids: &[],
            beside: &[],
        };
        crate::look::look_at(&self.tree, &look, StartSoFar::default()).limits
    }

    pub fn look_with(
        &self,
        system: Option<&SystemDeclaration>,
        partitions: &[crate::report::Partition],
        partition_ids: &[crate::look::PartitionId],
    ) -> Vec<RuleResult> {
        let root = self.path("/");
        let look = Look {
            root: &root,
            system,
            partitions,
            partition_ids,
            beside: &[],
        };
        crate::look::look_at(&self.tree, &look, StartSoFar::default()).rules
    }
}

/// How long this thread has worked, whatever else the machine did meanwhile: a
/// test that something ends says nothing about a machine with much to do.
pub(crate) struct Work(std::time::Duration);

impl Work {
    pub fn begin() -> Work {
        Work(Work::so_far())
    }

    pub fn seconds(&self) -> u64 {
        (Work::so_far() - self.0).as_secs()
    }

    fn so_far() -> std::time::Duration {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `now` is a place for exactly one answer.
        let done = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
        assert_eq!(done, 0);
        std::time::Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
    }
}
