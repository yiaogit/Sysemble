//! Who besides root can read or write an entry: what its permissions say, and
//! the list of further names some files carry (`getfacl` shows it).
//!
//! The permissions do not tell who is on that list. With one, what they show
//! for the group is only the most that anybody on it gets.
//!
//! What an entry is on the disk it need not be once the system runs: some are
//! changed at every start. So each is a [`State`], one of the two.

use std::borrow::Cow;
use std::collections::BTreeMap;

use super::mounts::{real_place, upwards};
use super::startup::first::Init;
use super::Facts;
use crate::text::shown;
use crate::tree::{join, split, within, Meta};

pub(crate) const READ: u16 = 4;
pub(crate) const WRITE: u16 = 2;
/// To start a program, or to go through a directory.
pub(crate) const START: u16 = 1;

/// The list of one entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct List {
    /// What each number gets.
    users: BTreeMap<u32, u16>,
    groups: BTreeMap<u32, u16>,
    own_group: u16,
    everybody: u16,
    /// The most that anybody on it gets, but for the owner and everybody.
    most: Option<u16>,
}

impl List {
    /// The accounts it names, whatever they get.
    pub fn users(&self) -> impl Iterator<Item = u32> + '_ {
        self.users.keys().copied()
    }

    pub fn groups(&self) -> impl Iterator<Item = u32> + '_ {
        self.groups.keys().copied()
    }

    /// As the kernel gives it: a version, then for each entry which kind of
    /// name it is, what it gets, and its number.
    pub fn read(value: &[u8]) -> Result<List, &'static str> {
        const DAMAGED: &str = "it is not written the way the kernel writes one";
        let Some((version, entries)) = value.split_first_chunk::<4>() else {
            return Err(DAMAGED);
        };
        let (entries, rest) = entries.as_chunks::<8>();
        if u32::from_le_bytes(*version) != 2 || !rest.is_empty() {
            return Err(DAMAGED);
        }
        let mut list = List::default();
        for entry in entries {
            let kind = u16::from_le_bytes([entry[0], entry[1]]);
            let gets = u16::from_le_bytes([entry[2], entry[3]]);
            let number = u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]);
            match kind {
                // The owner, who can change the permissions anyway.
                0x01 => {}
                0x02 => _ = list.users.insert(number, gets),
                0x04 => list.own_group = gets,
                0x08 => _ = list.groups.insert(number, gets),
                0x10 => list.most = Some(gets),
                0x20 => list.everybody = gets,
                _ => return Err(DAMAGED),
            }
        }
        Ok(list)
    }

    /// What somebody gets whose entry says `gets`.
    fn left(&self, gets: u16) -> u16 {
        gets & self.most.unwrap_or(7)
    }

    /// What it is after its entry was given another mode: the group's part of
    /// that says the most anybody on the list gets, where it has such a limit.
    pub fn with_mode(&mut self, mode: u32) {
        let own = (mode >> 3) as u16 & 7;
        match &mut self.most {
            Some(most) => *most = own,
            None => self.own_group = own,
        }
        self.everybody = mode as u16 & 7;
    }

    /// What `setfacl` goes on from: the most that anybody gets it finds anew.
    pub fn without_most(&self) -> List {
        List {
            most: None,
            ..self.clone()
        }
    }

    /// The list of an entry after `text` was put into it, with its mode then.
    /// The text is what `setfacl` takes, `u:dev:rw,g:wheel:r`: added to what is
    /// there, or in the place of it. `number` knows accounts (`true`) and
    /// groups by their names. `None` when it is no such text.
    pub fn changed(
        before: Option<&List>,
        meta: &Meta,
        text: &str,
        added: bool,
        number: impl Fn(bool, &str) -> Option<u32>,
    ) -> Option<(List, u32)> {
        // The kernel keeps no longer list.
        const TEXT_MAX: usize = 64 * 1024;
        if text.len() > TEXT_MAX {
            return None;
        }
        let mut list = List::default();
        list.with_mode(meta.mode);
        if let Some(before) = before.filter(|_| added) {
            list = before.clone();
        }
        let mut mode = meta.mode;
        // What new files in a directory get is not what it has itself.
        let entries = || {
            let entries = text.split(',');
            entries.filter(|entry| !entry.starts_with("d:") && !entry.starts_with("default:"))
        };
        // Whether anybody may start it, by its mode or by the text.
        let starts = meta.is_directory()
            || meta.mode & 0o111 != 0
            || entries().any(|entry| entry.ends_with('x'));
        // The most of those the text itself names, where it replaces.
        let (mut named, mut any) = (0, false);
        for entry in entries() {
            let (kind, rest) = entry.split_once(':')?;
            let (name, gets) = match rest.split_once(':') {
                Some((name, gets)) => (name, gets),
                None if matches!(kind, "m" | "mask" | "o" | "other") => ("", rest),
                None => return None,
            };
            let gets = rights(gets, starts)?;
            any = true;
            match (kind, name) {
                ("u" | "user", "") => {
                    mode = mode & !0o700 | u32::from(gets) << 6;
                    continue;
                }
                ("m" | "mask", "") => {
                    list.most = Some(gets);
                    continue;
                }
                ("o" | "other", "") => {
                    list.everybody = gets;
                    continue;
                }
                ("g" | "group", "") => list.own_group = gets,
                ("u" | "user", name) => _ = list.users.insert(number(true, name)?, gets),
                ("g" | "group", name) => _ = list.groups.insert(number(false, name)?, gets),
                _ => return None,
            }
            named |= gets;
        }
        if !any {
            return None;
        }
        let names = list.users.values().chain(list.groups.values());
        let all = names.fold(list.own_group, |all, gets| all | gets);
        if list.most.is_none() && !(list.users.is_empty() && list.groups.is_empty()) {
            list.most = Some(if added { all } else { named });
        }
        let own = list.most.unwrap_or(list.own_group);
        mode = mode & !0o077 | u32::from(own) << 3 | u32::from(list.everybody);
        Some((list, mode))
    }
}

/// `rwX`: a large X is a right to start only where somebody has one, `starts`.
fn rights(text: &str, starts: bool) -> Option<u16> {
    let mut gets = 0;
    for letter in text.chars() {
        gets |= match letter {
            'r' => READ,
            'w' => WRITE,
            'x' => START,
            'X' if starts => START,
            'X' | '-' => 0,
            _ => return None,
        };
    }
    Some(gets)
}

/// One with these further names in it: each is an account (`true`) or a group,
/// its number, and what it gets.
pub(crate) fn make(mode: u32, names: &[(bool, u32, u16)], most: u16) -> Vec<u8> {
    let own = |shift: u32| ((mode >> shift) & 7) as u16;
    let mut entries = vec![(0x01, own(6), u32::MAX)];
    let named = |user: bool, kind: u16| {
        names
            .iter()
            .filter(move |(is_user, ..)| *is_user == user)
            .map(move |(_, number, gets)| (kind, *gets, *number))
    };
    entries.extend(named(true, 0x02));
    entries.push((0x04, own(3), u32::MAX));
    entries.extend(named(false, 0x08));
    entries.push((0x10, most, u32::MAX));
    entries.push((0x20, own(0), u32::MAX));
    let mut bytes = 2u32.to_le_bytes().to_vec();
    for (kind, gets, number) in entries {
        bytes.extend(kind.to_le_bytes());
        bytes.extend(gets.to_le_bytes());
        bytes.extend(number.to_le_bytes());
    }
    bytes
}

/// Whom an entry gives a right, besides its owner.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Given {
    pub everybody: bool,
    /// Its own group.
    pub group: bool,
    /// Those on its list. The kernel looks at it only where the permissions
    /// leave something for the group.
    pub listed_users: Vec<u32>,
    pub listed_groups: Vec<u32>,
}

impl Given {
    fn by(meta: &Meta, list: Option<&List>, right: u16) -> Given {
        let has = |gets: u16| gets & right != 0;
        match list.filter(|_| meta.mode & 0o070 != 0) {
            None => Given {
                everybody: has(meta.mode as u16 & 7),
                group: has((meta.mode >> 3) as u16 & 7),
                ..Given::default()
            },
            Some(list) => {
                let numbers = |names: &BTreeMap<u32, u16>| {
                    let given = names.iter().filter(|(_, gets)| has(list.left(**gets)));
                    given.map(|(number, _)| *number).collect()
                };
                Given {
                    // The two are the same but on a disk somebody wrote to by
                    // hand.
                    everybody: has(meta.mode as u16 & 7) || has(list.everybody),
                    group: has(list.left(list.own_group)),
                    listed_users: numbers(&list.users),
                    listed_groups: numbers(&list.groups),
                }
            }
        }
    }
}

/// Which one somebody is, for whoever has to ask what else he can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Person {
    Everybody,
    /// By the number of an account, whether one has it now or not.
    Number(u32),
    /// Whoever is in this group.
    Member(u32),
}

/// Somebody besides root, and by what he has a right that is not his as the
/// owner or as anybody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Who {
    pub name: String,
    pub person: Person,
    by: String,
}

impl Who {
    fn plainly(person: Person, name: impl Into<String>) -> Who {
        Who {
            name: name.into(),
            person,
            by: String::new(),
        }
    }

    /// `dev` can change it, by the group `staff`
    pub fn can(&self, what: &str) -> String {
        format!("{} can {what}{}", self.name, self.by)
    }
}

/// What came of asking who besides root has a right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Others {
    Nobody,
    These(Who),
    /// Why nobody can say.
    CannotTell(String),
}

impl Others {
    /// Somebody who is known counts before somebody who may be there.
    fn or(self, other: impl FnOnce() -> Others) -> Others {
        match self {
            Others::Nobody => other(),
            Others::These(_) => self,
            Others::CannotTell(_) => match other() {
                Others::These(who) => Others::These(who),
                _ => self,
            },
        }
    }
}

/// File systems that are made once: whatever a mode there says, nobody changes
/// what is in them.
const MADE_ONCE: &[&str] = &["cramfs", "erofs", "iso9660", "romfs", "squashfs"];

/// Directories that are there for everybody to write in once a system runs,
/// whatever the disk has in their place: something in memory is mounted there,
/// or they get their mode at the start.
const FOR_EVERYBODY: &[&[u8]] = &[b"/tmp", b"/var/tmp", b"/dev/shm"];

/// What a report says of an access list that nobody could read.
pub(crate) fn unread(path: &[u8], why: &str) -> String {
    format!(
        "who may use `{}` is not known: its access list cannot be read ({why})",
        shown(path)
    )
}

/// What a command of the start does to an entry, in the parts of a sentence.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Says {
    /// `the system starts, `/etc/init.d/x` gives`: behind "when".
    pub who: String,
    /// `mode 0666`.
    pub what: String,
}

impl Says {
    /// The whole of it, about the entry itself or about the directory that is
    /// open to everybody by it.
    fn sentence(&self, door: Option<&[u8]>) -> String {
        let to = door.map_or("it".to_string(), |door| format!("`{}`", shown(door)));
        format!("{} {to} {}", self.who, self.what)
    }
}

/// An entry as it is on the disk, or as the system makes it at every start.
#[derive(Debug, Clone)]
pub(crate) struct State<'a> {
    pub path: &'a [u8],
    pub meta: Meta,
    /// Everybody can get into the directory it is in.
    pub reachable: bool,
    /// Its number in the walk, when it is on the disk.
    pub index: Option<usize>,
    /// The file whose line makes it so at every start.
    pub by: Option<&'a str>,
    /// Where that is a command: what it does, and to which directory above.
    pub says: Option<(&'a Says, Option<&'a [u8]>)>,
    pub list: Option<Cow<'a, List>>,
    /// Why its list cannot be read.
    pub unread: Option<String>,
}

impl State<'_> {
    pub fn given(&self, right: u16) -> Given {
        Given::by(&self.meta, self.list.as_deref(), right)
    }

    /// Where somebody has to change something: the entry `path`, or the line
    /// about it.
    pub fn place(&self, path: String) -> String {
        match self.by {
            None => path,
            Some(by) => format!("{by}: {path}"),
        }
    }

    /// `why`, with where it comes from when the disk does not show it.
    pub fn since(&self, why: String) -> String {
        match (self.by, self.says) {
            (None, _) => why,
            (_, Some((says, door))) => format!("{why} When {}.", says.sentence(door)),
            _ => format!("{why} The system makes it so at every start."),
        }
    }
}

impl Facts<'_> {
    /// Every entry as it is on the disk, and after them those that are
    /// otherwise from the start on, or are there only then.
    pub fn states(&self) -> impl Iterator<Item = State<'_>> {
        let on_disk = (0..self.walk.entries.len()).map(|index| self.state(index));
        on_disk.chain(self.at_start.iter().map(|made| made.state()))
    }

    /// An entry as it is on the disk, by its number: its list was read with the
    /// files.
    pub fn state(&self, index: usize) -> State<'_> {
        let entry = &self.walk.entries[index];
        let (mut meta, mut reachable) = (entry.meta, entry.reachable);
        // Whoever looks at the disk from outside sees rights there that he gave
        // these files himself.
        let mut places = self.without_rights.iter();
        let is_there = |at: &[u8]| {
            within(&entry.path, at) && self.mounts.over(&entry.path) == self.mounts.over(at)
        };
        if let Some((at, rights)) = places.find(|(at, _)| is_there(at)) {
            meta.mode = match meta.is_directory() {
                true => rights.directory,
                false => rights.file,
            };
            (meta.uid, meta.gid) = (rights.uid, rights.gid);
            reachable &= entry.path == *at || rights.directory & 1 != 0;
        }
        State {
            path: &entry.path,
            meta,
            reachable,
            index: Some(index),
            by: None,
            says: None,
            list: self.contents.lists.get(&index).map(Cow::Borrowed),
            unread: None,
        }
    }

    /// An entry as it is on the disk, by where it really is, and as it is from
    /// the start on when that is something else.
    pub fn states_at<'b>(&'b self, real: &'b [u8]) -> impl Iterator<Item = State<'b>> {
        let on_disk = self.tree.entry(real).ok().map(|meta| {
            let list = match meta.mode & 0o070 {
                0 => Ok(None),
                _ => self.tree.access_list(real).and_then(|value| {
                    let list = value.map(|value| List::read(&value));
                    list.transpose().map_err(str::to_string)
                }),
            };
            let (list, unread) = match list {
                Ok(list) => (list, None),
                Err(why) => (None, Some(unread(real, &why))),
            };
            State {
                path: real,
                meta,
                reachable: true,
                index: None,
                by: None,
                says: None,
                list: list.map(Cow::Owned),
                unread,
            }
        });
        let at_start = self.at_start.of(real).map(|made| made.state());
        on_disk.into_iter().chain(at_start)
    }

    /// Who reads a file with password hashes in it besides root. The group
    /// `shadow` is there so that a few programs can: so does who is in it.
    pub fn others_read_hashes(&self, state: &State) -> Others {
        if let Some(why) = &state.unread {
            return Others::CannotTell(why.clone());
        }
        let gid = state.meta.gid;
        let given = state.given(READ);
        if given.everybody {
            return Others::These(Who::plainly(Person::Everybody, "everybody"));
        }
        let group = match given.group {
            false => Others::Nobody,
            true if gid == 0 || self.accounts.group_name(gid) == Some("shadow") => {
                self.by_group(gid)
            }
            true => {
                let group = self.accounts.call_group(gid);
                Others::These(Who::plainly(
                    Person::Member(gid),
                    format!("the group {group}"),
                ))
            }
        };
        group.or(|| self.listed(&given))
    }

    /// The account that has a number. What belongs to a number that none has is
    /// his who gets that number next.
    fn owner(&self, uid: u32) -> Who {
        let accounts = &self.accounts;
        let person = Person::Number(uid);
        if accounts.has_number(uid) {
            return Who::plainly(person, accounts.call_user(uid));
        }
        let (name, by) = match accounts.lent_to(uid) {
            Some((holder, file)) => (
                format!("`{holder}`"),
                format!(", by the numbers that `{file}` gives it"),
            ),
            None if accounts.strangers.is_empty() => (
                format!("whoever gets number {uid} next"),
                " (no account has it now)".to_string(),
            ),
            None => (
                format!("whoever has number {uid}"),
                " (no account on this disk has it)".to_string(),
            ),
        };
        Who { name, person, by }
    }

    /// `belongs to `dev`, who can change it`: whose something is, and what he
    /// can do by that.
    pub fn belongs_to(&self, uid: u32, what: &str) -> String {
        let accounts = &self.accounts;
        let owner = accounts.call_user(uid);
        if accounts.has_number(uid) {
            return format!("belongs to {owner}, who can {what}");
        }
        if let Some((holder, file)) = accounts.lent_to(uid) {
            return format!(
                "belongs to {owner}, one of those that `{file}` gives to `{holder}`, who can {what}"
            );
        }
        match accounts.strangers.is_empty() {
            true => format!(
                "belongs to {owner}, which no account has: the next one that gets it can {what}"
            ),
            false => format!(
                "belongs to {owner}, which no account on this disk has: whoever has it can {what}"
            ),
        }
    }

    /// The place of the file system that something lies on, and its kind, where
    /// that is one that is made once. Nothing there is changed as long as nothing
    /// else is laid over it.
    pub fn made_once(&self, path: &[u8]) -> Option<(String, String)> {
        // What is laid over the root there can be written to: OpenWrt does so
        // every time, and others when the kernel is told.
        if self.startup.first.init == Some(Init::Procd) || !self.startup.another.is_empty() {
            return None;
        }
        let parts = self.look.partitions.iter().filter_map(|part| {
            let at = part.mounted_at.as_deref()?;
            let kind = part.filesystem.as_deref()?;
            within(path, at.as_bytes()).then_some((at, kind))
        });
        let part = parts.max_by_key(|(at, _)| at.len());
        let mount = self.mounts.over(path).map(|mount| {
            let at = shown(&real_place(self.tree, &mount.at));
            (at, shown(&mount.kind))
        });
        let kind_is_known = |kind: &str| !matches!(kind, "" | "auto" | "none" | "bind");
        // The disk itself says what is on a partition; a table of mounts only
        // counts for what comes to lie deeper, or over it.
        let (at, kind) = match (part, mount) {
            (Some((at, kind)), Some((over, its))) => {
                let covers = over.len() > at.len() || over == at && its == "overlay";
                match covers {
                    true if kind_is_known(&its) => (over, its),
                    true => return None,
                    false => (at.to_string(), kind.to_string()),
                }
            }
            (Some((at, kind)), None) => (at.to_string(), kind.to_string()),
            (None, Some(mount)) => mount,
            (None, None) => return None,
        };
        MADE_ONCE.contains(&&kind[..]).then_some((at, kind))
    }

    /// Who but root can put something into a directory or write to a file that
    /// is in this state.
    pub fn others_can_write(&self, state: &State) -> Others {
        match self.others_may_write(state) {
            Others::These(mut who) => {
                if let Some((at, kind)) = self.made_once(state.path) {
                    who.by += &format!(
                        ", but only where something else is laid over `{at}`, which is a {kind} \
                         that nobody writes to"
                    );
                }
                Others::These(who)
            }
            other => other,
        }
    }

    /// The same by what its mode and its list say, wherever it lies.
    fn others_may_write(&self, state: &State) -> Others {
        if state.meta.uid != 0 {
            return Others::These(self.owner(state.meta.uid));
        }
        if let Some(why) = &state.unread {
            return Others::CannotTell(why.clone());
        }
        let given = state.given(WRITE);
        if given.everybody {
            return Others::These(Who::plainly(Person::Everybody, "everybody"));
        }
        match given.group {
            true => self.by_group(state.meta.gid).or(|| self.listed(&given)),
            false => self.listed(&given),
        }
    }

    /// Who but root can go through a directory that is in this state.
    pub fn others_can_enter(&self, state: &State) -> Others {
        if state.meta.uid != 0 {
            return Others::These(self.owner(state.meta.uid));
        }
        if let Some(why) = &state.unread {
            return Others::CannotTell(why.clone());
        }
        let given = state.given(START);
        match given.group {
            true => self.by_group(state.meta.gid).or(|| self.listed(&given)),
            false => self.listed(&given),
        }
    }

    /// The first directory above an entry, from below, that somebody does not
    /// get through once the system runs: what is behind it he does not reach.
    pub fn stops<'p>(&self, person: Person, path: &'p [u8]) -> Option<&'p [u8]> {
        let mut above = path;
        while above.len() > 1 {
            above = split(above).0;
            let there = self.states_at(above).last();
            if there.is_some_and(|directory| !self.goes_through(person, &directory)) {
                return Some(above);
            }
        }
        None
    }

    fn goes_through(&self, person: Person, directory: &State) -> bool {
        let given = directory.given(START);
        // Of a list that cannot be read nobody can say whom it keeps out.
        if given.everybody || directory.unread.is_some() {
            return true;
        }
        let accounts = &self.accounts;
        let one = |uid: u32| {
            let names = accounts.names_of(uid);
            let is_in = |gid: u32| {
                let members = accounts.members(gid);
                names.iter().any(|name| members.contains(name))
            };
            let is_its = directory.meta.uid == uid && directory.meta.mode & 0o100 != 0;
            is_its
                || given.group && is_in(directory.meta.gid)
                || given.listed_users.contains(&uid)
                || given.listed_groups.iter().any(|gid| is_in(*gid))
        };
        match person {
            Person::Everybody => false,
            Person::Number(uid) => one(uid),
            Person::Member(gid) => {
                let members = accounts.members(gid);
                let mut all = accounts.all().iter();
                given.group && directory.meta.gid == gid
                    || given.listed_groups.contains(&gid)
                    || all.any(|account| members.contains(&&account.name[..]) && one(account.uid))
            }
        }
    }

    /// Who but root can put a file into a directory: whoever can write to it,
    /// or can put another one in its place.
    pub fn others_can_put_into(&self, directory: &[u8]) -> Others {
        self.others_write_there(directory, |_| true)
            .or(|| self.others_can_replace(directory))
    }

    /// Who but root can put something into the directory of this name, or make
    /// it where it is not there: whoever can write to one on the way. And whether
    /// nobody can as long as nothing else is laid over it.
    pub fn others_can_put_at(&self, directory: &[u8]) -> (Others, bool) {
        let from_root = match directory.starts_with(b"/") {
            true => Cow::Borrowed(directory),
            false => Cow::Owned(join(b"/", directory)),
        };
        let to_be = &real_place(self.tree, &from_root)[..];
        if let Some(place) = self.for_everybody_then(to_be) {
            // Only what the start makes there is in the way.
            let below = upwards(to_be).take_while(|path| path.len() > place.len());
            let mut below = below.filter(|path| self.at_start.of(path).next().is_some());
            let who = match below.next() {
                Some(made) => self.others_can_put_into(made),
                None => Others::These(Who::plainly(Person::Everybody, "everybody")),
            };
            return (who, false);
        }
        let there = upwards(to_be).find(|path| self.tree.entry(path).is_ok());
        let there = there.unwrap_or(b"/");
        (
            self.others_can_put_into(there),
            self.made_once(there).is_some(),
        )
    }

    /// Which of these directories a path is in, unless what is mounted there is
    /// said to be closed.
    fn for_everybody_then(&self, path: &[u8]) -> Option<Vec<u8>> {
        let real = |place: &[u8]| real_place(self.tree, place);
        let mut places = FOR_EVERYBODY.iter().map(|place| real(place));
        let place = places.find(|place| within(path, place))?;
        let mount = self.mounts.over(&place);
        let mount = mount.filter(|mount| real(&mount.at) == place);
        let is_open = mount.is_none_or(|mount| self.mounts.is_for_everybody(mount));
        is_open.then_some(place)
    }

    /// Who but root can put something else in the place of an entry: whoever
    /// can write to a directory above it, unless its sticky bit keeps what is
    /// there.
    pub fn others_can_replace(&self, real: &[u8]) -> Others {
        let mut found = Others::Nobody;
        let mut path = real;
        while path.len() > 1 {
            path = split(path).0;
            found = found.or(|| {
                self.others_write_there(path, |meta| meta.mode & 0o1000 == 0 || meta.uid != 0)
            });
        }
        found
    }

    /// Who but root can write to a directory, now or once the system has
    /// started, as long as that `counts`. Whoever does not get to it writes
    /// nothing there.
    fn others_write_there(&self, directory: &[u8], counts: impl Fn(&Meta) -> bool) -> Others {
        let mut found = Others::Nobody;
        for state in self.states_at(directory) {
            if state.meta.is_directory() && counts(&state.meta) {
                let gets_there = |person: Person| {
                    self.goes_through(person, &state) && self.stops(person, directory).is_none()
                };
                found = found.or(|| match self.others_can_write(&state) {
                    Others::These(who) if !gets_there(who.person) => Others::Nobody,
                    Others::These(mut who) => {
                        match (state.by, state.says) {
                            (_, Some((says, door))) => {
                                who.by += &format!(" (when {})", says.sentence(door));
                            }
                            (Some(by), None) => {
                                who.by += &format!(" (`{by}` makes it so at every start)");
                            }
                            _ => {}
                        }
                        Others::These(who)
                    }
                    other => other,
                });
            }
        }
        found
    }

    /// The accounts besides root that a group stands for.
    fn by_group(&self, gid: u32) -> Others {
        let members = self.accounts.members(gid);
        let group = self.accounts.call_group(gid);
        match members[..] {
            // Nobody on this disk.
            [] => match self.accounts.elsewhere.first() {
                Some(why) => {
                    Others::CannotTell(format!("who is in the group {group} is not known: {why}"))
                }
                None => Others::Nobody,
            },
            [first, ..] => Others::These(Who {
                person: Person::Member(gid),
                name: match members.len() {
                    1 => format!("`{first}`"),
                    many => format!("`{first}` and {} more", many - 1),
                },
                by: match self.accounts.comes_later(gid, first) {
                    true => {
                        format!(", by the group {group}, which a command of the start puts it into")
                    }
                    false => format!(", by the group {group}"),
                },
            }),
        }
    }

    /// The first one on a list that is not root.
    fn listed(&self, given: &Given) -> Others {
        let by_its_list = |who: Who| Who {
            by: format!("{}, by an access list that its mode does not show", who.by),
            ..who
        };
        if let Some(uid) = given.listed_users.iter().find(|uid| **uid != 0) {
            return Others::These(by_its_list(self.owner(*uid)));
        }
        let mut found = Others::Nobody;
        for gid in &given.listed_groups {
            found = found.or(|| match self.by_group(*gid) {
                Others::These(_) => {
                    let group = self.accounts.call_group(*gid);
                    let group = Who::plainly(Person::Member(*gid), format!("the group {group}"));
                    Others::These(by_its_list(group))
                }
                other => other,
            });
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Kind;

    fn meta(mode: u32) -> Meta {
        Meta {
            kind: Kind::File,
            mode,
            uid: 0,
            gid: 0,
            size: 0,
            links: 1,
            place: (0, 0),
            stands_for: 0,
        }
    }

    #[test]
    fn a_list_is_changed_by_the_text_of_one() {
        let number = |user: bool, name: &str| match (user, name) {
            (true, "www") => Some(990),
            (_, name) => name.parse().ok(),
        };
        let as_text = |list: &List, mode: u32| {
            let names = |kind: &str, names: &BTreeMap<u32, u16>| -> String {
                let names = names.iter();
                names
                    .map(|(number, gets)| format!("{kind}{number}:{gets} "))
                    .collect()
            };
            let (users, groups) = (names("u", &list.users), names("g", &list.groups));
            let most = list.most.map_or(String::new(), |most| format!(" m{most}"));
            format!("{mode:o} {users}{groups}g{}{most}", list.own_group)
        };
        let had = List::read(&make(0o640, &[(true, 5, 7)], 4)).unwrap();
        // What `systemd-tmpfiles` 255 and `getfacl` say of the same.
        for (before, mode, text, added, after) in [
            (None, 0o600, "u:990:rw", true, "660 u990:6 g0 m6"),
            (None, 0o600, "g:990:rX", true, "640 g990:4 g0 m4"),
            (None, 0o755, "u:990:rwX", true, "775 u990:7 g5 m7"),
            (None, 0o644, "u:990:X,m::rwx", true, "674 u990:1 g4 m7"),
            (None, 0o640, "user:www:rw-", false, "660 u990:6 g4 m6"),
            (
                Some(&had),
                0o640,
                "u:990:rwx",
                true,
                "640 u5:7 u990:7 g4 m4",
            ),
            (Some(&had), 0o660, "u:990:r", false, "640 u990:4 g6 m4"),
            (None, 0o640, "u:990:rwx,m::r", true, "640 u990:7 g4 m4"),
            (Some(&had), 0o640, "u:5:r,other::rw", true, "646 u5:4 g4 m4"),
            (None, 0o600, "u::rwx,g::rwx,o::rwx", false, "777 g7"),
        ] {
            let changed = List::changed(before, &meta(mode), text, added, number);
            let (list, mode) = changed.unwrap();
            assert_eq!(as_text(&list, mode), after, "{text}");
        }
        for text in [
            "",
            "d:u:990:rwx",
            "u:nobody-here:r",
            "990:rw",
            "u:990:7",
            " u:990:r",
        ] {
            assert_eq!(
                List::changed(None, &meta(0o600), text, true, number),
                None,
                "{text}"
            );
        }
        // A mode that is set later limits the list, and does not empty it.
        let (mut list, _) = List::changed(None, &meta(0o640), "u:990:rwx", true, number).unwrap();
        list.with_mode(0o604);
        assert_eq!(as_text(&list, 0o604), "604 u990:7 g4 m0");
    }

    #[test]
    fn a_name_on_a_list_gets_no_more_than_the_list_allows() {
        let list = List::read(&make(0o640, &[(true, 1000, 6), (false, 7, 4)], 6)).unwrap();
        let given = Given::by(&meta(0o660), Some(&list), WRITE);
        assert_eq!((&given.listed_users[..], given.group), (&[1000][..], false));
        assert!(given.listed_groups.is_empty() && !given.everybody);
        let given = Given::by(&meta(0o660), Some(&list), READ);
        assert_eq!(given.listed_groups, [7]);
        assert!(given.group);
        // As the kernel does it: nothing left for the group, no list.
        assert_eq!(Given::by(&meta(0o600), Some(&list), READ), Given::default());
        let list = List::read(&make(0o640, &[(true, 1000, 6)], 4)).unwrap();
        let given = Given::by(&meta(0o640), Some(&list), WRITE);
        assert!(given.listed_users.is_empty());
        assert_eq!(
            Given::by(&meta(0o640), Some(&list), READ).listed_users,
            [1000]
        );
        // Everybody, by a list that says something else than the permissions.
        let list = List::read(&make(0o646, &[], 4)).unwrap();
        assert!(Given::by(&meta(0o640), Some(&list), WRITE).everybody);
    }

    #[test]
    fn a_list_nobody_can_read_is_no_list() {
        assert!(List::read(b"").is_err());
        assert!(List::read(&[2, 0, 0, 0, 1]).is_err());
        assert!(List::read(&[1, 0, 0, 0]).is_err());
        let mut odd = make(0o644, &[], 4);
        odd[4] = 0x40;
        assert!(List::read(&odd).is_err());
        assert_eq!(List::read(&[2, 0, 0, 0]), Ok(List::default()));
    }
}
