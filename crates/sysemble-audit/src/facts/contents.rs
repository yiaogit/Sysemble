//! What is in the files: programs, scripts and private keys, and who is on the
//! access lists beside them. Each file is opened once, but for the few long
//! ones that have to be searched to their end.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::access::List;
use super::kernel::built_for;
use super::search::{self, WINDOW};
use super::secrets::{is_a_public_key, is_an_archive, is_like_noise, is_packed, private_key, PART};
use crate::elf::{Elf, OnDisk, MAGIC};
use crate::text::{counted, shown};
use crate::tree::{name, Entry, Kind, Reading, Tree};

/// What is read of a file at first: the head of a program, and all of most
/// keys.
const HEAD: usize = 4096;
/// The kernel reads no more of a script to find out what runs it.
const FIRST_LINE_MAX: usize = 256;
/// No private key is shorter.
const KEY_MIN: u64 = 32;
/// Files longer than a window are searched for keys as long as they are not
/// more than this together, the shorter ones first: there has to be an end.
const LONG_MAX: u64 = 16 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Content {
    Elf(Arc<Elf>),
    /// It begins like a program or a script, and what is wrong with it.
    Damaged(&'static str),
    /// What stands behind the `#!`.
    Script(Vec<u8>),
}

/// Everything here goes by the number of an entry in the walk, in its order.
#[derive(Debug, Default)]
pub(crate) struct Contents {
    pub programs: Vec<(usize, Content)>,
    pub keys: Vec<(usize, &'static str)>,
    /// Modules of a kernel, and the version each says it was built for.
    pub modules: Vec<(usize, String)>,
    /// Files that were not searched for keys, for they are compressed.
    pub packed: Vec<usize>,
    /// Files with something in them that was not searched because it is compressed
    /// or encrypted there: they begin like an archive, or look so further in.
    pub archives: Vec<usize>,
    /// Why some that had to be searched were not, in words.
    pub not_searched: Vec<String>,
    /// Files that could not be opened or read to their end.
    pub unread: Vec<usize>,
    /// Who is on the access lists of files and directories.
    pub lists: BTreeMap<usize, List>,
    /// The entries whose list could not be read, and why.
    pub lists_unread: Vec<(usize, String)>,
    /// Long files, which are searched last, and how much is in them.
    long: Vec<(usize, u64)>,
    /// Those of them that were left out.
    left_out: BTreeSet<usize>,
}

/// A name a library has: `libc.so.6`, `pam_unix.so`.
pub(crate) fn named_like_a_library(name: &[u8]) -> bool {
    name.ends_with(b".so") || name.windows(4).any(|window| window == b".so.")
}

fn workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(8))
}

pub(crate) fn read(tree: &Tree, entries: &[Entry]) -> Contents {
    read_up_to(tree, entries, LONG_MAX)
}

fn read_up_to(tree: &Tree, entries: &[Entry], most: u64) -> Contents {
    let share = entries.len().div_ceil(workers()).max(1);
    let mut whole = Contents::default();
    std::thread::scope(|scope| {
        let parts: Vec<_> = entries
            .chunks(share)
            .enumerate()
            .map(|(part, entries)| {
                scope.spawn(move || {
                    let mut found = Contents::default();
                    let mut buffer = Vec::new();
                    for (index, entry) in entries.iter().enumerate() {
                        found.entry(tree, entry, part * share + index, &mut buffer);
                    }
                    found
                })
            })
            .collect();
        for (part, found) in parts.into_iter().enumerate() {
            match found.join() {
                Ok(found) => whole.take(found),
                Err(_) => whole.unread.push(part * share),
            }
        }
    });
    whole.search_long_ones(tree, entries, most, &BTreeSet::new());
    whole
}

/// The same of a copy, by what was read before a little was changed in it.
/// `from` says of each entry which one it was then; only the others are read.
pub(crate) fn read_again(
    tree: &Tree,
    entries: &[Entry],
    from: &[Option<usize>],
    before: &Contents,
) -> Contents {
    read_again_up_to(tree, entries, from, before, LONG_MAX)
}

fn read_again_up_to(
    tree: &Tree,
    entries: &[Entry],
    from: &[Option<usize>],
    before: &Contents,
    most: u64,
) -> Contents {
    let mut found = Contents::default();
    let mut buffer = Vec::new();
    let mut now_of: Vec<Option<usize>> = Vec::new();
    for (now, then) in from.iter().enumerate() {
        match then {
            Some(then) => {
                if now_of.len() <= *then {
                    now_of.resize(then + 1, None);
                }
                now_of[*then] = Some(now);
            }
            None => found.entry(tree, &entries[now], now, &mut buffer),
        }
    }
    let still = |then: &usize| now_of.get(*then).copied().flatten();
    let same = before.programs.iter();
    let same = same.filter_map(|(then, content)| Some((still(then)?, content.clone())));
    found.programs.extend(same);
    found.programs.sort_by_key(|(index, _)| *index);
    found.packed.extend(before.packed.iter().filter_map(still));
    found
        .archives
        .extend(before.archives.iter().filter_map(still));
    found.unread.extend(before.unread.iter().filter_map(still));
    let same = before.lists.iter();
    let same = same.filter_map(|(then, list)| Some((still(then)?, list.clone())));
    found.lists.extend(same);
    let same = before.lists_unread.iter();
    let same = same.filter_map(|(then, why)| Some((still(then)?, why.clone())));
    found.lists_unread.extend(same);
    found.lists_unread.sort_by_key(|(index, _)| *index);

    // Which of the long ones are searched depends on all of them.
    let long = before.long.iter();
    let searched: BTreeSet<usize> = long
        .clone()
        .filter(|(then, _)| !before.left_out.contains(then))
        .filter_map(|(then, _)| still(then))
        .collect();
    let same = long.filter_map(|(then, bytes)| Some((still(then)?, *bytes)));
    found.long.extend(same);
    found.search_long_ones(tree, entries, most, &searched);
    let left_out = std::mem::take(&mut found.left_out);
    let counts = |then: &usize| still(then).filter(|now| !left_out.contains(now));
    let same = before.keys.iter();
    let same = same.filter_map(|(then, kind)| Some((counts(then)?, *kind)));
    found.keys.extend(same);
    let same = before.modules.iter();
    let same = same.filter_map(|(then, version)| Some((counts(then)?, version.clone())));
    found.modules.extend(same);
    found.left_out = left_out;
    found.in_order();
    found
}

impl Contents {
    fn take(&mut self, part: Contents) {
        self.programs.extend(part.programs);
        self.keys.extend(part.keys);
        self.modules.extend(part.modules);
        self.packed.extend(part.packed);
        self.archives.extend(part.archives);
        self.unread.extend(part.unread);
        self.lists.extend(part.lists);
        self.lists_unread.extend(part.lists_unread);
        self.long.extend(part.long);
    }

    fn entry(&mut self, tree: &Tree, entry: &Entry, index: usize, buffer: &mut Vec<u8>) {
        self.list_of(tree, entry, index);
        if !entry.meta.is_file() {
            return;
        }
        let program = entry.meta.starts() || named_like_a_library(name(&entry.path));
        let sought = Sought::new(entry);
        if !program && !sought.anything() {
            return;
        }
        let Ok(mut file) = tree.open(&entry.path) else {
            self.unread.push(index);
            return;
        };
        let mut head = [0; HEAD];
        let mut length = 0;
        while length < HEAD {
            match file.read(&mut head[length..]) {
                Ok(0) => break,
                Ok(read) => length += read,
                Err(_) => {
                    self.unread.push(index);
                    return;
                }
            }
        }
        let head = &head[..length];
        if program {
            let bytes = OnDisk {
                file: &file,
                length: entry.meta.size,
                head,
            };
            let content = what_it_is(&bytes, entry.meta.starts());
            self.programs
                .extend(content.map(|content| (index, content)));
        } else if head.starts_with(MAGIC) {
            // Some programs load such a file by its path, whatever it is called.
            let bytes = OnDisk {
                file: &file,
                length: entry.meta.size,
                head,
            };
            let library = Elf::read(&bytes).ok().filter(Elf::is_library);
            let library = library.map(|elf| (index, Content::Elf(Arc::new(elf))));
            self.programs.extend(library);
        }
        if !sought.anything() {
            return;
        }
        if is_packed(head) {
            self.packed.push(index);
            return;
        }
        // What is in it as it is can be found all the same.
        if is_an_archive(head) {
            self.archives.push(index);
        }
        if length < HEAD {
            let mut sought = sought;
            sought.look_at(head, true);
            self.found(index, sought);
            return;
        }
        if entry.meta.size > WINDOW as u64 {
            // A file with holes in it holds less than it is long.
            self.long.push((index, entry.meta.size.min(file.stored())));
            return;
        }
        match sought.through(&file, buffer) {
            Ok(sought) => self.found(index, sought),
            Err(_) => self.unread.push(index),
        }
    }

    fn list_of(&mut self, tree: &Tree, entry: &Entry, index: usize) {
        // The kernel asks for a list only where the group has a right.
        if entry.meta.kind == Kind::Link || entry.meta.mode & 0o070 == 0 {
            return;
        }
        let list = match tree.access_list(&entry.path) {
            Ok(None) => return,
            Ok(Some(value)) => List::read(&value).map_err(str::to_string),
            Err(why) => Err(why),
        };
        match list {
            Ok(list) => {
                self.lists.insert(index, list);
            }
            Err(why) => self.lists_unread.push((index, why)),
        }
    }

    /// What came of the search through one file.
    fn found(&mut self, index: usize, sought: Sought) {
        self.archives
            .extend(sought.is_packed_inside().then_some(index));
        self.modules
            .extend(sought.built_for.map(|version| (index, version)));
        self.keys.extend(sought.key.map(|kind| (index, kind)));
    }

    /// The files that are too long to be searched in passing, but for those
    /// that were `searched` already.
    fn search_long_ones(
        &mut self,
        tree: &Tree,
        entries: &[Entry],
        most: u64,
        searched: &BTreeSet<usize>,
    ) {
        self.long.sort_by_key(|(index, bytes)| (*bytes, *index));
        let mut sum: u64 = 0;
        let within = self
            .long
            .iter()
            .take_while(|(_, bytes)| {
                sum = sum.saturating_add(*bytes);
                sum <= most
            })
            .count();
        let (ahead, left_out) = self.long.split_at(within);
        if let Some((longest, _)) = left_out.last() {
            self.not_searched.push(format!(
                "{} with more than {most} bytes together not searched for keys; the largest is \
                 `{}`",
                counted(left_out.len(), "long file was", "long files were"),
                shown(&entries[*longest].path)
            ));
        }
        self.left_out = left_out.iter().map(|(index, _)| *index).collect();
        let anew = ahead.iter().filter(|(index, _)| !searched.contains(index));
        let ahead: Vec<(usize, u64)> = anew.copied().collect();
        let next = AtomicUsize::new(0);
        let one = || {
            let mut found = Vec::new();
            let mut buffer = Vec::new();
            while let Some((index, _)) = ahead.get(next.fetch_add(1, Ordering::Relaxed)) {
                let entry = &entries[*index];
                let sought = tree
                    .open(&entry.path)
                    .and_then(|file| Sought::new(entry).through(&file, &mut buffer));
                found.push((*index, sought));
            }
            found
        };
        let searched: Vec<_> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..workers().min(ahead.len()))
                .map(|_| scope.spawn(one))
                .collect();
            threads
                .into_iter()
                .flat_map(|t| t.join())
                .flatten()
                .collect()
        });
        if searched.len() < ahead.len() {
            self.not_searched
                .push("the search for keys in long files came to no end".to_string());
        }
        for (index, sought) in searched {
            match sought {
                Ok(sought) => self.found(index, sought),
                Err(_) => self.unread.push(index),
            }
        }
        self.in_order();
    }

    /// In the order of the walk, whoever was first.
    fn in_order(&mut self) {
        self.packed.sort_unstable();
        self.archives.sort_unstable();
        self.archives.dedup();
        self.keys.sort_unstable();
        self.modules.sort_unstable();
        self.unread.sort_unstable();
    }
}

/// What is looked for in a file from its beginning to its end.
struct Sought<'a> {
    path: &'a [u8],
    a_key: bool,
    a_module: bool,
    key: Option<&'static str>,
    built_for: Option<String>,
    /// It says what it is, and has nothing packed in it: a program is searched as
    /// it is.
    is_plain: bool,
    /// How many parts were looked at to see what they are like, and how many of
    /// them are like nothing.
    parts: usize,
    noise: usize,
}

/// One part is looked at in each of these.
const EACH: usize = 16 * 1024;

impl<'a> Sought<'a> {
    fn new(entry: &'a Entry) -> Sought<'a> {
        Sought {
            path: &entry.path,
            a_key: entry.meta.size >= KEY_MIN,
            a_module: entry.path.ends_with(b".ko"),
            key: None,
            built_for: None,
            is_plain: false,
            parts: 0,
            noise: 0,
        }
    }

    /// Whether something in it is compressed or encrypted: a quarter of it looks
    /// so, or as much as nobody has by chance.
    fn is_packed_inside(&self) -> bool {
        const MANY: usize = 8;
        self.noise >= MANY || self.noise > 0 && self.noise * 4 >= self.parts
    }

    fn anything(&self) -> bool {
        self.a_key || self.a_module
    }

    /// A part of the file; `Some` when nothing is left to look for.
    fn look_at(&mut self, bytes: &[u8], first: bool) -> Option<()> {
        self.is_plain |= first && (bytes.starts_with(MAGIC) || is_a_public_key(bytes));
        if !self.is_plain {
            for part in bytes.chunks(EACH) {
                let part = &part[..part.len().min(PART)];
                self.parts += 1;
                self.noise += usize::from(is_like_noise(part));
            }
        }
        if self.a_key && self.key.is_none() {
            self.key = private_key(self.path, bytes, first);
        }
        if self.a_module && self.built_for.is_none() {
            self.built_for = built_for(bytes);
        }
        let key = !self.a_key || self.key.is_some();
        (key && (!self.a_module || self.built_for.is_some())).then_some(())
    }

    fn through(mut self, file: &Reading, buffer: &mut Vec<u8>) -> io::Result<Sought<'a>> {
        search::through(file, buffer, |bytes, first| self.look_at(bytes, first))?;
        Ok(self)
    }
}

fn what_it_is(bytes: &OnDisk, starts: bool) -> Option<Content> {
    if bytes.head.starts_with(MAGIC) {
        return Some(match Elf::read(bytes) {
            Ok(elf) => Content::Elf(Arc::new(elf)),
            Err(why) => Content::Damaged(why),
        });
    }
    // The three bytes by which some editors say how the letters are written.
    let behind_a_mark = bytes.head.strip_prefix(b"\xef\xbb\xbf").filter(|_| starts);
    if behind_a_mark.is_some_and(|rest| rest.starts_with(b"#!")) {
        let why = "a byte order mark stands in front of its `#!`, so the kernel does not see that";
        return Some(Content::Damaged(why));
    }
    let line = bytes.head.strip_prefix(b"#!").filter(|_| starts)?;
    let line = &line[..line.len().min(FIRST_LINE_MAX - 2)];
    let end = line.iter().position(|b| *b == b'\n').unwrap_or(line.len());
    Some(Content::Script(line[..end].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::super::access;
    use super::*;
    use crate::little::Little;
    use crate::tree::walk;

    /// Bytes that nothing but chance puts one behind the other.
    fn noise(length: usize) -> Vec<u8> {
        let mut state = 88_172_645_463_325_252_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        };
        (0..length).map(|_| next()).collect()
    }

    /// Something packed is counted by what it looks like, wherever it begins; a
    /// little of that in a large file is no more than a table.
    #[test]
    fn what_is_packed_inside_is_counted_whatever_it_is_called() {
        let text = |length: usize| b"plain words of somebody\n".repeat(length / 24);
        let program = crate::elf::make::Make::program(62).bytes();
        for (says, counts) in [
            (noise(3000), 1),
            ([&b"own format 1.0\n"[..], &noise(300_000)].concat(), 1),
            ([text(200_000), noise(100_000)].concat(), 1),
            ([text(3 << 20), noise(2 << 20)].concat(), 1),
            (text(300_000), 0),
            ([text(900_000), noise(3000)].concat(), 0),
            ([program, noise(300_000)].concat(), 0),
            (noise(500), 0),
        ] {
            let little = Little::new();
            little.file("/usr/share/x/blob", 0o644, &says);
            let entries = walk(&little.tree).entries;
            let found = read(&little.tree, &entries);
            assert_eq!(found.archives.len(), counts, "{}", says.len());
            assert!(found.packed.is_empty());
        }
    }

    fn key(behind: usize) -> Vec<u8> {
        let mut bytes = vec![b'x'; behind];
        // Put together so that nothing takes this file for a key.
        bytes.extend(b"\n-----BEGIN PRIVATE");
        bytes.extend(b" KEY-----\nMC4CAQAwBQYDK2VwBCIEIEFsbExldHRlcnNBcmVNYWRlVXBIZXJlRm9yQVRlc3Qh\n-----END\n");
        bytes
    }

    #[test]
    fn a_key_is_found_however_far_down_it_is() {
        let little = Little::new();
        for behind in [0, HEAD - 5, 70_000, WINDOW - 20, 2 * WINDOW + 10] {
            little.file("/opt/text", 0o644, key(behind));
            let entries = walk(&little.tree).entries;
            let found = read(&little.tree, &entries);
            assert_eq!(found.keys.len(), 1, "{behind}");
            assert!(found.not_searched.is_empty());
        }
        let mut program = crate::elf::make::Make::program(62).bytes();
        program.extend(key(5000));
        little.file("/opt/text", 0o644, program);
        let entries = walk(&little.tree).entries;
        let found = read(&little.tree, &entries);
        assert_eq!((found.keys.len(), found.packed.len()), (1, 0));
        // Not in what is compressed: that is counted.
        little.file(
            "/opt/text",
            0o644,
            [&[0x1f, 0x8b, 8][..], &key(5000)].concat(),
        );
        let entries = walk(&little.tree).entries;
        let found = read(&little.tree, &entries);
        assert_eq!((found.keys.len(), found.packed.len()), (0, 1));
    }

    #[test]
    fn a_module_says_for_which_kernel_it_is() {
        let little = Little::new();
        let says = b"\0vermagic=6.8.0-2 SMP \0";
        little
            .file("/lib/modules/6.8.0-1/a.ko", 0o644, says)
            .file(
                "/lib/modules/6.8.0-1/b.ko",
                0o644,
                [&key(WINDOW)[..], says].concat(),
            )
            .file("/lib/modules/6.8.0-1/c.ko.xz", 0o644, says);
        let entries = walk(&little.tree).entries;
        let found = read(&little.tree, &entries);
        let versions: Vec<&str> = found.modules.iter().map(|(_, v)| v.as_str()).collect();
        assert_eq!((versions, found.keys.len()), (vec!["6.8.0-2"; 2], 1));
    }

    #[test]
    fn a_file_that_is_left_out_is_told() {
        let little = Little::new();
        little
            .file("/opt/a", 0o644, key(WINDOW))
            .file("/opt/b", 0o644, key(2 * WINDOW));
        let entries = walk(&little.tree).entries;
        let most = 2 * WINDOW as u64;
        let found = read_up_to(&little.tree, &entries, most);
        assert_eq!(found.keys.len(), 1);
        assert_eq!(entries[found.keys[0].0].path, b"/opt/a");
        assert!(found.not_searched[0].contains("`/opt/b`"), "{found:?}");
    }

    #[test]
    fn every_kind_of_file_is_told_apart() {
        let little = Little::new();
        let elf = crate::elf::make::Make::program(62).bytes();
        little
            .file("/bin/elf", 0o755, &elf)
            .file("/bin/cut", 0o755, b"\x7fELF")
            .file("/bin/script", 0o755, "#!/bin/sh -e\nexit\n")
            .file("/etc/read", 0o644, "#!/bin/sh\n")
            .file("/lib/libx.so.1", 0o644, &elf)
            .pipe("/bin/pipe");
        let entries = walk(&little.tree).entries;
        let found = read(&little.tree, &entries);
        let programs: Vec<(String, &Content)> = found
            .programs
            .iter()
            .map(|(index, content)| (crate::text::shown(&entries[*index].path), content))
            .collect();
        assert!(matches!(programs[0], (ref path, Content::Damaged(_)) if path == "/bin/cut"));
        assert!(matches!(programs[1], (ref path, Content::Elf(_)) if path == "/bin/elf"));
        assert!(matches!(programs[2].1, Content::Script(line) if line == b"/bin/sh -e"));
        assert!(matches!(programs[3], (ref path, Content::Elf(_)) if path == "/lib/libx.so.1"));
        assert_eq!((programs.len(), found.unread.len()), (4, 0));
    }

    #[test]
    fn access_lists_are_read_with_the_files() {
        let little = Little::new();
        let list = access::make(0o664, &[(true, 7, 6)], 6);
        little
            .file("/a", 0o664, "")
            .list("/a", &list)
            .file("/b", 0o604, "")
            .list("/b", &list)
            .file("/c", 0o644, "")
            .list("/c", b"odd");
        let entries = walk(&little.tree).entries;
        let found = read(&little.tree, &entries);
        let paths: Vec<_> = found.lists.keys().map(|i| &entries[*i].path[..]).collect();
        assert_eq!(paths, [b"/a"]);
        assert_eq!(entries[found.lists_unread[0].0].path, b"/c");
    }
}
