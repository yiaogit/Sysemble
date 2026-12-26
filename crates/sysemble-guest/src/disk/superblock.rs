//! What is on a partition, by the marks everything leaves at its start: which
//! file system, how an fstab can call it, and whether it was left in the
//! middle of something.

use super::table::{utf16, Disk};

/// The last mark that is looked for ends here (btrfs: 64 KiB and its label).
const HEAD_BYTES: u64 = 0x1_0000 + 0x300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// As the kernel calls its driver; for what is no file system, a name a
    /// person knows.
    pub kind: &'static str,
    /// Not swap space, nor something around a file system.
    pub filesystem: bool,
    pub uuid: Option<String>,
    pub label: Option<String>,
    /// Its journal holds writes that are not in their place yet.
    pub unclean: bool,
}

/// What `bytes` bytes of `disk` from `start` on hold.
pub fn identify(disk: &dyn Disk, start: u64, bytes: u64) -> Option<Found> {
    let mut head = vec![0u8; bytes.min(HEAD_BYTES) as usize];
    disk.read_at(&mut head, start).ok()?;
    by_marks(&Head(head))
}

struct Head(Vec<u8>);

impl Head {
    fn has(&self, at: usize, mark: &[u8]) -> bool {
        self.0.get(at..at + mark.len()) == Some(mark)
    }

    fn part(&self, at: usize, length: usize) -> &[u8] {
        self.0.get(at..at + length).unwrap_or_default()
    }

    fn uuid(&self, at: usize) -> Option<String> {
        let bytes = self.part(at, 16);
        if bytes.iter().all(|byte| *byte == 0) {
            return None;
        }
        let hex = crate::util::hex(bytes);
        let parts = [
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..],
        ];
        Some(parts.join("-"))
    }

    /// Text up to its first zero, without the blanks some fill it up with.
    fn text(&self, at: usize, length: usize) -> Option<String> {
        let bytes = self.part(at, length);
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        let text = String::from_utf8_lossy(&bytes[..end])
            .trim_end()
            .to_string();
        (!text.is_empty()).then_some(text)
    }

    fn serial(&self, at: usize) -> Option<String> {
        let bytes: [u8; 4] = self.part(at, 4).try_into().ok()?;
        let hex = format!("{:08X}", u32::from_le_bytes(bytes));
        Some(format!("{}-{}", &hex[..4], &hex[4..]))
    }
}

fn by_marks(head: &Head) -> Option<Found> {
    let filesystem = |kind, uuid, label, unclean| {
        Some(Found {
            kind,
            filesystem: true,
            uuid,
            label,
            unclean,
        })
    };
    let other = |kind, uuid, label| {
        Some(Found {
            kind,
            filesystem: false,
            uuid,
            label,
            unclean: false,
        })
    };
    // What is around a file system comes first: under it another one's marks
    // may still be there.
    if head.has(0, b"LUKS\xBA\xBE") {
        let label = head.has(6, &[0, 2]).then(|| head.text(24, 48)).flatten();
        return other("LUKS", head.text(168, 40), label);
    }
    if (0..4).any(|sector| head.has(sector * 512, b"LABELONE")) {
        return other("LVM", None, None);
    }
    if [0, 4096]
        .iter()
        .any(|at| head.has(*at, b"\xFC\x4E\x2B\xA9"))
    {
        return other("RAID", None, None);
    }
    if [4096, 16384, 65536]
        .iter()
        .any(|page| head.has(page - 10, b"SWAPSPACE2"))
    {
        return other("swap", head.uuid(1036), head.text(1052, 16));
    }
    if head.has(0x1_0040, b"_BHRfS_M") {
        let log = head.part(0x1_0060, 8).iter().any(|byte| *byte != 0);
        return filesystem("btrfs", head.uuid(0x1_0020), head.text(0x1_012B, 256), log);
    }
    if head.has(0, b"XFSB") {
        return filesystem("xfs", head.uuid(32), head.text(108, 12), false);
    }
    if head.has(0, b"hsqs") {
        return filesystem("squashfs", None, None, false);
    }
    if head.has(1024, &0xE0F5_E1E2u32.to_le_bytes()) {
        return filesystem("erofs", head.uuid(1072), head.text(1088, 16), false);
    }
    if head.has(1024, &0xF2F5_2010u32.to_le_bytes()) {
        return filesystem("f2fs", head.uuid(1132), utf16(head.part(1148, 1024)), false);
    }
    // ext2 and ext3 as well: the ext4 driver reads all three.
    if head.has(1080, b"\x53\xEF") {
        let needs = head.part(1024 + 96, 1).first().copied().unwrap_or(0);
        if needs & 8 != 0 {
            return other(
                "journal of another ext4",
                head.uuid(1128),
                head.text(1144, 16),
            );
        }
        return filesystem("ext4", head.uuid(1128), head.text(1144, 16), needs & 4 != 0);
    }
    if head.has(3, b"EXFAT   ") {
        return filesystem("exfat", head.serial(100), None, false);
    }
    if head.has(3, b"NTFS    ") {
        return filesystem("ntfs3", None, None, false);
    }
    if head.has(510, &[0x55, 0xAA]) {
        let label = |at| head.text(at, 11).filter(|label| label != "NO NAME");
        if head.has(0x52, b"FAT32") {
            return filesystem("vfat", head.serial(0x43), label(0x47), false);
        }
        if head.has(0x36, b"FAT") {
            return filesystem("vfat", head.serial(0x27), label(0x2B), false);
        }
    }
    if head.has(0x8001, b"CD001") {
        return filesystem("iso9660", None, head.text(0x8028, 32), false);
    }
    None
}

/// What a file that is no raw disk is instead, and what to do with it.
pub fn foreign(disk: &dyn Disk) -> Option<&'static str> {
    const OTHER: &str = "this is a virtual machine's disk in a format of its own, not a raw disk: convert it with `qemu-img convert -O raw`";
    const PACKED: &str = "this is a packed file, not a raw disk: unpack it first";
    const MARKS: &[(usize, &[u8], &str)] = &[
        (
            0,
            b"QFI\xFB",
            "this is a qcow2 image, not a raw disk: convert it with `qemu-img convert -O raw`",
        ),
        (0, b"KDMV", OTHER),
        (0, b"# Disk DescriptorFile", OTHER),
        (0, b"vhdxfile", OTHER),
        (64, b"\x7F\x10\xDA\xBE", OTHER),
        (0, b"\x1F\x8B", PACKED),
        (0, b"\xFD7zXZ\0", PACKED),
        (0, b"\x28\xB5\x2F\xFD", PACKED),
        (0, b"BZh", PACKED),
        (0, b"PK\x03\x04", PACKED),
        (
            257,
            b"ustar",
            "this is a tar archive, not a disk: write it to a file system first",
        ),
    ];
    let mut head = vec![0u8; disk.bytes().min(1024) as usize];
    disk.read_at(&mut head, 0).ok()?;
    let head = Head(head);
    MARKS
        .iter()
        .find(|(at, mark, _)| head.has(*at, mark))
        .map(|(_, _, what)| *what)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(marks: &[(usize, &[u8])]) -> Vec<u8> {
        let mut disk = vec![0u8; 0x2_0000];
        for (at, bytes) in marks {
            disk[*at..*at + bytes.len()].copy_from_slice(bytes);
        }
        disk
    }

    fn found(marks: &[(usize, &[u8])]) -> Found {
        identify(&with(marks), 0, 0x2_0000).expect("something is known")
    }

    const UUID: &[u8] = b"\x00\x11\x22\x33\x44\x55\x66\x77\x88\x99\xAA\xBB\xCC\xDD\xEE\xFF";
    const WRITTEN: &str = "00112233-4455-6677-8899-aabbccddeeff";

    #[test]
    fn a_file_system_is_known_by_its_marks() {
        let ext4 = found(&[(1080, b"\x53\xEF"), (1128, UUID), (1144, b"root\0junk")]);
        assert_eq!((ext4.kind, ext4.unclean), ("ext4", false));
        assert_eq!(ext4.uuid.as_deref(), Some(WRITTEN));
        assert_eq!(ext4.label.as_deref(), Some("root"));
        assert!(found(&[(1080, b"\x53\xEF"), (1120, &[0x04])]).unclean);

        let fat = found(&[
            (510, &[0x55, 0xAA]),
            (0x52, b"FAT32   "),
            (0x43, &[0x78, 0x56, 0x34, 0x12]),
            (0x47, b"EFI        "),
        ]);
        assert_eq!(fat.kind, "vfat");
        assert_eq!(fat.uuid.as_deref(), Some("1234-5678"));
        assert_eq!(fat.label.as_deref(), Some("EFI"));
        let small = found(&[
            (510, &[0x55, 0xAA]),
            (0x36, b"FAT16   "),
            (0x2B, b"NO NAME    "),
        ]);
        assert_eq!((small.kind, small.label), ("vfat", None));

        for (marks, kind) in [
            (vec![(0, &b"XFSB"[..]), (32, UUID)], "xfs"),
            (vec![(0, &b"hsqs"[..])], "squashfs"),
            (
                vec![(1024, &b"\xE2\xE1\xF5\xE0"[..]), (1072, UUID)],
                "erofs",
            ),
            (vec![(1024, &b"\x10\x20\xF5\xF2"[..]), (1132, UUID)], "f2fs"),
            (
                vec![(0x1_0040, &b"_BHRfS_M"[..]), (0x1_0020, UUID)],
                "btrfs",
            ),
        ] {
            let found = found(&marks);
            assert_eq!((found.kind, found.filesystem), (kind, true));
            if kind != "squashfs" {
                assert_eq!(found.uuid.as_deref(), Some(WRITTEN), "{kind}");
            }
        }
    }

    #[test]
    fn what_is_around_a_file_system_is_not_taken_for_one() {
        for (marks, kind) in [
            (vec![(0, &b"LUKS\xBA\xBE"[..]), (1080, b"\x53\xEF")], "LUKS"),
            (vec![(512, &b"LABELONE"[..]), (1080, b"\x53\xEF")], "LVM"),
            (vec![(4096, &b"\xFC\x4E\x2B\xA9"[..])], "RAID"),
            (vec![(4086, &b"SWAPSPACE2"[..]), (1036, UUID)], "swap"),
        ] {
            let found = found(&marks);
            assert_eq!((found.kind, found.filesystem), (kind, false));
        }
        assert_eq!(identify(&vec![0u8; 0x2_0000], 0, 0x2_0000), None);
        // Shorter than what is looked at, and past the end.
        assert_eq!(identify(&vec![0u8; 100], 0, 100), None);
        assert_eq!(identify(&vec![0u8; 100], 50, 100), None);
    }

    #[test]
    fn another_kind_of_image_is_told_how_to_become_a_disk() {
        let said = foreign(&with(&[(0, b"QFI\xFB\0\0\0\x03")])).unwrap();
        assert!(said.contains("qcow2") && said.contains("qemu-img convert"));
        assert!(foreign(&with(&[(0, b"\x1F\x8B\x08")]))
            .unwrap()
            .contains("unpack"));
        assert_eq!(foreign(&with(&[(1080, b"\x53\xEF")])), None);
    }

    #[test]
    #[ignore = "needs mkfs.ext4, mkfs.vfat, mkswap and blkid, which not every machine has"]
    fn what_the_usual_programs_make_is_read_as_they_mean_it() {
        let dir = std::env::temp_dir().join(format!("sysemble-superblock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (program, options, kind) in [
            ("mkfs.ext4", vec!["-q", "-L", "some root"], "ext4"),
            ("mkfs.vfat", vec!["-F", "32", "-n", "SOME EFI"], "vfat"),
            ("mkfs.vfat", vec!["-F", "16", "-n", "OLD"], "vfat"),
            ("mkswap", vec!["-q", "-L", "swapped"], "swap"),
        ] {
            let file = dir.join("disk");
            std::fs::write(&file, vec![0u8; 64 << 20]).unwrap();
            let made = std::process::Command::new(program)
                .args(options)
                .arg(&file)
                .output()
                .unwrap();
            assert!(made.status.success(), "{program}: {made:?}");
            let bytes = std::fs::read(&file).unwrap();
            let found = identify(&bytes, 0, bytes.len() as u64).unwrap();
            let blkid = std::process::Command::new("blkid")
                .args(["-p", "-o", "export"])
                .arg(&file)
                .output()
                .unwrap();
            let blkid = String::from_utf8(blkid.stdout).unwrap();
            let field = |name: &str| {
                blkid
                    .lines()
                    .find_map(|line| line.strip_prefix(name))
                    .map(|value| value.replace('\\', ""))
            };
            assert_eq!(Some(kind.to_string()), field("TYPE="), "{blkid}");
            assert_eq!(found.kind, kind);
            assert_eq!(found.uuid, field("UUID="), "{blkid}");
            assert_eq!(found.label, field("LABEL="), "{blkid}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
