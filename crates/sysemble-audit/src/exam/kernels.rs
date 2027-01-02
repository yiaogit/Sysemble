//! Kernels: how one is built, and whether it has the modules that go with it.
//! One more is put beside those that are there, wherever a system keeps some.

use super::draw::Draw;
use super::hardened::somebody_loads_drivers;
use super::settings::behind;
use super::soil::{Done, Soil};
use super::tables::{built, is_of_old_ones, of_old_ones, protected, Built};
use super::{way, Examiner, Plan, Questions};
use crate::elf::{AARCH64, X86_64};
use crate::facts::kernel;
use crate::text::shown;
use crate::tree::join;

const BY_THE_LOADER: &str = "what the boot loader says makes up for it";
const BY_A_LIST: &str = "what a file tells the running kernel makes up for it";
const BY_ANOTHER: &str = "something else starts the machine again";
const BY_KDUMP: &str = "the program for the second kernel makes up for it";
/// Something of it is a module, so it needs its own.
const CONFIG: &str = "CONFIG_X86_64=y\nCONFIG_MODULES=y\nCONFIG_DUMMY=m\n";

/// A kernel in one file with what goes with it, as a program that the firmware
/// starts: it has the kernel and its version as sections.
fn united(version: &str) -> Vec<u8> {
    let kernel = kernel::make(version);
    let release = format!("{version}\0");
    let sections: [(&str, &[u8]); 2] = [(".uname", release.as_bytes()), (".linux", &kernel)];
    let mut bytes = vec![0u8; 0x400];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3c] = 0x80;
    bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
    bytes[0x86] = sections.len() as u8;
    for (index, (called, holds)) in sections.iter().enumerate() {
        let entry = 0x98 + 40 * index;
        let (at, whole) = (bytes.len(), holds.len().next_multiple_of(512));
        bytes[entry..entry + called.len()].copy_from_slice(called.as_bytes());
        for (place, number) in [(8, holds.len()), (16, whole), (20, at)] {
            let number = (number as u32).to_le_bytes();
            bytes[entry + place..entry + place + 4].copy_from_slice(&number);
        }
        bytes.extend_from_slice(holds);
        bytes.resize(at + whole, 0);
    }
    bytes
}

/// Packed with gzip as it is, in blocks of up to 64 KB: nothing gets smaller.
fn packed(bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
    let mut blocks = bytes.chunks(0xffff).peekable();
    while let Some(block) = blocks.next() {
        let length = block.len() as u16;
        out.push(u8::from(blocks.peek().is_none()));
        out.extend(length.to_le_bytes());
        out.extend((!length).to_le_bytes());
        out.extend(block);
    }
    // A sum over it and its length.
    out.extend([0; 8]);
    out
}

/// A kernel that was built with its own configuration inside.
fn with_inside(machine: u16, version: &str, config: &str) -> Vec<u8> {
    let own = [&b"IKCFG_ST"[..], &packed(config.as_bytes()), b"IKCFG_ED"].concat();
    if machine == AARCH64 {
        let mut image = vec![0; 70 * 1024];
        image[56..60].copy_from_slice(b"ARM\x64");
        let says = format!("Linux version {version} (a@b) #1 SMP\n\0");
        image[4096..4096 + says.len()].copy_from_slice(says.as_bytes());
        return [image, own].concat();
    }
    // The part that is started first, which unpacks the other: it says how many
    // sectors it has, and where the other is and how long.
    let (mut image, kernel) = (kernel::make(version), packed(&own));
    let sectors = 4;
    let place = (image.len() - (sectors + 1) * 512) as u32;
    image[0x1f1] = sectors as u8;
    image[0x248..0x24c].copy_from_slice(&place.to_le_bytes());
    image[0x24c..0x250].copy_from_slice(&(kernel.len() as u32).to_le_bytes());
    [image, kernel].concat()
}

/// Where the configuration of a kernel stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kept {
    InBoot,
    WithItsModules,
    BehindALink,
    Inside,
}

impl Examiner<'_> {
    /// The names of those in `/boot`.
    fn kernels(&self) -> Vec<Vec<u8>> {
        let begins = ["vmlinu", "Image", "bzImage", "zImage", "uImage", "kernel"];
        let mut kernels = self.tree.list(b"/boot");
        kernels.retain(|name| {
            let is_named_so = begins
                .iter()
                .any(|start| name.starts_with(start.as_bytes()));
            let file = self.tree.entry(&join(b"/boot", name));
            is_named_so && file.is_ok_and(|meta| meta.is_file() && meta.size >= 64 * 1024)
        });
        kernels
    }

    pub(super) fn has_a_kernel(&self) -> bool {
        !self.kernels().is_empty()
    }

    /// The only kernel of a system does not have to say which version it is: it
    /// goes with the only modules. With another one beside it nobody could
    /// tell any more, so before that it gets the version into its name. Where
    /// it is, and what its name lacks.
    fn without_a_version(&self) -> Option<(Vec<u8>, String)> {
        let kernels = self.kernels();
        let [only] = &kernels[..] else {
            return None;
        };
        let begins_so = |part: &[u8]| part.first().is_some_and(u8::is_ascii_digit);
        if only.split(|b| matches!(b, b'-' | b'_')).any(begins_so) {
            return None;
        }
        let places = ["/usr/lib/modules", "/lib/modules"];
        let mut versions = places
            .map(|place| self.tree.list(place.as_bytes()))
            .concat();
        versions.retain(|version| begins_so(version));
        versions.sort_unstable();
        versions.dedup();
        match &versions[..] {
            [version] => Some((join(b"/boot", only), format!("-{}", shown(version)))),
            _ => None,
        }
    }

    /// Each row in the configuration of one more kernel, in which everything
    /// else is right.
    pub(super) fn kernel(&self, draw: &mut Draw) -> Questions {
        let machine = match self.system.machine {
            Some((AARCH64, _)) => AARCH64,
            _ => X86_64,
        };
        let (version, older) = (format!("6.12.99-{}", draw.name()), draw.name());
        let told = draw.name();
        let rows = built(machine, true).into_iter();
        let made_up_for = |one: &Built| match one.row {
            row if self.is_for_the_loader(row) => Some((row, BY_THE_LOADER)),
            "CONFIG_PANIC_TIMEOUT" if self.is_started_again() => Some((one.row, BY_ANOTHER)),
            "CONFIG_PANIC_ON_OOPS" if self.system.services.contains("kdump-tools") => {
                Some((one.row, BY_KDUMP))
            }
            row => self.is_for_a_list(row).then_some((row, BY_A_LIST)),
        };
        let (left_out, counts): (Vec<_>, Vec<_>) = rows.partition(|one| made_up_for(one).is_some());
        let left_out = left_out.iter().filter_map(made_up_for).collect();
        let another = |shape: &'static str, kept: Kept, version: &str, broken: Broken| {
            self.with_another_kernel(shape, kept, version, machine, &told, broken)
        };
        let ways = counts.iter().map(|one| match of_old_ones(one.row) {
            Some(release) => another(
                "in the configuration of an older kernel",
                Kept::InBoot,
                &format!("{release}-{older}"),
                Broken::of(one),
            ),
            None => another(
                "in the configuration of another kernel",
                Kept::InBoot,
                &version,
                Broken::of(one),
            ),
        });
        let ways: Vec<Plan> = ways.collect();
        // The same in other places, and written in another way.
        let plain = counts.iter().filter(|one| {
            let needs_more = [
                "CONFIG_INIT_ON_ALLOC_DEFAULT_ON",
                "CONFIG_LDISC_AUTOLOAD",
                "CONFIG_LEGACY_VSYSCALL_NONE",
                "CONFIG_SCHED_STACK_END_CHECK",
            ];
            !is_of_old_ones(one.row) && !needs_more.contains(&one.row)
        });
        let plain: Vec<&Built> = plain.collect();
        let mut more = Vec::new();
        let mut places = [
            (
                "in a configuration that is with the modules of its kernel",
                Kept::WithItsModules,
            ),
            ("in a configuration that a link leads to", Kept::BehindALink),
            (
                "in the configuration that a kernel has inside",
                Kept::Inside,
            ),
        ]
        .into_iter();
        for index in draw.some(3, plain.len()) {
            if let Some((shape, kept)) = places.next() {
                let version = format!("6.12.88-{}", draw.name());
                more.push(another(shape, kept, &version, Broken::of(plain[index])));
            }
        }
        let missing = plain.iter().filter(|one| one.right.ends_with("=y\n"));
        let missing: Vec<&&Built> = missing.collect();
        if let Some(index) = draw.some(1, missing.len()).first() {
            let one = missing[*index];
            let gone = Broken {
                row: one.row,
                change: vec![(one.right.clone(), String::new())],
            };
            let version = format!("6.12.87-{}", draw.name());
            let shape = "by a line that is missing in a configuration";
            more.push(another(shape, Kept::InBoot, &version, gone));
        }
        if let Some(one) = plain.iter().find(|one| one.row == "CONFIG_BINFMT_MISC") {
            let module = Broken {
                row: one.row,
                change: vec![(one.right.clone(), format!("{}=m\n", one.row))],
            };
            let version = format!("6.12.86-{}", draw.name());
            let shape = "in a configuration, as a module";
            more.push(another(shape, Kept::InBoot, &version, module));
        }
        let questions = Questions {
            left_out,
            ..Questions::of_ways(ways, Vec::new())
        };
        questions.and((more, Vec::new()))
    }

    /// One more kernel, and what is wrong in its configuration.
    fn with_another_kernel(
        &self,
        shape: &'static str,
        kept: Kept,
        version: &str,
        machine: u16,
        told: &str,
        broken: Broken,
    ) -> Plan {
        let release = version.split('-').next().unwrap_or(version);
        let right = protected(release, machine, is_of_old_ones(broken.row));
        let row = broken.row;
        let version = version.to_string();
        let (taken_back, its_own) = (self.taken_back(row, told), self.without_a_version());
        let untold = self.untold(&Self::makes_up_for(row));
        let has_modprobe = self.has_modprobe();
        let base = shown(&self.modules_are_in());
        let put = move |soil: &Soil| {
            if let Some((kernel, version)) = &its_own {
                if soil.there(kernel) {
                    soil.rename(kernel, version)?;
                }
            }
            untold(soil)?;
            if let Some((list, line)) = &taken_back {
                soil.change(list.as_bytes(), 0o644, |old| behind(old, line))?;
            }
            let broken_in = |text: &str| {
                let all = broken.change.iter();
                all.fold(text.to_string(), |text, (is, will_be)| {
                    text.replace(is, will_be)
                })
            };
            let in_boot = format!("/boot/config-{version}");
            let config = match kept {
                Kept::Inside => {
                    let image = format!("/boot/vmlinuz-{version}");
                    let bytes = with_inside(machine, &version, &broken_in(&right));
                    return soil.file(image.as_bytes(), &bytes, 0o644);
                }
                Kept::InBoot => in_boot.clone(),
                Kept::WithItsModules => format!("{base}/{version}/config"),
                Kept::BehindALink => format!("/usr/src/linux-{version}/.config"),
            };
            if !soil.there(config.as_bytes()) {
                let image = format!("/boot/vmlinuz-{version}");
                soil.file(image.as_bytes(), &kernel::make(&version), 0o644)?;
                soil.file(config.as_bytes(), right.as_bytes(), 0o644)?;
                if kept == Kept::BehindALink {
                    soil.link(in_boot.as_bytes(), &config)?;
                }
            }
            if row == "CONFIG_LDISC_AUTOLOAD" {
                // There has to be one, and somebody who loads it.
                let module = format!("/lib/modules/{version}/kernel/n_gsm.ko.xz");
                soil.file(module.as_bytes(), b"x", 0o644)?;
                if !has_modprobe {
                    somebody_loads_drivers(soil)?;
                }
            }
            if broken
                .change
                .iter()
                .any(|(_, will_be)| will_be.ends_with("=m\n"))
            {
                // The module itself, which says by which name it is asked for.
                let called = row.trim_start_matches("CONFIG_").to_ascii_lowercase();
                let module = format!("/lib/modules/{version}/kernel/{called}.ko");
                let says = format!("\x7fELF\0alias=fs-{called}\0vermagic={version} SMP \0");
                soil.file(module.as_bytes(), says.as_bytes(), 0o644)?;
                if !has_modprobe {
                    somebody_loads_drivers(soil)?;
                }
            }
            soil.change(config.as_bytes(), 0o644, |text| {
                broken_in(&String::from_utf8_lossy(&text)).into_bytes()
            })
        };
        Plan {
            row: Some(row),
            ..way(row, shape, Box::new(put))
        }
    }

    /// The directory with one for the modules of each kernel.
    fn modules_are_in(&self) -> Vec<u8> {
        let mut places = ["/lib/modules", "/usr/lib/modules"].iter();
        let there = places.find_map(|place| self.tree.directory(place.as_bytes()));
        let of_lib = || Some(join(&self.tree.directory(b"/lib")?, b"modules"));
        let there = there.or_else(of_lib);
        there.unwrap_or_else(|| b"/lib/modules".to_vec())
    }

    pub(super) fn modules(&self, draw: &mut Draw) -> Questions {
        let base = shown(&self.modules_are_in());
        let mut ways = self.kernels_without_theirs(&base, draw);
        // The rule asks only modules of a kernel that is there.
        let modules = |says: &'static str, version: String, right: usize, place: &'static str| {
            let directory = format!("{base}/{version}");
            let inside = directory.clone();
            let put = move |soil: &Soil| {
                let image = format!("/boot/vmlinuz-{version}");
                soil.file(image.as_bytes(), &kernel::make(&version), 0o644)?;
                for number in 0..=right {
                    let (own, place) = match number == right {
                        true => ("6.12.1", place),
                        false => (&version[..], "kernel/drivers"),
                    };
                    let path = format!("{inside}/{place}/m{number}.ko");
                    let says = format!("\x7fELF\0vermagic={own} SMP mod_unload \0");
                    soil.file(path.as_bytes(), says.as_bytes(), 0o644)?;
                }
                Ok(())
            };
            way(directory, says, Box::new(put))
        };
        ways.extend([
            modules(
                "modules for another kernel than their directory says",
                format!("6.12.97-{}", draw.name()),
                0,
                "kernel/drivers",
            ),
            modules(
                "one module for another kernel among many right ones",
                format!("6.12.96-{}", draw.name()),
                40,
                "kernel/drivers",
            ),
            modules(
                "a module that somebody added, and that was not made again",
                format!("6.12.95-{}", draw.name()),
                3,
                "updates/dkms",
            ),
        ]);
        Questions::of_ways(ways, Vec::new())
    }

    /// Kernels whose modules are not there, wherever a system keeps a kernel and
    /// by whatever it is known which one it is.
    fn kernels_without_theirs(&self, base: &str, draw: &mut Draw) -> Vec<Plan> {
        let mut ways = Vec::new();
        let mut one = |says: &'static str, path: String, version: &str, bytes: Vec<u8>, beside| {
            let config = format!("/boot/config-{version}");
            let to = path.clone();
            let beside: Option<Beside> = beside;
            let put = move |soil: &Soil| {
                soil.file(to.as_bytes(), &bytes, 0o644)?;
                soil.file(config.as_bytes(), CONFIG.as_bytes(), 0o644)?;
                beside.iter().try_for_each(|beside| beside(soil))
            };
            ways.push(way(self.real(&path), says, Box::new(put)));
        };
        let version = |number: u32, draw: &mut Draw| format!("6.12.{number}-{}", draw.name());
        let its = version(99, draw);
        one(
            "a kernel whose modules are missing",
            format!("/boot/vmlinuz-{its}"),
            &its,
            kernel::make(&its),
            None,
        );
        // One that does not say itself which it is.
        let mut packed = vec![0x5a; 70 * 1024];
        packed[..4].copy_from_slice(b"zimg");
        let its = version(98, draw);
        one(
            "a kernel that has its version only in its name",
            format!("/boot/zImage-{its}"),
            &its,
            packed,
            None,
        );
        let its = version(94, draw);
        one(
            "a kernel that has its version only inside",
            format!("/boot/vmlinuz-{}", draw.name()),
            &its,
            kernel::make(&its),
            None,
        );
        let its = version(93, draw);
        one(
            "a kernel for the case that nothing else starts",
            format!("/boot/vmlinuz-0-rescue-{:016x}", draw.number()),
            &its,
            kernel::make(&its),
            None,
        );
        // Only a kernel that is there is started: the empty shell of its modules
        // stayed behind.
        let its = version(92, draw);
        let left = format!("{base}/{its}/modules.order");
        one(
            "a kernel beside a directory without modules",
            format!("/boot/vmlinuz-{its}"),
            &its,
            kernel::make(&its),
            Some(Box::new(move |soil: &Soil| {
                soil.file(left.as_bytes(), b"", 0o644)
            })),
        );
        let its = version(84, draw);
        one(
            "a kernel where its modules should be",
            format!("{base}/{its}/vmlinuz"),
            &its,
            kernel::make(&its),
            None,
        );
        let its = version(91, draw);
        let nearly = format!("{base}/{its}/kernel/a.ko.xz");
        let its = format!("{its}+");
        one(
            "a kernel with modules for nearly the same version",
            format!("/boot/vmlinuz-{its}"),
            &its,
            kernel::make(&its),
            Some(Box::new(move |soil: &Soil| {
                soil.file(nearly.as_bytes(), b"x", 0o644)
            })),
        );
        // Where the firmware reads: on a partition of its own, or in `/boot`.
        let mut places = ["/efi", "/boot/efi", "/boot"].iter();
        let place = places.find(|place| self.tree.directory(place.as_bytes()).is_some());
        if let Some(place) = place {
            let its = version(90, draw);
            one(
                "a kernel in a directory that is named after its version",
                format!("{place}/{}/{its}/linux", draw.name()),
                &its,
                kernel::make(&its),
                None,
            );
            let its = version(89, draw);
            one(
                "a kernel in one file with all that goes with it",
                format!("{place}/EFI/Linux/{}.efi", draw.name()),
                &its,
                united(&its),
                None,
            );
        }
        // The names that Flatcar and OpenWrt give theirs there. The first has two
        // of them, one of which was made for the update after this one.
        let place = place.copied().unwrap_or("/boot");
        for (number, names) in [
            (83, &["flatcar/vmlinuz-a", "flatcar/vmlinuz-b"][..]),
            (82, &["openwrt/vmlinux"][..]),
        ] {
            let mut paths = names.iter().map(|name| format!("{place}/{name}"));
            let its = version(number, draw);
            if let Some(path) = paths.find(|path| !self.is_there(path.as_bytes())) {
                one(
                    "a kernel by the name that one maker gives his",
                    path,
                    &its,
                    kernel::make(&its),
                    None,
                );
            }
        }
        const RASPBERRY: &str = "/boot/firmware/kernel8.img";
        if self.is_there(b"/boot/firmware") && !self.is_there(RASPBERRY.as_bytes()) {
            let its = version(85, draw);
            one(
                "a kernel by the name that the firmware of a small computer looks for",
                RASPBERRY.to_string(),
                &its,
                kernel::make(&its),
                None,
            );
        }
        ways
    }
}

/// What is put beside a kernel.
type Beside = Box<dyn Fn(&Soil) -> Done + Send + Sync>;

/// A row that does not hold, by what is put for what in a configuration.
struct Broken {
    row: &'static str,
    change: Vec<(String, String)>,
}

impl Broken {
    fn of(one: &Built) -> Broken {
        Broken {
            row: one.row,
            change: one.changes(),
        }
    }
}
