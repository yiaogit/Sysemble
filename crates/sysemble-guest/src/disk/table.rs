//! The partition table of a disk, read from its bytes: GPT, MBR with extended
//! partitions, or none.
//!
//! The disk comes from somebody else. Every number on it is held against the
//! size of the disk before it is used, and what does not fit is left out and
//! said, not guessed at.

use std::collections::BTreeSet;
use std::io;

/// Entries of a GUID partition table that are read, at most. It has 128.
const GPT_ENTRIES_MAX: u32 = 1024;
/// Logical partitions that are followed, at most.
const LOGICAL_MAX: u32 = 128;
const MBR_SECTOR: u64 = 512;

/// Something with bytes at offsets: a block device, a file, a piece of memory.
pub trait Disk {
    fn bytes(&self) -> u64;
    /// Fill `buffer` from `at`, or fail.
    fn read_at(&self, buffer: &mut [u8], at: u64) -> io::Result<()>;
}

impl Disk for Vec<u8> {
    fn bytes(&self) -> u64 {
        self.len() as u64
    }

    fn read_at(&self, buffer: &mut [u8], at: u64) -> io::Result<()> {
        usize::try_from(at)
            .ok()
            .and_then(|at| self.get(at..at.checked_add(buffer.len())?))
            .map(|bytes| buffer.copy_from_slice(bytes))
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))
    }
}

/// One partition, in bytes from the start of the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    /// As Linux counts them: logical partitions from 5 on.
    pub number: u32,
    pub start: u64,
    pub bytes: u64,
    pub partuuid: Option<String>,
    pub partlabel: Option<String>,
    /// What a GUID partition table says that it is for.
    pub purpose: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// `gpt` or `mbr`.
    pub kind: &'static str,
    pub slices: Vec<Slice>,
    /// What is wrong with it, for the report.
    pub limits: Vec<String>,
}

/// The table on `disk`; `None` when there is none.
pub fn read(disk: &dyn Disk) -> Result<Option<Table>, String> {
    let mut first = [0u8; 512];
    if disk.bytes() < 512 {
        return Ok(None);
    }
    disk.read_at(&mut first, 0)
        .map_err(|error| format!("the disk cannot be read: {error}"))?;
    if let Some(table) = gpt(disk)? {
        return Ok(Some(checked(table)));
    }
    if first[510..] != [0x55, 0xAA] || !entries_make_sense(&first) {
        return Ok(None);
    }
    if entries_of(&first).iter().any(|entry| entry.kind == 0xEE) {
        return Err(
            "the disk is marked as having a GUID partition table, and both copies of it are damaged or cut off"
                .to_string(),
        );
    }
    Ok(mbr(disk, &first).map(checked))
}

/// Say which partitions lie over each other.
fn checked(mut table: Table) -> Table {
    table.slices.sort_by_key(|slice| slice.number);
    let mut by_start: Vec<&Slice> = table.slices.iter().collect();
    by_start.sort_by_key(|slice| slice.start);
    let mut limits = Vec::new();
    for pair in by_start.windows(2) {
        if pair[0].start + pair[0].bytes > pair[1].start {
            limits.push(format!(
                "partitions {} and {} lie over each other",
                pair[0].number.min(pair[1].number),
                pair[0].number.max(pair[1].number)
            ));
        }
    }
    table.limits.extend(limits);
    table
}

fn number32(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32::from_le_bytes(
        bytes[at..at + 4].try_into().expect("four bytes"),
    ))
}

fn number64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

// ---- GUID partition table ------------------------------------------------

fn gpt(disk: &dyn Disk) -> Result<Option<Table>, String> {
    for sector in [512u64, 4096] {
        let sectors = disk.bytes() / sector;
        if sectors < 4 {
            continue;
        }
        if let Some(table) = gpt_at(disk, sector, 1) {
            return Ok(Some(table));
        }
        if let Some(mut table) = gpt_at(disk, sector, sectors - 1) {
            table.limits.insert(
                0,
                "the partition table at the start of the disk is damaged; the copy at its end was used"
                    .to_string(),
            );
            return Ok(Some(table));
        }
    }
    Ok(None)
}

/// The table whose header is in sector `at`, when it is whole.
fn gpt_at(disk: &dyn Disk, sector: u64, at: u64) -> Option<Table> {
    let mut header = vec![0u8; sector as usize];
    disk.read_at(&mut header, at * sector).ok()?;
    if &header[..8] != b"EFI PART" {
        return None;
    }
    let length = number32(&header, 12) as usize;
    if !(92..=header.len()).contains(&length) || number64(&header, 24) != at {
        return None;
    }
    let sum = number32(&header, 16) as u32;
    header[16..20].fill(0);
    if crc32(&header[..length]) != sum {
        return None;
    }
    let (first, count, size) = (
        number64(&header, 72),
        number32(&header, 80) as u32,
        number32(&header, 84),
    );
    if count > GPT_ENTRIES_MAX || !(128..=4096).contains(&size) || size % 8 != 0 {
        return None;
    }
    let length = u64::from(count) * size;
    let from = first.checked_mul(sector)?;
    if from.checked_add(length)? > disk.bytes() {
        return None;
    }
    let mut entries = vec![0u8; length as usize];
    disk.read_at(&mut entries, from).ok()?;
    if crc32(&entries) != number32(&header, 88) as u32 {
        return None;
    }

    let mut table = Table {
        kind: "gpt",
        slices: Vec::new(),
        limits: Vec::new(),
    };
    for (index, entry) in entries.chunks_exact(size as usize).enumerate() {
        if entry[..16] == [0; 16] {
            continue;
        }
        let number = index as u32 + 1;
        let (first, last) = (number64(entry, 32), number64(entry, 40));
        let slice = last
            .checked_sub(first)
            .and_then(|length| length.checked_add(1)?.checked_mul(sector))
            .zip(first.checked_mul(sector));
        match slice {
            Some((bytes, start)) if inside(start, bytes, disk) => table.slices.push(Slice {
                number,
                start,
                bytes,
                partuuid: Some(guid(&entry[16..32])),
                partlabel: utf16(&entry[56..128]),
                purpose: Some(guid(&entry[..16])),
            }),
            _ => table.limits.push(outside(number)),
        }
    }
    Some(table)
}

fn inside(start: u64, bytes: u64, disk: &dyn Disk) -> bool {
    bytes > 0
        && start
            .checked_add(bytes)
            .is_some_and(|end| end <= disk.bytes())
}

fn outside(number: u32) -> String {
    format!("partition {number} does not lie on the disk (is the image cut short?); it was not looked at")
}

/// A GUID as everybody writes it: its first three parts are little-endian.
fn guid(bytes: &[u8]) -> String {
    let hex = |part: &[u8]| crate::util::hex(part);
    let turned = |part: &[u8]| hex(&part.iter().rev().copied().collect::<Vec<u8>>());
    format!(
        "{}-{}-{}-{}-{}",
        turned(&bytes[..4]),
        turned(&bytes[4..6]),
        turned(&bytes[6..8]),
        hex(&bytes[8..10]),
        hex(&bytes[10..16])
    )
}

/// Little-endian UTF-16 up to its first zero.
pub fn utf16(bytes: &[u8]) -> Option<String> {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    let text = String::from_utf16_lossy(&units);
    (!text.is_empty()).then_some(text)
}

/// The checksum of a GUID partition table (CRC-32 as in zlib).
fn crc32(bytes: &[u8]) -> u32 {
    let mut sum = u32::MAX;
    for byte in bytes {
        sum ^= u32::from(*byte);
        for _ in 0..8 {
            sum = (sum >> 1) ^ (0xEDB8_8320 & (sum & 1).wrapping_neg());
        }
    }
    !sum
}

// ---- MBR -------------------------------------------------------------------

struct Entry {
    kind: u8,
    start: u64,
    sectors: u64,
}

impl Entry {
    fn extended(&self) -> bool {
        matches!(self.kind, 0x05 | 0x0F | 0x85)
    }
}

fn entries_of(sector: &[u8; 512]) -> Vec<Entry> {
    (0..4)
        .map(|index| {
            let at = 446 + index * 16;
            Entry {
                kind: sector[at + 4],
                start: number32(sector, at + 8),
                sectors: number32(sector, at + 12),
            }
        })
        .collect()
}

/// A boot sector of a file system has the same two bytes at its end, and
/// program code where the entries are.
fn entries_make_sense(sector: &[u8; 512]) -> bool {
    let flags = (0..4).all(|index| matches!(sector[446 + index * 16], 0x00 | 0x80));
    flags
        && entries_of(sector)
            .iter()
            .any(|entry| entry.kind != 0 && entry.start > 0 && entry.sectors > 0)
}

fn mbr(disk: &dyn Disk, first: &[u8; 512]) -> Option<Table> {
    let mut table = Table {
        kind: "mbr",
        slices: Vec::new(),
        limits: Vec::new(),
    };
    let signature = number32(first, 440);
    let add = |table: &mut Table, number: u32, start: u64, sectors: u64| {
        // Both come from 32-bit numbers: the products fit.
        let (start, bytes) = (start * MBR_SECTOR, sectors * MBR_SECTOR);
        if inside(start, bytes, disk) {
            table.slices.push(Slice {
                number,
                start,
                bytes,
                partuuid: (signature != 0).then(|| format!("{signature:08x}-{number:02x}")),
                purpose: None,
                partlabel: None,
            });
        } else {
            table.limits.push(outside(number));
        }
    };
    let mut extended = None;
    for (index, entry) in entries_of(first).iter().enumerate() {
        if entry.kind == 0 || entry.sectors == 0 {
            continue;
        }
        if entry.extended() {
            extended = extended.or(Some((entry.start, entry.sectors)));
        } else {
            add(&mut table, index as u32 + 1, entry.start, entry.sectors);
        }
    }

    // Each logical partition has a table of its own in front of it, whose
    // second entry says where the next one is.
    let (outer, room) = extended.unwrap_or((0, 0));
    let (mut next, mut number) = (extended.map(|_| 0u64), 5u32);
    let mut seen = BTreeSet::new();
    while let Some(offset) = next.take() {
        let at = outer + offset;
        let broken = if !seen.insert(offset) {
            "goes round in a circle"
        } else if offset >= room || number - 5 >= LOGICAL_MAX {
            "leads out of the extended partition"
        } else {
            let mut sector = [0u8; 512];
            let read = disk.read_at(&mut sector, at * MBR_SECTOR);
            if read.is_ok() && sector[510..] == [0x55, 0xAA] {
                let entries = entries_of(&sector);
                if entries[0].kind != 0 && entries[0].sectors > 0 && !entries[0].extended() {
                    add(
                        &mut table,
                        number,
                        at + entries[0].start,
                        entries[0].sectors,
                    );
                    number += 1;
                }
                next = entries
                    .get(1)
                    .filter(|entry| entry.extended() && entry.sectors > 0)
                    .map(|entry| entry.start);
                continue;
            }
            "is cut off"
        };
        table.limits.push(format!(
            "the list of logical partitions {broken} after partition {}; others may be missing",
            number - 1
        ));
    }
    (!table.slices.is_empty() || !table.limits.is_empty()).then_some(table)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    /// A disk with a GUID partition table of these partitions, in sectors:
    /// number, first, last, name.
    pub fn gpt_disk(bytes: u64, partitions: &[(u32, u64, u64, &str)]) -> Vec<u8> {
        let mut disk = vec![0u8; bytes as usize];
        let sectors = bytes / 512;
        // The protective MBR.
        disk[446 + 4] = 0xEE;
        disk[446 + 8..446 + 12].copy_from_slice(&1u32.to_le_bytes());
        disk[446 + 12..446 + 16].copy_from_slice(&(sectors as u32 - 1).to_le_bytes());
        disk[510..512].copy_from_slice(&[0x55, 0xAA]);
        let mut entries = vec![0u8; 128 * 128];
        for (number, first, last, name) in partitions {
            let entry = &mut entries[(*number as usize - 1) * 128..][..128];
            entry[..16].fill(0x11);
            entry[16..32].copy_from_slice(&[
                0x33,
                0x22,
                0x11,
                0x00,
                0x55,
                0x44,
                0x77,
                0x66,
                0x88,
                0x99,
                0xAA,
                0xBB,
                0xCC,
                0xDD,
                0xEE,
                *number as u8,
            ]);
            entry[32..40].copy_from_slice(&first.to_le_bytes());
            entry[40..48].copy_from_slice(&last.to_le_bytes());
            for (index, unit) in name.encode_utf16().enumerate() {
                entry[56 + index * 2..58 + index * 2].copy_from_slice(&unit.to_le_bytes());
            }
        }
        for (header_at, entries_at) in [(1, 2), (sectors - 1, sectors - 33)] {
            let mut header = vec![0u8; 512];
            header[..8].copy_from_slice(b"EFI PART");
            header[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
            header[12..16].copy_from_slice(&92u32.to_le_bytes());
            header[24..32].copy_from_slice(&header_at.to_le_bytes());
            header[72..80].copy_from_slice(&entries_at.to_le_bytes());
            header[80..84].copy_from_slice(&128u32.to_le_bytes());
            header[84..88].copy_from_slice(&128u32.to_le_bytes());
            header[88..92].copy_from_slice(&crc32(&entries).to_le_bytes());
            let sum = crc32(&header[..92]);
            header[16..20].copy_from_slice(&sum.to_le_bytes());
            disk[header_at as usize * 512..][..512].copy_from_slice(&header);
            disk[entries_at as usize * 512..][..entries.len()].copy_from_slice(&entries);
        }
        disk
    }

    /// Write a partition table sector: kind, start, sectors of each entry.
    fn mbr_sector(disk: &mut [u8], at: u64, entries: &[(u8, u32, u32)]) {
        let sector = &mut disk[at as usize * 512..][..512];
        for (index, (kind, start, sectors)) in entries.iter().enumerate() {
            let entry = &mut sector[446 + index * 16..][..16];
            entry[4] = *kind;
            entry[8..12].copy_from_slice(&start.to_le_bytes());
            entry[12..16].copy_from_slice(&sectors.to_le_bytes());
        }
        sector[510..512].copy_from_slice(&[0x55, 0xAA]);
    }

    fn numbers(table: &Table) -> Vec<(u32, u64, u64)> {
        table
            .slices
            .iter()
            .map(|slice| (slice.number, slice.start / 512, slice.bytes / 512))
            .collect()
    }

    #[test]
    fn the_checksum_is_the_usual_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn a_guid_table_is_read_with_names_and_identifiers() {
        let disk = gpt_disk(
            8 * MIB,
            &[(1, 2048, 4095, "boot"), (3, 4096, 8191, "système")],
        );
        let table = read(&disk).unwrap().unwrap();
        assert_eq!(table.kind, "gpt");
        assert_eq!(numbers(&table), [(1, 2048, 2048), (3, 4096, 4096)]);
        assert_eq!(table.limits, Vec::<String>::new());
        assert_eq!(table.slices[1].partlabel.as_deref(), Some("système"));
        assert_eq!(
            table.slices[0].partuuid.as_deref(),
            Some("00112233-4455-6677-8899-aabbccddee01")
        );
    }

    #[test]
    fn the_copy_at_the_end_stands_in_and_two_broken_ones_are_an_error() {
        let mut disk = gpt_disk(8 * MIB, &[(1, 2048, 4095, "a")]);
        disk[512 + 60] ^= 1;
        let table = read(&disk).unwrap().unwrap();
        assert_eq!(numbers(&table), [(1, 2048, 2048)]);
        assert!(table.limits[0].contains("copy at its end"), "{table:?}");
        let end = disk.len();
        disk[end - 512 + 60] ^= 1;
        assert!(read(&disk).unwrap_err().contains("both copies"));
        // An image that lost its end still has its first table, and says
        // which partition went with the end.
        let mut disk = gpt_disk(8 * MIB, &[(1, 2048, 4095, "a"), (2, 4096, 16000, "b")]);
        disk.truncate(4 * MIB as usize);
        let table = read(&disk).unwrap().unwrap();
        assert_eq!(numbers(&table), [(1, 2048, 2048)]);
        assert!(table.limits[0].contains("partition 2 does not lie on the disk"));
    }

    #[test]
    fn numbers_that_make_no_sense_are_left_out_and_said() {
        let disk = gpt_disk(
            8 * MIB,
            &[
                (1, 2048, 6000, "over"),
                (2, 4096, 8191, "lap"),
                (4, 9000, 8999 - 1, "backwards"),
                (5, u64::MAX - 1, u64::MAX, "far"),
                (6, 0, u64::MAX, "all"),
            ],
        );
        let table = read(&disk).unwrap().unwrap();
        assert_eq!(numbers(&table), [(1, 2048, 3953), (2, 4096, 4096)]);
        let said = table.limits.join("; ");
        for part in [
            "partition 4 does",
            "partition 5 does",
            "partition 6 does",
            "partitions 1 and 2 lie over each other",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
    }

    #[test]
    fn an_mbr_with_logical_partitions_is_counted_as_linux_does() {
        let mut disk = vec![0u8; 8 * MIB as usize];
        disk[440..444].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
        mbr_sector(
            &mut disk,
            0,
            &[
                (0x83, 2048, 1024),
                (0x05, 4096, 8192),
                (0, 0, 0),
                (0x0C, 12288, 1024),
            ],
        );
        // Each points at its own partition from itself and at the next table
        // from the start of the extended partition.
        mbr_sector(&mut disk, 4096, &[(0x83, 63, 1000), (0x05, 2048, 2048)]);
        mbr_sector(&mut disk, 6144, &[(0x82, 63, 1500), (0, 0, 0)]);
        let table = read(&disk).unwrap().unwrap();
        assert_eq!(table.kind, "mbr");
        assert_eq!(
            numbers(&table),
            [
                (1, 2048, 1024),
                (4, 12288, 1024),
                (5, 4159, 1000),
                (6, 6207, 1500)
            ]
        );
        assert_eq!(table.limits, Vec::<String>::new());
        assert_eq!(table.slices[2].partuuid.as_deref(), Some("deadbeef-05"));
    }

    #[test]
    fn a_circle_of_extended_partitions_ends() {
        for (next, said) in [(0, "circle"), (9000, "leads out"), (4096, "cut off")] {
            let mut disk = vec![0u8; 8 * MIB as usize];
            mbr_sector(&mut disk, 0, &[(0x83, 2048, 1024), (0x0F, 4096, 8192)]);
            mbr_sector(&mut disk, 4096, &[(0x83, 63, 1000), (0x05, next, 2048)]);
            let table = read(&disk).unwrap().unwrap();
            assert_eq!(
                numbers(&table),
                [(1, 2048, 1024), (5, 4159, 1000)],
                "{said}"
            );
            assert!(table.limits.join(" ").contains(said), "{:?}", table.limits);
        }
    }

    #[test]
    fn what_is_no_table_is_none() {
        assert_eq!(read(&vec![0u8; 100]).unwrap(), None);
        assert_eq!(read(&vec![0u8; MIB as usize]).unwrap(), None);
        // The end mark alone, as on a file system one can start from.
        let mut disk = vec![0u8; MIB as usize];
        disk[510..512].copy_from_slice(&[0x55, 0xAA]);
        assert_eq!(read(&disk).unwrap(), None);
        // Program code where the entries would be.
        for (index, byte) in disk[446..510].iter_mut().enumerate() {
            *byte = 0x31 + index as u8;
        }
        assert_eq!(read(&disk).unwrap(), None);
        // A table whose only partition lies elsewhere says so.
        let mut disk = vec![0u8; MIB as usize];
        mbr_sector(&mut disk, 0, &[(0x83, u32::MAX, u32::MAX)]);
        let table = read(&disk).unwrap().unwrap();
        assert!(table.slices.is_empty() && table.limits.len() == 1);
    }
}
