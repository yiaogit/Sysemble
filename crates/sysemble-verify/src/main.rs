//! `sysemble-verify <dir>`: check an exported evidence bundle.

use std::path::PathBuf;
use std::process::ExitCode;

use sysemble_verify::{check, text, Lang};

struct Asked {
    dir: PathBuf,
    signers: Option<PathBuf>,
}

/// The language of the reader's terminal, else English.
fn default_lang() -> Lang {
    ["SYSEMBLE_LANG", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .and_then(|value| Lang::parse(&value))
        .unwrap_or(Lang::En)
}

/// `Ok(None)` asks for the help.
fn parse(args: &[String], lang: &mut Lang) -> Result<Option<Asked>, String> {
    let mut dir = None;
    let mut signers = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next().cloned())
                .ok_or_else(|| format!("{name}: ?"))
        };
        match name {
            "--help" | "-h" => return Ok(None),
            "--lang" => {
                let value = value()?;
                *lang = Lang::parse(&value).ok_or_else(|| format!("--lang {value}: en|zh|es"))?;
            }
            "--signers" => signers = Some(PathBuf::from(value()?)),
            other if other.starts_with('-') => return Err(format!("{other}: ?")),
            _ if dir.is_none() => dir = Some(PathBuf::from(arg)),
            other => return Err(format!("{other}: ?")),
        }
    }
    dir.map(|dir| Some(Asked { dir, signers }))
        .ok_or_else(|| "<dir>: ?".to_string())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut lang = default_lang();
    match parse(&args, &mut lang) {
        Ok(Some(asked)) => {
            let report = check(&asked.dir, asked.signers.as_deref());
            print!("{}", report.render(lang));
            ExitCode::from(u8::from(!report.holds()))
        }
        Ok(None) => {
            println!("{}", text::fill(lang, "usage", &[]));
            ExitCode::SUCCESS
        }
        Err(problem) => {
            eprintln!("sysemble-verify: {problem}");
            eprintln!("{}", text::fill(lang, "usage", &[]));
            ExitCode::from(2)
        }
    }
}
