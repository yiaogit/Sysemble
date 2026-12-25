//! The language of the text Sysemble shows to people and agents.
//!
//! Every human-readable sentence in this crate, the command line and the
//! runtime is written in Chinese in the source, and that text is the key.
//! A catalog per language maps it to the translation (`i18n/en/*.json`).
//! Codes, command names, parameters, field names, values and exit codes never
//! change with the language, so nothing that parses Sysemble's output does.
//!
//! The command line picks the language (its `--lang` flag, `SYSEMBLE_LANG`,
//! the `language` setting, else English) and sends it with every request as
//! `client.lang`. A request without it is answered in Chinese, as before
//! protocol 8, so callers that do not state one see no change.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A language Sysemble can speak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    /// English: the default.
    #[default]
    En,
    /// Chinese: the language the source is written in.
    Zh,
}

impl Lang {
    /// Every language, default first.
    pub const ALL: [Lang; 2] = [Lang::En, Lang::Zh];

    /// The language of a request that does not say: Chinese, which is what
    /// every caller saw before protocol 8.
    pub const UNSTATED: Lang = Lang::Zh;

    /// The code written in settings, `SYSEMBLE_LANG` and `client.lang`.
    pub fn as_str(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Zh => "zh",
        }
    }

    /// Read a language code. Accepts `en` and `zh` in any case, and a locale
    /// such as `en-US`, `zh-CN` or `zh_CN.UTF-8` by its language part.
    pub fn parse(text: &str) -> Option<Lang> {
        let code = text
            .trim()
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match code.as_str() {
            "en" => Some(Lang::En),
            "zh" => Some(Lang::Zh),
            _ => None,
        }
    }
}

impl std::fmt::Display for Lang {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The English catalog's files, merged in this order. Split by where the
/// text comes from, so that a change touches one file.
pub const EN_FILES: &[(&str, &str)] = &[
    ("registry", include_str!("../i18n/en/registry.json")),
    ("schema", include_str!("../i18n/en/schema.json")),
    ("api", include_str!("../i18n/en/api.json")),
    ("cli", include_str!("../i18n/en/cli.json")),
    ("runtime", include_str!("../i18n/en/runtime.json")),
    ("network", include_str!("../i18n/en/network.json")),
];

/// Parse one catalog file: a JSON object from source text to translation.
pub fn parse_catalog(text: &str) -> Result<Vec<(String, String)>, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("not JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "the catalog must be a JSON object".to_string())?;
    let mut entries = Vec::with_capacity(object.len());
    for (source, translation) in object {
        let translation = translation
            .as_str()
            .ok_or_else(|| format!("the translation of {source:?} must be a string"))?;
        entries.push((source.clone(), translation.to_string()));
    }
    Ok(entries)
}

fn english() -> &'static HashMap<String, String> {
    static CATALOG: OnceLock<HashMap<String, String>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut map = HashMap::new();
        for (name, text) in EN_FILES {
            // A broken catalog is caught by the tests; at run time it only
            // means the source text is shown.
            if let Ok(entries) = parse_catalog(text) {
                for (source, translation) in entries {
                    map.entry(source).or_insert(translation);
                }
            } else {
                debug_assert!(false, "the {name} catalog does not parse");
            }
        }
        map
    })
}

/// Whether the catalog of `lang` has a translation of `source`. Chinese has
/// every text, since the source is Chinese.
pub fn has(lang: Lang, source: &str) -> bool {
    match lang {
        Lang::Zh => true,
        Lang::En => english().contains_key(source),
    }
}

/// The text of `source` in `lang`. A text the catalog lacks is returned as
/// written; the tests make sure that no text the guide, the help or an answer
/// shows is lacking.
pub fn tr(lang: Lang, source: &str) -> &str {
    match lang {
        Lang::Zh => source,
        Lang::En => english().get(source).map(String::as_str).unwrap_or(source),
    }
}

/// [`tr`], then fill `{name}` placeholders from `vars`. A placeholder with no
/// value is left as written.
pub fn fill(lang: Lang, source: &str, vars: &[(&str, &dyn Display)]) -> String {
    substitute(tr(lang, source), vars)
}

/// Fill `{name}` placeholders in an already chosen text.
pub fn substitute(text: &str, vars: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let name_end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        let name = &after[..name_end];
        if !name.is_empty() && after[name_end..].starts_with('}') {
            if let Some((_, value)) = vars.iter().find(|(key, _)| *key == name) {
                out.push_str(&value.to_string());
                rest = &after[name_end + 1..];
                continue;
            }
        }
        out.push('{');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The `{name}` placeholders in a text, sorted and without repeats.
pub fn placeholders(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let name_end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        if name_end > 0 && after[name_end..].starts_with('}') {
            names.push(after[..name_end].to_string());
        }
        rest = after;
    }
    names.sort();
    names.dedup();
    names
}

/// Whether a text contains Chinese characters (CJK unified ideographs, CJK
/// punctuation or full-width forms).
pub fn has_chinese(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c,
            '\u{3000}'..='\u{303f}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ff00}'..='\u{ffef}')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_locales_are_read() {
        assert_eq!(Lang::parse("en"), Some(Lang::En));
        assert_eq!(Lang::parse("ZH"), Some(Lang::Zh));
        assert_eq!(Lang::parse("zh_CN.UTF-8"), Some(Lang::Zh));
        assert_eq!(Lang::parse("en-GB"), Some(Lang::En));
        assert_eq!(Lang::parse("es"), None);
        assert_eq!(Lang::parse(""), None);
        assert_eq!(Lang::default(), Lang::En);
        assert_eq!(Lang::UNSTATED, Lang::Zh);
        assert_eq!(
            serde_json::to_string(&Lang::Zh).unwrap(),
            "\"zh\"",
            "the wire code"
        );
    }

    #[test]
    fn placeholders_are_filled_by_name() {
        let text = substitute(
            "{n} of {total}, {missing} and {}",
            &[("n", &3), ("total", &"7")],
        );
        assert_eq!(text, "3 of 7, {missing} and {}");
        assert_eq!(placeholders("{b} {a} {b} {} {not closed"), vec!["a", "b"]);
    }

    #[test]
    fn chinese_text_is_its_own_translation() {
        assert_eq!(tr(Lang::Zh, "参数不对"), "参数不对");
        assert!(has(Lang::Zh, "任何文字"));
        assert!(has_chinese("参数不对"));
        assert!(has_chinese("（"));
        assert!(!has_chinese("plain text — with a dash"));
    }

    #[test]
    fn every_catalog_file_parses_and_no_source_is_translated_twice() {
        let mut seen: HashMap<String, (&str, String)> = HashMap::new();
        for (name, text) in EN_FILES {
            let entries = parse_catalog(text).unwrap_or_else(|error| panic!("{name}: {error}"));
            for (source, translation) in entries {
                assert!(
                    !has_chinese(&translation),
                    "{name}: the English for {source:?} still has Chinese: {translation:?}"
                );
                assert_eq!(
                    placeholders(&source),
                    placeholders(&translation),
                    "{name}: placeholders differ for {source:?}"
                );
                if let Some((first, earlier)) = seen.get(&source) {
                    assert_eq!(
                        earlier, &translation,
                        "{source:?} is translated differently in {first} and {name}"
                    );
                }
                seen.insert(source, (name, translation));
            }
        }
    }
}
