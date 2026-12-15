//! Stable error codes and the error object carried in a reply.
//!
//! The table is copied verbatim from design 0005 §4.5, plus the
//! `SYSEMBLE_NOT_READY` code added by contract K3 (retryable, exit code 65).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::PROTOCOL_VERSION;

/// One stable error code. The string form is the wire value; it never changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    /// The request parameters are malformed or contradictory (0005 §4.5).
    SysembleInvalidArgument,
    /// The app is not running and could not be started.
    SysembleAppNotRunning,
    /// A human has taken control; agents are hard-stopped.
    SysembleUserInControl,
    /// A human approval is required before the request may run.
    SysembleApprovalRequired,
    /// A human denied the request.
    SysembleApprovalDenied,
    /// The workspace, target, job or checkpoint does not exist.
    SysembleNotFound,
    /// A count or memory budget would be exceeded.
    SysembleBudgetExceeded,
    /// A bounded wait expired.
    SysembleTimeout,
    /// The host cannot satisfy the request.
    SysembleHostUnsupported,
    /// The virtual machine did not respond.
    SysembleGuestUnreachable,
    /// Client and runtime speak different protocol versions.
    SysembleVersionMismatch,
    /// A digest of an image, checkpoint or evidence does not match.
    SysembleIntegrity,
    /// The object is busy with another operation.
    SysembleBusy,
    /// The object is protected: it may not be modified, or — an archived
    /// workspace — not be used this way at all.
    SysembleProtected,
    /// An error in Sysemble itself.
    SysembleInternal,
    /// The runtime has not finished restoring its inventory (contract K3).
    ///
    /// Only the runtime's readiness gate answers with this. The command line
    /// treats it as "wait and ask again", so using it for a condition of one
    /// workspace hides that condition behind a wait and a message about the
    /// runtime.
    SysembleNotReady,
    /// A job was cancelled or interrupted (contract K16).
    SysembleCancelled,
    /// The target under test is not running (M2 contract L5).
    SysembleTargetExited,
}

impl ErrorCode {
    /// Every code, in table order.
    pub const ALL: [ErrorCode; 18] = [
        ErrorCode::SysembleInvalidArgument,
        ErrorCode::SysembleAppNotRunning,
        ErrorCode::SysembleUserInControl,
        ErrorCode::SysembleApprovalRequired,
        ErrorCode::SysembleApprovalDenied,
        ErrorCode::SysembleNotFound,
        ErrorCode::SysembleBudgetExceeded,
        ErrorCode::SysembleTimeout,
        ErrorCode::SysembleHostUnsupported,
        ErrorCode::SysembleGuestUnreachable,
        ErrorCode::SysembleVersionMismatch,
        ErrorCode::SysembleIntegrity,
        ErrorCode::SysembleBusy,
        ErrorCode::SysembleProtected,
        ErrorCode::SysembleInternal,
        ErrorCode::SysembleNotReady,
        ErrorCode::SysembleCancelled,
        ErrorCode::SysembleTargetExited,
    ];

    /// Wire string, identical to the table's first column.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::SysembleInvalidArgument => "SYSEMBLE_INVALID_ARGUMENT",
            ErrorCode::SysembleAppNotRunning => "SYSEMBLE_APP_NOT_RUNNING",
            ErrorCode::SysembleUserInControl => "SYSEMBLE_USER_IN_CONTROL",
            ErrorCode::SysembleApprovalRequired => "SYSEMBLE_APPROVAL_REQUIRED",
            ErrorCode::SysembleApprovalDenied => "SYSEMBLE_APPROVAL_DENIED",
            ErrorCode::SysembleNotFound => "SYSEMBLE_NOT_FOUND",
            ErrorCode::SysembleBudgetExceeded => "SYSEMBLE_BUDGET_EXCEEDED",
            ErrorCode::SysembleTimeout => "SYSEMBLE_TIMEOUT",
            ErrorCode::SysembleHostUnsupported => "SYSEMBLE_HOST_UNSUPPORTED",
            ErrorCode::SysembleGuestUnreachable => "SYSEMBLE_GUEST_UNREACHABLE",
            ErrorCode::SysembleVersionMismatch => "SYSEMBLE_VERSION_MISMATCH",
            ErrorCode::SysembleIntegrity => "SYSEMBLE_INTEGRITY",
            ErrorCode::SysembleBusy => "SYSEMBLE_BUSY",
            ErrorCode::SysembleProtected => "SYSEMBLE_PROTECTED",
            ErrorCode::SysembleInternal => "SYSEMBLE_INTERNAL",
            ErrorCode::SysembleNotReady => "SYSEMBLE_NOT_READY",
            ErrorCode::SysembleCancelled => "SYSEMBLE_CANCELLED",
            ErrorCode::SysembleTargetExited => "SYSEMBLE_TARGET_EXITED",
        }
    }

    /// Whether retrying the same request can succeed later (0005 §4.5).
    pub fn retryable(self) -> bool {
        matches!(
            self,
            ErrorCode::SysembleAppNotRunning
                | ErrorCode::SysembleTimeout
                | ErrorCode::SysembleGuestUnreachable
                | ErrorCode::SysembleBusy
                | ErrorCode::SysembleNotReady
        )
    }

    /// Process exit code used by the command line (0005 §4.5, K3).
    pub fn exit_code(self) -> u8 {
        match self {
            ErrorCode::SysembleInvalidArgument => 64,
            ErrorCode::SysembleAppNotRunning => 65,
            ErrorCode::SysembleUserInControl => 66,
            ErrorCode::SysembleApprovalRequired | ErrorCode::SysembleApprovalDenied => 67,
            ErrorCode::SysembleNotFound => 68,
            ErrorCode::SysembleBudgetExceeded => 69,
            ErrorCode::SysembleTimeout => 70,
            ErrorCode::SysembleHostUnsupported => 71,
            ErrorCode::SysembleGuestUnreachable => 72,
            ErrorCode::SysembleVersionMismatch => 73,
            ErrorCode::SysembleIntegrity => 74,
            ErrorCode::SysembleBusy => 75,
            ErrorCode::SysembleProtected => 76,
            ErrorCode::SysembleInternal => 79,
            ErrorCode::SysembleNotReady => 65,
            ErrorCode::SysembleCancelled => 77,
            ErrorCode::SysembleTargetExited => 78,
        }
    }

    /// Short human description in `lang`, as the guide and the help show it.
    pub fn description_in(self, lang: crate::i18n::Lang) -> &'static str {
        crate::i18n::tr(lang, self.description())
    }

    /// Short human description in the source language (Chinese); the key of
    /// its translations.
    pub fn description(self) -> &'static str {
        match self {
            ErrorCode::SysembleInvalidArgument => "参数不对",
            ErrorCode::SysembleAppNotRunning => "App 没运行且拉不起来",
            ErrorCode::SysembleUserInControl => "用户已接管（硬停）",
            ErrorCode::SysembleApprovalRequired => "需要人批准",
            ErrorCode::SysembleApprovalDenied => "人拒绝了请求",
            ErrorCode::SysembleNotFound => "工位、被测机、任务或检查点不存在",
            ErrorCode::SysembleBudgetExceeded => "超过数量或内存预算",
            ErrorCode::SysembleTimeout => "等待超时",
            ErrorCode::SysembleHostUnsupported => "宿主条件不满足",
            ErrorCode::SysembleGuestUnreachable => "虚拟机没响应",
            ErrorCode::SysembleVersionMismatch => "命令行与 App 的协议版本不配",
            ErrorCode::SysembleIntegrity => "镜像、检查点或证据的摘要对不上",
            ErrorCode::SysembleBusy => "对象正在做别的事",
            ErrorCode::SysembleProtected => "对象受保护，不能这样改动或使用",
            ErrorCode::SysembleInternal => "工具自己的错误",
            ErrorCode::SysembleNotReady => "运行时还没就绪（恢复清单未完成）",
            ErrorCode::SysembleCancelled => "任务被取消或因运行时重启而中断",
            ErrorCode::SysembleTargetExited => "被测机没有在运行",
        }
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The `error` object of a reply (contract K3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
    /// What the caller should do next. Always present on the wire; `null` when
    /// there is nothing useful to say. `SYSEMBLE_VERSION_MISMATCH` must put
    /// both protocol versions here (contract K3).
    pub next: Option<String>,
    /// Structured facts about the error (M4 contract Q13); absent when there
    /// are none. `SYSEMBLE_APPROVAL_REQUIRED` carries `{job, gate}` here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
    pub details: Option<serde_json::Value>,
}

impl ErrorBody {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: code.retryable(),
            next: None,
            details: None,
        }
    }

    pub fn with_next(mut self, next: impl Into<String>) -> Self {
        self.next = Some(next.into());
        self
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }
}

/// A typed handler failure. Converted to [`ErrorBody`] at the wire boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    pub next: Option<String>,
    /// See [`ErrorBody::details`].
    pub details: Option<serde_json::Value>,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            next: None,
            details: None,
        }
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::SysembleInvalidArgument, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::SysembleInternal, message)
    }

    pub fn with_next(mut self, next: impl Into<String>) -> Self {
        self.next = Some(next.into());
        self
    }

    pub fn into_body(self) -> ErrorBody {
        ErrorBody {
            code: self.code,
            message: self.message,
            retryable: self.code.retryable(),
            next: self.next,
            details: self.details,
        }
    }
}

impl From<ApiError> for ErrorBody {
    fn from(error: ApiError) -> Self {
        error.into_body()
    }
}

impl From<ErrorBody> for ApiError {
    fn from(body: ErrorBody) -> Self {
        Self {
            code: body.code,
            message: body.message,
            next: body.next,
            details: body.details,
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

/// `SYSEMBLE_VERSION_MISMATCH` with both versions in `next` (contract K3).
pub fn version_mismatch(client_version: &str) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleVersionMismatch,
        format!(
            "protocol version mismatch: request speaks v{client_version}, this runtime speaks v{}",
            PROTOCOL_VERSION
        ),
    )
    .with_next(format!(
        "client protocol v{client_version}; runtime protocol v{PROTOCOL_VERSION}. \
         Install the command line and the app from the same Sysemble release."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_codes_have_unique_names() {
        let mut names: Vec<&str> = ErrorCode::ALL.iter().map(|c| c.as_str()).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }
}
