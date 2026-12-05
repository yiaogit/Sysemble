//! Target-driver failures and the one-line JSON reply.

use serde_json::{json, Value};

use crate::exit;

/// A failure from the target driver. `code` is the string from 0008 section
/// 4.1; `stderr_tail` and `sent` are the two optional extra fields.
#[derive(Debug)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    pub stderr_tail: Option<Vec<String>>,
    pub sent: Option<usize>,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Failure {
        Failure {
            code,
            message: flatten(message.into()),
            stderr_tail: None,
            sent: None,
        }
    }

    pub fn usage(message: impl Into<String>) -> Failure {
        Failure::new("usage", message)
    }

    pub fn invalid(message: impl Into<String>) -> Failure {
        Failure::new("invalid", message)
    }

    pub fn not_found(message: impl Into<String>) -> Failure {
        Failure::new("not_found", message)
    }

    pub fn not_running(message: impl Into<String>) -> Failure {
        Failure::new("not_running", message)
    }

    pub fn running(message: impl Into<String>) -> Failure {
        Failure::new("running", message)
    }

    pub fn not_ready(message: impl Into<String>) -> Failure {
        Failure::new("not_ready", message)
    }

    pub fn unsupported(message: impl Into<String>) -> Failure {
        Failure::new("unsupported", message)
    }

    pub fn busy(message: impl Into<String>) -> Failure {
        Failure::new("busy", message)
    }

    pub fn unreachable(message: impl Into<String>) -> Failure {
        Failure::new("unreachable", message)
    }

    pub fn refused(message: impl Into<String>) -> Failure {
        Failure::new("refused", message)
    }

    pub fn no_space(message: impl Into<String>) -> Failure {
        Failure::new("no_space", message)
    }

    pub fn mismatch(message: impl Into<String>) -> Failure {
        Failure::new("mismatch", message)
    }

    pub fn start_failed(message: impl Into<String>, tail: Vec<String>) -> Failure {
        Failure {
            code: "start_failed",
            message: flatten(message.into()),
            stderr_tail: Some(tail),
            sent: None,
        }
    }

    pub fn internal(message: impl Into<String>) -> Failure {
        Failure::new("internal", message)
    }

    pub fn with_sent(mut self, sent: usize) -> Failure {
        self.sent = Some(sent);
        self
    }

    pub fn exit_code(&self) -> u8 {
        match self.code {
            "usage" => exit::TARGET_USAGE,
            "invalid" => exit::TARGET_INVALID,
            "not_found" => exit::TARGET_NOT_FOUND,
            "not_running" => exit::TARGET_NOT_RUNNING,
            "running" => exit::TARGET_RUNNING,
            "not_ready" => exit::TARGET_NOT_READY,
            "unsupported" => exit::TARGET_UNSUPPORTED,
            "busy" => exit::TARGET_BUSY,
            "timeout" => exit::TARGET_TIMEOUT,
            "start_failed" => exit::TARGET_START_FAILED,
            "unreachable" => exit::TARGET_UNREACHABLE,
            "refused" => exit::TARGET_REFUSED,
            "no_space" => exit::TARGET_NO_SPACE,
            "mismatch" => exit::TARGET_MISMATCH,
            "internal" => exit::TARGET_INTERNAL,
            _ => exit::TARGET_INTERNAL,
        }
    }

    pub fn to_json(&self) -> Value {
        let mut error = serde_json::Map::new();
        error.insert("code".to_string(), Value::String(self.code.to_string()));
        error.insert("message".to_string(), Value::String(self.message.clone()));
        if let Some(tail) = &self.stderr_tail {
            error.insert(
                "stderr_tail".to_string(),
                Value::Array(tail.iter().cloned().map(Value::String).collect()),
            );
        }
        if let Some(sent) = self.sent {
            error.insert("sent".to_string(), json!(sent));
        }
        json!({"error": Value::Object(error)})
    }
}

/// One-line success output. Serialization cannot fail for the values used by
/// the target commands, but if it does the caller still gets one JSON line.
pub fn print_success(value: &Value) -> u8 {
    match serde_json::to_string(value) {
        Ok(line) if line.len() <= 65_536 => {
            println!("{line}");
            exit::OK
        }
        Ok(_) => print_failure(&Failure::internal(
            "the reply would exceed the 64 KiB standard-output limit",
        )),
        Err(error) => print_failure(&Failure::internal(format!(
            "cannot encode the reply as JSON: {error}"
        ))),
    }
}

pub fn print_failure(failure: &Failure) -> u8 {
    let value = failure.to_json();
    match serde_json::to_string(&value) {
        Ok(line) => println!("{line}"),
        Err(_) => {
            // The static fallback is always representable.
            println!("{{\"error\":{{\"code\":\"internal\",\"message\":\"cannot encode the error as JSON\"}}}}");
        }
    }
    failure.exit_code()
}

/// Messages are one line and at most 2000 characters (0008 section 4.1).
fn flatten(text: String) -> String {
    text.chars()
        .take(2000)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}
