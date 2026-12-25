//! What the verifier says, in three languages. The catalogs are beside the
//! source, one JSON object from key to sentence each, with the same keys.

use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Zh,
    Es,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::Zh, Lang::Es];

    /// `en`, `zh` or `es`, also as the first part of a locale.
    pub fn parse(text: &str) -> Option<Lang> {
        match text
            .split(['-', '_', '.', '@'])
            .next()?
            .to_ascii_lowercase()
            .as_str()
        {
            "en" => Some(Lang::En),
            "zh" => Some(Lang::Zh),
            "es" => Some(Lang::Es),
            _ => None,
        }
    }
}

fn catalog(lang: Lang) -> &'static BTreeMap<String, String> {
    static ALL: OnceLock<[BTreeMap<String, String>; 3]> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        [
            include_str!("../text/en.json"),
            include_str!("../text/zh.json"),
            include_str!("../text/es.json"),
        ]
        .map(|text| serde_json::from_str(text).unwrap_or_default())
    });
    match lang {
        Lang::En => &all[0],
        Lang::Zh => &all[1],
        Lang::Es => &all[2],
    }
}

pub fn get(lang: Lang, key: &str) -> Option<&'static str> {
    catalog(lang).get(key).map(String::as_str)
}

/// The sentence of `key` with its `{name}` places filled.
pub fn fill(lang: Lang, key: &str, vars: &[(&'static str, String)]) -> String {
    substitute(get(lang, key).unwrap_or(key), vars)
}

/// `source` with its `{name}` places filled from `vars`; a place without a
/// value stays as written.
pub fn substitute(source: &str, vars: &[(&'static str, String)]) -> String {
    // One pass, so that a value with braces in it is never filled again.
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let place = after.find('}').and_then(|close| {
            let name = &after[..close];
            vars.iter()
                .find(|(var, _)| *var == name)
                .map(|(_, value)| (close, value))
        });
        match place {
            Some((close, value)) => {
                out.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(text: &str) -> Vec<&str> {
        let mut found: Vec<&str> = text
            .split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}').map(|(name, _)| name))
            .collect();
        found.sort_unstable();
        found
    }

    #[test]
    fn the_three_catalogs_say_the_same_things() {
        let english = catalog(Lang::En);
        assert!(english.len() > 20);
        for lang in [Lang::Zh, Lang::Es] {
            let other = catalog(lang);
            assert_eq!(
                english.keys().collect::<Vec<_>>(),
                other.keys().collect::<Vec<_>>()
            );
            for (key, text) in english {
                assert_eq!(places(text), places(&other[key]), "{lang:?} {key}");
            }
        }
    }

    #[test]
    fn a_value_is_not_filled_again() {
        assert_eq!(
            fill(Lang::En, "files.changed", &[("path", "{path}".to_string())]),
            "{path} is not the file that was exported"
        );
    }
}
