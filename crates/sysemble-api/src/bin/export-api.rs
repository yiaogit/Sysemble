//! Write the interface definition to `spec/api/v1.json`.
//!
//! Usage:
//!
//! ```text
//! cargo run -p sysemble-api --bin export-api [-- PATH]
//! cargo run -p sysemble-api --bin export-api -- --stdout
//! ```
//!
//! The default path is relative to the current directory, which is the
//! repository root when the CI check runs it.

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
                println!("usage: export-api [--stdout] [PATH]");
                println!("  PATH defaults to spec/api/v1.json (from the current directory)");
                return ExitCode::SUCCESS;
            }
            other if other.starts_with('-') => {
                eprintln!("export-api: unknown option `{other}`");
                return ExitCode::from(2);
            }
            other => {
                if path.is_some() {
                    eprintln!("export-api: at most one output path");
                    return ExitCode::from(2);
                }
                path = Some(PathBuf::from(other));
            }
        }
    }

    let text = sysemble_api::export::render();
    if stdout {
        print!("{text}");
        return ExitCode::SUCCESS;
    }

    let path = path.unwrap_or_else(|| PathBuf::from("spec/api/v1.json"));
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                eprintln!("export-api: cannot create {}: {error}", parent.display());
                return ExitCode::FAILURE;
            }
        }
    }
    if let Err(error) = std::fs::write(&path, text) {
        eprintln!("export-api: cannot write {}: {error}", path.display());
        return ExitCode::FAILURE;
    }
    println!("wrote {}", path.display());
    ExitCode::SUCCESS
}
