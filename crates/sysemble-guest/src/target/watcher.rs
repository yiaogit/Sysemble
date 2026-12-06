//! Detached watcher process: it owns the emulator, waits for it, and records
//! the exit in `state.json`. It never holds the parent's standard streams.

use std::fs::{self, File};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::target::state;
use crate::target::util;

/// Parent half of the start pipe. Writing one byte releases the watcher; if it
/// is dropped without a write the watcher sees EOF and exits.
pub struct ReleasePipe {
    fd: libc::c_int,
}

impl ReleasePipe {
    pub fn release(mut self) -> std::io::Result<()> {
        let byte = [1u8];
        let written = unsafe { libc::write(self.fd, byte.as_ptr().cast(), 1) };
        self.close();
        if written == 1 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    fn close(&mut self) {
        if self.fd >= 0 {
            unsafe {
                libc::close(self.fd);
            }
            self.fd = -1;
        }
    }
}

impl Drop for ReleasePipe {
    fn drop(&mut self) {
        self.close();
    }
}

/// Fork a detached watcher for `boot`. The parent must write `state.json`
/// with the returned pid before calling `release`.
pub fn spawn(
    state_dir: &Path,
    boot: u64,
) -> Result<(i64, ReleasePipe), crate::target::error::Failure> {
    let mut fds = [0i32; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(crate::target::error::Failure::internal(
            "cannot create the watcher pipe",
        ));
    }
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
        return Err(crate::target::error::Failure::internal(
            "cannot fork the watcher",
        ));
    }
    if pid == 0 {
        // Child: detach and silence every inherited standard stream before it
        // can block the caller waiting for `up` output to end.
        unsafe {
            libc::close(fds[1]);
            // Drop every inherited descriptor (notably the state-directory
            // flock) except the start pipe, so the watcher cannot keep the
            // caller's lock or pipes alive.
            for fd in 3..1024 {
                if fd != fds[0] {
                    libc::close(fd);
                }
            }
            libc::setsid();
            let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
            if null >= 0 {
                libc::dup2(null, 0);
                libc::dup2(null, 1);
                libc::dup2(null, 2);
                if null > 2 {
                    libc::close(null);
                }
            }
            let mut byte = [0u8; 1];
            let read = libc::read(fds[0], byte.as_mut_ptr().cast(), 1);
            libc::close(fds[0]);
            if read != 1 {
                libc::_exit(0);
            }
        }
        watcher_loop(state_dir.to_path_buf(), boot);
        unsafe {
            libc::_exit(0);
        }
    }
    unsafe {
        libc::close(fds[0]);
    }
    Ok((pid as i64, ReleasePipe { fd: fds[1] }))
}

fn watcher_loop(state_dir: PathBuf, boot: u64) {
    let Some(mut state) = state::read_state(&state_dir) else {
        return;
    };
    let Some(emulator) = state.get("emulator").cloned() else {
        record_spawn_failure(&state_dir, &mut state, "state.json has no emulator object");
        return;
    };
    let Some(argv) = emulator.get("argv").and_then(Value::as_array) else {
        record_spawn_failure(&state_dir, &mut state, "state.json has no emulator argv");
        return;
    };
    let argv: Vec<String> = argv
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let Some(program) = argv.first() else {
        record_spawn_failure(&state_dir, &mut state, "the emulator argv is empty");
        return;
    };
    let stderr_path = state::emulator_stderr_path(&state_dir, boot);
    let stderr = match File::create(&stderr_path) {
        Ok(file) => file,
        Err(error) => {
            record_spawn_failure(
                &state_dir,
                &mut state,
                &format!("cannot create {}: {error}", stderr_path.display()),
            );
            return;
        }
    };
    // The pipe the emulator reads the target's serial input from. Held open
    // here for as long as the emulator runs: the emulator can then open it
    // without waiting for a writer, never sees it closed between two
    // writers, and what a writer left in it stays until it is taken.
    let _serial_input = match util::fresh_pipe(&state::serial_input(&state_dir)) {
        Ok(pipe) => pipe,
        Err(error) => {
            let _ = fs::write(
                &stderr_path,
                format!("cannot create the serial input pipe: {error}\n"),
            );
            record_spawn_failure(
                &state_dir,
                &mut state,
                &format!("cannot create the serial input pipe: {error}"),
            );
            return;
        }
    };
    let mut command = Command::new(program);
    command.args(&argv[1..]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr));
    // If the watcher is killed, the emulator must not survive as an orphan.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0);
            Ok(())
        });
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let _ = fs::write(&stderr_path, format!("cannot start emulator: {error}\n"));
            record_spawn_failure(
                &state_dir,
                &mut state,
                &format!("cannot start emulator: {error}"),
            );
            return;
        }
    };
    let pid = child.id() as i64;
    let pid_start = util::proc_start_time(pid);
    state["pid"] = json!(pid);
    state["pid_start"] = match pid_start {
        Some(value) => json!(value),
        None => Value::Null,
    };
    if state::write_state(&state_dir, &state).is_err() {
        let _ = child.kill();
        return;
    }
    let status = match child.wait() {
        Ok(status) => status,
        Err(_) => return,
    };
    let by = stop_reason(&state_dir);
    let exit = if let Some(code) = status.code() {
        json!({"code": code, "signal": null, "by": by})
    } else {
        json!({"code": null, "signal": status.signal(), "by": by})
    };
    let Some(mut state) = state::read_state(&state_dir) else {
        return;
    };
    state["exit"] = exit;
    state["stopped_at"] = json!(util::now_rfc3339());
    crate::net::cleanup_from_state(&state_dir, &state);
    let _ = state::write_state(&state_dir, &state);
}

fn record_spawn_failure(state_dir: &Path, state: &mut Value, message: &str) {
    let _ = message;
    state["exit"] = json!({"code": null, "signal": null, "by": "unknown"});
    state["stopped_at"] = json!(util::now_rfc3339());
    let _ = state::write_state(state_dir, state);
}

fn stop_reason(state_dir: &Path) -> String {
    let Ok(text) = fs::read_to_string(state_dir.join("stop-reason")) else {
        return "self".to_string();
    };
    match text.trim() {
        "down" => "down".to_string(),
        "cut" => "cut".to_string(),
        _ => "self".to_string(),
    }
}
