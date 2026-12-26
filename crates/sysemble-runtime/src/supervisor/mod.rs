//! Workspace supervision: definitions, helper lifecycle, addresses, budget,
//! recovery, ownership and per-workspace serialisation.

pub(crate) mod arch;
mod audit_looks;
mod audits;
mod awake;
mod beside;
mod bisect;
mod bisect_guest;
mod budget;
mod checkpoint;
mod checks;
mod credentials;
mod display;
pub mod forwards;
mod frame;
mod handover;
mod helper;
mod installs;
pub mod relay;
mod suspend_methods;
pub mod suspended;
mod verdicts;
pub mod window;
pub mod window_receipts;

pub use checkpoint::{clone_disk, CheckpointMeta, CheckpointMs, GUEST_TOOL};
mod keys;
mod leases;
mod locks;
mod nets;
mod own_images;
mod peers;
mod probe_gate;
mod record;
pub mod save;
mod shared_dir;
mod slots;
mod targets;
mod verdict_checker;
mod verdict_inventory;
mod window_methods;

mod claims;
mod compare;
mod portable;
mod probe;
mod replay;
mod state_digest;
mod states;
pub(crate) use states::is_state_verdict;

pub use audits::ReaderSettings;
pub use awake::{AwakeState, PlatformSleepGuard, SleepAssertion, SleepGuard};
pub use budget::BudgetLimits;
pub use helper::{
    default_helper_program, default_helper_program_with_origin, helper_for_executable, Helper,
    HelperError, HelperReady, HelperReply, HelperSpec, WindowAction, WindowCause,
};
pub use keys::{KeyProvider, SshKeygenProvider, StaticKeyProvider, WorkspaceKey};
pub use verdict_checker::CheckerSettings;

pub use leases::{AddressProbe, HostNetwork, LeaseTable, NoAddressProbe, TcpAddressProbe};
pub use locks::{Reservation, WorkspaceLocks};
pub(crate) use peers::comparison_label;
pub use save::SaveSupport;

pub use record::{
    read_json, write_bytes_atomic, write_json_atomic, write_record, HelperStateRecord, ImageRecord,
    OriginRecord, OwnershipRecord, RepoConfig, SshRecord, WorkspacePaths, WorkspaceRecord,
};
pub(crate) use states::only_for_a_verdict;
pub(crate) use targets::{UpAs, UpOutcome};

use std::collections::BTreeMap;
use std::fs;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_api::{
    Actor, ApiError, BaseImageRef, Channels, CheckpointInfo, CheckpointKind, CredentialsMode,
    DisplayRequest, DisplaySize, EnvCheckpointParams, EnvCheckpointResult, EnvCheckpointsParams,
    EnvCheckpointsResult, EnvDownParams, EnvDownResult, EnvExecParams, EnvExecResult,
    EnvFinishParams, EnvFinishResult, EnvHandbackParams, EnvHandbackResult, EnvInspectParams,
    EnvInspectResult, EnvListItem, EnvListResult, EnvResetParams, EnvResetResult, EnvRestoreParams,
    EnvRestoreResult, EnvRmParams, EnvRmResult, EnvRunParams, EnvRunResult, EnvState,
    EnvStatusParams, EnvStatusResult, EnvTakeoverParams, EnvTakeoverResult, EnvTreeParams,
    EnvTreeResult, EnvUpParams, EnvUpResult, ErrorCode, FinishAction, FinishOutcome, HelperStatus,
    NetworkMode, NodeRef, Owner, RepoMode, RepoPoint, RepoStatus, ReviewRequestParams,
    ReviewRequestResult, ReviewState, RunStep, SshAccess, SummaryResult, RESTORE_REPO_NOTE,
};
use sysemble_env::{is_image_path, load_image_dir, ImageSource, ResolvedImage};

use crate::exec::{
    split_steps, ExecError, ExecRequest, Executor, FreezeSession, StepResult, WorkspaceAccess,
};
use crate::jobs::JobManager;
use crate::names::resolve_name;
use crate::nodes::{self, keep::RmPlan, NodeMeta, WorkspaceNodes};
use crate::oplog::now_timestamp;
use crate::server::event::EventSink;
use crate::target::peer::clone::Placed;

pub struct SupervisorConfig {
    pub home: PathBuf,
    pub helper_program: PathBuf,
    /// Whether `SYSEMBLE_VM_HELPER` supplied the helper path.
    pub helper_from_development_override: bool,
    pub default_image_ref: String,
    pub executor: Arc<dyn Executor>,
    pub keys: Arc<dyn KeyProvider>,
    pub probe: Arc<dyn AddressProbe>,
    pub network: HostNetwork,
    /// The processor of the host, and so of its workspaces. `None` is one
    /// that is not known, and nothing is refused for it.
    pub arch: Option<sysemble_api::Arch>,
    /// Whether a peer target can have sound (design 0029) here; the helper of
    /// a Linux host has none yet.
    pub target_sound: bool,
    /// Whether the helper draws a machine's window itself, and so the user can
    /// see a system being installed (design 0031). The one of a Linux host
    /// does not: there it takes a `window_program` and a graphical session.
    pub install_window: bool,
    /// What draws a machine's window for a helper that does not do that
    /// itself (design 0037 §6.3): the desktop app. Without it a machine has no
    /// window there. Not for a macOS helper, which does not know it.
    pub window_program: Option<PathBuf>,
    /// Whether whoever started the runtime is logged in at a screen; asked
    /// only where there is a `window_program`.
    pub graphical_session: bool,
    pub sleep: Arc<AwakeState>,
    pub limits: BudgetLimits,
    pub ready_timeout: Duration,
    pub helper_shutdown_timeout: u64,
    /// Development: give a workspace a display although its image starts
    /// no desktop (`SYSEMBLE_DISPLAY_WITHOUT_DESKTOP=1`, read once when the
    /// config is built). What shows is the console.
    pub display_without_desktop: bool,
    /// Where the user's home is: it and what is above it is never shared
    /// with a workspace.
    pub user_homes: Vec<PathBuf>,
    pub recovery_delay: Duration,
    /// How long a helper may take to answer a `window` command.
    pub window_timeout: Duration,
    /// How long a `window` command for a peer target waits for the input
    /// that is being sent to it.
    pub window_input_wait: Duration,
    /// Explicit image root (test host / development): either a direct image
    /// directory or a root containing `<version>/`.
    pub image_root: PathBuf,
    /// `SYSEMBLE_VM_IMAGE_DIR`, read once when the config is built.
    pub development_image_dir: Option<PathBuf>,
    /// App package resources directory (K15 level 3).
    pub app_resources: Option<PathBuf>,
    /// Where the baselines are (M4 contract Q8 item 1); `None` is the app's
    /// `baselines/` under its resources.
    pub baselines: Option<PathBuf>,
    /// Where credential values are kept (M4 contract Q7): the keychain in
    /// the app, memory in the test host, nowhere otherwise.
    pub vault: Arc<dyn crate::credential::store::Vault>,
    /// Repo build directory (K15 level 4); only used when its manifest ref matches.
    pub repo_image_build: Option<PathBuf>,
    /// `sysemble-guest` binary; `None` searches the K14 order.
    pub guest_tool: Option<PathBuf>,
    /// Test hook: stage names appended as the checkpoint advances.
    pub checkpoint_trace: Option<Arc<std::sync::Mutex<Vec<String>>>>,
    /// Test-only pause at the start of the `env.up` host job, after the job
    /// id has been returned but before the workspace record is written.
    pub up_test_pause: Option<Duration>,
    /// Test-only: fail the host job before any workspace record is written.
    pub up_test_fail_before_record: bool,
    /// Test-only: panic the host job before any workspace record is written.
    pub up_test_panic_before_record: bool,
    /// How long the freeze tool may take to print `frozen`.
    pub freeze_timeout: Duration,
    /// Test hook: fail the clone stage.
    pub fail_checkpoint_clone: bool,
    /// Test hook (the real-machine suite's R45): with the guest's file
    /// system frozen and the machine paused, write the workspace's name to
    /// the file and wait this long before cloning, so the runtime can be
    /// killed inside that window.
    pub checkpoint_hold: Option<(Duration, PathBuf)>,
    /// Test hook: during a handback, after control has been written as the
    /// agent's and before the window gates are let go of.
    pub handback_written: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Test hook: fail the meta.json stage.
    pub fail_checkpoint_meta: bool,
    /// Test hook: fail restore's clone before replacing the disk.
    pub fail_restore_clone: bool,
    /// Test hook: while `env.restore` or `env.reset` has the workspace
    /// stopped and its disk replaced, before it is started again.
    pub restart_disk_replaced: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The driver the `target.*` methods use instead of the real one (the
    /// tool run inside the workspace). Tests put a stand-in here.
    pub target_driver: Option<Arc<dyn crate::target::TargetDriver>>,
    /// What reads text off a frame instead of the host's helper. Tests put
    /// a stand-in here.
    pub recognizer: Option<Arc<dyn crate::target::recognize::Recognizer>>,
    /// What does a bisection's work in the workspace instead of the
    /// workspace itself. Tests put a stand-in here.
    pub bisect_workbench: Option<Arc<dyn crate::bisect::workbench::MakeWorkbench>>,
    /// What starts the helpers of peer targets instead of the real helper
    /// program (design 0025). Tests put a stand-in here.
    pub peer_host: Option<Arc<dyn crate::target::peer::PeerHost>>,
    /// Test hook: after the method stage of a peer verdict, before its
    /// inputs are taken.
    pub peer_verdict_before_take: Option<PeerVerdictHook>,
    /// Test hook: copy a verdict's disk even where it could be cloned.
    pub peer_verdict_force_copy: bool,
    /// Test hook: pause before each 64 MiB boundary of a verdict's copy.
    pub peer_verdict_copy_pause: Option<Duration>,
    /// Test hook: called with the disk after each execution put it in place.
    pub peer_verdict_disk_placed: Option<PeerDiskHook>,
    /// Test hook: after `verdict machine ready`, before the executor starts.
    pub peer_verdict_after_ready: Option<PeerVerdictHook>,
    /// Test hook: called with the runner directory once its state file is in
    /// it.
    pub peer_verdict_runner_dir_installed: Option<PeerDiskHook>,
    /// The checker machines of sealed verdicts (MP2b contract): their image,
    /// and how long they are waited for.
    pub checker: CheckerSettings,
    /// Test hook: how many ports a millisecond a look at every port of a peer
    /// target asks.
    pub sweep_per_ms: Option<u64>,
    /// The machines that look at disks (AU contract): their image, and how
    /// long one may take.
    pub reader: ReaderSettings,
    /// Test hook: how a port forward connects to a workspace's address.
    pub forward_dial: Option<forwards::ForwardDial>,
    /// How long the helper may take to write a machine's memory, or to read
    /// it again (design 0028).
    pub suspend_timeout: Duration,
    /// Test hook: the room on the host's disk a suspend is told of.
    pub suspend_free_bytes: Option<u64>,
    /// How long an installation machine may take to power off once its power
    /// button was pressed (design 0031 §5).
    pub install_off_wait: Duration,
    /// How many bytes a GB of a disk is. Tests make it small.
    pub disk_gb: u64,
    /// Test hook: what the volume is said to have free for a disk.
    pub disk_free_bytes: Option<u64>,
}

/// A test hook that runs between the stages of a peer verdict.
pub type PeerVerdictHook = Arc<dyn Fn() + Send + Sync>;
/// A test hook that sees the disk put in place for a peer verdict.
pub type PeerDiskHook = Arc<dyn Fn(&Path) + Send + Sync>;

impl SupervisorConfig {
    /// The checkout a development run stands in: the last place its image,
    /// its guest tool and its checker are looked for. An app has these with
    /// it, or in its home, and never takes them from the directory it happens
    /// to be started in: that may be anybody's repository.
    pub(crate) fn checkout(&self) -> Option<PathBuf> {
        match self.app_resources {
            Some(_) => None,
            None => std::env::current_dir().ok(),
        }
    }

    pub fn new(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        let (helper_program, helper_from_development_override) =
            helper::default_helper_program_with_origin(None);
        Self {
            home,
            helper_program,
            helper_from_development_override,
            image_root: sysemble_env::default_engine_vm_root(),
            development_image_dir: std::env::var_os("SYSEMBLE_VM_IMAGE_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
            app_resources: None,
            baselines: None,
            vault: Arc::new(crate::credential::store::NoVault),
            repo_image_build: None,
            default_image_ref: crate::DEFAULT_IMAGE_REF.to_string(),
            executor: Arc::new(crate::exec::ssh::SshExecutor),
            keys: Arc::new(SshKeygenProvider),
            probe: leases::default_probe(),
            network: HostNetwork::from_env(),
            arch: arch::of_this_host(),
            target_sound: !cfg!(target_os = "linux"),
            install_window: !cfg!(target_os = "linux"),
            window_program: None,
            graphical_session: ["WAYLAND_DISPLAY", "DISPLAY"]
                .iter()
                .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty())),
            sleep: Arc::new(AwakeState::new(Box::new(PlatformSleepGuard))),
            limits: BudgetLimits::default(),
            ready_timeout: Duration::from_secs(180),
            helper_shutdown_timeout: 10,
            user_homes: shared_dir::user_homes(),
            display_without_desktop: std::env::var_os("SYSEMBLE_DISPLAY_WITHOUT_DESKTOP")
                .is_some_and(|value| value == "1"),
            recovery_delay: Duration::ZERO,
            window_timeout: Helper::WINDOW_TIMEOUT,
            window_input_wait: Duration::from_secs(10),
            guest_tool: None,
            checkpoint_trace: None,
            up_test_pause: None,
            up_test_fail_before_record: false,
            up_test_panic_before_record: false,
            freeze_timeout: Duration::from_secs(10),
            fail_checkpoint_clone: false,
            checkpoint_hold: None,
            handback_written: None,
            fail_checkpoint_meta: false,
            fail_restore_clone: false,
            restart_disk_replaced: None,
            target_driver: None,
            recognizer: None,
            bisect_workbench: None,
            peer_host: None,
            peer_verdict_before_take: None,
            peer_verdict_force_copy: false,
            peer_verdict_copy_pause: None,
            peer_verdict_disk_placed: None,
            peer_verdict_after_ready: None,
            peer_verdict_runner_dir_installed: None,
            checker: CheckerSettings::default(),
            sweep_per_ms: None,
            reader: ReaderSettings::default(),
            forward_dial: None,
            suspend_timeout: suspend_methods::SUSPEND_TIMEOUT,
            suspend_free_bytes: None,
            install_off_wait: Duration::from_secs(20),
            disk_gb: crate::disks::GB,
            disk_free_bytes: None,
        }
    }

    pub fn with_peer_host(mut self, host: Arc<dyn crate::target::peer::PeerHost>) -> Self {
        self.peer_host = Some(host);
        self
    }

    pub fn with_target_driver(mut self, driver: Arc<dyn crate::target::TargetDriver>) -> Self {
        self.target_driver = Some(driver);
        self
    }

    pub fn with_recognizer(
        mut self,
        recognizer: Arc<dyn crate::target::recognize::Recognizer>,
    ) -> Self {
        self.recognizer = Some(recognizer);
        self
    }

    pub fn with_executor(mut self, executor: Arc<dyn Executor>) -> Self {
        self.executor = executor;
        self
    }

    pub fn with_keys(mut self, keys: Arc<dyn KeyProvider>) -> Self {
        self.keys = keys;
        self
    }

    pub fn with_helper(mut self, program: impl Into<PathBuf>) -> Self {
        self.helper_program = program.into();
        self
    }

    pub fn with_image_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.image_root = root.into();
        self
    }

    pub fn with_probe(mut self, probe: Arc<dyn AddressProbe>) -> Self {
        self.probe = probe;
        self
    }

    pub fn with_limits(mut self, limits: BudgetLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn with_ready_timeout(mut self, timeout: Duration) -> Self {
        self.ready_timeout = timeout;
        self
    }

    pub fn with_helper_shutdown_timeout(mut self, seconds: u64) -> Self {
        self.helper_shutdown_timeout = seconds;
        self
    }

    pub fn with_recovery_delay(mut self, delay: Duration) -> Self {
        self.recovery_delay = delay;
        self
    }
}

struct UpSpec {
    name: String,
    cpus: u32,
    memory_mb: u64,
    repo: Option<PathBuf>,
    repo_mode: RepoMode,
    network: NetworkMode,
    image_reference: String,
    image_dir: PathBuf,
    base_ref: String,
    disk_sha256: String,
    ssh_user: String,
    ssh_port: u16,
    session: String,
    warnings: Vec<String>,
    allow_host_key_change: bool,
    /// The node a new workspace is started from (`env.up --from`): its disk
    /// is a clone of that checkpoint instead of the base image.
    from: Option<NodeRef>,
    /// The hold on the source workspace, taken when the request was
    /// accepted and released as soon as the new disk is in place.
    source_hold: Option<Reservation>,
    /// The display the workspace is to have (design 0024): its size, or
    /// none.
    display: Option<record::DisplayRecord>,
    /// Sound output (design 0029 §4).
    sound: bool,
}

/// Whether a workspace is to have sound: what was `asked`, else what it had.
/// Sound goes with a display; one that is only kept goes away with it.
fn sound_asked(asked: Option<bool>, kept: bool, display: bool) -> Result<bool, ApiError> {
    if asked == Some(true) && !display {
        return Err(ApiError::invalid(crate::i18n::tr("声音要有显示"))
            .with_next(crate::i18n::tr("加上 `display`，或去掉 `sound`")));
    }
    Ok(asked.unwrap_or(kept) && display)
}

/// A path as it can be pasted into a shell: as it is when it has nothing a
/// shell would split or expand, in single quotes otherwise (the app's home
/// is under a directory with a space in its name).
fn paste_safe(path: &str) -> String {
    let plain = !path.is_empty()
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+:@%,=".contains(c));
    if plain {
        path.to_string()
    } else {
        crate::exec::wrapper::shell_quote(path)
    }
}

/// What a workspace keeps from its last start for what a request leaves out.
struct Kept {
    cpus: Option<u32>,
    memory_mb: Option<u64>,
    network: NetworkMode,
    repo_mode: RepoMode,
    repo: Option<PathBuf>,
}

impl Kept {
    fn of(record: &WorkspaceRecord) -> Self {
        Self {
            // A record that was put together again from what was left does
            // not know its size.
            cpus: (record.cpus > 0).then_some(record.cpus),
            memory_mb: (record.memory_mb > 0).then_some(record.memory_mb),
            network: network_of(record),
            repo_mode: repo_mode_of(record),
            repo: (!record.repo.host.is_empty()).then(|| PathBuf::from(&record.repo.host)),
        }
    }
}

fn repo_mode_of(record: &WorkspaceRecord) -> RepoMode {
    match record.repo.mode.as_str() {
        "ro" => RepoMode::Ro,
        "none" => RepoMode::None,
        _ => RepoMode::Rw,
    }
}

fn network_of(record: &WorkspaceRecord) -> NetworkMode {
    if record.network == "off" {
        NetworkMode::Off
    } else {
        NetworkMode::On
    }
}

/// Whether the directory a workspace shares is the one this start is about.
/// A name that was made from the directory of the request can be that of
/// another project's workspace, and that project is nobody's to give here.
fn same_project(name: &str, named: bool, kept: &Path, here: &Path) -> Result<(), ApiError> {
    use crate::i18n::fill;
    if !named && !shared_dir::same(kept, here) {
        return Err(ApiError::invalid(fill(
            "工位 `{name}` 是给 `{kept}` 用的，不是这个目录（`{here}`）",
            &[
                ("name", &name),
                ("kept", &kept.display()),
                ("here", &here.display()),
            ],
        ))
        .with_next(fill(
            "另起一台用 `--name` 给个别的名字；要起原来那台就写 `--name {name}`；要它改用这个目录，再加 `--repo .`",
            &[("name", &name)],
        )));
    }
    if !kept.is_dir() {
        return Err(ApiError::invalid(fill(
            "工位 `{name}` 共享的目录 `{kept}` 不在了",
            &[("name", &name), ("kept", &kept.display())],
        ))
        .with_next(crate::i18n::tr("用 `--repo` 指到它现在的位置")));
    }
    Ok(())
}

/// The option that leads an `ssh` to a workspace behind a socket file.
fn ssh_route(ssh: &SshRecord) -> Option<String> {
    let via = ssh.via.as_ref()?;
    Some(crate::exec::ssh::proxy_option(
        &via.socket,
        Some(Path::new(&via.helper)),
    ))
}

/// The command to paste into a terminal. Behind a socket the address leads
/// nowhere; it stays, because it is what the workspace is known by.
fn shown_ssh_command(ssh: &SshRecord, address: Ipv4Addr) -> String {
    let route =
        ssh_route(ssh).map_or_else(String::new, |option| format!("-o {} ", paste_safe(&option)));
    format!(
        "ssh -i {} -p {} {route}{}@{address}",
        paste_safe(&ssh.key),
        ssh.port,
        ssh.user,
    )
}

/// Whether the user is the one in control: after a takeover, and also when
/// the agent handed the workspace over.
fn user_controls(owner: Owner) -> bool {
    matches!(owner, Owner::User | Owner::AgentToUser)
}

/// The labels of the two checkpoints of a handover (design 0021).
pub const HANDOVER_BEFORE: &str = "before takeover";
pub const HANDOVER_AFTER: &str = "at handback";

/// What `env.checkpoint` cannot know from its parameters.
#[derive(Debug, Clone, Copy, Default)]
pub struct CheckpointContext {
    /// Set by the tool for checkpoints it takes itself; a request's kind
    /// follows from whether it names a stage.
    pub kind: Option<CheckpointKind>,
    /// The number of the last record in the operation log, when the caller
    /// can ask the log.
    pub oplog_seq: Option<u64>,
    /// Take the checkpoint even while commands are running in the
    /// workspace (they are frozen with everything else for the moment of
    /// the clone and go on afterwards). Only another disk or lifecycle
    /// operation is in the way. For the checkpoints of a handover.
    pub over_commands: bool,
}

/// The script that asks, inside a workspace, whether the repository has
/// uncommitted changes (contract L12, word for word).
pub const REPO_DIRTY_SCRIPT: &str = "[ -d /work/.git ] && [ ! -L /work/.git ] || exit 97\nGIT_OPTIONAL_LOCKS=0 exec git -c 'safe.directory=*' --git-dir=/work/.git --work-tree=/work status --porcelain --untracked-files=normal --ignore-submodules=none\n";

/// How long the question above may take.
pub const REPO_DIRTY_TIMEOUT: Duration = Duration::from_secs(2);

/// State paths for a validation-machine instance (`runners/<id>/`).
#[derive(Debug, Clone)]
pub struct RunnerPaths {
    pub id: String,
    pub dir: PathBuf,
    pub control: PathBuf,
    pub ssh: PathBuf,
    pub logs: PathBuf,
}

impl RunnerPaths {
    pub fn ensure(&self) -> std::io::Result<()> {
        for directory in [&self.dir, &self.control, &self.ssh, &self.logs] {
            fs::create_dir_all(directory)?;
        }
        Ok(())
    }
}

/// Read-only supervisor settings for `doctor`, `gc`, and the app (K15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupervisorSettings {
    /// The helper binary the supervisor launches.
    pub helper_program: PathBuf,
    /// Whether `SYSEMBLE_VM_HELPER` supplied the helper path.
    pub helper_from_development_override: bool,
    /// The default image ref, e.g. `sysemble-vm:0.5.0`.
    pub default_image_ref: String,
    /// Maximum number of active workspaces.
    pub max_workspaces: usize,
    /// Maximum total guest memory in MiB.
    pub max_memory_mb: u64,
}

enum HelperLiveness {
    Alive,
    Gone(String),
    Unresponsive(String),
}

pub struct Supervisor {
    config: SupervisorConfig,
    workspaces: std::sync::Mutex<BTreeMap<String, WorkspaceRecord>>,
    helpers: std::sync::Mutex<BTreeMap<String, Helper>>,
    locks: Arc<WorkspaceLocks>,
    leases: std::sync::Mutex<LeaseTable>,
    pub jobs: Arc<JobManager>,
    awake: Arc<AwakeState>,
    shutdown_lock: std::sync::Mutex<()>,
    /// Serialises ownership transitions with command admission checks.
    ownership_lock: std::sync::Mutex<()>,
    /// One lock per workspace, held for the whole of a takeover or a
    /// handback, so that two of them for the same workspace run one after
    /// the other and the second sees what the first did.
    handover_locks: std::sync::Mutex<std::collections::HashMap<String, Arc<std::sync::Mutex<()>>>>,
    /// The open fast paths to targets' screens (design 0023), by
    /// `workspace/target`.
    displays: std::sync::Mutex<std::collections::HashMap<String, Arc<display::DisplayHandle>>>,
    /// The last frame taken of each workspace's own display (design 0024),
    /// and the lock that makes taking one a single step.
    frames: std::sync::Mutex<std::collections::HashMap<String, frame::Kept>>,
    frame_locks: std::sync::Mutex<std::collections::HashMap<String, Arc<std::sync::Mutex<()>>>>,
    /// Workspace names whose env.up job has been returned but whose record
    /// may not be written yet.
    pending_ups: std::sync::Mutex<BTreeMap<String, String>>,
    /// The memory of workspaces whose `env.up` was let in, until its job is
    /// over: in the budget before there is a record that says so.
    starting_workspaces: Arc<crate::target::peer::room::Rooms>,
    /// The memory of the validation machines (`runner`): the verifier of a
    /// verdict on emulated targets, and the machine that compares two disks.
    /// Apart from the peers' because a verdict that is asked for beside one
    /// is answered with busy, not with the budget.
    verifiers: Arc<crate::target::peer::room::Rooms>,
    /// Held over a budget check and the room taken after it.
    starting_gate: std::sync::Mutex<()>,
    /// Workspaces with a `target.*` call in progress (one at a time each).
    target_calls: std::sync::Mutex<std::collections::BTreeSet<String>>,
    /// Workspaces whose delivered tool has been checked since they last
    /// started: `target.*` calls come often, and checking it again each time
    /// would cost two more round trips into the workspace per call.
    target_tool_ready: Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// Per workspace, the text read off the frame of its target seen last.
    target_readings: std::sync::Mutex<BTreeMap<String, Arc<crate::target::screen::LastReading>>>,
    /// Workspaces with a self-test (`check.run`) in progress, and its job.
    checks: slots::Slots<String>,
    /// Workspaces with a bisection (`bisect.run`) in progress, and its job.
    bisects: slots::Slots<String>,
    /// The job of the sealed verdict in progress, if there is one (one at a
    /// time: contract L8).
    verdict: slots::Slots<()>,
    /// The workspace the verdict under way was asked from, from before it
    /// takes its save point until after its evidence is registered.
    verdict_of: std::sync::Mutex<Option<String>>,
    /// Answers read from the operation log and the evidence, kept until the
    /// log grows. The registrations themselves come from the log's own
    /// incremental snapshot.
    evidence_links: slots::AtLine<nodes::evidence::EvidenceLinks>,
    /// What verdicts were asked to check, by content (design 0014 §1.1).
    artifacts: crate::artifacts::Store,
    /// The evidence of verdicts (contract L10).
    evidence: crate::evidence::EvidenceStore,
    /// The operation log, where evidence is registered. The runtime that
    /// owns the log hands it over once, when it starts.
    oplog: std::sync::OnceLock<Arc<crate::oplog::Oplog>>,
    /// The requests for the user's confirmation (M4 contract Q5). One store,
    /// so that its lock covers every request.
    reviews: crate::review::ReviewStore,
    /// Registered credentials and what each workspace carries (Q7).
    credentials: crate::credential::store::Store,
    /// The key agents and credential servers of the workspaces (Q7).
    channels: crate::credential::channel::Channels,
    /// The machines of peer targets this runtime started (design 0025).
    /// None outlives the supervisor: dropping it stops them.
    peers: Arc<crate::target::peer::PeerMachines>,
    /// The windows of workspaces and peer targets.
    windows: Arc<window::WindowLedger>,
    /// Replay states in use, and the ways to the outside opened or refused
    /// (design 0034).
    carried: portable::Carried,
    /// The open port forwards (design 0029). Dropped with the supervisor:
    /// nothing listens after it.
    forwards: Arc<forwards::ForwardLedger>,
    /// The images a person installed (design 0031).
    local_images: Arc<crate::local_images::LocalImages>,
    /// What is being done to installations.
    installs: installs::Installs,
}

impl crate::control::OwnershipLookup for Supervisor {
    fn owner_of(&self, env: &str) -> Option<Owner> {
        Supervisor::owner_of(self, env)
    }
}

/// Owns both the in-memory pending-up entry and the exclusive reservation.
/// The entry is inserted before the host job is spawned; dropping this guard
/// removes it, including on errors, panics, or a dropped job closure. The
/// reservation field drops after `Drop::drop` (field order), so the name is
/// gone before the reservation is released.
struct PendingUpGuard {
    supervisor: Arc<Supervisor>,
    name: String,
    _reservation: Reservation,
}

impl PendingUpGuard {
    fn new(
        supervisor: Arc<Supervisor>,
        name: String,
        session: String,
        reservation: Reservation,
    ) -> Self {
        supervisor
            .pending_ups
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(name.clone(), session);
        Self {
            supervisor,
            name,
            _reservation: reservation,
        }
    }
}

impl Drop for PendingUpGuard {
    fn drop(&mut self) {
        self.supervisor
            .pending_ups
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.name);
    }
}

impl Supervisor {
    pub fn new(config: SupervisorConfig) -> Result<Arc<Self>, ApiError> {
        for directory in [
            config.home.join("workspaces"),
            config.home.join("net"),
            config.home.join("runners"),
        ] {
            fs::create_dir_all(&directory).map_err(|error| {
                ApiError::internal(format!("cannot create {}: {error}", directory.display()))
            })?;
        }
        let sleeps = Arc::clone(&config.sleep);
        let executor = Arc::clone(&config.executor);
        let leases = LeaseTable::open(&config.home, config.network)
            .map_err(|error| ApiError::internal(format!("cannot read net/leases.json: {error}")))?;
        let workspaces = load_workspaces(&config.home);
        let jobs = JobManager::new(config.home.join("jobs"), executor, sleeps)?;
        let artifacts =
            crate::artifacts::Store::open(config.home.join("artifacts")).map_err(|error| {
                ApiError::internal(format!("cannot open the artifact store: {error}"))
            })?;
        // Nothing can be taking a file yet: what is in there was left by a
        // runtime that stopped half way.
        artifacts.sweep_incoming();
        portable::sweep(&config.home);
        let evidence = crate::evidence::EvidenceStore::open(config.home.join("evidence")).map_err(
            |error| ApiError::internal(format!("cannot open the evidence directory: {error}")),
        )?;
        let credentials =
            crate::credential::store::Store::open(&config.home, Arc::clone(&config.vault));
        jobs.set_masker(credentials.masker());
        evidence.set_masker(credentials.masker());
        let supervisor = Arc::new(Self {
            workspaces: std::sync::Mutex::new(workspaces),
            helpers: std::sync::Mutex::new(BTreeMap::new()),
            locks: Arc::new(WorkspaceLocks::default()),
            leases: std::sync::Mutex::new(leases),
            jobs,
            awake: Arc::clone(&config.sleep),
            shutdown_lock: std::sync::Mutex::new(()),
            ownership_lock: std::sync::Mutex::new(()),
            handover_locks: std::sync::Mutex::new(std::collections::HashMap::new()),
            displays: std::sync::Mutex::new(std::collections::HashMap::new()),
            frames: std::sync::Mutex::new(std::collections::HashMap::new()),
            frame_locks: std::sync::Mutex::new(std::collections::HashMap::new()),
            pending_ups: std::sync::Mutex::new(BTreeMap::new()),
            starting_workspaces: Arc::default(),
            verifiers: Arc::default(),
            starting_gate: std::sync::Mutex::new(()),
            target_calls: std::sync::Mutex::new(std::collections::BTreeSet::new()),
            target_tool_ready: Arc::new(std::sync::Mutex::new(std::collections::BTreeSet::new())),
            target_readings: std::sync::Mutex::new(BTreeMap::new()),
            checks: slots::Slots::new(),
            bisects: slots::Slots::new(),
            verdict: slots::Slots::new(),
            verdict_of: std::sync::Mutex::new(None),
            evidence_links: slots::AtLine::new(),
            artifacts,
            evidence,
            oplog: std::sync::OnceLock::new(),
            reviews: crate::review::ReviewStore::new(&config.home),
            credentials,
            channels: crate::credential::channel::Channels::new(
                crate::exec::ssh::control_dir(),
                &config.home,
            ),
            peers: Arc::new(crate::target::peer::PeerMachines::sweeping_at(
                config.sweep_per_ms,
            )),
            forwards: Arc::new(forwards::ForwardLedger::default()),
            windows: window::WindowLedger::new(),
            carried: portable::Carried::default(),
            local_images: Arc::new(crate::local_images::LocalImages::new(&config.home)),
            installs: installs::Installs::default(),
            config,
        });
        // No peer target runs yet: what one left behind that no record
        // names is removed (MP contract item 3).
        supervisor.sweep_peers();
        supervisor.sweep_installs();
        Ok(supervisor)
    }

    /// Give the supervisor the operation log. Called once by the runtime
    /// that owns it, before any request is served; what an interrupted
    /// verdict left in the evidence directory is cleared here, now that the
    /// log can say what is registered.
    pub fn attach_oplog(&self, oplog: Arc<crate::oplog::Oplog>) {
        if self.oplog.set(Arc::clone(&oplog)).is_ok() {
            self.windows.attach_oplog(Arc::clone(&oplog));
            self.forwards.attach_oplog(Arc::clone(&oplog));
            self.evidence.sweep(&oplog);
            let _ = self.evidence.sync_index(&oplog);
        }
    }

    /// The window ledger. Reading it asks no helper anything.
    pub fn windows(&self) -> &Arc<window::WindowLedger> {
        &self.windows
    }

    /// The operation log, once the runtime has handed it over.
    pub(crate) fn oplog(&self) -> Result<&Arc<crate::oplog::Oplog>, ApiError> {
        self.oplog
            .get()
            .ok_or_else(|| ApiError::internal("the operation log is not attached"))
    }

    pub(crate) fn artifacts(&self) -> &crate::artifacts::Store {
        &self.artifacts
    }

    pub(crate) fn evidence(&self) -> &crate::evidence::EvidenceStore {
        &self.evidence
    }

    pub fn home(&self) -> &Path {
        &self.config.home
    }

    pub fn executor(&self) -> &Arc<dyn Executor> {
        &self.config.executor
    }

    pub fn sleep_state(&self) -> &Arc<AwakeState> {
        &self.awake
    }

    pub fn paths(&self, name: &str) -> WorkspacePaths {
        WorkspacePaths::new(&self.config.home, name)
    }

    fn records(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, WorkspaceRecord>> {
        self.workspaces
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The workspaces `env.list` shows by default: every one that is not
    /// archived.
    pub fn list(&self) -> EnvListResult {
        self.list_with(false)
    }

    /// `all` also lists archived workspaces (contract L12).
    pub fn list_with(&self, all: bool) -> EnvListResult {
        let names: Vec<String> = self
            .records()
            .values()
            .filter(|record| !record.is_archived())
            .map(|record| record.name.clone())
            .collect();
        let mut warnings = Vec::new();
        for name in &names {
            if let Err(error) = self.observe_helper(name) {
                if error.code == ErrorCode::SysembleBusy {
                    warnings.push(format!("workspace `{name}`: {}", error.message));
                }
            }
        }
        let records = self.records();
        let mut envs: Vec<EnvListItem> = records
            .values()
            .filter(|record| all || !record.is_archived())
            .map(|record| {
                let ownership = self.paths(&record.name).read_ownership();
                EnvListItem {
                    name: record.name.clone(),
                    state: record.state(),
                    address: record.address.clone(),
                    owner: ownership.owner(),
                    session: record.session.clone(),
                    memory_mb: record.memory_mb,
                    suspended: self.is_suspended(&record.name),
                }
            })
            .collect();
        envs.sort_by(|left, right| left.name.cmp(&right.name));
        EnvListResult { envs, warnings }
    }

    pub fn workspaces_for_session(&self, session: &str) -> Vec<String> {
        self.records()
            .values()
            .filter(|record| record.session == session && !record.is_archived())
            .map(|record| record.name.clone())
            .collect()
    }

    pub fn resolve(&self, name: Option<&str>, session: &str) -> Result<String, ApiError> {
        if let Some(name) = name {
            if self.records().contains_key(name) {
                return Ok(name.to_string());
            }
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("workspace `{name}` does not exist"),
            ));
        }
        let records = self.records();
        // An archived workspace answers when it is named; it is never the
        // one meant by "this session's only workspace".
        let candidates: Vec<&str> = records
            .values()
            .filter(|record| record.session == session && !record.is_archived())
            .map(|record| record.name.as_str())
            .collect();
        match candidates.as_slice() {
            [only] => Ok((*only).to_string()),
            [] => Err(ApiError::invalid(format!(
                "no workspace belongs to session `{session}`; give a workspace name"
            ))),
            many => Err(ApiError::invalid(format!(
                "several workspaces belong to session `{session}` ({}); give one of them",
                many.join(", ")
            ))),
        }
    }

    /// Resolve the workspace a changing method is aimed at. An archived
    /// workspace is refused with `SYSEMBLE_PROTECTED` (contract L12,
    /// amendment 4); only `env.rm` may be repeated on it and uses
    /// [`Self::resolve_existing`].
    pub(crate) fn resolve_for_operation(
        &self,
        name: Option<&str>,
        session: &str,
    ) -> Result<String, ApiError> {
        let name = self.resolve_existing(name, session)?;
        self.refuse_archived(&name)?;
        Ok(name)
    }

    /// Refuse a request aimed at an archived workspace, saying how to start
    /// a new one from its checkpoints.
    ///
    /// The code is not `SYSEMBLE_NOT_READY`: that one means "the runtime is
    /// still restoring its inventory", is retryable, and the command line
    /// answers it by waiting and asking again — for a workspace that will
    /// never be ready that is fifteen seconds of waiting and then a message
    /// about the runtime instead of this one.
    fn refuse_archived(&self, name: &str) -> Result<(), ApiError> {
        let archived = self
            .records()
            .get(name)
            .is_some_and(WorkspaceRecord::is_archived);
        if !archived {
            return Ok(());
        }
        Err(ApiError::new(
            ErrorCode::SysembleProtected,
            format!(
                "workspace `{name}` is archived: it was removed and only its checkpoints are \
                 kept; it cannot be started or changed"
            ),
        )
        .with_next(format!(
            "start a new one from one of its checkpoints: sysemble env up --from \
             {name}:<checkpoint> --name <new-name>"
        )))
    }

    pub(crate) fn resolve_existing(
        &self,
        name: Option<&str>,
        session: &str,
    ) -> Result<String, ApiError> {
        if let Some(name) = name {
            if self.records().contains_key(name)
                || self
                    .pending_ups
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .contains_key(name)
            {
                return Ok(name.to_string());
            }
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("workspace `{name}` does not exist"),
            ));
        }
        let mut candidates: Vec<String> = self
            .records()
            .values()
            .filter(|record| record.session == session && !record.is_archived())
            .map(|record| record.name.clone())
            .collect();
        for (name, pending_session) in self
            .pending_ups
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
        {
            if pending_session == session && !candidates.iter().any(|item| item == name) {
                candidates.push(name.clone());
            }
        }
        match candidates.as_slice() {
            [only] => Ok(only.clone()),
            [] => Err(ApiError::invalid(format!(
                "no workspace belongs to session `{session}`; give a workspace name"
            ))),
            many => Err(ApiError::invalid(format!(
                "several workspaces belong to session `{session}` ({}); give one of them",
                many.join(", ")
            ))),
        }
    }

    pub fn status(
        &self,
        params: &EnvStatusParams,
        session: &str,
    ) -> Result<EnvStatusResult, ApiError> {
        let name = self.resolve(params.env.as_deref(), session)?;
        let warning = match self.observe_helper(&name) {
            Ok(_) => None,
            Err(error) if error.code == ErrorCode::SysembleBusy => Some(error.message),
            Err(error) => return Err(error),
        };
        let record = self.records().get(&name).cloned().ok_or_else(|| {
            ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{name}`"))
        })?;
        let mut status = self.status_of(&record, warning.is_none());
        if let Some(warning) = warning {
            status.warnings.push(warning);
        }
        if status
            .display
            .as_ref()
            .is_some_and(|display| !display.window_known)
        {
            status
                .warnings
                .push(crate::i18n::tr("窗口状态未确认").to_string());
        }
        // Whichever workspace is asked about: the history is one.
        let lost = self.windows.take_lost_records();
        if lost > 0 {
            status.warnings.push(crate::i18n::fill(
                "有 {n} 条窗口记录没有写进历史",
                &[("n", &lost)],
            ));
        }
        Ok(status)
    }

    /// K16: a claimed-ready workspace whose helper is gone becomes `failed`
    /// before status/list answer. This is the only record repair performed by
    /// a read-only method.
    fn observe_helper(&self, name: &str) -> Result<bool, ApiError> {
        let record = match self.records().get(name).cloned() {
            Some(record) => record,
            None => return Ok(false),
        };
        if record.state != "ready" {
            return Ok(true);
        }
        match self.helper_liveness(name) {
            HelperLiveness::Alive => Ok(true),
            HelperLiveness::Unresponsive(message) => Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("workspace `{name}` helper is temporarily unresponsive: {message}"),
            )
            .with_next("retry shortly; the workspace state was not changed")),
            HelperLiveness::Gone(reason) => {
                let identity = record
                    .helper
                    .as_ref()
                    .map(|helper| format!("pid {}, boot_id {}", helper.pid, helper.boot_id))
                    .unwrap_or_else(|| "no helper identity".to_string());
                let reason = format!("helper exited unexpectedly ({identity}): {reason}");
                let mut failed = record;
                failed.state = "failed".to_string();
                failed.helper = None;
                if !failed.warnings.iter().any(|warning| warning == &reason) {
                    failed.warnings.push(reason);
                }
                write_record(&self.paths(name), &failed).map_err(|error| {
                    ApiError::internal(format!("cannot write workspace.json: {error}"))
                })?;
                self.helpers
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(name);
                self.records().insert(name.to_string(), failed);
                self.close_forwards(name, None, forwards::ForwardEnd::Gone);
                // The machine is gone, and what was attached to it with it.
                self.credentials_off(name);
                Ok(false)
            }
        }
    }

    /// `answered`: whether the helper of a workspace that is `ready` has
    /// just answered the status question (or is known to be gone).
    fn status_of(&self, record: &WorkspaceRecord, answered: bool) -> EnvStatusResult {
        let paths = self.paths(&record.name);
        let state = paths.read_state();
        let ownership = paths.read_ownership();
        let repo_mode = match record.repo.mode.as_str() {
            "ro" => RepoMode::Ro,
            "none" => RepoMode::None,
            _ => RepoMode::Rw,
        };
        let network = if record.network == "off" {
            NetworkMode::Off
        } else {
            NetworkMode::On
        };
        let address = record.address.clone().unwrap_or_default();
        // The file on the host; the machine is not asked.
        let disk = std::fs::metadata(paths.helper_disk()).ok();
        EnvStatusResult {
            name: record.name.clone(),
            id: record.id.clone(),
            state: record.state(),
            ready: record.state == "ready",
            address: record.address.clone(),
            owner: ownership.owner(),
            session: record.session.clone(),
            created_at: Some(record.created_at.clone()),
            cpus: record.cpus,
            memory_mb: record.memory_mb,
            disk_bytes: disk.as_ref().map(|disk| disk.len()),
            // `st_blocks` counts in 512 bytes, whatever the file system does.
            disk_used_bytes: disk
                .as_ref()
                .map(|disk| std::os::unix::fs::MetadataExt::blocks(disk) * 512),
            repo: RepoStatus {
                host: record.repo.host.clone(),
                guest: record.repo.guest.clone(),
                access: repo_mode,
                host_uid: sysemble_env::uid(),
                host_gid: sysemble_env::gid(),
            },
            channels: Channels {
                repo: repo_mode,
                network,
                credentials: CredentialsMode::None,
            },
            image: record.image.reference.clone(),
            image_dir: record.image.dir.clone(),
            mac: record.mac.clone(),
            base: BaseImageRef {
                image_ref: record.image.base_ref.clone(),
                disk_sha256: record.image.disk_sha256.clone(),
            },
            ssh: SshAccess {
                host: address,
                port: record.ssh.port,
                user: record.ssh.user.clone(),
                key: record.ssh.key.clone(),
                known_hosts: record.ssh.known_hosts.clone(),
                command: record.ssh.command.clone(),
            },
            helper: HelperStatus {
                state: if matches!(record.state.as_str(), "stopped" | "failed")
                    || state.state.is_empty()
                {
                    record.state.clone()
                } else {
                    state.state.clone()
                },
                pid: state.pid,
                boot_id: state.boot_id.clone(),
                ready: state.ready,
                paused: state.paused,
                stop_reason: state.stop_reason.clone(),
                shutdown_graceful: state.shutdown_graceful,
                shutdown_ms: state.shutdown_ms,
            },
            warnings: record.warnings.clone(),
            handover: handover::Handovers::new(&paths.dir)
                .last()
                .map(|last| last.info(&record.name)),
            display: self.display_status(record, answered),
            claims: self.claim_counts(&record.name),
            sound: record.sound,
            forwards: self
                .forwards
                .into_machine(&window::WindowKey::workspace(&record.name)),
            suspend: Some(self.suspend_status(record)),
        }
    }

    fn annotate_busy(&self, env: &str, mut error: ApiError) -> ApiError {
        if error.code == ErrorCode::SysembleBusy {
            if let Some(job) = self.jobs.active_up_job(env) {
                error.message = format!(
                    "{}; holder job `{job}` can be cancelled with `sysemble job cancel {job}`",
                    error.message
                );
                error.next = Some(format!(
                    "wait for the job or cancel it with `sysemble job cancel {job}`"
                ));
            }
        }
        error
    }

    fn try_exclusive(&self, env: &str, kind: &str) -> Result<Reservation, ApiError> {
        let _guard = self
            .ownership_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        self.locks
            .try_reserve_kind(env, kind)
            .map_err(|error| self.annotate_busy(env, error))
    }

    /// Acquire the same per-workspace reservation used by `env.checkpoint`.
    /// Polls briefly so two internal snapshots can serialize instead of one
    /// failing with a raw FIFREEZE EBUSY.
    /// Test/diagnostic helper for holding a shared command slot without
    /// starting a process. Command admission itself uses `admit_shared`.
    pub fn reserve_shared(&self, env: &str, kind: &str) -> Result<Reservation, ApiError> {
        self.locks
            .try_shared(env, kind)
            .map_err(|error| self.annotate_busy(env, error))
    }

    pub fn reserve_workspace(&self, env: &str, wait: Duration) -> Result<Reservation, ApiError> {
        self.reserve_workspace_kind(env, wait, "workspace operation")
    }

    /// Like [`Self::reserve_workspace_kind`], but commands running in the
    /// workspace are not in the way (see [`CheckpointContext::over_commands`]).
    fn reserve_over_commands(
        &self,
        env: &str,
        wait: Duration,
        kind: &str,
    ) -> Result<Reservation, ApiError> {
        let deadline = Instant::now() + wait;
        loop {
            let attempt = {
                let _guard = self
                    .ownership_lock
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                self.locks.try_reserve_over_shared(env, kind)
            };
            match attempt {
                Ok(reservation) => return Ok(reservation),
                Err(error)
                    if error.code == ErrorCode::SysembleBusy && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => return Err(self.annotate_busy(env, error)),
            }
        }
    }

    pub fn reserve_workspace_kind(
        &self,
        env: &str,
        wait: Duration,
        kind: &str,
    ) -> Result<Reservation, ApiError> {
        let deadline = Instant::now() + wait;
        loop {
            let attempt = {
                let _guard = self
                    .ownership_lock
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                self.locks.try_reserve_kind(env, kind)
            };
            match attempt {
                Ok(reservation) => return Ok(reservation),
                Err(error)
                    if error.code == ErrorCode::SysembleBusy && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => return Err(self.annotate_busy(env, error)),
            }
        }
    }

    /// The option an `ssh` started outside the runtime needs to reach a
    /// workspace that is behind a socket file; none when its address leads
    /// there, or when there is no such workspace.
    pub fn ssh_route(&self, name: &str) -> Option<String> {
        ssh_route(&self.records().get(name)?.ssh)
    }

    pub fn owner_of(&self, name: &str) -> Option<Owner> {
        let exists = self.records().contains_key(name);
        if !exists {
            return None;
        }
        Some(self.paths(name).read_ownership().owner())
    }

    /// The user takes a workspace over (design 0021 §2.1). Control changes
    /// first: from then on the agent's new changes are refused. Then the
    /// tool keeps the disk as it is at that moment. A checkpoint that cannot
    /// be made does not stop a takeover.
    pub fn takeover(
        &self,
        params: &EnvTakeoverParams,
        session: &str,
    ) -> Result<EnvTakeoverResult, ApiError> {
        let name = params.env.as_str();
        let handover_lock = self.handover_lock(name);
        let _handover = handover_lock.lock().unwrap_or_else(|p| p.into_inner());
        let (owner, previous) = self.set_owner(name, Owner::User, session)?;
        // Already the user's, also when the agent had handed it over: the
        // moment to keep has passed, and nothing more is done.
        if user_controls(previous) {
            return Ok(EnvTakeoverResult {
                env: name.to_string(),
                owner,
                checkpoint: None,
                warnings: Vec::new(),
            });
        }
        let mut warnings = Vec::new();
        let checkpoint = match self.handover_checkpoint(name, session, HANDOVER_BEFORE) {
            Ok(id) => Some(id),
            Err(error) => {
                warnings.push(format!(
                    "the state before the takeover was not kept ({}): {}",
                    error.code.as_str(),
                    error.message
                ));
                None
            }
        };
        let handovers = handover::Handovers::new(&self.paths(name).dir);
        if let Err(error) = handovers.begin(&now_timestamp(), checkpoint.clone()) {
            warnings.push(format!("the handover was not written down: {error}"));
        }
        Ok(EnvTakeoverResult {
            env: name.to_string(),
            owner,
            checkpoint,
            warnings,
        })
    }

    /// The user hands a workspace back (design 0021 §2.2). The disk is kept
    /// as the user leaves it; with `discard` it is then put back to what it
    /// was before the takeover, and what the user did stays in the
    /// checkpoint just made. Control changes last.
    pub fn handback(
        &self,
        params: &EnvHandbackParams,
        session: &str,
    ) -> Result<EnvHandbackResult, ApiError> {
        let name = params.env.as_str();
        self.resolve_for_operation(Some(name), session)?;
        // A workspace in the middle of a disk or lifecycle operation is busy
        // for a handback too, whoever controls it (as it always was).
        if let Some(kind) = self.locks.exclusive_kind(name) {
            let error = ApiError::new(
                ErrorCode::SysembleBusy,
                format!("workspace `{name}` is busy with {kind}"),
            )
            .with_next("wait for the current operation to finish, then retry");
            return Err(self.annotate_busy(name, error));
        }
        let handover_lock = self.handover_lock(name);
        let _handover = handover_lock.lock().unwrap_or_else(|p| p.into_inner());
        // Before anything of the handback is done: see design 0028 §4.
        self.refuse_handback_while_suspended(name)?;
        let paths = self.paths(name);
        let current = paths.read_ownership().owner();
        // The user's way to the targets' screens ends with the user's
        // control, before anything else of the handback (design 0023 §3).
        self.close_displays(name, None);
        // So do the windows. Their gates are held until this returns, on
        // whichever path: after control has been written, on the last one.
        let mut warnings = Vec::new();
        let _pinned = self.close_windows_for_handback(name, &mut warnings)?;
        if !user_controls(current) {
            return Ok(EnvHandbackResult {
                env: name.to_string(),
                owner: current,
                checkpoint: None,
                discarded: false,
                warnings,
                claims: self.claim_counts(name),
            });
        }
        let handovers = handover::Handovers::new(&paths.dir);
        let before = handovers.open().and_then(|record| record.before);
        if params.discard {
            let there = before
                .as_deref()
                .is_some_and(|id| self.checkpoint_disk_path(name, id).is_some());
            if !there {
                return Err(ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!(
                        "workspace `{name}` has no checkpoint of the state before the takeover; \
                         nothing was changed and you are still in control"
                    ),
                )
                .with_next("hand it back without discarding, or restore a checkpoint yourself"));
            }
        }
        // What was opened into the machines ends with this control (design
        // 0029 §6): whoever wants one after it asks again.
        self.close_forwards(name, None, forwards::ForwardEnd::Handback);
        let after = match self.handover_checkpoint(name, session, HANDOVER_AFTER) {
            Ok(id) => Some(id),
            // What the user did would be gone for good: not without a copy.
            Err(error) if params.discard => {
                return Err(ApiError::new(
                    error.code,
                    format!(
                        "your changes could not be kept first, so nothing was discarded and you \
                         are still in control: {}",
                        error.message
                    ),
                ));
            }
            Err(error) => {
                warnings.push(format!(
                    "the state at the handback was not kept ({}): {}",
                    error.code.as_str(),
                    error.message
                ));
                None
            }
        };
        if let (true, Some(before)) = (params.discard, before.as_deref()) {
            self.restore(
                &EnvRestoreParams {
                    env: Some(name.to_string()),
                    checkpoint: before.to_string(),
                },
                session,
            )
            .map_err(|error| {
                ApiError::new(
                    error.code,
                    format!(
                        "the workspace could not be put back to {before}; you are still in \
                         control and your changes are in {}: {}",
                        after.as_deref().unwrap_or("the workspace"),
                        error.message
                    ),
                )
            })?;
        }
        let (owner, _) = self.set_owner(name, Owner::Agent, session)?;
        if let Some(hook) = &self.config.handback_written {
            hook();
        }
        if let Err(error) = handovers.end(&now_timestamp(), after.clone(), params.discard) {
            warnings.push(format!("the handover was not written down: {error}"));
        }
        Ok(EnvHandbackResult {
            env: name.to_string(),
            owner,
            checkpoint: after,
            discarded: params.discard,
            warnings,
            claims: self.claim_counts(name),
        })
    }

    fn handover_lock(&self, name: &str) -> Arc<std::sync::Mutex<()>> {
        let mut locks = self
            .handover_locks
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        Arc::clone(locks.entry(name.to_string()).or_default())
    }

    /// A checkpoint the tool takes for a handover: commands still running in
    /// the workspace are not waited for.
    fn handover_checkpoint(
        &self,
        name: &str,
        session: &str,
        label: &str,
    ) -> Result<String, ApiError> {
        let params = EnvCheckpointParams {
            env: Some(name.to_string()),
            label: Some(label.to_string()),
            stage: None,
        };
        let context = CheckpointContext {
            kind: Some(CheckpointKind::Handover),
            oplog_seq: self.oplog().ok().map(|oplog| oplog.last_seq()),
            over_commands: true,
        };
        Ok(self.checkpoint_with(&params, session, context)?.checkpoint)
    }

    /// Write who controls a workspace; gives the owner now and the one
    /// before.
    fn set_owner(
        &self,
        name: &str,
        owner: Owner,
        session: &str,
    ) -> Result<(Owner, Owner), ApiError> {
        self.resolve_for_operation(Some(name), session)?;
        let _ownership_guard = self
            .ownership_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(kind) = self.locks.exclusive_kind(name) {
            let error = ApiError::new(
                ErrorCode::SysembleBusy,
                format!("workspace `{name}` is busy with {kind}"),
            )
            .with_next("wait for the current operation to finish, then retry");
            return Err(self.annotate_busy(name, error));
        }
        let paths = self.paths(name);
        let mut ownership = paths.read_ownership();
        let previous = ownership.owner();
        if previous != owner {
            ownership.set(owner, session);
            paths.write_ownership(&ownership).map_err(|error| {
                ApiError::internal(format!("cannot write ownership.json: {error}"))
            })?;
        }
        Ok((ownership.owner(), previous))
    }

    pub fn down(&self, params: &EnvDownParams, session: &str) -> Result<EnvDownResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let _reservation = self.try_exclusive(&name, "env.down")?;
        self.close_windows_to_stop(&name, None);
        self.drop_kept_memory(&name, None, suspend_methods::Dropped::Stop)?;
        self.stop_workspace(&name)?;
        Ok(EnvDownResult {
            env: name.clone(),
            state: EnvState::Stopped,
        })
    }

    /// Remove a workspace — or archive it, when one of its checkpoints is
    /// still referred to by evidence or is the origin of another workspace
    /// (contract L12, design 0006 rule 2). Archiving removes the live disk
    /// and the running state and keeps every checkpoint and the record.
    /// Repeating it on an archived workspace removes it for good once
    /// nothing refers to it any more.
    /// Whether `env.rm` with these parameters would remove the workspace
    /// entirely rather than archive it (the `rm` gate, M4 contract Q4), and
    /// which workspace it means. Reads only.
    pub fn rm_would_remove(
        &self,
        params: &EnvRmParams,
        session: &str,
    ) -> Result<(bool, String), ApiError> {
        let name = self.resolve_existing(params.env.as_deref(), session)?;
        let verdict_under_way = self.verdict_under_way_of(&name);
        let evidence = self.evidence_links();
        let plan = nodes::keep::rm_plan(
            &name,
            &self.node_data(),
            &evidence.links,
            &self.reviews().decided_nodes(),
            verdict_under_way || !evidence.unreadable.is_empty(),
        );
        Ok((matches!(plan, RmPlan::Remove), name))
    }

    pub fn rm(&self, params: &EnvRmParams, session: &str) -> Result<EnvRmResult, ApiError> {
        let name = self.resolve_existing(params.env.as_deref(), session)?;
        let _reservation = self.try_exclusive(&name, "env.rm")?;
        self.close_windows_to_stop(&name, None);
        self.drop_kept_memory(&name, None, suspend_methods::Dropped::Remove)?;
        self.stop_workspace(&name)?;
        // Removed or archived: no disk is left for a target to run on.
        self.forget_target(&name);
        // A verdict of this workspace that is under way may have taken a
        // save point no registered evidence names yet. Asked first, and
        // only then the evidence: a verdict that is no longer under way has
        // registered its evidence by now (see `verdict_under_way_of`).
        let verdict_under_way = self.verdict_under_way_of(&name);
        let evidence = self.evidence_links();
        let plan = nodes::keep::rm_plan(
            &name,
            &self.node_data(),
            &evidence.links,
            &self.reviews().decided_nodes(),
            verdict_under_way || !evidence.unreadable.is_empty(),
        );
        let paths = self.paths(&name);
        self.helpers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&name);
        match plan {
            RmPlan::Remove => {
                if paths.dir.exists() {
                    fs::remove_dir_all(&paths.dir).map_err(|error| {
                        ApiError::internal(format!(
                            "cannot remove {}: {error}",
                            paths.dir.display()
                        ))
                    })?;
                }
                self.records().remove(&name);
                self.leases
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .release(&name)?;
                self.jobs.withdraw_held_for(&name);
                Ok(EnvRmResult::removed(name))
            }
            RmPlan::Archive { kept, .. } => {
                // The record is marked first: if removing the live files is
                // interrupted, what is left is an archived workspace with
                // some leftovers, never a live one without its disk.
                let mut record = self.records().get(&name).cloned().ok_or_else(|| {
                    ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{name}`"))
                })?;
                record.state = "archived".to_string();
                record.helper = None;
                record.address = None;
                write_record(&paths, &record).map_err(|error| {
                    ApiError::internal(format!("cannot write workspace.json: {error}"))
                })?;
                self.records().insert(name.clone(), record);
                remove_live_files(&paths).map_err(|error| {
                    ApiError::internal(format!(
                        "workspace `{name}` is archived, but some of its live files could not \
                         be removed from {}: {error}",
                        paths.dir.display()
                    ))
                })?;
                self.leases
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .release(&name)?;
                self.jobs.withdraw_held_for(&name);
                Ok(EnvRmResult::archived(name, kept))
            }
        }
    }

    /// Every workspace on record with its checkpoints, as the node rules
    /// read them.
    pub fn node_data(&self) -> Vec<WorkspaceNodes> {
        let records: Vec<WorkspaceRecord> = self.records().values().cloned().collect();
        records
            .iter()
            .map(|record| WorkspaceNodes {
                name: record.name.clone(),
                state: record.state(),
                origin: record
                    .origin
                    .as_ref()
                    .map(|origin| NodeRef::new(&origin.workspace, &origin.checkpoint)),
                head: record.head.clone(),
                checkpoints: self
                    .checkpoint_metas(&record.name)
                    .into_iter()
                    .map(|meta| NodeMeta {
                        id: meta.id,
                        parent: meta.parent,
                        kind: meta.kind,
                        stage: meta.stage,
                        label: meta.label,
                        created_at: meta.created_at,
                        repo: meta.repo,
                    })
                    .collect(),
            })
            .collect()
    }

    /// What the operation log has registered as evidence, oldest first.
    /// `None` when there is no log to ask or it cannot be read through:
    /// then it is not known, which is not the same as "nothing".
    pub(crate) fn registered_evidence(&self) -> Option<Arc<Vec<crate::evidence::Registered>>> {
        let oplog = self.oplog.get()?;
        oplog.registered_evidence()
    }

    /// The nodes the registered evidence refers to.
    pub fn evidence_links(&self) -> nodes::evidence::EvidenceLinks {
        use nodes::evidence::{read_links, Registered};
        let dir = self.config.home.join("evidence");
        let Some(oplog) = self.oplog.get() else {
            return read_links(&dir, Registered::NotAsked);
        };
        self.evidence_links.at(
            oplog.last_seq(),
            || match self.registered_evidence() {
                Some(registered) => {
                    let ids: Vec<String> = registered.iter().map(|one| one.id.clone()).collect();
                    read_links(&dir, Registered::Known(&ids))
                }
                None => read_links(&dir, Registered::Unknown),
            },
            |links| links.unreadable.is_empty(),
        )
    }

    /// `env.tree`: the whole tree a workspace belongs to. Read-only; an
    /// archived workspace answers like any other.
    pub fn tree(&self, params: &EnvTreeParams, session: &str) -> Result<EnvTreeResult, ApiError> {
        let name = self.resolve(params.env.as_deref(), session)?;
        let evidence = self.evidence_links();
        let mut tree =
            nodes::tree::tree_of(&name, &self.node_data(), &evidence.links).ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("workspace `{name}` does not exist"),
                )
            })?;
        // The confirmation marks (M4 contract Q5 item 3).
        let reviews = self.reviews().all();
        for node in &mut tree.nodes {
            node.review =
                crate::review::ReviewStore::mark_of(&reviews, &node.workspace, &node.checkpoint);
        }
        Ok(tree)
    }

    /// The requests for the user's confirmation (M4 contract Q5).
    pub fn reviews(&self) -> &crate::review::ReviewStore {
        &self.reviews
    }

    /// The part of `summary` the supervisor knows: workspaces, budget and
    /// running jobs. The caller adds the last verdict that was not `pass`.
    pub fn summary_input(
        &self,
        last_not_pass: Option<nodes::summary::LastVerdict>,
    ) -> nodes::summary::SummaryInput {
        let live: Vec<nodes::summary::LiveWorkspace> = self
            .records()
            .values()
            .filter(|record| record.is_active())
            .map(|record| nodes::summary::LiveWorkspace {
                name: record.name.clone(),
                memory_mb: record.memory_mb,
            })
            .collect();
        let budget = nodes::summary::BudgetUse {
            count: live.len(),
            max_count: self.config.limits.max_count,
            memory_mb: live.iter().map(|workspace| workspace.memory_mb).sum(),
            max_memory_mb: self.config.limits.max_memory_mb,
        };
        nodes::summary::SummaryInput {
            workspaces: self.node_data(),
            live,
            budget,
            jobs: self.jobs.running_for_summary(),
            last_not_pass,
            reviews: self.review_digest(),
        }
    }

    fn review_digest(&self) -> nodes::summary::ReviewDigest {
        let all = self.reviews().all();
        let waiting = all
            .iter()
            .filter(|record| record.state == ReviewState::Waiting)
            .count();
        let mut decided: Vec<nodes::summary::DecidedReview> = all
            .into_iter()
            .filter_map(|record| {
                Some(nodes::summary::DecidedReview {
                    decided_at: record.decided_at?,
                    confirmed: record.state == ReviewState::Confirmed,
                    node: NodeRef::new(&record.env, &record.node),
                    review: record.review,
                    note: record.note,
                })
            })
            .collect();
        // Most recently decided first; the timestamps have one format.
        decided.sort_by(|a, b| b.decided_at.cmp(&a.decided_at));
        nodes::summary::ReviewDigest { waiting, decided }
    }

    /// `review.request` (M4 contract Q5 item 1): the node must be one of the
    /// workspace's checkpoints.
    pub fn review_request(
        &self,
        params: &ReviewRequestParams,
        session: &str,
    ) -> Result<ReviewRequestResult, ApiError> {
        let name = self.resolve(params.env.as_deref(), session)?;
        let workspaces = self.node_data();
        let workspace = workspaces
            .iter()
            .find(|workspace| workspace.name == name)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("workspace `{name}` does not exist"),
                )
            })?;
        if !workspace.has(&params.node) {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("workspace `{name}` has no checkpoint `{}`", params.node),
            )
            .with_next(format!("sysemble env tree {name}")));
        }
        let record = self
            .reviews()
            .request(&name, &params.node, session, params.note.clone())?;
        Ok(ReviewRequestResult {
            review: record.review,
            env: record.env,
            node: record.node,
            state: record.state,
        })
    }

    /// `summary`.
    pub fn summary(&self) -> SummaryResult {
        SummaryResult {
            text: nodes::summary::summary_text(&self.summary_input(self.last_not_pass())),
        }
    }

    /// Where the operation log stood when `checkpoint` of `name` was made
    /// (contract L12); `None` when it was not recorded.
    pub(crate) fn oplog_seq_of(&self, name: &str, checkpoint: &str) -> Option<u64> {
        self.checkpoint_metas(name)
            .into_iter()
            .find(|meta| meta.id == checkpoint)
            .and_then(|meta| meta.oplog_seq)
    }

    /// Where the baselines are: as configured, else the app's resources.
    pub(crate) fn baselines_dir(&self) -> Option<PathBuf> {
        self.config.baselines.clone().or_else(|| {
            self.config
                .app_resources
                .as_ref()
                .map(|resources| resources.join("baselines"))
        })
    }

    /// Parse a check definition the way a verdict does.
    pub(crate) fn parse_check_definition(
        text: &[u8],
    ) -> Result<sysemble_api::CheckDefinition, ApiError> {
        checks::parse_check(text)
    }

    fn checkpoint_metas(&self, name: &str) -> Vec<checkpoint::CheckpointMeta> {
        let mut metas = Vec::new();
        if let Ok(entries) = fs::read_dir(self.checkpoint_paths(name)) {
            for entry in entries.flatten() {
                // Only published checkpoints: a directory in the making has
                // a temporary name.
                let Some(directory) = entry.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                if checkpoint::checkpoint_number(&directory).is_none() {
                    continue;
                }
                let Ok(bytes) = fs::read(entry.path().join("meta.json")) else {
                    continue;
                };
                let Ok(meta) = serde_json::from_slice::<checkpoint::CheckpointMeta>(&bytes) else {
                    continue;
                };
                if meta.id == directory {
                    metas.push(meta);
                }
            }
        }
        metas.sort_by_key(|meta| checkpoint::checkpoint_number(&meta.id));
        metas
    }

    /// What the repository looks like right now, for a checkpoint's record
    /// (contract L12). The commit is read from the shared directory's files
    /// by the runtime itself — never by running `git` on the host. Whether
    /// there are uncommitted changes is asked inside the workspace, and only
    /// while it runs. Either answer may be missing; that is never an error.
    fn repo_point(
        &self,
        record: &WorkspaceRecord,
        access: &WorkspaceAccess,
        running: bool,
    ) -> RepoPoint {
        if record.repo.mode == "none" || record.repo.host.is_empty() {
            return RepoPoint::UNKNOWN;
        }
        let commit = nodes::repo::read_commit(Path::new(&record.repo.host));
        let dirty = if running {
            let request = ExecRequest {
                argv: vec![
                    "sh".to_string(),
                    "-c".to_string(),
                    REPO_DIRTY_SCRIPT.to_string(),
                ],
                env: BTreeMap::new(),
                timeout: Some(REPO_DIRTY_TIMEOUT),
            };
            match self.config.executor.capture(access, &request) {
                Ok(output) if output.exit_code == 0 => Some(!output.stdout.is_empty()),
                _ => None,
            }
        } else {
            None
        };
        RepoPoint { commit, dirty }
    }

    pub fn finish(
        &self,
        params: &EnvFinishParams,
        session: &str,
    ) -> Result<EnvFinishResult, ApiError> {
        let mut names: Vec<String> = self
            .records()
            .values()
            .filter(|record| record.session == session && !record.is_archived())
            .map(|record| record.name.clone())
            .collect();
        let pending: Vec<String> = self
            .pending_ups
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, pending_session)| pending_session.as_str() == session)
            .map(|(name, _)| name.clone())
            .collect();
        for name in pending {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let mut outcomes = Vec::new();
        for name in names {
            if params.keep.iter().any(|keep| keep == &name) {
                outcomes.push(FinishOutcome {
                    env: name,
                    action: FinishAction::Kept,
                    error: None,
                });
                continue;
            }
            if self
                .pending_ups
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains_key(&name)
            {
                let error = ApiError::new(
                    ErrorCode::SysembleBusy,
                    format!("workspace `{name}` is busy with env.up"),
                )
                .with_next("wait for the current operation to finish, then retry");
                let error = self.annotate_busy(&name, error);
                outcomes.push(FinishOutcome {
                    env: name,
                    action: FinishAction::Skipped,
                    error: Some(format!("workspace is busy: {}", error.message)),
                });
                continue;
            }
            let owner = self.paths(&name).read_ownership().owner();
            if matches!(owner, Owner::User | Owner::AgentToUser) {
                outcomes.push(FinishOutcome {
                    env: name,
                    action: FinishAction::Skipped,
                    error: Some("user is in control".to_string()),
                });
                continue;
            }
            match self.try_exclusive(&name, "env.finish") {
                Ok(_reservation) => match self.stop_workspace(&name) {
                    Ok(()) => outcomes.push(FinishOutcome {
                        env: name,
                        action: FinishAction::Stopped,
                        error: None,
                    }),
                    Err(error) => outcomes.push(FinishOutcome {
                        env: name,
                        action: FinishAction::Failed,
                        error: Some(error.message),
                    }),
                },
                Err(error) if error.code == ErrorCode::SysembleBusy => {
                    outcomes.push(FinishOutcome {
                        env: name,
                        action: FinishAction::Skipped,
                        error: Some(format!("workspace is busy: {}", error.message)),
                    })
                }
                Err(error) => outcomes.push(FinishOutcome {
                    env: name,
                    action: FinishAction::Failed,
                    error: Some(error.message),
                }),
            }
        }
        Ok(EnvFinishResult { outcomes })
    }

    fn stop_workspace(&self, name: &str) -> Result<(), ApiError> {
        // The ways in go first, those of its targets too (design 0029 §6).
        self.close_forwards(name, None, forwards::ForwardEnd::Stop);
        // Attached credentials come off whatever the reason for the stop:
        // down, restore, reset, rm, finish, shutdown (M4 contract Q7 item 3).
        self.credentials_off(name);
        // Whatever target ran inside stops with the machine it ran in and
        // stays (contract N5); what replaces or removes the disk forgets it.
        self.stop_targets(name);
        // An archived workspace has nothing running, and its record must
        // keep saying `archived`.
        if self
            .records()
            .get(name)
            .is_some_and(WorkspaceRecord::is_archived)
        {
            return Ok(());
        }
        let access_cleanup = self.records().get(name).map(|record| self.access(record));
        let mut helper = self
            .helpers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(name);
        if let Some(helper) = helper.as_mut() {
            let _ = helper.stop(self.config.helper_shutdown_timeout);
        } else {
            // After a restart there is no control channel; use signals.
            let record = self.records().get(name).cloned();
            if let Some(record) = record {
                if let Some(identity) = record.helper {
                    if sysemble_env::alive(identity.pid) {
                        let _ = sysemble_env::terminate(identity.pid);
                        if !sysemble_env::wait_gone(identity.pid, Duration::from_secs(10)) {
                            let _ = sysemble_env::force_stop(identity.pid);
                            let _ = sysemble_env::wait_gone(identity.pid, Duration::from_secs(2));
                        }
                    }
                }
            }
        }
        self.windows.reset(&window::WindowKey::workspace(name));
        let paths = self.paths(name);
        let mut record = self.records().get(name).cloned();
        if let Some(record) = record.as_mut() {
            record.state = "stopped".to_string();
            record.helper = None;
            write_record(&paths, record).map_err(|error| {
                ApiError::internal(format!("cannot write workspace.json: {error}"))
            })?;
            self.records().insert(name.to_string(), record.clone());
        }
        if let Some(access) = access_cleanup {
            crate::exec::ssh::remove_control_socket(&access);
        }
        Ok(())
    }

    pub fn job_env(&self, job: &str) -> Option<String> {
        self.jobs.job_env(job)
    }

    /// Paths for a validation-machine instance. The runner owns the directory
    /// layout; this helper only centralizes `runners/<id>/`.
    pub fn runner_paths(&self, id: &str) -> RunnerPaths {
        let dir = self.config.home.join("runners").join(id);
        RunnerPaths {
            id: id.to_string(),
            control: dir.join("control"),
            ssh: dir.join("ssh"),
            logs: dir.join("logs"),
            dir,
        }
    }

    /// Rotating address allocation for a validation machine.
    pub fn allocate_guest_address(&self, id: &str) -> Result<String, ApiError> {
        let leases = self.leases.lock().unwrap_or_else(|p| p.into_inner());
        leases
            .allocate(id, self.config.probe.as_ref())
            .map(|address| address.to_string())
    }

    pub fn release_guest_address(&self, id: &str) -> Result<(), ApiError> {
        self.leases
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .release(id)
    }

    /// Deliver and verify the guest tool for an arbitrary access record (also
    /// used by the runner).
    pub fn deliver_guest_tool(&self, access: &WorkspaceAccess) -> Result<PathBuf, ApiError> {
        let tool = self.guest_tool()?;
        self.config
            .executor
            .deliver_tool(access, &tool, GUEST_TOOL)
            .map_err(|error| {
                ApiError::new(
                    ErrorCode::SysembleGuestUnreachable,
                    format!("cannot deliver sysemble-guest: {error}"),
                )
            })?;
        Ok(PathBuf::from(GUEST_TOOL))
    }

    /// Write the runner's authorized key into its control directory.
    pub fn write_runner_authorized_key(
        &self,
        paths: &RunnerPaths,
        public_key: &str,
    ) -> Result<(), ApiError> {
        paths.ensure().map_err(|error| {
            ApiError::internal(format!("cannot create {}: {error}", paths.dir.display()))
        })?;
        write_bytes_atomic(
            &paths.control.join("authorized_keys"),
            format!("{}\n", public_key.trim()).as_bytes(),
        )
        .map_err(|error| ApiError::internal(format!("cannot write authorized_keys: {error}")))
    }

    /// Disk path of one checkpoint; the runner can clone this path.
    pub fn checkpoint_disk_path(&self, env: &str, checkpoint: &str) -> Option<PathBuf> {
        let path = self
            .paths(env)
            .dir
            .join("checkpoints")
            .join(checkpoint)
            .join("disk.img");
        path.is_file().then_some(path)
    }

    /// Make a checkpoint for a workspace the runner created.
    pub fn temporary_checkpoint(&self, env: &str, label: Option<&str>) -> Result<String, ApiError> {
        let params = EnvCheckpointParams {
            env: Some(env.to_string()),
            label: label.map(str::to_string),
            stage: None,
        };
        // Where the log stands: the request this checkpoint is taken for
        // (`verify.run`) was recorded before its job got this far.
        let context = CheckpointContext {
            kind: Some(CheckpointKind::Auto),
            oplog_seq: self.oplog().ok().map(|oplog| oplog.last_seq()),
            over_commands: false,
        };
        Ok(self.checkpoint_with(&params, "runner", context)?.checkpoint)
    }

    /// K15 read-only settings.
    pub fn settings(&self) -> SupervisorSettings {
        SupervisorSettings {
            helper_program: self.config.helper_program.clone(),
            helper_from_development_override: self.config.helper_from_development_override,
            default_image_ref: self.config.default_image_ref.clone(),
            max_workspaces: self.config.limits.max_count,
            max_memory_mb: self.config.limits.max_memory_mb,
        }
    }

    /// Whether an operation currently holds this workspace's reservation.
    pub fn workspace_busy(&self, name: &str) -> bool {
        self.locks.is_reserved(name)
    }

    /// Remove leases for names that have no workspace directory (K15). Names
    /// whose directory still exists are skipped. Returns the number removed.
    pub fn remove_stale_leases<S: AsRef<str>>(&self, names: &[S]) -> usize {
        let ids: Vec<String> = names
            .iter()
            .filter(|name| {
                !self
                    .config
                    .home
                    .join("workspaces")
                    .join(name.as_ref())
                    .is_dir()
            })
            .map(|name| name.as_ref().to_string())
            .collect();
        if ids.is_empty() {
            return 0;
        }
        let removed = {
            let leases = self.leases.lock().unwrap_or_else(|p| p.into_inner());
            leases.remove_many(&ids)
        };
        match removed {
            Ok(count) => count,
            Err(error) => {
                eprintln!("sysemble-runtime: cannot remove stale leases: {error}");
                0
            }
        }
    }

    /// K15 image resolution. Search order: explicit config/env, `$SYSEMBLE_HOME/
    /// images/<name>-<version>/`, the app resources, then the repo build dir
    /// (only when its manifest ref matches).
    pub fn resolve_image(&self, reference: Option<&str>) -> Result<ResolvedImage, ApiError> {
        resolve_image_with_config(&self.config, reference)
            .map_err(|error| self.image_missing(error))
    }

    /// Like [`resolve_image`](Self::resolve_image), also telling `doctor`
    /// whether the development override supplied the image.
    pub fn resolve_image_with_origin(
        &self,
        reference: Option<&str>,
    ) -> Result<(ResolvedImage, bool), ApiError> {
        Ok((
            resolve_image_with_config(&self.config, reference)?,
            self.config.development_image_dir.is_some(),
        ))
    }

    pub(crate) fn record(&self, name: &str) -> Option<WorkspaceRecord> {
        self.records().get(name).cloned()
    }

    /// Internal helper controls used by the checkpoint round (M1-8).
    pub fn pause(&self, name: &str) -> Result<helper::HelperReply, ApiError> {
        self.helper_command(name, "pause")
    }

    pub fn resume(&self, name: &str) -> Result<helper::HelperReply, ApiError> {
        let reply = self.helper_command(name, "resume")?;
        if let Ok((_, access)) = self.ready_access(name) {
            let _ = self.config.executor.sync_clock(&access);
        }
        Ok(reply)
    }

    pub fn helper_status(&self, name: &str) -> Result<helper::HelperReply, ApiError> {
        self.helper_command(name, "status")
    }

    /// One question to a workspace's helper and its answer; the error is
    /// what the helper said, or why it could not be asked.
    fn helper_ask(&self, name: &str, question: &Value) -> Result<Value, String> {
        let mut helpers = self.helpers.lock().unwrap_or_else(|p| p.into_inner());
        let helper = helpers
            .get_mut(name)
            .ok_or_else(|| format!("workspace `{name}` has no live helper"))?;
        helper
            .ask(question, Duration::from_secs(5))
            .map_err(|error| match error {
                helper::HelperError::Control(said) => said,
                other => other.to_string(),
            })
    }

    fn frame_lock(&self, name: &str) -> Arc<std::sync::Mutex<()>> {
        Arc::clone(
            self.frame_locks
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .entry(name.to_string())
                .or_default(),
        )
    }

    fn kept_frame(&self, name: &str) -> Option<frame::Kept> {
        self.frames
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(name)
            .cloned()
    }

    fn keep_frame(&self, name: &str, kept: frame::Kept) {
        self.frames
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(name.to_string(), kept);
    }

    /// Forget the kept frame of a workspace and what a helper may have left
    /// of one on disk: when its machine starts and when it goes away.
    fn forget_frame(&self, name: &str) {
        self.frames
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(name);
        frame::clear_files(&self.paths(name));
    }

    pub(crate) fn helper_command(
        &self,
        name: &str,
        command: &str,
    ) -> Result<helper::HelperReply, ApiError> {
        let mut helpers = self.helpers.lock().unwrap_or_else(|p| p.into_inner());
        let helper = helpers.get_mut(name).ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("workspace `{name}` has no live helper"),
            )
        })?;
        helper
            .send(command, Duration::from_secs(5))
            .map_err(|error| ApiError::internal(error.to_string()))
    }

    /// Shared reservation for a guest job status/logs/wait operation.
    pub fn job_shared(&self, job: &str, kind: &str) -> Result<Option<Reservation>, ApiError> {
        if self.jobs.is_guest(job) {
            if let Some(env) = self.jobs.job_env(job) {
                return Ok(Some(self.locks.try_shared(&env, kind)?));
            }
        }
        Ok(None)
    }

    pub fn cancel_job(&self, job: &str) -> Result<sysemble_api::JobCancelResult, ApiError> {
        if self.jobs.is_guest(job) {
            if let Some(env) = self.jobs.job_env(job) {
                let _reservation = self.locks.try_shared(&env, "job.cancel")?;
            }
        }
        self.jobs.cancel(job, self)
    }

    // ---- up ---------------------------------------------------------------

    pub fn up(
        self: &Arc<Self>,
        params: EnvUpParams,
        session: &str,
        cwd: &str,
    ) -> Result<EnvUpResult, ApiError> {
        let spec = self.up_checks(&params, session, cwd)?;
        self.up_start(spec, session, None)
    }

    /// Whether `env.up` with these parameters would start a workspace with
    /// its network on (the `network` gate, M4 contract Q4), after every
    /// check `env.up` makes before it starts anything (design 0017 §2).
    pub fn up_wants_network(
        &self,
        params: &EnvUpParams,
        session: &str,
        cwd: &str,
    ) -> Result<(bool, String), ApiError> {
        let spec = self.up_checks(params, session, cwd)?;
        Ok((spec.network == NetworkMode::On, spec.name))
    }

    /// `env.up` let go after the user approved it (M4 contract Q4 item 7):
    /// the checks again, then the same start, in the job that held it.
    pub fn up_approved(
        self: &Arc<Self>,
        params: &EnvUpParams,
        session: &str,
        cwd: &str,
        job: &str,
        decision: crate::approval::HeldDecision,
    ) -> Result<EnvUpResult, ApiError> {
        let spec = self.up_checks(params, session, cwd)?;
        self.up_start(spec, session, Some((job.to_string(), decision)))
    }

    /// Everything `env.up` checks before it reserves or starts anything.
    fn up_checks(
        &self,
        params: &EnvUpParams,
        session: &str,
        cwd: &str,
    ) -> Result<UpSpec, ApiError> {
        let params = params.clone();
        let spec = if params.from.is_some() {
            self.resolve_up_from(&params, session, cwd)?
        } else {
            let spec = self.resolve_up(&params, session, cwd)?;
            // An archived workspace keeps its name but can never run again.
            self.refuse_archived(&spec.name)?;
            // Booting it would take its disk past its kept memory.
            self.refuse_while_suspended(&spec.name)?;
            spec
        };
        if let Some(existing) = self.records().get(&spec.name).cloned() {
            if existing.state != "ready" {
                self.ensure_image_matches(&existing, &spec)?;
            }
        }
        if let Some(existing) = self.records().get(&spec.name).cloned() {
            let candidate = self.record_for(&spec);
            if existing.state == "ready" {
                let diff = existing.config_diff(&candidate);
                if !diff.is_empty() {
                    return Err(ApiError::invalid(format!(
                        "workspace `{}` is already running with a different configuration: {}",
                        spec.name,
                        diff.join("; ")
                    )));
                }
            }
        }
        if let Some(repo) = &spec.repo {
            shared_dir::refuse_more_than_a_project(repo, &self.config.user_homes)?;
        }
        // Budget is checked synchronously so `env up` can answer immediately.
        self.budget_fits(Some(&spec.name), spec.memory_mb)?;
        Ok(spec)
    }

    /// Reserve and start: a new job, or the held one once it is approved.
    fn up_start(
        self: &Arc<Self>,
        spec: UpSpec,
        session: &str,
        held: Option<(String, crate::approval::HeldDecision)>,
    ) -> Result<EnvUpResult, ApiError> {
        let name = spec.name.clone();
        let mut spec = spec;
        // From the moment the request is accepted until the new workspace
        // has its disk, the source must stay: `env.rm` on it is refused as
        // busy rather than allowed to remove the checkpoint being cloned.
        // The same holds when a workspace that came from a node is started
        // again while its disk is missing (a first start that failed early):
        // it will be cloned from its origin again.
        let clone_source: Option<String> = match &spec.from {
            Some(node) => Some(node.workspace.clone()),
            None => self
                .records()
                .get(&name)
                .filter(|_| !self.paths(&name).helper_disk().exists())
                .and_then(|record| record.origin.as_ref())
                .map(|origin| origin.workspace.clone()),
        };
        if let Some(source) = clone_source {
            spec.source_hold = Some(self.reserve_shared(&source, "env.up --from")?);
        }
        let reservation = self.try_exclusive(&name, "env.up")?;
        // The check that counts: another start may have been let in since
        // `up_checks` looked.
        let room = self.room_for_workspace(&name, spec.memory_mb)?;
        let pending = PendingUpGuard::new(
            Arc::clone(self),
            name.clone(),
            session.to_string(),
            reservation,
        );
        let supervisor = Arc::clone(self);
        let run = move |job: crate::jobs::HostJobContext| {
            let _pending = (pending, room);
            if let Some(pause) = supervisor.config.up_test_pause {
                std::thread::sleep(pause);
            }
            supervisor.run_up(spec, Some(&job))
        };
        let job = match held {
            None => self
                .jobs
                .spawn_host("env.up", Some(name.clone()), session, run)?,
            Some((job, decision)) => self.jobs.start_held_call(&job, decision, run)?,
        };
        Ok(EnvUpResult {
            job,
            name: Some(name),
        })
    }

    fn clone_origin_disk(
        &self,
        origin: &OriginRecord,
        paths: &WorkspacePaths,
    ) -> Result<Placed, ApiError> {
        // The caller holds the source (`up` takes the hold when it accepts
        // the request), so nothing is reserved here: a second hold on top of
        // the first could be refused for no reason when the source is busy
        // with ordinary commands.
        let source = self
            .checkpoint_disk_path(&origin.workspace, &origin.checkpoint)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!(
                        "workspace `{}` has no checkpoint `{}` any more",
                        origin.workspace, origin.checkpoint
                    ),
                )
            })?;
        let target = paths.helper_disk();
        let temp = target.with_extension("img.from-tmp");
        let _ = fs::remove_file(&temp);
        let placed = checkpoint::clone_disk(&source, &temp).map_err(|error| {
            let _ = fs::remove_file(&temp);
            ApiError::internal(format!(
                "cannot clone checkpoint {}:{}: {error}",
                origin.workspace, origin.checkpoint
            ))
        })?;
        fs::rename(&temp, &target).map_err(|error| {
            let _ = fs::remove_file(&temp);
            ApiError::internal(format!("cannot put the cloned disk in place: {error}"))
        })?;
        Ok(placed)
    }

    fn connect_with_retry(
        &self,
        access: &WorkspaceAccess,
        job: Option<&crate::jobs::HostJobContext>,
    ) -> Result<(), ApiError> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if job.is_some_and(|job| job.cancelled()) {
                return Err(ApiError::internal("cancelled by job.cancel"));
            }
            match self.config.executor.connect(access) {
                Ok(()) => return Ok(()),
                Err(ExecError::GuestUnreachable(message)) if Instant::now() < deadline => {
                    let _ = message;
                    std::thread::sleep(Duration::from_millis(250));
                }
                Err(ExecError::GuestUnreachable(message)) => {
                    return Err(ApiError::new(ErrorCode::SysembleGuestUnreachable, message))
                }
                Err(error) => return Err(ApiError::internal(error.to_string())),
            }
        }
    }

    /// Confirm a record that claims `ready` still has a live helper. A status
    /// timeout is *not* evidence of exit: the process may be busy. Only a real
    /// child exit, a boot-id mismatch, or a closed control channel is "Gone".
    fn helper_liveness(&self, name: &str) -> HelperLiveness {
        let record = match self.records().get(name).cloned() {
            Some(record) => record,
            None => return HelperLiveness::Gone("workspace record is missing".to_string()),
        };
        let expected_boot = record
            .helper
            .as_ref()
            .map(|helper| helper.boot_id.clone())
            .unwrap_or_default();
        if expected_boot.is_empty() {
            return HelperLiveness::Gone("workspace has no helper identity".to_string());
        }
        let state = self.paths(name).read_state();
        if !state.boot_id.is_empty() && state.boot_id != expected_boot {
            return HelperLiveness::Gone("state.json boot_id no longer matches".to_string());
        }
        let mut helpers = self.helpers.lock().unwrap_or_else(|p| p.into_inner());
        let Some(helper) = helpers.get_mut(name) else {
            let alive = record.helper.as_ref().is_some_and(|identity| {
                sysemble_env::alive(identity.pid)
                    && sysemble_env::command_line(identity.pid)
                        .is_some_and(|line| line.contains(name))
            });
            return if alive {
                HelperLiveness::Unresponsive(
                    "helper process is alive but its control channel is not attached yet"
                        .to_string(),
                )
            } else {
                HelperLiveness::Gone("helper process is not attached and is not alive".to_string())
            };
        };
        if !helper.is_running() {
            return HelperLiveness::Gone("helper process exited".to_string());
        }
        if helper.boot_id != expected_boot {
            return HelperLiveness::Gone("helper boot_id no longer matches".to_string());
        }
        match helper.send("status", Duration::from_secs(2)) {
            Ok(reply) if reply.state == "running" => HelperLiveness::Alive,
            Ok(reply) => HelperLiveness::Gone(format!("helper reported state `{}`", reply.state)),
            Err(HelperError::Timeout(_)) => HelperLiveness::Unresponsive(
                "no status reply within 2 seconds; retry may succeed".to_string(),
            ),
            Err(error) => {
                if !helper.is_running() {
                    HelperLiveness::Gone(format!("helper process exited: {error}"))
                } else {
                    HelperLiveness::Unresponsive(error.to_string())
                }
            }
        }
    }

    fn discard_helper(&self, name: &str) {
        if let Some(mut helper) = self
            .helpers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(name)
        {
            let _ = helper.stop(self.config.helper_shutdown_timeout);
        }
    }

    fn ensure_image_matches(
        &self,
        existing: &WorkspaceRecord,
        spec: &UpSpec,
    ) -> Result<(), ApiError> {
        let old = existing.image.disk_sha256.as_str();
        if old.is_empty() || spec.disk_sha256.is_empty() || old == spec.disk_sha256 {
            return Ok(());
        }
        Err(ApiError::invalid(format!(
            "workspace `{}` was created from base image `{}` with disk sha256 `{old}`, but the current image `{}` resolves to disk sha256 `{}`. Use `sysemble env reset {}` to rebuild the workspace disk from the current image, or `sysemble env rm {}` to remove it.",
            spec.name, existing.image.reference, spec.image_reference, spec.disk_sha256, spec.name, spec.name
        )))
    }

    /// `env.up --from <workspace>:<checkpoint>` (contract L12): always a new
    /// workspace, with the source's configuration unless a parameter says
    /// otherwise. When several things are wrong the first of these is
    /// reported: the request itself, the name being taken, the source not
    /// existing; the budget is checked after that by the caller.
    fn resolve_up_from(
        &self,
        params: &EnvUpParams,
        session: &str,
        cwd: &str,
    ) -> Result<UpSpec, ApiError> {
        let text = params.from.as_deref().unwrap_or_default();
        let Some(node) = NodeRef::parse(text) else {
            return Err(ApiError::invalid(format!(
                "`--from {text}` must be written <workspace>:<checkpoint>, for example dev:c4"
            )));
        };
        if params.file.is_some() {
            return Err(ApiError::invalid(
                "`--from` cannot be combined with `--file`: a workspace started from a node \
                 takes its configuration from the source workspace",
            ));
        }
        let Some(name) = params.name.clone() else {
            return Err(ApiError::invalid(
                "`--from` needs `--name`: a workspace started from a node is always a new \
                 one, and its name is not derived from a directory",
            ));
        };
        if !sysemble_api::is_env_name(&name) {
            return Err(ApiError::invalid(format!(
                "workspace name `{name}` does not match ^[a-z][a-z0-9-]{{0,31}}$"
            )));
        }
        let taken = self.records().contains_key(&name)
            || self
                .pending_ups
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains_key(&name);
        if taken {
            return Err(ApiError::invalid(format!(
                "the name `{name}` is taken; `--from` always makes a new workspace"
            ))
            .with_next("choose another name with --name"));
        }
        let source = self
            .records()
            .get(&node.workspace)
            .cloned()
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("workspace `{}` does not exist", node.workspace),
                )
            })?;
        if self
            .checkpoint_disk_path(&node.workspace, &node.checkpoint)
            .is_none()
        {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!(
                    "workspace `{}` has no checkpoint `{}`",
                    node.workspace, node.checkpoint
                ),
            ));
        }
        let mut spec = self.spec_from_record(&source, false)?;
        spec.name = name;
        spec.session = session.to_string();
        if let Some(cpus) = params.cpus {
            spec.cpus = cpus;
        }
        if let Some(memory_mb) = params.memory_mb {
            spec.memory_mb = memory_mb;
        }
        spec.network = self.network_asked(params.network, spec.network, &mut spec.warnings)?;
        // A display is not taken over from the source (MH contract Q3: off
        // unless asked for); who starts from a workspace with a desktop is
        // told that this one has none.
        let source_display = spec.display.take();
        spec.display = self.display_asked(params.display, &spec.image_dir)?;
        if spec.display.is_none() && source_display.is_some() && params.display.is_none() {
            spec.warnings.push(format!(
                "the source workspace `{}` has a display and this one has none; add `display` to get one",
                node.workspace
            ));
        }
        // The repository: the given one, else the source's. A source without
        // one gives a new workspace without one.
        let repo = shared_dir::asked(params.repo.as_deref(), cwd)?.or(spec.repo.clone());
        let repo_mode = match params.repo_mode {
            Some(mode) => mode,
            None if params.repo.is_some() && spec.repo_mode == RepoMode::None => RepoMode::Rw,
            None => spec.repo_mode,
        };
        if repo_mode != RepoMode::None && repo.is_none() {
            return Err(ApiError::invalid(format!(
                "the source workspace `{}` has no repository to take over; give --repo, or \
                 --repo-mode none",
                node.workspace
            )));
        }
        // Nor is its sound.
        spec.sound = sound_asked(params.sound, false, spec.display.is_some())?;
        spec.repo_mode = repo_mode;
        spec.repo = if repo_mode == RepoMode::None {
            None
        } else {
            repo
        };
        spec.from = Some(node);
        Ok(spec)
    }

    fn resolve_up(
        &self,
        params: &EnvUpParams,
        session: &str,
        cwd: &str,
    ) -> Result<UpSpec, ApiError> {
        let mut repo = shared_dir::asked(params.repo.as_deref(), cwd)?;
        let mut file_cpus = None;
        let mut file_memory_mb = None;
        let mut file_display = None;
        let mut file_sound = None;
        let mut image_override = None;
        let mut warnings = Vec::new();
        if let Some(file) = &params.file {
            let path = PathBuf::from(file);
            let path = if path.is_absolute() {
                path
            } else {
                PathBuf::from(cwd).join(path)
            };
            let loaded = sysemble_env::load_and_validate(&path)
                .map_err(|error| ApiError::invalid(format!("cannot read env.yaml: {error}")))?;
            if loaded.has_errors() {
                return Err(ApiError::invalid(format!(
                    "env.yaml has errors: {}",
                    sysemble_env::render_diagnostics(&loaded.diagnostics)
                )));
            }
            warnings.extend(loaded.warnings());
            // K14: the name is derived from repo (or client.cwd), not env.yaml.
            if repo.is_none() {
                repo = Some(loaded.repo_path());
            }
            file_cpus = loaded.cpus;
            file_memory_mb = loaded.memory_mb.map(u64::from);
            image_override = loaded.file.image.clone();
            file_sound = loaded.file.sound;
            file_display = loaded.file.display.map(|display| match display.size() {
                Some(size) => DisplayRequest::Size(DisplaySize {
                    width: size.width,
                    height: size.height,
                }),
                None => DisplayRequest::Switch(false),
            });
        }
        // Without one, the workspace of the directory the request came from.
        let here = PathBuf::from(cwd);
        let name = resolve_name(
            params.name.as_deref(),
            repo.as_deref().unwrap_or(here.as_path()),
        );
        if !sysemble_api::is_env_name(&name) {
            return Err(ApiError::invalid(format!(
                "workspace name `{name}` does not match ^[a-z][a-z0-9-]{{0,31}}$"
            )));
        }
        // A workspace that is there keeps what the request does not say; the
        // built-in values are for a new one only.
        let kept = self.records().get(&name).map(Kept::of);
        let cpus = params
            .cpus
            .or(file_cpus)
            .or(kept.as_ref().and_then(|kept| kept.cpus))
            .unwrap_or(4);
        let memory_mb = params
            .memory_mb
            .or(file_memory_mb)
            .or(kept.as_ref().and_then(|kept| kept.memory_mb))
            .unwrap_or(4096);
        let network = self.network_asked(
            params.network,
            kept.as_ref().map_or(NetworkMode::On, |kept| kept.network),
            &mut warnings,
        )?;
        let repo_mode = params.repo_mode.unwrap_or(match &kept {
            // It had none; whoever names one wants it.
            Some(kept) if kept.repo_mode == RepoMode::None && repo.is_some() => RepoMode::Rw,
            Some(kept) => kept.repo_mode,
            None => RepoMode::Rw,
        });
        let kept_repo = kept.as_ref().and_then(|kept| kept.repo.clone());
        let repo_path = match (repo, kept_repo) {
            (Some(repo), _) => repo,
            (None, Some(kept)) if repo_mode != RepoMode::None => {
                same_project(&name, params.name.is_some(), &kept, &here)?;
                kept
            }
            (None, _) => here,
        };
        let image = match image_override {
            Some(image) if is_image_path(&image) => {
                let directory = PathBuf::from(&image);
                let directory = if directory.is_absolute() {
                    directory
                } else {
                    PathBuf::from(cwd).join(directory)
                };
                load_image_dir(&directory, ImageSource::EnvDir, None)
                    .map_err(|error| ApiError::invalid(error.to_string()))?
            }
            Some(image) => self.resolve_image(Some(&image))?,
            None => self.resolve_image(None)?,
        };
        if !image
            .manifest
            .dev
            .as_ref()
            .is_some_and(|dev| dev.supports_env())
        {
            return Err(ApiError::invalid(format!(
                "image `{}` does not support the env runtime mode",
                image.reference
            )));
        }
        let ssh = image.manifest.dev.as_ref().and_then(|dev| dev.ssh.clone());
        // The display: what this request says, else what env.yaml says,
        // else what this workspace had when it last ran, else none.
        let display = match params.display.or(file_display) {
            Some(asked) => self.display_asked(Some(asked), &image.dir)?,
            None => {
                let kept = self.records().get(&name).and_then(|record| record.display);
                match kept {
                    Some(kept) => self.display_asked(
                        Some(DisplayRequest::Size(DisplaySize {
                            width: kept.width,
                            height: kept.height,
                        })),
                        &image.dir,
                    )?,
                    None => None,
                }
            }
        };
        let kept_sound = self.records().get(&name).is_some_and(|record| record.sound);
        let sound = sound_asked(params.sound.or(file_sound), kept_sound, display.is_some())?;
        let mut spec = UpSpec {
            display,
            sound,
            name,
            cpus,
            memory_mb,
            repo: if repo_mode == RepoMode::None {
                None
            } else {
                Some(repo_path)
            },
            repo_mode,
            network,
            image_reference: image.reference.clone(),
            image_dir: image.dir.clone(),
            base_ref: image.manifest.image_ref.clone(),
            disk_sha256: image
                .manifest
                .disk
                .as_ref()
                .map(|disk| disk.sha256.clone())
                .unwrap_or_default(),
            ssh_user: ssh
                .as_ref()
                .map(|ssh| ssh.user.clone())
                .filter(|user| !user.is_empty())
                .unwrap_or_else(|| "dev".to_string()),
            ssh_port: ssh
                .as_ref()
                .map(|ssh| ssh.port)
                .filter(|port| *port != 0)
                .unwrap_or(22),
            session: session.to_string(),
            warnings,
            allow_host_key_change: false,
            from: None,
            source_hold: None,
        };
        let before = self.records().get(&spec.name).cloned();
        if let Some(before) = before {
            let changes = before.settings_diff(&self.record_for(&spec));
            spec.warnings.extend(
                changes.iter().map(|change| {
                    crate::i18n::fill("和上次不一样：{change}", &[("change", change)])
                }),
            );
        }
        Ok(spec)
    }

    /// The display a request asks for, checked: the size is one that is
    /// offered, and the image starts a desktop when told to.
    fn display_asked(
        &self,
        asked: Option<DisplayRequest>,
        image_dir: &Path,
    ) -> Result<Option<record::DisplayRecord>, ApiError> {
        let Some(size) = asked.and_then(|asked| asked.size()) else {
            return Ok(None);
        };
        if let Some(problem) = size.problem() {
            return Err(ApiError::invalid(problem));
        }
        let with_desktop = load_image_dir(image_dir, ImageSource::EnvDir, None)
            .ok()
            .and_then(|image| image.manifest.dev)
            .is_some_and(|dev| dev.display);
        if !with_desktop && !self.config.display_without_desktop {
            return Err(ApiError::invalid(format!(
                "the image in {} has no desktop: a workspace with a display needs image 0.5.0 or later",
                image_dir.display()
            ))
            .with_next("start the workspace without `display`, or install a newer image"));
        }
        Ok(Some(record::DisplayRecord {
            width: size.width,
            height: size.height,
        }))
    }

    fn record_for(&self, spec: &UpSpec) -> WorkspaceRecord {
        WorkspaceRecord {
            display: spec.display,
            sound: spec.sound,
            name: spec.name.clone(),
            id: String::new(),
            state: "ready".to_string(),
            address: None,
            mac: String::new(),
            cpus: spec.cpus,
            memory_mb: spec.memory_mb,
            repo: RepoConfig {
                host: spec
                    .repo
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default(),
                guest: "/work".to_string(),
                mode: match spec.repo_mode {
                    RepoMode::Rw => "rw",
                    RepoMode::Ro => "ro",
                    RepoMode::None => "none",
                }
                .to_string(),
            },
            network: match spec.network {
                NetworkMode::On => "on",
                NetworkMode::Off => "off",
            }
            .to_string(),
            credentials: "none".to_string(),
            session: spec.session.clone(),
            created_at: String::new(),
            image: ImageRecord {
                reference: spec.image_reference.clone(),
                dir: spec.image_dir.display().to_string(),
                base_ref: spec.base_ref.clone(),
                disk_sha256: spec.disk_sha256.clone(),
            },
            ssh: SshRecord {
                user: spec.ssh_user.clone(),
                port: spec.ssh_port,
                key: String::new(),
                known_hosts: String::new(),
                command: String::new(),
                via: None,
            },
            helper: None,
            host_public_key: None,
            head: None,
            checkpoint_seq: 0,
            origin: spec.from.as_ref().map(|node| OriginRecord {
                workspace: node.workspace.clone(),
                checkpoint: node.checkpoint.clone(),
            }),
            warnings: Vec::new(),
        }
    }

    fn run_up(
        &self,
        spec: UpSpec,
        job: Option<&crate::jobs::HostJobContext>,
    ) -> Result<Value, ApiError> {
        let mut spec = spec;
        // Whatever way this returns, the hold on the source ends with it;
        // on the way that succeeds it ends earlier, right after the clone.
        let mut source_hold = spec.source_hold.take();
        if self.config.up_test_panic_before_record {
            panic!("injected env.up panic before record");
        }
        if self.config.up_test_fail_before_record {
            return Err(ApiError::internal("injected env.up failure before record"));
        }
        // An existing machine that goes on running opens nothing new; it is
        // answered below.
        if !self
            .records()
            .get(&spec.name)
            .is_some_and(|record| record.state == "ready")
        {
            self.network_allowed(&spec.name, spec.network)?;
        }
        // It may have been suspended since the request was accepted.
        self.refuse_while_suspended(&spec.name)?;
        let paths = self.paths(&spec.name);
        paths.ensure().map_err(|error| {
            ApiError::internal(format!("cannot create workspace directory: {error}"))
        })?;
        let existing = paths.read_record();
        if let Some(existing) = &existing {
            if existing.state != "ready" {
                self.ensure_image_matches(existing, &spec)?;
            }
            if existing.state == "ready" {
                let candidate = self.record_for(&spec);
                let diff = existing.config_diff(&candidate);
                if !diff.is_empty() {
                    return Err(ApiError::invalid(format!(
                        "workspace `{}` is already running with a different configuration: {}",
                        spec.name,
                        diff.join("; ")
                    )));
                }
                match self.helper_liveness(&spec.name) {
                    HelperLiveness::Alive => {
                        if existing.image.disk_sha256.is_empty() && !spec.disk_sha256.is_empty() {
                            let mut updated = existing.clone();
                            updated.image.reference = spec.image_reference.clone();
                            updated.image.dir = spec.image_dir.display().to_string();
                            updated.image.base_ref = spec.base_ref.clone();
                            updated.image.disk_sha256 = spec.disk_sha256.clone();
                            let _ = write_record(&paths, &updated);
                            self.records().insert(spec.name.clone(), updated.clone());
                        }
                        let mut status = serde_json::to_value(self.status_of(existing, true))
                            .unwrap_or(Value::Null);
                        if let Some(object) = status.as_object_mut() {
                            object.insert("state".to_string(), json!("ready"));
                        }
                        return Ok(status);
                    }
                    HelperLiveness::Unresponsive(message) => {
                        return Err(ApiError::new(
                            ErrorCode::SysembleBusy,
                            format!(
                                "workspace `{}` helper is temporarily unresponsive: {message}",
                                spec.name
                            ),
                        )
                        .with_next("retry shortly; the workspace state was not changed"));
                    }
                    HelperLiveness::Gone(_) => {
                        self.ensure_image_matches(existing, &spec)?;
                    }
                }
                // The record says ready but the helper is gone.
                self.discard_helper(&spec.name);
                let mut stopped = existing.clone();
                stopped.state = "stopped".to_string();
                stopped.helper = None;
                let _ = write_record(&paths, &stopped);
                self.records().insert(spec.name.clone(), stopped);
            }
        }
        let created_at = existing
            .as_ref()
            .map(|record| record.created_at.clone())
            .unwrap_or_else(now_timestamp);
        let id = existing
            .as_ref()
            .map(|record| record.id.clone())
            .unwrap_or_else(|| short_id(&spec.name, &created_at));
        let mac = existing
            .as_ref()
            .map(|record| record.mac.clone())
            .filter(|mac| !mac.is_empty())
            .unwrap_or_else(|| mac_for(&spec.name, &created_at));
        let mut record = self.record_for(&spec);
        record.id = id.clone();
        record.created_at = created_at;
        record.mac = mac;
        record.warnings = spec.warnings.clone();
        if let Some(existing) = &existing {
            record.head = existing.head.clone();
            record.checkpoint_seq = existing.checkpoint_seq;
            // Where a workspace came from does not change when it is started
            // again.
            record.origin = existing.origin.clone();
        }
        record.state = "creating".to_string();
        write_record(&paths, &record)
            .map_err(|error| ApiError::internal(format!("cannot write workspace.json: {error}")))?;
        self.records().insert(spec.name.clone(), record.clone());
        if !paths.ownership_json().exists() {
            paths
                .write_ownership(&OwnershipRecord {
                    owner: "agent".to_string(),
                    since: now_timestamp(),
                    session: spec.session.clone(),
                })
                .map_err(|error| {
                    ApiError::internal(format!("cannot write ownership.json: {error}"))
                })?;
        }
        if let Some(job) = job {
            job.progress("resolving address")?;
        }
        let address = {
            let leases = self.leases.lock().unwrap_or_else(|p| p.into_inner());
            leases.allocate(&spec.name, self.config.probe.as_ref())?
        };
        record.address = Some(address.to_string());
        record.state = "starting".to_string();
        write_record(&paths, &record)
            .map_err(|error| ApiError::internal(format!("cannot write workspace.json: {error}")))?;
        self.records().insert(spec.name.clone(), record.clone());

        let cleanup = |error: ApiError| {
            // K16/M1-15 §4.6: a failed creation keeps its lease for this name
            // so the visible failed record can be retried without moving.
            if let Some(mut helper) = self
                .helpers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&spec.name)
            {
                let _ = helper.stop(self.config.helper_shutdown_timeout);
            }
            if let Some(record) = self.records().get(&spec.name).cloned() {
                crate::exec::ssh::remove_control_socket(&self.access(&record));
            }
            let mut failed = self
                .records()
                .get(&spec.name)
                .cloned()
                .unwrap_or_else(|| self.record_for(&spec));
            failed.state = "failed".to_string();
            if !failed
                .warnings
                .iter()
                .any(|warning| warning == &error.message)
            {
                failed.warnings.push(error.message.clone());
            }
            let _ = write_record(&paths, &failed);
            self.records().insert(spec.name.clone(), failed);
            error
        };

        let key = match self
            .config
            .keys
            .ensure(&paths.dir, &paths.ssh(), &spec.name)
        {
            Ok(key) => key,
            Err(error) => return Err(cleanup(ApiError::internal(error))),
        };
        record.ssh.key = key.private.display().to_string();
        record.ssh.known_hosts = paths.ssh().join("known_hosts").display().to_string();
        record.ssh.command = shown_ssh_command(&record.ssh, address);
        if let Err(error) = self.write_control_inputs(&paths, &record, &key, address) {
            return Err(cleanup(error));
        }
        // A workspace started from a node gets its disk from that checkpoint.
        // Without this the helper would make a fresh disk from the base
        // image — also on a retry after the first attempt failed before the
        // disk was there.
        if let Some(origin) = &record.origin {
            if !paths.helper_disk().exists() {
                match self.clone_origin_disk(origin, &paths) {
                    Ok(placed) => checkpoint::say_if_copied(&mut record.warnings, placed),
                    Err(error) => return Err(cleanup(error)),
                }
            }
        }
        // The new disk is in place (or was never needed): the source is free
        // again, long before the new workspace has finished starting.
        drop(source_hold.take());
        let helper_spec = HelperSpec {
            program: self.config.helper_program.clone(),
            image_dir: spec.image_dir.clone(),
            state_dir: paths.dir.clone(),
            control_dir: paths.control(),
            name: spec.name.clone(),
            cpus: spec.cpus,
            memory_mb: spec.memory_mb,
            mac: record.mac.clone(),
            repo: spec.repo.clone(),
            repo_ro: spec.repo_mode == RepoMode::Ro,
            mode: None,
            extra_disk: None,
            egress_off: spec.network == NetworkMode::Off,
            shutdown_timeout: self.config.helper_shutdown_timeout,
            log_path: paths.helper_log(),
            display: spec.display.map(|display| (display.width, display.height)),
            window: self.workspace_window(&spec.name, spec.display),
            sound: spec.sound,
        };
        if job.is_some_and(|job| job.cancelled()) {
            return Err(cleanup(ApiError::internal("cancelled by job.cancel")));
        }
        if let Some(job) = job {
            job.progress("starting helper")?;
        }
        // The one place every start of a workspace goes through.
        if let Err(error) = self.network_opens(&spec.name, spec.network) {
            return Err(cleanup(error));
        }
        let mut helper = match Helper::launch(&helper_spec) {
            Ok(helper) => helper,
            Err(error) => return Err(cleanup(ApiError::internal(error.to_string()))),
        };
        let ready = match helper.wait_ready(self.config.ready_timeout) {
            Ok(ready) => ready,
            Err(error) => {
                let _ = helper.stop(self.config.helper_shutdown_timeout);
                return Err(cleanup(ApiError::new(
                    ErrorCode::SysembleGuestUnreachable,
                    error.to_string(),
                )));
            }
        };
        if job.is_some_and(|job| job.cancelled()) {
            let _ = helper.stop(self.config.helper_shutdown_timeout);
            return Err(cleanup(ApiError::internal("cancelled by job.cancel")));
        }
        for warning in &ready.warnings {
            if !record.warnings.contains(warning) {
                record.warnings.push(warning.clone());
            }
        }
        let guest_ip = if ready.guest_ip.is_empty() {
            read_trimmed(&paths.control().join("ip.txt"))
        } else {
            ready.guest_ip.clone()
        };
        if guest_ip != address.to_string() {
            let _ = helper.stop(self.config.helper_shutdown_timeout);
            return Err(cleanup(ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                format!("guest reported address `{guest_ip}` but the lease is {address}"),
            )));
        }
        if let Some(job) = job {
            job.progress("checking host key")?;
        }
        let host_key = match read_trimmed(&paths.control().join("host_ed25519.pub")) {
            key if key.starts_with("ssh-ed25519 ") => key,
            _ => {
                let _ = helper.stop(self.config.helper_shutdown_timeout);
                return Err(cleanup(ApiError::new(
                    ErrorCode::SysembleGuestUnreachable,
                    "guest host key is missing or malformed",
                )));
            }
        };
        if let Some(expected) = &record.host_public_key {
            if expected != &host_key && !spec.allow_host_key_change {
                let _ = helper.stop(self.config.helper_shutdown_timeout);
                return Err(cleanup(ApiError::new(
                    ErrorCode::SysembleGuestUnreachable,
                    "guest host key does not match the key recorded for this workspace",
                )));
            }
        }
        if job.is_some_and(|job| job.cancelled()) {
            let _ = helper.stop(self.config.helper_shutdown_timeout);
            return Err(cleanup(ApiError::internal("cancelled by job.cancel")));
        }
        record.host_public_key = Some(host_key.clone());
        record.helper = Some(record::HelperIdentity {
            pid: ready.pid,
            boot_id: ready.boot_id.clone(),
            started_at: ready.started_at.clone(),
        });
        record.ssh.known_hosts = paths.ssh().join("known_hosts").display().to_string();
        let mut known_as = address.to_string();
        if let Some(socket) = ready.ssh_socket {
            record.ssh.via = Some(record::SocketRoute {
                socket,
                helper: self.config.helper_program.display().to_string(),
            });
            record.ssh.command = shown_ssh_command(&record.ssh, address);
            // The runtime's name for a machine behind a socket; the address
            // is for whoever runs the command shown.
            known_as = format!("{known_as},{}", crate::exec::ssh::SOCKET_HOST);
        }
        let known_hosts = format!("{known_as} {host_key}\n");
        if let Err(error) =
            write_bytes_atomic(Path::new(&record.ssh.known_hosts), known_hosts.as_bytes())
        {
            let _ = helper.stop(self.config.helper_shutdown_timeout);
            return Err(cleanup(ApiError::internal(format!(
                "cannot write known_hosts: {error}"
            ))));
        }
        let access = self.access(&record);
        if job.is_some_and(|job| job.cancelled()) {
            let _ = helper.stop(self.config.helper_shutdown_timeout);
            return Err(cleanup(ApiError::internal("cancelled by job.cancel")));
        }
        if let Some(job) = job {
            job.progress("connecting")?;
        }
        if let Err(error) = self.connect_with_retry(&access, job) {
            let _ = helper.stop(self.config.helper_shutdown_timeout);
            return Err(cleanup(ApiError::new(
                error.code,
                format!(
                    "cannot establish the SSH master connection: {}",
                    error.message
                ),
            )));
        }
        let _ = self.config.executor.sync_clock(&access);
        // A machine that just started carries nothing (Q7 item 3).
        self.credentials_off(&spec.name);
        record.state = "ready".to_string();
        // Make the in-memory handle and the ready record visible together:
        // status/list must never observe ready-before-handle.
        let mut helpers = self.helpers.lock().unwrap_or_else(|p| p.into_inner());
        helpers.insert(spec.name.clone(), helper);
        let written = write_record(&paths, &record);
        if written.is_err() {
            if let Some(mut helper) = helpers.remove(&spec.name) {
                let _ = helper.stop(self.config.helper_shutdown_timeout);
            }
            drop(helpers);
            written.map_err(|error| {
                ApiError::internal(format!("cannot write workspace.json: {error}"))
            })?
        } else {
            drop(helpers);
        }
        self.records().insert(spec.name.clone(), record.clone());
        serde_json::to_value(self.status_of(&record, true))
            .map_err(|error| ApiError::internal(format!("cannot encode status: {error}")))
    }

    fn write_control_inputs(
        &self,
        paths: &WorkspacePaths,
        record: &WorkspaceRecord,
        key: &WorkspaceKey,
        address: Ipv4Addr,
    ) -> Result<(), ApiError> {
        let control = paths.control();
        for marker in ["ready", "failed", "ip.txt", "host_ed25519.pub"] {
            let _ = fs::remove_file(control.join(marker));
        }
        write_bytes_atomic(
            &control.join("authorized_keys"),
            format!("{}\n", key.public_text).as_bytes(),
        )
        .map_err(|error| ApiError::internal(format!("cannot write authorized_keys: {error}")))?;
        let uid_gid = format!(
            "{}:{}:{}\n",
            sysemble_env::uid(),
            sysemble_env::gid(),
            record.ssh.user
        );
        write_bytes_atomic(&control.join("uid_gid"), uid_gid.as_bytes())
            .map_err(|error| ApiError::internal(format!("cannot write uid_gid: {error}")))?;
        let network = self.config.network;
        write_bytes_atomic(&control.join("net"), network.net_line(address).as_bytes())
            .map_err(|error| ApiError::internal(format!("cannot write net: {error}")))?;
        Ok(())
    }

    fn access(&self, record: &WorkspaceRecord) -> WorkspaceAccess {
        access_for(&self.config.home, record)
    }

    fn ready_access(&self, name: &str) -> Result<(WorkspaceRecord, WorkspaceAccess), ApiError> {
        // An archived workspace has no guest and never will: say so, rather
        // than "not ready, start it" — whatever method asked.
        self.refuse_archived(name)?;
        self.refuse_while_suspended(name)?;
        // A command that will change/observe the guest must not proceed while
        // the helper control channel is temporarily unresponsive.
        self.observe_helper(name)?;
        let record = self.records().get(name).cloned().ok_or_else(|| {
            ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{name}`"))
        })?;
        if record.state != "ready" {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("workspace `{name}` is not ready (state {})", record.state),
            )
            .with_next("start or restore the workspace, then retry"));
        }
        let control_key = read_trimmed(&self.paths(name).control().join("host_ed25519.pub"));
        let expected = record.host_public_key.clone().unwrap_or_default();
        if control_key.is_empty() || (!expected.is_empty() && control_key != expected) {
            return Err(ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                "guest host key is missing or does not match the recorded key",
            ));
        }
        Ok((record.clone(), self.access(&record)))
    }

    // ---- exec / run / inspect ---------------------------------------------

    /// Atomically re-check ownership and take a shared command slot. This
    /// closes the window between the dispatch control hook and the handler.
    fn admit_shared(&self, name: &str, kind: &str, actor: Actor) -> Result<Reservation, ApiError> {
        let _guard = self
            .ownership_lock
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if matches!(actor, Actor::Agent) {
            let owner = self.paths(name).read_ownership().owner();
            if matches!(owner, Owner::User | Owner::AgentToUser) {
                return Err(ApiError::new(
                    ErrorCode::SysembleUserInControl,
                    format!("workspace `{name}` is controlled by the user"),
                )
                .with_next(format!(
                    "the user controls `{name}`. Do not retry or work around it; wait until the user hands control back."
                )));
            }
        }
        self.locks
            .try_shared(name, kind)
            .map_err(|error| self.annotate_busy(name, error))
    }

    pub fn exec(
        &self,
        params: &EnvExecParams,
        session: &str,
        actor: Actor,
        events: &EventSink,
    ) -> Result<EnvExecResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        if params.detach {
            return self.detach_exec(&name, params, actor);
        }
        let _reservation = self.admit_shared(&name, "env.exec", actor)?;
        let (record, access) = self.ready_access(&name)?;
        let mut env = self.credential_env(&name, &params.env_vars);
        env.extend(params.env_vars.clone());
        let request = ExecRequest {
            argv: params.argv.clone(),
            env,
            timeout: params.timeout_s.map(Duration::from_secs),
        };
        self.awake.enter().map_err(ApiError::internal)?;
        let result = self.config.executor.exec(&access, &request, events);
        self.awake.leave();
        let _ = record;
        match result {
            Ok(result) => Ok(EnvExecResult {
                exit_code: Some(result.exit_code),
                duration_ms: result.duration_ms,
                job: None,
            }),
            Err(ExecError::Timeout) => Err(ApiError::new(
                ErrorCode::SysembleTimeout,
                "command timed out",
            )),
            Err(ExecError::Cancelled) => Err(ApiError::internal("client disconnected")),
            Err(ExecError::GuestUnreachable(message)) => {
                Err(ApiError::new(ErrorCode::SysembleGuestUnreachable, message))
            }
            Err(ExecError::Failed(message)) => Err(ApiError::internal(message)),
        }
    }

    fn detach_exec(
        &self,
        name: &str,
        params: &EnvExecParams,
        actor: Actor,
    ) -> Result<EnvExecResult, ApiError> {
        let _reservation = self.admit_shared(name, "env.exec --detach", actor)?;
        let (record, _access) = self.ready_access(name)?;
        let _ = record;
        let mut env = self.credential_env(name, &params.env_vars);
        env.extend(params.env_vars.clone());
        let job = self.jobs.start_guest_job(
            name,
            &params.argv,
            &env,
            &self.paths(name).logs(),
            self.config.executor.as_ref(),
            self.access(&self.records()[name]),
        )?;
        Ok(EnvExecResult {
            exit_code: None,
            duration_ms: 0,
            job: Some(job),
        })
    }

    pub fn run(
        &self,
        params: &EnvRunParams,
        session: &str,
        actor: Actor,
        events: &EventSink,
    ) -> Result<EnvRunResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let _reservation = self.admit_shared(&name, "env.run", actor)?;
        let (record, access) = self.ready_access(&name)?;
        let steps = split_steps(&params.script).map_err(ApiError::invalid)?;
        if steps.is_empty() {
            return Ok(EnvRunResult {
                steps: Vec::new(),
                failed: false,
            });
        }
        self.awake.enter().map_err(ApiError::internal)?;
        static RUN_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let subdir = format!(
            "run-{}-{}",
            std::process::id(),
            RUN_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        let added = self.credential_env(&name, &BTreeMap::new());
        let results = self
            .config
            .executor
            .run_steps(&access, &steps, &subdir, &added, events);
        self.awake.leave();
        let _ = record;
        let results = results.map_err(exec_error)?;
        let failed = results.iter().any(|step| step.exit_code != 0);
        Ok(EnvRunResult {
            steps: results
                .into_iter()
                .map(
                    |StepResult {
                         name,
                         exit_code,
                         duration_ms,
                         stdout,
                         stderr,
                         stdout_raw,
                         stderr_raw,
                         stdout_dropped_bytes,
                         stderr_dropped_bytes,
                     }| RunStep {
                        stdout_b64: std::str::from_utf8(&stdout_raw)
                            .is_err()
                            .then(|| sysemble_api::base64_encode(&stdout_raw)),
                        stderr_b64: std::str::from_utf8(&stderr_raw)
                            .is_err()
                            .then(|| sysemble_api::base64_encode(&stderr_raw)),
                        name,
                        exit_code,
                        duration_ms,
                        stdout,
                        stderr,
                        stdout_dropped_bytes,
                        stderr_dropped_bytes,
                    },
                )
                .collect(),
            failed,
        })
    }

    pub fn inspect(
        &self,
        params: &EnvInspectParams,
        session: &str,
        actor: Actor,
        events: &EventSink,
    ) -> Result<EnvInspectResult, ApiError> {
        let name = self.resolve(params.env.as_deref(), session)?;
        let _reservation = self.admit_shared(&name, "env.inspect", actor)?;
        let (_, access) = self.ready_access(&name)?;
        let script = crate::inspect::COLLECTOR;
        let output = self
            .config
            .executor
            .inspect(&access, script, events)
            .map_err(exec_error)?;
        crate::inspect::parse(&output)
    }

    // ---- checkpoints, restore, reset ---------------------------------------

    fn trace(&self, stage: &str) {
        if let Some(trace) = &self.config.checkpoint_trace {
            trace
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(stage.to_string());
        }
    }

    /// K15/K14 guest tool lookup. Returns `None` when every location is
    /// missing; the caller decides how to report the missing tool.
    pub fn guest_tool_path(&self) -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Some(tool) = &self.config.guest_tool {
            candidates.push(tool.clone());
        }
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
        if let Some(checkout) = self.config.checkout() {
            candidates.push(checkout.join(built_guest_tool()));
        }
        candidates.into_iter().find(|candidate| candidate.is_file())
    }

    /// Where the guest tool of a packaged app belongs, there or not.
    pub(crate) fn packaged_guest_tool(&self) -> Option<PathBuf> {
        let resources = self.config.app_resources.as_ref()?;
        Some(resources.join("sysemble-guest"))
    }

    fn guest_tool(&self) -> Result<PathBuf, ApiError> {
        if let Some(tool) = self.guest_tool_path() {
            return Ok(tool);
        }
        let configured = self
            .config
            .guest_tool
            .as_ref()
            .map(|path| format!("configured path `{}`; ", path.display()))
            .unwrap_or_default();
        Err(ApiError::internal(format!(
            "sysemble-guest not found ({configured}looked for $SYSEMBLE_GUEST_TOOL, the app resources, and {}); build it with {BUILD_GUEST_TOOL}",
            built_guest_tool()
        )))
    }

    fn ensure_guest_tool(&self, access: &WorkspaceAccess) -> Result<(), ApiError> {
        let tool = self.guest_tool()?;
        self.config
            .executor
            .deliver_tool(access, &tool, checkpoint::GUEST_TOOL)
            .map_err(|error| {
                ApiError::new(
                    ErrorCode::SysembleGuestUnreachable,
                    format!("cannot deliver sysemble-guest: {error}"),
                )
            })?;
        Ok(())
    }

    fn checkpoint_paths(&self, name: &str) -> PathBuf {
        self.paths(name).dir.join("checkpoints")
    }

    pub fn checkpoints(
        &self,
        params: &EnvCheckpointsParams,
        session: &str,
    ) -> Result<EnvCheckpointsResult, ApiError> {
        let name = self.resolve(params.env.as_deref(), session)?;
        let record = self.records().get(&name).cloned().ok_or_else(|| {
            ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{name}`"))
        })?;
        let directory = self.checkpoint_paths(&name);
        let mut checkpoints = Vec::new();
        for meta in self.checkpoint_metas(&name) {
            let disk = directory.join(&meta.id).join("disk.img");
            let disk_bytes = fs::metadata(&disk)
                .map(|metadata| {
                    use std::os::unix::fs::MetadataExt;
                    metadata.blocks() * 512
                })
                .unwrap_or(0);
            checkpoints.push(CheckpointInfo {
                head: record.head.as_deref() == Some(meta.id.as_str()),
                id: meta.id,
                label: meta.label,
                parent: meta.parent,
                created_at: meta.created_at,
                disk_bytes,
                kind: meta.kind,
                stage: meta.stage,
                repo_commit: meta.repo.commit,
                repo_dirty: meta.repo.dirty,
            });
        }
        checkpoints.sort_by_key(|info| checkpoint::checkpoint_number(&info.id));
        Ok(EnvCheckpointsResult { checkpoints })
    }

    pub fn checkpoint(
        &self,
        params: &EnvCheckpointParams,
        session: &str,
    ) -> Result<EnvCheckpointResult, ApiError> {
        self.checkpoint_with(params, session, CheckpointContext::default())
    }

    pub fn checkpoint_with(
        &self,
        params: &EnvCheckpointParams,
        session: &str,
        context: CheckpointContext,
    ) -> Result<EnvCheckpointResult, ApiError> {
        if let Some(stage) = params.stage.as_deref() {
            if !sysemble_api::is_env_name(stage) {
                return Err(ApiError::invalid(format!(
                    "stage `{stage}` does not match ^[a-z][a-z0-9-]{{0,31}}$"
                )));
            }
        }
        let kind = context
            .kind
            .unwrap_or_else(|| CheckpointKind::of_request(params.stage.as_deref()));
        let stage = if kind == CheckpointKind::Milestone {
            params.stage.clone()
        } else {
            None
        };
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let _reservation = if context.over_commands {
            self.reserve_over_commands(&name, Duration::from_secs(3), "env.checkpoint")?
        } else {
            self.reserve_workspace_kind(&name, Duration::from_secs(3), "env.checkpoint")?
        };
        self.refuse_while_suspended(&name)?;
        let mut record = self.records().get(&name).cloned().ok_or_else(|| {
            ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{name}`"))
        })?;
        let paths = self.paths(&name);
        let running = record.state == "ready";
        // Keys held down in a window must not be in the state that is kept.
        // Nothing has been made yet that a failure would have to undo.
        self.close_windows(&name, window::CloseReason::Checkpoint)?;
        let id = format!("c{}", record.checkpoint_seq.saturating_add(1));
        let directory = self.checkpoint_paths(&name);
        fs::create_dir_all(&directory).map_err(|error| {
            ApiError::internal(format!("cannot create checkpoints directory: {error}"))
        })?;
        static TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let temp = directory.join(format!(
            ".tmp-{id}-{}-{}",
            std::process::id(),
            TEMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        if temp.exists() {
            let _ = fs::remove_dir_all(&temp);
        }
        fs::create_dir_all(&temp).map_err(|error| {
            ApiError::internal(format!("cannot create checkpoint temp directory: {error}"))
        })?;
        let parent = record.head.clone();
        self.trace("start");
        let mut freeze_ms = 0u64;
        let mut pause_ms = 0u64;
        let mut clone_ms = 0u64;
        let mut thaw_ms = 0u64;
        let mut freeze: Option<Box<dyn FreezeSession>> = None;
        let mut paused = false;
        let access = self.access(&record);
        // Asked before anything is frozen: the question runs a command in
        // the workspace. It is not part of the timings reported below, which
        // describe the freeze itself.
        let repo = self.repo_point(&record, &access, running);
        let started = Instant::now();
        let outcome: Result<(), ApiError> = (|| {
            if running {
                let freeze_started = Instant::now();
                self.ensure_guest_tool(&access)?;
                let mut session = self
                    .config
                    .executor
                    .start_freeze(&access, checkpoint::GUEST_TOOL, 3000)
                    .map_err(|error| {
                        ApiError::new(
                            ErrorCode::SysembleGuestUnreachable,
                            format!("cannot start the freeze tool: {error}"),
                        )
                    })?;
                session
                    .wait_frozen(self.config.freeze_timeout)
                    .map_err(|error| match error {
                        ExecError::Timeout => ApiError::new(
                            ErrorCode::SysembleTimeout,
                            format!(
                                "freeze tool did not print `frozen` within {:?}",
                                self.config.freeze_timeout
                            ),
                        ),
                        other => ApiError::new(
                            ErrorCode::SysembleGuestUnreachable,
                            format!("freeze tool failed: {other}"),
                        ),
                    })?;
                freeze = Some(session);
                freeze_ms = freeze_started.elapsed().as_millis() as u64;
                self.trace("freeze");
                let pause_started = Instant::now();
                self.helper_command(&name, "pause").map_err(|error| {
                    ApiError::new(
                        ErrorCode::SysembleGuestUnreachable,
                        format!("helper pause failed: {error}"),
                    )
                })?;
                paused = true;
                pause_ms = pause_started.elapsed().as_millis() as u64;
                self.trace("pause");
                if let Some((hold, marker)) = &self.config.checkpoint_hold {
                    // Write the marker whole under a temporary name first so
                    // that it exists with its full contents the moment it is
                    // seen. A failure is ignored, as before: this is only a
                    // test hook, not part of the checkpoint.
                    let _ = write_checkpoint_marker(marker, &name);
                    std::thread::sleep(*hold);
                }
            }
            if self.config.fail_checkpoint_clone {
                return Err(ApiError::internal(
                    "checkpoint clone failed (injected test failure)",
                ));
            }
            let clone_started = Instant::now();
            let placed = checkpoint::clone_disk(&paths.helper_disk(), &temp.join("disk.img"))
                .map_err(|error| {
                    ApiError::internal(format!(
                        "checkpoint clone failed from {}: {error}",
                        paths.helper_disk().display()
                    ))
                })?;
            checkpoint::say_if_copied(&mut record.warnings, placed);
            clone_ms = clone_started.elapsed().as_millis() as u64;
            self.trace("clone");
            if self.config.fail_checkpoint_meta {
                return Err(ApiError::internal(
                    "checkpoint meta.json write failed (injected test failure)",
                ));
            }
            let meta = checkpoint::CheckpointMeta {
                id: id.clone(),
                label: params.label.clone(),
                parent: record.head.clone(),
                created_at: now_timestamp(),
                base: BaseImageRef {
                    image_ref: record.image.base_ref.clone(),
                    disk_sha256: record.image.disk_sha256.clone(),
                },
                clean: true,
                ms: checkpoint::CheckpointMs {
                    freeze: freeze_ms,
                    pause: pause_ms,
                    clone: clone_ms,
                    thaw: thaw_ms,
                    total: started.elapsed().as_millis() as u64,
                },
                kind,
                stage: stage.clone(),
                repo: repo.clone(),
                oplog_seq: context.oplog_seq,
            };
            write_json_atomic(&temp.join("meta.json"), &meta).map_err(|error| {
                ApiError::internal(format!("cannot write checkpoint meta.json: {error}"))
            })?;
            self.trace("meta");
            if running {
                self.helper_command(&name, "resume").map_err(|error| {
                    ApiError::new(
                        ErrorCode::SysembleGuestUnreachable,
                        format!("helper resume failed: {error}"),
                    )
                })?;
                paused = false;
                self.trace("resume");
                if let Some(mut session) = freeze.take() {
                    let thaw_started = Instant::now();
                    session.finish_thaw().map_err(|error| {
                        ApiError::new(
                            ErrorCode::SysembleGuestUnreachable,
                            format!("freeze tool did not thaw cleanly: {error}"),
                        )
                    })?;
                    thaw_ms = thaw_started.elapsed().as_millis() as u64;
                }
                self.trace("close-stdin");
                self.config.executor.sync_clock(&access).map_err(|error| {
                    ApiError::new(
                        ErrorCode::SysembleGuestUnreachable,
                        format!("clock sync after checkpoint failed: {error}"),
                    )
                })?;
                self.trace("sync-clock");
            }
            let total = started.elapsed().as_millis() as u64;
            let mut meta = meta;
            meta.ms.thaw = thaw_ms;
            meta.ms.total = total;
            write_json_atomic(&temp.join("meta.json"), &meta).map_err(|error| {
                ApiError::internal(format!("cannot update checkpoint meta.json: {error}"))
            })?;
            Ok(())
        })();

        if let Err(error) = outcome {
            if paused {
                let _ = self.helper_command(&name, "resume");
            }
            if let Some(mut session) = freeze.take() {
                session.close_stdin();
            }
            let _ = fs::remove_dir_all(&temp);
            record.state = if running {
                "ready".to_string()
            } else {
                "stopped".to_string()
            };
            record.helper = if running { record.helper.clone() } else { None };
            let _ = write_record(&paths, &record);
            self.records().insert(name.clone(), record);
            return Err(ApiError::new(
                error.code,
                format!("checkpoint failed and was cleaned up: {}", error.message),
            ));
        }

        let final_dir = directory.join(&id);
        fs::rename(&temp, &final_dir).map_err(|error| {
            let _ = fs::remove_dir_all(&temp);
            ApiError::internal(format!(
                "cannot publish checkpoint {}: {error}",
                final_dir.display()
            ))
        })?;
        record.head = Some(id.clone());
        record.checkpoint_seq = record.checkpoint_seq.saturating_add(1);
        record.state = if running {
            "ready".to_string()
        } else {
            "stopped".to_string()
        };
        write_record(&paths, &record)
            .map_err(|error| ApiError::internal(format!("cannot write workspace.json: {error}")))?;
        self.records().insert(name.clone(), record.clone());
        Ok(EnvCheckpointResult {
            checkpoint: id,
            duration_ms: started.elapsed().as_millis() as u64,
            freeze_ms,
            pause_ms,
            clone_ms,
            thaw_ms,
            parent,
            kind,
            stage,
            repo_commit: repo.commit,
            repo_dirty: repo.dirty,
        })
    }

    fn spec_from_record(
        &self,
        record: &WorkspaceRecord,
        allow_host_key_change: bool,
    ) -> Result<UpSpec, ApiError> {
        let repo_mode = repo_mode_of(record);
        let network = network_of(record);
        if record.image.dir.is_empty() {
            return Err(ApiError::internal(
                "workspace record has no image directory; cannot restart it",
            ));
        }
        Ok(UpSpec {
            name: record.name.clone(),
            cpus: record.cpus,
            memory_mb: record.memory_mb,
            repo: if repo_mode == RepoMode::None {
                None
            } else {
                Some(PathBuf::from(&record.repo.host))
            },
            repo_mode,
            network,
            image_reference: record.image.reference.clone(),
            image_dir: PathBuf::from(&record.image.dir),
            base_ref: record.image.base_ref.clone(),
            disk_sha256: record.image.disk_sha256.clone(),
            ssh_user: record.ssh.user.clone(),
            ssh_port: record.ssh.port,
            session: record.session.clone(),
            warnings: Vec::new(),
            allow_host_key_change,
            from: None,
            source_hold: None,
            display: record.display,
            sound: record.sound,
        })
    }

    pub fn restore(
        &self,
        params: &EnvRestoreParams,
        session: &str,
    ) -> Result<EnvRestoreResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        if checkpoint::checkpoint_number(&params.checkpoint).is_none() {
            return Err(ApiError::invalid(format!(
                "checkpoint id `{}` must be `c` followed by digits",
                params.checkpoint
            )));
        }
        let _reservation = self.try_exclusive(&name, "env.restore")?;
        let mut record = self.records().get(&name).cloned().ok_or_else(|| {
            ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{name}`"))
        })?;
        let paths = self.paths(&name);
        let source = self
            .checkpoint_paths(&name)
            .join(&params.checkpoint)
            .join("disk.img");
        if !source.is_file() {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("checkpoint `{}` does not exist", params.checkpoint),
            ));
        }
        let resolved = self.resolve_image(Some(&record.image.reference))?;
        let current_sha = resolved
            .manifest
            .disk
            .as_ref()
            .map(|disk| disk.sha256.clone())
            .unwrap_or_default();
        let spec = UpSpec {
            display: record.display,
            sound: record.sound,
            name: name.clone(),
            cpus: record.cpus,
            memory_mb: record.memory_mb,
            repo: Some(PathBuf::from(&record.repo.host)),
            repo_mode: RepoMode::Rw,
            network: NetworkMode::On,
            image_reference: resolved.reference.clone(),
            image_dir: resolved.dir.clone(),
            base_ref: resolved.reference.clone(),
            disk_sha256: current_sha,
            ssh_user: record.ssh.user.clone(),
            ssh_port: record.ssh.port,
            session: record.session.clone(),
            warnings: Vec::new(),
            allow_host_key_change: true,
            from: None,
            source_hold: None,
        };
        self.ensure_image_matches(&record, &spec)?;
        self.restart_allowed(&record)?;
        let was_ready = record.state == "ready";
        // Its place in the budget stays its own while it is stopped; without
        // one nothing is stopped either.
        let _room = was_ready
            .then(|| self.room_for_workspace(&name, record.memory_mb))
            .transpose()?;
        // A window that cannot be closed: nothing is stopped, and the disk
        // stays as it is.
        self.close_windows(&name, window::CloseReason::Restore)?;
        if was_ready || record.helper.is_some() {
            self.stop_workspace(&name)?;
        }
        if self.config.fail_restore_clone {
            return Err(ApiError::internal(
                "restore clone failed (injected test failure); the original vm-disk.img is unchanged",
            ));
        }
        let temp = paths.dir.join(format!(
            ".vm-disk.restore-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let placed = checkpoint::clone_disk(&source, &temp).map_err(|error| {
            let _ = fs::remove_file(&temp);
            ApiError::internal(format!(
                "cannot clone checkpoint disk: {error}; the original vm-disk.img is unchanged"
            ))
        })?;
        if let Err(error) = self.drop_kept_memory(&name, None, suspend_methods::Dropped::Restore) {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        if let Err(error) = fs::rename(&temp, paths.helper_disk()) {
            let _ = fs::remove_file(&temp);
            return Err(ApiError::internal(format!(
                "cannot replace vm-disk.img: {error}; the original disk is unchanged"
            )));
        }
        // Another disk: the targets were made on the one replaced (an older
        // copy of a state directory may even have come back with it).
        self.forget_target(&name);
        record.head = Some(params.checkpoint.clone());
        record.host_public_key = None;
        checkpoint::say_if_copied(&mut record.warnings, placed);
        if was_ready {
            if let Some(hook) = &self.config.restart_disk_replaced {
                hook();
            }
            let mut spec = self.spec_from_record(&record, true)?;
            // The start replaces the warnings of the record with these.
            checkpoint::say_if_copied(&mut spec.warnings, placed);
            self.run_up(spec, None)?;
            record = self.records().get(&name).cloned().unwrap_or(record);
            record.head = Some(params.checkpoint.clone());
            record.state = "ready".to_string();
        } else {
            record.state = "stopped".to_string();
            record.helper = None;
        }
        write_record(&paths, &record)
            .map_err(|error| ApiError::internal(format!("cannot write workspace.json: {error}")))?;
        self.records().insert(name.clone(), record);
        let _ = self.jobs.interrupt_env(&name, "restore");
        // What the repository looked like when the node was made. The
        // restore did not put the repository back to it.
        let restored_repo = self
            .checkpoint_metas(&name)
            .into_iter()
            .find(|meta| meta.id == params.checkpoint)
            .map(|meta| meta.repo)
            .unwrap_or_default();
        Ok(EnvRestoreResult {
            env: name,
            checkpoint: params.checkpoint.clone(),
            state: if was_ready {
                EnvState::Ready
            } else {
                EnvState::Stopped
            },
            memory_preserved: false,
            note: if was_ready {
                crate::i18n::tr("内存状态不保留，工位已重启。").to_string()
            } else {
                crate::i18n::tr("内存状态不保留，工位原本已停止，只替换了磁盘。").to_string()
            },
            repo_commit: restored_repo.commit,
            repo_dirty: restored_repo.dirty,
            repo_note: crate::i18n::tr(RESTORE_REPO_NOTE).to_string(),
        })
    }

    pub fn reset(
        &self,
        params: &EnvResetParams,
        session: &str,
    ) -> Result<EnvResetResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let _reservation = self.try_exclusive(&name, "env.reset")?;
        let mut record = self.records().get(&name).cloned().ok_or_else(|| {
            ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{name}`"))
        })?;
        let paths = self.paths(&name);
        let resolved = self.resolve_image(Some(&record.image.reference))?;
        record.image.reference = resolved.reference.clone();
        record.image.dir = resolved.dir.display().to_string();
        record.image.base_ref = resolved.reference.clone();
        record.image.disk_sha256 = resolved
            .disk_sha256()
            .map(str::to_string)
            .unwrap_or_else(|_| record.image.disk_sha256.clone());
        let resolved = self.resolve_image(Some(&record.image.reference))?;
        let current_sha = resolved
            .manifest
            .disk
            .as_ref()
            .map(|disk| disk.sha256.clone())
            .unwrap_or_default();
        let spec = UpSpec {
            display: record.display,
            sound: record.sound,
            name: name.clone(),
            cpus: record.cpus,
            memory_mb: record.memory_mb,
            repo: Some(PathBuf::from(&record.repo.host)),
            repo_mode: RepoMode::Rw,
            network: NetworkMode::On,
            image_reference: resolved.reference.clone(),
            image_dir: resolved.dir.clone(),
            base_ref: resolved.reference.clone(),
            disk_sha256: current_sha,
            ssh_user: record.ssh.user.clone(),
            ssh_port: record.ssh.port,
            session: record.session.clone(),
            warnings: Vec::new(),
            allow_host_key_change: true,
            from: None,
            source_hold: None,
        };
        self.ensure_image_matches(&record, &spec)?;
        self.restart_allowed(&record)?;
        let was_ready = record.state == "ready";
        // As for `env.restore`.
        let _room = was_ready
            .then(|| self.room_for_workspace(&name, record.memory_mb))
            .transpose()?;
        // A window that cannot be closed: nothing is stopped, and the disk
        // stays as it is.
        self.close_windows(&name, window::CloseReason::Reset)?;
        if was_ready || record.helper.is_some() {
            self.stop_workspace(&name)?;
        }
        let base_disk = resolved.dir.join("disk.img");
        let temp = paths.dir.join(format!(
            ".vm-disk.reset-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let placed = checkpoint::clone_disk(&base_disk, &temp).map_err(|error| {
            let _ = fs::remove_file(&temp);
            ApiError::internal(format!(
                "cannot clone the base disk {}: {error}",
                base_disk.display()
            ))
        })?;
        if let Err(error) = self.drop_kept_memory(&name, None, suspend_methods::Dropped::Reset) {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        if let Err(error) = fs::rename(&temp, paths.helper_disk()) {
            let _ = fs::remove_file(&temp);
            return Err(ApiError::internal(format!(
                "cannot replace vm-disk.img: {error}"
            )));
        }
        // A fresh disk: nothing the targets ran on is left.
        self.forget_target(&name);
        record.head = None;
        record.host_public_key = None;
        record.state = "stopped".to_string();
        record.helper = None;
        write_record(&paths, &record)
            .map_err(|error| ApiError::internal(format!("cannot write workspace.json: {error}")))?;
        self.records().insert(name.clone(), record.clone());
        checkpoint::say_if_copied(&mut record.warnings, placed);
        if was_ready {
            if let Some(hook) = &self.config.restart_disk_replaced {
                hook();
            }
            let mut spec = self.spec_from_record(&record, true)?;
            // The start replaces the warnings of the record with these.
            checkpoint::say_if_copied(&mut spec.warnings, placed);
            self.run_up(spec, None)?;
            record = self.records().get(&name).cloned().unwrap_or(record);
            record.head = None;
            record.state = "ready".to_string();
        } else {
            record.state = "stopped".to_string();
            record.helper = None;
        }
        write_record(&paths, &record)
            .map_err(|error| ApiError::internal(format!("cannot write workspace.json: {error}")))?;
        self.records().insert(name.clone(), record);
        let _ = self.jobs.interrupt_env(&name, "reset");
        Ok(EnvResetResult {
            env: name,
            state: if was_ready {
                EnvState::Ready
            } else {
                EnvState::Stopped
            },
        })
    }

    // ---- recovery and shutdown --------------------------------------------

    pub fn recover(&self) -> Result<(), ApiError> {
        if !self.config.recovery_delay.is_zero() {
            std::thread::sleep(self.config.recovery_delay);
        }
        self.settle_runs();
        if let Ok(entries) = fs::read_dir(self.config.home.join("runners")) {
            for entry in entries.flatten() {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        // Runner directories being built for a peer verdict before their
        // rename into `runners/`: what is left here is from an interrupted
        // setup.
        if let Ok(entries) = fs::read_dir(&self.config.home) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(verdicts::RUNNER_STAGING_PREFIX)
                {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        self.stop_leftover_installs();
        let names: Vec<String> = self.records().keys().cloned().collect();
        for name in names {
            // No workspace is left running by a recovery, so no target is
            // either. Unlike a stop, the records go: whether the disk was
            // being replaced when the runtime went away cannot be told
            // (design 0008 §8.6). What is suspended stays suspended.
            self.recover_suspended(&name);
            self.forget_targets_not_suspended(&name);
            let paths = self.paths(&name);
            let mut record = match self.records().get(&name).cloned() {
                Some(record) => record,
                None => continue,
            };
            if record.is_archived() {
                continue;
            }
            let state = paths.read_state();
            let was_active =
                record.is_active() || state.state == "running" || state.state == "starting";
            if was_active {
                let pid = if state.pid > 0 {
                    state.pid
                } else {
                    record.helper.as_ref().map(|h| h.pid).unwrap_or(0)
                };
                let boot_id = if !state.boot_id.is_empty() {
                    state.boot_id.clone()
                } else {
                    record
                        .helper
                        .as_ref()
                        .map(|helper| helper.boot_id.clone())
                        .unwrap_or_default()
                };
                let expected = record
                    .helper
                    .as_ref()
                    .map(|h| h.boot_id.clone())
                    .unwrap_or_default();
                let command = sysemble_env::command_line(pid).unwrap_or_default();
                let boot_matches = expected.is_empty() || expected == boot_id;
                let command_matches = command.contains(&name);
                if sysemble_env::alive(pid) && boot_matches && command_matches {
                    let _ = sysemble_env::terminate(pid);
                    if !sysemble_env::wait_gone(pid, Duration::from_secs(12)) {
                        let _ = sysemble_env::force_stop(pid);
                        let _ = sysemble_env::wait_gone(pid, Duration::from_secs(2));
                    }
                }
                record.state = "stopped".to_string();
                record.helper = None;
                let _ = write_record(&paths, &record);
                self.records().insert(name.clone(), record);
            }
        }
        self.jobs.recover(self)
    }

    pub fn shutdown(&self) {
        // K15: concurrent callers wait for the same stop pass.
        let _shutdown = self
            .shutdown_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // First the ways in: nothing is let in while the machines stop.
        self.forwards.close_everything();
        let names: Vec<String> = self
            .helpers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .cloned()
            .collect();
        for name in names {
            let _ = self.stop_workspace(&name);
        }
        // Whatever peer target is still running stops with the runtime
        // (MP contract item 8).
        self.peers.stop_all();
        // What the helpers said on their way out belongs in the history too:
        // first every reader comes to the end, then the writer (MV contract
        // 2.3 item 15).
        if !self
            .windows
            .wait_readers(window::WindowLedger::DRAIN_TIMEOUT)
        {
            eprintln!("sysemble-runtime: the output of a stopped helper has not ended");
        }
        self.windows.drain(window::WindowLedger::DRAIN_TIMEOUT);
    }
}

/// What stays of an archived workspace: its record, who controls it, its
/// checkpoints, and what was claimed, compared and confirmed about it (MC
/// contract item 31). Everything else in its directory — the live disk, the
/// helper's state, keys, logs, the control directory — is removed.
const ARCHIVE_KEEPS: [&str; 6] = [
    "workspace.json",
    "ownership.json",
    "checkpoints",
    claims::CLAIMS_FILE,
    claims::RUNS_FILE,
    claims::CONFIRMED_DIR,
];

fn remove_live_files(paths: &WorkspacePaths) -> std::io::Result<()> {
    let mut first_error = None;
    for entry in fs::read_dir(&paths.dir)?.flatten() {
        let name = entry.file_name();
        if ARCHIVE_KEEPS.iter().any(|keep| name == *keep) {
            continue;
        }
        let path = entry.path();
        // `symlink_metadata`: a link is removed as a link, never followed.
        let removed = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(error) => Err(error),
        };
        if let Err(error) = removed {
            first_error.get_or_insert(error);
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn load_workspaces(home: &Path) -> BTreeMap<String, WorkspaceRecord> {
    let mut records = BTreeMap::new();
    let Ok(entries) = fs::read_dir(home.join("workspaces")) else {
        return records;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let record_path = path.join("workspace.json");
        let record = fs::read(&record_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<WorkspaceRecord>(&bytes).ok());
        if let Some(record) = record {
            records.insert(record.name.clone(), record);
        } else {
            let state: HelperStateRecord = fs::read(path.join("state.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default();
            let record = WorkspaceRecord {
                display: None,
                sound: false,
                name: name.to_string(),
                id: String::new(),
                state: if state.state.is_empty() {
                    "stopped".to_string()
                } else {
                    state.state.clone()
                },
                address: None,
                mac: String::new(),
                cpus: 4,
                memory_mb: 4096,
                repo: RepoConfig {
                    host: String::new(),
                    guest: "/work".to_string(),
                    mode: "none".to_string(),
                },
                network: "on".to_string(),
                credentials: "none".to_string(),
                session: String::new(),
                created_at: now_timestamp(),
                image: ImageRecord {
                    reference: String::new(),
                    dir: String::new(),
                    base_ref: String::new(),
                    disk_sha256: String::new(),
                },
                ssh: SshRecord {
                    user: "dev".to_string(),
                    port: 22,
                    key: String::new(),
                    known_hosts: String::new(),
                    command: String::new(),
                    via: None,
                },
                helper: if state.pid > 0 {
                    Some(record::HelperIdentity {
                        pid: state.pid,
                        boot_id: state.boot_id.clone(),
                        started_at: String::new(),
                    })
                } else {
                    None
                },
                host_public_key: None,
                head: None,
                checkpoint_seq: 0,
                origin: None,
                warnings: vec!["workspace.json was rebuilt from state.json".to_string()],
            };
            records.insert(record.name.clone(), record);
        }
    }
    records
}

fn read_trimmed(path: &Path) -> String {
    fs::read_to_string(path)
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

fn short_id(name: &str, created_at: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{name}\0{created_at}").as_bytes());
    digest[..4]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn mac_for(name: &str, created_at: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{name}\0{created_at}\0mac").as_bytes());
    format!(
        "02:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4]
    )
}

fn exec_error(error: ExecError) -> ApiError {
    match error {
        ExecError::Timeout => ApiError::new(ErrorCode::SysembleTimeout, "command timed out"),
        ExecError::Cancelled => ApiError::internal("client disconnected"),
        ExecError::GuestUnreachable(message) => {
            ApiError::new(ErrorCode::SysembleGuestUnreachable, message)
        }
        ExecError::Failed(message) => ApiError::internal(message),
    }
}

/// Used by the job manager for a workspace's guest access.
pub(crate) fn access_for(home: &Path, record: &WorkspaceRecord) -> WorkspaceAccess {
    let (address, connector) = match &record.ssh.via {
        Some(via) => (via.socket.clone(), Some(PathBuf::from(&via.helper))),
        None => (record.address.clone().unwrap_or_default(), None),
    };
    WorkspaceAccess {
        name: record.name.clone(),
        address,
        connector,
        user: record.ssh.user.clone(),
        port: record.ssh.port,
        key: PathBuf::from(&record.ssh.key),
        known_hosts: PathBuf::from(&record.ssh.known_hosts),
        control_dir: WorkspacePaths::new(home, &record.name).control(),
        logs_dir: WorkspacePaths::new(home, &record.name).logs(),
    }
}

/// Resolve the default image for a home without constructing a full runtime.
/// Used by the CLI doctor's local half so it shares the runtime's K15 search
/// order instead of copying it.
pub struct ResolvedDefaultImage {
    pub image: ResolvedImage,
    pub development_override: bool,
}

pub fn resolve_default_image(home: &Path) -> Result<ResolvedDefaultImage, ApiError> {
    let config = SupervisorConfig::new(home);
    Ok(ResolvedDefaultImage {
        image: resolve_image_with_config(&config, None)?,
        development_override: config.development_image_dir.is_some(),
    })
}

fn resolve_image_with_config(
    config: &SupervisorConfig,
    reference: Option<&str>,
) -> Result<ResolvedImage, ApiError> {
    let reference = reference
        .map(str::to_string)
        .unwrap_or_else(|| config.default_image_ref.clone());
    if !sysemble_env::is_image_ref(&reference) {
        return Err(ApiError::invalid(format!(
            "image `{reference}` is not a `name:x.y.z` ref"
        )));
    }
    let (name, version) = reference
        .split_once(':')
        .ok_or_else(|| ApiError::invalid("image ref has no version"))?;
    let directory_name = format!("{name}-{version}");
    let mut searched: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    let try_dir = |directory: &Path,
                   source: ImageSource,
                   searched: &mut Vec<String>,
                   failures: &mut Vec<String>| {
        searched.push(directory.display().to_string());
        match load_image_dir(directory, source, Some(&reference)) {
            Ok(image) => match arch::wrong_image(image.manifest.arch.as_deref(), config.arch) {
                None => Some(image),
                Some(why) => {
                    failures.push(format!("{}: {why}", directory.display()));
                    None
                }
            },
            Err(error) => {
                failures.push(format!("{}: {error}", directory.display()));
                None
            }
        }
    };

    if let Some(path) = config.development_image_dir.clone() {
        if let Some(image) = try_dir(&path, ImageSource::CliDir, &mut searched, &mut failures) {
            return Ok(image);
        }
        let named = path.join(&directory_name);
        if let Some(image) = try_dir(&named, ImageSource::CliDir, &mut searched, &mut failures) {
            return Ok(image);
        }
        let sub = path.join(version);
        if sub != path && sub != named {
            if let Some(image) = try_dir(&sub, ImageSource::CliDir, &mut searched, &mut failures) {
                return Ok(image);
            }
        }
    }
    // The built-in config path is the old engine-vm root; K15 only treats
    // a *configured* root as explicit. The app's installed image lives
    // under $SYSEMBLE_HOME/images and is checked next.
    if config.image_root != sysemble_env::default_engine_vm_root() {
        let mut explicit = vec![
            config.image_root.join(&directory_name),
            config.image_root.join(version),
        ];
        explicit.insert(0, config.image_root.clone());
        for directory in explicit {
            if let Some(image) = try_dir(
                &directory,
                ImageSource::CliDir,
                &mut searched,
                &mut failures,
            ) {
                return Ok(image);
            }
        }
    }
    let home = std::env::var_os("SYSEMBLE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| config.home.clone());
    if let Some(image) = try_dir(
        &home.join("images").join(&directory_name),
        ImageSource::Default,
        &mut searched,
        &mut failures,
    ) {
        return Ok(image);
    }
    if let Some(resources) = config.app_resources.clone().or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|parent| parent.join("../Resources")))
    }) {
        for directory in [
            resources.join("images").join(&directory_name),
            resources.join(&directory_name),
        ] {
            if let Some(image) = try_dir(
                &directory,
                ImageSource::CliDir,
                &mut searched,
                &mut failures,
            ) {
                return Ok(image);
            }
        }
    }
    let build = config
        .repo_image_build
        .clone()
        .or_else(|| Some(config.checkout()?.join("engine/vm/image/build")));
    if let Some(build) = build {
        if let Some(image) = try_dir(&build, ImageSource::CliDir, &mut searched, &mut failures) {
            return Ok(image);
        }
    }
    // The desktop installer builds an image in a sibling `.tmp-*`
    // directory before one atomic rename. Treat that as a retryable busy
    // state instead of "image missing".
    let images = home.join("images");
    let install_prefix = format!("{}{directory_name}-", crate::IMAGE_INSTALL_TEMP_PREFIX);
    if let Ok(entries) = fs::read_dir(&images) {
        if entries.flatten().any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(&install_prefix)
        }) {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                crate::i18n::tr("基础镜像正在安装，通常一分钟内完成，稍后重试"),
            )
            .with_next("retry the same command shortly (for example `sysemble env up --wait`)"));
        }
    }
    Err(ApiError::new(
            ErrorCode::SysembleHostUnsupported,
            format!(
                "image `{reference}` not found; searched: {}; reasons: {}",
                searched.join(", "),
                failures.join("; ")
            ),
        )
        .with_next("install the image under $SYSEMBLE_HOME/images/<name>-<version>/ or set SYSEMBLE_VM_IMAGE_DIR"))
}

/// Where `tools/build-guest.sh` puts the guest tool, from the root of the
/// repository. A guest has its host's architecture.
pub(crate) fn built_guest_tool() -> String {
    format!("target/guest/{}/sysemble-guest", std::env::consts::ARCH)
}

/// What builds it. The script builds for aarch64 unless it is told otherwise.
pub(crate) const BUILD_GUEST_TOOL: &str = if cfg!(target_arch = "x86_64") {
    "tools/build-guest.sh --arch x86_64"
} else {
    "tools/build-guest.sh"
};

fn write_checkpoint_marker(marker: &Path, name: &str) -> std::io::Result<()> {
    let mut temporary = marker.as_os_str().to_os_string();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let written =
        fs::write(&temporary, name.as_bytes()).and_then(|()| fs::rename(&temporary, marker));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

#[cfg(test)]
mod paste_tests {
    use super::paste_safe;

    #[test]
    fn a_path_is_quoted_only_when_a_shell_would_take_it_apart() {
        assert_eq!(
            paste_safe("/tmp/home/workspaces/dev/ssh/id_ed25519"),
            "/tmp/home/workspaces/dev/ssh/id_ed25519"
        );
        assert_eq!(
            paste_safe("/Users/a/Library/Application Support/Sysemble/ssh/id"),
            "'/Users/a/Library/Application Support/Sysemble/ssh/id'"
        );
        assert_eq!(paste_safe("/tmp/it's"), "'/tmp/it'\\''s'");
        assert_eq!(paste_safe("/tmp/$HOME"), "'/tmp/$HOME'");
        assert_eq!(paste_safe(""), "''");
    }
}

#[cfg(test)]
mod guest_tool_tests {
    use super::*;

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn the_guest_tool_of_an_aarch64_host_is_built_for_aarch64() {
        assert_eq!(built_guest_tool(), "target/guest/aarch64/sysemble-guest");
        assert_eq!(BUILD_GUEST_TOOL, "tools/build-guest.sh");
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_guest_tool_of_an_x86_64_host_is_built_for_x86_64() {
        assert_eq!(built_guest_tool(), "target/guest/x86_64/sysemble-guest");
        assert_eq!(BUILD_GUEST_TOOL, "tools/build-guest.sh --arch x86_64");
    }
}

#[cfg(test)]
mod checkpoint_marker_tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("sysemble-marker-{}-{tag}", std::process::id()));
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

    #[test]
    fn a_failed_checkpoint_marker_write_leaves_no_temporary_file() {
        let dir = TempDir::new("write-temp");
        let marker = dir.0.join("held");
        fs::create_dir(&marker).unwrap();
        assert!(write_checkpoint_marker(&marker, "dev").is_err());
        assert!(!dir.0.join("held.tmp").exists());

        fs::remove_dir(&marker).unwrap();
        write_checkpoint_marker(&marker, "dev").unwrap();
        assert_eq!(fs::read_to_string(&marker).unwrap(), "dev");
        assert!(!dir.0.join("held.tmp").exists());
    }
}

#[cfg(test)]
mod baseline_check_files;
#[cfg(test)]
mod baseline_workspace_files;

#[cfg(test)]
mod example_check_tests;
