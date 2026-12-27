//! The first program: which one the kernel starts, and whether it is one whose
//! ways are known here.

use super::starts::is_many_in_one;
use crate::facts::kernel_line::KernelLines;
use crate::text::shown;
use crate::tree::{name, tell, Nowhere, Tree};

/// The first programs that are known: each reads files of its own, and those
/// of the others mean nothing to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Init {
    Systemd,
    Busybox,
    SysV,
    /// OpenWrt's.
    Procd,
    OpenRc,
    Runit,
    S6,
    Dinit,
    Finit,
    Upstart,
}

impl Init {
    /// Which of them a program is. It goes by its name; one that is only called
    /// `init` has to have in it what only that one has. BusyBox is many
    /// programs, and only one of them starts a system.
    pub fn of(tree: &Tree, real: &[u8], as_init: bool) -> Option<Init> {
        const BY_NAME: &[(&[u8], Init)] = &[
            (b"systemd", Init::Systemd),
            (b"sysvinit", Init::SysV),
            (b"procd", Init::Procd),
            (b"openrc-init", Init::OpenRc),
            (b"runit", Init::Runit),
            (b"runit-init", Init::Runit),
            (b"s6-svscan", Init::S6),
            (b"s6-linux-init", Init::S6),
            (b"dinit", Init::Dinit),
            (b"finit", Init::Finit),
            (b"upstart", Init::Upstart),
        ];
        /// What each has in it, the more telling first: several of them read
        /// an inittab, too.
        const BY_TEXT: &[(&[u8], Init)] = &[
            (b"BusyBox v", Init::Busybox),
            (b"/etc/finit", Init::Finit),
            (b"upstart", Init::Upstart),
            (b"procd", Init::Procd),
            (b"runit", Init::Runit),
            (b"/etc/inittab", Init::SysV),
        ];
        const MOST: u64 = 64 * 1024 * 1024;
        let called = name(real);
        if is_many_in_one(called) {
            return as_init.then_some(Init::Busybox);
        }
        if let Some((_, init)) = BY_NAME.iter().find(|(known, _)| *known == called) {
            return Some(*init);
        }
        if called != b"init" && !called.starts_with(b"init.") {
            return None;
        }
        let bytes = tree.says(real, MOST, &mut Vec::new())?;
        if !bytes.starts_with(crate::elf::MAGIC) {
            return None;
        }
        let has = |text: &[u8]| bytes.windows(text.len()).any(|window| window == text);
        BY_TEXT
            .iter()
            .find(|(text, _)| has(text))
            .map(|(_, init)| *init)
    }
}

/// Where the kernel looks, in this order, when it is not told.
const USUAL: &[&[u8]] = &[b"/sbin/init", b"/etc/init", b"/bin/init"];

#[derive(Debug, Default, Clone)]
pub(crate) struct First {
    /// The path the kernel is told, or the usual one that is there.
    pub path: Option<Vec<u8>>,
    /// The file that tells it.
    pub told_by: Option<Vec<u8>>,
    /// The file that path leads to.
    pub runs: Option<Vec<u8>>,
    /// Which of those known here it is.
    pub init: Option<Init>,
    /// Where the way ends when the path leads to none.
    pub broken: Option<Nowhere>,
}

impl First {
    pub fn find(tree: &Tree, lines: &KernelLines, unseen: &mut Vec<String>) -> First {
        if let Some(told) = lines.last("init").filter(|told| told.text.starts_with('/')) {
            if told.sure {
                return First::at(tree, told.text.into_bytes(), Some(told.by.into_bytes()));
            }
            let says = format!(
                "`{}` tells the kernel to start `{}` first, and whether that entry is the one \
                 that starts is not known",
                told.by,
                shown(told.text.as_bytes())
            );
            tell(unseen, says);
        }
        // The kernel goes on to the next one when one cannot be started, but
        // a link that leads nowhere was meant to be the first program.
        let there = |path: &&&[u8]| tree.place(path).is_ok_and(|p| tree.entry(&p).is_ok());
        if let Some(path) = USUAL.iter().find(there) {
            return First::at(tree, path.to_vec(), None);
        }
        // The kernel looks for this one only in the initial memory disk, or
        // when it is told. A disk that has no other one was made for that.
        match tree.stat(b"/init") {
            Some((_, meta)) if meta.starts() => First::at(tree, b"/init".to_vec(), None),
            _ => First::default(),
        }
    }

    fn at(tree: &Tree, path: Vec<u8>, told_by: Option<Vec<u8>>) -> First {
        let (runs, broken) = match tree.resolve(&path) {
            Ok(real) => (Some(real), None),
            Err(nowhere) => (None, Some(nowhere)),
        };
        let as_init = [&b"init"[..], b"linuxrc"].contains(&name(&path));
        let init = runs.as_ref().and_then(|real| Init::of(tree, real, as_init));
        First {
            path: Some(path),
            told_by,
            runs,
            init,
            broken,
        }
    }

    /// Whether the file it leads to is a script that has this in it.
    pub fn mentions(&self, tree: &Tree, text: &[u8]) -> bool {
        let says = |real: &Vec<u8>| tree.says(real, 1024 * 1024, &mut Vec::new());
        let says = self.runs.as_ref().and_then(says).unwrap_or_default();
        says.starts_with(b"#!") && says.windows(text.len()).any(|window| window == text)
    }

    /// Whether the file it leads to has this name.
    pub fn is_called(&self, called: &[u8]) -> bool {
        self.runs.as_ref().is_some_and(|real| name(real) == called)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    #[test]
    fn the_first_program_is_the_one_the_kernel_starts() {
        let little = Little::new();
        let find = || {
            let lines = KernelLines::read(&little.tree);
            First::find(&little.tree, &lines, &mut Vec::new())
        };
        assert!(find().path.is_none());
        little.file("/init", 0o755, "#!/bin/sh\n");
        assert_eq!(find().path.unwrap(), b"/init");
        little
            .file("/bin/busybox", 0o755, "")
            .link("/bin/init", "busybox");
        let first = find();
        assert_eq!(first.path.as_deref(), Some(&b"/bin/init"[..]));
        assert!(first.is_called(b"busybox"));
        little.link("/sbin/init", "/usr/lib/systemd/systemd");
        let first = find();
        assert!(first.runs.is_none() && first.broken.is_some());
        little.file(
            "/boot/loader/entries/a.conf",
            0o644,
            "title A\nlinux /vmlinuz\noptions root=LABEL=x init=/opt/first quiet\n",
        );
        let first = find();
        assert_eq!(first.path.as_deref(), Some(&b"/opt/first"[..]));
        assert_eq!(
            first.told_by.as_deref(),
            Some(&b"/boot/loader/entries/a.conf"[..])
        );
    }
}
