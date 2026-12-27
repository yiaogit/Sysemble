//! Where every file comes from.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::files::{first_of, read_whole, NAMED};
use super::programs::other_systems;
use super::{finding, Verdict};
use crate::facts::contents::Content;
use crate::facts::loader::command;
use crate::facts::packages::{is_of_a_database, LOOKED_IN};
use crate::facts::{is_linked, Facts};
use crate::report::Finding;
use crate::text::{counted, fits, listed, meant, shown};
use crate::tree::{join, name, split, within, Entry, Tree};

/// Settings, what services write, what people keep, and scratch space: made
/// here, not brought by anybody. Programs among it are looked at all the same.
const MADE_HERE: &[&str] = &[
    "/etc",
    "/home",
    "/root",
    "/var",
    "/srv",
    "/tmp",
    "/run",
    "/mnt",
    "/media",
    "/data",
    "/lost+found",
];

/// Where programs are people's own, or on another disk, or made for a moment.
const NOT_THE_SYSTEMS: &[&str] = &[
    "/home", "/root", "/tmp", "/run", "/mnt", "/media", "/srv", "/var/tmp",
];

/// What the rule passes by, by the lists here; behind it stand the files that
/// tools make. All of a note has room for 400 letters.
const NOT_LOOKED_AT: &str = "Not looked at: links; homes, `/srv`, `/mnt`, `/media`, scratch \
                             space; in `/etc` and `/var` what nobody loads or starts; what \
                             package managers keep";

/// Each directory there is named after what it was built from.
const NAMED_AFTER_THEIR_SOURCE: &[&str] = &["/nix/store", "/gnu/store"];

/// Directories that only hold others together: a finding names what is below
/// them.
const ONLY_HOLD: &[&str] = &[
    "/",
    "/usr",
    "/usr/local",
    "/usr/share",
    "/usr/local/share",
    "/usr/lib",
    "/usr/local/lib",
    "/opt",
    "/var",
    "/var/cache",
    "/var/lib",
    "/var/opt",
    "/etc",
    "/boot",
];

/// What the tools of boot loaders fill, with their own parts, menus, and what
/// the firmware starts.
const OF_BOOT_LOADERS: &[&str] = &[
    "/boot/grub",
    "/boot/grub2",
    "/boot/efi",
    "/boot/EFI",
    "/boot/loader",
    "/efi",
];

/// Files that tools make from others when something is installed: a
/// distribution has them, and none of its packages. By the names of their
/// directories, as in all the lists here.
fn made_from_others(path: &[u8]) -> bool {
    let called = name(path);
    let ends = [
        &b".cache"[..],
        b"-cache",
        b".compiled",
        b"locale-archive",
        b"hwdb.bin",
        // The list of manuals in each directory that has some: `install-info`.
        b"/info/dir",
        b"/info/dir.old",
        b"fonts.dir",
        b"fonts.scale",
        b"/.uuid",
        b"ls-R",
    ];
    let of_the_boot = |start: &&[u8]| within(path, b"/boot") && called.starts_with(start);
    let of_a_kernel = within(path, b"/usr/lib/modules") || within(path, b"/lib/modules");
    ends.iter().any(|end| path.ends_with(end))
        || (called.starts_with(b"modules.") && of_a_kernel)
        || [&b"initrd"[..], b"initramfs"].iter().any(of_the_boot)
        || of_the_types(path)
}

/// What `update-mime-database` makes of the types that packages bring in
/// `packages/`: a file with the name of each, and lists of them all.
fn of_the_types(path: &[u8]) -> bool {
    const LISTS: &[&[u8]] = &[
        b"XMLnamespaces",
        b"aliases",
        b"generic-icons",
        b"globs",
        b"globs2",
        b"icons",
        b"magic",
        b"mime.cache",
        b"subclasses",
        b"treemagic",
        b"types",
        b"version",
    ];
    let below = path.strip_prefix(b"/usr/share/mime/").unwrap_or_default();
    LISTS.contains(&below) || below.ends_with(b".xml") && !below.starts_with(b"packages/")
}

/// What a program of the system makes when something is installed or started, by
/// where that lies and by the name of the program: no package has these files,
/// and they do not look like what they are made from. By the names it gives them:
/// something else in the same directory is not its own.
const MADE_BY: &[(&str, &str)] = &[
    ("/usr/lib/fontconfig/cache/*-*.cache-*", "fc-cache"),
    ("/usr/lib/fontconfig/cache/CACHEDIR.TAG", "fc-cache"),
    ("/usr/lib/sysimage/libdnf5/*.toml", "dnf5"),
    ("/usr/lib/sysimage/libdnf5/comps_groups/*.xml", "dnf5"),
    (
        "/usr/lib/sysimage/libdnf5/transaction_history.sqlite*",
        "dnf5",
    ),
    ("/lib/modules/*/initramfs-suffix", "mkinitfs"),
    ("/usr/lib/modules/*/initramfs-suffix", "mkinitfs"),
];

/// And those of which it makes programs.
const PROGRAMS_MADE_BY: &[(&str, &str)] = &[
    ("/etc/console-setup/cached_*.sh", "setupcon"),
    // For the initial memory disk that dracut makes, a copy of itself with all it
    // needs.
    ("/var/lib/dracut/console-setup-dir/bin/setupcon", "setupcon"),
    ("/boot/vmlinuz-0-rescue-*", "dracut"),
    ("/boot/.vmlinuz-0-rescue-*", "dracut"),
    // Modules it builds for each kernel, from the source that a package brought.
    ("/lib/modules/*/updates/dkms/*.ko*", "dkms"),
    ("/usr/lib/modules/*/updates/dkms/*.ko*", "dkms"),
];

/// The program that makes a file, where it is on the disk.
fn made_by(facts: &Facts, list: &[(&str, &str)], path: &[u8]) -> bool {
    list.iter().any(|(place, program)| {
        fits(place.as_bytes(), path) && command(facts.tree, program.as_bytes()).is_some()
    })
}

/// What a tool that puts images together writes down about one, in a directory
/// with its own name: `/usr/lib/sysimage/tdnf/history.db`.
fn is_about_the_image(facts: &Facts, path: &[u8]) -> bool {
    let below = path.strip_prefix(b"/usr/lib/sysimage/").unwrap_or_default();
    let tool = below
        .iter()
        .position(|b| *b == b'/')
        .map(|end| &below[..end]);
    tool.is_some_and(|tool| command(facts.tree, tool).is_some())
}

/// The files that the system uses as swap space by its table of mounts: nothing
/// but the memory of what ran is in them.
fn swap_files(facts: &Facts) -> HashSet<Vec<u8>> {
    let mounts = facts.mounts.mounts.iter();
    let sources = mounts.filter(|mount| mount.is_swap());
    let files = sources.filter(|mount| !within(&mount.source, b"/dev"));
    files
        .filter_map(|mount| facts.tree.resolve(&mount.source).ok())
        .collect()
}

/// The source of a file Python makes: `x/__pycache__/a.cpython-312.pyc` comes
/// from `x/a.py`.
pub(super) fn compiled_from(path: &[u8]) -> Option<Vec<u8>> {
    let (directory, called) = split(path);
    let stem = called.strip_suffix(b".pyc")?;
    let above = directory.strip_suffix(b"/__pycache__")?;
    let module = stem.split(|b| *b == b'.').next()?;
    Some(join(above, &[module, b".py"].concat()))
}

/// Files with the content of one that a package has: a script of the package
/// put them where the firmware or a boot loader finds them. By the number of the
/// file, and of which one it is a copy.
fn copies(facts: &Facts, unknown: &[&Entry]) -> HashMap<Vec<u8>, Vec<u8>> {
    /// A kernel, its parts for each board, and what comes with them: no disk has
    /// more of these.
    const BYTES: u64 = 2 << 30;
    /// Of so many files of one length one is the same, or none.
    const TRIED: usize = 16;
    let mut lengths: HashMap<u64, Vec<&Entry>> = HashMap::new();
    for one in unknown.iter().filter(|one| one.meta.size > 0) {
        lengths.entry(one.meta.size).or_default();
    }
    if lengths.is_empty() {
        return HashMap::new();
    }
    for entry in &facts.walk.entries {
        if entry.meta.is_file() && facts.packages.owns(&entry.path) {
            if let Some(all) = lengths.get_mut(&entry.meta.size) {
                all.push(entry);
            }
        }
    }
    let mut left = BYTES;
    let mut found = HashMap::new();
    for one in unknown {
        let Some(others) = lengths.get_mut(&one.meta.size) else {
            continue;
        };
        // The one with the same name first.
        others.sort_by_key(|other| name(&other.path) != name(&one.path));
        for other in others.iter().take(TRIED) {
            left = left.saturating_sub(one.meta.size);
            if left > 0 && is_the_same(facts, &one.path, &other.path) {
                found.insert(one.path.clone(), other.path.clone());
                break;
            }
        }
    }
    found
}

fn is_the_same(facts: &Facts, one: &[u8], other: &[u8]) -> bool {
    let (Ok(one), Ok(other)) = (facts.tree.open(one), facts.tree.open(other)) else {
        return false;
    };
    let mut parts = [vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]];
    let mut at = 0;
    loop {
        let [first, second] = &mut parts;
        let (Ok(length), Ok(its)) = (one.read_at(first, at), other.read_at(second, at)) else {
            return false;
        };
        if length != its || first[..length] != second[..length] {
            return false;
        }
        if length == 0 {
            return true;
        }
        at += length as u64;
    }
}

/// Without a finding, and why that is no defect:
/// * a file that is declared, or that a package registers;
/// * one that is no program and has the content of a file of a package: a
///   script of that put it there. The note says how many;
/// * what is in homes and scratch space, and what is no program in `/etc` and
///   `/var`: it is made while the system runs or is set up there. A setting stays
///   one when a start script reads it in;
/// * a file tools make from others (caches, lists of modules, what a boot loader
///   is made of): its source is asked, and the note says how many there are.
///   What the kernel could start is none of them;
/// * a package manager's own lists and scripts, but not a program among them;
/// * the swap space of the system, where that is a file;
/// * what is another system's inside of this one: that has its own packages, and
///   the note names it;
/// * a link, a pipe, a device: there is no content that could be out of date.
///
/// That a package registers a file says nothing of what is in it now, which
/// nobody compares here.
pub(crate) fn every_file(facts: &Facts) -> Verdict {
    let system = facts.look.system;
    let packages = &facts.packages;
    if let Some((_, why)) = packages.unread.first() {
        return Verdict::not_answered(&format!("where files come from cannot be said: {why}"));
    }
    if system.is_none() && packages.read.is_empty() {
        return Verdict::not_applicable(format!(
            "There is no declaration that says where files come from, and {LOOKED_IN}."
        ));
    }
    let of_the_system = files_of_the_system(facts);
    let files = &of_the_system.all;
    if files.is_empty() {
        return Verdict::not_answered("not one program or library is on the disk");
    }
    let findings = if files.iter().any(|(_, known)| *known) {
        let mut findings = unclaimed(facts.tree, files);
        for (path, of) in &of_the_system.programs_like {
            let path = shown(path);
            if let Some(one) = findings.iter_mut().find(|one| one.what == path) {
                one.why = format!("{} It is a copy of `{}`.", one.why, shown(of));
            }
        }
        findings
    } else {
        // One finding: this is one mistake, not one in every file.
        let count = files.len();
        let first = files
            .iter()
            .take(NAMED)
            .map(|(entry, _)| shown(&entry.path));
        let first = first_of(&first.collect::<Vec<_>>(), count);
        let named = system.is_none_or(|system| !system.components.is_empty());
        let why = if named {
            format!(
                "Not one of the {count} files of the system belongs to a component or a package: \
                 {first}."
            )
        } else {
            format!(
                "The declaration names no components, so none of the {count} files of the system \
                 has an origin: {first}."
            )
        };
        vec![Finding {
            below: count as u64,
            ..finding("/", why)
        }]
    };
    let gone = gone(facts);
    let gone = match gone.len() {
        0 => String::new(),
        _ => format!(
            "Declared, and nothing of it is on the disk: {}.",
            listed(&gone, 3)
        ),
    };
    let registered = |path: &[u8]| packages.owns(path) && !facts.claims.has(path);
    let registered = files.iter().filter(|(entry, _)| registered(&entry.path));
    let registered = match registered.count() {
        0 => String::new(),
        many => format!(
            "{} only registered: whoever can write to the disk can write to the package database, \
             and what is in them was not compared.",
            counted(many, "file is", "files are")
        ),
    };
    // What starts at boot is looked at wherever it is.
    let verdict = Verdict::of(findings).without(&facts.startup.unseen);
    read_whole(facts, verdict)
        .noting(gone)
        .noting(of_the_system.left_out())
        .noting(other_systems(facts))
        .noting(registered)
}

/// What a declaration's components have to name: paths, and directories with a
/// slash at their end where that says all.
pub(crate) fn without_origin(facts: &Facts) -> Vec<String> {
    unclaimed(facts.tree, &files_of_the_system(facts).all)
        .into_iter()
        .map(|finding| finding.what)
        .collect()
}

/// How many files somebody has to account for.
pub(crate) fn how_many(facts: &Facts) -> usize {
    files_of_the_system(facts).all.len()
}

#[derive(Default)]
struct Files<'a> {
    /// Every file that somebody has to account for, and whether somebody does.
    all: Vec<(&'a Entry, bool)>,
    /// How many were left out because tools make them from others, and how many
    /// of these are in each place that boot loaders fill.
    made: usize,
    of_boot_loaders: BTreeMap<&'static str, usize>,
    /// How many are copies of files of a package.
    copies: usize,
    /// Programs that are copies, and of what: somebody has to account for these
    /// all the same.
    programs_like: BTreeMap<Vec<u8>, Vec<u8>>,
}

impl Files<'_> {
    /// What was not looked at, in words.
    fn left_out(&self) -> String {
        let copies = match self.copies {
            0 => String::new(),
            many => format!(
                "; {}",
                counted(many, "copy of a packaged file", "copies of packaged files")
            ),
        };
        if self.made == 0 {
            return format!("{NOT_LOOKED_AT}{copies}.");
        }
        // The tools of boot loaders fill these places.
        let places: Vec<&&str> = self.of_boot_loaders.keys().collect();
        let by_hand = match places.is_empty() {
            true => String::new(),
            false => format!(
                ", {} in {}, where one put in by hand is not seen",
                self.of_boot_loaders.values().sum::<usize>(),
                listed(&places, places.len())
            ),
        };
        let made = counted(self.made, "file that tools make", "files that tools make");
        format!("{NOT_LOOKED_AT}{copies}; {made}{by_hand}.")
    }
}

fn files_of_the_system<'a>(facts: &'a Facts) -> Files<'a> {
    let packages = &facts.packages;
    let claimed = |path: &[u8]| packages.owns(path) || facts.claims.has(path);
    let of_a_database = |path: &[u8]| is_of_a_database(&facts.tree.called(path));
    let (mut programs, mut linked) = (HashSet::new(), HashSet::new());
    let mut for_others = HashSet::new();
    for (index, content) in &facts.contents.programs {
        if matches!(content, Content::Elf(elf) if !facts.fits(elf)) {
            for_others.insert(*index);
        }
        match content {
            // Package managers keep the scripts of packages among their lists.
            Content::Script(_) if of_a_database(&facts.walk.entries[*index].path) => continue,
            Content::Elf(elf) if is_linked(elf) => linked.insert(*index),
            _ => false,
        };
        programs.insert(*index);
    }
    // What starts at boot is the system's, wherever it is. What a script only
    // reads in is a setting: it does not begin like a script.
    let begins_like_one = |path: &[u8]| {
        let mut mark = [0; 2];
        let file = facts.tree.open(path);
        file.is_ok_and(|file| file.read_at(&mut mark, 0).is_ok()) && &mark == b"#!"
    };
    let started: HashSet<&[u8]> = facts
        .startup
        .started
        .iter()
        .filter_map(|one| one.program.as_deref())
        .chain(facts.startup.scripts.iter().map(Vec::as_slice))
        .chain(facts.startup.first.runs.as_deref())
        .collect();
    let swap = swap_files(facts);
    let mut found = Files::default();
    let mut unknown_programs: HashSet<&[u8]> = HashSet::new();
    for (index, entry) in facts.walk.entries.iter().enumerate() {
        // A link has no content that could be out of date.
        if !entry.meta.is_file() {
            continue;
        }
        let path = &entry.path[..];
        let starts = started.contains(path) && (entry.meta.starts() || begins_like_one(path));
        if !starts && facts.is_of_another_system(path) || swap.contains(path) {
            continue;
        }
        let counts = !facts.tree.is_in(path, MADE_HERE)
            || (programs.contains(&index) && !facts.tree.is_in(path, NOT_THE_SYSTEMS))
            || starts;
        if !counts
            || (of_a_database(path) && !programs.contains(&index))
            || facts.tree.is_in(path, NAMED_AFTER_THEIR_SOURCE)
        {
            continue;
        }
        let its_name = &facts.tree.called(path)[..];
        if !packages.read.is_empty() {
            let mut places = OF_BOOT_LOADERS.iter();
            let place = places.find(|place| within(its_name, place.as_bytes()));
            if let Some(place) = place.filter(|_| !linked.contains(&index)) {
                *found.of_boot_loaders.entry(place).or_default() += 1;
                found.made += 1;
                continue;
            }
            // No such tool makes a program.
            let is_a_program = programs.contains(&index);
            let of_a_tool = made_from_others(its_name)
                || is_about_the_image(facts, its_name)
                || made_by(facts, MADE_BY, its_name);
            if of_a_tool && !is_a_program || made_by(facts, PROGRAMS_MADE_BY, its_name) {
                found.made += 1;
                continue;
            }
        }
        // `x.conf` is made from `x.conf.in` beside it.
        let raw = [path, b".in"].concat();
        let sources = [compiled_from(path), Some(raw)];
        let known = claimed(path) || sources.iter().flatten().any(|source| claimed(source));
        found.all.push((entry, known));
        // What the firmware or a boot loader starts is no program of this
        // system, though it may look like one.
        let runs_here = programs.contains(&index) && !for_others.contains(&index);
        if !known && runs_here && !within(its_name, b"/boot") {
            unknown_programs.insert(path);
        }
    }
    let unknown = found.all.iter().filter(|(_, known)| !known);
    let unknown: Vec<&Entry> = unknown.map(|(entry, _)| *entry).collect();
    let mut copies = copies(facts, &unknown);
    let programs = copies.extract_if(|path, _| unknown_programs.contains(&path[..]));
    found.programs_like = programs.collect();
    found.copies = copies.len();
    for (entry, known) in &mut found.all {
        *known |= copies.contains_key(&entry.path);
    }
    found
}

/// Components of which no file is there: the declaration is out of date.
fn gone(facts: &Facts) -> Vec<String> {
    let components = facts
        .look
        .system
        .map_or(&[][..], |system| &system.components);
    let there = |file: &String| {
        let path = meant(file.trim_end_matches('/'));
        !facts.tree.glob(&path, &mut Vec::new()).is_empty()
    };
    components
        .iter()
        .filter(|component| !component.files.is_empty())
        .filter(|component| !component.files.iter().any(there))
        .map(|component| component.name.clone())
        .collect()
}

#[derive(Default)]
struct Directory<'a> {
    /// Files right in it that nobody claims.
    files: Vec<&'a [u8]>,
    directories: BTreeMap<&'a [u8], Directory<'a>>,
    /// Something in it or below it has an origin.
    claimed: bool,
}

impl Directory<'_> {
    fn count(&self) -> usize {
        self.files.len()
            + self
                .directories
                .values()
                .map(Directory::count)
                .sum::<usize>()
    }

    /// The names of the first files in it, seen from where `path` begins.
    fn first(&self, path: &[u8], names: &mut Vec<String>) {
        for file in self.files.iter().take(NAMED - names.len()) {
            let whole = join(path, name(file));
            names.push(shown(whole.strip_prefix(b"/").unwrap_or(&whole)));
        }
        for (called, directory) in &self.directories {
            if names.len() == NAMED {
                return;
            }
            directory.first(&join(path, called), names);
        }
    }

    fn report(&self, tree: &Tree, path: &[u8], findings: &mut Vec<Finding>) {
        let count = self.count();
        let called = tree.called(path);
        let holds = ONLY_HOLD.iter().any(|only| only.as_bytes() == &called[..]);
        let passes_on = self.files.is_empty() && (holds || self.directories.len() == 1);
        if !self.claimed && count > 1 && !passes_on {
            let mut first = Vec::new();
            self.first(b"", &mut first);
            let why = format!(
                "No component of the declaration and no package accounts for any of the {count} \
                 files below it: {}.",
                first_of(&first, count)
            );
            findings.push(Finding {
                below: count as u64,
                ..finding(format!("{}/", shown(path)), why)
            });
            return;
        }
        for file in &self.files {
            findings.push(finding(
                shown(file),
                "No component of the declaration and no package accounts for it: somebody put it \
                 there, or a tool made it that is not known here.",
            ));
        }
        for (name, directory) in &self.directories {
            directory.report(tree, &join(path, name), findings);
        }
    }
}

/// The files without an origin; a directory where none has one stands for all
/// that is in it.
fn unclaimed(tree: &Tree, files: &[(&Entry, bool)]) -> Vec<Finding> {
    let mut root = Directory::default();
    for (entry, known) in files {
        let mut here = &mut root;
        here.claimed |= known;
        for part in split(&entry.path).0.split(|b| *b == b'/') {
            if !part.is_empty() {
                here = here.directories.entry(part).or_default();
                here.claimed |= known;
            }
        }
        if !known {
            here.files.push(&entry.path);
        }
    }
    let mut findings = Vec::new();
    root.report(tree, b"/", &mut findings);
    findings
}
