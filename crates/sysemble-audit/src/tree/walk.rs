//! Every entry of the tree, once; and once more in a copy of which only a
//! little was changed.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::{Bound, Range};
use std::os::unix::ffi::OsStringExt;

use super::reading::is_absence;
use super::{join, made_at_boot, within, Kind, Meta, Tree};
#[cfg(test)]
use crate::little::Damage;
use crate::text::{counted, listed, shown};

/// A disk with more entries is looked at only in part.
const ENTRIES_MAX: usize = 2_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub path: Vec<u8>,
    pub meta: Meta,
    /// Everybody can get into the directory it is in: without that, what its
    /// own permissions give to everybody is worth nothing.
    pub reachable: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Walk {
    /// Every directory before what is in it, names in order.
    pub entries: Vec<Entry>,
    pub files: u64,
    pub directories: u64,
    pub bytes: u64,
    /// Why not everything was seen. Empty when it was.
    pub unseen: Vec<String>,
    /// Some directories could not be read: whatever is looked for by its name
    /// may be in one of them.
    pub damaged: bool,
    /// Places that are left out because they are no part of a disk.
    pub left_out: Vec<String>,
    /// The links by whose names the system may go to what is somewhere else.
    pub links: Vec<Vec<u8>>,
    /// The directories that could not be read, or only in part.
    unread: Vec<Vec<u8>>,
    /// Those the kernel makes up.
    made_up: Vec<Vec<u8>>,
}

impl Walk {
    /// The number of an entry, by where it really is.
    pub fn find(&self, path: &[u8]) -> Option<usize> {
        self.entries
            .binary_search_by(|entry| order(&entry.path, path))
            .ok()
    }
}

/// What sorts paths the way the walk goes: a directory right before what is
/// below it, which `/a-b` would come between otherwise.
pub(crate) fn in_order(path: &[u8]) -> impl Iterator<Item = u8> + '_ {
    path.iter().map(|b| if *b == b'/' { 0 } else { *b })
}

/// The same of two paths.
pub(crate) fn order(a: &[u8], b: &[u8]) -> Ordering {
    // Long ones differ late: what is the same is passed over in blocks.
    const BLOCK: usize = 32;
    let (ours, theirs) = (a.as_chunks::<BLOCK>().0, b.as_chunks::<BLOCK>().0);
    let same = ours.iter().zip(theirs);
    let at = same.take_while(|(a, b)| a == b).count() * BLOCK;
    in_order(&a[at..]).cmp(in_order(&b[at..]))
}

/// A directory that is being gone through: what is in it, last first.
struct Open {
    path: Vec<u8>,
    device: u64,
    reachable: bool,
    ahead: Vec<(Vec<u8>, Meta)>,
}

pub(crate) fn walk(tree: &Tree) -> Walk {
    walk_up_to(tree, ENTRIES_MAX)
}

pub(crate) fn walk_up_to(tree: &Tree, most: usize) -> Walk {
    go_through(tree, most, None).0
}

/// Go through a copy of a tree that was gone through before, in which nothing
/// was changed but what is in `touched`. What is in a directory that nothing
/// was touched in is taken from the first time. Every directory on the way to
/// something touched is read again, in the same way as it was then.
///
/// Says of each entry which one of the first walk it is; `None` for one that
/// is new or not as it was.
pub(crate) fn walk_again(
    tree: &Tree,
    known: &Known<'_>,
    touched: &Touched,
) -> (Walk, Vec<Option<usize>>) {
    go_through(tree, ENTRIES_MAX, Some((known, touched)))
}

type Earlier<'a> = (&'a Known<'a>, &'a Touched);

fn go_through(
    tree: &Tree,
    most: usize,
    earlier: Option<Earlier<'_>>,
) -> (Walk, Vec<Option<usize>>) {
    let mut walk = Walk::default();
    let mut from: Vec<Option<usize>> = Vec::new();
    let root = match tree.entry(b"/") {
        Ok(meta) => meta,
        Err(error) => {
            walk.unseen
                .push(format!("The root cannot be read: {error}."));
            walk.damaged = true;
            return (walk, from);
        }
    };
    let mut open: Vec<Open> = Vec::new();
    let mut now = Some((b"/".to_vec(), root, true, root.place.0));
    loop {
        if let Some((path, meta, reachable, above)) = now.take() {
            if walk.entries.len() >= most {
                walk.unseen.push(format!(
                    "The disk has more than {most} files; the others were not looked at."
                ));
                break;
            }
            let entry = Entry {
                path: path.clone(),
                meta,
                reachable,
            };
            if let Some((known, touched)) = earlier {
                from.push(known.same(&entry, touched));
            }
            walk.entries.push(entry);
            if meta.is_directory() {
                let another = meta.place.0 != above;
                let reachable = reachable && meta.mode & 0o001 != 0;
                let as_it_was = || {
                    let (known, touched) = earlier?;
                    known.below(&path, reachable, touched)
                };
                if made_at_boot(&path) {
                    // Nothing in there is the disk's.
                } else if another && tree.made_up(&path) {
                    walk.made_up.push(path);
                } else if let Some((first, range)) = as_it_was() {
                    walk.take(first, range.clone());
                    from.extend(range.map(Some));
                } else {
                    let (mut ahead, whole) = inside(tree, &path);
                    if !whole {
                        walk.unread.push(path.clone());
                    }
                    ahead.sort_by(|a, b| b.0.cmp(&a.0));
                    open.push(Open {
                        path,
                        device: meta.place.0,
                        reachable,
                        ahead,
                    });
                }
            }
        }
        let Some(directory) = open.last_mut() else {
            break;
        };
        match directory.ahead.pop() {
            Some((name, meta)) => {
                now = Some((
                    join(&directory.path, &name),
                    meta,
                    directory.reachable,
                    directory.device,
                ));
            }
            None => {
                open.pop();
            }
        }
    }
    walk.links = links(tree, &walk, &from, earlier);
    walk.sum_up();
    (walk, from)
}

/// Those that lead somewhere else, by a walk that has all entries. In a copy only
/// the links are asked that are new there: it has the others from the first time.
fn links(
    tree: &Tree,
    walk: &Walk,
    from: &[Option<usize>],
    earlier: Option<Earlier<'_>>,
) -> Vec<Vec<u8>> {
    let is_a_link = |entry: &Entry| entry.meta.kind == Kind::Link;
    let known = earlier.map_or(&[][..], |(known, _)| &known.walk.links);
    let known = known.iter().filter(|path| {
        let now = walk.find(path);
        now.is_some_and(|now| is_a_link(&walk.entries[now]) && from[now].is_some())
    });
    let is_new = |index: usize| from.get(index).is_none_or(Option::is_none);
    let all = walk.entries.iter().enumerate();
    let new = all.filter(|(index, entry)| is_a_link(entry) && is_new(*index));
    let new = new.map(|(_, entry)| &entry.path);
    let new = new.filter(|path| tree.leads_elsewhere(path));
    known.chain(new).cloned().collect()
}

impl Walk {
    /// Everything below a directory, as another walk found it.
    fn take(&mut self, first: &Walk, range: Range<usize>) {
        let (Some(start), Some(end)) = (
            first.entries.get(range.start),
            first.entries.get(range.end - 1),
        ) else {
            return;
        };
        // Both in the order of the walk, so what is between the two is what is
        // below the directory.
        let between =
            |path: &&Vec<u8>| order(&start.path, path).is_le() && order(path, &end.path).is_le();
        self.unread
            .extend(first.unread.iter().filter(between).cloned());
        self.made_up
            .extend(first.made_up.iter().filter(between).cloned());
        self.entries.extend_from_slice(&first.entries[range]);
    }

    /// How many there are, and what is to be said of those that are missing.
    fn sum_up(&mut self) {
        // Names of one file: its bytes count once.
        let mut counted_already: HashSet<(u64, u64)> = HashSet::new();
        for Entry { meta, .. } in &self.entries {
            if meta.is_directory() {
                self.directories += 1;
                continue;
            }
            self.files += 1;
            if meta.kind == Kind::File && (meta.links == 1 || counted_already.insert(meta.place)) {
                self.bytes += meta.size;
            }
        }
        let names = |paths: &[Vec<u8>]| -> Vec<String> { paths.iter().map(|p| shown(p)).collect() };
        if !self.unread.is_empty() {
            self.damaged = true;
            self.unseen.push(format!(
                "{} could not be read, or only in part: {}.",
                counted(self.unread.len(), "directory", "directories"),
                listed(&names(&self.unread), 3)
            ));
        }
        if !self.made_up.is_empty() {
            self.left_out.push(format!(
                "{} the kernel makes up {} left out: {}.",
                counted(self.made_up.len(), "file system", "file systems"),
                if self.made_up.len() == 1 { "is" } else { "are" },
                listed(&names(&self.made_up), 3)
            ));
        }
    }
}

/// The places in a copy at which something was made, changed, moved or taken
/// away, by where they really are.
#[derive(Debug, Clone, Default)]
pub(crate) struct Touched {
    places: BTreeSet<Vec<u8>>,
    /// Files with several names, and with how many: what is done to one of them
    /// may be done under all of them.
    of_several: BTreeMap<Vec<u8>, u64>,
    /// Nobody can say where else.
    all: bool,
}

impl Touched {
    pub fn add(&mut self, place: Vec<u8>) {
        self.places.insert(place);
    }

    /// A file by one of so many names.
    pub fn add_of_several(&mut self, place: Vec<u8>, names: u64) {
        self.of_several.insert(place, names);
    }

    #[cfg(test)]
    pub fn add_all(&mut self) {
        self.all = true;
    }

    /// Put the other names to those that have some, as somebody knows them. Where
    /// he does not know all of them, everything counts as touched.
    pub fn with_all_names<'n>(&mut self, names: impl Fn(&[u8]) -> Option<&'n [&'n [u8]]>) {
        for (place, count) in std::mem::take(&mut self.of_several) {
            let known = names(&place).filter(|known| known.len() as u64 == count);
            match known {
                Some(known) => self.places.extend(known.iter().map(|name| name.to_vec())),
                None => self.all = true,
            }
        }
    }

    /// Whether everything counts as touched.
    pub fn is_all(&self) -> bool {
        self.all || !self.of_several.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &[u8]> {
        self.places.iter().map(Vec::as_slice)
    }

    pub fn has(&self, path: &[u8]) -> bool {
        self.is_all() || self.places.contains(path)
    }

    /// Whether this is one of them, or one of them is below it.
    pub fn reaches(&self, path: &[u8]) -> bool {
        if self.has(path) || path == b"/" {
            return self.is_all() || !self.places.is_empty();
        }
        let below = join(path, b"");
        let after = (Bound::Included(&below[..]), Bound::Unbounded);
        let next = self.places.range::<[u8], _>(after).next();
        next.is_some_and(|next| next.starts_with(&below))
    }
}

/// A walk, so that one through a copy can take from it what is as it was.
pub(crate) struct Known<'a> {
    walk: &'a Walk,
    /// For each entry the first one that is not below it.
    end: Vec<usize>,
    /// Directories whose content is made out of others': what changes there
    /// changes it, too.
    made_of_others: Vec<Vec<u8>>,
}

impl<'a> Known<'a> {
    pub fn of(walk: &'a Walk, made_of_others: Vec<Vec<u8>>) -> Known<'a> {
        let entries = &walk.entries;
        let mut end = vec![entries.len(); entries.len()];
        let mut open: Vec<usize> = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            while let Some(above) = open.last() {
                if within(&entry.path, &entries[*above].path) {
                    break;
                }
                end[*above] = index;
                open.pop();
            }
            open.push(index);
        }
        Known {
            walk,
            end,
            made_of_others,
        }
    }

    fn is_made_of_others(&self, path: &[u8]) -> bool {
        self.made_of_others.iter().any(|place| within(path, place))
    }

    /// Which entry this is, when everything a rule could ask of it is as it
    /// was.
    fn same(&self, entry: &Entry, touched: &Touched) -> Option<usize> {
        if touched.has(&entry.path) || self.is_made_of_others(&entry.path) {
            return None;
        }
        let index = self.walk.find(&entry.path)?;
        let (then, now) = (&self.walk.entries[index].meta, &entry.meta);
        let size = |meta: &Meta| if meta.is_directory() { 0 } else { meta.size };
        let said = |meta: &Meta| {
            let rights = (meta.kind, meta.mode, meta.uid, meta.gid);
            (rights, size(meta), meta.stands_for)
        };
        (said(then) == said(now)).then_some(index)
    }

    /// The entries below a directory, when nothing there was touched.
    fn below(
        &self,
        path: &[u8],
        reachable: bool,
        touched: &Touched,
    ) -> Option<(&'a Walk, Range<usize>)> {
        if touched.reaches(path) {
            return None;
        }
        let holds_such = |place: &Vec<u8>| within(place, path) || within(path, place);
        if self.made_of_others.iter().any(holds_such) {
            return None;
        }
        let odd = [&self.walk.unread, &self.walk.made_up];
        if odd.into_iter().flatten().any(|place| place == path) {
            return None;
        }
        let index = self.walk.find(path)?;
        let then = &self.walk.entries[index];
        let was_reachable = then.reachable && then.meta.mode & 0o001 != 0;
        let same = then.meta.is_directory() && was_reachable == reachable;
        same.then(|| (self.walk, index + 1..self.end[index]))
    }
}

/// The names in one directory with what they are, and whether that is all of
/// them.
fn inside(tree: &Tree, path: &[u8]) -> (Vec<(Vec<u8>, Meta)>, bool) {
    let mut found = Vec::new();
    #[cfg(test)]
    if tree.given.not_entered(path) {
        return (found, true);
    }
    let entries = std::fs::read_dir(tree.outside(path));
    #[cfg(test)]
    let entries = tree.asked(path, Damage::Inside).and(entries);
    let Ok(entries) = tree.kept(path, entries) else {
        return (found, false);
    };
    let mut whole = true;
    for entry in entries {
        let Ok(entry) = tree.kept(path, entry) else {
            whole = false;
            continue;
        };
        let name = entry.file_name().into_vec();
        let real = join(path, &name);
        let metadata = entry.metadata();
        #[cfg(test)]
        let metadata = tree.asked(&real, Damage::Entry).and(metadata);
        match tree.kept(&real, metadata) {
            Ok(metadata) => found.push((name, tree.meta(&real, &metadata))),
            // Gone since it was listed: a system that runs, not a disk.
            Err(error) if is_absence(&error) => {}
            Err(_) => whole = false,
        }
    }
    #[cfg(test)]
    found.retain(|(name, meta)| !(meta.is_directory() && tree.given.lost(&join(path, name))));
    (found, whole)
}
