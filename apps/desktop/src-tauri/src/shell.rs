//! The Tauri shell around [`crate::host::DesktopApp`].
//!
//! Everything product-relevant (runtime assembly, dashboard data, quit
//! decisions) lives in the `host` module. This file only wires it to macOS:
//! menu-bar extra, application menu, window lifetime, activation policy and
//! the IPC commands the page calls.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

use crate::host::activation;
use crate::host::dashboard::{DashboardSnapshot, QuitView, TreesView};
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
/// How often the host looks for requests waiting for approval and failed
/// jobs to tell the user about (design 0020 §9).
const NOTICE_POLL: Duration = Duration::from_secs(2);
/// Test and development runs that must not reach the system's notification
/// centre set this to `off`; the notices are still decided and logged.
pub const NOTICES_ENV: &str = "SYSEMBLE_NOTICES";
const SIGNAL_POLL: Duration = Duration::from_millis(100);

pub struct ShellState {
    host: Arc<DesktopApp>,
    stop: AtomicBool,
    exiting: AtomicBool,
    /// Diagnostic: the window's page reached the IPC handler at least once.
    page_polled: AtomicBool,
    /// The language the shell menus use. Set by the page via `set_language`;
    /// never persisted by the backend.
    language: Mutex<Language>,
    #[cfg(target_os = "macos")]
    tray: Mutex<Option<TrayIcon>>,
    #[cfg(target_os = "macos")]
    tray_signature: Mutex<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Zh,
    En,
}

impl Language {
    /// `LANG` or `LC_ALL` starting with `zh` selects Chinese; everything else
    /// is English. No system API or extra dependency is involved.
    fn from_environment() -> Self {
        let lang = std::env::var("LANG").ok();
        let lc_all = std::env::var("LC_ALL").ok();
        Self::from_locale_values(lang.as_deref(), lc_all.as_deref())
    }

    fn from_locale_values(lang: Option<&str>, lc_all: Option<&str>) -> Self {
        for value in [lang, lc_all].into_iter().flatten() {
            if value.to_ascii_lowercase().starts_with("zh") {
                return Self::Zh;
            }
        }
        Self::En
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "zh" => Some(Self::Zh),
            "en" => Some(Self::En),
            _ => None,
        }
    }

    /// The same language as the runtime's requests name it.
    fn api(self) -> sysemble_api::Lang {
        match self {
            Self::Zh => sysemble_api::Lang::Zh,
            Self::En => sysemble_api::Lang::En,
        }
    }

    fn open_label(self) -> &'static str {
        match self {
            Self::Zh => "打开 Sysemble",
            Self::En => "Open Sysemble",
        }
    }

    fn quit_label(self) -> &'static str {
        match self {
            Self::Zh => "退出 Sysemble",
            Self::En => "Quit Sysemble",
        }
    }
}

impl ShellState {
    fn new(host: Arc<DesktopApp>) -> Self {
        let language = Language::from_environment();
        host.set_lang(language.api());
        Self {
            host,
            stop: AtomicBool::new(false),
            exiting: AtomicBool::new(false),
            page_polled: AtomicBool::new(false),
            language: Mutex::new(language),
            #[cfg(target_os = "macos")]
            tray: Mutex::new(None),
            #[cfg(target_os = "macos")]
            tray_signature: Mutex::new(String::new()),
        }
    }

    fn language(&self) -> Language {
        *self
            .language
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn set_language(&self, language: Language) {
        *self
            .language
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = language;
        self.host.set_lang(language.api());
    }
}

/// Build and run the window shell. Returns after the event loop exits.
pub fn run(host: DesktopApp) {
    install_signal_handlers();
    // A dock or a list of windows finds the desktop entry by this name, and
    // it has to be there before the first window.
    #[cfg(target_os = "linux")]
    gtk::glib::set_prgname(Some(crate::APP_ID));
    let state = Arc::new(ShellState::new(Arc::new(host)));

    let menu_event_state = Arc::clone(&state);
    let menu_state = Arc::clone(&state);
    let setup_state = Arc::clone(&state);
    let event_state = Arc::clone(&state);
    let built = tauri::Builder::default()
        .enable_macos_default_menu(false)
        .manage(Arc::clone(&state))
        .manage(crate::build::BuildManager::new())
        .menu(move |app| build_app_menu(app, menu_state.language()))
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
            tree_snapshot,
            station_action,
            target_frame,
            env_frame,
            target_input,
            env_window,
            target_window,
            env_forward,
            target_forward,
            env_suspend,
            target_suspend,
            install_list,
            install_start,
            install_window,
            install_stop,
            install_resume,
            install_attach,
            install_detach,
            install_grow,
            install_finish,
            install_abandon,
            image_list,
            image_rm,
            image_grow,
            env_grow,
            display_open,
            display_poll,
            display_touch,
            display_close,
            job_cancel,
            pending_snapshot,
            approval_decide,
            review_decide,
            gates_save,
            credential_add,
            credential_rm,
            credential_detach,
            notices_get,
            notices_save,
            read_method,
            evidence_file,
            set_language,
            request_quit,
            cancel_quit,
            confirm_quit,
            quit_status,
            offline_get,
            offline_save,
            env_restore,
            review_changes,
            credential_attach,
            evidence_export,
            evidence_sign,
            evidence_sbom_diff,
            image_export,
            image_import,
            checkpoint_export,
            replay_state_import,
            verify_replay,
            claim_list,
            check_status,
            check_show,
            check_confirm,
            verify_compare,
            state_list,
            state_rm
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

fn build_app_menu<R: tauri::Runtime, M: Manager<R>>(
    manager: &M,
    language: Language,
) -> tauri::Result<Menu<R>> {
    let show = MenuItem::with_id(
        manager,
        "app-show",
        language.open_label(),
        true,
        Some("CmdOrCtrl+Shift+O"),
    )?;
    let quit = MenuItem::with_id(
        manager,
        "app-quit",
        language.quit_label(),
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
        "tray-pending" => {
            spawn_show_window(app.clone(), Arc::clone(state));
            // A page that is already open moves to Pending; a new one starts
            // there anyway.
            let _ = app.emit("show-view", "inbox");
        }
        other if other.starts_with("tray-takeover:") => {
            let name = other.trim_start_matches("tray-takeover:").to_string();
            spawn_tray_action(app, state, name, "takeover");
        }
        other if other.starts_with("tray-handback:") => {
            let name = other.trim_start_matches("tray-handback:").to_string();
            spawn_tray_action(app, state, name, "handback");
        }
        _ => {}
    }
}

/// Tray actions run as the user, in a worker so the menu event loop is never
/// blocked by a helper wait. A failure keeps the message in the trace and
/// brings the window forward; success stays quiet.
fn spawn_tray_action(app: &AppHandle, state: &Arc<ShellState>, name: String, action: &'static str) {
    let app = app.clone();
    let state = Arc::clone(state);
    std::thread::Builder::new()
        .name(format!("sysemble-tray-{action}"))
        .spawn(move || {
            let result = state.host.station_action(&name, action);
            if !result.ok {
                let detail = result
                    .error
                    .as_ref()
                    .map(|error| format!("{}: {}", error.code, error.message))
                    .unwrap_or_else(|| "unknown error".to_string());
                state
                    .host
                    .trace(&format!("tray {action} {name} failed: {detail}"));
                spawn_show_window(app, state);
            }
        })
        .ok();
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

    let centre = notice_centre(&app, &state);
    let notice_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("sysemble-notices".to_string())
        .spawn(move || watch_notices(notice_state, centre))
        .ok();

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

/// Where notices go: the system's centre for the app of a package, nowhere
/// otherwise (a development build, another host, or `SYSEMBLE_NOTICES=off`).
/// To be called on the main thread.
fn notice_centre(
    app: &AppHandle,
    state: &Arc<ShellState>,
) -> Box<dyn crate::host::notices::Deliver> {
    let off = std::env::var(NOTICES_ENV).ok().as_deref() == Some("off");
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| crate::host::options::resource_dir_for_exe(&exe))
        .is_some();
    #[cfg(target_os = "macos")]
    if !off {
        if let Some(centre) = crate::host::notify_mac::SystemCentre::for_this_app(bundled) {
            return Box::new(centre);
        }
    }
    #[cfg(target_os = "linux")]
    if !off && bundled {
        let window = app.clone();
        let centre = crate::host::notify_linux::SystemCentre::new(move || {
            window
                .get_webview_window("main")
                .and_then(|window| window.is_focused().ok())
                .unwrap_or(false)
        });
        let (app, state) = (app.clone(), Arc::clone(state));
        centre.on_click(move || {
            spawn_show_window(app.clone(), Arc::clone(&state));
            let _ = app.emit("show-view", "inbox");
        });
        return Box::new(centre);
    }
    let _ = (off, bundled, app, state);
    Box::new(crate::host::notices::Silent)
}

fn watch_notices(state: Arc<ShellState>, centre: Box<dyn crate::host::notices::Deliver>) {
    use crate::host::notices::{sentence, Tongue, Watcher};
    let mut watcher = Watcher::new();
    while !state.stop.load(Ordering::SeqCst) {
        if state.host.runtime_ready() {
            let settings = state.host.notice_settings();
            for notice in watcher.look(state.host.as_ref(), settings) {
                let tongue = match state.language() {
                    Language::Zh => Tongue::Zh,
                    Language::En => Tongue::En,
                };
                state
                    .host
                    .trace(&format!("notice {}", crate::host::notices::kind(&notice)));
                centre.deliver(&sentence(&notice, tongue));
            }
        }
        std::thread::sleep(NOTICE_POLL);
    }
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

/// The least size the window asks for. A desktop that tiles its windows gives
/// one the room there is, whatever it asks for: a window that insists on more
/// is drawn larger and squeezed into its place, and a click lands beside what
/// is seen there (experiment LX25). The page goes by the width it gets.
const LEAST_SIZE: (f64, f64) = if cfg!(target_os = "linux") {
    (320.0, 240.0)
} else {
    (900.0, 640.0)
};

fn build_main_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Sysemble")
        .inner_size(1100.0, 860.0)
        .min_inner_size(LEAST_SIZE.0, LEAST_SIZE.1)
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

// ------------------------------------------------------------- tray model
//
// What the menu-bar menu contains is decided here, without the window toolkit,
// so it can be tested on every platform. Only macOS has a menu-bar extra to
// draw it with; elsewhere the model is compiled and tested but not called,
// which is why its items allow dead code off macOS.

use sysemble_api::{EnvListItem, EnvState, Owner};

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayItemKind {
    Status,
    /// What waits for the user; opens the window on Pending.
    Pending,
    Station,
    Separator,
    Open,
    Quit,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct TrayItem {
    kind: TrayItemKind,
    id: String,
    text: String,
    enabled: bool,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl TrayItem {
    fn new(
        kind: TrayItemKind,
        id: impl Into<String>,
        text: impl Into<String>,
        enabled: bool,
    ) -> Self {
        Self {
            kind,
            id: id.into(),
            text: text.into(),
            enabled,
        }
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn live_station(station: &EnvListItem) -> bool {
    // An archived workspace has no live disk and nothing running. The
    // default `env.list` does not return one; this keeps the rule right if a
    // caller ever asks for all of them.
    !matches!(
        station.state,
        EnvState::Stopped | EnvState::Failed | EnvState::Archived
    )
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn state_text(state: EnvState, language: Language) -> &'static str {
    match (state, language) {
        (EnvState::Creating, Language::Zh) => "正在创建",
        (EnvState::Starting, Language::Zh) => "正在启动",
        (EnvState::Stopping, Language::Zh) => "正在停止",
        (EnvState::Checkpointing, Language::Zh) => "正在创建检查点",
        (EnvState::Creating, Language::En) => "Creating",
        (EnvState::Starting, Language::En) => "Starting",
        (EnvState::Stopping, Language::En) => "Stopping",
        (EnvState::Checkpointing, Language::En) => "Saving a checkpoint",
        // Ready stations are action rows, not state rows; these are only a
        // defensive fallback if a future state reaches here.
        (EnvState::Ready, Language::Zh) => "运行中",
        (EnvState::Ready, Language::En) => "ready",
        (EnvState::Stopped, Language::Zh) => "已停止",
        (EnvState::Stopped, Language::En) => "stopped",
        (EnvState::Failed, Language::Zh) => "出了问题",
        (EnvState::Failed, Language::En) => "failed",
        (EnvState::Archived, Language::Zh) => "已归档",
        (EnvState::Archived, Language::En) => "archived",
    }
}

/// Pure menu model: the ordered entries the tray should contain. The Tauri
/// wrapper below only turns these entries into real menu items.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn tray_menu_model(stations: &[EnvListItem], language: Language) -> Vec<TrayItem> {
    let mut live: Vec<&EnvListItem> = stations
        .iter()
        .filter(|station| live_station(station))
        .collect();
    live.sort_by(|a, b| a.name.cmp(&b.name));
    let count = live.len();
    let status = match (count, language) {
        (0, Language::Zh) => "没有工位在运行".to_string(),
        (0, Language::En) => "Nothing running".to_string(),
        (n, Language::Zh) => format!("{n} 台工位在运行"),
        (n, Language::En) => format!("{n} running"),
    };
    let mut items = vec![TrayItem::new(
        TrayItemKind::Status,
        "tray-status",
        status,
        false,
    )];
    for station in live {
        let name = &station.name;
        match (station.state, station.owner) {
            (EnvState::Ready, Owner::Agent) => items.push(TrayItem::new(
                TrayItemKind::Station,
                format!("tray-takeover:{name}"),
                match language {
                    Language::Zh => format!("接管 {name}"),
                    Language::En => format!("Take over {name}"),
                },
                true,
            )),
            (EnvState::Ready, Owner::User | Owner::AgentToUser) => items.push(TrayItem::new(
                TrayItemKind::Station,
                format!("tray-handback:{name}"),
                match language {
                    Language::Zh => format!("交还 {name}"),
                    Language::En => format!("Hand back {name}"),
                },
                true,
            )),
            (state, _) => items.push(TrayItem::new(
                TrayItemKind::Station,
                format!("tray-state:{name}"),
                format!("{name} · {}", state_text(state, language)),
                false,
            )),
        }
    }
    items.push(TrayItem::new(
        TrayItemKind::Separator,
        "tray-separator-1",
        "",
        false,
    ));
    items.push(TrayItem::new(
        TrayItemKind::Open,
        "tray-show",
        language.open_label(),
        true,
    ));
    items.push(TrayItem::new(
        TrayItemKind::Separator,
        "tray-separator-2",
        "",
        false,
    ));
    items.push(TrayItem::new(
        TrayItemKind::Quit,
        "tray-quit",
        language.quit_label(),
        true,
    ));
    items
}

/// The menu with what waits for the user on top (design 0007 §5, 0020 §2):
/// requests waiting for approval and nodes to confirm.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn tray_menu(stations: &[EnvListItem], pending: usize, language: Language) -> Vec<TrayItem> {
    let mut items = tray_menu_model(stations, language);
    if pending > 0 {
        let text = match (pending, language) {
            (n, Language::Zh) => format!("有 {n} 件事需要你处理"),
            (1, Language::En) => "1 thing needs you".to_string(),
            (n, Language::En) => format!("{n} things need you"),
        };
        items.insert(
            0,
            TrayItem::new(TrayItemKind::Pending, "tray-pending", text, true),
        );
    }
    items
}

/// The number on the menu-bar icon: what waits for the user, absent at
/// zero (design 0007 §3, 0020 §2).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn tray_title(count: usize) -> Option<String> {
    (count > 0).then(|| count.to_string())
}

// -------------------------------------------------------------------- tray

#[cfg(target_os = "macos")]
fn create_tray(
    app: &mut tauri::App,
    state: &Arc<ShellState>,
) -> Result<(), Box<dyn std::error::Error>> {
    let snapshot = state.host.snapshot();
    let waiting = state.host.pending();
    let pending = waiting.approvals.len() + waiting.reviews.len();
    let language = state.language();
    let menu = build_tray_menu(app.handle(), &snapshot, pending, language)?;
    // No menu handler on the icon itself: the app-wide handler installed in
    // `run` already receives the events of this menu, and a second handler
    // here made every choice run twice.
    let tray = TrayIconBuilder::with_id("sysemble-tray")
        .icon(tray_icon())
        .icon_as_template(true)
        .tooltip("Sysemble")
        .menu(&menu)
        .build(app)?;
    update_tray_labels(&tray, pending);
    let signature = tray_signature(&snapshot, pending, language);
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
        let waiting = state.host.pending();
        let pending = waiting.approvals.len() + waiting.reviews.len();
        let language = state.language();
        let signature = tray_signature(&snapshot, pending, language);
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
                match build_tray_menu(&app, &snapshot, pending, language) {
                    Ok(menu) => {
                        if let Err(error) = tray.set_menu(Some(menu)) {
                            eprintln!("sysemble-desktop: cannot update the tray menu: {error}");
                        }
                        update_tray_labels(&tray, pending);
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
    pending: usize,
    language: Language,
) -> tauri::Result<Menu<R>> {
    let lists: Vec<EnvListItem> = snapshot
        .stations
        .iter()
        .map(|station| station.list.clone())
        .collect();
    let model = tray_menu(&lists, pending, language);
    let mut items: Vec<Box<dyn tauri::menu::IsMenuItem<R>>> = Vec::new();
    for entry in model {
        if entry.kind == TrayItemKind::Separator {
            items.push(Box::new(PredefinedMenuItem::separator(app)?));
        } else {
            items.push(Box::new(MenuItem::with_id(
                app,
                entry.id,
                entry.text,
                entry.enabled,
                None::<&str>,
            )?));
        }
    }
    let refs: Vec<&dyn tauri::menu::IsMenuItem<R>> =
        items.iter().map(|item| item.as_ref()).collect();
    Menu::with_items(app, &refs)
}

#[cfg(target_os = "macos")]
fn update_tray_labels(tray: &TrayIcon, pending: usize) {
    // `set_title(None)` clears the title in Tauri's tray API; passing `Some`
    // shows the count, so zero is genuinely absent rather than "0".
    let title = tray_title(pending);
    if let Err(error) = tray.set_title(title) {
        eprintln!("sysemble-desktop: cannot set the tray title: {error}");
    }
}

#[cfg(target_os = "macos")]
fn tray_signature(snapshot: &DashboardSnapshot, pending: usize, language: Language) -> String {
    let lists: Vec<EnvListItem> = snapshot
        .stations
        .iter()
        .map(|station| station.list.clone())
        .collect();
    tray_signature_for(&lists, pending, language)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn tray_signature_for(stations: &[EnvListItem], pending: usize, language: Language) -> String {
    format!("{language:?}|{:?}", tray_menu(stations, pending, language))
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
        // The toolkit keeps a window's menu bar under the window's address in
        // memory. The next window often has the same one, and would be taken
        // for a window that has its menu bar: no menu, and no way to quit.
        #[cfg(target_os = "linux")]
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::CloseRequested { .. },
            ..
        } => {
            if let Some(window) = _app.get_webview_window(&label) {
                let _ = window.remove_menu();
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
async fn tree_snapshot(state: tauri::State<'_, Arc<ShellState>>) -> Result<TreesView, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.trees())
        .await
        .map_err(|error| format!("tree task failed: {error}"))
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
async fn env_frame(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    known: Option<String>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.env_frame(&env, known.as_deref()))
        .await
        .map_err(|error| format!("workspace frame task failed: {error}"))
}

#[tauri::command]
async fn target_frame(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    name: Option<String>,
    known: Option<String>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state
            .host
            .target_frame(&env, name.as_deref(), known.as_deref())
    })
    .await
    .map_err(|error| format!("target frame task failed: {error}"))
}

#[tauri::command]
async fn display_open(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    name: Option<String>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.display_open(&env, name.as_deref()))
        .await
        .map_err(|error| format!("display open task failed: {error}"))
}

/// The answer is bytes, not text: the pixels go to the page as they are.
#[tauri::command]
async fn display_poll(
    state: tauri::State<'_, Arc<ShellState>>,
    id: u64,
    known: Option<u32>,
    wait_ms: u64,
) -> Result<tauri::ipc::Response, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.display_poll(id, known, wait_ms))
        .await
        .map(tauri::ipc::Response::new)
        .map_err(|error| format!("display poll task failed: {error}"))
}

#[tauri::command]
async fn display_touch(
    state: tauri::State<'_, Arc<ShellState>>,
    id: u64,
    touches: serde_json::Value,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.display_touch(id, touches))
        .await
        .map_err(|error| format!("display touch task failed: {error}"))
}

#[tauri::command]
async fn display_close(
    state: tauri::State<'_, Arc<ShellState>>,
    id: Option<u64>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.display_close(id))
        .await
        .map_err(|error| format!("display close task failed: {error}"))
}

#[tauri::command]
async fn target_input(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    name: Option<String>,
    input: serde_json::Value,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state.host.target_input(&env, name.as_deref(), input)
    })
    .await
    .map_err(|error| format!("target input task failed: {error}"))
}

#[tauri::command]
async fn env_window(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    action: String,
    fullscreen: Option<bool>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.env_window(&env, &action, fullscreen))
        .await
        .map_err(|error| format!("workspace window task failed: {error}"))
}

#[tauri::command]
async fn target_window(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    name: Option<String>,
    action: String,
    fullscreen: Option<bool>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state
            .host
            .target_window(&env, name.as_deref(), &action, fullscreen)
    })
    .await
    .map_err(|error| format!("target window task failed: {error}"))
}

/// A port of a workspace on this Mac's loopback (design 0029).
#[tauri::command]
async fn env_forward(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    action: String,
    guest_port: Option<u16>,
    host_port: Option<u16>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state.host.env_forward(&env, &action, guest_port, host_port)
    })
    .await
    .map_err(|error| format!("workspace forward task failed: {error}"))
}

#[tauri::command]
async fn target_forward(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    name: String,
    action: String,
    guest_port: Option<u16>,
    host_port: Option<u16>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state
            .host
            .target_forward(&env, &name, &action, guest_port, host_port)
    })
    .await
    .map_err(|error| format!("target forward task failed: {error}"))
}

/// A workspace kept with its memory, and on from there (design 0028).
#[tauri::command]
async fn env_suspend(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    action: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.env_suspend(&env, &action))
        .await
        .map_err(|error| format!("workspace suspend task failed: {error}"))
}

#[tauri::command]
async fn target_suspend(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    name: String,
    action: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.target_suspend(&env, &name, &action))
        .await
        .map_err(|error| format!("target suspend task failed: {error}"))
}

/// The machines a person installs from a disc (design 0031): the installations
/// under way.
#[tauri::command]
async fn install_list(state: tauri::State<'_, Arc<ShellState>>) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.install_list())
        .await
        .map_err(|error| format!("installation list task failed: {error}"))
}

#[tauri::command]
async fn install_start(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
    iso: String,
    disk_gb: u64,
    cpus: Option<u32>,
    memory_mb: Option<u64>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state
            .host
            .install_start(&name, &iso, disk_gb, cpus, memory_mb)
    })
    .await
    .map_err(|error| format!("installation start task failed: {error}"))
}

#[tauri::command]
async fn install_window(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
    action: String,
    fullscreen: Option<bool>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state.host.install_window(&name, &action, fullscreen)
    })
    .await
    .map_err(|error| format!("installation window task failed: {error}"))
}

#[tauri::command]
async fn install_stop(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
    force: bool,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.install_stop(&name, force))
        .await
        .map_err(|error| format!("installation stop task failed: {error}"))
}

#[tauri::command]
async fn install_resume(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
    disc: bool,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.install_resume(&name, disc))
        .await
        .map_err(|error| format!("installation resume task failed: {error}"))
}

#[tauri::command]
async fn install_attach(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
    size_gb: Option<u64>,
    image: Option<String>,
    readonly: Option<bool>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state
            .host
            .install_attach(&name, size_gb, image.as_deref(), readonly)
    })
    .await
    .map_err(|error| format!("installation attach task failed: {error}"))
}

#[tauri::command]
async fn install_detach(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
    disk: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.install_detach(&name, &disk))
        .await
        .map_err(|error| format!("installation detach task failed: {error}"))
}

#[tauri::command]
async fn install_grow(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
    disk_gb: u64,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.install_grow(&name, disk_gb))
        .await
        .map_err(|error| format!("installation grow task failed: {error}"))
}

#[tauri::command]
async fn install_finish(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.install_finish(&name))
        .await
        .map_err(|error| format!("installation finish task failed: {error}"))
}

#[tauri::command]
async fn install_abandon(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.install_abandon(&name))
        .await
        .map_err(|error| format!("installation abandon task failed: {error}"))
}

/// The local images that came of them.
#[tauri::command]
async fn image_list(state: tauri::State<'_, Arc<ShellState>>) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.image_list())
        .await
        .map_err(|error| format!("local image list task failed: {error}"))
}

#[tauri::command]
async fn image_rm(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.image_rm(&name))
        .await
        .map_err(|error| format!("local image removal task failed: {error}"))
}

#[tauri::command]
async fn image_grow(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
    disk_gb: u64,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.image_grow(&name, disk_gb))
        .await
        .map_err(|error| format!("local image grow task failed: {error}"))
}

/// Grow the main disk of a stopped workspace.
#[tauri::command]
async fn env_grow(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    disk_gb: u64,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.env_grow(&env, disk_gb))
        .await
        .map_err(|error| format!("workspace grow task failed: {error}"))
}

#[tauri::command]
async fn image_export(
    state: tauri::State<'_, Arc<ShellState>>,
    image: String,
    out: String,
    name: Option<String>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state.host.image_export(&image, &out, name.as_deref())
    })
    .await
    .map_err(|error| format!("image export task failed: {error}"))
}

#[tauri::command]
async fn image_import(
    state: tauri::State<'_, Arc<ShellState>>,
    file: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.image_import(&file))
        .await
        .map_err(|error| format!("image import task failed: {error}"))
}

#[tauri::command]
async fn checkpoint_export(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    checkpoint: String,
    out: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state.host.checkpoint_export(&env, &checkpoint, &out)
    })
    .await
    .map_err(|error| format!("checkpoint export task failed: {error}"))
}

#[tauri::command]
async fn replay_state_import(
    state: tauri::State<'_, Arc<ShellState>>,
    file: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.replay_state_import(&file))
        .await
        .map_err(|error| format!("replay state import task failed: {error}"))
}

#[tauri::command]
async fn state_list(state: tauri::State<'_, Arc<ShellState>>) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.state_list())
        .await
        .map_err(|error| format!("state list task failed: {error}"))
}

#[tauri::command]
async fn state_rm(
    state: tauri::State<'_, Arc<ShellState>>,
    state_id: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.state_rm(&state_id))
        .await
        .map_err(|error| format!("state removal task failed: {error}"))
}

#[tauri::command]
async fn verify_replay(
    state: tauri::State<'_, Arc<ShellState>>,
    bundle: String,
    state_id: String,
    signers: Option<String>,
    withheld: Option<String>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state
            .host
            .verify_replay(&bundle, &state_id, signers.as_deref(), withheld.as_deref())
    })
    .await
    .map_err(|error| format!("verify replay task failed: {error}"))
}

#[tauri::command]
async fn claim_list(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.claim_list(&env))
        .await
        .map_err(|error| format!("claim list task failed: {error}"))
}

#[tauri::command]
async fn check_status(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    path: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.check_status(&env, &path))
        .await
        .map_err(|error| format!("check status task failed: {error}"))
}

#[tauri::command]
async fn check_show(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    path: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.check_show(&env, &path))
        .await
        .map_err(|error| format!("check show task failed: {error}"))
}

#[tauri::command]
async fn check_confirm(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    path: String,
    sha256: Option<String>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state.host.check_confirm(&env, &path, sha256.as_deref())
    })
    .await
    .map_err(|error| format!("check confirm task failed: {error}"))
}

#[tauri::command]
async fn verify_compare(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    check: String,
    base: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.verify_compare(&env, &check, &base))
        .await
        .map_err(|error| format!("verify compare task failed: {error}"))
}

#[tauri::command]
async fn pending_snapshot(
    state: tauri::State<'_, Arc<ShellState>>,
) -> Result<crate::host::decisions::PendingView, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.pending())
        .await
        .map_err(|error| format!("pending task failed: {error}"))
}

#[tauri::command]
async fn approval_decide(
    state: tauri::State<'_, Arc<ShellState>>,
    job: String,
    approve: bool,
    note: Option<String>,
) -> Result<crate::host::decisions::Decided, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.decide_approval(&job, approve, note))
        .await
        .map_err(|error| format!("decision task failed: {error}"))
}

#[tauri::command]
async fn review_decide(
    state: tauri::State<'_, Arc<ShellState>>,
    review: String,
    confirm: bool,
    note: Option<String>,
) -> Result<crate::host::decisions::Decided, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.decide_review(&review, confirm, note))
        .await
        .map_err(|error| format!("decision task failed: {error}"))
}

#[tauri::command]
async fn gates_save(
    state: tauri::State<'_, Arc<ShellState>>,
    gates: serde_json::Value,
    approval_timeout_s: u64,
) -> Result<crate::host::decisions::Decided, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.set_gates(gates, approval_timeout_s))
        .await
        .map_err(|error| format!("rules task failed: {error}"))
}

/// Register a credential (design 0016 §2): the device owner is asked first;
/// the value goes from the form into the keychain and nowhere else.
#[tauri::command]
async fn credential_add(
    state: tauri::State<'_, Arc<ShellState>>,
    draft: crate::host::decisions::CredentialDraft,
) -> Result<crate::host::decisions::Decided, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.add_credential(draft))
        .await
        .map_err(|error| format!("credential task failed: {error}"))
}

#[tauri::command]
async fn credential_rm(
    state: tauri::State<'_, Arc<ShellState>>,
    name: String,
) -> Result<crate::host::decisions::Decided, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.remove_credential(&name))
        .await
        .map_err(|error| format!("credential task failed: {error}"))
}

#[tauri::command]
async fn credential_detach(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    name: String,
) -> Result<crate::host::ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.detach_credential(&env, &name))
        .await
        .map_err(|error| format!("credential task failed: {error}"))
}

#[tauri::command]
async fn credential_attach(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    name: String,
) -> Result<crate::host::ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.attach_credential(&env, &name))
        .await
        .map_err(|error| format!("credential task failed: {error}"))
}

#[tauri::command]
async fn env_restore(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    checkpoint: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.env_restore(&env, &checkpoint))
        .await
        .map_err(|error| format!("restore task failed: {error}"))
}

#[tauri::command]
async fn review_changes(
    state: tauri::State<'_, Arc<ShellState>>,
    env: String,
    node: String,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.review_changes(&env, &node))
        .await
        .map_err(|error| format!("disk comparison task failed: {error}"))
}

/// The notification switches, for Settings.
#[tauri::command]
fn notices_get(state: tauri::State<'_, Arc<ShellState>>) -> crate::host::notices::NoticeSettings {
    state.host.notice_settings()
}

#[tauri::command]
async fn notices_save(
    state: tauri::State<'_, Arc<ShellState>>,
    approvals: bool,
    failures: bool,
) -> Result<crate::host::ActionResult, String> {
    let state = Arc::clone(state.inner());
    let settings = crate::host::notices::NoticeSettings {
        approvals,
        failures,
    };
    tauri::async_runtime::spawn_blocking(move || state.host.save_notice_settings(settings))
        .await
        .map_err(|error| format!("notices task failed: {error}"))
}

/// The switch for working without a network, for Settings.
#[tauri::command]
fn offline_get(state: tauri::State<'_, Arc<ShellState>>) -> crate::host::offline::OfflineView {
    state.host.offline()
}

#[tauri::command]
async fn offline_save(
    state: tauri::State<'_, Arc<ShellState>>,
    offline: bool,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.save_offline(offline))
        .await
        .map_err(|error| format!("offline task failed: {error}"))
}

/// One file of a piece of evidence (a frame, a serial log), for the page.
#[tauri::command]
async fn evidence_file(
    state: tauri::State<'_, Arc<ShellState>>,
    id: String,
    path: String,
) -> Result<crate::host::ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.evidence_file(&id, &path))
        .await
        .map_err(|error| format!("evidence task failed: {error}"))
}

/// Export one piece of evidence into a folder the user chose (design 0032).
#[tauri::command]
async fn evidence_export(
    state: tauri::State<'_, Arc<ShellState>>,
    id: String,
    out: String,
    format: Option<String>,
    lang: Option<String>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state
            .host
            .evidence_export(&id, &out, format.as_deref(), lang.as_deref())
    })
    .await
    .map_err(|error| format!("evidence export task failed: {error}"))
}

/// Compare the software inventories of two pieces of evidence (design 0036).
#[tauri::command]
async fn evidence_sbom_diff(
    state: tauri::State<'_, Arc<ShellState>>,
    base: String,
    head: String,
    target: Option<String>,
) -> Result<ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state
            .host
            .evidence_sbom_diff(&base, &head, target.as_deref())
    })
    .await
    .map_err(|error| format!("inventory comparison task failed: {error}"))
}

/// Sign an exported bundle with the user's own key; the device owner is
/// asked first.
#[tauri::command]
async fn evidence_sign(
    state: tauri::State<'_, Arc<ShellState>>,
    dir: String,
    key: String,
    identity: Option<String>,
) -> Result<crate::host::decisions::Decided, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        state.host.evidence_sign(&dir, &key, identity.as_deref())
    })
    .await
    .map_err(|error| format!("evidence signing task failed: {error}"))
}

/// A read-only method for a page; anything else is refused by the host.
#[tauri::command]
async fn read_method(
    state: tauri::State<'_, Arc<ShellState>>,
    method: String,
    params: serde_json::Value,
) -> Result<crate::host::ActionResult, String> {
    let state = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || state.host.read(&method, params))
        .await
        .map_err(|error| format!("read task failed: {error}"))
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

/// Pure validation/transition used by the Tauri command. `None` means the
/// requested language is already active: no trace, no menu rebuild.
fn language_change(current: Language, requested: &str) -> Result<Option<Language>, String> {
    let language = Language::parse(requested)
        .ok_or_else(|| format!("language must be `zh` or `en`, got `{requested}`"))?;
    if language == current {
        return Ok(None);
    }
    Ok(Some(language))
}

#[tauri::command]
fn set_language(
    app: AppHandle,
    state: tauri::State<'_, Arc<ShellState>>,
    lang: String,
) -> Result<(), String> {
    let Some(language) = language_change(state.language(), &lang)? else {
        return Ok(());
    };
    state.set_language(language);
    state.host.trace(&format!(
        "set_language applied: {}",
        if language == Language::Zh { "zh" } else { "en" }
    ));
    if let Err(error) =
        app.set_menu(build_app_menu(&app, language).map_err(|error| error.to_string())?)
    {
        return Err(format!("cannot update the application menu: {error}"));
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(tray) = state
            .tray
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            let snapshot = state.host.snapshot();
            let waiting = state.host.pending();
            let pending = waiting.approvals.len() + waiting.reviews.len();
            let menu = build_tray_menu(&app, &snapshot, pending, language)
                .map_err(|error| format!("cannot build the tray menu: {error}"))?;
            tray.set_menu(Some(menu))
                .map_err(|error| format!("cannot update the tray menu: {error}"))?;
            update_tray_labels(&tray, pending);
            *state
                .tray_signature
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                tray_signature(&snapshot, pending, language);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn station(name: &str, state: EnvState, owner: Owner) -> EnvListItem {
        EnvListItem {
            name: name.to_string(),
            state,
            address: None,
            owner,
            session: "s".to_string(),
            memory_mb: 2048,
            suspended: false,
        }
    }

    fn item<'a>(model: &'a [TrayItem], id: &str) -> &'a TrayItem {
        model.iter().find(|item| item.id == id).unwrap()
    }

    #[test]
    fn no_stations_has_nothing_running_and_no_takeover_rows() {
        let model = tray_menu_model(&[], Language::Zh);
        assert_eq!(model[0].text, "没有工位在运行");
        assert!(!model[0].enabled);
        assert_eq!(
            model
                .iter()
                .filter(|item| item.kind == TrayItemKind::Station)
                .count(),
            0
        );
        assert_eq!(item(&model, "tray-show").text, "打开 Sysemble");
        assert_eq!(item(&model, "tray-quit").text, "退出 Sysemble");
        assert_eq!(tray_title(0), None);
    }

    #[test]
    fn ready_agent_is_take_over_and_ready_user_is_hand_back() {
        let agent = tray_menu_model(
            &[station("dev", EnvState::Ready, Owner::Agent)],
            Language::Zh,
        );
        let take = item(&agent, "tray-takeover:dev");
        assert_eq!(take.text, "接管 dev");
        assert!(take.enabled);
        assert_eq!(agent[0].text, "1 台工位在运行");
        assert_eq!(tray_title(1), Some("1".to_string()));

        let user = tray_menu_model(
            &[station("dev", EnvState::Ready, Owner::User)],
            Language::En,
        );
        let hand = item(&user, "tray-handback:dev");
        assert_eq!(hand.text, "Hand back dev");
        assert!(hand.enabled);
        assert_eq!(user[0].text, "1 running");
    }

    #[test]
    fn agent_to_user_is_also_hand_back() {
        let model = tray_menu_model(
            &[station("dev", EnvState::Ready, Owner::AgentToUser)],
            Language::Zh,
        );
        assert_eq!(item(&model, "tray-handback:dev").text, "交还 dev");
        assert!(!model
            .iter()
            .any(|item| item.id.starts_with("tray-takeover:")));
    }

    #[test]
    fn busy_states_are_disabled_and_localized() {
        let zh = tray_menu_model(
            &[station("dev", EnvState::Starting, Owner::Agent)],
            Language::Zh,
        );
        let starting = item(&zh, "tray-state:dev");
        assert_eq!(starting.text, "dev · 正在启动");
        assert!(!starting.enabled);

        let en = tray_menu_model(
            &[station("dev", EnvState::Checkpointing, Owner::Agent)],
            Language::En,
        );
        assert_eq!(
            item(&en, "tray-state:dev").text,
            "dev · Saving a checkpoint"
        );
        assert!(!item(&en, "tray-state:dev").enabled);
    }

    #[test]
    fn stopped_and_failed_are_not_listed() {
        let model = tray_menu_model(
            &[
                station("a", EnvState::Stopped, Owner::Agent),
                station("b", EnvState::Failed, Owner::Agent),
            ],
            Language::En,
        );
        assert_eq!(model[0].text, "Nothing running");
        assert!(!model.iter().any(|item| item.kind == TrayItemKind::Station));
    }

    #[test]
    fn an_archived_station_is_not_listed_either() {
        // The default workspace list never returns an archived one; if a
        // caller passes one in, it is not shown as running.
        let model = tray_menu_model(
            &[station("old", EnvState::Archived, Owner::Agent)],
            Language::En,
        );
        assert_eq!(model[0].text, "Nothing running");
        assert!(!model.iter().any(|item| item.kind == TrayItemKind::Station));
        let mixed = tray_menu_model(
            &[
                station("old", EnvState::Archived, Owner::Agent),
                station("dev", EnvState::Ready, Owner::Agent),
            ],
            Language::En,
        );
        let stations: Vec<&str> = mixed
            .iter()
            .filter(|item| item.kind == TrayItemKind::Station)
            .map(|item| item.id.as_str())
            .collect();
        assert_eq!(stations, ["tray-takeover:dev"]);
    }

    #[test]
    fn multiple_stations_are_sorted_by_name() {
        let model = tray_menu_model(
            &[
                station("zeta", EnvState::Ready, Owner::Agent),
                station("alpha", EnvState::Ready, Owner::User),
                station("middle", EnvState::Starting, Owner::Agent),
            ],
            Language::En,
        );
        let names: Vec<&str> = model
            .iter()
            .filter(|item| item.kind == TrayItemKind::Station)
            .map(|item| item.id.split(':').nth(1).unwrap())
            .collect();
        assert_eq!(names, ["alpha", "middle", "zeta"]);
        assert_eq!(model[0].text, "3 running");
        assert!(model.iter().any(|item| item.id == "tray-show"));
        assert_eq!(
            model
                .iter()
                .filter(|item| item.kind == TrayItemKind::Separator)
                .count(),
            2
        );
    }

    #[test]
    fn state_and_owner_labels_are_human_readable() {
        assert_eq!(state_text(EnvState::Ready, Language::En), "ready");
        assert_eq!(state_text(EnvState::Starting, Language::Zh), "正在启动");
        let model = tray_menu_model(
            &[station("dev", EnvState::Ready, Owner::User)],
            Language::En,
        );
        assert_eq!(model[0].text, "1 running");
        assert_eq!(item(&model, "tray-handback:dev").text, "Hand back dev");
    }

    #[test]
    fn default_language_comes_from_lang_or_lc_all() {
        assert_eq!(
            Language::from_locale_values(Some("zh_CN.UTF-8"), None),
            Language::Zh
        );
        assert_eq!(
            Language::from_locale_values(None, Some("zh_TW")),
            Language::Zh
        );
        assert_eq!(
            Language::from_locale_values(Some("en_US.UTF-8"), Some("zh_CN")),
            Language::Zh
        );
        assert_eq!(
            Language::from_locale_values(Some("en_US.UTF-8"), None),
            Language::En
        );
        assert_eq!(Language::from_locale_values(None, None), Language::En);
    }

    #[test]
    fn set_language_validation_accepts_only_zh_and_en() {
        assert_eq!(Language::parse("zh"), Some(Language::Zh));
        assert_eq!(Language::parse("en"), Some(Language::En));
        assert_eq!(Language::parse("fr"), None);
        assert_eq!(Language::parse("ZH"), None);
        assert_eq!(Language::parse(""), None);
        assert_eq!(Language::Zh.open_label(), "打开 Sysemble");
        assert_eq!(Language::En.quit_label(), "Quit Sysemble");
    }
    #[test]
    fn full_menu_order_and_labels_in_both_languages() {
        let stations = [
            station("beta", EnvState::Ready, Owner::User),
            station("alpha", EnvState::Ready, Owner::Agent),
        ];
        for (language, texts) in [
            (
                Language::Zh,
                [
                    "2 台工位在运行",
                    "接管 alpha",
                    "交还 beta",
                    "",
                    "打开 Sysemble",
                    "",
                    "退出 Sysemble",
                ],
            ),
            (
                Language::En,
                [
                    "2 running",
                    "Take over alpha",
                    "Hand back beta",
                    "",
                    "Open Sysemble",
                    "",
                    "Quit Sysemble",
                ],
            ),
        ] {
            let model = tray_menu_model(&stations, language);
            let ids: Vec<&str> = model.iter().map(|item| item.id.as_str()).collect();
            assert_eq!(
                ids,
                [
                    "tray-status",
                    "tray-takeover:alpha",
                    "tray-handback:beta",
                    "tray-separator-1",
                    "tray-show",
                    "tray-separator-2",
                    "tray-quit",
                ]
            );
            let actual: Vec<&str> = model.iter().map(|item| item.text.as_str()).collect();
            assert_eq!(actual, texts);
            let enabled: Vec<bool> = model.iter().map(|item| item.enabled).collect();
            assert_eq!(enabled, [false, true, true, false, true, false, true]);
        }
    }

    #[test]
    fn set_language_core_accepts_known_values_and_leaves_state_on_error() {
        assert_eq!(language_change(Language::En, "zh"), Ok(Some(Language::Zh)));
        assert_eq!(language_change(Language::Zh, "en"), Ok(Some(Language::En)));
        assert_eq!(language_change(Language::En, "en"), Ok(None));
        assert_eq!(language_change(Language::Zh, "zh"), Ok(None));

        let mut current = Language::En;
        for invalid in ["", "ZH", "zh-CN", "fr"] {
            let before = current;
            let error = language_change(current, invalid);
            assert!(error.is_err(), "{invalid} should be rejected");
            current = before;
            assert_eq!(current, Language::En);
        }
    }

    #[test]
    fn both_languages_have_their_name_for_the_runtime() {
        assert_eq!(Language::Zh.api(), sysemble_api::Lang::Zh);
        assert_eq!(Language::En.api(), sysemble_api::Lang::En);
    }

    #[test]
    fn state_text_has_a_nonempty_label_for_every_state_in_both_languages() {
        let cases = [
            (EnvState::Creating, "正在创建", "Creating"),
            (EnvState::Starting, "正在启动", "Starting"),
            (EnvState::Ready, "运行中", "ready"),
            (EnvState::Stopping, "正在停止", "Stopping"),
            (EnvState::Stopped, "已停止", "stopped"),
            (EnvState::Failed, "出了问题", "failed"),
            (EnvState::Archived, "已归档", "archived"),
            (
                EnvState::Checkpointing,
                "正在创建检查点",
                "Saving a checkpoint",
            ),
        ];
        for (state, zh, en) in cases {
            assert_eq!(state_text(state, Language::Zh), zh);
            assert_eq!(state_text(state, Language::En), en);
            assert!(!state_text(state, Language::Zh).is_empty());
            assert!(!state_text(state, Language::En).is_empty());
        }
    }

    #[test]
    fn tray_title_is_absent_at_zero_and_shows_positive_counts() {
        assert_eq!(tray_title(0), None);
        assert_eq!(tray_title(1), Some("1".to_string()));
        assert_eq!(tray_title(12), Some("12".to_string()));
    }

    #[test]
    fn menu_signature_includes_language_and_owner() {
        let stations = [station("dev", EnvState::Ready, Owner::Agent)];
        let zh = tray_signature_for(&stations, 0, Language::Zh);
        let en = tray_signature_for(&stations, 0, Language::En);
        assert_ne!(zh, en);

        let user = [station("dev", EnvState::Ready, Owner::User)];
        let user_zh = tray_signature_for(&user, 0, Language::Zh);
        assert_ne!(zh, user_zh);
        // What waits for the user changes the menu too.
        assert_ne!(zh, tray_signature_for(&stations, 2, Language::Zh));
    }

    #[test]
    fn what_waits_for_the_user_is_on_top_and_opens_the_window() {
        let stations = [station("dev", EnvState::Ready, Owner::Agent)];
        assert_eq!(
            tray_menu(&stations, 0, Language::Zh),
            tray_menu_model(&stations, Language::Zh)
        );
        let zh = tray_menu(&stations, 3, Language::Zh);
        assert_eq!(zh[0].id, "tray-pending");
        assert_eq!(zh[0].kind, TrayItemKind::Pending);
        assert_eq!(zh[0].text, "有 3 件事需要你处理");
        assert!(zh[0].enabled);
        assert_eq!(zh[1].id, "tray-status");
        assert_eq!(
            tray_menu(&stations, 1, Language::En)[0].text,
            "1 thing needs you"
        );
        assert_eq!(
            tray_menu(&stations, 2, Language::En)[0].text,
            "2 things need you"
        );
        // The menu's one handler knows the item.
        assert!(include_str!("shell.rs").contains(&["\"tray-", "pending\" =>"].concat()));
    }

    /// A choice in the menu-bar icon's menu reaches the app-wide menu handler.
    /// When the icon carried a handler of its own as well, both ran and every
    /// takeover, handback and quit was carried out twice. Menu events are
    /// therefore handled in exactly one place.
    #[test]
    fn menu_events_are_handled_in_one_place() {
        let needle = [".on_menu", "_event("].concat();
        let registrations = include_str!("shell.rs").matches(&needle).count();
        assert_eq!(
            registrations, 1,
            "menu events must be handled by the app-wide handler only"
        );
    }
}
