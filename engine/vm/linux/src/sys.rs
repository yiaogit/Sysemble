//! Processes and small system calls that more than one module needs.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// Write everything, retrying short writes and EINTR, and ignore hard errors: a
/// parent that closed its end of a pipe must never stop a teardown half way.
pub fn write_ignoring_errors(fd: RawFd, mut bytes: &[u8]) {
    while !bytes.is_empty() {
        // SAFETY: the pointer and the length describe `bytes`.
        let written = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
        if written > 0 {
            bytes = &bytes[written as usize..];
        } else if written < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        } else {
            return;
        }
    }
}

/// One line of the human-readable log.
pub fn write_stderr(line: &str) {
    write_ignoring_errors(libc::STDERR_FILENO, format!("{line}\n").as_bytes());
}

/// The programs the helper runs. Each can be named by an environment variable,
/// which is how the tests put pretend ones in place.
#[derive(Debug, Clone, Default)]
pub struct Programs {
    pub qemu: Option<PathBuf>,
    pub virtiofsd: Option<PathBuf>,
    pub passt: Option<PathBuf>,
}

impl Programs {
    pub fn find() -> Self {
        // Distributions keep virtiofsd out of PATH, in different places.
        const VIRTIOFSD: [&str; 4] = [
            "/usr/libexec/virtiofsd",
            "/usr/lib/virtiofsd",
            "/usr/lib/qemu/virtiofsd",
            "/usr/bin/virtiofsd",
        ];
        Self {
            qemu: locate(
                "SYSEMBLE_VM_QEMU",
                "qemu-system-x86_64",
                &["/usr/libexec/qemu-kvm"],
            ),
            virtiofsd: locate("SYSEMBLE_VM_VIRTIOFSD", "virtiofsd", &VIRTIOFSD),
            passt: locate("SYSEMBLE_VM_PASST", "passt", &[]),
        }
    }
}

/// A program named by `variable` counts only when it exists: a wrong name must
/// not quietly fall back to the real program.
fn locate(variable: &str, name: &str, fallbacks: &[&str]) -> Option<PathBuf> {
    if let Some(named) = std::env::var_os(variable).filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(named)).filter(|path| is_executable(path));
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|directory| directory.join(name))
        .chain(fallbacks.iter().map(PathBuf::from))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `name` is a valid C string.
    path.is_file() && unsafe { libc::access(name.as_ptr(), libc::X_OK) } == 0
}

/// Where socket files go: short, plain ASCII, private to this user. The state
/// directory can be too long for a socket address (107 bytes) and may hold
/// characters that `ssh`'s ProxyCommand would have to quote.
pub fn socket_dir() -> io::Result<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| {
            let text = path.as_os_str().as_bytes();
            path.is_absolute()
                && text.len() <= 48
                && text
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"/-_.".contains(byte))
        });
    match runtime {
        Some(runtime) if runtime.is_dir() => private(runtime.join("sysemble")),
        _ => temporary_dir(),
    }
}

/// Where a file goes that passt itself makes. AppArmor's profile for it lets it
/// write below /tmp and in a home directory, and the state directory can be
/// anywhere (LX17).
pub fn temporary_dir() -> io::Result<PathBuf> {
    // SAFETY: getuid cannot fail.
    private(PathBuf::from(format!("/tmp/sysemble-{}", unsafe {
        libc::getuid()
    })))
}

/// This directory, made if it is not there, and nobody else's.
fn private(directory: PathBuf) -> io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    match std::fs::DirBuilder::new().mode(0o700).create(&directory) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    // /tmp is everybody's: a directory somebody else made is not ours to use.
    let found = std::fs::symlink_metadata(&directory)?;
    // SAFETY: getuid cannot fail.
    if !found.is_dir() || found.uid() != unsafe { libc::getuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} does not belong to this user", directory.display()),
        ));
    }
    if found.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(directory)
}

/// A short name for a path: 16 hexadecimal digits, the same every time (FNV-1a).
pub fn digest(path: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.as_os_str().as_bytes() {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// A connected pair of stream sockets, both closed on exec.
pub fn stream_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut pair = [0; 2];
    // SAFETY: `pair` has room for the two descriptors, which are then owned here.
    unsafe {
        if libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
            pair.as_mut_ptr(),
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok((OwnedFd::from_raw_fd(pair[0]), OwnedFd::from_raw_fd(pair[1])))
    }
}

/// Write to a socket and hand a descriptor over with it.
pub fn write_with(socket: &UnixStream, bytes: &[u8], passed: BorrowedFd<'_>) -> io::Result<usize> {
    const LENGTH: libc::c_uint = std::mem::size_of::<RawFd>() as libc::c_uint;
    let mut content = libc::iovec {
        iov_base: bytes.as_ptr().cast_mut().cast(),
        iov_len: bytes.len(),
    };
    // Aligned, and more than the one header and descriptor need.
    let mut control = [0_u64; 8];
    // SAFETY: the message points to `content` and `control`, which outlive the
    // call; `sendmsg` only reads them. The header lies inside `control`.
    let written = unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &mut content;
        message.msg_iovlen = 1;
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = libc::CMSG_SPACE(LENGTH) as _;
        let header = libc::CMSG_FIRSTHDR(&message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(LENGTH) as _;
        libc::CMSG_DATA(header)
            .cast::<RawFd>()
            .write_unaligned(passed.as_raw_fd());
        libc::sendmsg(socket.as_raw_fd(), &message, libc::MSG_NOSIGNAL)
    };
    usize::try_from(written).map_err(|_| io::Error::last_os_error())
}

/// A child that cannot outlive the helper, and whose output goes to a log file.
///
/// The kernel sends it SIGKILL when the *thread* that started it ends, so
/// `spawn` is for the main thread only.
#[derive(Debug)]
pub struct ManagedChild {
    log: PathBuf,
    child: Child,
    status: Option<ExitStatus>,
}

impl ManagedChild {
    /// `inherit` lists the descriptors the child gets, under the same numbers.
    /// Everything else the helper has open must be closed on exec, which is what
    /// Rust's own files and sockets are.
    pub fn spawn(
        program: &Path,
        arguments: &[OsString],
        inherit: &[RawFd],
        log: &Path,
    ) -> io::Result<Self> {
        let output = File::create(log)?;
        let mut command = Command::new(program);
        command
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(output)
            // Ctrl-C in a terminal reaches the whole foreground group. Only the
            // helper may hear it, or the guest would lose its orderly shutdown.
            .process_group(0);
        let inherit = inherit.to_vec();
        // SAFETY: getpid cannot fail; the closure only makes async-signal-safe
        // calls and reads memory that was allocated before the fork.
        unsafe {
            let parent = libc::getpid();
            command.pre_exec(move || {
                // `serve` blocks SIGTERM and SIGINT and ignores SIGPIPE for
                // itself; a program inherits both unless they are undone.
                let mut nothing: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut nothing);
                if libc::sigprocmask(libc::SIG_SETMASK, &nothing, std::ptr::null_mut()) != 0
                    || libc::signal(libc::SIGPIPE, libc::SIG_DFL) == libc::SIG_ERR
                {
                    return Err(io::Error::last_os_error());
                }
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(io::Error::last_os_error());
                }
                // The parent may have died before the line above.
                if libc::getppid() != parent {
                    libc::_exit(1);
                }
                for fd in &inherit {
                    if libc::fcntl(*fd, libc::F_SETFD, 0) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        Ok(Self {
            log: log.to_owned(),
            child: command.spawn()?,
            status: None,
        })
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// The exit status, once there is one. Never blocks.
    pub fn poll(&mut self) -> Option<ExitStatus> {
        if self.status.is_none() {
            self.status = self.child.try_wait().ok().flatten();
        }
        self.status
    }

    pub fn wait_for(&mut self, timeout: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + timeout;
        while self.poll().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        self.status
    }

    /// Give it `grace` to leave by itself, then SIGKILL. It is reaped either way.
    pub fn end(&mut self, grace: Duration) -> Option<ExitStatus> {
        if self.wait_for(grace).is_none() {
            let _ = self.child.kill();
            self.status = self.child.wait().ok();
        }
        self.status
    }

    /// The end of what it printed, for error messages.
    pub fn log_tail(&self) -> String {
        tail(&self.log, 20)
    }
}

impl Drop for ManagedChild {
    fn drop(&mut self) {
        self.end(Duration::ZERO);
    }
}

/// The last lines of a text file, without reading more than its last 256 KiB.
pub fn tail(path: &Path, lines: usize) -> String {
    use std::io::{Read, Seek, SeekFrom};
    const WINDOW: u64 = 256 * 1024;
    let read = || -> io::Result<String> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let start = size.saturating_sub(WINDOW);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(match text.split_once('\n') {
            // The window may begin in the middle of a line.
            Some((_, rest)) if start > 0 => rest.to_owned(),
            _ => text,
        })
    };
    let text = read().unwrap_or_default();
    let all: Vec<&str> = text.trim_end().lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

pub fn os(value: impl AsRef<OsStr>) -> OsString {
    value.as_ref().to_owned()
}

/// Whether a descriptor has something to read, waiting at most `timeout`.
pub fn readable(fd: &impl AsRawFd, timeout: Duration) -> bool {
    let mut entry = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let millis = timeout.as_millis().min(i32::MAX as u128) as libc::c_int;
    // SAFETY: `entry` is one valid pollfd.
    unsafe { libc::poll(&mut entry, 1, millis) > 0 }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A new empty directory, removed again when the value is dropped.
    pub(crate) struct TempDir(pub PathBuf);

    impl TempDir {
        pub(crate) fn new(label: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "sysemble-vm-{label}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).expect("a new directory");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn shell(directory: &TempDir, script: &str, inherit: &[RawFd]) -> ManagedChild {
        ManagedChild::spawn(
            Path::new("/bin/sh"),
            &[os("-c"), os(script)],
            inherit,
            &directory.0.join("log"),
        )
        .expect("a shell")
    }

    #[test]
    fn a_child_is_watched_and_its_output_kept() {
        let directory = TempDir::new("child");
        let mut child = shell(&directory, "echo out; echo err >&2; exit 3", &[]);
        assert_eq!(
            child
                .wait_for(Duration::from_secs(5))
                .and_then(|s| s.code()),
            Some(3)
        );
        assert_eq!(child.log_tail(), "out\nerr");
    }

    #[test]
    fn a_child_that_does_not_leave_is_killed_and_reaped() {
        let directory = TempDir::new("stubborn");
        let mut child = shell(&directory, "trap '' TERM; while :; do sleep 1; done", &[]);
        assert!(child.poll().is_none());
        let status = child.end(Duration::from_millis(20)).expect("a status");
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(libc::SIGKILL)
        );
    }

    #[test]
    fn a_child_has_a_process_group_of_its_own() {
        let directory = TempDir::new("group");
        let mut child = shell(&directory, "sleep 5", &[]);
        // SAFETY: getpgid only reads, and the child has not been reaped.
        let group = unsafe { libc::getpgid(child.id() as libc::pid_t) };
        assert_eq!(group, child.id() as libc::pid_t);
        child.end(Duration::ZERO);
    }

    #[test]
    fn only_the_named_descriptors_reach_a_child() {
        let directory = TempDir::new("inherit");
        let (one, two) = stream_pair().expect("a pair");
        let script = format!(
            "test -e /proc/self/fd/{} && ! test -e /proc/self/fd/{}",
            one.as_raw_fd(),
            two.as_raw_fd()
        );
        let mut child = shell(&directory, &script, &[one.as_raw_fd()]);
        assert!(child
            .wait_for(Duration::from_secs(5))
            .expect("a status")
            .success());
    }

    #[test]
    fn a_digest_is_short_and_stable() {
        assert_eq!(digest(Path::new("")), "cbf29ce484222325");
        assert_eq!(digest(Path::new("/状态/一")).len(), 16);
        assert_ne!(digest(Path::new("/a")), digest(Path::new("/b")));
    }

    #[test]
    fn the_tail_of_a_log_is_its_last_lines() {
        let directory = TempDir::new("tail");
        let log = directory.0.join("log");
        std::fs::write(&log, "1\n2\n3\n\n").expect("a log");
        assert_eq!(tail(&log, 2), "2\n3");
        assert_eq!(tail(&directory.0.join("missing"), 2), "");
    }
}
