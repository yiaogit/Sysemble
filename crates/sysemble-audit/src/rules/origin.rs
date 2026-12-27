//! Where every file comes from.

use std::cell::LazyCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::files::{first_of, read_whole, NAMED};
use super::programs::other_systems;
use super::{finding, Verdict};
use crate::catalogue::Severity;
use crate::facts::contents::Content;
use crate::facts::kernel::UBOOT;
use crate::facts::loader::command;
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
/// tools make.
const NOT_LOOKED_AT: &str = "Not looked at: links; homes, `/srv`, `/mnt`, `/media`, scratch \
                             space; in `/etc` and `/var` all that is no program, settings that \
                             the start goes by among it; what package managers keep";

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
        // The list of manuals in each directory that has some: `install-info`,
        // and `makewhatis` of two kinds.
        b"/info/dir",
        b"/info/dir.old",
        b"/man/mandoc.db",
        b"/man/whatis",
        b"encodings.dir",
        b"fonts.dir",
        b"fonts.scale",
        b"/.uuid",
        b"ls-R",
    ];
    let of_a_kernel = within(path, b"/usr/lib/modules") || within(path, b"/lib/modules");
    // An initial memory disk lies where the boot loader finds it, or beside the
    // modules of its kernel: `uInitrd-6.6`, `initramfs.img`.
    let is_read_first = of_a_kernel || within(path, b"/boot") || within(path, b"/efi");
    let small = called.to_ascii_lowercase();
    let is_a_memory_disk = |word: &&[u8]| small.windows(word.len()).any(|part| part == *word);
    ends.iter().any(|end| path.ends_with(end))
        || (called.starts_with(b"modules.") && of_a_kernel)
        || is_read_first && [&b"initrd"[..], b"initramfs"].iter().any(is_a_memory_disk)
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
];

/// The modules that `dkms` has built from the source that a package brought: for
/// which kernel, and each one's name. It keeps one of each, and puts another one
/// among those of the kernel: in which directory goes by the distribution, so
/// that says nothing of who made what is in it.
fn built_by_dkms(facts: &Facts) -> HashSet<(Vec<u8>, Vec<u8>)> {
    let mut tree_of_its_own = b"/var/lib/dkms".to_vec();
    let more = facts
        .tree
        .glob(b"/etc/dkms/framework.conf.d/*.conf", &mut Vec::new());
    for file in std::iter::once(b"/etc/dkms/framework.conf".to_vec()).chain(more) {
        let text = facts.tree.says(&file, 1 << 20, &mut Vec::new());
        for line in text.unwrap_or_default().split(|b| *b == b'\n') {
            if let Some(place) = line.trim_ascii().strip_prefix(b"dkms_tree=") {
                let place = place.iter().filter(|b| !b"\"'".contains(b));
                tree_of_its_own = place.copied().collect();
            }
        }
    }
    let pattern = join(&tree_of_its_own, b"*/*/*/*/module/*.ko*");
    let kept = facts.tree.glob(&pattern, &mut Vec::new());
    let kept = kept.iter().filter_map(|path| {
        // `<name>/<version>/<kernel>/<processor>/module/<file>`
        let kernel = path.rsplit(|b| *b == b'/').nth(3)?;
        Some((kernel.to_vec(), a_modules_name(name(path))?.to_vec()))
    });
    kept.collect()
}

/// `zfs` for `zfs.ko.xz`: each may be packed otherwise.
fn a_modules_name(file: &[u8]) -> Option<&[u8]> {
    let at = file.windows(3).position(|part| part == b".ko")?;
    matches!(file.get(at + 3), None | Some(b'.')).then_some(&file[..at])
}

/// The kernel that a module lies among those of, and its name.
fn as_a_module(path: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let places = [&b"/usr/lib/modules/"[..], b"/lib/modules/"];
    let below = places.iter().find_map(|place| path.strip_prefix(*place))?;
    let kernel = below.split(|b| *b == b'/').next()?;
    Some((kernel.to_vec(), a_modules_name(name(path))?.to_vec()))
}

/// The program that makes a file, where it is on the disk.
fn made_by(facts: &Facts, list: &[(&str, &str)], path: &[u8]) -> bool {
    list.iter().any(|(place, program)| {
        fits(place.as_bytes(), path) && command(facts.tree, program.as_bytes()).is_some()
    })
}

/// What a tool that puts images together writes down about one, in a directory
/// that is called after it: `/usr/lib/sysimage/tdnf/history.db`,
/// `/usr/lib/sysimage/rpm-ostree-base-db`.
fn is_about_the_image(facts: &Facts, path: &[u8]) -> bool {
    let below = path.strip_prefix(b"/usr/lib/sysimage/").unwrap_or_default();
    let Some(end) = below.iter().position(|b| *b == b'/') else {
        return false;
    };
    let called = &below[..end];
    let brought = |name: &[u8]| {
        let program = command(facts.tree, name);
        program.is_some_and(|program| facts.packages.owns(&program))
    };
    let mut ends = (0..end).filter(|at| called[*at] == b'-');
    command(facts.tree, called).is_some() || ends.any(|end| brought(&called[..end]))
}

/// What programs of packages name of the directories that are called like them:
/// `rpm-ostree` writes `/usr/share/rpm-ostree/treefile.json`. One may have made
/// such a file, or it reads what somebody else put there, and nothing on the disk
/// says which.
#[derive(Default)]
struct NamedByPrograms(HashMap<Vec<u8>, Vec<Vec<u8>>>);

impl NamedByPrograms {
    /// The program that names this file.
    fn which(&mut self, facts: &Facts, path: &[u8]) -> Option<String> {
        let slashes: Vec<usize> = (0..path.len()).filter(|at| path[*at] == b'/').collect();
        slashes.windows(2).rev().find_map(|two| {
            let directory = &path[two[0] + 1..two[1]];
            let named = self.0.entry(directory.to_vec());
            let named = named.or_insert_with(|| NamedByPrograms::ask(facts, directory));
            let from_there = &path[two[0] + 1..];
            let is_named = named.iter().any(|one| one.starts_with(from_there));
            is_named.then(|| shown(directory))
        })
    }

    /// What this program has in itself that begins with its own name and a slash.
    /// Where one text ends and the next one begins, not every program shows.
    fn ask(facts: &Facts, program: &[u8]) -> Vec<Vec<u8>> {
        const MOST: u64 = 256 * 1024 * 1024;
        const LONGEST: usize = 256;
        let real = command(facts.tree, program).filter(|real| facts.packages.owns(real));
        let text = real.and_then(|real| facts.tree.says(&real, MOST, &mut Vec::new()));
        let text = text.unwrap_or_default();
        let start = [program, b"/"].concat();
        let all = text.windows(start.len()).enumerate();
        let all = all.filter(|(_, part)| *part == start);
        all.map(|(at, _)| text[at..text.len().min(at + LONGEST)].to_vec())
            .collect()
    }
}

/// What the boot loaders here go by, wherever they have it, and the directories
/// that are called like them: their tools write all that, or somebody did, and
/// nobody can say which. By the menus that were read for what they tell the
/// kernel.
#[derive(Default)]
struct OfBootLoaders {
    files: HashSet<Vec<u8>>,
    directories: Vec<Vec<u8>>,
}

impl OfBootLoaders {
    fn of(facts: &Facts) -> OfBootLoaders {
        /// What lies beside the menu of one: its own parts, and what else it reads.
        const BESIDE: [(&str, &[u8]); 3] = [
            ("extlinux", b"ldlinux.sys"),
            ("extlinux", b"ldlinux.c32"),
            ("firmware", b"config.txt"),
        ];
        let mut found = OfBootLoaders::default();
        let told = facts.kernel_line.told();
        // What is built into a kernel or stands in the settings of the system is
        // no menu.
        let no_loader = ["kernel", "kernel-install", "device tree"];
        for one in told
            .iter()
            .filter(|one| !no_loader.contains(&&one.loader[..]))
        {
            let Ok(menu) = facts.tree.resolve(&meant(&one.by)) else {
                continue;
            };
            let directory = split(&menu).0;
            let beside = BESIDE.iter().filter(|(loader, _)| *loader == one.loader);
            let beside = beside.map(|(_, file)| join(directory, file));
            found.files.extend(beside);
            // The firmware of a board has no directory: `/boot/firmware` is where its
            // partition is, with kernels and all else on it.
            let is_a_program = one.loader != "firmware";
            let is_its_own = is_a_program && name(directory) == one.loader.as_bytes();
            if is_its_own && !found.directories.iter().any(|known| known == directory) {
                found.directories.push(directory.to_vec());
            }
            found.files.insert(menu);
        }
        found
    }

    /// The directory of theirs that this file is in.
    fn directory(&self, path: &[u8]) -> Option<&[u8]> {
        let mut all = self.directories.iter().map(Vec::as_slice);
        all.find(|directory| within(path, directory))
    }

    /// Whether it is one of theirs that lies among other files, or something that
    /// was made for U-Boot, which has a head of its own in front.
    fn has(&self, facts: &Facts, path: &[u8]) -> bool {
        let is_for_u_boot = || {
            let mut mark = [0; UBOOT.len()];
            let file = facts.tree.open(path);
            file.is_ok_and(|file| file.read_exact_at(&mut mark, 0).is_ok()) && mark == *UBOOT
        };
        self.files.contains(path) || facts.tree.is_in(path, &["/boot", "/efi"]) && is_for_u_boot()
    }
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

/// The source of a file that was compiled from another one: Python makes
/// `x/__pycache__/a.cpython-312.pyc` of `x/a.py`. Its older versions put `a.pyc`
/// or `a.pyo` beside it, and so do others: the name of the source, and one more
/// letter. Emacs makes `a.elc` of `a.el`, Lua `a.luac` of `a.lua`.
pub(super) fn compiled_from(path: &[u8]) -> Option<Vec<u8>> {
    let (directory, called) = split(path);
    if let Some(above) = directory.strip_suffix(b"/__pycache__") {
        let stem = called.strip_suffix(b".pyc")?;
        let module = stem.split(|b| *b == b'.').next()?;
        return Some(join(above, &[module, b".py"].concat()));
    }
    let source = called.strip_suffix(b"c").or(called.strip_suffix(b"o"))?;
    let end = source.rsplit(|b| *b == b'.').next()?;
    (end.len() >= 2 && end.len() < source.len()).then(|| join(directory, source))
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
///   Whether one did stands in what it has written down itself, where it does:
///   `dkms` keeps one of each module, and a script of a package names what it
///   makes and takes away again. What the kernel could start is none of them;
/// * a package manager's own lists and scripts, but not a program among them;
/// * the swap space of the system, where that is a file;
/// * what is another system's inside of this one, or describes it right beside it:
///   that has its own packages, and the note names it;
/// * a link, a pipe, a device: there is no content that could be out of date.
///
/// That a package registers a file says nothing of what is in it now, which
/// nobody compares here.
pub(crate) fn every_file(facts: &Facts) -> Verdict {
    let system = facts.look.system;
    let packages = &facts.packages;
    let unread = packages.unread.first().map(|(_, why)| why);
    let nothing_else = system.is_none() && packages.read.is_empty();
    if let Some(why) = unread.filter(|_| nothing_else) {
        return Verdict::not_answered(&format!("where files come from cannot be said: {why}"));
    }
    if nothing_else {
        return Verdict::not_applicable(format!(
            "There is no declaration that says where files come from, and {}.",
            packages.not_found()
        ));
    }
    let of_the_system = files_of_the_system(facts);
    let files = &of_the_system.all;
    if files.is_empty() {
        return Verdict::not_answered("not one program or library is on the disk");
    }
    let findings = if files.iter().any(|(_, known)| *known) {
        let mut findings = unclaimed(facts.tree, &of_the_system);
        of_the_system.say_what_they_are_like(&mut findings);
        let in_scripts = LazyCell::new(|| facts.packages.places_in_scripts(facts.tree));
        for one in &mut findings {
            let path = meant(&one.what);
            let more = of_a_repository(facts.tree, &path).or_else(|| {
                let (package, named) = in_scripts.whose(facts.tree, &path)?;
                let what = match named.len() + 1 >= path.len() {
                    true => "this".to_string(),
                    false => format!("`{}`", shown(&named)),
                };
                Some(format!(
                    "A script of the package `{package}` names {what}: that may have made it."
                ))
            });
            if let Some(more) = more {
                one.why = format!("{} {more}", one.why);
            }
        }
        // No tool that is meant here makes a program.
        let mut by_programs = NamedByPrograms::default();
        for one in findings.iter_mut().filter(|one| one.below == 0) {
            let path = meant(&one.what);
            if of_the_system.programs.contains(&path[..]) {
                continue;
            }
            if let Some(tool) = by_programs.which(facts, &path) {
                let more = format!(
                    "`{tool}`, a program of a package, names this file itself: that may have made \
                     it."
                );
                one.why = format!("{} {more}", one.why);
                one.severity = Some(Severity::Low);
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
    // One that nobody accounts for can stand where nothing was read; the others are
    // accounted for all the same.
    let unsure = unread.filter(|_| !findings.is_empty()).map(|why| {
        let places: Vec<&String> = findings.iter().map(|one| &one.what).collect();
        let places = listed(&places, NAMED);
        format!("whether a package brought {places} cannot be said: {why}")
    });
    let findings = if unsure.is_some() {
        Vec::new()
    } else {
        findings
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
    let verdict = verdict.without(unsure.as_slice());
    read_whole(facts, verdict)
        .noting(gone)
        .noting(of_the_system.left_out())
        .noting(other_systems(facts))
        .noting(registered)
}

/// What a declaration's components have to name: paths, and directories with a
/// slash at their end where that says all.
pub(crate) fn without_origin(facts: &Facts) -> Vec<String> {
    unclaimed(facts.tree, &files_of_the_system(facts))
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
    of_boot_loaders: BTreeMap<String, usize>,
    /// The copies of files of a package.
    copies: HashSet<Vec<u8>>,
    /// Programs that are copies, and of what: somebody has to account for these
    /// all the same.
    programs_like: BTreeMap<Vec<u8>, Vec<u8>>,
    /// All programs that nobody accounts for, and modules of the kernel.
    programs: HashSet<&'a [u8]>,
}

impl Files<'_> {
    /// Somebody has to account for a program that is a copy of one that a package
    /// has. Whoever does wants to know that it is one.
    fn say_what_they_are_like(&self, findings: &mut [Finding]) {
        for one in findings {
            let path = meant(&one.what);
            if one.below == 0 {
                if let Some(of) = self.programs_like.get(&path) {
                    one.why = format!("{} It is a copy of `{}`.", one.why, shown(of));
                }
                continue;
            }
            let mut below = self.programs_like.range(path.clone()..);
            let below: Vec<_> = below
                .by_ref()
                .take_while(|(copy, _)| copy.starts_with(&path))
                .collect();
            if let Some((copy, of)) = below.first() {
                one.why = format!(
                    "{} {} of programs of packages, as `{}` is of `{}`.",
                    one.why,
                    counted(below.len(), "of them is a copy", "of them are copies"),
                    shown(&copy[path.len()..]),
                    shown(of)
                );
            }
        }
    }

    /// What was not looked at, in words.
    fn left_out(&self) -> String {
        let copies = match self.copies.len() {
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
        let places: Vec<&String> = self.of_boot_loaders.keys().collect();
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

/// Where a directory is what `git` made of a repository: that says there from
/// where it is.
fn of_a_repository(tree: &Tree, path: &[u8]) -> Option<String> {
    let directory = path.strip_suffix(b"/")?;
    let own = directory.ends_with(b"/.git").then(|| directory.to_vec());
    let settings = join(&own.unwrap_or_else(|| join(directory, b".git")), b"config");
    let says = tree.says(&settings, 1 << 20, &mut Vec::new())?;
    let mut lines = says.split(|b| *b == b'\n');
    let from = lines.find_map(|line| {
        let (key, value) = line.split_at(line.iter().position(|b| *b == b'=')?);
        (key.trim_ascii() == b"url").then(|| shown(value[1..].trim_ascii()))
    })?;
    Some(format!(
        "They are what `git` got from `{from}`, by what `{}` says.",
        shown(&settings)
    ))
}

fn files_of_the_system<'a>(facts: &'a Facts) -> Files<'a> {
    let packages = &facts.packages;
    let claimed = |path: &[u8]| packages.owns(path) || facts.claims.has(path);
    // A file can have several names, and a package knows one of them.
    let entries = facts.walk.entries.iter();
    let several = entries.filter(|entry| entry.meta.is_file() && entry.meta.links > 1);
    let several = several.filter(|entry| claimed(&entry.path));
    let several: HashSet<(u64, u64)> = several.map(|entry| entry.meta.place).collect();
    let is_another_name =
        |entry: &Entry| entry.meta.links > 1 && several.contains(&entry.meta.place);
    let of_a_database = |path: &[u8]| packages.keeps(facts.tree, path);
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
    let started: HashSet<&[u8]> = facts.startup.runs().collect();
    let swap = swap_files(facts);
    let of_boot_loaders = OfBootLoaders::of(facts);
    let of_dkms = LazyCell::new(|| built_by_dkms(facts));
    let beside_a_system = beside_other_systems(facts);
    let mut found = Files::default();
    let mut unknown_programs: HashSet<&[u8]> = HashSet::new();
    for (index, entry) in facts.walk.entries.iter().enumerate() {
        // A link has no content that could be out of date.
        if !entry.meta.is_file() {
            continue;
        }
        let path = &entry.path[..];
        let runs = || entry.meta.starts() || begins_like_one(path);
        let starts = started.contains(path) && (facts.startup.is_given_to_run(path) || runs());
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
        // What describes a system inside of this one belongs to whoever keeps that.
        if !programs.contains(&index) && beside_a_system.contains(split(path).0) {
            continue;
        }
        if !packages.read.is_empty() {
            let place = facts
                .tree
                .place_of(path, OF_BOOT_LOADERS)
                .map(str::as_bytes);
            let place = place.or_else(|| of_boot_loaders.directory(path));
            if let Some(place) = place.filter(|_| !linked.contains(&index)) {
                *found.of_boot_loaders.entry(shown(place)).or_default() += 1;
                found.made += 1;
                continue;
            }
            // No such tool makes a program.
            let is_a_program = programs.contains(&index);
            let of_a_tool = || {
                made_from_others(its_name)
                    || made_by(facts, MADE_BY, its_name)
                    || !claimed(path)
                        && (is_about_the_image(facts, its_name)
                            || of_boot_loaders.has(facts, path)
                            || packages.have_a_script_for(facts.tree, path))
            };
            let is_built = || {
                let module = as_a_module(its_name).filter(|_| !claimed(path));
                module.is_some_and(|module| of_dkms.contains(&module))
            };
            let is_made = !is_a_program && of_a_tool()
                || made_by(facts, PROGRAMS_MADE_BY, its_name)
                || is_built();
            if is_made {
                found.made += 1;
                continue;
            }
        }
        // `x.conf` is made from `x.conf.in` beside it. A source can be there by a
        // link.
        let raw = [path, b".in"].concat();
        let sources = [compiled_from(path), Some(raw)];
        let mut sources = sources.into_iter().flatten();
        let has_an_origin = |source: Vec<u8>| {
            claimed(&source) || facts.tree.resolve(&source).is_ok_and(|real| claimed(&real))
        };
        let known = claimed(path) || is_another_name(entry) || sources.any(has_an_origin);
        found.all.push((entry, known));
        // What the firmware or a boot loader starts is no program of this
        // system, though it may look like one.
        let runs_here = programs.contains(&index) && !for_others.contains(&index);
        if !known && runs_here && !within(its_name, b"/boot") {
            unknown_programs.insert(path);
        }
        // A module is one of the kernel's.
        let is_code = programs.contains(&index) || starts || as_a_module(its_name).is_some();
        if !known && is_code {
            found.programs.insert(path);
        }
    }
    let unknown = found.all.iter().filter(|(_, known)| !known);
    let unknown: Vec<&Entry> = unknown.map(|(entry, _)| *entry).collect();
    let mut copies = copies(facts, &unknown);
    let programs = copies.extract_if(|path, _| unknown_programs.contains(&path[..]));
    found.programs_like = programs.collect();
    for (entry, known) in &mut found.all {
        *known |= copies.contains_key(&entry.path);
    }
    found.copies = copies.into_keys().collect();
    found
}

/// Directories with nothing in them but whole systems, and what whoever keeps
/// these has written down about each: `/.snapshots/1` with the `info.xml` of the
/// snapshot.
fn beside_other_systems<'a>(facts: &'a Facts) -> HashSet<&'a [u8]> {
    let mut found: HashSet<&[u8]> = HashSet::new();
    let above = facts.other_roots.iter().map(|root| split(root).0);
    found.extend(above.filter(|above| *above != b"/"));
    let directories = facts.walk.entries.iter();
    let directories = directories.filter(|entry| entry.meta.is_directory());
    for entry in directories {
        if !facts.other_roots.contains(&entry.path) {
            found.remove(split(&entry.path).0);
        }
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
    /// Something in it or below it has an origin, and is no copy of a file of a
    /// package.
    claimed: bool,
    /// How many are such copies, right in it: a few of them say nothing of what
    /// lies beside them.
    copies: usize,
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

    fn all_copies(&self) -> usize {
        let below = self.directories.values().map(Directory::all_copies);
        self.copies + below.sum::<usize>()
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
        let copies = self.all_copies();
        if !self.claimed && copies < count && count > 1 && !passes_on {
            let mut first = Vec::new();
            self.first(b"", &mut first);
            let mut why = format!(
                "No component of the declaration and no package accounts for any of the {count} \
                 files below it: {}.",
                first_of(&first, count)
            );
            if copies > 0 {
                let more = counted(copies, "more there is a copy", "more there are copies");
                why.push_str(&format!(" {more} of packaged files."));
            }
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
fn unclaimed(tree: &Tree, files: &Files) -> Vec<Finding> {
    let mut root = Directory::default();
    for (entry, known) in &files.all {
        let is_a_copy = files.copies.contains(&entry.path);
        let claims = *known && !is_a_copy;
        let mut here = &mut root;
        here.claimed |= claims;
        for part in split(&entry.path).0.split(|b| *b == b'/') {
            if !part.is_empty() {
                here = here.directories.entry(part).or_default();
                here.claimed |= claims;
            }
        }
        here.copies += usize::from(is_a_copy);
        if !known {
            here.files.push(&entry.path);
        }
    }
    let mut findings = Vec::new();
    root.report(tree, b"/", &mut findings);
    findings
}
