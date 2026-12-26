//! The runtime half of `doctor` (M1-14).
//!
//! Every check is read-only, has its own bounded execution and returns a
//! stable lower-case name prefixed with `runtime-` so the command line can
//! merge it with its local half without collisions. No workspace lock is taken:
//! `doctor` must answer while a workspace is busy.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::Arc;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use serde_json::Value;
use sysemble_api::{DoctorCheck, DoctorResult};

use crate::gc::installed::Installed;
use crate::home::HomeLayout;
use crate::oplog::{sha256_hex, Oplog};
use crate::supervisor::{
    BudgetLimits, HelperStateRecord, Supervisor, WorkspacePaths, WorkspaceRecord,
};

/// Default per-check bound. The helper probe itself is bounded below this.
pub const DEFAULT_CHECK_TIMEOUT: Duration = Duration::from_secs(2);

/// Bound for the helper's `probe --json` process.
pub const HELPER_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// The root volume must have at least this much free space.
pub const MIN_FREE_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// Operation-log files above this size are checked at the tail only.
pub const OPLOG_TAIL_THRESHOLD: u64 = 4 * 1024 * 1024;

/// Number of trailing operation-log lines checked for a large file.
pub const OPLOG_TAIL_LINES: usize = 200;

/// The result of `helper probe --json`, reduced to the fields `doctor` needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperProbeReport {
    pub entitled: bool,
    pub supported: bool,
    pub reason: String,
}

/// Replaceable helper probe. Production runs the executable; tests fake it.
pub trait HelperProbe: Send + Sync {
    fn probe(&self, helper: &Path) -> Result<HelperProbeReport, String>;
}

/// Host facilities used by `doctor`. Every method is read-only.
pub trait SystemProbe: Send + Sync {
    /// Whether `name` is an executable on `PATH`.
    fn program(&self, name: &str) -> bool;
    /// The guest subnet detected from the host bridge, or why it was not found.
    fn network(&self) -> Result<String, String>;
    /// Free bytes on the volume that holds `path`.
    fn free_bytes(&self, path: &Path) -> Result<u64, String>;
    /// Whether files in the directory `path` can share their blocks.
    #[cfg(target_os = "linux")]
    fn shares_blocks(&self, path: &Path) -> Result<bool, String>;
    /// Whether the current user may write to `path`.
    fn writable(&self, path: &Path) -> bool;
}

/// Injection points and tunables for one `doctor` run.
#[derive(Clone)]
pub struct DoctorOptions {
    pub helper_program: Option<PathBuf>,
    pub helper_from_development_override: bool,
    pub image_root: Option<PathBuf>,
    pub guest_tool: Option<PathBuf>,
    pub budget: BudgetLimits,
    pub helper_probe: Arc<dyn HelperProbe>,
    pub system: Arc<dyn SystemProbe>,
    pub check_timeout: Duration,
    pub oplog_tail_threshold: u64,
    pub oplog_tail_lines: usize,
    /// Asked by the user in the app: what is only the user's is mentioned.
    pub for_the_user: bool,
}

impl Default for DoctorOptions {
    fn default() -> Self {
        Self {
            helper_program: None,
            helper_from_development_override: false,
            image_root: None,
            guest_tool: None,
            budget: BudgetLimits::default(),
            helper_probe: Arc::new(RealHelperProbe),
            system: Arc::new(RealSystemProbe),
            check_timeout: DEFAULT_CHECK_TIMEOUT,
            oplog_tail_threshold: OPLOG_TAIL_THRESHOLD,
            oplog_tail_lines: OPLOG_TAIL_LINES,
            for_the_user: false,
        }
    }
}

/// Run every runtime-side check.
pub fn run(
    home: &Path,
    supervisor: Option<Arc<Supervisor>>,
    options: DoctorOptions,
) -> DoctorResult {
    let home = home.to_path_buf();
    let mut options = options;
    if let Some(supervisor) = &supervisor {
        let settings = supervisor.settings();
        options.helper_program = Some(settings.helper_program);
        options.helper_from_development_override = settings.helper_from_development_override;
        options.budget = BudgetLimits {
            max_count: settings.max_workspaces,
            max_memory_mb: settings.max_memory_mb,
        };
        if options.guest_tool.is_none() {
            // Of an app that lacks its own, the one that is missing is named,
            // not one that happens to lie in the current directory.
            options.guest_tool = supervisor
                .guest_tool_path()
                .or_else(|| supervisor.packaged_guest_tool());
        }
    }
    let timeout = options.check_timeout;
    let mut plans: Vec<Plan> = Vec::new();

    {
        let options = options.clone();
        let home = home.clone();
        plans.push(Plan::new(
            "runtime-helper",
            if cfg!(target_os = "linux") {
                "install the programs and allow the access named here; build a missing helper \
                 with `cargo build --release --manifest-path engine/vm/linux/Cargo.toml` and set \
                 SYSEMBLE_VM_HELPER to it"
            } else {
                "install the `sysemble-vm` helper or set SYSEMBLE_VM_HELPER; sign it with the \
                 virtualization entitlement (engine/vm/macos/build.sh)"
            },
            Box::new(move || helper_check(&home, &options)),
        ));
    }
    {
        let options = options.clone();
        let home = home.clone();
        let supervisor = supervisor.clone();
        plans.push(Plan::new(
            "runtime-base-image",
            "install the base image under $SYSEMBLE_HOME/images/<name>-<version>/ with \
             sysemble-vm.json, vmlinuz, initrd.img and disk.img",
            Box::new(move || base_image_check(&home, &options, supervisor.as_ref())),
        ));
    }
    {
        let options = options.clone();
        plans.push(Plan::new(
            "runtime-guest-tool",
            if cfg!(target_arch = "x86_64") {
                "build the guest tool with tools/build-guest.sh --arch x86_64 (checkpoints and \
                 diffs are unavailable without it)"
            } else {
                "build the guest tool with tools/build-guest.sh (checkpoints and diffs are \
                 unavailable without it)"
            },
            Box::new(move || guest_tool_check(&options)),
        ));
    }
    {
        let options = options.clone();
        let home = home.clone();
        plans.push(Plan::new(
            "runtime-root",
            "create SYSEMBLE_HOME or fix its permissions so the runtime can write to it",
            Box::new(move || root_check(&home, &options)),
        ));
    }
    {
        let options = options.clone();
        let home = home.clone();
        plans.push(Plan::new(
            "runtime-disk-space",
            "free disk space on the volume that holds SYSEMBLE_HOME or move SYSEMBLE_HOME",
            Box::new(move || disk_check(&home, &options)),
        ));
    }
    {
        let home = home.clone();
        plans.push(Plan::new(
            "runtime-permissions",
            "set `run/` to 0700, the API socket to 0600 and private keys to 0600",
            Box::new(move || permissions_check(&home)),
        ));
    }
    {
        let options = options.clone();
        plans.push(Plan::new(
            "runtime-host-programs",
            if cfg!(target_os = "linux") {
                "install the missing programs (the OpenSSH client and its tools)"
            } else {
                "install the missing programs (OpenSSH client/tools; `caffeinate` ships with macOS)"
            },
            Box::new(move || programs_check(&options)),
        ));
    }
    {
        let options = options.clone();
        plans.push(Plan::new(
            "runtime-host-network",
            if cfg!(target_os = "linux") {
                "nothing to set up on the host: every VM has a network of its own"
            } else {
                "make sure the Virtualization.framework bridge exists and `ifconfig` is available; \
                 without it the runtime falls back to 192.168.64.0/24"
            },
            Box::new(move || network_check(&options)),
        ));
    }
    {
        let home = home.clone();
        plans.push(Plan::new(
            "runtime-workspaces",
            "run `sysemble gc` for leftover directories, stale leases and runners; for a \
             running workspace whose helper is gone, run `sysemble env status`/`env down`",
            Box::new(move || workspaces_check(&home)),
        ));
    }
    {
        let options = options.clone();
        let supervisor = supervisor.clone();
        plans.push(Plan::new(
            "runtime-budget",
            "budget numbers are informational; stop or remove a workspace if you need room",
            Box::new(move || budget_check(&supervisor, &options)),
        ));
    }
    {
        let options = options.clone();
        let home = home.clone();
        plans.push(Plan::new(
            "runtime-oplog",
            "inspect the broken line with `sysemble history verify`; do not edit the log by hand",
            Box::new(move || oplog_check(&home, &options)),
        ));
    }

    {
        let home = home.clone();
        plans.push(Plan::new(
            "runtime-artifacts",
            "informational; to free the space, delete files under artifacts/sha256/ by hand              (existing evidence can still be verified without them)",
            Box::new(move || artifacts_check(&home)),
        ));
    }
    {
        let supervisor = supervisor.clone();
        plans.push(Plan::new(
            "runtime-offline",
            "import what is missing with `sysemble image import <file>`, and stop the workspaces \
             that run with their network on",
            Box::new(move || match supervisor {
                Some(supervisor) => supervisor.offline_readiness(),
                None => (true, "not known without a running supervisor".to_string()),
            }),
        ));
    }

    // Only where there is one: most homes have none.
    if let Some(said) = crate::gc::carried::doctor_line(&crate::gc::carried::states(&home)) {
        plans.push(Plan::new(
            "runtime-replay-states",
            "informational; remove one with `sysemble state rm <id>`",
            Box::new(move || (true, said)),
        ));
    }
    if let Some(images) = Installed::images(&home) {
        let said = images.doctor_line("local image(s)", "the user removes them in the app");
        plans.push(Plan::new(
            "runtime-local-images",
            "informational; the user removes one in the app",
            Box::new(move || (true, said)),
        ));
    }
    if let Some(installs) = Installed::installations(&home).filter(|_| options.for_the_user) {
        let said = installs.doctor_line(
            "installation(s) under way",
            "they are finished or given up in the app",
        );
        plans.push(Plan::new(
            "runtime-installs",
            "informational; finish one or give it up in the app",
            Box::new(move || (true, said)),
        ));
    }

    // Only when it is so: a runtime with room enough has nothing to say.
    if let Some(complaint) = crate::files::complaint() {
        plans.push(Plan::new(
            "runtime-open-files",
            "raise the hard limit of open files of the session the app is started from \
             (`launchctl limit maxfiles`), then start it again",
            Box::new(move || (false, complaint)),
        ));
    }

    let checks = plans
        .into_iter()
        .map(|plan| execute_plan(plan, timeout))
        .collect();
    DoctorResult { checks }
}

/// What the inputs verdicts took occupy (contract D-M2-26). They are never
/// reclaimed automatically, so this is where a full disk may come from.
fn artifacts_check(home: &Path) -> (bool, String) {
    let usage = crate::artifacts::usage_of(&home.join("artifacts"));
    (
        true,
        format!(
            "{} file(s) taken as verdict inputs, {} bytes ({} on disk); kept until removed by hand",
            usage.files, usage.bytes, usage.on_disk
        ),
    )
}

struct Plan {
    name: &'static str,
    fix: &'static str,
    run: Box<dyn FnOnce() -> (bool, String) + Send>,
}

impl Plan {
    fn new(
        name: &'static str,
        fix: &'static str,
        run: Box<dyn FnOnce() -> (bool, String) + Send>,
    ) -> Self {
        Self { name, fix, run }
    }
}

fn execute_plan(plan: Plan, timeout: Duration) -> DoctorCheck {
    let Plan { name, fix, run } = plan;
    let (sender, receiver) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name(format!("doctor-{name}"))
        .spawn(move || {
            let _ = sender.send(run());
        });
    if let Err(error) = spawned {
        return DoctorCheck {
            name: name.to_string(),
            ok: false,
            detail: format!("cannot start the check: {error}; fix: {fix}"),
        };
    }
    match receiver.recv_timeout(timeout) {
        Ok((ok, detail)) => {
            let detail = if !ok && !detail.contains("fix:") {
                format!("{detail}; fix: {fix}")
            } else {
                detail
            };
            DoctorCheck {
                name: name.to_string(),
                ok,
                detail,
            }
        }
        Err(mpsc::RecvTimeoutError::Timeout) => DoctorCheck {
            name: name.to_string(),
            ok: false,
            detail: format!("timed out after {} ms; fix: {fix}", timeout.as_millis()),
        },
        Err(mpsc::RecvTimeoutError::Disconnected) => DoctorCheck {
            name: name.to_string(),
            ok: false,
            detail: format!("the check panicked; fix: {fix}"),
        },
    }
}

// ---------------------------------------------------------------------------
// helper
// ---------------------------------------------------------------------------

fn helper_check(home: &Path, options: &DoctorOptions) -> (bool, String) {
    let _ = home;
    let helper = options
        .helper_program
        .clone()
        .or_else(|| Some(crate::supervisor::default_helper_program(None)));
    let Some(helper) = helper else {
        return (
            false,
            "no `sysemble-vm` helper found; looked at SYSEMBLE_VM_HELPER, next to the runtime, \
             ../Helpers and PATH"
                .to_string(),
        );
    };
    let metadata = match std::fs::metadata(&helper) {
        Ok(metadata) => metadata,
        Err(error) => {
            return (
                false,
                format!("{} is not accessible: {error}", helper.display()),
            )
        }
    };
    if !metadata.is_file() {
        return (false, format!("{} is not a file", helper.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return (false, format!("{} is not executable", helper.display()));
        }
    }
    let probed = options.helper_probe.probe(&helper);
    // The Linux helper checks KVM and the programs it needs, and its reason
    // names what is missing, also what only some workspaces need (passt).
    // Entitlements are a macOS matter.
    #[cfg(target_os = "linux")]
    if let Ok(report) = &probed {
        let said = match report.reason.as_str() {
            "" if report.supported => "supported",
            "" => "this host is not supported",
            reason => reason,
        };
        let origin = if options.helper_from_development_override {
            " (using the SYSEMBLE_VM_HELPER development override)"
        } else {
            ""
        };
        return (
            report.supported,
            format!("{}: {said}{origin}", helper.display()),
        );
    }
    match probed {
        Ok(report) if report.entitled && report.supported => (
            true,
            format!(
                "{}: virtualization entitlement present, Virtualization.framework supported{}",
                helper.display(),
                if report.reason.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", report.reason)
                }
            ) + if options.helper_from_development_override {
                " (using the SYSEMBLE_VM_HELPER development override)"
            } else {
                ""
            },
        ),
        Ok(report) => (
            false,
            format!(
                "{}: entitled={}, supported={}{}",
                helper.display(),
                report.entitled,
                report.supported,
                if report.reason.is_empty() {
                    String::new()
                } else {
                    format!(": {}", report.reason)
                }
            ),
        ),
        Err(error) => (
            false,
            format!("`{} probe --json` failed: {error}", helper.display()),
        ),
    }
}

/// Production probe: run `probe --json` with a bounded wait.
pub struct RealHelperProbe;

impl HelperProbe for RealHelperProbe {
    fn probe(&self, helper: &Path) -> Result<HelperProbeReport, String> {
        let mut command = Command::new(helper);
        command.args(["probe", "--json"]);
        let output = run_command_with_timeout(command, HELPER_PROBE_TIMEOUT)?;
        if !output.status.success() {
            return Err(format!(
                "exited {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let value: Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("did not print JSON: {error}"))?;
        Ok(HelperProbeReport {
            entitled: value
                .get("entitled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            supported: value
                .get("supported")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            reason: value
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }
}

/// The programs of the host that the helper starts machines with, as it says
/// itself. A helper that needs none (macOS) names none; `None` when it does
/// not answer.
pub(crate) fn host_programs(helper: &Path) -> Option<Vec<PathBuf>> {
    let mut command = Command::new(helper);
    command.args(["probe", "--json"]);
    let output = run_command_with_timeout(command, HELPER_PROBE_TIMEOUT).ok()?;
    let value: Value = serde_json::from_slice(&output.stdout).ok()?;
    let path = |name: &str| Some(PathBuf::from(value.get(name)?.get("path")?.as_str()?));
    Some(
        ["qemu", "virtiofsd", "passt"]
            .into_iter()
            .filter_map(path)
            .collect(),
    )
}

fn run_command_with_timeout(
    mut command: Command,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start: {error}"))?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child
                    .wait_with_output()
                    .map_err(|error| format!("cannot read output: {error}"));
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out after {} ms", timeout.as_millis()));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("cannot wait: {error}"));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// base image
// ---------------------------------------------------------------------------

fn base_image_check(
    home: &Path,
    options: &DoctorOptions,
    supervisor: Option<&Arc<Supervisor>>,
) -> (bool, String) {
    if options.image_root.is_none() {
        if let Some(supervisor) = supervisor {
            return match supervisor.resolve_image_with_origin(None) {
                Ok((image, development_override)) => match validate_image_dir(&image.dir) {
                    Ok(mut detail) => {
                        if development_override {
                            detail.push_str(
                                " (using the SYSEMBLE_VM_IMAGE_DIR development override)",
                            );
                        }
                        (true, detail)
                    }
                    Err(error) => (false, error),
                },
                Err(error) => (
                    false,
                    format!("cannot resolve the default base image: {error}"),
                ),
            };
        }
    }
    if options.image_root.is_none() {
        return match crate::supervisor::resolve_default_image(home) {
            Ok(resolved) => match validate_image_dir(&resolved.image.dir) {
                Ok(mut detail) => {
                    if resolved.development_override {
                        detail.push_str(" (using the SYSEMBLE_VM_IMAGE_DIR development override)");
                    }
                    (true, detail)
                }
                Err(error) => (false, error),
            },
            Err(error) => (
                false,
                format!("cannot resolve the default base image: {error}"),
            ),
        };
    }
    let roots = image_roots(home, options);
    if roots.is_empty() {
        return (
            false,
            "no image root found; looked under $SYSEMBLE_HOME/images and the runtime search paths"
                .to_string(),
        );
    }
    let mut first_error: Option<String> = None;
    for root in &roots {
        let candidates = image_candidates(root);
        for dir in candidates {
            match validate_image_dir(&dir) {
                Ok(detail) => return (true, detail),
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(format!("{}: {error}", dir.display()));
                    }
                }
            }
        }
    }
    (
        false,
        first_error.unwrap_or_else(|| {
            format!(
                "no image directory with sysemble-vm.json under {}",
                roots
                    .iter()
                    .map(|root| root.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }),
    )
}

fn image_roots(home: &Path, options: &DoctorOptions) -> Vec<PathBuf> {
    if let Some(root) = &options.image_root {
        return vec![root.clone()];
    }
    let mut roots = Vec::new();
    roots.push(home.join("images"));
    roots.retain(|root| root.exists());
    roots.dedup();
    roots
}

fn image_candidates(root: &Path) -> Vec<PathBuf> {
    if root.join(sysemble_env::MANIFEST_FILE).is_file() {
        return vec![root.to_path_buf()];
    }
    let mut candidates = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && path.join(sysemble_env::MANIFEST_FILE).is_file() {
                candidates.push(path);
            }
        }
    }
    candidates.sort();
    candidates
}

fn validate_image_dir(dir: &Path) -> Result<String, String> {
    let manifest_path = dir.join(sysemble_env::MANIFEST_FILE);
    let text = std::fs::read_to_string(&manifest_path)
        .map_err(|error| format!("cannot read {}: {error}", manifest_path.display()))?;
    let manifest: sysemble_env::ImageManifest = serde_json::from_str(&text)
        .map_err(|error| format!("cannot parse {}: {error}", manifest_path.display()))?;
    for name in sysemble_env::REQUIRED_IMAGE_FILES {
        let path = dir.join(name);
        if !path.is_file() {
            return Err(format!("missing required file `{}`", path.display()));
        }
    }
    let Some(disk) = manifest.disk.as_ref() else {
        return Err(format!("{} has no `disk` section", manifest_path.display()));
    };
    let disk_path = dir.join("disk.img");
    let actual = std::fs::metadata(&disk_path)
        .map_err(|error| format!("cannot stat {}: {error}", disk_path.display()))?
        .len();
    if actual != disk.size_bytes {
        return Err(format!(
            "disk.img is {actual} bytes but the manifest says {} bytes",
            disk.size_bytes
        ));
    }
    Ok(format!(
        "{} at {} (disk {} bytes)",
        if manifest.image_ref.is_empty() {
            "image"
        } else {
            &manifest.image_ref
        },
        dir.display(),
        actual
    ))
}

// ---------------------------------------------------------------------------
// sysemble-guest
// ---------------------------------------------------------------------------

fn guest_tool_check(options: &DoctorOptions) -> (bool, String) {
    let candidates = guest_tool_candidates(options);
    for candidate in &candidates {
        if candidate.is_file() {
            return (true, format!("found {}", candidate.display()));
        }
    }
    let looked = candidates
        .iter()
        .map(|candidate| candidate.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    (
        false,
        format!(
            "sysemble-guest not found; checkpoints and diffs are unavailable. Looked at {looked}"
        ),
    )
}

fn guest_tool_candidates(options: &DoctorOptions) -> Vec<PathBuf> {
    if let Some(tool) = &options.guest_tool {
        return vec![tool.clone()];
    }
    let mut candidates = Vec::new();
    if let Some(tool) = std::env::var_os("SYSEMBLE_GUEST_TOOL") {
        candidates.push(PathBuf::from(tool));
    }
    if let Ok(executable) = std::env::current_exe() {
        candidates.push(
            executable
                .parent()
                .unwrap_or(Path::new("."))
                .join("../Resources/sysemble-guest"),
        );
    }
    candidates.push(
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(crate::supervisor::built_guest_tool()),
    );
    candidates
}

// ---------------------------------------------------------------------------
// root, disk, permissions
// ---------------------------------------------------------------------------

fn root_check(home: &Path, options: &DoctorOptions) -> (bool, String) {
    if !home.is_dir() {
        return (
            false,
            format!("{} does not exist or is not a directory", home.display()),
        );
    }
    if !options.system.writable(home) {
        return (false, format!("{} is not writable", home.display()));
    }
    (true, format!("{} is writable", home.display()))
}

fn disk_check(home: &Path, options: &DoctorOptions) -> (bool, String) {
    let (ok, detail) = free_space_check(home, options);
    // Whether a checkpoint costs a whole disk depends on the file system here.
    #[cfg(target_os = "linux")]
    let detail = match options.system.shares_blocks(home) {
        Ok(true) => format!("{detail}; a checkpoint shares its blocks with the workspace's disk"),
        Ok(false) => format!(
            "{detail}; this file system cannot share blocks between files, so every checkpoint \
             is a full copy of the workspace's disk (Btrfs, and XFS with reflink, can)"
        ),
        Err(error) => format!(
            "{detail}; cannot tell whether a checkpoint shares its blocks with the workspace's \
             disk or is a full copy: {error}"
        ),
    };
    (ok, detail)
}

fn free_space_check(home: &Path, options: &DoctorOptions) -> (bool, String) {
    match options.system.free_bytes(home) {
        Ok(bytes) => {
            let gib = bytes as f64 / 1024.0 / 1024.0 / 1024.0;
            if bytes >= MIN_FREE_BYTES {
                (true, format!("{gib:.1} GiB free (minimum 10 GiB)"))
            } else {
                (
                    false,
                    format!("only {gib:.1} GiB free; the runtime needs at least 10 GiB"),
                )
            }
        }
        Err(error) => (
            false,
            format!("cannot read free space for {}: {error}", home.display()),
        ),
    }
}

fn permissions_check(home: &Path) -> (bool, String) {
    let layout = HomeLayout::new(home);
    let socket = layout.socket_path();
    let normal = layout.run_dir().join("api.sock");
    permissions_check_paths(home, &socket, socket != normal)
}

fn permissions_check_paths(home: &Path, socket: &Path, short_socket: bool) -> (bool, String) {
    let mut problems = Vec::new();
    let run = home.join("run");
    match std::fs::metadata(&run) {
        Ok(metadata) => {
            if !metadata.is_dir() {
                problems.push(format!("{} is not a directory", run.display()));
            } else if metadata.permissions().mode() & 0o777 != 0o700 {
                problems.push(format!(
                    "{} has mode {:04o}, expected 0700",
                    run.display(),
                    metadata.permissions().mode() & 0o777
                ));
            }
        }
        Err(error) => problems.push(format!("{}: {error}", run.display())),
    }
    match std::fs::metadata(socket) {
        Ok(metadata) => {
            let mode = metadata.permissions().mode() & 0o777;
            if mode != 0o600 {
                problems.push(format!(
                    "{} has mode {mode:04o}, expected 0600",
                    socket.display()
                ));
            }
        }
        Err(error) => problems.push(format!("{}: {error}", socket.display())),
    }
    let keys = home.join("keys");
    if let Ok(entries) = std::fs::read_dir(&keys) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".pub") || !path.is_file() {
                continue;
            }
            if let Ok(metadata) = std::fs::metadata(&path) {
                let mode = metadata.permissions().mode() & 0o777;
                if mode != 0o600 {
                    problems.push(format!(
                        "private key {} has mode {mode:04o}, expected 0600",
                        path.display()
                    ));
                }
            }
        }
    }
    if problems.is_empty() {
        let reason = if short_socket {
            " (short path because the home path is too long for a unix socket)"
        } else {
            ""
        };
        (
            true,
            format!(
                "run/ is 0700, the API socket {} is 0600 and private keys are 0600{reason}",
                socket.display()
            ),
        )
    } else {
        (false, problems.join("; "))
    }
}

// ---------------------------------------------------------------------------
// host programs / network
// ---------------------------------------------------------------------------

fn programs_check(options: &DoctorOptions) -> (bool, String) {
    let mut required = vec!["ssh", "ssh-keygen"];
    if cfg!(target_os = "macos") {
        required.push("caffeinate");
    }
    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|program| !options.system.program(program))
        .collect();
    let (ok, detail) = if missing.is_empty() {
        (true, format!("found {}", required.join(", ")))
    } else {
        (false, format!("missing: {}", missing.join(", ")))
    };
    if cfg!(target_os = "linux") && !options.system.program("systemd-inhibit") {
        return (
            ok,
            format!(
                "{detail}; systemd-inhibit was not found, so the host may go to sleep while \
                 commands or jobs are running"
            ),
        );
    }
    (ok, detail)
}

fn network_check(options: &DoctorOptions) -> (bool, String) {
    match options.system.network() {
        Ok(network) => (true, format!("guest subnet {network}")),
        // macOS has no bridge until the first VM runs; this is a normal fresh
        // host, so it passes with the fallback documented (K15).
        Err(error) => (
            true,
            format!(
                "{error}; using the default guest network {}",
                sysemble_env::DEFAULT_GUEST_NETWORK
            ),
        ),
    }
}

// ---------------------------------------------------------------------------
// workspace consistency
// ---------------------------------------------------------------------------

fn workspaces_check(home: &Path) -> (bool, String) {
    let mut problems = Vec::new();
    let workspaces = home.join("workspaces");
    let mut names = BTreeSet::new();
    if let Ok(entries) = std::fs::read_dir(&workspaces) {
        for entry in entries.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            names.insert(name.clone());
            let paths = WorkspacePaths::new(home, &name);
            match paths.read_record() {
                None => problems.push(format!("workspace `{name}` has no workspace.json")),
                Some(record) => {
                    let state = paths.read_state();
                    if claims_running(&record, &state) {
                        let pid = if state.pid > 0 {
                            state.pid
                        } else {
                            record.helper.as_ref().map(|helper| helper.pid).unwrap_or(0)
                        };
                        let boot_ok = record.helper.as_ref().is_none_or(|helper| {
                            state.boot_id.is_empty() || helper.boot_id == state.boot_id
                        });
                        let alive = pid > 0 && sysemble_env::alive(pid);
                        // If `ps` cannot be read, staying conservative about a
                        // live pid is better than reporting a healthy runtime
                        // as broken.
                        let command_ok = alive
                            && sysemble_env::command_line(pid)
                                .is_none_or(|line| line.contains(&name));
                        if !boot_ok || !command_ok {
                            problems.push(format!(
                                "workspace `{name}` claims to be running but helper pid {pid} is \
                                 not alive for this workspace"
                            ));
                        }
                    }
                }
            }
        }
    }

    let leases = home.join("net").join("leases.json");
    if let Ok(text) = std::fs::read_to_string(&leases) {
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            if let Some(map) = value.get("leases").and_then(Value::as_object) {
                for id in map.keys() {
                    if !names.contains(id) {
                        problems.push(format!("address lease for missing workspace `{id}`"));
                    }
                }
            }
        } else {
            problems.push(format!("cannot parse {}", leases.display()));
        }
    }

    let runners = home.join("runners");
    let mut runner_count = 0;
    if let Ok(entries) = std::fs::read_dir(&runners) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            runner_count += 1;
            let name = entry.file_name().to_string_lossy().into_owned();
            let state: HelperStateRecord = crate::supervisor::read_json(&path.join("state.json"))
                .ok()
                .flatten()
                .and_then(|value| serde_json::from_value(value).ok())
                .unwrap_or_default();
            let live = state.pid > 0
                && sysemble_env::alive(state.pid)
                && matches!(state.state.as_str(), "running" | "starting");
            if !live {
                problems.push(format!("runner `{name}` has no live helper"));
            }
        }
    }

    if problems.is_empty() {
        (
            true,
            format!(
                "{} workspace(s), {} runner(s), leases and helper processes are consistent",
                names.len(),
                runner_count
            ),
        )
    } else {
        (false, problems.join("; "))
    }
}

fn claims_running(record: &WorkspaceRecord, state: &HelperStateRecord) -> bool {
    matches!(
        record.state.as_str(),
        "ready" | "stopping" | "checkpointing" | "starting"
    ) || matches!(state.state.as_str(), "running" | "starting")
}

// ---------------------------------------------------------------------------
// budget
// ---------------------------------------------------------------------------

fn budget_check(supervisor: &Option<Arc<Supervisor>>, options: &DoctorOptions) -> (bool, String) {
    let (count, memory) = match supervisor {
        Some(supervisor) => {
            let envs = supervisor.list().envs;
            let active: Vec<&sysemble_api::EnvListItem> = envs
                .iter()
                .filter(|item| {
                    matches!(
                        item.state,
                        sysemble_api::EnvState::Creating
                            | sysemble_api::EnvState::Starting
                            | sysemble_api::EnvState::Ready
                            | sysemble_api::EnvState::Stopping
                            | sysemble_api::EnvState::Checkpointing
                    )
                })
                .collect();
            (
                active.len(),
                active.iter().map(|item| item.memory_mb).sum::<u64>(),
            )
        }
        None => (0, 0),
    };
    (
        true,
        format!(
            "active workspaces {count}/{}; memory {memory}/{} MiB",
            options.budget.max_count, options.budget.max_memory_mb
        ),
    )
}

// ---------------------------------------------------------------------------
// operation log
// ---------------------------------------------------------------------------

fn oplog_check(home: &Path, options: &DoctorOptions) -> (bool, String) {
    let dir = home.join("oplog");
    if !dir.is_dir() {
        return (true, "no operation records yet".to_string());
    }
    let mut files: Vec<PathBuf> = match std::fs::read_dir(&dir) {
        Ok(entries) => entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(is_month_file)
            })
            .collect(),
        Err(error) => return (false, format!("cannot read {}: {error}", dir.display())),
    };
    files.sort();
    let Some(latest) = files.last() else {
        return (true, "no operation records yet".to_string());
    };
    let size = std::fs::metadata(latest)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if size > options.oplog_tail_threshold {
        match verify_tail(latest, options.oplog_tail_lines) {
            Ok(checked) => (
                true,
                format!(
                    "checked the last {checked} line(s) of {} ({} bytes; full chain with \
                     `sysemble history verify`)",
                    latest.display(),
                    size
                ),
            ),
            Err(error) => (
                false,
                format!("tail check of {} failed: {error}", latest.display()),
            ),
        }
    } else {
        match Oplog::open(&dir) {
            Ok(oplog) => match oplog.verify() {
                Ok(report) if report.ok => (
                    true,
                    format!(
                        "whole chain verified: {} line(s) in {} file(s)",
                        report.lines, report.files
                    ),
                ),
                Ok(report) => (
                    false,
                    match report.first_break {
                        Some(first) => format!(
                            "chain breaks at {}:{}: {}",
                            first.file, first.line, first.reason
                        ),
                        None => "chain verification failed".to_string(),
                    },
                ),
                Err(error) => (false, format!("cannot verify the operation log: {error}")),
            },
            Err(error) => (false, format!("cannot open the operation log: {error}")),
        }
    }
}

fn is_month_file(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 13
        && bytes[4] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && name.ends_with(".jsonl")
}

fn verify_tail(path: &Path, wanted: usize) -> Result<usize, String> {
    let mut file = std::fs::File::open(path).map_err(|error| format!("cannot open: {error}"))?;
    let size = file
        .metadata()
        .map_err(|error| format!("cannot stat: {error}"))?
        .len();
    let window = 512 * 1024_u64;
    let start = size.saturating_sub(window);
    file.seek(SeekFrom::Start(start))
        .map_err(|error| format!("cannot seek: {error}"))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read: {error}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0); // first line may be cut
    }
    let lines: Vec<&str> = lines
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let start = lines.len().saturating_sub(wanted);
    let lines = &lines[start..];
    if lines.is_empty() {
        return Ok(0);
    }
    let mut previous: Option<String> = None;
    for (index, line) in lines.iter().enumerate() {
        let map: std::collections::BTreeMap<String, Value> = serde_json::from_str(line)
            .map_err(|error| format!("line {} is not JSON: {error}", start + index + 1))?;
        let recorded = map
            .get("hash")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("line {} has no hash", start + index + 1))?;
        let prev = map
            .get("prev")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("line {} has no prev", start + index + 1))?;
        let mut body = map.clone();
        body.remove("hash");
        let canonical = serde_json::to_string(&body)
            .map_err(|error| format!("cannot encode line {}: {error}", start + index + 1))?;
        let computed = sha256_hex(canonical.as_bytes());
        if computed != recorded {
            return Err(format!("line {} hash mismatch", start + index + 1));
        }
        if let Some(previous) = &previous {
            if prev != previous {
                return Err(format!("line {} prev mismatch", start + index + 1));
            }
        }
        previous = Some(recorded.to_string());
    }
    Ok(lines.len())
}

// ---------------------------------------------------------------------------
// real SystemProbe
// ---------------------------------------------------------------------------

pub struct RealSystemProbe;

impl SystemProbe for RealSystemProbe {
    fn program(&self, name: &str) -> bool {
        let Some(path) = std::env::var_os("PATH") else {
            return false;
        };
        for directory in std::env::split_paths(&path) {
            let candidate = directory.join(name);
            if is_executable(&candidate) {
                return true;
            }
        }
        false
    }

    fn network(&self) -> Result<String, String> {
        if cfg!(target_os = "linux") {
            return Ok(sysemble_env::DEFAULT_GUEST_NETWORK.to_string());
        }
        let output = std::process::Command::new("ifconfig")
            .output()
            .map_err(|error| format!("cannot run ifconfig: {error}"))?;
        if !output.status.success() {
            return Err("ifconfig did not succeed".to_string());
        }
        let text = String::from_utf8_lossy(&output.stdout);
        sysemble_env::guest_network_from_ifconfig(&text)
            .map(|network| format!("{}/{}", network.network(), network.prefix()))
            .ok_or_else(|| "could not read the Virtualization.framework bridge network".to_string())
    }

    fn free_bytes(&self, path: &Path) -> Result<u64, String> {
        free_bytes(path).map_err(|error| error.to_string())
    }

    #[cfg(target_os = "linux")]
    fn shares_blocks(&self, path: &Path) -> Result<bool, String> {
        shares_blocks(path).map_err(|error| error.to_string())
    }

    fn writable(&self, path: &Path) -> bool {
        writable(path)
    }
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.is_file()
            && std::fs::metadata(path)
                .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

#[cfg(unix)]
fn writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: the pointer comes from a live CString.
    unsafe { libc::access(c_path.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn writable(_path: &Path) -> bool {
    false
}

/// Try `FICLONE` between two files that never get a name, so nothing is left
/// behind. They stay empty: a file system refuses the request before it looks
/// at the length if it cannot do it, and there is nothing to write out first.
#[cfg(target_os = "linux")]
fn shares_blocks(directory: &Path) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let unnamed = || {
        std::fs::File::options()
            .read(true)
            .write(true)
            .custom_flags(libc::O_TMPFILE)
            .mode(0o600)
            .open(directory)
    };
    let (source, clone) = (unnamed()?, unnamed()?);
    // SAFETY: both descriptors are open; the argument is a descriptor.
    if unsafe { libc::ioctl(clone.as_raw_fd(), libc::FICLONE, source.as_raw_fd()) } == 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::EOPNOTSUPP | libc::EXDEV | libc::EINVAL | libc::ENOTTY) => Ok(false),
        _ => Err(error),
    }
}

#[cfg(unix)]
fn free_bytes(path: &Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let mut target = path.to_path_buf();
    while !target.exists() {
        match target.parent() {
            Some(parent) if parent != target => target = parent.to_path_buf(),
            _ => break,
        }
    }
    let c_path = CString::new(target.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has a NUL"))?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a live C string and `stat` is a valid out-parameter.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((stat.f_bavail as u128 * stat.f_frsize as u128)
        .try_into()
        .unwrap_or(u64::MAX))
}

#[cfg(not(unix))]
fn free_bytes(_path: &Path) -> std::io::Result<u64> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "disk checks require Unix",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::supervisor::SupervisorConfig;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let path = PathBuf::from("/tmp").join(format!(
                "sysemble-doctor-{}-{}-{tag}",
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

    fn write_file(path: &Path, bytes: &[u8], mode: u32) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn write_dir(path: &Path, mode: u32) {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[derive(Default, Clone)]
    struct FakeSystem {
        programs: BTreeMap<String, bool>,
        network: Option<String>,
        free: u64,
        writable: bool,
        #[cfg(target_os = "linux")]
        shares_blocks: Option<bool>,
    }

    impl SystemProbe for FakeSystem {
        fn program(&self, name: &str) -> bool {
            self.programs.get(name).copied().unwrap_or(false)
        }
        fn network(&self) -> Result<String, String> {
            self.network
                .clone()
                .ok_or_else(|| "no bridge detected".to_string())
        }
        fn free_bytes(&self, _path: &Path) -> Result<u64, String> {
            Ok(self.free)
        }
        fn writable(&self, _path: &Path) -> bool {
            self.writable
        }
        #[cfg(target_os = "linux")]
        fn shares_blocks(&self, _path: &Path) -> Result<bool, String> {
            self.shares_blocks
                .ok_or_else(|| "it could not be tried".to_string())
        }
    }

    struct FakeHelper {
        report: Result<HelperProbeReport, String>,
        delay: Duration,
    }

    impl HelperProbe for FakeHelper {
        fn probe(&self, _helper: &Path) -> Result<HelperProbeReport, String> {
            if !self.delay.is_zero() {
                std::thread::sleep(self.delay);
            }
            self.report.clone()
        }
    }

    struct Baseline {
        home: TempDir,
        helper: PathBuf,
        images: PathBuf,
        guest: PathBuf,
        system: FakeSystem,
    }

    fn default_image_dir() -> String {
        crate::DEFAULT_IMAGE_REF.replace(':', "-")
    }

    fn default_image_manifest() -> Vec<u8> {
        let (name, version) = crate::DEFAULT_IMAGE_REF
            .split_once(':')
            .expect("DEFAULT_IMAGE_REF has name:version");
        format!(
            r#"{{"schema":1,"name":"{name}","version":"{version}","ref":"{}","disk":{{"path":"disk.img","sha256":"abc","size_bytes":4}},"dev":{{"modes":["env"],"ssh":{{"port":22,"user":"dev"}}}}}}"#,
            crate::DEFAULT_IMAGE_REF
        )
        .into_bytes()
    }

    fn baseline() -> Baseline {
        let home = TempDir::new("baseline");
        let root = home.path();
        write_dir(&root.join("run"), 0o700);
        write_file(&HomeLayout::new(root).socket_path(), b"socket", 0o600);
        write_dir(&root.join("workspaces"), 0o700);
        write_dir(&root.join("net"), 0o700);
        let helper = root.join("sysemble-vm");
        write_file(&helper, b"#!/bin/sh\n", 0o755);
        let images = root.join("images");
        let image = images.join(default_image_dir());
        write_dir(&image, 0o700);
        write_file(&image.join("vmlinuz"), b"kernel", 0o644);
        write_file(&image.join("initrd.img"), b"initrd", 0o644);
        write_file(&image.join("disk.img"), b"disk", 0o644);
        write_file(
            &image.join("sysemble-vm.json"),
            &default_image_manifest(),
            0o644,
        );
        let guest = root.join("sysemble-guest");
        write_file(&guest, b"#!/bin/sh\n", 0o755);
        write_dir(&root.join("oplog"), 0o700);
        let system = healthy_system();
        Baseline {
            home,
            helper,
            images,
            guest,
            system,
        }
    }

    fn healthy_system() -> FakeSystem {
        let mut programs = BTreeMap::new();
        for name in ["ssh", "ssh-keygen", "caffeinate", "systemd-inhibit"] {
            programs.insert(name.to_string(), true);
        }
        FakeSystem {
            programs,
            network: Some("192.168.64.0/24".to_string()),
            free: 20 * 1024 * 1024 * 1024,
            writable: true,
            #[cfg(target_os = "linux")]
            shares_blocks: Some(true),
        }
    }

    fn options(base: &Baseline) -> DoctorOptions {
        DoctorOptions {
            helper_program: Some(base.helper.clone()),
            helper_from_development_override: false,
            image_root: Some(base.images.clone()),
            guest_tool: Some(base.guest.clone()),
            budget: BudgetLimits {
                max_count: 4,
                max_memory_mb: 16_384,
            },
            helper_probe: Arc::new(FakeHelper {
                report: Ok(HelperProbeReport {
                    entitled: true,
                    supported: true,
                    reason: "ok".to_string(),
                }),
                delay: Duration::ZERO,
            }),
            system: Arc::new(base.system.clone()),
            check_timeout: Duration::from_millis(800),
            oplog_tail_threshold: OPLOG_TAIL_THRESHOLD,
            oplog_tail_lines: OPLOG_TAIL_LINES,
            for_the_user: false,
        }
    }

    fn check<'a>(result: &'a DoctorResult, name: &str) -> &'a DoctorCheck {
        result
            .checks
            .iter()
            .find(|check| check.name == name)
            .unwrap_or_else(|| panic!("missing check {name}"))
    }

    #[derive(Clone, PartialEq, Eq, Debug)]
    enum Entry {
        File { mode: u32, bytes: Vec<u8> },
        Dir { mode: u32 },
        Symlink,
    }

    fn snapshot(root: &Path) -> BTreeMap<String, Entry> {
        let mut map = BTreeMap::new();
        fn walk(root: &Path, path: &Path, map: &mut BTreeMap<String, Entry>) {
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let metadata = fs::symlink_metadata(path).unwrap();
            let mode = metadata.permissions().mode() & 0o777;
            if metadata.file_type().is_symlink() {
                map.insert(relative, Entry::Symlink);
            } else if metadata.is_dir() {
                map.insert(relative, Entry::Dir { mode });
                for entry in fs::read_dir(path).unwrap().flatten() {
                    walk(root, &entry.path(), map);
                }
            } else {
                map.insert(
                    relative,
                    Entry::File {
                        mode,
                        bytes: fs::read(path).unwrap(),
                    },
                );
            }
        }
        walk(root, root, &mut map);
        map
    }

    #[test]
    fn what_verdicts_took_is_counted_without_touching_it() {
        let base = baseline();
        let stored = base.home.path().join("artifacts/sha256");
        // Nothing there, and looking does not create it.
        let result = run(base.home.path(), None, options(&base));
        let said = check(&result, "runtime-artifacts");
        assert!(said.ok);
        assert!(said.detail.starts_with("0 file(s)"), "{}", said.detail);
        assert!(!base.home.path().join("artifacts").exists());
        std::fs::create_dir_all(&stored).unwrap();
        std::fs::write(stored.join("aa"), [1u8; 300]).unwrap();
        std::fs::write(stored.join("bb"), [2u8; 700]).unwrap();
        let result = run(base.home.path(), None, options(&base));
        let said = check(&result, "runtime-artifacts");
        assert!(said.ok);
        assert!(
            said.detail
                .starts_with("2 file(s) taken as verdict inputs, 1000 bytes"),
            "{}",
            said.detail
        );
    }

    #[test]
    fn every_check_passes_on_a_healthy_layout() {
        let base = baseline();
        let result = run(base.home.path(), None, options(&base));
        assert_eq!(result.checks.len(), 13, "{:?}", result.checks);
        for check in &result.checks {
            assert!(check.ok, "{} failed: {}", check.name, check.detail);
            assert!(check.name.starts_with("runtime-"));
            assert!(!check.name.contains(' '));
        }
        assert!(check(&result, "runtime-budget").detail.contains('/'));
    }

    #[test]
    fn each_failing_check_reports_what_to_fix() {
        // One failing case per check. The budget check is informational and has
        // no failure mode (contract M1-14).
        type Fail = Box<dyn Fn(&Baseline, &mut DoctorOptions)>;
        let cases: Vec<(&str, Fail)> = vec![
            (
                "runtime-helper",
                Box::new(|base, opts| {
                    opts.helper_program = Some(base.home.path().join("missing-helper"));
                }),
            ),
            (
                "runtime-base-image",
                Box::new(|base, _| {
                    let _ =
                        fs::remove_file(base.images.join(default_image_dir()).join("initrd.img"));
                }),
            ),
            (
                "runtime-guest-tool",
                Box::new(|base, opts| {
                    opts.guest_tool = Some(base.home.path().join("missing-guest"));
                }),
            ),
            (
                "runtime-root",
                Box::new(|_base, opts| {
                    let mut system = healthy_system();
                    system.writable = false;
                    opts.system = Arc::new(system);
                }),
            ),
            (
                "runtime-disk-space",
                Box::new(|_base, opts| {
                    let mut system = healthy_system();
                    system.free = 1024 * 1024;
                    opts.system = Arc::new(system);
                }),
            ),
            (
                "runtime-permissions",
                Box::new(|base, _| {
                    fs::set_permissions(
                        HomeLayout::new(base.home.path()).socket_path(),
                        fs::Permissions::from_mode(0o644),
                    )
                    .unwrap();
                }),
            ),
            (
                "runtime-host-programs",
                Box::new(|_base, opts| {
                    let mut system = healthy_system();
                    system.programs.insert("ssh".to_string(), false);
                    opts.system = Arc::new(system);
                }),
            ),
            (
                "runtime-workspaces",
                Box::new(|base, _| {
                    fs::create_dir_all(base.home.path().join("workspaces/orphan")).unwrap();
                }),
            ),
            (
                "runtime-oplog",
                Box::new(|base, _| {
                    let mut file =
                        fs::File::create(base.home.path().join("oplog/2026-12.jsonl")).unwrap();
                    writeln!(file, "not a record").unwrap();
                }),
            ),
        ];
        for (name, fail) in cases {
            let base = baseline();
            let mut opts = options(&base);
            fail(&base, &mut opts);
            let result = run(base.home.path(), None, opts);
            let found = check(&result, name);
            assert!(!found.ok, "check {name} should fail: {found:?}");
            assert!(
                found.detail.contains("fix:"),
                "check {name} must explain the fix: {}",
                found.detail
            );
        }
    }

    #[test]
    fn the_guest_tool_is_looked_for_where_the_script_builds_it_for_this_host() {
        let looked = guest_tool_candidates(&DoctorOptions::default());
        let built = looked.last().expect("a development path");
        assert!(
            built.ends_with(crate::supervisor::built_guest_tool()),
            "{looked:?}"
        );
        assert!(built.is_absolute(), "{looked:?}");

        let base = baseline();
        let mut opts = options(&base);
        opts.guest_tool = Some(base.home.path().join("missing-guest"));
        let result = run(base.home.path(), None, opts);
        let tool = check(&result, "runtime-guest-tool");
        assert!(
            tool.detail.contains(crate::supervisor::BUILD_GUEST_TOOL),
            "{}",
            tool.detail
        );
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn helper_detail_mentions_entitlement_and_support() {
        let base = baseline();
        let mut opts = options(&base);
        opts.helper_probe = Arc::new(FakeHelper {
            report: Ok(HelperProbeReport {
                entitled: false,
                supported: true,
                reason: "no entitlement".to_string(),
            }),
            delay: Duration::ZERO,
        });
        let result = run(base.home.path(), None, opts);
        let helper = check(&result, "runtime-helper");
        assert!(!helper.ok);
        assert!(
            helper.detail.contains("entitled=false"),
            "{}",
            helper.detail
        );
        assert!(helper.detail.contains("no entitlement"));
        assert!(helper.detail.contains("fix:"));
    }

    /// `runtime-helper` when the Linux helper answers this.
    #[cfg(target_os = "linux")]
    fn helper_says(supported: bool, reason: &str) -> DoctorCheck {
        let base = baseline();
        let mut opts = options(&base);
        opts.helper_probe = Arc::new(FakeHelper {
            report: Ok(HelperProbeReport {
                entitled: true,
                supported,
                reason: reason.to_string(),
            }),
            delay: Duration::ZERO,
        });
        check(&run(base.home.path(), None, opts), "runtime-helper").clone()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_the_linux_helper_misses_is_said_in_its_own_words() {
        let missing = "cannot open /dev/kvm: Permission denied (os error 13); this user needs \
                       access to it. virtiofsd was not found.";
        let helper = helper_says(false, missing);
        assert!(!helper.ok);
        assert!(helper.detail.contains(missing), "{}", helper.detail);
        assert!(
            helper.detail.contains("fix: install the programs"),
            "{}",
            helper.detail
        );
        let silent = helper_says(false, "");
        assert!(!silent.ok);
        assert!(silent.detail.contains("not supported"), "{}", silent.detail);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_passt_is_said_but_is_no_failure() {
        let reason = "ok: KVM, QEMU and virtiofsd are usable. passt was not found. Only \
                      workspaces that may reach the network need it.";
        let helper = helper_says(true, reason);
        assert!(helper.ok, "{}", helper.detail);
        assert!(helper.detail.ends_with(reason), "{}", helper.detail);
        assert!(helper_says(true, "").ok);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn whether_checkpoints_are_full_copies_is_said_and_is_no_failure() {
        for (shares, said) in [
            (Some(true), "shares its blocks"),
            (Some(false), "every checkpoint is a full copy"),
            (None, "cannot tell whether"),
        ] {
            let base = baseline();
            let mut opts = options(&base);
            let mut system = healthy_system();
            system.shares_blocks = shares;
            opts.system = Arc::new(system.clone());
            let result = run(base.home.path(), None, opts);
            let disk = check(&result, "runtime-disk-space");
            assert!(disk.ok, "{}", disk.detail);
            assert!(disk.detail.contains("GiB free"), "{}", disk.detail);
            assert!(disk.detail.contains(said), "{}", disk.detail);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_systemd_inhibit_is_a_note() {
        let base = baseline();
        let mut opts = options(&base);
        let mut system = healthy_system();
        system.programs.insert("systemd-inhibit".to_string(), false);
        opts.system = Arc::new(system.clone());
        let result = run(base.home.path(), None, opts.clone());
        let programs = check(&result, "runtime-host-programs");
        assert!(programs.ok, "{}", programs.detail);
        assert!(
            programs.detail.contains("systemd-inhibit was not found"),
            "{}",
            programs.detail
        );

        // It does not hide what is needed.
        system.programs.insert("ssh".to_string(), false);
        opts.system = Arc::new(system);
        let result = run(base.home.path(), None, opts);
        let programs = check(&result, "runtime-host-programs");
        assert!(!programs.ok);
        assert!(
            programs.detail.contains("missing: ssh;"),
            "{}",
            programs.detail
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_linux_host_is_told_nothing_about_macos() {
        let base = baseline();
        let mut opts = options(&base);
        // Every check answers too late, so every one shows its hint.
        opts.check_timeout = Duration::ZERO;
        for check in run(base.home.path(), None, opts).checks {
            for word in [
                "macOS",
                "macos",
                "caffeinate",
                "entitle",
                "Virtualization",
                "ifconfig",
            ] {
                assert!(!check.detail.contains(word), "{check:?}");
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn asking_the_real_host_leaves_nothing_in_the_home() {
        let base = baseline();
        let changed = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
        let before = (snapshot(base.home.path()), changed(base.home.path()));
        let mut opts = options(&base);
        opts.system = Arc::new(RealSystemProbe);
        let result = run(base.home.path(), None, opts);
        let disk = check(&result, "runtime-disk-space");
        // Which of the two depends on where the tests keep their files.
        assert!(
            disk.detail.contains("shares its blocks") || disk.detail.contains("full copy"),
            "{}",
            disk.detail
        );
        let network = check(&result, "runtime-host-network");
        assert_eq!(network.detail, "guest subnet 192.168.64.0/24");
        let after = (snapshot(base.home.path()), changed(base.home.path()));
        assert_eq!(before, after, "doctor must be read-only");

        assert!(shares_blocks(&base.home.path().join("missing")).is_err());
    }

    #[test]
    fn network_not_detected_passes_with_the_documented_default() {
        let base = baseline();
        let mut opts = options(&base);
        let mut system = healthy_system();
        system.network = None;
        opts.system = Arc::new(system);
        let result = run(base.home.path(), None, opts);
        let network = check(&result, "runtime-host-network");
        assert!(network.ok, "{}", network.detail);
        assert!(
            network.detail.contains(sysemble_env::DEFAULT_GUEST_NETWORK),
            "{}",
            network.detail
        );
    }

    #[test]
    fn a_fresh_empty_root_with_all_components_passes() {
        let base = baseline();
        // No keys/, no workspaces, no runners and no operation-log lines: a
        // freshly installed runtime must still pass every check.
        assert!(!base.home.path().join("keys").exists());
        assert_eq!(
            fs::read_dir(base.home.path().join("workspaces"))
                .unwrap()
                .count(),
            0
        );
        assert_eq!(
            fs::read_dir(base.home.path().join("oplog"))
                .unwrap()
                .count(),
            0
        );
        let result = run(base.home.path(), None, options(&base));
        for check in &result.checks {
            assert!(check.ok, "{} failed: {}", check.name, check.detail);
        }
        assert_eq!(result.checks.len(), 13);
    }

    #[test]
    fn supervisor_settings_image_and_guest_tool_are_used() {
        let base = baseline();
        // K15 image location for the configured default ref.
        let image = base.home.path().join("images").join(default_image_dir());
        fs::create_dir_all(&image).unwrap();
        for name in ["vmlinuz", "initrd.img", "disk.img"] {
            write_file(&image.join(name), b"disk", 0o644);
        }
        write_file(
            &image.join("sysemble-vm.json"),
            &default_image_manifest(),
            0o644,
        );
        let mut config = SupervisorConfig::new(base.home.path());
        config.helper_program = base.helper.clone();
        config.guest_tool = Some(base.guest.clone());
        config.limits = BudgetLimits {
            max_count: 4,
            max_memory_mb: 16_384,
        };
        let supervisor = Supervisor::new(config).unwrap();
        let mut opts = options(&base);
        opts.helper_program = None;
        opts.image_root = None;
        opts.guest_tool = None;
        let result = run(base.home.path(), Some(supervisor), opts);
        for check in &result.checks {
            assert!(check.ok, "{} failed: {}", check.name, check.detail);
        }
        assert!(
            check(&result, "runtime-base-image")
                .detail
                .contains(&default_image_dir()),
            "{}",
            check(&result, "runtime-base-image").detail
        );
        assert!(check(&result, "runtime-helper")
            .detail
            .contains(&base.helper.display().to_string()));
        assert!(check(&result, "runtime-guest-tool")
            .detail
            .contains(&base.guest.display().to_string()));
        assert!(
            check(&result, "runtime-budget").detail.contains("4"),
            "{}",
            check(&result, "runtime-budget").detail
        );
    }

    #[test]
    fn long_home_socket_check_uses_the_short_path_and_shows_it() {
        let long = TempDir::new(
            "long-home-with spaces and a deliberately long suffix that keeps growing past one \
             hundred bytes so the short socket path must be used",
        );
        let home = long.path();
        write_dir(&home.join("run"), 0o700);
        let layout = HomeLayout::new(home);
        let normal = HomeLayout::new(home).run_dir().join("api.sock");
        let derived = layout.socket_path();
        assert_ne!(derived, normal);
        assert!(derived.as_os_str().len() < 100, "{}", derived.display());
        assert!(derived.starts_with(format!("/tmp/sysemble-{}", unsafe { libc::getuid() })));

        // Keep the test away from the real per-user /tmp directory: exercise
        // the same permissions check with an injected short path.
        let short_root = TempDir::new("doctor-short-socket-root");
        let short = short_root.path().join("api-deadbeef.sock");
        write_file(&short, b"socket", 0o600);
        let (ok, detail) = permissions_check_paths(home, &short, true);
        assert!(ok, "{detail}");
        assert!(detail.contains(&short.display().to_string()), "{detail}");
        assert!(detail.contains("home path is too long"), "{detail}");
    }

    #[test]
    fn short_home_socket_check_keeps_the_normal_path() {
        let base = baseline();
        let socket = HomeLayout::new(base.home.path()).socket_path();
        assert_eq!(socket, base.home.path().join("run/api.sock"));
        let (ok, detail) = permissions_check(base.home.path());
        assert!(ok, "{detail}");
        assert!(detail.contains(&socket.display().to_string()), "{detail}");
        assert!(!detail.contains("too long"), "{detail}");
    }

    #[test]
    fn doctor_does_not_change_the_home() {
        let base = baseline();
        let before = snapshot(base.home.path());
        let result = run(base.home.path(), None, options(&base));
        assert!(result.checks.iter().all(|check| check.ok));
        let after = snapshot(base.home.path());
        assert_eq!(before, after, "doctor must be read-only");
    }

    #[test]
    fn a_slow_check_times_out_without_blocking_the_rest() {
        let base = baseline();
        let mut opts = options(&base);
        opts.check_timeout = Duration::from_millis(100);
        opts.helper_probe = Arc::new(FakeHelper {
            report: Ok(HelperProbeReport {
                entitled: true,
                supported: true,
                reason: String::new(),
            }),
            delay: Duration::from_secs(2),
        });
        let started = Instant::now();
        let result = run(base.home.path(), None, opts);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "one slow check must not hold the whole doctor"
        );
        let helper = check(&result, "runtime-helper");
        assert!(!helper.ok);
        assert!(helper.detail.contains("timed out"), "{}", helper.detail);
        assert!(helper.detail.contains("fix:"));
        assert_eq!(result.checks.len(), 13);
        assert!(check(&result, "runtime-budget").ok);
    }

    #[test]
    fn large_oplog_uses_the_tail_check() {
        let base = baseline();
        let path = base.home.path().join("oplog/2026-12.jsonl");
        let mut line = String::new();
        for index in 0..20 {
            line.push_str(&format!("line-{index}\n"));
        }
        // A non-record line makes the small-file verifier fail, but the tail
        // verifier also rejects it; this test only needs the scope wording.
        fs::write(&path, line).unwrap();
        let mut opts = options(&base);
        opts.oplog_tail_threshold = 4;
        let result = run(base.home.path(), None, opts);
        let oplog = check(&result, "runtime-oplog");
        assert!(!oplog.ok);
        assert!(oplog.detail.contains("tail check"), "{}", oplog.detail);
    }

    #[test]
    fn doctor_answers_while_a_workspace_is_present() {
        let base = baseline();
        fs::create_dir_all(base.home.path().join("workspaces/dev")).unwrap();
        fs::write(
            base.home.path().join("workspaces/dev/workspace.json"),
            r#"{"name":"dev","id":"x","state":"ready","address":"192.168.64.200","mac":"02:00:00:00:00:01","cpus":4,"memory_mb":4096,"repo":{"host":"/tmp/repo","guest":"/work","mode":"rw"},"network":"on","credentials":"none","session":"s","created_at":"2026-12-01T00:00:00.000Z","image":{"reference":"sysemble-vm:0.4.0","dir":"/tmp/images","base_ref":"x","disk_sha256":"x"},"ssh":{"user":"dev","port":22,"key":"/tmp/key","known_hosts":"/tmp/kh","command":"ssh"},"helper":null}"#,
        )
        .unwrap();
        let started = Instant::now();
        let result = run(base.home.path(), None, options(&base));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(result.checks.len(), 13);
        // The record claims to be ready but has no live helper, which the
        // consistency check reports; doctor still returns.
        assert!(!check(&result, "runtime-workspaces").ok);
    }
}
