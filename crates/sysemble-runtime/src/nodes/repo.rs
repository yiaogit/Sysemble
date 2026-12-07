//! Reading the commit a shared repository is on, without running `git`.
//!
//! The repository directory is writable from inside the workspace, so
//! everything under it is untrusted input. Running `git` against it on the
//! host is out of the question: its `.git/config` can make `git status` and
//! friends execute arbitrary programs. So the commit is read here, from a
//! handful of files, under these rules:
//!
//! * only `<repo>/.git/HEAD`, one loose ref below `<repo>/.git/refs/` and
//!   `<repo>/.git/packed-refs` are ever opened;
//! * every path component is opened without following symbolic links, so the
//!   walk cannot leave `<repo>/.git`;
//! * only regular files are read, opened non-blocking (a FIFO or a device in
//!   their place cannot stall the runtime), and never more than a fixed
//!   number of bytes; a file that has a second name (a hard link) is not
//!   read either, since that name could belong to a file outside `.git`;
//! * the whole reading has a time limit;
//! * the result is accepted only if it is a full object name.
//!
//! Anything else — `.git` is a file (work trees, submodules), a symbolic
//! ref chain, the reftable format — yields `None`. Not knowing is fine;
//! the checkpoint is made either way (contract L12).

use std::ffi::CString;
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use sysemble_api::is_commit_id;

/// `HEAD` and a loose ref hold one short line.
const SMALL_FILE_MAX: u64 = 4 * 1024;
/// A repository with very many tags can have a large `packed-refs`; past this
/// size the commit is reported as unknown rather than read.
const PACKED_REFS_MAX: u64 = 16 * 1024 * 1024;
/// Longest ref name looked up.
const REF_NAME_MAX: usize = 1024;

/// How long [`read_commit`] waits for the reading to finish.
pub const READ_COMMIT_TIMEOUT: Duration = Duration::from_secs(2);

/// The commit `HEAD` of the repository at `repo` points to, or `None` when it
/// cannot be told by the rules above or the files could not be read within
/// [`READ_COMMIT_TIMEOUT`].
///
/// The reading runs on a thread of its own. Regular files are opened without
/// blocking, but a directory on a file system that has stopped answering can
/// still hold a read forever; in that case the caller gets `None` on time and
/// the thread is left behind to finish or not.
pub fn read_commit(repo: &Path) -> Option<String> {
    read_commit_within(repo, READ_COMMIT_TIMEOUT)
}

/// Whether the repository at `repo` has a directory named `.git` (contract
/// L12; M3 N13): opened from `repo` without following a link, it must be a
/// directory. A `.git` that is a file (work trees, submodules) or a link
/// does not count. Nothing inside it is read. Like [`read_commit`], the
/// look has [`READ_COMMIT_TIMEOUT`]; a look that does not finish in time
/// counts as no.
pub fn has_git_dir(repo: &Path) -> bool {
    let (sender, receiver) = mpsc::channel();
    let repo: PathBuf = repo.to_path_buf();
    let started = thread::Builder::new()
        .name("sysemble-has-git".to_string())
        .spawn(move || {
            let found = open_root(&repo).and_then(|root| open_dir_at(&root, ".git"));
            let _ = sender.send(found.is_some());
        });
    started.is_ok() && receiver.recv_timeout(READ_COMMIT_TIMEOUT).unwrap_or(false)
}

fn read_commit_within(repo: &Path, limit: Duration) -> Option<String> {
    // No time at all is never enough, however fast the read would have been
    // (without this, a zero limit is a race the reader sometimes wins).
    if limit.is_zero() {
        return None;
    }
    let (sender, receiver) = mpsc::channel();
    let repo: PathBuf = repo.to_path_buf();
    thread::Builder::new()
        .name("sysemble-read-commit".to_string())
        .spawn(move || {
            let _ = sender.send(read_commit_now(&repo));
        })
        .ok()?;
    receiver.recv_timeout(limit).ok().flatten()
}

fn read_commit_now(repo: &Path) -> Option<String> {
    let root = open_root(repo)?;
    let git = open_dir_at(&root, ".git")?;
    let head = read_small(&git, &["HEAD"], SMALL_FILE_MAX)?;
    let head = one_line(&head)?;
    if let Some(name) = head.strip_prefix("ref: ") {
        let name = name.trim_end();
        if !is_safe_ref_name(name) {
            return None;
        }
        let components: Vec<&str> = name.split('/').collect();
        if let Some(text) = read_small(&git, &components, SMALL_FILE_MAX) {
            // A loose ref that exists decides; a ref pointing at another ref
            // is not followed.
            return accept(one_line(&text)?);
        }
        let packed = read_small(&git, &["packed-refs"], PACKED_REFS_MAX)?;
        return accept(find_packed(&packed, name)?);
    }
    accept(head)
}

fn accept(text: &str) -> Option<String> {
    is_commit_id(text).then(|| text.to_string())
}

/// The single line of a one-line file, without its line ending. More than one
/// line, or bytes that are not UTF-8, is not something this reader accepts.
fn one_line(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    let text = text.strip_suffix('\n').unwrap_or(text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    (!text.is_empty() && !text.contains('\n')).then_some(text)
}

/// `refs/…`, made of plain components: no empty one, no `.` or `..`, no
/// control characters, backslashes or NUL.
fn is_safe_ref_name(name: &str) -> bool {
    name.len() <= REF_NAME_MAX
        && name.starts_with("refs/")
        && name.split('/').all(|component| {
            !component.is_empty()
                && component != "."
                && component != ".."
                && component
                    .bytes()
                    .all(|byte| byte > 0x20 && byte != 0x7f && byte != b'\\')
        })
}

/// The object name `packed-refs` gives for `name`: a line `<hex> <name>`.
/// Comment lines (`#`) and peeled lines (`^`) are skipped.
fn find_packed<'a>(packed: &'a [u8], name: &str) -> Option<&'a str> {
    for line in packed.split(|byte| *byte == b'\n') {
        if line
            .first()
            .is_some_and(|first| *first == b'#' || *first == b'^')
        {
            continue;
        }
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some((hex, rest)) = line.split_once(' ') {
            if rest == name {
                return Some(hex);
            }
        }
    }
    None
}

pub(crate) fn open_root(path: &Path) -> Option<OwnedFd> {
    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // The repository directory itself comes from the workspace record: the
    // user chose it on the host, and it may well be reached through a link.
    // The workspace cannot replace the root of its own share, so only what
    // lies below it is untrusted, and only there links are refused.
    // SAFETY: `c_path` is a valid NUL-terminated string; the result is
    // checked before it is wrapped.
    let fd = unsafe {
        libc::open(
            c_path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    // SAFETY: a non-negative result is a file descriptor this call owns.
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
}

pub(crate) fn open_dir_at(parent: &OwnedFd, name: &str) -> Option<OwnedFd> {
    let c_name = CString::new(name).ok()?;
    // SAFETY: `parent` is an open directory and `c_name` a valid C string.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    // SAFETY: a non-negative result is a file descriptor this call owns.
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Read the regular file at `components` below `dir`, at most `max` bytes.
/// `None` when any component is missing or a link, when the last one is not
/// a regular file, or when it is larger than `max`.
pub(crate) fn read_small(dir: &OwnedFd, components: &[&str], max: u64) -> Option<Vec<u8>> {
    let (last, parents) = components.split_last()?;
    let mut current: Option<OwnedFd> = None;
    for component in parents {
        let parent = current.as_ref().unwrap_or(dir);
        current = Some(open_dir_at(parent, component)?);
    }
    let parent = current.as_ref().unwrap_or(dir);
    let c_name = CString::new(*last).ok()?;
    // O_NONBLOCK: opening a FIFO put in the file's place returns at once
    // instead of waiting for a writer; the type check below then rejects it.
    // SAFETY: `parent` is an open directory and `c_name` a valid C string.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: a non-negative result is a file descriptor this call owns.
    let file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
    let metadata = file.metadata().ok()?;
    // A file with a second name may be a file from outside `.git` linked in
    // under this name; git itself never hard-links these three.
    if !metadata.is_file() || metadata.len() > max || metadata.nlink() != 1 {
        return None;
    }
    let mut bytes = Vec::new();
    // The size was checked on the open file, but the file can still grow
    // while it is read; `take` keeps the bound.
    file.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    struct Repo(PathBuf);

    impl Repo {
        fn new(tag: &str) -> Repo {
            let dir = std::env::temp_dir().join(format!(
                "sysemble-nodes-repo-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join(".git/refs/heads")).unwrap();
            Repo(dir)
        }

        fn git(&self, relative: &str) -> PathBuf {
            self.0.join(".git").join(relative)
        }

        fn write(&self, relative: &str, text: &str) {
            let path = self.git(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn commit(&self) -> Option<String> {
            read_commit(&self.0)
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_detached_head_is_read_directly() {
        let repo = Repo::new("detached");
        repo.write("HEAD", &format!("{A}\n"));
        assert_eq!(repo.commit().as_deref(), Some(A));
        // Without the final newline, and with a CRLF ending, too.
        repo.write("HEAD", A);
        assert_eq!(repo.commit().as_deref(), Some(A));
        repo.write("HEAD", &format!("{A}\r\n"));
        assert_eq!(repo.commit().as_deref(), Some(A));
        // SHA-256 repositories have 64 digits.
        let long = "c".repeat(64);
        repo.write("HEAD", &long);
        assert_eq!(repo.commit(), Some(long));
    }

    #[test]
    fn a_branch_is_looked_up_loose_first_then_packed() {
        let repo = Repo::new("branch");
        repo.write("HEAD", "ref: refs/heads/main\n");
        // Neither loose nor packed: an unborn branch.
        assert_eq!(repo.commit(), None);
        repo.write(
            "packed-refs",
            &format!("# pack-refs with: peeled fully-peeled sorted \n{B} refs/heads/other\n{A} refs/heads/main\n^{B}\n"),
        );
        assert_eq!(repo.commit().as_deref(), Some(A));
        // A loose ref wins over the packed one.
        repo.write("refs/heads/main", &format!("{B}\n"));
        assert_eq!(repo.commit().as_deref(), Some(B));
        // Branch names with slashes are directories.
        repo.write("HEAD", "ref: refs/heads/feature/x\n");
        repo.write("refs/heads/feature/x", &format!("{A}\n"));
        assert_eq!(repo.commit().as_deref(), Some(A));
    }

    #[test]
    fn a_packed_name_must_match_whole() {
        let repo = Repo::new("packed-exact");
        repo.write("HEAD", "ref: refs/heads/main\n");
        repo.write(
            "packed-refs",
            &format!("{B} refs/heads/main2\n{B} refs/heads/mai\n{B} xrefs/heads/main\n"),
        );
        assert_eq!(repo.commit(), None);
    }

    #[test]
    fn anything_that_is_not_a_full_object_name_is_unknown() {
        let repo = Repo::new("garbage");
        for head in [
            "",
            "\n",
            "abc123\n",
            &format!("{}\n", A.to_uppercase()),
            &format!("{A}\n{B}\n"),
            &format!(" {A}\n"),
            "ref: refs/heads/main\nextra\n",
            "ref:refs/heads/main\n",
        ] {
            repo.write("HEAD", head);
            repo.write("refs/heads/main", &format!("{A}\n"));
            assert_eq!(repo.commit(), None, "{head:?}");
        }
        // A ref that points at another ref is not followed.
        repo.write("HEAD", "ref: refs/heads/main\n");
        repo.write("refs/heads/main", "ref: refs/heads/other\n");
        repo.write("refs/heads/other", &format!("{A}\n"));
        assert_eq!(repo.commit(), None);
        // Bytes that are not UTF-8.
        fs::write(repo.git("HEAD"), [0xff, 0xfe, b'\n']).unwrap();
        assert_eq!(repo.commit(), None);
    }

    #[test]
    fn ref_names_cannot_walk_out_of_the_git_directory() {
        let repo = Repo::new("escape");
        // A file outside .git that holds a perfectly good object name.
        fs::write(repo.0.join("outside"), format!("{A}\n")).unwrap();
        fs::write(repo.git("inside"), format!("{A}\n")).unwrap();
        for name in [
            "refs/../../outside",
            "refs/heads/../../inside",
            "../outside",
            "/etc/hostname",
            "refs//heads/main",
            "refs/heads/./main",
            "refs/heads/ma in",
            "refs/heads/main\\x",
            "inside",
            "refs/",
        ] {
            repo.write("HEAD", &format!("ref: {name}\n"));
            assert_eq!(repo.commit(), None, "{name:?}");
        }
        assert!(!is_safe_ref_name(&format!(
            "refs/{}",
            "a".repeat(REF_NAME_MAX)
        )));
    }

    #[test]
    fn links_are_never_followed() {
        let repo = Repo::new("links");
        let secret = repo.0.join("secret");
        fs::write(&secret, format!("{A}\n")).unwrap();

        // HEAD itself is a link.
        symlink(&secret, repo.git("HEAD")).unwrap();
        assert_eq!(repo.commit(), None);
        fs::remove_file(repo.git("HEAD")).unwrap();

        // The loose ref is a link.
        repo.write("HEAD", "ref: refs/heads/main\n");
        symlink(&secret, repo.git("refs/heads/main")).unwrap();
        assert_eq!(repo.commit(), None);
        fs::remove_file(repo.git("refs/heads/main")).unwrap();

        // A directory on the way is a link.
        fs::remove_dir_all(repo.git("refs/heads")).unwrap();
        let elsewhere = repo.0.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("main"), format!("{A}\n")).unwrap();
        symlink(&elsewhere, repo.git("refs/heads")).unwrap();
        assert_eq!(repo.commit(), None);

        // packed-refs is a link.
        fs::remove_file(repo.git("refs/heads")).unwrap();
        let packed = repo.0.join("packed-elsewhere");
        fs::write(&packed, format!("{A} refs/heads/main\n")).unwrap();
        symlink(&packed, repo.git("packed-refs")).unwrap();
        assert_eq!(repo.commit(), None);
    }

    #[test]
    fn hard_linked_files_are_not_read() {
        let repo = Repo::new("hardlink");
        // A file outside `.git` holding a perfectly good object name, linked
        // in as HEAD, as a loose ref and as packed-refs in turn.
        let outside = repo.0.join("outside");
        fs::write(&outside, format!("{A}\n")).unwrap();
        fs::hard_link(&outside, repo.git("HEAD")).unwrap();
        assert_eq!(repo.commit(), None);
        fs::remove_file(repo.git("HEAD")).unwrap();

        repo.write("HEAD", "ref: refs/heads/main\n");
        fs::hard_link(&outside, repo.git("refs/heads/main")).unwrap();
        assert_eq!(repo.commit(), None);
        fs::remove_file(repo.git("refs/heads/main")).unwrap();

        let packed = repo.0.join("packed-outside");
        fs::write(&packed, format!("{A} refs/heads/main\n")).unwrap();
        fs::hard_link(&packed, repo.git("packed-refs")).unwrap();
        assert_eq!(repo.commit(), None);
        // Once the second name is gone the file is an ordinary one again.
        fs::remove_file(&packed).unwrap();
        assert_eq!(repo.commit().as_deref(), Some(A));
    }

    #[test]
    fn a_git_file_or_link_is_not_followed() {
        // Work trees and submodules have a `.git` file pointing elsewhere.
        let real = Repo::new("gitfile-real");
        real.write("HEAD", &format!("{A}\n"));
        let tree = std::env::temp_dir().join(format!(
            "sysemble-nodes-repo-gitfile-tree-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&tree);
        fs::create_dir_all(&tree).unwrap();
        fs::write(
            tree.join(".git"),
            format!("gitdir: {}\n", real.0.join(".git").display()),
        )
        .unwrap();
        assert_eq!(read_commit(&tree), None);
        fs::remove_file(tree.join(".git")).unwrap();
        symlink(real.0.join(".git"), tree.join(".git")).unwrap();
        assert_eq!(read_commit(&tree), None);
        let _ = fs::remove_dir_all(&tree);
    }

    #[test]
    fn a_fifo_in_place_of_a_file_does_not_block() {
        let repo = Repo::new("fifo");
        let head = repo.git("HEAD");
        let c_path = CString::new(head.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c_path` is a valid C string naming a path in a directory
        // this test owns.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let started = std::time::Instant::now();
        assert_eq!(repo.commit(), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));

        // The same for the loose ref and for packed-refs.
        fs::remove_file(&head).unwrap();
        repo.write("HEAD", "ref: refs/heads/main\n");
        for relative in ["refs/heads/main", "packed-refs"] {
            let path = repo.git(relative);
            let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
            // SAFETY: as above.
            assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
            let started = std::time::Instant::now();
            assert_eq!(repo.commit(), None, "{relative}");
            assert!(started.elapsed() < std::time::Duration::from_secs(2));
            fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn oversized_files_are_not_read() {
        let repo = Repo::new("big");
        // HEAD padded past the small-file limit.
        repo.write(
            "HEAD",
            &format!("{A}\n{}", " ".repeat(SMALL_FILE_MAX as usize)),
        );
        assert_eq!(repo.commit(), None);
        // packed-refs one byte past its limit: the right line is in it, but
        // the file is not read at all.
        repo.write("HEAD", "ref: refs/heads/main\n");
        let line = format!("{A} refs/heads/main\n");
        let mut packed = line.clone().into_bytes();
        packed.resize(PACKED_REFS_MAX as usize + 1, b'\n');
        fs::write(repo.git("packed-refs"), &packed).unwrap();
        assert_eq!(repo.commit(), None);
        // Exactly at the limit it is read.
        packed.truncate(PACKED_REFS_MAX as usize);
        fs::write(repo.git("packed-refs"), &packed).unwrap();
        assert_eq!(repo.commit().as_deref(), Some(A));
    }

    #[test]
    fn the_time_limit_is_kept() {
        // A limit of zero cannot be met; the answer is "unknown", at once,
        // even though the repository is perfectly readable.
        let repo = Repo::new("limit");
        repo.write("HEAD", &format!("{A}\n"));
        let started = std::time::Instant::now();
        assert_eq!(read_commit_within(&repo.0, Duration::ZERO), None);
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(
            read_commit_within(&repo.0, Duration::from_secs(5)).as_deref(),
            Some(A)
        );
    }

    #[test]
    fn missing_things_are_unknown_not_errors() {
        let missing = std::env::temp_dir().join(format!(
            "sysemble-nodes-repo-missing-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&missing);
        assert_eq!(read_commit(&missing), None);
        fs::create_dir_all(&missing).unwrap();
        // A directory that is not a repository.
        assert_eq!(read_commit(&missing), None);
        // `.git` without HEAD.
        fs::create_dir_all(missing.join(".git")).unwrap();
        assert_eq!(read_commit(&missing), None);
        let _ = fs::remove_dir_all(&missing);
    }
}
