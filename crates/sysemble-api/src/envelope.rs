//! Wire envelope types (contract K3, design 0005 §4.2).
//!
//! One request per connection, one JSON object per line, UTF-8:
//!
//! ```text
//! → {"v":11,"id":"c1","method":"hello","params":{},"client":{…}}
//! ← {"id":"c1","event":"stdout","data":"…"}        zero or more
//! ← {"id":"c1","result":{…}}                        exactly one
//! ← {"id":"c1","error":{"code":"…","message":"…","retryable":true,"next":"…"}}
//! ```

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{version_mismatch, ApiError, ErrorBody};
use crate::i18n::Lang;
use crate::PROTOCOL_VERSION;

/// Who caused a request. The contract's control rules and the operation log
/// both need this; it rides along in the request's `client` object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Actor {
    /// An AI agent (the default when the field is absent).
    Agent,
    /// The human, usually through the app's own interface.
    User,
    /// Sysemble itself (recovery, scheduled work).
    System,
}

impl Actor {
    pub fn as_str(self) -> &'static str {
        match self {
            Actor::Agent => "agent",
            Actor::User => "user",
            Actor::System => "system",
        }
    }
}

/// Caller information attached to every request (contract K3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Client {
    /// Command-line version, e.g. the app version.
    pub cli: String,
    /// Task identifier from `SYSEMBLE_SESSION`, or `default`.
    pub session: String,
    /// Name of the calling agent.
    pub agent: String,
    /// Caller's working directory (a host path, for diagnostics).
    pub cwd: String,
    /// Who is calling. **Contract extension**: K3's `client` has no `actor`
    /// field, but K4's control rules and K11's operation log both use one.
    /// Absent means [`Actor::Agent`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<Actor>,
    /// The language to answer in (protocol 8): `en` or `zh`. Absent means
    /// [`Lang::UNSTATED`], Chinese, which is what every caller saw before.
    /// Only human-readable text changes with it; codes and fields do not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<Lang>,
}

impl Client {
    pub fn new(
        cli: impl Into<String>,
        session: impl Into<String>,
        agent: impl Into<String>,
        cwd: impl Into<String>,
    ) -> Self {
        Self {
            cli: cli.into(),
            session: session.into(),
            agent: agent.into(),
            cwd: cwd.into(),
            actor: None,
            lang: None,
        }
    }

    pub fn with_actor(mut self, actor: Actor) -> Self {
        self.actor = Some(actor);
        self
    }

    pub fn with_lang(mut self, lang: Lang) -> Self {
        self.lang = Some(lang);
        self
    }

    /// The language to answer this caller in.
    pub fn answer_lang(&self) -> Lang {
        self.lang.unwrap_or(Lang::UNSTATED)
    }

    /// Effective actor; absent means agent (conservative for control).
    pub fn actor(&self) -> Actor {
        self.actor.unwrap_or(Actor::Agent)
    }
}

/// One request line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// Protocol version. The runtime accepts exactly [`PROTOCOL_VERSION`].
    pub v: u32,
    /// Caller-generated id, echoed on every reply frame.
    pub id: String,
    /// Registered method name.
    pub method: String,
    /// Method parameters; missing means an empty object.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
    /// Caller information.
    pub client: Client,
}

impl Request {
    pub fn new(
        id: impl Into<String>,
        method: impl Into<String>,
        params: Value,
        client: Client,
    ) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id: id.into(),
            method: method.into(),
            params,
            client,
        }
    }
}

/// Checks the protocol version of a raw request. Returns
/// `SYSEMBLE_VERSION_MISMATCH` (with both versions in `next`) for any value
/// other than the supported one; a missing field is an invalid argument.
pub fn check_protocol_version(raw: &Value) -> Result<(), ApiError> {
    match raw.get("v") {
        None => Err(ApiError::invalid("missing field `v` (protocol version)")),
        Some(value) => {
            if value.as_u64() == Some(u64::from(PROTOCOL_VERSION)) {
                Ok(())
            } else {
                Err(version_mismatch(&version_text(value)))
            }
        }
    }
}

fn version_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Event kinds. `progress` is reserved for progress lines; output uses
/// `stdout`/`stderr` (contract K3, K7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Stdout,
    Stderr,
    Progress,
}

/// One event frame. `data` is raw output; a single frame is at most
/// [`crate::EVENT_DATA_MAX_BYTES`] bytes and never splits a UTF-8 character.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EventFrame {
    pub id: String,
    pub event: EventKind,
    /// UTF-8 payload when the whole chunk is valid UTF-8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    /// Standard padded base64 when the chunk is not valid UTF-8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_b64: Option<String>,
}

impl EventFrame {
    pub fn new(id: impl Into<String>, event: EventKind, data: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            event,
            data: Some(data.into()),
            data_b64: None,
        }
    }

    pub fn from_bytes(id: impl Into<String>, event: EventKind, bytes: &[u8]) -> Self {
        match std::str::from_utf8(bytes) {
            Ok(text) => Self::new(id, event, text),
            Err(_) => Self {
                id: id.into(),
                event,
                data: None,
                data_b64: Some(crate::base64_encode(bytes)),
            },
        }
    }
}

/// The final result frame. Exactly one per request, after any events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResultFrame {
    pub id: String,
    pub result: Value,
}

impl ResultFrame {
    pub fn new(id: impl Into<String>, result: Value) -> Self {
        Self {
            id: id.into(),
            result,
        }
    }
}

/// The final error frame. Exactly one per failed request.
///
/// `id` is `null` only when the request line could not be parsed far enough to
/// recover an id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ErrorFrame {
    #[serde(default)]
    pub id: Option<String>,
    pub error: ErrorBody,
}

impl ErrorFrame {
    pub fn new(id: Option<String>, error: ErrorBody) -> Self {
        Self { id, error }
    }
}

/// Any reply frame. Used by clients and test helpers; the runtime writes the
/// concrete frames directly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ReplyFrame {
    Event(EventFrame),
    Result(ResultFrame),
    Error(ErrorFrame),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn client() -> Client {
        Client::new("0.0.1", "default", "test", "/tmp")
    }

    #[test]
    fn request_round_trips_and_defaults_params_to_null() {
        let raw = json!({
            "v": 11,
            "id": "c1",
            "method": "hello",
            "client": client(),
        });
        let request: Request = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(request.params, Value::Null);
        assert_eq!(request.client.actor(), Actor::Agent);
        assert_eq!(serde_json::to_value(&request).unwrap(), raw);
    }

    #[test]
    fn client_actor_is_an_optional_extension() {
        let client = client().with_actor(Actor::User);
        let value = serde_json::to_value(&client).unwrap();
        assert_eq!(value["actor"], json!("user"));
        let parsed: Client = serde_json::from_value(value).unwrap();
        assert_eq!(parsed.actor(), Actor::User);
    }

    #[test]
    fn unknown_request_field_is_rejected() {
        let raw = json!({
            "v": 11,
            "id": "c1",
            "method": "hello",
            "params": {},
            "client": client(),
            "colour": "red",
        });
        let error = serde_json::from_value::<Request>(raw).unwrap_err();
        assert!(error.to_string().contains("colour"));
    }

    #[test]
    fn protocol_version_errors_carry_both_versions() {
        // A client of an older protocol (1 was M1-M3, 2 was M4, 3 to 5 were
        // the packages of MH, 6 and 7 the two halves of MP; 8 added the
        // caller's language; 9 the virtualized verdict; 10 the native
        // window; 11 the evidence chain: claims, verdicts with a control,
        // evidence that leaves the machine, carried states) meets this runtime
        // (M4 contract Q13, MH and MP contracts): refused, with both
        // versions named.
        let error = check_protocol_version(&json!({"v": 10})).unwrap_err();
        assert_eq!(error.code, crate::ErrorCode::SysembleVersionMismatch);
        assert!(error.next.as_deref().unwrap_or("").contains("v11"));
        assert!(error.next.as_deref().unwrap_or("").contains("v10"));
        for older in [9, 8, 7, 6, 5, 4, 3, 2, 1] {
            let error = check_protocol_version(&json!({"v": older})).unwrap_err();
            assert_eq!(error.code, crate::ErrorCode::SysembleVersionMismatch);
        }
        let error = check_protocol_version(&json!({"v": 12})).unwrap_err();
        assert_eq!(error.code, crate::ErrorCode::SysembleVersionMismatch);

        assert!(check_protocol_version(&json!({"v": 11})).is_ok());
        assert_eq!(
            check_protocol_version(&json!({})).unwrap_err().code,
            crate::ErrorCode::SysembleInvalidArgument
        );
    }

    #[test]
    fn a_client_may_state_its_language_and_an_unstated_one_is_chinese() {
        let client = Client::new("0.0.1", "s", "agent", "/tmp");
        assert_eq!(client.answer_lang(), Lang::Zh);
        assert!(!serde_json::to_string(&client).unwrap().contains("lang"));
        let client = client.with_lang(Lang::En);
        assert_eq!(client.answer_lang(), Lang::En);
        let wire = serde_json::to_value(&client).unwrap();
        assert_eq!(wire["lang"], "en");
        let back: Client = serde_json::from_value(wire).unwrap();
        assert_eq!(back.lang, Some(Lang::En));
        let unknown = serde_json::from_value::<Client>(
            json!({"cli": "x", "session": "s", "agent": "a", "cwd": "/", "lang": "es"}),
        );
        assert!(unknown.is_err(), "only known languages are accepted");
    }
}

#[cfg(test)]
mod k16_event_tests {
    use super::*;

    #[test]
    fn event_is_exactly_data_or_data_b64() {
        let text = EventFrame::new("c1", EventKind::Stdout, "hello");
        let value = serde_json::to_value(&text).unwrap();
        assert_eq!(value["data"], serde_json::json!("hello"));
        assert!(value.get("data_b64").is_none());

        let binary = EventFrame::from_bytes("c1", EventKind::Stderr, &[0xff, 0x00]);
        let value = serde_json::to_value(&binary).unwrap();
        assert!(value.get("data").is_none());
        assert_eq!(value["data_b64"], serde_json::json!("/wA="));
    }
}
