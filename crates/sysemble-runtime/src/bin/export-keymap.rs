//! Write the keyboard table to `spec/keymap/us-ascii.json`: how to type each
//! character into a guest with a US keyboard layout.
//!
//! Usage:
//!
//! ```text
//! cargo run -p sysemble-runtime --bin export-keymap [-- PATH]
//! cargo run -p sysemble-runtime --bin export-keymap -- --stdout
//! ```
//!
//! The default path is relative to the current directory, which should be the
//! repository root.
//!
//! The file is JSON in UTF-8, indented by two spaces, with a newline at its
//! end. It is one object:
//!
//! * `layout`: always `"us"`.
//! * `entries`: 97 objects, the printable ASCII characters from U+0020 to
//!   U+007E in that order, then tab (U+0009), then newline (U+000A). Each has,
//!   in this order:
//!   * `char`: the character itself, a string of one character;
//!   * `mac_key_code`: the macOS virtual key code of its key, a number;
//!   * `shift`: whether Shift is held, `true` or `false`.
//!
//! Newline is the Return key. `\r\n` and `\r` in a text are one newline each
//! and have no entries: whoever types a text turns them into `\n` first.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut path: Option<PathBuf> = None;
    let mut stdout = false;
    let args = std::env::args().skip(1);
    for arg in args {
        match arg.as_str() {
            "--stdout" => stdout = true,
            "--help" | "-h" => {
                println!("usage: export-keymap [--stdout] [PATH]");
                println!(
                    "  PATH defaults to spec/keymap/us-ascii.json (from the current directory)"
                );
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                eprintln!("export-keymap: unknown option `{other}`");
                return ExitCode::from(2);
            }
            other => {
                if path.is_some() {
                    eprintln!("export-keymap: at most one output path");
                    return ExitCode::from(2);
                }
                path = Some(PathBuf::from(other));
            }
        }
    }

    let text = sysemble_runtime::target::peer::keymap::render_us_ascii();
    if stdout {
        print!("{text}");
        return ExitCode::SUCCESS;
    }

    let path = path.unwrap_or_else(|| PathBuf::from("spec/keymap/us-ascii.json"));
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                eprintln!("export-keymap: cannot create {}: {error}", parent.display());
                return ExitCode::FAILURE;
            }
        }
    }
    if let Err(error) = std::fs::write(&path, text) {
        eprintln!("export-keymap: cannot write {}: {error}", path.display());
        return ExitCode::FAILURE;
    }
    println!("wrote {}", path.display());
    ExitCode::SUCCESS
}
