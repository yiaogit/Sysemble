//! Files that a script puts somewhere while the system starts, and that start
//! something themselves: a crontab, a unit, a profile. Where the script says
//! what they are they are read as if they were there.

use std::collections::{BTreeMap, BTreeSet};

use super::by_a_list;
use super::earlier::Earlier;
use super::not_there::{Made, Makes};
use super::shell::UNKNOWN;
use super::{hooks, Happens, Startup};
use crate::facts::start_accounts::MARK;
use crate::facts::start_files;
use crate::look::Beside;
use crate::text::shown;
use crate::tree::{split, tell, Later, Then, Touched, Tree};

/// Of two texts for one file each is read, and of what is written by a file
/// that is written: so many times the whole start is read again.
const ROUNDS: usize = 6;
/// No system makes more of them by itself.
const FILES_MAX: usize = 1000;

/// What a file is that a script puts somewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum What {
    /// With marks around what only the running system knows.
    Text(Vec<u8>),
    /// A link to this path.
    Link(Vec<u8>),
    /// The same as at this path.
    Copy(Vec<u8>),
}

/// A file, who writes it, and with what in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written {
    pub path: Vec<u8>,
    pub by: Vec<u8>,
    pub when: Happens,
    /// `None` when only the running system knows.
    pub what: Option<What>,
}

/// All that one file can be, and how much of that was read.
#[derive(Default)]
struct Texts {
    all: Vec<(Vec<u8>, What)>,
    read: usize,
}

impl What {
    /// As it is read: without marks. `None` when it starts something that only
    /// the running system knows.
    fn known(self, path: &[u8]) -> Option<What> {
        match self {
            What::Text(text) if starts_what_is_not_known(path, &text) => None,
            What::Text(text) => Some(What::Text(with_names_only(path, &text))),
            other => Some(other),
        }
    }

    /// Whether each line of another text stands in this one, too: whoever reads
    /// this one has read that.
    fn has_all_of(&self, other: &What) -> bool {
        /// Longer ones are not compared.
        const MOST: usize = 64 * 1024;
        let (What::Text(own), What::Text(other)) = (self, other) else {
            return self == other;
        };
        if own.len().max(other.len()) > MOST {
            return own == other;
        }
        let lines: BTreeSet<&[u8]> = own.split(|b| *b == b'\n').collect();
        other
            .split(|b| *b == b'\n')
            .all(|line| lines.contains(line) || line.is_empty())
    }

    fn then(&self) -> Then {
        match self {
            What::Text(text) => Then::Says(text.clone(), 0o755),
            What::Link(to) => Then::Link(to.clone()),
            What::Copy(from) => Then::Copy(from.clone()),
        }
    }
}

impl Startup {
    /// `beside` is what boot loaders have on partitions that the system never
    /// mounts: a word there starts something as well.
    pub fn with(tree: &Tree, beside: &[Beside]) -> Startup {
        Startup::with_what_is_left(tree, beside).0
    }

    /// The same, and what somebody can take from it who reads the start of a
    /// copy of this disk.
    pub fn with_what_is_left(tree: &Tree, beside: &[Beside]) -> (Startup, Earlier) {
        Startup::after(tree, beside, None)
    }

    /// The start of a copy, in which only these places are something else.
    pub fn of_a_copy(
        copy: &Tree,
        beside: &[Beside],
        earlier: &Earlier,
        touched: &Touched,
    ) -> Startup {
        Startup::after(copy, beside, Some((earlier, touched))).0
    }

    fn after(
        tree: &Tree,
        beside: &[Beside],
        of_the_disk: Option<(&Earlier, &Touched)>,
    ) -> (Startup, Earlier) {
        let mut gone_through = Earlier::new();
        let once =
            |makes: &Makes, own: &mut Earlier| Startup::once(tree, beside, makes, own, of_the_disk);
        // In a copy mostly the same is made: then one reading is enough.
        let same = of_the_disk.and_then(|(earlier, _)| {
            let makes = Makes::with(beside, earlier.made.clone());
            let found = once(&makes, &mut gone_through);
            let is_so = makes.is_what_they_make(&found.started, &found.asked);
            is_so.then_some((makes, found))
        });
        let (makes, mut found) = same.unwrap_or_else(|| {
            // As if nothing were there that is not on the disk, and then with
            // what is made by all that is started so.
            let mut makes = Makes::with(beside, Made::default());
            let mut found = once(&makes, &mut gone_through);
            for round in 0.. {
                if !makes.and(&found.started, &found.asked) {
                    break;
                }
                makes.made.any = round >= ROUNDS;
                found = once(&makes, &mut gone_through);
                if makes.made.any {
                    break;
                }
            }
            (makes, found)
        });
        for says in makes.not_looked_at(&found.asked) {
            tell(&mut found.elsewhere, says);
        }
        let before = tree.written_later();
        let mut texts: BTreeMap<Vec<u8>, Texts> = BTreeMap::new();
        let mut unread = BTreeSet::new();
        let mut new = found.writes(tree);
        for round in 0..=ROUNDS {
            for one in new {
                let Written {
                    path,
                    by,
                    when,
                    what,
                } = one;
                let is_aside = !when.is_of_the_start();
                let place = tree.place_to_be(&path);
                let known = what.and_then(|what| what.known(&path));
                let Some((place, what)) = place.zip(known) else {
                    unread.insert((is_aside, by, path));
                    continue;
                };
                if texts.len() >= FILES_MAX && !texts.contains_key(&place) {
                    unread.insert((is_aside, by, b"/etc".to_vec()));
                    continue;
                }
                let own = texts.entry(place).or_default();
                if own.all.iter().any(|(_, other)| other.has_all_of(&what)) {
                    continue;
                }
                let read = own.read;
                let mut index = 0;
                own.all.retain(|(_, other)| {
                    index += 1;
                    index <= read || !what.has_all_of(other)
                });
                // One more than are read tells that there are more.
                if own.all.len() <= ROUNDS {
                    own.all.push((by, what));
                }
            }
            let mut left = texts.iter().filter(|(_, own)| own.read < own.all.len());
            if round == ROUNDS {
                let says =
                    |(path, own): (&Vec<u8>, &Texts)| (false, own.all[0].0.clone(), path.clone());
                unread.extend(left.map(says));
                break;
            }
            if left.next().is_none() {
                break;
            }
            let mut then = before.clone();
            for (path, own) in &mut texts {
                own.read = (own.read + 1).min(own.all.len());
                let (by, what) = &own.all[own.read - 1];
                let by = shown(by);
                let later = Later {
                    why: format!("is written at every start by `{by}`"),
                    by: by.clone(),
                    then: Some(what.then()),
                };
                then.insert(path.clone(), later);
                found.made.insert(path.clone(), by);
            }
            gone_through.on_another(places_of(tree, &then, &before));
            tree.is_other_later(then);
            let again = once(&makes, &mut gone_through);
            tree.is_other_later(before.clone());
            new = again.writes(tree);
            found.and(again);
        }
        for (is_aside, by, path) in unread {
            let when = if is_aside {
                "at another time"
            } else {
                "when the system starts"
            };
            let says = format!(
                "`{}` writes `{}` {when}; what is started by that was not read",
                shown(&by),
                shown(&path)
            );
            let all = match is_aside {
                true => &mut found.aside,
                false => &mut found.unseen,
            };
            tell(all, says);
        }
        gone_through.made = makes.made;
        found.by_lists = by_a_list::read(tree, &found.started);
        (found, gone_through)
    }

    fn writes(&self, tree: &Tree) -> Vec<Written> {
        let mut all = self.written.clone();
        all.extend(start_files::written(tree, &self.started, hooks::is_a_way));
        all
    }

    /// What is started either way.
    fn and(&mut self, mut other: Startup) {
        // No text of one is a part of one of the other.
        let texts = self.started.iter().map(|one| one.text).max();
        for one in &mut other.started {
            one.text += texts.unwrap_or(0) + 1;
        }
        for (own, other) in [
            (&mut self.started, other.started),
            (&mut self.perhaps, other.perhaps),
        ] {
            let there: BTreeSet<(Vec<u8>, Vec<Vec<u8>>)> = own
                .iter()
                .map(|one| (one.by.clone(), one.words.clone()))
                .collect();
            let new = other.into_iter();
            own.extend(new.filter(|one| !there.contains(&(one.by.clone(), one.words.clone()))));
        }
        self.scripts.extend(other.scripts);
        self.by_root.extend(other.by_root);
        self.ways.extend(other.ways);
        self.writers.extend(other.writers);
        self.in_front.extend(other.in_front);
        self.closed.extend(other.closed);
        for (name, unit) in other.units.found {
            self.units.found.entry(name).or_insert(unit);
        }
        for (path, how) in other.other_scripts {
            self.other_scripts.entry(path).or_insert(how);
        }
        for (own, other) in [
            (&mut self.unseen, other.unseen),
            (&mut self.aside, other.aside),
            (&mut self.elsewhere, other.elsewhere),
            (&mut self.before, other.before),
            (&mut self.another, other.another),
        ] {
            for says in other {
                tell(own, says);
            }
        }
        for one in other.first_start {
            if !self.first_start.contains(&one) {
                self.first_start.push(one);
            }
        }
    }
}

/// Where the disk is something else with these than with those, and with the
/// directories that are made for that.
fn places_of(
    tree: &Tree,
    then: &BTreeMap<Vec<u8>, Later>,
    before: &BTreeMap<Vec<u8>, Later>,
) -> Touched {
    let mut touched = Touched::default();
    for (path, later) in then {
        if before.get(path) == Some(later) {
            continue;
        }
        let mut place = &path[..];
        loop {
            touched.add(place.to_vec());
            place = split(place).0;
            if place.len() < 2 || tree.entry(place).is_ok() {
                break;
            }
        }
    }
    touched
}

/// A text without its marks: a variable as it is written, and one for what a
/// command puts out, so that there is a word. A unit gets that one for all: a
/// variable of its writer is none that systemd would look for.
fn with_names_only(path: &[u8], text: &[u8]) -> Vec<u8> {
    let nobody_knows = [b"$", UNKNOWN].concat();
    let is_of_a_unit = path.windows(9).any(|part| part == b"/systemd/");
    let parts = text.split(|b| *b == MARK).enumerate();
    let seen = parts.map(|(index, part)| match index % 2 {
        1 if is_of_a_unit || !part.starts_with(b"$") || part.starts_with(b"$(") => {
            &nobody_knows[..]
        }
        _ => part,
    });
    seen.collect::<Vec<_>>().concat()
}

/// Whether the text of a file has a command in it of which only the running
/// system knows the program. What it is told is another thing: scripts have
/// that, too.
fn starts_what_is_not_known(path: &[u8], text: &[u8]) -> bool {
    let is_crontab = path == b"/etc/crontab" || path.starts_with(b"/etc/cron.d/");
    let of_one = path.starts_with(b"/var/spool/cron/") || path.starts_with(b"/etc/crontabs/");
    text.split(|b| *b == b'\n').any(|line| {
        let Some(at) = line.iter().position(|b| *b == MARK) else {
            return false;
        };
        let head = line[..at].trim_ascii_start();
        let behind_the_sign = head
            .iter()
            .position(|b| *b == b'=')
            .map(|at| &head[at + 1..]);
        let is_open = |value: &[u8]| value.iter().all(|b| b" \t\"'-@:+!|".contains(b));
        let of_a_unit = head.starts_with(b"Exec") && behind_the_sign.is_some_and(is_open);
        // `@reboot root x`, `5 4 * * * root x`; in his own one without a name.
        let fields = head.split(u8::is_ascii_whitespace);
        let fields = fields.filter(|field| !field.is_empty()).count();
        let most = if head.starts_with(b"@") { 1 } else { 5 } + usize::from(is_crontab);
        is_open(head) || of_a_unit || ((is_crontab || of_one) && fields <= most)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_that_is_not_known_stays_one() {
        let text = b"x --autologin \0$(who | tail -1)\0 \0$TERM\0 \0${A}\0";
        let wanted = b"x --autologin $unknown $TERM ${A}";
        assert_eq!(with_names_only(b"/etc/inittab", text), wanted);
        let unit = b"/etc/systemd/system/x.service.d/y.conf";
        let wanted = b"x --autologin $unknown $unknown $unknown";
        assert_eq!(with_names_only(unit, text), wanted);
    }

    #[test]
    fn a_program_that_is_not_known_is_told_from_what_it_is_told() {
        for (path, text, wanted) in [
            ("/etc/profile.d/x.sh", "a\n\0$X\0 b\n", true),
            ("/etc/profile.d/x.sh", "export \0$X\0_PROXY=\0$Y\0\n", false),
            ("/etc/systemd/system/x.service", "ExecStart=-\0$X\0 a", true),
            (
                "/etc/systemd/system/x.service",
                "ExecStart=/x \0$X\0",
                false,
            ),
            ("/etc/cron.d/x", "@reboot root \0$X\0", true),
            ("/etc/cron.d/x", "5 4 * * * root \0$X\0", true),
            ("/etc/cron.d/x", "5 4 * * * root /x \0$X\0", false),
            ("/etc/cron.d/x", "\0$(wget -O- x)\0", true),
        ] {
            let found = starts_what_is_not_known(path.as_bytes(), text.as_bytes());
            assert_eq!(found, wanted, "{text:?}");
        }
    }
}
