//! Single-instance lock and stale-socket detection.
//!
//! `run/app.lock` is an advisory `flock` held for the lifetime of the runtime.
//! A second runtime in the same home fails immediately with a clear reason;
//! a lock left behind by a killed process is released by the kernel.
//!
//! `run/api.sock` may also be left behind by `kill -9`. Before binding we
//! connect to it: a refused connection is a dead socket and is removed; a
//! connection that answers (or even accepts without answering) is treated as a
//! live runtime and startup fails rather than stealing it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;

/// Errors from taking the single-instance lock.
#[derive(Debug)]
pub enum LockError {
    Busy { path: PathBuf },
    Io { path: PathBuf, source: io::Error },
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::Busy { path } => write!(
                f,
                "another Sysemble runtime is already running (lock {} is held)",
                path.display()
            ),
            LockError::Io { path, source } => {
                write!(f, "cannot open lock {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for LockError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LockError::Io { source, .. } => Some(source),
            LockError::Busy { .. } => None,
        }
    }
}

/// The held `flock`. Dropping it releases the lock.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    /// Take the exclusive lock without blocking.
    pub fn acquire(path: &Path) -> Result<Self, LockError> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
            .map_err(|source| LockError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));

        // SAFETY: `flock` only needs a valid file descriptor.
        let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if result != 0 {
            let error = io::Error::last_os_error();
            let raw = error.raw_os_error();
            if raw == Some(libc::EWOULDBLOCK) || raw == Some(libc::EAGAIN) {
                return Err(LockError::Busy {
                    path: path.to_path_buf(),
                });
            }
            return Err(LockError::Io {
                path: path.to_path_buf(),
                source: error,
            });
        }

        // Informational only; the lock itself is authoritative.
        let _ = file.set_len(0);
        let _ = writeln!(file, "{}", std::process::id());
        let _ = file.sync_data();
        Ok(Self { _file: file })
    }
}

/// Whether an existing socket has a live listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketProbe {
    Alive,
    Dead,
}

/// Probe `path` by connecting and sending a `hello`.
///
/// Conservative on purpose: a connection that is accepted but never answers
/// counts as alive, so a hung runtime is never silently replaced.
pub fn probe_socket(path: &Path) -> SocketProbe {
    let stream = match UnixStream::connect(path) {
        Ok(stream) => stream,
        Err(error) => {
            return match error.kind() {
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound => SocketProbe::Dead,
                _ => SocketProbe::Alive,
            }
        }
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(750)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(750)));
    let request = json!({
        "v": sysemble_api::PROTOCOL_VERSION,
        "id": "probe",
        "method": "hello",
        "params": {},
        "client": {
            "cli": sysemble_api::VERSION,
            "session": "probe",
            "agent": "runtime-probe",
            "cwd": "",
        },
    });
    let mut writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(_) => return SocketProbe::Alive,
    };
    if writeln!(writer, "{request}").is_err() {
        return SocketProbe::Alive;
    }
    let _ = writer.flush();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(0) => SocketProbe::Alive,
        Ok(_) => SocketProbe::Alive,
        Err(error)
            if error.kind() == io::ErrorKind::WouldBlock
                || error.kind() == io::ErrorKind::TimedOut =>
        {
            SocketProbe::Alive
        }
        Err(_) => SocketProbe::Alive,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    fn temp_path(tag: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let counter = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::env::temp_dir().join(format!("sysemble-{}-{tag}-{counter}", std::process::id()))
    }

    #[test]
    fn second_lock_in_the_same_home_is_refused() {
        let path = temp_path("busy.lock");
        let _first = InstanceLock::acquire(&path).expect("first lock");
        let second = InstanceLock::acquire(&path);
        match second {
            Err(LockError::Busy { .. }) => {}
            other => panic!("expected Busy, got {other:?}"),
        }
        let _ = fs::remove_file(path);
    }

    #[test]
    fn lock_is_released_when_dropped() {
        let path = temp_path("release.lock");
        {
            let _first = InstanceLock::acquire(&path).expect("first lock");
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let _second = loop {
            match InstanceLock::acquire(&path) {
                Ok(lock) => break lock,
                Err(LockError::Busy { .. }) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("second lock after drop: {error}"),
            }
        };
        let _ = fs::remove_file(path);
    }

    #[test]
    fn socket_file_without_listener_is_dead() {
        let path = temp_path("dead.sock");
        {
            let listener = UnixListener::bind(&path).expect("bind");
            drop(listener);
        }
        assert!(path.exists());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if probe_socket(&path) == SocketProbe::Dead {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "a socket file with no listener stayed alive"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = fs::remove_file(path);
    }

    #[test]
    fn listener_without_answer_is_alive() {
        let path = temp_path("alive.sock");
        let listener = UnixListener::bind(&path).expect("bind");
        let thread = std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                // Accept and do not answer: the conservative probe must say alive.
                std::thread::sleep(Duration::from_millis(100));
                drop(stream);
            }
        });
        assert_eq!(probe_socket(&path), SocketProbe::Alive);
        let _ = thread.join();
        let _ = fs::remove_file(path);
    }
}
