//! The disks the start needs, held against the partitions of this one.

use std::collections::{BTreeMap, BTreeSet};

use super::{finding, Verdict};
use crate::facts::kernel_line::{is_no, KernelLine};
use crate::facts::loader::command;
use crate::facts::mounts::Mount;
use crate::facts::Facts;
use crate::look::PartitionId;
use crate::report::Finding;
use crate::text::{listed, shown};
use crate::tree::{name, tell, within, Nowhere};

/// File systems without a disk behind them.
const WITHOUT_A_DISK: &[&str] = &[
    "proc",
    "sysfs",
    "tmpfs",
    "devtmpfs",
    "devpts",
    "ramfs",
    "cgroup",
    "cgroup2",
    "debugfs",
    "tracefs",
    "securityfs",
    "configfs",
    "mqueue",
    "hugetlbfs",
    "efivarfs",
    "pstore",
    "bpf",
    "binfmt_misc",
    "overlay",
    "fusectl",
    "functionfs",
    "usbfs",
    "rpc_pipefs",
    "nfsd",
    "autofs",
];
/// File systems of other machines.
const FROM_ELSEWHERE: &[&str] = &[
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "smbfs",
    "9p",
    "virtiofs",
    "ceph",
    "glusterfs",
    "sshfs",
    "fuse.sshfs",
    "davfs",
    "afs",
    "vboxsf",
];

/// How a disk is called by the kernel, by its driver and which one it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Device<'a> {
    /// `sda`, `nvme0n1`, `mmcblk2`.
    disk: &'a str,
    /// The number of a partition; `None` for the bare disk.
    part: Option<u32>,
}

impl Device<'_> {
    /// `sda2`, `nvme0n1p2`: what stands behind `/dev/`. `None` for what is no
    /// disk, and for a part of one that is in no table of partitions, as
    /// `mmcblk0boot0` is.
    fn read(called: &str) -> Option<Device<'_>> {
        let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
        // A letter for each, and the number of the partition right behind it.
        for kind in ["sd", "vd", "hd", "xvd"] {
            let Some(rest) = called.strip_prefix(kind) else {
                continue;
            };
            let letters = rest.bytes().take_while(u8::is_ascii_lowercase).count();
            let (disk, number) = called.split_at(kind.len() + letters);
            let part = match number {
                "" => None,
                _ => Some(number.parse().ok()?),
            };
            return (letters > 0).then_some(Device { disk, part });
        }
        // A number for each, and a `p` before that of the partition.
        let end = if let Some(rest) = called.strip_prefix("mmcblk") {
            6 + digits(rest)
        } else {
            let (controller, rest) = called.strip_prefix("nvme")?.split_once('n')?;
            let is_a_number = !controller.is_empty() && digits(controller) == controller.len();
            is_a_number.then_some(4 + controller.len() + 1 + digits(rest))?
        };
        let (disk, number) = called.split_at(end);
        let part = match number {
            "" => None,
            _ => Some(number.strip_prefix('p')?.parse().ok()?),
        };
        disk.ends_with(|c: char| c.is_ascii_digit())
            .then_some(Device { disk, part })
    }

    /// Whether the kernel calls the first disk so that it finds, on one kind of
    /// machine or another. The numbers behind `mmcblk` stand for places on the
    /// board, and the disk of the system has any of them.
    fn is_the_first(&self) -> bool {
        ["sda", "vda", "hda", "xvda", "nvme0n1"].contains(&self.disk)
    }

    fn is_by_place(&self) -> bool {
        self.disk.starts_with("mmcblk")
    }
}

/// How this disk is called once the system runs, where the start says it: the
/// root is taken from it.
fn own_names(facts: &Facts) -> BTreeSet<String> {
    let entries = facts.kernel_line.possible();
    let told = entries.into_iter().filter_map(|(entry, _)| entry.root);
    let mounts = facts.mounts.mounts.iter();
    let roots = mounts.filter(|mount| mount.at == b"/");
    let roots = roots.map(|mount| shown(&mount.source));
    let names = told.chain(roots).filter_map(|root| {
        let device = Device::read(root.strip_prefix("/dev/")?)?;
        Some(device.disk.to_string())
    });
    names.collect()
}

/// Whether the kernel gives a disk or a part of it this name, or udev by what is
/// in it: `/dev/sda1`, `/dev/disk/by-uuid/…`. No script makes one, whatever else it
/// puts into `/dev`.
fn is_the_kernels(source: &[u8]) -> bool {
    let below = source.strip_prefix(b"/dev/").map(String::from_utf8_lossy);
    below.is_some_and(|name| name.starts_with("disk/by-") || Device::read(&name).is_some())
}

/// Whether a list of partitions that the system makes at its first start is on
/// the disk: `repart.d(5)`. Then one that is not there can still come.
fn makes_partitions(facts: &Facts) -> bool {
    let places = ["/etc", "/usr/local/lib", "/usr/lib"];
    let places = places.map(|place| format!("{place}/repart.d").into_bytes());
    let places = places.each_ref().map(|place| &place[..]);
    command(facts.tree, b"systemd-repart").is_some()
        && !facts.tree.first_of_each_name(&places, b".conf").is_empty()
}

/// Whether what mounts here makes no difference between small letters and
/// capitals in a UUID: BusyBox's `mount` does not, systemd and util-linux do.
fn takes_any_letters(facts: &Facts) -> bool {
    let mount = command(facts.tree, b"mount");
    let is_busybox = mount.is_some_and(|real| name(&real).starts_with(b"busybox"));
    is_busybox && !facts.startup.first.is_called(b"systemd")
}

enum Source {
    /// It is on this disk: a partition with its number, or a file.
    Here(Option<u32>),
    /// Why it is not.
    Not(String),
    /// Which kind of source nobody can say anything about here.
    Unknown,
    /// The partitions of this disk are not known.
    NoPartitions,
}

/// A table of disks that are opened at boot, and who goes by it.
struct Table {
    file: &'static str,
    /// The middle of the name of systemd's program that reads it.
    setup: &'static str,
    /// The words on the kernel's line that can keep that from it.
    words: &'static [&'static str],
    /// Who reads it where something else is the first program.
    scripts: &'static [&'static str],
    /// How many fields make a line; the first one is its name.
    least: usize,
    /// Which fields are disks; of two the second holds hashes.
    disks: &'static [usize],
    /// Which one is a key.
    key: Option<usize>,
    options: usize,
    /// How an option begins that names one thing more on a disk.
    more: &'static str,
    /// The script of initramfs-tools that takes lines of it into the initial
    /// memory disk.
    hook: &'static str,
}

/// `crypttab(5)`, `veritytab(5)`, `integritytab(5)`.
const TABLES: &[Table] = &[
    Table {
        file: "/etc/crypttab",
        setup: "cryptsetup",
        words: &["luks", "luks.crypttab"],
        scripts: &["/etc/init.d/cryptdisks"],
        least: 2,
        disks: &[1],
        key: Some(2),
        options: 3,
        more: "header=",
        hook: "/usr/share/initramfs-tools/hooks/cryptroot",
    },
    Table {
        file: "/etc/veritytab",
        setup: "veritysetup",
        words: &["systemd.verity", "veritytab"],
        scripts: &[],
        least: 4,
        disks: &[1, 2],
        key: None,
        options: 4,
        more: "fec-device=",
        hook: "",
    },
    Table {
        file: "/etc/integritytab",
        setup: "integritysetup",
        words: &[],
        scripts: &[],
        least: 2,
        disks: &[1],
        key: Some(2),
        options: 3,
        more: "data-device=",
        hook: "",
    },
];

/// Something the start takes from a disk besides what it mounts: what a finding
/// calls it, how the disks are written, and why they are asked for.
struct Taken {
    what: String,
    from: Vec<Vec<u8>>,
    says: String,
    /// Which of them holds hashes: its number is not read here.
    hashes: Option<usize>,
    /// The key for it, where that is a file of the system.
    key: Option<Vec<u8>>,
    opens: Option<Opens>,
}

impl Taken {
    /// The numbers systemd knows a line of the table of encrypted disks by.
    fn numbers(&self) -> impl Iterator<Item = String> + '_ {
        let disk = self.from.first().map_or(&b""[..], Vec::as_slice);
        let name = self.opens.as_ref().map_or(&b""[..], |one| &one.name);
        let of_the_disk = [&b"UUID="[..], b"/dev/disk/by-uuid/"];
        let of_the_disk = of_the_disk
            .into_iter()
            .filter_map(|key| disk.strip_prefix(key));
        let all = of_the_disk.chain(name.strip_prefix(b"luks-"));
        all.map(|number| shown(number).to_ascii_lowercase())
    }
}

/// What a line of a table makes of it.
struct Opens {
    /// It is `/dev/mapper/` with this then.
    name: Vec<u8>,
    /// It is marked for the initial memory disk.
    early: bool,
    /// What is in it may have a name of its own.
    holds_more: bool,
}

/// What was asked for, and what came out.
#[derive(Default)]
struct Asked {
    /// Something has to be on a disk at all.
    any: bool,
    findings: Vec<Finding>,
    /// The sources nobody can say anything about here.
    unknown: Vec<String>,
    /// A partition was asked for, and nobody knows which there are.
    no_partitions: bool,
    /// Why more may be missing than was found.
    unseen: Vec<String>,
    /// Something on this disk has more in it, whose names nobody read.
    holds_more: bool,
    /// Partitions are made at the first start.
    makes_more: bool,
}

impl Asked {
    /// Why this is not on the disk, when that is known. `unsure`: that it was not
    /// found says nothing, for something can still bring it before it is needed,
    /// or nobody reads names of this kind.
    fn missing(&mut self, facts: &Facts, wanted: &[u8], unsure: bool) -> Option<String> {
        self.any = true;
        let in_another = self.holds_more && goes_by_its_content(wanted);
        let comes_later = self.makes_more && goes_by_a_name(wanted);
        match source(facts, wanted) {
            Source::Here(_) => {}
            Source::Not(why) if !unsure && !in_another && !comes_later => return Some(why),
            // What a script puts together while it runs is no name yet.
            Source::Not(_) | Source::Unknown => {
                let is_a_name = !wanted.is_empty() && !wanted.contains(&b'$');
                self.unknown.extend(is_a_name.then(|| shown(wanted)));
            }
            Source::NoPartitions => self.no_partitions = true,
        }
        None
    }

    /// What the entries of the boot loader lack that may be started when nobody
    /// chooses another one. What all of them lack is missing. Where only some
    /// do, nobody knows whether the system starts with one of these.
    fn of_the_loader(&mut self, facts: &Facts) {
        let entries = facts.kernel_line.possible();
        let readers = Readers::of(facts);
        let mut asked: BTreeMap<Vec<u8>, Option<String>> = BTreeMap::new();
        let mut lost = Vec::new();
        let mut surely: BTreeMap<For, BTreeSet<usize>> = BTreeMap::new();
        for (index, (entry, known)) in entries.iter().enumerate() {
            for (kind, taken) in readers.told(facts, entry) {
                let from = &taken.from[0];
                if !asked.contains_key(from) {
                    let there = as_it_is_there(facts, from, "PARTUUID=");
                    let why = self.missing(facts, &there, false);
                    asked.insert(from.clone(), why);
                }
                let Some(why) = asked[from].clone() else {
                    continue;
                };
                if *known {
                    surely.entry(kind).or_default().insert(index);
                }
                lost.push((kind, &entry.by, taken, why));
            }
        }
        let mut seen = BTreeSet::new();
        for (kind, by, Taken { what, says, .. }, why) in lost {
            let all = surely.get(&kind).map(BTreeSet::len) == Some(entries.len());
            if !seen.insert((what.clone(), (!all).then_some(by))) {
                continue;
            }
            if all {
                let why = format!("{why}, and {says}.");
                self.findings.push(finding(what, why));
                continue;
            }
            let says = format!(
                "`{what}` of `{by}` is not on this disk, and whether the system starts with that \
                 entry is not known"
            );
            tell(&mut self.unseen, says);
        }
        for ((from, by), is_sure) in facts.kernel_line.searches() {
            let there = as_it_is_there(facts, from.as_bytes(), "UUID=");
            let Some(why) = self.missing(facts, &there, false) else {
                continue;
            };
            if is_sure {
                let why =
                    format!("{why}, and the boot loader looks for it before it starts a kernel.");
                self.findings.push(finding(format!("{from} of {by}"), why));
                continue;
            }
            let says = format!(
                "`{from}`, which `{by}` looks for before it starts a kernel, is not on this disk, \
                 and whether the system starts that way is not known"
            );
            tell(&mut self.unseen, says);
        }
    }

    /// One line of a table is one finding, however much of it is missing.
    fn of_a_table(&mut self, facts: &Facts, taken: Taken) {
        let mut lost = Vec::new();
        for (index, disk) in taken.from.iter().enumerate() {
            let is_a_number = taken.hashes == Some(index) && goes_by_its_content(disk);
            lost.extend(self.missing(facts, disk, is_a_number));
        }
        let key = taken.key.map(|key| source(facts, &key));
        let mut why = match lost.is_empty() {
            true => String::new(),
            false => format!("{}, and {}.", lost.join("; "), taken.says),
        };
        if let Some(Source::Not(gone)) = key {
            let says = if lost.is_empty() { "" } else { " " };
            why.push_str(says);
            why.push_str(&gone);
            why.push_str(", and that is the key it is opened with at boot.");
        }
        if !why.is_empty() {
            self.findings.push(finding(taken.what, why));
        }
    }
}

/// Whether a disk is named by something that it was given, and not by where it
/// is.
fn goes_by_a_name(wanted: &[u8]) -> bool {
    let kinds = [
        &b"PARTUUID="[..],
        b"PARTLABEL=",
        b"/dev/disk/by-partuuid/",
        b"/dev/disk/by-partlabel/",
    ];
    goes_by_its_content(wanted) || kinds.iter().any(|kind| wanted.starts_with(kind))
}

/// Whether a disk is named by what is on it, not by the table of partitions.
fn goes_by_its_content(wanted: &[u8]) -> bool {
    let kinds = [
        &b"UUID="[..],
        b"LABEL=",
        b"/dev/disk/by-uuid/",
        b"/dev/disk/by-label/",
    ];
    kinds.iter().any(|kind| wanted.starts_with(kind))
}

/// What an entry of the boot loader names a disk for.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum For {
    Root,
    /// The memory of a system that sleeps.
    Sleep,
    Swap,
    Opened,
}

/// The same with the number as it is on the disk, for those who make no
/// difference between small letters and capitals: the kernel for `PARTUUID=`, and
/// GRUB for `UUID=`. For everybody else it is a text.
fn as_it_is_there(facts: &Facts, wanted: &[u8], key: &str) -> Vec<u8> {
    let its = facts.look.partition_ids.iter().filter_map(|id| {
        let own = if key == "UUID=" {
            &id.uuid
        } else {
            &id.partuuid
        };
        Some(format!("{key}{}", own.as_ref()?).into_bytes())
    });
    let mut its = its.filter(|own| own.eq_ignore_ascii_case(wanted));
    its.next().unwrap_or_else(|| wanted.to_vec())
}

/// `root=fstab`, `resume=none`: no place on a disk.
fn is_a_disk(from: &str) -> bool {
    from.starts_with('/') || from.contains("UUID=") || from.contains("LABEL=")
}

/// Who goes by the words on the kernel's line, besides the kernel.
struct Readers {
    /// The system's own systemd makes units out of its fstab, and out of words
    /// that are like lines of it.
    mounts: bool,
    /// It opens encrypted disks.
    opens: bool,
    /// The initial memory disk knows the words that begin with `rd.`: that of
    /// dracut and one that systemd starts. The one of initramfs-tools does not.
    early: bool,
    /// How long the start waits for the place to wake up from.
    waits: &'static str,
}

impl Readers {
    fn of(facts: &Facts) -> Readers {
        let systemd = facts.startup.first.is_called(b"systemd");
        let [dracut, debians] =
            ["dracut", "mkinitramfs"].map(|program| makes_a_memory_disk(facts, program));
        let early = dracut || systemd && !debians;
        Readers {
            mounts: systemd,
            opens: systemd && has_generator(facts, "cryptsetup"),
            early,
            waits: match facts.kernel_line.memory_disks().is_empty() {
                false if early => {
                    ": the start waits for it, and without end where systemd is in the initial \
                     memory disk (254 and later)"
                }
                false if debians => ": the start waits for it for a while, and then goes on",
                _ => "",
            },
        }
    }

    /// What an entry has the start take from a disk, besides what is mounted.
    fn told(&self, facts: &Facts, entry: &KernelLine) -> Vec<(For, Taken)> {
        let by = &entry.by;
        let one = |kind, what: String, from: &str, says: String| {
            let from = vec![from.as_bytes().to_vec()];
            let (hashes, key, opens) = (None, None, None);
            #[rustfmt::skip]
            let taken = Taken { what, from, says, hashes, key, opens };
            (kind, taken)
        };
        let mut found = Vec::new();
        if let Some(root) = entry.root.as_deref().filter(|root| is_a_disk(root)) {
            let says = format!("`{by}` tells the kernel to take its root from there");
            found.push(one(For::Root, format!("root={root}"), root, says));
        }
        // What stands behind that is for the first program.
        let words = entry.words.iter().map(String::as_str);
        let words: Vec<&str> = words.take_while(|word| *word != "--").collect();
        let resume = words.iter().rev();
        let mut resume = resume.filter_map(|word| word.strip_prefix("resume="));
        let resume = resume.next().filter(|from| is_a_disk(from));
        if let Some(from) = resume.filter(|_| !words.contains(&"noresume")) {
            let says = format!("`{by}` has the system wake up from there{}", self.waits);
            found.push(one(For::Sleep, format!("resume={from}"), from, says));
        }
        let extra = words.iter().filter_map(|word| {
            let (key, value) = word.split_once('=')?;
            let its = key.replace('_', "-") == "systemd.swap-extra";
            its.then_some(value)
        });
        for value in extra.filter(|_| self.mounts) {
            let (from, options) = value.split_once(':').unwrap_or((value, ""));
            let mut options = options.split(',');
            if is_a_disk(from) && !options.any(|one| ["nofail", "noauto"].contains(&one)) {
                let says = format!("`{by}` has it used as swap space");
                found.push(one(For::Swap, from.to_string(), from, says));
            }
        }
        let mut numbers = BTreeSet::new();
        for word in Encrypted::all(&words) {
            let is_read = if word.early { self.early } else { self.opens };
            if !is_read || !numbers.insert(word.number.to_ascii_lowercase()) {
                continue;
            }
            // For dracut the beginning of a number is enough.
            let number = word.number.to_ascii_lowercase();
            let mut ids = facts.look.partition_ids.iter();
            let is_here = ids.any(|id| {
                let own = id.uuid.as_deref().unwrap_or_default();
                own.to_ascii_lowercase().contains(&number)
            });
            let from = match word.data {
                Some(data) => data.to_string(),
                None if is_here => continue,
                None => format!("UUID={}", word.number),
            };
            let says = format!("`{by}` has it opened at boot");
            found.push(one(For::Opened, word.text.to_string(), &from, says));
        }
        found
    }
}

/// An encrypted disk that the kernel's line has opened, by its number:
/// `systemd-cryptsetup-generator(8)`, `dracut.cmdline(7)`.
struct Encrypted<'w> {
    text: &'w str,
    number: &'w str,
    /// Only the initial memory disk goes by it.
    early: bool,
    /// The disk itself, where what it is unlocked with lies on another one.
    data: Option<&'w str>,
}

impl Encrypted<'_> {
    /// Those that are switched on and waited for.
    fn all<'w>(words: &[&'w str]) -> Vec<Encrypted<'w>> {
        let words = words.iter().filter_map(|word| {
            let (key, value) = word.split_once('=')?;
            let (early, key) = match key.strip_prefix("rd.") {
                Some(key) => (true, key),
                None => (false, key),
            };
            Some((*word, early, key.strip_prefix("luks")?, value))
        });
        let words: Vec<(&str, bool, &str, &str)> = words.collect();
        // The last value counts, and what the initial memory disk alone is told
        // counts for nobody else.
        let mut values: BTreeMap<(bool, &str, &str), &str> = BTreeMap::new();
        for (_, early, key, value) in &words {
            let (number, value) = numbered(value).unwrap_or(("", *value));
            values.insert((true, *key, number), value);
            if !early {
                values.insert((false, *key, number), value);
            }
        }
        let all = words.iter().filter_map(|(text, early, key, value)| {
            let number = match *key {
                ".uuid" => value.strip_prefix("luks-").unwrap_or(value),
                ".name" => numbered(value)?.0,
                _ => return None,
            };
            let last = |key, number| values.get(&(*early, key, number)).copied();
            let options = last(".options", number).or_else(|| last(".options", ""));
            let mut options = options.unwrap_or_default().split(',');
            let is_off = last("", "").is_some_and(is_no);
            let can_be_absent = options.any(|one| ["nofail", "noauto"].contains(&one));
            let is_waited_for = !number.is_empty() && !is_off && !can_be_absent;
            is_waited_for.then(|| Encrypted {
                text,
                number,
                early: *early,
                data: last(".data", number),
            })
        });
        all.collect()
    }
}

/// `NUMBER=value`: about one disk alone.
fn numbered(value: &str) -> Option<(&str, &str)> {
    let (number, rest) = value.split_once('=')?;
    let is_a_number = |b: u8| b.is_ascii_hexdigit() || b == b'-';
    (!number.is_empty() && number.bytes().all(is_a_number)).then_some((number, rest))
}

/// Whether systemd's program for a table is on the disk: some systems have it
/// in a package of its own, and without it nobody reads the table. Where none
/// of these programs is found, nothing is known about them.
fn has_generator(facts: &Facts, setup: &str) -> bool {
    let places = ["/etc", "/usr/local/lib", "/usr/lib", "/lib"]
        .map(|place| format!("{place}/systemd/system-generators").into_bytes());
    let places = places.each_ref().map(|place| &place[..]);
    let own = facts.tree.first_of_each_name(&places, b"-generator");
    let own: Vec<&Vec<u8>> = own
        .iter()
        .filter(|path| name(path).starts_with(b"systemd-"))
        .collect();
    let wanted = format!("systemd-{setup}-generator").into_bytes();
    let starts = |path: &&&Vec<u8>| {
        let stat = facts.tree.stat(path);
        name(path) == wanted && stat.is_some_and(|(_, meta)| meta.starts())
    };
    own.is_empty() || own.iter().any(|path| starts(&path))
}

/// When a line of a table is opened.
#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    AtBoot,
    /// The same, and the start goes on when it is not there.
    IfThere,
    ByHand,
}

/// The keys of encrypted disks that are files of the system: those the tables
/// name that somebody goes by, and those of OpenRC's own script, which reads
/// another file and no table.
pub(crate) fn keys(facts: &Facts, unseen: &mut Vec<String>) -> BTreeSet<Vec<u8>> {
    let lines = opened(facts, unseen, &mut Vec::new()).into_iter();
    let mut found: BTreeSet<Vec<u8>> = lines.filter_map(|(taken, _)| taken.key).collect();
    if facts.startup.first.is_called(b"systemd")
        || facts.tree.stat(b"/etc/init.d/dmcrypt").is_none()
    {
        return found;
    }
    let text = facts.tree.says(b"/etc/conf.d/dmcrypt", 1024 * 1024, unseen);
    let text = String::from_utf8_lossy(&text.unwrap_or_default()).into_owned();
    // `key='/a:gpg'`: how it is packed stands behind it. With `remdev` it is on
    // another disk. A new part begins with `target` or `swap`.
    let (mut key, mut elsewhere) = (None, false);
    for line in text.lines().chain(["target="]) {
        let Some((name, value)) = line.trim().split_once('=') else {
            continue;
        };
        let value = value.trim_matches(['"', '\'']);
        match name {
            "target" | "swap" => {
                found.extend(key.take().filter(|_| !elsewhere));
                elsewhere = false;
            }
            "key" => {
                let path = value.split(':').next().unwrap_or_default();
                key = path.starts_with('/').then(|| path.as_bytes().to_vec());
            }
            "remdev" => elsewhere = true,
            _ => {}
        }
    }
    found
}

/// Who goes by a table.
enum Reader {
    /// By all of its lines.
    Start,
    /// By those about these numbers: once the kernel's line has a list of
    /// encrypted disks, systemd opens no others.
    Listed(BTreeSet<String>),
    /// By those that the root, `/usr` and the place it wakes up from need, and
    /// by those that say so: Debian's hook, when the disk is made.
    MemoryDisk,
}

impl Table {
    fn reader(&self, facts: &Facts) -> Option<Reader> {
        let there = |path: &str| facts.tree.stat(path.as_bytes()).is_some();
        let mut scripts = self.scripts.iter();
        let read = match facts.startup.first.is_called(b"systemd") {
            true => {
                let mut words = self.words.iter();
                has_generator(facts, self.setup)
                    && !words.any(|word| facts.kernel_line.says_no(word))
            }
            false => scripts.any(|path| there(path)),
        };
        if read {
            let words = facts.kernel_line.words().into_iter();
            let words = words.filter(|word| word.sure && !word.handed_on);
            let words: Vec<String> = words.map(|word| word.text).collect();
            let words = words.iter().map(String::as_str);
            let numbers = words.filter_map(|word| {
                let value = word.strip_prefix("luks.uuid=");
                let value = value.map(|value| value.strip_prefix("luks-").unwrap_or(value));
                value.or_else(|| Some(numbered(word.strip_prefix("luks.name=")?)?.0))
            });
            let numbers: BTreeSet<String> = numbers.map(str::to_ascii_lowercase).collect();
            let is_a_list = !numbers.is_empty() && self.setup == "cryptsetup";
            return Some(
                match is_a_list && facts.startup.first.is_called(b"systemd") {
                    true => Reader::Listed(numbers),
                    false => Reader::Start,
                },
            );
        }
        let hook = there(self.hook) && makes_a_memory_disk(facts, "mkinitramfs");
        hook.then_some(Reader::MemoryDisk)
    }

    /// What a line needs, and when.
    fn line(&self, line: &[u8]) -> Option<(Taken, When)> {
        let fields: Vec<&[u8]> = line
            .split(u8::is_ascii_whitespace)
            .filter(|field| !field.is_empty())
            .collect();
        let options = fields.get(self.options).copied().unwrap_or_default();
        let options: Vec<&[u8]> = options.split(|b| *b == b',').collect();
        let has = |wanted: &str| options.contains(&wanted.as_bytes());
        let is_a_line = fields.len() >= self.least && !fields[0].starts_with(b"#");
        if !is_a_line {
            return None;
        }
        let when = match (has("noauto"), has("nofail")) {
            (true, _) => When::ByHand,
            (_, true) => When::IfThere,
            _ => When::AtBoot,
        };
        // One on another disk is written `/key:UUID=…`.
        let is_a_file = |path: &&[u8]| {
            let is_a_device = within(path, b"/dev") || within(path, b"/run");
            path.starts_with(b"/") && !path.contains(&b':') && !is_a_device
        };
        let disks = self.disks.iter().map(|field| fields[*field]);
        let more = options.iter();
        let more = more.filter_map(|option| option.strip_prefix(self.more.as_bytes()));
        let more = more.filter(|disk| !disk.contains(&b':'));
        let key = self.key.and_then(|key| fields.get(key).copied());
        let random = key.is_some_and(|key| key.starts_with(b"/dev/"));
        let taken = Taken {
            what: format!("{} of {}", shown(fields[0]), self.file),
            from: disks.chain(more).map(<[u8]>::to_vec).collect(),
            hashes: (self.disks.len() > 1).then_some(1),
            says: "it is opened at boot".to_string(),
            key: key.filter(is_a_file).map(<[u8]>::to_vec),
            opens: Some(Opens {
                name: fields[0].to_vec(),
                early: has("initramfs"),
                // With a new key at every start what was in it is lost.
                holds_more: !random && !has("swap") && !has("tmp"),
            }),
        };
        Some((taken, when))
    }
}

fn makes_a_memory_disk(facts: &Facts, program: &str) -> bool {
    let mut places = ["/usr/bin", "/usr/sbin", "/bin", "/sbin"].iter();
    places.any(|place| {
        let path = format!("{place}/{program}");
        facts.tree.stat(path.as_bytes()).is_some()
    })
}

/// What the start needs before it has a root: the names under which opened
/// disks are its root, its `/usr` or the place it wakes up from.
fn needed_first(facts: &Facts) -> BTreeSet<Vec<u8>> {
    let mounts = facts.mounts.mounts.iter();
    let mounts = mounts.filter(|mount| [&b"/"[..], b"/usr"].contains(&&mount.at[..]));
    let mounts = mounts.map(|mount| mount.source.clone());
    let entries = facts.kernel_line.possible();
    let told = entries.into_iter().flat_map(|(entry, _)| {
        let resume = entry
            .words
            .iter()
            .filter_map(|word| word.strip_prefix("resume="));
        let resume: Vec<Vec<u8>> = resume.map(|from| from.as_bytes().to_vec()).collect();
        entry.root.map(String::into_bytes).into_iter().chain(resume)
    });
    let all = mounts.chain(told);
    all.filter_map(|from| from.strip_prefix(b"/dev/mapper/").map(<[u8]>::to_vec))
        .collect()
}

/// The lines of the tables that somebody goes by, each with when. Those that
/// nobody reads go to `unread`: whoever wrote one believes otherwise.
fn opened(facts: &Facts, unseen: &mut Vec<String>, unread: &mut Vec<String>) -> Vec<(Taken, When)> {
    let mut found = Vec::new();
    for table in TABLES {
        let path = table.file.as_bytes();
        let text = facts.tree.says(path, 1024 * 1024, unseen);
        let text = text.unwrap_or_default();
        let lines = text.split(|b| *b == b'\n');
        let mut lines = lines.filter_map(|line| table.line(line)).peekable();
        if lines.peek().is_none() {
            continue;
        }
        let reader = table.reader(facts);
        let first = needed_first(facts);
        for (taken, when) in lines {
            let opens = taken.opens.as_ref();
            let is_read = match &reader {
                Some(Reader::Start) => true,
                Some(Reader::Listed(numbers)) => taken.numbers().any(|its| numbers.contains(&its)),
                Some(Reader::MemoryDisk) => {
                    opens.is_some_and(|one| one.early || first.contains(&one.name))
                }
                None => false,
            };
            if is_read {
                found.push((taken, when));
            } else if when != When::ByHand {
                unread.push(taken.what);
            }
        }
    }
    found
}

/// Whether something on this disk has more in it than its partitions tell: what
/// is in an encrypted one, a volume group or an array has names of its own.
fn holds_more(facts: &Facts, opened: &[(Taken, When)]) -> bool {
    let number = |wanted: &[u8]| match source(facts, wanted) {
        Source::Here(number) => number,
        _ => None,
    };
    let is_closed = |number: u32| {
        let mut partitions = facts.look.partitions.iter();
        partitions.any(|one| one.number == number && one.filesystem.is_none())
    };
    let opened = opened.iter().map(|(taken, _)| taken);
    let opened = opened.filter(|taken| taken.opens.as_ref().is_some_and(|one| one.holds_more));
    let mut closed: BTreeSet<u32> = opened
        .filter_map(|taken| number(&taken.from[0]))
        .filter(|number| is_closed(*number))
        .collect();
    if !closed.is_empty() {
        // One that is taken as it is has nothing else in it.
        for mount in &facts.mounts.mounts {
            closed.retain(|closed| number(&mount.source) != Some(*closed));
        }
        for (entry, _) in facts.kernel_line.possible() {
            let root = entry.root.unwrap_or_default();
            closed.retain(|closed| number(root.as_bytes()) != Some(*closed));
        }
    }
    // LVM keeps a copy of what it made, and mdadm a line for each array.
    let arrays = |path: &str| {
        let says = facts
            .tree
            .says(path.as_bytes(), 1024 * 1024, &mut Vec::new());
        let says = says.unwrap_or_default();
        let mut lines = says.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
        lines.any(|line| line.to_ascii_uppercase().starts_with(b"ARRAY"))
    };
    !closed.is_empty()
        || !facts.tree.list(b"/etc/lvm/backup").is_empty()
        || ["/etc/mdadm/mdadm.conf", "/etc/mdadm.conf"]
            .into_iter()
            .any(arrays)
}

/// Without a finding, and why that is no defect:
/// * what may be missing (`nofail`, `noauto`): the boot does not wait for it;
/// * what a script mounts only where something is so: it asks first, and nobody
///   waits for it;
/// * what has no disk behind it, and what comes from another machine: it cannot
///   be on this one;
/// * swap that is a file or a partition here;
/// * a line of OpenWrt's own list: its program goes through the disks there are,
///   and what is not among them it does not mount and does not wait for;
/// * the root of an entry that is started only when somebody chooses it;
/// * a line of a table that nobody reads on this system: the note names it.
///
/// Where nobody knows which entry is started, that some of them name a root
/// that is not here is no pass.
///
/// Not told, and named in the note: what a service can make first, partitions
/// that the first start makes, and what may be in an encrypted partition, a
/// volume group or an array on this disk.
pub(crate) fn fstab(facts: &Facts) -> Verdict {
    let mut asked = Asked::default();
    let mut unread = Vec::new();
    let opened = opened(facts, &mut asked.unseen, &mut unread);
    asked.holds_more = holds_more(facts, &opened);
    asked.makes_more = makes_partitions(facts);
    let opened = opened.into_iter().filter(|(_, when)| *when == When::AtBoot);
    let opened: Vec<Taken> = opened.map(|(taken, _)| taken).collect();
    asked.of_the_loader(facts);
    match &facts.mounts.fstab {
        None if facts.mounts.mounts.is_empty()
            && opened.is_empty()
            && unread.is_empty()
            && !asked.any =>
        {
            return Verdict::not_applicable("The system has no `/etc/fstab`.");
        }
        Some(Err(why)) => return Verdict::not_answered(why),
        _ => {}
    }
    let systemd = facts.startup.first.is_called(b"systemd");
    let mut elsewhere = Vec::new();
    let mut seen = BTreeSet::new();
    for mount in &facts.mounts.mounts {
        let is_openwrts = mount.by == b"/etc/config/fstab";
        let may_not_come = mount.can_be_absent() || mount.only.is_some();
        if may_not_come || !seen.insert((&mount.source, &mount.at)) || is_openwrts {
            continue;
        }
        asked.any = true;
        // Swap space has no place of its own.
        let what = shown(if mount.is_swap() {
            &mount.source
        } else {
            &mount.at
        });
        let kind = String::from_utf8_lossy(&mount.kind);
        let mut wrong = Vec::new();
        if FROM_ELSEWHERE.contains(&&*kind) {
            elsewhere.push(what.clone());
        } else if !WITHOUT_A_DISK.contains(&&*kind) {
            let made_first = mount.may_be_made_first()
                || !is_the_kernels(&mount.source) && facts.is_made_at_start(&mount.source);
            wrong.extend(asked.missing(facts, &mount.source, made_first));
        }
        if let Some(why) = no_place(facts, mount, systemd) {
            wrong.push(why);
        }
        if !wrong.is_empty() {
            let why = format!("{}.", wrong.join("; "));
            asked.findings.push(finding(what, why));
        }
    }
    for taken in opened {
        asked.of_a_table(facts, taken);
    }
    let Asked {
        any,
        findings,
        unknown,
        no_partitions,
        unseen,
        ..
    } = asked;
    let mut verdict = Verdict::of(findings);
    if !unread.is_empty() {
        verdict = verdict.noting(format!(
            "Nothing that is known here opens at boot: {}.",
            listed(&unread, 3)
        ));
    }
    if !any {
        return verdict.noting("Nothing has to be mounted at boot.");
    }
    verdict = verdict.without(&unseen);
    if no_partitions {
        verdict = verdict.in_part("which partitions the disk has is not known here");
    }
    if !unknown.is_empty() {
        verdict = verdict.noting(format!(
            "Cannot be told from the disk, and left out: {}.",
            listed(&unknown, 3)
        ));
    }
    if !elsewhere.is_empty() {
        verdict = verdict.noting(format!(
            "Comes from other machines, and left out: {}.",
            listed(&elsewhere, 3)
        ));
    }
    verdict
}

fn source(facts: &Facts, wanted: &[u8]) -> Source {
    // `UUID=$(blkid -s UUID $x)`: a script puts it together while it runs.
    if wanted.iter().any(|byte| b"$`".contains(byte)) {
        return Source::Unknown;
    }
    let written = shown(wanted);
    let source = written.as_str();
    let ids = facts.look.partition_ids;
    let none = ids.is_empty() && facts.look.partitions.is_empty();
    let find = |what: &str, value: &str, of: fn(&PartitionId) -> &Option<String>| {
        if none {
            return Source::NoPartitions;
        }
        let own = ids.iter().find(|id| of(id).as_deref() == Some(value));
        if let Some(id) = own {
            return Source::Here(Some(id.number));
        }
        let like_it = |id: &&PartitionId| {
            let own = of(id).as_deref();
            own.is_some_and(|own| own.eq_ignore_ascii_case(value))
        };
        let like_it = ids.iter().find(like_it);
        if let Some(id) = like_it.filter(|_| what == "UUID" && takes_any_letters(facts)) {
            return Source::Here(Some(id.number));
        }
        let but = like_it.and_then(|id| of(id).as_deref()).map(|own| {
            let own = shown(own.as_bytes());
            format!(": one has `{own}`, and small letters and capitals are not the same here")
        });
        Source::Not(format!(
            "No partition of this disk has the {what} `{value}`{}",
            but.unwrap_or_default()
        ))
    };
    let by = |prefix: &str| source.strip_prefix(prefix);
    if let Some(value) = by("UUID=").or(by("/dev/disk/by-uuid/")) {
        return find("UUID", value, |id| &id.uuid);
    }
    if let Some(value) = by("PARTUUID=").or(by("/dev/disk/by-partuuid/")) {
        return find("PARTUUID", value, |id| &id.partuuid);
    }
    if let Some(value) = by("PARTLABEL=").or(by("/dev/disk/by-partlabel/")) {
        return find("PARTLABEL", value, |id| &id.partlabel);
    }
    if let Some(value) = by("LABEL=").or(by("/dev/disk/by-label/")) {
        return find("label", value, |id| &id.label);
    }
    if let Some(device) = by("/dev/") {
        if device == "root" {
            return Source::Here(None);
        }
        // A volume, an array, an encrypted partition.
        let Some(its) = Device::read(device) else {
            return Source::Unknown;
        };
        let own = own_names(facts);
        let is_own = own.contains(its.disk);
        if !own.is_empty() && !is_own {
            return Source::Not(format!("`{source}` is on another disk"));
        }
        if !is_own && !its.is_the_first() {
            // The disk of the system has any number, and nothing says which.
            if its.is_by_place() {
                return Source::Unknown;
            }
            return Source::Not(format!(
                "`{source}` is on this disk only when the kernel finds another disk before it"
            ));
        }
        // The bare disk: right when there is no partition table.
        let Some(number) = its.part else {
            return Source::Unknown;
        };
        if none {
            return Source::NoPartitions;
        }
        let there = facts.look.partitions.iter().any(|p| p.number == number)
            || ids.iter().any(|id| id.number == number);
        return if there {
            Source::Here(Some(number))
        } else {
            Source::Not(format!("This disk has no partition {number} (`{source}`)"))
        };
    }
    if source.starts_with('/') {
        // A file with a file system or swap space in it, or a directory shown
        // in another place too.
        // Of what is mounted above it and was not looked at only the empty
        // directory is there.
        let below = facts.mounts.mounts.iter().any(|other| {
            other.at.len() > 1 && within(wanted, &other.at) && facts.tree.list(&other.at).is_empty()
        });
        return match facts.tree.resolve(wanted) {
            Ok(_) => Source::Here(None),
            Err(_) if below => Source::Unknown,
            Err(Nowhere::Missing(at)) => Source::Not(format!("There is no `{}`", shown(&at))),
            Err(Nowhere::Loop) => Source::Not(format!("`{source}` is a link that leads to itself")),
            Err(Nowhere::Fault(_)) => Source::Not(format!("`{source}` cannot be read")),
        };
    }
    Source::Unknown
}

/// Whether the directory it is to be mounted on is missing. systemd makes it,
/// and so does `mount` when the line says so, but not BusyBox's. A script often
/// makes it one line before.
fn no_place(facts: &Facts, mount: &Mount, systemd: bool) -> Option<String> {
    let says_so = mount.options.iter().any(|option| {
        let option = option.to_ascii_lowercase();
        option.split(|b| *b == b'=').next() == Some(b"x-mount.mkdir")
    });
    let by = command(facts.tree, b"mount");
    let is_busybox = by.is_some_and(|real| name(&real).starts_with(b"busybox"));
    let made = [&b"/proc"[..], b"/sys", b"/dev", b"/run"]
        .iter()
        .any(|place| mount.at != *place && within(&mount.at, place));
    let below_another =
        facts.mounts.mounts.iter().any(|other| {
            other.at.len() > 1 && other.at != mount.at && within(&mount.at, &other.at)
        });
    let is_made = systemd || made || says_so && !is_busybox;
    if is_made || below_another || mount.is_swap() || !mount.at.starts_with(b"/") {
        return None;
    }
    let there = facts
        .tree
        .place(&mount.at)
        .is_ok_and(|place| facts.tree.entry(&place).is_ok());
    let there = there || facts.is_made_at_start(&mount.at);
    (!there).then(|| {
        format!(
            "There is no directory `{}` to mount it on",
            shown(&mount.at)
        )
    })
}
