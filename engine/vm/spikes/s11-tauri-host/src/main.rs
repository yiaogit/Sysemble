//! S11 spike: a minimal Tauri v2 menu-bar host for the runtime interface
//! service. Not product code.
//!
//! Lifecycle under test:
//!   * bind the socket before the GUI starts, so a second instance can exit
//!     before it creates a Dock icon or a window;
//!   * run the service on a plain thread, blocking reads, one thread per
//!     connection;
//!   * keep the process alive after the last window closes;
//!   * `--background` starts with no window and does not activate;
//!   * quit is allowed only when `busy` is false, from every entry point we
//!     control.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::os::raw::c_char;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use s11_core::{Host, Server, Startup, DEFAULT_RUN_DIR};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{ActivationPolicy, AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

/// Installed once in `main` so main-thread closures can reach the host.
static HOST: OnceLock<Arc<TauriHost>> = OnceLock::new();

struct TauriHost {
    app: OnceLock<AppHandle>,
    tray_created: AtomicBool,
    tray: Mutex<Option<TrayIcon>>,
    policy: Mutex<String>,
    background: bool,
}

impl TauriHost {
    fn new(background: bool, policy: &str) -> Self {
        Self {
            app: OnceLock::new(),
            tray_created: AtomicBool::new(false),
            tray: Mutex::new(None),
            policy: Mutex::new(policy.to_string()),
            background,
        }
    }

    fn app(&self) -> Result<AppHandle, String> {
        self.app
            .get()
            .cloned()
            .ok_or_else(|| "Tauri app handle not ready".to_string())
    }
}

/// Create and show the main window through whatever runtime handle `manager`
/// exposes. Called with `&App` on the main thread (setup) and with
/// `&AppHandle` from the service thread; Tauri turns the latter into a message
/// to the event loop instead of touching AppKit from the wrong thread.
fn show_window_with<R: tauri::Runtime, M: Manager<R>>(manager: &M) -> Result<(), String> {
    if let Some(window) = manager.get_webview_window("main") {
        window.show().map_err(|error| error.to_string())?;
        let _ = window.set_focus();
        return Ok(());
    }
    let window = WebviewWindowBuilder::new(manager, "main", WebviewUrl::App("index.html".into()))
        .title("S11 spike host")
        .inner_size(720.0, 480.0)
        .build()
        .map_err(|error| error.to_string())?;
    let _ = window.show();
    let _ = window.set_focus();
    Ok(())
}

impl Host for TauriHost {
    fn kind(&self) -> &'static str {
        "tauri"
    }

    fn show_window(&self) -> Result<(), String> {
        let app = self.app()?;
        show_window_with(&app)
    }

    fn close_window(&self) -> Result<(), String> {
        let app = self.app()?;
        if let Some(window) = app.get_webview_window("main") {
            window.close().map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn windows_open(&self) -> usize {
        self.app
            .get()
            .map(|app| app.webview_windows().len())
            .unwrap_or(0)
    }

    fn tray_created(&self) -> bool {
        self.tray_created.load(Ordering::SeqCst)
    }

    fn activation_policy(&self) -> String {
        self.policy.lock().unwrap().clone()
    }

    fn set_activation_policy(&self, value: &str) -> Result<(), String> {
        let policy = match value {
            "regular" => ActivationPolicy::Regular,
            "accessory" => ActivationPolicy::Accessory,
            "prohibited" => ActivationPolicy::Prohibited,
            other => return Err(format!("unknown activation policy `{other}`")),
        };
        let app = self.app()?;
        app.set_activation_policy(policy)
            .map_err(|error| error.to_string())?;
        *self.policy.lock().unwrap() = value.to_string();
        Ok(())
    }

    fn request_exit(&self) {
        eprintln!("s11: request_exit -> app.exit(0)");
        if let Ok(app) = self.app() {
            app.exit(0);
        }
    }

    fn force_terminate(&self) -> Result<(), String> {
        eprintln!("s11: force_terminate -> run_on_main_thread");
        let app = self.app()?;
        app.run_on_main_thread(|| unsafe {
            // Exactly what Cmd+Q / Dock "Quit" / an AppleEvent quit does:
            // send `terminate:` to NSApp. Used only to measure interception.
            eprintln!("s11: calling [NSApp terminate:]");
            nsapp_terminate();
            eprintln!("s11: [NSApp terminate:] returned");
        })
        .map_err(|error| error.to_string())
    }
}

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> *mut std::ffi::c_void;
    fn sel_registerName(name: *const c_char) -> *mut std::ffi::c_void;
    fn objc_msgSend();
}

unsafe fn nsapp_terminate() {
    type MsgSend0 =
        unsafe extern "C" fn(*mut std::ffi::c_void, *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    type MsgSend1 = unsafe extern "C" fn(
        *mut std::ffi::c_void,
        *mut std::ffi::c_void,
        *mut std::ffi::c_void,
    ) -> *mut std::ffi::c_void;

    let msg_send: MsgSend0 = std::mem::transmute(objc_msgSend as *const ());
    let msg_send_1: MsgSend1 = std::mem::transmute(objc_msgSend as *const ());

    let cls = objc_getClass(c"NSApplication".as_ptr());
    let shared = sel_registerName(c"sharedApplication".as_ptr());
    let terminate = sel_registerName(c"terminate:".as_ptr());
    let nsapp = msg_send(cls, shared);
    eprintln!("s11: NSApplication instance = {nsapp:?}");
    let _ = msg_send_1(nsapp, terminate, std::ptr::null_mut());
}

/// 22x22 template tray image drawn at runtime; no image decoder needed.
fn tray_icon() -> tauri::image::Image<'static> {
    const W: u32 = 22;
    let mut rgba = vec![0u8; (W * W * 4) as usize];
    for y in 0..W {
        for x in 0..W {
            let border = (2..=19).contains(&x)
                && (2..=19).contains(&y)
                && (x <= 3 || x >= 18 || y <= 3 || y >= 18);
            let dot = (8..=13).contains(&x) && (8..=13).contains(&y);
            if border || dot {
                let index = ((y * W + x) * 4) as usize;
                rgba[index + 3] = 255;
            }
        }
    }
    tauri::image::Image::new_owned(rgba, W, W)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `open --args` does not deliver argv on macOS 26 (measured), so the
    // background launch intent is also accepted through the environment,
    // which `open --env` does deliver.
    let background = args.iter().any(|arg| arg == "--background")
        || std::env::var("S11_BACKGROUND").as_deref() == Ok("1");
    // Tests may pin the activation policy at launch (experiment c baseline).
    let initial_policy = if args.iter().any(|arg| arg == "--accessory") {
        "accessory"
    } else {
        "regular"
    };

    let run_dir =
        PathBuf::from(std::env::var("S11_RUN_DIR").unwrap_or_else(|_| DEFAULT_RUN_DIR.to_string()));
    let sock = run_dir.join("api.sock");

    // Diagnostic: what LaunchServices actually delivered.
    let _ = std::fs::create_dir_all(&run_dir);
    let _ = std::fs::write(
        run_dir.join("last-launch.txt"),
        format!(
            "pid={}\nargs={:?}\nS11_BACKGROUND={:?}\nS11_LAUNCH={:?}\n",
            std::process::id(),
            args,
            std::env::var("S11_BACKGROUND").ok(),
            std::env::var("S11_LAUNCH").ok(),
        ),
    );

    let host = Arc::new(TauriHost::new(background, initial_policy));
    let _ = HOST.set(host.clone());

    let (server, listener) = match Server::prepare(&run_dir, &sock, host.clone(), background) {
        Ok(Startup::Serving(server, listener)) => (server, listener),
        Ok(Startup::AlreadyRunning { pid }) => {
            eprintln!("s11: another instance is already running (pid {pid:?}), exiting");
            std::process::exit(0);
        }
        Err(error) => {
            eprintln!("s11: cannot bind {}: {error}", sock.display());
            std::process::exit(1);
        }
    };

    let serve_server = server.clone();
    std::thread::Builder::new()
        .name("s11-api".into())
        .spawn(move || serve_server.run(listener))
        .expect("spawn api thread");

    let setup_host = host.clone();
    let setup_server = server.clone();
    let app = tauri::Builder::default()
        .manage(server.clone())
        .setup(move |app| {
            let _ = setup_host.app.set(app.handle().clone());

            let show = MenuItem::with_id(app, "show", "显示窗口", true, None::<&str>)?;
            let separator = PredefinedMenuItem::separator(app)?;
            let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &separator, &quit])?;

            let tray_host = setup_host.clone();
            let tray = TrayIconBuilder::with_id("s11-tray")
                .icon(tray_icon())
                .icon_as_template(true)
                .menu(&menu)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "show" => {
                        // The menu callback runs on the main thread; create the
                        // window from a separate thread so Tauri can dispatch
                        // it to the event loop instead of deadlocking here.
                        let app = app.clone();
                        let tray_host = tray_host.clone();
                        std::thread::spawn(move || {
                            if let Err(error) = tray_host.set_activation_policy("regular") {
                                eprintln!("s11: restore policy failed: {error}");
                            }
                            if let Err(error) = tray_host.show_window() {
                                eprintln!("s11: show window failed: {error}");
                            }
                            let _ = &app;
                        });
                    }
                    "quit" => {
                        let server = app.state::<Arc<Server>>();
                        if server.quit_allowed() {
                            app.exit(0);
                        } else {
                            server.note_refusal();
                            eprintln!("s11: tray quit refused: busy");
                        }
                    }
                    _ => {}
                })
                .build(app)?;
            *setup_host.tray.lock().unwrap() = Some(tray);
            setup_host.tray_created.store(true, Ordering::SeqCst);

            setup_server.mark_ready();
            if !setup_host.background {
                show_window_with(app)?;
                if initial_policy == "accessory" {
                    app.set_activation_policy(ActivationPolicy::Accessory);
                } else {
                    app.set_activation_policy(ActivationPolicy::Regular);
                }
            } else if initial_policy == "accessory" {
                app.set_activation_policy(ActivationPolicy::Accessory);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { code, api, .. } => {
            eprintln!("s11: RunEvent::ExitRequested code={code:?}");
            let server = app_handle.state::<Arc<Server>>();
            if !server.quit_allowed() {
                server.note_refusal();
                eprintln!("s11: ExitRequested refused: busy");
                api.prevent_exit();
            } else if code.is_none() {
                // No programmatic exit requested: the last window was
                // destroyed. Stay resident in the menu bar (design 0005 §3.1).
                eprintln!("s11: last window closed, staying resident");
                api.prevent_exit();
            }
        }
        RunEvent::Exit => {
            eprintln!("s11: RunEvent::Exit");
            let server = app_handle.state::<Arc<Server>>();
            server.cleanup_socket();
        }
        _ => {}
    });
}
