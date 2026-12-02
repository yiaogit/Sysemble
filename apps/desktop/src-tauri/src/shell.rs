//! The Tauri shell around [`crate::host::DesktopApp`].
//!
//! Everything product-relevant (runtime assembly, dashboard data, quit
//! decisions) lives in the `host` module. This file only wires it to macOS:
//! menu-bar extra, application menu, window lifetime, activation policy and
//! the IPC commands the page calls.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::sync::Mutex;
use std::time::Duration;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

use crate::host::activation;
use crate::host::dashboard::{DashboardSnapshot, QuitView};
use crate::host::quit::QuitAction;
use crate::host::{ActionResult, DesktopApp};
#[cfg(target_os = "macos")]
use tauri::tray::{TrayIcon, TrayIconBuilder};

/// OS termination request (SIGTERM/SIGINT). Set by the signal handler, polled
/// by a normal thread; the handler itself only stores an atomic.
static TERMINATE: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "macos")]
const TRAY_REFRESH: Duration = Duration::from_millis(1500);
const ACTIVATION_POLL: Duration = Duration::from_millis(250);
const SIGNAL_POLL: Duration = Duration::from_millis(100);

pub struct ShellState {
    host: Arc<DesktopApp>,
    stop: AtomicBool,
    exiting: AtomicBool,
    /// Diagnostic: the window's page reached the IPC handler at least once.
    page_polled: AtomicBool,
    #[cfg(target_os = "macos")]
    tray: Mutex<Option<TrayIcon>>,
    #[cfg(target_os = "macos")]
    tray_signature: Mutex<String>,
}

impl ShellState {
    fn new(host: Arc<DesktopApp>) -> Self {
        Self {
            host,
            stop: AtomicBool::new(false),
            exiting: AtomicBool::new(false),
            page_polled: AtomicBool::new(false),
            #[cfg(target_os = "macos")]
            tray: Mutex::new(None),
            #[cfg(target_os = "macos")]
            tray_signature: Mutex::new(String::new()),
        }
    }
}

/// Build and run the window shell. Returns after the event loop exits.
pub fn run(host: DesktopApp) {
    install_signal_handlers();
    let state = Arc::new(ShellState::new(Arc::new(host)));

    let menu_event_state = Arc::clone(&state);
    let setup_state = Arc::clone(&state);
    let event_state = Arc::clone(&state);
    let built = tauri::Builder::default()
        .enable_macos_default_menu(false)
        .manage(Arc::clone(&state))
        .manage(crate::build::BuildManager::new())
        .menu(build_app_menu)
        .on_menu_event(move |app, event| {
            handle_menu_event(app, &menu_event_state, event.id().as_ref());
        })
        .setup(move |app| {
            setup(&setup_state, app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            crate::read_spec,
            crate::validate,
            crate::plan,
            crate::inspect,
            crate::engine_info,
            crate::engine_install,
            crate::engine_install_status,
            crate::start_build,
            crate::get_build,
            crate::get_build_log,
            crate::cancel_build,
            runtime_snapshot,
            station_action,
            job_cancel,
            request_quit,
            cancel_quit,
            confirm_quit,
            quit_status
        ])
        .build(tauri::generate_context!());

    let app = match built {
        Ok(app) => app,
        Err(error) => {
            eprintln!("sysemble-desktop: cannot build the window shell: {error}");
            state.host.shutdown();
            std::process::exit(1);
        }
    };

    app.run(move |app, event| handle_run_event(app, event, &event_state));
    state.stop.store(true, Ordering::SeqCst);
    state.host.shutdown();
}

// ---------------------------------------------------------------- app menu

fn build_app_menu<R: tauri::Runtime, M: Manager<R>>(manager: &M) -> tauri::Result<Menu<R>> {
    let show = MenuItem::with_id(
        manager,
        "app-show",
        "Show Sysemble",
        true,
        Some("CmdOrCtrl+Shift+O"),
    )?;
    let quit = MenuItem::with_id(
        manager,
        "app-quit",
        "Quit Sysemble",
        true,
        Some("CmdOrCtrl+Q"),
    )?;
    let separator = PredefinedMenuItem::separator(manager)?;
    let app_menu = Submenu::with_items(manager, "Sysemble", true, &[&show, &separator, &quit])?;

    let undo = PredefinedMenuItem::undo(manager, None)?;
    let redo = PredefinedMenuItem::redo(manager, None)?;
    let edit_separator = PredefinedMenuItem::separator(manager)?;
    let cut = PredefinedMenuItem::cut(manager, None)?;
    let copy = PredefinedMenuItem::copy(manager, None)?;
    let paste = PredefinedMenuItem::paste(manager, None)?;
    let select_all = PredefinedMenuItem::select_all(manager, None)?;
    let edit_menu = Submenu::with_items(
        manager,
        "Edit",
        true,
        &[
            &undo,
            &redo,
            &edit_separator,
            &cut,
            &copy,
            &paste,
            &select_all,
        ],
    )?;

    Menu::with_items(manager, &[&app_menu, &edit_menu])
}

fn handle_menu_event(app: &AppHandle, state: &Arc<ShellState>, id: &str) {
    match id {
        "app-quit" | "tray-quit" => dispatch_quit(app, state),
        "app-show" | "tray-show" => spawn_show_window(app.clone(), Arc::clone(state)),
        other if other.starts_with("tray-env:") => {
            spawn_show_window(app.clone(), Arc::clone(state));
        }
        _ => {}
    }
}

// ------------------------------------------------------------------- setup

fn setup(state: &Arc<ShellState>, app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    {
        use tauri::ActivationPolicy;
        let policy = if state.host.background() {
            ActivationPolicy::Accessory
        } else {
            ActivationPolicy::Regular
        };
        app.set_activation_policy(policy);
    }

    #[cfg(target_os = "macos")]
    create_tray(app, state)?;

    start_background_threads(app.handle().clone(), Arc::clone(state));

    if !state.host.background() {
        if let Err(error) = show_main_window(app.handle(), state) {
            eprintln!("sysemble-desktop: cannot show the main window: {error}");
        }
    }
    state.host.trace(if state.host.background() {
        "background launch"
    } else {
        "window launch"
    });
    Ok(())
}

fn start_background_threads(app: AppHandle, state: Arc<ShellState>) {
    #[cfg(target_os = "macos")]
    {
        let refresh_state = Arc::clone(&state);
        let refresh_app = app.clone();
        std::thread::Builder::new()
            .name("sysemble-tray-refresh".to_string())
            .spawn(move || refresh_tray(refresh_app, refresh_state))
            .ok();
    }

    let activation_state = Arc::clone(&state);
    let activation_app = app.clone();
    let home = state.host.home().to_path_buf();
    std::thread::Builder::new()
        .name("sysemble-activation".to_string())
        .spawn(move || {
            while !activation_state.stop.load(Ordering::SeqCst) {
                if activation::take_activation(&home) {
                    activation_state.host.trace("activation requested");
                    spawn_show_window(activation_app.clone(), Arc::clone(&activation_state));
                }
                std::thread::sleep(ACTIVATION_POLL);
            }
        })
        .ok();

    let signal_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("sysemble-signals".to_string())
        .spawn(move || {
            while !signal_state.stop.load(Ordering::SeqCst) {
                if TERMINATE.swap(false, Ordering::SeqCst) {
                    signal_state.host.trace("termination signal");
                    if signal_state.host.force_quit() {
                        dispatch_graceful_exit(&app, &signal_state);
                    }
                }
                std::thread::sleep(SIGNAL_POLL);
            }
        })
        .ok();
}

// ------------------------------------------------------------------ window

fn show_main_window(app: &AppHandle, state: &Arc<ShellState>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        // A menu-bar-only app must become a normal app before it can take
        // focus (S11 experiments c/d).
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    }
    let window = match app.get_webview_window("main") {
        Some(window) => window,
        None => build_main_window(app).map_err(|error| error.to_string())?,
    };
    window.show().map_err(|error| error.to_string())?;
    let _ = window.unminimize();
    window.set_focus().map_err(|error| error.to_string())?;
    state.host.trace("window shown");
    Ok(())
}

fn build_main_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Sysemble")
        .inner_size(1100.0, 860.0)
        .min_inner_size(900.0, 640.0)
        .resizable(true)
        .center()
        .build()
}

fn spawn_show_window(app: AppHandle, state: Arc<ShellState>) {
    std::thread::Builder::new()
        .name("sysemble-show-window".to_string())
        .spawn(move || {
            if let Err(error) = show_main_window(&app, &state) {
                eprintln!("sysemble-desktop: cannot show the window: {error}");
            }
        })
        .ok();
}

// -------------------------------------------------------------------- tray

#[cfg(target_os = "macos")]
fn create_tray(
    app: &mut tauri::App,
    state: &Arc<ShellState>,
) -> Result<(), Box<dyn std::error::Error>> {
    let snapshot = state.host.snapshot();
    let menu = build_tray_menu(app.handle(), &snapshot)?;
    let tray_state = Arc::clone(state);
    let tray = TrayIconBuilder::with_id("sysemble-tray")
        .icon(tray_icon())
        .icon_as_template(true)
        .tooltip("Sysemble")
        .menu(&menu)
        .on_menu_event(move |app, event| {
            handle_menu_event(app, &tray_state, event.id().as_ref());
        })
        .build(app)?;
    update_tray_labels(&tray, &snapshot);
    let signature = tray_signature(&snapshot);
    *state
        .tray
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(tray);
    *state
        .tray_signature
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = signature;
    Ok(())
}

#[cfg(target_os = "macos")]
fn refresh_tray(app: AppHandle, state: Arc<ShellState>) {
    while !state.stop.load(Ordering::SeqCst) {
        let snapshot = state.host.snapshot();
        let signature = tray_signature(&snapshot);
        let changed = {
            let current = state
                .tray_signature
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *current != signature
        };
        if changed {
            if let Some(tray) = state
                .tray
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
            {
                match build_tray_menu(&app, &snapshot) {
                    Ok(menu) => {
                        if let Err(error) = tray.set_menu(Some(menu)) {
                            eprintln!("sysemble-desktop: cannot update the tray menu: {error}");
                        }
                        update_tray_labels(&tray, &snapshot);
                    }
                    Err(error) => {
                        eprintln!("sysemble-desktop: cannot build the tray menu: {error}");
                    }
                }
            }
            *state
                .tray_signature
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = signature;
        }
        std::thread::sleep(TRAY_REFRESH);
    }
}

#[cfg(target_os = "macos")]
fn build_tray_menu<R: tauri::Runtime>(
    app: &AppHandle<R>,
    snapshot: &DashboardSnapshot,
) -> tauri::Result<Menu<R>> {
    let show = MenuItem::with_id(app, "tray-show", "Open window", true, None::<&str>)?;
    let mut items: Vec<MenuItem<R>> = Vec::new();
    if snapshot.stations.is_empty() {
        items.push(MenuItem::with_id(
            app,
            "tray-none",
            "No workspaces",
            false,
            None::<&str>,
        )?);
    } else {
        for station in &snapshot.stations {
            let label = format!(
                "{} · {} · {}",
                station.list.name,
                state_label(station.list.state),
                owner_label(station.list.owner)
            );
            items.push(MenuItem::with_id(
                app,
                format!("tray-env:{}", station.list.name),
                label,
                true,
                None::<&str>,
            )?);
        }
    }
    let first_separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "tray-quit", "Quit Sysemble", true, None::<&str>)?;

    let mut refs: Vec<&dyn tauri::menu::IsMenuItem<R>> = Vec::new();
    refs.push(&show);
    let second_separator = PredefinedMenuItem::separator(app)?;
    refs.push(&second_separator);
    for item in &items {
        refs.push(item);
    }
    refs.push(&first_separator);
    refs.push(&quit);
    Menu::with_items(app, &refs)
}

#[cfg(target_os = "macos")]
fn update_tray_labels(tray: &TrayIcon, snapshot: &DashboardSnapshot) {
    let count = snapshot
        .stations
        .iter()
        .filter(|station| {
            !matches!(
                station.list.state,
                sysemble_api::EnvState::Stopped | sysemble_api::EnvState::Failed
            )
        })
        .count();
    // The number next to the icon is the running-workspace count required by
    // the task; it stays visible (as `0`) when nothing is running.
    if let Err(error) = tray.set_title(Some(count.to_string())) {
        eprintln!("sysemble-desktop: cannot set the tray title: {error}");
    }
}

#[cfg(target_os = "macos")]
fn tray_signature(snapshot: &DashboardSnapshot) -> String {
    let mut signature = String::new();
    for station in &snapshot.stations {
        signature.push_str(&format!(
            "{}:{}:{:?};",
            station.list.name,
            state_label(station.list.state),
            station.list.owner
        ));
    }
    signature
}

#[cfg(target_os = "macos")]
fn state_label(state: sysemble_api::EnvState) -> &'static str {
    use sysemble_api::EnvState;
    match state {
        EnvState::Creating => "creating",
        EnvState::Starting => "starting",
        EnvState::Ready => "ready",
        EnvState::Stopping => "stopping",
        EnvState::Stopped => "stopped",
        EnvState::Failed => "failed",
        EnvState::Checkpointing => "checkpointing",
    }
}

#[cfg(target_os = "macos")]
fn owner_label(owner: sysemble_api::Owner) -> &'static str {
    use sysemble_api::Owner;
    match owner {
        Owner::Agent => "agent",
        Owner::User => "you",
        Owner::AgentToUser => "handing over",
    }
}

/// 22x22 template image (a rounded frame plus a dot), drawn in memory so the
/// icon needs no image decoder and follows the system light/dark appearance.
#[cfg(target_os = "macos")]
fn tray_icon() -> tauri::image::Image<'static> {
    const SIZE: u32 = 22;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let border = (2..=19).contains(&x)
                && (2..=19).contains(&y)
                && (x <= 3 || x >= 18 || y <= 3 || y >= 18);
            let dot = (8..=13).contains(&x) && (8..=13).contains(&y);
            if border || dot {
                let index = ((y * SIZE + x) * 4) as usize;
                rgba[index + 3] = 255;
            }
        }
    }
    tauri::image::Image::new_owned(rgba, SIZE, SIZE)
}

// -------------------------------------------------------------------- quit

fn dispatch_quit(app: &AppHandle, state: &Arc<ShellState>) {
    match state.host.request_quit() {
        QuitAction::ExitNow => dispatch_graceful_exit(app, state),
        QuitAction::Confirm(_) | QuitAction::AlreadyConfirming(_) => {
            // Show the window; the page renders the plan from its next
            // snapshot. Emitting as well makes an already-open page react
            // without waiting for the 1.5 s poll.
            spawn_show_window(app.clone(), Arc::clone(state));
            if let Some(plan) = state.host.quit_view().plan {
                let _ = app.emit("quit-requested", plan);
            }
        }
        QuitAction::AlreadyQuitting => {}
    }
}

fn dispatch_graceful_exit(app: &AppHandle, state: &Arc<ShellState>) {
    if state.exiting.swap(true, Ordering::SeqCst) {
        return;
    }
    state.stop.store(true, Ordering::SeqCst);
    state.host.trace("graceful exit scheduled");
    let app = app.clone();
    let state = Arc::clone(state);
    std::thread::Builder::new()
        .name("sysemble-quit".to_string())
        .spawn(move || {
            let _ = app.emit("quit-stopping", ());
            // Supervisor::shutdown sends `stop` to every helper (or closes its
            // control stdin) and waits for a normal guest shutdown. Only then
            // is the process exited.
            state.host.shutdown();
            app.exit(0);
        })
        .ok();
}

// -------------------------------------------------------------- run events

fn handle_run_event(_app: &AppHandle, event: RunEvent, state: &Arc<ShellState>) {
    match event {
        RunEvent::ExitRequested { code, api, .. } => {
            if code.is_none() {
                // The last window was closed. Stay resident in the menu bar.
                #[cfg(target_os = "macos")]
                {
                    let _ = _app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                }
                state.host.trace("last window closed");
                api.prevent_exit();
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            if !state.exiting.load(Ordering::SeqCst) {
                spawn_show_window(_app.clone(), Arc::clone(state));
            }
        }
        RunEvent::Exit => {
            state.stop.store(true, Ordering::SeqCst);
            state.host.shutdown();
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- signals

#[cfg(unix)]
fn install_signal_handlers() {
    extern "C" fn request_terminate(_signal: libc::c_int) {
        TERMINATE.store(true, Ordering::SeqCst);
    }
    // SAFETY: the handler only stores an atomic, which is async-signal-safe.
    unsafe {
        libc::signal(
            libc::SIGTERM,
            request_terminate as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGINT,
            request_terminate as *const () as libc::sighandler_t,
        );
    }
}

#[cfg(not(unix))]
fn install_signal_handlers() {}

// -------------------------------------------------------------------- IPC

#[tauri::command]
async fn runtime_snapshot(
    state: tauri::State<'_, Arc<ShellState>>,
) -> Result<DashboardSnapshot, String> {
    let state = Arc::clone(state.inner());
    if !state.page_polled.swap(true, Ordering::SeqCst) {
        state.host.trace("window page polled");
    }
    tauri::async_runtime::spawn_blocking(move || state.host.snapshot())
        .await
        .map_err(|error| format!("snapshot task failed: {error}"))
}

#[tauri::command]
async fn station_action(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    action: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.station_action(&env, &action))
        .await
        .map_err(|error| format!("station action task failed: {error}"))
}

#[tauri::command]
async fn job_cancel(
    state: tauri::State<'_, Arc<ShellState>>,
    job: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.cancel_job(&job))
        .await
        .map_err(|error| format!("job cancel task failed: {error}"))
}

#[tauri::command]
fn request_quit(app: AppHandle, state: tauri::State<'_, Arc<ShellState>>) -> QuitView {
    dispatch_quit(&app, state.inner());
    state.host.quit_view()
}

#[tauri::command]
fn cancel_quit(state: tauri::State<'_, Arc<ShellState>>) -> bool {
    state.host.cancel_quit()
}

#[tauri::command]
fn confirm_quit(app: AppHandle, state: tauri::State<'_, Arc<ShellState>>) -> bool {
    if !state.host.confirm_quit() {
        return false;
    }
    dispatch_graceful_exit(&app, state.inner());
    true
}

#[tauri::command]
fn quit_status(state: tauri::State<'_, Arc<ShellState>>) -> QuitView {
    state.host.quit_view()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn state_and_owner_labels_are_human_readable() {
        assert_eq!(state_label(sysemble_api::EnvState::Ready), "ready");
        assert_eq!(owner_label(sysemble_api::Owner::User), "you");
        assert_eq!(
            owner_label(sysemble_api::Owner::AgentToUser),
            "handing over"
        );
    }
}
