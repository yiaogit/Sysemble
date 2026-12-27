//! The kernels on the disk: their versions, their modules, and how they were
//! configured.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, BufReader, Read};

use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZFlush, MZStatus};

use super::kernel_line::KernelLines;
use super::modprobe::Together;
use super::processor::Processor;
use super::search::Word;
use crate::elf::{AARCH64, ARM, MAGIC, RISCV, X86, X86_64};
use crate::text::shown;
use crate::tree::{join, name, split, tell, Reading, Tree};
use crate::zstd;

const CONFIG_MAX: u64 = 16 * 1024 * 1024;
/// How far a kernel that is not compressed is searched for its version.
const SEARCHED: u64 = 512 * 1024 * 1024;
/// How much is unpacked of one that is. The largest say it before the first
/// fifty megabytes are over.
const UNPACKED: u64 = 128 * 1024 * 1024;
/// The line a kernel writes first, and how long it is at most up to the end of
/// the version.
const MARK: Word = Word::new(b"Linux version ");
const MARKED: usize = 256;

const IMAGES: &[&str] = &[
    "/boot/vmlinuz*",
    "/boot/vmlinux*",
    "/boot/bzImage*",
    "/boot/Image*",
    "/boot/zImage*",
    "/boot/uImage*",
    "/boot/kernel*.img",
    "/boot/firmware/vmlinuz*",
    "/boot/firmware/kernel*.img",
    "/boot/EFI/Linux/*.efi",
    "/boot/efi/EFI/Linux/*.efi",
    "/efi/EFI/Linux/*.efi",
    "/vmlinuz*",
    "/lib/modules/*/vmlinuz",
    "/usr/lib/modules/*/vmlinuz",
];

/// Where the partitions are mounted that a boot loader reads.
const LOADED_FROM: [&str; 5] = ["", "/boot", "/efi", "/boot/efi", "/boot/firmware"];

/// Others are called what the system likes, `linux` or a long number with
/// `-Image` behind it, in a directory of its own below one of these.
const BELOW: &[&[u8]] = &[b"/boot", b"/efi"];
const BELOW_DEEP: usize = 4;
/// So many names are gone through for that, and so many files looked into:
/// Fedora keeps 1,600 descriptions of boards in `/boot`.
const BELOW_NAMES: usize = 20_000;
const BELOW_FILES: usize = 3000;

pub(super) const MODULES: &[&[u8]] = &[b"/usr/lib/modules", b"/lib/modules"];

/// No kernel is smaller.
const SMALLEST: u64 = 64 * 1024;

/// What an image for U-Boot begins with.
pub(crate) const UBOOT: &[u8] = &[0x27, 0x05, 0x19, 0x56];
/// What a kernel for 32-bit ARM has at 0x24. It unpacks itself, and its head does
/// not say with what.
const ZIMAGE: Option<usize> = Some(0x016f_2818);

/// What is said where there is none. It may lie beside the system, on a
/// partition nobody mounts.
pub(crate) const NO_KERNEL: &str =
    "There is no kernel among the system's files (looked for in `/boot`, `/efi` and `/lib/modules`).";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kernel {
    pub path: Vec<u8>,
    pub version: Option<String>,
    /// It does not say so itself: it is the only one, and all modules on the
    /// disk are for this version.
    pub by_the_modules: bool,
    /// The processor it is for, and whether with 64 bits; one that is packed as
    /// a whole, and not with gzip or zstd, does not say so.
    pub machine: Option<Processor>,
    /// What it is packed with, where that is not read here: it may well have its
    /// version and its configuration inside.
    pub packed_with: Option<&'static str>,
    /// The module that has its configuration, where that is not read here
    /// either, and what it is packed with.
    pub config_in: Option<(Vec<u8>, &'static str)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Modules {
    pub directory: Vec<u8>,
    pub version: String,
    /// All of them, with `_` for `-`, and where each one is.
    pub names: BTreeMap<String, Vec<u8>>,
    /// Those the kernel has inside, when a list beside them says so.
    pub builtin: Option<BTreeSet<String>>,
    /// What `modules.alias` says: the names that somebody asks for a driver by,
    /// and which one each leads to.
    pub asked_by: Option<Vec<(String, String)>>,
    /// What `modules.dep` says: a driver, and one that it does not work without.
    pub needs: BTreeSet<(String, String)>,
    /// What `modules.softdep` says.
    pub together: Vec<Together>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Config {
    /// Of the kernel it belongs to, as the file's name or directory says.
    pub version: Option<String>,
    /// Of the source it was made for.
    pub source: Option<(u32, u32)>,
    options: HashMap<Vec<u8>, Vec<u8>>,
    /// Those it says are not set: this kernel has them.
    off: HashSet<Vec<u8>>,
}

impl Config {
    /// The value of `CONFIG_X`: `y`, `m`, a number, a text in quotes; `None`
    /// when it is not set, or when this kernel has no such setting.
    pub fn get(&self, option: &str) -> Option<&[u8]> {
        self.options.get(option.as_bytes()).map(Vec::as_slice)
    }

    pub fn is(&self, option: &str, value: &str) -> bool {
        self.get(option) == Some(value.as_bytes())
    }

    /// Whether nothing is known of it at all.
    pub fn is_empty(&self) -> bool {
        self.options.is_empty() && self.off.is_empty()
    }

    /// Whether it says in so many words that something is not set.
    pub fn is_off(&self, option: &str) -> bool {
        self.off.contains(option.as_bytes())
    }

    /// How many parts of the kernel are modules.
    pub fn modules(&self) -> usize {
        self.options.values().filter(|value| *value == b"m").count()
    }

    pub fn read(path: &[u8], bytes: &[u8]) -> Config {
        let (mut options, mut off) = (HashMap::new(), HashSet::new());
        let mut source = None;
        for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
            if line.starts_with(b"CONFIG_") {
                if let Some(sign) = line.iter().position(|b| *b == b'=') {
                    options.insert(line[..sign].to_vec(), line[sign + 1..].to_vec());
                }
            } else if let Some(option) = line
                .strip_prefix(b"# ")
                .and_then(|rest| rest.strip_suffix(b" is not set"))
            {
                off.insert(option.to_vec());
            } else if source.is_none() && line.starts_with(b"# Linux/") {
                // `# Linux/x86 6.8.12 Kernel Configuration`
                source = line
                    .split(|b| *b == b' ')
                    .nth(2)
                    .and_then(|version| release(&shown(version)));
            }
        }
        let (directory, file) = split(path);
        let version = file
            .strip_prefix(b"config-")
            .map(shown)
            .or_else(|| (file == b"config").then(|| shown(name(directory))))
            .filter(|version| version.starts_with(|c: char| c.is_ascii_digit()));
        Config {
            source: source.or_else(|| version.as_deref().and_then(release)),
            version,
            options,
            off,
        }
    }
}

/// `6.8.0-163-generic` is of 6.8.
pub(crate) fn release(version: &str) -> Option<(u32, u32)> {
    let mut numbers = version.split(|c: char| !c.is_ascii_digit());
    Some((numbers.next()?.parse().ok()?, numbers.next()?.parse().ok()?))
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Kernels {
    pub kernels: Vec<Kernel>,
    /// Directories with modules in them, by version.
    pub modules: Vec<Modules>,
    pub configs: Vec<Config>,
    /// What could not be read, and why.
    pub unseen: Vec<String>,
    /// Files that are called like a kernel, and cannot be one that is read here.
    pub no_kernels: Vec<String>,
}

impl Kernels {
    pub fn read(tree: &Tree) -> Kernels {
        // What a boot loader starts is a kernel, whatever it is called and
        // however it is packed. The loader says where that is on its partition.
        let named = KernelLines::read(tree).kernels();
        let on_each = |path: &String| LOADED_FROM.map(|place| format!("{place}{path}"));
        let named: Vec<String> = named.iter().flat_map(on_each).collect();
        let named = named.iter().map(String::as_str);
        let images: Vec<&str> = IMAGES.iter().copied().chain(named).collect();
        Kernels::read_of(tree, &images, BELOW, &["/boot/config*"])
    }

    /// Those on a partition beside the system, which its loader reads and the
    /// system never mounts. `named` stands in front of every path: `partition
    /// 1: `. What a system has in `/boot` may lie right at the top there.
    /// `more` are the ones that a loader's menu there names.
    pub fn beside(tree: &Tree, named: &str, more: &[String]) -> Kernels {
        let at_the_top = IMAGES
            .iter()
            .map(|one| one.strip_prefix("/boot").unwrap_or(one));
        let mut images: Vec<&str> = at_the_top.chain(IMAGES.iter().copied()).collect();
        images.extend(more.iter().map(|one| &one[..]));
        images.sort_unstable();
        images.dedup();
        let configs = ["/boot/config*", "/config*"];
        let mut found = Kernels::read_of(tree, &images, &[b"/"], &configs);
        let front = |path: &mut Vec<u8>| *path = [named.as_bytes(), path].concat();
        found
            .kernels
            .iter_mut()
            .for_each(|one| front(&mut one.path));
        for one in &mut found.modules {
            front(&mut one.directory);
            one.names.values_mut().for_each(front);
        }
        found
            .unseen
            .iter_mut()
            .for_each(|why| why.insert_str(0, named));
        found
    }

    /// With those of another place.
    pub fn and(mut self, more: Kernels) -> Kernels {
        self.kernels.extend(more.kernels);
        self.modules.extend(more.modules);
        self.configs.extend(more.configs);
        self.unseen.extend(more.unseen);
        self.no_kernels.extend(more.no_kernels);
        self
    }

    fn read_of(tree: &Tree, images: &[&str], below: &[&[u8]], written_down: &[&str]) -> Kernels {
        let mut unseen = Vec::new();
        let mut found = Kernels {
            modules: modules(tree, &mut unseen),
            ..Kernels::default()
        };
        let mut seen: HashSet<Vec<u8>> = HashSet::new();
        let mut images: Vec<Vec<u8>> = images
            .iter()
            .flat_map(|pattern| tree.glob(pattern.as_bytes(), &mut unseen))
            .collect();
        for place in below {
            images.extend(by_their_heads(tree, place, &mut unseen));
        }
        for path in images {
            let Some((real, meta)) = tree.stat(&path) else {
                continue;
            };
            // A text beside it, or the key it was signed with.
            let other = meta.size < SMALLEST || real.ends_with(b".hmac");
            if meta.is_file() && meta.size == 0 && name_version(&path).is_some() {
                let says = format!("`{}` is called like a kernel, and is empty", shown(&path));
                tell(&mut found.no_kernels, says);
            }
            if meta.is_file() && !other && seen.insert(real.clone()) {
                let head = head(tree, &real).unwrap_or_default();
                let file = tree.open(&real).ok();
                let own = file.as_ref();
                let own = own.and_then(|file| body(file, &head, 0, meta.size));
                let version = file
                    .and_then(|file| image_version(&file, &head, own))
                    .or_else(|| name_version(&path))
                    .or_else(|| name_version(&real))
                    .or_else(|| place_version(&real));
                found.kernels.push(Kernel {
                    path: real,
                    version,
                    by_the_modules: false,
                    machine: image_machine(&opened(&head).unwrap_or(head)),
                    packed_with: match own {
                        Some((.., Packing::Other(how))) => Some(how),
                        _ => None,
                    },
                    config_in: None,
                });
            }
        }
        found.kernels.sort_by(|a, b| a.path.cmp(&b.path));
        if let ([only @ Kernel { version: None, .. }], [modules]) =
            (&mut found.kernels[..], &found.modules[..])
        {
            only.version = Some(modules.version.clone());
            only.by_the_modules = true;
        }
        let mut paths = Vec::new();
        for pattern in written_down {
            paths.extend(tree.glob(pattern.as_bytes(), &mut unseen));
        }
        for place in MODULES {
            paths.extend(tree.glob(&join(place, b"*/config"), &mut unseen));
        }
        seen.clear();
        let mut places: Vec<Vec<u8>> = Vec::new();
        for path in paths {
            let Some((real, _)) = tree.stat(&path) else {
                continue;
            };
            if !seen.insert(real) {
                continue;
            }
            if let Some(bytes) = tree.says(&path, CONFIG_MAX, &mut unseen) {
                let config = Config::read(&path, &bytes);
                let version = config.version.clone();
                // One kernel, also when it is written down in two places.
                let mut same = found.configs.iter().zip(&places);
                let same = same.find(|(one, _)| version.is_some() && one.version == version);
                match same {
                    Some((one, _)) if *one == config => {}
                    Some((_, other)) => {
                        let says = format!(
                            "how the kernel was configured is not the same in `{}` and in `{}`",
                            shown(other),
                            shown(&path)
                        );
                        tell(&mut unseen, says);
                    }
                    None if config.options.is_empty() => {}
                    None => {
                        found.configs.push(config);
                        places.push(path);
                    }
                }
            }
        }
        // Where nobody wrote it down the kernel may have it inside, or a module
        // of its own. What more modules are built with has it as well.
        let mut inside = Vec::new();
        let mut shut = Vec::new();
        for kernel in found.without_config() {
            let its = |one: &&Modules| Some(&one.version) == kernel.version.as_ref();
            let modules = found.modules.iter().find(its);
            let module = modules.and_then(|modules| modules.names.get("configs"));
            let mut places = [Some(&kernel.path), module].into_iter().flatten();
            let inside_it = places.find_map(|path| config_inside(tree, path));
            let to_build = || {
                let place = join(&modules?.directory, b"build/.config");
                tree.says(&place, CONFIG_MAX, &mut unseen)
            };
            if let Some(bytes) = inside_it.or_else(to_build) {
                let mut config = Config::read(&kernel.path, &bytes);
                config.version = kernel.version.clone();
                inside.push(config);
            } else if let Some(module) = module {
                let how = head(tree, module).and_then(|head| Packing::of(&head));
                if let Some(Packing::Other(how)) = how {
                    shut.push((kernel.path.clone(), (module.clone(), how)));
                }
            }
        }
        found.configs.extend(inside);
        for (path, config_in) in shut {
            let its = found.kernels.iter_mut().find(|kernel| kernel.path == path);
            its.unwrap().config_in = Some(config_in);
        }
        found.unseen = unseen;
        found
    }

    /// The configurations of the kernels that are there: one left behind by a
    /// kernel that is gone says nothing.
    pub fn in_use(&self) -> Vec<&Config> {
        let versions: Vec<&str> = self
            .kernels
            .iter()
            .filter_map(|kernel| kernel.version.as_deref())
            .collect();
        let fits = |config: &&Config| {
            self.kernels.is_empty()
                || config
                    .version
                    .as_deref()
                    .is_none_or(|version| versions.contains(&version))
        };
        self.configs.iter().filter(fits).collect()
    }

    /// Kernels nobody knows the configuration of.
    pub fn without_config(&self) -> Vec<&Kernel> {
        let configs = self.in_use();
        self.kernels
            .iter()
            .filter(|kernel| {
                !configs
                    .iter()
                    .any(|config| config.version.is_none() || config.version == kernel.version)
            })
            .collect()
    }
}

/// The versions there are modules for. A directory without any, left behind by
/// a kernel that is gone, is none.
fn modules(tree: &Tree, unseen: &mut Vec<String>) -> Vec<Modules> {
    /// Nobody keeps more kernels.
    const MOST: usize = 100;
    let places: BTreeSet<Vec<u8>> = MODULES.iter().filter_map(|p| tree.directory(p)).collect();
    let mut found = Vec::new();
    for place in places {
        for version in tree.list(&place) {
            if found.len() >= MOST {
                let says = format!("`{}` is for more kernels than are looked at", shown(&place));
                tell(unseen, says);
                break;
            }
            let directory = join(&place, &version);
            let mut one = Modules {
                directory: directory.clone(),
                version: shown(&version),
                names: BTreeMap::new(),
                builtin: None,
                asked_by: None,
                needs: BTreeSet::new(),
                together: Vec::new(),
            };
            let mut list = |name| tree.says(&join(&directory, name), CONFIG_MAX, unseen);
            one.builtin = list(b"modules.builtin").map(|bytes| {
                let paths = bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
                paths.filter_map(|path| module_name(name(path))).collect()
            });
            // `depmod` writes a line above them in any case.
            let asked_by = list(b"modules.alias").filter(|bytes| !bytes.is_empty());
            one.asked_by = asked_by.map(|bytes| aliases(&bytes));
            one.needs = needs(&list(b"modules.dep").unwrap_or_default());
            let lines = list(b"modules.softdep").unwrap_or_default();
            let lines = lines.split(|b| *b == b'\n').take(LINES);
            let lines = lines.map(|line| line.split(u8::is_ascii_whitespace));
            let lines = lines.map(|words| words.filter(|word| !word.is_empty()).collect());
            let lines =
                lines.filter_map(|words: Vec<&[u8]>| Together::of(b"modules.softdep", &words));
            one.together = lines.collect();
            one.go_through(tree, &directory, 0, unseen);
            if !one.names.is_empty() {
                found.push(one);
            }
        }
    }
    found
}

impl Modules {
    fn go_through(&mut self, tree: &Tree, directory: &[u8], deep: usize, unseen: &mut Vec<String>) {
        /// No kernel has more, and none has them deeper.
        const MOST: usize = 100_000;
        if deep > 16 || self.names.len() > MOST {
            let says = format!("`{}` has more in it than is read", shown(&self.directory));
            tell(unseen, says);
            return;
        }
        for called in tree.list(directory) {
            let path = join(directory, &called);
            let Ok(meta) = tree.entry(&path) else {
                continue;
            };
            if meta.is_directory() {
                self.go_through(tree, &path, deep + 1, unseen);
                continue;
            }
            let Some(module) = module_name(&called).filter(|_| meta.is_file()) else {
                continue;
            };
            self.names.entry(module).or_insert(path);
        }
    }
}

/// No list of a real kernel has more lines that count, and no name in one is
/// longer.
const LINES: usize = 1 << 17;
const NAME: usize = 1024;

/// `alias net-pf-29 can`. A driver can be for hundreds of devices: one of a kind
/// is enough to know that a device brings it in.
fn aliases(list: &[u8]) -> Vec<(String, String)> {
    let mut of_devices = HashSet::new();
    let pairs = list.split(|b| *b == b'\n').filter_map(|line| {
        let mut words = line
            .split(u8::is_ascii_whitespace)
            .filter(|w| !w.is_empty());
        if words.next()? != b"alias" {
            return None;
        }
        let (name, driver) = (shown(words.next()?), plain(words.next()?));
        let kind = name.split_once(':').map(|(kind, _)| kind.to_string());
        let new = kind.is_none_or(|kind| of_devices.insert((kind, driver.clone())));
        (new && name.len().max(driver.len()) <= NAME).then_some((name, driver))
    });
    pairs.take(LINES).collect()
}

/// `kernel/net/dccp/dccp_ipv4.ko.xz: kernel/net/dccp/dccp.ko.xz`
fn needs(list: &[u8]) -> BTreeSet<(String, String)> {
    let lines = list.split(|b| *b == b'\n').filter_map(|line| {
        let end = line.iter().position(|b| *b == b':')?;
        let driver = module_name(name(&line[..end])).filter(|driver| driver.len() <= NAME)?;
        let others = line[end + 1..].split(u8::is_ascii_whitespace);
        let others = others.filter_map(|path| module_name(name(path)));
        Some(others.map(move |other| (driver.clone(), other)))
    });
    lines.flatten().take(LINES).collect()
}

/// `usb-storage.ko.zst` is the module `usb_storage`: the kernel makes no
/// difference between the two signs.
pub(crate) fn module_name(file: &[u8]) -> Option<String> {
    let name = [&b".ko"[..], b".ko.xz", b".ko.zst", b".ko.gz"]
        .iter()
        .find_map(|end| file.strip_suffix(*end))?;
    Some(plain(name))
}

pub(crate) fn plain(driver: &[u8]) -> String {
    shown(driver).replace('-', "_")
}

/// The version a module says it was built for.
pub(crate) fn built_for(module: &[u8]) -> Option<String> {
    const MARK: Word = Word::new(b"\0vermagic=");
    says(module, &MARK)
}

/// The word behind a mark in a file.
fn says(bytes: &[u8], mark: &Word) -> Option<String> {
    let rest = &bytes[mark.find(bytes, 0)? + mark.len()..];
    let end = rest
        .iter()
        .take(256)
        .position(|b| *b == 0 || b.is_ascii_whitespace())?;
    (end > 0).then(|| shown(&rest[..end]))
}

/// `vmlinuz-6.8.0-163-generic`, `zImage-5.15.0`
fn name_version(path: &[u8]) -> Option<String> {
    let called = shown(name(path));
    let called = called.strip_suffix(".efi").unwrap_or(&called);
    let start = called
        .match_indices(['-', '_'])
        .map(|(at, _)| at + 1)
        .find(|at| called[*at..].starts_with(|c: char| c.is_ascii_digit()))?;
    let version = &called[start..];
    release(version).map(|_| version.to_string())
}

/// The version of a kernel that is kept among its modules.
fn place_version(real: &[u8]) -> Option<String> {
    let (above, version) = split(split(real).0);
    let version = shown(version);
    (MODULES.contains(&above) && release(&version).is_some()).then_some(version)
}

/// The files in or below `place` that begin as a kernel does.
fn by_their_heads(tree: &Tree, place: &[u8], unseen: &mut Vec<String>) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    let (mut names, mut files) = (0, 0);
    let mut ahead = vec![(place.to_vec(), 1)];
    while let Some((directory, deep)) = ahead.pop() {
        for name in tree.list(&directory) {
            let path = join(&directory, &name);
            let Ok(meta) = tree.entry(&path) else {
                continue;
            };
            names += 1;
            if meta.is_directory() && deep < BELOW_DEEP {
                ahead.push((path, deep + 1));
            } else if meta.is_file() && meta.size >= SMALLEST {
                files += 1;
                let is_one = |head: &Vec<u8>| {
                    is_a_kernel(head) || opened(head).is_some_and(|inside| is_a_kernel(&inside))
                };
                if head(tree, &path).as_ref().is_some_and(is_one) {
                    found.push(path);
                }
            }
            if names > BELOW_NAMES || files > BELOW_FILES {
                let says = format!(
                    "`{}` has more in it than was looked through for kernels",
                    shown(place)
                );
                tell(unseen, says);
                return found;
            }
        }
    }
    found.sort();
    found
}

/// The first part of what is packed as a whole with gzip or zstd.
fn opened(head: &[u8]) -> Option<Vec<u8>> {
    const FIRST: usize = 128 * 1024;
    if head.starts_with(&zstd::MAGIC) {
        let mut first = None;
        let mut see = |piece: &[u8], _| {
            first = Some(piece.to_vec());
            true
        };
        // This is cut off somewhere: what comes out before that is enough.
        zstd::through(&mut &head[..], MARKED, FIRST as u64, &mut see);
        return first;
    }
    let from = behind_the_head(head)?;
    let mut output = vec![0; FIRST];
    let mut state = Box::new(InflateState::new(DataFormat::Raw));
    let step = inflate(&mut state, &head[from..], &mut output, MZFlush::None);
    output.truncate(step.bytes_written);
    Some(output)
}

/// A kernel says itself that it is one. One that is packed as a whole in another
/// way than with gzip or zstd does not, and is known only by its name.
fn is_a_kernel(head: &[u8]) -> bool {
    let at = |at: usize, says: &[u8]| head.get(at..at + says.len()) == Some(says);
    let for_the_firmware = head.starts_with(b"MZ")
        && (at(4, b"zimg")
            || sections(head)
                .iter()
                .any(|one| one.0.starts_with(b".linux")));
    at(56, b"ARM\x64")
        || at(56, b"RSC\x05")
        || at(0x202, b"HdrS")
        || number(head, 0x24, 4) == ZIMAGE
        || for_the_firmware
        // Of what U-Boot starts, this number is a kernel's.
        || head.starts_with(UBOOT) && head.get(30) == Some(&2)
}

/// What a kernel begins with. Where all of it is packed with zstd, the first
/// block is in there: that has 128 KiB at most.
fn head(tree: &Tree, real: &[u8]) -> Option<Vec<u8>> {
    let mut file = tree.open(real).ok()?;
    let mut head = vec![0; 132 * 1024];
    let mut length = 0;
    while length < head.len() {
        match file.read(&mut head[length..]).ok()? {
            0 => break,
            read => length += read,
        }
    }
    head.truncate(length);
    Some(head)
}

/// A number with its lowest byte first.
fn number(head: &[u8], at: usize, width: usize) -> Option<usize> {
    let digits = head.get(at..at.checked_add(width)?)?.iter().rev();
    Some(digits.fold(0, |n, b| (n << 8) | usize::from(*b)))
}

/// Where the head of a program for the firmware begins.
fn for_the_firmware(head: &[u8]) -> Option<usize> {
    let start = head.starts_with(b"MZ").then(|| number(head, 0x3c, 4))??;
    (head.get(start..start.checked_add(4)?)? == b"PE\0\0").then_some(start)
}

/// The processor a kernel is for, as its head says.
fn image_machine(head: &[u8]) -> Option<Processor> {
    if let Some(start) = for_the_firmware(head) {
        return match number(head, start + 4, 2)? {
            0x8664 => Some((X86_64, true)),
            0x014c => Some((X86, false)),
            0xaa64 => Some((AARCH64, true)),
            0x01c0 | 0x01c2 | 0x01c4 => Some((ARM, false)),
            0x5064 => Some((RISCV, true)),
            0x5032 => Some((RISCV, false)),
            _ => None,
        };
    }
    if head.starts_with(MAGIC) {
        let low_first = *head.get(5)? == 1;
        let machine = [*head.get(18)?, *head.get(19)?];
        let machine = match low_first {
            true => u16::from_le_bytes(machine),
            false => u16::from_be_bytes(machine),
        };
        return Some((machine, *head.get(4)? == 2));
    }
    // U-Boot's own number for each.
    if head.starts_with(UBOOT) {
        return match head.get(29)? {
            2 => Some((ARM, false)),
            3 => Some((X86, false)),
            22 => Some((AARCH64, true)),
            24 => Some((X86_64, true)),
            _ => None,
        };
    }
    match head.get(56..60)? {
        b"ARM\x64" => return Some((AARCH64, true)),
        b"RSC\x05" => return Some((RISCV, true)),
        _ => {}
    }
    if number(head, 0x24, 4) == ZIMAGE {
        return Some((ARM, false));
    }
    // Since this version of the head it says whether it takes 64 bits.
    let is_x86 = head.get(0x202..0x206)? == b"HdrS" && number(head, 0x206, 2)? >= 0x020c;
    let wide = number(head, 0x236, 2)? & 1 == 1;
    is_x86.then_some(if wide { (X86_64, true) } else { (X86, false) })
}

/// What a kernel says of itself, as far as it is not packed in a way that is
/// not read here. `own` is where the kernel itself is.
fn image_version(file: &Reading, head: &[u8], own: Option<Part>) -> Option<String> {
    if let Some(version) = bz_image(head) {
        return Some(version);
    }
    // U-Boot's: `Linux-5.15.0`
    if head.starts_with(UBOOT) {
        let called = head.get(32..64)?;
        let called = &called[..called.iter().position(|b| *b == 0).unwrap_or(32)];
        return name_version(called);
    }
    // A kernel with what it is started with, in one file for the firmware.
    for (section, at, length) in sections(head) {
        if section.starts_with(b".uname") {
            let mut says = vec![0; length.min(256)];
            file.read_exact_at(&mut says, at).ok()?;
            let end = says
                .iter()
                .position(|b| *b == 0 || b.is_ascii_whitespace())
                .unwrap_or(says.len());
            return Some(shown(&says[..end]));
        }
        if section.starts_with(b".linux") {
            let mut inner = vec![0; 128 * 1024];
            let read = file.read_at(&mut inner, at).ok()?;
            if let Some(version) = bz_image(&inner[..read]) {
                return Some(version);
            }
        }
    }
    let (at, length, packing) = own?;
    let mut version = None;
    let mut see = |piece: &[u8], _| {
        version = first_line(piece);
        version.is_some()
    };
    through(file, (at, length.min(SEARCHED), packing), &mut see);
    version
}

/// The version in the line a kernel writes first, where that is in here. The
/// same words are in it once more, with no number behind them.
fn first_line(mut bytes: &[u8]) -> Option<String> {
    while let Some(at) = MARK.find(bytes, 0) {
        bytes = &bytes[at..];
        let version = says(&bytes[..bytes.len().min(MARKED)], &MARK);
        if version.as_deref().and_then(release).is_some() {
            return version;
        }
        bytes = &bytes[MARK.len()..];
    }
    None
}

/// How something is packed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Packing {
    Not,
    Gzip,
    Zstd,
    /// With this, which is not read here.
    Other(&'static str),
}

/// What it begins with then, as the kernel itself tells them apart
/// (`lib/decompress.c`), and what the head for the firmware calls it.
const PACKINGS: [(&[u8], &[u8], Packing); 8] = [
    (&[0x1f, 0x8b], b"gzip", Packing::Gzip),
    (&zstd::MAGIC, b"zstd", Packing::Zstd),
    (b"\xfd7zXZ", b"xz", Packing::Other("xz")),
    (&[0x02, 0x21, 0x4c, 0x18], b"lz4", Packing::Other("lz4")),
    (&[0x04, 0x22, 0x4d, 0x18], b"lz4", Packing::Other("lz4")),
    (&[0x5d, 0, 0], b"lzma", Packing::Other("lzma")),
    (b"\x89LZO", b"lzo", Packing::Other("lzo")),
    (b"BZh", b"bzip2", Packing::Other("bzip2")),
];

impl Packing {
    fn of(begins: &[u8]) -> Option<Packing> {
        let mut all = PACKINGS.iter();
        let own = all.find(|(magic, ..)| begins.starts_with(magic))?;
        Some(own.2)
    }

    /// Older releases write `zstd22` and `xzkern`.
    fn called(name: &[u8]) -> Option<Packing> {
        let mut all = PACKINGS.iter();
        let own = all.find(|(_, called, _)| name.starts_with(called))?;
        Some(own.2)
    }
}

/// A part of a file: where it is, how long, and how it is packed.
type Part = (u64, u64, Packing);

/// The part of a kernel that is packed: in one that is made for the firmware of
/// other processors than x86, or all of it.
fn packed(head: &[u8], size: u64) -> Option<Part> {
    if let Some(packing) = Packing::of(head) {
        return Some((0, size, packing));
    }
    if !head.starts_with(b"MZ") || head.get(4..8)? != b"zimg" {
        return None;
    }
    let packing = Packing::called(head.get(24..56)?)?;
    let (at, length) = (number(head, 8, 4)? as u64, number(head, 12, 4)? as u64);
    Some((at, length.min(size.saturating_sub(at)), packing))
}

/// Shows a part of a file piece by piece, or what comes out of it where it is
/// packed, until `see` has enough. The end of one piece is the beginning of the
/// next: so many bytes of it have been seen before.
fn through(
    file: &Reading,
    (at, length, packing): Part,
    see: &mut dyn FnMut(&[u8], usize) -> bool,
) -> Option<()> {
    match packing {
        Packing::Not => as_it_is(file, at, length, see),
        Packing::Gzip => through_gzip(file, at, length, see),
        Packing::Zstd => through_zstd(file, at, length, see),
        // No word is looked for in there: one that seems to be there is not.
        Packing::Other(_) => None,
    }
}

fn as_it_is(
    file: &Reading,
    at: u64,
    length: u64,
    see: &mut dyn FnMut(&[u8], usize) -> bool,
) -> Option<()> {
    let mut chunk = vec![0; 1024 * 1024];
    let (mut from, mut again) = (0, 0);
    while from < length {
        let most = chunk.len() as u64;
        let most = most.min(length - from) as usize;
        let read = file.read_at(&mut chunk[..most], at + from).ok()?;
        if see(&chunk[..read], again) || read <= MARKED {
            break;
        }
        from += (read - MARKED) as u64;
        again = MARKED;
    }
    Some(())
}

fn through_zstd(
    file: &Reading,
    at: u64,
    length: u64,
    see: &mut dyn FnMut(&[u8], usize) -> bool,
) -> Option<()> {
    let left = length.min(UNPACKED);
    let mut input = BufReader::with_capacity(128 * 1024, Rest { file, at, left });
    zstd::through(&mut input, MARKED, UNPACKED, see)
}

/// What was not read yet of a part of a file.
struct Rest<'a> {
    file: &'a Reading<'a>,
    at: u64,
    left: u64,
}

impl Read for Rest<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let most = self.left.min(into.len() as u64) as usize;
        let read = self.file.read_at(&mut into[..most], self.at)?;
        self.at += read as u64;
        self.left -= read as u64;
        Ok(read)
    }
}

fn through_gzip(
    file: &Reading,
    at: u64,
    length: u64,
    see: &mut dyn FnMut(&[u8], usize) -> bool,
) -> Option<()> {
    let mut input = vec![0; 128 * 1024];
    let read = file.read_at(&mut input, at).ok()?;
    let read = read.min(usize::try_from(length).unwrap_or(read));
    let (mut from, mut to) = (behind_the_head(&input[..read])?, read);
    let (mut next, end) = (at + read as u64, at + length);
    let mut state = Box::new(InflateState::new(DataFormat::Raw));
    let mut output = vec![0; 1024 * 1024];
    let (mut filled, mut unpacked, mut again) = (0, 0, 0);
    loop {
        let step = inflate(
            &mut state,
            &input[from..to],
            &mut output[filled..],
            MZFlush::None,
        );
        from += step.bytes_consumed;
        filled += step.bytes_written;
        unpacked += step.bytes_written as u64;
        let goes_on = step.status == Ok(MZStatus::Ok) && unpacked < UNPACKED;
        if filled == output.len() || !goes_on {
            if see(&output[..filled], again) || !goes_on {
                return Some(());
            }
            output.copy_within(filled - MARKED.., 0);
            (filled, again) = (MARKED, MARKED);
        }
        if from == to {
            let most = input.len().min((end - next) as usize);
            (from, to) = (0, file.read_at(&mut input[..most], next).ok()?);
            next += to as u64;
        }
    }
}

/// What a kernel has inside that was built with `CONFIG_IKCONFIG`: its
/// configuration, packed with gzip, between these two marks.
const CONFIG_BEGINS: Word = Word::new(b"IKCFG_ST");
const CONFIG_ENDS: Word = Word::new(b"IKCFG_ED");

/// Where the kernel itself is in a file, and how it is packed there; `None` where
/// nobody can tell.
fn body(file: &Reading, head: &[u8], at: u64, size: u64) -> Option<Part> {
    if let Some((inside, length, packing)) = packed(head, size) {
        return Some((at + inside, length, packing));
    }
    // In front of the kernel for x86 is the part that unpacks it.
    if head.get(0x202..0x206) == Some(b"HdrS") {
        let sectors = usize::from(*head.get(0x1f1)?);
        let before = (if sectors == 0 { 4 } else { sectors } + 1) * 512;
        let inside = (before + number(head, 0x248, 4)?) as u64;
        let length = number(head, 0x24c, 4)? as u64;
        let mut begins = [0; 8];
        file.read_exact_at(&mut begins, at + inside).ok()?;
        return Some((at + inside, length, Packing::of(&begins)?));
    }
    if head.starts_with(b"MZ") && head.get(4..8)? == b"zimg" || number(head, 0x24, 4) == ZIMAGE {
        return None;
    }
    let of_the_kernel = |(name, ..): &(Vec<u8>, u64, usize)| name.starts_with(b".linux");
    if let Some((_, inside, length)) = sections(head).into_iter().find(of_the_kernel) {
        let mut own = vec![0; 128 * 1024];
        let read = file.read_at(&mut own, at + inside).ok()?;
        // One in another is no kernel.
        let is_plain = !sections(&own[..read]).iter().any(of_the_kernel);
        let own = is_plain.then_some(&own[..read])?;
        return body(file, own, at + inside, length as u64);
    }
    Some((at, size, Packing::Not))
}

/// The configuration that a kernel, or the module for that, has inside.
fn config_inside(tree: &Tree, real: &[u8]) -> Option<Vec<u8>> {
    let size = tree.entry(real).ok()?.size;
    let (head, file) = (head(tree, real)?, tree.open(real).ok()?);
    let (at, length, packing) = body(&file, &head, 0, size)?;
    let mut found: Option<Vec<u8>> = None;
    let mut see = |piece: &[u8], again: usize| {
        match &mut found {
            Some(bytes) => bytes.extend_from_slice(&piece[again..]),
            None => {
                let at = CONFIG_BEGINS.find(piece, 0);
                found = at.map(|at| piece[at + CONFIG_BEGINS.len()..].to_vec());
            }
        }
        let is_whole = |bytes: &Vec<u8>| {
            bytes.len() as u64 >= CONFIG_MAX || CONFIG_ENDS.find(bytes, 0).is_some()
        };
        found.as_ref().is_some_and(is_whole)
    };
    let length = length.min(UNPACKED);
    match packing {
        // It is packed itself, and what is packed once more does not get
        // shorter: many leave such a part as it is.
        Packing::Other("xz") => _ = see(&left_by_xz(&file, at, length)?, 0),
        Packing::Other(_) => as_it_is(&file, at, length, &mut see)?,
        _ => through(&file, (at, length, packing), &mut see)?,
    }
    let packed = found?;
    let is_whole = !matches!(packing, Packing::Other(_));
    out_of(&packed[..CONFIG_ENDS.find(&packed, 0)?], is_whole)
}

/// The parts of something packed with xz that are in it as they were, with a
/// zero for each of the others: `lzma2` puts a head in front of every one.
fn left_by_xz(file: &Reading, at: u64, length: u64) -> Option<Vec<u8>> {
    const MOST: u64 = 64 * 1024 * 1024;
    let mut bytes = vec![0; length.min(MOST) as usize];
    let read = file.read_at(&mut bytes, at).ok()?;
    bytes.truncate(read);
    let from_behind =
        |at: usize| Some(usize::from(*bytes.get(at)?) << 8 | usize::from(*bytes.get(at + 1)?));
    // The head of all of it, and the one of the first block.
    let mut at = 12 + (usize::from(*bytes.get(12)?) + 1) * 4;
    let mut left = Vec::new();
    loop {
        match *bytes.get(at)? {
            0 => return Some(left),
            1 | 2 => {
                let length = from_behind(at + 1)? + 1;
                left.extend_from_slice(bytes.get(at + 3..at + 3 + length)?);
                at += 3 + length;
            }
            kind @ 0x80.. => {
                left.push(0);
                at += 5 + usize::from(kind >= 0xc0) + from_behind(at + 3)? + 1;
            }
            _ => return None,
        }
    }
}

/// The sum that gzip writes behind what it has packed.
fn crc32(bytes: &[u8]) -> u32 {
    let one = |sum: u32, byte: &u8| {
        let next = |sum: u32, _| (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg());
        (0..8).fold(sum ^ u32::from(*byte), next)
    };
    !bytes.iter().fold(!0, one)
}

/// All that comes out of something packed with gzip, unless it was cut off or
/// is longer than any configuration. Where nobody knows that all of it is there
/// (`is_whole`), its sum has to be right.
fn out_of(packed: &[u8], is_whole: bool) -> Option<Vec<u8>> {
    let mut input = &packed[behind_the_head(packed)?..];
    let mut state = Box::new(InflateState::new(DataFormat::Raw));
    let (mut all, mut piece) = (Vec::new(), vec![0; 64 * 1024]);
    loop {
        let step = inflate(&mut state, input, &mut piece, MZFlush::None);
        input = &input[step.bytes_consumed..];
        all.extend_from_slice(&piece[..step.bytes_written]);
        let goes_on = step.bytes_consumed + step.bytes_written > 0;
        match step.status {
            Ok(MZStatus::StreamEnd) => {
                let sum = || Some(input.get(..4)? == crc32(&all).to_le_bytes());
                return (is_whole || sum()?).then_some(all);
            }
            Ok(MZStatus::Ok) if goes_on && all.len() as u64 <= CONFIG_MAX => {}
            _ => return None,
        }
    }
}

/// All of a file that is packed with gzip, where that is no longer than what is
/// read of a configuration.
pub(crate) fn unpacked(packed: &[u8]) -> Option<Vec<u8>> {
    out_of(packed, true)
}

/// How long the head of something packed with gzip is: ten bytes, and what
/// they announce.
fn behind_the_head(bytes: &[u8]) -> Option<usize> {
    let marks = *bytes
        .get(3)
        .filter(|_| bytes.starts_with(&[0x1f, 0x8b, 8]))?;
    let mut at = 10;
    if marks & 4 != 0 {
        at += 2 + number(bytes, at, 2)?;
    }
    // A name and a remark, each up to a zero.
    for mark in [8, 16] {
        if marks & mark != 0 {
            at += bytes.get(at..)?.iter().position(|b| *b == 0)? + 1;
        }
    }
    at += if marks & 2 != 0 { 2 } else { 0 };
    (at <= bytes.len()).then_some(at)
}

/// The version x86's kernels have in front of the compressed part.
fn bz_image(head: &[u8]) -> Option<String> {
    if head.get(0x202..0x206)? != b"HdrS" {
        return None;
    }
    let at = usize::from(u16::from_le_bytes([*head.get(0x20e)?, *head.get(0x20f)?]));
    let text = head.get(0x200 + at..)?;
    let end = text
        .iter()
        .take(128)
        .position(|b| *b == 0 || b.is_ascii_whitespace())?;
    let version = shown(&text[..end]);
    (at > 0 && release(&version).is_some()).then_some(version)
}

/// Name, place and length of the sections of a program for the firmware.
pub(super) fn sections(head: &[u8]) -> Vec<(Vec<u8>, u64, usize)> {
    let number = |at: usize, width: usize| number(head, at, width);
    let read = || {
        let start = for_the_firmware(head)?;
        let count = number(start + 6, 2)?.min(96);
        let table = start + 24 + number(start + 20, 2)?;
        let one = |index: usize| {
            let entry = table + 40 * index;
            let called = head.get(entry..entry + 8)?.to_vec();
            let length = number(entry + 8, 4)?.min(number(entry + 16, 4)?);
            Some((called, number(entry + 20, 4)? as u64, length))
        };
        Some((0..count).filter_map(one).collect())
    };
    read().unwrap_or_default()
}

/// The beginning of a kernel for x86 that says which version it is; nothing in
/// it can be started.
pub(crate) fn make(version: &str) -> Vec<u8> {
    let mut bytes = vec![0; 70 * 1024];
    bytes[0x202..0x206].copy_from_slice(b"HdrS");
    bytes[0x20e..0x210].copy_from_slice(&0x3000u16.to_le_bytes());
    let says = format!("{version} (somebody@somewhere) #1 SMP\0");
    bytes[0x3200..0x3200 + says.len()].copy_from_slice(says.as_bytes());
    bytes
}

/// The same one packed: as `Image.gz`, or for the firmware of 64-bit ARM.
#[cfg(test)]
pub(crate) fn pack(kernel: &[u8], for_the_firmware: bool) -> Vec<u8> {
    let mut packed = vec![0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 3];
    packed.extend(b"Image\0");
    packed.extend(miniz_oxide::deflate::compress_to_vec(kernel, 1));
    if !for_the_firmware {
        packed.resize(packed.len().max(70 * 1024), 0);
        return packed;
    }
    behind_a_head("gzip", &packed)
}

/// What the firmware of 64-bit ARM starts: in front of a kernel that is packed,
/// the one that unpacks it says what with.
#[cfg(test)]
pub(crate) fn behind_a_head(called: &str, packed: &[u8]) -> Vec<u8> {
    let mut image = vec![0; 200 * 1024];
    image[..8].copy_from_slice(b"MZ\0\0zimg");
    image[8..12].copy_from_slice(&(200u32 * 1024).to_le_bytes());
    image[12..16].copy_from_slice(&(packed.len() as u32).to_le_bytes());
    image[24..24 + called.len()].copy_from_slice(called.as_bytes());
    image[56..60].copy_from_slice(b"ARM\x64");
    [&image, packed].concat()
}

/// The same for x86, where only what is packed says how that was done.
#[cfg(test)]
pub(crate) fn in_front_of(mut image: Vec<u8>, packed: &[u8]) -> Vec<u8> {
    image[0x1f1] = 2;
    let at = (image.len() - 3 * 512) as u32;
    image[0x248..0x24c].copy_from_slice(&at.to_le_bytes());
    image[0x24c..0x250].copy_from_slice(&(packed.len() as u32).to_le_bytes());
    [&image, packed].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::{Little, Work};

    /// Three hundred megabytes of nothing in four: each word of thirteen bits
    /// says "the last byte 258 times more".
    fn bomb() -> Vec<u8> {
        let mut bits: Vec<bool> = Vec::new();
        // The last block, with the usual words; and one byte, a zero.
        bits.extend([true, true, false]);
        bits.extend([false, false, true, true, false, false, false, false]);
        let again = [
            true, true, false, false, false, true, false, true, false, false, false, false, false,
        ];
        let mut bytes = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
        bits.extend(again.iter().cycle().take(13 * 1_200_000));
        bytes.extend(bits.chunks(8).map(|eight| {
            let bits = eight.iter().enumerate();
            bits.fold(0u8, |byte, (at, bit)| byte | u8::from(*bit) << at)
        }));
        bytes
    }

    #[test]
    fn a_packed_kernel_says_its_version_inside() {
        // Something that gets no smaller when it is packed.
        let mut last = 1u32;
        let mut inside: Vec<u8> = std::iter::repeat_with(|| {
            last = last.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (last >> 16) as u8
        })
        .take(2 * 1024 * 1024)
        .collect();
        // Across the end of what is looked at once, and behind the same words
        // with something else.
        let says = b"Linux version 6.12.60-0-virt (x) ";
        inside[1024 * 1024 - 10..][..says.len()].copy_from_slice(says);
        inside[2000..2020].copy_from_slice(b"Linux version %s (%s");
        let little = Little::new();
        let read = |bytes: Vec<u8>| {
            little.file("/boot/vmlinuz-virt", 0o644, bytes);
            Kernels::read(&little.tree).kernels[0].version.clone()
        };
        for for_the_firmware in [false, true] {
            let packed = pack(&inside, for_the_firmware);
            assert_eq!(read(packed.clone()).unwrap(), "6.12.60-0-virt");
            // Damaged, or cut before it comes to that.
            let mut damaged = packed.clone();
            let at = if for_the_firmware { 200 * 1024 } else { 0 };
            damaged[at + 16..at + 600].fill(0xff);
            assert_eq!(read(damaged), None);
            assert_eq!(read(packed[..at + 500 * 1024].to_vec()), None);
        }
        // With one of the other ways to pack it that is not read here, and with
        // a place that is not in the file.
        let mut other = pack(&inside, true);
        other[24..28].copy_from_slice(b"lzma");
        assert_eq!(read(other), None);
        let mut nowhere = pack(&inside, true);
        nowhere[8..16].fill(0xff);
        assert_eq!(read(nowhere), None);
        assert_eq!(read(pack(b"nothing", true)), None);
        // One that never ends.
        let begun = Work::begin();
        assert_eq!(read(bomb()), None);
        assert!(begun.seconds() < 30, "{}", begun.seconds());
    }

    /// What a boot loader starts is a kernel, though neither its name nor its
    /// first bytes say so; and it says where that is on its own partition.
    #[test]
    fn a_kernel_is_known_by_the_boot_loader() {
        let little = Little::new();
        let menu = "menuentry 'x' {\n  linux /homemade-6.9.4 root=/dev/vda2 ro\n}\n";
        little
            .file("/boot/homemade-6.9.4", 0o644, vec![0x28; 70 * 1024])
            .file("/boot/other-6.9.3", 0o644, vec![0x28; 70 * 1024]);
        assert_eq!(Kernels::read(&little.tree).kernels, []);
        little.file("/boot/grub/grub.cfg", 0o644, menu);
        let found = Kernels::read(&little.tree).kernels;
        let found: Vec<(String, Option<&str>)> = found
            .iter()
            .map(|one| (shown(&one.path), one.version.as_deref()))
            .collect();
        let own = "/boot/homemade-6.9.4".to_string();
        assert_eq!(found, [(own, Some("6.9.4"))]);
    }

    /// A kernel can have its configuration inside, wherever that lies in it and
    /// however the kernel itself is packed; or a module has it.
    #[test]
    fn a_kernel_has_its_configuration_inside() {
        let text = "# Linux/arm64 6.9.4 Kernel Configuration\nCONFIG_ARM64=y\nCONFIG_A=y\n";
        let inside = |before: usize| {
            let mut bytes = vec![0; before];
            bytes[56..60].copy_from_slice(b"ARM\x64");
            bytes[100..130].copy_from_slice(b"Linux version 6.9.4 (x) #1 SMP");
            // The words alone are nothing.
            bytes[200..208].copy_from_slice(b"IKCFG_ED");
            bytes.extend(b"IKCFG_ST");
            bytes.extend(&pack(text.as_bytes(), false)[..400]);
            bytes.extend(b"IKCFG_ED");
            bytes.resize(bytes.len() + 4 * 1024 * 1024, 7);
            bytes
        };
        let for_x86 = || in_front_of(make("6.9.4"), &pack(&inside(90_000), false));
        let read = |little: &Little| {
            let found = Kernels::read(&little.tree);
            assert_eq!(found.kernels.len(), 1);
            let missing = found.without_config().len();
            let configs = found.configs.iter();
            let has_it = configs.filter(|one| one.is("CONFIG_A", "y")).count();
            (has_it, missing)
        };
        let little = Little::new();
        // Across the end of what is looked at at once.
        for before in [90_000, 1024 * 1024 - 3, 1024 * 1024 + 300] {
            let plain = inside(before);
            for bytes in [plain.clone(), pack(&plain, false), pack(&plain, true)] {
                little.file("/boot/vmlinuz-6.9.4", 0o644, bytes);
                assert_eq!(read(&little), (1, 0), "{before}");
            }
        }
        little.file("/boot/vmlinuz-6.9.4", 0o644, for_x86());
        assert_eq!(read(&little), (1, 0));
        // What is written down comes first.
        little.file("/boot/config-6.9.4", 0o644, "CONFIG_A=m\n");
        assert_eq!(read(&little), (0, 0));
        little.remove("/boot/config-6.9.4");
        // Cut off, or without any.
        let mut cut = inside(90_000);
        cut.truncate(90_100);
        for bytes in [cut, make("6.9.4")] {
            little.file("/boot/vmlinuz-6.9.4", 0o644, bytes);
            assert_eq!(read(&little), (0, 1));
        }
        let module = "/lib/modules/6.9.4/kernel/kernel/configs.ko";
        little.file(module, 0o644, inside(90_000));
        assert_eq!(read(&little), (1, 0));
    }

    /// A small kernel for 64-bit ARM, 6.12.122+deb13-cloud-arm64, with
    /// `CONFIG_A=y` in the configuration inside. It is packed as the kernel's own
    /// build does it, with `zstd -22 --ultra`: what is repeated in the version is
    /// left out, and the rest reads like another one.
    const PACKED: &[u8] =
        b"(\xb5/\xfd\x04\x88\x9d\x05\x004\x09MZ\0ARMd\0Linux version 6.122+deb13-cloud-arm64 (a@\
        b) #1 SMP\nIKCFG_ST\x1f\x8b\x08\0\0\0\0\0\x02\x03SV\xf0\xc9\xcc+\xad\xd0O,\xca53Q0\
        \xd334\x02\"#\x05\xef\xd4\xa2\xbc\xd4\x1c\x05\xe7\xfc\xbc\xb4\xcc\xf4\xd2\xa2\xc4\
        \x92\xcc\xfc<.g\x7f?7O\xf7x\xc7 _3\x13\xdbJ8\xd7\xb6\x92\x0b\0\x7f\xd8\x14\x15FED\
        \x08\0\x93\x0ez`\xf9\xe7\xd1\xe2\xb0vsq\xa0\xdb\x04\xbf\xff\xd0\x7ft@\0>\xf0\x9fN\
        \xe0\x06y\xd5|\x08";

    #[test]
    fn a_kernel_that_is_packed_with_zstd_is_read() {
        let mut for_x86 = make("6.9.4");
        // Behind it stands how much comes out.
        let with_its_length = [PACKED, &(80u32 * 1024).to_le_bytes()].concat();
        let says_it = in_front_of(for_x86.clone(), &with_its_length);
        for_x86[0x20e..0x210].fill(0);
        let says_nothing = in_front_of(for_x86, &with_its_length);
        // No kernel is as small as this one: something to pass over comes along.
        let nothing = [&b"\x50\x2a\x4d\x18\0\0\x01\0"[..], &[0; 0x10000]].concat();
        let whole = [PACKED, &nothing].concat();
        let its_own = "6.12.122+deb13-cloud-arm64";
        let arm = Some((AARCH64, true));
        for (path, bytes, version, machine) in [
            ("/boot/vmlinuz", behind_a_head("zstd", PACKED), its_own, arm),
            // Up to 6.12 it was called so.
            (
                "/boot/vmlinuz",
                behind_a_head("zstd22", PACKED),
                its_own,
                arm,
            ),
            ("/boot/vmlinuz", says_it, "6.9.4", None),
            ("/boot/vmlinuz", says_nothing, its_own, None),
            // Known by what is inside, not by its name.
            ("/boot/system.a", whole, its_own, arm),
        ] {
            let little = Little::new();
            little.file(path, 0o644, bytes);
            let found = Kernels::read(&little.tree);
            let [kernel] = &found.kernels[..] else {
                panic!("{path}: {:?}", found.kernels);
            };
            assert_eq!(kernel.version.as_deref(), Some(version), "{path}");
            assert_eq!(kernel.machine, machine, "{path}");
            let configs = found.configs.iter();
            let configs: Vec<bool> = configs.map(|one| one.is("CONFIG_A", "y")).collect();
            assert_eq!(configs, [true], "{path} {version}");
            assert!(found.without_config().is_empty());
        }
    }

    /// Something packed with xz: each part either as it is or, as one can only
    /// see here, made shorter.
    fn with_xz(parts: &[(bool, &[u8])]) -> Vec<u8> {
        let mut bytes = b"\xfd7zXZ\0\0\x01....\x02...........".to_vec();
        for (index, (is_left, part)) in parts.iter().enumerate() {
            let length = (part.len() as u16 - 1).to_be_bytes();
            match is_left {
                true => bytes.push(if index == 0 { 1 } else { 2 }),
                false => bytes.extend([0xe0, 0, 99]),
            }
            bytes.extend(length);
            bytes.extend((!is_left).then_some(0x5d));
            bytes.extend(*part);
        }
        bytes.extend([0; 5000]);
        bytes
    }

    /// `rpi-update` brings what the kernel was configured with in a module of its
    /// own, packed with xz. That is packed already, so xz leaves it as it is.
    #[test]
    fn a_configuration_in_a_packed_module_is_read_where_it_is_left_as_it_was() {
        let text = b"# Linux/arm64 6.9.4 Kernel Configuration\nCONFIG_A=y\n";
        let own = [
            &b"IKCFG_ST\x1f\x8b\x08\0\0\0\0\0\0\x03"[..],
            &miniz_oxide::deflate::compress_to_vec(text, 1),
            &crc32(text).to_le_bytes(),
            &(text.len() as u32).to_le_bytes(),
            b"IKCFG_ED",
        ]
        .concat();
        let (begin, end) = own.split_at(40);
        let mut damaged = own.clone();
        damaged[30] ^= 1;
        const MODULE: &str = "/lib/modules/6.9.4/kernel/kernel/configs.ko.xz";
        for (is_there, parts) in [
            (true, vec![(true, &own[..])]),
            // A new part begins every 64 KiB, wherever that is.
            (
                true,
                vec![(false, b"x"), (true, begin), (true, end), (false, b"x")],
            ),
            (false, vec![(true, begin), (false, end)]),
            (false, vec![(true, begin), (false, b"x"), (true, end)]),
            (false, vec![(true, &damaged[..])]),
        ] {
            let little = Little::new();
            little
                .file("/boot/vmlinuz-6.9.4", 0o644, make("6.9.4"))
                .file(MODULE, 0o644, with_xz(&parts));
            let found = Kernels::read(&little.tree);
            let configs = found.configs.iter();
            let configs: Vec<bool> = configs.map(|one| one.is("CONFIG_A", "y")).collect();
            let [kernel] = &found.kernels[..] else {
                panic!("{:?}", found.kernels);
            };
            match is_there {
                true => assert_eq!((configs, &kernel.config_in), (vec![true], &None)),
                false => {
                    assert!(configs.is_empty(), "{parts:?}");
                    let own = kernel.config_in.as_ref().unwrap();
                    assert_eq!((shown(&own.0).as_str(), own.1), (MODULE, "xz"));
                }
            }
        }
        // The same of a kernel that is packed so, or in another way.
        for packed in [
            behind_a_head("xzkern", &with_xz(&[(false, b"x"), (true, &own)])),
            behind_a_head("lz4", &[&[7; 5000], &own[..], &[7; 5000]].concat()),
        ] {
            let little = Little::new();
            little.file("/boot/vmlinuz-6.9.4", 0o644, packed);
            let found = Kernels::read(&little.tree);
            assert_eq!(found.configs.len(), 1);
        }
    }

    /// What modules of others are built with has the configuration as well, and
    /// says it only of its own kernel.
    #[test]
    fn a_configuration_that_others_build_with_counts_where_there_is_no_other() {
        let text = "# Linux/arm64 6.9.4 Kernel Configuration\nCONFIG_A=y\n";
        let little = Little::new();
        little
            .file("/boot/vmlinuz-6.9.4", 0o644, make("6.9.4"))
            .file("/lib/modules/6.9.4/kernel/x.ko", 0o644, "x")
            .file("/lib/modules/6.9.4/build/.config", 0o644, text)
            .file("/lib/modules/6.1.0/build/.config", 0o644, "CONFIG_A=n\n");
        let found = Kernels::read(&little.tree);
        let configs: Vec<_> = found
            .configs
            .iter()
            .map(|one| one.version.as_deref())
            .collect();
        assert_eq!(configs, [Some("6.9.4")]);
        assert!(found.configs[0].is("CONFIG_A", "y"));
        little.file("/boot/config-6.9.4", 0o644, text.replace("=y", "=m"));
        let found = Kernels::read(&little.tree);
        assert!(found.configs.len() == 1 && found.configs[0].is("CONFIG_A", "m"));
    }

    /// Nobody looks for a version in what is packed: what is there is not whole.
    #[test]
    fn a_kernel_that_cannot_be_unpacked_has_no_version() {
        let inside = |begins: &[u8]| {
            let says = b"\0Linux version 6.122+deb13-cloud-arm64 (a@b) #1 SMP\n\0";
            [begins, says, &[7; 70 * 1024]].concat()
        };
        let mut for_x86 = make("6.9.4");
        for_x86[0x20e..0x210].fill(0);
        let mut unpacks_itself = inside(&[0; 0x40]);
        unpacks_itself[0x24..0x28].copy_from_slice(&[0x18, 0x28, 0x6f, 0x01]);
        let mut all = vec![unpacks_itself];
        for called in ["xzkern", "lz4", "lzma", "lzo", "zstd", "another"] {
            all.push(behind_a_head(called, &inside(b"")));
        }
        for begins in [
            &b"\xfd7zXZ\0"[..],
            b"\x02\x21\x4c\x18",
            b"\x5d\0\0\0\x04",
            b"\x89LZO\0",
            b"BZh9",
            &zstd::MAGIC,
            b"something",
        ] {
            all.push(in_front_of(for_x86.clone(), &inside(begins)));
        }
        all.push(inside(b"\xfd7zXZ\0"));
        all.push(inside(&zstd::MAGIC));
        for (at, bytes) in all.into_iter().enumerate() {
            let little = Little::new();
            little.file("/boot/vmlinuz", 0o644, bytes);
            let found = Kernels::read(&little.tree);
            assert_eq!(found.kernels[0].version, None, "{at}");
            assert!(found.configs.is_empty(), "{at}");
        }
    }

    #[test]
    fn a_kernel_says_which_processor_it_is_for() {
        let with = |parts: &[(usize, &[u8])]| {
            let mut head = vec![0; 1024];
            for (at, bytes) in parts {
                head[*at..*at + bytes.len()].copy_from_slice(bytes);
            }
            image_machine(&head)
        };
        let firmware = |machine: [u8; 2]| {
            with(&[
                (0, b"MZ"),
                (0x3c, &[0x40]),
                (0x40, b"PE\0\0"),
                (0x44, &machine),
                // What stands at this place in the kernels for x86 says
                // nothing beside it.
                (0x202, b"HdrS"),
                (0x206, &[0x0f, 0x02]),
            ])
        };
        assert_eq!(firmware([0x64, 0x86]), Some((X86_64, true)));
        assert_eq!(firmware([0x4c, 0x01]), Some((X86, false)));
        assert_eq!(firmware([0x64, 0xaa]), Some((AARCH64, true)));
        assert_eq!(firmware([0xc2, 0x01]), Some((ARM, false)));
        assert_eq!(firmware([0x64, 0x50]), Some((RISCV, true)));
        assert_eq!(firmware([0x32, 0x04]), None);
        assert_eq!(with(&[(56, b"ARM\x64")]), Some((AARCH64, true)));
        assert_eq!(with(&[(56, b"RSC\x05")]), Some((RISCV, true)));
        assert_eq!(
            with(&[(0x24, &[0x18, 0x28, 0x6f, 0x01])]),
            Some((ARM, false))
        );
        let x86 = |version: u8, flags: u8| {
            with(&[
                (0x202, b"HdrS"),
                (0x206, &[version, 0x02]),
                (0x236, &[flags]),
            ])
        };
        assert_eq!(x86(0x0f, 0x7f), Some((X86_64, true)));
        assert_eq!(x86(0x0f, 0), Some((X86, false)));
        assert_eq!(x86(0x0a, 0), None, "it is too old to say it");
        assert_eq!(with(&[(0, UBOOT), (29, &[22])]), Some((AARCH64, true)));
        assert_eq!(with(&[(0, UBOOT), (29, &[2])]), Some((ARM, false)));
        let elf = crate::elf::make::Make::program(RISCV).bytes();
        assert_eq!(image_machine(&elf), Some((RISCV, true)));
        // Packed as a whole, cut off, or not a kernel.
        assert_eq!(with(&[(0, &[0x1f, 0x8b, 8])]), None);
        assert_eq!(image_machine(b"MZ"), None);
        assert_eq!(image_machine(&[]), None);
        assert_eq!(with(&[(0, b"MZ"), (0x3c, &[0xff; 4])]), None);
    }

    #[test]
    fn a_kernel_says_which_version_it_is() {
        let little = Little::new();
        let mut arm = vec![0; 1024 * 1024 + 5000];
        let says = b"Linux version 6.6.31+rpt (x) ";
        // Across the end of what is read at once.
        arm[1024 * 1024 - 10..1024 * 1024 - 10 + says.len()].copy_from_slice(says);
        let mut boot = vec![0; 70 * 1024];
        boot[..4].copy_from_slice(&[0x27, 0x05, 0x19, 0x56]);
        boot[32..44].copy_from_slice(b"Linux-5.15.0");
        let mut one = vec![0; 70 * 1024];
        one[..2].copy_from_slice(b"MZ");
        one[0x3c] = 0x80;
        one[0x80..0x84].copy_from_slice(b"PE\0\0");
        one[0x86] = 1;
        one[0x98..0x9e].copy_from_slice(b".uname");
        one[0xa0] = 6;
        one[0xa8] = 6;
        one[0xad] = 0x10;
        one[0x1000..0x1006].copy_from_slice(b"6.12.1");
        little
            .file("/boot/vmlinuz-linux", 0o644, make("6.10.3-arch1"))
            .link("/boot/vmlinuz.old", "vmlinuz-linux")
            .file("/boot/Image", 0o644, arm)
            .file("/boot/uImage", 0o644, boot)
            .file("/boot/zImage-5.4.0-x", 0o644, vec![1; 70 * 1024])
            .file("/boot/zImage", 0o644, vec![1; 70 * 1024])
            .file("/boot/EFI/Linux/fieldbox.efi", 0o644, one);
        let found = Kernels::read(&little.tree);
        let versions: Vec<_> = found
            .kernels
            .iter()
            .map(|k| (shown(&k.path), k.version.clone().unwrap_or_default()))
            .collect();
        let want = [
            ("/boot/EFI/Linux/fieldbox.efi", "6.12.1"),
            ("/boot/Image", "6.6.31+rpt"),
            ("/boot/uImage", "5.15.0"),
            ("/boot/vmlinuz-linux", "6.10.3-arch1"),
            ("/boot/zImage", ""),
            ("/boot/zImage-5.4.0-x", "5.4.0-x"),
        ]
        .map(|(path, version)| (path.to_string(), version.to_string()));
        assert_eq!(versions, want);
    }

    #[test]
    fn modules_and_settings_go_with_their_kernel() {
        let little = Little::new();
        little
            .file("/boot/vmlinuz-6.8.0-1", 0o644, make("6.8.0-1"))
            .file(
                "/boot/config-6.8.0-1",
                0o644,
                "#\n# Linux/x86 6.8.12 Kernel Configuration\n#\nCONFIG_A=y\nCONFIG_B=m\n\
                 # CONFIG_C is not set\n",
            )
            .file("/boot/config-5.1.0", 0o644, "CONFIG_A=y\n")
            .link("/lib", "usr/lib")
            .file(
                "/usr/lib/modules/6.8.0-1/kernel/a.ko",
                0o644,
                "x\0vermagic=6.8.0-2 SMP \0",
            )
            .file("/usr/lib/modules/6.8.0-1/kernel/b.ko.zst", 0o644, "")
            .dir("/usr/lib/modules/5.1.0/kernel", 0o755);
        // Beside the system no path leads to anything of the system itself.
        let beside = Kernels::beside(&little.tree, "partition 1: ", &[]);
        let mut paths = beside.modules[0].names.values();
        assert!(paths.all(|path| path.starts_with(b"partition 1: ")));
        let found = Kernels::read(&little.tree);
        assert_eq!(found.modules.len(), 1);
        assert_eq!(found.modules[0].names.len(), 2);
        let in_use = found.in_use();
        assert_eq!((found.configs.len(), in_use.len()), (2, 1));
        assert!(in_use[0].is("CONFIG_A", "y") && in_use[0].get("CONFIG_C").is_none());
        assert!(in_use[0].is_off("CONFIG_C") && !in_use[0].is_off("CONFIG_D"));
        assert_eq!((in_use[0].modules(), in_use[0].source), (1, Some((6, 8))));
        assert!(found.without_config().is_empty());
    }

    /// A boot loader finds a kernel by what its menu says, and a system may put
    /// it wherever that points to.
    #[test]
    fn a_kernel_is_known_by_its_head_whatever_it_is_called() {
        let raw = |version: &str| {
            let mut kernel = vec![0; 80 * 1024];
            kernel[56..60].copy_from_slice(b"ARM\x64");
            let says = format!("Linux version {version} (somebody@somewhere) #1 SMP\n\0");
            kernel[70_000..70_000 + says.len()].copy_from_slice(says.as_bytes());
            kernel
        };
        let mut loader = raw("6.6.1");
        loader[..2].copy_from_slice(b"MZ");
        loader[56..64].fill(0);
        loader[0x3c] = 0x80;
        loader[0x80..0x84].copy_from_slice(b"PE\0\0");
        let little = Little::new();
        little
            .file(
                "/boot/0c1d/6.6.30-gentoo/linux",
                0o644,
                raw("6.6.30-gentoo"),
            )
            .file(
                "/boot/kernels/9z8y-linux-6.12.4-Image",
                0o644,
                raw("6.12.4"),
            )
            .file("/boot/own/vmlinuz-a", 0o644, make("6.1.9-own"))
            .file("/boot/vmlinuz-6.8.0-1", 0o644, make("6.8.0-1"))
            // Packed as a whole, by a name that no list has.
            .file("/boot/system.a", 0o644, pack(&raw("6.18.6-own"), false))
            // Neither a boot loader nor a picture is one, nor what is too deep.
            .file("/boot/EFI/BOOT/BOOTAA64.EFI", 0o644, loader)
            .file("/boot/grub/background.png", 0o644, vec![7; 70 * 1024])
            .file("/boot/a/b/c/d/e/linux", 0o644, raw("5.5.5"));
        let told = |found: Kernels| -> Vec<String> {
            assert_eq!(found.unseen, [""; 0]);
            let one = |kernel: &Kernel| {
                let version = kernel.version.clone().unwrap_or_default();
                format!("{} {version}", shown(&kernel.path))
            };
            found.kernels.iter().map(one).collect()
        };
        let all = [
            "/boot/0c1d/6.6.30-gentoo/linux 6.6.30-gentoo",
            "/boot/kernels/9z8y-linux-6.12.4-Image 6.12.4",
            "/boot/own/vmlinuz-a 6.1.9-own",
            "/boot/system.a 6.18.6-own",
            "/boot/vmlinuz-6.8.0-1 6.8.0-1",
        ];
        let found = Kernels::read(&little.tree);
        // What is packed says for which processor it is as well.
        let is_for = |kernel: &Kernel| kernel.machine == Some((AARCH64, true));
        assert_eq!(found.kernels.iter().filter(|one| is_for(one)).count(), 3);
        assert_eq!(told(found), all);
        // Beside the system it may be anywhere on the partition.
        let little = Little::new();
        little.file("/own/vmlinuz-a", 0o644, make("6.1.9-own"));
        let found = Kernels::beside(&little.tree, "partition 1: ", &[]);
        assert_eq!(told(found), ["partition 1: /own/vmlinuz-a 6.1.9-own"]);

        // Too much to look through is said.
        little.dir("/boot", 0o755);
        for number in 0..=BELOW_FILES {
            let file = std::fs::File::create(little.path(&format!("/boot/{number}")));
            file.and_then(|file| file.set_len(SMALLEST)).unwrap();
        }
        let found = Kernels::read(&little.tree);
        assert!(
            found.unseen[0].contains("`/boot` has more in it"),
            "{:?}",
            found.unseen
        );
    }
}
