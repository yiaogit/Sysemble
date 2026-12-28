//! Programs and libraries: whether they start here, and how they were built.

use std::cell::LazyCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::files::{from_the_start, only_registered, read_whole};
use super::startup::units_with_conditions;
use super::{finding, Verdict};
use crate::catalogue::Severity;
use crate::elf::{machine_name, Class, Elf, Stack, AARCH64, ARM, MAGIC, RISCV, X86};
use crate::facts::access::{Others, Person, Who};
use crate::facts::contents::{named_like_a_library, Content};
use crate::facts::loader::{
    command, filled_in, musl_paths, named_in, too_long, Cannot, FirstLine, Loaders,
};
use crate::facts::search::Word;
use crate::facts::{foreign_place, is_loaded, Facts, Misfit};
use crate::report::Finding;
use crate::text::{counted, listed, shown};
use crate::tree::{join, name, split, tell, within, Found, Kind, Tree};

/// Names of directories in which files are there to be read, by people or by
/// other programs: the first line of an example may name anything, and whatever
/// reads programs is tested with some for every processor.
const EXAMPLES: &[&str] = &[
    "doc", "docs", "example", "examples", "test", "tests", "testdata",
];

/// The same of scripts only: a module has a first line from the time when somebody
/// started it to try it, and what a package adds to the reports of `apport` is
/// read into that.
const MODULES: &[&str] = &[
    "site-packages",
    "dist-packages",
    "node_modules",
    "package-hooks",
];

/// Directories with scripts that only one program goes through, and that one.
/// Packages bring theirs along to every system, whichever of these it has.
#[rustfmt::skip]
const GOES_THROUGH: [(&str, &str); 11] = [
    ("/etc/sv", "runsv"),
    ("/lib/dracut", "dracut"),
    ("/lib/systemd", "systemd"),
    ("/usr/lib/NetworkManager", "NetworkManager"),
    ("/usr/lib/dracut", "dracut"),
    ("/usr/lib/kernel/install.d", "kernel-install"),
    ("/usr/lib/networkd-dispatcher", "networkd-dispatcher"),
    ("/usr/lib/pm-utils", "pm-suspend"),
    ("/usr/lib/systemd", "systemd"),
    ("/usr/share/initramfs-tools", "update-initramfs"),
    ("/usr/share/runit", "runsv"),
];

/// systemd itself is no command.
const SYSTEMD: [&[u8]; 2] = [b"/usr/lib/systemd/systemd", b"/lib/systemd/systemd"];

/// What starts the script of a service, and the program it is a part of.
/// Packages bring a script for each of several such programs, whichever of them
/// a system has.
const START_SERVICES: [(&str, &str); 5] = [
    ("execlineb", "s6-svscan"),
    ("invoke-run", "runsv"),
    ("openrc-run", "openrc"),
    ("runscript", "openrc"),
    ("with-contenv", "s6-svscan"),
];

/// What is left out because it belongs to a system of its own, in words.
pub(super) fn other_systems(facts: &Facts) -> String {
    let roots = facts.systems_inside();
    match roots.len() {
        0 => String::new(),
        _ => format!("Systems of their own, and left out: {}.", listed(&roots, 3)),
    }
}

/// What lies where files for other machines are, or where they are there to be
/// read: that is left out, unless it starts by itself. How much that is, by the
/// place, the note says.
struct LeftOut<'a> {
    tree: &'a Tree,
    started: HashSet<&'a [u8]>,
    places: BTreeMap<&'static str, usize>,
    to_be_read: BTreeMap<&'static str, usize>,
    /// Scripts that only such a program starts, by its name.
    for_services: BTreeMap<&'static str, usize>,
    /// And those in such a directory.
    for_another: BTreeMap<(&'static str, &'static str), usize>,
    is_there: HashMap<&'static str, bool>,
}

impl<'a> LeftOut<'a> {
    fn of(facts: &'a Facts) -> LeftOut<'a> {
        LeftOut {
            tree: facts.tree,
            started: facts.startup.runs().collect(),
            places: BTreeMap::new(),
            to_be_read: BTreeMap::new(),
            for_services: BTreeMap::new(),
            for_another: BTreeMap::new(),
            is_there: HashMap::new(),
        }
    }

    fn is_to_be_read(&mut self, path: &[u8]) -> bool {
        self.is_below(path, &[EXAMPLES, MODULES])
    }

    /// Whether a compiled program is there for others to read it, such as what a
    /// library for debuggers is tested with: `src/debug/elf/testdata`. One that lies
    /// where everybody starts programs is none: `/opt/test/bin`.
    fn is_an_example(&mut self, path: &[u8]) -> bool {
        !is_for_everybody(path) && self.is_below(path, &[EXAMPLES])
    }

    /// Whether a directory on the way has one of these names, and nothing starts
    /// what is there.
    fn is_below(&mut self, path: &[u8], names: &[&'static [&'static str]]) -> bool {
        let mut on_the_way = split(path).0.split(|b| *b == b'/');
        let called = on_the_way.find_map(|part| {
            let mut names = names.iter().copied().flatten();
            names.find(|name| name.as_bytes() == part)
        });
        let called = called.filter(|_| !self.started.contains(path));
        if let Some(called) = called {
            *self.to_be_read.entry(called).or_default() += 1;
        }
        called.is_some()
    }

    /// Whether it is the script of a service for a program that this system does
    /// not have.
    fn is_for_another_start(&mut self, path: &[u8], line: &[u8]) -> bool {
        let interpreter = name(FirstLine::read(line).interpreter);
        let mut all = START_SERVICES.iter();
        let own = all.find(|(starts, _)| starts.as_bytes() == interpreter);
        let own = own.filter(|(_, whole)| command(self.tree, whole.as_bytes()).is_none());
        let own = own.filter(|_| !self.started.contains(path));
        if let Some((starts, _)) = own {
            *self.for_services.entry(starts).or_default() += 1;
        }
        own.is_some()
    }

    /// Whether it lies where only a program looks that this system does not
    /// have.
    fn is_for_another(&mut self, path: &[u8]) -> bool {
        let tree = self.tree;
        let mut all = GOES_THROUGH.iter();
        let own = all.find(|(place, _)| tree.is_in(path, &[place]));
        let Some((place, by)) = own.filter(|_| !self.started.contains(path)) else {
            return false;
        };
        let is_there = self.is_there.entry(by).or_insert_with(|| match *by {
            "systemd" => SYSTEMD.iter().any(|path| tree.stat(path).is_some()),
            _ => command(tree, by.as_bytes()).is_some(),
        });
        if !*is_there {
            *self.for_another.entry((place, by)).or_default() += 1;
        }
        !*is_there
    }

    fn has(&mut self, path: &[u8], elf: Option<&Elf>) -> bool {
        if elf.is_some() && self.is_an_example(path) {
            return true;
        }
        let place = foreign_place(self.tree, path, elf);
        let place = place.filter(|_| !self.started.contains(path));
        if let Some(place) = place {
            *self.places.entry(place).or_default() += 1;
        }
        place.is_some()
    }

    fn note(&self) -> String {
        let of_each = self.places.iter();
        let of_each: Vec<String> = of_each
            .map(|(place, count)| format!("{count} in `{place}`"))
            .collect();
        let foreign = of_each.split_last().map(|(last, others)| {
            let and = if others.is_empty() { "" } else { " and " };
            format!(
                "Not asked: {}{and}{last}. Most of what lies there is not for this system's own \
                 programs to start, and nothing was found that starts these.",
                others.join(", ")
            )
        });
        let names: Vec<&&str> = self.to_be_read.keys().collect();
        let to_be_read = (!names.is_empty()).then(|| {
            format!(
                "Not asked: {} there to be read, in directories called {}.",
                counted(
                    self.to_be_read.values().sum(),
                    "file that is",
                    "files that are"
                ),
                listed(&names, names.len())
            )
        });
        let services = self.for_services.iter().map(|(starts, count)| {
            format!(
                "Not asked: {} for `{starts}`, a part of another way to start services, which is \
                 not on this disk.",
                counted(*count, "script", "scripts")
            )
        });
        let another = self.for_another.iter().map(|((place, by), count)| {
            format!(
                "Not asked: {} in `{place}`, where only `{by}` looks for some, which is not on \
                 this disk.",
                counted(*count, "script", "scripts")
            )
        });
        let all = foreign.into_iter().chain(to_be_read).chain(services);
        let all = all.chain(another);
        all.collect::<Vec<String>>().join(" ")
    }
}

/// Directories from which everybody starts programs, by their names, or the
/// system does: a menu that is written, a network that comes up, a kernel that
/// is installed, a page that somebody asks a server for.
fn is_for_everybody(path: &[u8]) -> bool {
    let last = name(split(path).0);
    let names = [
        &b"bin"[..],
        b"sbin",
        b"games",
        b"libexec",
        b"init.d",
        b"system-generators",
        b"cgi-bin",
    ];
    names.contains(&last)
        || within(path, b"/usr/libexec")
        || within(path, b"/etc")
        || last.starts_with(b"rc")
        || last.starts_with(b"cron.")
}

/// The names of all that somebody could start, wherever it lies, and the first
/// place of each.
fn names_of_commands<'a>(facts: &'a Facts) -> HashMap<&'a [u8], &'a [u8]> {
    let all = facts.walk.entries.iter();
    let starts = all.filter(|entry| entry.meta.starts() || entry.meta.kind == Kind::Link);
    let mut found = HashMap::new();
    for entry in starts.filter(|entry| !facts.is_of_another_system(&entry.path)) {
        found.entry(name(&entry.path)).or_insert(&entry.path[..]);
    }
    found
}

/// The scripts that say in `LD_LIBRARY_PATH` or `LD_PRELOAD` where libraries
/// are, and what is in them, but for those of the start: these are followed.
fn say_where<'a>(facts: &'a Facts) -> Vec<(&'a [u8], Vec<u8>)> {
    const MOST: u64 = 4 * 1024 * 1024;
    const VARIABLES: [Word; 2] = [Word::new(b"LD_LIBRARY_PATH="), Word::new(b"LD_PRELOAD=")];
    let says_so = |text: &[u8]| {
        let mut lines = text.split(|b| *b == b'\n').map(<[u8]>::trim_ascii_start);
        let is_one = |line: &[u8]| VARIABLES.iter().any(|variable| variable.is_in(line));
        lines.any(|line| !line.starts_with(b"#") && is_one(line))
    };
    let mut found = Vec::new();
    for (index, content) in &facts.contents.programs {
        let path = &facts.walk.entries[*index].path;
        let known = facts.startup.scripts.contains(path) || facts.is_of_another_system(path);
        if known || !matches!(content, Content::Script(_)) {
            continue;
        }
        if let Found::There(text) = facts.tree.read(path, MOST) {
            if says_so(&text) {
                found.push((&path[..], text));
            }
        }
    }
    found
}

/// Without a finding, and why that is no defect:
/// * a program for another processor: the rule about that says so;
/// * a library, an object file: nobody starts it, and what loads it is asked
///   with the program;
/// * a file in a directory for examples, tests, modules and the like: it is
///   there to be read, and the note says how many there are;
/// * a script for a command that lies somewhere else: whoever starts a script of
///   his own may look for commands there too. Where everybody starts it, it
///   counts;
/// * a service for `runit`, OpenRC or `s6` where that is not on the disk:
///   nobody starts it;
/// * what belongs to another system inside of this one: it looks for its
///   libraries there, and the note names it.
pub(crate) fn can_start(facts: &Facts) -> Verdict {
    let loaders = Loaders::new(facts.tree).told_by(&facts.startup);
    let mut left_out = LeftOut::of(facts);
    let commands = LazyCell::new(|| names_of_commands(facts));
    let scripts = LazyCell::new(|| say_where(facts));
    let mut findings = Vec::new();
    let mut any = false;
    for (index, content) in &facts.contents.programs {
        let entry = &facts.walk.entries[*index];
        let path = &entry.path[..];
        if facts.is_of_another_system(path) {
            continue;
        }
        let why = match content {
            Content::Elf(elf) => {
                // One for another processor is another rule's. Some libraries
                // say what would load them, and nobody starts them.
                let program = entry.meta.starts()
                    && is_loaded(elf)
                    && facts.fits(elf)
                    && !named_like_a_library(name(path));
                if !program || left_out.has(path, Some(elf)) {
                    continue;
                }
                any = true;
                let cannot = loaders.cannot_start(path, elf);
                cannot.map(|Cannot { why, for_a_library }| {
                    // Whoever starts it by such a script starts it with that.
                    let called = name(path);
                    let speaks =
                        |text: &[u8]| text.windows(called.len()).any(|part| part == called);
                    let mut scripts = scripts.iter().filter(|_| for_a_library);
                    match scripts.find(|(_, text)| speaks(text)) {
                        Some((script, _)) => {
                            let script = shown(script);
                            let more = format!("{why} `{script}` speaks of it, and names a place.");
                            (more, Some(Severity::Low))
                        }
                        None => (why, None),
                    }
                })
            }
            Content::Damaged(why) => {
                let starts = entry.meta.starts() && !left_out.has(path, None);
                if !starts || left_out.is_to_be_read(path) {
                    continue;
                }
                any = true;
                Some((format!("It is a program, but {why}."), None))
            }
            Content::Script(line) => {
                // `#![allow(…)]` begins a source file in Rust.
                if line.starts_with(b"[") || left_out.is_to_be_read(path) {
                    continue;
                }
                if left_out.is_for_another(path) || left_out.is_for_another_start(path, line) {
                    continue;
                }
                any = true;
                let for_everybody = is_for_everybody(path) || left_out.started.contains(path);
                let first = FirstLine::read(line);
                let wanted = loaders.lacks(&first).filter(|_| !line.ends_with(b"\r"));
                let elsewhere = wanted.and_then(|wanted| Some((wanted, *commands.get(wanted)?)));
                match elsewhere {
                    Some(_) if !for_everybody => None,
                    Some((wanted, place)) => {
                        let why = format!(
                            "It is a script for `{}`, which is in none of the usual directories \
                             for commands. One that is called so is `{}`.",
                            shown(wanted),
                            shown(place)
                        );
                        Some((why, Some(Severity::Medium)))
                    }
                    None => loaders.script_cannot_start(line).map(|why| (why, None)),
                }
            }
        };
        if let Some((why, severity)) = why {
            let mut one = finding(shown(path), why);
            one.severity = severity;
            findings.push(one);
        }
    }
    if !any {
        return no_programs();
    }
    let verdict = Verdict::of(findings).without(&loaders.unseen.borrow());
    read_whole(facts, verdict)
        .noting(other_systems(facts))
        .noting(left_out.note())
        .noting("What a program loads only while it runs, such as a plugin, was not asked.")
}

/// A system without a program is none: more likely it could not be read.
fn no_programs() -> Verdict {
    Verdict::not_answered(NO_PROGRAMS)
}

const NO_PROGRAMS: &str = "not one program that could be read is on the disk";

/// Whether Linux runs on such a processor, by the numbers in the header of a
/// program (`EM_…` in `elf.h`, and what each of the kernel's `arch/` asks for).
/// The others are for a part of the machine: a graphics card, a small processor on
/// a board, the programs that the kernel runs itself. And 0 is for none.
fn can_be_a_systems(machine: u16) -> bool {
    #[rustfmt::skip]
    const KNOWN: &[u16] = &[
        2, 3, 4, 6, 8, 10, 15, 18, 20, 21, 22, 40, 42, 43, 50, 62, 92, 93, 94, 113, 164, 183, 189,
        195, 243, 252, 258, 0x9026,
    ];
    KNOWN.contains(&machine)
}

/// Without a finding, and why that is no defect:
/// * a program for a processor this one runs too, as 32-bit programs of the
///   same kind;
/// * a file for no processor that nobody may start;
/// * one in a place named after its processor: tools for building for others,
///   or a part for every processor;
/// * one that a package brought: a distribution chose it, and the note names
///   them.
///
/// One that an emulator is told to run weighs little.
pub(crate) fn fit_the_machine(facts: &Facts) -> Verdict {
    let Some((machine, wide)) = facts.machine else {
        return match &facts.machine_unsure {
            Some(why) => Verdict::not_answered(why),
            None => no_programs(),
        };
    };
    let own = machine_name(machine, wide);
    let emulators = emulators(facts);
    let mut left_out = LeftOut::of(facts);
    let mut findings = Vec::new();
    let (mut registered, mut meant, mut of_none) = (Vec::new(), 0, 0);
    let mut any = false;
    for (path, meta, elf) in facts.elves() {
        if !is_loaded(elf) || facts.is_of_another_system(path) || left_out.has(path, Some(elf)) {
            continue;
        }
        // What a program goes through by itself, as Guile does with what it
        // made of its scripts, which name no processor, or hands on to the part of
        // the machine that it is for.
        if !can_be_a_systems(elf.machine) && !meta.starts() {
            of_none += 1;
            continue;
        }
        any = true;
        let Some(misfit) = facts.misfit(elf) else {
            continue;
        };
        let its = machine_name(elf.machine, elf.wide);
        // Tools for building for others, and packages that carry a part for
        // every processor and choose the right one.
        if is_meant_for(path, &its) {
            meant += 1;
            continue;
        }
        if facts.packages.owns(path) {
            registered.push(shown(path));
            continue;
        }
        let kind = if meta.starts() && !elf.is_library() {
            "program"
        } else {
            "library"
        };
        let why = match misfit {
            Misfit::Processor => {
                format!("This {kind} is for {its}, and the system is for {own}.")
            }
            Misfit::Order => format!(
                "This {kind} is for {its} with the bytes of a number in the other order than most \
                 programs here."
            ),
            Misfit::Kernel(option) => format!(
                "This {kind} is for {its}, and the kernel here was built without `{option}`: it \
                 runs none with 32 bits."
            ),
        };
        let by_another = emulators.iter().find(|one| one.machine == elf.machine);
        let by_another = by_another.filter(|_| kind == "program" && misfit != Misfit::Order);
        findings.push(match by_another {
            None => finding(shown(path), why),
            Some(Emulator { by, runs, .. }) => {
                let why = format!("{why} `{by}` has `{runs}` run such programs.");
                let mut one = finding(shown(path), why);
                one.severity = Some(Severity::Low);
                one
            }
        });
    }
    if !any {
        return no_programs();
    }
    let by = facts.machine_by.clone().unwrap_or_default();
    let mut verdict = read_whole(facts, Verdict::of(findings)).noting(other_systems(facts));
    verdict = verdict.noting(by).noting(left_out.note());
    if of_none > 0 {
        verdict = verdict.noting(format!(
            "{} for no processor that a system runs on left out: some program reads them itself.",
            counted(of_none, "file", "files"),
        ));
    }
    if meant > 0 {
        verdict = verdict.noting(format!(
            "{} for other processors left out: a directory on the way is named after theirs.",
            counted(meant, "file is", "files are"),
        ));
    }
    verdict.noting(only_registered(
        facts,
        counted(registered.len(), "file", "files") + " for other processors left out,",
        &registered,
    ))
}

/// A program that the kernel is told to start for those of another processor.
struct Emulator {
    machine: u16,
    /// The file that says so.
    by: String,
    runs: String,
}

/// Those that `binfmt.d(5)` names and that are there, each by the head of the
/// programs that it is for: `:qemu:M::\x7fELF\x02…:\xff…:/usr/bin/qemu-x86_64:F`.
fn emulators(facts: &Facts) -> Vec<Emulator> {
    let places = ["/etc", "/usr/local/lib", "/usr/lib"];
    let places = places.map(|place| format!("{place}/binfmt.d").into_bytes());
    let places = places.each_ref().map(|place| &place[..]);
    let mut found = Vec::new();
    for file in facts.tree.first_of_each_name(&places, b".conf") {
        let text = facts.tree.says(&file, 1 << 20, &mut Vec::new());
        for line in text.unwrap_or_default().split(|b| *b == b'\n') {
            let line = line.trim_ascii();
            let Some((sign, rest)) = line.split_first().filter(|(sign, _)| **sign == b':') else {
                continue;
            };
            let fields: Vec<&[u8]> = rest.split(|b| b == sign).collect();
            let [_, b"M", _, magic, _, runs, ..] = fields[..] else {
                continue;
            };
            let head = plain_bytes(magic);
            let Some(machine) = head.get(18..20).filter(|_| head.starts_with(MAGIC)) else {
                continue;
            };
            let machine = [machine[0], machine[1]];
            let machine = match head[5] {
                2 => u16::from_be_bytes(machine),
                _ => u16::from_le_bytes(machine),
            };
            if facts.tree.stat(runs).is_some_and(|(_, meta)| meta.starts()) {
                found.push(Emulator {
                    machine,
                    by: shown(&file),
                    runs: shown(runs),
                });
            }
        }
    }
    found
}

/// `\x7fELF` as the bytes that it stands for.
fn plain_bytes(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some((first, more)) = rest.split_first() {
        let digits = rest.strip_prefix(b"\\x").and_then(|digits| digits.get(..2));
        let byte =
            digits.and_then(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok());
        match byte {
            Some(byte) => {
                out.push(byte);
                rest = &rest[4..];
            }
            None => {
                out.push(*first);
                rest = more;
            }
        }
    }
    out
}

/// Whether a directory on the way says which processor its files are for, and
/// it is this one: `prebuilds/linux-arm64/`. The directories of Debian's
/// libraries say so too, but a library in one of those was copied there by
/// mistake unless a package brought it. What the file itself is called says only
/// that whoever took it could have known.
fn is_meant_for(path: &[u8], machine: &str) -> bool {
    let names: &[&str] = match machine {
        "x86_64" => &["x86_64", "x86-64", "amd64", "x64"],
        "i386" => &["i386", "i486", "i586", "i686", "x86", "ia32", "386"],
        "aarch64" => &["aarch64", "arm64"],
        "32-bit arm" => &[
            "arm", "armv5", "armv6", "armv7", "armv7l", "armhf", "armv6l", "armeabi",
        ],
        "powerpc64" => &["ppc64", "ppc64le", "ppc64el", "powerpc64", "powerpc64le"],
        "s390x" => &["s390x"],
        "riscv64" => &["riscv64", "riscv"],
        "loongarch64" => &["loong64", "loongarch64"],
        "mips" => &["mips", "mipsel", "mips64", "mips64el", "mipsle"],
        _ => return false,
    };
    let directory = split(path).0;
    if within(directory, b"/lib") || within(directory, b"/usr/lib") {
        let triplet = directory
            .split(|b| *b == b'/')
            .any(|part| part.ends_with(b"-linux-gnu") || part.ends_with(b"-linux-gnueabihf"));
        if triplet {
            return false;
        }
    }
    directory
        .split(|b| matches!(b, b'/' | b'-' | b'.' | b'_' | b'+'))
        .chain(directory.split(|b| matches!(b, b'/' | b'-' | b'.')))
        .any(|part| names.iter().any(|name| name.as_bytes() == part))
}

/// Whether a file that says nothing about its stack gets one that code can run
/// on. glibc's `stackinfo.h` has that for each processor, and the kernel's
/// `elf.h` the same for the programs themselves.
fn is_for_code_by_itself(elf: &Elf) -> bool {
    // PowerPC's and LoongArch's with 64 bits have no constant here.
    !matches!(elf.machine, AARCH64 | RISCV | 21 | 258)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Loads {
    Glibc,
    Musl,
    /// One that nobody knows here, or none.
    Another,
}

/// What loads the libraries of this system, by what its programs name.
fn loads_libraries(facts: &Facts) -> Loads {
    let mut found = Loads::Another;
    for (path, _, elf) in facts.elves() {
        let loader = elf.interpreter.as_deref().map(name).unwrap_or_default();
        if !facts.fits(elf) || facts.is_of_another_system(path) {
            continue;
        }
        if loader.starts_with(b"ld-linux") || matches!(loader, b"ld64.so.1" | b"ld64.so.2") {
            return Loads::Glibc;
        }
        if loader.starts_with(b"ld-musl-") {
            found = Loads::Musl;
        }
    }
    found
}

/// What is wrong with the stack a library makes its programs have. It may name
/// its C library itself, where a system has two.
fn stack_of_its_programs(elf: &Elf, usual: Loads) -> Option<(&'static str, Option<Severity>)> {
    let needs = |start: &[u8]| elf.needed.iter().any(|one| one.starts_with(start));
    let by = match (needs(b"libc.so.6"), needs(b"libc.musl-")) {
        (true, _) => Loads::Glibc,
        (_, true) => Loads::Musl,
        _ => usual,
    };
    match (elf.stack, by) {
        (Stack::ForCode, Loads::Musl) => Some((
            "It asks for a stack that code can run on. What loads it here is musl, and that does \
             not go by it; another C library would.",
            Some(Severity::Low),
        )),
        (Stack::ForCode, Loads::Glibc) => Some((
            "It asks for a stack that code can run on, and every program that starts with it gets \
             one. Since glibc 2.41 a program that is running cannot load it any more.",
            None,
        )),
        (Stack::ForCode, Loads::Another) => Some((
            "It asks for a stack that code can run on, and a loader that goes by that gives one to \
             every program that starts with it.",
            None,
        )),
        (Stack::Unsaid, Loads::Glibc) if is_for_code_by_itself(elf) => Some((
            "It does not say that its stack is not for code, and so glibc gives every program that \
             starts with it one that code can run on. Since glibc 2.41 a program that is running \
             cannot load it any more.",
            None,
        )),
        _ => None,
    }
}

/// Without a finding, and why that is no defect:
/// * a library that is no PIE and has no RELRO: it is loaded at any address,
///   and its program decides;
/// * a file that says nothing about its stack, where one that code cannot run
///   on is the usual one: for 64-bit ARM and RISC-V, and for libraries that musl
///   loads, which does not ask them;
/// * a program that looks up functions only when it needs them (no `-z now`):
///   the note counts them;
/// * one for another processor, or of another system inside of this one.
pub(crate) fn hardened(facts: &Facts) -> Verdict {
    let mut left_out = LeftOut::of(facts);
    let usual = loads_libraries(facts);
    let mut findings = Vec::new();
    let mut lazy = 0;
    let mut programs = 0;
    for (path, meta, elf) in facts.elves() {
        if !is_loaded(elf)
            || !facts.fits(elf)
            || facts.is_of_another_system(path)
            || left_out.has(path, Some(elf))
        {
            continue;
        }
        // A library only counts for the stack: every program that loads one
        // that asks for it gets one with code in it.
        let library = elf.is_library() || named_like_a_library(name(path));
        if library {
            if let Some((why, severity)) = stack_of_its_programs(elf, usual) {
                let mut one = finding(shown(path), why);
                one.severity = severity;
                findings.push(one);
            }
            continue;
        }
        if !meta.starts() {
            continue;
        }
        programs += 1;
        let missing = missing_protections(elf);
        if !missing.is_empty() {
            findings.push(finding(shown(path), format!("{}.", missing.join("; "))));
        } else if elf.dynamic && !elf.needed.is_empty() && !elf.bind_now {
            lazy += 1;
        }
    }
    // What was found in a library counts all the same.
    if programs == 0 {
        return match findings.is_empty() {
            true => no_programs(),
            false => read_whole(facts, Verdict::of(findings)).in_part(NO_PROGRAMS),
        };
    }
    let verdict = read_whole(facts, Verdict::of(findings))
        .noting(other_systems(facts))
        .noting(left_out.note());
    if lazy == 0 {
        return verdict;
    }
    verdict.noting(format!(
        "{lazy} of {programs} programs were built without `-z now`: the table of the functions \
         they take from libraries stays writable. That is not counted."
    ))
}

/// What of the usual protections a program was built without.
fn missing_protections(elf: &Elf) -> Vec<&'static str> {
    let mut missing = Vec::new();
    match elf.stack {
        Stack::ForCode => missing.push("Its stack is made so that code can run on it"),
        // The loaders then make one for both.
        Stack::Unsaid if elf.interpreter.is_some() && is_for_code_by_itself(elf) => {
            missing.push("It does not say that its stack is not for code");
        }
        // The kernel's `elf_read_implies_exec`.
        Stack::Unsaid if matches!(elf.machine, X86 | ARM) => missing.push(
            "It does not say that its stack is not for code, and so the kernel lets code run in \
             all of its memory",
        ),
        _ => {}
    }
    if elf.class == Class::Fixed {
        missing.push("It is always loaded at the same address (not built as PIE)");
    }
    // Without a dynamic part there is nothing for a loader to fill in.
    if !elf.relro && elf.dynamic && elf.interpreter.is_some() {
        missing.push("What the loader fills in stays writable (built without RELRO)");
    }
    missing
}

/// Without a finding, and why that is no defect:
/// * a program that is linked with nothing: it looks for no library;
/// * a place only the owner of the program itself can write to: he can change
///   the program as well;
/// * an empty search path as a whole: loaders pass over it, and musl's over an
///   empty part of one as well.
pub(crate) fn library_paths(facts: &Facts) -> Verdict {
    let mut left_out = LeftOut::of(facts);
    let mut findings = Vec::new();
    let mut any = false;
    // Asked for the same few directories thousands of times.
    let mut known: HashMap<Vec<u8>, (Others, bool)> = HashMap::new();
    let (mut unseen, mut cut) = (Vec::new(), Vec::new());
    let mut unsafe_place = |directory: &[u8]| {
        let (who, is_fixed) = known
            .entry(directory.to_vec())
            .or_insert_with(|| facts.others_can_put_at(directory));
        match who {
            Others::Nobody => None,
            Others::These(who) => Some((who.clone(), *is_fixed)),
            Others::CannotTell(why) => {
                tell(&mut unseen, why.clone());
                None
            }
        }
    };
    let mut musl: Vec<Vec<u8>> = Vec::new();
    let usual = loads_libraries(facts);
    for (path, meta, elf) in facts.elves() {
        if !is_loaded(elf) || !facts.fits(elf) || !elf.dynamic {
            continue;
        }
        if facts.is_of_another_system(path) || left_out.has(path, Some(elf)) {
            continue;
        }
        any = true;
        if elf.cut {
            tell(&mut cut, too_long(path));
        }
        if let Some(interpreter) = &elf.interpreter {
            if let Some(arch) = name(interpreter).strip_prefix(b"ld-musl-") {
                let file = musl_paths(interpreter, arch);
                if !musl.contains(&file) {
                    musl.push(file);
                }
            }
        }
        let (mut wrong, mut fixed) = (Vec::new(), 0);
        let by_musl = match &elf.interpreter {
            Some(loader) => name(loader).starts_with(b"ld-musl-"),
            None => usual == Loads::Musl,
        };
        for paths in [&elf.rpath, &elf.runpath].into_iter().flatten() {
            // An empty one as a whole is passed over by the loader; an empty
            // part of one is the directory somebody happens to be in.
            if paths.is_empty() {
                continue;
            }
            let parts = paths.split(|b| *b == b':');
            for one in parts.filter(|part| !by_musl || !part.is_empty()) {
                let Some(directory) = filled_in(one, path, elf) else {
                    wrong.push(match one {
                        b"" => "in the directory it is started from".to_string(),
                        _ => format!(
                            "in `{}`, seen from the directory it is started from",
                            shown(one)
                        ),
                    });
                    continue;
                };
                // The owner of the program could change the program as well.
                if let Some((who, is_fixed)) = unsafe_place(&directory) {
                    if meta.uid == 0 || who.person != Person::Number(meta.uid) {
                        fixed += usize::from(is_fixed);
                        wrong.push(format!(
                            "in `{}`, where {}",
                            shown(&directory),
                            who.can("put some")
                        ));
                    }
                }
            }
        }
        let all_fixed = !wrong.is_empty() && fixed == wrong.len();
        wrong.dedup();
        if !wrong.is_empty() {
            let why = format!("It looks for libraries {}.", wrong.join(" and "));
            let mut one = finding(shown(path), why);
            one.severity = all_fixed.then_some(Severity::Low);
            findings.push(one);
        }
    }
    if facts.contents.programs.is_empty() {
        return no_programs();
    }
    if !any {
        let verdict = read_whole(facts, Verdict::of(findings)).noting(other_systems(facts));
        let verdict = verdict.noting(left_out.note());
        return verdict.noting("No program on the disk looks for libraries.");
    }
    let mut unread = Vec::new();
    findings.extend(loader_settings(
        facts,
        usual,
        &musl,
        &mut unread,
        &mut unsafe_place,
    ));
    findings.extend(put_in_front(facts, &mut unsafe_place));
    unread.extend(cut);
    let verdict = Verdict::of(findings).without(&unread).without(&unseen);
    from_the_start(facts, read_whole(facts, verdict))
        .noting(scripts_that_say_where(facts))
        .noting(other_systems(facts))
        .noting(left_out.note())
}

/// Scripts that say for a program where its libraries are. Where to is often
/// put together while they run: that is followed only in those of the start.
fn scripts_that_say_where(facts: &Facts) -> String {
    let found = say_where(facts).into_iter();
    let found: Vec<String> = found.map(|(path, _)| shown(path)).collect();
    match found.len() {
        0 => String::new(),
        many => format!(
            "{} for a program where its libraries are, and that was not followed: {}.",
            counted(many, "script says", "scripts say"),
            listed(&found, 3)
        ),
    }
}

/// The directories every program looks in, by the settings of the loaders.
fn loader_settings(
    facts: &Facts,
    usual: Loads,
    musl: &[Vec<u8>],
    unread: &mut Vec<String>,
    unsafe_place: &mut impl FnMut(&[u8]) -> Option<(Who, bool)>,
) -> Vec<Finding> {
    const OF_LDCONFIG: &[u8] = b"/etc/ld.so.conf";
    let mut findings = Vec::new();
    // musl knows nothing of this one.
    let mut named = match usual {
        Loads::Musl => Vec::new(),
        _ => named_in(facts.tree, OF_LDCONFIG, unread),
    };
    // Where musl looks when no file of its own says anything.
    let by_itself = musl.iter().any(|file| facts.tree.stat(file).is_none());
    for file in musl {
        if let Some(bytes) = facts.tree.says(file, 16 * 1024 * 1024, unread) {
            for directory in bytes.split(|b| matches!(b, b'\n' | b':')) {
                if !directory.is_empty() {
                    named.push((file.clone(), directory.to_vec()));
                }
            }
        }
    }
    // What is wrong with the places each names, and whether nobody writes to any
    // of them.
    type Places = (Vec<String>, bool);
    let mut by_file: Vec<(Vec<u8>, Places)> = Vec::new();
    for (file, directory) in named {
        let Some((who, fixed)) = unsafe_place(&directory) else {
            continue;
        };
        let says = format!("`{}`, where {}", shown(&directory), who.can("put some"));
        match by_file.iter_mut().find(|(known, _)| *known == file) {
            Some((_, (all, all_fixed))) => {
                all.push(says);
                *all_fixed &= fixed;
            }
            None => by_file.push((file, (vec![says], fixed))),
        }
    }
    for (file, (wrong, fixed)) in by_file {
        // Those of glibc come into its cache first.
        let makes = match musl.contains(&file) {
            true => "It makes every program look",
            false => "By it `ldconfig` has every program look",
        };
        let why = format!("{makes} for libraries in {}.", wrong.join(" and "));
        let mut one = finding(shown(&file), why);
        one.severity = fixed.then_some(Severity::Low);
        findings.push(one);
    }
    let local = by_itself.then_some("/usr/local/lib");
    let places = ["/lib", "/usr/lib", "/lib64", "/usr/lib64"];
    for directory in places.into_iter().chain(local) {
        let real = facts.tree.directory(directory.as_bytes());
        // Where one is a link to the other, once is enough.
        if real.as_deref() != Some(directory.as_bytes()) {
            continue;
        }
        if let Some((who, is_fixed)) = unsafe_place(directory.as_bytes()) {
            let who = who.can("put some");
            let why = format!("Every program looks for libraries here, and {who}.");
            let mut one = finding(directory, why);
            one.severity = is_fixed.then_some(Severity::Low);
            findings.push(one);
        }
    }
    findings
}

/// Libraries that are loaded before all others, and places that are looked in
/// first: where somebody else can put them, or change them.
fn put_in_front(
    facts: &Facts,
    unsafe_place: &mut impl FnMut(&[u8]) -> Option<(Who, bool)>,
) -> Vec<Finding> {
    let mut findings: Vec<Finding> = Vec::new();
    let conditional = units_with_conditions(facts);
    for one in &facts.startup.in_front {
        let mut wrong = Vec::new();
        for part in one.parts() {
            let place = one.is_a_place();
            if !place && !part.contains(&b'/') {
                // A name: it is looked for where all others are.
                continue;
            }
            let whole = match (&one.from, part.starts_with(b"/")) {
                (_, true) => part.to_vec(),
                (Some(from), false) => join(from, part),
                (None, false) => {
                    wrong.push("something in the directory somebody happens to be in".to_string());
                    continue;
                }
            };
            // `/usr/$LIB/x.so`: what stands before it is known.
            let end = whole.iter().position(|b| *b == b'$').unwrap_or(whole.len());
            let directory = match place && end == whole.len() {
                true => &whole[..],
                false => split(&whole[..end]).0,
            };
            if let Some((who, _)) = unsafe_place(directory) {
                wrong.push(format!(
                    "`{}`, and {}",
                    shown(&whole),
                    who.can(match place {
                        true => "put some there",
                        false => "put another one there",
                    })
                ));
            } else if let Some((real, _)) = facts.tree.stat(&whole).filter(|_| !place) {
                for state in facts.states_at(&real) {
                    if let Others::These(who) = facts.others_can_write(&state) {
                        wrong.push(format!("`{}`, and {}", shown(&whole), who.can("change it")));
                        break;
                    }
                }
            }
        }
        wrong.dedup();
        if wrong.is_empty() {
            continue;
        }
        let what = match one.is_a_place() {
            true => format!("It makes {} look for libraries first in", one.of),
            false => format!("Before all other libraries it makes {} load", one.of),
        };
        let asks = match conditional.contains(&one.by[..]) {
            true => " That is so only if the conditions in this unit are met.",
            false => "",
        };
        let why = format!("{what} {}.{asks}", wrong.join(", and "));
        let by = shown(&one.by);
        match findings.iter_mut().find(|known| known.what == by) {
            Some(known) => known.why.push_str(&format!(" {why}")),
            None => findings.push(finding(by, why)),
        }
    }
    findings
}
