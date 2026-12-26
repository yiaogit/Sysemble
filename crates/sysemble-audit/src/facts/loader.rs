//! Whether a program can start: the way the kernel and the loaders look for
//! interpreters and libraries, done by reading.
//!
//! Two loaders are known. glibc's looks in the paths written into the file, in
//! `/etc/ld.so.cache`, then in directories built into the loader itself; these
//! are read out of it, for they differ from one distribution to the next.
//! musl's looks in the written paths, then in `/etc/ld-musl-<arch>.path` or
//! three fixed directories. Others are taken to work like glibc's.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use super::ldcache;
use super::startup::Startup;
use crate::elf::{Class, Elf, OnDisk};
use crate::text::{listed, shown};
use crate::tree::{join, made_later, name, split, tell, Nowhere, Tree};

/// Where commands are looked for when a script names one through `env`.
pub(crate) const COMMAND_PATH: &[&[u8]] = &[
    b"/usr/local/sbin",
    b"/usr/local/bin",
    b"/usr/sbin",
    b"/usr/bin",
    b"/sbin",
    b"/bin",
];

/// Where a command is that is called by its name.
pub(crate) fn command(tree: &Tree, name: &[u8]) -> Option<Vec<u8>> {
    COMMAND_PATH.iter().find_map(|directory| {
        let (real, meta) = tree.stat(&join(directory, name))?;
        meta.starts().then_some(real)
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Glibc,
    Musl,
}

/// One interpreter of this system.
#[derive(Debug)]
struct Loader {
    kind: Kind,
    /// Where it looks when nothing else says where a library is.
    directories: Vec<Vec<u8>>,
}

/// A program or library that has been read.
#[derive(Debug)]
struct Loaded {
    path: Vec<u8>,
    elf: Rc<Elf>,
    /// Which one brought it in; its paths count for what this one needs.
    by: Option<Rc<Loaded>>,
}

/// Why a program cannot start.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Cannot {
    pub why: String,
    /// A library that is in none of the places where it is looked for: whoever
    /// starts the program can name another place.
    pub for_a_library: bool,
}

impl From<String> for Cannot {
    fn from(why: String) -> Cannot {
        Cannot {
            why,
            for_a_library: false,
        }
    }
}

/// What the first line of a script says.
pub(crate) struct FirstLine<'l> {
    pub interpreter: &'l [u8],
    /// The program that `env` looks for, where that is the interpreter.
    pub by_env: Option<&'l [u8]>,
    /// The first word behind that.
    behind: &'l [u8],
}

impl<'l> FirstLine<'l> {
    /// By what stands behind the `#!`.
    pub fn read(line: &'l [u8]) -> FirstLine<'l> {
        let is_space = |b: &u8| matches!(b, b' ' | b'\t');
        let line = line.trim_ascii();
        let end = line.iter().position(is_space).unwrap_or(line.len());
        // The kernel hands over all that stands behind the interpreter as one word.
        let mut found = FirstLine {
            interpreter: &line[..end],
            by_env: None,
            behind: line[end..].trim_ascii(),
        };
        if name(found.interpreter) != b"env" {
            return found;
        }
        // `env -S LANG=C python3 -u` takes the words apart.
        let words: Vec<&[u8]> = match found.behind.starts_with(b"-") {
            true => found.behind.split(is_space).collect(),
            false => vec![found.behind],
        };
        let before = |word: &&[u8]| word.is_empty() || word[0] == b'-' || word.contains(&b'=');
        let mut words = words.into_iter().skip_while(before);
        found.by_env = words.next();
        found.behind = words.next().unwrap_or_default();
        found
    }
}

pub(crate) struct Loaders<'a> {
    tree: &'a Tree,
    /// Library names and where the cache says they are.
    cache: Option<HashMap<Vec<u8>, Vec<Vec<u8>>>>,
    /// Directories the cache will be made from once the system has started.
    promised: Vec<Vec<u8>>,
    /// Those that a unit, a script of the start or a setting names in
    /// `LD_LIBRARY_PATH`.
    told: Vec<Vec<u8>>,
    loaders: RefCell<HashMap<Vec<u8>, Rc<Loader>>>,
    files: RefCell<HashMap<Vec<u8>, Option<Rc<Elf>>>>,
    /// What says where libraries are and could not be read, and why.
    pub unseen: RefCell<Vec<String>>,
}

impl<'a> Loaders<'a> {
    pub fn new(tree: &'a Tree) -> Loaders<'a> {
        const CACHE_MAX: u64 = 64 * 1024 * 1024;
        let mut unseen = Vec::new();
        let cache = tree
            .says(b"/etc/ld.so.cache", CACHE_MAX, &mut unseen)
            .and_then(|bytes| ldcache::read(&bytes));
        // systemd makes the cache at a start where there is none, or where `/usr`
        // is newer than the last start of this system.
        let promised = [
            &b"/usr/lib/systemd/system/ldconfig.service"[..],
            b"/lib/systemd/system/ldconfig.service",
        ]
        .iter()
        .any(|unit| tree.stat(unit).is_some());
        let is_there = tree.stat(b"/etc/ld.so.cache");
        let is_there = is_there.is_some_and(|(_, meta)| meta.size > 0);
        let promised = promised && (!is_there || needs_an_update(tree));
        Loaders {
            tree,
            cache,
            promised: if promised {
                configured(tree, &mut unseen)
            } else {
                Vec::new()
            },
            told: Vec::new(),
            loaders: RefCell::default(),
            files: RefCell::default(),
            unseen: RefCell::new(unseen),
        }
    }

    /// The same with the places that something of the start names for what it
    /// starts.
    pub fn told_by(mut self, startup: &Startup) -> Loaders<'a> {
        let places = startup.in_front.iter().filter(|one| one.is_a_place());
        for one in places {
            let parts = one.parts().into_iter();
            let whole = parts.filter_map(|part| match (part.first(), &one.from) {
                (Some(b'/'), _) => Some(part.to_vec()),
                (_, Some(from)) => Some(join(from, part)),
                _ => None,
            });
            self.told.extend(whole);
        }
        self.told.sort_unstable();
        self.told.dedup();
        self
    }

    /// Why a program that was read from `path` cannot start.
    pub fn cannot_start(&self, path: &[u8], elf: &Elf) -> Option<Cannot> {
        let interpreter = elf.interpreter.as_ref()?;
        if let Some(why) = self.not_an_interpreter(interpreter) {
            return Some(format!("Its interpreter `{}` {why}.", shown(interpreter)).into());
        }
        let loader = self.loader(interpreter, elf);
        // The loader itself is among the libraries, by its own name.
        let mut names: HashSet<Vec<u8>> = HashSet::from([name(interpreter).to_vec()]);
        let mut found: HashMap<Vec<u8>, Rc<Loaded>> = HashMap::new();
        let mut ahead = VecDeque::from([Rc::new(Loaded {
            path: path.to_vec(),
            elf: Rc::new(elf.clone()),
            by: None,
        })]);
        let mut all: Vec<Rc<Loaded>> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        while let Some(loaded) = ahead.pop_front() {
            if loaded.elf.cut {
                tell(&mut self.unseen.borrow_mut(), too_long(&loaded.path));
            }
            for library in &loaded.elf.needed {
                if !names.insert(library.clone()) || loader.has_inside(library) {
                    continue;
                }
                match self.find(library, &loaded, &loader) {
                    Some((path, elf)) => {
                        names.extend(elf.soname.clone());
                        let one = Rc::new(Loaded {
                            path,
                            elf,
                            by: Some(Rc::clone(&loaded)),
                        });
                        found.insert(library.clone(), Rc::clone(&one));
                        ahead.push_back(one);
                    }
                    None => missing.push(self.missing(library, &loaded)),
                }
            }
            all.push(loaded);
        }
        if !missing.is_empty() {
            missing.sort();
            let more = match missing.len() {
                0..=3 => String::new(),
                many => format!(" And {} more are missing.", many - 3),
            };
            missing.truncate(3);
            return Some(Cannot {
                why: format!("{}{more}", missing.join(" ")),
                for_a_library: true,
            });
        }
        if loader.kind == Kind::Musl {
            return None;
        }
        // glibc also asks whether the libraries are recent enough.
        for loaded in &all {
            for wanted in &loaded.elf.wanted {
                let Some(library) = found.get(&wanted.library) else {
                    continue;
                };
                let has_it =
                    |elf: &Elf| elf.offers.is_empty() || elf.offers.contains(&wanted.version);
                // What `LD_LIBRARY_PATH` names comes before what was found.
                let told = || {
                    let mut all = self.told.iter();
                    all.any(|place| {
                        let real = self.tree.resolve(&join(place, &wanted.library));
                        let one = real.ok().and_then(|real| self.library(&real));
                        one.is_some_and(|elf| has_it(&elf))
                    })
                };
                if !has_it(&library.elf) && !told() {
                    let why = format!(
                        "{} the version {} of `{}`, and `{}` does not have it.",
                        needs(loaded),
                        shown(&wanted.version),
                        shown(&wanted.library),
                        shown(&library.path)
                    );
                    return Some(why.into());
                }
            }
        }
        None
    }

    /// What is wrong with the file the kernel starts for another one.
    fn not_an_interpreter(&self, path: &[u8]) -> Option<String> {
        if !path.starts_with(b"/") {
            return Some("is not an absolute path".to_string());
        }
        let real = match self.tree.resolve(path) {
            Ok(real) => real,
            Err(Nowhere::Missing(at)) if at == path => return Some("is not there".to_string()),
            Err(Nowhere::Missing(at)) => {
                return Some(format!("leads to `{}`, which is not there", shown(&at)))
            }
            Err(Nowhere::Loop) => return Some("is a link that leads to itself".to_string()),
            Err(Nowhere::Fault(_)) => return Some("cannot be read".to_string()),
        };
        match self.tree.entry(&real) {
            Ok(meta) if meta.starts() => None,
            Ok(meta) if meta.is_file() => Some("may not be started by anybody".to_string()),
            _ => Some("is not a file".to_string()),
        }
    }

    /// Why a script cannot start, by its first line without the `#!`.
    pub fn script_cannot_start(&self, line: &[u8]) -> Option<String> {
        let first = FirstLine::read(line);
        // `env -S` takes a carriage return for a space.
        let is_split = first.by_env.is_some() && has_word(line, b"-S");
        if line.ends_with(b"\r") && !is_split {
            let then = if first.by_env.is_some() {
                "`env` looks for a program with a carriage return in its name".to_string()
            } else if first.behind.is_empty() {
                "the kernel looks for an interpreter with a carriage return in its name".to_string()
            } else {
                format!(
                    "`{}` is given `{}` with a carriage return behind it",
                    shown(first.interpreter),
                    shown(first.behind)
                )
            };
            return Some(format!(
                "Its first line ends the way Windows ends lines, so {then}."
            ));
        }
        if first.interpreter.is_empty() {
            return Some(
                "Its first line names no interpreter: the kernel does not start it, and only a \
                 shell that is told to reads it."
                    .to_string(),
            );
        }
        if let Some(why) = self.not_an_interpreter(first.interpreter) {
            return Some(format!(
                "Its interpreter `{}` {why}.",
                shown(first.interpreter)
            ));
        }
        if let Some(wanted) = self.lacks(&first) {
            // BusyBox's `env` takes nothing apart.
            let env = self.tree.resolve(first.interpreter).unwrap_or_default();
            let then = match name(&env).starts_with(b"busybox") {
                true => "one word is all that has room there",
                false => "`env -S` takes it apart",
            };
            return Some(match wanted.iter().any(u8::is_ascii_whitespace) {
                true => format!(
                    "Its first line hands `{}` to `env` as one word, and no program is called \
                     so: {then}.",
                    shown(wanted)
                ),
                false => format!(
                    "It is a script for `{}`, which is not there.",
                    shown(wanted)
                ),
            });
        }
        // A shell and its like read the first word that is no option.
        let gone = first.behind.starts_with(b"/") && self.is_missing(first.behind);
        gone.then(|| {
            format!(
                "Its first line has `{}` read `{}`, which is not there.",
                shown(first.by_env.unwrap_or(first.interpreter)),
                shown(first.behind)
            )
        })
    }

    /// The program that `env` looks for, where it is in none of the directories
    /// that everybody's commands are in.
    pub fn lacks<'l>(&self, first: &FirstLine<'l>) -> Option<&'l [u8]> {
        let wanted = first.by_env?;
        let there = match wanted.contains(&b'/') {
            true => self
                .tree
                .stat(wanted)
                .is_some_and(|(_, meta)| meta.starts()),
            false => command(self.tree, wanted).is_some(),
        };
        (!there).then_some(wanted)
    }

    /// Whether nothing is at this path, nor once the system has started.
    fn is_missing(&self, path: &[u8]) -> bool {
        let there = match self.tree.resolve(path) {
            Err(Nowhere::Missing(at)) => made_later(&at),
            Err(Nowhere::Loop) => false,
            Ok(_) | Err(Nowhere::Fault(_)) => true,
        };
        !there && self.tree.stat(path).is_none() && self.tree.unknown_later(path).is_none()
    }

    fn loader(&self, interpreter: &[u8], elf: &Elf) -> Rc<Loader> {
        if let Some(known) = self.loaders.borrow().get(interpreter) {
            return Rc::clone(known);
        }
        let mut unseen = self.unseen.borrow_mut();
        let loader = Rc::new(Loader::read(self.tree, interpreter, elf, &mut unseen));
        self.loaders
            .borrow_mut()
            .insert(interpreter.to_vec(), Rc::clone(&loader));
        loader
    }

    /// The library called `library` that `by` gets.
    fn find(&self, library: &[u8], by: &Rc<Loaded>, loader: &Loader) -> Option<(Vec<u8>, Rc<Elf>)> {
        let main = &first(by).elf;
        // One for another processor is passed over, not a failure.
        let fits = |path: &[u8]| {
            let real = self.tree.resolve(&self.tree.placed(path)?).ok()?;
            let elf = self.library(&real)?;
            let same = (elf.machine, elf.wide, elf.big_endian)
                == (main.machine, main.wide, main.big_endian);
            (same && elf.class == Class::Anywhere).then_some((real, elf))
        };
        if library.contains(&b'/') {
            return filled_in(library, &by.path, &by.elf).and_then(|path| fits(&path));
        }
        let mut directories: Vec<Vec<u8>> = Vec::new();
        let mut add = |from: &Loaded, paths: &Option<Vec<u8>>| {
            let paths = paths.as_deref().unwrap_or_default();
            directories.extend(
                paths
                    .split(|b| *b == b':')
                    .filter_map(|path| filled_in(path, &from.path, &from.elf)),
            );
        };
        // An RPATH counts for everything that is brought in below it, unless
        // the file has the newer RUNPATH, which counts only for its own
        // libraries. musl makes no difference between the two.
        let musl = loader.kind == Kind::Musl;
        let mut above = (musl || by.elf.runpath.is_none()).then_some(by);
        while let Some(one) = above {
            match &one.elf.runpath {
                None => add(one, &one.elf.rpath),
                newer if musl => add(one, newer),
                _ => {}
            }
            above = one.by.as_ref();
        }
        if !musl {
            add(by, &by.elf.runpath);
        }
        if let Some(found) = directories.iter().find_map(|d| fits(&join(d, library))) {
            return Some(found);
        }
        if by.elf.only_named_paths {
            return None;
        }
        let mut promised: &[Vec<u8>] = &[];
        if !musl {
            let cached = self.cache.as_ref().and_then(|cache| cache.get(library));
            if let Some(found) = cached.into_iter().flatten().find_map(|path| fits(path)) {
                return Some(found);
            }
            promised = &self.promised;
        }
        loader
            .directories
            .iter()
            .chain(promised)
            .chain(&self.told)
            .find_map(|directory| fits(&join(directory, library)))
    }

    fn library(&self, real: &[u8]) -> Option<Rc<Elf>> {
        if let Some(known) = self.files.borrow().get(real) {
            return known.clone();
        }
        let read = || {
            let meta = self.tree.entry(real).ok().filter(|meta| meta.is_file())?;
            let file = self.tree.open(real).ok()?;
            let bytes = OnDisk {
                file: &file,
                length: meta.size,
                head: &[],
            };
            let mut magic = [0; 4];
            crate::elf::Bytes::fill(&bytes, 0, &mut magic);
            (&magic == crate::elf::MAGIC)
                .then(|| Elf::read(&bytes).ok().map(Rc::new))
                .flatten()
        };
        let elf = read();
        self.files.borrow_mut().insert(real.to_vec(), elf.clone());
        elf
    }

    fn missing(&self, library: &[u8], by: &Loaded) -> String {
        // The usual case: it is there, and nothing says so.
        let elsewhere: Vec<String> = configured(self.tree, &mut Vec::new())
            .iter()
            .map(|directory| join(directory, library))
            .filter(|path| self.tree.stat(path).is_some())
            .map(|path| shown(&path))
            .collect();
        if !elsewhere.is_empty() {
            return format!(
                "{} {}, which `/etc/ld.so.cache` does not have: run `ldconfig`.",
                needs(by),
                listed(&elsewhere, 1)
            );
        }
        format!(
            "{} the library `{}`, which is in none of the places its loader looks in by itself.",
            needs(by),
            shown(library)
        )
    }
}

/// Whether the last start of this system came before the last change of `/usr`,
/// or there was none: `ConditionNeedsUpdate=/etc`, `systemd.unit(5)`.
fn needs_an_update(tree: &Tree) -> bool {
    let changed = |path: &[u8]| {
        let meta = std::fs::symlink_metadata(tree.outside(path)).ok()?;
        meta.modified().ok()
    };
    match (changed(b"/etc/.updated"), changed(b"/usr")) {
        (Some(last), Some(usr)) => usr > last,
        _ => true,
    }
}

fn has_word(line: &[u8], word: &[u8]) -> bool {
    line.split(u8::is_ascii_whitespace).any(|own| own == word)
}

/// What there is to say of a program whose lists were not read whole.
pub(crate) fn too_long(path: &[u8]) -> String {
    format!(
        "`{}` names more libraries and versions than are read",
        shown(path)
    )
}

/// The program at the beginning.
fn first(loaded: &Rc<Loaded>) -> &Rc<Loaded> {
    let mut one = loaded;
    while let Some(above) = &one.by {
        one = above;
    }
    one
}

fn needs(who: &Loaded) -> String {
    match who.by {
        None => "It needs".to_string(),
        Some(_) => format!("Its library `{}` needs", shown(&who.path)),
    }
}

/// A path as a file writes it, with `$ORIGIN` and the like filled in; `None`
/// when that is no absolute path: it then depends on where somebody happens to
/// be.
pub(crate) fn filled_in(path: &[u8], file: &[u8], elf: &Elf) -> Option<Vec<u8>> {
    let origin = split(file).0;
    let lib: &[u8] = if elf.wide { b"lib64" } else { b"lib" };
    let platform: &[u8] = match elf.machine {
        crate::elf::X86_64 => b"x86_64",
        crate::elf::AARCH64 => b"aarch64",
        crate::elf::ARM => b"v7l",
        _ => b"",
    };
    let known = [
        (&b"$ORIGIN"[..], origin),
        (b"${ORIGIN}", origin),
        (b"$LIB", lib),
        (b"${LIB}", lib),
        (b"$PLATFORM", platform),
        (b"${PLATFORM}", platform),
    ];
    let mut out = Vec::with_capacity(path.len() + origin.len());
    let mut rest = path;
    while let Some((first, after)) = rest.split_first() {
        match known.iter().find(|(name, _)| rest.starts_with(name)) {
            Some((name, value)) => {
                out.extend_from_slice(value);
                rest = &rest[name.len()..];
            }
            None => {
                out.push(*first);
                rest = after;
            }
        }
    }
    out.starts_with(b"/").then_some(out)
}

/// The directories `/etc/ld.so.conf` names.
fn configured(tree: &Tree, unseen: &mut Vec<String>) -> Vec<Vec<u8>> {
    named_in(tree, b"/etc/ld.so.conf", unseen)
        .into_iter()
        .map(|(_, directory)| directory)
        .collect()
}

/// The directories a file of this kind names, and in which file each stands.
pub(crate) fn named_in(
    tree: &Tree,
    start: &[u8],
    unseen: &mut Vec<String>,
) -> Vec<(Vec<u8>, Vec<u8>)> {
    const FILES_MAX: usize = 10_000;
    let mut found = Vec::new();
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    let mut ahead = vec![start.to_vec()];
    while let Some(path) = ahead.pop() {
        if seen.len() > FILES_MAX {
            tell(
                unseen,
                format!("`{}` leads to too many files", shown(start)),
            );
            break;
        }
        if !seen.insert(path.clone()) {
            continue;
        }
        let Some(bytes) = tree.says(&path, 16 * 1024 * 1024, unseen) else {
            continue;
        };
        for line in bytes.split(|b| *b == b'\n') {
            let line = line.split(|b| *b == b'#').next().unwrap_or_default();
            let mut words = line
                .split(u8::is_ascii_whitespace)
                .filter(|word| !word.is_empty());
            let Some(word) = words.next() else {
                continue;
            };
            if word == b"include" {
                for pattern in words {
                    let pattern = match pattern.first() {
                        Some(b'/') => pattern.to_vec(),
                        _ => join(split(&path).0, pattern),
                    };
                    ahead.extend(tree.glob(&pattern, unseen));
                }
                continue;
            }
            // `/usr/lib/old=libc5`: what is behind the sign is history.
            let directory = word.split(|b| *b == b'=').next().unwrap_or_default();
            if directory.starts_with(b"/") {
                found.push((path.clone(), directory.to_vec()));
            }
        }
    }
    found
}

impl Loader {
    fn read(tree: &Tree, interpreter: &[u8], elf: &Elf, unseen: &mut Vec<String>) -> Loader {
        let owned = |paths: &[&[u8]]| paths.iter().map(|path| path.to_vec()).collect();
        if let Some(arch) = name(interpreter).strip_prefix(b"ld-musl-") {
            let named = tree.says(&musl_paths(interpreter, arch), 1024 * 1024, unseen);
            let directories = match named {
                Some(bytes) => bytes
                    .split(|b| matches!(b, b'\n' | b':'))
                    .filter(|path| path.starts_with(b"/"))
                    .map(<[u8]>::to_vec)
                    .collect(),
                None => owned(&[b"/lib", b"/usr/local/lib", b"/usr/lib"]),
            };
            return Loader {
                kind: Kind::Musl,
                directories,
            };
        }
        const LOADER_MAX: u64 = 64 * 1024 * 1024;
        let mut directories = tree
            .says(interpreter, LOADER_MAX, unseen)
            .map_or_else(Vec::new, |bytes| built_in(&bytes));
        if directories.is_empty() {
            directories = if elf.wide {
                owned(&[b"/lib64", b"/usr/lib64", b"/lib", b"/usr/lib"])
            } else {
                owned(&[b"/lib", b"/usr/lib"])
            };
        }
        Loader {
            kind: Kind::Glibc,
            directories,
        }
    }

    /// musl is one file: its parts are asked for by names no file has.
    fn has_inside(&self, library: &[u8]) -> bool {
        let parts = ["c.", "pthread.", "rt.", "m.", "dl.", "util.", "xnet."];
        self.kind == Kind::Musl
            && library
                .strip_prefix(b"lib")
                .is_some_and(|part| parts.iter().any(|name| part.starts_with(name.as_bytes())))
    }
}

/// The file with musl's directories. It stands beside the loader: that of
/// `/opt/x/lib/ld-musl-aarch64.so.1` is `/opt/x/etc/ld-musl-aarch64.path`.
pub(crate) fn musl_paths(interpreter: &[u8], arch: &[u8]) -> Vec<u8> {
    let arch = arch.split(|b| *b == b'.').next().unwrap_or(arch);
    let mut file = join(split(split(interpreter).0).0, b"etc/ld-musl-");
    file.extend_from_slice(arch);
    file.extend_from_slice(b".path");
    file
}

/// The directories glibc's loader has in itself: paths with a slash at their
/// end, one behind the other; the longest such run.
fn built_in(loader: &[u8]) -> Vec<Vec<u8>> {
    let mut best: Vec<&[u8]> = Vec::new();
    let mut run: Vec<&[u8]> = Vec::new();
    for text in loader.split(|b| *b == 0) {
        let path = text.len() > 2
            && text.starts_with(b"/")
            && text.ends_with(b"/")
            && text.iter().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.' | b'+')
            });
        if path {
            run.push(text);
            if run.len() > best.len() {
                best.clone_from(&run);
            }
        } else {
            run.clear();
        }
    }
    best.into_iter()
        .map(|path| path[..path.len() - 1].to_vec())
        .collect()
}
