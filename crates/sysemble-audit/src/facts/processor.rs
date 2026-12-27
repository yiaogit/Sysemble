//! Which processor the system is for. What the disk says of itself comes first,
//! and only then what most programs are for: on a small disk one wrong program
//! is as many as all the right ones.

use std::collections::BTreeMap;

use super::kernel::Kernels;
use super::{foreign_place, is_loaded, runs, Facts};
use crate::elf::{machine_name, AARCH64, ARM, RISCV, X86, X86_64};
use crate::text::{listed, shown};
use crate::tree::{split, Walk};

/// Its number in the head of a program, and whether that is for 64 bits.
pub(crate) type Processor = (u16, bool);

/// The processor and a sentence with what says so; `Ok(None)` without a single
/// program, and why nobody can say it otherwise.
pub(super) fn of_the_system(facts: &Facts) -> Result<Option<(Processor, String)>, String> {
    match by_the_kernels(&facts.kernels).or_else(|| by_the_names(&facts.walk)) {
        Some(found) => Ok(Some(found)),
        None => by_the_most(facts),
    }
}

/// Every kernel on the disk says which one it is for, and all say the same.
fn by_the_kernels(kernels: &Kernels) -> Option<(Processor, String)> {
    let first = kernels.kernels.first()?;
    let own = first.machine?;
    let same = kernels.kernels.iter().all(|one| one.machine == Some(own));
    let kernel = shown(&first.path);
    same.then(|| (own, format!("`{kernel}` is a kernel for {}.", name_of(own))))
}

/// Loaders are named after the processor whose programs ask for them, and so
/// are Debian's directories of libraries. With several names it is the one that
/// runs the programs of all the others.
fn by_the_names(walk: &Walk) -> Option<(Processor, String)> {
    let mut named: BTreeMap<Processor, &[u8]> = BTreeMap::new();
    for entry in &walk.entries {
        let (above, called) = split(&entry.path);
        if matches!(above, b"/lib" | b"/lib64" | b"/usr/lib" | b"/usr/lib64") {
            if let Some(its) = named_after(called) {
                named.entry(its).or_insert(&entry.path);
            }
        }
    }
    let runs_all = |own: &Processor| named.keys().all(|its| runs(*own, *its));
    let own = *named.keys().rev().find(|own| runs_all(own))?;
    let path = shown(named[&own]);
    let says = format!("`{path}` is there: the system is for {}.", name_of(own));
    Some((own, says))
}

/// `ld-linux-aarch64.so.1`, `ld-musl-x86_64.so.1`, `ld-linux-riscv64-lp64d.so.1`,
/// `arm-linux-gnueabihf`
fn named_after(called: &[u8]) -> Option<Processor> {
    let called = std::str::from_utf8(called).ok()?;
    let loader = ["ld-linux-", "ld-musl-"]
        .iter()
        .find_map(|start| called.strip_prefix(start)?.split_once(".so."))
        .map(|(rest, _)| rest.split_once("-lp64").map_or(rest, |(before, _)| before));
    let libraries = ["-linux-gnu", "-linux-musl"]
        .iter()
        .find_map(|end| Some(called.split_once(end)?.0));
    match loader.or(libraries)? {
        "x86-64" | "x86_64" => Some((X86_64, true)),
        "i386" => Some((X86, false)),
        "aarch64" => Some((AARCH64, true)),
        "arm" | "armhf" => Some((ARM, false)),
        "riscv64" => Some((RISCV, true)),
        _ => None,
    }
}

/// What most programs are for. Of several that are as common it is the one that
/// runs the programs of the others, too. The first program has no say in it: it
/// may be the wrong one itself.
fn by_the_most(facts: &Facts) -> Result<Option<(Processor, String)>, String> {
    let mut count: BTreeMap<Processor, usize> = BTreeMap::new();
    for (path, meta, elf) in facts.elves() {
        let own = foreign_place(facts.tree, path, Some(elf)).is_none()
            && !facts.is_of_another_system(path);
        if meta.starts() && own && is_loaded(elf) {
            *count.entry((elf.machine, elf.wide)).or_default() += 1;
        }
    }
    let Some(most) = count.values().max().copied() else {
        return Ok(None);
    };
    count.retain(|_, count| *count == most);
    let runs_all = |own: &&Processor| count.keys().all(|its| runs(**own, *its));
    match count.keys().rev().find(runs_all) {
        Some(own) => Ok(Some((
            *own,
            format!("Most programs are for {}.", name_of(*own)),
        ))),
        None => {
            let names: Vec<String> = count.keys().map(|own| name_of(*own)).collect();
            Err(format!(
                "as many programs are for one processor as for another ({}), and nothing else on \
                 the disk says which of them the system is for; `arch` in the declaration does",
                listed(&names, 5)
            ))
        }
    }
}

fn name_of((machine, wide): Processor) -> String {
    machine_name(machine, wide)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elf::make::Make;
    use crate::little::Little;
    use crate::rules::tests::{of, says};
    use crate::system::SystemDeclaration;

    const RULE: &str = "programs-fit-the-machine";
    const FIRST: &str = "init-can-start";

    fn note(little: &Little, system: Option<&SystemDeclaration>, id: &str) -> String {
        let note = of(&little.look(system), id).note.clone();
        note.unwrap_or_default()
    }

    /// A small system with one program for everything.
    fn small() -> Little {
        let little = Little::new();
        little
            .file("/bin/busybox", 0o755, Make::program(AARCH64).bytes())
            .link("/bin/sh", "busybox")
            .link("/sbin/init", "../bin/busybox");
        little
    }

    fn image() -> Vec<u8> {
        let mut image = vec![0; 70 * 1024];
        image[56..60].copy_from_slice(b"ARM\x64");
        image
    }

    /// The same with a first program for another processor in its place.
    fn with_the_wrong_one() -> Little {
        let little = small();
        little
            .remove("/sbin/init")
            .file("/sbin/init", 0o755, Make::program(X86_64).bytes());
        little
    }

    #[test]
    fn of_two_programs_nobody_can_say_which_is_the_wrong_one() {
        let little = small();
        assert_eq!(says(&little, None, FIRST), ["pass"]);
        assert_eq!(says(&little, None, RULE), ["pass"]);
        assert!(note(&little, None, RULE).contains("Most programs are for aarch64."));
        let little = with_the_wrong_one();
        for rule in [FIRST, RULE] {
            assert_eq!(says(&little, None, rule), ["not_answered"], "{rule}");
            let why = note(&little, None, rule);
            assert!(why.contains("(`x86_64` and `aarch64`)"), "{why}");
            assert!(why.contains("`arch` in the declaration"), "{why}");
        }
        // What is wrong with it whatever the processor is, is said all the same.
        little.mode("/sbin/init", 0o644);
        assert_eq!(says(&little, None, FIRST), ["/sbin/init"]);
    }

    #[test]
    fn what_the_disk_says_of_itself_comes_before_any_counting() {
        type Sign = fn(&Little);
        let signs: [(&str, Sign); 5] = [
            ("`/boot/Image` is a kernel for aarch64.", |little| {
                little.file("/boot/Image", 0o644, image());
            }),
            ("`/lib/ld-musl-aarch64.so.1` is there", |little| {
                little.link("/lib/ld-musl-aarch64.so.1", "libc.so");
            }),
            ("`/usr/lib64/ld-linux-aarch64.so.1` is there", |little| {
                little.link("/usr/lib64/ld-linux-aarch64.so.1", "ld-2.31.so");
            }),
            ("`/usr/lib/aarch64-linux-gnu` is there", |little| {
                little.dir("/usr/lib/aarch64-linux-gnu", 0o755);
            }),
            // One that runs the programs of the other one, too.
            ("`/usr/lib/aarch64-linux-gnu` is there", |little| {
                little
                    .dir("/usr/lib/aarch64-linux-gnu", 0o755)
                    .dir("/usr/lib/arm-linux-gnueabihf", 0o755);
            }),
        ];
        for (says_so, sign) in signs {
            let little = with_the_wrong_one();
            for name in ["a", "b", "c"] {
                little.file(
                    &format!("/usr/bin/{name}"),
                    0o755,
                    Make::program(X86_64).bytes(),
                );
            }
            sign(&little);
            assert_eq!(says(&little, None, FIRST), ["/sbin/init"], "{says_so}");
            assert_eq!(says(&little, None, RULE).len(), 4, "{says_so}");
            let why = note(&little, None, RULE);
            assert!(why.contains(says_so), "{why}");
        }
    }

    #[test]
    fn signs_that_do_not_agree_say_nothing() {
        // Names for two processors, and one of three kernels says nothing.
        let little = with_the_wrong_one();
        little
            .dir("/usr/lib/aarch64-linux-gnu", 0o755)
            .link("/lib64/ld-linux-x86-64.so.2", "gone")
            .file("/boot/Image", 0o644, image())
            .file("/boot/vmlinuz-6.1", 0o644, vec![7; 70 * 1024]);
        assert_eq!(says(&little, None, RULE), ["not_answered"]);
        // The kernel comes before the names.
        little.remove("/boot/vmlinuz-6.1");
        assert_eq!(says(&little, None, RULE), ["/sbin/init"]);
        // And the declaration before everything.
        let mut system = crate::rules::tests::declared();
        system.arch = Some(crate::system::Arch::X86_64);
        let found = says(&little, Some(&system), RULE);
        assert_eq!(found, ["/bin/busybox"]);
        for other in [
            "ld-linux.so.2",
            "ld-linux-aarch64_be.so.1",
            "ld-2.31.so",
            "x",
        ] {
            assert_eq!(named_after(other.as_bytes()), None, "{other}");
        }
    }
}
