//! The image of a peer target, taken from the workspace's shared directory
//! without trusting it (MP contract item 3; design 0025 §4.1).
//!
//! The shared directory is written by the workspace, so whatever is there
//! may have been put there to mislead the host: a link to a file of the
//! user's, a second name of one, a file far larger than it looks. The image
//! is opened one component at a time without following a link, checked on
//! the open descriptor, and cloned (or, where the file system cannot, copied)
//! from that same descriptor into a directory of the runtime's own. The
//! target only ever sees the clone.

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use crate::nodes::repo::{open_dir_at, open_root};

/// The largest image a peer target takes, logically.
pub const IMAGE_MAX_BYTES: u64 = 64 * 1024 * 1024 * 1024;

/// The name of the clone in a peer target's directory.
pub const DISK_NAME: &str = "disk.img";

/// Why an image is not taken. The message names the field, says why, and
/// what to do (MP contract item 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

/// An image opened and checked, not yet cloned.
#[derive(Debug)]
pub struct OpenedImage {
    file: File,
    pub bytes: u64,
}

/// What putting the image in place came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    /// A clone: it takes no room until either side changes.
    Cloned,
    /// A whole copy of this many bytes, because the file system cannot clone.
    Copied(u64),
}

/// Formats that are not a raw disk, by what they start with.
const NOT_RAW: &[(&str, &[u8])] = &[
    ("qcow2", b"QFI\xfb"),
    ("VMDK", b"KDMV"),
    ("VMDK", b"# Disk DescriptorFile"),
    ("VHDX", b"vhdxfile"),
    ("VHD", b"conectix"),
];

/// The magic number of a VDI image, at byte 64.
const VDI_MAGIC: [u8; 4] = [0x7f, 0x10, 0xda, 0xbe];

fn refuse(path: &str, why: &str) -> Refusal {
    Refusal(format!("image: `{path}` {why}"))
}

/// Open `relative` under the directory `root` for a peer target, and check
/// it: a plain path, no link anywhere on the way, a regular file with one
/// name, not empty, a whole number of 512-byte sectors, at most
/// [`IMAGE_MAX_BYTES`], and not in a known format that is not a raw disk.
pub fn open_image(root: &Path, relative: &str) -> Result<OpenedImage, Refusal> {
    let components: Vec<&str> = relative.split('/').collect();
    if relative.starts_with('/')
        || components
            .iter()
            .any(|part| part.is_empty() || *part == "." || *part == "..")
    {
        return Err(refuse(
            relative,
            "is not a plain path under /work (no leading `/`, no empty, `.` or `..` part)",
        ));
    }
    let unreachable = || {
        refuse(
            relative,
            "cannot be opened in the workspace's shared directory: it is missing, or it or a directory on the way is a symbolic link; put the image itself there",
        )
    };
    let dir = open_root(root).ok_or_else(unreachable)?;
    let (last, parents) = components.split_last().ok_or_else(unreachable)?;
    let mut current: Option<OwnedFd> = None;
    for component in parents {
        let parent = current.as_ref().unwrap_or(&dir);
        current = Some(open_dir_at(parent, component).ok_or_else(unreachable)?);
    }
    let parent = current.as_ref().unwrap_or(&dir);
    let name = CString::new(*last).map_err(|_| unreachable())?;
    // O_NONBLOCK: a FIFO in the image's place opens at once and is refused
    // below instead of waiting for a writer.
    // SAFETY: `parent` is an open directory and `name` a valid C string.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(unreachable());
    }
    // SAFETY: a non-negative result is a file descriptor this call owns.
    let file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    let metadata = file.metadata().map_err(|_| unreachable())?;
    if !metadata.is_file() {
        return Err(refuse(relative, "is not a regular file"));
    }
    if metadata.nlink() != 1 {
        return Err(refuse(
            relative,
            "has more than one name (a hard link); copy the image to a file of its own",
        ));
    }
    let bytes = metadata.len();
    if bytes == 0 {
        return Err(refuse(relative, "is empty"));
    }
    if bytes > IMAGE_MAX_BYTES {
        return Err(refuse(
            relative,
            &format!("is {bytes} bytes; a peer target takes at most {IMAGE_MAX_BYTES} (64 GiB)"),
        ));
    }
    if !bytes.is_multiple_of(512) {
        return Err(refuse(
            relative,
            &format!(
                "is {bytes} bytes, not a whole number of 512-byte sectors, so it is not a raw disk"
            ),
        ));
    }
    let mut head = [0u8; 72];
    let read = read_at_most(&file, &mut head)?;
    let head = &head[..read];
    let format = NOT_RAW
        .iter()
        .find(|(_, marker)| head.starts_with(marker))
        .map(|(format, _)| *format)
        .or_else(|| (head.get(64..68) == Some(&VDI_MAGIC[..])).then_some("VDI"));
    if let Some(format) = format {
        return Err(refuse(
            relative,
            &format!(
                "is a {format} image, not a raw disk; convert it in the workspace first: qemu-img convert -O raw {relative} {}",
                raw_name(relative)
            ),
        ));
    }
    Ok(OpenedImage { file, bytes })
}

/// A name to suggest for the converted image.
fn raw_name(relative: &str) -> String {
    let stem = relative
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty() && !stem.ends_with('/'))
        .map(|(stem, _)| stem)
        .unwrap_or(relative);
    format!("{stem}.raw")
}

fn read_at_most(file: &File, buffer: &mut [u8]) -> Result<usize, Refusal> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read_at(&mut buffer[filled..], filled as u64) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(Refusal(format!("image: cannot be read: {error}")));
            }
        }
    }
    Ok(filled)
}

/// Put the opened image in `dir` as [`DISK_NAME`], readable and writable by
/// the owner only: a clone where the file system can make one, otherwise a
/// copy, both from the open descriptor. `force_copy` copies anyway (to test
/// that way). Nothing is left behind when it fails.
pub fn place(image: &OpenedImage, dir: &Path, force_copy: bool) -> io::Result<Placed> {
    let target = dir.join(DISK_NAME);
    if !force_copy && clone_from(&image.file, dir)? {
        // A clone takes the file as it is now: one that grew after it was
        // checked is not the file that was checked.
        let cloned = std::fs::symlink_metadata(&target)?.len();
        if cloned != image.bytes {
            let _ = std::fs::remove_file(&target);
            return Err(io::Error::other(format!(
                "the image changed while it was taken ({} bytes when checked, {cloned} when cloned)",
                image.bytes
            )));
        }
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600))?;
        return Ok(Placed::Cloned);
    }
    let copied = copy_from(&image.file, &target, image.bytes).and_then(|copied| {
        // One that shrank meanwhile is not the file that was checked either.
        if copied == image.bytes {
            Ok(Placed::Copied(copied))
        } else {
            Err(io::Error::other(format!(
                "the image changed while it was taken ({} bytes when checked, {copied} when copied)",
                image.bytes
            )))
        }
    });
    if copied.is_err() {
        let _ = std::fs::remove_file(&target);
    }
    copied
}

/// A clone of `file` named [`DISK_NAME`] in `dir`. `false` when the file
/// system cannot clone it there (another volume, or no clones at all).
#[cfg(target_os = "macos")]
fn clone_from(file: &File, dir: &Path) -> io::Result<bool> {
    let dir = File::open(dir)?;
    let name = CString::new(DISK_NAME).map_err(|_| io::ErrorKind::InvalidInput)?;
    // SAFETY: both are open descriptors and `name` a valid C string.
    let result = unsafe { libc::fclonefileat(file.as_raw_fd(), dir.as_raw_fd(), name.as_ptr(), 0) };
    if result == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOTSUP) | Some(libc::EXDEV) => Ok(false),
        _ => Err(error),
    }
}

#[cfg(not(target_os = "macos"))]
fn clone_from(_file: &File, _dir: &Path) -> io::Result<bool> {
    Ok(false)
}

/// The number of bytes copied: `bytes`, or fewer when the file ended first.
fn copy_from(file: &File, target: &Path, bytes: u64) -> io::Result<u64> {
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(target)?;
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut offset = 0u64;
    // Only as many bytes as were checked: a file that grows meanwhile does
    // not make the copy larger.
    while offset < bytes {
        let want = buffer.len().min((bytes - offset) as usize);
        let read = match file.read_at(&mut buffer[..want], offset) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        io::Write::write_all(&mut out, &buffer[..read])?;
        offset += read as u64;
    }
    out.sync_all()?;
    Ok(offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!(
                "sysemble-peer-clone-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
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

    fn disk(bytes: usize, fill: u8) -> Vec<u8> {
        vec![fill; bytes]
    }

    fn refused(root: &Path, path: &str) -> String {
        open_image(root, path).unwrap_err().0
    }

    #[test]
    fn a_raw_disk_is_taken_and_cloned_or_copied_with_the_owner_alone_allowed() {
        let repo = Dir::new("repo");
        let out = Dir::new("out");
        fs::create_dir_all(repo.0.join("images")).unwrap();
        fs::write(repo.0.join("images/a.img"), disk(4096, 7)).unwrap();
        let image = open_image(&repo.0, "images/a.img").unwrap();
        assert_eq!(image.bytes, 4096);
        let placed = place(&image, &out.0, false).unwrap();
        if cfg!(target_os = "macos") {
            // Either is right: it depends on the file system under /tmp.
            assert!(matches!(placed, Placed::Cloned | Placed::Copied(4096)));
        } else {
            assert_eq!(placed, Placed::Copied(4096));
        }
        let clone = out.0.join(DISK_NAME);
        assert_eq!(fs::read(&clone).unwrap(), disk(4096, 7));
        assert_eq!(
            fs::metadata(&clone).unwrap().permissions().mode() & 0o777,
            0o600
        );

        // Forced to copy: the same bytes, and how many it took.
        let again = Dir::new("again");
        assert_eq!(place(&image, &again.0, true).unwrap(), Placed::Copied(4096));
        assert_eq!(fs::read(again.0.join(DISK_NAME)).unwrap(), disk(4096, 7));
    }

    #[test]
    fn what_is_cloned_is_the_file_that_was_opened_and_checked() {
        let repo = Dir::new("swap");
        let out = Dir::new("swap-out");
        fs::write(repo.0.join("a.img"), disk(1024, 1)).unwrap();
        let image = open_image(&repo.0, "a.img").unwrap();
        // The workspace puts something else under the name meanwhile.
        fs::remove_file(repo.0.join("a.img")).unwrap();
        fs::write(repo.0.join("a.img"), disk(1024, 2)).unwrap();
        place(&image, &out.0, true).unwrap();
        assert_eq!(fs::read(out.0.join(DISK_NAME)).unwrap(), disk(1024, 1));
    }

    #[test]
    fn a_file_that_changed_size_after_the_check_is_refused_and_leaves_nothing() {
        let repo = Dir::new("shrink");
        let out = Dir::new("shrink-out");
        fs::write(repo.0.join("a.img"), disk(4096, 3)).unwrap();
        let image = open_image(&repo.0, "a.img").unwrap();
        // The workspace cuts the same file short meanwhile.
        fs::OpenOptions::new()
            .write(true)
            .open(repo.0.join("a.img"))
            .unwrap()
            .set_len(1024)
            .unwrap();
        let error = place(&image, &out.0, true).unwrap_err();
        assert!(
            error.to_string().contains("changed while it was taken"),
            "{error}"
        );
        assert!(!out.0.join(DISK_NAME).exists());
        // Grown, likewise (a clone would take it as it is; a copy stops at
        // what was checked and is the checked size, so only cloning can
        // see it: on a file system without clones this copies 4096 bytes).
        let grown = Dir::new("grow");
        let grown_out = Dir::new("grow-out");
        fs::write(grown.0.join("b.img"), disk(4096, 4)).unwrap();
        let image = open_image(&grown.0, "b.img").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(grown.0.join("b.img"))
            .unwrap()
            .set_len(8192)
            .unwrap();
        match place(&image, &grown_out.0, false) {
            Ok(Placed::Copied(bytes)) => assert_eq!(bytes, 4096),
            Ok(Placed::Cloned) => panic!("a grown file was cloned as if it were the checked one"),
            Err(error) => {
                assert!(
                    error.to_string().contains("changed while it was taken"),
                    "{error}"
                );
                assert!(!grown_out.0.join(DISK_NAME).exists());
            }
        }
    }

    #[test]
    fn links_second_names_and_paths_that_lead_elsewhere_are_refused() {
        let repo = Dir::new("links");
        let outside = Dir::new("outside");
        fs::write(outside.0.join("secret.img"), disk(512, 9)).unwrap();
        fs::write(repo.0.join("real.img"), disk(512, 1)).unwrap();
        symlink(outside.0.join("secret.img"), repo.0.join("last.img")).unwrap();
        symlink(&outside.0, repo.0.join("via")).unwrap();
        fs::hard_link(outside.0.join("secret.img"), repo.0.join("second.img")).unwrap();

        let message = refused(&repo.0, "last.img");
        assert!(message.starts_with("image: `last.img`"), "{message}");
        assert!(message.contains("symbolic link"), "{message}");
        assert!(refused(&repo.0, "via/secret.img").contains("symbolic link"));
        assert!(refused(&repo.0, "second.img").contains("more than one name"));
        for bad in [
            "/etc/passwd",
            "../real.img",
            "a/../real.img",
            "./real.img",
            "a//b.img",
            "",
        ] {
            assert!(refused(&repo.0, bad).contains("not a plain path"), "{bad}");
        }
        assert!(refused(&repo.0, "missing.img").contains("cannot be opened"));
        fs::create_dir(repo.0.join("dir.img")).unwrap();
        assert!(refused(&repo.0, "dir.img").contains("not a regular file"));
    }

    #[test]
    fn what_is_not_a_raw_disk_is_named_with_what_to_do() {
        let repo = Dir::new("formats");
        fs::write(repo.0.join("empty.img"), b"").unwrap();
        assert!(refused(&repo.0, "empty.img").contains("is empty"));
        fs::write(repo.0.join("odd.img"), disk(1000, 0)).unwrap();
        assert!(refused(&repo.0, "odd.img").contains("512-byte sectors"));

        let mut qcow = disk(1024, 0);
        qcow[..4].copy_from_slice(b"QFI\xfb");
        fs::write(repo.0.join("disk.qcow2"), &qcow).unwrap();
        let message = refused(&repo.0, "disk.qcow2");
        assert!(message.contains("qcow2 image"), "{message}");
        assert!(
            message.contains("qemu-img convert -O raw disk.qcow2 disk.raw"),
            "{message}"
        );

        let mut vdi = disk(1024, 0);
        vdi[64..68].copy_from_slice(&VDI_MAGIC);
        fs::write(repo.0.join("a.vdi"), &vdi).unwrap();
        assert!(refused(&repo.0, "a.vdi").contains("VDI image"));
        for (marker, format) in [
            (&b"KDMV"[..], "VMDK"),
            (b"vhdxfile", "VHDX"),
            (b"conectix", "VHD"),
        ] {
            let mut bytes = disk(1024, 0);
            bytes[..marker.len()].copy_from_slice(marker);
            fs::write(repo.0.join("x.img"), &bytes).unwrap();
            assert!(refused(&repo.0, "x.img").contains(&format!("{format} image")));
        }
    }

    #[test]
    fn a_file_larger_than_the_limit_is_refused_without_being_read() {
        let repo = Dir::new("large");
        let file = File::create(repo.0.join("big.img")).unwrap();
        file.set_len(IMAGE_MAX_BYTES + 512).unwrap();
        assert!(refused(&repo.0, "big.img").contains("at most"));
    }
}
