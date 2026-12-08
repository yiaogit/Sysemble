//! Errors the thin client reports.
//!
//! The wire carries a stable error object, but a newer runtime may know an
//! error code this build does not. The client therefore keeps the raw code
//! string: known codes keep the 0005 §4.5 exit mapping, unknown codes are shown
//! verbatim and get a deterministic non-zero exit (79, the tool-error code).

use serde_json::Value;
use sysemble_api::{ApiError, ErrorBody, ErrorCode};

/// One client-side failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    code: String,
    exit_code: u8,
    retryable: bool,
    message: String,
    next: Option<String>,
    /// The error's `details` (M4 contract Q4 item 4: `{job, gate}` for a
    /// request held for approval); passed through as the runtime gave it.
    details: Option<Value>,
    known: Option<ErrorCode>,
}

impl CliError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code.as_str().to_string(),
            exit_code: code.exit_code(),
            retryable: code.retryable(),
            message: message.into(),
            next: None,
            details: None,
            known: Some(code),
        }
    }

    pub fn with_next(mut self, next: impl Into<String>) -> Self {
        self.next = Some(next.into());
        self
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::SysembleInvalidArgument, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::SysembleInternal, message)
    }

    pub fn app_not_running(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::SysembleAppNotRunning, message)
    }

    /// Parse one wire `error` object. Unknown codes are preserved.
    pub fn from_wire(value: &Value) -> Result<Self, String> {
        let code = value
            .get("code")
            .and_then(Value::as_str)
            .ok_or_else(|| "the error object has no string `code`".to_string())?
            .to_string();
        let message = value
            .get("message")
            .and_then(Value::as_str)
            .ok_or_else(|| "the error object has no string `message`".to_string())?
            .to_string();
        let next = value
            .get("next")
            .and_then(Value::as_str)
            .filter(|next| !next.is_empty())
            .map(str::to_string);
        let details = value
            .get("details")
            .filter(|details| details.is_object())
            .cloned();
        let known = serde_json::from_value::<ErrorCode>(Value::String(code.clone())).ok();
        Ok(Self {
            exit_code: known.map(ErrorCode::exit_code).unwrap_or(79),
            // K14: retryable comes from the code only; an unknown code is not
            // retryable (a newer runtime can still retry it explicitly by
            // upgrading the client).
            retryable: known.map(ErrorCode::retryable).unwrap_or(false),
            code,
            message,
            next,
            details,
            known,
        })
    }

    pub fn code(&self) -> ErrorCode {
        self.known.unwrap_or(ErrorCode::SysembleInternal)
    }

    pub fn code_str(&self) -> &str {
        &self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn next(&self) -> Option<&str> {
        self.next.as_deref()
    }

    pub fn is_retryable(&self) -> bool {
        self.retryable
    }

    /// Process exit code from the frozen 0005 §4.5 table; unknown codes use 79.
    pub fn exit_code(&self) -> u8 {
        self.exit_code
    }

    pub fn is_user_in_control(&self) -> bool {
        self.known == Some(ErrorCode::SysembleUserInControl)
            || self.code == "SYSEMBLE_USER_IN_CONTROL"
    }

    pub fn is_not_ready(&self) -> bool {
        self.known == Some(ErrorCode::SysembleNotReady) || self.code == "SYSEMBLE_NOT_READY"
    }

    /// The error object for the JSON envelope. Always has the four contract
    /// fields, and `details` when the runtime gave one (M4 contract Q4
    /// item 4: absent otherwise); unknown codes keep their wire string.
    pub fn error_value(&self) -> Value {
        let mut value = serde_json::json!({
            "code": self.code,
            "message": self.message,
            "retryable": self.retryable,
            "next": self.next,
        });
        if let Some(details) = &self.details {
            value["details"] = details.clone();
        }
        value
    }

    /// Wrap a typed handler error from the runtime.
    pub fn from_api(error: ApiError) -> Self {
        Self::from(ErrorBody::from(error))
    }
}

impl From<ApiError> for CliError {
    fn from(error: ApiError) -> Self {
        Self::from_api(error)
    }
}

impl From<ErrorBody> for CliError {
    fn from(body: ErrorBody) -> Self {
        let mut error = Self::new(body.code, body.message);
        error.next = body.next;
        error.details = body.details;
        // K14: retryable comes from the code only.
        error.retryable = body.code.retryable();
        error
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_codes_are_preserved_and_exit_79() {
        let error = CliError::from_wire(&serde_json::json!({
            "code": "SYSEMBLE_FROM_THE_FUTURE",
            "message": "newer runtime",
            "retryable": true,
            "next": "upgrade"
        }))
        .unwrap();
        assert_eq!(error.code_str(), "SYSEMBLE_FROM_THE_FUTURE");
        assert_eq!(error.exit_code(), 79);
        assert!(!error.is_retryable());
        assert_eq!(error.error_value()["code"], "SYSEMBLE_FROM_THE_FUTURE");
    }

    #[test]
    fn details_are_passed_through_and_absent_when_not_given() {
        let held = CliError::from_wire(&serde_json::json!({
            "code": "SYSEMBLE_APPROVAL_REQUIRED",
            "message": "this needs the user's approval first",
            "retryable": false,
            "next": "sysemble job wait j1",
            "details": {"job": "j1", "gate": "network"}
        }))
        .unwrap();
        assert_eq!(
            held.error_value()["details"],
            serde_json::json!({"job": "j1", "gate": "network"})
        );
        let plain = CliError::from_wire(&serde_json::json!({
            "code": "SYSEMBLE_NOT_FOUND",
            "message": "missing",
            "retryable": false,
            "next": null
        }))
        .unwrap();
        assert!(plain.error_value().get("details").is_none());
        let from_body = CliError::from(ErrorBody {
            code: ErrorCode::SysembleApprovalRequired,
            message: "held".into(),
            retryable: false,
            next: None,
            details: Some(serde_json::json!({"job": "j2", "gate": "rm"})),
        });
        assert_eq!(from_body.error_value()["details"]["gate"], "rm");
    }

    #[test]
    fn known_codes_ignore_wire_retryable() {
        let error = CliError::from_wire(&serde_json::json!({
            "code": "SYSEMBLE_NOT_FOUND",
            "message": "missing",
            "retryable": true,
            "next": null
        }))
        .unwrap();
        assert_eq!(error.code(), ErrorCode::SysembleNotFound);
        assert!(!error.is_retryable());
        assert_eq!(error.exit_code(), 68);
    }
}
