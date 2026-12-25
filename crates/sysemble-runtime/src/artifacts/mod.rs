//! The artifact store: what a verdict was asked to check, kept by content
//! (design 0014 §1.1, §1.2; `artifacts/sha256/<digest>` of design 0005 §5).
//!
//! The files a check definition names live in the directory a workspace
//! shares with the host, and the workspace can write there. A verdict is not
//! about those files as they come and go: it is about one copy of each,
//! taken once, whose digest is computed on the copy. This module takes that
//! copy.
//!
//! * [`look`] opens a file the careful way and says how large it is. Nothing
//!   is copied. `verify.run` uses it to refuse before any job exists.
//! * [`Store::take`] opens it the same way, makes a private copy from the
//!   open descriptor — a clone where the filesystem can, a plain copy that
//!   keeps holes otherwise —, hashes the copy, and files it under its digest.
//!   The same bytes taken twice are stored once.
//! * [`Store::lay_out`] builds the directory a sealed checker is given as its
//!   `/work`: each taken file under the relative path the definitions use.
//!
//! "The careful way" is the one the runtime already uses for definition
//! files and for `.git` (contract L12): from the root of the share, every
//! directory on the way is opened without following a link, and so is the
//! file; a pipe or a device in its place does not block and is refused.
//! As there, a file with a second name (a hard link) is refused: the host
//! reads from a shared directory by one rule, and does not rest on what the
//! sharing mechanism lets a workspace link to.
//!
//! Taking has a stop: a file is read no further than the length it had when
//! it was opened, and the caller can call the whole thing off between two
//! blocks (a cancel, or a time limit).
//!
//! The host treats what it takes as bytes. It does not parse them, run them,
//! or build a path from them.

use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use crate::nodes::repo::{open_dir_at, open_root};

/// Free space that must remain on the store's volume after a file had to be
/// copied in full (a clone needs none).
pub const SPACE_MARGIN: u64 = 1024 * 1024 * 1024;

const BLOCK: usize = 1024 * 1024;

/// Why a file was not looked at or not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeError {
    /// The path is not a plain relative path: empty, absolute, or with an
    /// empty, `.` or `..` component, or a NUL.
    BadPath,
    /// It is not there, lies behind a symbolic link, or is not a regular
    /// file.
    NotPlain,
    /// It is a regular file with more than one name (a hard link).
    TwoNames,
    /// The caller called it off: cancelled, or out of time.
    Stopped,
    /// It is larger than this kind of file may be.
    TooLarge { size: u64, limit: u64 },
    /// It would have to be copied and the store's volume has no room.
    NoSpace { needed: u64, free: u64 },
    /// Anything else, in words.
    Failed(String),
}

impl std::fmt::Display for TakeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TakeError::BadPath => write!(f, "not a plain path under the shared directory"),
            TakeError::NotPlain => write!(
                f,
                "missing, is (or lies behind) a symbolic link, or is not a regular file"
            ),
            TakeError::TwoNames => write!(
                f,
                "has a second name (a hard link); copy it to a file of its own"
            ),
            TakeError::Stopped => write!(f, "stopped before it was taken"),
            TakeError::TooLarge { size, limit } => {
                write!(f, "{size} bytes, more than the {limit} allowed")
            }
            TakeError::NoSpace { needed, free } => write!(
                f,
                "copying it needs {needed} bytes free where the artifact store is, and there are {free}"
            ),
            TakeError::Failed(message) => write!(f, "{message}"),
        }
    }
}

fn failed(what: &str, error: io::Error) -> TakeError {
    TakeError::Failed(format!("{what}: {error}"))
}

/// What [`look`] saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// Length in bytes.
    pub size: u64,
    /// Bytes it occupies on disk; less than `size` for a file with holes.
    pub on_disk: u64,
}

/// A file in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    /// SHA-256 of the stored copy, hex.
    pub sha256: String,
    /// Length of the stored copy.
    pub size: u64,
    /// How the private copy was made.
    pub how: How,
}

/// How a private copy was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// A clone: no bytes were moved, and it is the file as it was at that
    /// instant.
    Cloned,
    /// Read and written, block by block.
    Copied,
}

impl How {
    pub fn as_str(self) -> &'static str {
        match self {
            How::Cloned => "cloned",
            How::Copied => "copied",
        }
    }
}

fn components(relative: &str) -> Result<Vec<&str>, TakeError> {
    if relative.is_empty() || relative.contains('\0') {
        return Err(TakeError::BadPath);
    }
    let parts: Vec<&str> = relative.split('/').collect();
    if parts
        .iter()
        .any(|part| part.is_empty() || *part == "." || *part == "..")
    {
        return Err(TakeError::BadPath);
    }
    Ok(parts)
}

/// Open `relative` below `shared_root` without following a link at any step
/// and without waiting on a pipe; only a regular file with one name comes
/// back.
pub(crate) fn open_plain(shared_root: &Path, relative: &str) -> Result<File, TakeError> {
    let parts = components(relative)?;
    let (last, parents) = parts.split_last().ok_or(TakeError::BadPath)?;
    let root = open_root(shared_root).ok_or(TakeError::NotPlain)?;
    let mut current: Option<OwnedFd> = None;
    for part in parents {
        let parent = current.as_ref().unwrap_or(&root);
        current = Some(open_dir_at(parent, part).ok_or(TakeError::NotPlain)?);
    }
    let parent = current.as_ref().unwrap_or(&root);
    let name = CString::new(*last).map_err(|_| TakeError::BadPath)?;
    // SAFETY: `parent` is an open directory and `name` a valid C string.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(TakeError::NotPlain);
    }
    // SAFETY: a non-negative result is a file descriptor this call owns.
    let file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    let metadata = file.metadata().map_err(|_| TakeError::NotPlain)?;
    if !metadata.is_file() {
        return Err(TakeError::NotPlain);
    }
    if metadata.nlink() != 1 {
        return Err(TakeError::TwoNames);
    }
    Ok(file)
}

fn seen(file: &File) -> Result<Seen, TakeError> {
    let metadata = file
        .metadata()
        .map_err(|error| failed("cannot look at the file", error))?;
    Ok(Seen {
        size: metadata.len(),
        on_disk: metadata.blocks().saturating_mul(512),
    })
}

/// Look at `relative` in the shared directory: is it a plain file, and how
/// large. Nothing is read.
pub fn look(shared_root: &Path, relative: &str) -> Result<Seen, TakeError> {
    seen(&open_plain(shared_root, relative)?)
}

/// The store, at `<home>/artifacts`.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

/// How much the store holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub files: u64,
    /// The sum of the files' lengths.
    pub bytes: u64,
    /// The sum of what they occupy. A clone shares its blocks with the file
    /// it was taken from for as long as neither is rewritten, so this can
    /// overstate what removing the store would give back.
    pub on_disk: u64,
}

fn is_digest(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl Store {
    /// Open the store below `root`, creating its two directories.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(root.join("sha256"))?;
        fs::create_dir_all(root.join("incoming"))?;
        Ok(Self { root })
    }

    /// Where the file with this digest is.
    pub fn path_of(&self, sha256: &str) -> PathBuf {
        self.root.join("sha256").join(sha256)
    }

    fn incoming(&self) -> PathBuf {
        self.root.join("incoming")
    }

    /// Where the directory laid out for the verdict of `job` goes: what its
    /// verifier is given as `/work`. Not created here.
    pub fn layout_of(&self, job: &str) -> PathBuf {
        self.root.join("laid-out").join(job)
    }

    /// Remove what an interrupted [`take`](Self::take) left, and the
    /// directories laid out for verdicts that are over one way or another.
    /// Called once when the runtime starts, before anything can be taking.
    pub fn sweep_incoming(&self) {
        if let Ok(entries) = fs::read_dir(self.incoming()) {
            for entry in entries.flatten() {
                let _ = fs::remove_file(entry.path());
            }
        }
        // Only names of stored files are in there: removing them removes
        // nothing from the store.
        let _ = fs::remove_dir_all(self.root.join("laid-out"));
    }

    /// Take the file `relative` of the shared directory into the store.
    /// With `limit`, a longer file is refused before anything is copied.
    /// `keep_going` is asked between blocks; once it says no, the take stops
    /// and leaves nothing behind.
    pub fn take(
        &self,
        shared_root: &Path,
        relative: &str,
        limit: Option<u64>,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<Taken, TakeError> {
        let mut source = open_plain(shared_root, relative)?;
        let at_open = seen(&source)?;
        if let Some(limit) = limit {
            if at_open.size > limit {
                return Err(TakeError::TooLarge {
                    size: at_open.size,
                    limit,
                });
            }
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            crate::target::launch::Instance::generate()
        );
        let private = self.incoming().join(&name);
        let leftover = Leftover(private.clone());

        let taken = if clone_into(&source, &self.incoming(), &name) {
            // A clone is the file as it was at that instant; hash the clone,
            // not the original, which may be rewritten from now on.
            let mut copy =
                File::open(&private).map_err(|error| failed("cannot open the clone", error))?;
            let (sha256, size) = hash_all(&mut copy, keep_going)
                .map_err(|error| failed("cannot read the clone", error))?
                .ok_or(TakeError::Stopped)?;
            Taken {
                sha256,
                size,
                how: How::Cloned,
            }
        } else {
            let free = free_bytes(&self.root);
            let needed = at_open.on_disk.saturating_add(SPACE_MARGIN);
            if let Some(free) = free {
                if free < needed {
                    return Err(TakeError::NoSpace { needed, free });
                }
            }
            let mut copy = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&private)
                .map_err(|error| failed("cannot create the copy", error))?;
            let taken = copy_keeping_holes(&mut source, &mut copy, at_open.size, keep_going)
                .map_err(|error| failed("cannot copy the file", error))?
                .ok_or(TakeError::Stopped)?;
            copy.sync_all()
                .map_err(|error| failed("cannot finish the copy", error))?;
            taken
        };
        fs::set_permissions(&private, fs::Permissions::from_mode(0o444))
            .map_err(|error| failed("cannot protect the copy", error))?;

        let place = self.path_of(&taken.sha256);
        if place.symlink_metadata().is_ok() {
            // The same bytes were taken before: one copy is enough. The
            // leftover guard removes this one.
            return Ok(taken);
        }
        fs::rename(&private, &place).map_err(|error| failed("cannot file the copy", error))?;
        std::mem::forget(leftover);
        Ok(taken)
    }

    /// Build `dir` as the `/work` of a sealed checker: each `(relative path,
    /// digest)` becomes a file at that path, the stored one under another
    /// name where the filesystem allows, a copy otherwise. `dir` must not
    /// exist yet or be empty.
    pub fn lay_out(&self, dir: &Path, files: &[(String, String)]) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        for (relative, sha256) in files {
            let parts = components(relative)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "not a plain path"))?;
            if !is_digest(sha256) {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a digest"));
            }
            let mut place = dir.to_path_buf();
            for part in &parts {
                place.push(part);
            }
            if let Some(parent) = place.parent() {
                fs::create_dir_all(parent)?;
            }
            let stored = self.path_of(sha256);
            if let Ok(there) = place.symlink_metadata() {
                // The same path named twice (an image that is also copied
                // in, say) is one file — if it is the same content.
                let same = fs::metadata(&stored)
                    .map(|stored| stored.ino() == there.ino() && stored.dev() == there.dev())
                    .unwrap_or(false);
                if same {
                    continue;
                }
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("`{relative}` is named twice with different content"),
                ));
            }
            if fs::hard_link(&stored, &place).is_err() {
                fs::copy(&stored, &place)?;
                fs::set_permissions(&place, fs::Permissions::from_mode(0o444))?;
            }
        }
        Ok(())
    }

    /// Count what is stored.
    pub fn usage(&self) -> Usage {
        usage_of(&self.root)
    }
}

/// Count what the store at `root` holds, without opening it (opening
/// creates its directories; `doctor` and a dry run of `gc` only look).
pub fn usage_of(root: &Path) -> Usage {
    let mut usage = Usage::default();
    let Ok(entries) = fs::read_dir(root.join("sha256")) else {
        return usage;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_file() {
            usage.files += 1;
            usage.bytes += metadata.len();
            usage.on_disk += metadata.blocks().saturating_mul(512);
        }
    }
    usage
}

/// Removes a file in `incoming` unless it was filed.
struct Leftover(PathBuf);

impl Drop for Leftover {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Clone `source` as `name` in `dir`. `false` when this filesystem, or this
/// pair of filesystems, cannot; the caller then copies.
#[cfg(target_os = "macos")]
fn clone_into(source: &File, dir: &Path, name: &str) -> bool {
    let Ok(dir) = File::open(dir) else {
        return false;
    };
    let Ok(name) = CString::new(name) else {
        return false;
    };
    // SAFETY: both descriptors are open and `name` is a valid C string; the
    // call creates a new file and touches nothing else.
    unsafe { libc::fclonefileat(source.as_raw_fd(), dir.as_raw_fd(), name.as_ptr(), 0) == 0 }
}

#[cfg(target_os = "linux")]
fn clone_into(source: &File, dir: &Path, name: &str) -> bool {
    // As on macOS, a real failure too leads to the copy, which looks at the
    // free space first and says what is missing.
    crate::reflink::clone_to(source, &dir.join(name)).unwrap_or(false)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn clone_into(_source: &File, _dir: &Path, _name: &str) -> bool {
    false
}

/// Bytes an unprivileged process may still write on the volume of `path`.
pub(crate) fn free_bytes(path: &Path) -> Option<u64> {
    let c_path = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: `c_path` is a valid C string and `stats` is written only by
    // the call, whose result is checked.
    unsafe {
        let mut stats: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c_path.as_ptr(), &mut stats) != 0 {
            return None;
        }
        #[allow(clippy::unnecessary_cast)]
        Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
    }
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Hash a private copy to its end. `None` when `keep_going` said no.
fn hash_all(file: &mut File, keep_going: &dyn Fn() -> bool) -> io::Result<Option<(String, u64)>> {
    let mut hasher = Sha256::new();
    let mut block = vec![0u8; BLOCK];
    let mut total = 0u64;
    loop {
        if !keep_going() {
            return Ok(None);
        }
        let read = file.read(&mut block)?;
        if read == 0 {
            break;
        }
        hasher.update(&block[..read]);
        total += read as u64;
    }
    Ok(Some((hex(hasher.finalize()), total)))
}

/// The next stretch of data at or after `from`: where it starts and where
/// the hole after it begins. `None` when there is no more data, or when the
/// filesystem cannot say (the caller then reads everything).
pub(crate) fn next_data(file: &File, from: u64, end: u64) -> Option<Option<(u64, u64)>> {
    // SAFETY: `file` is open; `lseek` only moves its offset.
    let data = unsafe { libc::lseek(file.as_raw_fd(), from as libc::off_t, libc::SEEK_DATA) };
    if data < 0 {
        let error = io::Error::last_os_error();
        // ENXIO: no data from here to the end.
        return (error.raw_os_error() == Some(libc::ENXIO)).then_some(None);
    }
    // SAFETY: as above.
    let hole = unsafe { libc::lseek(file.as_raw_fd(), data, libc::SEEK_HOLE) };
    if hole < 0 {
        return None;
    }
    let start = (data as u64).min(end);
    let stop = (hole as u64).min(end);
    Some((start < stop).then_some((start, stop)))
}

/// Copy the first `length` bytes of `source` into the empty file `copy`,
/// leaving holes as holes, and hash what the copy holds. A source that
/// shrinks meanwhile gives a shorter copy; one that grows is not followed
/// past `length`. `None` when `keep_going` said no.
fn copy_keeping_holes(
    source: &mut File,
    copy: &mut File,
    length: u64,
    keep_going: &dyn Fn() -> bool,
) -> io::Result<Option<Taken>> {
    let mut hasher = Sha256::new();
    let mut block = vec![0u8; BLOCK];
    let zeros = vec![0u8; BLOCK];
    // How far the copy and the hash have got.
    let mut done = 0u64;
    // Feeds the zeros of a hole to the hash; `false` when told to stop.
    let hole = |hasher: &mut Sha256, mut bytes: u64| {
        while bytes > 0 {
            if !keep_going() {
                return false;
            }
            let step = bytes.min(BLOCK as u64) as usize;
            hasher.update(&zeros[..step]);
            bytes -= step as u64;
        }
        true
    };
    let mut sparse = true;
    while done < length {
        let (start, stop) = if sparse {
            match next_data(source, done, length) {
                Some(Some(stretch)) => stretch,
                // Nothing but a hole to the end.
                Some(None) => break,
                None => {
                    sparse = false;
                    (done, length)
                }
            }
        } else {
            (done, length)
        };
        if start > done {
            if !hole(&mut hasher, start - done) {
                return Ok(None);
            }
            done = start;
        }
        source.seek(SeekFrom::Start(done))?;
        copy.seek(SeekFrom::Start(done))?;
        let mut short = false;
        while done < stop {
            if !keep_going() {
                return Ok(None);
            }
            let want = (stop - done).min(BLOCK as u64) as usize;
            let read = source.read(&mut block[..want])?;
            if read == 0 {
                short = true;
                break;
            }
            copy.write_all(&block[..read])?;
            hasher.update(&block[..read]);
            done += read as u64;
        }
        if short {
            // The source ended early: the copy ends here too.
            copy.set_len(done)?;
            return Ok(Some(Taken {
                sha256: hex(hasher.finalize()),
                size: done,
                how: How::Copied,
            }));
        }
    }
    // No data after `done`: either the file ends in a hole, or it has become
    // shorter than it was. Its length now tells the two apart.
    let end = source.metadata()?.len().min(length);
    if done < end {
        if !hole(&mut hasher, end - done) {
            return Ok(None);
        }
        done = end;
    }
    copy.set_len(done)?;
    Ok(Some(Taken {
        sha256: hex(hasher.finalize()),
        size: done,
        how: How::Copied,
    }))
}

#[cfg(test)]
mod tests;
