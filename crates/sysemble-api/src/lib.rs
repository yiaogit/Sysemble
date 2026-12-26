//! Sysemble's local interface definition, shared by the command line client
//! and the runtime kernel.
//!
//! The Rust types in this crate are the single source of truth (design 0005
//! §4.3). From them we derive:
//!
//! - the wire envelope and reply frames ([`envelope`]),
//! - the stable error-code table ([`error`]),
//! - every method's typed request and result ([`methods`]),
//! - the method registry ([`registry`]),
//! - `spec/api/v1.json` ([`export`]),
//! - the Markdown skill guide ([`guide`]),
//! - the language of what people and agents read ([`i18n`]).
//!
//! The crate deliberately contains no socket, filesystem or process code. It
//! is safe to use from the thin command-line client, the runtime, the test
//! host and the build scripts.

pub mod base64;
pub mod envelope;
pub mod error;
pub mod export;
pub mod guide;
pub mod i18n;
pub mod methods;
pub mod registry;
pub mod validate;

pub use base64::{base64_decode, base64_encode, Base64Error};
pub use envelope::{
    Actor, Client, ErrorFrame, EventFrame, EventKind, ReplyFrame, Request, ResultFrame,
};
pub use error::{ApiError, ErrorBody, ErrorCode};
pub use i18n::Lang;
pub use methods::*;
pub use registry::{find, possible_errors, MethodSpec, METHODS};

/// Wire protocol version carried in the request's `v` field (design 0005 §4.2).
pub const PROTOCOL_VERSION: u32 = 11;

/// Crate version. The runtime, the test host and the command line all live in
/// the same app bundle and report this value through `hello`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What a sentence calls the machine the runtime runs on.
pub const THIS_COMPUTER: &str = if cfg!(target_os = "macos") {
    "this Mac"
} else {
    "this computer"
};

/// Maximum size of one event's `data` string, in bytes (contract K3).
pub const EVENT_DATA_MAX_BYTES: usize = 64 * 1024;

/// Maximum size of one request line, in bytes. The contract only requires a
/// bound; 1 MiB is far above every defined request and still protects the
/// runtime from an unbounded line.
pub const REQUEST_LINE_MAX_BYTES: usize = 1024 * 1024;

/// Pattern used by every workspace name (`0005` §5, `M1-contract` K2).
pub const ENV_NAME_PATTERN: &str = "^[a-z][a-z0-9-]{0,31}$";

/// Pattern used by environment-variable keys accepted by `env.exec` (K7).
pub const ENV_VAR_PATTERN: &str = "^[A-Za-z_][A-Za-z0-9_]*$";

/// Whether `name` satisfies [`ENV_NAME_PATTERN`].
pub fn is_env_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 32 {
        return false;
    }
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// Whether `key` satisfies [`ENV_VAR_PATTERN`].
pub fn is_env_var_name(key: &str) -> bool {
    let bytes = key.as_bytes();
    let Some(first) = bytes.first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || *first == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_name_pattern_accepts_and_rejects() {
        assert!(is_env_name("dev"));
        assert!(is_env_name("dev-2"));
        assert!(is_env_name("a"));
        assert!(!is_env_name(""));
        assert!(!is_env_name("Dev"));
        assert!(!is_env_name("2dev"));
        assert!(!is_env_name("dev_2"));
        assert!(!is_env_name(&"a".repeat(33)));
    }

    #[test]
    fn env_var_pattern_accepts_and_rejects() {
        assert!(is_env_var_name("PATH"));
        assert!(is_env_var_name("_x1"));
        assert!(!is_env_var_name(""));
        assert!(!is_env_var_name("1BAD"));
        assert!(!is_env_var_name("A-B"));
    }
}
