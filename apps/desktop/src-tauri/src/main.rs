// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // A helper starts the app once more to draw a machine's window.
    #[cfg(target_os = "linux")]
    if let Some(code) = sysemble_desktop_lib::machine_window::asked_for(std::env::args_os()) {
        std::process::exit(code);
    }
    sysemble_desktop_lib::run();
}
