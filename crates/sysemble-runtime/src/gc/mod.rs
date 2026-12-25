//! `gc`: delete only objects that are certainly nobody's (M1-14).
//!
//! The plan is built entirely from the K2 disk layout and then executed. Every
//! candidate is checked to be inside `SYSEMBLE_HOME` and symbolic links are
//! never followed (they are skipped and reported). User-owned workspaces, busy
//! workspaces and everything protected by the contract (workspace disks,
//! formal checkpoints, operation log, keys, images, evidence) are untouched.

pub(crate) mod carried;
pub(crate) mod installed;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::Value;
use sysemble_api::{ApiError, ErrorCode, GcItem, GcKind, GcParams, GcResult, GcSkipped};

use crate::i18n::{fill, tr};
use crate::oplog::parse_timestamp;
use crate::supervisor::write_json_atomic;
use crate::supervisor::Supervisor;
use crate::supervisor::{HelperStateRecord, WorkspacePaths};
use crate::Runtime;

/// Default retention for finished job logs and records.
pub const DEFAULT_JOB_RETENTION_DAYS: u64 = 30;

/// A directory younger than this may be an in-progress creation, so `gc`
/// leaves it alone.
pub const DEFAULT_CREATION_GRACE: Duration = Duration::from_secs(60);

/// The temporary disk names written by `env restore` / `env reset`.
pub const DISK_TEMP_PREFIXES: [&str; 2] = [".vm-disk.restore-", ".vm-disk.reset-"];

/// Prefix of the temporary directory `env checkpoint` writes.
pub const CHECKPOINT_TEMP_PREFIX: &str = ".tmp-";

/// K16: SSH master sockets live outside `SYSEMBLE_HOME`, in
/// `/tmp/sysemble-<euid>/`, one 8-character digest per workspace.
pub const SSH_SOCKET_ROOT_PREFIX: &str = "sysemble-";
pub const SSH_SOCKET_NAME_LEN: usize = 8;
pub const SSH_SOCKET_ROOT_MODE: u32 = 0o700;

/// Return `/tmp/sysemble-<uid>` for the current user. Tests override this with
/// [`GcOptions::ssh_socket_root`] so they never touch the real directory.
pub fn default_ssh_socket_root() -> PathBuf {
    // Match `exec::ssh::control_dir` exactly: the runtime uses the real uid.
    // SAFETY: `getuid` has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    PathBuf::from("/tmp").join(format!("{SSH_SOCKET_ROOT_PREFIX}{uid}"))
}

/// The only file-name shape `gc` considers in the SSH socket directory: eight
/// lowercase hex characters (the workspace digest). Keep this rule in one
/// place so it can follow the runtime implementation.
pub fn is_ssh_socket_name(name: &str) -> bool {
    name.len() == SSH_SOCKET_NAME_LEN
        && name
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// The homes a `gc` is at work in. One at a time in each: two in the same
/// home would be deleting the same things. Keyed by home, not one lock for
/// the process — a process normally serves one home, but it need not, and
/// the tests start several runtimes side by side.
static GC_RUNNING: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// The claim of one home for one `gc`; given up when dropped.
struct Running(PathBuf);

impl Running {
    fn claim(home: &Path) -> Option<Running> {
        // The same home under two spellings is still one home.
        let home = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
        let mut running = GC_RUNNING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // A claim exists only once it is in the set: one made and dropped
        // for a home that was taken would release somebody else's.
        if running.insert(home.clone()) {
            Some(Running(home))
        } else {
            None
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        GC_RUNNING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.0);
    }
}

/// Tunables, injectable for tests.
#[derive(Debug, Clone)]
pub struct GcOptions {
    pub retention: Duration,
    pub creation_grace: Duration,
    pub now: SystemTime,
    pub dry_run: bool,
    /// Test injection point for K16's `/tmp/sysemble-<uid>/`; `None` means the
    /// real per-user directory.
    pub ssh_socket_root: Option<PathBuf>,
    /// Asked by the user in the app: what is only the user's is mentioned.
    pub for_the_user: bool,
}

impl Default for GcOptions {
    fn default() -> Self {
        Self {
            retention: Duration::from_secs(DEFAULT_JOB_RETENTION_DAYS * 86_400),
            creation_grace: DEFAULT_CREATION_GRACE,
            now: SystemTime::now(),
            dry_run: false,
            ssh_socket_root: None,
            for_the_user: false,
        }
    }
}

impl GcOptions {
    /// Read the retention override from `SYSEMBLE_JOB_RETENTION_DAYS` (days).
    pub fn from_env(dry_run: bool) -> Self {
        let days = std::env::var("SYSEMBLE_JOB_RETENTION_DAYS")
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(DEFAULT_JOB_RETENTION_DAYS);
        Self {
            retention: Duration::from_secs(days.saturating_mul(86_400)),
            dry_run,
            // Test-only injection for the K16 directory outside the home. The
            // real default is `/tmp/sysemble-<uid>`; production never sets it.
            ssh_socket_root: std::env::var_os("SYSEMBLE_TEST_SSH_SOCKET_ROOT").map(PathBuf::from),
            ..Self::default()
        }
    }
}

/// Run `gc` for a runtime request and record it (the dispatcher records the
/// operation log entry; this function only computes and deletes).
pub fn run(runtime: &Runtime, params: GcParams, for_the_user: bool) -> Result<GcResult, ApiError> {
    run_with(
        runtime.home(),
        runtime.supervisor().cloned(),
        GcOptions {
            for_the_user,
            ..GcOptions::from_env(params.dry_run)
        },
    )
}

/// The lock-holding implementation, used by tests as well.
pub fn run_with(
    home: &Path,
    supervisor: Option<Arc<Supervisor>>,
    options: GcOptions,
) -> Result<GcResult, ApiError> {
    let _running = Running::claim(home).ok_or_else(|| {
        ApiError::new(ErrorCode::SysembleBusy, "another `gc` is already running")
            .with_next("wait for the running gc to finish, then retry")
    })?;
    collect(home, supervisor.as_ref(), &options)
}

/// Summary used by the operation log (K11: count and bytes). It works on the
/// serialized result so the dispatcher can call it after the handler.
pub fn summary(result: &Value) -> String {
    let removed = result
        .get("removed")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let skipped = result
        .get("skipped")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let bytes = result
        .get("bytes_freed")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    format!("gc: removed {removed} item(s), {bytes} bytes, skipped {skipped} item(s)")
}

fn collect(
    home: &Path,
    supervisor: Option<&Arc<Supervisor>>,
    options: &GcOptions,
) -> Result<GcResult, ApiError> {
    let mut plan = Plan::default();
    let jobs = job_snapshots(home);
    plan_workspaces(home, supervisor, options, &jobs, &mut plan);
    plan_kept_checkpoints(home, supervisor, &mut plan);
    plan_artifacts(home, &mut plan);
    carried::plan(home, options, &mut plan);
    installed::plan(home, options, &mut plan);
    plan_runners(home, options, &mut plan);
    plan_jobs(home, options, &jobs, &mut plan);
    plan_leases(home, supervisor, options, &mut plan);
    plan_external_ssh_sockets(options, &mut plan);

    let mut removed = Vec::new();
    let mut bytes_freed = 0u64;
    for removal in plan.removals.values() {
        if !options.dry_run {
            if let Err(error) = remove_path(home, &removal.path) {
                plan.skipped.push(GcSkipped {
                    id: removal.id.clone(),
                    reason: format!("cannot remove {}: {error}", removal.path.display()),
                });
                continue;
            }
        }
        bytes_freed = bytes_freed.saturating_add(removal.bytes);
        removed.push(GcItem {
            kind: removal.kind,
            id: removal.id.clone(),
            bytes: removal.bytes,
            path: Some(removal.path.display().to_string()),
        });
    }

    let external_ssh = std::mem::take(&mut plan.external_ssh);
    for removal in external_ssh {
        if !options.dry_run {
            let root = options
                .ssh_socket_root
                .clone()
                .unwrap_or_else(default_ssh_socket_root);
            if let Err(error) = remove_external_ssh_socket(&root, &removal.path) {
                plan.skipped.push(GcSkipped {
                    id: removal.id.clone(),
                    reason: format!("cannot remove {}: {error}", removal.path.display()),
                });
                continue;
            }
        }
        removed.push(GcItem {
            kind: GcKind::Socket,
            id: removal.id,
            bytes: 0,
            path: Some(removal.path.display().to_string()),
        });
    }

    if !plan.stale_leases.is_empty() {
        let lease_ok = if plan.lease_removed.is_some() {
            plan.lease_removed == Some(plan.stale_leases.len())
        } else if !options.dry_run {
            match rewrite_leases(&plan, home) {
                Ok(()) => true,
                Err(error) => {
                    for (lease_id, path) in plan.stale_leases.iter() {
                        plan.skipped.push(GcSkipped {
                            id: format!("lease:{lease_id}"),
                            reason: format!("cannot rewrite {}: {error}", path.display()),
                        });
                    }
                    false
                }
            }
        } else {
            true
        };
        if lease_ok {
            for (lease_id, path) in plan.stale_leases.iter() {
                removed.push(GcItem {
                    kind: GcKind::Lease,
                    id: format!("lease:{lease_id}"),
                    bytes: 0,
                    path: Some(path.display().to_string()),
                });
            }
        } else if plan.lease_removed.is_some() {
            for (lease_id, path) in plan.stale_leases.iter() {
                plan.skipped.push(GcSkipped {
                    id: format!("lease:{lease_id}"),
                    reason: format!(
                        "the supervisor did not remove the lease from {}",
                        path.display()
                    ),
                });
            }
        }
    }

    plan.skipped.sort_by(|left, right| {
        left.id
            .cmp(&right.id)
            .then_with(|| left.reason.cmp(&right.reason))
    });
    Ok(GcResult {
        dry_run: options.dry_run,
        removed,
        bytes_freed,
        skipped: plan.skipped,
    })
}

#[derive(Debug, Default)]
struct Plan {
    /// Keyed by path for deterministic order and de-duplication.
    removals: BTreeMap<PathBuf, Removal>,
    /// `(lease id, leases.json path)` pairs removed by one rewrite.
    stale_leases: Vec<(String, PathBuf)>,
    /// The leases.json content after removing the stale entries.
    lease_value: Option<Value>,
    /// When the supervisor handled the removal, how many leases it removed.
    lease_removed: Option<usize>,
    /// SSH master sockets outside `SYSEMBLE_HOME`; they are checked again
    /// immediately before deletion.
    external_ssh: Vec<Removal>,
    skipped: Vec<GcSkipped>,
}

#[derive(Debug, Clone)]
struct Removal {
    kind: GcKind,
    id: String,
    path: PathBuf,
    bytes: u64,
}

impl Plan {
    fn add(&mut self, kind: GcKind, id: impl Into<String>, path: PathBuf) {
        if self.removals.contains_key(&path) {
            return;
        }
        let bytes = bytes_of(&path);
        self.removals.insert(
            path.clone(),
            Removal {
                kind,
                id: id.into(),
                path,
                bytes,
            },
        );
    }

    fn skip(&mut self, id: impl Into<String>, reason: impl Into<String>) {
        self.skipped.push(GcSkipped {
            id: id.into(),
            reason: reason.into(),
        });
    }
}

// ---------------------------------------------------------------------------
// external SSH master sockets (K16)
// ---------------------------------------------------------------------------

fn plan_external_ssh_sockets(options: &GcOptions, plan: &mut Plan) {
    let root = options
        .ssh_socket_root
        .clone()
        .unwrap_or_else(default_ssh_socket_root);
    let metadata = match fs::symlink_metadata(&root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            plan.skip(
                "ssh-socket-root",
                format!("cannot inspect {}: {error}", root.display()),
            );
            return;
        }
    };
    if let Err(reason) = ssh_socket_root_is_safe(&root, &metadata) {
        plan.skip("ssh-socket-root", reason);
        return;
    }
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) => {
            plan.skip(
                "ssh-socket-root",
                format!("cannot read {}: {error}", root.display()),
            );
            return;
        }
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                plan.skip(name, format!("cannot inspect {}: {error}", path.display()));
                continue;
            }
        };
        if metadata.file_type().is_symlink() {
            plan.skip(name, "symbolic link; not followed");
            continue;
        }
        if !metadata.file_type().is_socket() {
            // Other files in the directory are not ours to judge.
            continue;
        }
        if !owned_by_current_user(&metadata) {
            plan.skip(name, "socket is owned by another user");
            continue;
        }
        if !is_ssh_socket_name(&name) {
            plan.skip(
                name,
                format!("socket name is not a {SSH_SOCKET_NAME_LEN}-character digest"),
            );
            continue;
        }
        if std::os::unix::net::UnixStream::connect(&path).is_ok() {
            plan.skip(name, "socket still accepts connections");
            continue;
        }
        plan.external_ssh.push(Removal {
            kind: GcKind::Socket,
            id: format!("ssh-socket:{name}"),
            path,
            bytes: 0,
        });
    }
}

fn ssh_socket_root_is_safe(root: &Path, metadata: &fs::Metadata) -> Result<(), String> {
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!(
            "{} is not a real directory; refusing to touch it",
            root.display()
        ));
    }
    if !owned_by_current_user(metadata) {
        return Err(format!(
            "{} is not owned by the current user; refusing to touch it",
            root.display()
        ));
    }
    let mode = metadata.permissions().mode() & 0o777;
    if mode != SSH_SOCKET_ROOT_MODE {
        return Err(format!(
            "{} has mode {mode:04o}, expected {SSH_SOCKET_ROOT_MODE:04o}; refusing to touch it",
            root.display()
        ));
    }
    Ok(())
}

fn owned_by_current_user(metadata: &fs::Metadata) -> bool {
    // SAFETY: `getuid` has no preconditions and cannot fail.
    metadata.uid() == unsafe { libc::getuid() }
}

/// Recheck everything immediately before deleting one external socket.
fn remove_external_ssh_socket(root: &Path, path: &Path) -> Result<(), String> {
    let root_metadata =
        fs::symlink_metadata(root).map_err(|error| format!("cannot inspect root: {error}"))?;
    ssh_socket_root_is_safe(root, &root_metadata)?;
    let parent = path
        .parent()
        .ok_or_else(|| "socket has no parent".to_string())?;
    if parent != root {
        return Err("socket is not directly inside the SSH socket root".to_string());
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "socket name is not UTF-8".to_string())?;
    if !is_ssh_socket_name(name) {
        return Err("socket name no longer matches the digest rule".to_string());
    }
    let metadata =
        fs::symlink_metadata(path).map_err(|error| format!("cannot inspect socket: {error}"))?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_socket() {
        return Err("no longer a real socket".to_string());
    }
    if !owned_by_current_user(&metadata) {
        return Err("socket owner changed".to_string());
    }
    if std::os::unix::net::UnixStream::connect(path).is_ok() {
        return Err("socket started accepting connections".to_string());
    }
    fs::remove_file(path).map_err(|error| error.to_string())
}

// ---------------------------------------------------------------------------
// workspaces
// ---------------------------------------------------------------------------

fn plan_workspaces(
    home: &Path,
    supervisor: Option<&Arc<Supervisor>>,
    options: &GcOptions,
    jobs: &[JobSnapshot],
    plan: &mut Plan,
) {
    let directory = home.join("workspaces");
    let Ok(entries) = fs::read_dir(&directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            plan.skip(
                entry.file_name().to_string_lossy(),
                "symbolic link inside workspaces/; not followed",
            );
            continue;
        }
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let paths = WorkspacePaths::new(home, &name);
        let owner = match ownership_owner(&paths) {
            Ok(owner) => owner,
            Err(error) => {
                plan.skip(
                    name,
                    format!("ownership.json is unreadable ({error}); leaving it alone"),
                );
                continue;
            }
        };
        if matches!(
            owner,
            sysemble_api::Owner::User | sysemble_api::Owner::AgentToUser
        ) {
            plan.skip(
                name,
                "workspace is controlled by the user; gc does not touch it",
            );
            continue;
        }

        let workspace_json = paths.workspace_json();
        let record = paths.read_record();
        if record.is_none() && workspace_json.exists() {
            plan.skip(
                name,
                "workspace.json exists but cannot be read; leaving the directory alone",
            );
            continue;
        }
        if let Some(record) = record {
            if supervisor.is_some_and(|supervisor| supervisor.workspace_busy(&name)) {
                plan.skip(name, "workspace is busy with another operation");
                continue;
            }
            if record.is_active() {
                plan.skip(
                    name,
                    format!("workspace is active (state {}); not touched", record.state),
                );
                continue;
            }
            if let Some(job) = jobs
                .iter()
                .find(|job| !job.terminal && job.env.as_deref() == Some(name.as_str()))
            {
                plan.skip(
                    name,
                    format!("workspace has a running job ({}); not touched", job.job),
                );
                continue;
            }
            collect_workspace_temps(home, &paths, &name, plan);
        } else {
            if jobs.iter().any(|job| {
                !job.terminal && job.kind == "env.up" && job.env.as_deref() == Some(name.as_str())
            }) {
                plan.skip(name, "workspace is being created (env.up is running)");
                continue;
            }
            if is_recent(&path, options) {
                plan.skip(
                    name,
                    "directory is recent; it may be a workspace being created",
                );
                continue;
            }
            plan.add(GcKind::WorkspaceDir, name, path);
        }
    }
}

fn ownership_owner(paths: &WorkspacePaths) -> Result<sysemble_api::Owner, String> {
    let path = paths.ownership_json();
    if !path.exists() {
        return Ok(sysemble_api::Owner::Agent);
    }
    let text = fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    match value.get("owner").and_then(Value::as_str) {
        Some("user") => Ok(sysemble_api::Owner::User),
        Some("agent_to_user") => Ok(sysemble_api::Owner::AgentToUser),
        Some("agent") => Ok(sysemble_api::Owner::Agent),
        Some(other) => Err(format!("{}: unknown owner `{other}`", path.display())),
        None => Err(format!("{}: missing `owner`", path.display())),
    }
}

/// Checkpoints that must stay because something refers to them (contract
/// L12): evidence names them as its source, or another workspace was started
/// from them. `gc` reclaims no published checkpoint as it is; these are
/// listed so that a dry run says which ones are kept on purpose, and why,
/// and so that a later rule that does reclaim checkpoints cannot overlook
/// them.
fn plan_kept_checkpoints(home: &Path, supervisor: Option<&Arc<Supervisor>>, plan: &mut Plan) {
    let mut workspaces = Vec::new();
    if let Ok(entries) = fs::read_dir(home.join("workspaces")) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(record) = WorkspacePaths::new(home, &name).read_record() else {
                continue;
            };
            workspaces.push(crate::nodes::WorkspaceNodes {
                name: record.name.clone(),
                state: record.state(),
                origin: record.origin.as_ref().map(|origin| {
                    sysemble_api::NodeRef::new(&origin.workspace, &origin.checkpoint)
                }),
                head: record.head.clone(),
                // Only the origins matter for the references; whether a
                // checkpoint exists is looked up on disk below.
                checkpoints: Vec::new(),
            });
        }
    }
    // Evidence is what is registered; the supervisor knows. Without one
    // there is no operation log to ask, and every directory counts.
    let evidence = match supervisor {
        Some(supervisor) => supervisor.evidence_links(),
        None => crate::nodes::evidence::read_links(
            &home.join("evidence"),
            crate::nodes::evidence::Registered::NotAsked,
        ),
    };
    let reviewed = crate::review::ReviewStore::new(home).decided_nodes();
    for (node, reasons) in crate::nodes::keep::references(&workspaces, &evidence.links, &reviewed) {
        let directory = WorkspacePaths::new(home, &node.workspace)
            .dir
            .join("checkpoints")
            .join(&node.checkpoint);
        if !directory.join("meta.json").is_file() {
            continue;
        }
        let why: Vec<String> = reasons.iter().map(|reason| reason.describe()).collect();
        plan.skip(
            format!("{}/checkpoints/{}", node.workspace, node.checkpoint),
            fill("保留：{why}", &[("why", &why.join(tr("；")))]),
        );
    }
}

/// The inputs verdicts took (contract D-M2-26): never reclaimed here, and
/// said so with what they take, so that a dry run shows where the space is.
fn plan_artifacts(home: &Path, plan: &mut Plan) {
    let usage = crate::artifacts::usage_of(&home.join("artifacts"));
    if usage.files == 0 {
        return;
    }
    plan.skip(
        "artifacts",
        fill(
            "保留：判定取出的输入 {files} 个文件，共 {bytes} 字节（占用磁盘 {on_disk} 字节）；不自动回收。要清，手工删 artifacts/sha256/ 下的文件，不影响已有证据的核对",
            &[
                ("files", &usage.files),
                ("bytes", &usage.bytes),
                ("on_disk", &usage.on_disk),
            ],
        ),
    );
}

fn collect_workspace_temps(home: &Path, paths: &WorkspacePaths, name: &str, plan: &mut Plan) {
    let _ = home;
    // Files/directories directly under the workspace directory.
    if let Ok(entries) = fs::read_dir(&paths.dir) {
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if file_type.is_symlink() {
                if is_atomic_temp(&file_name) || is_disk_temp(&file_name) {
                    plan.skip(format!("{name}/{file_name}"), "symbolic link; not followed");
                }
                continue;
            }
            if is_atomic_temp(&file_name) || is_disk_temp(&file_name) {
                plan.add(GcKind::Temp, format!("{name}/{file_name}"), entry.path());
            }
        }
    }

    // Checkpoint temp directories (the only place checkpoints/ is scanned).
    let checkpoints = paths.dir.join("checkpoints");
    if let Ok(entries) = fs::read_dir(&checkpoints) {
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_name.starts_with(CHECKPOINT_TEMP_PREFIX) {
                plan.add(
                    GcKind::Temp,
                    format!("{name}/checkpoints/{file_name}"),
                    entry.path(),
                );
            }
        }
    }

    // SSH directory: stale control sockets and atomic temp files.
    let ssh = paths.ssh();
    if let Ok(entries) = fs::read_dir(&ssh) {
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_socket() {
                if std::os::unix::net::UnixStream::connect(entry.path()).is_err() {
                    plan.add(
                        GcKind::Socket,
                        format!("{name}/ssh/{file_name}"),
                        entry.path(),
                    );
                }
                continue;
            }
            if is_atomic_temp(&file_name) {
                plan.add(
                    GcKind::Temp,
                    format!("{name}/ssh/{file_name}"),
                    entry.path(),
                );
            }
        }
    }

    // Atomic-write leftovers in the remaining private directories.
    for directory in [paths.dir.join("logs"), paths.dir.join("control")] {
        if let Ok(entries) = fs::read_dir(&directory) {
            for entry in entries.flatten() {
                let file_name = entry.file_name().to_string_lossy().into_owned();
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_symlink() || !is_atomic_temp(&file_name) {
                    continue;
                }
                plan.add(
                    GcKind::Temp,
                    format!(
                        "{name}/{}/{file_name}",
                        directory.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    entry.path(),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// runners, jobs, leases
// ---------------------------------------------------------------------------

fn plan_runners(home: &Path, options: &GcOptions, plan: &mut Plan) {
    let directory = home.join("runners");
    let Ok(entries) = fs::read_dir(&directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if file_type.is_symlink() {
            plan.skip(name, "symbolic link inside runners/; not followed");
            continue;
        }
        if !file_type.is_dir() {
            continue;
        }
        let state: HelperStateRecord = fs::read(path.join("state.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let live = state.pid > 0
            && sysemble_env::alive(state.pid)
            && matches!(state.state.as_str(), "running" | "starting");
        if live {
            continue;
        }
        if is_recent(&path, options) {
            plan.skip(name, "runner directory is recent; it may be starting");
            continue;
        }
        plan.add(GcKind::Runner, name, path);
    }
}

#[derive(Debug, Clone, Deserialize)]
struct JobSnapshot {
    #[serde(default)]
    job: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    env: Option<String>,
    #[serde(default)]
    finished_at: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(skip)]
    path: PathBuf,
    #[serde(skip)]
    terminal: bool,
}

fn job_snapshots(home: &Path) -> Vec<JobSnapshot> {
    let directory = home.join("jobs");
    let mut jobs = Vec::new();
    let Ok(entries) = fs::read_dir(&directory) else {
        return jobs;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
            continue;
        }
        let record = path.join("job.json");
        let Ok(bytes) = fs::read(&record) else {
            continue;
        };
        let Ok(mut job) = serde_json::from_slice::<JobSnapshot>(&bytes) else {
            continue;
        };
        job.terminal = matches!(
            job.state.as_str(),
            "succeeded" | "failed" | "cancelled" | "interrupted"
        );
        job.path = path;
        jobs.push(job);
    }
    jobs
}

fn plan_jobs(home: &Path, options: &GcOptions, jobs: &[JobSnapshot], plan: &mut Plan) {
    let _ = home;
    let now = now_millis(options.now);
    for job in jobs {
        if !job.terminal {
            continue;
        }
        let finished = job
            .finished_at
            .as_deref()
            .or(job.created_at.as_deref())
            .and_then(parse_timestamp);
        let Some(finished) = finished else {
            plan.skip(
                if job.job.is_empty() {
                    "job".to_string()
                } else {
                    job.job.clone()
                },
                "finished job has no parseable timestamp; leaving it",
            );
            continue;
        };
        let age_ms = now.saturating_sub(finished);
        if duration_millis(options.retention) > age_ms {
            continue;
        }
        let id = if job.job.is_empty() {
            job.path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "job".to_string())
        } else {
            job.job.clone()
        };
        plan.add(GcKind::Job, id, job.path.clone());
    }
}

fn plan_leases(
    home: &Path,
    supervisor: Option<&Arc<Supervisor>>,
    options: &GcOptions,
    plan: &mut Plan,
) {
    let path = home.join("net").join("leases.json");
    let Ok(text) = fs::read_to_string(&path) else {
        return;
    };
    let Ok(mut value) = serde_json::from_str::<Value>(&text) else {
        plan.skip("leases", format!("cannot parse {}", path.display()));
        return;
    };
    let mut names = BTreeSet::new();
    if let Ok(entries) = fs::read_dir(home.join("workspaces")) {
        for entry in entries.flatten() {
            if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                names.insert(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    let Some(map) = value.get_mut("leases").and_then(Value::as_object_mut) else {
        return;
    };
    let stale: Vec<String> = map
        .keys()
        .filter(|id| !names.contains(id.as_str()))
        .cloned()
        .collect();
    for id in stale {
        map.remove(&id);
        plan.stale_leases.push((id, path.clone()));
    }
    if plan.stale_leases.is_empty() {
        return;
    }
    if let Some(supervisor) = supervisor {
        if !options.dry_run {
            let ids: Vec<String> = plan.stale_leases.iter().map(|(id, _)| id.clone()).collect();
            plan.lease_removed = Some(supervisor.remove_stale_leases(&ids));
        }
    } else {
        plan.lease_value = Some(value);
    }
}

fn rewrite_leases(plan: &Plan, home: &Path) -> io::Result<()> {
    let value = plan
        .lease_value
        .as_ref()
        .ok_or(io::Error::new(io::ErrorKind::NotFound, "no lease plan"))?;
    let target = home.join("net").join("leases.json");
    ensure_inside(home, &target)?;
    write_json_atomic(&target, value)
}

// ---------------------------------------------------------------------------
// plan execution and path safety
// ---------------------------------------------------------------------------

fn remove_path(home: &Path, path: &Path) -> io::Result<()> {
    ensure_inside(home, path)?;
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to follow a symbolic link",
        ));
    }
    if metadata.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Reject anything that is not inside the canonical home. The final component
/// itself must not be a symlink (checked before removal and in the walkers).
fn ensure_inside(home: &Path, path: &Path) -> io::Result<()> {
    let root = fs::canonicalize(home)?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
    let canonical_parent = fs::canonicalize(parent)?;
    if canonical_parent != root && !canonical_parent.starts_with(&root) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "refusing to remove {}: it is outside {}",
                path.display(),
                root.display()
            ),
        ));
    }
    Ok(())
}

fn bytes_of(path: &Path) -> u64 {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.file_type().is_symlink() {
        return 0;
    }
    if metadata.is_file() {
        return metadata.len();
    }
    let mut total = 0u64;
    if metadata.is_dir() {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                total = total.saturating_add(bytes_of(&entry.path()));
            }
        }
    }
    total
}

fn is_recent(path: &Path, options: &GcOptions) -> bool {
    let modified = fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .or_else(|_| fs::metadata(path).and_then(|metadata| metadata.created()));
    match modified {
        Ok(modified) => options
            .now
            .duration_since(modified)
            .map(|age| age < options.creation_grace)
            .unwrap_or(true),
        Err(_) => true,
    }
}

fn is_atomic_temp(name: &str) -> bool {
    let Some(rest) = name.rsplit_once(".tmp-").map(|(_, rest)| rest) else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    let parts: Vec<&str> = rest.split('-').collect();
    parts.len() >= 2 && parts.iter().all(|part| part.parse::<u64>().is_ok())
}

fn is_disk_temp(name: &str) -> bool {
    DISK_TEMP_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn now_millis(now: SystemTime) -> i64 {
    now.duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn duration_millis(duration: Duration) -> i64 {
    duration.as_millis().min(i64::MAX as u128) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::{UnixDatagram, UnixListener};
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let path = PathBuf::from("/tmp").join(format!(
                "sysemble-gc-{}-{}-{tag}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    fn create_workspace(home: &Path, name: &str, state: &str, owner: &str) {
        let dir = home.join("workspaces").join(name);
        fs::create_dir_all(dir.join("ssh")).unwrap();
        fs::create_dir_all(dir.join("checkpoints")).unwrap();
        write_file(
            &dir.join("workspace.json"),
            format!(
                r#"{{"name":"{name}","id":"{name}-1","state":"{state}","address":null,"mac":"02:00:00:00:00:01","cpus":2,"memory_mb":1024,"repo":{{"host":"/tmp/repo","guest":"/work","mode":"rw"}},"network":"on","credentials":"none","session":"s","created_at":"2026-12-01T00:00:00.000Z","image":{{"reference":"sysemble-vm:0.4.0","dir":"/tmp/image","base_ref":"x","disk_sha256":"x"}},"ssh":{{"user":"dev","port":22,"key":"/tmp/key","known_hosts":"/tmp/kh","command":"ssh"}},"helper":null}}"#
            )
            .as_bytes(),
        );
        write_file(
            &dir.join("ownership.json"),
            format!(r#"{{"owner":"{owner}","since":"2026-12-01T00:00:00.000Z","session":"s"}}"#)
                .as_bytes(),
        );
    }

    fn create_job(
        home: &Path,
        id: &str,
        state: &str,
        kind: &str,
        env: Option<&str>,
        finished_at: Option<&str>,
    ) {
        let dir = home.join("jobs").join(id);
        fs::create_dir_all(&dir).unwrap();
        let mut value = serde_json::json!({
            "job": id,
            "kind": kind,
            "state": state,
            "env": env,
            "created_at": "2026-01-01T00:00:00.000Z",
            "finished_at": finished_at,
        });
        if let Some(finished) = finished_at {
            value["finished_at"] = Value::String(finished.to_string());
        }
        write_file(&dir.join("job.json"), value.to_string().as_bytes());
    }

    fn gc(home: &Path, options: GcOptions) -> GcResult {
        // Bypass the process-wide lock so the tests can run in parallel; the
        // lock itself is covered by `a_second_gc_gets_busy`.
        collect(home, None, &options).unwrap()
    }

    fn default_image_dir() -> String {
        crate::DEFAULT_IMAGE_REF.replace(':', "-")
    }

    fn options(dry_run: bool) -> GcOptions {
        GcOptions {
            dry_run,
            creation_grace: Duration::from_secs(60),
            // Never inspect the real `/tmp/sysemble-<uid>/` from a test; the
            // external-root tests override this with their own directory.
            ssh_socket_root: Some(PathBuf::from("/tmp/sysemble-gc-unit-never-touch")),
            ..GcOptions::default()
        }
    }

    fn with_now(mut options: GcOptions, timestamp: &str) -> GcOptions {
        let millis = parse_timestamp(timestamp).expect("test timestamp") as u64;
        options.now = UNIX_EPOCH + Duration::from_millis(millis);
        options
    }

    #[cfg(unix)]
    fn set_mtime(path: &Path, time: SystemTime) {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let duration = time.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
        let times = [
            libc::timespec {
                tv_sec: duration.as_secs() as libc::time_t,
                tv_nsec: duration.subsec_nanos() as libc::c_long,
            },
            libc::timespec {
                tv_sec: duration.as_secs() as libc::time_t,
                tv_nsec: duration.subsec_nanos() as libc::c_long,
            },
        ];
        let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: valid NUL-terminated path and a two-element timespec array.
        let result = unsafe { libc::utimensat(libc::AT_FDCWD, c_path.as_ptr(), times.as_ptr(), 0) };
        assert_eq!(result, 0, "utimensat failed for {}", path.display());
    }

    fn names(result: &GcResult) -> Vec<String> {
        let mut ids: Vec<String> = result.removed.iter().map(|item| item.id.clone()).collect();
        ids.sort();
        ids
    }

    fn skipped_ids(result: &GcResult) -> Vec<String> {
        let mut ids: Vec<String> = result.skipped.iter().map(|item| item.id.clone()).collect();
        ids.sort();
        ids
    }

    #[test]
    fn what_verdicts_took_is_reported_and_never_removed() {
        let home = TempDir::new("artifacts-kept");
        // Nothing taken yet: nothing to say.
        assert!(!skipped_ids(&gc(home.path(), options(true))).contains(&"artifacts".to_string()));
        let stored = home.path().join("artifacts/sha256");
        write_file(&stored.join("aa"), &[1u8; 300]);
        write_file(&stored.join("bb"), &[2u8; 700]);
        // Something half taken is not counted.
        write_file(&home.path().join("artifacts/incoming/x"), &[3u8; 50]);
        for dry_run in [true, false] {
            let result = gc(home.path(), options(dry_run));
            let said = result
                .skipped
                .iter()
                .find(|item| item.id == "artifacts")
                .unwrap_or_else(|| panic!("{:?}", result.skipped));
            assert!(said.reason.contains("2 个文件"), "{}", said.reason);
            assert!(said.reason.contains("共 1000 字节"), "{}", said.reason);
            assert!(result
                .removed
                .iter()
                .all(|item| !item.id.contains("artifacts")));
            assert!(stored.join("aa").exists() && stored.join("bb").exists());
        }
    }

    #[test]
    fn checkpoints_that_are_referred_to_are_listed_as_kept_with_the_reason() {
        let home = TempDir::new("kept-checkpoints");
        let root = home.path();
        create_workspace(root, "dev", "archived", "agent");
        create_workspace(root, "exp", "stopped", "agent");
        // exp was started from dev:c2.
        let exp_json = root.join("workspaces/exp/workspace.json");
        let mut exp: Value = serde_json::from_slice(&fs::read(&exp_json).unwrap()).unwrap();
        exp["origin"] = serde_json::json!({"workspace": "dev", "checkpoint": "c2"});
        fs::write(&exp_json, serde_json::to_vec(&exp).unwrap()).unwrap();
        let dev = root.join("workspaces/dev");
        for id in ["c1", "c2", "c3"] {
            write_file(&dev.join(format!("checkpoints/{id}/disk.img")), b"disk");
            write_file(&dev.join(format!("checkpoints/{id}/meta.json")), b"{}");
        }
        // Evidence names dev:c1 and dev:c2, and a checkpoint that is gone.
        for (id, checkpoint) in [("e1", "c1"), ("e2", "c2"), ("e3", "c9")] {
            write_file(
                &root.join(format!("evidence/{id}/manifest.json")),
                format!(
                    r#"{{"id":"{id}","verdict":"pass","origin":{{"workspace":"dev","checkpoint":"{checkpoint}"}}}}"#
                )
                .as_bytes(),
            );
        }

        for dry_run in [true, false] {
            let result = gc(root, options(dry_run));
            let kept: Vec<(&str, &str)> = result
                .skipped
                .iter()
                .filter(|item| item.reason.starts_with("保留："))
                .map(|item| (item.id.as_str(), item.reason.as_str()))
                .collect();
            assert_eq!(
                kept,
                [
                    ("dev/checkpoints/c1", "保留：被证据 e1 引用"),
                    (
                        "dev/checkpoints/c2",
                        "保留：被证据 e2 引用；是工位 exp 的来源"
                    ),
                ],
                "dry_run={dry_run}"
            );
            // Nothing of the checkpoints is removed, kept or not.
            assert!(
                !result
                    .removed
                    .iter()
                    .any(|item| item.id.contains("checkpoints/c")),
                "{:?}",
                result.removed
            );
            for id in ["c1", "c2", "c3"] {
                assert!(dev.join(format!("checkpoints/{id}/disk.img")).exists());
            }
        }
    }

    #[test]
    fn job_retention_defaults_to_thirty_days_and_the_env_overrides_it() {
        assert_eq!(
            GcOptions::default().retention,
            Duration::from_secs(30 * 86_400)
        );
        std::env::set_var("SYSEMBLE_JOB_RETENTION_DAYS", "7");
        let options = GcOptions::from_env(true);
        std::env::remove_var("SYSEMBLE_JOB_RETENTION_DAYS");
        assert_eq!(options.retention, Duration::from_secs(7 * 86_400));
        assert!(options.dry_run);
    }

    #[test]
    fn workspace_half_products_are_removed_and_formal_objects_kept() {
        let home = TempDir::new("workspace-temps");
        let root = home.path();
        create_workspace(root, "dev", "stopped", "agent");
        let dir = root.join("workspaces/dev");
        write_file(&dir.join(".workspace.json.tmp-123-4"), b"0123456789");
        write_file(&dir.join("checkpoints/.tmp-c2-123-4/disk.img"), &[7u8; 20]);
        write_file(&dir.join(".vm-disk.restore-123-456"), &[3u8; 30]);
        write_file(&dir.join("checkpoints/c1/disk.img"), b"formal");
        write_file(&dir.join("checkpoints/c1/meta.json"), b"{}");
        let stale = dir.join("ssh/control.sock");
        // Not a dropped stream listener: a process another test forks at the
        // wrong moment would inherit it and keep it accepting (seen as an
        // intermittent failure of this test; see `stale_socket`).
        stale_socket(&stale);
        let live = dir.join("ssh/live.sock");
        let _live_listener = UnixListener::bind(&live).unwrap();
        write_file(&dir.join("ssh/id_ed25519"), b"key");
        write_file(&dir.join("vm-disk.img"), b"workspace disk");

        let result = gc(root, options(false));
        assert_eq!(
            names(&result),
            [
                "dev/.vm-disk.restore-123-456",
                "dev/.workspace.json.tmp-123-4",
                "dev/checkpoints/.tmp-c2-123-4",
                "dev/ssh/control.sock"
            ]
        );
        assert_eq!(result.bytes_freed, 10 + 20 + 30);
        assert!(result
            .removed
            .iter()
            .any(|item| item.kind == GcKind::Socket && item.id.ends_with("control.sock")));
        assert!(result.removed.iter().any(
            |item| item.kind == GcKind::Temp && item.id.ends_with(".workspace.json.tmp-123-4")
        ));
        for removed in [
            ".workspace.json.tmp-123-4",
            "checkpoints/.tmp-c2-123-4",
            ".vm-disk.restore-123-456",
            "ssh/control.sock",
        ] {
            assert!(!dir.join(removed).exists(), "{removed} was not removed");
        }
        assert!(dir.join("checkpoints/c1/disk.img").exists());
        assert!(dir.join("checkpoints/c1/meta.json").exists());
        assert!(dir.join("vm-disk.img").exists());
        assert!(dir.join("ssh/id_ed25519").exists());
        assert!(live.exists(), "a live SSH control socket must stay");
        assert!(dir.join("workspace.json").exists());
    }

    #[test]
    fn dry_run_deletes_nothing_and_matches_the_real_run() {
        let home = TempDir::new("dry-run");
        let root = home.path();
        create_workspace(root, "dev", "stopped", "agent");
        let dir = root.join("workspaces/dev");
        write_file(&dir.join(".workspace.json.tmp-1-2"), b"temp");
        create_job(
            root,
            "j0123456789",
            "succeeded",
            "env.up",
            None,
            Some("2026-01-01T00:00:00.000Z"),
        );
        let opts = with_now(options(true), "2026-03-01T00:00:00.000Z");
        let dry = gc(root, opts.clone());
        assert!(dir.join(".workspace.json.tmp-1-2").exists());
        assert!(root.join("jobs/j0123456789").exists());
        let before: Vec<String> = names(&dry);

        let mut real_opts = opts.clone();
        real_opts.dry_run = false;
        let real = gc(root, real_opts);
        assert_eq!(before, names(&real));
        assert_eq!(dry.bytes_freed, real.bytes_freed);
        assert_eq!(dry.skipped, real.skipped);
        assert!(!dir.join(".workspace.json.tmp-1-2").exists());
        assert!(!root.join("jobs/j0123456789").exists());
    }

    #[test]
    fn user_owned_workspaces_are_never_touched() {
        let home = TempDir::new("user-owned");
        let root = home.path();
        for (name, owner) in [("dev", "user"), ("other", "agent_to_user")] {
            create_workspace(root, name, "stopped", owner);
            write_file(
                &root
                    .join("workspaces")
                    .join(name)
                    .join(".workspace.json.tmp-1-2"),
                b"left",
            );
        }
        let result = gc(root, options(false));
        assert!(result.removed.is_empty(), "{result:?}");
        let skipped = skipped_ids(&result);
        assert_eq!(skipped, ["dev", "other"]);
        assert!(result
            .skipped
            .iter()
            .all(|item| item.reason.contains("user")));
        assert!(root.join("workspaces/dev/.workspace.json.tmp-1-2").exists());
        assert!(root
            .join("workspaces/other/.workspace.json.tmp-1-2")
            .exists());
    }

    #[test]
    fn active_workspaces_and_running_jobs_are_skipped() {
        let home = TempDir::new("busy");
        let root = home.path();
        create_workspace(root, "ready", "ready", "agent");
        write_file(&root.join("workspaces/ready/.workspace.json.tmp-1-2"), b"x");
        create_workspace(root, "jobby", "stopped", "agent");
        write_file(&root.join("workspaces/jobby/.workspace.json.tmp-1-2"), b"x");
        create_job(
            root,
            "jabcdefghij",
            "running",
            "env.exec",
            Some("jobby"),
            None,
        );
        let result = gc(root, options(false));
        assert!(result.removed.is_empty(), "{result:?}");
        assert_eq!(skipped_ids(&result), ["jobby", "ready"]);
        assert!(root
            .join("workspaces/ready/.workspace.json.tmp-1-2")
            .exists());
        assert!(root
            .join("workspaces/jobby/.workspace.json.tmp-1-2")
            .exists());
    }

    #[test]
    fn runner_residue_is_removed_but_live_and_symlinked_runners_stay() {
        let home = TempDir::new("runners");
        let root = home.path();
        let outside = TempDir::new("outside");
        write_file(&outside.path().join("keep.txt"), b"outside");
        let dead = root.join("runners/r1");
        fs::create_dir_all(&dead).unwrap();
        write_file(
            &dead.join("state.json"),
            br#"{"state":"running","pid":99999999,"boot_id":"x","ready":true,"paused":false}"#,
        );
        write_file(&dead.join("log"), b"1");
        let live = root.join("runners/r2");
        fs::create_dir_all(&live).unwrap();
        write_file(
            &live.join("state.json"),
            format!(
                r#"{{"state":"running","pid":{},"boot_id":"x","ready":true,"paused":false}}"#,
                std::process::id()
            )
            .as_bytes(),
        );
        let link = root.join("runners/r3");
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        let mut opts = options(false);
        opts.creation_grace = Duration::ZERO;
        let result = gc(root, opts);
        assert_eq!(names(&result), ["r1"]);
        assert!(!dead.exists());
        assert!(live.exists());
        assert!(link.exists(), "the symlink itself is left alone");
        assert!(outside.path().join("keep.txt").exists());
        assert!(result.skipped.iter().any(|item| item.id == "r3"));
    }

    #[test]
    fn only_finished_jobs_past_retention_are_removed() {
        let home = TempDir::new("jobs");
        let root = home.path();
        create_job(
            root,
            "jold0000000",
            "succeeded",
            "env.exec",
            None,
            Some("2026-01-01T00:00:00.000Z"),
        );
        write_file(&root.join("jobs/jold0000000/stdout.log"), &[1u8; 5]);
        create_job(
            root,
            "jnew0000000",
            "failed",
            "env.exec",
            None,
            Some("2026-02-25T00:00:00.000Z"),
        );
        create_job(root, "jrun0000000", "running", "env.exec", None, None);
        let opts = with_now(options(false), "2026-03-01T00:00:00.000Z");
        let result = gc(root, opts);
        assert_eq!(names(&result), ["jold0000000"]);
        assert_eq!(result.removed[0].kind, GcKind::Job);
        assert!(!root.join("jobs/jold0000000").exists());
        assert!(root.join("jobs/jnew0000000").exists());
        assert!(root.join("jobs/jrun0000000").exists());
    }

    #[test]
    fn stale_leases_are_removed_and_valid_ones_stay() {
        let home = TempDir::new("leases");
        let root = home.path();
        create_workspace(root, "dev", "stopped", "agent");
        write_file(
            &root.join("net/leases.json"),
            br#"{"subnet":"192.168.64.0/24","gateway":"192.168.64.1","leases":{"dev":"192.168.64.200","ghost":"192.168.64.201"}}"#,
        );
        let dry = gc(root, options(true));
        assert_eq!(names(&dry), ["lease:ghost"]);
        let text = fs::read_to_string(root.join("net/leases.json")).unwrap();
        assert!(text.contains("ghost"), "dry-run must not rewrite leases");

        let result = gc(root, options(false));
        assert_eq!(names(&result), ["lease:ghost"]);
        assert_eq!(result.removed[0].kind, GcKind::Lease);
        let value: Value =
            serde_json::from_str(&fs::read_to_string(root.join("net/leases.json")).unwrap())
                .unwrap();
        assert!(value["leases"].get("dev").is_some());
        assert!(value["leases"].get("ghost").is_none());
    }

    #[test]
    fn workspace_directories_without_records_follow_the_creation_grace() {
        let home = TempDir::new("orphan");
        let root = home.path();
        fs::create_dir_all(root.join("workspaces/young")).unwrap();
        fs::create_dir_all(root.join("workspaces/old")).unwrap();
        fs::create_dir_all(root.join("workspaces/creating")).unwrap();
        create_job(
            root,
            "jup00000000",
            "running",
            "env.up",
            Some("creating"),
            None,
        );
        // The active env.up job protects `creating` even once it is old.
        let now = SystemTime::now();
        set_mtime(&root.join("workspaces/young"), now - Duration::from_secs(1));
        set_mtime(
            &root.join("workspaces/old"),
            now - Duration::from_secs(3600),
        );
        set_mtime(
            &root.join("workspaces/creating"),
            now - Duration::from_secs(3600),
        );
        let mut opts = options(false);
        opts.now = now;
        let result = gc(root, opts);
        assert_eq!(names(&result), ["old"]);
        assert_eq!(result.removed[0].kind, GcKind::WorkspaceDir);
        assert!(!root.join("workspaces/old").exists());
        assert!(root.join("workspaces/young").exists());
        assert!(root.join("workspaces/creating").exists());
        assert!(result
            .skipped
            .iter()
            .any(|item| item.id == "creating" && item.reason.contains("env.up")));
    }

    #[test]
    fn unreadable_workspace_json_is_left_alone() {
        let home = TempDir::new("corrupt");
        let root = home.path();
        let dir = root.join("workspaces/bad");
        fs::create_dir_all(&dir).unwrap();
        write_file(&dir.join("workspace.json"), b"not json");
        let result = gc(root, options(false));
        assert!(result.removed.is_empty());
        assert_eq!(skipped_ids(&result), ["bad"]);
        assert!(dir.exists());
    }

    #[test]
    fn protected_objects_are_byte_identical_after_gc() {
        let home = TempDir::new("protected");
        let root = home.path();
        create_workspace(root, "dev", "stopped", "agent");
        let dir = root.join("workspaces/dev");
        write_file(&dir.join("vm-disk.img"), b"disk image");
        write_file(&dir.join("checkpoints/c1/disk.img"), b"checkpoint");
        write_file(&dir.join("checkpoints/c1/meta.json"), b"{}");
        create_job(
            root,
            "jrun0000000",
            "running",
            "env.exec",
            Some("dev"),
            None,
        );
        let protected = [
            dir.join("vm-disk.img"),
            dir.join("checkpoints/c1/disk.img"),
            dir.join("checkpoints/c1/meta.json"),
            root.join("jobs/jrun0000000/job.json"),
            root.join("oplog/2026-12.jsonl"),
            root.join("keys/runtime_ed25519"),
            root.join("images")
                .join(default_image_dir())
                .join("disk.img"),
        ];
        write_file(&root.join("oplog/2026-12.jsonl"), b"operation log");
        write_file(&root.join("keys/runtime_ed25519"), b"private key");
        write_file(
            &root
                .join("images")
                .join(default_image_dir())
                .join("disk.img"),
            b"base image",
        );
        let before: Vec<Vec<u8>> = protected
            .iter()
            .map(|path| fs::read(path).unwrap())
            .collect();
        gc(root, options(false));
        let after: Vec<Vec<u8>> = protected
            .iter()
            .map(|path| fs::read(path).unwrap())
            .collect();
        assert_eq!(before, after);
    }

    fn external_options(root: &Path, dry_run: bool) -> GcOptions {
        let mut options = options(dry_run);
        options.ssh_socket_root = Some(root.to_path_buf());
        options
    }

    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn stale_socket(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        // A datagram socket file is a closed/incompatible Unix socket for
        // `UnixStream::connect`, so GC sees a stale socket. Unlike a stream
        // listener, a fork in another test cannot leave it accepting.
        let socket = UnixDatagram::bind(path).unwrap();
        drop(socket);
    }

    #[test]
    fn ssh_socket_names_and_default_root_match_the_runtime() {
        assert!(is_ssh_socket_name("0123abcd"));
        assert!(is_ssh_socket_name("deadbeef"));
        assert!(!is_ssh_socket_name("0123abc"));
        assert!(!is_ssh_socket_name("0123abcde"));
        assert!(!is_ssh_socket_name("ABCDEF12"));
        assert!(!is_ssh_socket_name("nothex12"));
        // SAFETY: `getuid` has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        assert_eq!(
            default_ssh_socket_root(),
            PathBuf::from(format!("/tmp/sysemble-{uid}"))
        );
    }

    #[test]
    fn external_ssh_sockets_follow_the_strict_three_checks() {
        use std::os::unix::fs::symlink;
        let home = TempDir::new("external-home");
        let root = TempDir::new("sysemble-root");
        set_mode(root.path(), 0o700);
        stale_socket(&root.path().join("0123abcd"));
        stale_socket(&root.path().join("ABCDEF12"));
        stale_socket(&root.path().join("nothex"));
        let live = root.path().join("12345678");
        let _listener = UnixListener::bind(&live).unwrap();
        // A short API socket from another runtime instance is not an SSH
        // control socket; its `api-` prefix must keep it.
        stale_socket(&root.path().join("api-12345678.sock"));
        write_file(&root.path().join("00000000"), b"not a socket");
        write_file(&home.path().join("run/api.sock.path"), b"/tmp/short.sock\n");
        let outside = TempDir::new("external-outside");
        stale_socket(&outside.path().join("onononon"));
        symlink(
            outside.path().join("onononon"),
            root.path().join("aaaaaaaa"),
        )
        .unwrap();

        let dry = gc(home.path(), external_options(root.path(), true));
        assert!(root.path().join("0123abcd").exists());
        assert!(outside.path().join("onononon").exists());

        let result = gc(home.path(), external_options(root.path(), false));
        let removed = names(&result);
        assert!(
            removed.contains(&"ssh-socket:0123abcd".to_string()),
            "removed={removed:?} skipped={:?}",
            result.skipped
        );
        assert_eq!(removed.len(), 1, "{removed:?}");
        assert_eq!(result.removed[0].kind, GcKind::Socket);
        assert_eq!(result.removed[0].bytes, 0);
        assert!(!root.path().join("0123abcd").exists());
        assert!(live.exists(), "a live socket must stay");
        assert!(root.path().join("aaaaaaaa").exists(), "a symlink must stay");
        assert!(
            root.path().join("ABCDEF12").exists(),
            "uppercase is not a digest"
        );
        assert!(root.path().join("nothex").exists(), "non-digest names stay");
        assert!(root.path().join("00000000").exists(), "plain files stay");
        assert!(
            root.path().join("api-12345678.sock").exists(),
            "another runtime instance's API socket must stay"
        );
        assert_eq!(
            fs::read(home.path().join("run/api.sock.path")).unwrap(),
            b"/tmp/short.sock\n",
            "gc must not touch run/api.sock.path"
        );
        assert!(outside.path().join("onononon").exists());
        let _ = dry;
    }

    #[test]
    fn external_ssh_root_must_be_a_0700_directory_owned_by_us() {
        use std::os::unix::fs::symlink;
        let home = TempDir::new("external-unsafe");
        let root = TempDir::new("sysemble-bad-mode");
        set_mode(root.path(), 0o755);
        stale_socket(&root.path().join("0123abcd"));
        let result = gc(home.path(), external_options(root.path(), false));
        assert!(result.removed.is_empty(), "{result:?}");
        assert!(result
            .skipped
            .iter()
            .any(|item| item.id == "ssh-socket-root" && item.reason.contains("0700")));
        assert!(root.path().join("0123abcd").exists());

        let real = TempDir::new("sysemble-real-root");
        set_mode(real.path(), 0o700);
        stale_socket(&real.path().join("deadbeef"));
        let link_parent = TempDir::new("sysemble-link-parent");
        let link = link_parent.path().join("link");
        symlink(real.path(), &link).unwrap();
        let result = gc(home.path(), external_options(&link, false));
        assert!(result.removed.is_empty(), "{result:?}");
        assert!(result
            .skipped
            .iter()
            .any(|item| item.id == "ssh-socket-root" && item.reason.contains("real directory")));
        assert!(real.path().join("deadbeef").exists());
    }

    #[test]
    fn external_ssh_root_can_be_missing_without_an_error() {
        let home = TempDir::new("external-missing");
        let root = TempDir::new("sysemble-missing")
            .path()
            .join("never-created");
        let result = gc(home.path(), external_options(&root, false));
        assert!(result.removed.is_empty());
        assert!(result
            .skipped
            .iter()
            .all(|item| item.id != "ssh-socket-root"));
    }

    #[test]
    fn a_second_gc_in_the_same_home_gets_busy_and_one_in_another_home_does_not() {
        let home = TempDir::new("busy-lock");
        let other = TempDir::new("busy-lock-other");
        let running = Running::claim(home.path()).expect("the first claim");
        let error = run_with(home.path(), None, options(false)).unwrap_err();
        assert_eq!(error.code, ErrorCode::SysembleBusy);
        // The same home, spelled another way.
        let spelled = home.path().join(".");
        assert_eq!(
            run_with(&spelled, None, options(false)).unwrap_err().code,
            ErrorCode::SysembleBusy
        );
        // Another home is nobody's business but its own.
        run_with(other.path(), None, options(false)).expect("gc in another home");
        drop(running);
        run_with(home.path(), None, options(false)).expect("gc once the first is done");
    }
}
