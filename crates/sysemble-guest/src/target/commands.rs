//! Implementation of the target subcommands.

use std::fs;
use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::net::{self, TapError, TapSpec};
use crate::target::cli::{Action, Common, Reason};
use crate::target::compare;
use crate::target::error::Failure;
use crate::target::launch::{self, Launch, MainDisk};
use crate::target::lock;
use crate::target::m3;
use crate::target::probe;
use crate::target::qmp;
use crate::target::reach;
use crate::target::saves;
use crate::target::state;
use crate::target::util;
use crate::target::watcher;

const UP_DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);
const MAIN_LOCK: Duration = Duration::from_secs(2);
const QMP_LOCK: Duration = Duration::from_secs(5);
const QMP_TIMEOUT: Duration = Duration::from_secs(2);
const TEXTBUF_ADDRESS: u64 = 0xb8000;
const TEXTBUF_SIZE: u64 = 4000;
const SERIAL_MAX: u64 = 16 * 1024 * 1024;
const SERIAL_WRITE_MAX: usize = 65_536;
const SERIAL_TAKEN_TIMEOUT: Duration = Duration::from_secs(10);
const KEYS_MAX: usize = 32;

pub fn run(common: &Common, action: &Action) -> Result<Value, Failure> {
    let state_dir = &common.state_dir;
    match action {
        Action::Up {
            launch,
            resume,
            display_socket,
        } => up(
            state_dir,
            &common.instance,
            launch.as_deref(),
            *resume,
            *display_socket,
        ),
        Action::Status => status(state_dir, &common.instance),
        Action::Down { keep, reason } => down(state_dir, &common.instance, *keep, *reason),
        Action::Serial {
            since,
            max_bytes,
            out,
        } => serial(state_dir, &common.instance, *since, *max_bytes, out),
        Action::Frame { out } => frame(state_dir, &common.instance, out),
        Action::Textbuf { out } => textbuf(state_dir, &common.instance, out),
        Action::Keys {
            from,
            gap_ms,
            hold_ms,
        } => keys(state_dir, &common.instance, from, *gap_ms, *hold_ms),
        Action::Pointer { from, gap_ms } => pointer(state_dir, &common.instance, from, *gap_ms),
        Action::SerialWrite { from } => serial_write(state_dir, &common.instance, from),
        Action::Exec {
            login,
            timeout_s,
            command,
            stdout,
            stderr,
        } => reach::exec(
            state_dir,
            common.way(),
            login,
            *timeout_s,
            &reach::ExecOptions {
                command_file: command,
                stdout,
                stderr,
            },
        ),
        Action::Put {
            login,
            timeout_s,
            from,
            to,
        } => reach::put(
            state_dir,
            common.way(),
            login,
            *timeout_s,
            &reach::PutOptions { from, to },
        ),
        Action::Get {
            login,
            timeout_s,
            from,
            to,
            max_bytes,
        } => reach::get(
            state_dir,
            common.way(),
            login,
            *timeout_s,
            &reach::GetOptions {
                from,
                to,
                max_bytes: *max_bytes,
            },
        ),
        Action::Sha256 {
            login,
            timeout_s,
            path,
        } => reach::sha256_command(state_dir, common.way(), login, *timeout_s, path),
        Action::Probe { work_root, files } => probe::run(work_root, files),
        Action::Link { nic, action } => m3::link(state_dir, &common.instance, *nic, action),
        Action::DiskError { disk, on } => m3::disk_error(state_dir, &common.instance, *disk, *on),
        Action::Balloon { action } => m3::balloon(state_dir, &common.instance, *action),
        Action::Clock { offset_ms } => m3::clock(state_dir, &common.instance, *offset_ms),
        Action::Save { timeout_s } => saves::save(state_dir, &common.instance, *timeout_s),
        Action::Load { id, timeout_s } => saves::load(state_dir, &common.instance, id, *timeout_s),
        Action::Diff {
            from,
            to,
            out,
            timeout_s,
        } => compare::diff(
            state_dir,
            &common.instance,
            from,
            to.as_deref(),
            out,
            *timeout_s,
        ),
    }
}

// ---------------------------------------------------------------------------
// up
// ---------------------------------------------------------------------------

/// Leave the mark that this target serves its remote display.
fn mark_display_socket(state_dir: &Path) -> Result<(), Failure> {
    fs::write(state::display_socket_mark(state_dir), b"1\n")
        .map_err(|error| Failure::internal(format!("cannot mark the remote display: {error}")))
}

fn up(
    state_dir: &Path,
    instance: &str,
    launch_path: Option<&Path>,
    resume: bool,
    display_socket: bool,
) -> Result<Value, Failure> {
    reach::cleanup_stale(state_dir);
    let _lock = lock::lock(
        &lock::state_lock_path(state_dir),
        MAIN_LOCK,
        "the target state directory",
    )?;
    if resume {
        return resume_target(state_dir, instance, display_socket);
    }
    let _ = saves::cleanup_diff_only(state_dir);
    let launch_path = launch_path.ok_or_else(|| Failure::usage("--launch is required"))?;
    let raw = fs::read(launch_path).map_err(|_| {
        Failure::not_found(format!(
            "launch file does not exist: {}",
            launch_path.display()
        ))
    })?;
    let peek_instance = launch::instance_from_raw(&raw)?;
    if peek_instance != instance {
        return Err(Failure::usage(
            "launch.json instance does not match --instance",
        ));
    }

    let existing = state::read_state(state_dir);
    if let Some(state) = &existing {
        if state::instance_of(state) == Some(instance) && state::running(state) {
            return Err(Failure::running("the target is already running"));
        }
        kill_state_processes(state);
        cleanup_state_taps(state_dir);
        if state_dir.exists() {
            fs::remove_dir_all(state_dir).map_err(|error| {
                Failure::internal(format!("cannot clear {}: {error}", state_dir.display()))
            })?;
        }
    } else if state_dir.exists() {
        cleanup_state_taps(state_dir);
        fs::remove_dir_all(state_dir).map_err(|error| {
            Failure::internal(format!("cannot clear {}: {error}", state_dir.display()))
        })?;
    }
    fs::create_dir_all(state_dir).map_err(|error| {
        Failure::internal(format!("cannot create {}: {error}", state_dir.display()))
    })?;
    fs::create_dir_all(state_dir.join("serial")).map_err(|error| {
        Failure::internal(format!("cannot create the serial directory: {error}"))
    })?;

    let launch = match launch::parse(raw) {
        Ok(launch) => launch,
        Err(failure) => {
            let _ = fs::remove_dir_all(state_dir);
            return Err(failure);
        }
    };
    if let Err(failure) = prepare_disks(&launch, state_dir) {
        let _ = fs::remove_dir_all(state_dir);
        return Err(failure);
    }
    if display_socket {
        if let Err(failure) = mark_display_socket(state_dir) {
            let _ = fs::remove_dir_all(state_dir);
            return Err(failure);
        }
    }
    let emulator = match launch::build_emulator(&launch, state_dir, 1) {
        Ok(emulator) => emulator,
        Err(failure) => {
            let _ = fs::remove_dir_all(state_dir);
            return Err(failure);
        }
    };
    let specs = tap_specs(&launch);
    if let Err(error) = net::create_target_taps(&specs) {
        let _ = fs::remove_dir_all(state_dir);
        return Err(tap_failure(error));
    }
    remove_links_file(state_dir);
    let started_at = util::now_rfc3339();
    let state_value = json!({
        "version": 1,
        "instance": instance,
        "boot": 1,
        "watcher_pid": 0,
        "pid": null,
        "pid_start": null,
        "vm_boot_id": util::vm_boot_id(),
        "started_at": started_at,
        "stopped_at": null,
        "exit": null,
        "ssh_port": if launch.ssh_guest_port.is_some() {
            json!(if launch.version == 2 { launch.ssh_host_port.unwrap_or(2222) } else { 2222 })
        } else { Value::Null },
        "nics": nics_state(&launch),
        "emulator": emulator_json(&emulator),
    });
    if let Err(error) = util::write_file(&state::launch_path(state_dir), &launch.raw) {
        let _ = fs::remove_dir_all(state_dir);
        return Err(Failure::internal(format!(
            "cannot write launch.json: {error}"
        )));
    }
    if let Err(error) = state::write_state(state_dir, &state_value) {
        cleanup_launch_taps(&launch, state_dir);
        let _ = fs::remove_dir_all(state_dir);
        return Err(Failure::internal(format!(
            "cannot write state.json: {error}"
        )));
    }
    match start_and_confirm(state_dir, 1, &launch, &emulator) {
        Ok(value) => Ok(value),
        Err(failure) => {
            cleanup_launch_taps(&launch, state_dir);
            let _ = fs::remove_dir_all(state_dir);
            Err(failure)
        }
    }
}

fn resume_target(state_dir: &Path, instance: &str, display_socket: bool) -> Result<Value, Failure> {
    let old_state = state::requiring(state_dir, instance)?;
    if state::running(&old_state) {
        return Err(Failure::running("the target is already running"));
    }
    // This target, stopped: finish or clear what an interrupted restore,
    // save or comparison left, before the disks are looked at and used.
    saves::cleanup(state_dir)?;
    let launch_bytes = fs::read(state::launch_path(state_dir))
        .map_err(|_| Failure::invalid("the target state has no launch.json"))?;
    let launch = launch::parse(launch_bytes)?;
    validate_resume(&launch, state_dir)?;
    let old_boot = state::boot_of(&old_state)
        .ok_or_else(|| Failure::invalid("state.json has no boot number"))?;
    let boot = old_boot
        .checked_add(1)
        .ok_or_else(|| Failure::internal("boot number overflow"))?;
    let old_bytes = fs::read(state::state_path(state_dir))
        .map_err(|error| Failure::internal(format!("cannot read state.json: {error}")))?;
    util::atomic_write(&state::before_path(state_dir), &old_bytes)
        .map_err(|error| Failure::internal(format!("cannot save state.before.json: {error}")))?;

    for name in ["qmp.sock", "serial.in", "stop-reason", "display.sock"] {
        let _ = fs::remove_file(state_dir.join(name));
    }
    if display_socket {
        mark_display_socket(state_dir)?;
    }
    fs::create_dir_all(state_dir.join("serial")).map_err(|error| {
        Failure::internal(format!("cannot create the serial directory: {error}"))
    })?;
    let emulator = match launch::build_emulator(&launch, state_dir, boot) {
        Ok(emulator) => emulator,
        Err(failure) => {
            let _ = restore_resume(state_dir, boot, &old_bytes);
            return Err(failure);
        }
    };
    let specs = tap_specs(&launch);
    if let Err(error) = net::create_target_taps(&specs) {
        let _ = restore_resume(state_dir, boot, &old_bytes);
        return Err(tap_failure(error));
    }
    remove_links_file(state_dir);
    let started_at = util::now_rfc3339();
    let mut value = old_state;
    value["boot"] = json!(boot);
    value["watcher_pid"] = json!(0);
    value["pid"] = Value::Null;
    value["pid_start"] = Value::Null;
    value["vm_boot_id"] = json!(util::vm_boot_id());
    value["started_at"] = json!(started_at);
    value["stopped_at"] = Value::Null;
    value["exit"] = Value::Null;
    value["ssh_port"] = if launch.ssh_guest_port.is_some() {
        json!(if launch.version == 2 {
            launch.ssh_host_port.unwrap_or(2222)
        } else {
            2222
        })
    } else {
        Value::Null
    };
    value["nics"] = nics_state(&launch);
    value["emulator"] = emulator_json(&emulator);
    if let Err(error) = state::write_state(state_dir, &value) {
        cleanup_launch_taps(&launch, state_dir);
        let _ = restore_resume(state_dir, boot, &old_bytes);
        return Err(Failure::internal(format!(
            "cannot write state.json: {error}"
        )));
    }

    match start_and_confirm(state_dir, boot, &launch, &emulator) {
        Ok(result) => {
            let _ = fs::remove_file(state::before_path(state_dir));
            Ok(result)
        }
        Err(failure) => {
            cleanup_launch_taps(&launch, state_dir);
            let restored = restore_resume(state_dir, boot, &old_bytes);
            match restored {
                Ok(()) => Err(failure),
                Err(restore_failure) => Err(restore_failure),
            }
        }
    }
}

fn tap_specs(launch: &Launch) -> Vec<TapSpec> {
    if launch.version != 2 {
        return Vec::new();
    }
    launch
        .nics
        .iter()
        .enumerate()
        .map(|(index, nic)| TapSpec {
            tap: nic.tap.clone(),
            bridge: nic.bridge.clone(),
            ifb: net::ifb_name(&nic.tap, index + 1),
        })
        .collect()
}

fn nics_state(launch: &Launch) -> Value {
    Value::Array(
        tap_specs(launch)
            .into_iter()
            .map(|spec| json!({"tap": spec.tap, "bridge": spec.bridge, "ifb": spec.ifb}))
            .collect(),
    )
}

fn tap_failure(error: TapError) -> Failure {
    match error {
        TapError::Invalid(message) => Failure::invalid(message),
        TapError::Failed(message) => Failure::internal(message),
    }
}

fn remove_links_file(state_dir: &Path) {
    let _ = fs::remove_file(state_dir.join("links.json"));
}

fn cleanup_launch_taps(launch: &Launch, state_dir: &Path) {
    let specs = tap_specs(launch);
    if !specs.is_empty() {
        net::delete_target_taps(&specs);
    }
    remove_links_file(state_dir);
}

fn cleanup_state_taps(state_dir: &Path) {
    let Ok(bytes) = fs::read(state::launch_path(state_dir)) else {
        return;
    };
    let Ok(launch) = launch::parse(bytes) else {
        return;
    };
    cleanup_launch_taps(&launch, state_dir);
}

fn prepare_disks(launch: &Launch, state_dir: &Path) -> Result<(), Failure> {
    match &launch.main {
        MainDisk::Disk { path, format } => {
            launch::create_overlay(path, format, &state_dir.join("overlay.qcow2"))?;
        }
        MainDisk::Cdrom { .. } => {}
    }
    for (index, disk) in launch.disks.iter().enumerate() {
        if let launch::ExtraDisk::Blank { gb } = disk {
            launch::create_blank(&state_dir.join(format!("disk-{}.qcow2", index + 1)), *gb)?;
        }
    }
    launch::copy_vars_file(launch, state_dir)?;
    Ok(())
}

fn validate_resume(launch: &Launch, state_dir: &Path) -> Result<(), Failure> {
    for name in ["launch.json", "state.json"] {
        if !state_dir.join(name).is_file() {
            return Err(Failure::invalid(format!(
                "the target state is missing {name}"
            )));
        }
    }
    match &launch.main {
        MainDisk::Disk { path, format } => {
            let overlay = state_dir.join("overlay.qcow2");
            if !overlay.is_file() {
                return Err(Failure::invalid(
                    "the target state is missing overlay.qcow2",
                ));
            }
            launch::probe_image(path)?;
            launch::validate_overlay(&overlay, path, format)?;
        }
        MainDisk::Cdrom { .. } => {}
    }
    for (index, disk) in launch.disks.iter().enumerate() {
        match disk {
            launch::ExtraDisk::Blank { .. } => {
                let path = state_dir.join(format!("disk-{}.qcow2", index + 1));
                if !path.is_file() {
                    return Err(Failure::invalid(format!(
                        "the target state is missing {}",
                        path.display()
                    )));
                }
                launch::validate_blank_disk(&path)?;
            }
            launch::ExtraDisk::Path { path, .. } => {
                launch::probe_image(path)?;
            }
        }
    }
    if launch.firmware == "uefi" && !state_dir.join("vars.fd").is_file() {
        return Err(Failure::invalid("the target state is missing vars.fd"));
    }
    Ok(())
}

fn start_and_confirm(
    state_dir: &Path,
    boot: u64,
    launch: &Launch,
    emulator: &launch::Emulator,
) -> Result<Value, Failure> {
    let (watcher_pid, pipe) = watcher::spawn(state_dir, boot)?;
    let mut value = state::read_state(state_dir)
        .ok_or_else(|| Failure::internal("state.json disappeared while starting"))?;
    value["watcher_pid"] = json!(watcher_pid);
    if let Err(error) = state::write_state(state_dir, &value) {
        util::kill(watcher_pid, libc::SIGKILL);
        return Err(Failure::internal(format!(
            "cannot write state.json: {error}"
        )));
    }
    if let Err(error) = pipe.release() {
        util::kill(watcher_pid, libc::SIGKILL);
        return Err(Failure::internal(format!(
            "cannot release the watcher: {error}"
        )));
    }

    let timeout = up_timeout();
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(state) = state::read_state(state_dir) {
            if state
                .get("exit")
                .map(|exit| !exit.is_null())
                .unwrap_or(false)
            {
                return Err(start_failure(
                    state_dir,
                    boot,
                    "the emulator exited before the target started",
                ));
            }
        }
        if Instant::now() >= deadline {
            return Err(start_failure(
                state_dir,
                boot,
                "the emulator did not answer the management handshake in time",
            ));
        }
        match qmp::Qmp::open(&state::qmp_socket(state_dir), Duration::from_millis(150)) {
            Ok(mut qmp) => {
                if let Err(message) = qmp.call("query-status", None) {
                    return Err(start_failure(
                        state_dir,
                        boot,
                        &format!(
                            "the management interface did not answer a status query: {message}"
                        ),
                    ));
                }
                if let Err(message) = qmp.call("cont", None) {
                    return Err(start_failure(
                        state_dir,
                        boot,
                        &format!("the management interface rejected cont: {message}"),
                    ));
                }
                let pid_deadline = Instant::now() + Duration::from_secs(2);
                let state = loop {
                    let state = state::read_state(state_dir)
                        .ok_or_else(|| Failure::internal("state.json disappeared after start"))?;
                    if state.get("pid").and_then(Value::as_i64).is_some() {
                        break state;
                    }
                    if Instant::now() >= pid_deadline {
                        return Err(start_failure(
                            state_dir,
                            boot,
                            "the watcher did not record the emulator pid",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                };
                let pid = state["pid"].as_i64().expect("checked above");
                return Ok(json!({
                    "state": "running",
                    "boot": boot,
                    "pid": pid,
                    "started_at": state.get("started_at").cloned().unwrap_or(Value::Null),
                    "emulator": state.get("emulator").cloned().unwrap_or_else(|| emulator_json(emulator)),
                    "ssh_port": if launch.ssh_guest_port.is_some() {
                        json!(if launch.version == 2 { launch.ssh_host_port.unwrap_or(2222) } else { 2222 })
                    } else { Value::Null },
                }));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn start_failure(state_dir: &Path, boot: u64, message: &str) -> Failure {
    let tail = util::stderr_tail(&state::emulator_stderr_path(state_dir, boot), 20);
    let state = state::read_state(state_dir);
    if let Some(state) = state {
        kill_state_processes(&state);
    }
    Failure::start_failed(message, tail)
}

fn restore_resume(state_dir: &Path, boot: u64, old_bytes: &[u8]) -> Result<(), Failure> {
    let state = state::read_state(state_dir);
    if let Some(state) = state {
        kill_state_processes(&state);
    }
    let _ = fs::remove_file(state::serial_path(state_dir, boot));
    let _ = fs::remove_file(state::emulator_stderr_path(state_dir, boot));
    let _ = fs::remove_file(state::qmp_socket(state_dir));
    let _ = fs::remove_file(state::serial_input(state_dir));
    let _ = fs::remove_file(state_dir.join("stop-reason"));
    util::atomic_write(&state::state_path(state_dir), old_bytes)
        .map_err(|error| Failure::internal(format!("cannot restore state.before.json: {error}")))?;
    let _ = fs::remove_file(state::before_path(state_dir));
    Ok(())
}

fn kill_state_processes(state: &Value) {
    let watcher = state
        .get("watcher_pid")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let emulator = state.get("pid").and_then(Value::as_i64).unwrap_or(0);
    if emulator > 1 {
        util::kill(emulator, libc::SIGKILL);
    }
    if watcher > 1 && util::process_exists(watcher) {
        util::kill(watcher, libc::SIGKILL);
    }
    if emulator > 1 {
        let _ = util::wait_gone(emulator, Duration::from_secs(1));
    }
    if watcher > 1 {
        let _ = util::wait_gone(watcher, Duration::from_secs(1));
    }
}

fn emulator_json(emulator: &launch::Emulator) -> Value {
    json!({
        "binary": emulator.binary.to_string_lossy(),
        "version": emulator.version,
        "machine": emulator.machine,
        "accel": emulator.accel,
        "argv": emulator.argv,
    })
}

fn up_timeout() -> Duration {
    std::env::var("SYSEMBLE_TARGET_UP_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(UP_DEFAULT_TIMEOUT)
}

// ---------------------------------------------------------------------------
// status and down
// ---------------------------------------------------------------------------

fn status(state_dir: &Path, instance: &str) -> Result<Value, Failure> {
    let Some(state) = state::read_state(state_dir) else {
        return Ok(json!({"state": "absent"}));
    };
    if state::instance_of(&state) != Some(instance) {
        return Ok(json!({"state": "absent"}));
    }
    let state = state::settled(state_dir, state);
    let running = state::running(&state);
    let boot = state::boot_of(&state).unwrap_or(0);
    let serial_bytes = state::serial_path(state_dir, boot)
        .metadata()
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    let saves = saves::list_saves(state_dir);
    let launch = fs::read(state::launch_path(state_dir))
        .ok()
        .and_then(|bytes| launch::parse(bytes).ok());
    if running {
        let mut report = json!({
            "state": "running",
            "boot": boot,
            "pid": state.get("pid").cloned().unwrap_or(Value::Null),
            "started_at": state.get("started_at").cloned().unwrap_or(Value::Null),
            "stopped_at": Value::Null,
            "exit": Value::Null,
            "serial_bytes": serial_bytes,
            "ssh_port": state.get("ssh_port").cloned().unwrap_or(Value::Null),
            "saves": saves,
        });
        if let Some(launch) = &launch {
            let extras = m3::status_extras(state_dir, launch, true);
            if !extras.is_null() {
                if let Some(obj) = extras.as_object() {
                    for (key, value) in obj {
                        report[key] = value.clone();
                    }
                }
            }
        }
        return Ok(report);
    }
    let (exit, stopped_at) = match state.get("exit") {
        Some(exit) if !exit.is_null() => (
            exit.clone(),
            state.get("stopped_at").cloned().unwrap_or(Value::Null),
        ),
        _ => (
            json!({"code": null, "signal": null, "by": "unknown"}),
            Value::Null,
        ),
    };
    let mut report = json!({
        "state": "stopped",
        "boot": boot,
        "pid": state.get("pid").cloned().unwrap_or(Value::Null),
        "started_at": state.get("started_at").cloned().unwrap_or(Value::Null),
        "stopped_at": stopped_at,
        "exit": exit,
        "serial_bytes": serial_bytes,
        "ssh_port": state.get("ssh_port").cloned().unwrap_or(Value::Null),
        "saves": saves,
    });
    if let Some(launch) = &launch {
        let extras = m3::status_extras(state_dir, launch, false);
        if !extras.is_null() {
            if let Some(obj) = extras.as_object() {
                for (key, value) in obj {
                    report[key] = value.clone();
                }
            }
        }
    }
    Ok(report)
}

fn down(state_dir: &Path, instance: &str, keep: bool, reason: Reason) -> Result<Value, Failure> {
    reach::cleanup_stale(state_dir);
    let _lock = lock::lock(
        &lock::state_lock_path(state_dir),
        MAIN_LOCK,
        "the target state directory",
    )?;
    if !keep {
        // Everything is about to be removed, and a directory with something
        // mounted in it cannot be. Nothing else is tidied: a broken state
        // directory still has to go.
        let _ = saves::cleanup_diff_only(state_dir);
    }
    let state = state::read_state(state_dir).map(|state| {
        if state::instance_of(&state) == Some(instance) {
            // One that has just ended by itself: let its watcher say how.
            state::settled(state_dir, state)
        } else {
            state
        }
    });
    let same = state
        .as_ref()
        .map(|state| state::instance_of(state) == Some(instance))
        .unwrap_or(false);
    let was = if same {
        state
            .as_ref()
            .map(|state| {
                if state::running(state) {
                    "running"
                } else {
                    "stopped"
                }
            })
            .unwrap_or("absent")
    } else {
        "absent"
    };
    if !same {
        if !keep {
            if let Some(state) = &state {
                kill_state_processes(state);
                net::cleanup_from_state(state_dir, state);
            } else {
                cleanup_state_taps(state_dir);
            }
            let _ = fs::remove_dir_all(state_dir);
        }
        return Ok(json!({"state": "absent", "was": "absent", "exit": null}));
    }
    let state = state.expect("checked above");
    let mut exit = state.get("exit").cloned().unwrap_or(Value::Null);
    if was == "running" {
        let reason_text = match reason {
            Reason::Down => "down",
            Reason::Cut => "cut",
        };
        let _ = util::write_file(&state_dir.join("stop-reason"), reason_text.as_bytes());
        if let Some(pid) = state.get("pid").and_then(Value::as_i64) {
            util::kill(pid, libc::SIGKILL);
            let _ = util::wait_gone(pid, Duration::from_secs(10));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(current) = state::read_state(state_dir) {
                if current
                    .get("exit")
                    .map(|value| !value.is_null())
                    .unwrap_or(false)
                {
                    exit = current.get("exit").cloned().unwrap_or(Value::Null);
                    break;
                }
            }
            if Instant::now() >= deadline {
                // The watcher did not record it; make the record ourselves.
                let mut current = state.clone();
                current["exit"] = json!({"code": null, "signal": 9, "by": reason_text});
                current["stopped_at"] = json!(util::now_rfc3339());
                let _ = state::write_state(state_dir, &current);
                exit = current["exit"].clone();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Some(watcher) = state.get("watcher_pid").and_then(Value::as_i64) {
            if util::process_exists(watcher) {
                util::kill(watcher, libc::SIGKILL);
            }
        }
    }
    net::cleanup_from_state(state_dir, &state);
    if !keep {
        let _ = fs::remove_dir_all(state_dir);
        return Ok(json!({"state": "absent", "was": was, "exit": null}));
    }
    // Stopped first, tidied second: whatever the tidying finds, the emulator
    // is not left running because of it.
    saves::cleanup(state_dir)?;
    Ok(json!({"state": "stopped", "was": was, "exit": exit}))
}

// ---------------------------------------------------------------------------
// serial
// ---------------------------------------------------------------------------

fn serial(
    state_dir: &Path,
    instance: &str,
    since: u64,
    max_bytes: u64,
    out: &Path,
) -> Result<Value, Failure> {
    if max_bytes > SERIAL_MAX {
        return Err(Failure::usage(format!(
            "--max-bytes must be at most {SERIAL_MAX}"
        )));
    }
    let state = state::requiring(state_dir, instance)?;
    let boot =
        state::boot_of(&state).ok_or_else(|| Failure::internal("state.json has no boot number"))?;
    let path = state::serial_path(state_dir, boot);
    let mut bytes = Vec::new();
    {
        let mut file = fs::File::open(&path)
            .map_err(|error| Failure::internal(format!("cannot open the serial log: {error}")))?;
        let size = file
            .metadata()
            .map_err(|error| Failure::internal(format!("cannot stat the serial log: {error}")))?
            .len();
        let start = since.min(size);
        let count = max_bytes.min(size - start);
        file.seek(std::io::SeekFrom::Start(start))
            .map_err(|error| Failure::internal(format!("cannot seek the serial log: {error}")))?;
        bytes.resize(count as usize, 0);
        if count > 0 {
            file.read_exact(&mut bytes).map_err(|error| {
                Failure::internal(format!("cannot read the serial log: {error}"))
            })?;
        }
        write_out(out, &bytes)?;
        let next = if since > size {
            size
        } else {
            start + bytes.len() as u64
        };
        Ok(json!({
            "boot": boot,
            "since": since,
            "next": next,
            "size": size,
            "bytes": bytes.len(),
            "sha256": sha256(&bytes),
        }))
    }
}

// ---------------------------------------------------------------------------
// frame and textbuf
// ---------------------------------------------------------------------------

fn frame(state_dir: &Path, instance: &str, out: &Path) -> Result<Value, Failure> {
    let state = state::requiring(state_dir, instance)?;
    let (display, _arch) = state::launch_display_arch(state_dir)?;
    if !state::running(&state) {
        return Err(Failure::not_running("the target is not running"));
    }
    if !display {
        return Err(Failure::invalid("this target has no display"));
    }
    let _qmp_lock = lock::lock(
        &state_dir.join("qmp.lock"),
        QMP_LOCK,
        "the management interface",
    )?;
    let mut qmp = qmp::Qmp::open(&state::qmp_socket(state_dir), QMP_TIMEOUT)?;
    let temporary = util::unique_state_temp(state_dir, "frame.png");
    let result = qmp.screendump(&temporary).map_err(Failure::not_ready);
    result?;
    let bytes = fs::read(&temporary).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        Failure::not_ready(format!("the emulator did not write a frame: {error}"))
    })?;
    let _ = fs::remove_file(&temporary);
    let (width, height) = png_dimensions(&bytes)
        .ok_or_else(|| Failure::not_ready("the emulator did not return a PNG image"))?;
    write_out(out, &bytes)?;
    Ok(json!({
        "width": width,
        "height": height,
        "bytes": bytes.len(),
        "sha256": sha256(&bytes),
        "taken_at": util::now_rfc3339(),
    }))
}

fn textbuf(state_dir: &Path, instance: &str, out: &Path) -> Result<Value, Failure> {
    let state = state::requiring(state_dir, instance)?;
    let (display, arch) = state::launch_display_arch(state_dir)?;
    if !state::running(&state) {
        return Err(Failure::not_running("the target is not running"));
    }
    if !display {
        return Err(Failure::invalid("this target has no display"));
    }
    if arch != launch::X86_64 {
        return Err(Failure::unsupported(
            "the text buffer is only available on x86_64 targets",
        ));
    }
    let _qmp_lock = lock::lock(
        &state_dir.join("qmp.lock"),
        QMP_LOCK,
        "the management interface",
    )?;
    let mut qmp = qmp::Qmp::open(&state::qmp_socket(state_dir), QMP_TIMEOUT)?;
    let temporary = util::unique_state_temp(state_dir, "textbuf");
    qmp.pmemsave(TEXTBUF_ADDRESS, TEXTBUF_SIZE, &temporary)
        .map_err(Failure::not_ready)?;
    let bytes = fs::read(&temporary).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        Failure::not_ready(format!(
            "the emulator did not write the text buffer: {error}"
        ))
    })?;
    let _ = fs::remove_file(&temporary);
    if bytes.len() != TEXTBUF_SIZE as usize {
        return Err(Failure::not_ready(format!(
            "the emulator wrote {} bytes instead of {TEXTBUF_SIZE}",
            bytes.len()
        )));
    }
    write_out(out, &bytes)?;
    Ok(json!({
        "cols": 80,
        "rows": 25,
        "bytes": bytes.len(),
        "sha256": sha256(&bytes),
        "taken_at": util::now_rfc3339(),
    }))
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if bytes.len() < 24 || bytes[..8] != SIGNATURE {
        return None;
    }
    if &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((width, height))
}

// ---------------------------------------------------------------------------
// keys and serial-write
// ---------------------------------------------------------------------------

fn keys(
    state_dir: &Path,
    instance: &str,
    from: &Path,
    gap_ms: u64,
    hold_ms: u64,
) -> Result<Value, Failure> {
    let state = state::requiring(state_dir, instance)?;
    let (display, _arch) = state::launch_display_arch(state_dir)?;
    if !state::running(&state) {
        return Err(Failure::not_running("the target is not running"));
    }
    if !display {
        return Err(Failure::invalid("this target has no display"));
    }
    let bytes =
        fs::read(from).map_err(|error| Failure::invalid(format!("cannot read --from: {error}")))?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| Failure::invalid(format!("--from is not valid JSON: {error}")))?;
    let items = value
        .as_array()
        .ok_or_else(|| Failure::invalid("--from must be a JSON array of key arrays"))?;
    if items.len() > KEYS_MAX {
        return Err(Failure::usage(format!(
            "at most {KEYS_MAX} key items may be sent at once"
        )));
    }
    let mut keys: Vec<Vec<String>> = Vec::with_capacity(items.len());
    for item in items {
        let array = item
            .as_array()
            .ok_or_else(|| Failure::invalid("every key item must be an array"))?;
        let mut names = Vec::with_capacity(array.len());
        for name in array {
            names.push(
                name.as_str()
                    .ok_or_else(|| Failure::invalid("key names must be strings"))?
                    .to_string(),
            );
        }
        keys.push(names);
    }
    let _qmp_lock = lock::lock(
        &state_dir.join("qmp.lock"),
        QMP_LOCK,
        "the management interface",
    )?;
    let mut qmp = qmp::Qmp::open(&state::qmp_socket(state_dir), QMP_TIMEOUT)?;
    let gap = gap_ms
        .checked_add(hold_ms)
        .ok_or_else(|| Failure::usage("--gap-ms and --hold-ms are too large"))?;
    let gap = Duration::from_millis(gap);
    for (index, names) in keys.iter().enumerate() {
        if let Err(message) = qmp.send_key(names) {
            return Err(Failure::invalid(format!(
                "key item {} was rejected: {message}",
                index + 1
            ))
            .with_sent(index));
        }
        if index + 1 < keys.len() {
            std::thread::sleep(gap);
        }
    }
    Ok(json!({"sent": keys.len()}))
}

/// The most pointer actions one call takes.
const POINTER_MAX: usize = 64;

/// The largest value of an axis of the pointing device.
const POINTER_AXIS_MAX: u64 = 32767;

/// Where pixel `at` of `size` pixels is on an axis of the pointing device.
fn on_axis(at: u64, size: u64) -> u64 {
    if size <= 1 {
        0
    } else {
        (at * POINTER_AXIS_MAX + (size - 1) / 2) / (size - 1)
    }
}

/// The emulator's events for one pointer action, in the groups they are
/// sent in. A position outside the screen is an error.
fn pointer_events(
    action: &Value,
    index: usize,
    width: u64,
    height: u64,
) -> Result<Vec<Vec<Value>>, Failure> {
    let wrong = |what: &str| Failure::invalid(format!("pointer action {}: {what}", index + 1));
    let object = action
        .as_object()
        .ok_or_else(|| wrong("is not an object"))?;
    let kind = object
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| wrong("has no action"))?;
    let number = |name: &str| {
        object
            .get(name)
            .and_then(Value::as_u64)
            .ok_or_else(|| wrong(&format!("`{name}` must be a whole number")))
    };
    let position = || -> Result<Vec<Value>, Failure> {
        let (x, y) = (number("x")?, number("y")?);
        if x >= width || y >= height {
            return Err(wrong(&format!(
                "{x},{y} is outside the {width}x{height} screen"
            )));
        }
        Ok(vec![
            json!({"type": "abs", "data": {"axis": "x", "value": on_axis(x, width)}}),
            json!({"type": "abs", "data": {"axis": "y", "value": on_axis(y, height)}}),
        ])
    };
    let button = || -> Result<&str, Failure> {
        match object.get("button").and_then(Value::as_str) {
            Some(name @ ("left" | "right" | "middle")) => Ok(name),
            _ => Err(wrong("`button` must be left, right or middle")),
        }
    };
    let pressed =
        |name: &str, down: bool| json!({"type": "btn", "data": {"down": down, "button": name}});
    match kind {
        "move" => Ok(vec![position()?]),
        "press" => Ok(vec![vec![pressed(button()?, true)]]),
        "release" => Ok(vec![vec![pressed(button()?, false)]]),
        "click" => {
            let name = button()?;
            Ok(vec![
                position()?,
                vec![pressed(name, true)],
                vec![pressed(name, false)],
            ])
        }
        "scroll" => {
            let lines = object
                .get("lines")
                .and_then(Value::as_i64)
                .filter(|lines| *lines != 0 && lines.unsigned_abs() <= 100)
                .ok_or_else(|| wrong("`lines` must be a whole number from -100 to 100, not 0"))?;
            // Positive scrolls down.
            let wheel = if lines > 0 { "wheel-down" } else { "wheel-up" };
            let mut groups = Vec::new();
            for _ in 0..lines.unsigned_abs() {
                groups.push(vec![pressed(wheel, true)]);
                groups.push(vec![pressed(wheel, false)]);
            }
            Ok(groups)
        }
        _ => Err(wrong("is not move, press, release, click or scroll")),
    }
}

fn pointer(state_dir: &Path, instance: &str, from: &Path, gap_ms: u64) -> Result<Value, Failure> {
    let state = state::requiring(state_dir, instance)?;
    let (display, _arch) = state::launch_display_arch(state_dir)?;
    if !state::running(&state) {
        return Err(Failure::not_running("the target is not running"));
    }
    if !display || !state::launch_pointer(state_dir)? {
        return Err(Failure::invalid("this target has no pointing device"));
    }
    let bytes =
        fs::read(from).map_err(|error| Failure::invalid(format!("cannot read --from: {error}")))?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| Failure::invalid(format!("--from is not valid JSON: {error}")))?;
    let actions = value
        .as_array()
        .ok_or_else(|| Failure::invalid("--from must be a JSON array of pointer actions"))?;
    if actions.len() > POINTER_MAX {
        return Err(Failure::usage(format!(
            "at most {POINTER_MAX} pointer actions may be sent at once"
        )));
    }
    let _qmp_lock = lock::lock(
        &state_dir.join("qmp.lock"),
        QMP_LOCK,
        "the management interface",
    )?;
    let mut qmp = qmp::Qmp::open(&state::qmp_socket(state_dir), QMP_TIMEOUT)?;
    // The size of the screen as it is now: positions are pixels of it.
    let temporary = util::unique_state_temp(state_dir, "pointer.png");
    let dumped = qmp.screendump(&temporary).map_err(Failure::not_ready);
    let header = fs::read(&temporary);
    let _ = fs::remove_file(&temporary);
    dumped?;
    let (width, height) = header
        .ok()
        .and_then(|bytes| png_dimensions(&bytes))
        .ok_or_else(|| Failure::not_ready("the emulator did not say how large its screen is"))?;
    // Everything is checked before the first event goes out.
    let mut groups: Vec<(usize, Vec<Vec<Value>>)> = Vec::with_capacity(actions.len());
    for (index, action) in actions.iter().enumerate() {
        let events = pointer_events(action, index, u64::from(width), u64::from(height))
            .map_err(|failure| failure.with_sent(0))?;
        groups.push((index, events));
    }
    let gap = Duration::from_millis(gap_ms);
    for (index, events) in &groups {
        for (place, group) in events.iter().enumerate() {
            if let Err(message) = qmp.input_send_event(group) {
                return Err(Failure::invalid(format!(
                    "pointer action {} was rejected: {message}",
                    index + 1
                ))
                .with_sent(*index));
            }
            if place + 1 < events.len() {
                std::thread::sleep(gap);
            }
        }
        if index + 1 < groups.len() {
            std::thread::sleep(gap);
        }
    }
    Ok(json!({"sent": groups.len(), "width": width, "height": height}))
}

fn serial_write(state_dir: &Path, instance: &str, from: &Path) -> Result<Value, Failure> {
    let state = state::requiring(state_dir, instance)?;
    if !state::running(&state) {
        return Err(Failure::not_running("the target is not running"));
    }
    let bytes =
        fs::read(from).map_err(|error| Failure::invalid(format!("cannot read --from: {error}")))?;
    if bytes.len() > SERIAL_WRITE_MAX {
        return Err(Failure::usage(format!(
            "at most {SERIAL_WRITE_MAX} bytes may be written at once"
        )));
    }
    let _serial_lock = lock::lock(&state_dir.join("serial.lock"), QMP_LOCK, "the serial port")?;
    // The serial port's input is a named pipe the emulator reads at the pace
    // the target takes bytes. What is written stays in the pipe until then,
    // whoever wrote it being gone or not — nothing is dropped, and nothing
    // the target prints comes back this way.
    let mut pipe = open_serial_input(&state::serial_input(state_dir))?;
    let is_pipe = pipe
        .metadata()
        .map(|metadata| metadata.file_type().is_fifo())
        .unwrap_or(false);
    if !is_pipe {
        return Err(Failure::internal("the serial input is not a pipe"));
    }
    let deadline = Instant::now() + SERIAL_TAKEN_TIMEOUT;
    let mut written = 0;
    loop {
        while written < bytes.len() {
            match pipe.write(&bytes[written..]) {
                Ok(count) => written += count,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {
                    return Err(Failure::not_running(
                        "the target stopped while its serial input was being written",
                    ))
                }
                Err(error) => {
                    return Err(Failure::not_ready(format!(
                        "cannot write to the serial input: {error}"
                    )))
                }
            }
        }
        // Done when all of it is in the pipe and the pipe is empty again.
        let waiting = waiting_in(&pipe).map_err(|error| {
            Failure::internal(format!(
                "cannot tell whether the target took the bytes from its serial port: {error}"
            ))
        })?;
        if written == bytes.len() && waiting == 0 {
            break;
        }
        // Nobody reads the pipe any more: the emulator (and its watcher) went
        // away after the check above. Waiting would only run out the clock.
        let mut poll = libc::pollfd {
            fd: pipe.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: one valid pollfd, and the count says so.
        if unsafe { libc::poll(&mut poll, 1, 0) } > 0 && poll.revents & libc::POLLERR != 0 {
            return Err(Failure::not_running(
                "the target stopped while its serial input was being written",
            ));
        }
        if Instant::now() >= deadline {
            // The pipe hands bytes on in the order they came; what an earlier
            // call left in it goes first. So of this call's bytes, the ones
            // still waiting are at most what is in the pipe.
            let taken = written - waiting.min(written);
            return Err(Failure::new(
                "timeout",
                format!(
                    "the target took {taken} of {} bytes from its serial port within {} s; {waiting} more are queued and will reach it when it reads again, {} were not handed over",
                    bytes.len(),
                    SERIAL_TAKEN_TIMEOUT.as_secs(),
                    bytes.len() - written
                ),
            )
            .with_sent(taken));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(json!({"bytes": bytes.len()}))
}

/// The writing end of the serial input. Nobody having the reading end means
/// the emulator went away after it was last looked for.
fn open_serial_input(path: &Path) -> Result<fs::File, Failure> {
    fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| match error.raw_os_error() {
            Some(libc::ENXIO) => Failure::not_running("the target is not running"),
            _ => Failure::not_ready(format!("cannot open the serial input: {error}")),
        })
}

/// How many bytes are in a pipe, written and not yet read.
fn waiting_in(pipe: &fs::File) -> std::io::Result<usize> {
    let mut waiting: libc::c_int = 0;
    // SAFETY: `pipe` is open and `waiting` a valid place for the one integer
    // this request writes.
    let done = unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &mut waiting) };
    if done != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(waiting.max(0) as usize)
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn write_out(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    util::atomic_write(path, bytes)
        .map_err(|error| Failure::internal(format!("cannot write {}: {error}", path.display())))
}

fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut text = String::with_capacity(64);
    for byte in digest {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_serial_input_nobody_reads_belongs_to_a_target_that_is_not_running() {
        let path =
            std::env::temp_dir().join(format!("sysemble-serial-input-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        assert_eq!(open_serial_input(&path).unwrap_err().code, "not_ready");
        let reader = util::fresh_pipe(&path).unwrap();
        open_serial_input(&path).unwrap();
        drop(reader);
        let gone = open_serial_input(&path).map(|_| ());
        fs::remove_file(&path).unwrap();
        assert_eq!(gone.unwrap_err().code, "not_running");
    }
}
