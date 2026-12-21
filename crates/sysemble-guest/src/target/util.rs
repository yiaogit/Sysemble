//! Small shared helpers: atomic files, RFC 3339 timestamps, process tables,
//! and bounded stderr tails.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Write `bytes` to `path` by writing a sibling temporary file and renaming it.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    for _ in 0..100 {
        let name = format!(
            ".tmp-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let temporary = parent.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(mut file) => {
                let written = (|| -> std::io::Result<()> {
                    file.write_all(bytes)?;
                    file.sync_all()?;
                    drop(file);
                    fs::rename(&temporary, path)
                })();
                if written.is_err() {
                    let _ = fs::remove_file(&temporary);
                }
                return written;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "cannot allocate a temporary file name",
    ))
}

pub fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes)
}

/// RFC 3339 UTC with millisecond precision. The guest's clock is the VM clock.
pub fn now_rfc3339() -> String {
    format_rfc3339(SystemTime::now())
}

pub fn format_rfc3339(time: SystemTime) -> String {
    let duration = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = duration.as_secs() as i64;
    let millis = duration.subsec_millis();
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::gmtime_r(&seconds, &mut tm) };
    let (year, month, day, hour, minute, second) = if rc.is_null() {
        (1970, 1, 1, 0, 0, 0)
    } else {
        (
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
        )
    };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

pub fn vm_boot_id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

/// What `/proc/<pid>/stat` says after the command name: the state letter and
/// the fields that follow it.
fn proc_stat_fields(pid: i64) -> Option<(char, Vec<String>)> {
    let text = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name is in parentheses and may itself hold spaces and
    // parentheses; the fields proper begin after the last one.
    let close = text.rfind(')')?;
    let mut fields = text.get(close + 1..)?.split_whitespace();
    let state = fields.next()?.chars().next()?;
    Some((state, fields.map(str::to_string).collect()))
}

/// A process that has ended but whose parent has not collected it yet still
/// has its `/proc` entry, with its old start time. It runs nothing and holds
/// nothing; it must not count as alive. (Seen with a real emulator: once the
/// watcher is gone the emulator's parent is the machine's first process, and
/// until that collects it the entry stays.)
fn ended(state: char) -> bool {
    matches!(state, 'Z' | 'X' | 'x')
}

/// `/proc/<pid>/stat` field 22 (start time) of a process that is alive.
pub fn proc_start_time(pid: i64) -> Option<u64> {
    let (state, fields) = proc_stat_fields(pid)?;
    if ended(state) {
        return None;
    }
    // Field 22 overall; the state letter is field 3.
    fields.get(18)?.parse().ok()
}

pub fn process_exists(pid: i64) -> bool {
    matches!(proc_stat_fields(pid), Some((state, _)) if !ended(state))
}

/// Make a fresh named pipe at `path` and open it for reading and writing.
/// Whoever holds the result keeps the pipe from ever looking closed to a
/// reader, and lets a reader open it without waiting for a writer.
pub fn fresh_pipe(path: &Path) -> std::io::Result<File> {
    use std::os::unix::ffi::OsStrExt;
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in a path"))?;
    // SAFETY: `name` is a valid C string.
    if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // The directory is one others on this machine may write to: between the
    // two calls the name could have come to mean something else. Do not
    // follow a link, and make sure what was opened is a pipe.
    use std::os::unix::fs::OpenOptionsExt;
    let pipe = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !pipe.metadata()?.file_type().is_fifo() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "what was made as a pipe is not one any more",
        ));
    }
    Ok(pipe)
}

/// Whether one of the arguments the process was started with is exactly
/// `argument`.
pub fn command_line_names(pid: i64, argument: &str) -> bool {
    fs::read(format!("/proc/{pid}/cmdline"))
        .map(|bytes| {
            bytes
                .split(|byte| *byte == 0)
                .any(|part| part == argument.as_bytes())
        })
        .unwrap_or(false)
}

pub fn kill(pid: i64, signal: i32) {
    if pid > 1 {
        unsafe {
            libc::kill(pid as libc::pid_t, signal);
        }
    }
}

pub fn wait_gone(pid: i64, timeout: Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        if !process_exists(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    !process_exists(pid)
}

pub fn is_regular_or_block(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    metadata.is_file() || metadata.file_type().is_block_device()
}

/// Last `limit` lines of a file, each cut to 400 bytes and made valid UTF-8.
/// The emulator writes this file for as long as it runs and nothing limits
/// it; only its end is ever wanted.
const STDERR_TAIL_READ: u64 = 64 * 1024;

pub fn stderr_tail(path: &Path, limit: usize) -> Vec<String> {
    let bytes = File::open(path)
        .and_then(|mut file| {
            let length = file.metadata()?.len();
            if length > STDERR_TAIL_READ {
                file.seek(SeekFrom::Start(length - STDERR_TAIL_READ))?;
            }
            let mut bytes = Vec::new();
            file.take(STDERR_TAIL_READ).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .unwrap_or_default();
    stderr_tail_from_bytes(&bytes, limit)
}

pub fn stderr_tail_from_bytes(bytes: &[u8], limit: usize) -> Vec<String> {
    let mut lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
    if matches!(lines.last(), Some(line) if line.is_empty()) {
        lines.pop();
    }
    let start = lines.len().saturating_sub(limit);
    lines[start..]
        .iter()
        .map(|line| String::from_utf8_lossy(&line[..line.len().min(400)]).into_owned())
        .collect()
}

pub fn json_bytes(value: &serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec())
}

pub fn unique_state_temp(state_dir: &Path, label: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    state_dir.join(format!(
        ".tmp-{label}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("sysemble-target-util-{}-{tag}", std::process::id()));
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

    fn temporary_names(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".tmp-"))
            .collect()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_atomic_write_leaves_no_temporary_file() {
        let dir = TempDir::new("write-failure");
        let target = dir.0.join("blocked");
        fs::create_dir(&target).unwrap();
        assert!(atomic_write(&target, b"cannot be put in place").is_err());
        assert!(target.is_dir());
        assert_eq!(temporary_names(&dir.0), Vec::<String>::new());
    }

    #[test]
    fn an_ended_process_nobody_collected_is_not_alive() {
        let own = std::process::id() as i64;
        assert!(process_exists(own));
        assert!(proc_start_time(own).is_some());

        // A child that ends at once and is not waited for: it keeps its
        // `/proc` entry until this test collects it.
        let mut child = Command::new("true").spawn().expect("spawn `true`");
        let pid = child.id() as i64;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !matches!(proc_stat_fields(pid), Some((state, _)) if ended(state)) {
            assert!(
                std::time::Instant::now() < deadline,
                "the child did not end"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(Path::new(&format!("/proc/{pid}")).is_dir());
        assert!(!process_exists(pid));
        assert_eq!(proc_start_time(pid), None);
        assert!(wait_gone(pid, Duration::from_millis(50)));
        child.wait().expect("collect the child");
    }

    #[test]
    fn a_process_is_recognised_by_an_argument_it_was_started_with() {
        let mut child = Command::new("sleep")
            .arg("31.5")
            .spawn()
            .expect("spawn `sleep`");
        let pid = child.id() as i64;
        // Wait until it has become `sleep` (right after the spawn the entry
        // can still show this test's own command line).
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !command_line_names(pid, "31.5") {
            assert!(std::time::Instant::now() < deadline, "never became `sleep`");
            std::thread::sleep(Duration::from_millis(5));
        }
        // A part of an argument is not the argument; another process is not it.
        assert!(!command_line_names(pid, "31"));
        assert!(!command_line_names(std::process::id() as i64, "31.5"));
        child.kill().expect("end the child");
        child.wait().expect("collect the child");
        assert!(!command_line_names(pid, "31.5"));
    }

    #[test]
    fn only_the_end_of_a_long_error_log_is_read() {
        let path =
            std::env::temp_dir().join(format!("sysemble-guest-stderr-tail-{}", std::process::id()));
        let mut text = String::new();
        for line in 0..20_000 {
            text.push_str(&format!("line {line} of a log nobody limits\n"));
        }
        assert!(text.len() as u64 > 4 * STDERR_TAIL_READ);
        fs::write(&path, &text).unwrap();
        let tail = stderr_tail(&path, 20);
        let _ = fs::remove_file(&path);
        assert_eq!(tail.len(), 20);
        assert_eq!(tail[0], "line 19980 of a log nobody limits");
        assert_eq!(tail[19], "line 19999 of a log nobody limits");
        // A file that is not there is no lines, not a failure.
        assert!(stderr_tail(&path, 20).is_empty());
    }

    #[test]
    fn a_command_name_with_spaces_and_parentheses_does_not_shift_the_fields() {
        // The state and the start time are found from the last parenthesis.
        let line = "4242 (odd) name (x)) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10 18446744073709551615";
        let close = line.rfind(')').unwrap();
        let mut fields = line[close + 1..].split_whitespace();
        assert_eq!(fields.next(), Some("S"));
        assert_eq!(fields.nth(18), Some("987654"));
    }
}
