//! Target save points: the mutable disk files copied whole while stopped.
//!
//! A save point is built under `saves/.new-<n>/` and renamed only after every
//! file is copied, hashed, written and synced. A restore first verifies every
//! copy in `restore.tmp/`, then writes a marker and renames the files into
//! place. A later command rolls an interrupted restore forward; a restore cut
//! off before its marker leaves the current files untouched.

use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::target::compare;
use crate::target::error::Failure;
use crate::target::launch::{self, ExtraDisk, Launch, MainDisk};
use crate::target::lock;
use crate::target::state;
use crate::target::util;

const LOCK_TIMEOUT: Duration = Duration::from_secs(2);
const RESERVE_DEFAULT: u64 = 64 * 1024 * 1024;
const MAX_SAVES: usize = 1000;
const CHUNK: usize = 1024 * 1024;
const HOLE: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRecord {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug)]
pub struct SavePoint {
    pub id: String,
    pub instance: String,
    pub files: Vec<FileRecord>,
}

pub fn save(state_dir: &Path, instance: &str, timeout_s: u64) -> Result<Value, Failure> {
    let _lock = lock::lock(
        &lock::state_lock_path(state_dir),
        LOCK_TIMEOUT,
        "the target state directory",
    )?;
    // Whose directory this is and whether it is stopped come first: nothing
    // is tidied in a directory that is not this target's, or under one that
    // runs.
    let state = state::requiring(state_dir, instance)?;
    if state::running(&state) {
        return Err(Failure::running("the target is running; stop it first"));
    }
    cleanup(state_dir)?;
    let launch = read_launch(state_dir)?;
    let files = current_files(&launch, state_dir);
    if files.is_empty() {
        return Err(Failure::invalid("this target has no mutable disks to save"));
    }
    let boot = state::boot_of(&state).unwrap_or(0);
    let deadline = Instant::now() + Duration::from_secs(timeout_s.max(1));
    let mut needed = 0u64;
    for (_, path) in &files {
        let metadata = fs::symlink_metadata(path).map_err(|_| {
            Failure::internal(format!("the state file is missing: {}", path.display()))
        })?;
        if !metadata.is_file() {
            return Err(Failure::internal(format!(
                "the state file is not a regular file: {}",
                path.display()
            )));
        }
        needed = needed.saturating_add(metadata.blocks().saturating_mul(512));
    }
    ensure_space(state_dir, needed, RESERVE_DEFAULT)?;

    let saves = state_dir.join("saves");
    create_dir(&saves)?;
    let existing = save_numbers(state_dir);
    if existing.len() >= MAX_SAVES {
        return Err(Failure::invalid("this target already has 1000 save points"));
    }
    let next = existing
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    if next > MAX_SAVES as u64 {
        return Err(Failure::invalid("this target already has 1000 save points"));
    }
    let id = format!("t{next}");
    let new = saves.join(format!(".new-{next}"));
    create_dir(&new)?;
    let result = (|| -> Result<Value, Failure> {
        let mut records = Vec::new();
        for (index, (name, source)) in files.iter().enumerate() {
            let destination = new.join(name);
            let (bytes, digest) = copy_sparse(source, &destination, deadline)?;
            records.push(FileRecord {
                name: name.clone(),
                bytes,
                sha256: digest,
            });
            if index == 0 {
                stop_after("save-copied-1");
            }
        }
        sync_dir(&new)?;
        let total: u64 = records.iter().map(|record| record.bytes).sum();
        let save = json!({
            "version": 1,
            "id": id,
            "instance": state::instance_of(&state).unwrap_or(instance),
            "boot": boot,
            "created_at": util::now_rfc3339(),
            "files": records.iter().map(record_json).collect::<Vec<_>>(),
        });
        util::atomic_write(&new.join("save.json"), &util::json_bytes(&save))
            .map_err(|error| Failure::internal(format!("cannot write save.json: {error}")))?;
        sync_dir(&new)?;
        stop_after("save-json");
        if Instant::now() >= deadline {
            return Err(Failure::new(
                "timeout",
                "save did not finish within the time limit",
            ));
        }
        fs::rename(&new, saves.join(&id))
            .map_err(|error| Failure::internal(format!("cannot finish the save point: {error}")))?;
        sync_dir(&saves)?;
        Ok(json!({
            "id": id,
            "boot": boot,
            "bytes": total,
            "files": records.iter().map(record_json).collect::<Vec<_>>(),
        }))
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&new);
    }
    result
}

pub fn load(state_dir: &Path, instance: &str, id: &str, timeout_s: u64) -> Result<Value, Failure> {
    let _lock = lock::lock(
        &lock::state_lock_path(state_dir),
        LOCK_TIMEOUT,
        "the target state directory",
    )?;
    let state = state::requiring(state_dir, instance)?;
    if state::running(&state) {
        return Err(Failure::running("the target is running; stop it first"));
    }
    cleanup(state_dir)?;
    if !valid_id(id) {
        return Err(Failure::usage(format!("invalid save point id `{id}`")));
    }
    let launch = read_launch(state_dir)?;
    let current = current_files(&launch, state_dir);
    let save_dir = state_dir.join("saves").join(id);
    let point = match read_save_point(&save_dir)? {
        Some(point) => point,
        None => {
            return Err(Failure::not_found(format!(
                "the save point `{id}` does not exist"
            )))
        }
    };
    if point.id != id {
        return Err(Failure::mismatch(format!(
            "the save point `{id}` names itself `{}`",
            point.id
        )));
    }
    if point.instance != instance {
        return Err(Failure::mismatch(format!(
            "the save point `{id}` belongs to another instance"
        )));
    }
    let current_names: Vec<&str> = current.iter().map(|(name, _)| name.as_str()).collect();
    let point_names: Vec<&str> = point.files.iter().map(|file| file.name.as_str()).collect();
    if current_names != point_names {
        return Err(Failure::mismatch(format!(
            "the save point `{id}` does not match this target's mutable files"
        )));
    }
    let mut needed = 0u64;
    for record in &point.files {
        let path = save_dir.join(&record.name);
        let metadata = fs::symlink_metadata(&path).map_err(|_| {
            Failure::mismatch(format!("the save point is missing `{}`", record.name))
        })?;
        if !metadata.is_file() {
            return Err(Failure::mismatch(format!(
                "the save point file `{}` is not a regular file",
                record.name
            )));
        }
        needed = needed.saturating_add(metadata.blocks().saturating_mul(512));
    }
    ensure_space(state_dir, needed, RESERVE_DEFAULT)?;
    let deadline = Instant::now() + Duration::from_secs(timeout_s.max(1));
    let restore = state_dir.join("restore.tmp");
    create_dir(&restore)?;
    // Once the marker is written the restore will be finished, by this call
    // or by the next command's tidying; from then on `restore.tmp` is the
    // only copy of what has not been put in place yet and must stay.
    let marker_written = std::cell::Cell::new(false);
    let result = (|| -> Result<Value, Failure> {
        for record in &point.files {
            let source = save_dir.join(&record.name);
            let destination = restore.join(&record.name);
            let (bytes, digest) = copy_sparse(&source, &destination, deadline)?;
            if bytes != record.bytes || digest != record.sha256 {
                return Err(Failure::mismatch(format!(
                    "the save point file `{}` does not match what was recorded",
                    record.name
                )));
            }
        }
        sync_dir(&restore)?;
        stop_after("load-copied");
        validate_restored(&launch, &restore, &point)?;
        if Instant::now() >= deadline {
            return Err(Failure::new(
                "timeout",
                "load did not finish within the time limit",
            ));
        }
        let marker = json!({
            "version": 1,
            "id": point.id,
            "files": point.files.iter().map(record_json).collect::<Vec<_>>(),
        });
        util::atomic_write(&state_dir.join("restore.json"), &util::json_bytes(&marker))
            .map_err(|error| Failure::internal(format!("cannot write restore.json: {error}")))?;
        marker_written.set(true);
        sync_dir(state_dir)?;
        stop_after("load-marker");
        for (index, record) in point.files.iter().enumerate() {
            fs::rename(restore.join(&record.name), state_dir.join(&record.name)).map_err(
                |error| {
                    Failure::internal(format!("cannot put `{}` in place: {error}", record.name))
                },
            )?;
            if index == 0 {
                stop_after("load-rename-1");
            }
        }
        sync_dir(state_dir)?;
        stop_after("load-renamed");
        let _ = fs::remove_file(state_dir.join("restore.json"));
        let _ = fs::remove_dir_all(&restore);
        sync_dir(state_dir)?;
        let bytes: u64 = point.files.iter().map(|file| file.bytes).sum();
        Ok(json!({
            "id": point.id,
            "files": point.files.len(),
            "bytes": bytes,
        }))
    })();
    if result.is_err() && !marker_written.get() {
        let _ = fs::remove_dir_all(&restore);
    }
    result
}

fn save_numbers(state_dir: &Path) -> Vec<u64> {
    let Ok(entries) = fs::read_dir(state_dir.join("saves")) else {
        return Vec::new();
    };
    let mut numbers = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(number) = name.strip_prefix('t').and_then(|n| n.parse::<u64>().ok()) else {
            continue;
        };
        if entry.path().is_dir() {
            numbers.push(number);
        }
    }
    numbers
}

pub fn list_saves(state_dir: &Path) -> Vec<String> {
    let saves = state_dir.join("saves");
    let Ok(entries) = fs::read_dir(&saves) else {
        return Vec::new();
    };
    let mut numbered: Vec<(u64, String)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(number) = name.strip_prefix('t').and_then(|n| n.parse::<u64>().ok()) else {
            continue;
        };
        if number == 0 || !entry.path().join("save.json").is_file() {
            continue;
        }
        numbered.push((number, name.to_string()));
    }
    numbered.sort_by_key(|(number, _)| *number);
    numbered.into_iter().map(|(_, name)| name).collect()
}

pub fn current_files(launch: &Launch, state_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut files = Vec::new();
    if let MainDisk::Disk { .. } = &launch.main {
        files.push(("overlay.qcow2".to_string(), state_dir.join("overlay.qcow2")));
    }
    for (index, disk) in launch.disks.iter().enumerate() {
        if let ExtraDisk::Blank { .. } = disk {
            let name = format!("disk-{}.qcow2", index + 1);
            files.push((name.clone(), state_dir.join(name)));
        }
    }
    if launch.firmware == "uefi" {
        files.push(("vars.fd".to_string(), state_dir.join("vars.fd")));
    }
    files
}

pub fn read_save_point(dir: &Path) -> Result<Option<SavePoint>, Failure> {
    let path = dir.join("save.json");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(Failure::internal(format!(
                "cannot read {}: {error}",
                path.display()
            )))
        }
    };
    read_save_bytes(&bytes).map(Some)
}

pub fn read_save_bytes(bytes: &[u8]) -> Result<SavePoint, Failure> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| Failure::mismatch(format!("save.json is not valid JSON: {error}")))?;
    let object = value
        .as_object()
        .ok_or_else(|| Failure::mismatch("save.json is not an object"))?;
    if object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(Failure::mismatch("save.json has an unsupported version"));
    }
    let id = string(object, "id")?;
    if !valid_id(&id) {
        return Err(Failure::mismatch("save.json has an invalid id"));
    }
    let instance = string(object, "instance")?;
    let files_value = object
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| Failure::mismatch("save.json has no file list"))?;
    if files_value.is_empty() {
        return Err(Failure::mismatch("save.json has an empty file list"));
    }
    let mut files = Vec::new();
    for entry in files_value {
        let object = entry
            .as_object()
            .ok_or_else(|| Failure::mismatch("save.json has a malformed file entry"))?;
        let name = string(object, "name")?;
        if !valid_file_name(&name) {
            return Err(Failure::mismatch(format!(
                "save.json names a file this tool does not save: `{name}`"
            )));
        }
        let bytes = object
            .get("bytes")
            .and_then(Value::as_u64)
            .ok_or_else(|| Failure::mismatch("save.json has a file without bytes"))?;
        let sha256 = string(object, "sha256")?;
        if !is_sha256(&sha256) {
            return Err(Failure::mismatch(
                "save.json has a file without a valid digest",
            ));
        }
        files.push(FileRecord {
            name,
            bytes,
            sha256,
        });
    }
    Ok(SavePoint {
        id,
        instance,
        files,
    })
}

pub fn cleanup(state_dir: &Path) -> Result<(), Failure> {
    let marker = state_dir.join("restore.json");
    let restore = state_dir.join("restore.tmp");
    if marker.is_file() {
        recover_restore(state_dir)?;
    } else if restore.is_dir() {
        fs::remove_dir_all(&restore).map_err(|error| {
            Failure::internal(format!("cannot remove {}: {error}", restore.display()))
        })?;
        sync_dir(state_dir)?;
    }
    compare::cleanup_diff(state_dir)?;
    remove_new(state_dir)?;
    Ok(())
}

pub fn cleanup_diff_only(state_dir: &Path) -> Result<(), Failure> {
    compare::cleanup_diff(state_dir)
}

pub fn remove_new(state_dir: &Path) -> Result<(), Failure> {
    let saves = state_dir.join("saves");
    let Ok(entries) = fs::read_dir(&saves) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with(".new-") {
            let path = entry.path();
            if path.is_dir() {
                fs::remove_dir_all(&path).map_err(|error| {
                    Failure::internal(format!("cannot remove {}: {error}", path.display()))
                })?;
            } else {
                let _ = fs::remove_file(path);
            }
        }
    }
    Ok(())
}

fn recover_restore(state_dir: &Path) -> Result<(), Failure> {
    let marker = state_dir.join("restore.json");
    let bytes = fs::read(&marker)
        .map_err(|error| Failure::internal(format!("cannot read restore.json: {error}")))?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|error| Failure::internal(format!("restore.json is not valid JSON: {error}")))?;
    let object = value
        .as_object()
        .ok_or_else(|| Failure::internal("restore.json is not an object"))?;
    if object.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(Failure::internal("restore.json has an unsupported version"));
    }
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::internal("restore.json has no id"))?;
    if !valid_id(id) {
        return Err(Failure::internal("restore.json has an invalid id"));
    }
    let files = object
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| Failure::internal("restore.json has no file list"))?;
    if files.is_empty() {
        return Err(Failure::internal("restore.json has an empty file list"));
    }
    let restore = state_dir.join("restore.tmp");
    // Verify every file before changing any name: one bad file must leave the
    // whole restore exactly as it was found.
    struct Pending {
        name: String,
        temporary: Option<PathBuf>,
        destination: PathBuf,
    }
    let mut pending = Vec::with_capacity(files.len());
    for entry in files {
        let object = entry
            .as_object()
            .ok_or_else(|| Failure::internal("restore.json has a malformed file entry"))?;
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::internal("restore.json has a file without a name"))?;
        if !valid_file_name(name) {
            return Err(Failure::internal(format!(
                "restore.json names `{name}`, which is not a saved file"
            )));
        }
        let expected = object
            .get("bytes")
            .and_then(Value::as_u64)
            .ok_or_else(|| Failure::internal("restore.json has a file without bytes"))?;
        let expected_sha = object
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::internal("restore.json has a file without a digest"))?;
        if !is_sha256(expected_sha) {
            return Err(Failure::internal("restore.json has an invalid digest"));
        }
        let temporary = restore.join(name);
        let destination = state_dir.join(name);
        if temporary.exists() {
            let metadata = fs::metadata(&temporary).map_err(|_| {
                Failure::internal(format!("cannot stat the half-restored `{name}`"))
            })?;
            if metadata.len() != expected {
                return Err(Failure::internal(format!(
                    "`{name}` in restore.tmp has {} bytes, not {expected}",
                    metadata.len()
                )));
            }
            let digest = hash_file(&temporary).map_err(|_| {
                Failure::internal(format!("cannot read the half-restored `{name}`"))
            })?;
            if digest != expected_sha {
                return Err(Failure::internal(format!(
                    "`{name}` in restore.tmp is not the file the marker recorded"
                )));
            }
            pending.push(Pending {
                name: name.to_string(),
                temporary: Some(temporary),
                destination,
            });
        } else {
            let metadata = fs::metadata(&destination).map_err(|_| {
                Failure::internal(format!(
                    "restore.json lists `{name}`, which is neither in restore.tmp nor in place"
                ))
            })?;
            if metadata.len() != expected {
                return Err(Failure::internal(format!(
                    "`{name}` is in place but has {} bytes, not {expected}",
                    metadata.len()
                )));
            }
            let digest = hash_file(&destination)
                .map_err(|_| Failure::internal(format!("cannot read the restored `{name}`")))?;
            if digest != expected_sha {
                return Err(Failure::internal(format!(
                    "`{name}` is in place but is not the file the marker recorded"
                )));
            }
            pending.push(Pending {
                name: name.to_string(),
                temporary: None,
                destination,
            });
        }
    }
    for file in pending {
        if let Some(temporary) = file.temporary {
            fs::rename(&temporary, &file.destination).map_err(|error| {
                Failure::internal(format!("cannot finish restoring `{}`: {error}", file.name))
            })?;
        }
    }
    sync_dir(state_dir)?;
    fs::remove_file(&marker)
        .map_err(|error| Failure::internal(format!("cannot remove restore.json: {error}")))?;
    let _ = fs::remove_dir_all(&restore);
    sync_dir(state_dir)?;
    Ok(())
}

fn validate_restored(launch: &Launch, restore: &Path, point: &SavePoint) -> Result<(), Failure> {
    for file in &point.files {
        match file.name.as_str() {
            "overlay.qcow2" => {
                if let MainDisk::Disk { path, format } = &launch.main {
                    launch::validate_overlay(&restore.join(&file.name), path, format).map_err(
                        |_| {
                            Failure::mismatch(format!(
                                "the saved overlay `{}` cannot be started again",
                                file.name
                            ))
                        },
                    )?;
                }
            }
            name if name.starts_with("disk-") && name.ends_with(".qcow2") => {
                launch::validate_blank_disk(&restore.join(name)).map_err(|_| {
                    Failure::mismatch(format!("the saved disk `{name}` cannot be started again"))
                })?;
            }
            "vars.fd" => {}
            _ => {
                return Err(Failure::mismatch(format!(
                    "unexpected saved file `{}`",
                    file.name
                )))
            }
        }
    }
    Ok(())
}

fn read_launch(state_dir: &Path) -> Result<Launch, Failure> {
    let bytes = fs::read(state::launch_path(state_dir))
        .map_err(|_| Failure::internal("the target state has no readable launch.json"))?;
    launch::parse(bytes)
}

pub fn ensure_space(state_dir: &Path, needed: u64, default_reserve: u64) -> Result<(), Failure> {
    let reserve = std::env::var("SYSEMBLE_TARGET_SPACE_RESERVE_BYTES")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(default_reserve);
    let required = needed.saturating_add(reserve);
    let available = available_bytes(state_dir)?;
    if available < required {
        return Err(Failure::no_space(format!(
            "need {required} bytes, have {available} bytes"
        )));
    }
    Ok(())
}

fn available_bytes(path: &Path) -> Result<u64, Failure> {
    let c = CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| Failure::internal("the state directory path contains a NUL byte"))?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c.as_ptr(), &mut stats) };
    if rc != 0 {
        return Err(Failure::internal(format!(
            "cannot read the free space of {}: {}",
            path.display(),
            std::io::Error::last_os_error()
        )));
    }
    let block = if stats.f_frsize == 0 {
        stats.f_bsize as u64
    } else {
        stats.f_frsize as u64
    };
    Ok((stats.f_bavail as u64).saturating_mul(block))
}

fn copy_sparse(
    source: &Path,
    destination: &Path,
    deadline: Instant,
) -> Result<(u64, String), Failure> {
    let metadata = fs::symlink_metadata(source).map_err(|_| {
        Failure::internal(format!("the state file is missing: {}", source.display()))
    })?;
    if !metadata.is_file() {
        return Err(Failure::internal(format!(
            "the state file is not a regular file: {}",
            source.display()
        )));
    }
    let mut input = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(source)
        .map_err(|error| Failure::internal(format!("cannot open {}: {error}", source.display())))?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(destination)
        .map_err(|error| {
            Failure::internal(format!("cannot create {}: {error}", destination.display()))
        })?;
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut buffer = vec![0u8; CHUNK];
    loop {
        if Instant::now() >= deadline {
            return Err(Failure::new(
                "timeout",
                "copying the target state did not finish within the time limit",
            ));
        }
        let count = match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(Failure::internal(format!(
                    "cannot read {}: {error}",
                    source.display()
                )))
            }
        };
        hasher.update(&buffer[..count]);
        total = total.saturating_add(count as u64);
        for chunk in buffer[..count].chunks(HOLE) {
            if chunk.iter().all(|byte| *byte == 0) {
                output
                    .seek(SeekFrom::Current(chunk.len() as i64))
                    .map_err(|error| Failure::internal(format!("cannot seek the copy: {error}")))?;
            } else {
                output.write_all(chunk).map_err(|error| {
                    // The room was checked before copying; something else
                    // filled the disk meanwhile.
                    if error.raw_os_error() == Some(libc::ENOSPC) {
                        Failure::no_space(format!("the disk filled up while copying: {error}"))
                    } else {
                        Failure::internal(format!("cannot write the copy: {error}"))
                    }
                })?;
            }
        }
    }
    output
        .set_len(total)
        .and_then(|()| output.sync_all())
        .map_err(|error| Failure::internal(format!("cannot finish the copy: {error}")))?;
    Ok((total, hex(&hasher.finalize())))
}

fn record_json(record: &FileRecord) -> Value {
    json!({
        "name": record.name,
        "bytes": record.bytes,
        "sha256": record.sha256,
    })
}

pub fn hash_file(path: &Path) -> Result<String, Failure> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| Failure::internal(format!("cannot open {}: {error}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK];
    loop {
        let count = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(Failure::internal(format!(
                    "cannot read {}: {error}",
                    path.display()
                )))
            }
        };
        hasher.update(&buffer[..count]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix('t')
        .map(|number| {
            !number.is_empty()
                && number.chars().all(|ch| ch.is_ascii_digit())
                && number != "0"
                && !number.starts_with('0')
        })
        .unwrap_or(false)
}

fn valid_file_name(name: &str) -> bool {
    name == "overlay.qcow2"
        || name == "vars.fd"
        || name
            .strip_prefix("disk-")
            .and_then(|rest| rest.strip_suffix(".qcow2"))
            .map(|number| {
                !number.is_empty()
                    && !number.starts_with('0')
                    && number.chars().all(|ch| ch.is_ascii_digit())
                    && number
                        .parse::<u32>()
                        .is_ok_and(|number| (1..=32).contains(&number))
            })
            .unwrap_or(false)
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
}

fn string(object: &serde_json::Map<String, Value>, key: &str) -> Result<String, Failure> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| Failure::mismatch(format!("save.json has no {key}")))
}

fn create_dir(path: &Path) -> Result<(), Failure> {
    fs::create_dir_all(path)
        .map_err(|error| Failure::internal(format!("cannot create {}: {error}", path.display())))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| Failure::internal(format!("cannot protect {}: {error}", path.display())))
}

fn sync_dir(path: &Path) -> Result<(), Failure> {
    let file = File::open(path)
        .map_err(|error| Failure::internal(format!("cannot open {}: {error}", path.display())))?;
    file.sync_all()
        .map_err(|error| Failure::internal(format!("cannot sync {}: {error}", path.display())))
}

pub fn stop_after(step: &str) {
    if std::env::var("SYSEMBLE_TARGET_STOP_AFTER").ok().as_deref() == Some(step) {
        std::process::exit(99);
    }
}
