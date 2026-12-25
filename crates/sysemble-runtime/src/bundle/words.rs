//! The words of the report, in its three languages: one JSON object from key
//! to sentence per language, beside the source. The tool's own catalogs have
//! two languages and Chinese keys; the report needs a third.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde_json::Value;
use sysemble_api::ReportLang;

pub(super) fn catalog(lang: ReportLang) -> &'static BTreeMap<String, String> {
    static ALL: OnceLock<[BTreeMap<String, String>; 3]> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        [
            include_str!("text/en.json"),
            include_str!("text/zh.json"),
            include_str!("text/es.json"),
        ]
        .map(|text| serde_json::from_str(text).unwrap_or_default())
    });
    match lang {
        ReportLang::En => &all[0],
        ReportLang::Zh => &all[1],
        ReportLang::Es => &all[2],
    }
}

/// The sentence of `key`; the key itself when there is none, which the
/// tests rule out for every key the code can make.
pub(super) fn word(lang: ReportLang, key: &str) -> &str {
    catalog(lang).get(key).map(String::as_str).unwrap_or(key)
}

/// The wire form of an enum value (`no_access`, `pass`), for making a key.
pub(super) fn wire<T: serde::Serialize>(value: T) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(text)) => text,
        _ => String::new(),
    }
}
