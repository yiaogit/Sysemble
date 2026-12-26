//! Tauri command layer for the Sysemble desktop shell (P1-a/P1-b/P1-c/P1-e1).
//!
//! The IPC surface is deliberately tiny. Every command is a thin wrapper
//! around a plain function so the interesting behaviour can be unit-tested
//! without starting a WebView or a window.

use std::path::{Path, PathBuf};

use serde::Serialize;
use sysemble_core::{load_spec, resolve_plan, validate_spec, Diagnostic, Plan};
use tauri::Emitter;

pub mod build;
pub mod engine;
pub mod host;
pub mod inspect;
pub mod install;
#[cfg(target_os = "linux")]
pub mod machine_window;
pub mod shell;

use build::{BuildManager, BuildStarted, BuildStatus};
use engine::EngineInfo;
use inspect::Inspect;
use install::{InstallOptions, InstallPhase, InstallReport, InstallStatus};

/// Repository root as compiled into the desktop binary.
///
/// Debug builds historically start inside `apps/desktop/src-tauri`, so both the
/// example specs and `builders/debian/build.sh` are resolved relative to this
/// directory.
pub(crate) fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// Resolve a path supplied by the UI.
///
/// Paths are relative to the directory the process was started from. Debug
/// builds additionally fall back to the repository root when a relative path
/// does not exist, because the desktop binary normally starts inside
/// `apps/desktop/src-tauri` while the example specs live at `<repo>/examples`.
/// Release builds only ever use the caller-supplied path.
fn resolve_path(raw: &str) -> PathBuf {
    let candidate = PathBuf::from(raw);
    if candidate.is_absolute() || candidate.exists() {
        return candidate;
    }

    #[cfg(debug_assertions)]
    {
        let from_repo = repo_root().join(&candidate);
        if from_repo.exists() {
            return from_repo;
        }
    }

    candidate
}

/// Read the raw spec text for the left-hand source pane.
pub fn read_spec_file(path: &str) -> Result<String, String> {
    let resolved = resolve_path(path);
    std::fs::read_to_string(&resolved)
        .map_err(|error| format!("cannot read spec `{path}`: {error}"))
}

/// Load and validate a spec, returning every diagnostic.
pub fn validate_spec_path(path: &str) -> Result<Vec<Diagnostic>, String> {
    let resolved = resolve_path(path);
    let spec =
        load_spec(&resolved).map_err(|error| format!("cannot validate `{path}`: {error}"))?;
    Ok(validate_spec(&spec))
}

/// Load a spec and resolve it into a build plan.
pub fn plan_spec_path(path: &str) -> Result<Plan, String> {
    let resolved = resolve_path(path);
    let spec = load_spec(&resolved).map_err(|error| format!("cannot plan `{path}`: {error}"))?;
    resolve_plan(&spec).map_err(|error| format!("cannot plan `{path}`: {error}"))
}

/// IPC: raw spec source.
#[tauri::command]
fn read_spec(path: String) -> Result<String, String> {
    read_spec_file(&path)
}

/// IPC: validation diagnostics.
#[tauri::command]
fn validate(path: String) -> Result<Vec<Diagnostic>, String> {
    validate_spec_path(&path)
}

/// IPC: resolved build plan.
#[tauri::command]
fn plan(path: String) -> Result<Plan, String> {
    plan_spec_path(&path)
}

/// Plain wrapper for [`inspect::inspect_spec`], mirroring the `*_command`
/// convention used by the build commands.
fn inspect_command(path: String) -> Result<Inspect, String> {
    inspect::inspect_spec(&path)
}

/// IPC: six declared layers, plan summary, and declared-to-resolved diff.
#[tauri::command]
fn inspect(path: String) -> Result<Inspect, String> {
    inspect_command(path)
}

/// IPC: whether this host can run real builds (P1-e1).
///
/// The plain probe lives in [`engine::engine_info`]; the local name is the
/// command Tauri exposes to the UI.
#[tauri::command]
fn engine_info() -> Result<EngineInfo, String> {
    engine::engine_info()
}

/// Progress payload for the `engine-install-progress` event (P1-e5c).
#[derive(Debug, Clone, Serialize)]
struct InstallProgressPayload {
    phase: InstallPhase,
    percent: u8,
    message: String,
}

impl InstallProgressPayload {
    fn new(phase: InstallPhase, percent: u8, message: Option<String>) -> Self {
        Self {
            phase,
            percent,
            message: message.unwrap_or_else(|| phase.message().to_string()),
        }
    }
}

/// Resolve the bundle and run the installer. Kept synchronous so the blocking
/// Tauri task owns the whole filesystem operation and tests can call it
/// without a window.
fn install_engine_command(
    bundle_dir: Option<String>,
    progress: &dyn Fn(InstallPhase, u8),
) -> Result<InstallReport, String> {
    let root = install::default_install_root()?;
    let bundle = match bundle_dir {
        Some(raw) => {
            let resolved = resolve_path(&raw);
            install::require_bundle_dir(&resolved)?
        }
        None => install::discover_bundle_dir(None)?,
    };
    install::install_from(&bundle, &root, &InstallOptions::default(), progress)
}

/// IPC: install the bundled engine VM into Application Support (P1-e5c).
///
/// The command awaits a blocking worker, so the window stays responsive while
/// `engine-install-progress` events stream `{phase, percent, message}`.
#[tauri::command(rename_all = "snake_case")]
async fn engine_install(
    app: tauri::AppHandle,
    bundle_dir: Option<String>,
) -> Result<InstallReport, String> {
    let event_handle = app.clone();
    let task = tauri::async_runtime::spawn_blocking(move || {
        let progress_handle = event_handle.clone();
        let result = install_engine_command(bundle_dir, &move |phase, percent| {
            let _ = progress_handle.emit(
                "engine-install-progress",
                InstallProgressPayload::new(phase, percent, None),
            );
        });
        if let Err(error) = &result {
            // The installer reports phase=Error, but only the command knows the
            // readable reason; send it as the final event.
            let _ = event_handle.emit(
                "engine-install-progress",
                InstallProgressPayload::new(InstallPhase::Error, 0, Some(error.clone())),
            );
        }
        result
    });
    task.await
        .map_err(|error| format!("engine install task failed: {error}"))?
}

/// IPC: inspect the Application Support installation at startup.
#[tauri::command]
fn engine_install_status() -> Result<InstallStatus, String> {
    let root = install::default_install_root()?;
    Ok(install::install_status(&root))
}

// P1-b build control. The IPC entry points are thin `#[tauri::command]`
// wrappers around these plain functions; keeping the two names apart avoids
// the E0255 duplicate-definition error from a previous attempt.

fn start_build_command(
    manager: &BuildManager,
    spec_path: String,
    out_dir: String,
    mode: String,
) -> Result<BuildStarted, String> {
    manager.start_build(&spec_path, &out_dir, &mode)
}

fn get_build_command(manager: &BuildManager, id: String) -> Result<BuildStatus, String> {
    manager.get_build(&id)
}

fn get_build_log_command(
    manager: &BuildManager,
    id: String,
    tail_lines: Option<u32>,
) -> Result<String, String> {
    manager.get_build_log(&id, tail_lines)
}

fn cancel_build_command(manager: &BuildManager, id: String) -> Result<(), String> {
    manager.cancel_build(&id)
}

/// IPC: start a dry-run or execute builder for a spec.
#[tauri::command(rename_all = "snake_case")]
fn start_build(
    manager: tauri::State<'_, BuildManager>,
    spec_path: String,
    out_dir: String,
    mode: String,
) -> Result<BuildStarted, String> {
    start_build_command(&manager, spec_path, out_dir, mode)
}

/// IPC: snapshot a build's state and exit code.
#[tauri::command(rename_all = "snake_case")]
fn get_build(manager: tauri::State<'_, BuildManager>, id: String) -> Result<BuildStatus, String> {
    get_build_command(&manager, id)
}

/// IPC: tail of `<out>/build.log`.
#[tauri::command(rename_all = "snake_case")]
fn get_build_log(
    manager: tauri::State<'_, BuildManager>,
    id: String,
    tail_lines: Option<u32>,
) -> Result<String, String> {
    get_build_log_command(&manager, id, tail_lines)
}

/// IPC: kill a running builder and mark it cancelled.
#[tauri::command(rename_all = "snake_case")]
fn cancel_build(manager: tauri::State<'_, BuildManager>, id: String) -> Result<(), String> {
    cancel_build_command(&manager, id)
}

/// The name of the app's windows, of its desktop entry and of its icon.
#[cfg(target_os = "linux")]
pub(crate) const APP_ID: &str = "tech.sysemble.desktop";

/// Start the desktop application.
///
/// The runtime is assembled before Tauri starts so that a second instance can
/// exit without creating a Dock icon or a window, and so the socket exists
/// even while the window is still loading. The window shell is
/// [`shell::run`]; all runtime logic lives in [`host`].
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let background =
        host::options::background_intent(std::env::args().skip(1), |key| std::env::var(key).ok());
    let options = host::options::HostOptions::from_process(background);
    // The last places the runtime looks for an image or a tool are below the
    // directory it stands in. A packaged app stands nowhere in particular, as
    // when the command line starts it, and not where a terminal happened to be.
    if options.packaged_on_linux() && options.home.is_absolute() {
        let _ = std::env::set_current_dir("/");
    }

    // Test/CI probe: resolve the exact paths this process will use and exit
    // before starting the runtime or Tauri. The smoke scripts set this through
    // the app bundle's LSEnvironment so they can prove LaunchServices delivered
    // the temporary HOME/SYSEMBLE_* overrides.
    if std::env::var("SYSEMBLE_TEST_PRINT_PATHS").as_deref() == Ok("1") {
        let socket = sysemble_runtime::HomeLayout::new(&options.home).socket_path();
        let provision = options.provision.as_ref();
        let value = serde_json::json!({
            "home": options.home.display().to_string(),
            "user_home": options.user_home.display().to_string(),
            "socket": socket.display().to_string(),
            "resource_dir": options.resource_dir.as_ref().map(|p| p.display().to_string()),
            "bundle_dir": options.bundle_dir.as_ref().map(|p| p.display().to_string()),
            "cli_path": provision.map(|p| p.cli_path.display().to_string()),
            "skill_source": provision.map(|p| p.skill_source.display().to_string()),
            "home_env": std::env::var("HOME").ok(),
            "background": options.background,
        });
        let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string());
        println!("{text}");
        if let Some(path) = std::env::var_os("SYSEMBLE_TEST_PATHS_OUT") {
            let _ = std::fs::write(path, format!("{text}\n"));
        }
        return;
    }

    match host::DesktopApp::start(options) {
        Ok(host::StartOutcome::Running(app)) => shell::run(*app),
        Ok(second) => {
            // Another process owns the runtime. Ask it to show its window
            // (unless this was a `--background` launch), then leave without
            // touching the socket or the runtime.
            if let Err(error) = second.activate_existing() {
                eprintln!("sysemble-desktop: cannot activate the running app: {error}");
            }
            std::process::exit(0);
        }
        Err(error) => {
            eprintln!("sysemble-desktop: cannot start the runtime host: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .expect("repository root should exist")
    }

    fn example(name: &str) -> String {
        repo_root()
            .join("examples")
            .join(name)
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn debian_xfce_validates_without_errors() {
        let path = example("debian-xfce.yaml");
        let diagnostics = validate_spec_path(&path).expect("example spec should load");
        let errors: Vec<_> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.is_error())
            .collect();
        assert!(
            errors.is_empty(),
            "example spec should produce no errors, got: {errors:#?}"
        );
    }

    #[test]
    fn debian_xfce_plans_a_non_empty_package_set() {
        let path = example("debian-xfce.yaml");
        let plan = plan_spec_path(&path).expect("example spec should plan");
        assert!(
            !plan.packages.is_empty(),
            "resolved plan should contain packages"
        );
        assert!(
            plan.estimates.image_mb > 0,
            "resolved plan should carry estimates"
        );
        assert!(
            !plan.modules.is_empty(),
            "resolved plan should list at least the base module"
        );
    }

    #[test]
    fn read_spec_returns_the_file_contents() {
        let path = example("minimal-debian.yaml");
        let text = read_spec_file(&path).expect("example spec should be readable");
        assert!(text.contains("apiVersion: sysemble/v1"));
        assert!(text.contains("minimal-debian"));
    }

    #[test]
    fn missing_paths_are_errors_for_every_command() {
        let path = example("no-such-spec.yaml");

        let results: [(&str, Result<(), String>); 3] = [
            ("read_spec", read_spec_file(&path).map(|_| ())),
            ("validate", validate_spec_path(&path).map(|_| ())),
            ("plan", plan_spec_path(&path).map(|_| ())),
        ];

        for (command, result) in results {
            match result {
                Ok(()) => panic!("`{command}` should fail for a missing path"),
                Err(error) => assert!(
                    error.contains(&path),
                    "`{command}` error should name the path, got: {error}"
                ),
            }
        }
    }
}
