//! The switch for working without a network (design 0034 §5), for Settings.
//!
//! What it stops is the runtime's business, which reads it anew each time.
//! Here is only the switch: `offline` in `<home>/settings.json`, the same
//! key the command line writes, with every other key left as it is. The
//! environment variable is stronger than the switch and is only shown.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};
use sysemble_runtime::offline::{why, Why, OFFLINE_KEY};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OfflineView {
    /// Whether the runtime takes itself for offline now.
    pub offline: bool,
    /// What says so: `setting`, `environment`, or `unreadable` when there is
    /// something that cannot be understood, which counts as offline.
    pub because: Option<&'static str>,
    /// The runtime's own words for it.
    pub detail: Option<String>,
}

pub fn settings_path(home: &Path) -> PathBuf {
    home.join("settings.json")
}

fn view_of(why: Option<Why>) -> OfflineView {
    OfflineView {
        offline: why.is_some(),
        because: why.as_ref().map(|why| match why {
            Why::Environment => "environment",
            Why::Setting => "setting",
            Why::Unreadable(_) => "unreadable",
        }),
        detail: why.map(|why| why.to_string()),
    }
}

/// Whether this home is offline now, and why.
pub fn view(home: &Path) -> OfflineView {
    view_of(why(home))
}

/// Turn the switch. A settings file that is not a JSON object is refused
/// rather than replaced: something else may be kept in it.
pub fn save(home: &Path, offline: bool) -> Result<(), String> {
    let path = settings_path(home);
    let mut settings: Map<String, Value> = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| format!("{} is not a JSON object: {error}", path.display()))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Map::new(),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    settings.insert(OFFLINE_KEY.to_string(), Value::Bool(offline));
    let mut text = serde_json::to_string_pretty(&settings).map_err(|error| error.to_string())?;
    text.push('\n');
    // A whole new file put in place, never a half-written one.
    let temporary = home.join(format!(".settings.json.app.{}", std::process::id()));
    let written = fs::write(&temporary, text).and_then(|()| fs::rename(&temporary, &path));
    written.map_err(|error| {
        let _ = fs::remove_file(&temporary);
        format!("cannot write {}: {error}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);

    impl Home {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("sysemble-offline-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn settings(&self) -> Value {
            serde_json::from_slice(&fs::read(settings_path(&self.0)).unwrap()).unwrap()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_switch_keeps_the_other_settings_and_leaves_nothing_behind() {
        let home = Home::new("keeps");
        fs::write(settings_path(&home.0), r#"{"language": "zh"}"#).unwrap();
        save(&home.0, true).unwrap();
        assert_eq!(home.settings()["offline"], true);
        assert_eq!(home.settings()["language"], "zh");
        save(&home.0, false).unwrap();
        assert_eq!(home.settings()["offline"], false);
        let names: Vec<_> = fs::read_dir(&home.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["settings.json"]);
    }

    #[test]
    fn a_home_without_settings_gets_them() {
        let home = Home::new("new");
        save(&home.0, true).unwrap();
        assert_eq!(home.settings(), serde_json::json!({"offline": true}));
    }

    #[test]
    fn settings_that_cannot_be_understood_are_not_replaced() {
        let home = Home::new("odd");
        for text in ["[1]", "{not json"] {
            fs::write(settings_path(&home.0), text).unwrap();
            assert!(save(&home.0, false).is_err(), "{text}");
            assert_eq!(fs::read_to_string(settings_path(&home.0)).unwrap(), text);
        }
        // A value of the key that cannot be understood is what the switch
        // is there to put right.
        fs::write(settings_path(&home.0), r#"{"offline": "yes"}"#).unwrap();
        save(&home.0, false).unwrap();
        assert_eq!(home.settings()["offline"], false);
    }

    #[test]
    fn the_page_is_told_what_says_so() {
        assert_eq!(view_of(None).because, None);
        assert!(!view_of(None).offline);
        for (why, because) in [
            (Why::Setting, "setting"),
            (Why::Environment, "environment"),
            (Why::Unreadable("x".to_string()), "unreadable"),
        ] {
            let view = view_of(Some(why));
            assert!(view.offline);
            assert_eq!(view.because, Some(because));
            assert!(view.detail.is_some());
        }
    }
}
