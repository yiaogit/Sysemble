//! Locating and launching the `sysemble-vm` helper.
//!
//! `env up` must return while the helper keeps running, so the real launcher
//! starts it in a new session (`setsid`) with stdout/stderr appended to
//! `<state>/logs/helper.log`. Tests inject a fake [`Launcher`] and never start a
//! VM.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::EnvError;

/// One helper process to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    /// The helper executable.
    pub program: PathBuf,
    /// Arguments after the program name.
    pub args: Vec<String>,
    /// File that receives the helper's stdout and stderr (append).
    pub log: PathBuf,
    /// Working directory for the helper.
    pub cwd: Option<PathBuf>,
}

/// A started helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Launched {
    pub pid: i32,
}

/// Starts the helper as a detached process.
pub trait Launcher: Send + Sync {
    fn launch(&self, spec: &LaunchSpec) -> Result<Launched, EnvError>;
}

/// The production launcher.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealLauncher;

impl Launcher for RealLauncher {
    fn launch(&self, spec: &LaunchSpec) -> Result<Launched, EnvError> {
        if let Some(parent) = spec.log.parent() {
            std::fs::create_dir_all(parent).map_err(|source| EnvError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&spec.log)
            .map_err(|source| EnvError::Io {
                path: spec.log.clone(),
                source,
            })?;

        let mut command = Command::new(&spec.program);
        command.args(&spec.args);
        command.stdin(Stdio::null());
        command.stdout(Stdio::from(log.try_clone().map_err(|source| {
            EnvError::Io {
                path: spec.log.clone(),
                source,
            }
        })?));
        command.stderr(Stdio::from(log));
        if let Some(cwd) = &spec.cwd {
            command.current_dir(cwd);
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: setsid(2) takes no arguments and only affects the child
            // between fork and exec. It detaches the helper into its own
            // session so it survives the CLI exiting and is not killed by
            // SIGINT/SIGTERM sent to the CLI's process group.
            unsafe {
                command.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }

        let mut child = command.spawn().map_err(|source| EnvError::Io {
            path: spec.program.clone(),
            source,
        })?;
        let pid = child.id() as i32;
        // Reap the detached helper while this CLI process is alive. Otherwise
        // an early exit leaves a zombie, `kill(pid, 0)` keeps succeeding, and
        // `env up` waits out the whole readiness budget before reporting a
        // timeout instead of "helper exited".
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(Launched { pid })
    }
}

/// The documented helper search order:
///
/// 1. `SYSEMBLE_VM_HELPER`;
/// 2. `sysemble-vm` next to the current executable;
/// 3. `../Helpers/sysemble-vm` (inside a `.app` bundle);
/// 4. `sysemble-vm` on `PATH`.
pub fn find_helper(
    explicit: Option<&OsStr>,
    executable: &Path,
    path_env: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(value) = explicit.filter(|value| !value.is_empty()) {
        return Some(crate::envfile::absolutize(Path::new(value)));
    }

    if let Some(directory) = executable.parent() {
        let sibling = directory.join("sysemble-vm");
        if is_executable(&sibling) {
            return Some(sibling);
        }
        let bundled = directory.join("..").join("Helpers").join("sysemble-vm");
        if is_executable(&bundled) {
            return Some(crate::envfile::normalize(&bundled));
        }
    }

    if let Some(path) = path_env {
        for directory in std::env::split_paths(path) {
            let candidate = directory.join("sysemble-vm");
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Resolve the helper or return a readable error with the build command.
pub fn resolve_helper(explicit: Option<&OsStr>, executable: &Path) -> Result<PathBuf, EnvError> {
    let path_env = std::env::var_os("PATH");
    let found = find_helper(explicit, executable, path_env.as_deref());
    match found {
        Some(path) if is_executable(&path) => Ok(path),
        Some(path) => Err(EnvError::helper(format!(
            "{}\n`{}` is not an executable file.",
            helper_missing_message(),
            path.display()
        ))),
        None => Err(EnvError::helper(helper_missing_message())),
    }
}

/// The exact text shown when the helper cannot be found.
pub fn helper_missing_message() -> String {
    let (build, binary) = if cfg!(target_os = "linux") {
        (
            "cargo build --release --manifest-path engine/vm/linux/Cargo.toml",
            "engine/vm/linux/target/release/sysemble-vm",
        )
    } else {
        (
            "bash engine/vm/macos/build.sh",
            "engine/vm/macos/.build/release/sysemble-vm",
        )
    };
    format!(
        "sysemble-vm helper not found. Set SYSEMBLE_VM_HELPER to the helper binary, or build it:\n  \
         {build}\n\
         The release binary is {binary}.\n\
         (looked next to the CLI, in ../Helpers/sysemble-vm, and on PATH)"
    )
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        static NEXT_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sysemble-launcher-{}-{id}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn executable(path: &Path) {
        use std::io::Write as _;
        use std::process::{Command, Stdio};
        let mut child = Command::new("sh")
            .arg("-c")
            .arg("cat > \"$1\" && chmod 755 \"$1\"")
            .arg("sh")
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .expect("spawn executable writer");
        child
            .stdin
            .take()
            .expect("writer stdin")
            .write_all(b"#!/bin/sh\nexit 0\n")
            .expect("write executable");
        assert!(
            child.wait().expect("wait writer").success(),
            "cannot write executable {}",
            path.display()
        );
    }

    #[test]
    fn explicit_override_wins() {
        let dir = temp_dir("explicit");
        let helper = dir.join("my-helper");
        executable(&helper);
        let found = find_helper(Some(helper.as_os_str()), &dir.join("sysemble"), None);
        assert_eq!(found, Some(helper));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_the_sibling_and_bundle_layouts() {
        let dir = temp_dir("layouts");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let cli = bin.join("sysemble");
        std::fs::write(&cli, "").unwrap();

        std::fs::write(bin.join("sysemble-vm"), "").unwrap();
        #[cfg(unix)]
        executable(&bin.join("sysemble-vm"));
        assert_eq!(find_helper(None, &cli, None), Some(bin.join("sysemble-vm")));
        std::fs::remove_file(bin.join("sysemble-vm")).unwrap();

        let helpers = dir.join("Helpers");
        std::fs::create_dir_all(&helpers).unwrap();
        executable(&helpers.join("sysemble-vm"));
        assert_eq!(
            find_helper(None, &cli, None),
            Some(helpers.join("sysemble-vm"))
        );

        std::fs::remove_file(helpers.join("sysemble-vm")).unwrap();
        assert_eq!(find_helper(None, &cli, None), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn falls_back_to_path() {
        let dir = temp_dir("path");
        let path_dir = dir.join("path");
        std::fs::create_dir_all(&path_dir).unwrap();
        let helper = path_dir.join("sysemble-vm");
        executable(&helper);

        let cli = dir.join("bin/sysemble");
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        let path_env = std::env::join_paths([&path_dir]).unwrap();
        assert_eq!(
            find_helper(None, &cli, Some(&path_env)),
            Some(helper.clone())
        );

        // A non-executable candidate is skipped.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert_eq!(find_helper(None, &cli, Some(&path_env)), None);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_helper_is_readable() {
        let message = helper_missing_message();
        assert!(message.contains("SYSEMBLE_VM_HELPER"));
        #[cfg(not(target_os = "linux"))]
        assert!(message.contains("engine/vm/macos/build.sh"));
        #[cfg(target_os = "linux")]
        assert!(message.contains("engine/vm/linux/target/release/sysemble-vm"));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_missing_helper_says_how_to_build_the_macos_one() {
        assert_eq!(
            helper_missing_message(),
            "sysemble-vm helper not found. Set SYSEMBLE_VM_HELPER to the helper binary, or build it:\n  bash engine/vm/macos/build.sh\nThe release binary is engine/vm/macos/.build/release/sysemble-vm.\n(looked next to the CLI, in ../Helpers/sysemble-vm, and on PATH)"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_helper_says_how_to_build_the_linux_one() {
        assert_eq!(
            helper_missing_message(),
            "sysemble-vm helper not found. Set SYSEMBLE_VM_HELPER to the helper binary, or build it:\n  cargo build --release --manifest-path engine/vm/linux/Cargo.toml\nThe release binary is engine/vm/linux/target/release/sysemble-vm.\n(looked next to the CLI, in ../Helpers/sysemble-vm, and on PATH)"
        );
    }

    #[test]
    fn real_launcher_reaps_a_short_lived_helper() {
        let dir = temp_dir("reap");
        let spec = LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args: vec!["-c".to_string(), "exit 0".to_string()],
            log: dir.join("helper.log"),
            cwd: Some(dir.clone()),
        };
        let launched = RealLauncher.launch(&spec).unwrap();
        assert!(
            crate::process::wait_gone(launched.pid, std::time::Duration::from_secs(2)),
            "an exited helper must not remain a zombie"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn real_launcher_detaches_and_captures_the_log() {
        let dir = temp_dir("real");
        let spec = LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args: vec![
                "-c".to_string(),
                "printf 'helper-started\\n'; sleep 0.2".to_string(),
            ],
            log: dir.join("logs/helper.log"),
            cwd: Some(dir.clone()),
        };
        let launched = RealLauncher.launch(&spec).unwrap();
        assert!(launched.pid > 0);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut seen = String::new();
        while std::time::Instant::now() < deadline {
            seen = std::fs::read_to_string(&spec.log).unwrap_or_default();
            if seen.contains("helper-started") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(seen.contains("helper-started"), "log: {seen:?}");
        let _ = crate::process::wait_gone(launched.pid, std::time::Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
