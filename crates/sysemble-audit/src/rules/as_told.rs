//! Programs that do whatever they are told. Marked to run as root such a one is
//! root for everybody who may start it, and no package brings one like that. So
//! where a package database has only the names of files, that it has the name of
//! one of these accounts for nothing.
//!
//! They are the ones that are on most systems; others can be told as much. Not
//! among them are busybox and toybox, though they are shells and `find`, too:
//! many programs in one, they give root back before they are any but a few of
//! them, and small systems do install them so.

use std::cell::OnceCell;
use std::collections::HashMap;

use crate::facts::search::Word;
use crate::facts::Facts;
use crate::text::shown;
use crate::tree::{name, Found, Kind};

/// What they do, and how they are called. `*` stands for a version or a variant
/// behind the name, or for nothing: `python3.12`, `vim.basic`, `gdb-multiarch`.
#[rustfmt::skip]
const TABLE: &[(&str, &[&str])] = &[
    ("runs every command it is given", &[
        "ash", "bash*", "csh", "dash", "fish", "ksh*", "mksh*", "posh", "rbash", "sash", "sh",
        "tcsh", "yash", "zsh*",
    ]),
    ("runs every piece of code it is given", &[
        "awk", "bun", "deno", "erl", "expect", "gawk*", "gdb*", "guile*", "java", "julia", "lua*",
        "luajit*", "mawk", "nawk", "node*", "nodejs*", "original-awk", "perl*", "php*", "pypy*",
        "python*", "ruby*", "tclsh*", "wish*",
    ]),
    ("starts every program it is told to", &[
        "capsh", "chroot", "chrt", "env", "find", "flock", "gdbserver", "git", "gmake", "ionice",
        "ld-linux*", "ld-musl*", "ld.so", "ltrace", "make", "nice", "nohup", "nsenter", "parallel",
        "run-parts", "script", "setarch", "setpriv", "setsid", "start-stop-daemon", "stdbuf",
        "strace", "systemd-run", "taskset", "time", "timeout", "unshare", "watch", "xargs",
    ]),
    ("edits every file, and starts programs from inside", &[
        "ed", "emacs*", "ex", "jed", "joe", "mg", "micro", "nano", "nvi", "nvim", "rvim", "vi",
        "view", "vim*", "zile",
    ]),
    ("shows every file, and starts programs from inside", &["less", "more", "most"]),
    ("writes whatever it is told over every file", &[
        "cp", "curl", "dd", "install", "ln", "mv", "patch", "sed", "sort", "tee", "wget*",
    ]),
    ("packs up every file, and writes over every file", &[
        "7z", "bsdtar", "cpio", "rsync", "tar", "unzip", "zip",
    ]),
    ("lets everybody change every file", &["chgrp", "chmod", "chown", "setcap", "setfacl"]),
    ("tells the first program what to start", &["systemctl"]),
    ("installs every package it is given, and starts what is in it", &[
        "apk", "apt", "apt-get", "dpkg", "opkg", "pacman", "rpm",
    ]),
    ("starts containers that can have every directory of the system", &[
        "crun", "ctr", "docker", "nerdctl", "podman", "runc",
    ]),
];

/// Whether a program with this name is meant by one of the table.
fn is_called(entry: &str, called: &str) -> bool {
    let Some(stem) = entry.strip_suffix('*') else {
        return entry == called;
    };
    let rest = called.strip_prefix(stem);
    let version = |rest: &str| rest.starts_with(|c: char| c.is_ascii_digit() || "-.".contains(c));
    rest.is_some_and(|rest| rest.is_empty() || version(rest))
}

/// What a program that is called so does.
fn by_name(called: &[u8]) -> Option<&'static str> {
    let called = std::str::from_utf8(called).ok()?;
    let mut rows = TABLE.iter();
    let row = rows.find(|(_, names)| names.iter().any(|entry| is_called(entry, called)))?;
    Some(row.0)
}

pub(super) struct AsTold<'a> {
    facts: &'a Facts<'a>,
    /// What programs do by the name of a link that leads to them, and the name.
    links: OnceCell<HashMap<Vec<u8>, (&'static str, String)>>,
}

impl<'a> AsTold<'a> {
    pub fn of(facts: &'a Facts<'a>) -> AsTold<'a> {
        AsTold {
            facts,
            links: OnceCell::new(),
        }
    }

    /// `it starts every program it is told to`, when this is one of them, by its
    /// own name or by a link's: `python3` may lead to anything.
    pub fn does(&self, path: &[u8]) -> Option<String> {
        let own = by_name(name(path)).map(|does| format!("it {does}"));
        let does = own.or_else(|| {
            let (does, called) = self.links.get_or_init(|| self.by_links()).get(path)?;
            Some(format!("as `{called}` it {does}"))
        })?;
        (!self.is_many_in_one(path)).then_some(does)
    }

    fn by_links(&self) -> HashMap<Vec<u8>, (&'static str, String)> {
        let entries = self.facts.walk.entries.iter();
        let links = entries.filter(|entry| entry.meta.kind == Kind::Link);
        let known = links.filter_map(|link| {
            let called = name(&link.path);
            let does = by_name(called)?;
            let real = self.facts.tree.resolve(&link.path).ok()?;
            Some((real, (does, shown(called))))
        });
        known.collect()
    }

    /// By its own name it can be any of the many.
    fn is_many_in_one(&self, path: &[u8]) -> bool {
        const PROGRAM_MAX: u64 = 64 * 1024 * 1024;
        const MARKS: [Word; 2] = [Word::new(b"BusyBox v"), Word::new(b"toybox")];
        let own = name(path);
        if own.starts_with(b"busybox") || own.starts_with(b"toybox") {
            return true;
        }
        match self.facts.tree.read(path, PROGRAM_MAX) {
            Found::There(bytes) => MARKS.iter().any(|mark| mark.is_in(&bytes)),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_can_have_a_version_behind_it() {
        for called in [
            "find",
            "python3",
            "python3.12",
            "perl5.38-x86_64-linux-gnu",
            "vim.basic",
            "emacs-gtk",
            "gdb-multiarch",
            "ld-linux-x86-64.so.2",
        ] {
            assert!(by_name(called.as_bytes()).is_some(), "{called}");
        }
        for called in [
            "findmnt",
            "envsubst",
            "pythonw",
            "vimtutor",
            "install-info",
            "sed.x",
        ] {
            assert!(by_name(called.as_bytes()).is_none(), "{called}");
        }
    }

    /// Packages do bring these with such marks.
    #[test]
    fn what_packages_mark_is_not_in_the_table() {
        for called in [
            "at",
            "bbsuid",
            "bwrap",
            "chage",
            "chfn",
            "chrome-sandbox",
            "chsh",
            "crontab",
            "dbus-daemon-launch-helper",
            "doas",
            "dotlockfile",
            "dumpcap",
            "exim4",
            "expiry",
            "firejail",
            "fusermount3",
            "gpasswd",
            "grub2-set-bootflag",
            "ksu",
            "man",
            "mandb",
            "mount",
            "mount.cifs",
            "mount.nfs",
            "mtr-packet",
            "newgidmap",
            "newgrp",
            "newuidmap",
            "ntfs-3g",
            "pam_timestamp_check",
            "passwd",
            "ping",
            "pkexec",
            "polkit-agent-helper-1",
            "pppd",
            "procmail",
            "schroot",
            "screen",
            "sendmail",
            "sg",
            "snap-confine",
            "ssh-agent",
            "ssh-keysign",
            "su",
            "sudo",
            "sudo.ws",
            "sudoedit",
            "umount",
            "unix_chkpwd",
            "utempter",
            "wall",
            "write",
            "Xorg.wrap",
        ] {
            assert!(by_name(called.as_bytes()).is_none(), "{called}");
        }
    }
}
