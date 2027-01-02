//! What is mounted at boot: `/etc/fstab`, systemd's mount units, and `mount`
//! commands in the start scripts of small systems.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::extensions::laid_over;
use super::kernel_line::KernelLines;
use super::startup::shell::MARK;
use super::startup::systemd::{Unit, Units};
use super::startup::{is_wrapped, waits_for_a_word, Init, Started, Startup, Way};
use super::uci;
use crate::report::Partition;
use crate::text::shown;
use crate::tree::{join, made_later, name, split, tell, within, Found, Tree};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Mount {
    pub source: Vec<u8>,
    /// Where; `none` for swap space.
    pub at: Vec<u8>,
    pub kind: Vec<u8>,
    pub options: Vec<Vec<u8>>,
    /// The file that says so.
    pub by: Vec<u8>,
    /// Why it may not come to it: `only where …`, by a branch of the script.
    pub only: Option<Arc<str>>,
    pub stays: Stays,
}

/// Whether what was mounted is still there once the system has started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Stays {
    #[default]
    Yes,
    /// A command that comes later takes it away, but not each time.
    Perhaps,
    /// It does so each time: the place is what it was before.
    No,
}

/// The rights and the owner of all files of one file system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ForAll {
    pub file: u32,
    pub directory: u32,
    pub uid: u32,
    pub gid: u32,
}

impl Mount {
    pub fn has(&self, option: &str) -> bool {
        self.options.iter().any(|one| one == option.as_bytes())
    }

    /// Whether the kernel refuses something there: `suid`, `dev` or `exec`. The
    /// last word counts, some stand for several, and `defaults` for none: `mount`
    /// passes over it. FAT keeps neither marks nor device files, whatever it is
    /// told. `None` where only the running system knows what the words are:
    /// `-o $options`.
    fn says_no(&self, what: &str) -> Option<bool> {
        if self.is_fat() && what != "exec" {
            return Some(true);
        }
        let mut forbidden = Some(false);
        for option in &self.options {
            forbidden = match &option[..] {
                b"user" | b"users" => Some(true),
                b"owner" | b"group" if what != "exec" => Some(true),
                other if other == what.as_bytes() => Some(false),
                other if other.strip_prefix(b"no") == Some(what.as_bytes()) => Some(true),
                other if is_open(other) => None,
                _ => forbidden,
            };
        }
        forbidden
    }

    /// The same, where that is known.
    pub fn forbids(&self, what: &str) -> bool {
        self.says_no(what) == Some(true)
    }

    /// Whether it is mounted at each start.
    fn is_for_sure(&self) -> bool {
        self.hangs_on().is_none() && !self.has("noauto")
    }

    /// What has to be so for it to be there once the system has started: `only
    /// where …`.
    pub fn hangs_on(&self) -> Option<&str> {
        let may_go = self.stays != Stays::Yes;
        let only = self.only.as_deref();
        only.or_else(|| may_go.then_some("only where it is not taken away again"))
    }

    /// The first of its options that only the running system knows.
    pub fn unknown(&self) -> Option<&[u8]> {
        self.options
            .iter()
            .map(Vec::as_slice)
            .find(|one| is_open(one))
    }

    pub fn is_swap(&self) -> bool {
        self.kind == b"swap"
    }

    /// The firmware reads no other kind where it looks for what to start.
    fn is_fat(&self) -> bool {
        let of_the_firmware = [&b"/boot/efi"[..], b"/efi"].contains(&&self.at[..]);
        let keeps_none = std::str::from_utf8(&self.kind).is_ok_and(keeps_no_rights);
        keeps_none || of_the_firmware && self.kind == b"auto"
    }

    /// Whether everybody can write there, as far as the options say it: only
    /// what lies in memory gets its rights by them.
    fn is_for_everybody(&self) -> bool {
        let usual = match &self.kind[..] {
            b"tmpfs" => 0o1777,
            b"ramfs" => 0o755,
            _ => return true,
        };
        let mut said = self.options.iter().rev();
        let mode = said.find_map(|option| {
            let mode = std::str::from_utf8(option.strip_prefix(b"mode=")?).ok()?;
            u32::from_str_radix(mode, 8).ok()
        });
        mode.unwrap_or(usual) & 0o002 != 0
    }

    /// Whose the files are and who may do what with them, where the file system
    /// keeps neither: how it is mounted says it for all of them.
    pub fn for_all_files(&self) -> Option<ForAll> {
        let number = |name: &str, radix: u32| {
            let mut said = self.options.iter().rev();
            said.find_map(|option| {
                let value = option.strip_prefix(name.as_bytes())?.strip_prefix(b"=")?;
                u32::from_str_radix(std::str::from_utf8(value).ok()?, radix).ok()
            })
        };
        // What whoever mounts it at the start has by itself.
        let both = number("umask", 8).unwrap_or(0o022);
        self.is_fat().then(|| ForAll {
            file: 0o777 & !number("fmask", 8).unwrap_or(both),
            directory: 0o777 & !number("dmask", 8).unwrap_or(both),
            uid: number("uid", 10).unwrap_or(0),
            gid: number("gid", 10).unwrap_or(0),
        })
    }

    /// Not mounted at boot, or not missed when it is not there.
    pub fn can_be_absent(&self) -> bool {
        self.has("noauto") || self.has("nofail") || self.has("x-systemd.automount")
    }

    /// Whether a service runs before that can make what is to be mounted. Those
    /// that look a file system over or wait for a device make none.
    pub fn may_be_made_first(&self) -> bool {
        self.options.iter().any(|option| {
            let unit = option.strip_prefix(RUNS_BEFORE).unwrap_or_default();
            let makes_none = [&b"systemd-fsck"[..], b"systemd-udev"];
            unit.ends_with(b".service") && !makes_none.iter().any(|own| unit.starts_with(own))
        })
    }
}

/// How an fstab names a unit that has to run before.
const RUNS_BEFORE: &[u8] = b"x-systemd.requires=";

/// Whether a kind of file system has neither rights nor owners for its files.
fn keeps_no_rights(kind: &str) -> bool {
    ["vfat", "msdos", "exfat"].contains(&kind)
}

#[derive(Debug, Default)]
pub(crate) struct Mounts {
    pub mounts: Vec<Mount>,
    /// Whether there is an fstab, and why it could not be read.
    pub fstab: Option<Result<(), String>>,
    /// What of all this is not in `mounts`, and why.
    pub unseen: Vec<String>,
    /// One of these with other options, which a script may give it: its place
    /// among them, and what it is then.
    again: Vec<(usize, Mount)>,
    /// The last one at each place, without those that are only there for a while.
    /// One that may not come to it is not the last where another one certainly
    /// does.
    places: BTreeMap<Vec<u8>, usize>,
    /// Where each of them really is, as far as they were looked up.
    real: Vec<Vec<u8>>,
}

pub(crate) fn split_options(text: &[u8]) -> Vec<Vec<u8>> {
    text.split(|b| *b == b',')
        .map(<[u8]>::trim_ascii)
        .filter(|one| !one.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

/// fstab writes a space as `\040`.
fn unescaped(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut at = 0;
    while at < field.len() {
        let digits = field.get(at + 1..at + 4).filter(|_| field[at] == b'\\');
        let value = digits
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        match value {
            Some(byte) => {
                out.push(byte);
                at += 4;
            }
            None => {
                out.push(field[at]);
                at += 1;
            }
        }
    }
    out
}

/// A place in one way of writing it: `mount` and systemd take `//tmp/` for
/// `/tmp`. What is no path, such as `none`, stays as it is.
fn simple(place: &[u8]) -> Vec<u8> {
    if !place.starts_with(b"/") {
        return place.to_vec();
    }
    let parts = place.split(|b| *b == b'/');
    let parts = parts.filter(|part| !part.is_empty() && *part != b".");
    let parts: Vec<u8> = parts.flat_map(|part| [b"/", part].concat()).collect();
    match parts.is_empty() {
        true => b"/".to_vec(),
        false => parts,
    }
}

/// Where something that is mounted at a path comes to lie: at a link, where that
/// leads, also when the directory is still to be made.
pub(crate) fn real_place(tree: &Tree, at: &[u8]) -> Vec<u8> {
    if let Some(real) = tree.directory(at) {
        return real;
    }
    let to = match tree.link(at) {
        Some(to) if to.starts_with(b"/") => to,
        Some(to) => join(split(at).0, &to),
        None => at.to_vec(),
    };
    tree.place_to_be(&to).unwrap_or(to)
}

/// OpenWrt's list of mounts, for its program `block`.
const OPENWRTS: &[u8] = b"/etc/config/fstab";

/// What stands in it and is not switched off. The program leaves out a section
/// that names no disk; one without a place goes below `/mnt`, by the name of
/// its disk.
fn of_openwrt(text: &[u8]) -> Vec<Mount> {
    let one = |section: uci::Section| {
        let is_swap = section.kind == b"swap";
        if section.is_off("enabled") || !(is_swap || section.kind == b"mount") {
            return None;
        }
        let named = |option: &str, tag: &[u8]| Some([tag, section.says(option)?].concat());
        let source = named("uuid", b"UUID=").or_else(|| named("label", b"LABEL="));
        let source = source.or_else(|| named("device", b""))?;
        let at = match section.says("target") {
            _ if is_swap => b"none".to_vec(),
            Some(target) => simple(target),
            None => [b"/mnt/", name(&source)].concat(),
        };
        let kind = if is_swap {
            Some(&b"swap"[..])
        } else {
            section.says("fstype")
        };
        Some(Mount {
            source,
            at,
            kind: kind.unwrap_or(b"auto").to_vec(),
            options: split_options(section.says("options").unwrap_or_default()),
            by: OPENWRTS.to_vec(),
            ..Mount::default()
        })
    };
    uci::sections(text).into_iter().filter_map(one).collect()
}

fn fstab(bytes: &[u8]) -> Vec<Mount> {
    let mut found = Vec::new();
    for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
        if line.first().is_none_or(|b| *b == b'#') {
            continue;
        }
        let fields: Vec<Vec<u8>> = line
            .split(|b| b.is_ascii_whitespace())
            .filter(|field| !field.is_empty())
            .map(unescaped)
            .collect();
        let [source, at, kind, rest @ ..] = &fields[..] else {
            continue;
        };
        // Quotes are allowed around the name behind the sign.
        let source = source.iter().copied().filter(|b| *b != b'"').collect();
        found.push(Mount {
            source,
            at: simple(at),
            kind: kind.clone(),
            options: rest.first().map(|o| split_options(o)).unwrap_or_default(),
            by: FSTAB.to_vec(),
            ..Mount::default()
        });
    }
    found
}

/// `/usr` when the kernel's line has it, which is there before the first
/// program: `systemd-fstab-generator(8)`, and dracut knows the same words. With
/// only the hash of what is in it, `systemd-veritysetup-generator(8)`, its
/// partition has the beginning of that for a name.
///
/// Systems whose `/usr` is one of two partitions that take turns say the same
/// with `usr=`, and with `verity.usr=` which partition is behind the one that
/// is kept by a hash.
fn usr_of_the_line(line: &KernelLines) -> Option<Mount> {
    let either = |one: &str, other: &str| line.last(one).or_else(|| line.last(other));
    let last = |one, other| either(one, other).map(|word| word.text.into_bytes());
    let told = either("mount.usr", "usr");
    let told = told.filter(|word| word.text != "/dev/mapper/usr");
    let told = told.or_else(|| line.last("verity.usr"));
    let word = told.or_else(|| line.kept_by_its_hash("usrhash", "systemd.verity_usr_data"))?;
    // Others stand for a disk that is looked for once the system runs.
    let is_a_disk = word.text.contains(['/', '=']);
    is_a_disk.then(|| Mount {
        source: word.text.into_bytes(),
        at: b"/usr".to_vec(),
        kind: last("mount.usrfstype", "usrfstype").unwrap_or_else(|| b"auto".to_vec()),
        options: split_options(&last("mount.usrflags", "usrflags").unwrap_or_default()),
        by: word.by.into_bytes(),
        ..Mount::default()
    })
}

/// `systemd.volatile=state`: what the system keeps begins anew with every
/// start. The other values are about the root itself.
fn state_in_memory(line: &KernelLines) -> Option<Mount> {
    let word = line.last("systemd.volatile")?;
    (word.text == "state").then(|| Mount {
        source: b"tmpfs".to_vec(),
        at: b"/var".to_vec(),
        kind: b"tmpfs".to_vec(),
        options: vec![b"mode=0755".to_vec()],
        by: word.by.into_bytes(),
        ..Mount::default()
    })
}

/// `systemd.mount-extra=what:where:kind:options`: more lines for the fstab.
/// Those of the initial memory disk stay when they are below the new root.
fn others_of_the_line(line: &KernelLines) -> Vec<Mount> {
    let words = line.words().into_iter().filter(|word| !word.handed_on);
    let own = words.filter_map(|word| {
        let (key, value) = word.text.split_once('=')?;
        let below = match key.replace('_', "-").as_str() {
            "systemd.mount-extra" => "",
            "rd.systemd.mount-extra" => "/sysroot",
            _ => return None,
        };
        let mut parts = value.splitn(4, ':');
        let mut next = || parts.next().filter(|part| !part.is_empty());
        let (source, at) = (next()?, next()?.strip_prefix(below)?);
        let kind = next().unwrap_or("auto");
        at.starts_with('/').then(|| Mount {
            source: source.as_bytes().to_vec(),
            at: simple(at.as_bytes()),
            kind: kind.as_bytes().to_vec(),
            options: split_options(next().unwrap_or_default().as_bytes()),
            by: word.by.clone().into_bytes(),
            ..Mount::default()
        })
    });
    own.collect()
}

const FSTAB: &[u8] = b"/etc/fstab";

/// What a `mount` command does.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    /// What stands in the fstab.
    All,
    New(Mount),
    /// What stands in another file of the kind.
    AllOf(Vec<u8>),
    /// What is mounted at the first place comes to the second one.
    Moved(Vec<u8>, Vec<u8>),
    /// Other options for what is mounted there already, and who gives them.
    Again(Vec<u8>, Vec<Vec<u8>>, Vec<u8>),
    /// What stands in the fstab for this place, by whom; and where it has no
    /// line for it this fails: `fstabinfo --mount /dev/shm`.
    OfItsLine(Vec<u8>, Vec<u8>),
    /// What is mounted at each of these places, or what is mounted there by this
    /// name, is taken away; and with it what is mounted below it, or not.
    Away(Vec<Vec<u8>>, bool),
    /// The place is only known once the command runs.
    Somewhere,
}

/// What an `umount` takes away, by the words behind its name. Of `-a` nobody can
/// say it here, and with `--namespace` or `--fake` it is nothing of this system's.
fn taken_away(words: &[Vec<u8>]) -> Option<Command> {
    let (mut plain, mut with_all_below) = (Vec::new(), false);
    let mut words = words.iter();
    while let Some(word) = words.next() {
        if let Some(long) = word.strip_prefix(b"--") {
            match long.split(|b| *b == b'=').next().unwrap_or_default() {
                b"all" | b"all-targets" | b"fake" | b"namespace" => return None,
                b"recursive" | b"lazy" => with_all_below = true,
                b"types" | b"test-opts" if !long.contains(&b'=') => _ = words.next(),
                _ => {}
            }
            continue;
        }
        let Some(letters) = word.strip_prefix(b"-").filter(|own| !own.is_empty()) else {
            plain.push(word.clone());
            continue;
        };
        for (at, letter) in letters.iter().enumerate() {
            match letter {
                b'a' | b'A' | b'N' => return None,
                b'R' | b'l' => with_all_below = true,
                b't' | b'O' => {
                    if at + 1 == letters.len() {
                        words.next();
                    }
                    break;
                }
                _ => {}
            }
        }
    }
    (!plain.is_empty()).then_some(Command::Away(plain, with_all_below))
}

/// `mount -t tmpfs -o nosuid,nodev tmpfs /run`
fn command(words: &[Vec<u8>], by: &[u8]) -> Option<Command> {
    let own = words.iter().position(|word| !is_wrapped(word))?;
    if name(&words[own]) == b"umount" {
        return taken_away(&words[own + 1..]);
    }
    if name(&words[own]) == b"fstabinfo" {
        let does = |word: &Vec<u8>| [&b"--mount"[..], b"-m"].contains(&&word[..]);
        let at = words.last().filter(|at| at.starts_with(b"/"))?;
        let mounts = words[own..].iter().any(does);
        return mounts.then(|| Command::OfItsLine(simple(at), by.to_vec()));
    }
    if name(&words[own]) != b"mount" {
        return None;
    }
    let mut mount = Mount {
        by: by.to_vec(),
        ..Mount::default()
    };
    let (mut all, mut moves, mut of_file, mut plain) = (false, false, None, Vec::new());
    let mut words = words[own + 1..].iter().cloned();
    while let Some(word) = words.next() {
        if let Some(long) = word.strip_prefix(b"--") {
            let sign = long.iter().position(|b| *b == b'=').unwrap_or(long.len());
            let (key, value) = long.split_at(sign);
            let mut value = || match value.split_first() {
                Some((_, value)) => Some(value.to_vec()),
                None => words.next(),
            };
            match key {
                b"types" => mount.kind = value()?,
                b"options" => mount.options.extend(split_options(&value()?)),
                b"label" => mount.source = [b"LABEL=", &value()?[..]].concat(),
                b"uuid" => mount.source = [b"UUID=", &value()?[..]].concat(),
                b"source" => mount.source = value()?,
                b"target" => mount.at = value()?,
                b"bind" | b"rbind" => mount.options.push(key.to_vec()),
                b"read-only" => mount.options.push(b"ro".to_vec()),
                b"mkdir" => mount.options.push(b"x-mount.mkdir".to_vec()),
                b"all" => all = true,
                b"move" => moves = true,
                b"fstab" => of_file = value(),
                // This is no new one.
                _ if key.starts_with(b"make-") => return None,
                _ => {}
            }
            continue;
        }
        let mut letters = match word.strip_prefix(b"-") {
            Some(letters) if !letters.is_empty() => letters,
            _ => {
                plain.push(word);
                continue;
            }
        };
        while let Some((letter, rest)) = letters.split_first() {
            letters = rest;
            if b"toLUOTNp".contains(letter) {
                let value = match rest.is_empty() {
                    true => words.next()?,
                    false => rest.to_vec(),
                };
                match letter {
                    b't' => mount.kind = value,
                    b'o' => mount.options.extend(split_options(&value)),
                    b'L' => mount.source = [b"LABEL=", &value[..]].concat(),
                    b'U' => mount.source = [b"UUID=", &value[..]].concat(),
                    b'T' => of_file = Some(value),
                    _ => {}
                }
                break;
            }
            match letter {
                b'B' => mount.options.push(b"bind".to_vec()),
                b'R' => mount.options.push(b"rbind".to_vec()),
                b'r' => mount.options.push(b"ro".to_vec()),
                b'm' => mount.options.push(b"x-mount.mkdir".to_vec()),
                b'a' => all = true,
                b'M' => moves = true,
                _ => {}
            }
        }
    }
    if all {
        return Some(of_file.map_or(Command::All, Command::AllOf));
    }
    let mut plain = plain.into_iter().rev();
    if mount.at.is_empty() {
        mount.at = plain.next()?;
    }
    mount.at = simple(&mount.at);
    if let Some(again) = mount.options.iter().position(|one| one == b"remount") {
        mount.options.remove(again);
        return Some(Command::Again(mount.at, mount.options, mount.by));
    }
    // `-t $kind -o x` without a kind: `mount` takes the option for one, and there
    // is none of that name.
    if mount.kind.starts_with(b"-") {
        return None;
    }
    if mount.source.is_empty() {
        // Without one it stands in the fstab.
        mount.source = plain.next()?;
    }
    // Where nothing was before nothing is put over it.
    let is_new = [&b"$(mktemp"[..], b"`mktemp"];
    if is_new.iter().any(|begins| mount.at.starts_with(begins)) {
        return None;
    }
    // `/$d` is a place only the running system knows.
    let is_known = |path: &[u8]| path.starts_with(b"/") && !path.iter().any(|b| b"$`".contains(b));
    Some(match is_known(&mount.at) {
        true if moves => Command::Moved(mount.source, mount.at),
        true => Command::New(mount),
        false => Command::Somewhere,
    })
}

/// Whether the kernel, or whoever started this system, has mounted something at
/// this place, or in it.
fn has_the_kernels_own(path: &[u8]) -> bool {
    let mut above = upwards(path);
    path == b"/" || above.any(|at| [&b"/dev"[..], b"/proc", b"/run", b"/sys"].contains(&at))
}

/// Why a script may not come to mount something at a place, and whether it does
/// so only where nothing is mounted there yet: `mountpoint -q /tmp || mount …`.
/// That alone is no reason, for then something is.
fn when(one: &Started, at: &[u8]) -> (Option<Arc<str>>, bool) {
    let all: Vec<&Arc<str>> = one.around.iter().chain(&one.only).collect();
    let (asks_that, others): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|says| is_where_nothing_is(says, at));
    let only = others.last().map(|only| Arc::clone(only));
    let only = only.or_else(|| one.only_if.map(Arc::from));
    (only, !asks_that.is_empty())
}

/// What a condition asks for, and whether that has to succeed for it: ``only where
/// `! a` fails`` is the same as ``only where `a` succeeds``, and so is ``only while
/// `a` succeeds``.
fn asks_for(says: &str) -> Option<(&str, bool)> {
    let (asked, is_until) = match says.strip_prefix("only until `") {
        Some(asked) => (asked, true),
        None => {
            let asked = says.strip_prefix("only where `");
            (asked.or_else(|| says.strip_prefix("only while `"))?, false)
        }
    };
    let (asked, succeeds) = match asked.strip_suffix("` succeeds") {
        Some(asked) => (asked, !is_until),
        None => (asked.strip_suffix("` fails")?, is_until),
    };
    Some(match asked.strip_prefix('!') {
        Some(asked) => (asked.trim_start(), !succeeds),
        None => (asked, succeeds),
    })
}

/// Whether a condition says that nothing is mounted at a place.
fn is_where_nothing_is(says: &str, at: &[u8]) -> bool {
    is_something_there(says, at) == Some(false)
}

/// Whether a condition says that something is mounted at a place, or that nothing
/// is; `None` where it speaks of neither.
fn is_something_there(says: &str, at: &[u8]) -> Option<bool> {
    const PROGRAMS: [&str; 3] = ["mountpoint", "mountinfo", "findmnt"];
    const LISTS: [&str; 4] = [
        "/proc/mounts",
        "/proc/self/mounts",
        "/proc/self/mountinfo",
        "/etc/mtab",
    ];
    let (asked, is_mounted) = asks_for(says)?;
    let words = asked.split(|c: char| c.is_whitespace() || "\"'^$".contains(c));
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    let is_a_list = |word: &&str| LISTS.contains(word);
    let asks = words
        .iter()
        .any(|word| is_a_list(word) || PROGRAMS.contains(word));
    // Of another place it says nothing about this one.
    let mut places = words
        .iter()
        .filter(|word| word.starts_with('/') && !is_a_list(word));
    let first = places.next();
    let is_this = |place: &&str| simple(place.as_bytes()) == at;
    let is_of_it = asks && first.is_none_or(|first| is_this(first) || places.any(is_this));
    is_of_it.then_some(is_mounted)
}

/// The words of a command as somebody wrote it: what stands between quotes or in
/// `$( … )` is a part of one.
fn words_of(text: &str) -> Vec<String> {
    let (mut words, mut word) = (Vec::new(), String::new());
    let (mut quote, mut open) = (None, 0);
    for letter in text.chars() {
        match (quote, letter) {
            (Some(own), _) if own == letter => quote = None,
            (None, '"' | '\'' | '`') => quote = Some(letter),
            (None, '(' | '{') => open += 1,
            (None, ')' | '}') if open > 0 => open -= 1,
            (None, _) if letter.is_whitespace() && open == 0 => {
                words.push(std::mem::take(&mut word));
                continue;
            }
            _ => {}
        }
        word.push(letter);
    }
    words.push(word);
    words.retain(|word| !word.is_empty());
    words
}

/// Whether a condition says that this command did what it is there for, or that it
/// did not: ``only where `mount "$d" /mnt 2>/dev/null` succeeds``. What only the
/// running system knows stands there for any words, and a long one was cut.
fn has_worked(says: &str, one: &Started) -> Option<bool> {
    let (asked, succeeds) = asks_for(says)?;
    let cut = asked.strip_suffix('…');
    let asked = words_of(cut.unwrap_or(asked));
    let told = as_written(one);
    let (mut behind, mut is_a_file) = (told.iter(), false);
    let (mut known, mut all) = (0, 0);
    for (at, word) in asked.iter().enumerate() {
        // `2>/dev/null`, and `> /dev/null`
        let goes = word.contains(['<', '>']);
        if goes || std::mem::take(&mut is_a_file) {
            is_a_file = goes && word.ends_with(['<', '>']);
            continue;
        }
        all += 1;
        if word.contains(['$', '`', '*', '?']) {
            continue;
        }
        known += 1;
        let word = word.trim_matches(['"', '\'']).as_bytes();
        let is_a_part = cut.is_some() && at + 1 == asked.len();
        if !behind.any(|own| own == word || is_a_part && own.starts_with(word)) {
            return None;
        }
    }
    (known > 0 || all == told.len()).then_some(succeeds)
}

/// Whether two conditions are never so at once: two branches of one `case`, or of
/// an `if`.
fn exclude_each_other(one: &str, other: &str) -> bool {
    /// ``only where `$1` is not `start` ``
    fn what_it_is(says: &str) -> Option<(&str, &str)> {
        says.strip_prefix("only where `")?.split_once("` is ")
    }
    if let (Some((asked, is)), Some((also, its))) = (asks_for(one), asks_for(other)) {
        return asked == also && is != its;
    }
    let (Some((word, is)), Some((also, its))) = (what_it_is(one), what_it_is(other)) else {
        return false;
    };
    word == also
        && match (is.strip_prefix("not "), its.strip_prefix("not ")) {
            (None, None) => is != its,
            (Some(not), None) => not == its,
            (None, Some(not)) => not == is,
            (Some(_), Some(_)) => false,
        }
}

/// Whether what one command mounted at a place is gone once another one has come
/// that takes it away: each time that it was there, or only where something else
/// is so. `None` where the two never come together: `start)` mounts it, `stop)`
/// takes it away, and so does whoever could not mount it.
fn is_gone(mounted: &Started, at: &[u8], away: &Started) -> Option<bool> {
    fn conditions(one: &Started) -> Vec<&str> {
        let all = one.around.iter().chain(&one.only).map(|says| &**says);
        all.chain(one.only_if).collect()
    }
    let (own, its) = (conditions(mounted), conditions(away));
    let never = |says: &&str| {
        own.iter().any(|one| exclude_each_other(one, says))
            || is_something_there(says, at) == Some(false)
            || has_worked(says, mounted) == Some(false)
    };
    if its.iter().any(never) {
        return None;
    }
    let is_so = |says: &&str| {
        own.contains(says)
            || is_something_there(says, at) == Some(true)
            || has_worked(says, mounted) == Some(true)
    };
    Some(its.iter().all(is_so))
}

/// `mount "/dev/$x" /srv` where the variable is empty mounts nothing. It tells that
/// there is something for that place, and is left out where the same script has it
/// with a name as well.
fn without_empty_names(commands: &mut Vec<(Command, &Started)>) {
    let is_empty = |mount: &Mount| {
        let is_a_directory = mount.source.starts_with(b"/dev/") && mount.source.ends_with(b"/");
        is_a_directory && !mount.has("bind") && !mount.has("rbind")
    };
    let named = commands.iter().filter_map(|(command, one)| match command {
        Command::New(mount) if !is_empty(mount) => Some((mount.at.clone(), one.by.clone())),
        _ => None,
    });
    let named: BTreeSet<(Vec<u8>, Vec<u8>)> = named.collect();
    commands.retain(|(command, one)| match command {
        Command::New(mount) if is_empty(mount) => {
            !named.contains(&(mount.at.clone(), one.by.clone()))
        }
        _ => true,
    });
}

/// Whether only the running system knows which option this is. `size=$x` is one
/// that is known.
fn is_open(option: &[u8]) -> bool {
    let name = option.split(|b| *b == b'=').next().unwrap_or_default();
    name.iter().any(|b| b"$`".contains(b))
}

/// The words of a command, and what only the running system knows as it is
/// written: `$(mktemp -d)/boot` is another place than `/boot`.
fn as_written(one: &Started) -> Vec<Vec<u8>> {
    let words = match one.open.is_empty() {
        true => &one.words,
        false => &one.open,
    };
    let without_marks = |word: &Vec<u8>| word.iter().copied().filter(|b| *b != MARK).collect();
    words.iter().map(without_marks).collect()
}

/// Where a command mounts something of which only the running system knows what
/// it is: `mount /dev/$x /mnt`.
pub(super) fn somewhere_unknown(one: &Started) -> Option<Vec<u8>> {
    match command(&as_written(one), b"")? {
        Command::New(mount) => {
            let is_open = mount.source.iter().any(|b| b"$`".contains(b));
            is_open.then_some(mount.at)
        }
        _ => None,
    }
}

/// Whether a command only puts something new and empty over a place, below which
/// all shows that was there: `lowerdir=/etc,upperdir=/run/etc/new,… /etc`.
pub(super) fn adds_nothing(one: &Started) -> bool {
    let Some(Command::New(mount)) = command(&as_written(one), b"") else {
        return false;
    };
    let has = |key: &[u8], is_it: &dyn Fn(&[u8]) -> bool| {
        let mut values = mount.options.iter().filter_map(|one| one.strip_prefix(key));
        values.any(|value| value.split(|b| *b == b':').any(is_it))
    };
    mount.kind == b"overlay"
        && has(b"lowerdir=", &|layer| simple(layer) == mount.at)
        && has(b"upperdir=", &made_later)
}

/// Whether what a command mounts is among [`Mounts`], with its place.
pub(super) fn is_followed(tree: &Tree, one: &Started) -> bool {
    match command(&as_written(one), b"") {
        None => false,
        Some(Command::New(_) | Command::All | Command::Again(..) | Command::OfItsLine(..)) => true,
        Some(Command::AllOf(file)) => tree.stat(&file).is_some(),
        Some(Command::Moved(..) | Command::Somewhere | Command::Away(..)) => false,
    }
}

/// A path and the directories above it, the deepest first.
pub(crate) fn upwards(path: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = Some(path).filter(|path| path.starts_with(b"/"));
    std::iter::from_fn(move || {
        let now = rest?;
        rest = (now.len() > 1).then(|| split(now).0);
        Some(now)
    })
}

/// As systemd does it: what a mount lies in, and what it is made from, comes
/// before it.
fn in_order(all: Vec<Mount>) -> Vec<Mount> {
    let places: BTreeMap<&[u8], usize> = all.iter().zip(0..).map(|(m, i)| (&m.at[..], i)).collect();
    let before = |index: usize| -> Vec<usize> {
        let mount = &all[index];
        let mut paths = vec![&mount.at[..], &mount.source];
        for option in &mount.options {
            for key in [&b"lowerdir="[..], b"upperdir=", b"workdir="] {
                let value = option.strip_prefix(key).unwrap_or_default();
                paths.extend(value.split(|b| *b == b':'));
            }
        }
        let all = paths.into_iter().flat_map(upwards);
        let found = all.filter_map(|path| places.get(path).copied());
        found.filter(|other| *other != index).collect()
    };
    let mut order = Vec::with_capacity(all.len());
    // Those that lead back to themselves stay where they are.
    let mut seen = vec![false; all.len()];
    for first in 0..all.len() {
        let mut open = vec![(first, None::<std::vec::IntoIter<usize>>)];
        while let Some((index, ahead)) = open.last_mut() {
            let index = *index;
            if ahead.is_none() {
                if seen[index] {
                    open.pop();
                    continue;
                }
                seen[index] = true;
            }
            match ahead
                .get_or_insert_with(|| before(index).into_iter())
                .next()
            {
                Some(other) => open.push((other, None)),
                None => {
                    order.push(index);
                    open.pop();
                }
            }
        }
    }
    let mut all: Vec<Option<Mount>> = all.into_iter().map(Some).collect();
    let one = |index: usize| all[index].take();
    order.into_iter().filter_map(one).collect()
}

/// The unit for what is mounted at a place: `/var/lib` is `var-lib.mount`.
pub(crate) fn unit_of(at: &[u8]) -> Vec<u8> {
    unit_for(at, b".mount")
}

/// The unit for swap space: `/dev/sda5` is `dev-sda5.swap`.
fn swap_unit_of(source: &[u8]) -> Vec<u8> {
    let kinds = [
        (&b"UUID="[..], &b"uuid"[..]),
        (b"LABEL=", b"label"),
        (b"PARTUUID=", b"partuuid"),
        (b"PARTLABEL=", b"partlabel"),
    ];
    let mut kinds = kinds.iter();
    let device = kinds.find_map(|(key, place)| {
        let value = source.strip_prefix(*key)?;
        Some([b"/dev/disk/by-", *place, b"/", value].concat())
    });
    unit_for(device.as_deref().unwrap_or(source), b".swap")
}

fn unit_for(path: &[u8], end: &[u8]) -> Vec<u8> {
    let parts: Vec<&[u8]> = path
        .split(|b| *b == b'/')
        .filter(|part| !part.is_empty())
        .collect();
    let mut unit = Vec::new();
    for (index, byte) in parts.join(&b'/').into_iter().enumerate() {
        match byte {
            b'/' => unit.push(b'-'),
            b'.' if index > 0 => unit.push(byte),
            b':' | b'_' => unit.push(byte),
            letter if letter.is_ascii_alphanumeric() => unit.push(byte),
            other => unit.extend(format!("\\x{other:02x}").bytes()),
        }
    }
    if unit.is_empty() {
        unit.push(b'-');
    }
    unit.extend(end);
    unit
}

/// What a mount unit mounts, and one for swap space uses. systemd takes no unit
/// for swap space that is not called after it: `systemd.swap(5)`.
fn of_unit(unit: &Unit) -> Option<Mount> {
    let is_swap = unit.name.ends_with(b".swap");
    let section = if is_swap { "Swap" } else { "Mount" };
    let value = |key: &str| unit.last(section, key).unwrap_or_default().to_vec();
    let source = value("What");
    let (at, kind) = match is_swap {
        true => (b"none".to_vec(), b"swap".to_vec()),
        false => (value("Where"), value("Type")),
    };
    let is_taken = match is_swap {
        true => swap_unit_of(&source) == unit.name,
        false => at.starts_with(b"/"),
    };
    let mut options = split_options(&value("Options"));
    // What has to run before, in the words of an fstab: `systemd.mount(5)`.
    for key in ["Requires", "BindsTo", "Wants", "After"] {
        let others = unit.all("Unit", key).into_iter();
        let others = others.flat_map(|all| all.split(u8::is_ascii_whitespace));
        let services = others.filter(|other| other.ends_with(b".service"));
        options.extend(services.map(|other| [RUNS_BEFORE, other].concat()));
    }
    is_taken.then(|| Mount {
        source,
        at: simple(&at),
        kind,
        options,
        by: unit.path.clone(),
        ..Mount::default()
    })
}

/// The mounts of an fstab and of the units, as systemd makes them: units of the
/// administrator count before the fstab, that one before those of packages,
/// and of two lines for one place the first.
fn by_units(units: &Units, startup: &Startup, fstab: Vec<Mount>) -> Vec<Mount> {
    let mut found = Vec::new();
    let mut names: BTreeSet<Vec<u8>> = BTreeSet::new();
    let its_unit = |mount: &Mount| match mount.is_swap() {
        true => swap_unit_of(&mount.source),
        false => unit_of(&mount.at),
    };
    for mount in fstab {
        let unit = its_unit(&mount);
        if units.is_masked(&unit) || !names.insert(unit.clone()) {
            continue;
        }
        let own = units.load(&unit).filter(|unit| unit.of_the_administrator);
        found.push(own.as_ref().and_then(of_unit).unwrap_or(mount));
    }
    let started = startup.units.found.values();
    let started = started.filter(|unit| unit.when.on_the_way_up());
    let started = started.filter(|unit| !units.misses_a_file(unit));
    for mount in started.filter_map(of_unit) {
        if names.insert(its_unit(&mount)) {
            found.push(mount);
        }
    }
    in_order(found)
}

/// No system mounts more when it starts: the kernel itself has an end at ten
/// times as many.
const MOUNTS_MAX: usize = 10_000;

fn cut(mounts: &mut Vec<Mount>, unseen: &mut Vec<String>) {
    if mounts.len() > MOUNTS_MAX {
        mounts.truncate(MOUNTS_MAX);
        let says = format!("more than {MOUNTS_MAX} mounts were not looked at");
        tell(unseen, says);
    }
}

impl Mounts {
    /// Where file systems are mounted that keep no rights, by where that really
    /// is. The disk shows other rights there than the running system has only
    /// where such a file system was looked at: where it is known what was put into
    /// which place, those are the places that count.
    pub fn without_rights(&self, tree: &Tree, known: &[Partition]) -> Vec<(Vec<u8>, ForAll)> {
        let put: BTreeSet<Vec<u8>> = known
            .iter()
            .filter(|part| part.filesystem.as_deref().is_none_or(keeps_no_rights))
            .filter_map(|part| part.mounted_at.as_deref())
            .map(|at| real_place(tree, at.as_bytes()))
            .collect();
        let places = self.places.iter();
        let places = places.filter(|(at, _)| known.is_empty() || put.contains(*at));
        let all = places.filter_map(|(at, index)| {
            let rights = self.mounts.get(*index)?.for_all_files()?;
            Some((at.clone(), rights))
        });
        all.collect()
    }

    /// What is mounted over the place of a file: the deepest one, and of two
    /// at one place the later.
    pub fn over(&self, path: &[u8]) -> Option<&Mount> {
        let index = upwards(path).find_map(|path| self.places.get(path))?;
        self.mounts.get(*index)
    }

    /// What may be mounted at a place once the system has started, by where that
    /// really is: the one that counts first, then those that a script puts there
    /// or gives other options only where something is so.
    pub fn each_at(&self, tree: &Tree, real: &[u8]) -> Vec<&Mount> {
        let is_there = |mount: &Mount| real_place(tree, &mount.at) == real;
        let Some(own) = self.places.get(real).copied() else {
            return Vec::new();
        };
        if !is_there(&self.mounts[own]) {
            return Vec::new();
        }
        let is_sure = self.mounts[own].hangs_on().is_none();
        let others = self.mounts.iter().enumerate().filter(|(index, mount)| {
            let counts = mount.hangs_on().is_some() && mount.stays != Stays::No;
            *index != own && counts && (*index > own || !is_sure) && is_there(mount)
        });
        let all: Vec<usize> = std::iter::once(own)
            .chain(others.map(|(index, _)| index))
            .collect();
        let again = self.again.iter().filter(|(index, _)| all.contains(index));
        let again = again.map(|(_, mount)| mount);
        all.iter()
            .map(|index| &self.mounts[*index])
            .chain(again)
            .collect()
    }

    /// Whether everybody finds the same in a place once this is mounted there.
    /// Systems whose root cannot be written to lay something new and empty over a
    /// directory, or put a copy of it in memory into its place.
    fn shows_the_same(&self, tree: &Tree, startup: &Startup, mount: &Mount) -> bool {
        let place = real_place(tree, &mount.at);
        // In memory, where nothing is at the start.
        let is_new = |path: &[u8]| {
            let path = real_place(tree, path);
            let kind = self.over(&path).map(|over| &over.kind[..]);
            let in_memory = matches!(kind, Some(b"tmpfs" | b"ramfs"));
            tree.stat(&path).is_none() && (in_memory || made_later(&path))
        };
        if mount.kind == b"overlay" {
            let of = |key: &'static [u8]| {
                let values = mount
                    .options
                    .iter()
                    .filter_map(move |one| one.strip_prefix(key));
                values.flat_map(|value| value.split(|b| *b == b':'))
            };
            let mut layers: Vec<&[u8]> = of(b"upperdir=").chain(of(b"lowerdir=")).collect();
            layers.retain(|layer| !layer.is_empty() && real_place(tree, layer) != place);
            let all = of(b"upperdir=").chain(of(b"lowerdir=")).count();
            return all == layers.len() + 1 && layers.into_iter().all(is_new);
        }
        let is_shown = mount.has("bind") || mount.has("rbind");
        is_shown && is_new(&mount.source) && {
            let source = simple(&mount.source);
            let mut started = startup.started.iter();
            started.any(|one| one.by == mount.by && copies(one, &place, &source))
        }
    }

    /// What a directory lies in that is only shown in another place here.
    fn lies_in(&self, mount: &Mount) -> Option<&Mount> {
        let is_shown = mount.has("bind") || mount.has("rbind");
        self.over(&mount.source)
            .filter(|other| is_shown && *other != mount)
    }

    /// Whether the kernel refuses something where this is mounted; `None` where
    /// nobody can say. A directory that is shown in another place takes over
    /// what is refused where it lies. With options of its own besides, `mount`
    /// takes that back up to its release 2.38, and since then leaves it.
    pub fn refuses(&self, mount: &Mount, what: &str) -> Option<bool> {
        const OPTIONS: [&str; 8] = [
            "nosuid",
            "nodev",
            "noexec",
            "ro",
            "noatime",
            "nodiratime",
            "relatime",
            "nosymfollow",
        ];
        // One can be shown in the place of another one.
        const DEEP: usize = 8;
        let (mut now, mut is_sure) = (mount, true);
        for _ in 0..DEEP {
            if now.says_no(what)? {
                return is_sure.then_some(true);
            }
            let Some(next) = self.lies_in(now) else {
                break;
            };
            is_sure &= !now.has(what) && !OPTIONS.iter().any(|one| now.has(one));
            now = next;
        }
        Some(false)
    }

    /// Whether everybody can write where this is mounted, as far as anything
    /// says it.
    pub fn is_for_everybody(&self, mount: &Mount) -> bool {
        match self.lies_in(mount) {
            // It is shown whole, and not one of its directories.
            Some(own) if own.at == mount.source => own.is_for_everybody(),
            Some(_) => true,
            None => mount.is_for_everybody(),
        }
    }

    /// The places of those that were added since the last time.
    fn look_up(&mut self, tree: &Tree) {
        for index in self.real.len()..self.mounts.len() {
            let at = self.mounts[index].at.clone();
            let real = real_place(tree, &at);
            for place in [real.clone(), at] {
                if self.counts_after(index, self.places.get(&place).copied()) {
                    self.places.insert(place, index);
                }
            }
            self.real.push(real);
        }
    }

    /// Whether one of them counts at its place where this other one counted until
    /// then.
    fn counts_after(&self, index: usize, other: Option<usize>) -> bool {
        let mount = &self.mounts[index];
        let is_sure = |index: usize| self.mounts[index].is_for_sure();
        mount.stays != Stays::No && (mount.hangs_on().is_none() || !other.is_some_and(is_sure))
    }

    /// Those that an `umount` with this word can mean, the last one first: what is
    /// mounted at that place, or else what has this name there.
    fn meant_by(&self, tree: &Tree, word: &[u8]) -> Vec<usize> {
        let those = |is_it: &dyn Fn(usize) -> bool| -> Vec<usize> {
            let all = (0..self.real.len()).rev();
            let all = all.filter(|index| self.mounts[*index].stays != Stays::No);
            all.filter(|index| is_it(*index)).collect()
        };
        let (at, real) = (simple(word), real_place(tree, &simple(word)));
        let there = those(&|index| self.mounts[index].at == at || self.real[index] == real);
        if !there.is_empty() {
            return there;
        }
        those(&|index| {
            let mount = &self.mounts[index];
            mount.source == word && !mount.has("bind") && !mount.has("rbind")
        })
    }

    /// One of them is taken away again, or may be: what was at its place before
    /// counts there once more.
    fn goes(&mut self, index: usize, is_sure: bool) {
        self.mounts[index].stays = match is_sure {
            true => Stays::No,
            false => Stays::Perhaps,
        };
        for place in [self.real[index].clone(), self.mounts[index].at.clone()] {
            let all = 0..self.real.len();
            let there = all.filter(|one| self.real[*one] == place || self.mounts[*one].at == place);
            let last = there.fold(None, |last, one| match self.counts_after(one, last) {
                true => Some(one),
                false => last,
            });
            match last {
                Some(last) => _ = self.places.insert(place, last),
                None => _ = self.places.remove(&place),
            }
        }
    }

    pub fn read(tree: &Tree, startup: &Startup) -> Mounts {
        let mut found = Mounts::default();
        let mut lines = Vec::new();
        match tree.read(FSTAB, 16 * 1024 * 1024) {
            Found::There(bytes) => {
                found.fstab = Some(Ok(()));
                lines = fstab(&bytes);
                cut(&mut lines, &mut found.unseen);
            }
            Found::Unread(why) => {
                tell(&mut found.unseen, why.clone());
                found.fstab = Some(Err(why));
            }
            Found::Absent => {}
        }
        let usr = usr_of_the_line(&startup.kernel_line);
        if startup.ways.contains(&Way::Units) {
            if let Some(units) = Units::of(tree) {
                // `fstab=no`: the generator leaves it alone.
                let line = &startup.kernel_line;
                let no_swap = line.says_no("systemd.swap");
                lines.retain(|mount| !(no_swap && mount.is_swap()));
                if line.says_no("fstab") {
                    lines.clear();
                }
                lines.extend(state_in_memory(&startup.kernel_line));
                lines.extend(others_of_the_line(&startup.kernel_line));
                found.mounts = by_units(&units, startup, std::mem::take(&mut lines));
            }
        }
        // The fstab says how it is to be mounted once more.
        let again = found
            .mounts
            .iter()
            .chain(&lines)
            .any(|mount| mount.at == b"/usr");
        found.mounts.splice(0..0, usr.filter(|_| !again));
        let mut commands: Vec<(Command, &Started)> = Vec::new();
        let words = startup.kernel_line.words_for_sure();
        let started = startup.started.iter();
        let mut waits: BTreeMap<&[u8], bool> = BTreeMap::new();
        // One that comes in several ways through its script is one.
        let mut said: BTreeSet<(&[u8], &[Vec<u8>])> = BTreeSet::new();
        for one in started.filter(|one| one.when.on_the_way_up() && !one.uncalled) {
            let Some(command) = command(&as_written(one), &one.by) else {
                continue;
            };
            // What is mounted or taken away can be so once more after the other.
            let comes_back = matches!(command, Command::New(_) | Command::Away(..));
            if !said.insert((&one.by, &one.words)) && !comes_back {
                continue;
            }
            if let Command::New(mount) = &command {
                // What a script puts there is for itself.
                let place = split(&mount.at).0;
                if place != b"/" && made_later(place) && mount.kind != b"tmpfs" {
                    continue;
                }
                let held_back = *waits.entry(&one.by).or_insert_with(|| {
                    // Where it is known what it is told, what it does by that
                    // was followed.
                    if words.is_some() && !startup.asks_the_kernel.contains(&one.by) {
                        return false;
                    }
                    let script = tree.says(&one.by, 16 * 1024 * 1024, &mut Vec::new());
                    waits_for_a_word(&script.unwrap_or_default(), &startup.kernel_line)
                });
                if held_back {
                    let says = format!(
                        "`{}` mounts something at `{}` only when the kernel is told a word for \
                         it, and {}",
                        shown(&mount.by),
                        shown(&mount.at),
                        match startup.kernel_line.nothing_is_known() {
                            Some(_) => "what it is told is not known",
                            None => "it is not",
                        }
                    );
                    tell(&mut found.unseen, says);
                    continue;
                }
            }
            commands.push((command, one));
        }
        without_empty_names(&mut commands);
        // Where nothing says when, the fstab comes first.
        if !commands.iter().any(|(command, _)| *command == Command::All) {
            found.mounts.append(&mut lines);
        }
        if startup.first.init == Some(Init::Procd) && tree.stat(b"/sbin/block").is_some() {
            let text = tree.says(OPENWRTS, 16 * 1024 * 1024, &mut found.unseen);
            found.mounts.extend(of_openwrt(&text.unwrap_or_default()));
        }
        let mut somewhere: BTreeSet<&[u8]> = BTreeSet::new();
        let mut by_its_line: BTreeSet<(Vec<u8>, Vec<u8>)> = BTreeSet::new();
        // Who mounted what, as far as it was a command, and the last one by its
        // words.
        let mut mounted: BTreeMap<usize, &Started> = BTreeMap::new();
        let mut last: BTreeMap<(&[u8], &[Vec<u8>]), usize> = BTreeMap::new();
        for (command, one) in commands {
            found.look_up(tree);
            let only = one.only.clone().or_else(|| one.only_if.map(Arc::from));
            match command {
                Command::OfItsLine(at, by) => {
                    let all = lines.iter().chain(&found.mounts);
                    let mut all = all.filter(|mount| mount.by == FSTAB && mount.at == at);
                    if let Some(mut mount) = all.next().cloned() {
                        mount.options.retain(|option| option != b"noauto");
                        found.mounts.push(mount);
                        by_its_line.insert((at, by));
                    }
                }
                // The same script does this only where the line is missing.
                Command::New(mount)
                    if by_its_line.contains(&(mount.at.clone(), mount.by.clone())) => {}
                Command::All => found.mounts.append(&mut lines),
                Command::AllOf(file) => match tree.read(&file, 16 * 1024 * 1024) {
                    Found::There(bytes) => {
                        let mut of_file = fstab(&bytes);
                        cut(&mut of_file, &mut found.unseen);
                        for mount in &mut of_file {
                            mount.by.clone_from(&file);
                            mount.only.clone_from(&only);
                        }
                        let from = found.mounts.len();
                        mounted.extend((from..from + of_file.len()).map(|index| (index, one)));
                        found.mounts.extend(of_file);
                    }
                    _ => _ = somewhere.insert(&one.by),
                },
                Command::Moved(from, to) => match found.places.get(&from).copied() {
                    Some(index) => {
                        let own = &found.mounts[index];
                        let moved = Mount {
                            at: to,
                            only: own.only.clone().or(only.clone()),
                            ..own.clone()
                        };
                        // It is no longer where it was.
                        let goes = match mounted.get(&index) {
                            Some(by) => is_gone(by, &from, one),
                            None => Some(only.is_none()),
                        };
                        if let Some(is_sure) = goes {
                            found.goes(index, is_sure);
                        }
                        mounted.insert(found.mounts.len(), one);
                        found.mounts.push(moved);
                    }
                    // Only what is mounted somewhere can be moved, and the kernel's
                    // own are not all told of here.
                    None if has_the_kernels_own(&from) => _ = somewhere.insert(&one.by),
                    None => {}
                },
                Command::New(mount) => {
                    let words = (&one.by[..], &one.words[..]);
                    let before = last.get(&words).map(|index| &found.mounts[*index]);
                    if before.is_some_and(|before| before.stays != Stays::No) {
                        continue;
                    }
                    let there = found.places.get(&mount.at);
                    let there = there.map(|index| &found.mounts[*index]);
                    let is_sure = there.is_some_and(Mount::is_for_sure);
                    let (only, else_nothing) = when(one, &mount.at);
                    if !(is_sure && else_nothing) {
                        last.insert(words, found.mounts.len());
                        mounted.insert(found.mounts.len(), one);
                        found.mounts.push(Mount { only, ..mount });
                    }
                }
                // What the fstab or a unit says stays what it says: a script that
                // mounts something by its line there has one of its own for it.
                Command::Away(all, with_all_below) => {
                    for word in all {
                        let those = found.meant_by(tree, &word);
                        let by = those.iter().filter_map(|i| Some((*i, *mounted.get(i)?)));
                        let mut by = by.filter_map(|(index, by)| {
                            let at = found.mounts[index].at.clone();
                            Some((index, is_gone(by, &at, one)?, at))
                        });
                        let Some((index, is_sure, at)) = by.next() else {
                            continue;
                        };
                        let later = mounted.range(index + 1..).map(|(other, _)| *other);
                        let below = later.filter(|other| {
                            let place = &found.mounts[*other].at;
                            with_all_below && *place != at && within(place, &at)
                        });
                        let below: Vec<usize> = below.collect();
                        for index in [index].into_iter().chain(below) {
                            found.goes(index, is_sure);
                        }
                    }
                }
                Command::Again(at, options, by) => {
                    let Some(index) = found.places.get(&at).copied() else {
                        continue;
                    };
                    if only.is_none() {
                        found.mounts[index].options.extend(options);
                        continue;
                    }
                    let mut mount = Mount {
                        by,
                        only,
                        ..found.mounts[index].clone()
                    };
                    mount.options.extend(options);
                    found.again.push((index, mount));
                }
                Command::Somewhere => _ = somewhere.insert(&one.by),
            }
        }
        // When all else is mounted.
        let extensions = laid_over(tree, startup, &mut found.unseen);
        found.mounts.extend(extensions);
        cut(&mut found.mounts, &mut found.unseen);
        found.look_up(tree);
        for by in somewhere {
            found.unseen.push(format!(
                "`{}` mounts something at a place that is only known once it runs",
                shown(by)
            ));
        }
        for mount in found
            .mounts
            .iter()
            .filter(|mount| BootMount::of(mount).is_none())
        {
            let by = shown(&mount.by);
            tell(
                &mut found.unseen,
                format!("a mount of `{by}` was left out: it is no text"),
            );
        }
        found
    }
}

/// One thing a system mounts when it starts, as it says so itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootMount {
    /// `UUID=…`, `/dev/vda2`, or for a bind mount the directory.
    pub source: String,
    pub at: String,
    pub kind: String,
    /// With `bind` or `rbind` for a directory shown in another place.
    pub options: Vec<String>,
    /// The file that says so.
    pub by: String,
    /// Why it may not come to it: `only where …`, by a branch of the script.
    pub only: Option<String>,
    /// Another command of the start takes it away again: once the system has
    /// started, the place shows what it showed before.
    pub for_a_while: bool,
}

impl BootMount {
    /// `None` when one of its parts is no text.
    fn of(mount: &Mount) -> Option<BootMount> {
        let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).ok();
        let options = mount.options.iter().map(|option| text(option));
        Some(BootMount {
            source: text(&mount.source)?,
            at: text(&mount.at)?,
            kind: text(&mount.kind)?,
            options: options.collect::<Option<_>>()?,
            by: text(&mount.by)?,
            only: mount.hangs_on().map(str::to_string),
            for_a_while: mount.stays == Stays::No,
        })
    }
}

/// Everything a system mounts when it starts, in the order in which it does.
/// A line of an fstab is in it also when nothing was found that mounts it, and
/// when it says `noauto`, and so is what is only there for a while; swap space is
/// not. So are those that show in a place only what is there already.
pub(crate) fn at_boot(tree: &Tree, startup: &Startup) -> Vec<BootMount> {
    let all = Mounts::read(tree, startup);
    let mounts = all.mounts.iter();
    let mounts = mounts.filter(|mount| mount.at.starts_with(b"/"));
    let mounts = mounts.filter(|mount| !all.shows_the_same(tree, startup, mount));
    mounts.filter_map(BootMount::of).collect()
}

/// Whether this copies all that is in a directory into another one, or as
/// another one: `cp -a /var/lib/* /run/lib`.
fn copies(one: &Started, from: &[u8], to: &[u8]) -> bool {
    let words: Vec<&[u8]> = one.words.iter().map(Vec::as_slice).collect();
    let Some(own) = words.iter().position(|word| name(word) == b"cp") else {
        return false;
    };
    let options = words[own + 1..]
        .iter()
        .filter(|word| word.starts_with(b"-"));
    let is_whole = options.clone().any(|word| {
        let is_long = word.starts_with(b"--");
        let long = [&b"--archive"[..], b"--recursive"].contains(word);
        long || !is_long && word.iter().any(|b| b"arR".contains(b))
    });
    let paths = words[own + 1..]
        .iter()
        .filter(|word| !word.starts_with(b"-"));
    let paths: Vec<Vec<u8>> = paths.map(|path| simple(path)).collect();
    let Some((into, sources)) = paths.split_last().filter(|_| is_whole) else {
        return false;
    };
    let is_itself = sources == [from.to_vec()];
    let is_in_it = !sources.is_empty() && sources.iter().all(|path| within(path, from));
    into == to && is_in_it || is_itself && join(into, name(from)) == to
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    fn text(bytes: &[u8]) -> String {
        crate::text::shown(bytes)
    }

    #[test]
    fn a_place_can_be_written_in_more_ways() {
        for (written, is) in [
            ("/tmp", "/tmp"),
            ("//tmp", "/tmp"),
            ("/tmp/", "/tmp"),
            ("/var/./tmp//", "/var/tmp"),
            ("/", "/"),
            ("//", "/"),
            ("none", "none"),
        ] {
            assert_eq!(text(&simple(written.as_bytes())), is, "{written}");
            let line = format!("tmpfs {written} tmpfs nosuid 0 0\n");
            assert_eq!(text(&fstab(line.as_bytes())[0].at), is, "{written}");
        }
    }

    #[test]
    fn an_fstab_is_read_field_by_field() {
        let mounts = fstab(
            b"# comment\nUUID=\"ab-cd\" / ext4 defaults,noatime 0 1\n\
              /dev/sda2 /my\\040data vfat nofail,nosuid\n\nswapfile none swap sw\nshort line\n",
        );
        assert_eq!(mounts.len(), 3);
        assert_eq!(text(&mounts[0].source), "UUID=ab-cd");
        assert!(mounts[0].has("noatime") && !mounts[0].can_be_absent());
        assert_eq!(text(&mounts[1].at), "/my data");
        assert!(mounts[1].can_be_absent());
        assert!(mounts[2].is_swap());
    }

    #[test]
    fn what_a_mount_forbids_is_said_by_its_last_word() {
        let options = |line: &str| fstab(format!("x /x ext4 {line} 0 0\n").as_bytes()).remove(0);
        for (line, what, forbidden) in [
            ("defaults", "suid", false),
            ("nodev,nosuid", "suid", true),
            ("nodev,nosuid", "exec", false),
            ("nosuid,suid", "suid", false),
            ("user", "exec", true),
            ("user,exec", "exec", false),
            ("user,exec", "suid", true),
            ("owner", "dev", true),
            ("owner", "exec", false),
            // `mount` takes this word for no option at all.
            ("nosuid,defaults", "suid", true),
            ("nosuid,defaults,suid", "suid", false),
            ("defaults", "dev", false),
        ] {
            assert_eq!(options(line).forbids(what), forbidden, "{line} {what}");
        }
    }

    #[test]
    fn a_file_is_on_the_deepest_mount_above_it() {
        let mut mounts = Mounts {
            mounts: fstab(
                b"a / ext4\nb /srv ext4\nc /srv ext4 nosuid\nd none swap\ne /data ext4\n",
            ),
            ..Mounts::default()
        };
        let little = Little::new();
        little.dir("/srv", 0o755).dir("/home", 0o755);
        little.link("/data", "home");
        mounts.look_up(&little.tree);
        let source = |path: &[u8]| text(&mounts.over(path).unwrap().source);
        assert_eq!(source(b"/srv/x"), "c");
        assert_eq!(source(b"/srvx"), "a");
        // It was mounted at a link.
        assert_eq!(source(b"/home/x"), "e");
    }

    #[test]
    fn openwrt_has_a_list_of_its_own() {
        let little = Little::new();
        little
            .file("/sbin/procd", 0o755, "x")
            .link("/sbin/init", "procd")
            .file(
                "/etc/config/fstab",
                0o644,
                "config global\n\toption auto_mount '1'\n\nconfig mount\n\toption target '/home'\n\
                 \toption uuid 'ab-cd'\n\toption fstype 'ext4'\n\toption options 'rw,nosuid'\n\
                 \toption enabled '1'\n\nconfig mount\n\toption device '/dev/sda2'\n\nconfig mount\n\
                 \toption target '/off'\n\toption label 'x'\n\toption enabled '0'\n\nconfig mount\n\
                 \toption target '/none'\n\nconfig swap\n\toption device '/dev/sda3'\n",
            );
        // Without the program for it nobody reads the list.
        assert_eq!(told(&little), Vec::<String>::new());
        little.file("/sbin/block", 0o755, "x");
        assert_eq!(
            told(&little),
            [
                "UUID=ab-cd /home ext4 rw,nosuid",
                "/dev/sda2 /mnt/sda2 auto "
            ]
        );
    }

    /// `source at kind options`, one line for each mount.
    fn told(root: &Little) -> Vec<String> {
        let all = at_boot(&root.tree, &Startup::read(&root.tree));
        let line = |mount: &BootMount| {
            let options = mount.options.join(",");
            format!("{} {} {} {options}", mount.source, mount.at, mount.kind)
        };
        all.iter().map(line).collect()
    }

    fn with_script(lines: &str) -> Little {
        let little = Little::new();
        little
            .file("/bin/busybox", 0o755, "")
            .link("/sbin/init", "/bin/busybox")
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{lines}\n"));
        little
    }

    #[test]
    fn a_mount_command_is_read_too() {
        let words = |line: &str| -> Vec<Vec<u8>> {
            line.split(' ')
                .map(|word| word.as_bytes().to_vec())
                .collect()
        };
        let mount = command(
            &words("/bin/mount -t tmpfs -o nodev,nosuid none /tmp"),
            b"/etc/rc",
        );
        let Some(Command::New(mount)) = mount else {
            panic!("a new one: {mount:?}");
        };
        assert_eq!(text(&mount.at), "/tmp");
        assert!(mount.has("nodev") && mount.has("nosuid"));
        for other in ["mount -a", "mount -o remount,rw /", "mount /tmp"] {
            let done = command(&words(other), b"/etc/rc");
            assert!(!matches!(done, Some(Command::New(_))), "{other}");
        }
    }

    #[test]
    fn a_mount_command_is_read_in_all_its_forms() {
        for (line, wanted) in [
            (
                "/bin/mount -t tmpfs -o nodev,nosuid none /tmp",
                "none /tmp tmpfs nodev,nosuid",
            ),
            ("mount --bind /data/etc /etc", "/data/etc /etc  bind"),
            ("mount -B /data/etc /etc", "/data/etc /etc  bind"),
            ("mount --rbind /data/etc /etc", "/data/etc /etc  rbind"),
            ("mount -o bind,ro /data/etc /etc", "/data/etc /etc  bind,ro"),
            ("mount -nt proc proc /proc", "proc /proc proc "),
            ("mount -L data -r /data", "LABEL=data /data  ro"),
            (
                "mount --types=vfat --uuid=AB-12 /efi",
                "UUID=AB-12 /efi vfat ",
            ),
            ("mount /dev/sda2 /srv -o noexec", "/dev/sda2 /srv  noexec"),
            (
                "mount -t overlay overlay -o lowerdir=/etc,upperdir=/o/u,workdir=/o/w /etc",
                "overlay /etc overlay lowerdir=/etc,upperdir=/o/u,workdir=/o/w",
            ),
            (
                "for d in etc; do mount --bind /data/$d /$d; done",
                "/data/etc /etc  bind",
            ),
        ] {
            assert_eq!(told(&with_script(line)), [wanted], "{line}");
        }
        for other in [
            "mount -a",
            "mount /tmp",
            "mount",
            "mount --make-rprivate /",
            "umount /tmp",
            "echo mount a /b",
            // Places that only the running system knows.
            "for d in $(ls /data); do mount --bind /data/$d /$d; done",
            "mount --move /data/etc /etc",
            "mount -a -T /data/none",
        ] {
            assert_eq!(told(&with_script(other)), [""; 0], "{other}");
        }
        let each = "for d in etc srv; do mount --bind /data/$d /$d; done";
        let wanted = ["/data/etc /etc  bind", "/data/srv /srv  bind"];
        assert_eq!(told(&with_script(each)), wanted);
        // From another list, and from one place to another.
        let little =
            with_script("mount -a -T /data/fstab\nmount /dev/b /mnt\nmount --move /mnt /srv");
        little.file("/data/fstab", 0o644, "/data/etc /etc none bind 0 0\n");
        let wanted = ["/data/etc /etc none bind", "/dev/b /mnt  ", "/dev/b /srv  "];
        assert_eq!(told(&little), wanted);
        // Only what the fstab has no line for is mounted as the script says, and
        // what comes several times through a script is mounted once.
        let shm = "for i in 1 2; do fstabinfo --mount /dev/shm || mount -t tmpfs -o nosuid s /dev/shm; done";
        assert_eq!(told(&with_script(shm)), ["s /dev/shm tmpfs nosuid"]);
        let little = with_script(&format!("{shm}\nmount -a"));
        little.file(
            "/etc/fstab",
            0o644,
            "own /dev/shm tmpfs noauto,size=1m 0 0\n",
        );
        let mounts = told(&little);
        assert!(
            mounts
                .iter()
                .all(|one| one.starts_with("own /dev/shm tmpfs ")),
            "{mounts:?}"
        );
        assert_eq!(mounts[0], "own /dev/shm tmpfs size=1m");
        // More rights, or fewer, for what is mounted already.
        let little = with_script("mount -t tmpfs t /tmp\nmount -o remount,nosuid /tmp");
        assert_eq!(told(&little), ["t /tmp tmpfs nosuid"]);
    }

    /// What an `umount` takes away: by where, by what, more than one, and with
    /// what lies below it.
    #[test]
    fn what_is_mounted_for_a_while_is_told_so() {
        let told = |lines: &str| -> Vec<String> {
            let little = with_script(lines);
            little.tools();
            let all = at_boot(&little.tree, &Startup::read(&little.tree)).into_iter();
            let one = |mount: BootMount| {
                let only = mount.only.map(|only| format!(", {only}"));
                match mount.for_a_while {
                    true => format!("{} for a while", mount.at),
                    false => format!("{}{}", mount.at, only.unwrap_or_default()),
                }
            };
            all.map(one).collect()
        };
        const TWO: &str = "mount /dev/a /a\nmount /dev/b /b\n";
        for (lines, a, b) in [
            ("", "/a", "/b"),
            ("umount /a", "/a for a while", "/b"),
            ("umount -f /dev/b", "/a", "/b for a while"),
            ("umount /b/ /a", "/a for a while", "/b for a while"),
            ("busybox umount -t ext4 //a", "/a for a while", "/b"),
            ("umount -tl /a", "/a for a while", "/b"),
            ("umount -la", "/a", "/b"),
            ("umount -A /dev/a", "/a", "/b"),
            ("umount --types ext4 /a", "/a for a while", "/b"),
            ("umount --types=ext4 /b", "/a", "/b for a while"),
            ("umount --namespace x /a", "/a", "/b"),
            ("umount", "/a", "/b"),
            // Another command of the kind, or none.
            ("echo umount /a", "/a", "/b"),
            ("fusermount -u /a", "/a", "/b"),
            (
                "x || umount /a",
                "/a, only where it is not taken away again",
                "/b",
            ),
        ] {
            assert_eq!(told(&format!("{TWO}{lines}")), [a, b], "{lines}");
        }
        // With all that lies below it, and what a directory is shown from is not
        // where it is.
        let deep = "mount /dev/a /a\nmount --bind /b /a/b\n";
        let gone = ["/a for a while", "/a/b for a while"];
        assert_eq!(told(&format!("{deep}umount -R /a")), gone);
        assert_eq!(told(&format!("{deep}umount -l /a")), gone);
        assert_eq!(told(&format!("{deep}umount /b")), ["/a", "/a/b"]);
        // At a link, and by what the script has made out of it.
        let little = with_script("mount /dev/a /data\numount /home");
        little.tools().dir("/home", 0o755).link("/data", "home");
        let all = at_boot(&little.tree, &Startup::read(&little.tree));
        assert!(all[0].for_a_while, "{all:?}");
        let each = "for d in /dev/sd*1; do mount $d /a || continue; cp /a/x /run; umount $d; done";
        assert_eq!(told(each), ["/a for a while"]);
        // It is somewhere else now, and from there it goes, too.
        let moved = "mount /dev/a /a\nmount --move /a /b";
        assert_eq!(told(moved), ["/a for a while", "/b"]);
        let both = ["/a for a while", "/b for a while"];
        assert_eq!(told(&format!("{moved}\numount /b")), both);
    }

    /// A script looks for a partition by what it is called, and goes on where it
    /// has found it: what it mounts then has the name that is only known then.
    #[test]
    fn a_name_that_a_loop_looks_for_is_not_an_empty_one() {
        let told = |lines: &str| -> Vec<String> {
            let little = with_script(lines);
            little.tools();
            let all = at_boot(&little.tree, &Startup::read(&little.tree)).into_iter();
            all.map(|one| format!("{} {}", one.source, one.at))
                .collect()
        };
        let tries =
            "i=0; while [ $i -lt 9 ]; do\nfor u in /sys/class/block/*; do\nn=$(basename $u)\n\
                     grep -q data $u/uevent && break 2\ndone\nn=; i=$((i + 1)); sleep 1\ndone\n\
                     mount -t ext4 \"/dev/$n\" /srv";
        assert_eq!(told(tries), ["/dev/$(basename $u) /srv"]);
        // Nothing else says that there is something for it; and here it is there.
        assert_eq!(told("n=; mount \"/dev/$n\" /srv"), ["/dev/ /srv"]);
        let shown = "mount --bind /dev/ /srv/dev; mount /dev/a /srv/dev";
        assert_eq!(told(shown), ["/dev/ /srv/dev", "/dev/a /srv/dev"]);
    }

    /// The condition a command was run by is known again where the same command
    /// stands in it.
    #[test]
    fn a_condition_says_whether_a_mount_has_worked() {
        let one = |line: &str| {
            let little = with_script(line);
            little.tools();
            let startup = Startup::read(&little.tree);
            let mut all = startup.started.iter();
            let is_it = |one: &&Started| one.words.iter().any(|word| name(word) == b"mount");
            all.find(is_it).cloned().unwrap()
        };
        let plain = one("mount -t vfat -o ro /dev/$(cat /run/x) /mnt");
        for (says, worked) in [
            (
                "only where `mount -t vfat -o ro \"$d\" /mnt 2>/dev/null` succeeds",
                Some(true),
            ),
            (
                "only where `mount -t vfat -o ro \"/dev/$(cat /run/x)\" /mnt` succeeds",
                Some(true),
            ),
            (
                "only where `mount -t vfat -o ro $d /mnt 2> /dev/null` fails",
                Some(false),
            ),
            (
                "only where `! mount -t vfat -o ro $d /mnt` fails",
                Some(true),
            ),
            (
                "only where `mount -t vfat -o ro,nosuid,nodev,noe…` succeeds",
                None,
            ),
            (
                "only where `mount -t vfat -o ro \"$a_device_with_a_long_na…` succeeds",
                Some(true),
            ),
            (
                "only where `mount -t vfat -o ro \"$d\" /srv` succeeds",
                None,
            ),
            (
                "only where `mount -t vfat -o ro $d /mnt && [ -e /mnt/x ]` succeeds",
                None,
            ),
            ("only where `mount $d` succeeds", Some(true)),
            ("only where `$a $b $c` succeeds", None),
            ("only where `cat /mnt` succeeds", None),
            ("only where `$1` is `mount`", None),
        ] {
            assert_eq!(has_worked(says, &plain), worked, "{says}");
        }
        let open = one("mount /dev/$(cat /run/x) /mnt");
        assert_eq!(
            has_worked("only where `$a $b $c` succeeds", &open),
            Some(true)
        );
    }

    /// `-t $kind` where the script has emptied that: the option behind it is
    /// taken for a kind, and nothing is mounted.
    #[test]
    fn a_mount_without_its_kind_is_none() {
        let words = |text: &str| -> Vec<Vec<u8>> {
            let words = text.split(' ').map(|word| word.as_bytes().to_vec());
            words.collect()
        };
        for (line, is_one) in [
            ("mount -t -onodev,nosuid sysfs /sys", false),
            ("mount -t sysfs -onodev,nosuid sysfs /sys", true),
            ("mount -onodev,nosuid sysfs /sys", true),
        ] {
            assert_eq!(command(&words(line), b"").is_some(), is_one, "{line}");
        }
    }

    #[test]
    fn what_is_mounted_comes_in_the_order_it_is_mounted_in() {
        let little = with_script("mount -t tmpfs a /a\nmount -a\nmount --bind /c/x /a/x");
        little.file("/etc/fstab", 0o644, "c /c ext4\nd /d ext4 noauto\n");
        assert_eq!(
            told(&little),
            [
                "a /a tmpfs ",
                "c /c ext4 ",
                "d /d ext4 noauto",
                "/c/x /a/x  bind"
            ]
        );
        assert_eq!(
            at_boot(&little.tree, &Startup::read(&little.tree))[1].by,
            "/etc/fstab"
        );
        // Nothing was found that would mount them: they are told all the same.
        let little = with_script("");
        little.file("/etc/fstab", 0o644, "/data/etc /etc none bind\n");
        assert_eq!(told(&little), ["/data/etc /etc none bind"]);
    }

    fn with_units() -> Little {
        let little = Little::new();
        let units = "/usr/lib/systemd/system";
        for (name, says) in [
            ("basic.target", "[Unit]\nRequires=sysinit.target\n"),
            ("sysinit.target", "[Unit]\nWants=local-fs.target\n"),
            ("local-fs.target", "[Unit]\n"),
            ("multi-user.target", "[Unit]\nRequires=basic.target\n"),
        ] {
            little.file(&format!("{units}/{name}"), 0o644, says);
        }
        little
            .link(&format!("{units}/default.target"), "multi-user.target")
            .file("/usr/lib/systemd/systemd", 0o755, "")
            .link("/sbin/init", "/usr/lib/systemd/systemd");
        little
    }

    #[test]
    fn a_unit_counts_when_something_starts_it() {
        let little = with_units();
        let etc = "[Mount]\nWhat=/var/site\nWhere=/etc\nType=none\nOptions=bind\n";
        little.file("/etc/systemd/system/etc.mount", 0o644, etc);
        assert_eq!(told(&little), [""; 0]);
        let wants = "/etc/systemd/system/local-fs.target.wants";
        little.link(&format!("{wants}/etc.mount"), "../etc.mount");
        assert_eq!(told(&little), ["/var/site /etc none bind"]);
        assert_eq!(
            at_boot(&little.tree, &Startup::read(&little.tree))[0].by,
            "/etc/systemd/system/etc.mount"
        );
        // What it is made from has to be there first, whatever comes first in
        // the file.
        little.file("/etc/fstab", 0o644, "x /var/site ext4\nLABEL=v /var ext4\n");
        assert_eq!(
            told(&little),
            [
                "LABEL=v /var ext4 ",
                "x /var/site ext4 ",
                "/var/site /etc none bind"
            ]
        );
        // The administrator's unit counts before the fstab, that one before a
        // package's.
        little.file("/etc/fstab", 0o644, "other /etc ext4\n");
        assert_eq!(told(&little), ["/var/site /etc none bind"]);
        little.remove("/etc/systemd/system/etc.mount").file(
            "/usr/lib/systemd/system/etc.mount",
            0o644,
            etc,
        );
        assert_eq!(told(&little), ["other /etc ext4 "]);
        little.remove("/etc/fstab");
        assert_eq!(told(&little), ["/var/site /etc none bind"]);
        // Switched off.
        little.link("/etc/systemd/system/etc.mount", "/dev/null");
        assert_eq!(told(&little), [""; 0]);
        // Mounted as soon as somebody looks.
        little
            .remove("/etc/systemd/system/etc.mount")
            .remove(&format!("{wants}/etc.mount"))
            .file(
                "/etc/systemd/system/etc.automount",
                0o644,
                "[Automount]\nWhere=/etc\n",
            )
            .link(&format!("{wants}/etc.automount"), "../etc.automount");
        assert_eq!(told(&little), ["/var/site /etc none bind"]);
        // Because a service needs it.
        little
            .remove(&format!("{wants}/etc.automount"))
            .file(
                "/etc/systemd/system/a.service",
                0o644,
                "[Unit]\nRequiresMountsFor=/etc/app\n[Service]\nExecStart=/bin/a\n",
            )
            .link(&format!("{wants}/a.service"), "../a.service");
        assert_eq!(told(&little), ["/var/site /etc none bind"]);
    }

    #[test]
    fn a_name_that_is_no_text_is_left_out_and_told() {
        let little = Little::new();
        little.file("/etc/fstab", 0o644, b"a /ok ext4\nb /\xff ext4\n");
        assert_eq!(told(&little), ["a /ok ext4 "]);
        let mounts = Mounts::read(&little.tree, &Startup::read(&little.tree));
        assert!(
            mounts.unseen[0].contains("`/etc/fstab`"),
            "{:?}",
            mounts.unseen
        );
    }

    /// A script that lays other rules for encryption over the usual ones, but
    /// only when the kernel is told `fips=1`; and one that mounts something of
    /// its own where nothing of the disk is.
    /// Yocto's `read-only-rootfs-hook.sh`, and others that lay something new over
    /// a directory, or a copy of it: everybody finds the same there.
    /// `$(mktemp -d)/boot` is somewhere, and not `/boot`; and what is mounted
    /// there is not nothing.
    #[test]
    fn a_place_that_a_command_puts_out_is_known_only_then() {
        let said = |lines: &str| {
            let little = crate::rules::tests::good();
            little.tools();
            little.file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{lines}\n"));
            let startup = Startup::read(&little.tree);
            let all = Mounts::read(&little.tree, &startup);
            let own = all
                .mounts
                .iter()
                .filter(|mount| mount.by == b"/etc/init.d/rcS");
            let own = own.map(|mount| format!("{} at {}", text(&mount.source), text(&mount.at)));
            (own.collect::<Vec<_>>(), all.unseen.join("; "))
        };
        let nowhere =
            "`/etc/init.d/rcS` mounts something at a place that is only known once it runs";
        // A directory that was only made for it covers nothing.
        for lines in [
            "mount --bind /srv \"$(mktemp -d)/boot\"",
            "d=`mktemp -dt x.XXXX`; mount -o ro /dev/vda1 $d/",
            // And what is mounted nowhere stays where it is.
            "mount --move /srv /home",
        ] {
            assert_eq!(said(lines), (vec![], String::new()), "{lines}");
        }
        for lines in [
            "mount --move /run/x /home",
            "at=$(sed -n 1p /run/x)\nmount --bind /srv \"$at/boot\"",
            "f() { mount --bind /srv \"$1/boot\"; }\nf \"`cat /run/x`\"",
        ] {
            let (own, unseen) = said(lines);
            assert_eq!(own, [""; 0], "{lines}");
            assert!(unseen.contains(nowhere), "{lines}: {unseen}");
        }
        let (own, _) = said("mount --bind \"$(cat /run/x)\" /boot");
        assert_eq!(own, ["$(cat /run/x) at /boot"]);
    }

    /// A script can ask for a word and mount something all the same. Where the
    /// words are known, what it mounts without one is told apart from the rest.
    #[test]
    fn what_a_script_mounts_without_its_word_is_mounted() {
        let said = |lines: &str, words: &str| {
            let little = crate::rules::tests::good();
            little.tools();
            little
                .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{lines}\n"))
                .file(
                    "/boot/extlinux/extlinux.conf",
                    0o644,
                    format!(
                        "default a\nlabel a\n linux /vmlinuz\n append root=/dev/vda1 {words}\n"
                    ),
                );
            let startup = Startup::read(&little.tree);
            let all = Mounts::read(&little.tree, &startup);
            let own = all
                .mounts
                .iter()
                .filter(|mount| mount.by == b"/etc/init.d/rcS");
            let own = own.map(|mount| text(&mount.at)).collect::<Vec<_>>();
            (own, all.unseen.join("; "))
        };
        const MOUNT: &str = "mount /dev/vda2 /data";
        let none = [""; 0];
        let asks = format!("grep -q data=no /proc/cmdline || {MOUNT}");
        assert_eq!(
            said(&asks, "quiet"),
            (vec!["/data".to_string()], String::new())
        );
        assert_eq!(said(&asks, "data=no").0, none);
        let waits = format!("grep -q data=yes /proc/cmdline && {MOUNT}");
        assert_eq!(said(&waits, "quiet"), (Vec::new(), String::new()));
        assert_eq!(said(&waits, "data=yes").0, ["/data"]);
        // Nobody follows what `awk` makes of them.
        let lost = format!("[ \"$(awk '/data=yes/' /proc/cmdline)\" ] && {MOUNT}");
        let (own, unseen) = said(&lost, "quiet");
        assert_eq!(own, none);
        assert!(
            unseen.contains("only when the kernel is told a word"),
            "{unseen}"
        );
    }

    #[test]
    fn what_shows_the_same_in_its_place_is_no_other_mount() {
        const RCS: &str = "/etc/init.d/rcS";
        let at = |lines: &str| {
            let little = crate::rules::tests::good();
            little
                .file(
                    "/etc/fstab",
                    0o644,
                    "tmpfs /var/volatile tmpfs defaults 0 0\n/dev/sdb1 /data ext4 defaults 0 0\n",
                )
                .file("/var/lib/x/y", 0o644, "x")
                .dir("/var/volatile", 0o755)
                .dir("/data", 0o755)
                .file(RCS, 0o755, format!("#!/bin/sh\nmount -a\n{lines}\n"));
            little.tools();
            let startup = Startup::read(&little.tree);
            let all = at_boot(&little.tree, &startup).into_iter();
            let by_script = all.filter(|mount| mount.by == RCS);
            by_script.map(|mount| mount.at).collect::<Vec<String>>()
        };
        const OVER: &str = "mount -t overlay overlay -olowerdir=/var/lib,upperdir=UP,workdir=/var/volatile/.work /var/lib";
        let none: [&str; 0] = [];
        let hook = format!(
            "if [ `ro /var/lib` = yes ]; then\n mkdir -p /var/volatile/lib /var/volatile/.work\n \
             if ! {}; then\n  cp -a /var/lib/* /var/volatile/lib\n  \
             mount --bind /var/volatile/lib /var/lib\n fi\nfi",
            OVER.replace("UP", "/var/volatile/lib")
        );
        assert_eq!(at(&hook), none);
        assert_eq!(at(&OVER.replace("UP", "/run/upper")), none);
        for copy in [
            "cp -a /var/lib/. /run/lib",
            "cp -dpR /var/lib /run",
            "cp -a /var/lib /run/lib",
        ] {
            let lines = format!("{copy}\nmount --bind /run/lib /var/lib");
            assert_eq!(at(&lines), none, "{copy}");
        }
        // What is new there stands on another disk, or nobody copied anything.
        assert_eq!(at(&OVER.replace("UP", "/data/upper")), ["/var/lib"]);
        for lines in [
            "mkdir -p /run/lib\nmount --bind /run/lib /var/lib",
            "cp /var/lib/a /run/lib\nmount --bind /run/lib /var/lib",
            "cp -a /srv/lib/* /run/lib\nmount --bind /run/lib /var/lib",
        ] {
            assert_eq!(at(lines), ["/var/lib"], "{lines}");
        }
        // Another directory than the one below it.
        let other = OVER.replace("lowerdir=/var/lib", "lowerdir=/usr/share/lib");
        assert_eq!(at(&other.replace("UP", "/run/upper")), ["/var/lib"]);
    }

    #[test]
    fn a_mount_that_waits_for_a_word_is_said() {
        let script = "/usr/libexec/overlay";
        let system = |line: &str| {
            let little = with_script(script);
            little.file("/usr/share/policies/strict", 0o644, "").file(
                script,
                0o755,
                "#!/bin/sh\n[ \"$(cat /proc/sys/crypto/fips_enabled)\" = 1 ] || exit 0\n\
                     mount -t virtiofs config /run/agent/.mnt\n\
                     mount -o bind /usr/share/policies /etc/policies\n",
            );
            if !line.is_empty() {
                let text = format!("linux /vmlinuz {line}\n");
                little.file("/boot/grub/grub.cfg", 0o644, text);
            }
            let mounts = Mounts::read(&little.tree, &Startup::read(&little.tree));
            let places: Vec<String> = mounts.mounts.iter().map(|mount| text(&mount.at)).collect();
            (places, mounts.unseen.join("\n"))
        };
        assert_eq!(system("root=/dev/a fips=1").0, ["/etc/policies"]);
        // Without the word the file has a zero in it: the script ends there.
        assert_eq!(system("root=/dev/a quiet"), (Vec::new(), String::new()));
        let (places, unseen) = system("");
        assert!(places.is_empty(), "{places:?}");
        assert!(
            unseen.contains(script) && unseen.contains("is not known"),
            "{unseen}"
        );
        assert!(!unseen.contains("/run"), "{unseen}");
    }

    /// `/usr` is there before the first program, and what else the line has
    /// goes with the fstab.
    #[test]
    fn the_kernels_line_mounts_too() {
        let system = |line: &str| {
            let little = with_units();
            little.file("/etc/fstab", 0o644, "/dev/a / ext4 rw 0 1\n");
            little.file(
                "/boot/grub/grub.cfg",
                0o644,
                format!("linux /vmlinuz root=/dev/a {line}\n"),
            );
            let one = |mount: BootMount| {
                let options = mount.options.join(",");
                format!("{} {} {} {options}", mount.source, mount.at, mount.kind)
            };
            let all: Vec<String> = at_boot(&little.tree, &Startup::read(&little.tree))
                .into_iter()
                .map(one)
                .collect();
            all
        };
        let plain = system("quiet");
        let own = |line: &str| -> Vec<String> {
            let all = system(line).into_iter();
            all.filter(|one| !plain.contains(one)).collect()
        };
        assert_eq!(
            own("mount.usr=UUID=1 mount.usrfstype=squashfs mount.usrflags=ro,x"),
            ["UUID=1 /usr squashfs ro,x"]
        );
        assert_eq!(own("mount.usr=/dev/b"), ["/dev/b /usr auto "]);
        assert_eq!(
            own("usr=PARTUUID=1-2 usrfstype=btrfs usrflags=ro"),
            ["PARTUUID=1-2 /usr btrfs ro"]
        );
        assert_eq!(
            own("mount.usr=/dev/mapper/usr verity.usr=PARTUUID=1-2 mount.usrflags=ro"),
            ["PARTUUID=1-2 /usr auto ro"]
        );
        assert_eq!(
            own("systemd.mount-extra=/dev/b:/srv:ext4:rw,noatime systemd.mount-extra=LABEL=x:/opt"),
            ["/dev/b /srv ext4 rw,noatime", "LABEL=x /opt auto "]
        );
        assert_eq!(
            own("systemd.volatile=state"),
            ["tmpfs /var tmpfs mode=0755"]
        );
        let hash = "0123456789ABCDEF0123456789abcdef00000000000000000000000000000000";
        assert_eq!(
            own(&format!("usrhash={hash} mount.usrflags=ro")),
            ["PARTUUID=01234567-89ab-cdef-0123-456789abcdef /usr auto ro"]
        );
        assert_eq!(
            own(&format!(
                "mount.usr=/dev/mapper/usr usrhash={hash} systemd.verity_usr_data=/dev/b"
            )),
            ["/dev/b /usr auto "]
        );
        assert_eq!(
            own("rd.systemd.mount_extra=/dev/b:/sysroot/srv:ext4"),
            ["/dev/b /srv ext4 "]
        );
        assert!(system("fstab=no")
            .iter()
            .all(|one| !one.starts_with("/dev/a ")));
        // For the initial memory disk only, or nothing that says where.
        for line in [
            "rd.systemd.mount-extra=/dev/b:/srv",
            "usrhash=short",
            "mount.usr=gpt-auto",
            "systemd.mount-extra=/dev/b",
            "-- mount.usr=/dev/b",
        ] {
            assert!(own(line).is_empty(), "{line}");
        }
    }
}
