//! Cloning a disk on a Linux host (design 0037 §7): with `FICLONE` where the
//! file system can share blocks, with a copy that keeps the holes where it
//! cannot.
//!
//! The calls of macOS make the clone's file themselves; `FICLONE` fills one
//! that is there. So it is made here, only where nothing has the name yet,
//! and taken away again unless it got its contents.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

use crate::target::peer::clone::{next_data, Placed};

/// Make `target`, which must not exist, from the file `source`: a clone, or
/// a copy with the same holes. Like `fs::copy` it gives the new file the
/// permissions of the old one and syncs nothing.
pub(crate) fn clone_or_copy(source: &Path, target: &Path) -> io::Result<Placed> {
    clone_or_copy_with(source, target, ficlone)
}

fn clone_or_copy_with(
    source: &Path,
    target: &Path,
    ficlone: impl Fn(&File, &File) -> io::Result<()>,
) -> io::Result<Placed> {
    let source = File::open(source)?;
    let found = source.metadata()?;
    if !found.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the source is not a regular file",
        ));
    }
    let new = New::create(target)?;
    let placed = if share_blocks(&source, &new.file, ficlone)? {
        Placed::Cloned
    } else {
        Placed::Copied(copy_keeping_holes(&source, &new.file, found.len())?)
    };
    new.file.set_permissions(found.permissions())?;
    new.keep();
    Ok(placed)
}

/// Make `target`, which must not exist, a clone of the open file `source`,
/// for the owner alone. `false` when this file system, or this pair, cannot;
/// nothing has the name then, nor after an error.
pub(crate) fn clone_to(source: &File, target: &Path) -> io::Result<bool> {
    clone_to_with(source, target, ficlone)
}

fn clone_to_with(
    source: &File,
    target: &Path,
    ficlone: impl Fn(&File, &File) -> io::Result<()>,
) -> io::Result<bool> {
    let new = New::create(target)?;
    let cloned = share_blocks(source, &new.file, ficlone)?;
    if cloned {
        new.keep();
    }
    Ok(cloned)
}

/// Copy the first `length` bytes of the open file `source` to `target`, which
/// must not exist, for the owner alone and with the same holes. The result is
/// the length of the copy: less than `length` when the source has become
/// shorter meanwhile. The copy is on the disk when this returns, and nothing
/// has the name after an error.
pub(crate) fn copy_to(source: &File, target: &Path, length: u64) -> io::Result<u64> {
    let new = New::create(target)?;
    let copied = copy_keeping_holes(source, &new.file, length)?;
    new.file.sync_all()?;
    new.keep();
    Ok(copied)
}

/// A file made here. It is removed again when this is dropped before
/// [`keep`](Self::keep).
struct New<'a> {
    file: File,
    path: Option<&'a Path>,
}

impl<'a> New<'a> {
    /// For the owner alone. A name that is taken, be it by a link that leads
    /// nowhere, is refused and stays as it is.
    fn create(path: &'a Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        Ok(Self {
            file,
            path: Some(path),
        })
    }

    fn keep(mut self) {
        self.path = None;
    }
}

impl Drop for New<'_> {
    fn drop(&mut self) {
        if let Some(path) = self.path {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Let the empty file `target` share all blocks of `source`. `false` when it
/// cannot be done here; `target` is still empty then.
fn share_blocks(
    source: &File,
    target: &File,
    ficlone: impl Fn(&File, &File) -> io::Result<()>,
) -> io::Result<bool> {
    let Err(error) = ficlone(source, target) else {
        return Ok(true);
    };
    // Only these say that cloning works here and something else is wrong; `cp`
    // draws the line in the same place. "Cannot" has too many names to list:
    // EOPNOTSUPP (ext4, tmpfs), EXDEV (another file system), EINVAL (Btrfs,
    // when only one of the two files is `nodatacow`), ENOTTY and EPERM (old
    // kernels, containers), EAGAIN (ZFS, data not written out yet). Should one
    // of the others be a real failure, the copy meets it too and reports it.
    if matches!(
        error.raw_os_error(),
        Some(libc::EIO | libc::ENOMEM | libc::ENOSPC | libc::EDQUOT)
    ) {
        return Err(error);
    }
    // ZFS may have shared a part before it gave up.
    target.set_len(0)?;
    Ok(false)
}

fn ficlone(source: &File, target: &File) -> io::Result<()> {
    // SAFETY: both descriptors are open, and the call takes no pointer. The
    // type of the request differs between C libraries.
    let result = unsafe { libc::ioctl(target.as_raw_fd(), libc::FICLONE as _, source.as_raw_fd()) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Copy the first `length` bytes of `source` into the empty file `target`,
/// leaving holes as holes. The result is the length of the copy: less than
/// `length` when the source has become shorter meanwhile.
fn copy_keeping_holes(source: &File, target: &File, length: u64) -> io::Result<u64> {
    // First of all, so that no file system reserves room past the end.
    target.set_len(length)?;
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut done = 0u64;
    'stretches: while done < length {
        let (start, stop) = match next_data(source, done, length) {
            Some(Some(stretch)) => stretch,
            Some(None) => break,
            // The file system cannot say: read everything.
            None => (done, length),
        };
        done = start;
        while done < stop {
            let want = (stop - done).min(buffer.len() as u64) as usize;
            let read = match source.read_at(&mut buffer[..want], done) {
                Ok(0) => break 'stretches,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            target.write_all_at(&buffer[..read], done)?;
            done += read as u64;
        }
    }
    // No more data: a hole to the end, or the end has come closer.
    let end = source.metadata()?.len().min(length);
    target.set_len(end)?;
    Ok(end)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
    use std::path::PathBuf;

    const MIB: u64 = 1024 * 1024;

    pub(crate) struct Dir(pub(crate) PathBuf);

    impl Dir {
        pub(crate) fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!(
                "sysemble-reflink-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Whether files in `dir` can share blocks, by the word of another
    /// program.
    pub(crate) fn can_clone(dir: &Path) -> bool {
        let (from, to) = (dir.join(".can-clone-from"), dir.join(".can-clone-to"));
        fs::write(&from, [1u8; 8192]).unwrap();
        let cloned = std::process::Command::new("cp")
            .arg("--reflink=always")
            .args([&from, &to])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success();
        let _ = fs::remove_file(from);
        let _ = fs::remove_file(to);
        cloned
    }

    /// 64 MiB with little in it: something at the start, something longer
    /// than one read in the middle, and the last sector.
    pub(crate) fn sparse_disk(path: &Path) {
        let file = File::create(path).unwrap();
        file.set_len(64 * MIB).unwrap();
        file.write_all_at(&[1; 5000], 0).unwrap();
        file.write_all_at(&[2; 3 * MIB as usize / 2], 20 * MIB + 4096)
            .unwrap();
        file.write_all_at(&[3; 512], 64 * MIB - 512).unwrap();
    }

    /// `copy` has the contents of `disk`, a [`sparse_disk`], and its holes.
    pub(crate) fn assert_same_disk(disk: &Path, copy: &Path) {
        assert!(fs::read(disk).unwrap() == fs::read(copy).unwrap());
        for path in [disk, copy] {
            let blocks = fs::metadata(path).unwrap().blocks();
            assert!(
                blocks * 512 < 4 * MIB,
                "{}: {blocks} blocks",
                path.display()
            );
        }
    }

    fn fails(errno: i32) -> impl Fn(&File, &File) -> io::Result<()> {
        move |_, _| Err(io::Error::from_raw_os_error(errno))
    }

    #[test]
    fn a_disk_is_cloned_exactly_where_the_file_system_shares_blocks() {
        let dir = Dir::new("clone");
        let (disk, new) = (dir.0.join("disk.img"), dir.0.join("new.img"));
        sparse_disk(&disk);
        let expected = if can_clone(&dir.0) {
            Placed::Cloned
        } else {
            Placed::Copied(64 * MIB)
        };
        assert_eq!(clone_or_copy(&disk, &new).unwrap(), expected);
        assert_same_disk(&disk, &new);
        // Two files from then on.
        OpenOptions::new()
            .write(true)
            .open(&new)
            .unwrap()
            .write_all_at(&[9; 512], 0)
            .unwrap();
        assert_eq!(fs::read(&disk).unwrap()[..512], [1; 512]);
    }

    #[test]
    fn a_copy_keeps_the_contents_the_holes_and_the_permissions() {
        for errno in [
            libc::EOPNOTSUPP,
            libc::ENOTTY,
            libc::EXDEV,
            libc::EINVAL,
            libc::EPERM,
            libc::EAGAIN,
        ] {
            let dir = Dir::new("copy");
            let (disk, new) = (dir.0.join("disk.img"), dir.0.join("new.img"));
            sparse_disk(&disk);
            // More than a usual umask leaves, and not writable.
            fs::set_permissions(&disk, fs::Permissions::from_mode(0o466)).unwrap();
            assert_eq!(
                clone_or_copy_with(&disk, &new, fails(errno)).unwrap(),
                Placed::Copied(64 * MIB)
            );
            assert_same_disk(&disk, &new);
            let mode = fs::metadata(&new).unwrap().permissions().mode();
            assert_eq!(mode & 0o7777, 0o466);
        }
    }

    #[test]
    fn a_real_failure_is_reported_and_leaves_nothing() {
        for errno in [libc::EIO, libc::ENOMEM, libc::ENOSPC, libc::EDQUOT] {
            let dir = Dir::new("failure");
            let disk = dir.0.join("disk.img");
            fs::write(&disk, [7; 1024]).unwrap();
            let error = clone_or_copy_with(&disk, &dir.0.join("new.img"), |_, new| {
                new.write_all_at(&[8; 512], 0)?;
                Err(io::Error::from_raw_os_error(errno))
            })
            .unwrap_err();
            assert_eq!(error.raw_os_error(), Some(errno));
            assert_eq!(dir.names(), ["disk.img"]);
        }
        let dir = Dir::new("no-source");
        let error = clone_or_copy(&dir.0.join("disk.img"), &dir.0.join("new.img")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        let error = clone_or_copy(&dir.0, &dir.0.join("new.img")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(dir.names().is_empty());
    }

    #[test]
    fn a_clone_alone_is_made_or_leaves_nothing() {
        let dir = Dir::new("alone");
        let (disk, new) = (dir.0.join("disk.img"), dir.0.join("new.img"));
        sparse_disk(&disk);
        let source = File::open(&disk).unwrap();
        assert!(!clone_to_with(&source, &new, fails(libc::EOPNOTSUPP)).unwrap());
        assert_eq!(dir.names(), ["disk.img"]);
        let error = clone_to_with(&source, &new, fails(libc::ENOSPC)).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ENOSPC));
        assert_eq!(dir.names(), ["disk.img"]);

        assert!(clone_to_with(&source, &new, |_, _| Ok(())).unwrap());
        let mode = fs::metadata(&new).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o600);
        // Now the name is taken.
        let error = clone_to(&source, &new).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        fs::remove_file(&new).unwrap();

        let cloned = clone_to(&source, &new).unwrap();
        assert_eq!(cloned, can_clone(&dir.0));
        assert_eq!(new.exists(), cloned);
        if cloned {
            assert_same_disk(&disk, &new);
        }
    }

    #[test]
    fn nothing_of_a_clone_given_up_half_way_is_in_the_copy() {
        let dir = Dir::new("half");
        let (disk, new) = (dir.0.join("disk.img"), dir.0.join("new.img"));
        sparse_disk(&disk);
        clone_or_copy_with(&disk, &new, |_, new| {
            // In a hole of the disk, and past its end.
            new.write_all_at(&[8; 4096], 10 * MIB)?;
            new.write_all_at(&[8; 4096], 70 * MIB)?;
            Err(io::Error::from_raw_os_error(libc::EINVAL))
        })
        .unwrap();
        assert_same_disk(&disk, &new);
    }

    #[test]
    fn what_has_the_name_already_is_neither_changed_nor_removed() {
        let dir = Dir::new("taken");
        let disk = dir.0.join("disk.img");
        fs::write(&disk, [7; 1024]).unwrap();
        let file = dir.0.join("file");
        fs::write(&file, b"somebody else's").unwrap();
        let link = dir.0.join("link");
        symlink(dir.0.join("nowhere"), &link).unwrap();
        for taken in [&file, &link] {
            let error = clone_or_copy(&disk, taken).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        }
        assert_eq!(fs::read(&file).unwrap(), b"somebody else's");
        assert_eq!(dir.names(), ["disk.img", "file", "link"]);
    }

    #[test]
    fn a_source_cut_short_meanwhile_gives_a_copy_as_short() {
        let dir = Dir::new("short");
        let disk = dir.0.join("disk.img");
        sparse_disk(&disk);
        // The end is now in data, in a hole, and before anything was read.
        for length in [20 * MIB + 8192, 10 * MIB, 0] {
            let source = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&disk)
                .unwrap();
            source.set_len(length).unwrap();
            let new = dir.0.join("new.img");
            let copy = File::create(&new).unwrap();
            assert_eq!(
                copy_keeping_holes(&source, &copy, 64 * MIB).unwrap(),
                length
            );
            assert!(fs::read(&new).unwrap() == fs::read(&disk).unwrap());
        }
    }
}
