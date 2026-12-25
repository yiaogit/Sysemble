//! `env.diff`: compare two states of a workspace inside a closed validation
//! machine (contract K9, design §6.5/§8).
//!
//! The host-side job:
//!   1. picks the baseline disk (the `--from` checkpoint, else the workspace
//!      head checkpoint, else the base image);
//!   2. makes a temporary, crash-consistent snapshot of the workspace disk
//!      (freeze → clone → thaw; where the file system cannot clone: freeze →
//!      pause → copy → resume → thaw) without adding a checkpoint, moving the
//!      head or taking a checkpoint number;
//!   3. starts a validation machine with the two disks read-only;
//!   4. delivers `sysemble-guest` and runs
//!      `sysemble-guest diff --old /dev/vdb --new /dev/vdc --json`;
//!   5. destroys the machine, removes the temporary snapshot and returns the
//!      tool's JSON plus `baseline` and `timings_ms`.
//!
//! The workspace is reserved only for the snapshot; the rest runs in
//! the validation machine while the agent can keep using the workspace.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_api::{ApiError, EnvDiffParams, EnvDiffResult, ErrorCode};

use crate::jobs::HostJobContext;
use crate::runner::{guest_disk, guest_tool_path, Runner, RunnerConfig, RunnerSpec};
use crate::server::event::EventSink;
use crate::supervisor::window::CloseReason;
use crate::supervisor::{access_for, comparison_label, GUEST_TOOL};

fn check_overall(started: Instant, limit: Duration) -> Result<(), ApiError> {
    if started.elapsed() > limit {
        return Err(ApiError::new(
            ErrorCode::SysembleTimeout,
            format!("the diff did not finish within {limit:?}"),
        ));
    }
    Ok(())
}

/// Start `env.diff`: returns immediately with the host job id.
pub fn start(
    supervisor: &Arc<crate::supervisor::Supervisor>,
    params: &EnvDiffParams,
    session: &str,
) -> Result<EnvDiffResult, ApiError> {
    let env = supervisor.resolve_for_operation(params.env.as_deref(), session)?;
    let _admission = supervisor.reserve_shared(&env, "env.diff")?;
    if supervisor.guest_tool_path().is_none() {
        return Err(ApiError::new(
            ErrorCode::SysembleInternal,
            "sysemble-guest is missing; build it with tools/build-guest.sh \
             (or set SYSEMBLE_GUEST_TOOL / install it in the app bundle)"
                .to_string(),
        ));
    }
    for id in [&params.from, &params.to].into_iter().flatten() {
        if supervisor.checkpoint_disk_path(&env, id).is_none() {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("checkpoint `{id}` does not exist in workspace `{env}`"),
            ));
        }
    }
    let supervisor = Arc::clone(supervisor);
    let job_supervisor = Arc::clone(&supervisor);
    let from = params.from.clone();
    let to = params.to.clone();
    let full = params.full;
    let job_env = env.clone();
    let job = supervisor
        .jobs
        .spawn_host("env.diff", Some(env.clone()), session, move |job| {
            let job = Arc::new(job);
            run(
                &job_supervisor,
                &job_env,
                from.as_deref(),
                to.as_deref(),
                full,
                &job,
            )
        })?;
    Ok(EnvDiffResult {
        job,
        from: params.from.clone(),
        to: params.to.clone(),
    })
}

fn check_cancelled(job: &HostJobContext) -> Result<(), ApiError> {
    if job.cancelled() {
        Err(ApiError::new(
            ErrorCode::SysembleCancelled,
            "the diff job was cancelled",
        ))
    } else {
        Ok(())
    }
}

fn run(
    supervisor: &Arc<crate::supervisor::Supervisor>,
    env: &str,
    from: Option<&str>,
    to: Option<&str>,
    full: bool,
    job: &Arc<HostJobContext>,
) -> Result<Value, ApiError> {
    let total_started = Instant::now();
    check_cancelled(job)?;
    let record = supervisor
        .record(env)
        .ok_or_else(|| ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{env}`")))?;

    // 1. Baseline disk.
    let baseline = resolve_baseline(supervisor, env, from, &record)?;
    let overall = RunnerConfig::default().overall_timeout;
    check_cancelled(job)?;

    // 2. The later side. With `to` it is a published checkpoint and nothing
    //    of the workspace as it is now is looked at. Without it, a temporary
    //    snapshot of the current workspace disk, outside the checkpoint
    //    tree: a running guest is frozen for the clone; a stopped
    //    workspace's disk is already clean.
    let mut snapshot = None;
    let mut temporary_checkpoint_ms = 0;
    let later = match to {
        Some(id) => supervisor.checkpoint_disk_path(env, id).ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("checkpoint `{id}` does not exist in workspace `{env}`"),
            )
        })?,
        None => {
            job.progress("temporary checkpoint")?;
            let snapshot_started = Instant::now();
            let temporary = TemporarySnapshot::new(supervisor, &job.job)?;
            // Same reservation as `env.checkpoint`/`env.restore`/`env.reset`:
            // a concurrent checkpoint may wait for us (and we wait up to 3 s
            // for it), but two FIFREEZE calls must never overlap. The lock
            // covers only the freeze/clone/thaw, not the validation machine
            // or the comparison.
            let reservation = supervisor.reserve_workspace(env, Duration::from_secs(3))?;
            temporary.create(supervisor, env, &record)?;
            drop(reservation);
            temporary_checkpoint_ms = snapshot_started.elapsed().as_millis() as u64;
            let disk = temporary.disk.clone();
            snapshot = Some(temporary);
            disk
        }
    };
    check_cancelled(job)?;
    check_overall(total_started, overall)?;

    // 3–4. Validation machine with the two disks read-only; the comparison.
    let compared = compare_disks(supervisor, &baseline.disk, &later, full, job, total_started)?;
    let mut payload = compared.payload;

    // 5. Remove the snapshot (the machine is gone already).
    let remove_started = Instant::now();
    if let Some(mut temporary) = snapshot.take() {
        temporary.remove();
    }
    let destroy_ms = compared.destroy_ms + remove_started.elapsed().as_millis() as u64;
    check_cancelled(job)?;
    let runner_start_ms = compared.runner_start_ms;
    let deliver_ms = compared.deliver_ms;
    let compare_ms = compared.compare_ms;

    let total_ms = total_started.elapsed().as_millis() as u64;
    if let Some(object) = payload.as_object_mut() {
        object.insert("baseline".to_string(), baseline.describe);
        object.insert(
            "timings_ms".to_string(),
            json!({
                "temporary_checkpoint": temporary_checkpoint_ms,
                "runner_start": runner_start_ms,
                "deliver": deliver_ms,
                "compare": compare_ms,
                "destroy": destroy_ms,
                "total": total_ms,
            }),
        );
    }
    let _ = job.progress(&format!("done in {total_ms} ms"));
    Ok(payload)
}

/// What [`compare_disks`] found, and how long its parts took.
pub(crate) struct Compared {
    pub(crate) payload: Value,
    pub(crate) runner_start_ms: u64,
    pub(crate) deliver_ms: u64,
    pub(crate) compare_ms: u64,
    pub(crate) destroy_ms: u64,
}

/// Compare two disks, both read-only, in a closed validation machine:
/// `sysemble-guest diff --old <old> --new <new> --json`. The machine is gone
/// when this returns. Shared by `env.diff` and `review.diff`.
pub(crate) fn compare_disks(
    supervisor: &Arc<crate::supervisor::Supervisor>,
    old: &Path,
    new: &Path,
    full: bool,
    job: &Arc<HostJobContext>,
    total_started: Instant,
) -> Result<Compared, ApiError> {
    let runner_config = RunnerConfig::default();
    let command_timeout = runner_config.command_timeout;
    let overall = runner_config.overall_timeout;
    // 3. Validation machine with the two disks read-only.
    job.progress("starting validation machine")?;
    let runner_started = Instant::now();
    let spec = RunnerSpec {
        extra_disks: vec![old.to_path_buf(), new.to_path_buf()],
        share: None,
        config: runner_config,
        label: Some(comparison_label(&job.job)),
    };
    let runner = Runner::start(supervisor, spec)?;
    let runner_start_ms = runner_started.elapsed().as_millis() as u64;
    check_cancelled(job)?;
    check_overall(total_started, overall)?;

    // 4. Deliver the comparison tool and run it.
    job.progress("delivering sysemble-guest")?;
    let deliver_started = Instant::now();
    let access = runner
        .access()
        .ok_or_else(|| ApiError::internal("the validation machine is not ready"))?;
    supervisor.deliver_guest_tool(access).map_err(|_| {
        ApiError::new(
            ErrorCode::SysembleInternal,
            "cannot deliver sysemble-guest into the validation machine",
        )
    })?;
    let deliver_ms = deliver_started.elapsed().as_millis() as u64;
    check_cancelled(job)?;
    check_overall(total_started, overall)?;

    job.progress("comparing")?;
    let compare_started = Instant::now();
    let mut argv = vec![
        "sudo".to_string(),
        guest_tool_path().to_string(),
        "diff".to_string(),
        "--old".to_string(),
        guest_disk(0).expect("first disk"),
        "--new".to_string(),
        guest_disk(1).expect("second disk"),
        "--json".to_string(),
    ];
    if full {
        argv.push("--full".to_string());
    }
    let events = EventSink::discard(format!("diff-{}", job.job));
    let stop_watch = Arc::new(AtomicBool::new(false));
    let watcher = spawn_cancel_watcher(Arc::clone(job), events.clone(), Arc::clone(&stop_watch));
    let remaining = overall
        .checked_sub(total_started.elapsed())
        .unwrap_or(Duration::from_secs(1));
    let output = runner.run(&argv, command_timeout.min(remaining), &events);
    stop_watch.store(true, Ordering::SeqCst);
    let _ = watcher.join();
    let output = output?;
    let compare_ms = compare_started.elapsed().as_millis() as u64;
    check_cancelled(job)?;
    check_overall(total_started, overall)?;

    if output.exit_code != 0 {
        let summary = summarize(&output.stderr);
        return Err(ApiError::new(
            ErrorCode::SysembleInternal,
            format!(
                "sysemble-guest diff exited {} in the validation machine: {summary}",
                output.exit_code
            ),
        ));
    }
    let payload: Value = serde_json::from_str(&output.stdout).map_err(|error| {
        ApiError::new(
            ErrorCode::SysembleInternal,
            format!("sysemble-guest diff returned invalid JSON: {error}"),
        )
    })?;
    if !payload.is_object() {
        return Err(ApiError::new(
            ErrorCode::SysembleInternal,
            "sysemble-guest diff returned a JSON value that is not an object",
        ));
    }

    job.progress("destroying validation machine")?;
    let destroy_started = Instant::now();
    runner.destroy();
    let destroy_ms = destroy_started.elapsed().as_millis() as u64;
    Ok(Compared {
        payload,
        runner_start_ms,
        deliver_ms,
        compare_ms,
        destroy_ms,
    })
}

fn spawn_cancel_watcher(
    job: Arc<HostJobContext>,
    events: EventSink,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("sysemble-diff-cancel".to_string())
        .spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                if job.cancelled() {
                    // The executor polls the event sink; closing it stops the
                    // local/remote process group of the running command.
                    events.close();
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        })
        .expect("spawn diff cancel watcher")
}

struct Baseline {
    disk: PathBuf,
    describe: Value,
}

fn resolve_baseline(
    supervisor: &Arc<crate::supervisor::Supervisor>,
    env: &str,
    from: Option<&str>,
    record: &crate::supervisor::WorkspaceRecord,
) -> Result<Baseline, ApiError> {
    if let Some(from) = from {
        let disk = supervisor.checkpoint_disk_path(env, from).ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("checkpoint `{from}` does not exist in workspace `{env}`"),
            )
        })?;
        return Ok(Baseline {
            disk,
            describe: json!({"kind": "checkpoint", "checkpoint": from}),
        });
    }
    if let Some(head) = &record.head {
        let disk = supervisor.checkpoint_disk_path(env, head).ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleInternal,
                format!(
                    "the workspace head `{head}` has no disk; \
                     the checkpoint record and disk disagree"
                ),
            )
        })?;
        return Ok(Baseline {
            disk,
            describe: json!({"kind": "head", "checkpoint": head}),
        });
    }
    let reference = if record.image.reference.is_empty() {
        None
    } else {
        Some(record.image.reference.as_str())
    };
    let image = supervisor.resolve_image(reference)?;
    let disk = image.dir.join("disk.img");
    if !disk.is_file() {
        return Err(ApiError::new(
            ErrorCode::SysembleInternal,
            format!("the base image disk {} is missing", disk.display()),
        ));
    }
    Ok(Baseline {
        disk,
        describe: json!({"kind": "base_image", "image": image.reference}),
    })
}

/// A temporary snapshot of the workspace disk. It is not a checkpoint: it has
/// no id, it is not under `checkpoints/`, it does not move the head and it does
/// not consume a checkpoint number.
struct TemporarySnapshot {
    dir: PathBuf,
    disk: PathBuf,
    removed: bool,
}

impl TemporarySnapshot {
    fn new(supervisor: &Arc<crate::supervisor::Supervisor>, job: &str) -> Result<Self, ApiError> {
        let dir = supervisor
            .home()
            .join("runners")
            .join(format!(".diff-{job}-{}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|error| {
            ApiError::internal(format!(
                "cannot create the temporary snapshot directory: {error}"
            ))
        })?;
        Ok(Self {
            disk: dir.join("snapshot.img"),
            dir,
            removed: false,
        })
    }

    fn create(
        &self,
        supervisor: &Arc<crate::supervisor::Supervisor>,
        env: &str,
        record: &crate::supervisor::WorkspaceRecord,
    ) -> Result<(), ApiError> {
        supervisor.refuse_while_suspended(env)?;
        let source = supervisor.paths(env).helper_disk();
        if !source.is_file() {
            return Err(ApiError::internal(
                "the workspace disk is missing; cannot take a temporary snapshot",
            ));
        }
        if record.state == "ready" {
            supervisor.close_windows(env, CloseReason::Diff)?;
            let access = access_for(supervisor.home(), record);
            supervisor.deliver_guest_tool(&access).map_err(|_| {
                ApiError::new(
                    ErrorCode::SysembleGuestUnreachable,
                    "cannot deliver sysemble-guest to the workspace for the temporary checkpoint",
                )
            })?;
            let mut freeze = supervisor
                .executor()
                .start_freeze(&access, GUEST_TOOL, 30_000)
                .map_err(|error| {
                    ApiError::new(
                        ErrorCode::SysembleGuestUnreachable,
                        format!(
                            "cannot freeze the workspace for the temporary checkpoint: {error}"
                        ),
                    )
                })?;
            freeze
                .wait_frozen(Duration::from_secs(10))
                .map_err(|error| {
                    ApiError::new(
                        ErrorCode::SysembleGuestUnreachable,
                        format!("the workspace freeze tool failed: {error}"),
                    )
                })?;
            let shared = share_disk(&source, &self.disk);
            let pausing = matches!(shared, Ok(false));
            let made = if pausing {
                copy_paused(supervisor, env, &source, &self.disk)
            } else {
                shared.map(drop).map_err(not_cloned)
            };
            freeze.close_stdin();
            if pausing {
                // The guest's clock stood still with the machine. A clock
                // that is behind does not make the snapshot a worse one.
                let _ = supervisor.executor().sync_clock(&access);
            }
            made?;
        } else {
            clone_disk(&source, &self.disk).map_err(not_cloned)?;
        }
        Ok(())
    }

    fn remove(&mut self) {
        if self.removed {
            return;
        }
        self.removed = true;
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Drop for TemporarySnapshot {
    fn drop(&mut self) {
        self.remove();
    }
}

fn summarize(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("");
    let mut summary: String = line.chars().take(500).collect();
    if line.chars().count() > 500 {
        summary.push('…');
    }
    if summary.is_empty() {
        "no error output".to_string()
    } else {
        summary
    }
}

fn not_cloned(error: io::Error) -> ApiError {
    ApiError::internal(format!("cannot clone the workspace disk: {error}"))
}

/// Copy the disk of a running workspace whose file systems are frozen. The
/// guest's tool thaws them by itself after a while, and a copy may take longer
/// than that; so, as for a checkpoint, the machine stands still meanwhile, and
/// its time with it. It goes on in any case, also when the copy failed.
fn copy_paused(
    supervisor: &crate::supervisor::Supervisor,
    env: &str,
    source: &Path,
    destination: &Path,
) -> Result<(), ApiError> {
    let failed = |what: &str, error: ApiError| {
        ApiError::new(
            ErrorCode::SysembleGuestUnreachable,
            format!(
                "helper {what} for the temporary checkpoint failed: {}",
                error.message
            ),
        )
    };
    let copied = supervisor
        .helper_command(env, "pause")
        .map_err(|error| failed("pause", error))
        .and_then(|_| clone_disk(source, destination).map_err(not_cloned));
    let resumed = supervisor
        .helper_command(env, "resume")
        .map_err(|error| failed("resume", error));
    copied?;
    resumed?;
    Ok(())
}

/// Clone one file; where that cannot be, copy it.
fn clone_disk(source: &Path, destination: &Path) -> io::Result<()> {
    if share_disk(source, destination)? {
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    crate::reflink::clone_or_copy(source, destination)?;
    #[cfg(not(target_os = "linux"))]
    fs::copy(source, destination)?;
    Ok(())
}

/// Clone one file, which takes no time however large it is: with
/// `clonefile(2)` on macOS, with `FICLONE` on Linux. `false`, and nothing has
/// the name `destination`, where that cannot be.
fn share_disk(source: &Path, destination: &Path) -> io::Result<bool> {
    if destination.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("destination {} already exists", destination.display()),
        ));
    }
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        if let (Ok(src), Ok(dst)) = (
            CString::new(source.as_os_str().as_encoded_bytes()),
            CString::new(destination.as_os_str().as_encoded_bytes()),
        ) {
            // SAFETY: both paths are valid NUL-terminated C strings.
            let result = unsafe { clonefile(src.as_ptr(), dst.as_ptr(), 0) };
            return Ok(result == 0);
        }
    }
    #[cfg(target_os = "linux")]
    {
        crate::reflink::clone_to(&fs::File::open(source)?, destination)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(false)
    }
}

#[cfg(target_os = "macos")]
extern "C" {
    fn clonefile(
        src: *const std::os::raw::c_char,
        dst: *const std::os::raw::c_char,
        flags: i32,
    ) -> i32;
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::reflink::tests::{assert_same_disk, sparse_disk, Dir};

    #[test]
    fn a_temporary_snapshot_has_the_holes_of_the_disk_and_takes_no_name_in_use() {
        let dir = Dir::new("diff");
        let (disk, snapshot) = (dir.0.join("disk.img"), dir.0.join("snapshot.img"));
        sparse_disk(&disk);
        clone_disk(&disk, &snapshot).unwrap();
        assert_same_disk(&disk, &snapshot);
        let error = clone_disk(&disk, &snapshot).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_same_disk(&disk, &snapshot);
    }
}
