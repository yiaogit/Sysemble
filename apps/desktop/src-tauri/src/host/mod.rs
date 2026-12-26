//! The desktop app as the runtime host (contracts K3, K10).
//!
//! This module is deliberately free of Tauri types: it can be started by the
//! window shell or by an integration test. It owns the in-process runtime, the
//! component report, the dashboard snapshot and the quit decision.

pub mod activation;
pub mod components;
pub mod dashboard;
pub mod decisions;
pub mod display;
pub mod evidence;
pub mod host_check;
pub mod installs;
#[cfg(target_os = "macos")]
pub mod keychain_mac;
pub mod notices;
#[cfg(target_os = "linux")]
pub mod notify_linux;
#[cfg(target_os = "macos")]
pub mod notify_mac;
pub mod offline;
pub mod options;
#[cfg(target_os = "linux")]
pub mod owner_linux;
#[cfg(target_os = "macos")]
pub mod owner_mac;
pub mod provision;
pub mod quit;
pub mod rfb;
pub mod setup;
pub mod terminal;

use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};
use sysemble_api::{ApiError, EnvListItem, JobSummary, Lang};
use sysemble_runtime::exec::local::LocalExecutor;
use sysemble_runtime::supervisor::{
    AwakeState, BudgetLimits, NoAddressProbe, PlatformSleepGuard, StaticKeyProvider,
};
use sysemble_runtime::InProcessIdentity;
use sysemble_runtime::{
    home::HomeLayout, start_runtime, RuntimeConfig, RuntimeError, RuntimeHandle, SupervisorConfig,
};

use self::components::{
    expected_image_ref, image_root, resolve_components, ComponentKind, ComponentStatus, Components,
};
use self::dashboard::{
    build_dashboard, build_trees, DashboardSnapshot, InProcessCaller, QuitView, RuntimeView,
    TreesView, UiError,
};
use self::options::HostOptions;
use self::quit::{QuitAction, QuitMachine, QuitPlan};
use self::setup::{ImageInstallStatus, SetupState};

/// Result of assembling the host.
pub enum StartOutcome {
    /// This process owns the runtime.
    Running(Box<DesktopApp>),
    /// Another process already runs the runtime for this home. The caller may
    /// activate it (unless this was a `--background` launch) and exit 0.
    SecondInstance {
        home: PathBuf,
        socket: PathBuf,
        background: bool,
    },
}

impl StartOutcome {
    pub fn is_running(&self) -> bool {
        matches!(self, StartOutcome::Running(_))
    }

    /// Ask the first instance to show its window. Returns whether a request
    /// was written; a `--background` second launch does nothing at all.
    pub fn activate_existing(&self) -> std::io::Result<bool> {
        match self {
            StartOutcome::Running(_) => Ok(false),
            StartOutcome::SecondInstance {
                home, background, ..
            } => {
                if *background {
                    return Ok(false);
                }
                activation::request_activation(home)?;
                Ok(true)
            }
        }
    }
}

#[derive(Debug)]
pub enum StartError {
    Runtime(RuntimeError),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Runtime(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for StartError {}

/// The UI envelope for one action. Runtime errors keep their stable code.
#[derive(Debug, Clone, Serialize)]
pub struct ActionResult {
    pub ok: bool,
    pub data: Option<Value>,
    pub error: Option<UiError>,
}

impl ActionResult {
    fn ok(data: Value) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    fn err(error: UiError) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(error),
        }
    }
}

/// The running desktop host.
pub struct DesktopApp {
    runtime: RuntimeHandle,
    home: PathBuf,
    socket: PathBuf,
    components: Components,
    host_check: self::host_check::HostCheck,
    background: bool,
    app_version: String,
    image_ref: String,
    setup: Arc<SetupState>,
    /// Wall-clock start of this host, in milliseconds since the Unix epoch.
    /// Taken once: a snapshot must not change unless something it shows did.
    started_ms: u64,
    quit: Mutex<QuitMachine>,
    /// Serialises shutdown: concurrent callers wait for the first one instead
    /// of returning while helpers are still stopping.
    shutdown_lock: Mutex<()>,
    shutdown_done: AtomicBool,
    /// The system's device-owner check (M4 contract Q3 item 3).
    owner: Arc<dyn self::decisions::OwnerCheck>,
    /// Whether the app runs for a person. Only then does "open a terminal"
    /// start the system's terminal program; tests and automated runs get
    /// the script written and nothing started.
    for_a_person: bool,
    /// The one open fast path to a target's screen (design 0023 §4), and
    /// the number the page knows it by.
    display: Mutex<Option<(u64, Arc<self::display::Display>)>>,
    display_count: std::sync::atomic::AtomicU64,
    /// The language the interface is in; every in-process call carries it.
    /// `None` until the window shell has said it.
    lang: Mutex<Option<Lang>>,
}

impl DesktopApp {
    /// Resolve components, start the runtime and return the host.
    ///
    /// A second instance is detected before any component work: if the socket
    /// accepts a connection, another process owns the home. The runtime's
    /// `run/app.lock` remains the only lock; the app never takes its own.
    pub fn start(options: HostOptions) -> Result<StartOutcome, StartError> {
        let layout = HomeLayout::new(options.home.clone());
        let socket = layout.socket_path();
        if UnixStream::connect(&socket).is_ok() {
            return Ok(StartOutcome::SecondInstance {
                home: options.home.clone(),
                socket,
                background: options.background,
            });
        }

        let components = resolve_components(
            options.resource_dir.as_deref(),
            options.repo_root.as_deref(),
            &options.overrides,
        );
        let (image_ref, _image_source) = expected_image_ref(
            &options.home,
            options.resource_dir.as_deref(),
            options.repo_root.as_deref(),
            &options.overrides,
        );
        let mut config = RuntimeConfig::new(options.home.clone())
            .with_ready(false)
            .with_recovery(true)
            .with_supervisor(supervisor_config(&options, &components, &image_ref));
        config.app_version = options.app_version.clone();
        config.shutdown_grace = options.shutdown_grace;

        let runtime = match start_runtime(config) {
            Ok(runtime) => runtime,
            Err(RuntimeError::AlreadyRunning { home, .. }) => {
                return Ok(StartOutcome::SecondInstance {
                    home,
                    socket,
                    background: options.background,
                })
            }
            Err(error) => return Err(StartError::Runtime(error)),
        };

        // Remove half-written image directories from a previous crash before
        // starting this run's installer (single instance: nothing else writes).
        let _ = crate::install::clean_interrupted_temp_dirs(&options.home.join("images"));
        let setup = SetupState::new(
            options.home.clone(),
            options.bundle_dir.clone(),
            options.app_version.clone(),
            options.install_min_free_bytes,
        );
        let app = Self {
            runtime,
            home: options.home,
            socket,
            components,
            host_check: self::host_check::HostCheck::default(),
            background: options.background,
            app_version: options.app_version,
            image_ref,
            setup: Arc::clone(&setup),
            started_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis() as u64)
                .unwrap_or(0),
            quit: Mutex::new(QuitMachine::default()),
            shutdown_lock: Mutex::new(()),
            shutdown_done: AtomicBool::new(false),
            owner: owner_check(options.system_owner_check),
            for_a_person: options.system_owner_check,
            display: Mutex::new(None),
            display_count: std::sync::atomic::AtomicU64::new(0),
            lang: Mutex::new(None),
        };
        if let Some(supervisor) = app.runtime.runtime().supervisor() {
            setup.start_image_install(supervisor, options.provision.clone());
        }
        app.trace("runtime started");
        Ok(StartOutcome::Running(Box::new(app)))
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket
    }

    pub fn background(&self) -> bool {
        self.background
    }

    pub fn components(&self) -> &Components {
        &self.components
    }

    pub fn runtime_ready(&self) -> bool {
        self.runtime.ready()
    }

    /// The runtime marks itself ready after its recovery inventory; the app
    /// never sets this flag itself (contract K3 / task rule).
    pub fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.runtime.ready() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.runtime.ready()
    }

    /// The language the interface is in from now on.
    pub fn set_lang(&self, lang: Lang) {
        *self
            .lang
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(lang);
    }

    /// Run a method as the user, answered in the interface's language. All
    /// of the app's in-process calls go through here.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, ApiError> {
        let lang = *self
            .lang
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.runtime
            .runtime()
            .call_in_process_in(method, params, InProcessIdentity::User, lang)
    }

    pub fn runtime_view(&self) -> RuntimeView {
        let statuses = self.component_statuses();
        RuntimeView {
            ready: self.runtime_ready(),
            socket: self.socket.display().to_string(),
            home: self.home.display().to_string(),
            app_version: self.app_version.clone(),
            background: self.background,
            started_ms: self.started_ms,
            missing: statuses
                .iter()
                .filter(|component| !component.found)
                .cloned()
                .collect(),
            components: statuses,
        }
    }

    /// The runtime's own view of the helper/image/guest (K15), with the
    /// installer state folded into a missing image's detail.
    fn component_statuses(&self) -> Vec<ComponentStatus> {
        let supervisor = self.runtime.runtime().supervisor();
        let mut statuses = Vec::new();

        if let Some(supervisor) = supervisor {
            let settings = supervisor.settings();
            let helper = path_status(
                ComponentKind::Helper,
                &settings.helper_program,
                "runtime settings",
                "sysemble-vm helper not found; build it or install the app bundle",
            );
            if cfg!(target_os = "linux") && helper.found {
                let problem = self.host_check.problem(&settings.helper_program);
                statuses.push(ComponentStatus {
                    kind: ComponentKind::Host,
                    path: String::new(),
                    found: problem.is_none(),
                    source: "helper probe".to_string(),
                    detail: problem.unwrap_or_else(|| "machines can start here".to_string()),
                });
            }
            statuses.push(helper);
        } else {
            statuses.push(self.components.helper.clone());
        }

        let image_status =
            match supervisor.and_then(|supervisor| supervisor.resolve_image(None).ok()) {
                Some(image) => {
                    let mut status = ComponentStatus {
                        kind: ComponentKind::BaseImage,
                        path: image.dir.display().to_string(),
                        found: true,
                        source: "runtime resolver".to_string(),
                        detail: format!("image {} at {}", image.reference, image.dir.display()),
                    };
                    if let Some(install) = self.setup.view().image {
                        if install.status == ImageInstallStatus::Installing {
                            status.detail.push_str(&format!(
                                " (installation in progress: {}% {})",
                                install.percent, install.phase
                            ));
                        }
                    }
                    status
                }
                None => self.missing_image_status(supervisor.is_some()),
            };
        statuses.push(image_status);

        if let Some(supervisor) = supervisor {
            match supervisor.guest_tool_path() {
                Some(path) => statuses.push(path_status(
                    ComponentKind::GuestTool,
                    &path,
                    "runtime resolver",
                    "sysemble-guest not found; build it with tools/build-guest.sh",
                )),
                None => {
                    let mut status = self.components.guest_tool.clone();
                    status.source = "runtime resolver".to_string();
                    statuses.push(status);
                }
            }
        } else {
            statuses.push(self.components.guest_tool.clone());
        }
        statuses
    }

    fn missing_image_status(&self, has_supervisor: bool) -> ComponentStatus {
        let setup = self.setup.view();
        let install = setup.image;
        let mut detail = if has_supervisor {
            match self
                .runtime
                .runtime()
                .supervisor()
                .and_then(|supervisor| supervisor.resolve_image(None).err())
            {
                Some(error) => error.message,
                None => format!("image `{}` is not available", self.image_ref),
            }
        } else {
            "the runtime has no supervisor".to_string()
        };
        if let Some(install) = &install {
            match install.status {
                ImageInstallStatus::Installing => {
                    detail = format!(
                        "the base image is being installed ({}%, {}); {detail}",
                        install.percent, install.phase
                    );
                }
                ImageInstallStatus::Failed | ImageInstallStatus::Unavailable => {
                    if let Some(error) = &install.error {
                        detail = format!("image installation failed: {error}; {detail}");
                    }
                }
                ImageInstallStatus::Installed | ImageInstallStatus::Ready => {
                    if let Some(error) = &install.error {
                        detail = format!("{detail}; installer note: {error}");
                    }
                }
            }
        }
        let path = install
            .as_ref()
            .and_then(|view| view.path.clone())
            .unwrap_or_else(|| self.home.join("images").display().to_string());
        ComponentStatus {
            kind: ComponentKind::BaseImage,
            path,
            found: false,
            source: "runtime resolver".to_string(),
            detail,
        }
    }

    /// Build the window data from in-process calls as `user`.
    pub fn snapshot(&self) -> DashboardSnapshot {
        let mut snapshot = build_dashboard(self, self.runtime_view());
        snapshot.quit = self.quit_view();
        snapshot.setup = self.setup.view();
        snapshot
    }

    /// The trees of checkpoints, for the Progress view. Read-only calls as
    /// `user`; asked for only while that view is open.
    pub fn trees(&self) -> TreesView {
        build_trees(self)
    }

    pub fn setup_view(&self) -> self::setup::SetupView {
        self.setup.view()
    }

    pub fn wait_for_image_setup(&self, timeout: Duration) -> Option<self::setup::ImageInstallView> {
        self.setup.wait_for_install(timeout)
    }

    pub fn wait_for_provision(&self, timeout: Duration) -> self::provision::ProvisionView {
        self.setup.wait_for_provision(timeout)
    }

    pub fn takeover(&self, env: &str) -> ActionResult {
        self.action("env.takeover", json!({ "env": env }))
    }

    pub fn handback(&self, env: &str) -> ActionResult {
        self.action("env.handback", json!({ "env": env }))
    }

    /// Hand back and put the workspace's disk back to what it was before
    /// the takeover (design 0021 §2.2).
    pub fn handback_discarding(&self, env: &str) -> ActionResult {
        self.action("env.handback", json!({ "env": env, "discard": true }))
    }

    /// Start the comparison that shows what the user changed while in
    /// control (design 0021 §2.3): the disk now against the checkpoint made
    /// before the last takeover. Only after a handback that kept the changes.
    pub fn handover_changes(&self, env: &str) -> ActionResult {
        const METHOD: &str = "handover_changes";
        let status = match self.call("env.status", json!({ "env": env })) {
            Ok(status) => status,
            Err(error) => return ActionResult::err(UiError::from_api("env.status", error)),
        };
        let handover = &status["handover"];
        let before = handover["before"].as_str();
        let kept = handover["returned_at"].is_string() && handover["discarded"] == false;
        match (kept, before) {
            (true, Some(before)) => {
                let mut params = json!({ "env": env, "from": before });
                if let Some(after) = handover["after"].as_str() {
                    params["to"] = json!(after);
                }
                self.action("env.diff", params)
            }
            _ => ActionResult::err(UiError {
                method: METHOD.to_string(),
                code: sysemble_api::ErrorCode::SysembleNotFound
                    .as_str()
                    .to_string(),
                message: format!("workspace `{env}` has no handover with changes to compare"),
                retryable: false,
                next: None,
            }),
        }
    }

    /// Open a terminal logged in to a workspace (design 0021 §2.5): only one
    /// that is running and that the user controls.
    pub fn open_terminal(&self, env: &str) -> ActionResult {
        const METHOD: &str = "open_terminal";
        let refused = |message: String, next: &str| {
            ActionResult::err(UiError {
                method: METHOD.to_string(),
                code: sysemble_api::ErrorCode::SysembleInvalidArgument
                    .as_str()
                    .to_string(),
                message,
                retryable: false,
                next: Some(next.to_string()),
            })
        };
        let status = match self.call("env.status", json!({ "env": env })) {
            Ok(status) => status,
            Err(error) => return ActionResult::err(UiError::from_api("env.status", error)),
        };
        if status["owner"] != "user" {
            return refused(
                format!("workspace `{env}` is not under your control"),
                "take it over first",
            );
        }
        if status["ready"] != true {
            return refused(
                format!("workspace `{env}` is not running"),
                "start it first",
            );
        }
        let route = self
            .runtime
            .runtime()
            .supervisor()
            .and_then(|supervisor| supervisor.ssh_route(env));
        let script = match self::terminal::script(&status["ssh"], route.as_deref()) {
            Ok(script) => script,
            Err(self::terminal::Unusable(why)) => {
                return ActionResult::err(UiError::internal(METHOD, why))
            }
        };
        let path = match self::terminal::write(&self.home, env, &script) {
            Ok(path) => path,
            Err(error) => {
                return ActionResult::err(UiError::internal(
                    METHOD,
                    format!("cannot write the login script: {error}"),
                ))
            }
        };
        let mut opened = false;
        if self.for_a_person {
            if let Err(error) = self::terminal::open(&path) {
                return ActionResult::err(UiError::internal(METHOD, error.to_string()));
            }
            opened = true;
        }
        self.trace(&format!("open_terminal {env} -> opened={opened}"));
        ActionResult::ok(json!({ "env": env, "opened": opened }))
    }

    pub fn down(&self, env: &str) -> ActionResult {
        self.action("env.down", json!({ "env": env }))
    }

    /// Start a stopped or failed workspace again as it was: `env.up` takes
    /// what is not said from how it last ran. One that is not there is not
    /// made by this.
    pub fn start_again(&self, env: &str) -> ActionResult {
        if let Err(error) = self.call("env.status", json!({ "env": env })) {
            return ActionResult::err(UiError::from_api("env.status", error));
        }
        self.action("env.up", json!({ "name": env }))
    }

    /// Put a workspace back to one of its checkpoints.
    pub fn env_restore(&self, env: &str, checkpoint: &str) -> ActionResult {
        self.action(
            "env.restore",
            json!({ "env": env, "checkpoint": checkpoint }),
        )
    }

    /// Start the comparison of a checkpoint's disk with the one it is
    /// compared with in the review pack: a job.
    pub fn review_changes(&self, env: &str, node: &str) -> ActionResult {
        self.action("review.diff", json!({ "env": env, "node": node }))
    }

    /// Open or close the native window with a workspace's screen (MV contract
    /// 2.1). `fullscreen` goes only with `open`; the runtime checks both.
    pub fn env_window(&self, env: &str, action: &str, fullscreen: Option<bool>) -> ActionResult {
        self.action(
            "env.window",
            window_params(json!({ "env": env, "action": action }), fullscreen),
        )
    }

    /// The same for the window of a peer target.
    pub fn target_window(
        &self,
        env: &str,
        name: Option<&str>,
        action: &str,
        fullscreen: Option<bool>,
    ) -> ActionResult {
        let mut params = json!({ "env": env, "action": action });
        if let Some(name) = name {
            params["name"] = json!(name);
        }
        self.action("target.window", window_params(params, fullscreen))
    }

    /// Open (`add`) or close (`remove`) a forward from this Mac's loopback to
    /// a port of a workspace (design 0029). The user asks for it here, so it
    /// is not held for approval. Without `host_port` the system assigns one.
    pub fn env_forward(
        &self,
        env: &str,
        action: &str,
        guest_port: Option<u16>,
        host_port: Option<u16>,
    ) -> ActionResult {
        self.action(
            "env.forward",
            forward_params(
                json!({ "env": env, "action": action }),
                guest_port,
                host_port,
            ),
        )
    }

    /// The same for a port of a peer target.
    pub fn target_forward(
        &self,
        env: &str,
        name: &str,
        action: &str,
        guest_port: Option<u16>,
        host_port: Option<u16>,
    ) -> ActionResult {
        self.action(
            "target.forward",
            forward_params(
                json!({ "env": env, "name": name, "action": action }),
                guest_port,
                host_port,
            ),
        )
    }

    /// Keep a workspace with its memory and end its machine (`suspend`), go
    /// on from what was kept (`resume`) or drop it (`discard`; design 0028).
    /// It answers when that is done, which takes as long as the memory takes
    /// to write or to read.
    pub fn env_suspend(&self, env: &str, action: &str) -> ActionResult {
        self.action("env.suspend", json!({ "env": env, "action": action }))
    }

    /// The same for a peer target.
    pub fn target_suspend(&self, env: &str, name: &str, action: &str) -> ActionResult {
        self.action(
            "target.suspend",
            json!({ "env": env, "name": name, "action": action }),
        )
    }

    /// Export one piece of evidence into `out` (design 0032). `format` is
    /// `bundle`, `junit` or `sarif`; `lang` is the report's language and
    /// may be `es`. Without them the runtime takes the bundle and the app's
    /// language.
    pub fn evidence_export(
        &self,
        id: &str,
        out: &str,
        format: Option<&str>,
        lang: Option<&str>,
    ) -> ActionResult {
        let mut params = json!({ "id": id, "out": out });
        if let Some(format) = format {
            params["format"] = json!(format);
        }
        if let Some(lang) = lang {
            params["lang"] = json!(lang);
        }
        self.action("evidence.export", params)
    }

    /// What two pieces of evidence have apart in their software inventories
    /// (design 0036). `target` names one when a piece of evidence has the
    /// inventories of several.
    pub fn evidence_sbom_diff(&self, base: &str, head: &str, target: Option<&str>) -> ActionResult {
        let mut params = json!({ "base": base, "head": head });
        if let Some(target) = target {
            params["target"] = json!(target);
        }
        self.action("evidence.sbom_diff", params)
    }

    /// Sign an exported bundle with the user's own key: asks the device
    /// owner. The answer names the job whose result is the signature.
    pub fn evidence_sign(
        &self,
        dir: &str,
        key: &str,
        identity: Option<&str>,
    ) -> self::decisions::Decided {
        let decided = self::decisions::sign_evidence(self, self.owner.as_ref(), dir, key, identity);
        self.trace(&format!("evidence.sign -> {}", decided_word(&decided)));
        decided
    }

    /// Images and checkpoints as files, and a verdict run again (design
    /// 0034). Paths are absolute: the app chose them in a file dialog. Each
    /// answers with a job; the view follows it like any other.
    pub fn image_export(&self, image: &str, out: &str, name: Option<&str>) -> ActionResult {
        let mut params = json!({ "image": image, "out": out });
        if let Some(name) = name {
            params["name"] = json!(name);
        }
        self.action("image.export", params)
    }

    pub fn image_import(&self, file: &str) -> ActionResult {
        self.action("image.import", json!({ "file": file }))
    }

    pub fn checkpoint_export(&self, env: &str, checkpoint: &str, out: &str) -> ActionResult {
        self.action(
            "checkpoint.export",
            json!({ "env": env, "checkpoint": checkpoint, "out": out }),
        )
    }

    pub fn replay_state_import(&self, file: &str) -> ActionResult {
        self.action("checkpoint.import", json!({ "file": file }))
    }

    /// The imported states and the replays made of them. Answers at once.
    pub fn state_list(&self) -> ActionResult {
        self.action("state.list", json!({}))
    }

    /// Remove an imported state; the evidence of its replays stays. Answers
    /// at once, and refuses while a replay uses the state.
    pub fn state_rm(&self, state: &str) -> ActionResult {
        self.action("state.rm", json!({ "state": state }))
    }

    pub fn verify_replay(
        &self,
        bundle: &str,
        state: &str,
        signers: Option<&str>,
        withheld: Option<&str>,
    ) -> ActionResult {
        let mut params = json!({ "bundle": bundle, "state": state });
        for (key, value) in [("signers", signers), ("withheld", withheld)] {
            if let Some(value) = value {
                params[key] = json!(value);
            }
        }
        self.action("verify.replay", params)
    }

    /// What was claimed about a workspace, and what the evidence says of each
    /// claim now (MC contract, section 4).
    pub fn claim_list(&self, env: &str) -> ActionResult {
        self.action("claim.list", json!({ "env": env }))
    }

    /// Whether a person has confirmed a check file as it is now.
    pub fn check_status(&self, env: &str, path: &str) -> ActionResult {
        self.action("check.status", json!({ "env": env, "path": path }))
    }

    /// A check file in full, and the version confirmed last when it is
    /// another: what a person reads before confirming.
    pub fn check_show(&self, env: &str, path: &str) -> ActionResult {
        self.action("check.show", json!({ "env": env, "path": path }))
    }

    /// Confirm a check file. `sha256` is that of the content the page showed;
    /// the runtime refuses when the file has another content by now.
    pub fn check_confirm(&self, env: &str, path: &str, sha256: Option<&str>) -> ActionResult {
        let mut params = json!({ "env": env, "path": path });
        if let Some(sha256) = sha256 {
            params["sha256"] = json!(sha256);
        }
        self.action("check.confirm", params)
    }

    /// Judge a check on the state before the work and on the state now. The
    /// answer is a job (`{"job": ..}`); the pair is its result.
    pub fn verify_compare(&self, env: &str, check: &str, base: &str) -> ActionResult {
        self.action(
            "verify.compare",
            json!({ "env": env, "check": check, "base": base }),
        )
    }

    /// One picture of a target's screen for the live view (design 0022 §3).
    /// When it is the picture the page already has (`known` is its digest),
    /// only that is said and the picture is not sent again. Not traced: the
    /// page asks many times a second.
    pub fn target_frame(&self, env: &str, name: Option<&str>, known: Option<&str>) -> ActionResult {
        let mut params = json!({ "env": env });
        if let Some(name) = name {
            params["name"] = json!(name);
        }
        match self.call("target.frame", params) {
            Ok(mut data) => {
                if known.is_some() && data["frame"]["digest"].as_str() == known {
                    data = json!({ "unchanged": true, "frame": data["frame"] });
                }
                ActionResult::ok(data)
            }
            Err(error) => ActionResult::err(UiError::from_api("target.frame", error)),
        }
    }

    /// One picture of a workspace's own display for the page's small view
    /// (design 0024 §5). As with a target's: when it is the picture the page
    /// already has, only that is said. Not traced.
    pub fn env_frame(&self, env: &str, known: Option<&str>) -> ActionResult {
        match self.call("env.frame", json!({ "env": env })) {
            Ok(mut data) => {
                if known.is_some() && data["frame"]["digest"].as_str() == known {
                    data = json!({ "unchanged": true, "frame": data["frame"] });
                }
                ActionResult::ok(data)
            }
            Err(error) => ActionResult::err(UiError::from_api("env.frame", error)),
        }
    }

    /// Open the fast path to a target's screen (design 0023 §4): ask the
    /// runtime for the way in, connect, say the token. One at a time: an
    /// earlier one ends here. The token goes nowhere but into that
    /// connection.
    pub fn display_open(&self, env: &str, name: Option<&str>) -> ActionResult {
        const METHOD: &str = "target.display";
        self.display_close(None);
        let mut params = json!({ "env": env });
        if let Some(name) = name {
            params["name"] = json!(name);
        }
        let started = Instant::now();
        let opened = match self.call(METHOD, params) {
            Ok(opened) => opened,
            Err(error) => {
                self.trace(&format!("{METHOD} -> {}", error.code.as_str()));
                return ActionResult::err(UiError::from_api(METHOD, error));
            }
        };
        let failed = |message: String| {
            ActionResult::err(UiError {
                method: METHOD.to_string(),
                code: sysemble_api::ErrorCode::SysembleGuestUnreachable
                    .as_str()
                    .to_string(),
                message,
                retryable: true,
                next: Some("the picture goes on the slow way; open it again to retry".to_string()),
            })
        };
        let (Some(socket), Some(token)) = (opened["socket"].as_str(), opened["token"].as_str())
        else {
            return failed("the runtime named no way to the display".to_string());
        };
        let display = match self::display::Display::connect(Path::new(socket), token) {
            Ok(display) => Arc::new(display),
            Err(error) => {
                self.trace(&format!("{METHOD} -> no connection: {error}"));
                return failed(format!("the display did not answer: {error}"));
            }
        };
        let id = self
            .display_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let (width, height) = display.size();
        *self
            .display
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((id, display));
        self.trace(&format!(
            "{METHOD} -> ok, {width}x{height} ({} ms)",
            started.elapsed().as_millis()
        ));
        ActionResult::ok(json!({ "id": id, "width": width, "height": height }))
    }

    fn display_of(&self, id: u64) -> Option<Arc<self::display::Display>> {
        self.display
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .filter(|(open, _)| *open == id)
            .map(|(_, display)| Arc::clone(display))
    }

    /// What changed on the open display since the page's `known` serial,
    /// as the bytes [`self::display::Packet::bytes`] describes. Not traced:
    /// the page asks all the time.
    pub fn display_poll(&self, id: u64, known: Option<u32>, wait_ms: u64) -> Vec<u8> {
        match self.display_of(id) {
            Some(display) => display.poll(known, Duration::from_millis(wait_ms)),
            None => self::display::Packet::Closed {
                reason: "not open".to_string(),
            },
        }
        .bytes()
    }

    /// Keys and pointer from the person at the open display. Not traced.
    pub fn display_touch(&self, id: u64, touches: Value) -> ActionResult {
        const METHOD: &str = "target.display";
        let refused = |message: String| {
            ActionResult::err(UiError {
                method: METHOD.to_string(),
                code: sysemble_api::ErrorCode::SysembleInvalidArgument
                    .as_str()
                    .to_string(),
                message,
                retryable: false,
                next: None,
            })
        };
        let touches: Vec<self::display::Touch> = match serde_json::from_value(touches) {
            Ok(touches) => touches,
            Err(error) => return refused(format!("not something done at a display: {error}")),
        };
        let Some(display) = self.display_of(id) else {
            return refused("the display is not open".to_string());
        };
        match display.touch(&touches) {
            Ok(sent) => ActionResult::ok(json!({ "sent": sent })),
            Err(reason) => refused(reason),
        }
    }

    /// Close the open display: the one numbered `id`, or whichever is open.
    pub fn display_close(&self, id: Option<u64>) -> ActionResult {
        let closing = {
            let mut open = self
                .display
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match (&*open, id) {
                (Some((open_id, _)), Some(id)) if *open_id != id => None,
                _ => open.take(),
            }
        };
        let closed = closing.is_some();
        if let Some((_, display)) = closing {
            display.close();
            self.trace("target.display closed");
        }
        ActionResult::ok(json!({ "closed": closed }))
    }

    /// Keys, text or pointer actions from the person at the live view
    /// (design 0022 §4). Only while the user controls the workspace: when
    /// the agent does, the picture is for looking only and nothing is sent.
    pub fn target_input(&self, env: &str, name: Option<&str>, input: Value) -> ActionResult {
        const METHOD: &str = "target.input";
        let status = match self.call("env.status", json!({ "env": env })) {
            Ok(status) => status,
            Err(error) => return ActionResult::err(UiError::from_api("env.status", error)),
        };
        if status["owner"] == "agent" {
            return ActionResult::err(UiError {
                method: METHOD.to_string(),
                code: sysemble_api::ErrorCode::SysembleInvalidArgument
                    .as_str()
                    .to_string(),
                message: format!(
                    "workspace `{env}` is under the agent's control; nothing was sent"
                ),
                retryable: false,
                next: Some("take it over first".to_string()),
            });
        }
        let mut params = json!({ "env": env });
        if let Some(name) = name {
            params["name"] = json!(name);
        }
        let mut given = 0;
        for field in ["text", "keys", "pointer"] {
            if let Some(value) = input.get(field).filter(|value| !value.is_null()) {
                params[field] = value.clone();
                given += 1;
            }
        }
        if given != 1 || input.as_object().is_some_and(|object| object.len() != 1) {
            return ActionResult::err(UiError {
                method: METHOD.to_string(),
                code: sysemble_api::ErrorCode::SysembleInvalidArgument
                    .as_str()
                    .to_string(),
                message: "give exactly one of text, keys and pointer".to_string(),
                retryable: false,
                next: None,
            });
        }
        match self.call(METHOD, params) {
            Ok(data) => ActionResult::ok(data),
            Err(error) => ActionResult::err(UiError::from_api(METHOD, error)),
        }
    }

    /// What waits for the user (design 0020 §2).
    pub fn pending(&self) -> self::decisions::PendingView {
        self::decisions::build_pending(self)
    }

    /// The user approves or denies a held request.
    pub fn decide_approval(
        &self,
        job: &str,
        approve: bool,
        note: Option<String>,
    ) -> self::decisions::Decided {
        let decided =
            self::decisions::decide_approval(self, self.owner.as_ref(), job, approve, note);
        self.trace(&format!(
            "approval.decide {job} -> {}",
            decided_word(&decided)
        ));
        decided
    }

    /// The user confirms or rejects a node.
    pub fn decide_review(
        &self,
        review: &str,
        confirm: bool,
        note: Option<String>,
    ) -> self::decisions::Decided {
        let decided = self::decisions::decide_review(self, review, confirm, note);
        self.trace(&format!(
            "review.decide {review} -> {}",
            decided_word(&decided)
        ));
        decided
    }

    /// The user registers a credential (Q7 item 1). The value is in no
    /// trace line.
    pub fn add_credential(
        &self,
        draft: self::decisions::CredentialDraft,
    ) -> self::decisions::Decided {
        let name = draft.name.clone();
        // Said before the user is asked for a password: there is nowhere to
        // keep it (see `vault`).
        let decided = if cfg!(target_os = "linux") {
            self::decisions::Decided::Refused {
                error: UiError::from_api(
                    "credential.add",
                    ApiError::new(
                        sysemble_api::ErrorCode::SysembleHostUnsupported,
                        "credentials are not kept on Linux yet: what the desktop's keyring holds, every program of the user can read",
                    ),
                ),
            }
        } else {
            self::decisions::add_credential(self, self.owner.as_ref(), draft)
        };
        self.trace(&format!(
            "credential.add {name} -> {}",
            decided_word(&decided)
        ));
        decided
    }

    /// The user removes a credential: off every workspace, out of the
    /// keychain.
    pub fn remove_credential(&self, name: &str) -> self::decisions::Decided {
        let decided = self::decisions::remove_credential(self, name);
        self.trace(&format!(
            "credential.rm {name} -> {}",
            decided_word(&decided)
        ));
        decided
    }

    /// The user attaches a credential to one workspace.
    pub fn attach_credential(&self, env: &str, name: &str) -> ActionResult {
        self.action("credential.attach", json!({"env": env, "name": name}))
    }

    /// The user takes a credential off one workspace.
    pub fn detach_credential(&self, env: &str, name: &str) -> ActionResult {
        self.action("credential.detach", json!({"env": env, "name": name}))
    }

    /// The approval rules, saved by the user.
    pub fn set_gates(&self, gates: Value, approval_timeout_s: u64) -> self::decisions::Decided {
        let decided =
            self::decisions::set_gates(self, self.owner.as_ref(), gates, approval_timeout_s);
        self.trace(&format!("gate.set -> {}", decided_word(&decided)));
        decided
    }

    /// The notification switches (design 0020 §9).
    pub fn notice_settings(&self) -> self::notices::NoticeSettings {
        self::notices::load_settings(&self.home)
    }

    /// The user's notification switches, from Settings.
    pub fn save_notice_settings(&self, settings: self::notices::NoticeSettings) -> ActionResult {
        match self::notices::save_settings(&self.home, settings) {
            Ok(()) => {
                self.trace(&format!(
                    "notices approvals={} failures={}",
                    settings.approvals, settings.failures
                ));
                ActionResult::ok(serde_json::to_value(settings).unwrap_or(Value::Null))
            }
            Err(error) => ActionResult::err(UiError::internal("notices", error.to_string())),
        }
    }

    /// Whether the runtime works without a network, and what says so.
    pub fn offline(&self) -> self::offline::OfflineView {
        self::offline::view(&self.home)
    }

    /// The switch for it, from Settings. The answer is what holds then: the
    /// environment may still say offline.
    pub fn save_offline(&self, offline: bool) -> ActionResult {
        match self::offline::save(&self.home, offline) {
            Ok(()) => {
                self.trace(&format!("offline={offline}"));
                ActionResult::ok(serde_json::to_value(self.offline()).unwrap_or(Value::Null))
            }
            Err(message) => ActionResult::err(UiError::internal("offline", message)),
        }
    }

    /// One file of a piece of evidence, for the Evidence page.
    pub fn evidence_file(&self, id: &str, path: &str) -> ActionResult {
        match self::evidence::evidence_file(self, id, path) {
            Ok(view) => ActionResult::ok(serde_json::to_value(view).unwrap_or(Value::Null)),
            Err(error) => ActionResult::err(error),
        }
    }

    /// A read-only call for a page (the review pack, the rules, evidence).
    pub fn read(&self, method: &str, params: Value) -> ActionResult {
        if !self::decisions::readable(method) {
            return ActionResult::err(UiError::internal(
                "read",
                format!("`{method}` is not a read-only method"),
            ));
        }
        self.action(method, params)
    }

    pub fn cancel_job(&self, job: &str) -> ActionResult {
        self.action("job.cancel", json!({ "job": job }))
    }

    /// Dispatch one window action. Unknown actions are a local argument error,
    /// so the UI still gets the same `{code, message}` shape.
    pub fn station_action(&self, env: &str, action: &str) -> ActionResult {
        match action {
            "takeover" => self.takeover(env),
            "handback" => self.handback(env),
            "discard" => self.handback_discarding(env),
            "terminal" => self.open_terminal(env),
            "changes" => self.handover_changes(env),
            "down" => self.down(env),
            "start" => self.start_again(env),
            other => ActionResult::err(UiError {
                method: "station_action".to_string(),
                code: sysemble_api::ErrorCode::SysembleInvalidArgument
                    .as_str()
                    .to_string(),
                message: format!("unknown station action `{other}`"),
                retryable: false,
                next: Some(
                    "use takeover, handback, discard, terminal, changes, down or start".to_string(),
                ),
            }),
        }
    }

    fn action(&self, method: &str, params: Value) -> ActionResult {
        let started = Instant::now();
        let result = self.call(method, params);
        self.trace(&format!(
            "{method} -> {} ({} ms)",
            match &result {
                Ok(_) => "ok".to_string(),
                Err(error) => error.code.as_str().to_string(),
            },
            started.elapsed().as_millis()
        ));
        match result {
            Ok(data) => ActionResult::ok(data),
            Err(error) => ActionResult::err(UiError::from_api(method, error)),
        }
    }

    pub fn quit_state(&self) -> self::quit::QuitState {
        self.quit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .state()
    }

    pub fn quit_view(&self) -> QuitView {
        let machine = self
            .quit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        QuitView {
            state: machine.state(),
            plan: machine.plan().cloned(),
        }
    }

    /// Compute the plan and advance the quit state machine.
    pub fn request_quit(&self) -> QuitAction {
        if self.quit_state() == self::quit::QuitState::Quitting {
            return QuitAction::AlreadyQuitting;
        }
        let (stations, station_error) = self.list_stations();
        let (jobs, job_error) = self.list_jobs();
        let (installs, install_error) = self.list_installs();
        let plan = QuitPlan::evaluate(&stations, &jobs, station_error.as_ref(), job_error.as_ref())
            .with_installs(&installs, install_error.as_ref());
        let action = self
            .quit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .request(plan);
        self.trace(&format!("quit requested -> {action:?}"));
        action
    }

    /// Skip the confirmation (OS signal / forced exit); still does the
    /// graceful runtime shutdown when the caller follows up with
    /// [`Self::shutdown`].
    pub fn force_quit(&self) -> bool {
        let forced = self
            .quit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .force();
        if forced {
            self.trace("quit forced");
        }
        forced
    }

    pub fn cancel_quit(&self) -> bool {
        let cancelled = self
            .quit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .cancel();
        if cancelled {
            self.trace("quit cancelled");
        }
        cancelled
    }

    /// Confirm the pending plan. The caller must then call [`Self::shutdown`].
    pub fn confirm_quit(&self) -> bool {
        let confirmed = self
            .quit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .confirm();
        if confirmed.is_some() {
            self.trace("quit confirmed");
        }
        confirmed.is_some()
    }

    /// Stop accepting requests, wait a bounded time for in-flight ones, then
    /// stop every helper (the virtual machines shut down normally). Idempotent.
    pub fn shutdown(&self) {
        let _guard = self
            .shutdown_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.shutdown_done.swap(true, Ordering::SeqCst) {
            return;
        }
        self.trace("runtime shutdown begin");
        self.display_close(None);
        self.runtime.shutdown();
        self.trace("runtime shutdown end");
    }

    pub fn trace(&self, event: &str) {
        let path = self.home.join("run/app.log");
        let _ = std::fs::create_dir_all(self.home.join("run"));
        let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
            return;
        };
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let _ = writeln!(file, "{stamp} {} {event}", std::process::id());
    }

    fn list_stations(&self) -> (Vec<EnvListItem>, Option<UiError>) {
        match self.call("env.list", json!({})) {
            Ok(value) => match serde_json::from_value::<sysemble_api::EnvListResult>(value) {
                Ok(result) => (result.envs, None),
                Err(error) => (
                    Vec::new(),
                    Some(UiError::internal(
                        "env.list",
                        format!("unexpected result shape: {error}"),
                    )),
                ),
            },
            Err(error) => (Vec::new(), Some(UiError::from_api("env.list", error))),
        }
    }

    fn list_jobs(&self) -> (Vec<JobSummary>, Option<UiError>) {
        match self.call("job.list", json!({})) {
            Ok(value) => match serde_json::from_value::<sysemble_api::JobListResult>(value) {
                Ok(result) => (result.jobs, None),
                Err(error) => (
                    Vec::new(),
                    Some(UiError::internal(
                        "job.list",
                        format!("unexpected result shape: {error}"),
                    )),
                ),
            },
            Err(error) => (Vec::new(), Some(UiError::from_api("job.list", error))),
        }
    }
}

/// The device-owner check the host uses: the system's where it has one and
/// it is wanted, otherwise none (every decision that needs it is refused).
fn owner_check(system: bool) -> Arc<dyn self::decisions::OwnerCheck> {
    #[cfg(target_os = "macos")]
    if system {
        if let Some(check) = self::owner_mac::SystemOwnerCheck::new() {
            return Arc::new(check);
        }
    }
    #[cfg(target_os = "linux")]
    if system {
        return Arc::new(self::owner_linux::SystemOwnerCheck);
    }
    let _ = system;
    Arc::new(self::decisions::NoOwnerCheck)
}

/// Where credential values are kept (design 0016 §2): the system keychain
/// when the app runs for a person (the device-owner check is on), and
/// nowhere otherwise, so that tests and automated runs never touch it —
/// without the check, registering is refused anyway.
///
/// Nowhere on Linux either (design 0037 §6.4): once the session is unlocked,
/// the Secret Service hands a value to any program of the user, an agent on
/// this machine among them, and asks nobody.
fn vault(system: bool) -> Arc<dyn sysemble_runtime::credential::store::Vault> {
    #[cfg(target_os = "macos")]
    if system {
        return Arc::new(self::keychain_mac::Keychain);
    }
    let _ = system;
    Arc::new(sysemble_runtime::credential::store::NoVault)
}

/// `fullscreen` is left out when the page did not name it: the runtime takes
/// that as "leave it as it is".
fn window_params(mut params: Value, fullscreen: Option<bool>) -> Value {
    if let Some(fullscreen) = fullscreen {
        params["fullscreen"] = json!(fullscreen);
    }
    params
}

fn forward_params(mut params: Value, guest_port: Option<u16>, host_port: Option<u16>) -> Value {
    if let Some(port) = guest_port {
        params["guest_port"] = json!(port);
    }
    if let Some(port) = host_port {
        params["host_port"] = json!(port);
    }
    params
}

fn decided_word(decided: &self::decisions::Decided) -> String {
    match decided {
        self::decisions::Decided::Done { .. } => "ok".to_string(),
        self::decisions::Decided::Refused { error } => error.code.clone(),
        self::decisions::Decided::NotSent { owner } => format!("not sent ({owner:?})"),
    }
}

impl InProcessCaller for DesktopApp {
    fn call_in_process(&self, method: &str, params: Value) -> Result<Value, ApiError> {
        self.call(method, params)
    }
}

impl std::fmt::Debug for DesktopApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopApp")
            .field("home", &self.home)
            .field("socket", &self.socket)
            .field("background", &self.background)
            .field("ready", &self.runtime.ready())
            .finish()
    }
}

fn path_status(kind: ComponentKind, path: &Path, source: &str, missing: &str) -> ComponentStatus {
    let found = if kind == ComponentKind::Helper {
        path.is_file()
            && std::fs::metadata(path)
                .map(|metadata| {
                    use std::os::unix::fs::PermissionsExt;
                    metadata.permissions().mode() & 0o111 != 0
                })
                .unwrap_or(false)
    } else {
        path.is_file()
    };
    ComponentStatus {
        kind,
        path: path.display().to_string(),
        found,
        source: source.to_string(),
        detail: if found {
            format!("{} found", kind.label())
        } else {
            missing.to_string()
        },
    }
}

fn supervisor_config(
    options: &HostOptions,
    components: &Components,
    image_ref: &str,
) -> SupervisorConfig {
    let mut config = SupervisorConfig::new(options.home.clone());
    config.vault = vault(options.system_owner_check);
    config.helper_program = PathBuf::from(&components.helper.path);
    config.image_root = image_root(&options.home, &options.overrides);
    config.default_image_ref = image_ref.to_string();
    config.guest_tool = Some(PathBuf::from(&components.guest_tool.path));
    config.app_resources = options.resource_dir.clone();
    config.repo_image_build = if options.resource_dir.is_some() {
        None
    } else {
        options
            .repo_root
            .as_ref()
            .map(|repo| repo.join("engine/vm/image/build"))
            .filter(|path| path.is_dir())
    };
    // A development run is not inside an app bundle: the shipped baselines
    // are read from the checkout (M4 contract Q8).
    if options.resource_dir.is_none() {
        config.baselines = options
            .repo_root
            .as_ref()
            .map(|repo| repo.join("apps/desktop/baselines"))
            .filter(|path| path.is_dir());
    }
    config.helper_shutdown_timeout = options.helper_shutdown_timeout;

    if options.test_local_exec {
        config.executor = Arc::new(LocalExecutor::new());
        config.keys = Arc::new(StaticKeyProvider);
        config.probe = Arc::new(NoAddressProbe);
        config.sleep = Arc::new(AwakeState::new(Box::new(PlatformSleepGuard)));
        // Disks are read through whole for their checksum: small ones do.
        config.disk_gb = 1024 * 1024;
        config.install_off_wait = Duration::from_secs(2);
    }
    config.window_program.clone_from(&options.window_program);
    if options.test_windows {
        config.install_window = true;
    }
    if options.no_address_probe {
        config.probe = Arc::new(NoAddressProbe);
    }
    if options.budget_max_count.is_some() || options.budget_max_memory_mb.is_some() {
        let mut limits = BudgetLimits::default();
        if let Some(count) = options.budget_max_count {
            limits.max_count = count;
        }
        if let Some(memory) = options.budget_max_memory_mb {
            limits.max_memory_mb = memory;
        }
        config.limits = limits;
    }
    if let Some(delay) = options.recovery_delay {
        config.recovery_delay = delay;
    }
    config
}
