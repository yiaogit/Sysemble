//! The places the exam goes by: every list in words, and by the names that has.
//!
//! The names come from `docs/method/places.json`: somebody who had seen no code
//! wrote down, for the sentence of each rule, where on a disk its mistakes
//! would be. They were not taken from the rules: a place these pass over has to
//! be one the exam goes to. What of that page is not planted stands in
//! `left_out.rs` with the reason, and a test holds the two against each other.

use crate::tree::within;

// The words are for whoever writes a list, and the program has no use for them.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct List {
    /// The rule whose sentence it belongs to, and that sentence.
    pub sentence: &'static str,
    /// What is in the list.
    pub words: &'static str,
    /// Each stands for itself and everything below it.
    pub places: &'static [&'static str],
}

impl List {
    pub fn has(&self, path: &[u8]) -> bool {
        let mut places = self.places.iter();
        places.any(|place| within(path, place.as_bytes()))
    }
}

pub(super) const OF_THE_SYSTEM: List = List {
    sentence: "system-files-owned-by-root: what is in the directories of the system belongs to \
               root",
    words: "where a system keeps its programs, libraries and settings, and what it boots",
    places: &[
        "/bin", "/boot", "/efi", "/etc", "/lib", "/lib32", "/lib64", "/libx32", "/opt", "/sbin",
        "/usr",
    ],
};

pub(super) const OF_PEOPLE: List = List {
    sentence: "system-files-owned-by-root, every-file-has-an-origin: a file of the system, and \
               not of somebody",
    words: "where people and services keep what is theirs, and what is there for a while",
    places: &[
        "/data",
        "/home",
        "/lost+found",
        "/media",
        "/mnt",
        "/root",
        "/run",
        "/srv",
        "/tmp",
        "/var",
    ],
};

pub(super) const OTHER_SYSTEMS: List = List {
    sentence: "programs-can-start and the others about every program: every program of this \
               system",
    words: "whole systems that something on this one starts: containers and the like",
    places: &[
        "/var/lib/containerd",
        "/var/lib/containers",
        "/var/lib/docker",
        "/var/lib/flatpak",
        "/var/lib/incus",
        "/var/lib/lxc",
        "/var/lib/lxd",
        "/var/lib/machines",
    ],
};

pub(super) const FOR_A_WHILE: List = List {
    sentence: "every-file-has-an-origin: every program in `/etc` and `/var` is declared, or of a \
               package",
    words: "what is below `/var`, and there for a while only",
    places: &["/var/tmp"],
};

pub(super) const DATABASES: List = List {
    sentence: "every-file-has-an-origin: every file belongs to a component or a package",
    words: "what package managers write down about themselves, which is in no package either",
    places: &[
        "/lib/apk/db",
        "/nix/var",
        "/usr/lib/apk/db",
        "/usr/lib/opkg",
        "/usr/lib/sysimage",
        "/usr/share/rpm",
    ],
};

pub(super) const SCRIPTS_OF_PACKAGES: List = List {
    sentence: "every-file-has-an-origin: every program in `/etc` and `/var` is declared, or of a \
               package",
    words: "the same below `/var`, where they also keep the scripts that a package brings for \
            itself, and write down nowhere which ones these are; none of them is compiled",
    places: &[
        "/var/db/pkg",
        "/var/db/xbps",
        "/var/lib/dpkg",
        "/var/lib/opkg",
        "/var/lib/pacman",
        "/var/lib/rpm",
    ],
};

pub(super) const NOT_STARTED_HERE: List = List {
    sentence: "programs-can-start and the others about every program: every program for this \
               machine",
    words: "what this system starts nothing from: firmware, boot loaders and what they start, \
            what debuggers read, what an emulator starts, and the modules of kernels",
    places: &[
        "/boot",
        "/efi",
        "/lib/firmware",
        "/lib/modules",
        "/usr/lib/debug",
        "/usr/lib/firmware",
        "/usr/lib/grub",
        "/usr/lib/modules",
        "/usr/lib/raspi-firmware",
        "/usr/lib/syslinux",
        "/usr/share/qemu",
    ],
};

pub(super) const AMONG_OTHERS: List = List {
    sentence: "programs-can-start and the others about every program: every program for this \
               machine",
    words: "where programs of this system lie among some for other machines: one that is linked \
            with libraries is this system's, and of one that is not nobody can say it",
    places: &["/usr/share", "/usr/src"],
};

pub(super) const MADE_BY_TOOLS: List = List {
    sentence: "every-file-has-an-origin: every file belongs to a component or a package",
    words: "what the tools of a package manager make where it installs something, which is in no \
            package",
    places: &[
        "/boot/EFI",
        "/boot/efi",
        "/boot/extlinux",
        "/boot/grub",
        "/boot/grub2",
        "/boot/limine",
        "/boot/loader",
        "/boot/syslinux",
        "/efi",
        "/usr/share/mime",
    ],
};

pub(super) const NAMED_AFTER_THEIR_SOURCE: List = List {
    sentence: "every-file-has-an-origin: every file belongs to a component or a package",
    words: "stores in which everything is named after what it was built from",
    places: &["/gnu/store", "/nix/store"],
};

/// All of them, for whoever goes through them.
pub(super) const TABLE: &[&List] = &[
    &OF_THE_SYSTEM,
    &OF_PEOPLE,
    &OTHER_SYSTEMS,
    &FOR_A_WHILE,
    &DATABASES,
    &SCRIPTS_OF_PACKAGES,
    &NOT_STARTED_HERE,
    &AMONG_OTHERS,
    &MADE_BY_TOOLS,
    &NAMED_AFTER_THEIR_SOURCE,
];

/// Many systems have only the names of these: what is in them lies below `/usr`,
/// some of it by two of the names, and the lists have it by both.
pub(super) const ALSO_IN_USR: &[&str] = &["/bin", "/lib", "/lib32", "/lib64", "/libx32", "/sbin"];

/// Not named in a list, for all of `/usr` is, and still a link on many systems:
/// what is in it belongs to one machine, and `/usr` to many.
pub(super) const OF_ONE_MACHINE: &str = "/usr/local";

/// Where services write, by the standard for the directories of a system, and by
/// two names that many have beside it. What else lies below `/var` that does not
/// say: `/var/home`, `/var/etc`.
pub(super) const OF_SERVICES: &[&str] = &[
    "/var/account",
    "/var/backups",
    "/var/cache",
    "/var/crash",
    "/var/db",
    "/var/games",
    "/var/lib",
    "/var/log",
    "/var/mail",
    "/var/spool",
    "/var/www",
    "/var/yp",
];

/// What is there for a while, or made by the kernel.
pub(super) const NOT_KEPT: &[&str] = &[
    "/dev",
    "/proc",
    "/run",
    "/sys",
    "/tmp",
    "/var/lock",
    "/var/run",
    "/var/tmp",
];

/// Names of directories in which something is there to be read: a script in one
/// of them may name any program in its first line, and a program may be for any
/// processor.
pub(super) const EXAMPLES: &[&str] = &[
    "doc", "docs", "example", "examples", "test", "testdata", "tests",
];

/// The same of scripts only.
pub(super) const MODULES: &[&str] = &[
    "dist-packages",
    "node_modules",
    "package-hooks",
    "site-packages",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Each list says what it is about, and names no place twice.
    #[test]
    fn every_list_says_what_is_in_it() {
        for list in TABLE {
            let (sentence, words) = (list.sentence, list.words);
            assert!(sentence.contains(": ") && !words.is_empty(), "{sentence}");
            let rule = sentence.split([':', ',', ' ']).next().unwrap();
            assert!(crate::catalogue::find(rule).is_some(), "{rule}");
            assert!(!list.places.is_empty(), "{words}");
            for place in list.places {
                assert!(place.starts_with('/') && !place.ends_with('/'), "{place}");
                let mut others = list.places.iter().filter(|other| *other != place);
                let inside = |other: &&str| within(place.as_bytes(), other.as_bytes());
                assert_eq!(others.find(|other| inside(other)), None, "{place}");
            }
        }
        // In what is the system's nothing is somebody's, and the other way.
        for place in OF_THE_SYSTEM.places {
            assert!(!OF_PEOPLE.has(place.as_bytes()), "{place}");
        }
    }
}
