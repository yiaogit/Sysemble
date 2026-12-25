//! Working without a network, on purpose (design 0034 §5).
//!
//! `offline: true` in `$SYSEMBLE_HOME/settings.json`, or
//! `SYSEMBLE_OFFLINE=1`. Either is enough, and neither takes the other
//! back: `SYSEMBLE_OFFLINE=0` does not undo the setting. A settings file or
//! a value that cannot be understood counts as offline: whoever wrote it
//! wanted something kept, and a refusal can be put right.
//!
//! The setting is read anew each time it is asked for, so it holds from the
//! next request on. This module only says whether it is on; what it stops
//! is stopped where the thing would begin.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

/// The environment variable.
pub const OFFLINE_ENV: &str = "SYSEMBLE_OFFLINE";
/// The key in `settings.json`.
pub const OFFLINE_KEY: &str = "offline";

/// Why the runtime is offline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    Environment,
    Setting,
    /// Something is written that cannot be understood.
    Unreadable(String),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::Environment => write!(f, "{OFFLINE_ENV} is set"),
            Why::Setting => write!(f, "`{OFFLINE_KEY}` is true in settings.json"),
            Why::Unreadable(what) => write!(f, "{what}, which is taken for offline"),
        }
    }
}

/// Why this home is offline now; `None` when it is not.
pub fn why(home: &Path) -> Option<Why> {
    let variable = std::env::var_os(OFFLINE_ENV);
    said(
        variable
            .as_deref()
            .map(|value| value.to_string_lossy())
            .as_deref(),
        &std::fs::read(home.join("settings.json")),
    )
}

fn said(variable: Option<&str>, settings: &std::io::Result<Vec<u8>>) -> Option<Why> {
    match variable
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        None | Some("" | "0" | "false" | "no" | "off") => {}
        Some("1" | "true" | "yes" | "on") => return Some(Why::Environment),
        Some(other) => return Some(Why::Unreadable(format!("{OFFLINE_ENV} is `{other}`"))),
    }
    let bytes = match settings {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            return Some(Why::Unreadable(format!(
                "settings.json cannot be read ({error})"
            )))
        }
    };
    let Ok(Value::Object(settings)) = serde_json::from_slice(bytes) else {
        return Some(Why::Unreadable(
            "settings.json is not a JSON object".to_string(),
        ));
    };
    match settings.get(OFFLINE_KEY) {
        None | Some(Value::Null | Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(Why::Setting),
        Some(other) => Some(Why::Unreadable(format!(
            "`{OFFLINE_KEY}` is {other} in settings.json"
        ))),
    }
}

/// How often a way to the outside was opened, and how often one was
/// refused, since the runtime started.
#[derive(Debug, Default)]
pub struct Ledger {
    opened: AtomicU64,
    refused: AtomicU64,
}

impl Ledger {
    pub fn note_opened(&self) {
        self.opened.fetch_add(1, Ordering::Relaxed);
    }

    pub fn note_refused(&self) {
        self.refused.fetch_add(1, Ordering::Relaxed);
    }

    pub fn opened(&self) -> u64 {
        self.opened.load(Ordering::Relaxed)
    }

    pub fn refused(&self) -> u64 {
        self.refused.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> std::io::Result<Vec<u8>> {
        Ok(text.as_bytes().to_vec())
    }

    #[test]
    fn either_the_variable_or_the_setting_is_enough() {
        let none = || Err(std::io::ErrorKind::NotFound.into());
        assert_eq!(said(None, &none()), None);
        assert_eq!(said(Some("0"), &none()), None);
        assert_eq!(said(Some("1"), &none()), Some(Why::Environment));
        assert_eq!(said(None, &file("{}")), None);
        assert_eq!(said(None, &file(r#"{"offline": false}"#)), None);
        assert_eq!(
            said(None, &file(r#"{"offline": true}"#)),
            Some(Why::Setting)
        );
        assert_eq!(
            said(Some("0"), &file(r#"{"offline": true}"#)),
            Some(Why::Setting)
        );
    }

    #[test]
    fn what_cannot_be_understood_counts_as_offline() {
        for (variable, settings) in [
            (Some("maybe"), "{}"),
            (None, "{"),
            (None, "[]"),
            (None, r#"{"offline": "yes"}"#),
            (None, r#"{"offline": 1}"#),
        ] {
            assert!(
                matches!(said(variable, &file(settings)), Some(Why::Unreadable(_))),
                "{variable:?} {settings}"
            );
        }
        assert!(matches!(
            said(None, &Err(std::io::ErrorKind::PermissionDenied.into())),
            Some(Why::Unreadable(_))
        ));
    }
}
