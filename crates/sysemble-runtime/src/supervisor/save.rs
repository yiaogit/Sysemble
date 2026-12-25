//! What a helper says about keeping its machine's memory, and the
//! conversation that keeps it (design 0028 §5).

use std::time::Duration;

use serde_json::{json, Value};

use super::suspended::{Belongs, Place, SavedRecord};
use crate::i18n::{fill, tr};

/// How long a machine that is to go on after a failed save may take.
const RESUME_TIMEOUT: Duration = Duration::from_secs(20);

/// Whether a helper's machine can be kept with its memory, as the helper
/// said when it was ready.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SaveSupport {
    Yes,
    /// The host's system does not have it: the version it has, the one it
    /// takes. No version of Linux does, and its helper says only `Linux`.
    System(String, String),
    /// The framework refuses the machine's configuration: its words, and
    /// the kinds of device without each of which it would not.
    Configuration(String, Vec<String>),
    /// The machine is not of a kind that is asked about.
    Mode,
    /// The helper did not say: an older one.
    #[default]
    Unsaid,
}

impl SaveSupport {
    /// Read `save_restore` of a ready event or a `status` answer.
    pub fn read(line: &Value) -> Self {
        let Some(said) = line.get("save_restore") else {
            return Self::Unsaid;
        };
        let text = |name: &str| {
            said.get(name)
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_string()
        };
        if said.get("supported").and_then(Value::as_bool) == Some(true) {
            return Self::Yes;
        }
        match said.get("kind").and_then(Value::as_str) {
            Some("system") => Self::System(text("system"), text("needs")),
            Some("configuration") => Self::Configuration(
                text("error"),
                said.get("blocked_by")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
            ),
            Some("mode") => Self::Mode,
            _ => Self::Unsaid,
        }
    }

    /// Why not, in the language of the request; `None` when it can.
    pub fn why_not(&self) -> Option<String> {
        Some(match self {
            Self::Yes => return None,
            Self::System(has, _) if has == "Linux" => {
                tr("Linux 宿主上还不能保存机器的内存").to_string()
            }
            Self::System(has, needs) => fill(
                "这个系统版本没有这项能力（现在是 macOS {has}，需要 {needs}）",
                &[("has", has), ("needs", needs)],
            ),
            Self::Configuration(error, blocked) if blocked.is_empty() => fill(
                "系统不能保存这台机器的设备组合：{error}",
                &[("error", error)],
            ),
            Self::Configuration(error, blocked) => fill(
                "系统不能保存这台机器的设备组合（{devices}）：{error}",
                &[("devices", &blocked.join(", ")), ("error", error)],
            ),
            Self::Mode => tr("这台机器起机时没有显示，不能挂起").to_string(),
            Self::Unsaid => tr("这个辅助进程没有说能不能保存内存").to_string(),
        })
    }
}

/// Why a machine's memory was not kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotSaved {
    pub why: String,
    /// The helper did not answer in time, or answered nothing any more.
    pub silent: bool,
}

/// What a helper says, among other words, when the Mac's screen is locked:
/// the system gives out the key for a machine's memory only while it is not
/// (S31), to write it and to read it.
pub const SCREEN_LOCKED: &str = "the screen of this Mac is locked";

/// One question to a helper and its whole answer, `ok` or not; an error when
/// there was none.
pub type Ask<'a> = dyn FnMut(&Value, Duration) -> Result<Value, String> + 'a;

/// Have the helper write the machine's memory, and pair it with the disk.
/// Then the machine is suspended, and paused until it is stopped. When this
/// fails nothing is kept and the machine has been told to go on.
pub fn keep(
    place: &Place,
    belongs: Belongs,
    timeout: Duration,
    ask: &mut Ask<'_>,
) -> Result<SavedRecord, NotSaved> {
    let failed = |why: String| NotSaved { why, silent: false };
    let kept = (|| {
        let path = place.begin().map_err(|error| failed(error.to_string()))?;
        let answer = ask(
            &json!({"cmd": "save", "path": path.to_string_lossy()}),
            timeout,
        )
        .map_err(|why| NotSaved { why, silent: true })?;
        if answer.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err(failed(
                answer
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("a failure without a reason")
                    .to_string(),
            ));
        }
        let number = |name: &str| answer.get(name).and_then(Value::as_u64);
        let bytes = number("bytes")
            .filter(|bytes| *bytes > 0)
            .ok_or_else(|| failed("an answer without `bytes`".to_string()))?;
        let record = SavedRecord::new(belongs, bytes, number("ms").unwrap_or(0));
        place
            .commit(&record)
            .map_err(|error| failed(error.to_string()))?;
        Ok(record)
    })();
    if kept.is_err() {
        // Read after whatever the helper is still busy with, so also a save
        // that comes to its end too late leaves a machine that runs. A
        // machine that is running answers this and stays as it is.
        let _ = ask(&json!({"cmd": "resume"}), RESUME_TIMEOUT);
        place.abandon();
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::answer_in;
    use sysemble_api::i18n::has_chinese;
    use sysemble_api::Lang;

    #[test]
    fn what_a_helper_says_of_saving_is_read_and_explained_in_both_languages() {
        let said = |value: Value| SaveSupport::read(&json!({"save_restore": value}));
        assert_eq!(said(json!({"supported": true})), SaveSupport::Yes);
        assert_eq!(SaveSupport::Yes.why_not(), None);
        assert_eq!(
            SaveSupport::read(&json!({"event": "ready"})),
            SaveSupport::Unsaid
        );
        for (value, expected, holds) in [
            (
                json!({"supported": false, "kind": "system", "system": "13.6.1", "needs": "14.0"}),
                SaveSupport::System("13.6.1".into(), "14.0".into()),
                "13.6.1",
            ),
            (
                json!({"supported": false, "kind": "system", "system": "Linux", "error": "it is not"}),
                SaveSupport::System("Linux".into(), "?".into()),
                "Linux",
            ),
            (
                json!({"supported": false, "kind": "configuration", "error": "no such luck",
                    "blocked_by": ["network"]}),
                SaveSupport::Configuration("no such luck".into(), vec!["network".into()]),
                "network",
            ),
            (
                json!({"supported": false, "kind": "configuration", "error": "no such luck"}),
                SaveSupport::Configuration("no such luck".into(), vec![]),
                "no such luck",
            ),
            (
                json!({"supported": false, "kind": "mode"}),
                SaveSupport::Mode,
                "",
            ),
            (json!({"supported": false}), SaveSupport::Unsaid, ""),
        ] {
            let read = said(value);
            assert_eq!(read, expected);
            for (lang, chinese) in [(Lang::Zh, true), (Lang::En, false)] {
                let _lang = answer_in(lang);
                let why = read.why_not().expect("a reason");
                assert_eq!(has_chinese(&why), chinese, "{why}");
                assert!(why.contains(holds), "{why}");
            }
        }
    }
}
