//! What goes over the line between a machine's helper and its window: one
//! JSON object per line, written down in the helper
//! (`engine/vm/linux/src/window.rs`).

use serde::Deserialize;
use serde_json::{json, Value};
use sysemble_api::Lang;

/// What the helper says.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Order {
    /// Come up, or to the front.
    Show {
        title: String,
        lang: String,
        /// Only when it is to change.
        #[serde(default)]
        fullscreen: Option<bool>,
    },
    /// The machine runs, or it is paused.
    Machine { running: bool },
    /// Let go of everything and leave.
    Close,
}

pub fn language(name: &str) -> Lang {
    match name {
        "en" => Lang::En,
        _ => Lang::Zh,
    }
}

/// What the helper hears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    Shown,
    Fullscreen(bool),
    Size(u16, u16),
    Typed(usize),
    TypeCancelled(usize),
    Leave,
}

impl Said {
    pub fn line(self) -> String {
        let value: Value = match self {
            Self::Shown => json!({"said": "shown"}),
            Self::Fullscreen(on) => json!({"said": "fullscreen", "on": on}),
            Self::Size(width, height) => {
                json!({"said": "size", "width": width, "height": height})
            }
            Self::Typed(chars) => json!({"said": "typed", "chars": chars}),
            Self::TypeCancelled(chars) => json!({"said": "type_cancelled", "chars": chars}),
            Self::Leave => json!({"said": "leave"}),
        };
        format!("{value}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helpers_words_are_understood() {
        let read = |line: &str| serde_json::from_str::<Order>(line).ok();
        assert_eq!(
            read(r#"{"do":"show","title":"dev","lang":"zh"}"#),
            Some(Order::Show {
                title: "dev".into(),
                lang: "zh".into(),
                fullscreen: None,
            })
        );
        assert_eq!(
            read(r#"{"do":"show","title":"dev / web","lang":"en","fullscreen":false}"#),
            Some(Order::Show {
                title: "dev / web".into(),
                lang: "en".into(),
                fullscreen: Some(false),
            })
        );
        assert_eq!(
            read(r#"{"do":"machine","running":false}"#),
            Some(Order::Machine { running: false })
        );
        assert_eq!(read(r#"{"do":"close"}"#), Some(Order::Close));
        assert_eq!(read(r#"{"do":"dance"}"#), None);
        assert_eq!(Said::Typed(3).line(), "{\"chars\":3,\"said\":\"typed\"}\n");
    }
}
