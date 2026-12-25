//! The language this command line speaks, and the `language` setting.
//!
//! The first that is set wins: the `--lang` flag, the `SYSEMBLE_LANG`
//! environment variable, the `language` setting in
//! `$SYSEMBLE_HOME/settings.json` (written by `sysemble config set language`),
//! then English. A value that is not a known language is ignored where it
//! was found and named by `sysemble config`; given as `--lang` it is a usage
//! error. The choice is sent with every request (`client.lang`), so the
//! runtime answers in the same language.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::{Map, Value};
use sysemble_api::Lang;
use sysemble_runtime::home::HomeLayout;

/// Where the language in use came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Flag,
    Environment,
    Setting,
    Default,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Flag => "flag",
            Source::Environment => "environment",
            Source::Setting => "setting",
            Source::Default => "default",
        }
    }
}

/// The language in use, where it came from, and the values that were
/// ignored on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub lang: Lang,
    pub source: Source,
    pub ignored: Vec<String>,
}

static CURRENT: OnceLock<Lang> = OnceLock::new();

thread_local! {
    /// A test's language for its own thread (tests share one process).
    static SCOPED: std::cell::Cell<Option<Lang>> = const { std::cell::Cell::new(None) };
}

/// Fix the language for this process. Later calls are ignored.
pub fn init(lang: Lang) {
    let _ = CURRENT.set(lang);
}

/// The language of this process: what [`init`] fixed, else English.
pub fn current() -> Lang {
    SCOPED
        .with(std::cell::Cell::get)
        .or_else(|| CURRENT.get().copied())
        .unwrap_or_default()
}

/// Puts the thread's previous language back when dropped.
#[cfg(test)]
pub struct Scoped(Option<Lang>);

#[cfg(test)]
impl Drop for Scoped {
    fn drop(&mut self) {
        SCOPED.with(|scoped| scoped.set(self.0));
    }
}

/// Speak `lang` on this thread until the guard is dropped (tests only).
#[cfg(test)]
pub fn scoped(lang: Lang) -> Scoped {
    Scoped(SCOPED.with(|scoped| scoped.replace(Some(lang))))
}

/// Take `--lang <code>` and `--lang=<code>` out of the arguments before the
/// first bare `--` (what follows `--` belongs to a remote command).
pub fn take_flag(args: &[String]) -> Result<(Vec<String>, Option<Lang>), String> {
    let mut rest = Vec::with_capacity(args.len());
    let mut lang = None;
    let mut index = 0;
    let mut passthrough = false;
    while index < args.len() {
        let arg = &args[index];
        index += 1;
        if passthrough {
            rest.push(arg.clone());
            continue;
        }
        if arg == "--" {
            passthrough = true;
            rest.push(arg.clone());
            continue;
        }
        let value = if arg == "--lang" {
            let Some(value) = args.get(index) else {
                return Err("`--lang` needs a language: en or zh".to_string());
            };
            index += 1;
            value.clone()
        } else if let Some(value) = arg.strip_prefix("--lang=") {
            value.to_string()
        } else {
            rest.push(arg.clone());
            continue;
        };
        // The report of `evidence export` has one language more than the
        // command line: that one is the method's own argument.
        if value == "es" && exports_evidence(args) {
            rest.push(format!("--lang={value}"));
            continue;
        }
        let parsed = Lang::parse(&value)
            .ok_or_else(|| format!("unknown language `{value}` for `--lang`; use en or zh"))?;
        if lang.is_some_and(|earlier| earlier != parsed) {
            return Err("`--lang` is given twice with different languages".to_string());
        }
        lang = Some(parsed);
    }
    Ok((rest, lang))
}

/// Whether the command is `evidence export`.
fn exports_evidence(args: &[String]) -> bool {
    args.iter()
        .take_while(|arg| *arg != "--")
        .collect::<Vec<_>>()
        .windows(2)
        .any(|pair| pair[0] == "evidence" && pair[1] == "export")
}

/// Choose the language: the flag, `SYSEMBLE_LANG`, the setting, English.
pub fn resolve(flag: Option<Lang>) -> Choice {
    let mut ignored = Vec::new();
    if let Some(lang) = flag {
        return Choice {
            lang,
            source: Source::Flag,
            ignored,
        };
    }
    if let Some(value) = std::env::var_os("SYSEMBLE_LANG") {
        let value = value.to_string_lossy().into_owned();
        if !value.trim().is_empty() {
            match Lang::parse(&value) {
                Some(lang) => {
                    return Choice {
                        lang,
                        source: Source::Environment,
                        ignored,
                    }
                }
                None => ignored.push(format!("SYSEMBLE_LANG={value}")),
            }
        }
    }
    match read_setting() {
        Ok(Some(value)) => match Lang::parse(&value) {
            Some(lang) => {
                return Choice {
                    lang,
                    source: Source::Setting,
                    ignored,
                }
            }
            None => ignored.push(format!("language={value} in {}", settings_path().display())),
        },
        Ok(None) => {}
        Err(problem) => ignored.push(problem),
    }
    Choice {
        lang: Lang::default(),
        source: Source::Default,
        ignored,
    }
}

/// `$SYSEMBLE_HOME/settings.json`.
pub fn settings_path() -> PathBuf {
    HomeLayout::from_env().root().join("settings.json")
}

fn read_settings() -> Result<Map<String, Value>, String> {
    let path = settings_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(map)) => Ok(map),
            Ok(_) | Err(_) => Err(format!("{} is not a JSON object", path.display())),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

/// The `language` setting as written, if there is one.
pub fn read_setting() -> Result<Option<String>, String> {
    Ok(read_settings()?
        .get("language")
        .and_then(Value::as_str)
        .map(str::to_string))
}

/// Write (`Some`) or remove (`None`) the `language` setting, keeping the
/// file's other keys. The file is replaced in one step.
pub fn write_setting(lang: Option<Lang>) -> Result<PathBuf, String> {
    let path = settings_path();
    let mut map = read_settings()?;
    match lang {
        Some(lang) => {
            map.insert(
                "language".to_string(),
                Value::String(lang.as_str().to_string()),
            );
        }
        None => {
            map.remove("language");
        }
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(map)).expect("settings JSON");
    text.push('\n');
    write_settings_file(&path, &text)?;
    Ok(path)
}

/// Write (`Some`) or remove (`None`) the `offline` setting the runtime reads
/// (design 0034 §5), keeping the file's other keys.
pub fn write_offline(offline: Option<bool>) -> Result<PathBuf, String> {
    let path = settings_path();
    let mut map = read_settings()?;
    match offline {
        Some(offline) => {
            map.insert("offline".to_string(), Value::Bool(offline));
        }
        None => {
            map.remove("offline");
        }
    }
    let mut text = serde_json::to_string_pretty(&Value::Object(map)).expect("settings JSON");
    text.push('\n');
    write_settings_file(&path, &text)?;
    Ok(path)
}

fn write_settings_file(path: &Path, text: &str) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", path.display()))?
        .to_path_buf();
    create_private_dir(&dir)?;
    let temporary = dir.join(format!(".settings.json.{}", std::process::id()));
    let written = (|| -> Result<(), String> {
        std::fs::write(&temporary, text)
            .map_err(|error| format!("cannot write {}: {error}", temporary.display()))?;
        std::fs::rename(&temporary, path)
            .map_err(|error| format!("cannot replace {}: {error}", path.display()))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

#[cfg(unix)]
fn create_private_dir(dir: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    if dir.is_dir() {
        return Ok(());
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))
}

#[cfg(not(unix))]
fn create_private_dir(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_string()).collect()
    }

    #[test]
    fn the_flag_is_taken_out_before_a_bare_double_dash_only() {
        let (rest, lang) = take_flag(&strings(&["--lang", "zh", "env", "list", "--json"])).unwrap();
        assert_eq!(rest, strings(&["env", "list", "--json"]));
        assert_eq!(lang, Some(Lang::Zh));

        let (rest, lang) = take_flag(&strings(&["env", "list", "--lang=en"])).unwrap();
        assert_eq!(rest, strings(&["env", "list"]));
        assert_eq!(lang, Some(Lang::En));

        let (rest, lang) = take_flag(&strings(&[
            "env", "exec", "dev", "--", "tool", "--lang", "zh",
        ]))
        .unwrap();
        assert_eq!(
            rest,
            strings(&["env", "exec", "dev", "--", "tool", "--lang", "zh"])
        );
        assert_eq!(lang, None);
    }

    #[test]
    fn a_bad_flag_is_a_usage_error() {
        assert!(take_flag(&strings(&["--lang"])).is_err());
        assert!(take_flag(&strings(&["--lang", "es", "env", "list"])).is_err());
        // Spanish is a language of the exported report only.
        let (rest, lang) = take_flag(&strings(&[
            "evidence", "export", "e1", "--out", "x", "--lang", "es",
        ]))
        .unwrap();
        assert_eq!(lang, None);
        assert_eq!(rest[5], "--lang=es");
        let (_, lang) = take_flag(&strings(&["evidence", "export", "e1", "--lang=zh"])).unwrap();
        assert_eq!(lang, Some(Lang::Zh));
        assert!(take_flag(&strings(&["--lang=zh", "--lang=en"])).is_err());
        assert!(take_flag(&strings(&["--lang=zh", "--lang", "zh"])).is_ok());
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("sysemble-cli-lang-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_failed_setting_write_leaves_no_temporary_file() {
        let dir = TempDir::new("write-temp");
        let target = dir.0.join("settings.json");
        let temporary = dir.0.join(format!(".settings.json.{}", std::process::id()));

        std::fs::create_dir(&temporary).unwrap();
        let error = write_settings_file(&target, "{}\n").unwrap_err();
        assert!(error.contains("cannot write"), "{error}");
        assert!(temporary.is_dir(), "the pre-existing blocker was removed");
        assert!(!target.exists());

        std::fs::remove_dir(&temporary).unwrap();
        std::fs::create_dir(&target).unwrap();
        let error = write_settings_file(&target, "{}\n").unwrap_err();
        assert!(error.contains("cannot replace"), "{error}");
        assert!(target.is_dir());
        assert!(
            !temporary.exists(),
            "temporary settings file was left behind"
        );
        let names: Vec<String> = std::fs::read_dir(&dir.0)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".settings.json."))
            .collect();
        assert!(names.is_empty(), "temporary files left: {names:?}");

        std::fs::remove_dir(&target).unwrap();
        write_settings_file(&target, "{}\n").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "{}\n");
        assert!(!temporary.exists());
    }
}
