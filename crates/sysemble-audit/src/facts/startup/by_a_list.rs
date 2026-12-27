//! Scripts that change files by a list. Which files these are, and what gets
//! into them, stands in no command: `sed -i "$line" $file`. It stands in a file
//! that the script is told of and goes through line by line. That is not
//! followed; but what such a list names can be read, and then nobody takes for
//! sure what a named file has in it.

use std::collections::{BTreeMap, BTreeSet};

use super::shell::MARK;
use super::Started;
use crate::facts::start_accounts::Edits;
use crate::text::{listed, shown};
use crate::tree::{name, within, Found, Tree};

/// A list is a short text.
const LIST_MAX: u64 = 256 * 1024;
/// Settings of the kernel begin with one of these.
const OF_THE_KERNEL: &[&str] = &["abi", "dev", "fs", "kernel", "net", "user", "vm"];

/// A script, a list it goes by, and what stands in that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ByAList {
    pub by: Vec<u8>,
    pub list: Vec<u8>,
    /// The files of this system below `/etc`.
    pub files: BTreeSet<Vec<u8>>,
    /// Settings of the kernel, where a file with some is among these:
    /// `net/ipv4/ip_forward`.
    pub settings: BTreeSet<String>,
    /// What else stands in the lines that name each file, in small letters.
    beside: BTreeMap<Vec<u8>, BTreeSet<String>>,
}

impl ByAList {
    /// What the reader of a report has to know.
    pub fn says(&self) -> String {
        let files: Vec<String> = self.files.iter().map(|file| shown(file)).collect();
        format!(
            "`{}` changes files when the system starts by the list in `{}`, and that was not \
             followed; it names {}",
            shown(&self.by),
            shown(&self.list),
            listed(&files, 5)
        )
    }

    /// Whether a line that names one of these files has this word in it, which is
    /// in small letters.
    pub fn speaks_of(&self, word: &str, of: impl Fn(&[u8]) -> bool) -> bool {
        let mut files = self.beside.iter().filter(|(file, _)| of(file));
        files.any(|(_, beside)| beside.contains(word))
    }

    /// Why there is no answer about some things: only this list decides them.
    pub fn decides(&self, about: &[&str]) -> String {
        format!(
            "Nothing but the list in `{}`, by which `{}` changes files at the start, decides \
             about {}; it was not followed, so there is no answer about that.",
            shown(&self.list),
            shown(&self.by),
            listed(about, 8)
        )
    }

    /// The same behind something that is said of one of the files.
    pub fn says_of_a_file(&self) -> String {
        format!(
            " `{}` changes that file at the start, by a list that was not followed.",
            shown(&self.by)
        )
    }
}

/// Whether it changes a file of whose name nothing is known: `echo x >> $file`.
fn changes_what_it_is_told(one: &Started) -> bool {
    let is_open = |word: &[u8]| {
        let mut letters = word.split(|b| *b == MARK).step_by(2).flatten();
        word.starts_with(&[MARK]) && letters.all(|b| *b == b'/')
    };
    let edits = match one.open.first().map(|own| name(own)) {
        Some(b"sed") => one.open.iter().any(|word| Edits::is_in_place(word)),
        Some(b"tee") => true,
        _ => false,
    };
    one.into.iter().any(|into| is_open(into))
        || (edits && one.open.last().is_some_and(|last| is_open(last)))
}

/// The parts of a text that can be names of something.
fn parts(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    let is_of_a_name = |b: &u8| b.is_ascii_alphanumeric() || b"/._-+".contains(b);
    let parts = line.split(move |b| !is_of_a_name(b));
    parts.filter(|part| !part.is_empty())
}

pub(super) fn read(tree: &Tree, started: &[Started]) -> Vec<ByAList> {
    let runs = |one: &&Started| {
        one.as_root && one.root.is_empty() && !one.uncalled && one.when.is_of_the_start()
    };
    let changing = started.iter().filter(runs);
    let changing = changing.filter(|one| changes_what_it_is_told(one));
    let changing: BTreeSet<&[u8]> = changing.map(|one| &one.by[..]).collect();
    if changing.is_empty() {
        return Vec::new();
    }
    // What it is told, and what it asks for itself by its name.
    let mut told: BTreeSet<(&[u8], &[u8])> = BTreeSet::new();
    for one in started.iter().filter(runs) {
        let called = one.program.as_deref();
        for script in called.into_iter().chain([&one.by[..]]) {
            if !changing.contains(script) {
                continue;
            }
            for word in one.words.iter().chain(&one.of_file) {
                let value = word.iter().position(|b| *b == b'=');
                let value = value.map_or(&word[..], |at| &word[at + 1..]);
                if value.starts_with(b"/") && !value.contains(&MARK) {
                    told.insert((script, value));
                }
            }
        }
    }
    let one = |(by, path): (&[u8], &[u8])| {
        let (list, meta) = tree.stat(path)?;
        let can_be = meta.is_file() && meta.size <= LIST_MAX && list != by;
        let Found::There(text) = can_be.then(|| tree.read(&list, LIST_MAX))? else {
            return None;
        };
        if text.starts_with(b"\x7fELF") || text.starts_with(b"#!") {
            return None;
        }
        let lines = text.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
        let lines = lines.filter(|line| !line.starts_with(b"#"));
        let is_one = |part: &&&[u8]| {
            within(part, b"/etc") && tree.stat(part).is_some_and(|(_, meta)| meta.is_file())
        };
        let mut named: BTreeSet<&[u8]> = BTreeSet::new();
        let mut beside: BTreeMap<Vec<u8>, BTreeSet<String>> = BTreeMap::new();
        for line in lines {
            let all: Vec<&[u8]> = parts(line).collect();
            for file in all.iter().filter(is_one) {
                let small = |part: &&[u8]| String::from_utf8_lossy(part).to_ascii_lowercase();
                let its = beside.entry(file.to_vec()).or_default();
                its.extend(all.iter().filter(|part| part != &file).map(small));
            }
            named.extend(all);
        }
        let files: BTreeSet<Vec<u8>> = beside.keys().cloned().collect();
        let of_the_kernel =
            |file: &Vec<u8>| name(file).starts_with(b"sysctl.") || within(file, b"/etc/sysctl.d");
        let mut settings = BTreeSet::new();
        if files.iter().any(of_the_kernel) {
            for part in named.iter().filter(|part| !part.contains(&b'/')) {
                let part = String::from_utf8_lossy(part);
                let begins = part.split_once('.').map(|(first, _)| first);
                if begins.is_some_and(|first| OF_THE_KERNEL.contains(&first)) {
                    settings.insert(part.replace('.', "/"));
                }
            }
        }
        // A list says something of more than one file.
        (files.len() > 1).then(|| ByAList {
            by: by.to_vec(),
            list,
            files,
            settings,
            beside,
        })
    };
    let mut found: Vec<ByAList> = told.into_iter().filter_map(one).collect();
    found.dedup_by(|one, other| (&one.by, &one.list) == (&other.by, &other.list));
    found
}
