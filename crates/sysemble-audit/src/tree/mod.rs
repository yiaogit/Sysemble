//! Reading a mounted root without ever leaving it.
//!
//! The kernel never follows a link here. Every part of a path is looked at by
//! itself, an absolute link starts again at the root, and `..` ends there: so
//! `/etc/shadow -> ../../../etc/shadow` is the system's own file. What is in
//! `/proc`, `/sys` and `/dev` is no part of a disk, and a link into them leads
//! nowhere. Only regular files are opened: opening a pipe waits for whoever
//! writes to it, and opening a device can do anything.

mod asked;
mod beside;
mod reading;
#[cfg(test)]
mod tests;
mod usual;
mod walk;

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs::{Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::Instant;

use self::reading::is_absence;
#[cfg(test)]
use crate::little::Damage;
use crate::text::{fits, has_pattern, shown};

pub(crate) use asked::Asked;
use asked::Which;
pub(crate) use reading::Reading;
#[cfg(test)]
pub(crate) use walk::walk_up_to;
pub(crate) use walk::{in_order, order, walk, walk_again, Entry, Known, Touched, Walk};

/// The kernel follows no more links than this in one path.
const LINKS_MAX: usize = 40;
/// For one pattern no more names are looked at.
const NAMES_MAX: usize = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    File,
    Directory,
    Link,
    Character,
    Block,
    Pipe,
    Socket,
}

/// What the file system says of one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Meta {
    pub kind: Kind,
    /// The permissions, with setuid, setgid and the sticky bit.
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub links: u64,
    /// The file system it is on, and its number there.
    pub place: (u64, u64),
    /// Which device a device file stands for.
    pub stands_for: u64,
}

impl Meta {
    fn of(metadata: &Metadata) -> Meta {
        let kind = metadata.file_type();
        Meta {
            kind: if kind.is_file() {
                Kind::File
            } else if kind.is_dir() {
                Kind::Directory
            } else if kind.is_symlink() {
                Kind::Link
            } else if kind.is_char_device() {
                Kind::Character
            } else if kind.is_block_device() {
                Kind::Block
            } else if kind.is_fifo() {
                Kind::Pipe
            } else {
                Kind::Socket
            },
            mode: metadata.mode() & 0o7777,
            uid: metadata.uid(),
            gid: metadata.gid(),
            size: metadata.len(),
            links: metadata.nlink(),
            place: (metadata.dev(), metadata.ino()),
            stands_for: metadata.rdev(),
        }
    }

    pub fn is_file(&self) -> bool {
        self.kind == Kind::File
    }

    pub fn is_directory(&self) -> bool {
        self.kind == Kind::Directory
    }

    /// A file somebody may start.
    pub fn starts(&self) -> bool {
        self.kind == Kind::File && self.mode & 0o111 != 0
    }
}

/// Why a path leads to nothing on this disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Nowhere {
    /// The path the way ends at: not always the one that was asked for.
    Missing(Vec<u8>),
    /// Links that lead to each other.
    Loop,
    /// The disk gives an error for this path.
    Fault(Vec<u8>),
}

/// Where a path leads to nothing: what of it is still ahead, last first, and
/// whether something could be made there. Not where a link led to it.
type Ahead = (Vec<Vec<u8>>, bool);

/// A directory or a link on the way to something.
#[derive(Debug, Clone)]
enum Step {
    Directory,
    /// With what it says.
    Link(Vec<u8>),
}

/// What came of looking for a file or for what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found<T> {
    Absent,
    /// It is there, and why it could not be read.
    Unread(String),
    There(T),
}

impl<T> Found<T> {
    pub fn there(&self) -> Option<&T> {
        match self {
            Found::There(what) => Some(what),
            _ => None,
        }
    }

    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> Found<U> {
        match self {
            Found::Absent => Found::Absent,
            Found::Unread(why) => Found::Unread(why),
            Found::There(what) => Found::There(change(what)),
        }
    }
}

/// The parts of a path, without the empty ones and `.`.
fn parts(path: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> {
    path.split(|b| *b == b'/')
        .filter(|part| !part.is_empty() && *part != b".")
}

/// The directory a path is in, and its last part.
pub(crate) fn split(path: &[u8]) -> (&[u8], &[u8]) {
    match path.iter().rposition(|b| *b == b'/') {
        Some(0) => (b"/", &path[1..]),
        Some(at) => (&path[..at], &path[at + 1..]),
        None => (b"/", path),
    }
}

/// The last part of a path.
pub(crate) fn name(path: &[u8]) -> &[u8] {
    split(path).1
}

/// `directory/name`.
pub(crate) fn join(directory: &[u8], name: &[u8]) -> Vec<u8> {
    let mut path = directory.strip_suffix(b"/").unwrap_or(directory).to_vec();
    path.push(b'/');
    path.extend_from_slice(name);
    path
}

/// Whether `path` is `directory` or below it.
pub(crate) fn within(path: &[u8], directory: &[u8]) -> bool {
    path.strip_prefix(directory)
        .is_some_and(|rest| rest.is_empty() || rest[0] == b'/' || directory == b"/")
}

/// Where the kernel puts its own files at run time.
pub(crate) fn made_at_boot(path: &[u8]) -> bool {
    matches!(path, b"/proc" | b"/sys" | b"/dev")
}

/// Whether something is at this place only once the system runs. `/dev/null`
/// is known beforehand: nothing is in it.
pub(crate) fn made_later(path: &[u8]) -> bool {
    let places = [
        &b"/run"[..],
        b"/var/run",
        b"/tmp",
        b"/proc",
        b"/sys",
        b"/dev",
    ];
    path != b"/dev/null" && places.iter().any(|place| within(path, place))
}

/// What is said of a path itself, or of the nearest directory above it that
/// something is said of.
fn above<'k, 'p>(
    known: &'k BTreeMap<Vec<u8>, Later>,
    mut path: &'p [u8],
) -> Option<(&'p [u8], &'k Later)> {
    while !known.is_empty() {
        if let Some(later) = known.get(path) {
            return Some((path, later));
        }
        if path.len() <= 1 {
            break;
        }
        path = split(path).0;
    }
    None
}

/// A place with what is still ahead of it, last first.
fn with_the_rest(mut place: Vec<u8>, ahead: Vec<Vec<u8>>) -> Vec<u8> {
    for part in ahead.into_iter().rev() {
        place.push(b'/');
        place.extend(part);
    }
    place
}

/// One more reason why not everything was seen. After very many, another one
/// changes nothing.
pub(crate) fn tell(unseen: &mut Vec<String>, why: String) {
    const MANY: usize = 1000;
    if unseen.len() < MANY && !unseen.contains(&why) {
        unseen.push(why);
    }
}

/// Why something is not what it is on the disk once the system has started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Later {
    pub why: String,
    /// The file that says so.
    pub by: String,
    /// What it is then, where the disk tells.
    pub then: Option<Then>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Then {
    /// A link to this path.
    Link(Vec<u8>),
    /// A copy of what is at this path now.
    Copy(Vec<u8>),
    /// A file that says this, and has this mode where it is new.
    Says(Vec<u8>, u32),
    /// Nothing, with all that is below it. For whoever reads a setting that is
    /// something nobody knows: another one may be made in its place.
    Gone,
}

/// One mounted root. Paths in it are absolute, as bytes; `/` is the root.
pub(crate) struct Tree {
    /// Without a slash at its end; empty for the machine's own root.
    root: Vec<u8>,
    /// Directories as they were written, and where they really are.
    directories: Mutex<HashMap<Vec<u8>, Option<Vec<u8>>>>,
    /// What is on the way to something: every path goes through the same few.
    steps: Mutex<HashMap<Vec<u8>, Step>>,
    /// What is something else once the system has started.
    other_later: Mutex<BTreeMap<Vec<u8>, Later>>,
    /// By which names the system goes to what is on the disk, once the links are
    /// known that say so.
    links: Mutex<Option<usual::Known>>,
    /// While somebody wants to know: what is asked of it, for a part of what
    /// he does last.
    asked: Mutex<Vec<Asked>>,
    noting: AtomicBool,
    /// The places the disk gave an error for, and which.
    faults: Mutex<BTreeMap<Vec<u8>, String>>,
    /// From then on it says nothing more.
    until: Option<Instant>,
    #[cfg(test)]
    pub given: crate::little::Given,
}

impl Tree {
    pub fn at(root: &Path) -> Tree {
        let mut root = root.as_os_str().as_bytes().to_vec();
        while root.last() == Some(&b'/') {
            root.pop();
        }
        Tree {
            root,
            directories: Mutex::default(),
            steps: Mutex::default(),
            other_later: Mutex::default(),
            links: Mutex::default(),
            asked: Mutex::default(),
            noting: AtomicBool::new(false),
            faults: Mutex::default(),
            until: None,
            #[cfg(test)]
            given: Default::default(),
        }
    }

    /// The same, for somebody who has only so much time: whoever asks it later
    /// than that is stopped, in the middle of what he does ([`Tree::is_over`]).
    pub fn only_until(self, until: Option<Instant>) -> Tree {
        Tree { until, ..self }
    }

    /// Whether the time for this one is over.
    pub fn is_over(&self) -> bool {
        self.until.is_some_and(|until| Instant::now() >= until)
    }

    /// Where this machine sees it. Only for paths whose links have been
    /// followed: this one would be followed out of the root.
    pub fn outside(&self, path: &[u8]) -> PathBuf {
        // Nothing is read but by way of this.
        self.note_entry(path);
        let mut whole = self.root.clone();
        whole.extend_from_slice(path);
        PathBuf::from(OsString::from_vec(whole))
    }

    /// The entry itself, never what it links to.
    pub fn entry(&self, path: &[u8]) -> io::Result<Meta> {
        let metadata = std::fs::symlink_metadata(self.outside(path));
        #[cfg(test)]
        let metadata = self.asked(path, Damage::Entry).and(metadata);
        Ok(self.meta(path, &self.kept(path, metadata)?))
    }

    fn meta(&self, _path: &[u8], metadata: &Metadata) -> Meta {
        let meta = Meta::of(metadata);
        #[cfg(test)]
        let meta = self.given.misread(self.given.instead(_path, meta));
        meta
    }

    /// What a link says.
    pub fn link(&self, path: &[u8]) -> Option<Vec<u8>> {
        let later = |known: &BTreeMap<Vec<u8>, Later>| match &known.get(path)?.then {
            Some(Then::Link(target)) => Some(target.clone()),
            _ => None,
        };
        if let Some(target) = self.later(later) {
            return Some(target);
        }
        let target = std::fs::read_link(self.outside(path));
        #[cfg(test)]
        let target = self.asked(path, Damage::Inside).and(target);
        self.kept(path, target)
            .ok()
            .map(|target| target.into_os_string().into_vec())
    }

    /// Where a path really is, all links in it followed. What is linked or
    /// copied there only when the system starts is where it comes from.
    pub fn resolve(&self, path: &[u8]) -> Result<Vec<u8>, Nowhere> {
        let (real, nowhere) = self.end_of(path);
        nowhere.map_or(Ok(real), Err)
    }

    /// The same, and where the way ends when nothing is there.
    fn end_of(&self, path: &[u8]) -> (Vec<u8>, Option<Nowhere>) {
        if self.is_over() {
            // Without a word on the console: it is no mistake.
            std::panic::resume_unwind(Box::new("the time for this copy is over"));
        }
        let mut path = path.to_vec();
        for _ in 0..LINKS_MAX {
            let (place, nowhere) = match self.follow_until(&path, true) {
                Ok(real) => (real, None),
                Err((Nowhere::Missing(at), (ahead, _))) => {
                    let place = with_the_rest(at.clone(), ahead);
                    (place, Some(Nowhere::Missing(at)))
                }
                Err((nowhere, _)) => return (path, Some(nowhere)),
            };
            let from = self.later(|known| {
                let (at, later) = above(known, &place)?;
                match &later.then {
                    Some(Then::Link(from) | Then::Copy(from)) => {
                        Some([from, &place[at.len()..]].concat())
                    }
                    _ => None,
                }
            });
            match from {
                Some(from) => path = from,
                None => return (place, nowhere),
            }
        }
        (path, Some(Nowhere::Loop))
    }

    /// Where a path is with the links to its directory followed; its last part
    /// need not be there.
    pub fn place(&self, path: &[u8]) -> Result<Vec<u8>, Nowhere> {
        let found = self.follow_until(path, false);
        found.map_err(|(nowhere, _)| nowhere)
    }

    fn follow_until(&self, path: &[u8], last: bool) -> Result<Vec<u8>, (Nowhere, Ahead)> {
        let mut here: Vec<u8> = Vec::new();
        let mut ahead: Vec<Vec<u8>> = parts(path).rev().map(<[u8]>::to_vec).collect();
        let mut links = 0;
        // How many of those ahead the last link says, and not the path.
        let mut of_a_link = 0;
        while let Some(part) = ahead.pop() {
            let said_by_a_link = of_a_link > 0;
            of_a_link -= usize::from(said_by_a_link);
            if part == b".." {
                here.truncate(here.iter().rposition(|b| *b == b'/').unwrap_or(0));
                continue;
            }
            let next = join(&here, &part);
            if ahead.is_empty() && !last {
                return Ok(next);
            }
            if made_at_boot(&here) {
                return Err((Nowhere::Missing(next), (ahead, false)));
            }
            let step = match self.step(&next) {
                Ok(step) => step,
                Err(error) if is_absence(&error) => {
                    return Err((Nowhere::Missing(next), (ahead, !said_by_a_link)));
                }
                Err(_) => return Err((Nowhere::Fault(next), Ahead::default())),
            };
            match step {
                Some(Step::Link(target)) => {
                    links += 1;
                    if links > LINKS_MAX {
                        return Err((Nowhere::Loop, Ahead::default()));
                    }
                    if target.first() == Some(&b'/') {
                        here.clear();
                    }
                    let before = ahead.len();
                    ahead.extend(parts(&target).rev().map(<[u8]>::to_vec));
                    of_a_link += ahead.len() - before;
                }
                Some(Step::Directory) => here = next,
                None if ahead.is_empty() => here = next,
                None => return Err((Nowhere::Missing(next), (ahead, false))),
            }
        }
        if here.is_empty() {
            here.push(b'/');
        }
        Ok(here)
    }

    /// What is at this place when it is a directory or a link, and nothing for
    /// a file. Asked for the same ones again and again; only what is there is
    /// kept in mind, until somebody changes something.
    fn step(&self, place: &[u8]) -> io::Result<Option<Step>> {
        // Whoever goes this way hangs on it, whether it is known or not.
        self.note_entry(place);
        let known = |map: &HashMap<_, Step>| map.get(place).cloned();
        if let Some(step) = self.steps.lock().ok().and_then(|map| known(&map)) {
            return Ok(Some(step));
        }
        let step = match self.entry(place)?.kind {
            Kind::Directory => Step::Directory,
            Kind::Link => {
                let says = self.link(place);
                Step::Link(says.ok_or_else(|| io::Error::other("a link that cannot be read"))?)
            }
            _ => return Ok(None),
        };
        if let Ok(mut map) = self.steps.lock() {
            map.insert(place.to_vec(), step.clone());
        }
        Ok(Some(step))
    }

    /// Where a directory really is. Asked again and again for the same ones.
    pub fn directory(&self, path: &[u8]) -> Option<Vec<u8>> {
        // What is on the way to it is only noted when it is gone.
        let known = |map: &HashMap<_, Option<Vec<u8>>>| match self.is_noting() {
            true => None,
            false => map.get(path).cloned(),
        };
        if let Some(found) = self.directories.lock().ok().and_then(|map| known(&map)) {
            return found;
        }
        let found = self
            .resolve(path)
            .ok()
            .filter(|real| self.entry(real).is_ok_and(|meta| meta.is_directory()));
        if let Ok(mut map) = self.directories.lock() {
            map.insert(path.to_vec(), found.clone());
        }
        found
    }

    /// Something was made or moved: what is known of directories may be wrong.
    pub fn forget(&self) {
        if let Ok(mut map) = self.directories.lock() {
            map.clear();
        }
        if let Ok(mut map) = self.steps.lock() {
            map.clear();
        }
        if let Ok(mut links) = self.links.lock() {
            *links = None;
        }
    }

    /// The path with the links to its directory followed, by way of
    /// [`directory`](Self::directory).
    pub fn placed(&self, path: &[u8]) -> Option<Vec<u8>> {
        let (directory, name) = split(path);
        Some(join(&self.directory(directory)?, name))
    }

    /// Where something will be that is made at this path: what is missing above
    /// it is made too. `None` where that cannot be.
    pub fn place_to_be(&self, path: &[u8]) -> Option<Vec<u8>> {
        match self.follow_until(path, false) {
            Err((Nowhere::Missing(at), (ahead, true))) => Some(with_the_rest(at, ahead)),
            found => found.ok(),
        }
    }

    /// Keep in mind what says something else once the system has started, or is
    /// there only then: whoever reads it here gets that, or is told why he
    /// cannot.
    pub fn is_other_later(&self, what: BTreeMap<Vec<u8>, Later>) {
        if let Ok(mut known) = self.other_later.lock() {
            *known = what;
        }
        self.forget();
    }

    /// What that is now.
    pub fn written_later(&self) -> BTreeMap<Vec<u8>, Later> {
        let known = self.other_later.lock();
        known.map(|known| known.clone()).unwrap_or_default()
    }

    /// What is known of the time after the start; nothing where nothing is.
    fn later<T>(&self, what: impl FnOnce(&BTreeMap<Vec<u8>, Later>) -> Option<T>) -> Option<T> {
        let known = self.other_later.lock().ok()?;
        match known.is_empty() {
            true => None,
            false => what(&known),
        }
    }

    /// Why the disk does not tell what the system finds at this path.
    pub fn unknown_later(&self, path: &[u8]) -> Option<String> {
        self.later(|_| Some(()))?;
        let places = [self.place_to_be(path), Some(self.end_of(path).0)];
        self.later(|known| {
            places.iter().flatten().find_map(|place| {
                let (at, later) = above(known, place)?;
                let unknown = match later.then {
                    None => true,
                    // Where nothing is nothing goes.
                    Some(Then::Gone) => self.entry(place).is_ok(),
                    _ => false,
                };
                unknown.then(|| format!("`{}` {}", shown(at), later.why))
            })
        })
    }

    /// The file by which something else is at this path from the start on, and
    /// whether that is nothing.
    pub fn told_by(&self, path: &[u8]) -> Option<(String, bool)> {
        self.later(|_| Some(()))?;
        let place = self.place_to_be(path)?;
        self.later(|known| {
            let (_, later) = above(known, &place)?;
            Some((later.by.clone(), later.then == Some(Then::Gone)))
        })
    }

    /// What a file says that is written when the system starts, where that is,
    /// and the mode it gets if it is new.
    pub fn written_then(&self, path: &[u8]) -> Option<(Vec<u8>, Vec<u8>, u32)> {
        self.later(|_| Some(()))?;
        let place = self.end_of(path).0;
        self.later(|known| match &known.get(&place)?.then {
            Some(Then::Says(text, mode)) => Some((place.clone(), text.clone(), *mode)),
            _ => None,
        })
    }

    /// Whether something has this name once the system has started.
    fn is_there_later(&self, path: &[u8]) -> bool {
        if self.later(|_| Some(())).is_none() {
            return false;
        }
        let place = self.place_to_be(path);
        let has = |known: &BTreeMap<Vec<u8>, Later>| place.filter(|at| known.contains_key(at));
        self.later(has).is_some()
            || self.unknown_later(path).is_some()
            || self.resolve(path).is_ok()
    }

    /// What a path leads to, and where that is.
    pub fn stat(&self, path: &[u8]) -> Option<(Vec<u8>, Meta)> {
        if let Ok(real) = self.resolve(path) {
            let meta = self.entry(&real).ok()?;
            return Some((real, meta));
        }
        let (place, text, mode) = self.written_then(path)?;
        let meta = Meta {
            kind: Kind::File,
            mode,
            uid: 0,
            gid: 0,
            size: text.len() as u64,
            links: 1,
            place: (0, 0),
            stands_for: 0,
        };
        Some((place, meta))
    }

    /// A regular file, by where it really is.
    pub fn open(&self, real: &[u8]) -> io::Result<Reading<'_>> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(self.outside(real));
        #[cfg(test)]
        let file = self.asked(real, Damage::Open).and(file);
        Ok(Reading {
            tree: self,
            path: real.to_vec(),
            file: self.kept(real, file)?,
        })
    }

    /// What there is to say of a link that leads to nothing on this disk.
    pub fn dangling(&self, path: &[u8]) -> Option<String> {
        if matches!(self.resolve(path), Ok(_) | Err(Nowhere::Fault(_))) {
            return None;
        }
        let place = self.place_to_be(path)?;
        let by = self.told_by(path).map(|(by, _)| format!(" (by `{by}`)"));
        Some(format!(
            "`{}` is a link to `{}`{}, which is not on this disk",
            shown(path),
            shown(&self.link(&place)?),
            by.unwrap_or_default()
        ))
    }

    /// What a file says, when it is no longer than `most`.
    pub fn read(&self, path: &[u8], most: u64) -> Found<Vec<u8>> {
        if let Some(why) = self.unknown_later(path) {
            return Found::Unread(why);
        }
        let says = |what: &str| Found::Unread(format!("`{}` {what}", shown(path)));
        let too_large = || says(&format!("is larger than {most} bytes"));
        if let Some((_, text, _)) = self.written_then(path) {
            return match text.len() as u64 > most {
                true => too_large(),
                false => Found::There(text),
            };
        }
        let real = match self.resolve(path) {
            Ok(real) => real,
            Err(Nowhere::Fault(at)) => {
                return says(&format!(
                    "cannot be read: the disk gives an error for `{}`",
                    shown(&at)
                ))
            }
            // Something else than no file: it may lead somewhere once the
            // system runs.
            Err(_) => return self.dangling(path).map_or(Found::Absent, Found::Unread),
        };
        let meta = match self.entry(&real) {
            Ok(meta) => meta,
            Err(error) if is_absence(&error) => return Found::Absent,
            Err(error) => return says(&format!("cannot be read: {error}")),
        };
        if !meta.is_file() {
            return says("is not a regular file");
        }
        if meta.size > most {
            return too_large();
        }
        let mut bytes = Vec::with_capacity(meta.size as usize);
        match self
            .open(&real)
            .and_then(|file| file.take(most + 1).read_to_end(&mut bytes))
        {
            Ok(read) if read as u64 > most => too_large(),
            Ok(_) => Found::There(bytes),
            Err(error) => says(&format!("cannot be read: {error}")),
        }
    }

    /// What a file says that need not be there. Why one that is there could not
    /// be read goes to `unseen`: whoever asked has not seen everything.
    pub fn says(&self, path: &[u8], most: u64, unseen: &mut Vec<String>) -> Option<Vec<u8>> {
        let why = match self.read(path, most) {
            Found::There(bytes) => return Some(bytes),
            Found::Absent => return None,
            Found::Unread(why) => why,
        };
        // A link to something that is not there is no file for anybody, and one
        // to `/dev/null` has nothing in it, also where the disk has no `/dev`.
        let place = self.place_to_be(path);
        let masked = place.and_then(|place| self.link(&place)).as_deref() == Some(b"/dev/null");
        let lost = match self.resolve(path) {
            Err(_) if masked => true,
            Err(_) if self.unknown_later(path).is_some() => false,
            Err(Nowhere::Missing(at)) => !made_later(&at),
            Err(Nowhere::Loop) => true,
            Ok(_) | Err(Nowhere::Fault(_)) => false,
        };
        if !lost {
            tell(unseen, why);
        }
        None
    }

    /// The names in a directory, sorted; none when it is not there.
    pub fn list(&self, path: &[u8]) -> Vec<Vec<u8>> {
        self.names(path, Which::Ending(b""))
    }

    /// Those that end like this.
    pub fn ending(&self, path: &[u8], end: &'static [u8]) -> Vec<Vec<u8>> {
        let mut names = self.names(path, Which::Ending(end));
        names.retain(|name| name.ends_with(end));
        names
    }

    /// All of them, for somebody to whom only these count.
    fn names(&self, path: &[u8], which: Which) -> Vec<Vec<u8>> {
        let there = self.directory(path).filter(|real| !made_at_boot(real));
        if let Some(real) = &there {
            self.note_names(real, which);
        }
        let on_disk = there.iter().flat_map(|real| self.names_in(real));
        let mut names: Vec<Vec<u8>> = on_disk.collect();
        names.extend(self.names_later(path, there));
        names.sort();
        names.dedup();
        names
    }

    /// The names in a directory that are there only once the system has
    /// started, like some directories themselves.
    fn names_later(&self, path: &[u8], there: Option<Vec<u8>>) -> Vec<Vec<u8>> {
        if self.later(|_| Some(())).is_none() {
            return Vec::new();
        }
        let place = self.place_to_be(path);
        let names = self.later(|known| {
            // What is made in the original later is not in a copy.
            let of = place.as_ref().and_then(|place| above(known, place));
            let copied = of.is_some_and(|(_, later)| matches!(later.then, Some(Then::Copy(_))));
            let places = [place.as_ref(), there.as_ref().filter(|_| !copied)];
            let in_it = known.iter().filter_map(|(path, later)| {
                let above = split(path).0;
                let mut places = places.iter().flatten();
                if path.len() > 1 && places.clone().any(|place| above == &place[..]) {
                    return Some(name(path).to_vec());
                }
                // A directory that is not there is made with the file in it.
                let is_made = !matches!(later.then, None | Some(Then::Gone));
                is_made.then_some(())?;
                let below = places.find_map(|place| {
                    let place = place.strip_suffix(b"/").unwrap_or(place);
                    path.strip_prefix(place)?.strip_prefix(b"/")
                })?;
                below.split(|b| *b == b'/').next().map(<[u8]>::to_vec)
            });
            Some(in_it.collect())
        });
        names.unwrap_or_default()
    }

    fn names_in(&self, real: &[u8]) -> Vec<Vec<u8>> {
        let entries = std::fs::read_dir(self.outside(real));
        #[cfg(test)]
        let entries = self.asked(real, Damage::Inside).and(entries);
        let entries = self.kept(real, entries).into_iter().flatten();
        let entries = entries.filter_map(|entry| self.kept(real, entry).ok());
        entries.map(|entry| entry.file_name().into_vec()).collect()
    }

    /// The files with this ending in several directories, sorted by name: of
    /// those with one name only that in the first directory counts.
    pub fn first_of_each_name(&self, directories: &[&[u8]], end: &[u8]) -> Vec<Vec<u8>> {
        let mut found: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
        for directory in directories {
            let which = Which::Fitting([b"*", end].concat());
            for name in self.names(directory, which) {
                if name.ends_with(end) && !name.starts_with(b".") {
                    let path = join(directory, &name);
                    found.entry(name).or_insert(path);
                }
            }
        }
        found.into_values().collect()
    }

    /// The paths a shell would put in the place of `pattern`, sorted. That
    /// there are too many goes to `unseen`: links that lead back make endlessly
    /// many out of a few.
    pub fn glob(&self, pattern: &[u8], unseen: &mut Vec<String>) -> Vec<Vec<u8>> {
        self.glob_while(pattern, &mut { NAMES_MAX }, unseen)
    }

    /// The same with the number of names that may still be looked at.
    pub fn glob_while(
        &self,
        pattern: &[u8],
        ahead: &mut usize,
        unseen: &mut Vec<String>,
    ) -> Vec<Vec<u8>> {
        let mut found: Vec<Vec<u8>> = vec![Vec::new()];
        for part in parts(pattern) {
            let mut next = Vec::new();
            for directory in &found {
                if *ahead == 0 {
                    let says = format!("too many files were looked at for `{}`", shown(pattern));
                    tell(unseen, says);
                    break;
                }
                if has_pattern(part) {
                    let here: &[u8] = if directory.is_empty() {
                        b"/"
                    } else {
                        directory
                    };
                    let names = self.names(here, Which::Fitting(part.to_vec()));
                    // One that is made only then, and nobody knows of what.
                    if names.is_empty() && self.directory(here).is_none() {
                        if let Some(why) = self.unknown_later(here) {
                            tell(unseen, why);
                        }
                    }
                    *ahead = ahead.saturating_sub(names.len().max(1));
                    next.extend(
                        names
                            .into_iter()
                            .filter(|name| fits(part, name))
                            .map(|name| join(directory, &name)),
                    );
                } else {
                    *ahead -= 1;
                    next.push(join(directory, part));
                }
            }
            found = next;
        }
        found.retain(|path| {
            self.place(path)
                .is_ok_and(|place| self.entry(&place).is_ok())
                || self.is_there_later(path)
        });
        found
    }
}
