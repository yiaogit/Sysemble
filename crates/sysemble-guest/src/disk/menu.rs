//! Which root the boot loaders of a disk start when nobody chooses. A disk can
//! hold several systems, and the first one that is found need not be the one
//! that runs.

use std::collections::BTreeSet;

use sysemble_audit::{KernelLine, PartitionId};

use super::fstab;

/// A root on this disk that a boot loader starts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Starts {
    pub partition: u32,
    /// The options that name a part of its file system: `subvol=@`.
    pub options: Vec<String>,
    /// The file that says so.
    pub by: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Menu {
    /// No boot loader that is known here says which root the kernel takes.
    Silent,
    /// These may be the one; when it is certain there is only one.
    Starts(Vec<Starts>),
    /// It is certain, and it is on no partition of this disk.
    Elsewhere { root: String, by: String },
}

/// What the entries say that are started when nobody chooses, of all boot
/// loaders on the disk together.
pub fn read(lines: &[KernelLine], ids: &[PartitionId]) -> Menu {
    let mut found: Vec<Starts> = Vec::new();
    let mut elsewhere = None;
    let mut seen = BTreeSet::new();
    for line in lines.iter().filter(|line| line.default) {
        let Some(root) = &line.root else {
            continue;
        };
        let flags = line.root_flags.as_deref().unwrap_or_default().split(',');
        let options: Vec<String> = flags
            .filter(|flag| flag.starts_with("subvol=") || flag.starts_with("subvolid="))
            .map(str::to_string)
            .collect();
        match fstab::of_the_kernel(root, ids) {
            Some(partition) => {
                // Two loaders that start the same are as good as one.
                if seen.insert((partition, options.clone())) {
                    found.push(Starts {
                        partition,
                        options,
                        by: line.by.clone(),
                    });
                }
            }
            None if line.sure => elsewhere = Some((root.clone(), line.by.clone())),
            None => {}
        }
    }
    match (found.is_empty(), elsewhere) {
        (false, _) => Menu::Starts(found),
        (true, Some((root, by))) => Menu::Elsewhere { root, by },
        (true, None) => Menu::Silent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(number: u32, uuid: &str) -> PartitionId {
        PartitionId {
            number,
            uuid: Some(uuid.to_string()),
            label: Some(format!("label{number}")),
            partuuid: Some(format!("0fc6-0{number}")),
            partlabel: None,
        }
    }

    fn line(root: &str, flags: Option<&str>, default: bool, sure: bool) -> KernelLine {
        KernelLine {
            by: "/boot/grub/grub.cfg".to_string(),
            root: (!root.is_empty()).then(|| root.to_string()),
            root_flags: flags.map(str::to_string),
            default,
            sure,
            ..KernelLine::default()
        }
    }

    #[test]
    fn the_entry_that_starts_by_itself_names_the_root() {
        let ids = [id(1, "aa"), id(2, "bb"), id(5, "cc")];
        let one = |root: &str| match read(&[line(root, None, true, true)], &ids) {
            Menu::Starts(starts) => starts[0].partition,
            other => panic!("{root}: {other:?}"),
        };
        for root in [
            "UUID=bb",
            "LABEL=label2",
            "PARTUUID=0fc6-02",
            "PARTUUID=0FC6-02",
            "/dev/vda2",
            "/dev/nvme0n1p2",
            "PARTUUID=0fc6-01/PARTNROFF=1",
            "/dev/disk/by-uuid/bb",
        ] {
            assert_eq!(one(root), 2, "{root}");
        }
        // Others in the menu say nothing about what runs.
        let lines = [
            line("UUID=cc", Some("ro,subvol=@/a,x"), true, true),
            line("UUID=bb", None, false, false),
        ];
        let Menu::Starts(starts) = read(&lines, &ids) else {
            panic!("silent")
        };
        assert_eq!((starts.len(), starts[0].partition), (1, 5));
        assert_eq!(starts[0].options, ["subvol=@/a"]);
    }

    #[test]
    fn what_is_not_certain_is_told_apart() {
        let ids = [id(2, "bb"), id(5, "cc")];
        // Two halves of which one is started, and the same one twice.
        let halves = ["UUID=bb", "UUID=cc", "PARTUUID=0fc6-05"];
        let lines = halves.map(|root| line(root, None, true, false));
        let Menu::Starts(starts) = read(&lines, &ids) else {
            panic!("silent")
        };
        let partitions: Vec<u32> = starts.iter().map(|one| one.partition).collect();
        assert_eq!(partitions, [2, 5]);

        let sure = |root: &str| read(&[line(root, None, true, true)], &ids);
        assert!(matches!(
            sure("/dev/mapper/vg-root"),
            Menu::Elsewhere { .. }
        ));
        assert!(matches!(sure("UUID=dd"), Menu::Elsewhere { .. }));
        assert_eq!(sure(""), Menu::Silent);
        let unsure = [line("UUID=dd", None, true, false)];
        assert_eq!(read(&unsure, &ids), Menu::Silent);
        assert_eq!(read(&[], &ids), Menu::Silent);
    }
}
