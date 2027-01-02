//! Finding the system on a disk: which partition its root is on, and where the
//! system itself puts the others when it starts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sysemble_audit::report::{self, Partition};
use sysemble_audit::{
    kernel_lines, mounts_at_boot_with, Beside, KernelLine, PartitionId, StartSoFar,
};

use super::device::Device;
use super::fstab::{self, Line, Puts};
use super::menu::{self, Menu, Starts};
use super::mount::{self, Alone, Subvolume, Tree};
use super::note;
use super::superblock::{self, Found};
use super::table::{self, Disk, Slice, Table};

/// Behind a squashfs a second file system starts at a multiple of this.
const BEHIND_AT: u64 = 64 * 1024;
/// So many mounts are followed.
const LINES_MAX: usize = 200;
/// What is mounted can say what else is: `/usr` may be on a partition of its
/// own, with the units of the system on it. So often it is asked again.
const ROUNDS: usize = 5;
/// Only a system with this program mounts partitions by their purpose.
const BY_PURPOSE: &str = "/usr/lib/systemd/system-generators/systemd-gpt-auto-generator";
/// Which purposes, and the first empty directory of which is taken. `/var` is
/// not among them: it is mounted only if its number was made from the
/// machine's own.
const PURPOSES: [(&str, &[&str]); 4] = [
    ("933ac7e1-2eb4-4f13-b844-0e14e2aef915", &["/home"]),
    ("3b8f8425-20e0-4f3b-907f-1a25a76f98e8", &["/srv"]),
    ("bc13c2ff-59e6-4262-a352-b275fd6f7172", &["/boot"]),
    ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b", &["/efi", "/boot"]),
];
/// So many partitions are named when there is no system on any.
const LISTED: usize = 12;

/// The system on the disk, and what the disk is made of.
pub struct Mounted {
    pub tree: Tree,
    pub disk: report::Disk,
    /// How an fstab can call each partition; a bare disk has number 0.
    pub ids: Vec<PartitionId>,
    /// What boot loaders have on partitions that the system never mounts.
    pub beside: Vec<Beside>,
    /// Partitions that are not looked at, and the limits say so.
    said: BTreeSet<u32>,
    /// Subvolumes beside the root that no line of its fstab has mounted.
    left: Vec<Subvolume>,
    /// Why what was put together is not what the system has when it runs, and
    /// why it may be something else: a script asks for something first.
    unlike: Vec<String>,
    pub perhaps: Vec<String>,
    /// What is on this disk and has its place in the system, and could not be
    /// put there: no rule about each file can say that nothing is wrong.
    pub left_out: Vec<String>,
    /// The places of which it was said that something covers what is there, with
    /// what it is and who says so.
    covered: BTreeSet<[String; 3]>,
    /// Partitions that are only there for a while when the system starts, and who
    /// says so and where.
    passing: BTreeMap<u32, String>,
    /// What was read of its start by now.
    pub starts: StartSoFar,
}

/// A partition, or the whole of a disk without a table.
struct Part {
    slice: Slice,
    found: Option<Found>,
    readable: bool,
}

impl Part {
    fn is(&self, kind: &str) -> bool {
        self.found.as_ref().is_some_and(|found| found.kind == kind)
    }

    /// The kind of a second file system behind a squashfs in the same
    /// partition. Devices with little room keep there what was changed since
    /// they were made, and lay it over the squashfs when they start.
    fn behind(&self, device: &Device) -> Option<&'static str> {
        if !self.is("squashfs") {
            return None;
        }
        let mut length = [0u8; 8];
        device.read_at(&mut length, self.slice.start + 40).ok()?;
        let end = u64::from_le_bytes(length).checked_next_multiple_of(BEHIND_AT)?;
        let left = self.slice.bytes.checked_sub(end).filter(|left| *left > 0)?;
        let found = superblock::identify(device, self.slice.start + end, left)?;
        found.filesystem.then_some(found.kind)
    }

    /// How a person would say what it is.
    fn what(&self) -> String {
        match &self.found {
            None => "nothing this machine knows".to_string(),
            Some(found) if found.kind == "LUKS" => "LUKS, encrypted".to_string(),
            Some(found) => found.kind.to_string(),
        }
    }
}

/// What is in a partition's file system.
struct Inside {
    alone: Alone,
    /// There is a system in it, and `alone` is its root.
    system: bool,
    /// It is what some system has at `/usr`.
    usr: bool,
    /// The subvolume of a btrfs that is the root, and those beside it.
    subvolume: Option<String>,
    beside: Vec<Subvolume>,
    /// What the boot loaders say that have their files in it.
    lines: Vec<KernelLine>,
}

/// What the system has at a place and could not be put there.
struct Missing<'m> {
    at: &'m str,
    of: &'m str,
    /// Who says so, and when it does not come to it.
    says: &'m str,
    why: &'m str,
    is_here: bool,
    /// Only where something is so.
    may: bool,
}

impl<'m> Missing<'m> {
    /// A partition of this disk.
    fn of(at: &'m str, of: &'m str, why: &'m str) -> Missing<'m> {
        Missing {
            at,
            of,
            says: "",
            why,
            is_here: true,
            may: false,
        }
    }
}

/// Choosing the root among the partitions that could be mounted.
struct Choice<'c, 'p> {
    device: &'c Device,
    work: &'c Path,
    found: &'c mut Vec<(&'p Part, Inside)>,
    limits: &'c mut Vec<String>,
    unlike: &'c mut Vec<String>,
}

impl Choice<'_, '_> {
    /// The place among those that were found of the one that starts, and which
    /// boot loader says so. The declaration names it, or a boot loader on the
    /// disk does; only when neither says anything it is the first that holds a
    /// system.
    fn of(
        mut self,
        wanted: Option<u32>,
        menu: Menu,
        parts: &[Part],
        list: &dyn Fn() -> String,
    ) -> Result<(usize, Option<String>), String> {
        if let Some(wanted) = wanted {
            return Ok((self.declared(wanted, &menu, list)?, None));
        }
        let mut systems = self.found.iter();
        let first = systems.position(|(_, inside)| inside.system);
        let first = first.ok_or_else(|| match self.only_a_usr() {
            Some(why) => format!("no system was found: {why} ({})", list()),
            None => no_system(&list()),
        });
        match menu {
            Menu::Silent => Ok((first?, None)),
            Menu::Elsewhere { root, by } => {
                let first = first?;
                let number = self.found[first].0.slice.number;
                self.unlike.push(format!(
                    "the boot loader gives the kernel `root={root}` (`{by}`), which is no partition of this disk; {} was looked at",
                    name_of(number)
                ));
                Ok((first, None))
            }
            Menu::Starts(starts) => {
                let mut why = Vec::new();
                for one in &starts {
                    match self.told(one, parts) {
                        Ok(place) => {
                            self.one_of(&starts, one);
                            return Ok((place, Some(one.by.clone())));
                        }
                        Err(reason) => why.push(format!(
                            "the boot loader (`{}`) starts the root on {}, {reason}",
                            one.by,
                            name_of(one.partition)
                        )),
                    }
                }
                Err(format!("{}; {}", why.join("; "), list()))
            }
        }
    }

    fn declared(
        &mut self,
        wanted: u32,
        menu: &Menu,
        list: &dyn Fn() -> String,
    ) -> Result<usize, String> {
        let place = self.place(wanted).ok_or_else(|| {
            format!(
                "the declaration says that the root is on partition {wanted}, which this machine cannot use; {}",
                list()
            )
        })?;
        if let Menu::Starts(starts) = menu {
            match starts.iter().find(|one| one.partition == wanted) {
                Some(one) => _ = self.as_told(place, one),
                None => self.limits.push(format!(
                    "the declaration says that the root is on partition {wanted}, and the boot loader (`{}`) starts the one on partition {}",
                    starts[0].by, starts[0].partition
                )),
            }
        }
        if !self.found[place].1.system {
            let says = format!(
                "the declaration says that the root is on partition {wanted}, where there is neither an /etc/passwd nor a first program"
            );
            match self.only_a_usr() {
                Some(why) => return Err(format!("{says}: {why}")),
                None => self.limits.push(says),
            }
        }
        Ok(place)
    }

    fn place(&self, number: u32) -> Option<usize> {
        let mut found = self.found.iter();
        found.position(|(part, _)| part.slice.number == number)
    }

    /// The root a boot loader names, mounted as it says; or why it cannot be.
    fn told(&mut self, one: &Starts, parts: &[Part]) -> Result<usize, String> {
        let Some(place) = self.place(one.partition) else {
            let part = parts.iter().find(|part| part.slice.number == one.partition);
            let what = part.map_or("not there".to_string(), Part::what);
            return Err(format!("which this machine cannot read ({what})"));
        };
        self.as_told(place, one)?;
        match self.found[place].1.system {
            true => Ok(place),
            false => {
                let mut why =
                    "where there is neither an /etc/passwd nor a first program".to_string();
                if let Some(more) = self.only_a_usr() {
                    why.push_str(&format!(": {more}"));
                }
                Err(why)
            }
        }
    }

    /// What there is to say where the disk has the `/usr` of a system and
    /// nobody knows what else belongs to that.
    fn only_a_usr(&self) -> Option<String> {
        let (part, _) = self.found.iter().find(|(_, inside)| inside.usr)?;
        Some(format!(
            "{} is the `/usr` of a system whose `/etc` is on no partition; such a system makes that when it starts for the first time, and what will be in it cannot be told from the disk",
            name_of(part.slice.number)
        ))
    }

    /// Mount the subvolume that a boot loader names, when it is another one
    /// than was taken for the root.
    fn as_told(&mut self, place: usize, one: &Starts) -> Result<(), String> {
        let (part, inside) = &mut self.found[place];
        let Some(option) = one.options.last() else {
            return Ok(());
        };
        let name = match option.split_once('=') {
            Some(("subvol", name)) => name.trim_matches('/').to_string(),
            _ => option.clone(),
        };
        if inside.subvolume.as_deref() == Some(&name[..]) || name.is_empty() {
            return Ok(());
        }
        let alone = open(self.device, self.work, part, &one.options)
            .map_err(|why| format!("whose part `{option}` cannot be mounted ({why})"))?;
        let system = fstab::is_system(alone.path());
        inside.usr = fstab::is_usr(alone.path());
        inside.lines.clear();
        // What was taken for the root stays beside it.
        if let Some(name) = inside.subvolume.replace(name.clone()) {
            inside.beside.push(Subvolume { name, system: true });
        }
        inside.beside.retain(|other| other.name != name);
        inside.alone = alone.after(&inside.alone);
        inside.system = system;
        Ok(())
    }

    /// Say so when it is not certain which one is started.
    fn one_of(&mut self, starts: &[Starts], taken: &Starts) {
        if starts.len() < 2 {
            return;
        }
        let how = |one: &Starts| match one.options.last() {
            Some(option) => format!("{} with `{option}`", name_of(one.partition)),
            None => name_of(one.partition),
        };
        let all: Vec<String> = starts.iter().map(how).collect();
        self.limits.push(format!(
            "which root is started cannot be told from the disk alone: the boot loader (`{}`) may take {}; {} was looked at",
            taken.by,
            all.join(" or "),
            how(taken)
        ));
    }
}

impl Mounted {
    /// Look for a system on `device`, on partition `wanted` if there is one,
    /// and mount it below `work`. What is not looked at goes into `limits`.
    pub fn find(
        device: &Device,
        work: &Path,
        wanted: Option<u32>,
        limits: &mut Vec<String>,
    ) -> Result<Mounted, String> {
        let drivers = mount::readable();
        let part = |slice: Slice| {
            let found = superblock::identify(device, slice.start, slice.bytes);
            let readable = found
                .as_ref()
                .is_some_and(|found| found.filesystem && drivers.iter().any(|d| d == found.kind));
            Part {
                slice,
                found,
                readable,
            }
        };
        match table::read(device)? {
            Some(table) => {
                let Table {
                    kind,
                    slices,
                    limits: more,
                } = table;
                limits.extend(more);
                let parts: Vec<Part> = slices.into_iter().map(part).collect();
                Self::in_partitions(device, work, kind, &parts, wanted, limits)
            }
            None => {
                let whole = part(Slice {
                    number: 0,
                    start: 0,
                    bytes: device.bytes(),
                    partuuid: None,
                    partlabel: None,
                    purpose: None,
                });
                Self::on_the_bare_disk(device, work, &whole, wanted, limits)
            }
        }
    }

    fn on_the_bare_disk(
        device: &Device,
        work: &Path,
        whole: &Part,
        wanted: Option<u32>,
        limits: &mut Vec<String>,
    ) -> Result<Mounted, String> {
        let Some(found) = &whole.found else {
            return Err(superblock::foreign(device).map_or_else(
                || {
                    let what = if starts_empty(device) {
                        "the disk is empty: its first MiB holds nothing but zeros"
                    } else {
                        "the disk has neither a partition table nor a file system this machine knows: is it the raw image of the system's disk?"
                    };
                    what.to_string()
                },
                str::to_string,
            ));
        };
        if !whole.readable {
            return Err(format!(
                "the disk has no partition table and is {}, which this machine cannot read",
                whole.what()
            ));
        }
        if let Some(number) = wanted {
            return Err(format!(
                "the declaration says that the root is on partition {number}, and the disk has no partition table: leave `root_partition` out"
            ));
        }
        let inside = look_into(device, work, whole).map_err(|why| {
            format!(
                "the disk's file system ({}) cannot be mounted: {why}",
                found.kind
            )
        })?;
        let menu = menu::read(&inside.lines, &[id_of(whole)]);
        let (mut all, mut unlike) = (vec![(whole, inside)], Vec::new());
        let choice = Choice {
            device,
            work,
            found: &mut all,
            limits,
            unlike: &mut unlike,
        };
        let list = || format!("the disk is one file system ({})", found.kind);
        let (chosen, _) = choice.of(None, menu, std::slice::from_ref(whole), &list)?;
        let (_, inside) = all.swap_remove(chosen);
        let mut mounted = Mounted {
            tree: Tree::new(work, inside.alone)?,
            disk: report::Disk {
                table: "none".to_string(),
                root_filesystem: found.kind.to_string(),
                root_subvolume: inside.subvolume,
                ..report::Disk::default()
            },
            // Its fstab may call it by its file system's number or name.
            ids: vec![id_of(whole)],
            beside: Vec::new(),
            said: BTreeSet::new(),
            left: inside.beside,
            unlike,
            perhaps: Vec::new(),
            left_out: Vec::new(),
            covered: BTreeSet::new(),
            passing: BTreeMap::new(),
            starts: StartSoFar::default(),
        };
        let whole = std::slice::from_ref(whole);
        mounted.follow(device, work, whole, &[], Vec::new(), limits);
        mounted.say_what_was_left(&[], limits);
        Ok(mounted)
    }

    fn in_partitions(
        device: &Device,
        work: &Path,
        kind: &str,
        parts: &[Part],
        wanted: Option<u32>,
        limits: &mut Vec<String>,
    ) -> Result<Mounted, String> {
        // Each is looked into once.
        let mut found: Vec<(&Part, Inside)> = Vec::new();
        let mut said = BTreeSet::new();
        let mut seen = Vec::new();
        for part in parts {
            let number = part.slice.number;
            let what = part.what();
            if part.readable {
                match look_into(device, work, part) {
                    Ok(inside) => found.push((part, inside)),
                    Err(why) => {
                        let why = format!("partition {number} ({what}) cannot be mounted: {why}");
                        seen.push(why.clone());
                        limits.push(why);
                        said.insert(number);
                        continue;
                    }
                }
            }
            seen.push(format!("{number}: {what}"));
        }
        let ids: Vec<PartitionId> = parts.iter().map(id_of).collect();
        let lines: Vec<KernelLine> = found
            .iter()
            .flat_map(|(_, inside)| inside.lines.iter().cloned())
            .collect();
        let list = || {
            let list = match seen.len() {
                0 => "none".to_string(),
                1..=LISTED => seen.join("; "),
                all => format!("{}; and {} more", seen[..LISTED].join("; "), all - LISTED),
            };
            format!("the disk's partitions: {list}")
        };
        let mut unlike = Vec::new();
        let choice = Choice {
            device,
            work,
            found: &mut found,
            limits,
            unlike: &mut unlike,
        };
        let (chosen, by) = choice.of(wanted, menu::read(&lines, &ids), parts, &list)?;
        let (part, inside) = found.swap_remove(chosen);
        found.sort_by_key(|(part, _)| part.slice.number);
        let (usrs, mut found): (Vec<_>, Vec<_>) =
            found.into_iter().partition(|(_, inside)| inside.usr);
        let without: Vec<u32> = found
            .iter()
            .filter(|(_, inside)| !inside.system)
            .map(|(part, _)| part.slice.number)
            .collect();
        found.retain(|(_, inside)| inside.system);
        // Which systems there are besides nobody asked when the declaration
        // names one.
        let others: Vec<String> = match wanted {
            Some(_) => Vec::new(),
            None => {
                let numbers = found.iter().map(|(part, _)| part.slice.number);
                said.extend(numbers.clone());
                numbers.map(|number| number.to_string()).collect()
            }
        };
        drop(found);
        if !others.is_empty() {
            let why = match by {
                Some(by) => format!("the boot loader starts it (`{by}`)"),
                None => "`root_partition` in the declaration names another".to_string(),
            };
            limits.push(format!(
                "there is a system on partition {} as well; the one on partition {} was looked at ({why})",
                others.join(" and "),
                part.slice.number
            ));
        }
        let mut mounted = Mounted {
            tree: Tree::new(work, inside.alone)?,
            disk: report::Disk {
                table: kind.to_string(),
                partitions: parts.iter().map(partition_of).collect(),
                root: Some(part.slice.number),
                root_filesystem: part.what(),
                root_subvolume: inside.subvolume,
                ..report::Disk::default()
            },
            ids,
            beside: Vec::new(),
            said,
            left: inside.beside,
            unlike,
            perhaps: Vec::new(),
            left_out: Vec::new(),
            covered: BTreeSet::new(),
            passing: BTreeMap::new(),
            starts: StartSoFar::default(),
        };
        mounted.mounted_at(part.slice.number, "/", true);
        mounted.follow(device, work, parts, &without, usrs, limits);
        mounted.say_what_was_left(parts, limits);
        Ok(mounted)
    }

    /// The boot loader's files on partitions that hold no system and that this
    /// one mounts nowhere, and what is said of each.
    fn read_beside(
        &mut self,
        device: &Device,
        work: &Path,
        parts: &[Part],
        without: &[u32],
    ) -> Vec<(u32, String)> {
        let mut read = Vec::new();
        for part in parts {
            let number = part.slice.number;
            if !without.contains(&number) || self.said.contains(&number) || self.stays(number) {
                continue;
            }
            let root = self.disk.root;
            let another = |line: &KernelLine| {
                let its = line.root.as_deref();
                let its = its.and_then(|its| fstab::of_the_kernel(its, &self.ids));
                its.is_some() && its != root
            };
            let says = match open(device, work, part, &[]) {
                Ok(alone) => {
                    let beside = Beside::read(number, alone.path(), another);
                    self.beside.push(beside);
                    "only a kernel and the files of a boot loader were looked for there".to_string()
                }
                Err(why) => format!("it was not looked at: {why}"),
            };
            read.push((number, format!("{}; {says}", self.who_mounts(part))));
        }
        read
    }

    /// Why what is on a partition is not there when the system runs.
    fn who_mounts(&self, part: &Part) -> String {
        let (number, what) = (part.slice.number, part.what());
        match self.passing.get(&number) {
            Some(says) => {
                format!("partition {number} ({what}) is mounted {says}, when the system starts")
            }
            None => format!(
                "nothing was found that mounts partition {number} ({what}) when the system starts"
            ),
        }
    }

    /// `stays` says whether it is there as long as the system runs: that place
    /// counts before one where it only was for a while.
    fn mounted_at(&mut self, number: u32, at: &str, stays: bool) {
        let has_passed = stays && self.passing.remove(&number).is_some();
        let partition = self
            .disk
            .partitions
            .iter_mut()
            .find(|partition| partition.number == number);
        if let Some(partition) = partition {
            let place = partition.mounted_at.take().filter(|_| !has_passed);
            partition.mounted_at = place.or_else(|| Some(at.to_string()));
        }
    }

    /// Put everything else where the system puts it when it starts.
    fn follow(
        &mut self,
        device: &Device,
        work: &Path,
        parts: &[Part],
        without: &[u32],
        usrs: Vec<(&Part, Inside)>,
        limits: &mut Vec<String>,
    ) {
        let root = self.disk.root.unwrap_or(0);
        let mut own = parts.iter().filter(|part| part.slice.number == root);
        if let Some(kind) = own.find_map(|part| part.behind(device)) {
            self.unlike.push(format!(
                "behind its squashfs there is a second file system ({kind}), which such a system lays over the first, and that was not followed"
            ));
        }
        let mut done: Vec<Line> = Vec::new();
        self.follow_lines(&mut done, device, work, parts, limits);
        if self.take_a_usr(usrs, limits) {
            // What is on it can say what else is mounted.
            self.follow_lines(&mut done, device, work, parts, limits);
        }
        self.follow_purposes(device, work, parts, limits);
        let said = self.read_beside(device, work, parts, without);
        if !self.beside.is_empty() {
            // What the kernel is told can ask for mounts, too.
            self.follow_lines(&mut done, device, work, parts, limits);
        }
        for (number, says) in said {
            if !self.is_mounted(number) {
                limits.push(says);
                self.said.insert(number);
            }
        }
    }

    /// Where the system has nothing at `/usr` and one partition is just that,
    /// the two belong together, whoever puts them so: often what is started
    /// before the system itself does, and says so nowhere else. Of several the
    /// first is taken, and that is said.
    fn take_a_usr(&mut self, usrs: Vec<(&Part, Inside)>, limits: &mut Vec<String>) -> bool {
        let numbers: Vec<u32> = usrs.iter().map(|(part, _)| part.slice.number).collect();
        let is_empty = !self.tree.has_something_at("/usr");
        let mounted = numbers.iter().any(|number| self.is_mounted(*number));
        let Some((part, inside)) = usrs.into_iter().next().filter(|_| is_empty && !mounted) else {
            return false;
        };
        let number = part.slice.number;
        let put = self.tree.put(Path::new("/usr"), inside.alone);
        self.starts.is_put(&self.tree.root, "/usr");
        if let Err(why) = put {
            self.missing(&Missing::of("/usr", &name_of(number), &why), limits);
            self.said.insert(number);
            return false;
        }
        self.mounted_at(number, "/usr", true);
        limits.push(match &numbers[1..] {
            [] => format!(
                "{} was taken for `/usr`: it is laid out like one, the system has nothing there, and nothing that is read here says what belongs there",
                name_of(number)
            ),
            others => {
                self.said.extend(others);
                let others: Vec<String> = others.iter().map(u32::to_string).collect();
                format!(
                    "which `/usr` is started cannot be told from the disk alone: {} was looked at, and there is another one on partition {}",
                    name_of(number),
                    others.join(" and ")
                )
            }
        });
        true
    }

    /// The lines that say what is mounted, those in `done` left out.
    fn follow_lines(
        &mut self,
        done: &mut Vec<Line>,
        device: &Device,
        work: &Path,
        parts: &[Part],
        limits: &mut Vec<String>,
    ) {
        for round in 0.. {
            let all = mounts_at_boot_with(&self.tree.root, &self.beside, &mut self.starts);
            let mut lines: Vec<Line> = all.into_iter().map(Line::from).collect();
            let own_disk = fstab::own_disk(&lines).map(str::to_string);
            lines.retain(|line| !done.contains(line));
            if lines.is_empty() {
                break;
            }
            if round == ROUNDS || done.len() + lines.len() > LINES_MAX {
                self.unlike.push(format!(
                    "it mounts more than was followed: `{}` and what comes after it",
                    lines[0].at
                ));
                break;
            }
            for line in &lines {
                self.follow_line(line, own_disk.as_deref(), device, work, parts, limits);
            }
            done.append(&mut lines);
        }
    }

    fn follow_line(
        &mut self,
        line: &Line,
        own_disk: Option<&str>,
        device: &Device,
        work: &Path,
        parts: &[Part],
        limits: &mut Vec<String>,
    ) {
        if line.for_a_while && !self.passes(line, own_disk, parts, limits) {
            return;
        }
        if line.at == "/" || line.kind == "tmpfs" {
            self.tree.line(&line.at, &line.kind, &line.options);
        }
        if line.at == "/" {
            if let Puts::Layers(_) = line.puts() {
                self.unlike.push(
                    "its root is several directories laid over each other before anything on this disk is asked, and only one of them was looked at".to_string(),
                );
            }
            return;
        }
        let by = line.by.as_ref();
        let by = by.map(|by| format!(", as `{by}` says"));
        let only = line.only.as_ref().map(|only| format!(", but {only}"));
        let says = by.unwrap_or_default() + &only.unwrap_or_default();
        let part = line
            .partition(&self.ids, own_disk)
            .and_then(|number| parts.iter().find(|part| part.slice.number == number));
        let of = match (line.puts(), part) {
            (Puts::Nothing, _) => {
                // It is on the disk, for whoever has the disk; the system that
                // runs finds an empty directory there.
                if !line.at_boot() || !self.tree.has_files_at(&line.at) {
                    return;
                }
                if fstab::is_for_files_that_stay(&line.at) {
                    let why = format!(
                        "it covers `{}` with a {} in memory{says}, and what it puts there then is not on the disk",
                        line.at, line.kind
                    );
                    match line.only {
                        Some(_) => self.perhaps.push(why),
                        None => self.unlike.push(why),
                    }
                } else if self.is_new(line) {
                    limits.push(format!(
                        "there are files at `{}` that the system covers when it starts, with a {} in memory{says}; they were looked at all the same",
                        line.at, line.kind
                    ));
                }
                return;
            }
            (Puts::Again { source, .. }, _) => format!("`{source}`"),
            (Puts::Layers(_), _) => "an overlay".to_string(),
            (Puts::Disk, Some(part)) => name_of(part.slice.number),
            (Puts::Disk, None) => format!("`{}`", line.spec),
        };
        if !line.at_boot() {
            limits.push(format!(
                "`{}` ({of}) is not mounted when the system starts{says}; it was not looked at",
                line.at
            ));
            if let Some(part) = part {
                self.said.insert(part.slice.number);
            }
            return;
        }
        // An overlay shows what lies under it when that is one of its layers.
        let shown = match line.puts() {
            Puts::Layers(layers) => layers.iter().any(|l| Path::new(l) == Path::new(&line.at)),
            _ => false,
        };
        let covers = !shown && self.tree.has_files_at(&line.at);
        let put = match (line.puts(), part) {
            (Puts::Nothing, _) => return,
            (Puts::Again { source, whole }, _) => self.tree.put_again(&source, &line.at, whole),
            (Puts::Layers(layers), _) => self.tree.put_layers(&layers, &line.at),
            (Puts::Disk, None) => Err(self.what_is(line)),
            (Puts::Disk, Some(part)) if !part.readable => {
                Err(format!("this machine cannot read it, {}", part.what()))
            }
            (Puts::Disk, Some(part)) => open(device, work, part, &line.options)
                .and_then(|alone| self.tree.put(Path::new(&line.at), alone)),
        };
        self.starts.is_put(&self.tree.root, &line.at);
        match put {
            Ok(()) => {
                if covers {
                    let says = format!(
                        "there are files at `{}` that the system covers when it starts, with {of}{says}; they were not looked at",
                        line.at
                    );
                    if line.only.is_some() && fstab::is_for_files_that_stay(&line.at) {
                        self.perhaps.push(says);
                    } else if self.is_new(line) {
                        limits.push(says);
                    }
                }
                if let Some(part) = part {
                    let number = part.slice.number;
                    if number == self.disk.root.unwrap_or(0) {
                        self.left.retain(|other| !other.is_named_in(&line.options));
                    }
                    self.mounted_at(number, &line.at, !line.for_a_while);
                    self.tree.line(&line.at, &line.kind, &line.options);
                }
            }
            Err(why) => {
                let missing = Missing {
                    at: &line.at,
                    of: &of,
                    says: &says,
                    why: &why,
                    is_here: self.is_here(line, part),
                    may: line.only.is_some(),
                };
                self.missing(&missing, limits);
                if let Some(part) = part {
                    self.said.insert(part.slice.number);
                }
            }
        }
    }

    /// What a script takes away again before it is done is not there when the system
    /// runs. What is in it is put into its place all the same, for the commands that
    /// come to it while it is there; but not over files, which count from then on.
    /// Whether that is to be done.
    fn passes(
        &mut self,
        line: &Line,
        own_disk: Option<&str>,
        parts: &[Part],
        limits: &mut Vec<String>,
    ) -> bool {
        let number = line.partition(&self.ids, own_disk);
        let part = parts
            .iter()
            .find(|part| Some(part.slice.number) == number && part.readable);
        let by = line.by.as_deref().unwrap_or("/etc/fstab");
        let is_free = !self.tree.has_files_at(&line.at);
        match (line.puts(), part) {
            (Puts::Nothing, _) => false,
            (Puts::Again { .. } | Puts::Layers(_), _) => is_free,
            (Puts::Disk, Some(part)) => {
                let number = part.slice.number;
                if !self.is_mounted(number) {
                    let says = format!("only for a while, at `{}` as `{by}` says", line.at);
                    self.passing.insert(number, says);
                }
                is_free
            }
            (Puts::Disk, None) => {
                let why = self.what_is(line);
                let of = &line.spec;
                limits.push(format!(
                    "`{by}` mounts `{of}` at `{}` for a while when the system starts, and it was not looked at: {why}",
                    line.at
                ));
                false
            }
        }
    }

    /// Whether what a line mounts is on this disk.
    fn is_here(&self, line: &Line, part: Option<&Part>) -> bool {
        let there = |path: &str| fstab::inside(&self.tree.root, path).is_some();
        match line.puts() {
            Puts::Nothing => false,
            Puts::Again { source, .. } => there(&source),
            Puts::Layers(layers) => layers.iter().any(|layer| there(layer)),
            Puts::Disk => part.is_some() || !line.spec.starts_with("/dev/") && there(&line.spec),
        }
    }

    /// Whether nothing was said yet of what this covers. A script that tries it
    /// twice says it twice.
    fn is_new(&mut self, line: &Line) -> bool {
        let by = line.by.clone().unwrap_or_default();
        let of = if line.kind == "tmpfs" {
            &line.kind
        } else {
            &line.spec
        };
        self.covered.insert([line.at.clone(), of.clone(), by])
    }

    /// What it is that a line mounts and that is no partition of this disk.
    fn what_is(&self, line: &Line) -> String {
        if line.is_open() {
            return "its name is only known once the system runs".to_string();
        }
        let is_a_path = line.spec.starts_with('/') && !line.spec.starts_with("/dev/");
        match fstab::inside(&self.tree.root, &line.spec).filter(|_| is_a_path) {
            // `mergerfs`, `bindfs`
            Some(place) if place.is_dir() => format!(
                "it is a directory, and what shows of it there is up to a program (`{}`)",
                line.kind
            ),
            Some(_) => "it is a file with a file system in it".to_string(),
            None => "it is not on this disk".to_string(),
        }
    }

    /// Where there is something else on the disk, that was looked at instead. Of
    /// another disk or machine it is only said; what is here belongs to what is
    /// judged.
    fn missing(&mut self, its: &Missing, limits: &mut Vec<String>) {
        let Missing {
            at, of, says, why, ..
        } = its;
        if self.tree.has_something_at(at) {
            let why = format!(
                "it mounts {of} at `{at}`{says}, over what was looked at there, and that could not be followed: {why}"
            );
            match its.may {
                true => self.perhaps.push(why),
                false => self.unlike.push(why),
            }
            return;
        }
        let said = format!("`{at}` ({of}{says}) was not looked at: {why}");
        if its.is_here {
            self.left_out.push(said.clone());
        }
        limits.push(said);
    }

    /// systemd mounts some partitions by what the partition table says they
    /// are for, when nothing else is said of them and there is an empty
    /// directory for them (systemd-gpt-auto-generator).
    fn follow_purposes(
        &mut self,
        device: &Device,
        work: &Path,
        parts: &[Part],
        limits: &mut Vec<String>,
    ) {
        if fstab::inside(&self.tree.root, BY_PURPOSE).is_none() {
            return;
        }
        for (purpose, places) in PURPOSES {
            let part = parts.iter().find(|part| {
                part.readable
                    && part.slice.purpose.as_deref() == Some(purpose)
                    && !self.said.contains(&part.slice.number)
                    && !self.stays(part.slice.number)
            });
            let empty = |at: &&&str| {
                fstab::inside(&self.tree.root, at).is_some_and(|place| place.is_dir())
                    && !self.tree.has_something_at(at)
            };
            let Some((part, at)) = part.zip(places.iter().find(empty)) else {
                continue;
            };
            let number = part.slice.number;
            let put =
                open(device, work, part, &[]).and_then(|alone| self.tree.put(Path::new(at), alone));
            self.starts.is_put(&self.tree.root, at);
            match put {
                Ok(()) => self.mounted_at(number, at, true),
                Err(why) => {
                    self.missing(&Missing::of(at, &name_of(number), &why), limits);
                    self.said.insert(number);
                }
            }
        }
    }

    fn is_mounted(&self, number: u32) -> bool {
        let mut all = self.disk.partitions.iter();
        all.any(|one| one.number == number && one.mounted_at.is_some())
    }

    /// Whether it is mounted, and not only for a while.
    fn stays(&self, number: u32) -> bool {
        self.is_mounted(number) && !self.passing.contains_key(&number)
    }

    /// Why the files that were looked at are not those the system finds when
    /// it starts, a sentence for each reason.
    pub fn unlike(&self) -> Vec<String> {
        let journals = self.tree.behind().into_iter().map(|(at, why)| {
            format!("what the journal of `{at}` still holds could not be put in its place ({why})")
        });
        journals.chain(self.unlike.iter().cloned()).collect()
    }

    fn say_what_was_left(&self, parts: &[Part], limits: &mut Vec<String>) {
        for (part, partition) in parts.iter().zip(&self.disk.partitions) {
            let number = partition.number;
            if part.is("swap") {
                limits.push(format!(
                    "partition {number} is swap space, where parts of a memory may stand; it was not looked at"
                ));
            } else if partition.mounted_at.is_none() && !self.said.contains(&number) {
                limits.push(format!("{}; it was not looked at", self.who_mounts(part)));
            } else if self.passing.contains_key(&number) && !self.said.contains(&number) {
                limits.push(format!(
                    "{}; it was looked at as if it stayed there",
                    self.who_mounts(part)
                ));
            }
        }
        if !self.left.is_empty() {
            let names: Vec<String> = self.left.iter().map(Subvolume::shown).collect();
            let names = names.join(", ");
            limits.push(match self.disk.root_subvolume {
                Some(_) => format!(
                    "subvolumes beside the root that the system does not mount when it starts were not looked at: {names}"
                ),
                None => format!(
                    "the root was taken to be the top of the file system; if the boot loader starts a subvolume, that is another system: {names}"
                ),
            });
        }
    }
}

fn no_system(seen: &str) -> String {
    format!(
        "no system was found: nowhere is there an /etc/passwd, /sbin/init, /init or /usr/lib/systemd/systemd ({seen}). A system in LVM, in an encrypted partition or only in an initial memory disk is not looked at"
    )
}

fn starts_empty(device: &Device) -> bool {
    let mut start = vec![0u8; device.bytes().min(1024 * 1024) as usize];
    device.read_at(&mut start, 0).is_ok() && start.iter().all(|byte| *byte == 0)
}

fn name_of(number: u32) -> String {
    match number {
        0 => "the disk".to_string(),
        _ => format!("partition {number}"),
    }
}

/// Mount a partition by itself, and see whether there is a system in it. The
/// root of a btrfs is often one of its subvolumes.
fn look_into(device: &Device, work: &Path, part: &Part) -> Result<Inside, String> {
    let alone = open(device, work, part, &[])?;
    if alone.behind().is_none() && part.found.as_ref().is_some_and(|found| found.unclean) {
        note(&format!(
            "{} was not unmounted cleanly; what its journal held was put in its place first",
            name_of(part.slice.number)
        ));
    }
    let system = fstab::is_system(alone.path());
    let usr = fstab::is_usr(alone.path());
    let mut lines = kernel_lines(alone.path());
    let mut beside = alone.subvolumes();
    let root = beside.iter().position(|subvolume| subvolume.system);
    let Some(root) = root.filter(|_| !system) else {
        // Below a root at the top they are directories like any other, but one
        // may be what the boot loader starts.
        beside.retain(|subvolume| system && subvolume.system);
        return Ok(Inside {
            alone,
            system,
            usr,
            subvolume: None,
            beside,
            lines,
        });
    };
    let name = beside.remove(root).name;
    let options = [format!("subvol={name}")];
    let root = open(device, work, part, &options)?.after(&alone);
    lines.extend(kernel_lines(root.path()));
    Ok(Inside {
        alone: root,
        system: true,
        usr: false,
        subvolume: Some(name),
        beside,
        lines,
    })
}

fn open(device: &Device, work: &Path, part: &Part, options: &[String]) -> Result<Alone, String> {
    let found = part.found.as_ref().ok_or("nothing is known on it")?;
    let node = match part.slice.number {
        0 => device.path().to_path_buf(),
        _ => device.partition(&part.slice)?,
    };
    mount::alone(work, &node, found.kind, options)
}

fn partition_of(part: &Part) -> Partition {
    let found = part.found.as_ref();
    Partition {
        number: part.slice.number,
        bytes: part.slice.bytes,
        filesystem: found
            .filter(|_| part.readable)
            .map(|found| found.kind.to_string()),
        label: found
            .and_then(|found| found.label.clone())
            .or_else(|| part.slice.partlabel.clone()),
        mounted_at: None,
    }
}

fn id_of(part: &Part) -> PartitionId {
    let found = part.found.as_ref();
    PartitionId {
        number: part.slice.number,
        uuid: found.and_then(|found| found.uuid.clone()),
        label: found.and_then(|found| found.label.clone()),
        partuuid: part.slice.partuuid.clone(),
        partlabel: part.slice.partlabel.clone(),
    }
}
