//! Activating an already-running app instance.
//!
//! The runtime's `run/app.lock` is the only single-instance lock (contract K5);
//! the app must not add a second one. A second desktop process therefore asks
//! the *runtime* to start, sees `AlreadyRunning`, and exits. Before exiting it
//! drops a small request file in `run/`; the first instance watches that file
//! and raises its window. The file is not a lock: it is removed as soon as it
//! is consumed, and a stale file only causes one harmless window raise.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// File written by the second instance, consumed by the first.
pub const ACTIVATION_FILE: &str = "app.activate";

pub fn activation_path(home: &Path) -> PathBuf {
    home.join("run").join(ACTIVATION_FILE)
}

/// Ask the running instance to show its window.
pub fn request_activation(home: &Path) -> io::Result<()> {
    let run_dir = home.join("run");
    fs::create_dir_all(&run_dir)?;
    let path = activation_path(home);
    let temporary = path.with_extension("tmp");
    let written = (|| -> io::Result<()> {
        fs::write(&temporary, format!("{}\n", std::process::id()))?;
        fs::rename(&temporary, &path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written?;
    Ok(())
}

/// Consume a pending activation request. Returns `true` once per request.
pub fn take_activation(home: &Path) -> bool {
    let path = activation_path(home);
    match fs::remove_file(&path) {
        Ok(()) => true,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!(
                    "sysemble-desktop: cannot remove activation request {}: {error}",
                    path.display()
                );
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "sysemble-host-activation-{}-{id}-{tag}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_request_is_consumed_exactly_once() {
        let home = TempDir::new("once");
        assert!(!take_activation(&home.0));
        request_activation(&home.0).unwrap();
        assert!(take_activation(&home.0));
        assert!(!take_activation(&home.0));
    }

    #[test]
    fn the_request_file_lives_under_run() {
        let home = TempDir::new("path");
        assert_eq!(
            activation_path(&home.0),
            home.0.join("run").join("app.activate")
        );
    }

    #[test]
    fn a_failed_activation_request_leaves_no_temporary_file() {
        let home = TempDir::new("write-failure");
        fs::create_dir_all(home.0.join("run")).unwrap();
        let target = activation_path(&home.0);
        let temporary = target.with_extension("tmp");

        fs::create_dir(&temporary).unwrap();
        assert!(request_activation(&home.0).is_err());
        assert!(temporary.is_dir(), "the pre-existing blocker was removed");
        assert!(!target.exists());

        fs::remove_dir(&temporary).unwrap();
        fs::create_dir(&target).unwrap();
        assert!(request_activation(&home.0).is_err());
        assert!(target.is_dir());
        assert!(
            !temporary.exists(),
            "temporary activation file was left behind"
        );
    }
}
