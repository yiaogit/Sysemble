//! What a system says about its own disk: whether there is one in a directory
//! at all, and where it puts the other partitions when it starts.
//!
//! A path of that system is followed with that system's links and never out
//! of its root: an absolute link in it starts at its root, not at this
//! machine's.

use std::path::{Component, Path, PathBuf};

use sysemble_audit::{BootMount, PartitionId};

/// Links followed for one path, at most, as in the kernel.
const LINKS_MAX: u32 = 40;
/// Any one of these makes a directory the root of a system.
const SIGNS: [&str; 4] = [
    "/etc/passwd",
    "/sbin/init",
    "/init",
    "/usr/lib/systemd/systemd",
];

/// Where `path` of the system in `root` is; `None` when it is not there.
pub fn inside(root: &Path, path: impl AsRef<Path>) -> Option<PathBuf> {
    // The names and `..` in a path, the last one first.
    let steps = |path: &Path| -> Vec<PathBuf> {
        path.components()
            .rev()
            .filter(|part| matches!(part, Component::Normal(_) | Component::ParentDir))
            .map(|part| PathBuf::from(part.as_os_str()))
            .collect()
    };
    let mut left = steps(path.as_ref());
    let mut at = root.to_path_buf();
    let mut links = 0;
    while let Some(step) = left.pop() {
        if step.as_os_str() == ".." {
            if at != root {
                at.pop();
            }
            continue;
        }
        let next = at.join(&step);
        if !next.symlink_metadata().ok()?.is_symlink() {
            at = next;
            continue;
        }
        links += 1;
        if links > LINKS_MAX {
            return None;
        }
        let target = next.read_link().ok()?;
        if target.is_absolute() {
            at = root.to_path_buf();
        }
        left.extend(steps(&target));
    }
    Some(at)
}

/// Whether `root` is the root of a system.
pub fn is_system(root: &Path) -> bool {
    SIGNS.iter().any(|sign| inside(root, sign).is_some()) && !is_usr(root)
}

/// Whether this is what a system has at `/usr`, in a file system of its own: a
/// first program may be in there as well, but every path in it is a level too
/// high.
pub fn is_usr(top: &Path) -> bool {
    let there = |name: &&str| top.join(name).symlink_metadata().is_ok();
    ["bin", "share"].iter().all(there)
        && ["lib", "lib64"].iter().any(there)
        && !["etc", "usr", "init", "proc", "dev"].iter().any(there)
}

/// One line of an fstab, or what says the same elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub spec: String,
    pub at: String,
    pub kind: String,
    pub options: Vec<String>,
    /// The file that says so, when it is not the fstab.
    pub by: Option<String>,
    /// Why it may not come to it: `only where …`, by a branch of a script.
    pub only: Option<String>,
    /// It is taken away again before the start is over.
    pub for_a_while: bool,
}

impl From<BootMount> for Line {
    fn from(its: BootMount) -> Line {
        Line {
            spec: its.source,
            at: its.at,
            kind: match its.kind.is_empty() {
                true => "auto".to_string(),
                false => its.kind,
            },
            options: its.options,
            by: (its.by != "/etc/fstab").then_some(its.by),
            only: its.only,
            for_a_while: its.for_a_while,
        }
    }
}

/// What a line puts in its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Puts {
    /// The kernel makes it, or it is in memory: nothing of it is on a disk.
    Nothing,
    /// Another place of the same system once more; with `whole` also what is
    /// mounted below that.
    Again { source: String, whole: bool },
    /// Directories of the same system laid over each other, the upper first.
    Layers(Vec<String>),
    /// What is on a disk.
    Disk,
}

impl Line {
    fn has(&self, option: &str) -> bool {
        self.options.iter().any(|one| one == option)
    }

    /// What stands behind `name=` in its options.
    fn values(&self, name: &str) -> Vec<String> {
        let values = self.options.iter().filter_map(|option| {
            let (its, value) = option.split_once('=')?;
            (its == name).then(|| value.to_string())
        });
        values.collect()
    }

    /// Whether it is mounted when the system starts, or on the first look into
    /// it, which comes to the same.
    pub fn at_boot(&self) -> bool {
        !self.has("noauto") || self.has("x-systemd.automount")
    }

    pub fn puts(&self) -> Puts {
        if self.kind == "overlay" {
            let mut layers = self.values("upperdir");
            for list in self.values("lowerdir") {
                layers.extend(list.split(':').map(str::to_string));
            }
            layers.retain(|layer| !layer.is_empty());
            return Puts::Layers(layers);
        }
        if self.has("bind") || self.has("rbind") {
            return Puts::Again {
                source: self.spec.clone(),
                whole: self.has("rbind"),
            };
        }
        match self.is_virtual() {
            true => Puts::Nothing,
            false => Puts::Disk,
        }
    }

    /// Whether only the running system knows which device it means: `/dev/$d`, or
    /// `/dev/` where nothing is known to be in that.
    pub fn is_open(&self) -> bool {
        let is_empty = self.spec.starts_with("/dev/") && self.spec.ends_with('/');
        self.spec.contains(['$', '`']) || is_empty
    }

    /// Made by the kernel when the system starts; nothing of it is on a disk.
    fn is_virtual(&self) -> bool {
        const KINDS: &[&str] = &[
            "autofs",
            "binder",
            "binfmt_misc",
            "bpf",
            "cgroup",
            "cgroup2",
            "configfs",
            "cpuset",
            "debugfs",
            "devpts",
            "devtmpfs",
            "efivarfs",
            "functionfs",
            "fusectl",
            "gadgetfs",
            "hugetlbfs",
            "mqueue",
            "nfsd",
            "nsfs",
            "openpromfs",
            "oprofilefs",
            "proc",
            "pstore",
            "ramfs",
            "resctrl",
            "rpc_pipefs",
            "securityfs",
            "selinuxfs",
            "smackfs",
            "spufs",
            "sysfs",
            "tmpfs",
            "tracefs",
            "usbdevfs",
            "usbfs",
            "xenfs",
        ];
        self.kind == "swap" || KINDS.contains(&self.kind.as_str())
    }

    /// The partition of this disk it means, when it is one of `ids`.
    /// `disk` is what the system calls this disk (`vda`), when that is known.
    /// Names are compared letter for letter, as `mount` and udev do: where they
    /// find nothing, nothing is mounted.
    pub fn partition(&self, ids: &[PartitionId], disk: Option<&str>) -> Option<u32> {
        let by_link = |name: &str| {
            let (how, value) = name.strip_prefix("/dev/disk/by-")?.split_once('/')?;
            Some((how.to_ascii_uppercase(), value.to_string()))
        };
        let named = self
            .spec
            .split_once('=')
            .map(|(how, value)| (how.to_string(), value.trim_matches('"').to_string()))
            .or_else(|| by_link(&self.spec));
        let Some((how, value)) = named else {
            let (its_disk, number) = device_parts(&self.spec)?;
            return (disk == Some(its_disk) && ids.iter().any(|id| id.number == number))
                .then_some(number);
        };
        ids.iter()
            .find(|id| {
                let own = match how.as_str() {
                    "UUID" => &id.uuid,
                    "LABEL" => &id.label,
                    "PARTUUID" => &id.partuuid,
                    "PARTLABEL" => &id.partlabel,
                    _ => return false,
                };
                own.as_deref() == Some(value.as_str())
            })
            .map(|id| id.number)
    }
}

/// Where accounts, settings, programs and what people keep have their place.
/// A memory laid over such a directory means that a start script fills it; one
/// over `/tmp` or `/var/log` is an ordinary thing.
pub fn is_for_files_that_stay(at: &str) -> bool {
    const STAY: [&str; 12] = [
        "etc", "usr", "bin", "sbin", "lib", "lib32", "lib64", "boot", "opt", "root", "home", "srv",
    ];
    let first = Path::new(at).components().nth(1);
    let first = first.map(|part| part.as_os_str());
    first.is_none_or(|first| STAY.iter().any(|one| first == *one))
}

/// The partition of this disk that `root=` on the kernel's line means. A device
/// is taken to be of this disk, for it is a boot loader on it that says so.
pub fn of_the_kernel(root: &str, ids: &[PartitionId]) -> Option<u32> {
    // `PARTUUID=…/PARTNROFF=1`: so many partitions behind that one.
    let (root, behind) = match root.split_once("/PARTNROFF=") {
        Some((root, behind)) => (root, behind.parse().ok()?),
        None => (root, 0),
    };
    // This one the kernel looks up itself, and capital letters are the same to
    // it as small ones.
    let root = match root.strip_prefix("PARTUUID=") {
        Some(value) => format!("PARTUUID={}", value.to_ascii_lowercase()),
        None => root.to_string(),
    };
    let root = root.as_str();
    let line = Line {
        spec: root.to_string(),
        at: "/".to_string(),
        kind: String::new(),
        options: Vec::new(),
        by: None,
        only: None,
        for_a_while: false,
    };
    if let [PartitionId { number: 0, .. }] = ids {
        // A disk without a table is its own only part.
        let itself = root.starts_with("/dev/") && !root[5..].contains('/');
        return (itself || line.partition(ids, None).is_some()).then_some(0);
    }
    let disk = device_parts(root).map(|(disk, _)| disk);
    let number = line.partition(ids, disk)?.checked_add(behind)?;
    ids.iter().any(|id| id.number == number).then_some(number)
}

/// `/dev/sda2` and `/dev/nvme0n1p2` are the second partitions of `sda` and
/// `nvme0n1`.
fn device_parts(spec: &str) -> Option<(&str, u32)> {
    let name = spec.strip_prefix("/dev/")?;
    let digits = name.len() - name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (disk, number) = name.split_at(name.len() - digits);
    let number: u32 = number.parse().ok().filter(|number| *number > 0)?;
    let disk = match disk.strip_suffix('p') {
        Some(numbered) if numbered.ends_with(|c: char| c.is_ascii_digit()) => numbered,
        _ if ["sd", "vd", "hd", "xvd"]
            .iter()
            .any(|start| disk.starts_with(start)) =>
        {
            disk
        }
        _ => return None,
    };
    Some((disk, number))
}

/// What the system calls the disk its root is on: by its fstab's line for the
/// root, else the only disk its fstab names, when that is the name of a first
/// one. `sdb` alone, beside a root found by its number, is another disk.
pub fn own_disk(lines: &[Line]) -> Option<&str> {
    let named = |line| device_parts(line).map(|(disk, _)| disk);
    if let Some(disk) = lines
        .iter()
        .find(|line| line.at == "/")
        .and_then(|line| named(&line.spec))
    {
        return Some(disk);
    }
    let mut disks: Vec<&str> = lines.iter().filter_map(|line| named(&line.spec)).collect();
    disks.sort_unstable();
    disks.dedup();
    let first = |disk: &str| disk.ends_with('a') || disk == "nvme0n1" || disk.starts_with("mmcblk");
    (disks.len() == 1 && first(disks[0])).then(|| disks[0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let path =
                std::env::temp_dir().join(format!("sysemble-fstab-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Dir(path)
        }

        fn file(&self, path: &str) {
            self.says(path, "x");
        }

        fn says(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    /// The lines of an fstab, as they are read from a system.
    fn parse(text: &str) -> Vec<Line> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let dir = Dir::new(&format!("lines-{}", COUNT.fetch_add(1, Ordering::Relaxed)));
        dir.says("etc/fstab", text);
        let all = sysemble_audit::mounts_at_boot(&dir.0);
        all.into_iter().map(Line::from).collect()
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_link_never_leads_out_of_the_root() {
        let dir = Dir::new("links");
        let root = dir.0.join("root");
        dir.file("root/usr/bin/init");
        dir.file("outside/secret");
        symlink("/usr/bin", root.join("sbin")).unwrap();
        symlink("../../../../outside", root.join("up")).unwrap();
        symlink("round", root.join("round")).unwrap();
        symlink(dir.0.join("outside/secret"), root.join("absolute")).unwrap();
        assert_eq!(
            inside(&root, "/sbin/init"),
            Some(root.join("usr/bin/init")),
            "an absolute link starts at the system's own root"
        );
        assert_eq!(inside(&root, "/../../usr"), Some(root.join("usr")));
        for path in [
            "/up/secret",
            "/round",
            "/absolute",
            "/usr/bin/init/x",
            "/no",
        ] {
            assert_eq!(inside(&root, path), None, "{path}");
        }
    }

    #[test]
    fn a_system_is_known_by_its_accounts_or_its_first_program() {
        let dir = Dir::new("signs");
        for (name, files, system) in [
            ("accounts", &["etc/passwd"][..], true),
            ("init", &["init"][..], true),
            ("systemd", &["usr/lib/systemd/systemd"][..], true),
            ("boot", &["vmlinuz", "EFI/BOOT/BOOTX64.EFI"][..], false),
            ("home", &["dev/.profile"][..], false),
        ] {
            for file in files {
                dir.file(&format!("{name}/{file}"));
            }
            assert_eq!(is_system(&dir.0.join(name)), system, "{name}");
        }
        // Its first program may be a link that only its own root resolves.
        dir.file("linked/bin/busybox");
        fs::create_dir_all(dir.0.join("linked/sbin")).unwrap();
        symlink("/bin/busybox", dir.0.join("linked/sbin/init")).unwrap();
        assert!(is_system(&dir.0.join("linked")));
    }

    const FSTAB: &str = "# <file system> <mount point>
UUID=0b1c /               ext4 errors=remount-ro 0 1
  # indented
UUID=\"ABCD-1234\" /boot/efi vfat umask=0077,nodev 0 1
LABEL=data  /srv/my\\040files  auto
PARTUUID=deadbeef-03 /var xfs defaults,noatime
/dev/disk/by-partlabel/home /home btrfs subvol=@home
/dev/vda6 none swap sw
/dev/vda5 /opt ext4 defaults
/dev/sdb1 /mnt/usb ext4 noauto
tmpfs /tmp tmpfs nosuid,nodev
/var/a /var/b none bind
nas:/export /net nfs defaults
half
";

    #[test]
    fn an_fstab_is_read_and_its_lines_find_their_partitions() {
        let lines = parse(FSTAB);
        // Neither swap space nor half a line.
        assert_eq!(lines.len(), 10);
        assert_eq!(lines[2].at, "/srv/my files");
        assert_eq!(lines[1].options, ["umask=0077", "nodev"]);
        let id = |number, uuid: &str, label: &str, partuuid: &str, partlabel: &str| {
            let some = |text: &str| (!text.is_empty()).then(|| text.to_string());
            PartitionId {
                number,
                uuid: some(uuid),
                label: some(label),
                partuuid: some(partuuid),
                partlabel: some(partlabel),
            }
        };
        let ids = [
            id(1, "ABCD-1234", "", "", ""),
            id(2, "0b1c", "", "", ""),
            id(3, "", "", "deadbeef-03", ""),
            id(4, "", "data", "", "home"),
            id(5, "", "", "", ""),
        ];
        let found: Vec<Option<u32>> = lines
            .iter()
            .map(|line| line.partition(&ids, Some("vda")))
            .collect();
        assert_eq!(
            found,
            [
                Some(2),
                Some(1),
                Some(4),
                Some(3),
                Some(4),
                Some(5),
                None, // Another disk.
                None,
                None,
                None
            ]
        );
        let puts: Vec<Puts> = lines.iter().map(Line::puts).collect();
        assert_eq!(puts[7], Puts::Nothing, "{puts:?}");
        let source = "/var/a".to_string();
        assert_eq!(
            puts[8],
            Puts::Again {
                source,
                whole: false
            }
        );
        let of_a_disk = puts.iter().filter(|puts| **puts == Puts::Disk).count();
        assert_eq!(of_a_disk, 8, "{puts:?}");
        let later: Vec<&str> = lines
            .iter()
            .filter(|line| !line.at_boot())
            .map(|line| line.at.as_str())
            .collect();
        assert_eq!(later, ["/mnt/usb"]);
    }

    #[test]
    fn units_and_scripts_put_things_in_their_places_too() {
        let dir = Dir::new("units");
        let units = "usr/lib/systemd/system";
        dir.says(&format!("{units}/basic.target"), "[Unit]\n");
        let wants = "[Unit]\nWants=etc.mount\n";
        dir.says(&format!("{units}/default.target"), wants);
        let unit = "[Mount]\nWhat=/var/site/etc\nWhere=/etc\nOptions=bind\n";
        dir.says("etc/systemd/system/etc.mount", unit);
        dir.says("etc/fstab", "o /srv overlay lowerdir=/a:/b,upperdir=/c\n");
        let all = sysemble_audit::mounts_at_boot(&dir.0);
        let lines: Vec<Line> = all.into_iter().map(Line::from).collect();
        let of = |at: &str| lines.iter().find(|line| line.at == at).unwrap();
        let source = "/var/site/etc".to_string();
        let whole = false;
        assert_eq!(of("/etc").puts(), Puts::Again { source, whole });
        assert_eq!(
            of("/etc").by.as_deref(),
            Some("/etc/systemd/system/etc.mount")
        );
        assert_eq!(of("/etc").kind, "auto");
        let layers = ["/c", "/a", "/b"].map(str::to_string);
        assert_eq!(of("/srv").puts(), Puts::Layers(layers.to_vec()));
        assert_eq!(of("/srv").by, None);
    }

    #[test]
    fn the_systems_name_of_its_disk_comes_from_its_own_lines() {
        let name = |text: &str| own_disk(&parse(text)).map(str::to_string);
        assert_eq!(
            name("/dev/sdb1 /mnt ext4\n/dev/nvme0n1p2 / ext4\n").as_deref(),
            Some("nvme0n1")
        );
        assert_eq!(
            name("UUID=1 / ext4\n/dev/mmcblk0p1 /boot vfat\n").as_deref(),
            Some("mmcblk0")
        );
        assert_eq!(
            name("UUID=1 / ext4\n/dev/sda1 /a ext4\n/dev/sdb1 /b ext4\n"),
            None
        );
        assert_eq!(
            name("/dev/mapper/vg-root / ext4\n/dev/dm-0 /x ext4\n"),
            None
        );
    }
}
