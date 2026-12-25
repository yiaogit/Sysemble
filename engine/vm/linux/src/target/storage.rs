//! The disks a target may have beside its main one (design 0031 §7): what
//! `--data-disk`, `--disc`, `--usb-disk` and `--usb-disk-ro` say, what is
//! refused, and what QEMU makes of them, in the order the guest is given them.

use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::error::HelperError;
use crate::qemu::with;
use crate::sys::os;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A disk like the main one: `/dev/vdb` onwards.
    Data,
    /// The installation disc.
    Disc,
    /// The image of a USB stick, and one the guest cannot write to.
    Stick,
    ReadOnlyStick,
}

pub const KINDS: [Kind; 4] = [Kind::Data, Kind::Disc, Kind::Stick, Kind::ReadOnlyStick];

impl Kind {
    pub fn option(self) -> &'static str {
        match self {
            Self::Data => "--data-disk",
            Self::Disc => "--disc",
            Self::Stick => "--usb-disk",
            Self::ReadOnlyStick => "--usb-disk-ro",
        }
    }

    /// The data disks come first, so that they follow `/dev/vda` whatever else
    /// there is, then the disc, then the sticks, which are one kind here.
    fn rank(self) -> u8 {
        match self {
            Self::Data => 0,
            Self::Disc => 1,
            Self::Stick | Self::ReadOnlyStick => 2,
        }
    }

    fn read_only(self) -> bool {
        matches!(self, Self::Disc | Self::ReadOnlyStick)
    }
}

/// A raw image, by its absolute path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    pub kind: Kind,
    pub path: PathBuf,
}

/// In the guest's order; those of one kind stay as they were given.
pub fn in_order(mut given: Vec<Disk>) -> Result<Vec<Disk>, HelperError> {
    if given.iter().filter(|disk| disk.kind == Kind::Disc).count() > 1 {
        return Err(HelperError::usage(
            "--disc may be given only once: there is one installation disc",
        ));
    }
    given.sort_by_key(|disk| disk.kind.rank());
    Ok(given)
}

/// Refuse what cannot be attached, before anything is made: a file that is not
/// there, is no plain one or has a length no disk has, and one file twice, the
/// main disk's too. Links are followed, so two names of a file are one file.
pub fn check(main: &Path, disks: &[Disk]) -> Result<(), HelperError> {
    let mut seen: Vec<(&str, (u64, u64))> = Vec::new();
    if let Ok(found) = std::fs::metadata(main) {
        seen.push(("--disk", (found.dev(), found.ino())));
    }
    for Disk { kind, path } in disks {
        let (option, name) = (kind.option(), path.display());
        let found = std::fs::metadata(path)
            .ok()
            .filter(|found| found.is_file())
            .ok_or_else(|| HelperError::paths(format!("{option} is not a regular file: {name}")))?;
        if found.len() == 0 || found.len() % 512 != 0 {
            return Err(HelperError::paths(format!(
                "{option} is not a raw image, its length of {} bytes is not a positive multiple \
                 of 512: {name}",
                found.len()
            )));
        }
        let file = (found.dev(), found.ino());
        if let Some((other, _)) = seen.iter().find(|(_, known)| *known == file) {
            return Err(HelperError::usage(format!(
                "the file of {option} is given already, as {other}: {name}"
            )));
        }
        seen.push((option, file));
    }
    Ok(())
}

/// For a machine that has a USB controller `usb`. The disc is a CD-ROM drive on
/// USB: a disc that was not also made to be written to a stick starts from
/// nothing else.
pub fn qemu_arguments(disks: &[Disk]) -> Vec<OsString> {
    let mut line = Vec::new();
    for (index, Disk { kind, path }) in disks.iter().enumerate() {
        let node = format!("disk{}", index + 1);
        let read_only = if kind.read_only() { "on" } else { "off" };
        line.push(os("-blockdev"));
        line.push(with(
            &format!(
                "driver=raw,node-name={node},read-only={read_only},file.driver=file,file.filename="
            ),
            path.as_os_str(),
        ));
        let devices = match kind {
            Kind::Data => vec![format!("virtio-blk-pci,drive={node}")],
            Kind::Disc => vec![
                "usb-bot,id=disc,bus=usb.0".to_owned(),
                format!("scsi-cd,bus=disc.0,scsi-id=0,lun=0,drive={node}"),
            ],
            Kind::Stick | Kind::ReadOnlyStick => {
                vec![format!("usb-storage,bus=usb.0,drive={node}")]
            }
        };
        for device in devices {
            line.extend([os("-device"), os(device)]);
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::tests::TempDir;

    fn disk(kind: Kind, path: impl Into<PathBuf>) -> Disk {
        Disk {
            kind,
            path: path.into(),
        }
    }

    #[test]
    fn the_guests_order_is_not_that_of_the_command_line() {
        let given = vec![
            disk(Kind::ReadOnlyStick, "/s1"),
            disk(Kind::Disc, "/disc"),
            disk(Kind::Data, "/a"),
            disk(Kind::Stick, "/s2"),
            disk(Kind::Data, "/b"),
        ];
        let names: Vec<_> = in_order(given)
            .expect("one disc")
            .into_iter()
            .map(|disk| disk.path)
            .collect();
        assert_eq!(
            names,
            ["/a", "/b", "/disc", "/s1", "/s2"].map(PathBuf::from)
        );
        let error =
            in_order(vec![disk(Kind::Disc, "/a"), disk(Kind::Disc, "/b")]).expect_err("two discs");
        assert_eq!(error.code, 2);
    }

    #[test]
    fn what_is_no_disk_is_refused_and_so_is_one_file_twice() {
        let directory = TempDir::new("storage");
        let file = |name: &str, bytes: u64| {
            let path = directory.0.join(name);
            let made = std::fs::File::create(&path).expect("a file");
            made.set_len(bytes).expect("its length");
            path
        };
        let (main, data, empty, odd) = (
            file("main", 512),
            file("data", 1024),
            file("empty", 0),
            file("odd", 513),
        );
        let link = directory.0.join("link");
        std::os::unix::fs::symlink(&data, &link).expect("a link");
        let refused = |disks: &[Disk]| {
            let error = check(&main, disks).expect_err("a refusal");
            (error.code, error.to_string())
        };
        check(&main, &[disk(Kind::Disc, &data)]).expect("a disc");
        check(&main, &[disk(Kind::Data, &link)]).expect("by way of a link");
        for path in [&empty, &odd, &directory.0, &directory.0.join("missing")] {
            let (code, said) = refused(&[disk(Kind::Stick, path)]);
            assert_eq!(code, 3, "{said}");
            assert!(said.starts_with("--usb-disk is not a "), "{said}");
        }
        let (code, said) = refused(&[disk(Kind::Data, &data), disk(Kind::Disc, &link)]);
        assert_eq!(code, 2);
        assert!(
            said.contains("the file of --disc is given already, as --data-disk"),
            "{said}"
        );
        let (code, said) = refused(&[disk(Kind::ReadOnlyStick, &main)]);
        assert_eq!(code, 2);
        assert!(said.contains("as --disk: "), "{said}");
    }

    #[test]
    fn each_kind_has_its_device() {
        let disks = KINDS.map(|kind| disk(kind, "/a,b"));
        let line = qemu_arguments(&disks).join(std::ffi::OsStr::new(" "));
        let node = |number: u8, read_only: &str| {
            format!(
                "-blockdev driver=raw,node-name=disk{number},read-only={read_only},\
                 file.driver=file,file.filename=/a,,b"
            )
        };
        assert_eq!(
            line.to_str().expect("text"),
            format!(
                "{} -device virtio-blk-pci,drive=disk1 \
                 {} -device usb-bot,id=disc,bus=usb.0 \
                 -device scsi-cd,bus=disc.0,scsi-id=0,lun=0,drive=disk2 \
                 {} -device usb-storage,bus=usb.0,drive=disk3 \
                 {} -device usb-storage,bus=usb.0,drive=disk4",
                node(1, "off"),
                node(2, "on"),
                node(3, "off"),
                node(4, "on")
            )
        );
        assert!(qemu_arguments(&[]).is_empty());
    }
}
