//! Commands that run by themselves and change who there is, and how he gets in:
//! `passwd -d root`, a line put into `/etc/passwd`. The disk shows the account
//! files as they are before them.
//!
//! Which part of a script runs is not known from outside. So the rules are held
//! against the accounts as each of the commands leaves them, one after the
//! other, and not only as the last one does. What only the running system knows
//! is told, and what hangs on it has no answer. A program that is no command of
//! a shell is not looked into: what it does with these files stands nowhere.
//!
//! Tried with 3,200 random scripts, really run with BusyBox 1.36, the shadow
//! tools 4.13 and Debian's `adduser`: 3,138 left the files as it is said here.
//! In the others a program refused what it was told, or wrote through a link:
//! no account without a password and no second root was missed. Each was a few
//! of some eighty lines, one after the other, in `/`: `passwd`, `chpasswd`,
//! `useradd`, `usermod`, `adduser` and their like, and `sed`, `cat`, `tee`,
//! `cp`, `mv` and `ln` with whole paths, also in pipes, brackets and loops over
//! written words. Not among them, and held only by the tests here and in
//! `rules/tests/start_accounts.rs`: `cd` and paths that begin where a script
//! is, functions and what a script is told, `find` and `xargs`, `su -c`,
//! archives, mounts, other roots, and what units write.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use super::accounts::Accounts;
use super::crypt::Kept;
use super::mounts;
use super::new_accounts::{adduser_opens_homes, homes_are_open, makes_homes, NewAccounts, Way};
use super::start_names::{self, Named};
pub(super) use super::startup::shell::MARK;
use super::startup::shell::{unmarked, At, Joint, DIALOGS};
use super::startup::starts::is_many_in_one;
use super::startup::{is_wrapped, Holds, Started, Startup};
use super::unpackers::{fills, Fills};
use crate::sed;
use crate::text::{counted, cut_name, fits, has_pattern, shown};
use crate::tree::{join, made_later, name, split, tell, within, Found, Tree};

const PASSWD: &str = "/etc/passwd";
const SHADOW: &str = "/etc/shadow";
const GROUP: &str = "/etc/group";
const FILES: &[&str] = &[PASSWD, SHADOW, GROUP, "/etc/gshadow"];
const FILE_MAX: u64 = 16 * 1024 * 1024;
/// So many times the accounts are looked at anew.
const CHANGES_MAX: usize = 100;

/// What following all commands may cost together, in letters that are gone
/// through. An ordinary system needs some hundred thousand; a script that is
/// made to be followed for ever comes to an end after some seconds.
pub(super) const WORK_MAX: usize = 300_000_000;
/// What a step of `sed` costs, what a command does whatever it is, and for each
/// letter of the account files another look at who can get in.
const STEP: usize = 8;
pub(super) const COMMAND: usize = 64;
const LOOK: usize = 16;
/// So many names of files are looked at for patterns.
const NAMES_MAX: usize = 100_000;

/// Stands for the hash that a program makes of the password it is given: that
/// one works. Which kind of hash it makes is not looked at.
const SET: &[u8] = b"$y$j9T$made$then";

/// The accounts once one more command has run.
#[derive(Debug)]
pub(crate) struct After {
    /// The file the command stands in.
    pub by: Vec<u8>,
    /// Which command it is, and when it runs.
    pub says: String,
    /// It can also be otherwise: a branch of a script decides on it.
    pub is_open: bool,
    /// That is no part of a start.
    pub is_aside: bool,
    pub accounts: Accounts,
}

/// A program that changes accounts: the letters of its options that have a word
/// behind them, and which letter a long one stands for.
struct Program {
    names: &'static [&'static str],
    valued: &'static str,
    long: &'static [(&'static str, char)],
}

/// From the manuals of the shadow tools, of Debian's `adduser` and of BusyBox.
#[rustfmt::skip]
const PROGRAMS: &[Program] = &[
    Program { names: &["passwd"], valued: "inrRwx",
        long: &[("delete", 'd'), ("lock", 'l'), ("unlock", 'u'), ("expire", 'e'), ("status", 'S'), ("root", 'R'), ("inactive", 'i'), ("mindays", 'n'), ("maxdays", 'x'), ("warndays", 'w')] },
    Program { names: &["chpasswd"], valued: "csRP",
        long: &[("encrypted", 'e'), ("md5", 'm'), ("crypt-method", 'c'), ("sha-rounds", 's'), ("root", 'R'), ("prefix", 'P')] },
    Program { names: &["usermod"], valued: "cdefgGlpsuvVwWRPZ",
        long: &[("append", 'a'), ("groups", 'G'), ("gid", 'g'), ("login", 'l'), ("lock", 'L'), ("unlock", 'U'), ("non-unique", 'o'), ("password", 'p'), ("uid", 'u'), ("remove", 'r'),
            ("comment", 'c'), ("home", 'd'), ("expiredate", 'e'), ("inactive", 'f'), ("shell", 's'), ("root", 'R'), ("prefix", 'P')] },
    Program { names: &["useradd", "adduser"], valued: "bcdefgGhkKpsuRPZ",
        long: &[("disabled-password", 'D'), ("disabled-login", 'D'), ("uid", 'u'), ("non-unique", 'o'), ("password", 'p'), ("gid", 'g'), ("groups", 'G'), ("ingroup", 'G'), ("system", 'r'), ("home-dir", 'd'), ("home", 'd'), ("shell", 's'),
            ("comment", 'c'), ("gecos", 'c'), ("base-dir", 'b'), ("create-home", 'm'), ("no-create-home", 'M'), ("expiredate", 'e'), ("inactive", 'f'), ("skel", 'k'), ("key", 'K'), ("conf", 'b'), ("firstuid", 'b'), ("lastuid", 'b'),
            ("root", 'R'), ("prefix", 'P')] },
    Program { names: &["userdel", "deluser"], valued: "RP",
        long: &[("root", 'R'), ("prefix", 'P'), ("backup-to", 'P')] },
    Program { names: &["groupadd", "addgroup"], valued: "gKpRPU",
        long: &[("gid", 'g'), ("password", 'p'), ("root", 'R'), ("prefix", 'P'), ("users", 'U')] },
    Program { names: &["gpasswd"], valued: "adAMQ",
        long: &[("add", 'a'), ("delete", 'd'), ("members", 'M'), ("administrators", 'A'), ("root", 'Q')] },
];

/// Programs that are given files to work on, and are followed: a name without a
/// directory is one below the place the script went to.
const OF_FILES: &[&str] = &[
    "tee", "cp", "mv", "install", "ln", "rsync", "rm", "unlink", "sed",
];

/// Functions that OpenWrt's own scripts have (`/lib/functions.sh`,
/// `/lib/preinit/80_mount_root`): each is known by what it does, and what is in
/// it is not read again.
pub(super) const OF_OPENWRT: &[&str] = &[
    "user_add",
    "group_add",
    "group_add_next",
    "group_add_user",
    "add_group_and_user",
    // Puts lines back that a saved copy of the same file has.
    "missing_lines",
];

/// The words behind a program: its options by their letters, and the others.
struct Told<'a> {
    options: Vec<(char, &'a [u8])>,
    plain: Vec<&'a [u8]>,
}

impl<'a> Told<'a> {
    fn read(program: &Program, words: &'a [Vec<u8>]) -> Told<'a> {
        let (mut options, mut plain) = (Vec::new(), Vec::new());
        let mut words = words.iter().map(Vec::as_slice);
        while let Some(word) = words.next() {
            if word == b"--" {
                plain.extend(words);
                break;
            }
            if let Some(long) = word.strip_prefix(b"--") {
                let mut parts = long.splitn(2, |b| *b == b'=');
                let (called, value) = (parts.next().unwrap_or_default(), parts.next());
                let known = program.long.iter();
                let known = known.clone().find(|(name, _)| name.as_bytes() == called);
                let letter = known.map_or(' ', |(_, letter)| *letter);
                let value = match program.valued.contains(letter) {
                    true => value.or_else(|| words.next()),
                    false => None,
                };
                options.push((letter, value.unwrap_or_default()));
            } else if word.len() > 1 && word[0] == b'-' {
                let mut letters = &word[1..];
                while let Some((letter, rest)) = letters.split_first() {
                    letters = rest;
                    let letter = char::from(*letter);
                    let mut value = &b""[..];
                    if program.valued.contains(letter) {
                        value = match rest.is_empty() {
                            true => words.next().unwrap_or_default(),
                            false => rest,
                        };
                        letters = b"";
                    }
                    options.push((letter, value));
                }
            } else {
                plain.push(word);
            }
        }
        Told { options, plain }
    }

    fn has(&self, letter: char) -> bool {
        self.options.iter().any(|(one, _)| *one == letter)
    }

    /// `adduser` is told to ask for no password, or for an account nobody logs
    /// in to.
    fn is_quiet(&self) -> bool {
        ['D', 'S', 'r'].iter().any(|letter| self.has(*letter))
    }

    fn value(&self, letter: char) -> Option<&'a [u8]> {
        let mut own = self.options.iter().rev().filter(|(one, _)| *one == letter);
        own.next().map(|(_, value)| *value)
    }
}

/// A question that a rule asks about accounts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asks {
    /// Who there is, by name and number.
    Who,
    /// Who else is root.
    Root,
    /// Who has no password.
    Without,
    /// With what the passwords are kept.
    Hash,
    /// Who gets in with a password.
    Login,
}

/// What a command leaves without an answer of whose words only the running
/// system knows some: the questions whose answer it can change, whatever these
/// words are.
#[derive(Debug, Clone)]
pub(super) struct Unknown {
    of: &'static [Asks],
    /// Whose password it is, where it is about one.
    whose: Option<Vec<u8>>,
    /// Its script is one that asks somebody, or that such a one starts.
    asked: bool,
    /// It is about who may use which numbers of others: `/etc/subuid`.
    of_ranges: bool,
}

/// Somebody is there, is gone or has another name or number. `useradd` and
/// `adduser` lock a password that they are given none for, and refuse a number
/// that is taken unless they are told `-o`: neither makes another root, nor
/// somebody without a password.
const SOMEBODY: &[Asks] = &[Asks::Who];
/// He can have root's number.
const ANY_NUMBER: &[Asks] = &[Asks::Who, Asks::Root];
/// Somebody has no password any more, or his old one again.
const NO_PASSWORD: &[Asks] = &[Asks::Without, Asks::Login];
/// Somebody has the password that a program makes of a word: one that works, in
/// the way passwords are kept on this system.
const A_PASSWORD: &[Asks] = &[Asks::Login];
/// It is said how that one is kept.
const A_HASH: &[Asks] = &[Asks::Hash, Asks::Login];
/// What stands in the place of a password can be anything.
const ANY_PASSWORD: &[Asks] = &[Asks::Without, Asks::Hash, Asks::Login];
const EVERYTHING: &[Asks] = &[
    Asks::Who,
    Asks::Root,
    Asks::Without,
    Asks::Hash,
    Asks::Login,
];
/// Who is in which group, and all else that no question is about. Where the
/// group is known, whoever gets into it is one of its members.
const NOTHING: &[Asks] = &[];

/// The commands that are followed, with words that only the running system
/// knows, and the questions that have no answer then. `$1` is one of these
/// words. `rules/tests/start_accounts.rs` tries each line.
#[cfg(test)]
#[rustfmt::skip]
pub(crate) const COMMANDS: &[(&str, &[Asks])] = &[
    // ---- useradd, and adduser of BusyBox and of Debian.
    ("useradd -u $1 -g $2 -m -d /home/$3 -s /bin/bash $3", SOMEBODY),
    ("useradd -u $1 late", SOMEBODY),
    ("useradd -r $1", SOMEBODY),
    ("useradd -o -u $1 $2", ANY_NUMBER),
    ("useradd -o -u 0 $1", ANY_NUMBER),
    ("useradd -p $1 late", ANY_PASSWORD),
    ("useradd -p '' $1", &[Asks::Who, Asks::Without, Asks::Login]),
    ("useradd -p '$6$a$b' $1", &[Asks::Who, Asks::Hash, Asks::Login]),
    ("useradd -p '!' $1", SOMEBODY),
    ("useradd -G $1 late", NOTHING),
    ("adduser -D $1", SOMEBODY),
    ("adduser -S $1", SOMEBODY),
    ("adduser -D -u $1 $2", SOMEBODY),
    ("adduser --disabled-password --gecos '' $1", SOMEBODY),
    ("adduser --system $1", SOMEBODY),
    ("adduser $1", &[Asks::Who, Asks::Login]),
    ("adduser $1 staff", NOTHING),
    // ---- usermod.
    ("usermod -l $1 www", SOMEBODY),
    ("usermod -l late $1", SOMEBODY),
    ("usermod -u $1 www", SOMEBODY),
    ("usermod -u 0 $1", SOMEBODY),
    ("usermod -o -u $1 www", ANY_NUMBER),
    ("usermod -o -u 0 $1", ANY_NUMBER),
    ("usermod -p $1 www", ANY_PASSWORD),
    ("usermod -p '' $1", NO_PASSWORD),
    ("usermod -U $1", NO_PASSWORD),
    ("usermod -L $1", NOTHING),
    ("usermod -aG $1 www", NOTHING),
    ("usermod -aG staff $1", NOTHING),
    ("usermod -s /bin/bash -d /home/$1 $1", NOTHING),
    // ---- userdel.
    ("userdel -r $1", SOMEBODY),
    ("deluser $1", SOMEBODY),
    // ---- passwd and chpasswd.
    ("passwd -d $1", NO_PASSWORD),
    ("passwd -u $1", NO_PASSWORD),
    ("passwd -l $1", NOTHING),
    ("passwd -e $1", NOTHING),
    ("printf '%s\\n%s\\n' $2 $2 | passwd $1", A_PASSWORD),
    ("echo $1:$2 | chpasswd", A_PASSWORD),
    ("wget -O- $1 | chpasswd", A_PASSWORD),
    ("echo $1:$2 | chpasswd -c MD5", A_HASH),
    ("echo $1:$2 | chpasswd -e", ANY_PASSWORD),
    ("echo www:$2 | chpasswd -e", ANY_PASSWORD),
    ("echo $1: | chpasswd -e", NO_PASSWORD),
    ("echo $1:'$6$a$b' | chpasswd -e", A_HASH),
    // ---- groupadd, addgroup, gpasswd.
    ("groupadd -g $1 $2", NOTHING),
    ("addgroup $1", NOTHING),
    ("addgroup www $1", NOTHING),
    ("gpasswd -a $1 staff", NOTHING),
    // ---- What gets into the files, by the fields of a line.
    ("echo \"$1:x:1005:1005::/:/bin/sh\" >> /etc/passwd", SOMEBODY),
    ("echo \"late:x:$1:5::/:/bin/sh\" >> /etc/passwd", ANY_NUMBER),
    ("echo \"$1:x:0:0::/:/bin/sh\" >> /etc/passwd", ANY_NUMBER),
    ("echo \"late:$1:1005:5::/:/bin/sh\" >> /etc/passwd", ANY_PASSWORD),
    ("echo \"$1::1005:5::/:/bin/sh\" >> /etc/passwd", &[Asks::Who, Asks::Without, Asks::Login]),
    ("echo \"late:x:1005:5:$1:/:/bin/sh\" >> /etc/passwd", NOTHING),
    ("echo \"$1\" >> /etc/passwd", EVERYTHING),
    ("echo \"$1:!:::::::\" >> /etc/shadow", NOTHING),
    ("echo \"$1::::::::\" >> /etc/shadow", NO_PASSWORD),
    ("sed -i \"s/^www:[^:]*:/www:$1:/\" /etc/shadow", ANY_PASSWORD),
    ("echo \"staff:x:50:$1\" >> /etc/group", NOTHING),
    ("wget -O /etc/x $1; cat /run/x > /etc/passwd", EVERYTHING),
    ("cp $1 /etc/shadow", ANY_PASSWORD),
    ("cp $1 /etc/group", NOTHING),
    ("sed -i -f $1 /etc/passwd", EVERYTHING),
    ("newusers $1", EVERYTHING),
    // ---- What names the files or their directory, and is not known to leave them.
    ("f() { mount --bind /data/$1 /$1; }; f $2", EVERYTHING),
    ("mv /etc /etc.old; mv /data/etc /etc", EVERYTHING),
    ("mount --move /data/etc /etc", EVERYTHING),
    ("mount -a -T /data/none", EVERYTHING),
    ("find /etc -name shadow -exec sed -i 's/!//' {} \\;", EVERYTHING),
    ("patch -d / -p1 < /data/x", EVERYTHING),
    ("unzip -d /etc /data/x", EVERYTHING),
    ("unsquashfs -d /etc /data/x", EVERYTHING),
    ("wget -O /etc/shadow http://x", ANY_PASSWORD),
    ("curl -o /etc/passwd http://x", EVERYTHING),
    ("python3 -c 'open(\"/etc/passwd\",\"a\").write(\"x::0:0::/:/bin/sh\")'", EVERYTHING),
    ("gawk -i inplace '{sub(/!/,\"\")}1' /etc/shadow", ANY_PASSWORD),
    ("cd /etc; own-tool shadow", ANY_PASSWORD),
    ("for f in $1 $2; do cp /data/$f /etc/; done", EVERYTHING),
    ("cd /etc; for f in $1; do sed -i s/a/b/ $f; done", EVERYTHING),
    ("ls /data | while read f; do cat /data/$f > /etc/$f; done", EVERYTHING),
    ("sed -i s/a/b/ $ROOT/etc/passwd", EVERYTHING),
    ("sed -i s/a/b/ /etc/$1", EVERYTHING),
    ("echo x > /etc/$1", EVERYTHING),
    ("rm -rf /etc", EVERYTHING),
    ("own-tool --root=/", EVERYTHING),
    ("own-tool /etc/group", NOTHING),
    // ---- What names them and is harmless.
    ("grep -q ^root: /etc/passwd && cat /etc/shadow > /tmp/x", NOTHING),
    ("chmod 600 /etc/shadow; ls -l /etc; [ -d /$1 ] && mkdir -p /$1", NOTHING),
    ("find /etc -name '*.dpkg-old' -delete", NOTHING),
    ("cp -a /etc /mnt/backup; tar cf /tmp/x.tar /etc", NOTHING),
    ("d=$(mktemp -d); mkdir $d/etc; cp /data/$1 $d/etc/; own-tool -C $d/etc", NOTHING),
    ("d=$(mktemp -d); cp -a /etc $d/; sed -i 's/^root:[^:]*:/root::/' $d/etc/shadow", NOTHING),
    ("(cd /srv; own-tool passwd)", NOTHING),
    ("own-tool /etc/passwdqc.conf /etc/default/$1", NOTHING),
    ("tar xzf $1 -C /", EVERYTHING),
    // ---- What is unpacked goes where the options say, or nowhere.
    ("cpio --extract --make-directories < $1", EVERYTHING),
    ("cd $(mktemp -d); cpio -idm < $1", NOTHING),
    ("cpio -i --to-stdout < $1", NOTHING),
    ("tar -xOzf $1", NOTHING),
    ("tar -tzf $1 -C /", NOTHING),
    // ---- The functions of OpenWrt's scripts.
    ("user_add $1 1005", SOMEBODY),
    ("user_add late $1", ANY_NUMBER),
    ("group_add_user staff $1", NOTHING),
];

/// Whether a program asks whoever sits at the console.
fn asks_somebody(program: &[u8]) -> bool {
    let is = |own: &&str| own.as_bytes() == program;
    DIALOGS.iter().any(is) || program == b"systemd-ask-password"
}

/// Who asks somebody when the system starts.
struct Asking<'s> {
    /// The scripts that do, and those that they start.
    scripts: BTreeSet<&'s [u8]>,
    /// The variables that have the answer in them: `read -s PASS`.
    names: BTreeSet<&'s [u8]>,
}

impl<'s> Asking<'s> {
    fn among(started: &'s [Started]) -> Asking<'s> {
        fn program(one: &Started) -> &[u8] {
            one.words.first().map(|word| name(word)).unwrap_or_default()
        }
        let shows = |word: &Vec<u8>| word.starts_with(b"-p") || word.starts_with(b"-s");
        let reads = |one: &&Started| program(one) == b"read" && one.words.iter().any(shows);
        let is_a_dialog = |one: &&Started| asks_somebody(program(one));
        let asks = started.iter().filter(|one| is_a_dialog(one) || reads(one));
        let mut scripts: BTreeSet<&[u8]> = asks.map(|one| &one.by[..]).collect();
        // One is started before what is in it.
        for one in started {
            if let Some(program) = one
                .program
                .as_ref()
                .filter(|_| scripts.contains(&one.by[..]))
            {
                scripts.insert(program);
            }
        }
        let words = started.iter().filter(reads).flat_map(|one| &one.words);
        Asking {
            scripts,
            names: words.map(Vec::as_slice).collect(),
        }
    }

    /// Whether something that is not known in these is what somebody says, and
    /// not what a file says or another program.
    fn is_said<'t>(&self, texts: impl Iterator<Item = &'t [u8]>) -> bool {
        let is_part = |b: &u8| b.is_ascii_alphanumeric() || b"_-".contains(b);
        let is_an_answer = |word: &[u8]| asks_somebody(word) || self.names.contains(word);
        let mut open = texts.flat_map(|text| text.split(|b| *b == MARK).skip(1).step_by(2));
        open.any(|open| open.split(|b| !is_part(b)).any(is_an_answer))
    }
}

/// All commands in their order, and for each those whose text it is given to
/// read, by their places. `None` where that comes from outside of its script.
pub(super) struct All<'s> {
    started: &'s [Started],
    from: Vec<Option<Rc<Vec<usize>>>>,
}

/// Commands one after the other: a script, or what stands in brackets.
#[derive(Default)]
struct List {
    given: Option<Rc<Vec<usize>>>,
    /// Whose text comes out of its pipes that are over, and out of the last one.
    out: Vec<usize>,
    last: Vec<usize>,
}

impl List {
    /// What the next one in it reads.
    fn next(&mut self, piped: bool) -> Option<Rc<Vec<usize>>> {
        let last = std::mem::take(&mut self.last);
        if piped {
            return Some(Rc::new(last));
        }
        self.out.extend(last);
        self.given.clone()
    }
}

impl All<'_> {
    /// Whether something comes to it from a command in front of it.
    pub fn is_given(&self, index: usize) -> bool {
        self.from[index].is_some()
    }

    pub fn of(started: &[Started]) -> All<'_> {
        /// Of lists in lists, each of which goes to a file, too.
        const MOST: usize = 10_000_000;
        let mut left = MOST;
        let mut scripts: BTreeMap<usize, Vec<List>> = BTreeMap::new();
        let mut from = Vec::with_capacity(started.len());
        for (index, one) in started.iter().enumerate() {
            let lists = scripts.entry(one.text).or_default();
            if lists.is_empty() {
                lists.push(List::default());
            }
            let (mut piped, mut into) = (false, false);
            for joint in &one.before {
                match joint {
                    Joint::Pipe => piped = true,
                    Joint::Into => into = true,
                    Joint::Word => lists.push(List::default()),
                    Joint::List => {
                        let list = lists.last_mut().unwrap();
                        let given = list.next(std::mem::take(&mut piped));
                        lists.push(List {
                            given,
                            ..List::default()
                        });
                    }
                }
            }
            let is_whole = lists.len() == 1;
            let list = lists.last_mut().unwrap();
            if into {
                left = left.saturating_sub(list.last.len());
                from.push((left > 0).then(|| Rc::new(list.last.clone())));
                if one.away {
                    list.last.clear();
                }
            } else {
                from.push(list.next(piped));
                list.last.extend((!one.away).then_some(index));
            }
            if is_whole {
                // What a script puts out as a whole nobody reads here.
                list.out.clear();
            }
            for joint in &one.after {
                if lists.len() < 2 {
                    break;
                }
                let mut list = lists.pop().unwrap();
                if *joint == Joint::List {
                    list.out.append(&mut list.last);
                    lists.last_mut().unwrap().last = list.out;
                }
            }
        }
        All { started, from }
    }
}

pub(super) struct Work<'t> {
    tree: &'t Tree,
    /// The account files as they are now; one that is not there is not among
    /// them.
    files: BTreeMap<&'static str, Arc<Vec<u8>>>,
    /// What the commands wrote into other files; `None` when nobody knows.
    others: BTreeMap<Vec<u8>, Option<Vec<u8>>>,
    /// Those among them that say something else when a branch is not taken,
    /// and when it is.
    of_a_branch: BTreeMap<Vec<u8>, Arc<str>>,
    /// Every branch is taken: else none of which it is not known.
    all_branches: bool,
    /// The branch on which hangs what the last command does.
    hangs_on: RefCell<Option<Arc<str>>>,
    /// OpenWrt's boards can come with a password; whether one does.
    of_a_board: bool,
    /// The numbers of groups that somebody gets into whom only the running
    /// system knows, and what the script calls him.
    somebody: Vec<(u32, String)>,
    /// Those that `useradd` or `adduser` made, and how.
    ways: BTreeMap<Vec<u8>, Way>,
    /// The script that is followed now asks somebody.
    asks: bool,
    /// Where they really are: those whose own commands are among the others.
    scripts: Option<&'t BTreeSet<Vec<u8>>>,
    /// How much of [`WORK_MAX`] and [`NAMES_MAX`] is left.
    left: Cell<usize>,
    names: Cell<usize>,
}

pub(super) fn is_known(word: &[u8]) -> bool {
    !word.contains(&MARK)
}

/// The place of the program in a command: `nice -n 5 passwd …` has the words of
/// another one in front of it.
pub(super) fn own_word(words: &[Vec<u8>], is_one: impl Fn(&[u8]) -> bool) -> Option<usize> {
    let is_in_front = |at: usize| {
        let of_an_option = at > 0 && words[at - 1].starts_with(b"-");
        let is_number = words[at].first().is_some_and(u8::is_ascii_digit);
        is_wrapped(&words[at]) || (at > 0 && (of_an_option || is_number))
    };
    (0..words.len()).find(|at| is_one(&words[*at]) || !is_in_front(*at))
}

/// The texts between marks: a variable, or a command whose output it is.
fn marked(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|b| *b == MARK).skip(1).step_by(2)
}

fn fields(line: &[u8]) -> Vec<Vec<u8>> {
    let (mut found, mut inside) = (vec![Vec::new()], false);
    for byte in line {
        inside ^= *byte == MARK;
        match byte {
            b':' if !inside => found.push(Vec::new()),
            byte => found.last_mut().unwrap().push(*byte),
        }
    }
    found
}

fn lines(text: &[u8]) -> Vec<Vec<Vec<u8>>> {
    let text = text.strip_suffix(b"\n").unwrap_or(text);
    let all = text.split(|b| *b == b'\n');
    all.filter(|line| !line.is_empty()).map(fields).collect()
}

fn together(lines: Vec<Vec<Vec<u8>>>) -> Vec<u8> {
    let mut out = Vec::new();
    for line in lines {
        out.extend(line.join(&b':'));
        out.push(b'\n');
    }
    out
}

/// Follow them, and put to the accounts what comes of each.
pub(super) fn follow(tree: &Tree, startup: &Startup, accounts: &mut Accounts) {
    follow_for(WORK_MAX, tree, startup, accounts);
}

/// What a first program does that is not known here can be anything: a directory
/// laid over `/etc`, a line put into a file.
pub(super) fn by_the_first(startup: &Startup, accounts: &mut Accounts) {
    let unknown = startup.first_is_unknown().into_iter();
    for says in unknown.chain(startup.closed(Holds::Accounts)) {
        accounts.has_no_answer(EVERYTHING, says);
    }
}

/// The same with what it may cost: first only what is run in any case, then once
/// more with all that hangs on a branch of a script, and at last with what does
/// so at another time than at the start.
fn follow_for(most: usize, tree: &Tree, startup: &Startup, accounts: &mut Accounts) {
    let started = &startup.started;
    let has_branches = started.iter().any(|one| hangs_on(one).is_some());
    let has_others = started.iter().any(|one| !one.when.is_of_the_start());
    let (mut left, mut new) = (most, NewAccounts::default());
    for (is_one, which) in [
        (true, Which::IN_ANY_CASE),
        (has_branches, Which::AT_THE_START),
        (has_others, Which::ALL),
    ] {
        if is_one {
            left = follow_these(which, left, tree, startup, accounts, &mut new);
        }
    }
    for says in new.say() {
        tell(&mut accounts.told, says);
    }
}

/// Which commands are followed.
#[derive(Clone, Copy)]
struct Which {
    all_branches: bool,
    /// Not only those that are a part of the start.
    at_any_time: bool,
}

impl Which {
    const IN_ANY_CASE: Which = Which {
        all_branches: false,
        at_any_time: true,
    };
    const AT_THE_START: Which = Which {
        all_branches: true,
        at_any_time: false,
    };
    const ALL: Which = Which {
        all_branches: true,
        at_any_time: true,
    };
}

/// The branch on which it hangs whether a command is run as it stands there.
fn hangs_on(one: &Started) -> Option<&Arc<str>> {
    one.only.as_ref().or(one.only_so.as_ref())
}

fn follow_these(
    which: Which,
    most: usize,
    tree: &Tree,
    startup: &Startup,
    accounts: &mut Accounts,
    new: &mut NewAccounts,
) -> usize {
    let started = &startup.started;
    // Each script of its own is gone through in its order.
    let all_branches = which.all_branches;
    let runs = |one: &Started| {
        let is_certain = hangs_on(one).is_none() || all_branches;
        let is_then = one.when.is_of_the_start() || which.at_any_time;
        one.as_root && one.root.is_empty() && !one.uncalled && is_certain && is_then
    };
    let of_a_board = |one: &Started| {
        let first = one.words.first();
        runs(one) && first.is_some_and(|word| word.starts_with(b"ucidef_set_root_password"))
    };
    let mut work = Work::of(most, tree);
    work.scripts = Some(&startup.scripts);
    work.all_branches = all_branches;
    work.of_a_board = started.iter().any(of_a_board);
    // The branch that decided on what the files say by now.
    let mut decided: Option<Arc<str>> = None;
    let (mut said, mut count) = (BTreeSet::new(), 0);
    let asking = Asking::among(started);
    let mut is_whole = true;
    // What each script leaves open at another time: the first command, and how many.
    let mut aside: Vec<(String, String, usize)> = Vec::new();
    let all = All::of(started);
    for (index, one) in started.iter().enumerate().filter(|(_, one)| runs(one)) {
        let before = work.files.clone();
        work.asks = asking.scripts.contains(&one.by[..]);
        let mut unknown = work.command(one, &all, index);
        // What came out of it when nothing was left is not what it does.
        if !work.spend(COMMAND) {
            is_whole = false;
            break;
        }
        for (group, name) in std::mem::take(&mut work.somebody) {
            accounts.joins(group, name);
        }
        let changed = work.files != before;
        // What is open at another time than at the start costs no answer.
        let is_aside = !one.when.is_of_the_start();
        let is_told = which.all_branches && which.at_any_time && !is_aside;
        if (!changed && unknown.is_empty()) || is_told {
            continue;
        }
        let when = one.when.text().unwrap_or("the system starts");
        let line = cut_name(shown(&one.line()));
        let by = format!("When {when}, `{}`", shown(&one.by));
        let mut runs = format!("{by} runs `{line}`");
        // Of what is certain only this one can be otherwise, and once a branch
        // was taken all that comes behind it.
        let own = hangs_on(one).cloned();
        let hangs_on = work.hangs_on.take().or_else(|| decided.clone());
        match (&own, &hangs_on) {
            (Some(only), _) => runs.push_str(&format!(", but {only}")),
            (None, Some(only)) => runs.push_str(&format!(
                ", and what that makes of the accounts hangs on a command that is run {only}"
            )),
            _ => {}
        }
        let but = own.as_ref().map(|only| format!(", but {only}"));
        let but = but.unwrap_or_default();
        let open = own.or(hangs_on);
        if changed && all_branches {
            decided.clone_from(&open);
        }
        unknown.truncate(CHANGES_MAX);
        let is_said = unknown.iter().any(|unknown| unknown.asked) && {
            let reads = work.input(&all, index, 0).unwrap_or_default();
            let words = one.open.iter().map(Vec::as_slice);
            asking.is_said(words.chain([&reads[..], &one.reads]))
        };
        for Unknown {
            of,
            whose,
            asked,
            of_ranges,
        } in unknown
        {
            let whose = whose.map_or("some account".to_string(), |name| {
                format!("`{}`", shown(&name))
            });
            let what = match of {
                _ if asked && is_said => "with what somebody says who is asked for it".to_string(),
                _ if of_ranges => {
                    "which numbers of others somebody may use then is not known here".to_string()
                }
                [] => "who is in which group then is not known here".to_string(),
                [Asks::Who, ..] => "which accounts there are then is not known here".to_string(),
                _ => format!("which password {whose} has then is not known here"),
            };
            let says = format!("{runs}: {what}");
            if is_aside {
                let open = format!("{by}: {what}");
                match aside.iter_mut().find(|(known, ..)| *known == open) {
                    Some((_, _, more)) => *more += 1,
                    None => aside.push((open, says, 0)),
                }
                continue;
            }
            match of.is_empty() || asked {
                true => tell(&mut accounts.told, says),
                false => accounts.has_no_answer(of, says),
            }
        }
        let mut state = DefaultHasher::new();
        work.files.hash(&mut state);
        if !changed || !said.insert((&one.by, &one.words, &one.to, state.finish())) {
            continue;
        }
        count += 1;
        let size: usize = work.files.values().map(|text| text.len()).sum();
        if count > CHANGES_MAX || !work.spend(size * LOOK) {
            is_whole = false;
            break;
        }
        let texts = work
            .files
            .iter()
            .map(|(path, text)| (*path, plain(path, text)));
        let gone = FILES.iter().filter(|path| !work.files.contains_key(**path));
        let gone = gone.map(|path| (*path, None));
        let texts = texts.map(|(path, text)| (path, Some(text))).chain(gone);
        let later = Accounts::with(tree, &texts.collect());
        accounts.also_later(&later);
        new.after((accounts, &later), (&by, &but), &work.ways);
        accounts.after.push(After {
            by: one.by.clone(),
            says: match open {
                None => format!("{runs}, and from then on it is so."),
                Some(_) => format!("{runs}."),
            },
            is_open: open.is_some(),
            is_aside,
            accounts: later,
        });
    }
    for (_, mut says, more) in aside {
        if more > 0 {
            says.push_str(&format!(
                ". {} it as open",
                counted(
                    more,
                    "more command of it leaves",
                    "more commands of it leave"
                )
            ));
        }
        tell(&mut accounts.told, says);
    }
    if !is_whole {
        let says = "more commands change accounts when the system starts than were followed";
        tell(&mut accounts.elsewhere, says.to_string());
        return 0;
    }
    work.left.get()
}

/// A file as the readers of accounts take it: a line that is not known is
/// another one's concern, and so is a password.
fn plain(path: &str, text: &[u8]) -> Vec<u8> {
    let mut all = lines(text);
    if all.iter().flatten().all(|field| is_known(field)) {
        return text.to_vec();
    }
    all.retain(|line| {
        let own = match path {
            PASSWD => [0, 2],
            _ => [0, 0],
        };
        own.iter()
            .all(|at| line.get(*at).is_none_or(|field| is_known(field)))
    });
    for line in &mut all {
        for (index, field) in line.iter_mut().enumerate() {
            if !is_known(field) {
                *field = match index {
                    1 => b"!".to_vec(),
                    _ => Vec::new(),
                };
            }
        }
    }
    together(all)
}

impl Unknown {
    fn of(of: &'static [Asks]) -> Unknown {
        Unknown {
            of,
            whose: None,
            asked: false,
            of_ranges: false,
        }
    }

    fn for_(self, whose: Option<&[u8]>) -> Unknown {
        Unknown {
            whose: whose.map(<[u8]>::to_vec),
            ..self
        }
    }
}

impl Work<'_> {
    pub fn of(most: usize, tree: &Tree) -> Work<'_> {
        let read = |path: &&'static str| match tree.read(path.as_bytes(), FILE_MAX) {
            Found::There(text) => Some((*path, Arc::new(text))),
            _ => None,
        };
        Work {
            tree,
            files: FILES.iter().filter_map(read).collect(),
            others: BTreeMap::new(),
            of_a_branch: BTreeMap::new(),
            all_branches: true,
            hangs_on: RefCell::default(),
            of_a_board: false,
            somebody: Vec::new(),
            ways: BTreeMap::new(),
            asks: false,
            scripts: None,
            left: Cell::new(most),
            names: Cell::new(NAMES_MAX),
        }
    }

    /// What is not known is what a program is told, and not what it does. Where
    /// somebody is asked for that it is no concern of the disk.
    fn told(&self, of: &'static [Asks]) -> Unknown {
        Unknown {
            asked: self.asks,
            ..Unknown::of(of)
        }
    }

    /// What is not known when a program is given this as the password of an
    /// account: nothing where both are, for then it is followed.
    fn password_for(&self, whose: Option<&[u8]>, password: &[u8]) -> Option<Unknown> {
        let whose = whose.filter(|whose| is_known(whose));
        let of = left_open(password);
        match is_known(password) {
            false => Some(self.told(of).for_(whose)),
            // It does not matter who it is that has none.
            true => (whose.is_none() && !of.is_empty()).then(|| Unknown::of(of)),
        }
    }

    /// Whether something is left once these letters are gone through.
    pub fn spend(&self, letters: usize) -> bool {
        self.left.set(self.left.get().saturating_sub(letters));
        self.left.get() > 0
    }

    /// The text, unless it is larger than any that is looked at.
    fn bounded(&self, text: Vec<u8>) -> Option<Vec<u8>> {
        let fits = self.spend(text.len()) && text.len() as u64 <= FILE_MAX;
        fits.then_some(text)
    }

    /// An account file, line by line.
    fn lines(&self, file: &str) -> Option<Vec<Vec<Vec<u8>>>> {
        let text = self.files.get(file)?;
        self.spend(4 * text.len()).then(|| lines(text))
    }

    pub fn edited(&self, script: &[u8], told: sed::Told, text: &[u8]) -> Option<Vec<u8>> {
        let given = self.left.get() / STEP;
        let mut left = given;
        let new = sed::edited(script, told, text, &mut left);
        self.spend((given - left) * STEP);
        new
    }

    /// One command. Gives back what is not known after it.
    pub fn command(&mut self, one: &Started, all: &All, index: usize) -> Vec<Unknown> {
        let words = match one.open.is_empty() {
            true => &one.words,
            false => &one.open,
        };
        let own = own_word(words, |word| self.is_one(word));
        let went = one.went.as_deref();
        let mut unknown = Vec::new();
        *self.hangs_on.borrow_mut() = None;
        if let Some(own) = own.filter(|_| !one.is_not_there) {
            // In another root there are other accounts.
            if words[..own].iter().any(|word| name(word) == b"chroot") {
                return unknown;
            }
            let (program, mut rest) = (name(&words[own]), words[own + 1..].to_vec());
            if OF_FILES.iter().any(|known| known.as_bytes() == program) {
                // What `sed` is told looks like a path, too.
                let any = went.is_some() && program != b"sed";
                for word in rest.iter_mut().filter(|word| !word.starts_with(b"/")) {
                    let path = start_names::path_of(word, went);
                    let is_one = |path: &Vec<u8>| any || start_names::named(path).is_some();
                    if let Some(path) = path.filter(is_one) {
                        *word = path;
                    }
                }
            }
            if words[..own].iter().any(|word| name(word) == b"xargs") {
                // `echo /etc/shadow | xargs sed -i x`
                let more = self.input(all, index, 0).unwrap_or_default();
                let more = more.split(u8::is_ascii_whitespace);
                rest.extend(more.filter(|word| !word.is_empty()).map(<[u8]>::to_vec));
            }
            self.by_name(one, program, &rest, (all, index), &mut unknown);
        }
        let mut text = match one.to.is_empty() {
            true => None,
            false => self.output(all, index, 0),
        };
        if one.words.iter().all(|word| word == b"exec") && !one.words.is_empty() {
            // `exec > x`: all that comes after it goes there.
            text = None;
        }
        for (into, goes) in one.into.iter().zip(&one.goes) {
            let whole = start_names::path_of(into, went);
            let into = whole.as_deref().unwrap_or(into);
            // What it has to say about how it went nobody knows.
            let text = text.clone().filter(|_| goes.is_out);
            self.goes_into_a_file(one, into, text, goes.at, &mut unknown);
        }
        unknown
    }

    fn goes_into_a_file(
        &mut self,
        one: &Started,
        path: &[u8],
        text: Option<Vec<u8>>,
        at: At,
        unknown: &mut Vec<Unknown>,
    ) {
        if let Some(file) = self.which(path) {
            self.written(file, text, at, unknown);
        } else if let Some(named) = start_names::named(path) {
            // `> /etc/$f`
            unknown.push(can_be(named));
        } else if path.starts_with(b"/") && path != b"/dev/null" {
            let there = || {
                self.others
                    .get(path)
                    .cloned()
                    .or_else(|| self.on_the_disk(path))
            };
            // One that is not there begins with this.
            let before = there().filter(|_| at != At::New);
            let new = before.unwrap_or(Some(Vec::new())).zip(text);
            let new = new.map(|(before, text)| at.put(&before, &text));
            let new = new.and_then(|text| self.bounded(text));
            self.others.insert(path.to_vec(), new);
            let own = hangs_on(one).cloned();
            let hangs_on = own.or_else(|| self.hangs_on.borrow().clone());
            match hangs_on {
                Some(only) => _ = self.of_a_branch.insert(path.to_vec(), only),
                None if at == At::New => _ = self.of_a_branch.remove(path),
                None => {}
            }
        }
    }

    fn is_one(&self, word: &[u8]) -> bool {
        let is = |known: &&str| known.as_bytes() == name(word);
        PROGRAMS.iter().flat_map(|one| one.names).any(is) || OF_OPENWRT.iter().any(is)
    }

    fn by_name(
        &mut self,
        one: &Started,
        program: &[u8],
        rest: &[Vec<u8>],
        (all, index): (&All, usize),
        unknown: &mut Vec<Unknown>,
    ) {
        let own = |known: &&Program| known.names.iter().any(|name| name.as_bytes() == program);
        if let Some(known) = PROGRAMS.iter().find(own) {
            let told = Told::read(known, rest);
            // Another root has other accounts.
            if ['R', 'P', 'Q'].iter().any(|letter| told.has(*letter)) {
                return;
            }
            match known.names[0] {
                "passwd" => self.passwd(one, &told, self.input(all, index, 0), unknown),
                "chpasswd" => self.chpasswd(&told, self.input(all, index, 0), unknown),
                "usermod" => self.usermod(&told, unknown),
                "useradd" => self.useradd(program, &told, unknown),
                "userdel" => self.userdel(&told, unknown),
                "groupadd" => self.groupadd(&told, unknown),
                _ => self.gpasswd(&told, unknown),
            }
            return;
        }
        let words: Vec<&[u8]> = rest.iter().map(Vec::as_slice).collect();
        let plain = || words.iter().copied().filter(|word| !word.starts_with(b"-"));
        match program {
            b"user_add" => self.user_add(&words, unknown),
            b"group_add_user" => {
                if let [group, user, ..] = words[..] {
                    self.joins(user, group, unknown);
                }
            }
            b"add_group_and_user" => unknown.push(self.told(SOMEBODY)),
            b"sed" => self.sed(&words, unknown),
            b"tee" => {
                let text = self.input(all, index, 0);
                let is_append = |word: &&[u8]| [&b"-a"[..], b"--append"].contains(word);
                let at = match words.iter().any(is_append) {
                    true => At::Behind,
                    false => At::New,
                };
                for path in plain() {
                    self.goes_into_a_file(one, path, text.clone(), at, unknown);
                }
            }
            b"cp" | b"mv" | b"install" | b"ln" | b"rsync" => self.copied(program, &words, unknown),
            b"rm" | b"unlink" => {
                for path in plain() {
                    match self.which(path) {
                        Some(file) => _ = self.files.remove(file),
                        None => unknown.extend(self.names(&[path.to_vec()], None)),
                    }
                }
            }
            b"newusers" => unknown.push(Unknown::of(EVERYTHING)),
            b"mount" => {
                if !mounts::is_followed(self.tree, one) {
                    unknown.extend(self.names(rest, one.went.as_deref()));
                    // With another fstab that is not here it can be any place.
                    let any = words
                        .iter()
                        .any(|word| [&b"-T"[..], b"--fstab"].contains(word));
                    unknown.extend(any.then(|| Unknown::of(EVERYTHING)));
                }
            }
            b"tar" | b"cpio" => {
                let over = self.unpacks(program, &words, one).is_some();
                unknown.extend(over.then(|| Unknown::of(EVERYTHING)));
            }
            program if OF_OPENWRT.iter().any(|own| own.as_bytes() == program) => {}
            program
                if !start_names::is_harmless(program, rest)
                    && !self.is_gone_through(one, program, rest) =>
            {
                // `xfs_growfs /` is about the file system there. Told nothing else that
                // has files in it, a program puts none there.
                let is_the_root = |word: &&Vec<u8>| start_names::plain(word) == b"/";
                let mut others = rest.iter().filter(|word| !is_the_root(word));
                let is_given = one.of_file.is_some()
                    || !one.reads.is_empty()
                    || all.from[index].is_some()
                    || others.any(|word| word.contains(&b'/') || word.contains(&MARK));
                // What a function does of a file that was not read is as little known
                // as the rest of that file. Only the name of one of these says more.
                let is_named = |word: &&Vec<u8>| FILES.iter().any(|file| file.as_bytes() == **word);
                let rest = rest
                    .iter()
                    .filter(|word| is_given || !is_the_root(word))
                    .filter(|word| !one.is_of_a_file_not_read || is_named(word));
                let rest: Vec<Vec<u8>> = rest.cloned().collect();
                unknown.extend(self.names(&rest, one.went.as_deref()));
            }
            _ => {}
        }
    }

    /// Whether this starts a script whose own commands are among these: what it
    /// does with its words these say.
    fn is_gone_through(&self, one: &Started, program: &[u8], rest: &[Vec<u8>]) -> bool {
        let is_one = |path: &Vec<u8>| self.scripts.is_some_and(|all| all.contains(path));
        let of_a_shell = || {
            let script = rest.iter().find(|word| !word.starts_with(b"-"))?;
            let path = start_names::path_of(script, one.went.as_deref())?;
            self.tree.resolve(&path).ok()
        };
        one.program.as_ref().is_some_and(is_one)
            || (start_names::is_a_shell(program) && of_a_shell().as_ref().is_some_and(is_one))
    }

    /// What can be another one after a command that names these files and is
    /// not known to leave them as they are.
    fn names(&self, words: &[Vec<u8>], went: Option<&[u8]>) -> Vec<Unknown> {
        let all = start_names::by_words(words, went).into_iter();
        all.map(can_be).collect()
    }

    /// Which of the account files a path is.
    fn which(&self, path: &[u8]) -> Option<&'static str> {
        if !is_known(path) || !path.starts_with(b"/") {
            return None;
        }
        let place = |path: &[u8]| self.tree.resolve(path).ok();
        let same = |file: &&&str| {
            let file = file.as_bytes();
            path == file
                || (name(path) == name(file)
                    && place(path).is_some_and(|it| Some(it) == place(file)))
        };
        FILES.iter().find(same).copied()
    }

    fn on_the_disk(&self, path: &[u8]) -> Option<Option<Vec<u8>>> {
        match self.tree.read(path, FILE_MAX) {
            Found::There(text) => Some(Some(text)),
            Found::Unread(_) => Some(None),
            // Somebody else has to make it first, or nothing comes of it.
            Found::Absent => {
                let later = ["/mnt", "/media", "/var/tmp"]
                    .iter()
                    .any(|at| within(path, at.as_bytes()));
                (later || made_later(path)).then_some(None)
            }
        }
    }

    /// What is in a file now: `None` where it is not there, and `None` in it
    /// where nobody knows.
    pub fn content(&self, path: &[u8]) -> Option<Option<Vec<u8>>> {
        if let Some(file) = self.which(path) {
            let text = self.files.get(file)?;
            return Some(self.bounded(text.to_vec()));
        }
        if path == b"/dev/null" {
            return Some(Some(Vec::new()));
        }
        if !is_known(path) || !path.starts_with(b"/") {
            return Some(None);
        }
        if let Some(only) = self.of_a_branch.get(path) {
            self.hangs_on(only);
        }
        let text = self.others.get(path).cloned();
        let text = text.or_else(|| self.on_the_disk(path))?;
        Some(text.and_then(|text| self.bounded(text)))
    }

    /// The same for a command, whose path can be one below where it stands.
    fn content_for(&self, one: &Started, path: &[u8]) -> Option<Option<Vec<u8>>> {
        let whole = start_names::path_of(path, one.went.as_deref());
        self.content(whole.as_deref().unwrap_or(path))
    }

    /// What is in each of the files a word of a command stands for: `/etc/x.d/*`
    /// is all that fit, on the disk and among those written by then.
    fn contents_for(&self, one: &Started, word: &[u8]) -> Vec<Option<Vec<u8>>> {
        let is_open = is_known(word) && has_pattern(word);
        let pattern = start_names::path_of(word, one.went.as_deref()).filter(|_| is_open);
        let mut files = pattern.map_or_else(Vec::new, |pattern| {
            let written = self.others.keys().filter(|path| fits(&pattern, path));
            let written: Vec<Vec<u8>> = written.cloned().collect();
            [self.files_like(&pattern), written].concat()
        });
        files.sort();
        files.dedup();
        match files.is_empty() {
            true => self.content_for(one, word).into_iter().collect(),
            false => files.iter().filter_map(|path| self.content(path)).collect(),
        }
    }

    /// What commands wrote to a file, and `None` in it when nobody knows.
    pub fn put_there(&self, path: &[u8]) -> Option<Option<Vec<u8>>> {
        self.others.get(path).cloned()
    }

    /// What the last command does is another thing when this is not so.
    fn hangs_on(&self, only: &Arc<str>) {
        let mut own = self.hangs_on.borrow_mut();
        own.get_or_insert_with(|| Arc::clone(only));
    }

    /// The files that fit, and the names in a directory: so many together.
    pub fn files_like(&self, pattern: &[u8]) -> Vec<Vec<u8>> {
        let mut names = self.names.get();
        let found = self.tree.glob_while(pattern, &mut names, &mut Vec::new());
        self.names.set(names);
        found
    }

    pub fn names_in(&self, directory: &[u8]) -> Vec<Vec<u8>> {
        let mut names = self.tree.list(directory);
        names.truncate(self.names.get());
        self.names.set(self.names.get() - names.len());
        names
    }

    /// The crontab of an account, and what `crontab` puts there: a file, or `-`
    /// for what it is given. Nothing when it only shows it.
    pub fn crontab(&self, words: &[&[u8]]) -> (Vec<u8>, Option<Vec<u8>>) {
        let (mut user, mut from, mut rest) = (&b"root"[..], None, words.iter().copied());
        while let Some(word) = rest.next() {
            match word {
                b"-u" => user = rest.next().unwrap_or(user),
                b"-l" | b"-r" | b"-e" => return (self.crontab_of(user), None),
                _ => from = Some(word.to_vec()),
            }
        }
        (self.crontab_of(user), Some(from.unwrap_or(b"-".to_vec())))
    }

    fn crontab_of(&self, user: &[u8]) -> Vec<u8> {
        let places = [
            "/var/spool/cron/crontabs",
            "/etc/crontabs",
            "/var/spool/cron",
        ];
        let there = |place: &&str| self.tree.directory(place.as_bytes()).is_some();
        let place = places.iter().copied().find(there).unwrap_or(places[0]);
        join(place.as_bytes(), &unmarked(user))
    }

    /// What a command is given to read: a text of its own, or what comes out of
    /// its pipe.
    pub fn input(&self, all: &All, index: usize, deep: usize) -> Option<Vec<u8>> {
        /// Pipes with more in them, one behind the other.
        const DEEP: usize = 100;
        let one = &all.started[index];
        // Behind a list it is that one which is given it.
        let own = !one.before.contains(&Joint::Into);
        if let Some(path) = one.of_file.as_ref().filter(|_| own) {
            return self.content_for(one, path)?;
        }
        if own && !one.reads.is_empty() {
            return self.bounded(one.reads.clone());
        }
        let mut text = Vec::new();
        let from = all.from[index].as_ref().filter(|_| deep < DEEP)?;
        for from in from.iter() {
            text.extend(self.output(all, *from, deep + 1)?);
            if !self.spend(COMMAND) || text.len() as u64 > FILE_MAX {
                return None;
            }
        }
        Some(text)
    }

    /// What a command puts out, as far as that can be told.
    pub fn output(&self, all: &All, index: usize, deep: usize) -> Option<Vec<u8>> {
        let one = &all.started[index];
        if let Some(only) = hangs_on(one) {
            self.hangs_on(only);
            if !self.all_branches {
                return Some(Vec::new());
            }
        }
        if one.is_not_there {
            return Some(Vec::new());
        }
        let words = match one.open.is_empty() {
            true => &one.words,
            false => &one.open,
        };
        let given = || self.input(all, index, deep);
        let Some((first, rest)) = words.split_first() else {
            // `> /etc/shadow`, or the list in front of it: `{ x; } > /etc/shadow`
            return match one.before.contains(&Joint::Into) {
                true => given(),
                false => Some(Vec::new()),
            };
        };
        match name(first) {
            b":" | b"true" | b"sleep" | b"cd" | b"[" | b"test" | b"set" => Some(Vec::new()),
            b"echo" => {
                let signs = |word: &&Vec<u8>| {
                    word.len() > 1
                        && word[0] == b'-'
                        && word[1..].iter().all(|b| b"neE".contains(b))
                };
                let options = rest.iter().take_while(signs).count();
                let ends = !rest[..options].iter().any(|word| word.contains(&b'n'));
                let mut text = escaped(&rest[options..].join(&b' '));
                text.extend(ends.then_some(b'\n'));
                Some(text)
            }
            // `(crontab -l; echo x) | crontab -`
            b"crontab" if rest.iter().any(|word| word == b"-l") => {
                let words: Vec<&[u8]> = rest.iter().map(Vec::as_slice).collect();
                let (path, _) = self.crontab(&words);
                self.content(&path).unwrap_or(Some(Vec::new()))
            }
            b"printf" => {
                let (form, values) = rest.split_first()?;
                self.filled_in(form, values)
            }
            b"cat" => {
                // `cat -v`; `-` alone is what it is given.
                let is_file = |word: &&Vec<u8>| word.len() == 1 || !word.starts_with(b"-");
                let files: Vec<&Vec<u8>> = rest.iter().filter(is_file).collect();
                if files.is_empty() {
                    return given();
                }
                // One that is not there adds nothing.
                let texts = files.iter().flat_map(|path| match &path[..] {
                    b"-" => vec![given()],
                    path => self.contents_for(one, path),
                });
                let texts = texts.collect::<Option<Vec<_>>>()?;
                self.bounded(texts.concat())
            }
            b"sed" => {
                let words: Vec<&[u8]> = rest.iter().map(Vec::as_slice).collect();
                let told = Edits::read(&words)?;
                let text = match &told.files[..] {
                    [] => given()?,
                    files => {
                        let texts = files.iter().flat_map(|path| self.contents_for(one, path));
                        texts.collect::<Option<Vec<_>>>()?.concat()
                    }
                };
                self.edited(&told.script, told.how, &text)
            }
            b"grep" | b"egrep" => {
                // The same as a line of `sed` that takes lines away.
                let (options, plain): (Vec<_>, Vec<_>) = rest
                    .iter()
                    .partition(|word| word.starts_with(b"-") && word.len() > 1);
                let letters: Vec<u8> = options.iter().flat_map(|word| word[1..].to_vec()).collect();
                if letters.iter().any(|letter| !b"vEis".contains(letter)) {
                    return None;
                }
                let has = |letter: u8| letters.contains(&letter);
                let (pattern, files) = plain.split_first()?;
                let ends = if has(b'v') { &b"d"[..] } else { b"!d" };
                let any_case = if has(b'i') { &b"I"[..] } else { b"" };
                let script = [b"\\\x01", &pattern[..], b"\x01", any_case, ends].concat();
                let text = match files {
                    [] => given()?,
                    // Of several it says which one has the line.
                    [file] => match &mut self.contents_for(one, file)[..] {
                        [text] => text.take()?,
                        _ => return None,
                    },
                    _ => return None,
                };
                let told = sed::Told {
                    extended: has(b'E') || first.starts_with(b"e"),
                    quiet: false,
                };
                self.edited(&script, told, &text)
            }
            _ => None,
        }
    }

    /// What `printf` makes of a form and its values, of which there may be more
    /// than it has places.
    fn filled_in(&self, form: &[u8], values: &[Vec<u8>]) -> Option<Vec<u8>> {
        let form = escaped(form);
        let (mut out, mut values) = (Vec::new(), values.iter());
        loop {
            let (mut rest, mut used, before) = (form.iter(), false, out.len());
            while let Some(byte) = rest.next() {
                if *byte != b'%' {
                    out.push(*byte);
                    continue;
                }
                // `%-10s`, `%04d`
                let sign = rest
                    .by_ref()
                    .find(|b| b.is_ascii_alphabetic() || **b == b'%');
                match sign {
                    Some(b'%') => out.push(b'%'),
                    Some(b'b') => {
                        used = true;
                        out.extend(values.next().into_iter().flat_map(|value| escaped(value)));
                    }
                    _ => {
                        used = true;
                        out.extend(values.next().into_iter().flatten());
                    }
                }
            }
            if !self.spend(COMMAND + form.len() + out.len() - before) || out.len() as u64 > FILE_MAX
            {
                return None;
            }
            if !used || values.len() == 0 {
                return Some(out);
            }
        }
    }

    /// A text gets into an account file.
    fn written(
        &mut self,
        file: &'static str,
        text: Option<Vec<u8>>,
        at: At,
        unknown: &mut Vec<Unknown>,
    ) {
        let Some(text) = text else {
            unknown.push(of_file(file));
            return;
        };
        let before = self.files.get(file).cloned().unwrap_or_default();
        match self.bounded(at.put(&before, &text)) {
            Some(new) => self.becomes(file, new, unknown),
            None => unknown.push(of_file(file)),
        }
    }

    /// It says this from now on.
    fn becomes(&mut self, file: &'static str, text: Vec<u8>, unknown: &mut Vec<Unknown>) {
        let before = self.files.get(file).cloned().unwrap_or_default();
        if !self.spend(2 * (before.len() + text.len())) {
            return;
        }
        let each = |text: &'_ [u8]| -> Vec<Vec<u8>> {
            let all = text.split(|b| *b == b'\n');
            all.filter(|line| !line.is_empty())
                .map(<[u8]>::to_vec)
                .collect()
        };
        let old: BTreeSet<Vec<u8>> = each(&before).into_iter().collect();
        let new = each(&text).into_iter().filter(|line| !old.contains(line));
        let new: Vec<Vec<Vec<u8>>> = new.map(|line| fields(&line)).collect();
        let mut marks = new
            .iter()
            .flatten()
            .flat_map(|field| marked(field))
            .peekable();
        // What was in these files before was looked at there.
        if marks.peek().is_some() && marks.all(|mark| self.is_from_here(mark)) {
            return;
        }
        for line in &new {
            let open = |at: usize| line.get(at).is_some_and(|field| !is_known(field));
            if file == GROUP {
                unknown.extend((open(0) || open(3)).then(|| Unknown::of(NOTHING)));
                continue;
            }
            // One word can be the whole line.
            let is_all = open(0) && line.len() < 2;
            if file == PASSWD && (open(0) || open(2)) {
                let is_root = open(2) || line.get(2).is_some_and(|number| number == b"0");
                unknown.push(Unknown::of(match () {
                    () if is_all => EVERYTHING,
                    () if is_root => ANY_NUMBER,
                    () => SOMEBODY,
                }));
            }
            if [PASSWD, SHADOW].contains(&file) && !(is_all && file == PASSWD) {
                let of = left_open(line.get(usize::from(!is_all)).map_or(b"", Vec::as_slice));
                let whose = (!open(0)).then(|| &line[0][..]);
                let new = (open(0) || open(1)) && !of.is_empty();
                unknown.extend(new.then(|| Unknown::of(of).for_(whose)));
            }
        }
        self.files.insert(file, Arc::new(text));
    }

    /// Whether what is not known was in one of the account files before, or is
    /// one of the passwords that OpenWrt takes from the description of a board,
    /// and no board has one.
    fn is_from_here(&self, mark: &[u8]) -> bool {
        let has = |text: &str| mark.windows(text.len()).any(|part| part == text.as_bytes());
        let of_a_board = ["root_password_hash", "root_password_plain"]
            .iter()
            .any(|text| has(text));
        FILES.iter().any(|file| has(file)) || (of_a_board && !self.of_a_board)
    }

    /// Change a field of an account's line. `None` when there is none.
    fn field(
        &mut self,
        file: &'static str,
        whose: &[u8],
        index: usize,
        change: impl Fn(&[u8]) -> Vec<u8>,
    ) -> Option<()> {
        let mut all = self.lines(file)?;
        let line = all.iter_mut().find(|line| line[0] == whose)?;
        if line.len() <= index {
            line.resize(index + 1, Vec::new());
        }
        line[index] = change(&line[index]);
        self.files.insert(file, Arc::new(together(all)));
        Some(())
    }

    /// Where a program keeps the password of an account: in the second file
    /// when that has a line for it.
    fn password(&mut self, whose: &[u8], change: impl Fn(&[u8]) -> Vec<u8>) {
        if self.line_of(PASSWD, whose).is_none() {
            return;
        }
        if self.field(SHADOW, whose, 1, &change).is_none() {
            let _ = self.field(PASSWD, whose, 1, change);
        }
    }

    fn line_of(&self, file: &str, whose: &[u8]) -> Option<Vec<Vec<u8>>> {
        self.lines(file)?.into_iter().find(|line| line[0] == whose)
    }

    fn passwd(
        &mut self,
        one: &Started,
        told: &Told,
        input: Option<Vec<u8>>,
        unknown: &mut Vec<Unknown>,
    ) {
        if ['S', 'e', 'i', 'n', 'w', 'x']
            .iter()
            .any(|letter| told.has(*letter))
            && !told.has('d')
        {
            return;
        }
        // Without a name it is about whoever runs it, and that is root.
        let whose = told.plain.first().copied().unwrap_or(b"root");
        let marks = input.iter().flat_map(|text| marked(text));
        let marks: Vec<&[u8]> = marks.collect();
        if !marks.is_empty() && marks.iter().all(|mark| self.is_from_here(mark)) {
            return;
        }
        if !is_known(whose) {
            unknown.extend(match () {
                () if told.has('d') || told.has('u') => Some(Unknown::of(NO_PASSWORD)),
                () if told.has('l') => None,
                () => Some(self.told(A_PASSWORD)),
            });
            return;
        }
        // The shadow tools do not unlock what then has no password.
        let program = one.program.as_deref().map(name).unwrap_or_default();
        let careful = !is_many_in_one(program);
        self.password(whose, |before| match () {
            () if told.has('d') => Vec::new(),
            () if told.has('l') => locked(before),
            () if told.has('u') => unlocked(before, careful),
            () => SET.to_vec(),
        });
    }

    /// `name:password` on each line, and with `-e` the hash itself.
    fn chpasswd(&mut self, told: &Told, input: Option<Vec<u8>>, unknown: &mut Vec<Unknown>) {
        let kind = told.value('c').unwrap_or_default().to_ascii_uppercase();
        let made: &[u8] = match &kind[..] {
            b"MD5" => b"$1$made$then",
            b"DES" => b"mademademadem",
            _ if told.has('m') => b"$1$made$then",
            _ => SET,
        };
        let any = match (told.has('e'), made == SET) {
            (true, _) => ANY_PASSWORD,
            (false, true) => A_PASSWORD,
            (false, false) => A_HASH,
        };
        let Some(input) = input else {
            unknown.push(self.told(any));
            return;
        };
        for line in lines(&input) {
            let password = line[1..].join(&b':');
            let whose = &line[0][..];
            if line.len() < 2 && !is_known(whose) {
                unknown.push(self.told(any));
                continue;
            }
            if told.has('e') {
                if !marked(&password).all(|mark| self.is_from_here(mark)) || !is_known(whose) {
                    unknown.extend(self.password_for(Some(whose), &password));
                } else if is_known(&password) {
                    self.password(whose, |_| password.clone());
                }
            } else if !is_known(whose) {
                unknown.push(self.told(any));
            } else if !password.is_empty() {
                // Whatever it is, it works.
                self.password(whose, |_| made.to_vec());
            }
        }
    }

    fn usermod(&mut self, told: &Told, unknown: &mut Vec<Unknown>) {
        let Some(whose) = told.plain.first().copied() else {
            return;
        };
        let is_root = |number: &[u8]| !is_known(number) || number == b"0";
        if !is_known(whose) {
            if let Some(number) = told.value('u') {
                unknown.push(match told.has('o') && is_root(number) {
                    true => Unknown::of(ANY_NUMBER),
                    false => self.told(SOMEBODY),
                });
            }
            unknown.extend(told.has('l').then(|| self.told(SOMEBODY)));
            unknown.extend(told.has('U').then(|| Unknown::of(NO_PASSWORD)));
            let password = told.value('p');
            unknown.extend(password.and_then(|it| self.password_for(None, it)));
            self.joins_all(whose, told, unknown);
            return;
        }
        if self.line_of(PASSWD, whose).is_none() {
            return;
        }
        if let Some(hash) = told.value('p') {
            match is_known(hash) {
                true => self.password(whose, |_| hash.to_vec()),
                false => unknown.extend(self.password_for(Some(whose), hash)),
            }
        }
        if told.has('L') {
            self.password(whose, locked);
        }
        if told.has('U') {
            self.password(whose, |before| unlocked(before, true));
        }
        if let Some(number) = told.value('u') {
            let taken = self.taken().contains(number);
            if !is_known(number) {
                unknown.push(match told.has('o') {
                    true => Unknown::of(ANY_NUMBER),
                    false => self.told(SOMEBODY),
                });
            } else if told.has('o') || !taken {
                let _ = self.field(PASSWD, whose, 2, |_| number.to_vec());
            }
        }
        self.joins_all(whose, told, unknown);
        if let Some(new) = told.value('l') {
            if !is_known(new) {
                unknown.push(self.told(SOMEBODY));
                return;
            }
            for file in [PASSWD, SHADOW] {
                let _ = self.field(file, whose, 0, |_| new.to_vec());
            }
        }
    }

    /// `-G staff,video`
    fn joins_all(&mut self, whose: &[u8], told: &Told, unknown: &mut Vec<Unknown>) {
        let groups = told.value('G').into_iter();
        for group in groups.flat_map(|all| all.split(|b| *b == b',')) {
            self.joins(whose, group, unknown);
        }
    }

    /// The numbers that somebody has.
    fn taken(&self) -> BTreeSet<Vec<u8>> {
        let all = self.lines(PASSWD).into_iter().flatten();
        all.filter_map(|line| line.into_iter().nth(2)).collect()
    }

    /// The one behind the last of those that people have.
    fn next_number(taken: &BTreeSet<Vec<u8>>) -> Option<u32> {
        let numbers = taken.iter();
        let numbers = numbers.filter_map(|its| std::str::from_utf8(its).ok()?.parse().ok());
        let last = numbers
            .filter(|number: &u32| (1000..60_000).contains(number))
            .max();
        Some(last.map_or(1000, |last| last + 1))
    }

    fn useradd(&mut self, program: &[u8], told: &Told, unknown: &mut Vec<Unknown>) {
        let whose = match told.plain[..] {
            [] => return,
            [whose] => whose,
            // `adduser user group`
            [whose, group, ..] => {
                self.joins(whose, group, unknown);
                return;
            }
        };
        let number = told.value('u');
        let is_root = |number: &[u8]| !is_known(number) || number == b"0";
        if !is_known(whose) || number.is_some_and(|number| !is_known(number)) {
            unknown.push(match told.has('o') && number.is_some_and(is_root) {
                true => Unknown::of(ANY_NUMBER),
                false => self.told(SOMEBODY),
            });
            match told.value('p') {
                Some(password) => unknown.extend(self.password_for(None, password)),
                // It asks for one, unless it is told not to.
                None if program == b"adduser" && !told.is_quiet() => {
                    unknown.push(self.told(A_PASSWORD));
                }
                None => {}
            }
            self.joins_all(whose, told, unknown);
            return;
        }
        let all = self.taken();
        let taken = |number: &[u8]| all.contains(number);
        if self.line_of(PASSWD, whose).is_some() {
            return;
        }
        let number = match number.filter(|number| is_known(number)) {
            Some(number) if taken(number) && !told.has('o') => return,
            Some(number) => number.to_vec(),
            // The one that is free, as each of the programs takes it.
            None => {
                let system = told.has('r') || told.has('S');
                let free = |number: &u32| !taken(number.to_string().as_bytes());
                let number = match system {
                    true if program == b"useradd" => (100..1000).rev().find(free),
                    true => (100..1000).find(free),
                    false if program == b"useradd" => Self::next_number(&all),
                    false => (1000..60_000).find(free),
                };
                number.unwrap_or(60_000).to_string().into_bytes()
            }
        };
        let hash = told.value('p').unwrap_or(b"!").to_vec();
        if !is_known(&hash) {
            unknown.extend(self.password_for(Some(whose), &hash));
        }
        self.add(whose, &number, hash);
        self.ways.insert(whose.to_vec(), self.way(program, told));
        // The first group of `useradd`; to BusyBox's `adduser` the letter means
        // something else.
        if let Some(first) = told.value('g').filter(|_| program == b"useradd") {
            let named = self.group_of_number(first);
            self.joins(whose, named.as_deref().unwrap_or(first), unknown);
        }
        self.joins_all(whose, told, unknown);
    }

    fn way(&self, program: &[u8], told: &Told) -> Way {
        let for_a_service = ['r', 'S'].iter().any(|letter| told.has(*letter));
        let shell = told.value('s').map(name);
        let has_none = shell.is_some_and(|shell| matches!(shell, b"nologin" | b"false"));
        let is_left_out = ['M', 'H'].iter().any(|letter| told.has(*letter));
        let has_home = match program {
            b"useradd" => told.has('m') || (!for_a_service && makes_homes(self.tree)),
            _ => !for_a_service,
        };
        let is_open = || match program {
            b"useradd" => homes_are_open(self.tree),
            _ => adduser_opens_homes(self.tree),
        };
        Way {
            for_a_service: for_a_service || has_none,
            open_home: has_home && !is_left_out && is_open(),
        }
    }

    /// What a group is called that is told by its number.
    fn group_of_number(&self, number: &[u8]) -> Option<Vec<u8>> {
        let mut all = self.lines(GROUP).into_iter().flatten();
        all.find(|line| line.get(2).is_some_and(|its| its == number))
            .and_then(|line| line.into_iter().next())
    }

    /// `user_add name number group description home shell`
    fn user_add(&mut self, words: &[&[u8]], unknown: &mut Vec<Unknown>) {
        let Some(whose) = words.first() else {
            return;
        };
        let number = words.get(1).copied().unwrap_or(b"32768");
        if !is_known(whose) || !is_known(number) {
            // It looks at no number.
            unknown.push(match is_known(number) && number != b"0" {
                true => self.told(SOMEBODY),
                false => Unknown::of(ANY_NUMBER),
            });
            return;
        }
        // Nothing fits this one.
        self.add(whose, number, b"x".to_vec());
    }

    fn add(&mut self, whose: &[u8], number: &[u8], hash: Vec<u8>) {
        let kept = self.files.contains_key(SHADOW);
        let own = match kept {
            true => b"x".to_vec(),
            false => hash.clone(),
        };
        let line = [whose, &own, number, number, b"", b"/", b"/bin/sh"].join(&b':');
        self.put_line(PASSWD, line);
        if kept {
            self.put_line(
                SHADOW,
                [whose, &hash, b"", b"", b"", b"", b"", b"", b""].join(&b':'),
            );
        }
    }

    fn put_line(&mut self, file: &'static str, line: Vec<u8>) {
        let text = Arc::make_mut(self.files.entry(file).or_default());
        if !text.is_empty() && !text.ends_with(b"\n") {
            text.push(b'\n');
        }
        text.extend(line);
        text.push(b'\n');
    }

    /// With the number that it is told, or with one that is free.
    fn new_group(&mut self, group: &[u8], told: &Told) {
        let all = self.lines(GROUP).unwrap_or_default();
        if all.iter().any(|line| line[0] == group) {
            return;
        }
        let taken: BTreeSet<&[u8]> = all
            .iter()
            .filter_map(|line| Some(&line.get(2)?[..]))
            .collect();
        let is_free = |number: &u32| !taken.contains(number.to_string().as_bytes());
        let free = match ['r', 'S'].iter().any(|letter| told.has(*letter)) {
            true => (100..1000).rev().find(is_free),
            false => (1000..60_000).find(is_free),
        };
        let number = match told.value('g').filter(|number| is_known(number)) {
            Some(number) => number.to_vec(),
            None => free.unwrap_or(60_000).to_string().into_bytes(),
        };
        self.put_line(GROUP, [group, b"x", &number, b""].join(&b':'));
    }

    fn userdel(&mut self, told: &Told, unknown: &mut Vec<Unknown>) {
        match told.plain[..] {
            // Whoever goes away is no trouble; who is root is not let go by all
            // of them.
            [whose]
                if self
                    .line_of(PASSWD, whose)
                    .is_some_and(|it| it.get(2).is_some_and(|number| number == b"0")) => {}
            [whose] if is_known(whose) => {
                for file in [PASSWD, SHADOW] {
                    if let Some(mut all) = self.lines(file) {
                        all.retain(|line| line[0] != whose);
                        self.files.insert(file, Arc::new(together(all)));
                    }
                }
            }
            [_] => unknown.push(self.told(SOMEBODY)),
            _ => {}
        }
    }

    fn groupadd(&mut self, told: &Told, unknown: &mut Vec<Unknown>) {
        match told.plain[..] {
            // `addgroup user group`
            [user, group] => self.joins(user, group, unknown),
            [group] if is_known(group) => {
                self.new_group(group, told);
                let users = told.value('U').unwrap_or_default().split(|b| *b == b',');
                for user in users.filter(|user| !user.is_empty()) {
                    self.joins(user, group, unknown);
                }
            }
            _ => {}
        }
    }

    fn gpasswd(&mut self, told: &Told, unknown: &mut Vec<Unknown>) {
        let Some(group) = told.plain.first().copied() else {
            return;
        };
        let members = told.value('a').into_iter().chain(told.value('M'));
        for user in members.flat_map(|all| all.split(|b| *b == b',')) {
            self.joins(user, group, unknown);
        }
    }

    fn joins(&mut self, user: &[u8], group: &[u8], unknown: &mut Vec<Unknown>) {
        if !is_known(user) || !is_known(group) {
            unknown.push(self.told(NOTHING));
            // Whoever he is, he is one of them.
            let line = self.line_of(GROUP, group);
            let number = line.and_then(|line| String::from_utf8(line.get(2)?.clone()).ok());
            let number = number.and_then(|number| number.parse().ok());
            let somebody = number.map(|number| (number, shown(&unmarked(user))));
            self.somebody.extend(somebody);
            return;
        }
        if self.line_of(PASSWD, user).is_none() {
            return;
        }
        let _ = self.field(GROUP, group, 3, |before| {
            let mut all: Vec<&[u8]> = before.split(|b| *b == b',').collect();
            all.retain(|one| !one.is_empty() && *one != user);
            all.push(user);
            all.join(&b',')
        });
    }

    fn sed(&mut self, words: &[&[u8]], unknown: &mut Vec<Unknown>) {
        let Some(told) = Edits::read(words) else {
            // With another option: of which files it is stands there.
            let in_place = words.iter().any(|word| Edits::is_in_place(word));
            for path in words.iter().filter(|_| in_place) {
                unknown.extend(self.names(&[path.to_vec()], None));
            }
            return;
        };
        if told.in_place {
            for path in told.files.iter().filter(|path| self.which(path).is_none()) {
                unknown.extend(self.names(&[path.to_vec()], None));
            }
        }
        let named: Vec<_> = told
            .files
            .iter()
            .filter_map(|path| self.which(path))
            .collect();
        for file in named {
            let Some(before) = self.files.get(file).filter(|_| told.in_place) else {
                continue;
            };
            match self.edited(&told.script, told.how, before) {
                Some(text) => self.becomes(file, text, unknown),
                None => unknown.push(of_file(file)),
            }
        }
    }

    /// `cp`, `mv`, `install`, `ln` and `rsync`: whether one of the files comes
    /// to be another one by it.
    fn copied(&mut self, program: &[u8], words: &[&[u8]], unknown: &mut Vec<Unknown>) {
        let (mut plain, mut into, mut rest) = (Vec::new(), None, words.iter().copied());
        while let Some(word) = rest.next() {
            match word {
                b"-t" => into = rest.next(),
                b"-m" | b"-o" | b"-g" | b"-S" if program == b"install" => _ = rest.next(),
                _ if word.starts_with(b"--target-directory=") => into = Some(&word[19..]),
                _ if word.starts_with(b"-") => {}
                _ => plain.push(word),
            }
        }
        let into = into.or_else(|| plain.pop());
        let Some(into) = into.filter(|into| !into.is_empty()) else {
            return;
        };
        let itself = self.which(into);
        let is_above = |file: &&str| below(into, file).is_some();
        if program == b"mv" {
            // What was there is gone.
            for source in &plain {
                match self.which(source) {
                    Some(file) if itself != Some(file) => _ = self.files.remove(file),
                    Some(_) => {}
                    None => unknown.extend(self.names(&[source.to_vec()], None)),
                }
            }
        }
        if itself.is_none() && !FILES.iter().any(is_above) {
            unknown.extend(self.names(&[into.to_vec()], None));
            return;
        }
        // Something of which only the running system knows the name: any of them.
        if itself.is_none() && plain.iter().any(|source| !is_known(name(source))) {
            unknown.push(Unknown::of(EVERYTHING));
        }
        let mut sources: Vec<Vec<u8>> = Vec::new();
        for source in plain {
            if !is_known(source) || !has_pattern(source) {
                sources.push(source.to_vec());
                continue;
            }
            let (mut names, mut unseen) = (self.names.get(), Vec::new());
            sources.extend(self.tree.glob_while(source, &mut names, &mut unseen));
            self.names.set(names);
            unknown.extend((!unseen.is_empty()).then(|| Unknown::of(EVERYTHING)));
        }
        for file in FILES.iter().copied() {
            let mut from = None;
            for source in &sources {
                let own = match itself {
                    Some(own) => (own == file).then(|| match program {
                        // A link is read from where it lies.
                        b"ln" if !source.starts_with(b"/") && is_known(source) => {
                            [split(file.as_bytes()).0, b"/", source].concat()
                        }
                        _ => source.clone(),
                    }),
                    None => in_a_directory(source, into, file),
                };
                from = own.or(from);
            }
            let Some(from) = from.filter(|from| self.which(from) != Some(file)) else {
                continue;
            };
            match self.content(&from) {
                Some(Some(text)) => self.becomes(file, text, unknown),
                Some(None) => unknown.push(of_file(file)),
                None => {}
            }
        }
    }

    /// Where something is unpacked over the system: what is in an archive that
    /// lies there is not looked at.
    pub fn unpacks(&self, program: &[u8], words: &[&[u8]], one: &Started) -> Option<Vec<u8>> {
        let into = match fills(program, words) {
            Fills::None => return None,
            Fills::Here => one.went.as_deref().unwrap_or(b"/"),
            Fills::Told(into) => into,
        };
        let archive = words.iter().find(|word| {
            word.starts_with(b"/") && !word.ends_with(b"/") && self.tree.directory(word).is_none()
        });
        let there = archive.map(|path| self.tree.stat(path).is_some());
        let over = [&b"/"[..], b"/etc", b"/etc/", b"/."].contains(&into);
        (over && there != Some(false)).then(|| into.to_vec())
    }
}

/// The path of a file from a directory it is in.
fn below<'f>(directory: &[u8], file: &'f str) -> Option<&'f [u8]> {
    let directory = directory.strip_suffix(b"/.").unwrap_or(directory);
    let directory = directory.strip_suffix(b"/").unwrap_or(directory);
    file.as_bytes().strip_prefix(directory)?.strip_prefix(b"/")
}

/// Where a file comes from when a directory above it is written to:
/// `cp -a /usr/share/etc/. /etc`, `cp -a /x/etc /`, `cp /x/passwd /etc`.
fn in_a_directory(source: &[u8], into: &[u8], file: &str) -> Option<Vec<u8>> {
    let rest = below(into, file)?;
    let whole = [&b"/."[..], b"/"]
        .iter()
        .find_map(|end| source.strip_suffix(*end));
    if let Some(source) = whole {
        return Some([source, b"/", rest].concat());
    }
    let (first, more) = match rest.iter().position(|b| *b == b'/') {
        Some(at) => rest.split_at(at),
        None => (rest, &b""[..]),
    };
    (name(source) == first).then(|| [source, more].concat())
}

/// The questions that this in the place of a password leaves open when nobody
/// knows whose it is.
fn left_open(password: &[u8]) -> &'static [Asks] {
    match Kept::read(password) {
        _ if !is_known(password) => ANY_PASSWORD,
        Kept::Empty => NO_PASSWORD,
        Kept::Locked(None) => NOTHING,
        _ => A_HASH,
    }
}

/// The same for what a command names.
fn can_be(named: Named) -> Unknown {
    let of = match named {
        Named::File("shadow") => ANY_PASSWORD,
        Named::File("passwd") | Named::All => EVERYTHING,
        Named::File(_) => NOTHING,
    };
    Unknown {
        of_ranges: matches!(named, Named::File("subuid" | "subgid")),
        ..Unknown::of(of)
    }
}

/// What is not known when nobody knows what is in a file.
fn of_file(file: &str) -> Unknown {
    match file {
        SHADOW => Unknown::of(ANY_PASSWORD),
        PASSWD => Unknown::of(EVERYTHING),
        _ => Unknown::of(NOTHING),
    }
}

fn locked(before: &[u8]) -> Vec<u8> {
    match before.first() {
        Some(b'!') => before.to_vec(),
        _ => [b"!", before].concat(),
    }
}

fn unlocked(before: &[u8], careful: bool) -> Vec<u8> {
    match before.strip_prefix(b"!") {
        Some(rest) if !(careful && rest.is_empty()) => rest.to_vec(),
        _ => before.to_vec(),
    }
}

/// `\n` and `\t` in what `echo` and `printf` are told. Not every `echo` takes
/// them for a sign; the one that does makes more lines.
fn escaped(text: &[u8]) -> Vec<u8> {
    let (mut out, mut at) = (Vec::with_capacity(text.len()), 0);
    while let Some(byte) = text.get(at) {
        at += 1;
        match (byte, text.get(at)) {
            (b'\\', Some(sign @ (b'n' | b't' | b'\\'))) => {
                at += 1;
                out.push(match sign {
                    b'n' => b'\n',
                    b't' => b'\t',
                    other => *other,
                });
            }
            _ => out.push(*byte),
        }
    }
    out
}

/// What `sed` is told.
pub(super) struct Edits<'a> {
    pub script: Vec<u8>,
    files: Vec<&'a [u8]>,
    in_place: bool,
    pub how: sed::Told,
}

impl<'a> Edits<'a> {
    /// `-i.old`, `-Ei`. What stands behind `e` is a script.
    pub fn is_in_place(word: &[u8]) -> bool {
        let letters = word.strip_prefix(b"-").unwrap_or_default();
        let mut letters = letters.iter().skip_while(|b| b"nErsu".contains(b));
        letters.next() == Some(&b'i') || word.starts_with(b"--in-place")
    }

    /// `None` with an option that is not known here.
    pub fn read(words: &[&'a [u8]]) -> Option<Edits<'a>> {
        let (mut scripts, mut files, mut words) = (Vec::new(), Vec::new(), words.iter().copied());
        let (mut in_place, mut how) = (false, sed::Told::default());
        while let Some(word) = words.next() {
            match word {
                b"--expression" => scripts.push(words.next()?.to_vec()),
                b"--regexp-extended" => how.extended = true,
                b"--quiet" | b"--silent" => how.quiet = true,
                b"--separate" | b"--unbuffered" | b"--posix" | b"--" => {}
                _ if word.starts_with(b"--in-place") => in_place = true,
                _ if word.starts_with(b"--expression=") => scripts.push(word[13..].to_vec()),
                _ if word.starts_with(b"--") => return None,
                // `-nEe 's/a/b/p'`
                [b'-', letters @ ..] if !letters.is_empty() => {
                    for (at, letter) in letters.iter().enumerate() {
                        match letter {
                            b'n' => how.quiet = true,
                            b'E' | b'r' => how.extended = true,
                            b's' | b'u' => {}
                            b'i' => {
                                in_place = true;
                                break;
                            }
                            b'e' => {
                                scripts.push(match &letters[at + 1..] {
                                    [] => words.next()?.to_vec(),
                                    script => script.to_vec(),
                                });
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                _ => files.push(word),
            }
        }
        if scripts.is_empty() {
            (!files.is_empty()).then(|| scripts.push(files.remove(0).to_vec()))?;
        }
        Some(Edits {
            script: scripts.join(&b'\n'),
            files,
            in_place,
            how,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    /// What following the commands of this script costs, and what is said.
    fn followed(script: &str, most: usize) -> (usize, Vec<String>) {
        let little = Little::new();
        little
            .file("/etc/passwd", 0o644, "root:x:0:0::/root:/bin/sh\n")
            .file("/etc/shadow", 0o600, "root:!:::::::\n")
            .file("/sbin/init", 0o755, format!("#!/bin/sh\n{script}\n"))
            .tools();
        let startup = Startup::read(&little.tree);
        let mut accounts = Accounts::with(&little.tree, &Default::default());
        follow_for(most, &little.tree, &startup, &mut accounts);
        let said = accounts.no_answer.iter().map(|(_, says)| says);
        let said = accounts.elsewhere.iter().chain(said);
        (accounts.after.len(), said.cloned().collect())
    }

    #[test]
    fn a_script_that_is_made_to_be_followed_for_ever_is_given_up() {
        // Each `cat` once, and not for every one behind it again.
        let pipe = |count| format!("echo root: | {}chpasswd -e", "cat | ".repeat(count));
        assert_eq!(followed(&pipe(60), WORK_MAX), (1, Vec::new()));
        let (after, said) = followed(&pipe(200), WORK_MAX);
        assert!(after == 0 && said.len() == 1, "{said:?}");
        // A file that is twice as long each time.
        let line = |at: usize| format!("cat /tmp/{at} /tmp/{at} > /tmp/{}\n", at + 1);
        let lines: String = (0..40).map(line).collect();
        let grows = format!("echo x::0:0 > /tmp/0\n{lines}cat /tmp/40 > /etc/passwd");
        let (after, said) = followed(&grows, WORK_MAX);
        assert!(after == 0 && said.len() == 1, "{said:?}");
        // What is left over when all may cost no more.
        let twice = |at: usize| format!("passwd -d root > /tmp/{at}\npasswd -l root > /tmp/{at}\n");
        let many: String = (0..20).map(twice).collect();
        assert_eq!(followed(&many, WORK_MAX).1, Vec::<String>::new());
        let (_, said) = followed(&many, 3000);
        assert!(said[0].contains("than were followed"), "{said:?}");
        let sed = format!("sed -i 's/{}y/z/' /etc/passwd", "[^x]*".repeat(9));
        assert!(followed(&sed, 1_000_000).1[0].contains("than were followed"));
    }
}
