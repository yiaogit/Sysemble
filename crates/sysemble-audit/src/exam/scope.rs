//! Where a rule has to look, by what the rule says of itself and by what
//! somebody made of that who had not seen it: a place it has lost would else be
//! missing in the exam as well. The places themselves are in `lists.rs`.

use super::ground::{Directory, Ground};
use super::lists::*;
use crate::look::Look;
use crate::text::fits;
use crate::tree::{join, within, Found, Tree};

fn parts(path: &[u8]) -> impl Iterator<Item = &[u8]> {
    path.split(|b| *b == b'/').filter(|part| !part.is_empty())
}

/// What a file is, for the question where it comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Script,
    Compiled,
    /// Whatever it is, it cannot be started.
    Other,
}

/// Places whose scripts are for one program, and where that lies. Packages put
/// them there also where the system does without it, and nobody starts them
/// then.
const FOR_ONE_PROGRAM: &[(&[&str], &[&str])] = &[
    (
        &["/etc/sv", "/usr/share/runit"],
        &[
            "/usr/bin/runsv",
            "/usr/sbin/runsv",
            "/bin/runsv",
            "/sbin/runsv",
        ],
    ),
    (
        &["/usr/lib/systemd", "/lib/systemd"],
        &["/usr/lib/systemd/systemd", "/lib/systemd/systemd"],
    ),
    (
        &["/usr/lib/dracut", "/lib/dracut"],
        &["/usr/bin/dracut", "/usr/sbin/dracut"],
    ),
    (
        &["/usr/lib/NetworkManager"],
        &["/usr/sbin/NetworkManager", "/usr/bin/NetworkManager"],
    ),
    (
        &["/usr/lib/kernel/install.d"],
        &["/usr/bin/kernel-install", "/bin/kernel-install"],
    ),
    (
        &["/usr/lib/networkd-dispatcher"],
        &["/usr/bin/networkd-dispatcher"],
    ),
    (
        &["/usr/lib/pm-utils"],
        &["/usr/sbin/pm-suspend", "/usr/bin/pm-suspend"],
    ),
    (
        &["/usr/share/initramfs-tools"],
        &["/usr/sbin/update-initramfs", "/usr/bin/update-initramfs"],
    ),
];

fn for_nobody(tree: &Tree) -> Vec<&'static str> {
    let is_there = |path: &&str| tree.stat(path.as_bytes()).is_some();
    let without = |(_, by): &&(&[&str], &[&str])| !by.iter().any(is_there);
    let all = FOR_ONE_PROGRAM.iter().filter(without);
    all.flat_map(|(places, _)| places.iter().copied()).collect()
}

/// What a component of the declaration says is its.
struct Claim {
    parts: Vec<Vec<u8>>,
    /// A whole directory.
    whole: bool,
}

pub(super) struct Scope {
    /// Containers and places to `chroot` into, with programs of their own.
    other_systems: Vec<Vec<u8>>,
    /// There is a package database with packages in it.
    pub packages: bool,
    /// Directories whose scripts nobody on this disk goes through.
    for_nobody: Vec<&'static str>,
    claims: Vec<Claim>,
}

impl Scope {
    pub fn of(tree: &Tree, look: &Look<'_>, ground: &Ground) -> Scope {
        let is_a_root = |directory: &Directory| {
            let has = |name: &[u8]| tree.entry(&join(&directory.path, name)).is_ok();
            let others = [
                &b"bin"[..],
                b"etc",
                b"lib",
                b"lib64",
                b"sbin",
                b"usr/bin/sh",
                b"usr/bin/busybox",
            ];
            let usr = ground.directory(&join(&directory.path, b"usr"));
            directory.path != b"/" && usr.is_some() && others.iter().any(|name| has(name))
        };
        let roots = ground.directories.iter().filter(|one| is_a_root(one));
        let components = look.system.into_iter().flat_map(|one| &one.components);
        Scope {
            other_systems: roots.map(|one| one.path.clone()).collect(),
            packages: has_packages(tree),
            for_nobody: for_nobody(tree),
            claims: components
                .flat_map(|one| &one.files)
                .map(|file| claim(tree, file))
                .collect(),
        }
    }

    /// "No file that everybody gets to can be changed by everybody": whoever
    /// cannot get to one cannot change it.
    pub fn everybody_gets_there(directory: &Directory) -> bool {
        directory.open
    }

    /// "What is in the directories of the system belongs to root, and what root
    /// starts at boot nobody else can change": what is where a system keeps
    /// them.
    pub fn is_the_systems(directory: &Directory) -> bool {
        OF_THE_SYSTEM.has(directory.called())
    }

    /// Programs and libraries are what they are wherever somebody puts them,
    /// but people may have their own.
    pub fn may_hold_programs_of_the_system(directory: &Directory) -> bool {
        let called = directory.called();
        !OF_PEOPLE.has(called) && !OF_THE_SYSTEM.has(called)
    }

    /// Settings kept in another place than usual, as a system may that puts
    /// each of its parts into a directory of its own.
    pub fn holds_settings_elsewhere(directory: &Directory) -> bool {
        Scope::may_hold_programs_of_the_system(directory)
            && parts(&directory.path).any(|part| part == b"etc")
    }

    /// "Every program for this machine": of this system, and to be started on
    /// it. A program that is linked with libraries says so itself.
    pub fn holds_programs(&self, directory: &Directory, linked: bool) -> bool {
        let called = directory.called();
        !NOT_STARTED_HERE.has(called)
            && !self.is_of_another(directory)
            && (linked || !AMONG_OTHERS.has(called))
    }

    /// It belongs to a system inside of this one.
    pub fn is_of_another(&self, directory: &Directory) -> bool {
        let mut roots = self.other_systems.iter();
        OTHER_SYSTEMS.has(directory.called()) || roots.any(|root| within(&directory.path, root))
    }

    /// "Outside `/dev`": in the `/dev` of a system inside of this one the null
    /// device is where it belongs.
    pub fn is_outside_of_dev(&self, directory: &Directory) -> bool {
        let is_dev = |part: &[u8]| part == b"dev";
        !(self.is_of_another(directory) && parts(&directory.path).any(is_dev))
    }

    /// "Every owner is one the account files have": the files of a system inside
    /// of this one belong to its own accounts, but what a container writes into a
    /// volume is on this system when the container is gone.
    pub fn is_for_accounts_here(&self, directory: &Directory) -> bool {
        const VOLUMES: [&[u8]; 2] = [
            b"/var/lib/docker/volumes",
            b"/var/lib/containers/storage/volumes",
        ];
        let called = directory.called();
        called == b"/var/lib/docker"
            || VOLUMES.iter().any(|place| within(called, place))
            || !self.is_of_another(directory)
    }

    /// A directory whose scripts are there to be started. In what is there to be
    /// read, a first line may say anything.
    pub fn is_for_scripts(&self, directory: &Directory) -> bool {
        let to_be_read = |part: &[u8]| {
            let mut names = TO_BE_READ.iter();
            names.any(|name| name.as_bytes() == part)
        };
        let mut nobodys = self.for_nobody.iter();
        let for_nobody = nobodys.any(|place| within(directory.called(), place.as_bytes()));
        self.holds_programs(directory, true)
            && !for_nobody
            && !parts(&directory.path).any(to_be_read)
    }

    pub fn is_of_the_settings(path: &[u8]) -> bool {
        within(path, b"/etc")
    }

    /// Whether a directory on the way is named after another processor than
    /// the system's: a part for each kind of machine, and the right one is
    /// chosen when it is started.
    pub fn is_named_after(directory: &Directory, processor: &[&str]) -> bool {
        let between = |b: &u8| matches!(b, b'/' | b'-' | b'.' | b'+');
        let whole = directory.path.split(between);
        let smaller = directory.path.split(|b| between(b) || *b == b'_');
        whole
            .chain(smaller)
            .any(|part| processor.iter().any(|name| name.as_bytes() == part))
    }

    /// "Each file in the system's directories and program in `/etc` and `/var`
    /// is declared, of a package, or made of such files": what is made here, such
    /// as settings, does not count, but programs among that.
    pub fn needs_an_origin(&self, directory: &Directory, kind: Kind) -> bool {
        let (path, called) = (&directory.path[..], directory.called());
        let made_here = OF_PEOPLE.has(called) || Scope::is_of_the_settings(called);
        let programs_count = (Scope::is_of_the_settings(called) || within(called, b"/var"))
            && !OTHER_SYSTEMS.has(called)
            && !FOR_A_WHILE.has(called);
        // A package manager compiles nothing of its own.
        let is_its_own = DATABASES.has(called) || SCRIPTS_OF_PACKAGES.has(called);
        (!made_here || (kind != Kind::Other && programs_count))
            && !self.is_of_another(directory)
            && (kind == Kind::Compiled || !is_its_own)
            && !NAMED_AFTER_THEIR_SOURCE.has(called)
            && !(self.packages && MADE_BY_TOOLS.has(called))
            && !self.is_claimed(&join(path, b"amber10"))
    }

    /// Whether a component has a file of no special name at this place.
    fn is_claimed(&self, path: &[u8]) -> bool {
        let its: Vec<&[u8]> = parts(path).collect();
        self.claims.iter().any(|claim| {
            let long_enough = match claim.whole {
                true => its.len() > claim.parts.len(),
                false => its.len() == claim.parts.len(),
            };
            long_enough
                && claim
                    .parts
                    .iter()
                    .zip(&its)
                    .all(|(own, part)| fits(own, part))
        })
    }
}

/// A path of the declaration by where it is: a directory with everything in it
/// when it ends with `/`, and `*` stands for any part of a name.
fn claim(tree: &Tree, file: &str) -> Claim {
    let all: Vec<&[u8]> = parts(file.as_bytes()).collect();
    let whole = file.ends_with('/');
    // Links on the way to the first name with a star are followed; the last
    // name of a file may be a link itself.
    let plain = all.iter().take_while(|part| !part.contains(&b'*')).count();
    let on_the_way = if whole {
        plain
    } else {
        plain.min(all.len().saturating_sub(1))
    };
    let mut start = Vec::new();
    for part in &all[..on_the_way] {
        start = join(&start, part);
    }
    let start = tree.directory(&start).unwrap_or(start);
    // Nothing but a star has a meaning in it.
    let as_written = |part: &[u8]| {
        let mut written = Vec::new();
        for byte in part {
            if matches!(byte, b'?' | b'[' | b'\\') {
                written.push(b'\\');
            }
            written.push(*byte);
        }
        written
    };
    let rest = all[on_the_way..].iter().copied();
    Claim {
        parts: parts(&start).chain(rest).map(as_written).collect(),
        whole,
    }
}

/// Whether some package is installed, by any database this could be.
fn has_packages(tree: &Tree) -> bool {
    let says = |path: &[u8], holds: &dyn Fn(&[u8]) -> bool| match tree.read(path, 256 << 20) {
        Found::There(bytes) => bytes.split(|b| *b == b'\n').any(holds),
        _ => false,
    };
    let installed = |line: &[u8]| line.starts_with(b"Status:") && line.ends_with(b" installed");
    let named = |line: &[u8]| line.starts_with(b"P:");
    [
        &b"/var/lib/dpkg/status"[..],
        b"/var/lib/opkg/status",
        b"/usr/lib/opkg/status",
    ]
    .iter()
    .any(|path| says(path, &installed))
        || [&b"/lib/apk/db/installed"[..], b"/usr/lib/apk/db/installed"]
            .iter()
            .any(|path| says(path, &named))
        || !tree.list(b"/var/lib/pacman/local").is_empty()
        || !tree
            .glob(b"/var/db/pkg/*/*/SLOT", &mut Vec::new())
            .is_empty()
        || !tree
            .glob(b"/var/db/xbps/pkgdb-*.plist", &mut Vec::new())
            .is_empty()
        || [
            &b"/var/lib/rpm"[..],
            b"/usr/lib/sysimage/rpm",
            b"/usr/share/rpm",
        ]
        .iter()
        .any(|place| has_rpms(tree, place))
}

/// `rpm` makes an empty database wherever it is started.
fn has_rpms(tree: &Tree, place: &[u8]) -> bool {
    let holds = |name: &[u8], most: u64| {
        let file = tree.stat(&join(place, name));
        file.is_some_and(|(_, meta)| meta.is_file() && meta.size > most)
    };
    holds(b"rpmdb.sqlite", 1 << 20) || holds(b"Packages.db", 0) || holds(b"Packages", 0)
}
