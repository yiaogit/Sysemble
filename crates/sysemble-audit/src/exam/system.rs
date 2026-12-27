//! What the exam has to know of a system before it can put a defect into it
//! that really is one there: read by a few lines of its own.

use std::collections::BTreeSet;

use super::ground::{Directory, Ground};
use crate::elf::{Elf, OnDisk, AARCH64, ARM, MAGIC, RISCV, X86_64};
use crate::look::Look;
use crate::system::Arch;
use crate::text::shown;
use crate::tree::{join, name, within, Found, Tree};

const MOST: u64 = 16 << 20;

pub(super) struct Account {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
}

/// The program the kernel starts.
pub(super) struct First {
    /// As the kernel is told, or where it looks.
    pub path: Vec<u8>,
    /// The file that leads to.
    pub real: Vec<u8>,
    pub goes_on: GoesOn,
}

/// What the first program goes on with, by which of the known ones it is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GoesOn {
    /// The units of systemd.
    Units,
    /// An inittab without numbers, and without one a script of a fixed name.
    Busybox,
    /// Such an inittab, and the scripts of OpenWrt.
    Procd,
    /// An inittab with a number for each state of the system.
    SystemV,
    OpenRc,
    Runit,
    S6,
    Dinit,
    Finit,
    Upstart,
    /// What stands in it: it is a script itself.
    Script,
    NotKnown,
}

pub(super) struct System {
    /// Those in `/etc/passwd`; `None` without such a file.
    pub accounts: Option<Vec<Account>>,
    /// The numbers in `/etc/group`; `None` without such a file.
    pub groups: Option<Vec<u32>>,
    /// The first and the last number of each range that somebody may use for his
    /// containers.
    lent: Vec<(u32, u32)>,
    /// Why a number that no account here has can be somebody's all the same.
    pub others_have_numbers: Option<String>,
    pub first: Option<First>,
    /// The processor: as declared, or that of the first program, for it runs.
    /// With 64 bits or not.
    pub machine: Option<(u16, bool)>,
    /// Its programs have the bytes of a number in the order of the great.
    pub big_endian: bool,
    /// The kernel was built so that it runs no program with 32 bits.
    pub no_small_ones: bool,
    /// One program more for another processor leaves no doubt which of them is
    /// the system's.
    pub no_doubt: bool,
    /// What brings a program with libraries into memory here.
    pub interpreter: Option<String>,
    /// The directory it finds the C library in, and others without being told.
    pub libraries: Option<String>,
    /// Where systemd ends: the target's name.
    pub target: Option<String>,
    /// The services that are started, by their names without an ending.
    pub services: BTreeSet<String>,
    /// The directory a supervisor goes through, with one for each service.
    pub services_in: Option<String>,
}

impl System {
    pub fn of(tree: &Tree, look: &Look<'_>, ground: &Ground) -> System {
        let first = first(tree);
        let goes_on = first.as_ref().map_or(GoesOn::NotKnown, |one| one.goes_on);
        let program = some_program(tree, first.as_ref());
        let declared = look.system.and_then(|system| system.arch);
        let own = program.as_ref().map(|elf| (elf.machine, elf.wide));
        let machine = declared.map(declared_machine).or(own);
        let big_endian = program.as_ref().is_some_and(|elf| elf.big_endian);
        let interpreter = program.and_then(|elf| elf.interpreter);
        let interpreter = interpreter.map(|path| shown(&path));
        System {
            accounts: lines(tree, b"/etc/passwd").map(|lines| {
                let account = |line: &Vec<String>| {
                    Some(Account {
                        name: line.first()?.clone(),
                        uid: line.get(2)?.parse().ok()?,
                        gid: line.get(3)?.parse().ok()?,
                        home: line.get(5).cloned().unwrap_or_default(),
                    })
                };
                lines.iter().filter_map(account).collect()
            }),
            groups: lines(tree, b"/etc/group").map(|lines| {
                let number = |line: &Vec<String>| line.get(2)?.parse().ok();
                lines.iter().filter_map(number).collect()
            }),
            lent: lent(tree),
            others_have_numbers: others_have_numbers(tree),
            first,
            target: target(tree),
            services: services(tree, goes_on),
            services_in: services_in(tree, ground, goes_on),
            machine,
            big_endian,
            no_small_ones: no_small_ones(tree),
            no_doubt: declared.is_some() || machine.is_some_and(|own| says_so(tree, own.0)),
            libraries: interpreter
                .as_deref()
                .and_then(|loader| libraries(tree, ground, loader)),
            interpreter,
        }
    }

    /// A processor that this system's does not run programs for.
    pub fn another(&self) -> u16 {
        match self.machine {
            Some((AARCH64 | ARM, _)) => X86_64,
            _ => AARCH64,
        }
    }

    pub fn all_accounts(&self) -> &[Account] {
        self.accounts.as_deref().unwrap_or_default()
    }

    /// Somebody who is not root.
    pub fn other(&self) -> u32 {
        let mut all = self.all_accounts().iter();
        all.find(|one| one.uid != 0).map_or(1, |one| one.uid)
    }

    /// A number that no account and no group has, and that nobody may use.
    pub fn free_number(&self, from: u32) -> u32 {
        let accounts = self.all_accounts();
        let groups = self.groups.as_deref().unwrap_or_default();
        let is_lent = |number: &u32| {
            let mut ranges = self.lent.iter();
            ranges.any(|(first, last)| (first..=last).contains(&number))
        };
        (from..)
            .find(|number| {
                !groups.contains(number)
                    && !is_lent(number)
                    && !accounts
                        .iter()
                        .any(|a| a.uid == *number || a.gid == *number)
            })
            .unwrap_or(from)
    }
}

/// The settings the kernels were built with speak of the two options for it, and
/// none has one of them.
fn no_small_ones(tree: &Tree) -> bool {
    let options = ["CONFIG_COMPAT", "CONFIG_IA32_EMULATION"];
    let mut names = tree.list(b"/boot");
    names.retain(|name| name.starts_with(b"config-"));
    let mut configs =
        names
            .iter()
            .filter_map(|name| match tree.read(&join(b"/boot", name), MOST) {
                Found::There(text) => Some(String::from_utf8_lossy(&text).into_owned()),
                _ => None,
            });
    let has = |text: String| {
        let is_on = |line: &str| options.iter().any(|one| line == format!("{one}=y"));
        text.lines().any(is_on)
    };
    let first = configs.next().map(has);
    first == Some(false) && !configs.any(has)
}

/// `dev:100000:65536`: whom, from where on, and how many.
fn lent(tree: &Tree) -> Vec<(u32, u32)> {
    let files = [&b"/etc/subuid"[..], b"/etc/subgid"];
    let lines = files.into_iter().filter_map(|file| lines(tree, file));
    let one = |line: Vec<String>| {
        let first: u32 = line.get(1)?.parse().ok()?;
        let count: u32 = line.get(2)?.parse().ok()?;
        Some((first, first.checked_add(count.checked_sub(1)?)?))
    };
    lines.flatten().filter_map(one).collect()
}

/// Whether somebody can be asked there. The C library asks each source by a
/// library that is called like it. Those for a domain ask a program, and one of
/// these gives up without settings (`sssd.conf(5)`).
fn has_somebody_to_ask(tree: &Tree, source: &str) -> bool {
    let is_any = |pattern: String| {
        let found = tree.glob(pattern.as_bytes(), &mut Vec::new());
        !found.is_empty()
    };
    let places = [
        "/lib",
        "/lib64",
        "/usr/lib",
        "/usr/lib64",
        "/lib/*",
        "/usr/lib/*",
    ];
    let mut libraries = places
        .map(|at| format!("{at}/libnss_{source}.so.2"))
        .into_iter();
    let settings = ["/etc/sssd/sssd.conf", "/etc/sssd/conf.d/*.conf"];
    let has_settings = || settings.iter().any(|one| is_any(one.to_string()));
    // Where programs are, and below which directories they can be.
    let has_a_program = |called: &str| {
        let mut places = [
            "/usr/sbin",
            "/usr/bin",
            "/sbin",
            "/usr/libexec",
            "/usr/local/*",
        ]
        .iter();
        places.any(|at| is_any(format!("{at}/{called}")))
    };
    libraries.any(is_any)
        && match source {
            "sss" => has_a_program("sssd") && has_settings(),
            "winbind" => has_a_program("winbindd"),
            _ => true,
        }
}

/// What the C library is told of whom to ask. It looks in the second place where
/// the first has no such file, as the one of openSUSE does.
pub(super) fn whom_to_ask(tree: &Tree) -> String {
    let places = ["/etc/nsswitch.conf", "/usr/etc/nsswitch.conf"];
    let text = |path: &&str| match tree.read(path.as_bytes(), MOST) {
        Found::There(text) => Some(String::from_utf8_lossy(&text).into_owned()),
        _ => None,
    };
    places.iter().find_map(text).unwrap_or_default()
}

/// The accounts of a domain have numbers that stand on no disk of it.
fn others_have_numbers(tree: &Tree) -> Option<String> {
    const FILES: &[&str] = &["altfiles", "compat", "extrausers", "files", "systemd"];
    for line in whom_to_ask(tree).lines() {
        let line = line.split('#').next().unwrap_or_default();
        let sources = ["passwd:", "group:"]
            .iter()
            .find_map(|what| line.trim().strip_prefix(what));
        let mut sources = sources.unwrap_or_default().split_whitespace();
        let is_one = |word: &&str| word.starts_with(|c: char| c.is_alphanumeric());
        let other = sources.find(|word| {
            let is_other = is_one(word) && !FILES.contains(word) && !word.contains('=');
            is_other && has_somebody_to_ask(tree, word)
        });
        if let Some(other) = other {
            return Some(format!(
                "`{other}` has accounts too, and which numbers is not on the disk"
            ));
        }
    }
    let records = [
        "/etc/userdb",
        "/run/userdb",
        "/usr/lib/userdb",
        "/usr/local/lib/userdb",
        "/var/lib/systemd/home",
    ];
    let mut records = records
        .iter()
        .filter(|place| !tree.list(place.as_bytes()).is_empty());
    let place = records.next()?;
    Some(format!(
        "`{place}` has accounts too, and nobody here reads which numbers they have"
    ))
}

/// Where the disk is covered once the system runs: the kernel's own places, what
/// is emptied at every start, and wherever something in memory is mounted. What
/// the disk has there nobody gets to, and nothing starts it.
pub(super) fn covered(tree: &Tree, told: &[String]) -> Vec<Vec<u8>> {
    let always = ["/proc", "/sys", "/dev", "/run", "/tmp"];
    let mut found: Vec<Vec<u8>> = always.iter().map(|at| at.as_bytes().to_vec()).collect();
    let volatile = |word: &String| word.starts_with("systemd.volatile=") && !word.ends_with("=no");
    if told.iter().any(volatile) {
        found.push(b"/var".to_vec());
    }
    let text = |path: &[u8]| match tree.read(path, MOST) {
        Found::There(text) => String::from_utf8_lossy(&text).into_owned(),
        _ => String::new(),
    };
    let in_memory = |word: &str| ["tmpfs", "ramfs"].contains(&word);
    for line in text(b"/etc/fstab").lines().map(str::trim) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if let [source, at, kind, ..] = fields[..] {
            if !source.starts_with('#') && in_memory(kind) {
                found.push(at.as_bytes().to_vec());
            }
        }
    }
    let inside = |place: &str| -> Vec<Vec<u8>> {
        let names = tree.list(place.as_bytes()).into_iter();
        names.map(|name| join(place.as_bytes(), &name)).collect()
    };
    let units = UNITS.iter().flat_map(|place| inside(place));
    for unit in units.filter(|path| path.ends_with(b".mount")) {
        let says = text(&unit);
        let value = |key: &str| {
            let mut lines = says.lines().filter_map(|line| line.split_once('='));
            let value = lines.find(|(name, _)| name.trim() == key);
            value.map(|(_, value)| value.trim().to_string())
        };
        if let (Some(at), Some(kind)) = (value("Where"), value("Type")) {
            found.extend(in_memory(&kind).then(|| at.into_bytes()));
        }
    }
    found.extend(by_scripts(tree).into_iter().map(String::into_bytes));
    let real = |at: Vec<u8>| tree.directory(&at).unwrap_or(at);
    found.into_iter().map(real).collect()
}

/// Where the scripts of a start mount something, as far as a line says it:
/// `mount -t tmpfs -o size=1m none /var`, or `"tmpfs /dev/shm 1777"` in a list of
/// OpenRC's. A place more than is meant does no harm.
pub(super) fn by_scripts(tree: &Tree) -> BTreeSet<String> {
    let inside = |place: &&str| -> Vec<Vec<u8>> {
        let names = tree.list(place.as_bytes()).into_iter();
        names.map(|name| join(place.as_bytes(), &name)).collect()
    };
    let scripts = ["/etc/init.d", "/etc/rc.d", "/lib/preinit"];
    let mut scripts: Vec<Vec<u8>> = scripts.iter().flat_map(inside).collect();
    let others = [
        "/etc/inittab",
        "/etc/preinit",
        "/etc/rc.local",
        "/sbin/init",
    ];
    scripts.extend(others.iter().map(|path| path.as_bytes().to_vec()));
    let mut found = BTreeSet::new();
    for script in scripts {
        let small = tree
            .stat(&script)
            .is_some_and(|(_, meta)| meta.size < 1 << 20);
        let Some(Found::There(says)) = small.then(|| tree.read(&script, MOST)) else {
            continue;
        };
        let says = String::from_utf8_lossy(&says);
        for line in says
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
        {
            let is_between = |c: char| c.is_whitespace() || ":;\"'".contains(c);
            let words = || line.split(is_between);
            if words().any(|word| ["tmpfs", "ramfs"].contains(&word)) {
                let places = words().filter(|word| word.starts_with('/') && word.len() > 1);
                let places = places.filter(|word| !word.ends_with("mount"));
                found.extend(places.map(str::to_string));
            }
        }
    }
    found
}

/// What a library here is linked with itself, by what loads it.
pub(super) fn c_library(loader: &str) -> String {
    match loader.rsplit_once("/ld-musl-") {
        Some((_, arch)) => format!("libc.musl-{arch}"),
        None => "libc.so.6".to_string(),
    }
}

fn libraries(tree: &Tree, ground: &Ground, loader: &str) -> Option<String> {
    let called = c_library(loader);
    let mut places = ground.directories.iter().filter(|one| {
        let path = &one.path[..];
        let begins = ["/lib", "/lib64", "/usr/lib", "/usr/lib64"];
        let deep = path.iter().filter(|b| **b == b'/').count();
        deep <= 3 && begins.iter().any(|place| within(path, place.as_bytes()))
    });
    let has_it = |one: &&Directory| tree.entry(&join(&one.path, called.as_bytes())).is_ok();
    places.find(has_it).map(|one| shown(&one.path))
}

/// The fields of a file with one line for each account or group.
fn lines(tree: &Tree, path: &[u8]) -> Option<Vec<Vec<String>>> {
    let Found::There(bytes) = tree.read(path, MOST) else {
        return None;
    };
    let fields = |line: &[u8]| line.split(|b| *b == b':').map(shown).collect();
    let lines = bytes.split(|b| *b == b'\n').filter(|line| !line.is_empty());
    Some(lines.map(fields).collect())
}

fn declared_machine(arch: Arch) -> (u16, bool) {
    match arch {
        Arch::X86_64 => (X86_64, true),
        Arch::Aarch64 => (AARCH64, true),
        Arch::Armv7 => (ARM, false),
        Arch::Riscv64 => (RISCV, true),
    }
}

/// What a boot loader tells the kernel comes first, then the places where the
/// kernel looks by itself.
fn first(tree: &Tree) -> Option<First> {
    let told = [
        ("/etc/kernel", "cmdline"),
        ("/boot/loader/entries", ".conf"),
        ("/boot/efi/loader/entries", ".conf"),
        ("/boot/grub", "grub.cfg"),
        ("/boot/grub2", "grub.cfg"),
        ("/boot/extlinux", "extlinux.conf"),
        ("/boot/syslinux", "syslinux.cfg"),
        ("/boot", "cmdline.txt"),
        ("/boot/firmware", "cmdline.txt"),
    ];
    let by_a_loader = told.iter().find_map(|(directory, end)| {
        let directory = directory.as_bytes();
        let mut files = tree.list(directory);
        files.retain(|file| file.ends_with(end.as_bytes()) && !file.starts_with(b"."));
        files.iter().find_map(|file| {
            let Found::There(bytes) = tree.read(&join(directory, file), MOST) else {
                return None;
            };
            let between = |b: &u8| b.is_ascii_whitespace() || matches!(b, b'"' | b'\'');
            let mut words = bytes.split(between);
            let word = words.find(|word| word.starts_with(b"init=/"))?;
            Some(word[b"init=".len()..].to_vec())
        })
    });
    let is_there = |path: &Vec<u8>| tree.place(path).is_ok_and(|p| tree.entry(&p).is_ok());
    let usual = ["/sbin/init", "/etc/init", "/bin/init", "/init"];
    let mut usual = usual.iter().map(|path| path.as_bytes().to_vec());
    let path = by_a_loader.or_else(|| usual.find(is_there))?;
    let (real, meta) = tree.stat(&path)?;
    let goes_on = goes_on(tree, &real);
    meta.starts().then_some(First {
        path,
        real,
        goes_on,
    })
}

/// By the name of the program, and where it is only called `init` by a word that
/// only that one has in it: the first in this order, for some of them read an
/// inittab, too.
fn goes_on(tree: &Tree, real: &[u8]) -> GoesOn {
    const PROCD: &[u8] = b"/sbin/procd";
    const BY_NAME: &[(&str, GoesOn)] = &[
        ("systemd", GoesOn::Units),
        ("busybox", GoesOn::Busybox),
        ("procd", GoesOn::Procd),
        ("sysvinit", GoesOn::SystemV),
        ("openrc-init", GoesOn::OpenRc),
        ("runit", GoesOn::Runit),
        ("runit-init", GoesOn::Runit),
        ("s6-svscan", GoesOn::S6),
        ("s6-linux-init", GoesOn::S6),
        ("dinit", GoesOn::Dinit),
        ("finit", GoesOn::Finit),
        ("upstart", GoesOn::Upstart),
    ];
    const BY_WORD: &[(&str, GoesOn)] = &[
        ("BusyBox v", GoesOn::Busybox),
        // It only prepares something, and starts the one that goes on.
        ("/sbin/procd", GoesOn::Procd),
        ("/etc/finit", GoesOn::Finit),
        ("upstart", GoesOn::Upstart),
        ("/etc/runit/", GoesOn::Runit),
        ("/etc/dinit.d", GoesOn::Dinit),
        ("/etc/inittab", GoesOn::SystemV),
    ];
    let is_named = |(called, _): &&(&str, GoesOn)| name(real) == called.as_bytes();
    let known = BY_NAME.iter().find(is_named).map(|(_, goes_on)| *goes_on);
    let text = match tree.read(real, 4 * MOST) {
        Found::There(text) => text,
        _ => Vec::new(),
    };
    let has = |word: &str| {
        let word = word.as_bytes();
        text.windows(word.len()).any(|part| part == word)
    };
    match known {
        Some(known) => known,
        // s6-overlay's says so in its first lines.
        None if text.starts_with(b"#!") && has("s6-overlay") => GoesOn::S6,
        None if text.starts_with(b"#!") => GoesOn::Script,
        None => {
            let by_word = BY_WORD.iter().find(|(word, goes_on)| {
                has(word) && (*goes_on != GoesOn::Procd || tree.stat(PROCD).is_some())
            });
            by_word.map_or(GoesOn::NotKnown, |(_, goes_on)| *goes_on)
        }
    }
}

/// Where units are, the first of one name counting.
pub(super) const UNITS: [&str; 3] = [
    "/etc/systemd/system",
    "/usr/lib/systemd/system",
    "/lib/systemd/system",
];

fn target(tree: &Tree) -> Option<String> {
    let of = |place: &&str| {
        let link = format!("{place}/default.target");
        tree.resolve(link.as_bytes()).ok()
    };
    UNITS.iter().find_map(of).map(|real| shown(name(&real)))
}

/// What is started here, as far as links and names say so: units that a target
/// wants, scripts with a number, those in a runlevel, jobs, and the programs
/// that an inittab and the first script of BusyBox speak of. One that leaves off
/// where a file is not there, which it is not, starts nothing.
fn services(tree: &Tree, goes_on: GoesOn) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    if goes_on == GoesOn::OpenRc {
        found.insert("openrc".to_string());
    }
    let inside = |place: &str| {
        let names = tree.list(place.as_bytes()).into_iter();
        names.map(|name| shown(&name)).collect::<Vec<String>>()
    };
    for place in UNITS {
        for by in inside(place) {
            if by.ends_with(".wants") || by.ends_with(".requires") {
                let place = format!("{place}/{by}");
                let mut units = inside(&place);
                units.retain(|unit| !leaves_off(tree, &format!("{place}/{unit}")));
                found.extend(units.into_iter().map(|unit| match unit.rsplit_once('.') {
                    Some((called, _)) => called.to_string(),
                    None => unit,
                }));
            }
        }
    }
    for place in ["", "S", "2", "3", "4", "5"] {
        for place in [
            format!("/etc/rc{place}.d"),
            format!("/etc/rc.d/rc{place}.d"),
        ] {
            let names = inside(&place).into_iter();
            let numbered = names.filter(|name| name.starts_with('S') && name.is_char_boundary(3));
            let numbered = numbered.filter(|name| !leaves_off(tree, &format!("{place}/{name}")));
            found.extend(
                numbered
                    .filter(|name| name.len() > 3)
                    .map(|name| name[3..].to_string()),
            );
        }
    }
    for level in inside("/etc/runlevels") {
        let place = format!("/etc/runlevels/{level}");
        let mut scripts = inside(&place);
        scripts.retain(|name| !leaves_off(tree, &format!("{place}/{name}")));
        found.extend(scripts);
    }
    let jobs = inside("/etc/init").into_iter();
    found.extend(jobs.filter_map(|job| Some(job.strip_suffix(".conf")?.to_string())));
    for list in ["/etc/inittab", "/etc/init.d/rcS"] {
        if let Found::There(text) = tree.read(list.as_bytes(), MOST) {
            let between = |b: &u8| b.is_ascii_whitespace() || *b == b':';
            let words = text.split(between).filter(|word| !word.is_empty());
            found.extend(words.map(|word| shown(name(word))));
        }
    }
    found
}

/// `[ -e /etc/remote/enabled ] || exit 0`, or `ConditionPathExists=` in a unit:
/// whether one of these asks for a file that is not on the disk, and that is not
/// in a place which is filled only once the system runs; or a unit for one not to
/// be there that is.
fn leaves_off(tree: &Tree, by: &str) -> bool {
    let Found::There(text) = tree.read(by.as_bytes(), MOST) else {
        return false;
    };
    let is_gone = |path: &str| {
        let later = ["/run", "/var/run", "/tmp", "/dev", "/proc", "/sys"];
        path.starts_with('/')
            && !path.contains(['$', '`', '*', '%'])
            && !later
                .iter()
                .any(|place| within(path.as_bytes(), place.as_bytes()))
            && tree.stat(path.as_bytes()).is_none()
    };
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let leaves = |word: &str| ["exit", "return"].contains(&word);
    let says = |(index, line): (usize, &&str)| {
        if let Some(asked) = line.strip_prefix("ConditionPathExists=") {
            // `!/etc/ssh/sshd_not_to_be_run`
            let not = asked.strip_prefix('!').map(str::as_bytes);
            return is_gone(asked) || not.is_some_and(|path| tree.stat(path).is_some());
        }
        let words = line.split([' ', '\t', ';']).filter(|word| !word.is_empty());
        let words: Vec<&str> = words.map(|word| word.trim_matches(['"', '\''])).collect();
        let is_asked = |word: &&str| ["-e", "-f", "-s", "-r", "-x", "-d"].contains(word);
        let Some(at) = words.iter().position(is_asked).filter(|at| *at > 0) else {
            return false;
        };
        let Some((path, rest)) = words[at + 1..].split_first() else {
            return false;
        };
        let here = rest.iter().any(|word| leaves(word));
        let below = lines.get(index + 1).and_then(|line| line.split(' ').next());
        let is_left = match words[at - 1] {
            "!" if rest.contains(&"then") => here || below.is_some_and(leaves),
            "!" => here && rest.contains(&"&&"),
            _ => here && rest.contains(&"||"),
        };
        is_left && is_gone(path)
    };
    lines.iter().enumerate().any(says)
}

/// Where a supervisor finds its services: where the script says that starts it,
/// where it is usual, or where there are some.
fn services_in(tree: &Tree, ground: &Ground, goes_on: GoesOn) -> Option<String> {
    let usual: &[&str] = match goes_on {
        GoesOn::Runit => &[
            "/etc/service",
            "/var/service",
            "/etc/runit/runsvdir/default",
        ],
        GoesOn::S6 => &["/etc/services.d", "/etc/service", "/var/service"],
        _ => return None,
    };
    let has_some = |place: &&str| {
        let place = place.as_bytes();
        let runs = |name: &Vec<u8>| tree.stat(&join(&join(place, name), b"run"));
        let mut names = tree.list(place).into_iter();
        names.any(|name| runs(&name).is_some_and(|(_, meta)| meta.starts()))
    };
    let told = match tree.read(b"/etc/runit/2", MOST) {
        Found::There(text) if goes_on == GoesOn::Runit => {
            let text = String::from_utf8_lossy(&text);
            let mut words = text.split_whitespace();
            words.by_ref().find(|word| word.ends_with("runsvdir"));
            words.find(|word| word.starts_with('/')).map(String::from)
        }
        _ => None,
    };
    let some = || {
        let mut places = ground.with_services.iter().map(|place| shown(place));
        places.find(|place| !place.ends_with("/sv") && has_some(&place.as_str()))
    };
    let usual = || {
        usual
            .iter()
            .find(|place| has_some(place))
            .map(|one| one.to_string())
    };
    let without = (goes_on == GoesOn::Runit).then(|| "/etc/service".to_string());
    told.or_else(usual).or_else(some).or(without)
}

/// The disk says itself which processor it is for: by the name of a loader or
/// of a directory with libraries, by its only kernel, or because there are more
/// programs for this one than for others, and not by one alone.
fn says_so(tree: &Tree, own: u16) -> bool {
    let called: &[&str] = match own {
        X86_64 => &["x86-64", "x86_64"],
        AARCH64 => &["aarch64"],
        ARM => &["armhf", "arm"],
        RISCV => &["riscv64-lp64d", "riscv64"],
        _ => &[],
    };
    let is_its = |name: &Vec<u8>| {
        let name = shown(name);
        called.iter().any(|own| {
            let loader = name.starts_with(&format!("ld-linux-{own}.so."))
                || name.starts_with(&format!("ld-musl-{own}.so."));
            loader || name.starts_with(&format!("{own}-linux-gnu"))
        })
    };
    let libraries = ["/lib", "/lib64", "/usr/lib", "/usr/lib64"];
    if libraries
        .iter()
        .any(|at| tree.list(at.as_bytes()).iter().any(is_its))
    {
        return true;
    }
    let mut boot = tree.list(b"/boot");
    boot.retain(|name| {
        let kernels = [
            &b"vmlinu"[..],
            b"Image",
            b"bzImage",
            b"zImage",
            b"uImage",
            b"kernel",
        ];
        kernels.iter().any(|start| name.starts_with(start))
    });
    if let ([only], AARCH64) = (&boot[..], own) {
        let head = head_of(tree, &join(b"/boot", only), 64);
        if head.get(56..60) == Some(b"ARM\x64") {
            return true;
        }
    }
    const EACH: usize = 1000;
    let (mut seen, mut own_ones, mut others) = (BTreeSet::new(), 0, 0);
    for place in ["/bin", "/sbin", "/usr/bin", "/usr/sbin"] {
        for name in tree.list(place.as_bytes()).iter().take(EACH) {
            let Some((real, meta)) = tree.stat(&join(place.as_bytes(), name)) else {
                continue;
            };
            if !meta.starts() || seen.contains(&real) {
                continue;
            }
            let head = head_of(tree, &real, 20);
            seen.insert(real);
            if head.starts_with(MAGIC) && head.len() == 20 {
                match u16::from_le_bytes([head[18], head[19]]) == own {
                    true => own_ones += 1,
                    false => others += 1,
                }
            }
        }
    }
    own_ones > others + 1
}

fn head_of(tree: &Tree, path: &[u8], length: usize) -> Vec<u8> {
    let mut head = vec![0; length];
    let read = tree.stat(path).and_then(|(real, _)| {
        let file = tree.open(&real).ok()?;
        file.read_at(&mut head, 0).ok()
    });
    head.truncate(read.unwrap_or(0));
    head
}

/// The first program, or one that every system has; one that is linked with
/// libraries if there is one.
fn some_program(tree: &Tree, first: Option<&First>) -> Option<Elf> {
    let usual = ["/bin/sh", "/usr/bin/env", "/bin/ls", "/bin/busybox"];
    let usual = usual.iter().map(|path| path.as_bytes());
    let mut found: Option<Elf> = None;
    for path in first.map(|first| &first.real[..]).into_iter().chain(usual) {
        let Some((real, meta)) = tree.stat(path).filter(|(_, meta)| meta.starts()) else {
            continue;
        };
        let Ok(file) = tree.open(&real) else {
            continue;
        };
        let bytes = OnDisk {
            file: &file,
            length: meta.size,
            head: &[],
        };
        if crate::elf::Bytes::take(&bytes, 0, 4).as_deref() != Some(&MAGIC[..]) {
            continue;
        }
        if let Ok(elf) = Elf::read(&bytes) {
            // Another machine's is no example of what runs here.
            let same = found.as_ref().is_none_or(|own| own.machine == elf.machine);
            if elf.interpreter.is_some() && same {
                return Some(elf);
            }
            found = found.or(Some(elf));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    /// Nothing is planted in the settings of a server that does not start.
    #[test]
    fn a_script_that_leaves_off_where_a_file_is_not_there_starts_nothing() {
        let little = Little::new();
        let name = "/etc/rc.d/rc3.d/S30x";
        let starts = |text: &str| {
            little.file(name, 0o755, text);
            services(&little.tree, GoesOn::SystemV).contains("x")
        };
        let script =
            |line: &str| format!("#!/bin/sh\ncase $1 in start)\n\t{line}\n\tx -D;;\nesac\n");
        // IPFire, and others that write it otherwise.
        let asks = [
            "[ -e \"/var/ours/enablex\" ] || exit 0 # not enabled",
            "test -f /var/ours/enablex || return 0",
            "[ ! -e /var/ours/enablex ] && exit 0",
            "if [ ! -e /var/ours/enablex ]; then exit 0; fi",
            "if [ ! -e /var/ours/enablex ]; then\n\t\texit 0\n\tfi",
        ];
        for line in asks {
            assert!(!starts(&script(line)), "{line}");
        }
        little.file("/var/ours/enablex", 0o644, "");
        for line in asks {
            assert!(starts(&script(line)), "{line}");
        }
        for line in [
            // Debian: where it is there the server does not start.
            "if [ -e /etc/ssh/sshd_not_to_be_run ]; then exit 0; fi",
            "[ -e \"$keyfile\" ] || exit 0",
            "[ -d /run/x ] || exit 0",
            "[ -e /etc/more ] || echo nothing more",
            "[ ! -e /etc/more ] && mkdir /etc/more",
        ] {
            assert!(starts(&script(line)), "{line}");
        }
        let unit = "/etc/systemd/system/multi-user.target.wants/x.service";
        std::fs::remove_file(little.path(name)).unwrap();
        for (line, wanted) in [
            ("", true),
            ("ConditionPathExists=/etc/ours/on", false),
            ("ConditionPathExists=!/etc/ours/off", true),
            ("ConditionPathExists=|/etc/ours/on", true),
        ] {
            little.file(
                unit,
                0o644,
                format!("[Unit]\n{line}\n[Service]\nExecStart=/bin/x\n"),
            );
            let all = services(&little.tree, GoesOn::Units);
            assert_eq!(all.contains("x"), wanted, "{line}");
        }
    }
    /// A unit for a file not to be there starts nothing where it is, either.
    #[test]
    fn a_unit_is_passed_over_for_a_file_that_is_there() {
        let little = Little::new();
        let units = "/usr/lib/systemd/system";
        little
            .file(
                &format!("{units}/x.service"),
                0o644,
                "[Unit]\nConditionPathExists=!/etc/own/off\n[Service]\nExecStart=/usr/bin/x\n",
            )
            .link(
                &format!("{units}/multi-user.target.wants/x.service"),
                "../x.service",
            );
        let starts = || services(&little.tree, GoesOn::Units).contains("x");
        assert!(starts());
        little.file("/etc/own/off", 0o644, "");
        assert!(!starts());
    }

    /// A library alone has no accounts where it asks a program that is not there.
    #[test]
    fn numbers_of_others_take_somebody_who_has_them() {
        let little = Little::new();
        little
            .file(
                "/usr/etc/nsswitch.conf",
                0o644,
                "passwd: files winbind sss\n",
            )
            .file("/usr/lib64/libnss_winbind.so.2", 0o755, "x")
            .file("/usr/lib64/libnss_sss.so.2", 0o755, "x");
        let others = || others_have_numbers(&little.tree);
        assert_eq!(others(), None);
        little.file("/etc/sssd/sssd.conf", 0o600, "[sssd]\n");
        assert_eq!(others(), None);
        little.file("/usr/sbin/sssd", 0o755, "x");
        assert!(others().is_some_and(|says| says.contains("`sss`")));
        little.file("/usr/sbin/winbindd", 0o755, "x");
        assert!(others().is_some_and(|says| says.contains("`winbind`")));
        // The one in `/etc` counts before the other.
        little.file("/etc/nsswitch.conf", 0o644, "passwd: files\n");
        assert_eq!(others(), None);
    }
}
