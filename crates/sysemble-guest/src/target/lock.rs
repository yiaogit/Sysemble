//! `flock`-based mutual exclusion from 0008 section 2.2.

use std::fs::{self, File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::target::error::Failure;

pub struct Lock {
    _file: File,
}

/// The state-directory lock lives next to the directory, so deleting the
/// directory does not delete the lock file.
pub fn state_lock_path(state_dir: &Path) -> PathBuf {
    let mut text = state_dir.as_os_str().to_os_string();
    text.push(".lock");
    PathBuf::from(text)
}

pub fn lock(path: &Path, timeout: Duration, what: &str) -> Result<Lock, Failure> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            Failure::internal(format!("cannot create {}: {error}", parent.display()))
        })?;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|error| Failure::internal(format!("cannot open {}: {error}", path.display())))?;
    let deadline = Instant::now() + timeout;
    loop {
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            return Ok(Lock { _file: file });
        }
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EWOULDBLOCK)
            && error.raw_os_error() != Some(libc::EAGAIN)
            && error.raw_os_error() != Some(libc::EINTR)
        {
            return Err(Failure::internal(format!(
                "cannot lock {}: {error}",
                path.display()
            )));
        }
        if Instant::now() >= deadline {
            return Err(Failure::busy(format!("{what} is busy")));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
