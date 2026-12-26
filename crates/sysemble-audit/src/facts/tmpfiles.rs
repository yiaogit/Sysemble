//! What a system makes of its files at every start: a program goes through the
//! lists in `tmpfiles.d`, and each line says what there has to be at a path,
//! whose it is and who may use it. The disk shows one mode, and the running
//! system has another.
//!
//! In which order it does that, and what it leaves alone, is here as
//! `systemd-tmpfiles` 255 does it: tried out, line by line.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::access::{List, Says, State};
use super::accounts::Accounts;
use super::contents::Contents;
use super::loader::command;
use super::start_commands;
use super::startup::Started;
use crate::text::{fits, from_base64, shown};
use crate::tree::{
    in_order, join, order, split, tell, within, Found, Kind, Later, Meta, Then, Tree, Walk,
};

/// Where the lists are. Of those with one name the first counts.
const PLACES: &[&[u8]] = &[
    b"/etc/tmpfiles.d",
    b"/usr/local/lib/tmpfiles.d",
    b"/usr/lib/tmpfiles.d",
    b"/lib/tmpfiles.d",
];
/// Who goes through them. Packages bring such lists also where nobody does.
const READERS: &[&[u8]] = &[b"systemd-tmpfiles", b"opentmpfiles", b"tmpfiles.sh"];
/// What files are copied and linked from when a line does not say it.
const ORIGINALS: &[u8] = b"/usr/share/factory";

/// No system has more of them. What one line can make, or look at, is much more
/// than what it says: so all together look at no more names than this, and what
/// they change takes no more room.
const LINES_MAX: usize = 20_000;
const BYTES_MAX: usize = 16 * 1024 * 1024;
const NAMES_MAX: usize = 1_000_000;
const ROOM_MAX: usize = 256 * 1024 * 1024;
/// No start leaves one entry in more ways than this, one after the other.
const STATES_MAX: usize = 16;
/// The kernel takes no longer path, and systemd writes no longer text.
const PATH_MAX: usize = 4096;
/// What is written into a larger file is not followed.
const WRITTEN_MAX: u64 = 1024 * 1024;

/// Who an entry is to belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Owner {
    name: String,
    /// Only when the line makes the entry.
    if_new: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Mode {
    bits: u32,
    if_new: bool,
    /// Only what somebody may do already, and nothing of setuid and the like
    /// for a file.
    masked: bool,
}

/// One line of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    kind: u8,
    /// `+`: added to what is there, or in the place of it.
    plus: bool,
    /// `=`: in the place of something of another kind.
    replaces: bool,
    /// `?`: only when what the link leads to is there.
    if_there: bool,
    path: Vec<u8>,
    mode: Option<Mode>,
    user: Option<Owner>,
    group: Option<Owner>,
    argument: Vec<u8>,
    /// Nothing in the argument is known only to the running system.
    is_known: bool,
    /// The list it is in.
    by: String,
}

impl Line {
    /// Whether it says what is there, and not only what that is like: of two
    /// such lines for one path the first counts.
    fn says_what(&self) -> bool {
        !matches!(
            self.kind,
            b'z' | b'Z' | b'm' | b'a' | b'A' | b't' | b'T' | b'h' | b'H'
        )
    }

    /// Whether both count, although they say what is there at one path.
    fn goes_with(&self, other: &Line) -> bool {
        let adds = |line: &Line| line.kind == b'w' && line.plus;
        let same_rights =
            (&self.mode, &self.user, &self.group) == (&other.mode, &other.user, &other.group);
        (adds(self) && adds(other)) || (same_rights && self.argument == other.argument)
    }

    /// Whether its path can be a pattern: then it is about what is there when
    /// everything else is made.
    fn of_a_pattern(&self) -> bool {
        !self.says_what() || matches!(self.kind, b'w' | b'e' | b'x' | b'X' | b'r' | b'R')
    }

    fn is_recursive(&self) -> bool {
        matches!(self.kind, b'Z' | b'A')
    }

    /// What it makes a copy of or a link to.
    fn original(&self) -> Vec<u8> {
        match self.argument.is_empty() {
            true => [ORIGINALS, &self.path].concat(),
            false => self.argument.clone(),
        }
    }

    /// What is otherwise at `path`, or below it, once the line was followed, and
    /// what is there then.
    fn makes(&self, tree: &Tree, path: Vec<u8>, ahead: &mut usize) -> Vec<(Vec<u8>, Option<Then>)> {
        let there = tree.entry(&path).ok();
        let mode = self.mode.as_ref().map_or(0o644, |mode| mode.bits);
        let then = match self.kind {
            b'w' if there.is_some_and(|there| there.is_file()) => {
                match tree.read(&path, WRITTEN_MAX) {
                    Found::There(before) if self.plus => {
                        Some(Then::Says([before, self.argument.clone()].concat(), mode))
                    }
                    // What is longer stays from where the text ends.
                    Found::There(before) => {
                        let rest = before.get(self.argument.len()..).unwrap_or_default();
                        Some(Then::Says([&self.argument, rest].concat(), mode))
                    }
                    _ => None,
                }
            }
            // An empty file says nothing, wherever it comes from; and what is
            // there already stays unless the line says otherwise.
            b'f' if self.plus || (there.is_none() && !self.argument.is_empty()) => {
                Some(Then::Says(self.argument.clone(), mode))
            }
            b'L' => {
                let target = self.original();
                let to = led_from(&path, &target);
                let stays =
                    there.is_some() && (!self.plus || tree.link(&path).as_ref() == Some(&target));
                if stays || path == b"/" || (self.if_there && tree.resolve(&to).is_err()) {
                    return Vec::new();
                }
                Some(Then::Link(to))
            }
            b'C' if self.is_known => return self.copies(tree, path, ahead),
            // Of what is not known; into a directory that is there it is
            // copied like above.
            b'C' if there.is_none() || self.fills(tree, &path) => None,
            // Only an empty one.
            b'r' if !tree.list(&path).is_empty() => return Vec::new(),
            b'r' | b'R' | b'D' if there.is_some() => (path != b"/").then_some(Then::Gone),
            _ => return Vec::new(),
        };
        vec![(path, then.filter(|_| self.is_known))]
    }

    /// Whether a directory that is there gets what is missing in it: when it is
    /// empty, or the line says so.
    fn fills(&self, tree: &Tree, path: &[u8]) -> bool {
        tree.directory(path).is_some() && (self.plus || tree.list(path).is_empty())
    }

    /// What a copy adds, down through the directories that are there already.
    fn copies(
        &self,
        tree: &Tree,
        path: Vec<u8>,
        ahead: &mut usize,
    ) -> Vec<(Vec<u8>, Option<Then>)> {
        let mut made = Vec::new();
        let mut next = vec![(self.original(), path)];
        while let Some((from, to)) = next.pop().filter(|_| *ahead > 0) {
            *ahead -= 1;
            let original = tree.placed(&from).filter(|from| tree.entry(from).is_ok());
            let Some(original) = original else {
                continue;
            };
            if tree.entry(&to).is_err() {
                let then = match tree.link(&original) {
                    Some(target) => Then::Link(led_from(&to, &target)),
                    None => Then::Copy(from),
                };
                made.push((to, Some(then)));
                continue;
            }
            if tree.directory(&from).is_some() && self.fills(tree, &to) {
                let names = tree.list(&from);
                *ahead = ahead.saturating_sub(names.len());
                next.extend(
                    names
                        .iter()
                        .map(|name| (join(&from, name), join(&to, name))),
                );
            }
        }
        made
    }
}

/// Whether one of these is at this path, above it or below it.
fn is_near(all: &BTreeSet<Vec<u8>>, path: &[u8]) -> bool {
    let mut above = path;
    while !all.contains(above) {
        if above.len() <= 1 {
            let below = [path, b"/"].concat();
            let next = all.range(below.clone()..).next();
            return next.is_some_and(|next| next.starts_with(&below));
        }
        above = split(above).0;
    }
    true
}

/// The path a link at `path` leads to that says `target`. The directory of the
/// link need not be there yet, so what leads out of it is followed here.
fn led_from(path: &[u8], mut target: &[u8]) -> Vec<u8> {
    if target.starts_with(b"/") {
        return target.to_vec();
    }
    let mut directory = split(path).0;
    while let Some(rest) = target.strip_prefix(b"../") {
        (directory, target) = (split(directory).0, rest);
    }
    join(directory, target)
}

/// The lines about one path, in the order they are gone through.
#[derive(Debug)]
struct About {
    path: Vec<u8>,
    of_a_pattern: bool,
    lines: Vec<Line>,
}

impl About {
    /// The lines that count: those the program can read, and of those that say
    /// what is there the first.
    fn lines(&self, accounts: &Accounts) -> Vec<Change<'_>> {
        let mut found: Vec<Change> = Vec::new();
        let mut first: Option<&Line> = None;
        for line in &self.lines {
            let Some(change) = Change::of(line, accounts) else {
                continue;
            };
            if line.says_what() {
                if first.is_some_and(|first| !first.goes_with(line)) {
                    continue;
                }
                first = first.or(Some(line));
            }
            found.push(change);
        }
        // What is there first, then what it is like, by the letter.
        found.sort_by_key(|change| (!change.line.says_what(), change.line.kind));
        found
    }
}

/// All lists of a system.
#[derive(Debug, Default)]
pub(crate) struct Lists {
    about: Vec<About>,
    /// Lines nobody can follow from the disk, and why.
    unseen: Vec<String>,
    /// Whole trees that lie over parts of this one then.
    pub laid_over: Vec<String>,
}

/// An entry that is otherwise once the system has started.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Made {
    pub(super) path: Vec<u8>,
    pub(super) meta: Meta,
    pub(super) list: Option<List>,
    reachable: bool,
    /// Its number in the walk; a new one has none.
    index: Option<usize>,
    by: String,
    /// Of a command that made it so: what that does.
    says: Option<Arc<Says>>,
    /// The directory it does that to, when this is what everybody gets to by it.
    door: Option<Vec<u8>>,
}

impl Made {
    pub fn state(&self) -> State<'_> {
        State {
            path: &self.path,
            meta: self.meta,
            reachable: self.reachable,
            index: self.index,
            by: Some(&self.by),
            says: self
                .says
                .as_deref()
                .map(|says| (says, self.door.as_deref())),
            list: self.list.as_ref().map(std::borrow::Cow::Borrowed),
            unread: None,
        }
    }
}

/// All of these, in the order of the walk. One that commands of the start
/// change is there as each of them leaves it, after what the lists make of it.
#[derive(Debug, Default)]
pub(crate) struct AtStart {
    made: BTreeMap<Vec<u8>, Vec<Made>>,
    pub unseen: Vec<String>,
    /// Whole trees that lie over parts of this one then.
    pub laid_over: Vec<String>,
    /// What commands of the start do that cannot be followed. Ordinary systems
    /// have such, so it takes no answer away.
    pub not_followed: Vec<String>,
}

impl AtStart {
    pub fn iter(&self) -> impl Iterator<Item = &Made> {
        self.made.values().flatten()
    }

    pub fn of(&self, path: &[u8]) -> impl Iterator<Item = &Made> {
        self.made.get(&key(path)).into_iter().flatten()
    }
}

/// Sorts like the walk goes.
fn key(path: &[u8]) -> Vec<u8> {
    in_order(path).collect()
}

/// The first six words of a line, the way systemd reads them, and what is left.
fn first_words(line: &[u8]) -> (Vec<Vec<u8>>, Vec<u8>) {
    let mut words: Vec<Vec<u8>> = Vec::new();
    let mut at = 0;
    while words.len() < 6 {
        at += line[at..]
            .iter()
            .take_while(|b| b.is_ascii_whitespace())
            .count();
        if at == line.len() {
            break;
        }
        let (mut word, mut quote) = (Vec::new(), None);
        while let Some(byte) = line.get(at) {
            at += 1;
            match (quote, byte) {
                (_, b'\\') => word.extend(unescaped(line, &mut at)),
                (Some(sign), byte) if sign == *byte => quote = None,
                (None, b'"' | b'\'') => quote = Some(*byte),
                (None, byte) if byte.is_ascii_whitespace() => break,
                (_, byte) => word.push(*byte),
            }
        }
        words.push(word);
    }
    (words, line[at..].trim_ascii().to_vec())
}

/// A text with the bytes such signs in it stand for; `None` with one that the
/// program does not take, or that is not known here.
fn without_escapes(text: &[u8]) -> Option<Vec<u8>> {
    let (mut out, mut at) = (Vec::new(), 0);
    while let Some(byte) = text.get(at) {
        at += 1;
        if *byte != b'\\' {
            out.push(*byte);
            continue;
        }
        text.get(at)
            .filter(|sign| b"\\\"'abfnrstvx0123".contains(sign))?;
        out.push(unescaped(text, &mut at).filter(|byte| *byte != 0)?);
    }
    Some(out)
}

/// The byte that stands behind a `\`, as in C.
fn unescaped(line: &[u8], at: &mut usize) -> Option<u8> {
    let sign = *line.get(*at)?;
    let (digits, base) = match sign {
        b'x' => (2, 16),
        b'0'..=b'3' => (3, 8),
        _ => {
            *at += 1;
            return Some(match sign {
                b'a' => 0x07,
                b'b' => 0x08,
                b'f' => 0x0c,
                b'n' => b'\n',
                b'r' => b'\r',
                b's' => b' ',
                b't' => b'\t',
                b'v' => 0x0b,
                other => other,
            });
        }
    };
    *at += usize::from(base == 16);
    let text = std::str::from_utf8(line.get(*at..*at + digits)?).ok()?;
    *at += digits;
    u8::from_str_radix(text, base).ok()
}

/// A path with what the system puts in the place of `%h` and the like. What
/// has a name only the running system knows stays as it is written: nothing on
/// this disk is called that. `Err` is what the disk could tell and does not.
fn filled_in(path: &[u8], machine: Option<&[u8]>) -> Result<Vec<u8>, char> {
    let mut out = Vec::new();
    let mut bytes = path.iter();
    while let Some(byte) = bytes.next().filter(|_| out.len() <= PATH_MAX) {
        if *byte != b'%' {
            out.push(*byte);
            continue;
        }
        let Some(letter) = bytes.next() else {
            out.push(b'%');
            break;
        };
        let known: &[u8] = match letter {
            b'%' => b"%",
            b't' => b"/run",
            b'S' => b"/var/lib",
            b'C' => b"/var/cache",
            b'L' => b"/var/log",
            b'T' => b"/tmp",
            b'V' => b"/var/tmp",
            b'h' => b"/root",
            b'u' | b'g' => b"root",
            b'U' | b'G' => b"0",
            // Another one with every start, and one that is made at the first.
            b'b' => b"%b",
            b'm' => machine.unwrap_or(b"%m"),
            other if other.is_ascii_alphanumeric() => return Err(char::from(*other)),
            // It stands for itself.
            other => &[b'%', *other],
        };
        out.extend_from_slice(known);
    }
    Ok(out)
}

/// `/a//b/` as `/a/b`; `None` when it is no path the program takes.
fn plain(path: &[u8]) -> Option<Vec<u8>> {
    if path.len() > PATH_MAX {
        return None;
    }
    let parts: Vec<&[u8]> = path
        .strip_prefix(b"/")?
        .split(|b| *b == b'/')
        .filter(|part| !part.is_empty() && *part != b".")
        .collect();
    let mut plain = vec![b'/'];
    plain.extend(parts.join(&b'/'));
    (!parts.contains(&&b".."[..]) && !plain.contains(&0)).then_some(plain)
}

/// The number the system calls itself by, when it has one already.
fn machine(tree: &Tree) -> Option<Vec<u8>> {
    let Found::There(bytes) = tree.read(b"/etc/machine-id", PATH_MAX as u64) else {
        return None;
    };
    let id = bytes.trim_ascii().to_vec();
    (id.len() == 32 && id.iter().all(u8::is_ascii_hexdigit)).then_some(id)
}

impl Line {
    fn read(
        by: &str,
        text: &[u8],
        machine: Option<&[u8]>,
        unseen: &mut Vec<String>,
    ) -> Option<Line> {
        let (words, argument) = first_words(text);
        let mut words = words.into_iter();
        let kind = words.next()?;
        let (kind, marks) = kind.split_first()?;
        // Those count only with something that whoever starts the machine gives
        // to it (`^`), and when a package is taken away (`$`).
        if marks.iter().any(|mark| matches!(mark, b'^' | b'$')) {
            return None;
        }
        let path = words.next()?;
        let path = match filled_in(&path, machine) {
            Ok(path) => plain(&path)?,
            Err(letter) => {
                let says = format!(
                    "`{by}` changes `{}` at every start, and what `%{letter}` stands for is not \
                     known",
                    shown(&path)
                );
                tell(unseen, says);
                return None;
            }
        };
        let mut rest = words.map(|word| {
            let text = String::from_utf8_lossy(&word).into_owned();
            Some(text).filter(|text| !text.is_empty() && text != "-")
        });
        let mode = match rest.next().flatten() {
            None => None,
            Some(text) => {
                let digits = text.trim_start_matches([':', '~']);
                let marks = &text[..text.len() - digits.len()];
                let bits = u32::from_str_radix(digits, 8).ok();
                Some(Mode {
                    bits: bits.filter(|bits| *bits <= 0o7777 && !digits.starts_with('+'))?,
                    if_new: marks.contains(':'),
                    masked: marks.contains('~'),
                })
            }
        };
        let mut owner = || {
            rest.next().flatten().map(|text| Owner {
                if_new: text.starts_with(':'),
                name: text.strip_prefix(':').unwrap_or(&text).to_string(),
            })
        };
        let (user, group) = (owner(), owner());
        let argument = if argument == b"-" {
            Vec::new()
        } else {
            argument
        };
        if *kind == b'w' && argument.is_empty() {
            return None;
        }
        let (mut argument, mut is_known) = (argument, true);
        if matches!(kind, b'f' | b'F' | b'w' | b'C' | b'L') {
            let text = without_escapes(&argument);
            let text = text.and_then(|text| filled_in(&text, machine).ok());
            match text.filter(|text| text.len() < PATH_MAX) {
                Some(text) if marks.contains(&b'~') => {
                    argument = from_base64(&text);
                }
                Some(text) => argument = text,
                None => is_known = false,
            }
        }
        // The program takes no other place to copy from.
        if *kind == b'C' && !matches!(argument.first(), None | Some(b'/')) {
            return None;
        }
        Some(Line {
            // `F` is an older name for `f+`.
            kind: if *kind == b'F' { b'f' } else { *kind },
            plus: *kind == b'F' || marks.contains(&b'+'),
            replaces: marks.contains(&b'='),
            if_there: marks.contains(&b'?'),
            path,
            mode,
            user,
            group,
            argument,
            is_known,
            by: by.to_string(),
        })
    }
}

impl Lists {
    pub fn read(tree: &Tree) -> Lists {
        let mut lists = Lists::default();
        if !READERS.iter().any(|name| command(tree, name).is_some()) {
            return lists;
        }
        // The lines about patterns are kept apart from the others.
        let mut known: BTreeMap<(bool, Vec<u8>), usize> = BTreeMap::new();
        let machine = machine(tree);
        let (mut count, mut left) = (0, BYTES_MAX);
        for file in tree.first_of_each_name(PLACES, b".conf") {
            let Some(bytes) = tree.says(&file, left as u64, &mut lists.unseen) else {
                continue;
            };
            left -= bytes.len();
            let by = shown(&file);
            for text in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
                if matches!(text.first(), None | Some(b'#')) {
                    continue;
                }
                count += 1;
                if count > LINES_MAX {
                    let says =
                        format!("only the first {LINES_MAX} lines of `tmpfiles.d` were read");
                    tell(&mut lists.unseen, says);
                    break;
                }
                let line = Line::read(&by, text, machine.as_deref(), &mut lists.unseen);
                if let Some(line) = line {
                    lists.add(line, &mut known);
                }
            }
        }
        lists.sort();
        lists
    }

    fn add(&mut self, line: Line, known: &mut BTreeMap<(bool, Vec<u8>), usize>) {
        let of_a_pattern = line.of_a_pattern();
        let new = self.about.len();
        let at = *known
            .entry((of_a_pattern, line.path.clone()))
            .or_insert(new);
        if at == new {
            self.about.push(About {
                path: line.path.clone(),
                of_a_pattern,
                lines: Vec::new(),
            });
        }
        self.about[at].lines.push(line);
    }

    /// What makes something goes before what is about patterns, and in either
    /// what is about a directory before what is about something below it.
    fn sort(&mut self) {
        let path = |at: usize| &self.about[at].path[..];
        let mut by_path: Vec<usize> = (0..self.about.len()).collect();
        by_path.sort_by(|a, b| {
            let kind = |at: &usize| self.about[*at].of_a_pattern;
            order(path(*a), path(*b)).then_with(|| kind(a).cmp(&kind(b)))
        });
        let mut above: Vec<Option<usize>> = vec![None; self.about.len()];
        let mut open: Vec<usize> = Vec::new();
        for at in by_path {
            while open.last().is_some_and(|top| !within(path(at), path(*top))) {
                open.pop();
            }
            match open.last() {
                Some(top) if path(*top) == path(at) => {
                    above[at] = above[*top];
                }
                top => {
                    above[at] = top.copied();
                    open.push(at);
                }
            }
        }
        let mut order: Vec<usize> = Vec::new();
        let mut done = vec![false; self.about.len()];
        for kind in [false, true] {
            for (start, about) in self.about.iter().enumerate() {
                if about.of_a_pattern != kind {
                    continue;
                }
                let first = order.len();
                let mut next = Some(start);
                while let Some(at) = next.filter(|at| !done[*at]) {
                    done[at] = true;
                    order.push(at);
                    next = above[at];
                }
                order[first..].reverse();
            }
        }
        let mut all: Vec<Option<About>> = self.about.drain(..).map(Some).collect();
        self.about = order.into_iter().filter_map(|at| all[at].take()).collect();
    }

    fn lines(&self) -> impl Iterator<Item = &Line> {
        self.about.iter().flat_map(|about| &about.lines)
    }

    /// What is written at every start to files of the kernel below `place`: the
    /// rest of the path, the text where it is known, and the list that says so.
    pub fn written_to<'a>(
        &'a self,
        place: &'a [u8],
    ) -> impl Iterator<Item = (&'a [u8], Option<&'a [u8]>, &'a str)> {
        let lines = self.lines().filter(|line| line.kind == b'w');
        lines.filter_map(move |line| {
            let text = line.is_known.then_some(line.argument.trim_ascii());
            Some((line.path.strip_prefix(place)?, text, line.by.as_str()))
        })
    }

    /// The files that say something else from the start on, or are there only
    /// then, by where they are.
    pub fn written(&self, tree: &Tree) -> BTreeMap<Vec<u8>, Later> {
        let mut written: BTreeMap<Vec<u8>, Later> = BTreeMap::new();
        let mut ahead = NAMES_MAX;
        let mut made: BTreeSet<Vec<u8>> = BTreeSet::new();
        for line in self.lines() {
            let what = match line.kind {
                b'w' => "is written to",
                b'f' | b'C' | b'L' => "is made",
                b'r' | b'R' | b'D' => "is taken away",
                _ => continue,
            };
            let paths = match line.of_a_pattern() {
                true => places(tree, line, &mut ahead, &mut Vec::new()),
                false => tree.place_to_be(&line.path).into_iter().collect(),
            };
            if line.kind == b'w' {
                // In what another line makes there is more than that one says.
                let patterns = without_braces(&line.path);
                ahead = ahead.saturating_sub(written.len().saturating_mul(patterns.len()));
                let made = written.iter_mut().filter(|_| ahead > 0);
                for (path, later) in made {
                    if patterns.iter().any(|pattern| is_like(pattern, path)) {
                        later.then = None;
                    }
                }
            }
            if matches!(line.kind, b'f' | b'C' | b'L') {
                made.extend(paths.iter().cloned());
            }
            for path in paths {
                for (path, then) in line.makes(tree, path, &mut ahead) {
                    let by = &line.by;
                    written.entry(path).or_insert_with(|| Later {
                        why: format!(
                            "{what} at every start (`{by}`): what is on the disk is not what the \
                             system finds there"
                        ),
                        by: by.clone(),
                        then,
                    });
                }
            }
        }
        // What is taken away goes before anything is made: it may be made anew.
        for (path, later) in &mut written {
            if later.then == Some(Then::Gone) && is_near(&made, path) {
                later.then = None;
            }
        }
        // Too much to follow: then nothing of it is known.
        if ahead == 0 {
            written.values_mut().for_each(|later| later.then = None);
        }
        written
    }

    /// What the lines make of the entries they are about, and after them the
    /// commands that run when the system starts.
    pub fn followed(
        self,
        tree: &Tree,
        walk: &Walk,
        contents: &Contents,
        accounts: &Accounts,
        started: &[Started],
    ) -> AtStart {
        let mut work = Work {
            tree,
            walk,
            contents,
            accounts,
            ahead: NAMES_MAX,
            room: ROOM_MAX,
            made: BTreeMap::new(),
            unseen: Vec::new(),
        };
        for about in &self.about {
            for change in about.lines(accounts) {
                work.follow(&change);
            }
        }
        let not_followed = start_commands::follow(&mut work, started);
        if work.ahead == 0 || work.room == 0 {
            let says = "what is changed at every start is too much to follow";
            tell(&mut work.unseen, says.to_string());
        }
        work.close();
        work.unseen.extend(self.unseen);
        AtStart {
            made: work.made,
            unseen: work.unseen,
            laid_over: self.laid_over,
            not_followed: not_followed.into_iter().collect(),
        }
    }
}

/// `/a/{b,c}` as `/a/b` and `/a/c`, no more than a few.
pub(super) fn without_braces(path: &[u8]) -> Vec<Vec<u8>> {
    const MANY: usize = 1000;
    let (mut done, mut ahead) = (Vec::new(), vec![path.to_vec()]);
    while let Some(path) = ahead.pop() {
        let close = path.iter().position(|b| *b == b'}');
        let open = close.and_then(|close| path[..close].iter().rposition(|b| *b == b'{'));
        let (Some(open), Some(close)) = (open, close) else {
            done.push(path);
            continue;
        };
        let parts: Vec<&[u8]> = path[open + 1..close].split(|b| *b == b',').collect();
        if parts.len() < 2 || done.len() + ahead.len() + parts.len() > MANY {
            done.push(path);
            continue;
        }
        for part in parts.into_iter().rev() {
            ahead.push([&path[..open], part, &path[close + 1..]].concat());
        }
    }
    done
}

/// Where the entries are that a line about a pattern is about. Some follow the
/// last link too.
fn places(
    tree: &Tree,
    line: &Line,
    ahead: &mut usize,
    unseen: &mut Vec<String>,
) -> BTreeSet<Vec<u8>> {
    let follows = matches!(line.kind, b'w' | b'e');
    let mut found = BTreeSet::new();
    for path in without_braces(&line.path) {
        if *ahead == 0 {
            break;
        }
        for path in tree.glob_while(&path, ahead, unseen) {
            let place = match follows {
                true => tree.resolve(&path).ok(),
                false => tree.placed(&path),
            };
            found.extend(place);
        }
    }
    found
}

pub(super) struct Work<'a> {
    pub tree: &'a Tree,
    walk: &'a Walk,
    contents: &'a Contents,
    pub accounts: &'a Accounts,
    /// How many names may still be looked at, and how much room there is.
    pub ahead: usize,
    room: usize,
    made: BTreeMap<Vec<u8>, Vec<Made>>,
    unseen: Vec<String>,
}

impl Work<'_> {
    fn follow(&mut self, change: &Change) {
        let line = change.line;
        // Those cannot give anybody a right: an attribute of a `t` line has no
        // zero byte in it, and the kernel's lists and capabilities have.
        let gives_none = matches!(
            line.kind,
            b't' | b'T' | b'h' | b'H' | b'x' | b'X' | b'r' | b'R'
        );
        if gives_none || self.ahead == 0 || self.room == 0 {
            return;
        }
        if !line.of_a_pattern() {
            self.make(change);
            return;
        }
        let mut places = places(self.tree, line, &mut self.ahead, &mut self.unseen);
        // What other lines make is there by now.
        for pattern in without_braces(&line.path) {
            places.extend(self.new_like(&pattern));
        }
        for place in places {
            self.change_at(&place, change);
        }
    }

    /// What is made by now that is not on the disk, and fits a pattern.
    pub fn new_like(&mut self, pattern: &[u8]) -> Vec<Vec<u8>> {
        self.looked_at(self.made.len());
        let last = self.made.values().filter_map(|states| states.last());
        let new = last.filter(|made| made.index.is_none() && is_like(pattern, &made.path));
        new.map(|made| made.path.clone()).collect()
    }

    /// What is at a path so far.
    pub fn so_far(&self, path: &[u8]) -> Option<Made> {
        let made = self.made.get(&key(path)).and_then(|states| states.last());
        made.cloned().or_else(|| {
            let index = self.walk.find(path)?;
            let entry = &self.walk.entries[index];
            Some(Made {
                path: path.to_vec(),
                meta: entry.meta,
                list: self.contents.lists.get(&index).cloned(),
                reachable: entry.reachable,
                index: Some(index),
                by: String::new(),
                says: None,
                door: None,
            })
        })
    }

    /// A line leaves an entry like this.
    fn put(&mut self, mut made: Made, line: &Line) {
        made.by = line.by.clone();
        if self.has_room_for(&made) {
            self.made.insert(key(&made.path), vec![made]);
        }
    }

    /// A command does: what was there before need not be over.
    pub fn add(&mut self, mut made: Made, by: &str, says: &Arc<Says>) {
        (made.by, made.says) = (by.to_string(), Some(Arc::clone(says)));
        if self.has_room_for(&made) {
            let states = self.made.entry(key(&made.path)).or_default();
            states.truncate(STATES_MAX - 1);
            states.push(made);
        }
    }

    fn has_room_for(&mut self, made: &Made) -> bool {
        let takes = 2 * made.path.len() + made.by.len() + std::mem::size_of::<Made>();
        self.room = self.room.saturating_sub(takes);
        self.room > 0
    }

    pub fn looked_at(&mut self, names: usize) {
        self.ahead = self.ahead.saturating_sub(names);
    }

    /// A line about what is there.
    fn change_at(&mut self, place: &[u8], change: &Change) {
        let Some(mut made) = self.so_far(place) else {
            return;
        };
        let line = change.line;
        let fits = match line.kind {
            b'e' => made.meta.is_directory(),
            b'w' => made.meta.is_file(),
            _ => true,
        };
        // The recursive lines are followed wherever they lead.
        let last = match line.kind {
            b'w' => split(place).0,
            _ => place,
        };
        if !fits || !(line.is_recursive() || self.is_trusted(last)) {
            return;
        }
        // A long access list is work for every entry.
        let work = 1 + line.argument.len() / 16;
        self.looked_at(work);
        if change.applied(&mut made, false, self.accounts) {
            self.put(made, line);
        }
        if !line.is_recursive() {
            return;
        }
        for path in self.below(place) {
            self.looked_at(work);
            if self.ahead == 0 {
                return;
            }
            if let Some(mut made) = self.so_far(&path) {
                if change.applied(&mut made, false, self.accounts) {
                    self.put(made, line);
                }
            }
        }
    }

    /// Whether the program goes this way: not from what belongs to somebody to
    /// what is not his, for he could have put a link there.
    fn is_trusted(&self, path: &[u8]) -> bool {
        // What is missing on the way is made, and is root's.
        let owner = |path: &[u8]| self.so_far(path).map_or(0, |made| made.meta.uid);
        let mut below = path;
        while below.len() > 1 {
            let above = split(below).0;
            if ![0, owner(below)].contains(&owner(above)) {
                return false;
            }
            below = above;
        }
        true
    }

    /// Everything below a directory, on the disk and made so far.
    pub fn below(&mut self, directory: &[u8]) -> Vec<Vec<u8>> {
        let mut found: Vec<Vec<u8>> = Vec::new();
        let first = self.walk.find(directory).map_or(usize::MAX, |at| at + 1);
        let entries = self.walk.entries.get(first..).unwrap_or_default();
        let entries = entries.iter().map(|entry| &entry.path);
        found.extend(
            entries
                .take_while(|path| within(path, directory))
                .take(self.ahead + 1)
                .cloned(),
        );
        let made = self.made.range(key(directory)..);
        let made = made.filter_map(|(_, states)| states.last());
        let new = made.take_while(|made| within(&made.path, directory));
        found.extend(
            new.filter(|made| made.index.is_none() && made.path != directory)
                .map(|made| made.path.clone()),
        );
        self.looked_at(found.len());
        found
    }

    /// A line that says what there is to be at a path.
    fn make(&mut self, change: &Change) {
        let line = change.line;
        let (kind, usual) = match line.kind {
            b'f' => (Kind::File, 0o644),
            b'd' | b'D' | b'v' | b'q' | b'Q' => (Kind::Directory, 0o755),
            b'p' => (Kind::Pipe, 0o644),
            b'c' => (Kind::Character, 0o644),
            b'b' => (Kind::Block, 0o644),
            // Whatever it is copied from.
            b'C' => (Kind::File, 0o644),
            b'L' => (Kind::Link, 0o777),
            _ => return,
        };
        let Some(place) = self.tree.place_to_be(&line.path) else {
            return;
        };
        if is_the_kernels(&place) {
            return;
        }
        for directory in self.missing_above(&place) {
            self.put(self.new_one(&directory, Kind::Directory, 0o755), line);
        }
        if !self.is_trusted(split(&place).0) {
            return;
        }
        let there = self.so_far(&place);
        if line.kind == b'C' {
            self.copy(place, there, change);
            return;
        }
        if let Some(mut there) = there {
            if there.meta.kind == kind {
                if change.applied(&mut there, false, self.accounts) {
                    self.put(there, line);
                }
                return;
            }
            let a_node = matches!(line.kind, b'p' | b'c' | b'b');
            if !(line.replaces || (line.plus && a_node)) {
                return;
            }
        }
        let mode = line.mode.as_ref().map_or(usual, |mode| mode.bits);
        let mut new = self.new_one(&place, kind, mode);
        new.meta.stands_for = device(&line.argument);
        change.applied(&mut new, true, self.accounts);
        self.put(new, line);
    }

    /// The directories that are not there yet on the way to a path, the first
    /// one first: they are made too.
    pub fn missing_above(&mut self, path: &[u8]) -> Vec<Vec<u8>> {
        let (mut above, mut missing) = (split(path).0, Vec::new());
        while above.len() > 1 && self.so_far(above).is_none() {
            missing.push(above.to_vec());
            above = split(above).0;
        }
        self.looked_at(missing.len());
        missing.reverse();
        missing
    }

    /// Something that is not on the disk, and is root's. The kernel gives it the
    /// group of a directory that is marked so. Such a directory can also have an
    /// access list for what is made in it: that is not followed here.
    pub fn new_one(&self, path: &[u8], kind: Kind, mode: u32) -> Made {
        let above = self.so_far(split(path).0).map(|above| above.meta);
        let marked = above.filter(|above| above.mode & 0o2000 != 0);
        Made {
            path: path.to_vec(),
            meta: Meta {
                kind,
                mode,
                uid: 0,
                gid: marked.map_or(0, |above| above.gid),
                size: 0,
                links: 1,
                place: (0, 0),
                stands_for: 0,
            },
            list: None,
            reachable: true,
            index: None,
            by: String::new(),
            says: None,
            door: None,
        }
    }

    /// A file or a whole tree that is copied from somewhere else on the disk,
    /// but for its access lists. What is there already of the same kind stays,
    /// and gets the rights of the line.
    fn copy(&mut self, place: Vec<u8>, there: Option<Made>, change: &Change) {
        let line = change.line;
        // Where something is already, the kind of what a link leads to counts;
        // otherwise the link itself is copied.
        let from = match &there {
            Some(_) => self.tree.resolve(&line.original()).ok(),
            None => self.tree.placed(&line.original()),
        };
        let from = from.and_then(|from| self.so_far(&from));
        let Some(from) = from.filter(|from| from.meta.kind != Kind::Link) else {
            return;
        };
        let is_new = there.is_none();
        let fills = is_new || line.plus || self.below(&place).is_empty();
        let mut top = there.unwrap_or_else(|| Made {
            meta: from.meta,
            ..self.new_one(&place, from.meta.kind, 0)
        });
        if top.meta.kind != from.meta.kind {
            return;
        }
        let below = match fills && from.meta.is_directory() {
            true => self.below(&from.path),
            false => Vec::new(),
        };
        if change.applied(&mut top, true, self.accounts) || is_new {
            self.put(top, line);
        }
        for path in below {
            let to = [&place, &path[from.path.len()..]].concat();
            if !is_new && self.so_far(&to).is_some() {
                continue;
            }
            if let Some(mut one) = self.so_far(&path) {
                one.path = to;
                (one.index, one.list) = (None, None);
                one.meta.uid = change.uid.map_or(one.meta.uid, |(uid, _)| uid);
                one.meta.gid = change.gid.map_or(one.meta.gid, |(gid, _)| gid);
                self.put(one, line);
            }
        }
    }

    /// Leave only what is otherwise than on the disk, and find out what
    /// everybody gets to now.
    fn close(&mut self) {
        let mut doors = Doors {
            work: self,
            entered: HashMap::new(),
        };
        let mut lets_into = |path: &[u8]| doors.lets_into(split(path).0);
        let made = self.made.values().map(|made| lets_into(&made[0].path));
        let made: Vec<bool> = made.collect();
        let opened = self.made.values().flatten().any(|made| {
            let before = made.index.map(|at| self.walk.entries[at].meta.mode);
            before.is_some_and(|mode| mode & 0o001 == 0) && made.meta.mode & 0o001 != 0
        });
        let mut reached = Vec::new();
        let closed = self.walk.entries.iter().enumerate();
        let closed = closed.filter(|(_, entry)| opened && !entry.reachable);
        for (index, entry) in closed {
            if self.made.contains_key(&key(&entry.path)) || !lets_into(&entry.path) {
                continue;
            }
            // The nearest one above that is otherwise has opened it.
            let mut above = &entry.path[..];
            while above.len() > 1 {
                above = split(above).0;
                let doors = self.made.get(&key(above));
                let mut doors = doors.into_iter().flatten().rev();
                if let Some(door) = doors.find(|door| door.meta.mode & 0o001 != 0) {
                    reached.push(Made {
                        path: entry.path.clone(),
                        meta: entry.meta,
                        list: self.contents.lists.get(&index).cloned(),
                        reachable: true,
                        index: Some(index),
                        by: door.by.clone(),
                        says: door.says.clone(),
                        door: Some(above.to_vec()),
                    });
                    break;
                }
            }
        }
        for (states, reachable) in self.made.values_mut().zip(made) {
            states.iter_mut().for_each(|one| one.reachable = reachable);
        }
        let new = reached
            .into_iter()
            .map(|made| (key(&made.path), vec![made]));
        self.made.extend(new);
        let (walk, contents) = (self.walk, self.contents);
        self.made.retain(|_, states| {
            states.retain(|made| {
                made.index.is_none_or(|index| {
                    let entry = &walk.entries[index];
                    let same = entry.meta == made.meta
                        && contents.lists.get(&index) == made.list.as_ref()
                        && (entry.reachable || !made.reachable);
                    !same
                })
            });
            !states.is_empty()
        });
    }

    /// Whether everybody gets into a directory: as it is left by the lists, or
    /// by any of the commands after them.
    fn is_open(&self, directory: &[u8]) -> bool {
        let made = self.made.get(&key(directory));
        let mut modes: Vec<u32> = made
            .into_iter()
            .flatten()
            .map(|one| one.meta.mode)
            .collect();
        let of_the_lists = made.is_some_and(|states| states[0].says.is_none());
        if let Some(index) = self.walk.find(directory).filter(|_| !of_the_lists) {
            modes.push(self.walk.entries[index].meta.mode);
        }
        // What is made on the way to something is open.
        modes.is_empty() || modes.iter().any(|mode| mode & 0o001 != 0)
    }
}

/// What the kernel has there is no part of the disk.
pub(super) fn is_the_kernels(place: &[u8]) -> bool {
    let places = [&b"/proc"[..], b"/sys", b"/dev"];
    places.iter().any(|made_up| within(place, made_up))
}

/// Which directories everybody gets into once the system has started.
struct Doors<'a, 'b> {
    work: &'a Work<'b>,
    entered: HashMap<Vec<u8>, bool>,
}

impl Doors<'_, '_> {
    fn lets_into(&mut self, directory: &[u8]) -> bool {
        let mut ahead = Vec::new();
        let mut here = directory;
        let mut entered = loop {
            if let Some(known) = self.entered.get(here) {
                break *known;
            }
            ahead.push(here);
            if here.len() <= 1 {
                break true;
            }
            here = split(here).0;
        };
        for directory in ahead.into_iter().rev() {
            entered &= self.work.is_open(directory);
            self.entered.insert(directory.to_vec(), entered);
        }
        entered
    }
}

/// Whether a path fits a pattern, part by part.
fn is_like(pattern: &[u8], path: &[u8]) -> bool {
    let (mut pattern, mut path) = (pattern.split(|b| *b == b'/'), path.split(|b| *b == b'/'));
    loop {
        match (pattern.next(), path.next()) {
            (None, None) => return true,
            (Some(pattern), Some(part)) if pattern == part || fits(pattern, part) => {}
            _ => return false,
        }
    }
}

/// `1:3` as Linux puts the two together, on whatever system this runs.
pub(crate) fn device(text: &[u8]) -> u64 {
    let text = String::from_utf8_lossy(text);
    let mut halves = text.split(':').map(|half| half.trim().parse::<u32>());
    match (halves.next(), halves.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => {
            let (major, minor) = (u64::from(major), u64::from(minor));
            (major & !0xfff) << 32 | (major & 0xfff) << 8 | (minor & !0xff) << 12 | minor & 0xff
        }
        _ => 0,
    }
}

/// A line, with the numbers of whom it names.
struct Change<'a> {
    line: &'a Line,
    /// With whether they count only for what is made.
    uid: Option<(u32, bool)>,
    gid: Option<(u32, bool)>,
}

impl<'a> Change<'a> {
    /// `None` when somebody it names is not known: then the program leaves it
    /// out as a whole.
    fn of(line: &'a Line, accounts: &Accounts) -> Option<Change<'a>> {
        let number = |owner: &Option<Owner>, user: bool| match owner {
            None => Some(None),
            Some(owner) => {
                let number = accounts.number_of(user, &owner.name)?;
                Some(Some((number, owner.if_new)))
            }
        };
        Some(Change {
            line,
            uid: number(&line.user, true)?,
            gid: number(&line.group, false)?,
        })
    }

    /// Do to an entry what the line says; whether that was anything.
    fn applied(&self, made: &mut Made, new: bool, accounts: &Accounts) -> bool {
        // The mode of a link means nothing, and nor does its owner.
        if made.meta.kind == Kind::Link {
            return false;
        }
        let before = (made.meta, made.list.clone());
        if matches!(self.line.kind, b'a' | b'A') {
            let text = String::from_utf8_lossy(&self.line.argument);
            let changed = List::changed(
                made.list.as_ref(),
                &made.meta,
                &text,
                self.line.plus,
                |user, name| accounts.number_of(user, name),
            );
            if let Some((list, mode)) = changed {
                made.list = Some(list);
                made.meta.mode = mode;
            }
            return before != (made.meta, made.list.clone());
        }
        if let Some(mode) = self.line.mode.as_ref().filter(|mode| new || !mode.if_new) {
            let mut bits = mode.bits;
            if mode.masked {
                for right in [0o444, 0o222, 0o111] {
                    if made.meta.mode & right == 0 {
                        bits &= !right;
                    }
                }
                if !made.meta.is_directory() {
                    bits &= 0o777;
                }
            }
            made.meta.mode = bits;
            if let Some(list) = &mut made.list {
                list.with_mode(bits);
            }
        }
        let counts = |owner: Option<(u32, bool)>| owner.filter(|(_, if_new)| new || !if_new);
        if let Some((uid, _)) = counts(self.uid) {
            made.meta.uid = uid;
        }
        if let Some((gid, _)) = counts(self.gid) {
            made.meta.gid = gid;
        }
        before != (made.meta, made.list.clone())
    }
}
