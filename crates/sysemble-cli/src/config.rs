//! `sysemble config`: show and change this command line's settings.
//!
//! There are two settings: `language` (see [`crate::lang`]) and `offline`,
//! which the runtime obeys (design 0034 §5). The command needs
//! no runtime; it reads and writes `$SYSEMBLE_HOME/settings.json` only.
//!
//! ```text
//! sysemble config [get [language]] [--json]
//! sysemble config set language <en|zh> [--json]
//! sysemble config unset language [--json]
//! sysemble config set offline <true|false> [--json]
//! sysemble config unset offline [--json]
//! ```

use serde_json::json;
use sysemble_api::i18n::{fill, tr};
use sysemble_api::Lang;

use crate::error::CliError;
use crate::format;
use crate::lang;

/// What `sysemble config` was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Show,
    Set(Lang),
    Unset,
    /// `offline`: set to this, or removed.
    Offline(Option<bool>),
}

/// The usage line, also given as the next step of every usage error.
pub const USAGE: &str =
    "sysemble config [get [language]] | sysemble config set language <en|zh> | sysemble config unset language | sysemble config set offline <true|false> | sysemble config unset offline";

/// Read the words after `config`.
pub fn parse(tokens: &[String]) -> Result<Action, CliError> {
    let words: Vec<&str> = tokens.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] | ["get"] | ["get", "language"] => Ok(Action::Show),
        ["set", "language", value] => Lang::parse(value).map(Action::Set).ok_or_else(|| {
            CliError::invalid(format!("unknown language `{value}`; use en or zh"))
                .with_next("sysemble config set language <en|zh>")
        }),
        ["unset", "language"] => Ok(Action::Unset),
        ["get", "offline"] => Ok(Action::Show),
        ["set", "offline", "true"] => Ok(Action::Offline(Some(true))),
        ["set", "offline", "false"] => Ok(Action::Offline(Some(false))),
        ["set", "offline", value] => Err(CliError::invalid(format!(
            "`offline` is true or false, not `{value}`"
        ))
        .with_next("sysemble config set offline <true|false>")),
        ["unset", "offline"] => Ok(Action::Offline(None)),
        ["get" | "set" | "unset", key, ..] if !matches!(*key, "language" | "offline") => {
            Err(CliError::invalid(format!(
                "unknown setting `{key}`; the settings are `language` and `offline`"
            ))
            .with_next(USAGE))
        }
        _ => Err(CliError::invalid("unexpected arguments for `config`").with_next(USAGE)),
    }
}

/// Run `sysemble config` and return the exit code.
pub fn run(action: Action, json: bool) -> u8 {
    let written = match action {
        Action::Show => None,
        Action::Set(value) => Some(lang::write_setting(Some(value))),
        Action::Unset => Some(lang::write_setting(None)),
        Action::Offline(offline) => Some(lang::write_offline(offline)),
    };
    if let Some(Err(problem)) = &written {
        let error = CliError::new(sysemble_api::ErrorCode::SysembleInternal, problem.clone())
            .with_next("check that $SYSEMBLE_HOME is writable");
        return crate::command::report_error(&error, json);
    }
    // What a command run now would use: no flag of its own, so the
    // environment, the setting or the default.
    let choice = lang::resolve(None);
    let setting = lang::read_setting().ok().flatten();
    let path = lang::settings_path();
    let offline = path
        .parent()
        .and_then(sysemble_runtime::offline::why)
        .map(|why| why.to_string());
    if json {
        let data = json!({
            "language": choice.lang.as_str(),
            "source": choice.source.as_str(),
            "setting": setting,
            "environment": std::env::var("SYSEMBLE_LANG").ok().filter(|value| !value.trim().is_empty()),
            "settings_file": path.display().to_string(),
            "ignored": choice.ignored,
            "offline": offline.is_some(),
            "offline_because": offline,
        });
        println!(
            "{}",
            serde_json::to_string(&format::success_envelope(&data)).expect("config JSON")
        );
    } else {
        let lang = crate::lang::current();
        if let Some(Ok(path)) = &written {
            println!(
                "{}",
                fill(
                    lang,
                    "写入了 {path}",
                    &[("path", &path.display().to_string())]
                )
            );
        }
        let source = match choice.source {
            lang::Source::Flag => tr(lang, "命令行参数"),
            lang::Source::Environment => tr(lang, "环境变量"),
            lang::Source::Setting => tr(lang, "设置"),
            lang::Source::Default => tr(lang, "默认"),
        };
        println!(
            "{}",
            fill(
                lang,
                "语言：{language}（来自{source}）",
                &[("language", &choice.lang.as_str()), ("source", &source)]
            )
        );
        let setting_text = setting
            .as_deref()
            .unwrap_or(tr(lang, "（没有设置；英文是默认）"));
        println!(
            "{}",
            fill(lang, "设置：  {value}", &[("value", &setting_text)])
        );
        if choice.source == lang::Source::Environment && setting.is_some() {
            println!(
                "{}",
                tr(lang, "提示：     SYSEMBLE_LANG 已设置，它优先于设置")
            );
        }
        for ignored in &choice.ignored {
            println!(
                "{}",
                fill(
                    lang,
                    "忽略：  {value}（不是已知语言：en、zh）",
                    &[("value", ignored)]
                )
            );
        }
        println!(
            "{}",
            match &offline {
                Some(why) => fill(lang, "断网：  是（{why}）", &[("why", why)]),
                None => tr(lang, "断网：  否").to_string(),
            }
        );
        println!(
            "{}",
            fill(
                lang,
                "文件：     {path}",
                &[("path", &path.display().to_string())]
            )
        );
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn the_accepted_forms() {
        assert_eq!(parse(&words("")).unwrap(), Action::Show);
        assert_eq!(parse(&words("get")).unwrap(), Action::Show);
        assert_eq!(parse(&words("get language")).unwrap(), Action::Show);
        assert_eq!(
            parse(&words("set language zh")).unwrap(),
            Action::Set(Lang::Zh)
        );
        assert_eq!(
            parse(&words("set language EN")).unwrap(),
            Action::Set(Lang::En)
        );
        assert_eq!(parse(&words("unset language")).unwrap(), Action::Unset);
        for (text, offline) in [
            ("set offline true", Some(true)),
            ("set offline false", Some(false)),
            ("unset offline", None),
        ] {
            assert_eq!(parse(&words(text)).unwrap(), Action::Offline(offline));
        }
    }

    #[test]
    fn unknown_settings_values_and_shapes_are_refused() {
        for text in [
            "set language es",
            "set offline",
            "set offline maybe",
            "set colour red",
            "get colour",
            "set language",
            "frobnicate",
            "unset language now",
        ] {
            assert!(parse(&words(text)).is_err(), "`config {text}` was accepted");
        }
    }
}
