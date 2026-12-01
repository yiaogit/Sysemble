//! Host process primitives: identity, liveness, and signals.
//!
//! The VM helper is a detached child; readiness and teardown are driven by
//! `kill(pid, 0)` polling and SIGTERM/SIGKILL. A [`ProcessTable`] abstraction
//! keeps the manager tests deterministic without spawning real processes.

use std::time::{Duration, Instant};

use crate::error::EnvError;

/// This process's pid.
pub fn current_pid() -> i32 {
    std::process::id() as i32
}

/// Real uid of the current process (`libc::getuid`).
#[cfg(unix)]
pub fn uid() -> u32 {
    // SAFETY: getuid is always safe to call.
    unsafe { libc::getuid() }
}

#[cfg(not(unix))]
pub fn uid() -> u32 {
    0
}

/// Real gid of the current process (`libc::getgid`).
#[cfg(unix)]
pub fn gid() -> u32 {
    // SAFETY: getgid is always safe to call.
    unsafe { libc::getgid() }
}

#[cfg(not(unix))]
pub fn gid() -> u32 {
    0
}

/// True when a process with this pid exists.
///
/// A zombie counts as existing until its parent reaps it. [`crate::launcher`]
/// spawns a reaper thread so a helper that exits early stops counting promptly;
/// the manager additionally treats "pid alive but no readable argv" as exited.
pub fn alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: signal 0 performs only the permission/existence check.
        let result = unsafe { libc::kill(pid, 0) };
        if result == 0 {
            return true;
        }
        // EPERM means the process exists but belongs to someone else.
        std::io::Error::last_os_error()
            .raw_os_error()
            .is_some_and(|code| code == libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[cfg(unix)]
fn send_signal(pid: i32, signal: i32) -> std::io::Result<()> {
    if pid <= 0 {
        return Ok(());
    }
    // SAFETY: kill(2) with a valid pid and signal number.
    if unsafe { libc::kill(pid, signal) } == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    // Already gone is success for our purposes.
    if error.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(error)
    }
}

/// Send SIGTERM.
#[cfg(unix)]
pub fn terminate(pid: i32) -> std::io::Result<()> {
    send_signal(pid, libc::SIGTERM)
}

#[cfg(not(unix))]
pub fn terminate(pid: i32) -> std::io::Result<()> {
    let _ = pid;
    Ok(())
}

/// Send SIGKILL.
#[cfg(unix)]
pub fn force_stop(pid: i32) -> std::io::Result<()> {
    send_signal(pid, libc::SIGKILL)
}

#[cfg(not(unix))]
pub fn force_stop(pid: i32) -> std::io::Result<()> {
    let _ = pid;
    Ok(())
}

/// Poll until the process disappears or `timeout` expires.
pub fn wait_gone(pid: i32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    !alive(pid)
}

/// The full command line of a process, when it exists.
///
/// This is how the manager distinguishes a live helper from an unrelated
/// process that happens to reuse its pid (M0-C6/L2). It reads the kernel's
/// argv directly (`KERN_PROCARGS2` on macOS, `/proc/<pid>/cmdline` on Linux)
/// instead of spawning `ps`: process-inspection programs are not available in
/// every sandbox, while the sysctl/read is.
#[cfg(target_os = "macos")]
pub fn command_line(pid: i32) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: sysctl writes only the size into `size`; the requested MIB is
    // the documented KERN_PROCARGS2 triple.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    if size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    let mut length = size;
    // SAFETY: the buffer is at least `length` bytes and the MIB is valid.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    buffer.truncate(length);

    // Layout: i32 argc, executable path (NUL), NUL padding, then argc
    // NUL-terminated arguments.
    if buffer.len() < 4 {
        return None;
    }
    let argc = i32::from_ne_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]);
    if argc <= 0 {
        return None;
    }
    let mut index = 4;
    while index < buffer.len() && buffer[index] != 0 {
        index += 1;
    }
    while index < buffer.len() && buffer[index] == 0 {
        index += 1;
    }
    let mut arguments: Vec<String> = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    while index < buffer.len() && arguments.len() < argc as usize {
        if buffer[index] == 0 {
            arguments.push(String::from_utf8_lossy(&current).into_owned());
            current.clear();
        } else {
            current.push(buffer[index]);
        }
        index += 1;
    }
    if !current.is_empty() && arguments.len() < argc as usize {
        arguments.push(String::from_utf8_lossy(&current).into_owned());
    }
    if arguments.is_empty() {
        None
    } else {
        Some(arguments.join(" "))
    }
}

#[cfg(target_os = "linux")]
pub fn command_line(pid: i32) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let text = bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
pub fn command_line(pid: i32) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    let output = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(not(unix))]
pub fn command_line(_pid: i32) -> Option<String> {
    None
}

/// Injectable process operations.
pub trait ProcessTable: Send + Sync {
    fn alive(&self, pid: i32) -> bool;
    /// The process command line, or `None` when it cannot be read.
    fn command_line(&self, pid: i32) -> Option<String>;
    fn terminate(&self, pid: i32) -> Result<(), EnvError>;
    fn force_stop(&self, pid: i32) -> Result<(), EnvError>;
}

/// The real host process table.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealProcesses;

impl ProcessTable for RealProcesses {
    fn alive(&self, pid: i32) -> bool {
        alive(pid)
    }

    fn command_line(&self, pid: i32) -> Option<String> {
        command_line(pid)
    }

    fn terminate(&self, pid: i32) -> Result<(), EnvError> {
        terminate(pid).map_err(|source| EnvError::Io {
            path: std::path::PathBuf::from(format!("pid {pid}")),
            source,
        })
    }

    fn force_stop(&self, pid: i32) -> Result<(), EnvError> {
        force_stop(pid).map_err(|source| EnvError::Io {
            path: std::path::PathBuf::from(format!("pid {pid}")),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_this_process_and_its_identity() {
        assert_eq!(current_pid(), std::process::id() as i32);
        assert!(alive(current_pid()));
        assert!(!alive(0));
        assert!(!alive(-1));
        // A pid far beyond any real process.
        assert!(!alive(i32::MAX - 1));
        #[cfg(unix)]
        {
            // SAFETY: getuid/getgid are always safe.
            assert_eq!(uid(), unsafe { libc::getuid() });
            // SAFETY: getuid/getgid are always safe.
            assert_eq!(gid(), unsafe { libc::getgid() });
        }
    }

    #[test]
    fn reports_the_command_line_of_this_process() {
        let command = command_line(current_pid()).expect("ps must describe this test process");
        assert!(
            command.contains("sysemble_env") || command.contains("sysemble-env"),
            "unexpected command line: {command}"
        );
        assert_eq!(command_line(i32::MAX - 1), None);
        assert_eq!(command_line(0), None);
    }

    #[test]
    fn signalling_a_missing_process_is_not_an_error() {
        assert!(terminate(i32::MAX - 1).is_ok());
        assert!(force_stop(i32::MAX - 1).is_ok());
    }

    #[test]
    fn waits_for_a_missing_process_immediately() {
        assert!(wait_gone(i32::MAX - 1, Duration::from_millis(50)));
        assert!(!wait_gone(current_pid(), Duration::from_millis(50)));
    }
}
