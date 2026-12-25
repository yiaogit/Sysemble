//! A failure and the exit code it stands for. The codes are the macOS helper's:
//! 1 guest or unexpected failure, 2 usage, 3 image, path or a missing host
//! capability, 4 the machine could not start or did not get ready.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperError {
    pub code: i32,
    pub message: String,
}

impl HelperError {
    pub fn guest(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: message.into(),
        }
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }

    pub fn paths(message: impl Into<String>) -> Self {
        Self {
            code: 3,
            message: message.into(),
        }
    }

    /// Something this host lacks: `/dev/kvm`, a program, a feature.
    pub fn environment(message: impl Into<String>) -> Self {
        Self {
            code: 3,
            message: message.into(),
        }
    }

    pub fn vm(message: impl Into<String>) -> Self {
        Self {
            code: 4,
            message: message.into(),
        }
    }
}

impl fmt::Display for HelperError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for HelperError {}
