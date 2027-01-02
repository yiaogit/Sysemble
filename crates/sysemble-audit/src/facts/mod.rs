//! What is on the disk, gathered once; the rules only read it.

pub(crate) mod access;
pub(crate) mod accounts;
pub(crate) mod conf;
pub(crate) mod contents;
pub(crate) mod crypt;
pub(crate) mod extensions;
pub(crate) mod kernel;
pub(crate) mod kernel_line;
pub(crate) mod ldcache;
pub(crate) mod loader;
pub(crate) mod modprobe;
pub(crate) mod mounts;
pub(crate) mod network;
mod new_accounts;
pub(crate) mod origins;
pub(crate) mod packages;
pub(crate) mod processor;
pub(crate) mod ranges;
pub(crate) mod restarts;
pub(crate) mod rpmdb;
pub(crate) mod search;
pub(crate) mod secrets;
pub(crate) mod ssh;
pub(crate) mod start_accounts;
pub(crate) mod start_commands;
pub(crate) mod start_files;
mod start_lists;
mod start_names;
pub(crate) mod startup;
pub(crate) mod sysctl;
pub(crate) mod tmpfiles;
pub(crate) mod uci;
mod unpackers;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use self::accounts::Accounts;
use self::contents::{Content, Contents};
use self::kernel::Kernels;
use self::kernel_line::KernelLines;
use self::modprobe::Modprobe;
use self::mounts::{ForAll, Mounts};
use self::origins::Claims;
use self::packages::Packages;
use self::processor::Processor;
use self::ssh::Ssh;
use self::startup::{Earlier, Startup};
use self::sysctl::Sysctl;
use self::tmpfiles::AtStart;
use crate::elf::{machine_name, Class, Elf};
use crate::look::{Beside, Look};
use crate::report::System;
use crate::system::Arch;
use crate::text::{cut, sentence, shown};
use crate::tree::{join, split, within, Asked, Found, Later, Meta, Tree, Walk};

/// Where containers and the like have their systems.
const KEPT_THERE: &[&str] = &[
    "/var/lib/docker",
    "/var/lib/containerd",
    "/var/lib/containers",
    "/var/lib/flatpak",
    "/var/lib/machines",
    "/var/lib/lxc",
    "/var/lib/lxd",
    "/var/lib/incus",
];

/// What takes long to gather.
#[derive(Debug)]
pub(crate) struct Slow {
    pub walk: Walk,
    pub contents: Contents,
    pub packages: Arc<Packages>,
    pub startup: Arc<Startup>,
    /// Some are packed, and say which version they are far inside.
    pub kernels: Arc<Kernels>,
}

/// What three of them hang on: what was asked of the tree for each, and what is
/// written anew at the start, for nobody reads that from the disk. In a copy
/// in which all that is the same they are, too.
#[derive(Debug)]
pub(crate) struct HangsOn {
    /// For the names that packages give their files to.
    pub accounts: Arc<Asked>,
    pub packages: Arc<Asked>,
    pub startup: Arc<Asked>,
    pub kernels: Arc<Asked>,
    pub written_later: BTreeMap<Vec<u8>, Later>,
    /// What the scripts of the start did that ask for nothing that is another
    /// one in a copy.
    pub start: Earlier,
}

impl Slow {
    /// Together with the lists of what is written anew at the start: those have
    /// to be read before anything else is.
    /// `start` is what was read before of the start of this disk.
    pub fn read(
        tree: &Tree,
        beside: &[Beside],
        mut start: Earlier,
    ) -> (tmpfiles::Lists, Slow, HangsOn) {
        let lists = changed_at_start(tree);
        let written_later = tree.written_later();
        let (accounts, of_accounts) = tree.noting(|| Accounts::read(tree));
        let read = || Arc::new(Packages::read(tree, &accounts));
        let (packages, of_packages) = tree.noting(read);
        let read = || Startup::once_more(tree, beside, &mut start);
        let (startup, of_startup) = tree.noting(read);
        let (kernels, of_kernels) = tree.noting(|| Arc::new(Kernels::read(tree)));
        let walk = crate::tree::walk(tree);
        let contents = contents::read(tree, &walk.entries);
        let slow = Slow {
            walk,
            contents,
            packages,
            startup: Arc::new(startup),
            kernels,
        };
        let hangs_on = HangsOn {
            accounts: of_accounts,
            packages: of_packages,
            startup: of_startup,
            kernels: of_kernels,
            written_later,
            start,
        };
        (lists, slow, hangs_on)
    }
}

/// The system's own kernels; only without one those on partitions that it never
/// mounts.
fn with_those_beside(own: Arc<Kernels>, look: &Look<'_>) -> Arc<Kernels> {
    if !own.kernels.is_empty() || look.beside.is_empty() {
        return own;
    }
    let beside = look.beside.iter().map(|one| one.kernels.clone());
    Arc::new(beside.fold(Kernels::clone(&own), Kernels::and))
}

pub(crate) struct Facts<'a> {
    pub tree: &'a Tree,
    pub look: &'a Look<'a>,
    pub walk: Walk,
    pub accounts: Accounts,
    pub packages: Arc<Packages>,
    pub claims: Claims,
    pub contents: Contents,
    pub startup: Arc<Startup>,
    pub ssh: Ssh,
    pub kernels: Arc<Kernels>,
    /// What the kernel is told when it starts.
    pub kernel_line: Arc<KernelLines>,
    pub modprobe: Modprobe,
    pub sysctl: Sysctl,
    pub mounts: Mounts,
    /// The places of file systems that keep no rights: [`Mounts::without_rights`].
    pub without_rights: Vec<(Vec<u8>, ForAll)>,
    /// What is otherwise than on the disk once the system has started.
    pub at_start: AtStart,
    /// The processor of the system: as declared, or as the disk says.
    pub machine: Option<Processor>,
    /// What on the disk says so, in a sentence; `None` when it is declared.
    pub machine_by: Option<String>,
    /// Why it is not known although there are programs.
    pub machine_unsure: Option<String>,
    /// The order in which that one has the bytes of a number, by most of its
    /// programs.
    big_endian: Option<bool>,
    /// The option without which the kernels here run no programs with 32 bits,
    /// where the system's processor would.
    no_small_ones: Option<&'static str>,
    /// Directories that are the roots of other systems: containers, places to
    /// `chroot` into. Their programs look for libraries there, not here.
    pub other_roots: Vec<Vec<u8>>,
}

/// Why a program does not run here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Misfit {
    /// It is for another processor.
    Processor,
    /// It is for one like this that has the bytes of a number in the other order.
    Order,
    /// The kernel was built without this, which it would need.
    Kernel(&'static str),
}

impl<'a> Facts<'a> {
    pub fn gather(tree: &'a Tree, look: &'a Look<'a>) -> Facts<'a> {
        let (lists, slow, _) = Slow::read(tree, look.beside, Earlier::default());
        Facts::with(tree, look, lists, slow)
    }

    /// All the others, by what takes long to gather. `lists` is what
    /// [`changed_at_start`] says of this tree.
    pub fn with(
        tree: &'a Tree,
        look: &'a Look<'a>,
        lists: tmpfiles::Lists,
        slow: Slow,
    ) -> Facts<'a> {
        let Slow {
            walk,
            contents,
            packages,
            startup,
            kernels,
        } = slow;
        let other_roots = other_roots(tree, &walk);
        let is_our_own = |path: &[u8]| !other_roots.iter().any(|root| within(path, root));
        let programs = contents.programs.iter();
        let programs = programs.filter(|(_, content)| matches!(content, Content::Elf(_)));
        let programs = programs.map(|(index, _)| &walk.entries[*index].path[..]);
        let programs: Vec<&[u8]> = programs.filter(|path| is_our_own(path)).collect();
        let mut accounts = Accounts::read(tree);
        start_accounts::follow(tree, &startup, &mut accounts);
        start_accounts::by_the_first(&startup, &mut accounts);
        if !walk.damaged {
            accounts.go_without(&|source| accounts::lacks(source, &walk, &startup));
        }
        let claims = Claims::read(tree, look.system.map_or(&[], |system| &system.components));
        let declared = look.system.and_then(|system| system.arch);
        let sysctl = Sysctl::read(tree, &startup, &lists);
        let mounts = Mounts::read(tree, &startup);
        let shown = mounts.mounts.iter();
        let shown = shown.filter(|mount| mount.has("bind") || mount.has("rbind"));
        let shown = shown.filter_map(|mount| Some((tree.directory(&mount.source)?, mount)));
        let shown: Vec<_> = shown
            .map(|(real, mount)| (real, mount.at.clone()))
            .collect();
        // What a link of another system leads to is in that one.
        let is_ours = |link: &[u8], name: &[u8]| {
            let mut kept = KEPT_THERE.iter().map(|place| place.as_bytes());
            is_our_own(link) && !kept.any(|place| within(split(name).0, place))
        };
        tree.learn_names(&walk.links, &shown, is_ours);
        let mut facts = Facts {
            tree,
            look,
            at_start: lists.followed(tree, &walk, &contents, &accounts, &startup.started),
            accounts,
            packages,
            claims,
            ssh: Ssh::read(tree, &startup, &programs),
            kernels: with_those_beside(kernels, look),
            kernel_line: Arc::clone(&startup.kernel_line),
            modprobe: Modprobe::read(tree, &startup),
            sysctl,
            without_rights: mounts.without_rights(tree, look.partitions),
            mounts,
            machine: declared.map(machine),
            machine_by: None,
            machine_unsure: None,
            big_endian: None,
            no_small_ones: None,
            other_roots,
            startup,
            contents,
            walk,
        };
        if facts.machine.is_none() {
            match processor::of_the_system(&facts) {
                Ok(Some((own, by))) => {
                    facts.machine = Some(own);
                    facts.machine_by = Some(by);
                }
                Ok(None) => {}
                Err(why) => facts.machine_unsure = Some(why),
            }
        }
        facts.big_endian = facts.order_of_bytes();
        facts.no_small_ones = facts.runs_no_small_ones();
        facts
    }

    /// The order that most programs for this processor have.
    fn order_of_bytes(&self) -> Option<bool> {
        let (machine, _) = self.machine?;
        let own = self.elves().filter(|(_, _, elf)| elf.machine == machine);
        let (mut big, mut little) = (0, 0);
        for (_, _, elf) in own {
            match elf.big_endian {
                true => big += 1,
                false => little += 1,
            }
        }
        (big != little).then_some(big > little)
    }

    /// Every kernel here says that it was built without what programs with 32
    /// bits need on a processor with 64.
    fn runs_no_small_ones(&self) -> Option<&'static str> {
        let option = match self.machine? {
            (crate::elf::X86_64, _) => "CONFIG_IA32_EMULATION",
            (crate::elf::AARCH64, _) => "CONFIG_COMPAT",
            _ => return None,
        };
        let configs = self.kernels.in_use();
        let known = !configs.is_empty() && self.kernels.without_config().is_empty();
        let without = known && configs.iter().all(|config| !config.is(option, "y"));
        without.then_some(option)
    }

    /// The programs and libraries with where they are.
    pub fn elves(&self) -> impl Iterator<Item = (&[u8], &Meta, &Elf)> {
        self.contents
            .programs
            .iter()
            .filter_map(|(index, content)| {
                let entry = &self.walk.entries[*index];
                match content {
                    Content::Elf(elf) => Some((&entry.path[..], &entry.meta, &**elf)),
                    _ => None,
                }
            })
    }

    /// Whether a command of the start makes just this: `mkdir -p "$d"`.
    pub fn is_made_at_start(&self, path: &[u8]) -> bool {
        start_files::makes(&self.startup.started, path)
    }

    /// Whether a file belongs to a system of its own inside of this one.
    pub fn is_of_another_system(&self, path: &[u8]) -> bool {
        self.system_of(path).is_some()
    }

    /// Where the system is that a file inside of this one belongs to.
    pub fn system_of(&self, path: &[u8]) -> Option<&[u8]> {
        let kept = self.tree.place_of(path, KEPT_THERE).map(str::as_bytes);
        let mut roots = self.other_roots.iter().map(Vec::as_slice);
        kept.or_else(|| roots.find(|place| within(path, place)))
    }

    /// The places of these systems, for whoever says that they were left out. An
    /// empty directory for containers has none in it.
    pub fn systems_inside(&self) -> Vec<String> {
        let files = self.walk.entries.iter();
        let files = files.filter(|entry| !entry.meta.is_directory());
        let places = files.filter_map(|entry| self.system_of(&entry.path));
        let places: BTreeSet<&[u8]> = places.collect();
        places.into_iter().map(shown).collect()
    }

    /// Whether the system can run a file made for another processor, or for its
    /// own.
    pub fn fits(&self, elf: &Elf) -> bool {
        self.misfit(elf).is_none()
    }

    pub fn misfit(&self, elf: &Elf) -> Option<Misfit> {
        let own = self.machine?;
        if !runs(own, (elf.machine, elf.wide)) {
            return Some(Misfit::Processor);
        }
        let same_order = self.big_endian.is_none_or(|big| big == elf.big_endian);
        if elf.machine == own.0 && !same_order {
            return Some(Misfit::Order);
        }
        let small = own.1 && !elf.wide;
        self.no_small_ones.filter(|_| small).map(Misfit::Kernel)
    }

    /// What was not looked at, or only in part, in words.
    pub fn limits(&self) -> Vec<String> {
        const MOST: usize = 40;
        let kernel_line = self.kernel_line.limits();
        let first_start = self.startup.first_start.iter();
        let first_start: Vec<String> = first_start.map(|one| one.says()).collect();
        let faults = self.tree.faults();
        let no_answer = self.accounts.no_answer.iter();
        let no_answer: Vec<String> = no_answer.map(|(_, says)| says.clone()).collect();
        let by_lists = self.startup.by_lists.iter();
        let by_lists: Vec<String> = by_lists.map(|one| one.says()).collect();
        let without_a_name: Vec<String> = self.startup.without_a_name().into_iter().collect();
        let all = [
            &faults,
            &self.startup.another,
            &self.walk.unseen,
            &self.walk.left_out,
            &self.accounts.elsewhere,
            &no_answer,
            &self.accounts.told,
            &first_start,
            &by_lists,
            &self.startup.unseen,
            &self.startup.aside,
            &without_a_name,
            &self.ssh.unseen,
            &self.mounts.unseen,
            &self.kernels.unseen,
            &kernel_line,
            &self.contents.not_searched,
            &self.at_start.unseen,
            &self.at_start.laid_over,
            &self.at_start.not_followed,
        ];
        let all: Vec<&String> = all.into_iter().flatten().collect();
        let mut limits: Vec<String> = all.iter().take(MOST).map(|why| sentence(why)).collect();
        if all.len() > MOST {
            limits.push(format!("And {} more like these.", all.len() - MOST));
        }
        limits
    }

    pub fn system(&self) -> System {
        let mut system = System {
            declared: self.look.system.map(|system| {
                cut(match &system.version {
                    Some(version) => format!("{} {version}", system.name),
                    None => system.name.clone(),
                })
            }),
            packages: self.packages.read.first().map(|(manager, installed)| {
                crate::report::Packages {
                    manager: manager.to_string(),
                    installed: installed.len() as u32,
                }
            }),
            arch: self
                .machine
                .map(|(machine, wide)| machine_name(machine, wide)),
            ..System::default()
        };
        let release = [&b"/etc/os-release"[..], b"/usr/lib/os-release"]
            .iter()
            .find_map(|path| match self.tree.read(path, 64 * 1024) {
                Found::There(bytes) => Some(bytes),
                _ => None,
            })
            .unwrap_or_default();
        for line in release.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
            let Some(sign) = line.iter().position(|b| *b == b'=') else {
                continue;
            };
            let value = startup::systemd::words(&line[sign + 1..]).join(&b' ');
            let value = Some(cut(shown(&value))).filter(|value| !value.is_empty());
            match &line[..sign] {
                b"ID" => system.id = value,
                b"VERSION_ID" => system.version_id = value,
                b"PRETTY_NAME" => system.pretty_name = value,
                _ => {}
            }
        }
        system
    }
}

/// The lines about what is made at every start; and from now on whoever reads
/// a file that is written by one of them is told so.
pub(crate) fn changed_at_start(tree: &Tree) -> tmpfiles::Lists {
    tree.is_other_later(BTreeMap::new());
    let mut lists = tmpfiles::Lists::read(tree);
    let (laid_over, mut other) = extensions::images(tree);
    lists.laid_over = laid_over;
    other.extend(lists.written(tree));
    tree.is_other_later(other);
    lists
}

/// Whether a processor runs programs made for another one, or for itself.
fn runs(own: Processor, its: Processor) -> bool {
    use crate::elf::{AARCH64, ARM, X86, X86_64};
    its == own
        // The older processor's programs run too, and one kind of 32-bit
        // programs for the newer one.
        || matches!((own.0, its.0), (X86_64, X86 | X86_64) | (AARCH64, ARM))
        || (own.0 == its.0 && own.1 && !its.1)
}

fn machine(arch: Arch) -> Processor {
    match arch {
        Arch::X86_64 => (crate::elf::X86_64, true),
        Arch::Aarch64 => (crate::elf::AARCH64, true),
        Arch::Armv7 => (crate::elf::ARM, false),
        Arch::Riscv64 => (crate::elf::RISCV, true),
    }
}

/// A directory with a `usr` in it, and beside that settings, or a shell. What
/// lies as in a root, but for people who debug or build, has neither:
/// `/usr/lib/debug`, the scripts for `gdb`, the headers of a kernel.
fn other_roots(tree: &Tree, walk: &Walk) -> Vec<Vec<u8>> {
    let mut found: Vec<Vec<u8>> = Vec::new();
    for entry in &walk.entries {
        let (above, called) = split(&entry.path);
        if called != b"usr" || above == b"/" || !entry.meta.is_directory() {
            continue;
        }
        let beside = [
            &b"etc"[..],
            b"bin/sh",
            b"usr/bin/sh",
            b"bin/busybox",
            b"usr/bin/busybox",
        ];
        if beside
            .iter()
            .any(|one| tree.entry(&join(above, one)).is_ok())
            && !found.iter().any(|root| within(above, root))
        {
            found.push(above.to_vec());
        }
    }
    found
}

/// Something a loader brings into memory: not a part that is still to be
/// linked, such as a kernel module, and not a memory dump.
pub(crate) fn is_loaded(elf: &Elf) -> bool {
    matches!(elf.class, Class::Fixed | Class::Anywhere)
}

/// A program or library that takes others from the disk: it is for a system like
/// this one, and not for the firmware or a boot loader.
pub(crate) fn is_linked(elf: &Elf) -> bool {
    elf.interpreter.is_some() || elf.is_library() && !elf.needed.is_empty()
}

/// Places with files for other processors and for no processor's programs:
/// firmware, boot loaders, what debuggers read. In two of them lie programs of
/// this system as well: some packages put all of a program there, and others
/// tools to build with. Those are linked, and firmware is linked with nothing.
/// Of a program that was cut off nobody can say whether it is.
pub(crate) fn foreign_place(tree: &Tree, path: &[u8], elf: Option<&Elf>) -> Option<&'static str> {
    const FOREIGN: &[&str] = &[
        "/boot",
        "/efi",
        "/lib/firmware",
        "/usr/lib/firmware",
        "/usr/lib/debug",
        "/usr/lib/grub",
        "/usr/lib/modules",
        "/lib/modules",
    ];
    const MIXED: &[&str] = &["/usr/share", "/usr/src"];
    let unlinked = elf.is_some_and(|elf| !is_linked(elf));
    let foreign = tree.place_of(path, FOREIGN);
    foreign.or_else(|| tree.place_of(path, MIXED).filter(|_| unlinked))
}
