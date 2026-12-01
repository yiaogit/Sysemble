//! S11 spike: headless test host. Same interface service as the Tauri app, no
//! window, no tray, and no link to any GUI framework.

use std::path::PathBuf;
use std::sync::Arc;

use s11_core::{Host, Server, Startup, DEFAULT_RUN_DIR};

struct HeadlessHost;

impl Host for HeadlessHost {
    fn kind(&self) -> &'static str {
        "headless"
    }

    fn show_window(&self) -> Result<(), String> {
        Err("headless host has no window (built without Tauri)".to_string())
    }

    fn close_window(&self) -> Result<(), String> {
        Err("headless host has no window (built without Tauri)".to_string())
    }

    fn windows_open(&self) -> usize {
        0
    }

    fn tray_created(&self) -> bool {
        false
    }

    fn activation_policy(&self) -> String {
        "headless".to_string()
    }

    fn set_activation_policy(&self, _value: &str) -> Result<(), String> {
        Err("headless host has no activation policy".to_string())
    }

    fn request_exit(&self) {
        // The accept loop exits when `shutting_down` is set; nothing to do.
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("s11-headless: interface service host without any GUI");
        println!("usage: s11-headless [--headless]");
        return;
    }
    let run_dir =
        PathBuf::from(std::env::var("S11_RUN_DIR").unwrap_or_else(|_| DEFAULT_RUN_DIR.to_string()));
    let sock = run_dir.join("api.sock");

    match Server::prepare(&run_dir, &sock, Arc::new(HeadlessHost), false) {
        Ok(Startup::Serving(server, listener)) => {
            server.mark_ready();
            println!(
                "s11-headless: serving {} (pid {})",
                sock.display(),
                std::process::id()
            );
            server.run(listener);
            println!("s11-headless: stopped");
        }
        Ok(Startup::AlreadyRunning { pid }) => {
            eprintln!("s11-headless: another host is already running (pid {pid:?}), exiting");
            std::process::exit(0);
        }
        Err(error) => {
            eprintln!("s11-headless: cannot bind {}: {error}", sock.display());
            std::process::exit(1);
        }
    }
}
