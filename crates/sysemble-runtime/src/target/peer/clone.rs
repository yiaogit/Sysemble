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
use std::time::Duration;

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

impl OpenedImage {
    /// A file the runtime opened itself, held to the same rules about its
    /// contents. `name` is what a refusal calls it.
    pub fn checked(file: File, name: &str) -> Result<Self, Refusal> {
        let bytes = check_image_file(&file, name)?;
        Ok(Self { file, bytes })
    }

    pub fn file(&self) -> &File {
        &self.file
    }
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
    let bytes = check_image_file(&file, relative)?;
    if bytes != metadata.len() {
        return Err(refuse(relative, "changed while it was being checked"));
    }
    Ok(OpenedImage { file, bytes })
}

/// Check the contents of an already opened image: not empty, a whole
/// number of 512-byte sectors, at most [`IMAGE_MAX_BYTES`], and not one of
/// the known non-raw formats. Returns its length. Whether the path is
/// plain, a link or a hard link is the caller's to have checked.
pub fn check_image_file(file: &File, relative: &str) -> Result<u64, Refusal> {
    let bytes = file
        .metadata()
        .map_err(|error| Refusal(format!("image: cannot be read: {error}")))?
        .len();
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
                "is {bytes} bytes, not a whole number of 512-byte sectors, which every disk has; if it is a raw disk whose last sector was left short, fill that up in the workspace first: truncate -s %512 {relative}"
            ),
        ));
    }
    let mut head = [0u8; 72];
    let read = read_at_most(file, &mut head)?;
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
    Ok(bytes)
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
    place_as(image, dir, DISK_NAME, force_copy)
}

/// [`place`], under another name.
pub fn place_as(
    image: &OpenedImage,
    dir: &Path,
    name: &str,
    force_copy: bool,
) -> io::Result<Placed> {
    let target = dir.join(name);
    if !force_copy && clone_from(&image.file, dir, name)? {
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
    if let Err(error) = &copied {
        clear_away(&target, error);
    }
    copied
}

/// Remove what a failed copy left behind, unless it failed because `target`
/// was there already: that is somebody else's file.
fn clear_away(target: &Path, error: &io::Error) {
    if error.kind() != io::ErrorKind::AlreadyExists {
        let _ = std::fs::remove_file(target);
    }
}

/// [`place`] for a local image: a disk of its whole length with holes in it,
/// which stay holes where it has to be copied.
pub fn place_sparse(image: &OpenedImage, dir: &Path, force_copy: bool) -> io::Result<Placed> {
    if !force_copy && clone_from(&image.file, dir, DISK_NAME)? {
        std::fs::set_permissions(dir.join(DISK_NAME), std::fs::Permissions::from_mode(0o600))?;
        return Ok(Placed::Cloned);
    }
    let target = dir.join(DISK_NAME);
    match sparse_copy(&image.file, &target, image.bytes, &|| true, None) {
        Ok(Some(copied)) if copied == image.bytes => Ok(Placed::Copied(copied)),
        other => {
            let _ = std::fs::remove_file(&target);
            Err(other
                .err()
                .unwrap_or_else(|| io::Error::other("the local image became shorter")))
        }
    }
}

/// Why a verdict's disk could not be put in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerdictPlaceError {
    NoSpace { needed: u64, free: u64 },
    Stopped,
    Failed(String),
}

/// Put the image in place for a sealed verdict: a clone when the file
/// system can, a sparse copy otherwise. A copy needs the image's
/// occupied-space size plus the artifact store's margin free, and asks
/// `keep_going` at most once every 64 MiB.
pub fn place_verdict(
    file: &File,
    bytes: u64,
    on_disk: u64,
    dir: &Path,
    keep_going: &dyn Fn() -> bool,
    force_copy: bool,
    pause: Option<Duration>,
) -> Result<Placed, VerdictPlaceError> {
    if !keep_going() {
        return Err(VerdictPlaceError::Stopped);
    }
    let cloned = if force_copy {
        false
    } else {
        clone_from(file, dir, DISK_NAME)
            .map_err(|error| VerdictPlaceError::Failed(error.to_string()))?
    };
    if cloned {
        let target = dir.join(DISK_NAME);
        let cloned = std::fs::symlink_metadata(&target)
            .map(|metadata| metadata.len())
            .map_err(|error| VerdictPlaceError::Failed(error.to_string()))?;
        if cloned != bytes {
            let _ = std::fs::remove_file(&target);
            return Err(VerdictPlaceError::Failed(format!(
                "the image changed while it was taken ({bytes} bytes when checked, {cloned} when cloned)"
            )));
        }
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| VerdictPlaceError::Failed(error.to_string()))?;
        return Ok(Placed::Cloned);
    }
    let needed = on_disk.saturating_add(crate::artifacts::SPACE_MARGIN);
    if let Some(free) = crate::artifacts::free_bytes(dir) {
        if free < needed {
            return Err(VerdictPlaceError::NoSpace { needed, free });
        }
    }
    let target = dir.join(DISK_NAME);
    match sparse_copy(file, &target, bytes, keep_going, pause) {
        Ok(Some(copied)) if copied == bytes => Ok(Placed::Copied(copied)),
        Ok(Some(copied)) => {
            let _ = std::fs::remove_file(&target);
            Err(VerdictPlaceError::Failed(format!(
                "the image changed while it was taken ({bytes} bytes when checked, {copied} when copied)"
            )))
        }
        Ok(None) => {
            let _ = std::fs::remove_file(&target);
            Err(VerdictPlaceError::Stopped)
        }
        Err(error) => {
            clear_away(&target, &error);
            Err(VerdictPlaceError::Failed(error.to_string()))
        }
    }
}

/// Copy `file` into `target` keeping holes, at most `length` bytes, and say
/// how many the file had: fewer when it was cut short meanwhile. Asks
/// `keep_going` before work starts and after every 64 MiB; `None` when it
/// said no.
fn sparse_copy(
    file: &File,
    target: &Path,
    length: u64,
    keep_going: &dyn Fn() -> bool,
    pause: Option<Duration>,
) -> io::Result<Option<u64>> {
    const CHUNK: u64 = 1024 * 1024;
    const CHECK: u64 = 64 * 1024 * 1024;
    let out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(target)?;
    let mut done = 0u64;
    let mut checked = 0u64;
    let mut buffer = vec![0u8; CHUNK as usize];
    if let Some(pause) = pause {
        std::thread::sleep(pause);
        if !keep_going() {
            return Ok(None);
        }
    }
    while done < length {
        if done - checked >= CHECK {
            if let Some(pause) = pause {
                std::thread::sleep(pause);
            }
            if !keep_going() {
                return Ok(None);
            }
            checked = done;
        }
        let (start, stop) = match next_data(file, done, length) {
            Some(Some((start, stop))) => (start, stop),
            Some(None) => break,
            None => (done, length),
        };
        if start > done {
            done = start;
            continue;
        }
        let mut at = done;
        while at < stop {
            let want = (stop - at).min(CHUNK) as usize;
            let read = match file.read_at(&mut buffer[..want], at) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                read => read?,
            };
            if read == 0 {
                out.set_len(at)?;
                out.sync_all()?;
                return Ok(Some(at));
            }
            // All of it: on a disk that fills up, one write takes a part and
            // says so, and only the next one fails.
            out.write_all_at(&buffer[..read], at)?;
            at += read as u64;
            if at - checked >= CHECK {
                if !keep_going() {
                    return Ok(None);
                }
                checked = at;
            }
        }
        done = stop;
    }
    // A file cut short in a hole has no more data either, and nothing was
    // read that could have shown it.
    let end = file.metadata()?.len().min(length);
    out.set_len(end)?;
    out.sync_all()?;
    Ok(Some(end))
}

/// The next stretch with data at or after `from`: `None` when the file
/// system cannot say, so the caller reads everything.
pub(crate) fn next_data(file: &File, from: u64, end: u64) -> Option<Option<(u64, u64)>> {
    let data = unsafe { libc::lseek(file.as_raw_fd(), from as libc::off_t, libc::SEEK_DATA) };
    if data < 0 {
        return (io::Error::last_os_error().raw_os_error() == Some(libc::ENXIO)).then_some(None);
    }
    let hole = unsafe { libc::lseek(file.as_raw_fd(), data, libc::SEEK_HOLE) };
    if hole < 0 {
        return None;
    }
    let start = (data as u64).min(end);
    let stop = (hole as u64).min(end);
    Some((start < stop).then_some((start, stop)))
}

/// A clone of `file` named `name` in `dir`. `false` when the file
/// system cannot clone it there (another volume, or no clones at all).
#[cfg(target_os = "macos")]
fn clone_from(file: &File, dir: &Path, name: &str) -> io::Result<bool> {
    let dir = File::open(dir)?;
    let name = CString::new(name).map_err(|_| io::ErrorKind::InvalidInput)?;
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

#[cfg(target_os = "linux")]
fn clone_from(file: &File, dir: &Path, name: &str) -> io::Result<bool> {
    crate::reflink::clone_to(file, &dir.join(name))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn clone_from(_file: &File, _dir: &Path, _name: &str) -> io::Result<bool> {
    Ok(false)
}

/// The number of bytes copied: `bytes`, or fewer when the file ended first.
/// The holes stay holes.
#[cfg(target_os = "linux")]
fn copy_from(file: &File, target: &Path, bytes: u64) -> io::Result<u64> {
    crate::reflink::copy_to(file, target, bytes)
}

/// The number of bytes copied: `bytes`, or fewer when the file ended first.
#[cfg(not(target_os = "linux"))]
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

    /// What an image put in `dir` comes to on a host that is not a Mac.
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    fn elsewhere(dir: &Path, bytes: u64) -> Placed {
        #[cfg(target_os = "linux")]
        if crate::reflink::tests::can_clone(dir) {
            return Placed::Cloned;
        }
        Placed::Copied(bytes)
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
            assert_eq!(placed, elsewhere(&out.0, 4096));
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

    #[cfg(target_os = "linux")]
    #[test]
    fn a_disk_with_holes_has_them_after_it_was_put_in_place_in_any_way() {
        use crate::reflink::tests::{assert_same_disk, sparse_disk};
        let repo = Dir::new("holes");
        let disk = repo.0.join("a.img");
        sparse_disk(&disk);
        let image = open_image(&repo.0, "a.img").unwrap();
        for force_copy in [false, true] {
            let out = Dir::new("holes-out");
            let placed = place(&image, &out.0, force_copy).unwrap();
            assert_same_disk(&disk, &out.0.join(DISK_NAME));
            let out = Dir::new("holes-verdict");
            let on_disk = image.file.metadata().unwrap().blocks() * 512;
            let verdict = place_verdict(
                &image.file,
                image.bytes,
                on_disk,
                &out.0,
                &|| true,
                force_copy,
                None,
            );
            assert_eq!(verdict, Ok(placed));
            assert_same_disk(&disk, &out.0.join(DISK_NAME));
            let mode = fs::metadata(out.0.join(DISK_NAME)).unwrap().permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn a_disk_that_is_in_place_already_is_neither_replaced_nor_removed() {
        let repo = Dir::new("in-place");
        let out = Dir::new("in-place-out");
        fs::write(repo.0.join("a.img"), disk(4096, 7)).unwrap();
        let image = open_image(&repo.0, "a.img").unwrap();
        let there = out.0.join(DISK_NAME);
        fs::write(&there, b"another's").unwrap();
        for force_copy in [false, true] {
            let error = place(&image, &out.0, force_copy).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(fs::read(&there).unwrap(), b"another's");
            place_verdict(
                &image.file,
                image.bytes,
                4096,
                &out.0,
                &|| true,
                force_copy,
                None,
            )
            .unwrap_err();
            assert_eq!(fs::read(&there).unwrap(), b"another's");
        }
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
    fn a_file_cut_short_in_a_hole_is_noticed_too() {
        const MIB: u64 = 1024 * 1024;
        let repo = Dir::new("hole-cut");
        let out = Dir::new("hole-cut-out");
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(repo.0.join("a.img"))
            .unwrap();
        file.write_all_at(&disk(4096, 5), 0).unwrap();
        // It was 8 MiB when it was checked, most of it a hole.
        file.set_len(3 * MIB).unwrap();
        let placed = place_verdict(&file, 8 * MIB, 4096, &out.0, &|| true, true, None);
        let Err(VerdictPlaceError::Failed(why)) = placed else {
            panic!("{placed:?}");
        };
        assert!(why.contains("3145728 when copied"), "{why}");
        assert!(!out.0.join(DISK_NAME).exists());
    }

    /// The copy fails here, on a file system of 2.5 MiB: what counts is that
    /// it says so. One write that finds less room than it needs takes a part.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_copy_that_the_disk_has_no_room_for_does_not_pass_for_one() {
        const SMALL: &str = "SYSEMBLE_TEST_SMALL_DISK";
        let bytes = 3 * 1024 * 1024;
        if let Some(small) = std::env::var_os(SMALL) {
            let small = Path::new(&small);
            let file = File::open(small.with_extension("source")).unwrap();
            let copied = sparse_copy(&file, &small.join("copy"), bytes, &|| true, None);
            let error = copied.expect_err("there was no room for all of it");
            assert_eq!(error.raw_os_error(), Some(libc::ENOSPC));
            return;
        }
        let dir = Dir::new("small-disk");
        let small = dir.0.join("small");
        fs::create_dir(&small).unwrap();
        fs::write(small.with_extension("source"), disk(bytes as usize, 6)).unwrap();
        let name = module_path!().split_once("::").unwrap().1;
        let run = std::process::Command::new("unshare")
            .args(["--user", "--map-root-user", "--mount", "sh", "-c"])
            .arg("mount -t tmpfs -o size=2560k small \"$1\" || exit 77; shift; exec \"$@\"")
            .arg("sh")
            .arg(&small)
            .arg(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(format!(
                "{name}::a_copy_that_the_disk_has_no_room_for_does_not_pass_for_one"
            ))
            .env(SMALL, &small)
            .output();
        match run {
            Ok(run) if run.status.success() => {
                let said = String::from_utf8_lossy(&run.stdout);
                assert!(said.contains("1 passed"), "{said}");
            }
            Ok(run) if run.status.code() == Some(101) => {
                panic!("{}", String::from_utf8_lossy(&run.stdout));
            }
            other => eprintln!("skipping: this host lets nobody mount a small disk: {other:?}"),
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
        let odd = refused(&repo.0, "odd.img");
        assert!(odd.contains("512-byte sectors"), "{odd}");
        assert!(odd.contains("truncate -s %512 "), "{odd}");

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
