//! Errors produced by the environment runtime.
//!
//! Every variant maps to one of the CLI exit codes frozen for P2-a:
//!
//! - `2` usage,
//! - `1` spec/env error or runtime failure,
//! - `3` the requested environment is not running (`env status`),
//! - `4` a wait timed out (`env up` readiness, exec deadlines).

use std::path::PathBuf;

use sysemble_core::Diagnostic;
use thiserror::Error;

/// Render diagnostics exactly like the CLI's `error[code] /path: message`.
pub fn render_diagnostics(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| {
            format!(
                "{}[{}] {}: {}",
                diagnostic.severity.as_str(),
                diagnostic.code,
                diagnostic.path,
                diagnostic.message
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A failure from the environment layer.
#[derive(Debug, Error)]
pub enum EnvError {
    /// The command line is contradictory or incomplete (exit 2).
    #[error("{message}")]
    Usage { message: String },

    /// `env.yaml` (or the buildspec it references) has validation errors
    /// (exit 1). The diagnostics are carried along for structured output.
    #[error("{message}")]
    Validation {
        message: String,
        diagnostics: Vec<Diagnostic>,
    },

    /// A file could not be read or written (exit 1).
    #[error("cannot access `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// A YAML document could not be parsed (exit 1).
    #[error("cannot parse `{path}`: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_yaml::Error,
    },

    /// A generic contract failure (exit 1).
    #[error("{message}")]
    Spec { message: String },

    /// Image discovery or manifest validation failed (exit 1).
    #[error("{message}")]
    Image { message: String },

    /// The host, platform, or feature cannot satisfy the request (exit 1).
    #[error("{message}")]
    Unsupported { message: String },

    /// The environment state directory, lock, or record is unusable (exit 1).
    #[error("{message}")]
    State { message: String },

    /// The VM helper could not be found, launched, or reported a bad state
    /// (exit 1).
    #[error("{message}")]
    Helper { message: String },

    /// The VM or the guest failed after it started (exit 1).
    #[error("{message}")]
    Runtime { message: String },

    /// The SSH transport itself failed (exit 1). A remote non-zero exit is a
    /// successful [`crate::ExecResult`], not this error.
    #[error("{message}")]
    Ssh { message: String },

    /// A bounded wait expired (exit 4).
    #[error("timed out after {seconds}s: {message}")]
    Timeout { seconds: u64, message: String },

    /// `env status` found the environment stopped or stale (exit 3).
    #[error("environment `{name}` is not running (state: {state})")]
    NotRunning { name: String, state: String },

    /// No environment with that name exists (exit 1).
    #[error("{message}")]
    NotFound { message: String },
}

impl EnvError {
    pub fn usage(message: impl Into<String>) -> Self {
        EnvError::Usage {
            message: message.into(),
        }
    }

    pub fn spec(message: impl Into<String>) -> Self {
        EnvError::Spec {
            message: message.into(),
        }
    }

    pub fn image(message: impl Into<String>) -> Self {
        EnvError::Image {
            message: message.into(),
        }
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        EnvError::Unsupported {
            message: message.into(),
        }
    }

    pub fn state(message: impl Into<String>) -> Self {
        EnvError::State {
            message: message.into(),
        }
    }

    pub fn helper(message: impl Into<String>) -> Self {
        EnvError::Helper {
            message: message.into(),
        }
    }

    pub fn runtime(message: impl Into<String>) -> Self {
        EnvError::Runtime {
            message: message.into(),
        }
    }

    pub fn ssh(message: impl Into<String>) -> Self {
        EnvError::Ssh {
            message: message.into(),
        }
    }

    pub fn timeout(seconds: u64, message: impl Into<String>) -> Self {
        EnvError::Timeout {
            seconds,
            message: message.into(),
        }
    }

    pub fn validation(diagnostics: Vec<Diagnostic>) -> Self {
        let message = render_diagnostics(&diagnostics);
        EnvError::Validation {
            message,
            diagnostics,
        }
    }

    /// The exit code frozen by the P2-a contract.
    pub fn exit_code(&self) -> u8 {
        match self {
            EnvError::Usage { .. } => 2,
            EnvError::Timeout { .. } => 4,
            EnvError::NotRunning { .. } => 3,
            _ => 1,
        }
    }

    /// Validation diagnostics, for `--json` output.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        match self {
            EnvError::Validation { diagnostics, .. } => diagnostics,
            _ => &[],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_errors_to_the_frozen_exit_codes() {
        assert_eq!(EnvError::usage("x").exit_code(), 2);
        assert_eq!(EnvError::timeout(5, "x").exit_code(), 4);
        assert_eq!(
            EnvError::NotRunning {
                name: "dev".into(),
                state: "stopped".into()
            }
            .exit_code(),
            3
        );
        assert_eq!(EnvError::spec("x").exit_code(), 1);
        assert_eq!(EnvError::image("x").exit_code(), 1);
        assert_eq!(EnvError::state("x").exit_code(), 1);
        assert_eq!(EnvError::helper("x").exit_code(), 1);
        assert_eq!(EnvError::runtime("x").exit_code(), 1);
        assert_eq!(EnvError::ssh("x").exit_code(), 1);
    }

    #[test]
    fn renders_validation_diagnostics() {
        let diagnostics = vec![
            Diagnostic::error("env.name.invalid", "/name", "bad name"),
            Diagnostic::warning("env.disk", "/resources/disk_gb", "note"),
        ];
        let error = EnvError::validation(diagnostics.clone());
        assert_eq!(error.exit_code(), 1);
        assert_eq!(error.diagnostics().len(), 2);
        let message = error.to_string();
        assert!(message.contains("error[env.name.invalid] /name: bad name"));
        assert!(message.contains("warning[env.disk] /resources/disk_gb: note"));
    }
}
