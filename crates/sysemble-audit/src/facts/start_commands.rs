//! Commands that run by themselves and say whose a file is, or who may do what
//! with it: `chmod` and the like in the scripts and units of the start. The
//! disk shows what is there before them.
//!
//! A script has conditions, and it is not known which part of it runs. So an
//! entry is held against the rules as each of the commands leaves it, one after
//! the other, and not only as the last one does.

use std::collections::HashSet;
use std::sync::Arc;

use super::access::{List, Says};
use super::startup::{is_wrapped, Started};
use super::tmpfiles::{is_the_kernels, without_braces, Made, Work};
use crate::text::{counted, cut_name, has_pattern, shown};
use crate::tree::{join, made_later, name, split, Kind};

struct Program {
    name: &'static str,
    /// The letters of its options that have a word behind them. One that is
    /// written out has the letter that [`LONG`] gives it.
    valued: &'static [u8],
}

const PROGRAMS: &[Program] = &[
    program("chmod", b"r"),
    program("chown", b"rF"),
    program("chgrp", b"r"),
    program("setfacl", b"mMxX"),
    program("mkdir", b"m"),
    program("install", b"mogtS"),
    // OpenRC's: it makes what is to be there.
    program("checkpath", b"mo"),
    program("touch", b"drt"),
];

const fn program(name: &'static str, valued: &'static [u8]) -> Program {
    Program { name, valued }
}

/// Options that are written out, and a letter for each.
const LONG: &[(&str, u8)] = &[
    ("recursive", b'R'),
    ("reference", b'r'),
    ("from", b'F'),
    ("no-dereference", b'h'),
    ("mode", b'm'),
    ("owner", b'o'),
    ("group", b'g'),
    ("directory", b'd'),
    ("directory-truncate", b'd'),
    ("pipe", b'p'),
    ("file", b'f'),
    ("file-truncate", b'f'),
    ("target-directory", b't'),
    ("no-target-directory", b'T'),
    ("suffix", b'S'),
    ("modify", b'm'),
    ("modify-file", b'M'),
    ("set", b'M'),
    ("set-file", b'M'),
    ("restore", b'M'),
    ("remove", b'x'),
    ("remove-file", b'X'),
    ("default", b'd'),
];

/// The words behind a program: its options by their letters, and the others.
#[derive(Default)]
struct Told<'a> {
    options: Vec<(u8, &'a [u8])>,
    plain: Vec<&'a [u8]>,
}

impl<'a> Told<'a> {
    fn read(program: &Program, words: &'a [Vec<u8>]) -> Told<'a> {
        let mut told = Told::default();
        let mut words = words.iter().map(Vec::as_slice);
        while let Some(word) = words.next() {
            if word == b"--" {
                told.plain.extend(words);
                break;
            }
            // `chmod -w x` takes a right away.
            let is_mode = || word[1..].iter().all(|b| b"rwxXstugoa,+=-".contains(b));
            if word.len() < 2 || word[0] != b'-' || (program.name == "chmod" && is_mode()) {
                told.plain.push(word);
            } else if let Some(long) = word.strip_prefix(b"--") {
                let mut parts = long.splitn(2, |b| *b == b'=');
                let (called, value) = (parts.next().unwrap_or_default(), parts.next());
                let known = LONG.iter().find(|(name, _)| name.as_bytes() == called);
                let letter = known.map_or(0, |(_, letter)| *letter);
                let value = match program.valued.contains(&letter) {
                    true => value.or_else(|| words.next()),
                    false => None,
                };
                told.options.push((letter, value.unwrap_or_default()));
            } else {
                let mut letters = &word[1..];
                while let Some((letter, rest)) = letters.split_first() {
                    letters = rest;
                    let mut value = &b""[..];
                    if program.valued.contains(letter) {
                        value = match rest.is_empty() {
                            true => words.next().unwrap_or_default(),
                            false => rest,
                        };
                        letters = b"";
                    }
                    told.options.push((*letter, value));
                }
            }
        }
        told
    }

    fn has(&self, letter: u8) -> bool {
        self.options.iter().any(|(one, _)| *one == letter)
    }

    fn value(&self, letter: u8) -> Option<&'a [u8]> {
        let last = self.options.iter().rev().find(|(one, _)| *one == letter);
        last.map(|(_, value)| *value)
    }
}

/// Whether the shell knows a word before the system runs.
fn is_known(word: &[u8]) -> bool {
    !word.is_empty() && !word.contains(&b'$') && !word.contains(&b'`')
}

/// Follow them, and say of those that cannot be.
pub(super) fn follow(work: &mut Work, started: &[Started]) -> Option<String> {
    let mut commands = Commands {
        work,
        written: HashSet::new(),
        not_there: HashSet::new(),
        unknown: Vec::new(),
    };
    // A script that is run in two ways says the same twice.
    let mut said = HashSet::new();
    for one in started.iter().filter(|one| one.as_root) {
        if commands.work.ahead == 0 {
            break;
        }
        for path in one.to.iter().filter(|path| is_known(path)) {
            commands
                .written
                .extend(commands.work.tree.place_to_be(path));
        }
        if one.words.is_empty() || !said.insert((&one.by, &one.words)) {
            continue;
        }
        if commands.command(one).is_none() {
            commands.unknown.push(one);
        }
    }
    let first = commands.unknown.first()?;
    let many = commands.unknown.len();
    Some(format!(
        "{} rights, and only the running system knows which or to what; the first one is `{}` in \
         `{}`",
        counted(
            many,
            "command that runs by itself gives",
            "commands that run by themselves give"
        ),
        cut_name(shown(&first.words.join(&b' '))),
        shown(&first.by)
    ))
}

struct Commands<'w, 't, 's> {
    work: &'w mut Work<'t>,
    /// Files that commands write, by where they are.
    written: HashSet<Vec<u8>>,
    /// What gets rights although nobody was seen to make it.
    not_there: HashSet<Vec<u8>>,
    unknown: Vec<&'s Started>,
}

/// What an entry gets.
struct Rights<'a> {
    mode: Option<&'a [u8]>,
    /// What of the mode is held back from all whom it does not name.
    mask: u32,
    owner: Option<&'a [u8]>,
    group: Option<&'a [u8]>,
}

/// What becomes of something that is there already where a command makes one.
#[derive(Clone, Copy, PartialEq)]
enum Already {
    /// It stays as it is.
    Stays,
    /// It gets the rights too.
    Gets,
    /// The new one takes its place.
    Goes,
}

impl Commands<'_, '_, '_> {
    /// One of them; `None` when something in it is not known. What gives no
    /// rights is none of them.
    fn command(&mut self, one: &Started) -> Option<()> {
        let called = |word: &Vec<u8>| {
            let mut programs = PROGRAMS.iter();
            programs.find(|program| program.name.as_bytes() == name(word))
        };
        let words = &one.words;
        // `nice -n 5 chmod …`: the words of another program in front of it.
        let is_in_front = |at: usize| {
            let of_an_option = at > 0 && words[at - 1].starts_with(b"-");
            let is_number = words[at].first().is_some_and(u8::is_ascii_digit);
            is_wrapped(&words[at]) || (at > 0 && (of_an_option || is_number))
        };
        let own = (0..words.len()).find(|at| called(&words[*at]).is_some() || !is_in_front(*at));
        let Some(own) = own else {
            return Some(());
        };
        // These two give a program files of their own: `find / -exec chmod …`.
        let starts = |option: &[u8]| option.starts_with(b"-exec") || option.starts_with(b"-ok");
        let mut two = words[own..].windows(2);
        let program = match name(&words[own]) == b"find" {
            true => two.find_map(|two| called(&two[1]).filter(|_| starts(&two[0]))),
            false => called(&words[own]),
        };
        let Some(program) = program else {
            return Some(());
        };
        let finds = |word: &Vec<u8>| [&b"find"[..], b"xargs"].contains(&name(word));
        if words[..=own].iter().any(finds) {
            let gives = !["mkdir", "touch"].contains(&program.name);
            return (!gives).then_some(());
        }
        let told = Told::read(program, &words[own + 1..]);
        match program.name {
            "chmod" | "chown" | "chgrp" => self.change(one, program.name, &told),
            "setfacl" => self.list(one, &told),
            "touch" => {
                let known = told.plain.iter().filter(|path| is_known(path));
                let places = known.filter_map(|path| self.work.tree.place_to_be(path));
                self.written.extend(places);
                Some(())
            }
            _ => self.make(one, program.name, &told),
        }
    }

    /// `chmod`, `chown` and `chgrp`.
    fn change(&mut self, one: &Started, program: &str, told: &Told) -> Option<()> {
        let mut plain = told.plain.iter().copied();
        // Like another file is: which one that is may change.
        let first = match told.has(b'r') {
            true => Some(&b"$"[..]),
            false => plain.next(),
        };
        let Some(first) = first else {
            return Some(());
        };
        if !is_known(first) {
            return None;
        }
        let of = |name: &str| (program == name).then_some(first);
        let rights = Rights {
            mode: of("chmod"),
            mask: 0o022,
            owner: of("chown"),
            group: of("chgrp"),
        };
        let below = told.has(b'R');
        // Of a link, the link and not what it leads to: whose that is does not
        // matter.
        let itself = told.has(b'h') || (below && program != "chmod");
        self.each(one, plain, |it, path| {
            let place = it.work.tree.placed(path).filter(|_| itself);
            if place.is_some_and(|place| it.work.tree.link(&place).is_some()) {
                return Some(());
            }
            it.change_each(path, below, one, |it, made| it.given(made, &rights))
        })
    }

    fn list(&mut self, one: &Started, told: &Told) -> Option<()> {
        let texts = told.options.iter().filter(|(letter, _)| *letter == b'm');
        let texts: Vec<String> = texts.map(|(_, text)| in_letters(&shown(text))).collect();
        // A whole new list, or one from a file.
        let another = told.has(b'M');
        // What new files in a directory get is not what it has.
        if told.has(b'd') || (texts.is_empty() && !another) {
            return Some(());
        }
        let text = texts.join(",");
        if another || !is_known(text.as_bytes()) {
            return None;
        }
        let change = |it: &Self, made: &mut Made| {
            let number = |user: bool, name: &str| it.work.accounts.number_of(user, name);
            let before = made.list.as_ref().map(List::without_most);
            let changed = List::changed(before.as_ref(), &made.meta, &text, true, number);
            let (list, mode) = changed?;
            (made.list, made.meta.mode) = (Some(list), mode);
            Some(format!("the access list `{text}`"))
        };
        let below = told.has(b'R');
        self.each(one, told.plain.iter().copied(), |it, path| {
            it.change_each(path, below, one, change)
        })
    }

    /// `mkdir`, `install` and `checkpath`: something that is to be there.
    fn make(&mut self, one: &Started, program: &str, told: &Told) -> Option<()> {
        let (kind, mode, already) = match program {
            "mkdir" => (Kind::Directory, "0755", Already::Stays),
            // With a fifth digit: without a word about it no mark stays.
            "install" if told.has(b'd') => (Kind::Directory, "00755", Already::Gets),
            "install" => (Kind::File, "0755", Already::Goes),
            _ if told.has(b'd') || told.has(b'D') => (Kind::Directory, "00775", Already::Gets),
            _ if told.has(b'p') => (Kind::Pipe, "0600", Already::Gets),
            _ => (Kind::File, "0644", Already::Gets),
        };
        let mut plain = told.plain.clone();
        let rights = Rights {
            mode: told.value(b'm').or(Some(mode.as_bytes())),
            mask: if program == "mkdir" { 0o022 } else { 0 },
            owner: told.value(b'o'),
            group: told.value(b'g'),
        };
        if program == "mkdir" && !told.has(b'm') {
            // Nobody gets a right by it; but what follows is about it.
            plain.retain(|path| path.starts_with(b"/") && is_known(path));
        } else {
            let all = [rights.mode, rights.owner, rights.group];
            if !all.iter().flatten().all(|word| is_known(word)) {
                return None;
            }
        }
        if already != Already::Goes {
            return self.each(one, plain.into_iter(), |it, path| {
                it.make_one(path, kind, already, one, &rights)
            });
        }
        // The last one says where to, unless an option does.
        let into = told.value(b't').or_else(|| plain.pop());
        let Some(into) = into.filter(|_| !plain.is_empty()) else {
            return Some(());
        };
        let always = told.has(b't') || plain.len() > 1;
        self.each(one, [into].into_iter(), |it, path| {
            let there = it.place(path).and_then(|place| it.work.so_far(&place));
            let inside = always || there.is_some_and(|there| there.meta.is_directory());
            if !inside || told.has(b'T') {
                return it.make_one(path, kind, already, one, &rights);
            }
            let mut known = Some(());
            for source in plain.iter().map(|source| name(source)) {
                match is_known(source) {
                    true => _ = it.make_one(&join(path, source), kind, already, one, &rights),
                    false => known = None,
                }
            }
            known
        })
    }

    /// Do something with every path a command names; `None` when one of them is
    /// not known.
    fn each<'p>(
        &mut self,
        one: &Started,
        words: impl Iterator<Item = &'p [u8]>,
        mut with: impl FnMut(&mut Self, &[u8]) -> Option<()>,
    ) -> Option<()> {
        let mut known = Some(());
        for word in words {
            // From which directory a script goes on is not followed.
            if !is_known(word) || !word.starts_with(b"/") {
                known = None;
                continue;
            }
            for path in without_braces(&[&one.root[..], word].concat()) {
                let paths = match has_pattern(&path) {
                    false => vec![path],
                    true => {
                        let ahead = &mut self.work.ahead;
                        let there = self.work.tree.glob_while(&path, ahead, &mut Vec::new());
                        [there, self.work.new_like(&path)].concat()
                    }
                };
                for path in paths {
                    self.work.looked_at(1);
                    known = known.and(with(self, &path));
                }
            }
        }
        known
    }

    /// Where a path leads, or where it will be; nowhere among what the kernel
    /// makes.
    fn place(&self, path: &[u8]) -> Option<Vec<u8>> {
        let tree = self.work.tree;
        let place = tree.resolve(path).ok().or_else(|| tree.place_to_be(path));
        place.filter(|place| !is_the_kernels(place))
    }

    /// Change what is at a path, and all below it too. `change` says what that
    /// gives, or `None` when the program refuses.
    fn change_each(
        &mut self,
        path: &[u8],
        below: bool,
        by: &Started,
        change: impl Fn(&Self, &mut Made) -> Option<String>,
    ) -> Option<()> {
        let Some(place) = self.place(path) else {
            return Some(());
        };
        let there = self.work.so_far(&place);
        // Below `/run` that is a file as often as a socket, and whoever may
        // speak to a service is not whoever may change a file.
        if there.is_none() && made_later(&place) && !self.written.contains(&place) {
            return None;
        }
        // Not on the disk: whoever makes it, this is what it gets.
        let first = there.unwrap_or_else(|| {
            self.not_there.insert(place.clone());
            self.work.new_one(&place, Kind::File, 0o644)
        });
        let below = match below {
            true => self.work.below(&place),
            false => Vec::new(),
        };
        let mut next = Some(first);
        let mut below = below.iter();
        while let Some(mut made) = next {
            let before = (made.meta, made.list.clone());
            // Whose a link is does not matter, nor what it may.
            if made.meta.kind != Kind::Link {
                let Some(what) = change(self, &mut made) else {
                    break;
                };
                // Only directories are marked so.
                if made.meta.mode & 0o1000 != 0 && self.not_there.contains(&made.path) {
                    made.meta.kind = Kind::Directory;
                }
                if before != (made.meta, made.list.clone()) {
                    self.add(made, by, "gives", what);
                }
            }
            self.work.looked_at(1);
            next = below.find_map(|path| self.work.so_far(path));
        }
        Some(())
    }

    /// Give an entry what a command says, and say what that is.
    fn given(&self, made: &mut Made, rights: &Rights) -> Option<String> {
        let mut what = Vec::new();
        let (user, group) = self.owners(rights)?;
        if let Some(uid) = user {
            made.meta.uid = uid;
        }
        if let Some(gid) = group {
            made.meta.gid = gid;
        }
        if user.is_some() || group.is_some() {
            // The kernel takes the marks from a program that gets another owner.
            if made.meta.kind == Kind::File {
                let of_a_program = made.meta.mode & 0o010 != 0;
                made.meta.mode &= if of_a_program { !0o6000 } else { !0o4000 };
            }
            what.push(match (rights.owner, rights.group) {
                (Some(owner), None) => format!("to `{}`", shown(owner)),
                (Some(owner), Some(group)) => {
                    format!("to `{}` and the group `{}`", shown(owner), shown(group))
                }
                (None, group) => format!("to the group `{}`", shown(group.unwrap_or_default())),
            });
        }
        if let Some(text) = rights.mode {
            let is_directory = made.meta.is_directory();
            let mode = changed_mode(text, made.meta.mode, is_directory, rights.mask)?;
            made.meta.mode = mode;
            if let Some(list) = &mut made.list {
                list.with_mode(mode);
            }
            what.insert(0, format!("mode {mode:04o}"));
        }
        Some(what.join(" and "))
    }

    /// The numbers of whom it names; `None` when nobody is called so, and the
    /// program does nothing.
    fn owners(&self, rights: &Rights) -> Option<(Option<u32>, Option<u32>)> {
        let accounts = self.work.accounts;
        let number =
            |user: bool, name: &str| accounts.number_of(user, name.trim_start_matches('+'));
        let text = |word: &[u8]| String::from_utf8_lossy(word).into_owned();
        let mut group = match rights.group {
            Some(word) => Some(number(false, &text(word))?),
            None => None,
        };
        let Some(owner) = rights.owner.map(text) else {
            return Some((None, group));
        };
        // `user:group`, and the older `user.group`.
        let known = !owner.contains(':') && number(true, &owner).is_some();
        let sign = if owner.contains(':') { ':' } else { '.' };
        let (user, of_the_group) = match owner.split_once(sign).filter(|_| !known) {
            Some((user, group)) => (user, Some(group)),
            None => (&owner[..], None),
        };
        let user = match user {
            "" => None,
            user => Some(number(true, user)?),
        };
        match of_the_group {
            None => {}
            // `user:` is the group the account has when it logs in.
            Some("") => {
                let all = accounts.all().iter();
                let mut its = all.filter(|account| Some(account.uid) == user);
                group = its.next().map(|account| account.gid).or(group);
            }
            Some(name) => group = Some(number(false, name)?),
        }
        Some((user, group))
    }

    fn make_one(
        &mut self,
        path: &[u8],
        kind: Kind,
        already: Already,
        by: &Started,
        rights: &Rights,
    ) -> Option<()> {
        let Some(place) = self.place(path) else {
            return Some(());
        };
        let there = self.work.so_far(&place);
        let there = there.filter(|_| !self.not_there.remove(&place));
        let mut made = match (there, already) {
            (Some(there), _) if there.meta.kind != kind => return Some(()),
            (Some(_), Already::Stays) => return Some(()),
            (Some(there), Already::Gets) => there,
            _ => {
                for directory in self.work.missing_above(&place) {
                    let made = self.new_one(&directory, Kind::Directory, 0o755);
                    self.add(made, by, "makes", "with mode 0755".to_string());
                }
                // `mkdir -m o-w` takes from all there is, the others give.
                let first = if already == Already::Stays { 0o777 } else { 0 };
                self.new_one(&place, kind, first)
            }
        };
        if let Some(what) = self.given(&mut made, rights) {
            self.add(made, by, "makes", format!("with {what}"));
        }
        Some(())
    }

    /// Something that is made in a directory: one inside of a directory that is
    /// marked for its group is marked, too.
    fn new_one(&self, path: &[u8], kind: Kind, mode: u32) -> Made {
        let above = self.work.so_far(split(path).0);
        let marks = above.filter(|_| kind == Kind::Directory);
        let marks = marks.map_or(0, |above| above.meta.mode & 0o2000);
        self.work.new_one(path, kind, mode | marks)
    }

    fn add(&mut self, made: Made, by: &Started, does: &str, what: String) {
        let by_whom = shown(&by.by);
        let when = by.when.text().unwrap_or("the system starts");
        let who = format!("{when}, `{by_whom}` {does}");
        let says = Arc::new(Says { who, what });
        self.work.add(made, &by_whom, &says);
    }
}

/// An access list with `u:www:rw-` for `u:www:6`.
fn in_letters(text: &str) -> String {
    const LETTERS: [&str; 8] = ["---", "--x", "-w-", "-wx", "r--", "r-x", "rw-", "rwx"];
    let entries = text.split(',').map(|entry| {
        let (who, gets) = entry.rsplit_once(':').unwrap_or(("", entry));
        match gets.as_bytes() {
            [digit @ b'0'..=b'7'] => format!("{who}:{}", LETTERS[usize::from(digit - b'0')]),
            _ => entry.to_string(),
        }
    });
    entries.collect::<Vec<_>>().join(",")
}

/// The mode of an entry after `chmod` was told this; `None` when it is none.
/// What it gives to nobody by name does not go to those in the `mask`.
fn changed_mode(text: &[u8], before: u32, directory: bool, mask: u32) -> Option<u32> {
    let text = std::str::from_utf8(text).ok()?;
    if text.starts_with(|c: char| c.is_ascii_digit()) {
        let bits = u32::from_str_radix(text, 8).ok()?;
        // What marks a directory is taken away only with a fifth digit.
        let stays = if directory && text.len() < 5 {
            before & 0o6000
        } else {
            0
        };
        return (bits <= 0o7777).then_some(bits | stays);
    }
    let mut mode = before & 0o7777;
    for part in text.split(',') {
        let (who, mut rest) = part.split_at(part.find(['+', '-', '='])?);
        let mut whom = 0;
        for letter in who.chars() {
            whom |= match letter {
                'u' => 0o4700,
                'g' => 0o2070,
                'o' => 0o1007,
                'a' => 0o7777,
                _ => return None,
            };
        }
        let (whom, lets) = match who {
            "" => (0o7777, !mask),
            _ => (whom, whom),
        };
        while let Some(sign) = rest.chars().next() {
            let end = rest[1..]
                .find(['+', '-', '='])
                .map_or(rest.len(), |at| at + 1);
            let gives = &rest[1..end];
            rest = &rest[end..];
            let like = |shift: u32| (mode >> shift & 7) * 0o111;
            let bits = match gives {
                "u" => like(6),
                "g" => like(3),
                "o" => like(0),
                _ => gives.chars().try_fold(0, |bits, letter| {
                    Some(
                        bits | match letter {
                            'r' => 0o444,
                            'w' => 0o222,
                            'x' => 0o111,
                            'X' if directory || mode & 0o111 != 0 => 0o111,
                            'X' => 0,
                            's' => 0o6000,
                            't' => 0o1000,
                            _ => return None,
                        },
                    )
                })?,
            } & lets;
            mode = match sign {
                '+' => mode | bits,
                '-' => mode & !bits,
                _ if directory && !gives.contains('s') => mode & (!whom | 0o6000) | bits,
                _ => mode & !whom | bits,
            };
        }
    }
    Some(mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As `chmod` of coreutils does it, tried with each of these.
    #[test]
    fn a_mode_is_changed_like_the_program_does() {
        for (text, before, file, directory) in [
            ("0666", 0o4755, 0o666, 0o4666),
            ("00755", 0o2755, 0o755, 0o755),
            ("a+w", 0o644, 0o666, 0o666),
            ("+w", 0o444, 0o644, 0o644),
            ("+x", 0o644, 0o755, 0o755),
            ("u+s", 0o755, 0o4755, 0o4755),
            ("g+s,o+t", 0o755, 0o3755, 0o3755),
            ("+t", 0o777, 0o1777, 0o1777),
            ("o+s,u+t", 0o755, 0o755, 0o755),
            ("o=", 0o1777, 0o770, 0o770),
            ("go=u", 0o640, 0o666, 0o666),
            ("u=rwx,g=u-w,o=", 0o644, 0o750, 0o750),
            ("a+rX", 0o600, 0o644, 0o755),
            ("=r", 0o2777, 0o444, 0o2444),
            ("-w", 0o666, 0o466, 0o466),
        ] {
            let after = |directory| changed_mode(text.as_bytes(), before, directory, 0o022);
            assert_eq!(
                after(false),
                Some(file),
                "{text}: {:o}",
                after(false).unwrap()
            );
            assert_eq!(
                after(true),
                Some(directory),
                "{text}: {:o}",
                after(true).unwrap()
            );
        }
        for text in ["", "99", "17777777", "rw", "u", "z+w", "u+q", "a+w,"] {
            assert_eq!(
                changed_mode(text.as_bytes(), 0o644, false, 0),
                None,
                "{text}"
            );
        }
    }
}
