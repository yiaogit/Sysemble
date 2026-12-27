//! The account files, read the way C libraries read them, and what the disk
//! says about accounts that are in none of them.

use std::collections::{BTreeMap, BTreeSet};

use super::crypt::Kept;
use super::loader::command;
use super::search::Word;
use super::start_accounts::{After, Asks};
use super::startup::systemd::Conditions;
use super::startup::{Started, Startup};
use crate::elf::{Bytes, Elf, OnDisk, MAGIC};
use crate::text::{counted, listed, shown};
use crate::tree::{name, Found, Tree, Walk};

/// An account file is not longer than this.
pub(super) const FILE_MAX: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Account {
    pub name: String,
    pub password: Vec<u8>,
    pub uid: u32,
    /// What is odd about its number, when C libraries do not agree on it.
    pub odd: Option<String>,
    pub gid: u32,
    pub home: Vec<u8>,
    pub shell: Vec<u8>,
    /// The file it is in.
    pub by: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub name: String,
    pub password: Vec<u8>,
    pub gid: u32,
    pub members: Vec<String>,
}

/// A range of numbers that somebody may use besides his own.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Lent {
    /// The name of an account, or its number.
    to: String,
    first: u32,
    count: u32,
    by: &'static str,
}

/// The lines of `/etc/subuid` or `/etc/subgid`: `dev:100000:65536`.
fn lent(bytes: &[u8], by: &'static str) -> Vec<Lent> {
    let number = |field: &[u8]| std::str::from_utf8(field).ok()?.parse::<u32>().ok();
    let lines = bytes.split(|b| *b == b'\n').filter_map(|line| {
        let mut fields = line.split(|b| *b == b':');
        let (to, first, count) = (fields.next()?, fields.next()?, fields.next()?);
        Some(Lent {
            to: shown(to),
            first: number(first)?,
            count: number(count)?,
            by,
        })
    });
    lines.filter(|one| !one.to.is_empty()).collect()
}

/// What the shadow files keep for each name: the hash, and in which file.
type Secrets = BTreeMap<String, Vec<(String, Vec<u8>)>>;

#[derive(Debug)]
pub(crate) struct Accounts {
    pub accounts: Found<Vec<Account>>,
    pub groups: Found<Vec<Group>>,
    shadow: Found<Secrets>,
    group_shadow: Found<Secrets>,
    /// Files of the same form that are asked besides those in `/etc`.
    pub second_files: Vec<String>,
    /// Lines of the first two that no C library takes for an entry.
    pub left_out: Vec<String>,
    /// How many records of its own systemd has of accounts.
    pub of_systemd: usize,
    /// Where accounts come from besides, in words: nobody can say from this
    /// disk who they are.
    pub elsewhere: Vec<String>,
    /// Those of them that have numbers of their own: whose a number is that no
    /// account here has nobody can say then.
    pub strangers: Vec<String>,
    /// Those that the C library asks by a library of their own, by the names
    /// that `/etc/nsswitch.conf` has for them, or the file in its place.
    asked: Vec<String>,
    switch: &'static str,
    /// The numbers that somebody may use besides his own, by the files of
    /// `newuidmap` and `newgidmap`: what his containers leave has them.
    lent: (Vec<Lent>, Vec<Lent>),
    /// The numbers of accounts and of groups that are made at the next start.
    pub made_later: (BTreeSet<u32>, BTreeSet<u32>),
    /// The accounts after each command of the start that changes them.
    pub after: Vec<After>,
    /// Commands of the start of which this disk does not say what they do to the
    /// accounts, and the questions that have no answer by that.
    pub no_answer: Vec<(&'static [Asks], String)>,
    /// Others of the kind that no answer hangs on: somebody is asked for a name
    /// and a password, or gets into a group.
    pub told: Vec<String>,
    /// The first name of each number, of accounts and of groups.
    names: (BTreeMap<u32, String>, BTreeMap<u32, String>),
    /// The first number of each name.
    numbers: (BTreeMap<String, u32>, BTreeMap<String, u32>),
    /// By the number of a group, the accounts in it that are not root, and that
    /// somebody can be.
    members: BTreeMap<u32, BTreeSet<usize>>,
    /// Those who come to a group only by a command of the start.
    members_later: BTreeMap<u32, BTreeSet<String>>,
}

/// Texts to read in the place of account files; `None` for one that is gone.
pub(crate) type Texts = BTreeMap<&'static str, Option<Vec<u8>>>;

/// A number, and what is odd about it. musl counts on from 0 when it does not
/// fit and takes nothing for 0: both make a root out of an account that others
/// do not see.
fn number(field: &[u8]) -> Option<(u32, Option<String>)> {
    let digits = field.trim_ascii_start();
    let digits = digits.strip_prefix(b"+").unwrap_or(digits);
    if digits.is_empty() {
        let odd = "it has no number, and some C libraries read that as 0";
        return Some((0, Some(odd.to_string())));
    }
    let mut value: u32 = 0;
    let mut fits = true;
    for digit in digits {
        if !digit.is_ascii_digit() {
            return None;
        }
        let wider = u64::from(value) * 10 + u64::from(digit - b'0');
        fits &= wider <= u64::from(u32::MAX);
        value = wider as u32;
    }
    let odd = (!fits).then(|| {
        format!(
            "its number `{}` is too large, and some C libraries read it as {value}",
            shown(digits)
        )
    });
    Some((value, odd))
}

/// The lines of an account file, split at the colons. musl knows no comments:
/// there `#old::0:0:::` is an account called `#old`.
fn lines(bytes: &[u8], musl: bool) -> impl Iterator<Item = Vec<&[u8]>> {
    bytes
        .split(|b| *b == b'\n')
        .map(<[u8]>::trim_ascii_start)
        // A name with a minus takes away what a directory service adds.
        .filter(move |line| match line.first() {
            None | Some(b'-') => false,
            Some(b'#') => musl,
            _ => true,
        })
        .map(|line| line.split(|b| *b == b':').collect())
}

fn account(fields: &[&[u8]], by: &str) -> Option<Account> {
    let field = |n: usize| fields.get(n).copied().unwrap_or_default();
    let (uid, odd) = number(field(2))?;
    let (gid, gid_odd) = number(field(3))?;
    // glibc does with four fields, but not without the numbers; musl wants
    // all seven, and takes any numbers.
    let whole = fields.len() >= 7 || (fields.len() >= 4 && odd.is_none() && gid_odd.is_none());
    (whole || field(0).starts_with(b"+")).then(|| Account {
        name: shown(field(0)),
        password: field(1).to_vec(),
        uid,
        odd,
        gid,
        home: field(5).to_vec(),
        shell: field(6).to_vec(),
        by: by.to_string(),
    })
}

fn group(fields: &[&[u8]]) -> Option<Group> {
    if fields.len() < 3 {
        return None;
    }
    let (gid, _) = number(fields[2])?;
    Some(Group {
        name: shown(fields[0]),
        password: fields[1].to_vec(),
        gid,
        members: fields
            .get(3)
            .copied()
            .unwrap_or_default()
            .split(|b| *b == b',')
            .map(<[u8]>::trim_ascii)
            .filter(|name| !name.is_empty())
            .map(shown)
            .collect(),
    })
}

/// What each line of a shadow file says. The first line of a name counts.
fn hashes(bytes: &[u8], musl: bool, by: &str) -> Secrets {
    let mut found = Secrets::new();
    for fields in lines(bytes, musl).filter(|fields| fields.len() >= 2) {
        found
            .entry(shown(fields[0]))
            .or_insert_with(|| vec![(by.to_string(), fields[1].to_vec())]);
    }
    found
}

/// Whether the programs that let people in are linked with musl, which reads
/// these files in a way of its own. Its loader alone says little: Debian has a
/// package with it for whoever builds programs.
fn by_musl(tree: &Tree) -> bool {
    let loaders = |directory: &&str| {
        let names = tree.list(directory.as_bytes());
        names.iter().any(|name| name.starts_with(b"ld-musl-"))
    };
    if !["/lib", "/usr/lib"].iter().any(loaders) {
        return false;
    }
    let programs = [
        "/bin/login",
        "/usr/bin/login",
        "/bin/su",
        "/usr/bin/su",
        "/bin/sh",
    ];
    let loader = programs.iter().find_map(|path| {
        let (real, meta) = tree.stat(path.as_bytes())?;
        let file = tree.open(&real).ok()?;
        let bytes = OnDisk {
            file: &file,
            length: meta.size,
            head: &[],
        };
        let is_one = Bytes::take(&bytes, 0, 4).is_some_and(|mark| mark == MAGIC);
        is_one
            .then(|| Elf::read(&bytes).ok()?.interpreter)
            .flatten()
    });
    // A program without one has its library inside.
    loader.is_none_or(|loader| name(&loader).starts_with(b"ld-musl-"))
}

/// Whoever reads the account files, one after the other.
struct Reader<'a> {
    tree: &'a Tree,
    instead: &'a Texts,
    musl: bool,
    left_out: Vec<String>,
}

impl Reader<'_> {
    fn text(&self, path: &str) -> Found<Vec<u8>> {
        match self.instead.get(path) {
            Some(Some(text)) => Found::There(text.clone()),
            Some(None) => Found::Absent,
            None => self.tree.read(path.as_bytes(), FILE_MAX),
        }
    }

    fn accounts(&mut self, path: &str) -> Found<Vec<Account>> {
        self.text(path).map(|bytes| {
            let mut found = Vec::new();
            for fields in lines(&bytes, self.musl) {
                match account(&fields, path) {
                    Some(account) => found.push(account),
                    None => self.left_out.push(format!("{path}: {}", shown(fields[0]))),
                }
            }
            found
        })
    }

    fn groups(&self, path: &str) -> Found<Vec<Group>> {
        self.text(path).map(|bytes| {
            let lines = lines(&bytes, self.musl);
            lines.filter_map(|fields| group(&fields)).collect()
        })
    }

    fn hashes(&self, path: &str) -> Found<Secrets> {
        self.text(path).map(|bytes| hashes(&bytes, self.musl, path))
    }
}

impl Accounts {
    pub fn read(tree: &Tree) -> Accounts {
        Accounts::with(tree, &Texts::new())
    }

    /// As they are when these files say something else.
    pub fn with(tree: &Tree, instead: &Texts) -> Accounts {
        let mut reader = Reader {
            tree,
            instead,
            musl: by_musl(tree),
            left_out: Vec::new(),
        };
        let mut accounts = reader.accounts("/etc/passwd");
        let mut groups = reader.groups("/etc/group");
        let mut shadow = reader.hashes("/etc/shadow");
        let (mut second_files, mut elsewhere) = (Vec::new(), Vec::new());
        let (own, mut others) = asked(tree, &mut elsewhere);
        // Systems with a read-only /usr keep the fixed accounts there, and
        // Ubuntu's smallest ones those of people elsewhere.
        let known = SECOND_FILES.iter();
        let known = known.filter(|(source, _)| own.contains(*source));
        let mut places: Vec<String> = known.map(|(_, place)| place.to_string()).collect();
        others.retain(|source| match place_of(tree, source) {
            Some(place) => {
                places.push(place);
                false
            }
            None => true,
        });
        for place in places {
            let more = reader.accounts(&format!("{place}/passwd"));
            joined(&mut accounts, more, Vec::extend);
            let more = reader.groups(&format!("{place}/group"));
            joined(&mut groups, more, Vec::extend);
            let more = reader.hashes(&format!("{place}/shadow"));
            joined(&mut shadow, more, more_of_each);
            let names = ["passwd", "group", "shadow"];
            second_files.extend(names.map(|name| format!("{place}/{name}")));
        }
        // One file for each account; where there is one, it is asked first.
        for owner in tree.list(b"/etc/tcb") {
            let path = [&b"/etc/tcb/"[..], &owner, b"/shadow"].concat();
            let path = String::from_utf8_lossy(&path).into_owned();
            joined(&mut shadow, reader.hashes(&path), more_of_each);
            second_files.push(path);
        }
        let of_others = |path: &'static str| {
            let text = reader.text(path);
            text.there().map_or_else(Vec::new, |text| lent(text, path))
        };
        let lent = (of_others("/etc/subuid"), of_others("/etc/subgid"));
        let mut found = Accounts {
            accounts,
            groups,
            shadow,
            group_shadow: reader.hashes("/etc/gshadow"),
            second_files,
            left_out: reader.left_out,
            of_systemd: 0,
            elsewhere,
            strangers: Vec::new(),
            asked: Vec::new(),
            switch: switch(tree),
            lent,
            made_later: Default::default(),
            after: Vec::new(),
            no_answer: Vec::new(),
            told: Vec::new(),
            names: Default::default(),
            numbers: Default::default(),
            members: Default::default(),
            members_later: Default::default(),
        };
        found.asks(others);
        if own.contains("compat") {
            found.without_a_directory();
        } else if own.contains("files") && !reader.musl {
            found.without_signs();
        }
        found.kept_by_systemd(tree);
        found.look_up();
        found.made_at_the_start(tree);
        found
    }

    /// Put what is asked for again and again where it is found at once.
    fn look_up(&mut self) {
        let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        let shadow = &self.shadow;
        for (index, account) in self.accounts.there().into_iter().flatten().enumerate() {
            let first = self.names.0.entry(account.uid);
            first.or_insert_with(|| account.name.clone());
            let first = self.numbers.0.entry(account.name.clone());
            first.or_insert(account.uid);
            if account.uid != 0 && !is_nobody(account, shadow) {
                by_name.entry(&account.name).or_default().push(index);
                self.members.entry(account.gid).or_default().insert(index);
            }
        }
        for group in self.groups.there().into_iter().flatten() {
            let first = self.names.1.entry(group.gid);
            first.or_insert_with(|| group.name.clone());
            let first = self.numbers.1.entry(group.name.clone());
            first.or_insert(group.gid);
            let listed = group
                .members
                .iter()
                .filter_map(|name| by_name.get(name.as_str()));
            let members = self.members.entry(group.gid).or_default();
            members.extend(listed.flatten());
        }
    }

    /// `+` and `+@people` are no accounts where the C library is told to take
    /// them for what they are: a directory service's.
    fn without_a_directory(&mut self) {
        let Found::There(accounts) = &mut self.accounts else {
            return;
        };
        let before = accounts.len();
        accounts.retain(|account| !account.name.starts_with('+'));
        if accounts.len() < before {
            self.has_strangers(
                "`/etc/passwd` has a line with a `+`, which takes accounts from a directory \
                 service: who they are is not on this disk"
                    .to_string(),
            );
        }
    }

    /// The same lines are no accounts where glibc reads the files alone: it finds
    /// no name with such a sign, and passes over it by its number
    /// (`nss_files/files-pwd.c`).
    fn without_signs(&mut self) {
        let Found::There(accounts) = &mut self.accounts else {
            return;
        };
        let signs = accounts.extract_if(.., |account| account.name.starts_with('+'));
        let signs = signs.map(|account| format!("{}: {}", account.by, account.name));
        self.left_out.extend(signs);
    }

    /// Accounts with numbers of their own come from a place that was not read.
    fn has_strangers(&mut self, says: String) {
        self.elsewhere.push(says.clone());
        self.strangers.push(says);
    }

    fn asks(&mut self, others: Vec<String>) {
        if let Some(says) = from_others(&others, self.switch) {
            self.has_strangers(says);
        }
        self.asked = others;
    }

    /// Do without those of the others that nobody has an account from, as somebody
    /// knows who sees the whole disk: he says what is missing for one.
    pub fn go_without(&mut self, lacks: &dyn Fn(&str) -> Option<String>) {
        let all = std::mem::take(&mut self.asked);
        if let Some(before) = from_others(&all, self.switch) {
            self.elsewhere.retain(|says| *says != before);
            self.strangers.retain(|says| *says != before);
        }
        let mut there = Vec::new();
        for source in all {
            match lacks(&source) {
                None => there.push(source),
                Some(why) => self.told.push(format!(
                    "`{}` also names `{}` for accounts, and nobody is asked there: {why}",
                    self.switch,
                    shown(source.as_bytes())
                )),
            }
        }
        self.asks(there);
        for after in &mut self.after {
            after.accounts.go_without(lacks);
        }
    }

    /// Accounts that systemd knows from records of its own. Those it makes up
    /// while a service runs are nobody's to log in with.
    fn kept_by_systemd(&mut self, tree: &Tree) {
        for (place, end) in [
            ("/etc/userdb", ""),
            ("/run/userdb", ""),
            ("/usr/local/lib/userdb", ""),
            ("/usr/lib/userdb", ""),
            ("/var/lib/systemd/home", ".identity"),
        ] {
            let mut records = tree.list(place.as_bytes());
            records.retain(|name| name.ends_with(end.as_bytes()));
            if !records.is_empty() {
                self.of_systemd += records.len();
                self.has_strangers(format!(
                    "`{place}` has {} for systemd, which were not read",
                    counted(records.len(), "record of accounts", "records of accounts")
                ));
            }
        }
    }

    /// Accounts of a list that is gone through at the start, `sysusers.d`, and
    /// that are in no file yet. The program for that locks their passwords and
    /// gives none of them a number that somebody has (`sysusers.d(5)`): neither
    /// comes there another root by it, nor somebody without a password.
    fn made_at_the_start(&mut self, tree: &Tree) {
        // Packages bring such lists also where nothing reads them.
        let reads_them = ["systemd-sysusers", "opensysusers", "sysusers"];
        if !reads_them
            .iter()
            .any(|program| command(tree, program.as_bytes()).is_some())
        {
            return;
        }
        let places = [
            &b"/etc/sysusers.d"[..],
            b"/usr/local/lib/sysusers.d",
            b"/usr/lib/sysusers.d",
        ];
        let accounts: BTreeSet<&str> = self.all().iter().map(|one| one.name.as_str()).collect();
        let groups = self.all_groups().iter().map(|one| {
            let members: BTreeSet<&str> = one.members.iter().map(String::as_str).collect();
            (one.name.as_str(), members)
        });
        let groups: BTreeMap<&str, BTreeSet<&str>> = groups.collect();
        let mut unseen = Vec::new();
        // Whoever is not there yet, and the groups that somebody gets into.
        let mut missing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut without_a_shell = BTreeSet::new();
        let mut later = (BTreeMap::new(), BTreeMap::new());
        for file in tree.first_of_each_name(&places, b".conf") {
            let Some(bytes) = tree.says(&file, FILE_MAX, &mut unseen) else {
                continue;
            };
            for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
                let words = super::startup::systemd::words(line);
                let [kind, called, rest @ ..] = &words[..] else {
                    continue;
                };
                let number = rest.first().map_or(&b""[..], Vec::as_slice);
                let mut numbers = number.split(|b| *b == b':').map(|part| {
                    let text = std::str::from_utf8(part).unwrap_or_default();
                    text.parse::<u32>().ok()
                });
                let (first, second) = (numbers.next().flatten(), numbers.next().flatten());
                let called = shown(called);
                match &kind[..] {
                    b"u" | b"u!" => {
                        later.0.insert(called.clone(), first);
                        later.1.insert(called.clone(), second.or(first));
                        if !accounts.contains(called.as_str()) {
                            // name, number, what it is, home, shell
                            let shell = rest.get(3).map_or(&b"nologin"[..], |its| name(its));
                            if matches!(shell, b"nologin" | b"false" | b"-" | b"") {
                                without_a_shell.insert(called.clone());
                            }
                            missing.entry(called).or_default();
                        }
                    }
                    b"g" => {
                        later.1.insert(called, first);
                    }
                    // Into a group: of who can do what, that is a part.
                    b"m" => {
                        let group = shown(number);
                        let members = groups.get(group.as_str());
                        if !members.is_some_and(|all| all.contains(called.as_str())) {
                            missing.entry(called).or_default().insert(group);
                        }
                    }
                    _ => {}
                }
            }
        }
        let missing: Vec<(String, BTreeSet<String>)> = missing.into_iter().collect();
        for (user, into) in &missing {
            let numbers = into.iter().filter_map(|group| self.numbers.1.get(group));
            let numbers: Vec<u32> = numbers.copied().collect();
            for gid in numbers {
                if !without_a_shell.contains(user) {
                    self.joins(gid, user.clone());
                }
            }
        }
        let of_users = (&mut self.names.0, &mut self.numbers.0);
        self.made_later.0 = named(later.0, of_users);
        let of_groups = (&mut self.names.1, &mut self.numbers.1);
        self.made_later.1 = named(later.1, of_groups);
        if !missing.is_empty() {
            let names: Vec<&String> = missing.iter().map(|(user, _)| user).collect();
            let into = missing.iter().filter(|(_, into)| !into.is_empty());
            let into = into.take(3).map(|(user, into)| {
                let into: Vec<&String> = into.iter().collect();
                let which = if into.len() == 1 { "group" } else { "groups" };
                format!("; `{user}` gets into the {which} {}", listed(&into, 5))
            });
            let says = format!(
                "{} by a later start, by `sysusers.d`, and not in `/etc/passwd` or its groups yet: \
                 {}{}",
                counted(missing.len(), "account is made", "accounts are made"),
                listed(&names, 3),
                into.collect::<String>()
            );
            self.has_no_answer(&[Asks::Who], says);
        }
        self.elsewhere.extend(unseen);
    }

    /// Who is in a group once a command of the start has run has its rights
    /// from then on.
    pub fn has_no_answer(&mut self, of: &'static [Asks], says: String) {
        const MANY: usize = 1000;
        let new = (of, says);
        if self.no_answer.len() < MANY && !self.no_answer.contains(&new) {
            self.no_answer.push(new);
        }
    }

    /// Why a question about accounts has no answer: some are elsewhere, or a
    /// command of the start can change what there is to say.
    pub fn unanswered(&self, what: Asks) -> Vec<String> {
        let of_this = self.no_answer.iter().filter(|(of, _)| of.contains(&what));
        let all = self.elsewhere.iter().chain(of_this.map(|(_, says)| says));
        all.cloned().collect()
    }

    /// Somebody gets into this group who may be no account of this disk.
    pub fn joins(&mut self, gid: u32, name: String) {
        self.members_later.entry(gid).or_default().insert(name);
    }

    pub fn also_later(&mut self, later: &Accounts) {
        for gid in later.members.keys() {
            let new = later.members(*gid).into_iter().map(str::to_string);
            let there: BTreeSet<&str> = self.members(*gid).into_iter().collect();
            let new: Vec<String> = new.filter(|name| !there.contains(&name[..])).collect();
            if !new.is_empty() {
                self.members_later.entry(*gid).or_default().extend(new);
            }
        }
    }

    /// All accounts, none when they could not be read.
    pub fn all(&self) -> &[Account] {
        self.accounts.there().map_or(&[], Vec::as_slice)
    }

    pub fn all_groups(&self) -> &[Group] {
        self.groups.there().map_or(&[], Vec::as_slice)
    }

    /// What is kept as this account's password, and in which file. `x` in the
    /// first one leads to the second; where something else stands there,
    /// programs do not agree on which of the two counts, so both do.
    pub fn passwords<'a>(&'a self, account: &'a Account) -> impl Iterator<Item = (&'a str, Kept)> {
        let elsewhere = match account.password.strip_prefix(b"##") {
            Some(name) => name == account.name.as_bytes(),
            None => account.password == b"x",
        };
        let own = (!elsewhere).then(|| (account.by.as_str(), Kept::read(&account.password)));
        own.into_iter().chain(kept_for(&self.shadow, &account.name))
    }

    /// The same of a group.
    pub fn group_passwords<'a>(
        &'a self,
        group: &'a Group,
    ) -> impl Iterator<Item = (&'a str, Kept)> {
        let own = (group.password != b"x").then(|| ("/etc/group", Kept::read(&group.password)));
        own.into_iter()
            .chain(kept_for(&self.group_shadow, &group.name))
    }

    /// Whether the account is locked with the mark that keeps it from every way
    /// in where no PAM is asked: `!`, and not `*`, which only stands for no
    /// password.
    pub fn is_locked(&self, account: &Account) -> bool {
        let of_it = self.shadow.there().and_then(|all| all.get(&account.name));
        match of_it.and_then(|fields| fields.first()) {
            Some((_, field)) => field.starts_with(b"!"),
            None => account.password.starts_with(b"!"),
        }
    }

    /// Whether somebody gets in with a password, or without one.
    pub fn opens(&self, account: &Account) -> bool {
        self.passwords(account).any(|(_, kept)| kept.opens())
    }

    /// Why nobody can say how accounts log in, when that is so.
    pub fn passwords_unread(&self) -> Option<&str> {
        match (&self.accounts, &self.shadow) {
            (Found::Unread(why), _) => Some(why),
            (Found::There(accounts), Found::Unread(why)) if !accounts.is_empty() => Some(why),
            _ => None,
        }
    }

    /// The number of an account (`user`) or of a group that is called so, or is
    /// written as the number itself.
    pub fn number_of(&self, user: bool, name: &str) -> Option<u32> {
        let numbers = if user {
            &self.numbers.0
        } else {
            &self.numbers.1
        };
        let as_number = || name.parse().ok().filter(|_| !name.starts_with('+'));
        let known = as_number().or_else(|| numbers.get(name).copied());
        // Everybody knows that one, also where no file could be read.
        known.or_else(|| (name == "root").then_some(0))
    }

    pub fn group_name(&self, gid: u32) -> Option<&str> {
        self.names.1.get(&gid).map(String::as_str)
    }

    /// Every name of a number.
    pub fn names_of(&self, uid: u32) -> Vec<&str> {
        let of_it = self.all().iter().filter(|account| account.uid == uid);
        of_it.map(|account| account.name.as_str()).collect()
    }

    /// Who has the rights of a group without being root.
    pub fn members(&self, gid: u32) -> Vec<&str> {
        let accounts = self.all();
        let members = self.members.get(&gid).into_iter().flatten();
        let members = members.map(|index| accounts[*index].name.as_str());
        let later = self.members_later.get(&gid).into_iter().flatten();
        members.chain(later.map(String::as_str)).collect()
    }

    /// Whether somebody is in a group only by a command of the start.
    pub fn comes_later(&self, gid: u32, name: &str) -> bool {
        let later = self.members_later.get(&gid);
        later.is_some_and(|names| names.contains(name))
    }

    /// Whether an account has this number, or will have it from the next start on.
    pub fn has_number(&self, uid: u32) -> bool {
        self.names.0.contains_key(&uid)
    }

    /// Who may use a number that is no account's, and the file that says so.
    pub fn lent_to(&self, uid: u32) -> Option<(&str, &'static str)> {
        let is_in = |one: &&Lent| uid.checked_sub(one.first).is_some_and(|at| at < one.count);
        let one = self.lent.0.iter().find(is_in)?;
        Some((&one.to, one.by))
    }

    /// Whether there is somebody whose this number is, or can be one whom this
    /// disk does not know.
    pub fn is_somebody(&self, uid: u32) -> bool {
        self.has_number(uid) || self.lent_to(uid).is_some() || !self.strangers.is_empty()
    }

    /// Whether somebody may use the number of a group besides his own.
    pub fn group_is_lent(&self, gid: u32) -> bool {
        let is_in = |one: &Lent| gid.checked_sub(one.first).is_some_and(|at| at < one.count);
        self.lent.1.iter().any(is_in)
    }

    /// `dev` (number 1000), or only the number.
    pub fn call_user(&self, uid: u32) -> String {
        match self.names.0.get(&uid) {
            Some(name) => format!("`{name}`"),
            None => format!("number {uid}"),
        }
    }

    pub fn call_group(&self, gid: u32) -> String {
        match self.group_name(gid) {
            Some(name) => format!("`{name}`"),
            None => format!("number {gid}"),
        }
    }
}

/// Whether nobody is this account: it is there for one command at the login, as
/// `sync` and `halt` are, and no login opens it. One without a shell is
/// something else: services run as such.
fn is_nobody(account: &Account, shadow: &Found<Secrets>) -> bool {
    let shell = crate::tree::name(&account.shell);
    let for_a_command = !shell.is_empty()
        && !shell.ends_with(b"sh")
        && !matches!(shell, b"nologin" | b"false" | b"true");
    let mut kept = kept_for(shadow, &account.name).peekable();
    for_a_command
        && account.password == b"x"
        && kept.peek().is_some()
        && kept.all(|(_, kept)| !kept.opens())
}

/// Put the names that are made at the next start to those that are there, and
/// give back their numbers. One that gets its number only then has until then
/// one that no file on a disk belongs to.
fn named(
    later: BTreeMap<String, Option<u32>>,
    (names, numbers): (&mut BTreeMap<u32, String>, &mut BTreeMap<String, u32>),
) -> BTreeSet<u32> {
    const NOT_YET: u32 = 0xffff_0000;
    let mut all = BTreeSet::new();
    for (stand_in, (name, number)) in (NOT_YET..0xffff_fff0).zip(later) {
        all.extend(number);
        if numbers.contains_key(&name) {
            continue;
        }
        let number = number.unwrap_or(stand_in);
        all.insert(number);
        names.entry(number).or_insert_with(|| name.clone());
        numbers.insert(name, number);
    }
    all
}

/// What is missing for a source of accounts, so that nobody has one from there.
/// The C library asks each by a library of its own, and goes on to the next where
/// there is none (`nss/nss_module.c`). Some of these ask a program in their turn,
/// which has to run.
pub(crate) fn lacks(source: &str, walk: &Walk, startup: &Startup) -> Option<String> {
    /// The program that has the accounts, or one of its parts that a socket
    /// starts for them. It has more parts, for other things.
    const ASK: [(&str, &[&str]); 2] = [("sss", &["sssd", "sssd_nss"]), ("winbind", &["winbindd"])];
    let library = format!("libnss_{source}.so.2");
    let is_there = |wanted: &str, is_program: bool| {
        let mut all = walk.entries.iter();
        all.any(|entry| {
            name(&entry.path) == wanted.as_bytes() && (!is_program || entry.meta.starts())
        })
    };
    if !is_there(&library, false) {
        let library = shown(library.as_bytes());
        return Some(format!(
            "the library for it, `{library}`, is not on this disk"
        ));
    }
    let (_, programs) = ASK.iter().find(|(own, _)| *own == source)?;
    let program = programs[0];
    if !is_there(program, true) {
        return Some(format!(
            "its library asks `{program}`, which is not on this disk"
        ));
    }
    // Red Hat's unit waits for somebody to write its settings.
    let is_passed_over =
        |one: &Started| matches!(startup.conditions_of(one), Conditions::NotMet(_));
    let is_one = |called: &[u8]| programs.iter().any(|own| own.as_bytes() == called);
    let mut started = startup.started.iter().chain(&startup.perhaps);
    let is_started = started.any(|one| startup.starts_one(one, &is_one) && !is_passed_over(one));
    (!is_started)
        .then(|| format!("its library asks `{program}`, and nothing was found that starts that"))
}

/// Where the C library is told whom to ask. SUSE's looks in the second place
/// where the first has none, and its package brings only that one.
const SWITCHES: [&str; 2] = ["/etc/nsswitch.conf", "/usr/etc/nsswitch.conf"];

/// The one of them that counts here.
pub(crate) fn switch(tree: &Tree) -> &'static str {
    let is_there = |path: &&str| {
        let path = path.as_bytes();
        tree.place(path)
            .is_ok_and(|place| tree.entry(&place).is_ok())
    };
    SWITCHES.into_iter().find(is_there).unwrap_or(SWITCHES[0])
}

/// The directory with the files of a source that has files of the same form in
/// another place, as its library says itself: `usrfiles` is `/usr/etc` with
/// one maker, and `/usr/share/baselayout` with another.
fn place_of(tree: &Tree, source: &str) -> Option<String> {
    const LIBRARY_MAX: u64 = 4 * 1024 * 1024;
    const CALLED: Word = Word::new(b"/passwd\0");
    let places = [
        "/lib",
        "/lib64",
        "/usr/lib",
        "/usr/lib64",
        "/lib/*",
        "/usr/lib/*",
    ];
    let library = places.iter().find_map(|place| {
        let pattern = format!("{place}/libnss_{source}.so.2");
        tree.glob(pattern.as_bytes(), &mut Vec::new()).pop()
    })?;
    let bytes = tree.read(&library, LIBRARY_MAX).there()?.clone();
    let mut at = 0;
    while let Some(next) = CALLED.find(&bytes, at) {
        let begin = bytes[..next].iter().rposition(|b| !b.is_ascii_graphic());
        let place = &bytes[begin.map_or(0, |begin| begin + 1)..next];
        let group = [place, b"/group\0"].concat();
        let has_both = || bytes.windows(group.len()).any(|part| part == group);
        if place.starts_with(b"/") && place != b"/etc" && has_both() {
            return Some(shown(place));
        }
        at = next + CALLED.len();
    }
    None
}

/// Sources of accounts that are files of the same form, and where they are.
const SECOND_FILES: &[(&str, &str)] = &[
    ("altfiles", "/usr/lib"),
    ("extrausers", "/var/lib/extrausers"),
];

/// One of the files that cannot be read leaves nothing known of all.
fn joined<T>(all: &mut Found<T>, more: Found<T>, put: impl FnOnce(&mut T, T)) {
    match (&mut *all, more) {
        (Found::There(all), Found::There(more)) => put(all, more),
        (Found::Absent, more) => *all = more,
        (Found::There(_), Found::Unread(why)) => *all = Found::Unread(why),
        _ => {}
    }
}

fn more_of_each(all: &mut Secrets, more: Secrets) {
    for (name, hashes) in more {
        all.entry(name).or_default().extend(hashes);
    }
}

fn kept_for<'a>(all: &'a Found<Secrets>, name: &str) -> impl Iterator<Item = (&'a str, Kept)> {
    let of_it = all.there().and_then(|all| all.get(name));
    let of_it = of_it.into_iter().flatten();
    of_it.map(|(by, hash)| (by.as_str(), Kept::read(hash)))
}

/// The sources the C library asks for accounts: the files read here, and after
/// them those that are none. To `unseen` goes that the list of them cannot be
/// read.
fn asked(tree: &Tree, unseen: &mut Vec<String>) -> (BTreeSet<String>, Vec<String>) {
    const READ: &[&str] = &["files", "compat", "systemd", "altfiles", "extrausers"];
    let bytes = tree.says(switch(tree).as_bytes(), FILE_MAX, unseen);
    let bytes = bytes.unwrap_or_default();
    let (mut own, mut others) = (BTreeSet::new(), Vec::new());
    for line in String::from_utf8_lossy(&bytes).lines() {
        let line = line.split('#').next().unwrap_or_default();
        let Some((what, sources)) = line.split_once(':') else {
            continue;
        };
        if !matches!(what.trim(), "passwd" | "shadow" | "group") {
            continue;
        }
        // `[NOTFOUND=return]` says what to do, not where to look.
        let mut a_source = true;
        for word in sources.split_whitespace() {
            a_source &= !word.starts_with('[');
            if a_source && READ.contains(&word) {
                own.insert(word.to_string());
            } else if a_source && !others.iter().any(|other| other == word) {
                others.push(word.to_string());
            }
            a_source |= word.ends_with(']');
        }
    }
    (own, others)
}

/// What there is to say of sources that are asked and are not on this disk.
fn from_others(sources: &[String], switch: &str) -> Option<String> {
    let names: Vec<String> = sources.iter().map(|one| shown(one.as_bytes())).collect();
    (!names.is_empty()).then(|| {
        format!(
            "`{switch}` also takes accounts from {}: who they are is not on this disk",
            listed(&names, 5)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    fn accounts(passwd: &str) -> Accounts {
        let little = Little::new();
        little.file("/etc/passwd", 0o644, passwd);
        Accounts::read(&little.tree)
    }

    #[test]
    fn numbers_are_read_like_the_c_libraries_read_them() {
        assert_eq!(number(b"1000"), Some((1000, None)));
        assert_eq!(number(b" +7"), Some((7, None)));
        assert_eq!(number(b"4294967295"), Some((u32::MAX, None)));
        assert_eq!(number(b"4294967296").unwrap().0, 0);
        assert!(number(b"4294967296")
            .unwrap()
            .1
            .unwrap()
            .contains("too large"));
        assert_eq!(number(b"").unwrap().0, 0);
        assert_eq!(number(b"1x"), None);
        assert_eq!(number(b"-1"), None);
    }

    #[test]
    fn only_lines_that_count_are_accounts() {
        let read = accounts(
            "# a comment\n\nroot:x:0:0:root:/root:/bin/sh\nshort:x:5:5\nnothing\n\
             half::x\n-nis\n+::::::\nempty:x::1:::\n",
        );
        let names: Vec<&str> = read.all().iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["root", "short", "+", "empty"]);
        assert_eq!(read.left_out, ["/etc/passwd: nothing", "/etc/passwd: half"]);
        assert!(read.all()[3].odd.is_some());
    }

    #[test]
    fn a_password_is_where_the_account_says() {
        let little = Little::new();
        little
            .file(
                "/etc/passwd",
                0o644,
                "a:x:1:1:::\nb::2:2:::\nc:$1$s$h:3:3:::\nd:x:4:4:::\ne:*:5:5:::\n",
            )
            .file(
                "/etc/shadow",
                0o600,
                "a:$6$s$h:::::::\nb:!:::::::\na:::::::\n",
            );
        let read = Accounts::read(&little.tree);
        let opens: Vec<bool> = read.all().iter().map(|a| read.opens(a)).collect();
        // `b` has an empty field in passwd: the shadow file is not asked.
        assert_eq!(opens, [true, true, true, false, false]);
        assert_eq!(read.passwords_unread(), None);
    }

    #[test]
    fn a_shadow_file_that_is_a_link_to_elsewhere_is_unread() {
        let little = Little::new();
        little
            .file("/etc/passwd", 0o644, "a:x:1:1:::\n")
            .link("/etc/shadow", "/data/shadow");
        let read = Accounts::read(&little.tree);
        assert!(read.passwords_unread().unwrap().contains("/data/shadow"));
    }

    #[test]
    fn the_members_of_a_group_are_those_listed_and_those_whose_first_it_is() {
        let little = Little::new();
        little
            .file(
                "/etc/passwd",
                0o644,
                "root:x:0:0:::\na:x:1:50:::\nb:x:2:2:::\nc:x:3:3:::\n",
            )
            .file("/etc/group", 0o644, "root:x:0:\nstaff:x:50:root,b,nobody\n");
        let read = Accounts::read(&little.tree);
        assert_eq!(read.members(50), ["a", "b"]);
        assert!(read.members(0).is_empty());
        assert_eq!(read.call_group(50), "`staff`");
        assert_eq!(read.call_user(77), "number 77");
    }

    #[test]
    fn accounts_kept_elsewhere_count_or_are_spoken_of() {
        let little = Little::new();
        little
            .file("/etc/passwd", 0o644, "root:x:0:0:::\n")
            .file("/usr/lib/passwd", 0o644, "bin:x:1:1:::\n")
            .file("/usr/lib/group", 0o644, "bin:x:1:\n")
            .file(
                "/etc/nsswitch.conf",
                0o644,
                "# passwd: nis\npasswd: files altfiles [NOTFOUND=return UNAVAIL=continue] sss # ldap\n\
                 group: files systemd\nhosts: files dns\n",
            )
            .file("/etc/userdb/dev.user", 0o644, "{}");
        let mut read = Accounts::read(&little.tree);
        assert_eq!((read.all().len(), read.all_groups().len()), (2, 1));
        assert_eq!(read.elsewhere.len(), 2);
        assert!(
            read.elsewhere[0].contains("from `sss`:"),
            "{:?}",
            read.elsewhere
        );
        assert!(read.elsewhere[1].contains("/etc/userdb"));
        read.go_without(&|_| None);
        assert_eq!((read.elsewhere.len(), read.strangers.len()), (2, 2));
        assert_eq!(read.told, [""; 0]);
        read.go_without(&|source| Some(format!("{source} is gone")));
        assert_eq!((read.elsewhere.len(), read.strangers.len()), (1, 1));
        assert!(read.told[0].ends_with("nobody is asked there: sss is gone"));
    }
}
