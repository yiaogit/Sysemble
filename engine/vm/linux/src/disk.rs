//! The machine's own disk: a clone of the image's, made at the first start and
//! kept from then on (design 0037 §3.5).

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::error::HelperError;

/// How the disk came to be; `serve` puts it in the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// It was already there.
    Reused,
    /// It shares its blocks with the image.
    Reflinked,
    /// The file system cannot share blocks: `bytes` were copied, holes kept.
    Copied { bytes: u64 },
}

/// Make `disk` from `image` unless it exists. An interrupted attempt never
/// leaves a file under the final name.
pub fn prepare(image: &Path, disk: &Path) -> Result<Origin, HelperError> {
    prepare_with(image, disk, reflink)
}

fn prepare_with(
    image: &Path,
    disk: &Path,
    share_blocks: impl Fn(&File, &File) -> io::Result<()>,
) -> Result<Origin, HelperError> {
    let unfinished = unfinished(disk);
    let clear = || match std::fs::remove_file(&unfinished) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(HelperError::paths(format!(
            "cannot remove {}, left by an interrupted start: {error}",
            unfinished.display()
        ))),
        _ => Ok(()),
    };
    clear()?;
    match std::fs::metadata(disk) {
        Ok(found) if !found.is_file() => {
            return Err(HelperError::paths(format!(
                "the machine's disk is not a regular file: {}",
                disk.display()
            )));
        }
        Ok(found) => {
            check_size(disk, found.len())?;
            return Ok(Origin::Reused);
        }
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(HelperError::paths(format!(
                "cannot read {}: {error}",
                disk.display()
            )));
        }
        Err(_) => {}
    }

    let unreadable = |error: io::Error| {
        HelperError::paths(format!(
            "cannot read disk image {}: {error}",
            image.display()
        ))
    };
    let source = File::open(image).map_err(unreadable)?;
    let found = source.metadata().map_err(unreadable)?;
    if !found.is_file() {
        return Err(HelperError::paths(format!(
            "the disk image is not a regular file: {}",
            image.display()
        )));
    }
    check_size(image, found.len())?;

    let made = make(&source, &found, &unfinished, share_blocks).and_then(|origin| {
        std::fs::rename(&unfinished, disk)?;
        flush_directory(disk)?;
        Ok(origin)
    });
    made.map_err(|error| {
        let _ = clear();
        HelperError::paths(format!(
            "cannot make the machine's disk {} from {}: {error}",
            disk.display(),
            image.display()
        ))
    })
}

/// In the same directory, because a rename cannot leave the file system, and
/// always the same name, so that the next start finds what this one left.
fn unfinished(disk: &Path) -> PathBuf {
    let mut name = OsString::from(".");
    name.push(disk.file_name().unwrap_or_default());
    name.push(".unfinished");
    disk.with_file_name(name)
}

/// The guest would see a last sector that is not there.
fn check_size(path: &Path, size: u64) -> Result<(), HelperError> {
    if size > 0 && size.is_multiple_of(512) {
        return Ok(());
    }
    Err(HelperError::paths(format!(
        "{} is not a raw disk: its size {size} is not a multiple of 512 bytes",
        path.display()
    )))
}

fn make(
    source: &File,
    found: &std::fs::Metadata,
    target: &Path,
    share_blocks: impl Fn(&File, &File) -> io::Result<()>,
) -> io::Result<Origin> {
    // For the owner alone: the guest's private keys will be in it.
    let out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(target)?;
    // Any refusal leads to the copy. If something real is wrong, that fails too,
    // and says what.
    let origin = if share_blocks(source, &out).is_ok() {
        Ok(Origin::Reflinked)
    } else {
        // What the image occupies, not its length: the holes stay holes.
        let needed = (found.blocks() * 512).min(found.len());
        let free = free_bytes(target)?;
        if free < needed {
            return Err(no_room(needed, free));
        }
        sparse_copy(source, &out, found.len())
            .map(|bytes| Origin::Copied { bytes })
            .map_err(|error| match (error.raw_os_error(), free_bytes(target)) {
                (Some(libc::ENOSPC | libc::EDQUOT), Ok(free)) => no_room(needed, free),
                _ => error,
            })
    };
    // A copy takes seconds, and one that mixes two images would boot, for a while.
    let as_of = |file: &std::fs::Metadata| (file.len(), file.mtime(), file.mtime_nsec());
    if as_of(&source.metadata()?) != as_of(found) {
        return Err(io::Error::other("the image changed while it was taken"));
    }
    let origin = origin?;
    out.sync_all()?;
    Ok(origin)
}

fn no_room(needed: u64, free: u64) -> io::Error {
    const MIB: u64 = 1024 * 1024;
    io::Error::new(
        io::ErrorKind::StorageFull,
        format!(
            "not enough free space: the file system cannot share the image's blocks, and a copy \
             needs {} MiB where {} MiB are free",
            needed.div_ceil(MIB),
            free / MIB
        ),
    )
}

fn free_bytes(file: &Path) -> io::Result<u64> {
    let name = std::ffi::CString::new(file.as_os_str().as_bytes())?;
    let mut answer = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `name` is a valid C string and `answer` has room for the result,
    // which is only read when the call succeeded.
    let answer = unsafe {
        if libc::statvfs(name.as_ptr(), answer.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        answer.assume_init()
    };
    Ok(answer.f_bavail as u64 * answer.f_frsize as u64)
}

fn reflink(source: &File, target: &File) -> io::Result<()> {
    // SAFETY: both descriptors are open; the call takes no pointer.
    if unsafe { libc::ioctl(target.as_raw_fd(), libc::FICLONE as _, source.as_raw_fd()) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Copy what is not zero and return how many bytes that was; the rest of
/// `target` is a hole.
fn sparse_copy(source: &File, target: &File, length: u64) -> io::Result<u64> {
    const CHUNK: usize = 1024 * 1024;
    target.set_len(length)?;
    let mut buffer = vec![0; CHUNK];
    let mut copied = 0;
    let mut at = 0;
    while let Some((start, stop)) = next_data(source, at, length) {
        at = start;
        while at < stop {
            let chunk = &mut buffer[..(stop - at).min(CHUNK as u64) as usize];
            source.read_exact_at(chunk, at)?;
            copied += write_what_is_not_zero(target, chunk, at)?;
            at += chunk.len() as u64;
        }
    }
    Ok(copied)
}

/// The next stretch that may hold data, `None` when only a hole is left. On a
/// file system that cannot tell, that is everything.
fn next_data(file: &File, from: u64, end: u64) -> Option<(u64, u64)> {
    if from >= end {
        return None;
    }
    let seek = |from: u64, whence| {
        // SAFETY: the descriptor is open; the call takes no pointer.
        let found = unsafe { libc::lseek(file.as_raw_fd(), from as libc::off_t, whence) };
        u64::try_from(found).map_err(|_| io::Error::last_os_error())
    };
    let start = match seek(from, libc::SEEK_DATA) {
        Ok(start) => start.max(from),
        Err(error) if error.raw_os_error() == Some(libc::ENXIO) => return None,
        Err(_) => return Some((from, end)),
    };
    let stop = seek(start, libc::SEEK_HOLE).unwrap_or(end).min(end);
    (start < stop).then_some((start, stop))
}

/// An image may hold blocks of zeros where a hole would do, and some file
/// systems report no holes at all.
fn write_what_is_not_zero(target: &File, chunk: &[u8], at: u64) -> io::Result<u64> {
    const BLOCK: usize = 4096;
    static ZEROS: [u8; BLOCK] = [0; BLOCK];
    let is_zero = |block: &[u8]| block == &ZEROS[..block.len()];
    let mut written = 0;
    let mut start = 0;
    while start < chunk.len() {
        let end_of = |from: usize| (from + BLOCK).min(chunk.len());
        let mut end = start;
        while end < chunk.len() && !is_zero(&chunk[end..end_of(end)]) {
            end = end_of(end);
        }
        if end > start {
            target.write_all_at(&chunk[start..end], at + start as u64)?;
            written += (end - start) as u64;
        }
        // What stopped the run is a block of zeros or the end.
        start = end_of(end);
    }
    Ok(written)
}

/// Without this a power cut could take back the rename.
fn flush_directory(file: &Path) -> io::Result<()> {
    match file.parent() {
        Some(directory) => File::open(directory)?.sync_all(),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::tests::TempDir;
    use std::os::unix::fs::PermissionsExt;

    const MIB: u64 = 1024 * 1024;

    fn cannot_share(_: &File, _: &File) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::EOPNOTSUPP))
    }

    /// 24 MiB with little in it: something at the start, a block at 9 MiB, one
    /// of written zeros after it, and the last sector.
    fn image(directory: &TempDir) -> (PathBuf, u64) {
        let path = directory.0.join("disk.img");
        let file = File::create(&path).expect("an image");
        file.set_len(24 * MIB).expect("a length");
        file.write_all_at(&[1; 5000], 0).expect("written");
        file.write_all_at(&[2; 4096], 9 * MIB).expect("written");
        file.write_all_at(&[0; 256 * 1024], 9 * MIB + 4096)
            .expect("written");
        file.write_all_at(&[3; 512], 24 * MIB - 512)
            .expect("written");
        // Two blocks for the start, one each for the others.
        (path, 4 * 4096)
    }

    fn names(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(directory)
            .expect("a directory")
            .map(|entry| entry.expect("an entry").file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_copy_has_the_same_contents_and_keeps_the_holes() {
        let directory = TempDir::new("copy");
        let (image, written) = image(&directory);
        let disk = directory.0.join("vm-disk.img");
        assert_eq!(
            prepare_with(&image, &disk, cannot_share),
            Ok(Origin::Copied { bytes: written })
        );
        assert!(std::fs::read(&image).expect("read") == std::fs::read(&disk).expect("read"));
        let made = std::fs::metadata(&disk).expect("a disk");
        assert!(made.blocks() * 512 < MIB, "{} blocks", made.blocks());
        assert_eq!(made.permissions().mode() & 0o777, 0o600);
        assert_eq!(names(&directory.0), ["disk.img", "vm-disk.img"]);
    }

    #[test]
    fn a_file_system_that_reports_no_holes_costs_reading_not_space() {
        let directory = TempDir::new("dense");
        let path = directory.0.join("disk.img");
        let mut contents = vec![0; 3 * MIB as usize];
        contents[MIB as usize + 7] = 9;
        std::fs::write(&path, &contents).expect("an image without holes");
        let disk = directory.0.join("vm-disk.img");
        assert_eq!(
            prepare_with(&path, &disk, cannot_share),
            Ok(Origin::Copied { bytes: 4096 })
        );
        assert!(std::fs::read(&disk).expect("read") == contents);
    }

    #[test]
    fn an_existing_disk_is_kept_as_it_is() {
        let directory = TempDir::new("reuse");
        let disk = directory.0.join("vm-disk.img");
        std::fs::write(&disk, [7; 1024]).expect("a disk");
        // Not even the image is needed any more.
        let image = directory.0.join("missing.img");
        assert_eq!(prepare(&image, &disk), Ok(Origin::Reused));
        assert_eq!(std::fs::read(&disk).expect("read"), [7; 1024]);
    }

    #[test]
    fn what_an_interrupted_start_left_is_neither_used_nor_kept() {
        let directory = TempDir::new("interrupted");
        let (image, _) = image(&directory);
        let disk = directory.0.join("vm-disk.img");
        std::fs::write(unfinished(&disk), [5; 100]).expect("half a disk");
        prepare(&image, &disk).expect("a disk");
        assert!(std::fs::read(&image).expect("read") == std::fs::read(&disk).expect("read"));
        assert_eq!(names(&directory.0), ["disk.img", "vm-disk.img"]);

        // Also when the disk itself was finished long ago.
        std::fs::write(unfinished(&disk), [5; 100]).expect("half a disk");
        assert_eq!(prepare(&image, &disk), Ok(Origin::Reused));
        assert_eq!(names(&directory.0), ["disk.img", "vm-disk.img"]);
    }

    #[test]
    fn a_size_that_is_no_number_of_sectors_is_refused() {
        let directory = TempDir::new("sectors");
        let image = directory.0.join("disk.img");
        let disk = directory.0.join("vm-disk.img");
        for size in [0, 1000] {
            std::fs::write(&image, vec![1; size]).expect("an image");
            let error = prepare(&image, &disk).expect_err("a refusal");
            assert_eq!(error.code, 3);
            assert!(error.message.contains("a multiple of 512"), "{error}");
        }
        std::fs::write(&disk, [1; 700]).expect("a disk");
        assert_eq!(prepare(&image, &disk).expect_err("a refusal").code, 3);
        assert_eq!(names(&directory.0), ["disk.img", "vm-disk.img"]);
    }

    #[test]
    fn a_failure_leaves_nothing_and_names_the_file() {
        let directory = TempDir::new("failure");
        let disk = directory.0.join("vm-disk.img");
        let error = prepare(&directory.0.join("missing.img"), &disk).expect_err("no image");
        assert_eq!(error.code, 3);
        assert!(error.message.contains("missing.img"), "{error}");

        // The image is cut short, in its data and in a hole, after its size was read.
        let (image, _) = image(&directory);
        for length in [9 * MIB + 512, 5 * MIB] {
            let error = prepare_with(&image, &disk, |_, _| {
                let file = OpenOptions::new().write(true).open(&image)?;
                file.set_len(length)?;
                cannot_share(&file, &file)
            })
            .expect_err("a changed image");
            assert!(error.message.contains("the image changed"), "{error}");
            assert_eq!(names(&directory.0), ["disk.img"]);
        }
    }

    #[test]
    fn a_missing_room_is_told_in_plain_words() {
        let text = no_room(1_400 * MIB + 1, 3 * MIB).to_string();
        assert!(
            text.contains("needs 1401 MiB where 3 MiB are free"),
            "{text}"
        );
        let directory = TempDir::new("room");
        assert!(free_bytes(&directory.0).expect("an answer") > 0);
    }
}
