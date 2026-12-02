//! `sysemble-guest freeze`: hold a filesystem frozen for the checkpoint window.
//!
//! The runtime starts this process, waits for the single `frozen` line on
//! stdout, pauses the VM, clones the disk, resumes the VM and then closes our
//! stdin (or lets the timer expire). We thaw in the same process that froze --
//! never in a new process, never through a system timer: while a filesystem is
//! frozen, starting processes or writing logs can block on that filesystem, and
//! a design that depends on either would be unable to thaw.
//!
//! After the freeze succeeds this process does nothing that could write to the
//! frozen filesystem: no files are opened or created, nothing is logged, and
//! stdout/stderr are pipes. The only writes between freeze and thaw are the
//! required `frozen` line on stdout.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::exit;

/// The range the runtime may ask for, in milliseconds.
const MIN_THAW_AFTER_MS: u64 = 100;
const MAX_THAW_AFTER_MS: u64 = 60_000;

#[derive(Debug)]
struct Options {
    thaw_after_ms: u64,
    path: PathBuf,
}

enum Parsed {
    Help,
    Run(Options),
}

pub fn main(args: Vec<OsString>) -> u8 {
    match parse(args) {
        Ok(Parsed::Help) => {
            println!("{}", help());
            exit::OK
        }
        Ok(Parsed::Run(opts)) => run(&opts),
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!("{}", help());
            exit::USAGE
        }
    }
}

fn parse(args: Vec<OsString>) -> Result<Parsed, String> {
    let mut thaw_after_ms: Option<u64> = None;
    let mut path = PathBuf::from("/");
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let Some(text) = arg.to_str() else {
            return Err("arguments must be valid UTF-8 (paths may be passed after --path)".into());
        };
        match text {
            "-h" | "--help" => return Ok(Parsed::Help),
            "--thaw-after-ms" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "--thaw-after-ms requires a value".to_string())?;
                thaw_after_ms = Some(parse_ms(&value)?);
            }
            "--path" => {
                path = PathBuf::from(
                    iter.next()
                        .ok_or_else(|| "--path requires a value".to_string())?,
                );
            }
            other => {
                if let Some(value) = other.strip_prefix("--thaw-after-ms=") {
                    thaw_after_ms = Some(parse_ms(&OsString::from(value))?);
                } else if let Some(value) = other.strip_prefix("--path=") {
                    path = PathBuf::from(value);
                } else {
                    return Err(format!("unknown argument: {other}"));
                }
            }
        }
    }
    let thaw_after_ms = thaw_after_ms.ok_or("--thaw-after-ms is required")?;
    if !(MIN_THAW_AFTER_MS..=MAX_THAW_AFTER_MS).contains(&thaw_after_ms) {
        return Err(format!(
            "--thaw-after-ms must be between {MIN_THAW_AFTER_MS} and {MAX_THAW_AFTER_MS} (got {thaw_after_ms})"
        ));
    }
    Ok(Parsed::Run(Options {
        thaw_after_ms,
        path,
    }))
}

fn parse_ms(value: &OsString) -> Result<u64, String> {
    value
        .to_str()
        .ok_or_else(|| "--thaw-after-ms must be a number".to_string())?
        .parse::<u64>()
        .map_err(|_| format!("--thaw-after-ms must be a number (got {value:?})"))
}

fn help() -> String {
    format!(
        "sysemble-guest freeze --thaw-after-ms <N> [--path <MOUNTPOINT>]

Freeze a filesystem so the host can clone a clean disk, hold it, then thaw it.
Linux only.

options:
  --thaw-after-ms <N>   how long to hold the freeze, {MIN_THAW_AFTER_MS}-{MAX_THAW_AFTER_MS} ms
                        (required)
  --path <MOUNTPOINT>   filesystem to freeze (default: /)
  -h, --help            print this help

behaviour:
  Runs sync(2), freezes the filesystem with FIFREEZE, prints exactly one line
  \"frozen\" to stdout and flushes it, then waits. It thaws and exits when one of
  these happens:
    * N milliseconds have passed                        reason \"timeout\"
    * stdin reaches end-of-file                         reason \"stdin-eof\"
    * SIGTERM, SIGINT or SIGHUP arrives                 reason \"sigterm\" | ...
  Every exit path after a successful freeze thaws the filesystem first. The
  last line on stderr is a one-line JSON summary, for example:
    {{\"event\":\"thawed\",\"frozen_ms\":3001,\"reason\":\"timeout\",\"thaw_ok\":true}}

exit codes:
  0  thawed normally
  1  unexpected I/O error (for example stdout closed while frozen)
  2  usage error (missing or out-of-range --thaw-after-ms)
  3  not supported on this platform (freeze needs Linux)
  4  freeze failed (not permitted, unsupported filesystem, already frozen, ...)
  5  thaw failed (the filesystem may still be frozen; the error says why)"
    )
}

#[cfg(target_os = "linux")]
fn run(opts: &Options) -> u8 {
    imp::run(opts)
}

#[cfg(not(target_os = "linux"))]
fn run(opts: &Options) -> u8 {
    eprintln!(
        "error: freeze is only available on Linux; this sysemble-guest binary was built for {} \
         (asked to freeze {} for {} ms)",
        std::env::consts::OS,
        opts.path.display(),
        opts.thaw_after_ms
    );
    exit::UNSUPPORTED
}

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::CString;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::time::{Duration, Instant};

    use crate::exit;

    use super::Options;

    // Linux ioctl numbers from <linux/fs.h>:
    //   #define FIFREEZE _IOWR('X', 119, int)   == 0xC0045877
    //   #define FITHAW   _IOWR('X', 120, int)   == 0xC0045878
    // The libc crate does not expose them, so spell out the encoding. The
    // request argument is `unsigned long` in glibc and `int` in musl, so the
    // call sites cast with `as _` and let the target pick the width.
    const FIFREEZE: u64 = 0xC004_5877;
    const FITHAW: u64 = 0xC004_5878;

    /// Signal received by the handler, 0 while none arrived.
    static PENDING_SIGNAL: AtomicI32 = AtomicI32::new(0);

    extern "C" fn on_signal(signal: libc::c_int) {
        // Async-signal-safe: only an atomic store.
        PENDING_SIGNAL.store(signal, Ordering::SeqCst);
    }

    /// A file descriptor on a frozen filesystem.
    ///
    /// `Drop` thaws as a last resort so that an early return or a panic cannot
    /// leave the filesystem frozen. It performs no allocation and no I/O other
    /// than the ioctl.
    struct FrozenFs {
        fd: libc::c_int,
        thawed: bool,
    }

    impl FrozenFs {
        fn thaw(&mut self) -> io::Result<()> {
            let mut last = None;
            for _ in 0..10 {
                let rc = unsafe { libc::ioctl(self.fd, FITHAW as _, 0) };
                if rc == 0 {
                    self.thawed = true;
                    return Ok(());
                }
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::EINTR) {
                    return Err(err);
                }
                last = Some(err);
            }
            Err(last.unwrap_or_else(|| io::Error::from_raw_os_error(libc::EINTR)))
        }
    }

    impl Drop for FrozenFs {
        fn drop(&mut self) {
            if !self.thawed {
                for _ in 0..10 {
                    if unsafe { libc::ioctl(self.fd, FITHAW as _, 0) } == 0 {
                        break;
                    }
                    if io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                        break;
                    }
                }
            }
            unsafe {
                libc::close(self.fd);
            }
        }
    }

    pub fn run(opts: &Options) -> u8 {
        match install_signal_handlers() {
            Ok(()) => {}
            Err(err) => {
                eprintln!("error: cannot install signal handlers: {err}");
                return exit::IO_ERROR;
            }
        }

        let fd = match open_path(&opts.path) {
            Ok(fd) => fd,
            Err(err) => {
                eprintln!(
                    "error: cannot open {} for freezing: {err}",
                    opts.path.display()
                );
                return exit::FREEZE_FAILED;
            }
        };

        // Flush the page cache before freezing: the host is about to clone the
        // disk and the clone must contain everything written so far.
        unsafe { libc::sync() };

        if let Err(err) = freeze(fd) {
            let message = describe_freeze_error(&err, &opts.path);
            eprintln!("error: {message}");
            unsafe { libc::close(fd) };
            return exit::FREEZE_FAILED;
        }

        let mut frozen = FrozenFs { fd, thawed: false };
        let frozen_at = Instant::now();

        // The one required line. Write with libc directly so that no stdio
        // buffer is allocated or flushed while the filesystem is frozen.
        if let Err(err) = write_stdout(b"frozen\n") {
            thaw_and_report(&mut frozen, frozen_at, "stdout-error");
            eprintln!("error: cannot print \"frozen\": {err}");
            return exit::IO_ERROR;
        }

        let reason = wait(opts.thaw_after_ms, frozen_at);
        let frozen_ms = frozen_at.elapsed().as_millis() as u64;

        match frozen.thaw() {
            Ok(()) => {
                print_summary(frozen_ms, reason, true);
                exit::OK
            }
            Err(err) => {
                eprintln!("error: thawing after {frozen_ms} ms failed: {err}");
                print_summary(frozen_ms, reason, false);
                exit::THAW_FAILED
            }
        }
    }

    fn freeze(fd: libc::c_int) -> io::Result<()> {
        let mut last = None;
        for _ in 0..10 {
            let rc = unsafe { libc::ioctl(fd, FIFREEZE as _, 0) };
            if rc == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EINTR) {
                return Err(err);
            }
            last = Some(err);
        }
        Err(last.unwrap_or_else(|| io::Error::from_raw_os_error(libc::EINTR)))
    }

    fn open_path(path: &Path) -> io::Result<libc::c_int> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a directory / mount point",
            ));
        }
        let cpath = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))?;
        let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(fd)
        }
    }

    fn describe_freeze_error(err: &io::Error, path: &Path) -> String {
        let hint = match err.raw_os_error().unwrap_or(0) {
            libc::EPERM | libc::EACCES => {
                "freezing needs root (CAP_SYS_ADMIN); run this as root in the guest"
            }
            libc::EBUSY => "the filesystem is already frozen",
            libc::EOPNOTSUPP => "this filesystem does not support freezing (FIFREEZE)",
            libc::ENOTTY | libc::ENOSYS => {
                "this path is not on a filesystem that supports the FIFREEZE ioctl"
            }
            libc::ENODEV | libc::ENXIO => "the path is not on a mounted filesystem",
            _ => "",
        };
        if hint.is_empty() {
            format!("cannot freeze {}: {err}", path.display())
        } else {
            format!("cannot freeze {}: {err} ({hint})", path.display())
        }
    }

    fn write_stdout(bytes: &[u8]) -> io::Result<()> {
        let mut rest = bytes;
        while !rest.is_empty() {
            let n = unsafe { libc::write(1, rest.as_ptr().cast(), rest.len()) };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(err);
            }
            rest = &rest[n as usize..];
        }
        Ok(())
    }

    fn wait(limit_ms: u64, frozen_at: Instant) -> &'static str {
        let deadline = frozen_at + Duration::from_millis(limit_ms);
        loop {
            let signal = PENDING_SIGNAL.load(Ordering::SeqCst);
            if signal != 0 {
                return signal_reason(signal);
            }
            let now = Instant::now();
            if now >= deadline {
                return "timeout";
            }
            let remaining = deadline.saturating_duration_since(now);
            let timeout_ms = remaining.as_millis().clamp(1, 1000) as libc::c_int;
            let mut pollfd = libc::pollfd {
                fd: 0,
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut pollfd, 1, timeout_ms) };
            if ready < 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                // stdin cannot be watched: do not stay frozen forever.
                return "stdin-eof";
            }
            if ready == 0 {
                continue;
            }
            if pollfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
            {
                let mut buf = [0u8; 64];
                let n = unsafe { libc::read(0, buf.as_mut_ptr().cast(), buf.len()) };
                if n == 0 {
                    return "stdin-eof";
                }
                if n < 0 {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() == Some(libc::EINTR) {
                        continue;
                    }
                    return "stdin-eof";
                }
                // Data on stdin is not a request; keep waiting.
            }
        }
    }

    fn signal_reason(signal: libc::c_int) -> &'static str {
        match signal {
            libc::SIGTERM => "sigterm",
            libc::SIGINT => "sigint",
            libc::SIGHUP => "sighup",
            _ => "signal",
        }
    }

    fn thaw_and_report(frozen: &mut FrozenFs, frozen_at: Instant, reason: &str) {
        let frozen_ms = frozen_at.elapsed().as_millis() as u64;
        match frozen.thaw() {
            Ok(()) => print_summary(frozen_ms, reason, true),
            Err(err) => {
                eprintln!("error: thawing after {frozen_ms} ms failed: {err}");
                print_summary(frozen_ms, reason, false);
            }
        }
    }

    /// Exactly one machine-readable line on stderr.
    fn print_summary(frozen_ms: u64, reason: &str, thaw_ok: bool) {
        let event = if thaw_ok { "thawed" } else { "thaw-failed" };
        eprintln!(
            "{{\"event\":\"{event}\",\"frozen_ms\":{frozen_ms},\"reason\":\"{reason}\",\"thaw_ok\":{thaw_ok}}}"
        );
    }

    fn install_signal_handlers() -> io::Result<()> {
        let handler: extern "C" fn(libc::c_int) = on_signal;
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = handler as usize;
        // No SA_RESTART: a signal must interrupt poll() so we notice it.
        action.sa_flags = 0;
        unsafe {
            libc::sigemptyset(&mut action.sa_mask);
        }
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            if unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn ioctl_numbers_match_linux_uapi() {
            // `_IOWR('X', 119/120, int)` from <linux/fs.h>, confirmed with
            // strace on util-linux's fsfreeze.
            assert_eq!(FIFREEZE, 0xC004_5877);
            assert_eq!(FITHAW, 0xC004_5878);
        }
    }
}
