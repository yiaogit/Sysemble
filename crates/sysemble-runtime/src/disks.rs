//! Disk files on the person's side (design 0031 §5, §6): making an empty
//! one, growing one, whether there is room, and the digest of a large one.
//! Nothing here looks at what is on a disk.

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A GB in every size a request gives: 2^30 bytes.
pub const GB: u64 = 1024 * 1024 * 1024;

/// What must stay free on the volume after a disk has been written full.
pub const SPACE_MARGIN: u64 = crate::artifacts::SPACE_MARGIN;

const BLOCK: usize = 1024 * 1024;

/// Not enough room: what is wanted, and what there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoRoom {
    pub needed: u64,
    pub free: u64,
}

/// Whether `bytes` more, and the margin, fit where `dir` is. A disk file
/// has holes and takes no room at first; it is held to its whole length all
/// the same, so that a guest writing to it cannot fill the host's disk.
/// `free` replaces what the volume says (tests).
pub fn room_for(dir: &Path, bytes: u64, free: Option<u64>) -> Result<(), NoRoom> {
    let needed = bytes.saturating_add(SPACE_MARGIN);
    match free.or_else(|| crate::artifacts::free_bytes(dir)) {
        Some(free) if free < needed => Err(NoRoom { needed, free }),
        _ => Ok(()),
    }
}

/// Make an empty disk of `bytes` at `path`, for the owner only. Nothing may
/// be there yet, and nothing is left when it fails.
pub fn create_blank(path: &Path, bytes: u64) -> io::Result<()> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    let made = file.set_len(bytes).and_then(|()| file.sync_all());
    if made.is_err() {
        let _ = fs::remove_file(path);
    }
    made
}

/// Give the disk at `path` a new length. The caller has checked that it is
/// larger than the old one; what is added reads as zeros.
pub fn set_length(path: &Path, bytes: u64) -> io::Result<()> {
    let file = fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    file.set_len(bytes)?;
    file.sync_all()
}

/// Which file this is and whether it may have changed since: any write
/// moves at least the last of these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub dev: u64,
    pub ino: u64,
    pub bytes: u64,
    pub mtime_ns: i64,
    pub ctime_ns: i64,
}

impl Stamp {
    pub fn of(file: &File) -> io::Result<Self> {
        Ok(Self::from_metadata(&file.metadata()?))
    }

    pub fn from_metadata(metadata: &fs::Metadata) -> Self {
        let ns = |s: i64, ns: i64| s.saturating_mul(1_000_000_000).saturating_add(ns);
        Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
            bytes: metadata.len(),
            mtime_ns: ns(metadata.mtime(), metadata.mtime_nsec()),
            ctime_ns: ns(metadata.ctime(), metadata.ctime_nsec()),
        }
    }

    /// The same file, whatever became of its contents.
    pub fn same_file(&self, other: &Stamp) -> bool {
        (self.dev, self.ino) == (other.dev, other.ino)
    }
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The SHA-256 of the whole of `file`, in lowercase hexadecimal. Holes are
/// not read. `progress` is told how many bytes are done, once per block.
pub fn sha256_of(file: &File, progress: &mut dyn FnMut(u64)) -> io::Result<String> {
    let length = file.metadata()?.len();
    let mut hasher = Sha256::new();
    let mut block = vec![0u8; BLOCK];
    let zeros = vec![0u8; BLOCK];
    let mut done = 0u64;
    while done < length {
        let (start, stop) = match crate::artifacts::next_data(file, done, length) {
            Some(Some(stretch)) => stretch,
            Some(None) => (length, length),
            // The file system cannot say where the holes are.
            None => (done, length),
        };
        while done < start {
            let step = (start - done).min(BLOCK as u64);
            hasher.update(&zeros[..step as usize]);
            done += step;
            progress(done);
        }
        while done < stop {
            let want = (stop - done).min(BLOCK as u64) as usize;
            match file.read_at(&mut block[..want], done) {
                Ok(0) => {
                    return Err(io::Error::other(
                        "the file became shorter while it was read",
                    ))
                }
                Ok(read) => {
                    hasher.update(&block[..read]);
                    done += read as u64;
                    progress(done);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(hex(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir =
                std::env::temp_dir().join(format!("sysemble-disks-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_empty_disk_is_the_owners_takes_no_room_and_replaces_nothing() {
        let dir = Dir::new("blank");
        let path = dir.0.join("d.img");
        create_blank(&path, 8 * GB).unwrap();
        let metadata = fs::metadata(&path).unwrap();
        assert_eq!(metadata.len(), 8 * GB);
        assert_eq!(metadata.mode() & 0o777, 0o600);
        assert!(metadata.blocks() * 512 < 1024 * 1024);
        assert!(create_blank(&path, GB).is_err());
        assert_eq!(fs::metadata(&path).unwrap().len(), 8 * GB);
    }

    #[test]
    fn a_grown_disk_keeps_what_was_on_it_and_ends_in_zeros() {
        let dir = Dir::new("grow");
        let path = dir.0.join("d.img");
        fs::write(&path, b"guest").unwrap();
        set_length(&path, 4096).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..5], b"guest");
        assert_eq!(bytes.len(), 4096);
        assert!(bytes[5..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn the_room_is_the_whole_length_and_a_margin() {
        let dir = Dir::new("room");
        assert_eq!(room_for(&dir.0, GB, Some(2 * GB)), Ok(()));
        assert_eq!(
            room_for(&dir.0, GB, Some(2 * GB - 1)),
            Err(NoRoom {
                needed: 2 * GB,
                free: 2 * GB - 1
            })
        );
        // What the volume itself says.
        assert_eq!(room_for(&dir.0, 0, None), Ok(()));
        assert!(room_for(&dir.0, u64::MAX / 2, None).is_err());
    }

    #[test]
    fn the_digest_is_that_of_every_byte_holes_included() {
        let dir = Dir::new("digest");
        let path = dir.0.join("d.img");
        create_blank(&path, 5 * BLOCK as u64 + 17).unwrap();
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        file.write_at(b"in the middle", 3 * BLOCK as u64 + 5)
            .unwrap();
        let mut seen = Vec::new();
        let digest = sha256_of(&file, &mut |done| seen.push(done)).unwrap();
        assert_eq!(digest, hex(Sha256::digest(fs::read(&path).unwrap())));
        assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
        assert_eq!(seen.last(), Some(&(5 * BLOCK as u64 + 17)));
        // An empty file has a digest too.
        fs::write(&path, b"").unwrap();
        assert_eq!(
            sha256_of(&File::open(&path).unwrap(), &mut |_| {}).unwrap(),
            hex(Sha256::digest(b""))
        );
    }
}
