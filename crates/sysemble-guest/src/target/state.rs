//! `state.json`, `launch.json`, serial-log paths and the "running" predicate.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::target::error::Failure;
use crate::target::util;

pub fn state_path(state_dir: &Path) -> PathBuf {
    state_dir.join("state.json")
}

pub fn launch_path(state_dir: &Path) -> PathBuf {
    state_dir.join("launch.json")
}

pub fn before_path(state_dir: &Path) -> PathBuf {
    state_dir.join("state.before.json")
}

pub fn serial_path(state_dir: &Path, boot: u64) -> PathBuf {
    state_dir.join("serial").join(format!("boot-{boot}.log"))
}

pub fn emulator_stderr_path(state_dir: &Path, boot: u64) -> PathBuf {
    state_dir.join(format!("emulator-{boot}.stderr"))
}

/// Where the emulator serves its remote display, when it was asked to.
pub fn display_socket(state_dir: &Path) -> PathBuf {
    state_dir.join("display.sock")
}

/// The mark that this target's emulator is to serve its remote display. It
/// stays with the target, so every later start serves it too.
pub fn display_socket_mark(state_dir: &Path) -> PathBuf {
    state_dir.join("display-socket")
}

pub fn qmp_socket(state_dir: &Path) -> PathBuf {
    state_dir.join("qmp.sock")
}

/// The named pipe the target's serial port takes its input from.
pub fn serial_input(state_dir: &Path) -> PathBuf {
    state_dir.join("serial.in")
}

pub fn read_state(state_dir: &Path) -> Option<Value> {
    let bytes = fs::read(state_path(state_dir)).ok()?;
    match serde_json::from_slice::<Value>(&bytes).ok()? {
        value @ Value::Object(_) => Some(value),
        _ => None,
    }
}

pub fn write_state(state_dir: &Path, value: &Value) -> std::io::Result<()> {
    util::atomic_write(&state_path(state_dir), &util::json_bytes(value))
}

pub fn instance_of(state: &Value) -> Option<&str> {
    state.get("instance").and_then(Value::as_str)
}

pub fn boot_of(state: &Value) -> Option<u64> {
    state.get("boot").and_then(Value::as_u64)
}

/// Whether the recorded emulator is still the same process. The caller must
/// also compare the VM boot id (done by `running`).
pub fn same_pid(state: &Value) -> bool {
    let Some(pid) = state.get("pid").and_then(Value::as_i64) else {
        return false;
    };
    let Some(recorded) = state.get("pid_start").and_then(Value::as_u64) else {
        return false;
    };
    util::proc_start_time(pid) == Some(recorded)
}

/// How long `settled` waits for the watcher's record.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(2);

/// The state once it says how the emulator ended, when somebody is about to
/// say so. An emulator that has just ended is recorded as ended by its
/// watcher a moment later; asked in between, the honest answer is not "ended,
/// nobody knows how" — that is for when nobody is left to record it. So while
/// the emulator is gone, no exit is recorded and the watcher is still there,
/// wait for the record (not for long). Reads only.
pub fn settled(state_dir: &Path, state: Value) -> Value {
    let deadline = std::time::Instant::now() + SETTLE;
    let mut current = state;
    loop {
        let recorded = current
            .get("exit")
            .map(|exit| !exit.is_null())
            .unwrap_or(false);
        // The watcher is the `up` call that started this target, so its
        // command line names this state directory. A process number alone
        // would not do: once the watcher is gone the number can come to
        // belong to something else, and every question would then wait.
        let watcher_there = current
            .get("watcher_pid")
            .and_then(Value::as_i64)
            .map(|pid| {
                pid > 1
                    && util::process_exists(pid)
                    && util::command_line_names(pid, &state_dir.to_string_lossy())
            })
            .unwrap_or(false);
        if recorded || running(&current) || !watcher_there || std::time::Instant::now() >= deadline
        {
            return current;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        match read_state(state_dir) {
            Some(next) if instance_of(&next) == instance_of(&current) => current = next,
            // Replaced or removed meanwhile: answer from what was read.
            _ => return current,
        }
    }
}

pub fn running(state: &Value) -> bool {
    if state
        .get("exit")
        .map(|exit| !exit.is_null())
        .unwrap_or(false)
    {
        return false;
    }
    if state.get("pid").and_then(Value::as_i64).is_none() {
        return false;
    }
    if state.get("pid_start").and_then(Value::as_u64).is_none() {
        return false;
    }
    if !same_pid(state) {
        return false;
    }
    let recorded = state
        .get("vm_boot_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    !recorded.is_empty() && recorded == util::vm_boot_id()
}

/// Read the state only when it belongs to `instance`.
pub fn requiring(state_dir: &Path, instance: &str) -> Result<Value, Failure> {
    let Some(state) = read_state(state_dir) else {
        return Err(Failure::not_found("this target does not exist"));
    };
    if instance_of(&state) != Some(instance) {
        return Err(Failure::not_found("this target does not exist"));
    }
    Ok(state)
}

pub fn read_launch(state_dir: &Path) -> Result<Value, Failure> {
    let bytes = fs::read(launch_path(state_dir))
        .map_err(|_| Failure::internal("the target state has no readable launch.json"))?;
    serde_json::from_slice(&bytes)
        .map_err(|_| Failure::internal("the target state has an invalid launch.json"))
}

/// Read only the launch fields a read-only command needs; the full launch was
/// validated when the target was started.
/// Whether the target was started with a pointing device.
pub fn launch_pointer(state_dir: &Path) -> Result<bool, Failure> {
    let launch = read_launch(state_dir)?;
    Ok(launch
        .get("pointer")
        .and_then(Value::as_bool)
        .unwrap_or(false))
}

pub fn launch_display_arch(state_dir: &Path) -> Result<(bool, String), Failure> {
    let launch = read_launch(state_dir)?;
    let display = launch
        .get("display")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let arch = launch
        .get("arch")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Ok((display, arch))
}
