//! Shared helpers for the integration tests.
//!
//! Every test builds its own pair of directory trees under the system temp
//! directory; nothing is written into the repository.

#![allow(dead_code)]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(label: &str) -> TempDir {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        // Always use the system temporary directory (/tmp on the unix targets).
        // TMPDIR is deliberately ignored: a test harness may point it into a
        // read-only source checkout, and the fixtures must never be written
        // next to the sources.
        let base = PathBuf::from("/tmp");
        let base = if base.is_dir() {
            base
        } else {
            std::env::temp_dir()
        };
        let path = base.join(format!(
            "sysemble-guest-test-{}-{}-{}",
            std::process::id(),
            id,
            label
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        TempDir { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn join(&self, relative: &str) -> PathBuf {
        self.path.join(relative)
    }

    pub fn mkdir(&self, relative: &str) -> PathBuf {
        let path = self.join(relative);
        fs::create_dir_all(&path).expect("create directory");
        path
    }

    pub fn write(&self, relative: &str, contents: &[u8]) -> PathBuf {
        let path = self.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent directory");
        }
        fs::write(&path, contents).expect("write file");
        path
    }

    /// Create a file using raw name bytes (for non-UTF-8 and control chars).
    /// APFS rejects names that are not valid UTF-8, so this can fail on macOS;
    /// the caller decides whether to skip.
    pub fn try_write_bytes(&self, relative: &[u8], contents: &[u8]) -> std::io::Result<PathBuf> {
        let path = self.path.join(OsStr::from_bytes(relative));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, contents)?;
        Ok(path)
    }

    pub fn symlink(&self, target: &str, relative: &str) {
        let path = self.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent directory");
        }
        std::os::unix::fs::symlink(target, path).expect("create symlink");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        remove_tree(&self.path);
    }
}

/// Make every directory in `root` owner-writable without following symlinks,
/// then remove the tree. If it still cannot be removed, say which directory
/// and what the error was; a test's cleanup does not panic.
pub fn remove_tree(root: &Path) {
    fn open_dirs(dir: &Path) -> std::io::Result<()> {
        let metadata = fs::symlink_metadata(dir)?;
        if !metadata.file_type().is_dir() {
            return Ok(());
        }
        let mode = metadata.permissions().mode();
        if mode & 0o700 != 0o700 {
            fs::set_permissions(dir, fs::Permissions::from_mode(mode | 0o700))?;
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                open_dirs(&entry.path())?;
            }
        }
        Ok(())
    }
    let _ = open_dirs(root);
    if let Err(error) = fs::remove_dir_all(root) {
        if error.kind() != std::io::ErrorKind::NotFound {
            eprintln!(
                "could not remove the temporary directory {}: {error}",
                root.display()
            );
        }
    }
}

pub struct Run {
    pub status: std::process::ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    pub fn code(&self) -> i32 {
        self.status.code().unwrap_or(-1)
    }
}

/// The tool under test. It puts its own path on command lines and has only a
/// path of plain characters for that, as the one in a workspace is
/// (`/run/sysemble-tools/`). Where the build directory's is another, the tests
/// run a copy in the temporary directory, which goes when they end.
pub fn bin() -> &'static str {
    static BIN: OnceLock<String> = OnceLock::new();
    BIN.get_or_init(|| {
        let built = env!("CARGO_BIN_EXE_sysemble-guest");
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte);
        if built.bytes().all(plain) {
            return built.to_string();
        }
        let _ = COPIED.set(TempDir::new("bin"));
        extern "C" fn at_the_end() {
            if let Some(dir) = COPIED.get() {
                remove_tree(dir.path());
            }
        }
        // SAFETY: the function may be called at any time and does not unwind.
        unsafe { libc::atexit(at_the_end) };
        let copy = COPIED.get().unwrap().join("sysemble-guest");
        // By another program: a file this process has open for writing cannot
        // be run, nor while a child that was started meanwhile still has it.
        let copied = Command::new("cp").arg(built).arg(&copy).status();
        assert!(copied.is_ok_and(|status| status.success()), "copy the tool");
        copy.to_str().unwrap().to_string()
    })
}

static COPIED: OnceLock<TempDir> = OnceLock::new();

pub fn run<I, S>(args: I) -> Run
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let output = Command::new(bin())
        .args(args)
        .output()
        .expect("run sysemble-guest");
    Run {
        status: output.status,
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

pub fn diff(old: &Path, new: &Path, extra: &[&str]) -> Run {
    let mut args: Vec<OsString> = vec![
        "diff".into(),
        "--old".into(),
        old.as_os_str().to_os_string(),
        "--new".into(),
        new.as_os_str().to_os_string(),
    ];
    for argument in extra {
        args.push((*argument).into());
    }
    run(args)
}

pub fn diff_json(old: &Path, new: &Path) -> serde_json::Value {
    let run = diff(old, new, &["--json"]);
    assert_eq!(
        run.code(),
        0,
        "diff failed: stdout={} stderr={}",
        run.stdout,
        run.stderr
    );
    serde_json::from_str(&run.stdout)
        .unwrap_or_else(|err| panic!("invalid JSON ({err}): {}", run.stdout))
}

/// The byte-identical-comparison form of a `--json` run: the measured timings
/// are the only fields that may differ between two runs of the same input
/// (they are measurements, not data). Everything else must be identical.
pub fn normalized_json(run: &Run) -> String {
    let mut value: serde_json::Value =
        serde_json::from_str(&run.stdout).expect("valid JSON output");
    if let Some(stats) = value.get_mut("stats") {
        stats["timings_ms"] = serde_json::json!({
            "total": 0.0, "scan_old": 0.0, "scan_new": 0.0, "compare": 0.0,
            "digest": 0.0, "packages": 0.0, "services": 0.0, "accounts": 0.0,
            "content": 0.0
        });
    }
    serde_json::to_string_pretty(&value).expect("serialize")
}

/// Text output with the measured `timings:` line masked, for the same reason.
pub fn normalized_text(run: &Run) -> String {
    run.stdout
        .lines()
        .map(|line| {
            if line.starts_with("timings:") {
                "timings: <measured>".to_string()
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn paths(value: &serde_json::Value, section: &str, list: &str) -> Vec<String> {
    value[section][list]
        .as_array()
        .unwrap_or_else(|| panic!("{section}.{list} is not an array"))
        .iter()
        .map(|item| item["path"].as_str().expect("path").to_string())
        .collect()
}

pub fn skipped(value: &serde_json::Value) -> Vec<String> {
    value["skipped"]
        .as_array()
        .expect("skipped array")
        .iter()
        .map(|item| item.as_str().expect("string").to_string())
        .collect()
}

/// `touch -m -t <stamp> <path>`: restore only the modification time, which is
/// the trick the ctime test needs (an ordinary process cannot set ctime).
pub fn set_mtime(path: &Path, stamp: &str) {
    let status = Command::new("touch")
        .arg("-m")
        .arg("-t")
        .arg(stamp)
        .arg(path)
        .status()
        .expect("run touch");
    assert!(status.success(), "touch failed");
}

pub fn is_root() -> bool {
    let output = Command::new("id").arg("-u").output().expect("run id");
    String::from_utf8_lossy(&output.stdout).trim() == "0"
}

#[cfg(target_os = "linux")]
pub mod target;
