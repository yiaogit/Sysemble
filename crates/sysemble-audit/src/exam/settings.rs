//! Questions about the files that say how a system starts and what its kernel
//! and servers do: one for every way, or for every row of a table.

use std::collections::{BTreeMap, BTreeSet};

use super::draw::Draw;
use super::soil::{Done, Soil};
use super::system::GoesOn;
use super::{way, Examiner, Plan, Questions, IN_DOUBT};
use crate::elf::make::Make;
use crate::elf::X86_64;
use crate::facts::kernel_line::KernelLines;
use crate::text::shown;
use crate::tree::Found;

/// Where a line of the fstab mounts something: `//opt/` is `/opt`.
pub(super) fn mounts_at(line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    let first = words.next().filter(|word| !word.starts_with('#'));
    let place = first.and(words.next()).filter(|at| at.starts_with('/'))?;
    let parts: Vec<&str> = place.split('/').filter(|part| !part.is_empty()).collect();
    Some(format!("/{}", parts.join("/")))
}

/// An fstab with this line, and without those that are about the same place: of
/// two of them systemd goes by the first and others by the last.
pub(super) fn in_the_fstab(old: Vec<u8>, line: &str) -> Vec<u8> {
    let its = mounts_at(line);
    let is_other = |old: &&[u8]| its.is_none() || mounts_at(&String::from_utf8_lossy(old)) != its;
    let others = old.split_inclusive(|b| *b == b'\n').filter(is_other);
    behind(others.collect::<Vec<_>>().concat(), line)
}

/// A text with more lines at its end.
pub(super) fn behind(mut old: Vec<u8>, lines: &str) -> Vec<u8> {
    if !old.is_empty() && !old.ends_with(b"\n") {
        old.push(b'\n');
    }
    old.extend_from_slice(lines.as_bytes());
    old
}

/// The same behind the first line of a script, which says what reads it.
pub(super) fn at_the_start(old: Vec<u8>, line: &str) -> Vec<u8> {
    let first = match old.starts_with(b"#!") {
        true => old
            .iter()
            .position(|b| *b == b'\n')
            .map_or(old.len(), |at| at + 1),
        false => 0,
    };
    let (head, rest) = old.split_at(first);
    [&behind(head.to_vec(), line)[..], rest].concat()
}

/// Puts something else at the path it is given.
type PutInstead = Box<dyn Fn(&Soil, &[u8]) -> Done + Send + Sync>;

impl Examiner<'_> {
    pub(super) fn about_settings(&self, rule: &'static str, draw: &mut Draw) -> Questions {
        match rule {
            "init-can-start" => self.first_program(draw),
            "no-remote-shell-at-boot" => self.remote_shells(draw),
            "ssh-server-settings" => self.ssh_server(draw),
            "kernel-has-its-modules" => self.modules(draw),
            "kernel-settings" => self.kernel(draw),
            _ => self.fstab(draw),
        }
    }

    fn first_program(&self, draw: &mut Draw) -> Questions {
        let Some(first) = &self.system.first else {
            return Questions::none("there is no first program that could be broken");
        };
        let old = format!(".{}", draw.name());
        let path = first.path.clone();
        // What the kernel starts is another file from now on.
        let instead = |shape: &'static str, put: PutInstead| {
            let (path, old) = (path.clone(), old.clone());
            let what = shown(&path);
            let put = move |soil: &Soil| {
                soil.rename(&path, &old)?;
                put(soil, &path)
            };
            way(what, shape, Box::new(put))
        };
        let file = |bytes: Vec<u8>, mode: u32| -> PutInstead {
            Box::new(move |soil: &Soil, path: &[u8]| soil.file_of(path, &bytes, mode, 0, 0))
        };
        let gone = format!("/{}", draw.name());
        let nowhere = Box::new(move |soil: &Soil, path: &[u8]| soil.link(path, &gone));
        let many = vec![instead("a link that leads nowhere", nowhere)];
        let (machine, wide) = self.system.machine.unwrap_or((X86_64, true));
        let own = Make {
            wide,
            big_endian: self.system.big_endian,
            ..Make::program(machine)
        };
        let no_loader = Make {
            interpreter: Some(format!("/lib/ld-{}.so.1", draw.name())),
            ..own.clone()
        };
        let mut alone = vec![
            instead(
                "a program whose loader is not there",
                file(no_loader.bytes(), 0o755),
            ),
            instead("a program that nobody may start", file(own.bytes(), 0o644)),
            instead(
                "a program that was cut off",
                file(own.bytes()[..100].to_vec(), 0o755),
            ),
            instead(
                "a script whose shell is not there",
                file(
                    format!("#!/opt/{}/sh\ntrue\n", draw.name()).into_bytes(),
                    0o755,
                ),
            ),
        ];
        if let Some(loader) = &self.system.interpreter {
            let lacks_one = Make {
                interpreter: Some(loader.clone()),
                needed: vec![format!("lib{}.so.1", draw.name())],
                ..own.clone()
            };
            let says = "a program whose own library is not there";
            alone.push(instead(says, file(lacks_one.bytes(), 0o755)));
        }
        let mut left_out = Vec::new();
        if !self.system.no_doubt {
            left_out.push(("a program for another processor", IN_DOUBT));
        } else {
            let other = Make::program(self.system.another()).bytes();
            alone.push(instead(
                "a program for another processor",
                file(other, 0o755),
            ));
        }
        Questions {
            left_out,
            ..Questions::of_ways(many, alone)
        }
    }

    fn fstab(&self, draw: &mut Draw) -> Questions {
        let nowhere = format!("{:08x}-6d6d-4242-8c8c-455841d00000", draw.number() as u32);
        let known = !self.look.partitions.is_empty() || !self.look.partition_ids.is_empty();
        let mut sources = vec![
            ("/dev/sdz1".to_string(), "on another disk"),
            (
                format!("/{}.img", draw.name()),
                "as a file that is not there",
            ),
        ];
        if known {
            sources.extend([
                (format!("UUID={nowhere}"), "by a UUID"),
                (format!("LABEL={}", draw.name()), "by a label"),
                (format!("PARTUUID={nowhere}"), "by the UUID of a partition"),
                (
                    format!("PARTLABEL={}", draw.name()),
                    "by the name of a partition",
                ),
                (
                    format!("/dev/disk/by-uuid/{nowhere}"),
                    "by a link in `/dev/disk`",
                ),
                ("/dev/vda99".to_string(), "by the number of a partition"),
            ]);
        }
        let ways = sources.into_iter().map(|(source, says)| {
            let at = format!("/mnt/{}", draw.name());
            let line = format!("{source} {at} ext4 defaults 0 2\n");
            let place = at.clone();
            let put = move |soil: &Soil| {
                soil.whole_directory(place.as_bytes(), 0o755)?;
                soil.change(b"/etc/fstab", 0o644, |old| behind(old, &line))
            };
            way(at, says, Box::new(put))
        });
        let mut ways: Vec<Plan> = ways.collect();
        ways.extend(self.encrypted_disks(&nowhere, known, draw));
        let alone = known.then(|| self.another_root(&nowhere)).flatten();
        let mut alone: Vec<Plan> = alone.into_iter().collect();
        let at = format!("/mnt/{}", draw.name());
        let (place, line) = (at.clone(), format!("/dev/sdz1 {at} ext4 defaults 0 2"));
        let put = move |soil: &Soil| {
            soil.whole_directory(place.as_bytes(), 0o755)?;
            soil.change(b"/etc/fstab", 0o644, |old| behind(old, &line))
        };
        let says = "as a last line that has no end";
        alone.push(way(at, says, Box::new(put)));
        Questions::of_ways(ways, alone)
    }

    /// What a line of the table of encrypted disks has to say to be read at the
    /// start; `None` where nobody goes by that table. Debian has systemd's program
    /// for it in a package of its own; without it only what is marked for the
    /// initial memory disk is opened, by another package.
    pub(super) fn opens_disks(&self) -> Option<&'static str> {
        let first = self.system.first.as_ref();
        let by_systemd = first.is_some_and(|first| first.goes_on == GoesOn::Units);
        let mut readers = match by_systemd {
            true => &[
                "/usr/lib/systemd/system-generators/systemd-cryptsetup-generator",
                "/lib/systemd/system-generators/systemd-cryptsetup-generator",
            ][..],
            false => &["/etc/init.d/cryptdisks"],
        }
        .iter();
        if readers.any(|path| self.is_there(path.as_bytes())) {
            return Some("luks");
        }
        let hook = b"/usr/share/initramfs-tools/hooks/cryptroot";
        self.is_there(hook).then_some("luks,initramfs")
    }

    /// Lines of the table of encrypted disks, where something goes by it: one
    /// about a disk that is not there, one with a key that is not.
    fn encrypted_disks(&self, nowhere: &str, known: bool, draw: &mut Draw) -> Vec<Plan> {
        let Some(options) = self.opens_disks() else {
            return Vec::new();
        };
        let own = self
            .look
            .partition_ids
            .iter()
            .find_map(|id| id.uuid.as_ref());
        let gone = format!("/etc/{}.key", draw.name());
        let lines = [
            known.then(|| {
                (
                    format!("UUID={nowhere} none"),
                    "an encrypted disk that is not there",
                )
            }),
            own.map(|own| {
                (
                    format!("UUID={own} {gone}"),
                    "an encrypted disk whose key is not there",
                )
            }),
        ];
        let lines = lines.into_iter().flatten().map(|(line, says)| {
            let called = draw.name();
            let line = format!("{called} {line} {options}\n");
            let put =
                move |soil: &Soil| soil.change(b"/etc/crypttab", 0o600, |old| behind(old, &line));
            way(format!("{called} of /etc/crypttab"), says, Box::new(put))
        });
        lines.collect()
    }

    /// The entry that is started names a root that is on no partition here: in a
    /// copy of its own, for the system would not start. Where several may be the
    /// one, each of them does: one alone would only raise a doubt.
    fn another_root(&self, nowhere: &str) -> Option<Plan> {
        let mut files: BTreeMap<Vec<u8>, BTreeSet<String>> = BTreeMap::new();
        for (entry, known) in KernelLines::read(self.tree).possible() {
            let told = format!("root={}", entry.root.filter(|_| known)?);
            files.entry(entry.by.into_bytes()).or_default().insert(told);
        }
        for (path, told) in &files {
            // Where it stands as it is, and not put together from variables.
            let Found::There(text) = self.tree.read(path, 1 << 20) else {
                return None;
            };
            let text = String::from_utf8(text).ok()?;
            if !told.iter().all(|told| text.contains(told)) {
                return None;
            }
        }
        if files.is_empty() {
            return None;
        }
        let what = format!("root=UUID={nowhere}");
        let wrong = what.clone();
        let put = move |soil: &Soil| {
            files.iter().try_for_each(|(path, told)| {
                soil.change(path, 0o644, |old| {
                    let old = String::from_utf8_lossy(&old).into_owned();
                    let all = told.iter().rev();
                    all.fold(old, |text, told| text.replace(told, &wrong))
                        .into_bytes()
                })
            })
        };
        let says = "a root the boot loader names and that is not there";
        Some(way(what, says, Box::new(put)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{not_noticed, systems};

    /// Where several entries may be the one that is started, one alone would
    /// only be a doubt: all of them name the root that is not there.
    #[test]
    fn another_root_stands_in_every_entry_that_may_be_started() {
        const MENU: &str =
            "if [ \"$grub_platform\" = efi ]; then set default=1; fi\ninsmod blscfg\nblscfg\n";
        const HERE: &str = "root=UUID=9b1e6d2c-0c5e-4c62-9c1e-2f0a7b1d3c55";
        let (_, little) = systems().remove(0);
        let entry = |name: &str, words: &str| {
            let says = format!("title {name}\nlinux /vmlinuz-{name}\noptions {words}\n");
            little.file(&format!("/boot/loader/entries/{name}.conf"), 0o644, says);
        };
        little.file("/boot/grub/grub.cfg", 0o644, MENU);
        entry("a", &format!("{HERE} ro"));
        for (words, planted) in [
            (format!("{HERE} ro single"), true),
            ("root=/dev/vda1 ro".to_string(), true),
            // Nobody can say what this one takes for its root.
            ("ro quiet".to_string(), false),
        ] {
            entry("b", &words);
            let (kinds, missed) = not_noticed(&little, None, "fstab-points-at-this-disk");
            let is_there = kinds.contains("a root the boot loader names and that is not there");
            assert_eq!(is_there, planted, "{words}");
            let of_a_root = missed.iter().filter(|one| one.contains("root="));
            assert_eq!(of_a_root.count(), 0, "{words}: {missed:?}");
        }
    }
}
