//! The units systemd starts, and the commands in them.
//!
//! How names, places, links and drop-ins go together was asked of systemd
//! itself (version 255 with `--test`, which says what it would start):
//! `tools/method/units.py` does it again, on systems made by lot.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

use super::super::mounts::unit_of;
use super::shell::{unmarked, At};
use super::starts::is_many_in_one;
use super::{Command, Goes, Happens, Only, Terminal, Variables, MARK, RELOADS, STOPS};
use crate::text::{fits, from_base64, shown};
use crate::tree::{join, made_later, name, split, tell, Tree};

/// Where the units of the system are, the first one that has a unit wins; and
/// whether what is there is the administrator's. The places in `/run` are empty
/// before the start.
const OF_THE_SYSTEM: &[(&[u8], bool)] = &[
    (b"/etc/systemd/system.control", true),
    (b"/etc/systemd/system", true),
    (b"/etc/systemd/system.attached", true),
    (b"/usr/local/lib/systemd/system", false),
    (b"/usr/lib/systemd/system", false),
    (b"/lib/systemd/system", false),
];

/// The same for what a user's own systemd starts; those in his home come first.
const OF_A_USER: &[(&[u8], bool)] = &[
    (b"/etc/xdg/systemd/user", true),
    (b"/etc/systemd/user", true),
    (b"/usr/local/share/systemd/user", false),
    (b"/usr/share/systemd/user", false),
    (b"/usr/local/lib/systemd/user", false),
    (b"/usr/lib/systemd/user", false),
    (b"/lib/systemd/user", false),
];

const PRESETS: &[&[u8]] = &[
    b"/etc/systemd/system-preset",
    b"/usr/local/lib/systemd/system-preset",
    b"/usr/lib/systemd/system-preset",
    b"/lib/systemd/system-preset",
];

const KINDS: &[&[u8]] = &[
    b".service",
    b".socket",
    b".device",
    b".mount",
    b".automount",
    b".swap",
    b".target",
    b".path",
    b".timer",
    b".slice",
    b".scope",
];

const UNIT_MAX: u64 = 16 * 1024 * 1024;
/// No system has more units.
const UNITS_MAX: usize = 20_000;
/// systemd takes no longer name for one.
const NAME_MAX: usize = 255;

/// The kind of a unit by the end of its name, with the dot.
fn kind(unit: &[u8]) -> &[u8] {
    let dot = unit.iter().rposition(|b| *b == b'.');
    dot.map_or(&[], |dot| &unit[dot..])
}

pub(super) fn is_a_unit(unit: &[u8]) -> bool {
    unit.len() <= NAME_MAX && KINDS.contains(&kind(unit)) && !unit.starts_with(b".")
}

/// The parts of a unit's name: `getty@tty1.service` is `getty@.service` for
/// `tty1`. A template by itself has an empty instance.
fn template(unit: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let at = unit.iter().position(|b| *b == b'@')?;
    let end = unit.len() - kind(unit).len();
    let instance = unit.get(at + 1..end)?;
    Some(([&unit[..=at], &unit[end..]].concat(), instance))
}

/// `getty@.service` and `tty1` are `getty@tty1.service`.
fn instantiated(unit: &[u8], instance: &[u8]) -> Vec<u8> {
    match template(unit) {
        Some((_, b"")) => {
            let end = unit.len() - kind(unit).len();
            [&unit[..end], instance, &unit[end..]].concat()
        }
        _ => unit.to_vec(),
    }
}

/// What a name written for a unit was made from: `-` stands for `/`.
fn unescaped(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        let digits = text[at..]
            .strip_prefix(b"\\x")
            .and_then(|rest| rest.get(..2));
        let digits = digits.and_then(|digits| std::str::from_utf8(digits).ok());
        match digits.and_then(|digits| u8::from_str_radix(digits, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 4;
            }
            None => {
                out.push(if text[at] == b'-' { b'/' } else { text[at] });
                at += 1;
            }
        }
    }
    out
}

/// A section, and a key in it.
type Key = (Vec<u8>, Vec<u8>);

/// A text of sections, keys and values, shared by all units it belongs to: one
/// file can be dropped in beside every service there is.
#[derive(Debug, Default)]
struct Lines {
    by: Vec<u8>,
    /// Nothing at all is in the file, or it is a link to `/dev/null`.
    empty: bool,
    values: BTreeMap<Key, Vec<Vec<u8>>>,
}

/// One command of a unit.
#[derive(Debug, Clone, Default)]
pub(crate) struct Exec {
    /// The file the line stands in.
    pub by: Vec<u8>,
    pub words: Vec<Vec<u8>>,
    /// The same with marks around variables that nobody has set.
    pub open: Vec<Vec<u8>>,
    pub as_root: bool,
    pub when: Happens,
    /// Its programs are looked for below this directory.
    pub root: Vec<u8>,
    /// Where they are looked for by their name.
    pub path: Option<Vec<u8>>,
}

/// One unit with what is dropped in beside it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Unit {
    /// Its own name, not another one it is called by.
    pub name: Vec<u8>,
    /// Where its main file really is.
    pub path: Vec<u8>,
    lines: Vec<Arc<Lines>>,
    /// It is in `/etc`, or its link is.
    pub of_the_administrator: bool,
    /// What has to happen before it is started; nothing on the way up.
    pub when: Happens,
    /// The branch of a script in which it is asked for, where nothing else does.
    pub only: Option<Only>,
    /// Who starts it, and his home.
    whose: Option<Arc<(Vec<u8>, Vec<u8>)>>,
}

/// Whether what a unit asks for before it is started is so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Conditions {
    /// It is, or it asks for nothing.
    Met,
    /// It is not on this disk, and the unit is passed over: which one.
    NotMet(String),
    /// Only the running system knows.
    Open,
}

fn is_yes(value: &[u8]) -> bool {
    [&b"yes"[..], b"true", b"on", b"1", b"y", b"t"]
        .iter()
        .any(|yes| value.eq_ignore_ascii_case(yes))
}

impl Unit {
    /// The values of a key, each with the file it stands in. An empty one takes
    /// back all before it.
    fn each(&self, section: &str, key: &str) -> Vec<(&[u8], &[u8])> {
        let key = (section.as_bytes().to_vec(), key.as_bytes().to_vec());
        let mut values: Vec<(&[u8], &[u8])> = Vec::new();
        for file in &self.lines {
            for value in file.values.get(&key).into_iter().flatten() {
                if value.is_empty() {
                    values.clear();
                } else {
                    values.push((value, &file.by));
                }
            }
        }
        values
    }

    /// What it asks for before it is started, by its key: `ConditionPathExists`,
    /// `AssertPathExists` and their like. An empty one takes back all of its kind
    /// before it, whatever they are about.
    fn asks_first(&self) -> Vec<(String, &[u8])> {
        let mut found: Vec<(String, &[u8])> = Vec::new();
        for file in &self.lines {
            for kind in ["Condition", "Assert"] {
                let own = file.values.iter().filter_map(|((section, key), lines)| {
                    let key = shown(key);
                    (section == b"Unit" && key.starts_with(kind)).then_some((key, lines))
                });
                let own: Vec<(String, &Vec<Vec<u8>>)> = own.collect();
                if own.iter().any(|(_, lines)| lines.iter().any(Vec::is_empty)) {
                    found.retain(|(key, _)| !key.starts_with(kind));
                }
                for (key, lines) in own {
                    let last = lines.iter().rposition(Vec::is_empty);
                    let left = &lines[last.map_or(0, |last| last + 1)..];
                    found.extend(left.iter().map(|line| (key.clone(), &line[..])));
                }
            }
        }
        found
    }

    pub fn all(&self, section: &str, key: &str) -> Vec<&[u8]> {
        let each = self.each(section, key).into_iter();
        each.map(|(value, _)| value).collect()
    }

    pub fn last(&self, section: &str, key: &str) -> Option<&[u8]> {
        self.all(section, key).pop()
    }

    pub fn yes(&self, section: &str, key: &str) -> bool {
        self.last(section, key).is_some_and(is_yes)
    }

    /// The section that says what a unit of this kind does.
    fn section(&self) -> &'static str {
        match kind(&self.name) {
            b".socket" => "Socket",
            b".mount" => "Mount",
            b".swap" => "Swap",
            _ => "Service",
        }
    }

    /// Whether what it starts has the rights of root.
    pub fn as_root(&self) -> bool {
        let section = self.section();
        let user = self.last(section, "User").map(|user| self.specified(user));
        user.is_none_or(|user| user == b"root" || user == b"0") && !self.yes(section, "DynamicUser")
    }

    fn instance(&self) -> &[u8] {
        template(&self.name).map_or(&[], |(_, instance)| instance)
    }

    /// The unit a name in this one stands for: a template gets the instance of
    /// this one, or else its name without the end.
    fn asks_for(&self, unit: &[u8]) -> Vec<u8> {
        let stem = &self.name[..self.name.len() - kind(&self.name).len()];
        instantiated(
            unit,
            match self.instance() {
                b"" => stem,
                own => own,
            },
        )
    }

    /// `%i` and the like, as far as they are known before the start.
    fn specified(&self, word: &[u8]) -> Vec<u8> {
        let stem = &self.name[..self.name.len() - kind(&self.name).len()];
        let prefix = stem.split(|b| *b == b'@').next().unwrap_or(stem);
        let part = prefix.rsplit(|b| *b == b'-').next().unwrap_or(prefix);
        let mut out = Vec::with_capacity(word.len());
        let mut bytes = word.iter();
        while let Some(byte) = bytes.next() {
            if *byte != b'%' {
                out.push(*byte);
                continue;
            }
            match bytes.next() {
                Some(b'%') | None => out.push(b'%'),
                Some(b'i') => out.extend_from_slice(self.instance()),
                Some(b'I') => out.extend(unescaped(self.instance())),
                Some(b'n') => out.extend_from_slice(&self.name),
                Some(b'N') => out.extend_from_slice(stem),
                Some(b'p') => out.extend_from_slice(prefix),
                Some(b'P') => out.extend(unescaped(prefix)),
                Some(b'j') => out.extend_from_slice(part),
                Some(b'J') => out.extend(unescaped(part)),
                Some(b'f') => {
                    let from = match self.instance() {
                        b"" => prefix,
                        instance => instance,
                    };
                    out.push(b'/');
                    out.extend(unescaped(from));
                }
                Some(b'u' | b'g') => match &self.whose {
                    Some(whose) => out.extend_from_slice(&whose.0),
                    None => out.extend(b"root"),
                },
                Some(b'U' | b'G') if self.whose.is_none() => out.push(b'0'),
                Some(b'h') => match &self.whose {
                    Some(whose) => out.extend_from_slice(&whose.1),
                    None => out.extend(b"/root"),
                },
                Some(b'E') => out.extend(b"/etc"),
                Some(b'S') => out.extend(b"/var/lib"),
                Some(b'C') => out.extend(b"/var/cache"),
                Some(b'L') => out.extend(b"/var/log"),
                Some(b't') => out.extend(b"/run"),
                Some(b'T') => out.extend(b"/tmp"),
                Some(b'V') => out.extend(b"/var/tmp"),
                Some(b'y') => out.extend_from_slice(&self.path),
                Some(b'Y') => out.extend_from_slice(split(&self.path).0),
                Some(other) => out.extend_from_slice(&[b'%', *other]),
            }
        }
        out
    }

    /// The names a line of units gives.
    fn named(&self, section: &str, key: &str) -> Vec<Vec<u8>> {
        let lines = self.all(section, key).into_iter().flat_map(words);
        lines.map(|word| self.specified(&word)).collect()
    }

    /// Variables what it starts does not get, whoever set them.
    pub fn taken_away(&self) -> Vec<Vec<u8>> {
        self.named(self.section(), "UnsetEnvironment")
    }

    /// Its main file, and those dropped in beside it.
    pub fn files(&self) -> impl Iterator<Item = &[u8]> {
        self.lines.iter().map(|lines| &lines.by[..])
    }

    /// The files it is given variables from, as patterns.
    pub fn files_of_settings(&self) -> Vec<Vec<u8>> {
        let all = self.all(self.section(), "EnvironmentFile").into_iter();
        all.map(|path| self.specified(path.strip_prefix(b"-").unwrap_or(path)))
            .collect()
    }

    /// The directory its programs are started in.
    pub fn started_in(&self) -> Vec<u8> {
        self.begins_in().unwrap_or(b"/".to_vec())
    }

    /// The same, and `None` where it is the home of somebody else than root.
    fn begins_in(&self) -> Option<Vec<u8>> {
        let own = self
            .last(self.section(), "WorkingDirectory")
            .unwrap_or_default();
        let own = self.specified(own.strip_prefix(b"-").unwrap_or(own));
        match (&own[..], &self.whose) {
            (b"/" | [b'/', ..], _) => Some(own),
            (_, Some(whose)) => Some(whose.1.clone()),
            (b"~", None) => self.as_root().then(|| b"/root".to_vec()),
            _ => Some(b"/".to_vec()),
        }
    }

    /// What its commands are given beside their words: a directory to begin in,
    /// and files for what they read and what they put out.
    pub fn joined(&self) -> Command {
        let section = self.section();
        let text = |key: &str| {
            let value = self.last(section, key).unwrap_or_default();
            self.specified(value)
        };
        let mut joined = Command {
            went: self.begins_in(),
            ..Command::default()
        };
        // The second one goes where the first one does, unless it says so.
        for (key, is_out) in [("StandardOutput", true), ("StandardError", false)] {
            let value = text(key);
            let (at, path) = match () {
                () if value.starts_with(b"file:/") => (At::Over, &value[5..]),
                () if value.starts_with(b"append:/") => (At::Behind, &value[7..]),
                () if value.starts_with(b"truncate:/") => (At::New, &value[9..]),
                () => continue,
            };
            joined.away |= is_out;
            if joined.to.iter().all(|other| other != path) {
                joined.to.push(path.to_vec());
                joined.into.push(path.to_vec());
                joined.goes.push(Goes { at, is_out });
            }
        }
        let input = text("StandardInput");
        if let Some(path) = input.strip_prefix(b"file:") {
            joined.of_file = Some(path.to_vec());
        } else if [&b""[..], b"data"].contains(&&input[..]) {
            for line in self.all(section, "StandardInputText") {
                joined.reads.extend(self.specified(&with_signs(line)));
                joined.reads.push(b'\n');
            }
            for text in self.all(section, "StandardInputData") {
                joined.reads.extend(from_base64(text));
            }
        }
        joined
    }

    /// It has a terminal only where it says so: `StandardInput=tty`, and what it
    /// puts out goes to `inherit` where it reads from.
    pub fn terminal(&self) -> Terminal {
        let is_one = |key: &str| {
            let value = self.last(self.section(), key).unwrap_or_default();
            let value = self.specified(value);
            value.starts_with(b"tty") || value.starts_with(b"fd:")
        };
        let reads = is_one("StandardInput");
        Terminal {
            reads,
            puts_out: reads || is_one("StandardOutput") || is_one("StandardError"),
        }
    }

    /// The image of a file system it runs in instead of this one.
    pub fn image(&self) -> Option<&[u8]> {
        self.last(self.section(), "RootImage")
    }
}

/// `${NAME}` inside of a word, with marks around it where that is not known;
/// and `$$` stands for the sign itself.
fn filled_in(word: &[u8], known: &Variables) -> Vec<u8> {
    let mut out = Vec::with_capacity(word.len());
    let mut rest = word;
    while let Some((first, after)) = rest.split_first() {
        let inner = rest.strip_prefix(b"${");
        let end = inner.and_then(|inner| inner.iter().position(|b| *b == b'}'));
        if let (Some(inner), Some(end)) = (inner, end) {
            match known.get(&inner[..end]) {
                Some(value) => out.extend_from_slice(value),
                None if known.is_given_by_nobody(&inner[..end]) => {}
                None => out.extend(marked(&rest[..end + 3])),
            }
            rest = &inner[end + 1..];
            continue;
        }
        out.push(*first);
        rest = match rest.starts_with(b"$$") {
            true => &rest[2..],
            false => after,
        };
    }
    out
}

fn marked(text: &[u8]) -> Vec<u8> {
    [&[MARK][..], text, &[MARK]].concat()
}

/// What a `\` and the letters behind it stand for, and how many those are:
/// `\x41` and `\101` are an `A`. No line can have a zero byte in it.
fn sign(behind: &[u8]) -> Option<(u8, usize)> {
    let number = |digits: Option<&[u8]>, base: u32| {
        let digits = std::str::from_utf8(digits?).ok()?;
        u8::from_str_radix(digits, base)
            .ok()
            .filter(|byte| *byte > 0)
    };
    let next = *behind.first()?;
    Some(match next {
        b'n' => (b'\n', 1),
        b't' => (b'\t', 1),
        b's' => (b' ', 1),
        b'x' => number(behind.get(1..3), 16).map_or((b'x', 1), |byte| (byte, 3)),
        b'0'..=b'7' => number(behind.get(..3), 8).map_or((next, 1), |byte| (byte, 3)),
        other => (other, 1),
    })
}

/// A text with what stands behind each `\` in it.
fn with_signs(text: &[u8]) -> Vec<u8> {
    let (mut out, mut rest) = (Vec::with_capacity(text.len()), text);
    while let Some((first, after)) = rest.split_first() {
        let found = sign(after).filter(|_| *first == b'\\');
        let (byte, length) = found.unwrap_or((*first, 0));
        out.push(byte);
        rest = &after[length..];
    }
    out
}

/// A line as systemd takes it apart: at spaces, but for quotes and `\`; and of
/// each word whether it stands there plainly, without either.
fn tokens(line: &[u8]) -> Vec<(Vec<u8>, bool)> {
    let mut found = Vec::new();
    let mut word: Option<(Vec<u8>, bool)> = None;
    let mut quote = None;
    let mut at = 0;
    let push = |word: &mut Option<(Vec<u8>, bool)>, byte: Option<u8>, plain: bool| {
        let (text, all_plain) = word.get_or_insert((Vec::new(), true));
        text.extend(byte);
        *all_plain &= plain;
    };
    while let Some(byte) = line.get(at) {
        at += 1;
        match (quote, byte) {
            (Some(sign), byte) if *byte == sign => quote = None,
            (_, b'\\') => {
                let Some((byte, length)) = sign(&line[at..]) else {
                    break;
                };
                push(&mut word, Some(byte), false);
                at += length;
            }
            (None, b'"' | b'\'') => {
                quote = Some(*byte);
                push(&mut word, None, false);
            }
            (None, byte) if byte.is_ascii_whitespace() => found.extend(word.take()),
            (_, byte) => push(&mut word, Some(*byte), true),
        }
    }
    found.extend(word);
    found
}

pub(crate) fn words(line: &[u8]) -> Vec<Vec<u8>> {
    tokens(line).into_iter().map(|(word, _)| word).collect()
}

/// What the settings of systemd itself say to a key of the section `Manager`,
/// line by line.
pub(super) fn of_the_manager(bytes: &[u8], key: &str) -> Vec<Vec<u8>> {
    let key = (b"Manager".to_vec(), key.as_bytes().to_vec());
    lines(b"", bytes).values.remove(&key).unwrap_or_default()
}

/// The lines of a unit file: a `\` at the end goes on in the next one.
fn lines(by: &[u8], bytes: &[u8]) -> Lines {
    let mut found = Lines {
        by: by.to_vec(),
        empty: bytes.is_empty(),
        ..Lines::default()
    };
    let mut section = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    // A zero byte ends a line, too.
    for part in bytes.split(|b| matches!(b, b'\n' | 0)) {
        let part = part.trim_ascii();
        if matches!(part.first(), Some(b'#' | b';')) {
            continue;
        }
        if let Some(open) = part.strip_suffix(b"\\") {
            line.extend_from_slice(open);
            line.push(b' ');
            continue;
        }
        line.extend_from_slice(part);
        let whole = std::mem::take(&mut line);
        let whole = whole.trim_ascii();
        if let Some(name) = whole.strip_prefix(b"[") {
            section = name.strip_suffix(b"]").unwrap_or(name).to_vec();
        } else if let Some(sign) = whole.iter().position(|b| *b == b'=') {
            let key = whole[..sign].trim_ascii().to_vec();
            let value = whole[sign + 1..].trim_ascii().to_vec();
            let values = found.values.entry((section.clone(), key)).or_default();
            values.push(value);
        }
    }
    found
}

/// The settings of an `EnvironmentFile=`, or of a file of `environment.d`.
pub(crate) fn environment(bytes: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut found = Vec::new();
    for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
        let Some(sign) = line.iter().position(|b| *b == b'=') else {
            continue;
        };
        if line[0] != b'#' && line[0] != b';' {
            let value = words(&line[sign + 1..]).join(&b' ');
            found.push((line[..sign].trim_ascii().to_vec(), value));
        }
    }
    found
}

type Settings = Arc<Vec<(Vec<u8>, Vec<u8>)>>;
/// A file, a variable that is set in it, and its value.
pub(super) type Given = (Vec<u8>, Vec<u8>, Vec<u8>);

pub(crate) struct Units<'a> {
    tree: &'a Tree,
    /// The directories that are there, each once: `/lib` may be `/usr/lib`.
    places: Vec<(Vec<u8>, bool)>,
    /// Everything in them by its name, and in which of them it is.
    entries: BTreeMap<Vec<u8>, Vec<usize>>,
    /// Links that are only another name of a unit, and of which.
    links: BTreeMap<Vec<u8>, Vec<u8>>,
    /// The other names of a unit or a template.
    also: BTreeMap<Vec<u8>, BTreeSet<Vec<u8>>>,
    /// What presets make each unit ask for at the first start.
    by_preset: BTreeMap<Vec<u8>, BTreeSet<Vec<u8>>>,
    /// What has to be so for a preset to do anything then.
    pub only_by_preset: Option<Only>,
    /// Switched off by whoever starts the kernel.
    masked: BTreeSet<Vec<u8>>,
    /// What the kernel is told, when that is known for sure.
    pub told: Option<Vec<String>>,
    /// The variables everything gets that is started by systemd.
    pub defaults: Variables,
    whose: Option<Arc<(Vec<u8>, Vec<u8>)>>,
    files: RefCell<HashMap<Vec<u8>, Arc<Lines>>>,
    environments: RefCell<HashMap<Vec<u8>, Settings>>,
    /// What was not read, and why.
    pub unseen: RefCell<Vec<String>>,
}

impl<'a> Units<'a> {
    /// The units of this system; `None` when it has none.
    pub fn of(tree: &'a Tree) -> Option<Units<'a>> {
        // `/etc/systemd` alone is left behind by many packages.
        let mut units = Units::at(tree, OF_THE_SYSTEM.iter().copied(), b"basic.target")?;
        units.presets();
        Some(units)
    }

    /// Those the systemd of an account reads, by its name and home; or those
    /// of every account.
    pub fn of_user(tree: &'a Tree, whose: Option<(&[u8], &[u8])>) -> Option<Units<'a>> {
        let own = whose.map(|(_, home)| {
            [
                join(home, b".config/systemd/user.control"),
                join(home, b".config/systemd/user"),
                join(home, b".local/share/systemd/user"),
            ]
        });
        let own = own.iter().flatten().map(|place| (&place[..], false));
        let all = own.chain(OF_A_USER.iter().copied());
        let mut units = Units::at(tree, all, b"default.target")?;
        units.whose = whose.map(|(user, home)| Arc::new((user.to_vec(), home.to_vec())));
        Some(units)
    }

    fn at<'p>(
        tree: &'a Tree,
        all: impl Iterator<Item = (&'p [u8], bool)>,
        has: &[u8],
    ) -> Option<Units<'a>> {
        let mut units = Units {
            tree,
            places: Vec::new(),
            entries: BTreeMap::new(),
            links: BTreeMap::new(),
            also: BTreeMap::new(),
            by_preset: BTreeMap::new(),
            only_by_preset: None,
            masked: BTreeSet::new(),
            told: None,
            defaults: Variables::new(),
            whose: None,
            files: RefCell::default(),
            environments: RefCell::default(),
            unseen: RefCell::default(),
        };
        for (place, administrators) in all {
            let Some(real) = tree.directory(place) else {
                continue;
            };
            if units.places.iter().any(|(known, _)| *known == real) {
                continue;
            }
            for entry in tree.list(&real) {
                let places = units.entries.entry(entry).or_default();
                places.push(units.places.len());
            }
            units.places.push((real, administrators));
        }
        units.entries.contains_key(has).then_some(())?;
        units.look_at_links();
        Some(units)
    }

    /// Whether there is a file of a unit with this name.
    pub fn has(&self, unit: &[u8]) -> bool {
        is_a_unit(unit) && self.entries.contains_key(unit)
    }

    /// A link to another unit is another name of that one, whether or not there
    /// is a file where it leads: only the name counts.
    fn look_at_links(&mut self) {
        for (unit, places) in &self.entries {
            if !is_a_unit(unit) {
                continue;
            }
            let place = &self.places[places[0]].0;
            let Some(target) = self.tree.link(&join(place, unit)) else {
                continue;
            };
            let (above, other) = split(&target);
            let above = match target.first() {
                Some(b'/') => above.to_vec(),
                _ if target.contains(&b'/') => join(place, above),
                _ => place.clone(),
            };
            let real = self.tree.directory(&above);
            let known = real.is_some_and(|real| self.places.iter().any(|(p, _)| *p == real));
            if known && other != &unit[..] && is_a_unit(other) && kind(other) == kind(unit) {
                self.links.insert(unit.clone(), other.to_vec());
            }
        }
        self.name_all();
    }

    fn name_all(&mut self) {
        let mut also: BTreeMap<Vec<u8>, BTreeSet<Vec<u8>>> = BTreeMap::new();
        for other in self.links.keys() {
            let own = self.own_name(other);
            also.entry(own).or_default().insert(other.clone());
        }
        self.also = also;
    }

    /// The name of the unit that is meant by a name.
    fn own_name(&self, unit: &[u8]) -> Vec<u8> {
        let mut unit = unit.to_vec();
        // Links that lead to each other come to an end here.
        for _ in 0..40 {
            if let Some(other) = self.links.get(&unit) {
                unit = other.clone();
            } else if self.entries.contains_key(&unit) {
                break;
            } else if let Some((plain, instance)) = template(&unit) {
                match self.links.get(&plain) {
                    Some(other) => unit = instantiated(other, instance),
                    None => break,
                }
            } else {
                break;
            }
        }
        unit
    }

    /// All names of a unit, its own one first.
    fn names(&self, own: &[u8]) -> Vec<Vec<u8>> {
        let mut names = vec![own.to_vec()];
        names.extend(self.also.get(own).into_iter().flatten().cloned());
        if let Some((plain, instance)) = template(own).filter(|(_, i)| !i.is_empty()) {
            let others = self.also.get(&plain).into_iter().flatten();
            names.extend(others.map(|other| instantiated(other, instance)));
        }
        names
    }

    /// The directories beside a unit with this end, such as `.d`, the one that
    /// counts most first: those of `a-b@c.service` are also `a-b@.service.d`
    /// and `a-@.service.d`, and `service.d` is beside every service.
    fn beside(&self, own: &[u8], end: &[u8]) -> Vec<Vec<u8>> {
        let mut found: Vec<Vec<u8>> = Vec::new();
        let mut add = |place: usize, stem: &[u8]| {
            let entry = [stem, end].concat();
            let there = self.entries.get(&entry).is_some_and(|p| p.contains(&place));
            let path = join(&self.places[place].0, &entry);
            if there && !found.contains(&path) {
                found.push(path);
            }
        };
        for unit in self.names(own) {
            for place in 0..self.places.len() {
                let mut unit = unit.clone();
                loop {
                    add(place, &unit);
                    let plain = template(&unit).filter(|(_, instance)| !instance.is_empty());
                    if let Some((plain, _)) = &plain {
                        add(place, plain);
                    }
                    // `a-b.service`, then `a-.service`.
                    let end = unit.iter().position(|b| *b == b'@');
                    let end = end.unwrap_or(unit.len() - kind(&unit).len());
                    let stem = &unit[..end];
                    let stem = match stem.iter().rposition(|b| *b != b'-') {
                        Some(last) => &stem[..=last],
                        None => break,
                    };
                    match stem.iter().rposition(|b| *b == b'-').filter(|at| *at > 0) {
                        Some(dash) => unit = [&unit[..=dash], &unit[end..]].concat(),
                        None => break,
                    }
                }
            }
        }
        for place in 0..self.places.len() {
            add(place, &kind(own)[1..]);
        }
        found
    }

    /// One file of settings, read once however many units it belongs to.
    fn file(&self, path: &[u8]) -> Arc<Lines> {
        if let Some(known) = self.files.borrow().get(path) {
            return Arc::clone(known);
        }
        let real = self.tree.resolve(path).unwrap_or_else(|_| path.to_vec());
        let bytes = self
            .tree
            .says(path, UNIT_MAX, &mut self.unseen.borrow_mut());
        let found = Arc::new(lines(&real, &bytes.unwrap_or_default()));
        let mut files = self.files.borrow_mut();
        files.insert(path.to_vec(), Arc::clone(&found));
        found
    }

    /// Whether a unit is switched off in `/etc`, whatever other places have.
    pub fn is_masked(&self, unit: &[u8]) -> bool {
        let places = self.entries.get(unit);
        let administrators = |place: &usize| self.places[*place].1;
        places.is_some_and(|places| administrators(&places[0])) && self.load(unit).is_none()
    }

    /// As if somebody had switched it off, for this start.
    pub fn mask(&mut self, unit: &[u8]) {
        self.masked.insert(with_kind(unit));
    }

    /// Whether a unit is passed over because of a file: one that has to be there
    /// is not, or the other way round (`systemd.unit(5)`).
    pub fn misses_a_file(&self, unit: &Unit) -> bool {
        matches!(self.conditions(unit), Conditions::NotMet(_))
    }

    /// Whether what a unit asks for before it is started is so on this disk. What
    /// lies in a place that is empty at every start nobody knows, and what is not
    /// about files is not asked here.
    pub fn conditions(&self, unit: &Unit) -> Conditions {
        type Ask = fn(&Tree, &[u8]) -> bool;
        const ABOUT: [(&str, Ask); 7] = [
            ("PathExists", |tree, path| tree.stat(path).is_some()),
            ("PathExistsGlob", |tree, path| {
                !tree.glob(path, &mut Vec::new()).is_empty()
            }),
            ("PathIsDirectory", |tree, path| {
                tree.stat(path).is_some_and(|(_, meta)| meta.is_directory())
            }),
            ("PathIsSymbolicLink", |tree, path| {
                tree.place(path)
                    .is_ok_and(|path| tree.link(&path).is_some())
            }),
            ("DirectoryNotEmpty", |tree, path| {
                !tree.list(path).is_empty()
            }),
            ("FileNotEmpty", |tree, path| {
                tree.stat(path)
                    .is_some_and(|(_, meta)| meta.is_file() && meta.size > 0)
            }),
            ("FileIsExecutable", |tree, path| {
                tree.stat(path).is_some_and(|(_, meta)| meta.starts())
            }),
        ];
        // Of those behind a `|` one is enough, and any other may be that one.
        let mut enough: Vec<(Option<bool>, String)> = Vec::new();
        let mut is_open = !unit.all(unit.section(), "ExecCondition").is_empty();
        for (key, line) in unit.asks_first() {
            let about = ["Condition", "Assert"]
                .iter()
                .find_map(|kind| key.strip_prefix(kind));
            let asks = ABOUT.iter().find(|(own, _)| Some(*own) == about);
            let line = line.trim_ascii();
            let behind = line.strip_prefix(b"|").map(<[u8]>::trim_ascii);
            if about == Some("KernelCommandLine") && behind.is_none() {
                // Whoever waits for a word that is not there is not started, where
                // it is known which words there are.
                is_open |= self.told.is_none();
                continue;
            }
            let word = behind.unwrap_or(line);
            let (wanted, word) = match word.strip_prefix(b"!") {
                Some(word) => (false, word.trim_ascii()),
                None => (true, word),
            };
            let holds = asks.and_then(|(_, asks)| {
                let path = unit.specified(word);
                let is_known = path.starts_with(b"/") && !made_later(&path);
                is_known.then(|| asks(self.tree, &path) == wanted)
            });
            let says = format!("`{key}={}` in `{}`", shown(line), shown(&unit.path));
            match behind {
                Some(_) => enough.push((holds, says)),
                None if holds == Some(false) => return Conditions::NotMet(says),
                None => is_open |= holds.is_none(),
            }
        }
        if !enough.iter().any(|(holds, _)| *holds == Some(true)) {
            match enough.iter().any(|(holds, _)| holds.is_none()) {
                true => is_open = true,
                false => {
                    if let Some((_, says)) = enough.into_iter().next() {
                        return Conditions::NotMet(says);
                    }
                }
            }
        }
        match is_open {
            true => Conditions::Open,
            false => Conditions::Met,
        }
    }

    /// The same for all that are started, by each of their files.
    pub fn conditions_of_all(&self, walk: &Walk) -> BTreeMap<Vec<u8>, Conditions> {
        let mut found: BTreeMap<Vec<u8>, Conditions> = BTreeMap::new();
        for unit in walk.found.values() {
            let asks = self.conditions(unit);
            for file in unit.files() {
                let known = found.entry(file.to_vec()).or_insert_with(|| asks.clone());
                // One that is dropped in beside several units.
                if *known != asks {
                    *known = Conditions::Open;
                }
            }
        }
        found.retain(|_, asks| *asks != Conditions::Met);
        found
    }

    /// Whether a unit waits for a word on the kernel's line that is not there,
    /// or for one not to be there that is: `systemd.unit(5)`.
    fn waits_for_a_word(&self, unit: &Unit) -> bool {
        let Some(told) = &self.told else {
            return false;
        };
        let holds = |condition: &[u8]| {
            let (wanted, word) = match condition.strip_prefix(b"!") {
                Some(word) => (false, word.trim_ascii()),
                None => (true, condition),
            };
            let word = shown(word);
            // Behind a `|` one of several is enough.
            let or = word.starts_with('|') || word.is_empty();
            let there = told.iter().any(|told| {
                let key = told.split('=').next().unwrap_or_default();
                *told == word || (!word.contains('=') && key == word)
            });
            or || there == wanted
        };
        ["ConditionKernelCommandLine", "AssertKernelCommandLine"]
            .iter()
            .any(|key| !unit.all("Unit", key).iter().all(|one| holds(one)))
    }

    pub fn load(&self, unit: &[u8]) -> Option<Unit> {
        let own = self.own_name(unit);
        if !is_a_unit(&own)
            || self
                .names(&own)
                .iter()
                .any(|name| self.masked.contains(name))
        {
            return None;
        }
        let plain = template(&own).map(|(plain, _)| plain);
        let there = |entry: &Vec<u8>| self.entries.get(entry).map(|p| (entry.clone(), p[0]));
        let (entry, place) = there(&own).or_else(|| plain.as_ref().and_then(there))?;
        let (place, administrators) = &self.places[place];
        let main = self.file(&join(place, &entry));
        // It is never started.
        if main.empty {
            return None;
        }
        let mut found = Unit {
            name: own.clone(),
            path: main.by.clone(),
            lines: vec![main],
            of_the_administrator: *administrators,
            when: Happens::default(),
            only: None,
            whose: self.whose.clone(),
        };
        // Of those with one name the one that counts most, all of them in the
        // order of their names.
        let mut dropped: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
        for directory in self.beside(&own, b".d") {
            for file in self.tree.list(&directory) {
                if file.ends_with(b".conf") {
                    let path = join(&directory, &file);
                    dropped.entry(file).or_insert(path);
                }
            }
        }
        let files = dropped.values().map(|path| self.file(path));
        found.lines.extend(files);
        Some(found)
    }

    /// The names in the directories beside a unit that say what it starts, and
    /// those a preset puts there: what has to be so for these.
    fn asked_for(&self, unit: &Unit) -> BTreeMap<Vec<u8>, Option<Only>> {
        let mut found = BTreeMap::new();
        for end in [&b".wants"[..], b".requires", b".upholds"] {
            // Of those with one name the first counts, also when it asks for
            // nothing: a file that is no link, or a link to `/dev/null`.
            let mut seen: BTreeSet<Vec<u8>> = BTreeSet::new();
            for directory in self.beside(&unit.name, end) {
                for entry in self.tree.list(&directory) {
                    let path = join(&directory, &entry);
                    let target = self.tree.link(&path);
                    let first = seen.insert(entry.clone());
                    if first && target.is_some_and(|target| target != b"/dev/null") {
                        found.insert(entry, None);
                    }
                }
            }
        }
        for name in self.names(&unit.name) {
            for one in self.by_preset.get(&name).into_iter().flatten() {
                found.entry(one.clone()).or_insert(self.only_by_preset);
            }
        }
        let named = |(one, only): (Vec<u8>, _)| (unit.asks_for(&one), only);
        found.into_iter().map(named).collect()
    }

    /// Everything that is started on the way to the default target, and what
    /// these units start later.
    #[cfg(test)]
    pub fn started(&self) -> BTreeMap<Vec<u8>, Unit> {
        let mut walk = Walk::default();
        walk.ask(self.first_target(), Happens::default());
        walk.go_on(self);
        walk.found
    }

    /// The unit the start leads to. Without a default one it is the rescue.
    pub fn first_target(&self) -> Vec<u8> {
        match self.entries.contains_key(&b"default.target"[..]) {
            true => b"default.target".to_vec(),
            false => b"rescue.target".to_vec(),
        }
    }

    /// What stands behind a socket, a timer or a watched path, and what has to
    /// happen before it is started.
    fn answers_with(unit: &Unit) -> Option<(Vec<u8>, Happens)> {
        let end = kind(&unit.name);
        let stem = &unit.name[..unit.name.len() - end.len()];
        let (section, key, when) = match end {
            b".socket" => ("Socket", "Service", "somebody connects to it"),
            b".timer" => ("Timer", "Unit", "its time has come"),
            b".path" => ("Path", "Unit", "something changes in a directory"),
            b".automount" => return Some(([stem, b".mount"].concat(), Happens::default())),
            _ => return None,
        };
        let when = Happens::when(when);
        if let Some(other) = unit.last(section, key) {
            return Some((unit.specified(other), when));
        }
        // One of its own for every connection.
        let each = section == "Socket" && unit.yes("Socket", "Accept");
        let end: &[u8] = if each { b"@1.service" } else { b".service" };
        Some(([stem, end].concat(), when))
    }

    /// At the first start systemd switches on every unit its presets allow, and
    /// without a preset that says otherwise every one that can be.
    fn presets(&mut self) {
        let first = match self.tree.read(b"/etc/machine-id", 4096) {
            crate::tree::Found::There(says) => says.trim_ascii() == b"uninitialized",
            crate::tree::Found::Absent => true,
            crate::tree::Found::Unread(_) => false,
        };
        if first {
            self.switch_on();
        }
    }

    pub fn switch_on(&mut self) {
        let mut rules: Vec<(bool, Vec<Vec<u8>>)> = Vec::new();
        for file in self.tree.first_of_each_name(PRESETS, b".preset") {
            let says = self
                .tree
                .says(&file, UNIT_MAX, &mut self.unseen.borrow_mut());
            for line in says.unwrap_or_default().split(|b| *b == b'\n') {
                let words = words(line);
                match words.split_first() {
                    Some((verb, rest)) if verb == b"enable" => rules.push((true, rest.to_vec())),
                    Some((verb, rest)) if verb == b"disable" || verb == b"ignore" => {
                        rules.push((false, rest.to_vec()));
                    }
                    _ => {}
                }
            }
        }
        let mut ahead: Vec<Vec<u8>> = Vec::new();
        for entry in self.entries.keys().filter(|entry| is_a_unit(entry)) {
            if self.links.contains_key(entry) {
                continue;
            }
            let rule = rules
                .iter()
                .find(|(_, words)| words.first().is_some_and(|pattern| fits(pattern, entry)));
            match rule {
                None => ahead.push(entry.clone()),
                Some((true, words)) if words.len() < 2 => ahead.push(entry.clone()),
                // Those of a template it names.
                Some((true, words)) => {
                    ahead.extend(words[1..].iter().map(|one| instantiated(entry, one)));
                }
                Some((false, _)) => {}
            }
        }
        let mut seen: BTreeSet<Vec<u8>> = BTreeSet::new();
        while let Some(entry) = ahead.pop() {
            let Some(unit) = self.load(&entry).filter(|_| seen.insert(entry.clone())) else {
                continue;
            };
            let default = unit.last("Install", "DefaultInstance");
            let entry = instantiated(&entry, default.unwrap_or_default());
            for key in ["WantedBy", "RequiredBy", "UpheldBy"] {
                for target in unit.named("Install", key) {
                    let asked = self.by_preset.entry(target).or_default();
                    asked.insert(entry.clone());
                }
            }
            for other in unit.named("Install", "Alias") {
                if is_a_unit(&other) && !self.entries.contains_key(&other) {
                    self.links.insert(other.clone(), entry.clone());
                    self.entries.insert(other, vec![0]);
                }
            }
            ahead.extend(unit.named("Install", "Also"));
        }
        self.name_all();
    }

    /// The variables a unit gives to what it starts, each with the file it
    /// stands in.
    pub fn given(&self, unit: &Unit) -> Vec<Given> {
        /// Far more than any service has, and little enough to be copied for
        /// each one.
        const MOST: usize = 10_000;
        let section = unit.section();
        let mut found = Vec::new();
        for (line, by) in unit.each(section, "Environment") {
            for word in words(line) {
                let word = unit.specified(&word);
                if let Some(sign) = word.iter().position(|b| *b == b'=') {
                    found.push((
                        by.to_vec(),
                        word[..sign].to_vec(),
                        word[sign + 1..].to_vec(),
                    ));
                }
            }
        }
        for path in Units::settings_of(unit) {
            let all = self.settings(&path);
            if found.len() + all.len() > MOST {
                let says = format!("`{}` has too many settings to be read", shown(&path));
                tell(&mut self.unseen.borrow_mut(), says);
                break;
            }
            let own = all.iter().cloned();
            found.extend(own.map(|(key, value)| (path.clone(), key, value)));
        }
        found
    }

    /// The files with variables that a unit names, or patterns for them.
    fn settings_of(unit: &Unit) -> Vec<Vec<u8>> {
        let named = unit.all(unit.section(), "EnvironmentFile").into_iter();
        let named = named.map(|path| path.strip_prefix(b"-").unwrap_or(path));
        named.map(|path| unit.specified(path)).collect()
    }

    /// Whether that is all it gives: who logs somebody in has settings of his
    /// own, and so has a file that is not on the disk unless `is_never` says that
    /// it is not there by then either. Systemd goes on without it.
    pub fn says_all(&self, unit: &Unit, is_never: &mut dyn FnMut(&[u8]) -> bool) -> bool {
        let others = ["PassEnvironment", "PAMName"];
        let section = unit.section();
        let is_there = |path: &[u8]| !self.tree.glob(path, &mut Vec::new()).is_empty();
        let mut files = Units::settings_of(unit).into_iter();
        others.iter().all(|key| unit.all(section, key).is_empty())
            && files.all(|path| is_there(&path) || is_never(&path))
    }

    /// The same without the files, on top of what every unit gets.
    pub fn variables(&self, given: &[Given]) -> Variables {
        let mut all = self.defaults.clone();
        for (_, key, value) in given {
            all.insert(key.clone(), value.clone());
        }
        all
    }

    fn settings(&self, path: &[u8]) -> Settings {
        if let Some(known) = self.environments.borrow().get(path) {
            return Arc::clone(known);
        }
        let mut unseen = self.unseen.borrow_mut();
        let mut found = Vec::new();
        for file in self.tree.glob(path, &mut unseen) {
            if let Some(bytes) = self.tree.says(&file, UNIT_MAX, &mut unseen) {
                found.extend(environment(&bytes));
            }
        }
        let found = Arc::new(found);
        let mut all = self.environments.borrow_mut();
        all.insert(path.to_vec(), Arc::clone(&found));
        found
    }

    #[cfg(test)]
    pub fn commands(&self, unit: &Unit) -> Vec<Vec<Vec<u8>>> {
        let known = self.variables(&self.given(unit));
        let all = self.execs(unit, &known).into_iter();
        all.map(|exec| exec.words).collect()
    }

    /// The commands a unit runs: every `Exec…=` line it has, also those for
    /// when it is stopped or read anew.
    pub fn execs(&self, unit: &Unit, known: &Variables) -> Vec<Exec> {
        let section = unit.section();
        let mut keys: Vec<&[u8]> = Vec::new();
        for file in &unit.lines {
            for (its, key) in file.values.keys() {
                // Two of them name places, not commands.
                let command = key.starts_with(b"Exec")
                    && !matches!(&key[..], b"ExecSearchPath" | b"ExecPaths");
                if its == section.as_bytes() && command && !keys.contains(&&key[..]) {
                    keys.push(key);
                }
            }
        }
        let text = |key: &str| unit.last(section, key).map(|value| unit.specified(value));
        let root = text("RootDirectory").unwrap_or_default();
        let root = root.strip_prefix(b"-").unwrap_or(&root);
        let only_start = unit.yes(section, "RootDirectoryStartOnly");
        let as_root = unit.as_root();
        // Whatever is stopped as soon as it is done stops on the way up.
        let ends =
            unit.last(section, "Type") == Some(b"oneshot") && !unit.yes(section, "RemainAfterExit");
        let mut found = Vec::new();
        for key in keys {
            let start = key == b"ExecStart";
            let when = if key.starts_with(b"ExecStop") && !ends {
                unit.when.or(STOPS)
            } else if key.starts_with(b"ExecReload") {
                unit.when.or(RELOADS)
            } else {
                unit.when
            };
            let key = std::str::from_utf8(key).unwrap_or_default();
            for (line, by) in unit.each(section, key) {
                for (marks, words) in unit.command_lines(line, known) {
                    // `+` and `!` are for what the service itself may not do.
                    let whole = marks.contains(&b'+');
                    let more = whole || marks.iter().filter(|b| **b == b'!').count() == 1;
                    let before = !start && unit.yes(section, "PermissionsStartOnly");
                    let elsewhere = !whole && (start || !only_start);
                    let open = words.iter().any(|word| word.contains(&MARK));
                    found.push(Exec {
                        by: by.to_vec(),
                        words: words.iter().map(|word| unmarked(word)).collect(),
                        open: if open { words } else { Vec::new() },
                        as_root: as_root || more || before,
                        when,
                        root: if elsewhere { root.to_vec() } else { Vec::new() },
                        path: text("ExecSearchPath"),
                    });
                }
            }
        }
        // What is read first of a script is read as it is started.
        found.sort_by_key(|exec| !exec.when.is_of_the_start());
        found
    }
}

impl Unit {
    /// The commands of one line, which are parted by a `;` of its own, each
    /// with the marks in front of it: not a failure, other rights, another
    /// first word.
    fn command_lines(&self, line: &[u8], known: &Variables) -> Vec<(Vec<u8>, Vec<Vec<u8>>)> {
        let all = tokens(line);
        let mut found = Vec::new();
        for command in all.split(|(word, plain)| *plain && word == b";") {
            let Some(((first, _), rest)) = command.split_first() else {
                continue;
            };
            let end = first.iter().take_while(|b| b"@-:+!|".contains(b)).count();
            let (marks, program) = first.split_at(end);
            let mut out = vec![filled_in(&self.specified(program), known)];
            let mut rest = rest.iter();
            if marks.contains(&b'@') {
                // What the program is told that it is called: to one that is
                // many in one this says which of them it is.
                let called = rest.next().map(|(word, _)| self.specified(word));
                if is_many_in_one(name(&out[0])) {
                    out.extend(called);
                }
            }
            for (word, _) in rest {
                let word = self.specified(word);
                // `$X` as a word of its own falls into words, `${X}` does not.
                let alone = word.strip_prefix(b"$");
                let alone = alone.filter(|name| !matches!(name.first(), None | Some(b'$' | b'{')));
                match alone.map(|name| (name, known.get(name))) {
                    Some((_, Some(value))) => out.extend(words(value)),
                    Some((name, None)) if known.is_given_by_nobody(name) => {}
                    Some((_, None)) => out.push(marked(&word)),
                    None => out.push(filled_in(&word, known)),
                }
            }
            found.push((marks.to_vec(), out));
        }
        found
    }
}

/// `systemctl start x` means `x.service`.
pub(crate) fn with_kind(unit: &[u8]) -> Vec<u8> {
    match KINDS.contains(&kind(unit)) {
        true => unit.to_vec(),
        false => [unit, b".service"].concat(),
    }
}

/// A unit that is made at the start, out of this text.
pub(super) fn written(name: &[u8], by: &[u8], text: &[u8]) -> Unit {
    Unit {
        name: name.to_vec(),
        path: by.to_vec(),
        lines: vec![Arc::new(lines(by, text))],
        of_the_administrator: false,
        when: Happens::default(),
        only: None,
        whose: None,
    }
}

/// Which units are started, while more and more are asked for.
#[derive(Debug, Default)]
pub(crate) struct Walk {
    seen: BTreeSet<Vec<u8>>,
    ahead: VecDeque<(Vec<u8>, Happens)>,
    /// Looked at when nothing is left that is started on the way up.
    later: VecDeque<(Vec<u8>, Happens)>,
    /// Asked for in a branch of a script. Looked at when nothing is left that is
    /// started in any case.
    perhaps: VecDeque<(Vec<u8>, Happens, Option<Only>)>,
    /// Those that nothing else has asked for until now.
    hanging: BTreeSet<Vec<u8>>,
    pub found: BTreeMap<Vec<u8>, Unit>,
    cut: bool,
}

impl Walk {
    /// One that leaves out what was found by this one.
    pub fn also(&self) -> Walk {
        Walk {
            seen: self.seen.clone(),
            ..Walk::default()
        }
    }

    pub fn ask(&mut self, unit: Vec<u8>, when: Happens) {
        match when.on_the_way_up() {
            true => self.ahead.push_back((unit, when)),
            false => self.later.push_back((unit, when)),
        }
    }

    /// The same for one that a script asks for only where something is so.
    pub fn ask_where(&mut self, unit: Vec<u8>, when: Happens, only: Option<Only>) {
        match only {
            None => self.ask(unit, when),
            Some(_) => self.perhaps.push_back((unit, when, only)),
        }
    }

    /// Go on until nothing more is asked for. Gives back the units that are
    /// new, each once, whatever names it was asked for by; and once more where it
    /// hung on something and now something else starts it in any case.
    pub fn go_on(&mut self, units: &Units) -> Vec<Unit> {
        let mut new = Vec::new();
        loop {
            let next = self.ahead.pop_front().or_else(|| self.later.pop_front());
            let mut next = next.map(|(unit, when)| (unit, when, None));
            if next.is_none() && new.is_empty() {
                next = self.perhaps.pop_front();
            }
            let Some((unit, when, only)) = next else {
                break;
            };
            if self.seen.len() >= UNITS_MAX {
                if !std::mem::replace(&mut self.cut, true) {
                    let says = format!("more than {UNITS_MAX} units are started");
                    tell(&mut units.unseen.borrow_mut(), says);
                }
                break;
            }
            let own = units.own_name(&unit);
            // A template by itself is nothing that can be started.
            if template(&own).is_some_and(|(_, instance)| instance.is_empty()) {
                continue;
            }
            let is_sure_now = only.is_none() && self.hanging.remove(&own);
            if !self.seen.insert(own.clone()) && !is_sure_now {
                if let Some(known) = self.found.get(&own).filter(|_| own != unit) {
                    let known = known.clone();
                    self.found.insert(unit, known);
                }
                continue;
            }
            let Some(mut loaded) = units.load(&own) else {
                continue;
            };
            loaded.when = when;
            loaded.only = only;
            if only.is_some() {
                self.hanging.insert(own.clone());
            }
            for (other, by_preset) in units.asked_for(&loaded) {
                self.ask_where(other, when, only.or(by_preset));
            }
            for key in ["Wants", "Requires", "BindsTo", "Upholds"] {
                for other in loaded.named("Unit", key) {
                    self.ask_where(loaded.asks_for(&other), when, only);
                }
            }
            for (key, happens) in [
                ("OnFailure", "another unit fails"),
                ("OnSuccess", "another unit has ended"),
            ] {
                for other in loaded.named("Unit", key) {
                    self.ask_where(loaded.asks_for(&other), when.or(happens), only);
                }
            }
            for other in loaded.named("Service", "Sockets") {
                self.ask_where(other, when, only);
            }
            if loaded.last("Service", "Type") == Some(b"dbus") {
                self.ask_where(b"dbus.socket".to_vec(), when, only);
            }
            // Everything but targets and mounts asks for the common beginning
            // unless it says that it does not.
            let common = [&b".service"[..], b".socket", b".timer", b".path"];
            let defaults = loaded.last("Unit", "DefaultDependencies");
            if common.contains(&kind(&own)) && defaults.is_none_or(is_yes) {
                self.ask_where(b"sysinit.target".to_vec(), when, only);
            }
            // What a service needs to be mounted.
            for key in ["RequiresMountsFor", "WantsMountsFor"] {
                for path in loaded.named("Unit", key) {
                    let mut above = &path[..];
                    while above.len() > 1 {
                        self.ask_where(unit_of(above), when, only);
                        above = split(above).0;
                    }
                }
            }
            if let Some((other, happens)) = Units::answers_with(&loaded) {
                self.ask_where(other, when.then(happens), only);
            }
            // What it asks for is started all the same.
            if units.waits_for_a_word(&loaded) {
                continue;
            }
            if own != unit {
                self.found.insert(unit, loaded.clone());
            }
            self.found.insert(own, loaded.clone());
            new.push(loaded);
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;
    use crate::text::shown;

    fn text(words: &[Vec<u8>]) -> Vec<String> {
        words.iter().map(|word| shown(word)).collect()
    }

    #[test]
    fn a_line_falls_into_words() {
        assert_eq!(
            text(&words(b"a  'b c' \"d\\\"e\"f \\x")),
            ["a", "b c", "d\"ef", "x"]
        );
    }

    fn system() -> Little {
        let little = Little::new();
        let units = "/usr/lib/systemd/system";
        little
            .file(
                &format!("{units}/basic.target"),
                0o644,
                "[Unit]\nWants=sockets.target\n",
            )
            .file(
                &format!("{units}/multi-user.target"),
                0o644,
                "[Unit]\nRequires=basic.target\n",
            )
            .file(
                &format!("{units}/graphical.target"),
                0o644,
                "[Unit]\nRequires=multi-user.target\n",
            )
            .file(
                &format!("{units}/sockets.target"),
                0o644,
                "[Unit]\nDescription=x\n",
            )
            .link(&format!("{units}/default.target"), "graphical.target")
            .link("/lib", "usr/lib");
        little
    }

    #[test]
    fn what_is_enabled_is_started() {
        let little = system();
        let units = "/usr/lib/systemd/system";
        little
            .file(
                &format!("{units}/a.service"),
                0o644,
                "[Unit]\nWants=c.service\n[Service]\nEnvironmentFile=-/etc/default/a\n\
                 ExecStart=-/usr/sbin/a -p ${PORT} \\\n  $OPTS %i\n",
            )
            .file("/etc/default/a", 0o644, "PORT=\"23\"\nOPTS='-l /bin/sh'\n")
            .file(
                &format!("{units}/b@.service"),
                0o644,
                "[Service]\nUser=b\nExecStart=@/usr/sbin/b B %i\n",
            )
            .file(
                &format!("{units}/c.service"),
                0o644,
                "[Service]\nExecStart=/usr/sbin/c\n",
            )
            .file(
                &format!("{units}/idle.service"),
                0o644,
                "[Service]\nExecStart=/usr/sbin/idle\n",
            )
            .file(
                &format!("{units}/d.socket"),
                0o644,
                "[Socket]\nAccept=yes\n",
            )
            .file(
                &format!("{units}/d@.service"),
                0o644,
                "[Service]\nExecStart=/usr/sbin/d\n",
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/a.service",
                &format!("{units}/a.service"),
            )
            .link(
                "/etc/systemd/system/multi-user.target.wants/b@x.service",
                &format!("{units}/b@.service"),
            )
            .link(
                "/etc/systemd/system/sockets.target.wants/d.socket",
                &format!("{units}/d.socket"),
            );
        let found = Units::of(&little.tree).unwrap();
        let started = found.started();
        let names: Vec<String> = started.keys().map(|name| shown(name)).collect();
        assert_eq!(
            names,
            [
                "a.service",
                "b@x.service",
                "basic.target",
                "c.service",
                "d.socket",
                "d@1.service",
                "default.target",
                "graphical.target",
                "multi-user.target",
                "sockets.target",
            ]
        );
        let commands = |unit: &str| found.commands(&started[unit.as_bytes()]);
        assert_eq!(
            text(&commands("a.service")[0]),
            ["/usr/sbin/a", "-p", "23", "-l", "/bin/sh", ""]
        );
        assert_eq!(text(&commands("b@x.service")[0]), ["/usr/sbin/b", "x"]);
        assert!(!started[&b"b@x.service"[..]].as_root());
        assert!(started[&b"a.service"[..]].as_root());
    }

    #[test]
    fn a_unit_can_be_masked_and_changed_from_beside() {
        let little = system();
        let units = "/usr/lib/systemd/system";
        little
            .file(
                &format!("{units}/a.service"),
                0o644,
                "[Service]\nExecStart=/usr/sbin/old\n",
            )
            .file(
                "/etc/systemd/system/a.service.d/new.conf",
                0o644,
                "[Service]\nExecStart=\nExecStart=/usr/sbin/new\n",
            )
            .file(
                &format!("{units}/b.service"),
                0o644,
                "[Service]\nExecStart=/usr/sbin/b\n",
            )
            .link("/etc/systemd/system/b.service", "/dev/null")
            .link(
                "/etc/systemd/system/basic.target.wants/a.service",
                &format!("{units}/a.service"),
            )
            .link(
                "/etc/systemd/system/basic.target.wants/b.service",
                &format!("{units}/b.service"),
            );
        let units = Units::of(&little.tree).unwrap();
        let started = units.started();
        assert!(!started.contains_key(&b"b.service"[..]));
        let commands = units.commands(&started[&b"a.service"[..]]);
        assert_eq!(commands.len(), 1);
        assert_eq!(text(&commands[0]), ["/usr/sbin/new"]);
    }

    #[test]
    fn a_system_without_units_has_none() {
        let little = Little::new();
        little.dir("/etc/systemd/system", 0o755);
        assert!(Units::of(&little.tree).is_none());
    }
}
