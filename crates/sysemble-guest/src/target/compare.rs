//! `target diff`: compare the mutable disks of two save points (or one save
//! point and the current files) with the ordinary directory comparison.
//!
//! Each side gets a disposable qcow2 overlay, is attached through the network
//! block device, and its partitions are mounted read-only with their journals
//! replayed into the overlay. Everything attached or mounted belongs to a
//! `Scene`, which dismantles it in reverse order on success, failure, timeout
//! or an error.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::diff::mount;
use crate::target::error::Failure;
use crate::target::launch::{self, Launch, MainDisk};
use crate::target::lock;
use crate::target::saves::{self, SavePoint};
use crate::target::state;
use crate::target::util;

const LOCK_TIMEOUT: Duration = Duration::from_secs(2);
const DIFF_RESERVE: u64 = 256 * 1024 * 1024;
const NBD_WAIT: Duration = Duration::from_secs(5);
/// How long a partition listing has to stay the same to be taken as final.
const SETTLED_FOR: Duration = Duration::from_millis(250);
/// How long a partition's device node is waited for when it is away.
const NODE_WAIT: Duration = Duration::from_secs(2);
const REPORT_MAX: u64 = 16 * 1024 * 1024;
const BLKRRPART: libc::Ioctl = 0x125f;
const MOUNT_FLAGS: libc::c_ulong =
    libc::MS_RDONLY | libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC | libc::MS_NOATIME;

static CANCEL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(signal: libc::c_int) {
    CANCEL.store(signal, Ordering::SeqCst);
}

fn install_signals() -> Result<(), Failure> {
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        if unsafe { libc::signal(signal, on_signal as *const () as libc::sighandler_t) }
            == libc::SIG_ERR
        {
            return Err(Failure::internal("cannot install a signal handler"));
        }
    }
    Ok(())
}

fn check_signal() -> Result<(), Failure> {
    let signal = CANCEL.load(Ordering::SeqCst);
    if signal == 0 {
        Ok(())
    } else {
        Err(Failure::new(
            "interrupted",
            "the comparison was interrupted",
        ))
    }
}

#[derive(Clone)]
struct SideFile {
    path: PathBuf,
    sha256: String,
}

struct Side {
    files: BTreeMap<String, SideFile>,
}

#[derive(Clone)]
struct Partition {
    number: u64,
    start: u64,
    device: PathBuf,
}

pub fn diff(
    state_dir: &Path,
    instance: &str,
    from: &str,
    to: Option<&str>,
    out: &Path,
    timeout_s: u64,
) -> Result<Value, Failure> {
    if to == Some(from) {
        return Err(Failure::usage("--from and --to name the same save point"));
    }
    install_signals()?;
    if CANCEL.load(Ordering::SeqCst) != 0 {
        std::process::exit(crate::exit::interrupted(CANCEL.load(Ordering::SeqCst)) as i32);
    }
    let _lock = lock::lock(
        &lock::state_lock_path(state_dir),
        LOCK_TIMEOUT,
        "the target state directory",
    )?;
    let state = state::requiring(state_dir, instance)?;
    if state::running(&state) {
        return Err(Failure::running("the target is running; stop it first"));
    }
    saves::cleanup(state_dir)?;
    let launch = read_launch(state_dir)?;
    let current = saves::current_files(&launch, state_dir);
    let from_dir = state_dir.join("saves").join(from);
    let from_point = read_point(&from_dir, from)?;
    let to_point = match to {
        Some(id) => Some(read_point(&state_dir.join("saves").join(id), id)?),
        None => None,
    };
    if from_point.instance != instance {
        return Err(Failure::mismatch(format!(
            "the save point `{from}` belongs to another instance"
        )));
    }
    if let Some(point) = &to_point {
        if point.instance != instance {
            return Err(Failure::mismatch(format!(
                "the save point `{}` belongs to another instance",
                to.unwrap_or("")
            )));
        }
    }
    let from_side = point_side(&from_dir, &from_point)?;
    let to_side = match (&to_point, to) {
        (Some(point), Some(id)) => point_side(&state_dir.join("saves").join(id), point)?,
        _ => current_side(&current)?,
    };
    validate_side(&launch, &from_side)?;
    validate_side(&launch, &to_side)?;
    ensure_same_files(&from_side, &to_side)?;
    let firmware_vars = compare_vars(&from_side, &to_side)?;
    saves::ensure_space(state_dir, 0, DIFF_RESERVE)?;
    let has_disks = from_side
        .files
        .keys()
        .any(|name| name.as_str() != "vars.fd");
    if has_disks {
        ensure_nbd()?;
    }
    let deadline = Instant::now() + Duration::from_secs(timeout_s.max(1));
    let total_started = Instant::now();
    let tmp = state_dir.join("diff.tmp");
    if tmp.exists() {
        return Err(Failure::internal("diff.tmp was not cleaned up"));
    }
    if has_disks {
        make_dir(&tmp)?;
    }
    let result = (|| -> Result<Value, Failure> {
        let mut disks = Vec::new();
        let mut skipped: Vec<Value> = Vec::new();
        let mut compared = 0usize;
        let mut timing = Timings::default();
        let mut first_pair = true;
        let mut names: Vec<String> = from_side
            .files
            .keys()
            .filter(|name| name.as_str() != "vars.fd")
            .cloned()
            .collect();
        names.sort_by_key(|name| disk_sort_key(name));
        for name in names {
            check_signal()?;
            let label = disk_label(&name);
            let old = from_side.files.get(&name).expect("checked");
            let new = to_side.files.get(&name).expect("checked");
            let one = compare_disk(
                label,
                old,
                new,
                &tmp,
                deadline,
                &mut first_pair,
                &mut timing,
            )?;
            compared += one.compared;
            skipped.extend(one.skipped);
            disks.push(one.disk);
        }
        check_signal()?;
        let timings = json!({
            "expose": timing.expose_ms,
            "mount": timing.mount_ms,
            "compare": timing.compare_ms,
            "dismantle": timing.dismantle_ms,
            "total": duration_ms(total_started),
        });
        let report = json!({
            "version": 1,
            "from": from,
            "to": to,
            "firmware_vars": firmware_vars,
            "disks": disks,
            "skipped": skipped,
            "timings_ms": timings,
        });
        let bytes = serde_json::to_vec(&report).map_err(|error| {
            Failure::internal(format!("cannot encode the diff report: {error}"))
        })?;
        util::atomic_write(out, &bytes).map_err(|error| {
            Failure::internal(format!("cannot write {}: {error}", out.display()))
        })?;
        let _ = fs::remove_dir_all(&tmp);
        Ok(json!({
            "bytes": bytes.len(),
            "sha256": sha256(&bytes),
            "compared": compared,
            "skipped": report["skipped"].as_array().map(Vec::len).unwrap_or(0),
        }))
    })();
    if let Err(failure) = &result {
        if failure.code == "interrupted" {
            let _ = cleanup_diff(state_dir);
            std::process::exit(crate::exit::interrupted(CANCEL.load(Ordering::SeqCst)) as i32);
        }
        if tmp.exists() {
            let _ = cleanup_diff(state_dir);
        }
    }
    result
}

#[derive(Default)]
struct Timings {
    expose_ms: u64,
    mount_ms: u64,
    compare_ms: u64,
    dismantle_ms: u64,
}

struct DiskResult {
    disk: Value,
    skipped: Vec<Value>,
    compared: usize,
}

fn compare_disk(
    label: String,
    old: &SideFile,
    new: &SideFile,
    tmp: &Path,
    deadline: Instant,
    first_pair: &mut bool,
    timing: &mut Timings,
) -> Result<DiskResult, Failure> {
    let mut scene = Scene::new(tmp);
    let expose = Instant::now();
    let old_layer = scene
        .root()
        .join(format!("{label}-old-{}.qcow2", std::process::id()));
    let new_layer = scene
        .root()
        .join(format!("{label}-new-{}.qcow2", std::process::id()));
    scene.layers.push(old_layer.clone());
    scene.layers.push(new_layer.clone());
    if let Err(reason) = create_layer(&old_layer, &old.path) {
        timing.expose_ms += duration_ms(expose);
        scene.cleanup()?;
        return Ok(skipped_disk(label, reason));
    }
    if let Err(reason) = create_layer(&new_layer, &new.path) {
        timing.expose_ms += duration_ms(expose);
        scene.cleanup()?;
        return Ok(skipped_disk(label, reason));
    }
    let Some(old_nbd) = free_nbd() else {
        timing.expose_ms += duration_ms(expose);
        scene.cleanup()?;
        return Ok(skipped_disk(label, "no free /dev/nbd device".to_string()));
    };
    let Some(new_nbd) = free_nbd_except(&old_nbd) else {
        timing.expose_ms += duration_ms(expose);
        scene.cleanup()?;
        return Ok(skipped_disk(
            label,
            "no second free /dev/nbd device".to_string(),
        ));
    };
    scene.devices.push(old_nbd.clone());
    scene.devices.push(new_nbd.clone());
    if let Err(reason) = connect_nbd(&old_nbd, &old_layer) {
        timing.expose_ms += duration_ms(expose);
        scene.cleanup()?;
        return Ok(skipped_disk(label, reason));
    }
    if let Err(reason) = connect_nbd(&new_nbd, &new_layer) {
        timing.expose_ms += duration_ms(expose);
        scene.cleanup()?;
        return Ok(skipped_disk(label, reason));
    }
    if let Err(reason) = wait_connected(&old_nbd) {
        timing.expose_ms += duration_ms(expose);
        scene.cleanup()?;
        return Ok(skipped_disk(label, reason));
    }
    if let Err(reason) = wait_connected(&new_nbd) {
        timing.expose_ms += duration_ms(expose);
        scene.cleanup()?;
        return Ok(skipped_disk(label, reason));
    }
    settle_devices();
    let old_parts = match partitions(&old_nbd) {
        Ok(parts) => parts,
        Err(reason) => {
            timing.expose_ms += duration_ms(expose);
            scene.cleanup()?;
            return Ok(skipped_disk(label, reason));
        }
    };
    let new_parts = match partitions(&new_nbd) {
        Ok(parts) => parts,
        Err(reason) => {
            timing.expose_ms += duration_ms(expose);
            scene.cleanup()?;
            return Ok(skipped_disk(label, reason));
        }
    };
    timing.expose_ms += duration_ms(expose);
    let mut disk_partitions = Vec::new();
    let mut skipped = Vec::new();
    let mut compared = 0usize;
    let pairs = pair_partitions(&old_parts, &new_parts);
    for pair in pairs {
        check_signal()?;
        if Instant::now() >= deadline {
            scene.cleanup()?;
            return Err(Failure::new(
                "timeout",
                "diff did not finish within the time limit",
            ));
        }
        let (old_part, new_part) = match (pair.old, pair.new) {
            (Some(old_part), Some(new_part)) => (old_part, new_part),
            (old_part, new_part) => {
                let number = old_part.or(new_part).map(|part| part.number);
                skipped.push(json!({
                    "disk": label,
                    "partition": number,
                    "reason": "the partition exists on only one side or starts at a different place",
                }));
                continue;
            }
        };
        let mount_started = Instant::now();
        let (old_point, new_point) = mount_points(scene.root(), &label, old_part.number);
        let mut old_mount = Mounted::new(old_point);
        let mut new_mount = Mounted::new(new_point);
        let old_fs = match sniff(&old_part.device) {
            Ok(Some(fstype)) => fstype,
            Ok(None) => {
                skipped.push(skipped_part(
                    &label,
                    old_part.number,
                    &format!(
                        "no filesystem this tool mounts (first bytes {})",
                        first_bytes(&old_part.device)
                    ),
                ));
                continue;
            }
            Err(reason) => {
                skipped.push(skipped_part(&label, old_part.number, &reason));
                continue;
            }
        };
        let new_fs = match sniff(&new_part.device) {
            Ok(Some(fstype)) => fstype,
            Ok(None) => {
                skipped.push(skipped_part(
                    &label,
                    old_part.number,
                    &format!(
                        "no filesystem this tool mounts (first bytes {})",
                        first_bytes(&new_part.device)
                    ),
                ));
                continue;
            }
            Err(reason) => {
                skipped.push(skipped_part(&label, old_part.number, &reason));
                continue;
            }
        };
        if old_fs != new_fs {
            skipped.push(skipped_part(
                &label,
                old_part.number,
                &format!("the two sides are {old_fs} and {new_fs}"),
            ));
            continue;
        }
        if !mountable(old_fs) {
            skipped.push(skipped_part(
                &label,
                old_part.number,
                &format!("this tool does not mount {old_fs}"),
            ));
            continue;
        }
        old_mount.create()?;
        if let Err(error) = old_mount.mount(&old_part.device, old_fs) {
            if old_mount.unmount().is_err() {
                let _ = scene.cleanup();
                return Err(Failure::internal(
                    "cannot unmount a partition after it failed to mount",
                ));
            }
            let reason = format!("cannot mount the older side read-only as {old_fs}: {error}");
            skipped.push(skipped_part(&label, old_part.number, &reason));
            continue;
        }
        new_mount.create()?;
        if let Err(error) = new_mount.mount(&new_part.device, new_fs) {
            let new_error = new_mount.unmount();
            let old_error = old_mount.unmount();
            if new_error.is_err() || old_error.is_err() {
                let _ = scene.cleanup();
                return Err(Failure::internal(
                    "cannot unmount a partition after the other side failed",
                ));
            }
            let reason = format!("cannot mount the newer side read-only as {new_fs}: {error}");
            skipped.push(skipped_part(&label, old_part.number, &reason));
            continue;
        }
        timing.mount_ms += duration_ms(mount_started);
        if *first_pair {
            *first_pair = false;
            saves::stop_after("diff-mounted");
        }
        let system = has_release(old_mount.path()) || has_release(new_mount.path());
        let comparison = Instant::now();
        let report = match compare_mounts(
            old_mount.path(),
            new_mount.path(),
            system,
            tmp,
            deadline,
            &mut scene,
        ) {
            Ok(report) => report,
            Err(Failure {
                code: "timeout", ..
            }) => {
                let errors = [old_mount.unmount(), new_mount.unmount()];
                scene.cleanup()?;
                if errors.iter().any(|result| result.is_err()) {
                    return Err(Failure::internal(
                        "cannot unmount a partition after the time limit",
                    ));
                }
                return Err(Failure::new(
                    "timeout",
                    "diff did not finish within the time limit",
                ));
            }
            Err(failure) if failure.code == "interrupted" => {
                let errors = [old_mount.unmount(), new_mount.unmount()];
                scene.cleanup()?;
                if errors.iter().any(|result| result.is_err()) {
                    return Err(Failure::internal(
                        "cannot unmount a partition after a signal",
                    ));
                }
                return Err(failure);
            }
            Err(failure) => {
                // Only this pair is given up: its two mounts go, the disk
                // stays attached for the partitions that follow.
                let reason = failure.message;
                if let Some(mut child) = scene.child.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                let errors = [old_mount.unmount(), new_mount.unmount()];
                if errors.iter().any(|result| result.is_err()) {
                    let _ = scene.cleanup();
                    return Err(Failure::internal(
                        "cannot unmount a partition after the comparison failed",
                    ));
                }
                skipped.push(skipped_part(&label, old_part.number, &reason));
                continue;
            }
        };
        timing.compare_ms += duration_ms(comparison);
        let dismantle = Instant::now();
        let old_result = old_mount.unmount();
        let new_result = new_mount.unmount();
        timing.dismantle_ms += duration_ms(dismantle);
        if let Err(error) = old_result.and(new_result) {
            scene.cleanup()?;
            return Err(Failure::internal(format!(
                "cannot unmount a compared partition: {error}"
            )));
        }
        compared += 1;
        disk_partitions.push(json!({
            "number": old_part.number,
            "start_sector": old_part.start,
            "filesystem": old_fs,
            "system": system,
            "report": report,
        }));
    }
    let cleanup_started = Instant::now();
    scene.cleanup()?;
    timing.dismantle_ms += duration_ms(cleanup_started);
    Ok(DiskResult {
        disk: json!({"disk": label, "partitions": disk_partitions}),
        skipped,
        compared,
    })
}

/// Where the two sides of one pair are mounted. A pair has the same partition
/// number on both sides, so the side is part of the name: two mounts on one
/// directory would put the newer side on top of the older one (and the
/// directory, once mounted read-only, cannot even be prepared a second time —
/// which is how a real workspace showed it).
fn mount_points(root: &Path, label: &str, number: u64) -> (PathBuf, PathBuf) {
    (
        root.join(format!("old-{label}-{number}")),
        root.join(format!("new-{label}-{number}")),
    )
}

fn skipped_disk(label: String, reason: String) -> DiskResult {
    DiskResult {
        disk: json!({"disk": label, "partitions": []}),
        skipped: vec![json!({"disk": label, "partition": null, "reason": reason})],
        compared: 0,
    }
}

fn skipped_part(disk: &str, partition: u64, reason: &str) -> Value {
    json!({"disk": disk, "partition": partition, "reason": reason})
}

struct PartitionPair {
    old: Option<Partition>,
    new: Option<Partition>,
}

fn pair_partitions(old: &[Partition], new: &[Partition]) -> Vec<PartitionPair> {
    let old_map: BTreeMap<(u64, u64), Partition> = old
        .iter()
        .map(|part| ((part.number, part.start), part.clone()))
        .collect();
    let new_map: BTreeMap<(u64, u64), Partition> = new
        .iter()
        .map(|part| ((part.number, part.start), part.clone()))
        .collect();
    let keys: BTreeSet<(u64, u64)> = old_map.keys().chain(new_map.keys()).copied().collect();
    keys.into_iter()
        .map(|key| PartitionPair {
            old: old_map.get(&key).cloned(),
            new: new_map.get(&key).cloned(),
        })
        .collect()
}

struct Mounted {
    path: PathBuf,
    active: bool,
}

impl Mounted {
    fn new(path: PathBuf) -> Mounted {
        Mounted {
            path,
            active: false,
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn create(&mut self) -> Result<(), Failure> {
        make_dir(&self.path)?;
        Ok(())
    }

    fn mount(&mut self, source: &Path, filesystem: &str) -> Result<(), String> {
        let source_c = CString::new(source.as_os_str().as_encoded_bytes())
            .map_err(|_| "device path contains a NUL byte".to_string())?;
        let target_c = CString::new(self.path.as_os_str().as_encoded_bytes())
            .map_err(|_| "mount point contains a NUL byte".to_string())?;
        let fstype = CString::new(filesystem).map_err(|_| "unknown filesystem".to_string())?;
        let options = if filesystem == "xfs" {
            CString::new("nouuid").expect("constant")
        } else {
            CString::new("").expect("constant")
        };
        // The node of a partition can be away for a moment (see
        // `open_settled`); a mount that finds it gone is tried again.
        let deadline = Instant::now() + NODE_WAIT;
        loop {
            let rc = unsafe {
                libc::mount(
                    source_c.as_ptr(),
                    target_c.as_ptr(),
                    fstype.as_ptr(),
                    MOUNT_FLAGS,
                    options.as_ptr() as *const libc::c_void,
                )
            };
            if rc == 0 {
                self.active = true;
                return Ok(());
            }
            let error = std::io::Error::last_os_error();
            let away = matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENXIO));
            if !away || Instant::now() >= deadline {
                return Err(error.to_string());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn unmount(&mut self) -> Result<(), String> {
        if !self.active {
            return Ok(());
        }
        self.active = false;
        let c = CString::new(self.path.as_os_str().as_encoded_bytes())
            .map_err(|_| "mount point contains a NUL byte".to_string())?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let rc = unsafe { libc::umount2(c.as_ptr(), 0) };
            if rc == 0 {
                break;
            }
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EBUSY) || Instant::now() >= deadline {
                if unsafe { libc::umount2(c.as_ptr(), libc::MNT_DETACH) } != 0 {
                    return Err(format!(
                        "cannot unmount {}: {}",
                        self.path.display(),
                        std::io::Error::last_os_error()
                    ));
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = fs::remove_dir(&self.path);
        Ok(())
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        let _ = self.unmount();
    }
}

struct Scene {
    root: PathBuf,
    devices: Vec<PathBuf>,
    layers: Vec<PathBuf>,
    child: Option<Child>,
}

impl Scene {
    fn new(root: &Path) -> Scene {
        Scene {
            root: root.to_path_buf(),
            devices: Vec::new(),
            layers: Vec::new(),
            child: None,
        }
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn cleanup(&mut self) -> Result<(), Failure> {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        for device in self.devices.drain(..).rev() {
            disconnect_nbd(&device)?;
        }
        for layer in self.layers.drain(..).rev() {
            let _ = fs::remove_file(layer);
        }
        Ok(())
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

fn compare_mounts(
    old: &Path,
    new: &Path,
    system: bool,
    tmp: &Path,
    deadline: Instant,
    scene: &mut Scene,
) -> Result<Value, Failure> {
    let exe = std::env::current_exe()
        .map_err(|error| Failure::internal(format!("cannot find this executable: {error}")))?;
    let report_path = tmp.join("report.json");
    let stderr_path = tmp.join("report.stderr");
    let stdout = File::create(&report_path)
        .map_err(|error| Failure::internal(format!("cannot create the report file: {error}")))?;
    let stderr = File::create(&stderr_path)
        .map_err(|error| Failure::internal(format!("cannot create the report stderr: {error}")))?;
    let mut command = Command::new(exe);
    command
        .args(["diff", "--old"])
        .arg(old)
        .arg("--new")
        .arg(new)
        .arg("--json");
    if !system {
        command.arg("--files-only");
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .map_err(|error| Failure::internal(format!("cannot run the comparison: {error}")))?;
    scene.child = Some(child);
    let status = loop {
        if CANCEL.load(Ordering::SeqCst) != 0 {
            // End the child before anything is unmounted: while it walks the
            // trees the mounts are busy.
            if let Some(mut child) = scene.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err(Failure::new(
                "interrupted",
                "the comparison was interrupted",
            ));
        }
        if Instant::now() >= deadline {
            if let Some(mut child) = scene.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err(Failure::new("timeout", "the comparison took too long"));
        }
        if let Some(child) = scene.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(error) => {
                    return Err(Failure::internal(format!(
                        "cannot wait for the comparison: {error}"
                    )))
                }
            }
        }
    };
    scene.child = None;
    if !status.success() {
        return Err(Failure::new(
            "internal",
            format!(
                "the comparison failed: {}",
                last_line(&stderr_path).unwrap_or_else(|| "no diagnostic output".to_string())
            ),
        ));
    }
    let size = fs::metadata(&report_path)
        .map_err(|error| Failure::internal(format!("cannot stat the report: {error}")))?
        .len();
    if size > REPORT_MAX {
        return Err(Failure::new(
            "internal",
            "the comparison report is too large",
        ));
    }
    let bytes = fs::read(&report_path)
        .map_err(|error| Failure::internal(format!("cannot read the report: {error}")))?;
    let report: Value = serde_json::from_slice(&bytes)
        .map_err(|_| Failure::new("internal", "the comparison did not produce JSON"))?;
    if !report.is_object() {
        return Err(Failure::new(
            "internal",
            "the comparison did not produce an object",
        ));
    }
    Ok(report)
}

fn create_layer(layer: &Path, backing: &Path) -> Result<(), String> {
    let program = launch::qemu_img_program().map_err(|error| error.message)?;
    let output = Command::new(program)
        .args(["create", "-f", "qcow2", "-b"])
        .arg(backing)
        .args(["-F", "qcow2"])
        .arg(layer)
        .output()
        .map_err(|error| format!("cannot run qemu-img: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot create a comparison overlay: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn free_nbd() -> Option<PathBuf> {
    free_nbd_except(Path::new(""))
}

fn free_nbd_except(except: &Path) -> Option<PathBuf> {
    for index in 0..16 {
        let name = format!("nbd{index}");
        let device = PathBuf::from(format!("/dev/{name}"));
        let sys = Path::new("/sys/block").join(&name);
        if !device.exists() || sys.join("pid").exists() || device == except {
            continue;
        }
        return Some(device);
    }
    None
}

fn connect_nbd(device: &Path, layer: &Path) -> Result<(), String> {
    let output = Command::new("qemu-nbd")
        .args(["--format=qcow2", &format!("--connect={}", device.display())])
        .arg(layer)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("cannot run qemu-nbd: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "qemu-nbd could not attach a disk: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn wait_connected(device: &Path) -> Result<(), String> {
    let name = device
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let sys = Path::new("/sys/block").join(name);
    let deadline = Instant::now() + NBD_WAIT;
    loop {
        let pid = sys.join("pid");
        let size = fs::read_to_string(sys.join("size")).unwrap_or_default();
        if pid.exists() && size.trim().parse::<u64>().unwrap_or(0) > 0 {
            // Ask the kernel to read the partition table now. The device is
            // opened read-only on purpose: closing a disk that was open for
            // writing makes the device manager read the table once more a
            // moment later, and every such reading takes the partitions'
            // device nodes away and brings them back (seen in a real
            // workspace: the nodes of one side were gone when they were
            // opened). The kernel has read the table once already when the
            // disk was attached, so a refusal here is not a failure.
            if let Ok(fd) = File::open(device) {
                let _ = unsafe { libc::ioctl(fd.as_raw_fd(), BLKRRPART) };
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!("{} did not become ready", device.display()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Wait until whoever reacts to new block devices has finished with them.
/// Best effort: where there is no device manager there is nothing to wait
/// for, and [`partitions`] and [`open_settled`] cope with what is left.
fn settle_devices() {
    let _ = Command::new("udevadm")
        .args(["settle", "--timeout=3"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Open a device node that may be away for a moment: while a partition table
/// is being read again, the nodes of its partitions do not exist.
fn open_settled(device: &Path) -> std::io::Result<File> {
    let deadline = Instant::now() + NODE_WAIT;
    loop {
        match File::open(device) {
            Ok(file) => return Ok(file),
            Err(error)
                if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENXIO))
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(error),
        }
    }
}

/// The partitions the kernel shows for `device` right now, by number.
fn listed_partitions(device: &Path) -> Result<Vec<Partition>, String> {
    let name = device
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let sys = Path::new("/sys/block").join(name);
    let prefix = format!("{name}p");
    let mut parts = Vec::new();
    let entries =
        fs::read_dir(&sys).map_err(|error| format!("cannot read {}: {error}", sys.display()))?;
    for entry in entries.flatten() {
        let entry_name = entry.file_name();
        let Some(entry_name) = entry_name.to_str() else {
            continue;
        };
        let Some(number) = entry_name
            .strip_prefix(&prefix)
            .and_then(|n| n.parse::<u64>().ok())
        else {
            continue;
        };
        // An entry that is just going away or just arriving: not listed, so
        // that the listing differs from the settled one.
        let Some(start) = fs::read_to_string(entry.path().join("start"))
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
        else {
            continue;
        };
        parts.push(Partition {
            number,
            start,
            device: PathBuf::from(format!("/dev/{entry_name}")),
        });
    }
    parts.sort_by_key(|part| part.number);
    Ok(parts)
}

/// The partitions of `device`, once they have stopped changing: the same
/// listing, with every node there to be opened, for [`SETTLED_FOR`]. A disk
/// without a partition table is one "partition 0" that is the whole disk.
fn partitions(device: &Path) -> Result<Vec<Partition>, String> {
    let deadline = Instant::now() + NBD_WAIT;
    let mut seen: Option<Vec<(u64, u64)>> = None;
    let mut since = Instant::now();
    loop {
        let parts = listed_partitions(device)?;
        let listing: Vec<(u64, u64)> = parts.iter().map(|part| (part.number, part.start)).collect();
        let all_there = parts.iter().all(|part| File::open(&part.device).is_ok());
        if all_there && seen.as_ref() == Some(&listing) {
            if since.elapsed() >= SETTLED_FOR {
                if parts.is_empty() {
                    return Ok(vec![Partition {
                        number: 0,
                        start: 0,
                        device: device.to_path_buf(),
                    }]);
                }
                return Ok(parts);
            }
        } else {
            seen = all_there.then_some(listing);
            since = Instant::now();
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the partitions of {} did not settle",
                device.display()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn sniff(device: &Path) -> Result<Option<&'static str>, String> {
    let mut file = open_settled(device)
        .map_err(|error| format!("cannot open {}: {error}", device.display()))?;
    let mut header = vec![0u8; 0x10048];
    let mut filled = 0usize;
    while filled < header.len() {
        match file.read(&mut header[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("cannot read {}: {error}", device.display())),
        }
    }
    header.truncate(filled);
    // Whatever is recognised is named; whether it is mounted is decided by
    // the caller, which can then say which filesystem it left alone.
    Ok(mount::sniff_filesystem(&header))
}

fn first_bytes(device: &Path) -> String {
    let mut prefix = vec![0u8; 8];
    let mut filled = 0usize;
    if let Ok(mut file) = open_settled(device) {
        while filled < prefix.len() {
            match file.read(&mut prefix[filled..]) {
                Ok(0) => break,
                Ok(count) => filled += count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }
    prefix.truncate(filled);
    prefix
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
}

fn mountable(filesystem: &str) -> bool {
    matches!(filesystem, "ext4" | "xfs" | "vfat")
}

fn has_release(root: &Path) -> bool {
    // Looked at, not followed: a link in the target's filesystem could point
    // anywhere in this machine.
    ["etc/os-release", "usr/lib/os-release"]
        .iter()
        .any(|name| fs::symlink_metadata(root.join(name)).is_ok())
}

fn ensure_nbd() -> Result<(), Failure> {
    if !Path::new("/sys/module/nbd").exists() {
        let _ = Command::new("modprobe")
            .args(["nbd", "max_part=16"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    if !Path::new("/dev/nbd0").exists() {
        return Err(Failure::unsupported(
            "the nbd kernel module is not available",
        ));
    }
    Ok(())
}

fn read_launch(state_dir: &Path) -> Result<Launch, Failure> {
    let bytes = fs::read(state::launch_path(state_dir))
        .map_err(|_| Failure::internal("the target state has no readable launch.json"))?;
    launch::parse(bytes)
}

fn read_point(dir: &Path, id: &str) -> Result<SavePoint, Failure> {
    if !valid_id(id) {
        return Err(Failure::usage(format!("invalid save point id `{id}`")));
    }
    match saves::read_save_point(dir)? {
        Some(point) => Ok(point),
        None => Err(Failure::not_found(format!(
            "the save point `{id}` does not exist"
        ))),
    }
}

fn point_side(dir: &Path, point: &SavePoint) -> Result<Side, Failure> {
    let mut files = BTreeMap::new();
    for record in &point.files {
        let path = dir.join(&record.name);
        if !path.is_file() {
            return Err(Failure::mismatch(format!(
                "the save point is missing `{}`",
                record.name
            )));
        }
        files.insert(
            record.name.clone(),
            SideFile {
                path,
                sha256: record.sha256.clone(),
            },
        );
    }
    Ok(Side { files })
}

fn current_side(current: &[(String, PathBuf)]) -> Result<Side, Failure> {
    let mut files = BTreeMap::new();
    for (name, path) in current {
        let metadata = fs::metadata(path).map_err(|_| {
            Failure::internal(format!("the state file is missing: {}", path.display()))
        })?;
        if !metadata.is_file() {
            return Err(Failure::internal(format!(
                "the state file is not a regular file: {}",
                path.display()
            )));
        }
        let sha256 = if name == "vars.fd" {
            saves::hash_file(path)?
        } else {
            String::new()
        };
        files.insert(
            name.clone(),
            SideFile {
                path: path.clone(),
                sha256,
            },
        );
    }
    Ok(Side { files })
}

fn validate_side(launch: &Launch, side: &Side) -> Result<(), Failure> {
    for (name, file) in &side.files {
        if name == "overlay.qcow2" {
            if let MainDisk::Disk { path, format } = &launch.main {
                launch::validate_overlay(&file.path, path, format).map_err(|_| {
                    Failure::mismatch(format!("the overlay `{name}` cannot be started again"))
                })?;
            }
        } else if name.starts_with("disk-") && name.ends_with(".qcow2") {
            launch::validate_blank_disk(&file.path).map_err(|_| {
                Failure::mismatch(format!("the disk `{name}` cannot be started again"))
            })?;
        }
    }
    Ok(())
}

fn ensure_same_files(a: &Side, b: &Side) -> Result<(), Failure> {
    if a.files.keys().collect::<Vec<_>>() != b.files.keys().collect::<Vec<_>>() {
        return Err(Failure::mismatch(
            "the two sides do not have the same mutable files",
        ));
    }
    Ok(())
}

fn compare_vars(a: &Side, b: &Side) -> Result<Value, Failure> {
    match (a.files.get("vars.fd"), b.files.get("vars.fd")) {
        (None, None) => Ok(Value::Null),
        (Some(a), Some(b)) => {
            if a.sha256 == b.sha256 {
                Ok(json!("same"))
            } else {
                Ok(json!("changed"))
            }
        }
        _ => Err(Failure::mismatch("vars.fd is present on only one side")),
    }
}

fn disk_label(name: &str) -> String {
    if name == "overlay.qcow2" {
        "main".to_string()
    } else {
        name.trim_end_matches(".qcow2").to_string()
    }
}

fn disk_sort_key(name: &str) -> (u8, u64, String) {
    if name == "main" {
        (0, 0, name.to_string())
    } else if let Some(number) = name
        .strip_prefix("disk-")
        .and_then(|n| n.parse::<u64>().ok())
    {
        (1, number, name.to_string())
    } else {
        (2, 0, name.to_string())
    }
}

fn unmount_path(path: &Path) -> Result<(), Failure> {
    let c = CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| Failure::internal("an internal mount path contains NUL"))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let rc = unsafe { libc::umount2(c.as_ptr(), 0) };
        if rc == 0 {
            break;
        }
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EBUSY) || Instant::now() >= deadline {
            if unsafe { libc::umount2(c.as_ptr(), libc::MNT_DETACH) } != 0 {
                return Err(Failure::internal(format!(
                    "cannot unmount {}: {}",
                    path.display(),
                    std::io::Error::last_os_error()
                )));
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = fs::remove_dir(path);
    Ok(())
}

fn disconnect_nbd(device: &Path) -> Result<(), Failure> {
    let name = device
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let sys = Path::new("/sys/block").join(name);
    let pid = fs::read_to_string(sys.join("pid"))
        .ok()
        .and_then(|text| text.trim().parse::<i64>().ok());
    let _ = Command::new("qemu-nbd")
        .arg("--disconnect")
        .arg(device)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let deadline = Instant::now() + Duration::from_secs(5);
    while sys.join("pid").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    if sys.join("pid").exists() {
        if let Some(pid) = pid {
            util::kill(pid, libc::SIGKILL);
        }
        while sys.join("pid").exists() && Instant::now() < deadline + Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    if sys.join("pid").exists() {
        return Err(Failure::internal(format!(
            "cannot detach {}: {}",
            device.display(),
            sys.display()
        )));
    }
    Ok(())
}

pub fn cleanup_diff(state_dir: &Path) -> Result<(), Failure> {
    let tmp = state_dir.join("diff.tmp");
    if !tmp.exists() {
        return Ok(());
    }
    let mut mounts = mount_points_under(&tmp)?;
    mounts.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for mount in mounts {
        unmount_path(&mount)?;
    }
    for index in 0..16 {
        let name = format!("nbd{index}");
        let sys = Path::new("/sys/block").join(&name);
        if !sys.join("pid").exists() {
            continue;
        }
        let pid_path = sys.join("pid");
        let Ok(pid) = fs::read_to_string(&pid_path) else {
            continue;
        };
        let cmdline = fs::read(format!("/proc/{}/cmdline", pid.trim()))
            .map(|bytes| String::from_utf8_lossy(&bytes).replace('\0', " "))
            .unwrap_or_default();
        if cmdline.contains(&tmp.to_string_lossy().to_string()) {
            disconnect_nbd(&PathBuf::from(format!("/dev/{name}")))?;
        }
    }
    fs::remove_dir_all(&tmp)
        .map_err(|error| Failure::internal(format!("cannot remove {}: {error}", tmp.display())))?;
    Ok(())
}

fn mount_points_under(root: &Path) -> Result<Vec<PathBuf>, Failure> {
    let text = fs::read_to_string("/proc/self/mountinfo")
        .map_err(|error| Failure::internal(format!("cannot read mountinfo: {error}")))?;
    let root = root.to_string_lossy();
    let mut result = Vec::new();
    for line in text.lines() {
        let Some(field) = line.split_whitespace().nth(4) else {
            continue;
        };
        let path = unescape_mountinfo(field);
        if path.starts_with(root.as_ref()) {
            result.push(PathBuf::from(path));
        }
    }
    Ok(result)
}

fn unescape_mountinfo(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut iter = text.bytes();
    while let Some(byte) = iter.next() {
        if byte == b'\\' {
            let mut octal = String::new();
            for _ in 0..3 {
                if let Some(next) = iter.next() {
                    octal.push(next as char);
                }
            }
            if let Ok(value) = u8::from_str_radix(&octal, 8) {
                bytes.push(value);
                continue;
            }
        }
        bytes.push(byte);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn make_dir(path: &Path) -> Result<(), Failure> {
    fs::create_dir_all(path)
        .map_err(|error| Failure::internal(format!("cannot create {}: {error}", path.display())))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| Failure::internal(format!("cannot protect {}: {error}", path.display())))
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

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut text = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}

fn duration_ms(start: Instant) -> u64 {
    start.elapsed().as_millis().min(u64::MAX as u128) as u64
}

fn last_line(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    text.lines().last().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_sides_of_a_pair_are_mounted_in_two_places() {
        let root = Path::new("/var/tmp/sysemble-target/diff.tmp");
        for (label, number) in [("main", 1), ("main", 15), ("disk-1", 0)] {
            let (old, new) = mount_points(root, label, number);
            assert_ne!(old, new, "{label} {number}");
            assert_eq!(old.parent(), Some(root));
            assert_eq!(new.parent(), Some(root));
        }
        let (old_1, new_1) = mount_points(root, "main", 1);
        let (old_2, new_2) = mount_points(root, "main", 2);
        let (old_d, new_d) = mount_points(root, "disk-1", 1);
        let all = [&old_1, &new_1, &old_2, &new_2, &old_d, &new_d];
        let distinct: BTreeSet<&PathBuf> = all.iter().copied().collect();
        assert_eq!(distinct.len(), all.len());
    }

    #[test]
    fn partitions_are_paired_by_number_and_start() {
        let part = |number, start| Partition {
            number,
            start,
            device: PathBuf::from(format!("/dev/nbd0p{number}")),
        };
        let pairs = pair_partitions(
            &[part(1, 2048), part(2, 4096), part(3, 8192)],
            &[part(1, 2048), part(2, 6000), part(4, 9000)],
        );
        let both: Vec<u64> = pairs
            .iter()
            .filter_map(|pair| match (&pair.old, &pair.new) {
                (Some(old), Some(_)) => Some(old.number),
                _ => None,
            })
            .collect();
        assert_eq!(both, vec![1]);
        assert_eq!(pairs.len(), 5);
    }
}
