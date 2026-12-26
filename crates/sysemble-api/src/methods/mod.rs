//! Typed request and result structures for every method in contract K4.
//!
//! Each method lives in a small module. Parameter structs have
//! `deny_unknown_fields`, so an unknown field is reported instead of ignored.
//! Nothing here knows about `clap`, `--` or `KEY=VALUE`: the command-line
//! client maps its own syntax onto these types.

mod approval;
mod audit;
mod audit_judge;
mod baseline;
mod bisect;
mod check;
mod check_probe;
#[cfg(test)]
mod check_v2_tests;
mod credential;
mod env;
mod evidence;
mod evidence_out;
mod forward;
mod history;
mod install;
mod inventory;
mod job;
mod net;
mod nodes;
mod portable;
mod review;
mod suspend;
mod system;
mod target;

mod claim;

pub use approval::*;
pub use audit::*;
pub use audit_judge::*;
pub use baseline::*;
pub use bisect::*;
pub use check::*;
pub use check_probe::*;
pub use credential::*;
pub use env::*;
pub use evidence::*;
pub use evidence_out::*;
pub use forward::*;
pub use history::*;
pub use install::*;
pub use inventory::*;
pub use job::*;
pub use net::*;
pub use nodes::*;
pub use portable::*;
pub use review::*;
pub use suspend::*;
pub use system::*;
pub use target::*;

pub use claim::*;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};

/// A method's request type. Implementations also provide the examples used by
/// the dispatch test and the defaults shown in the exported schema and guide.
pub trait MethodParams: Serialize + DeserializeOwned + JsonSchema {
    /// A small, valid params object. Used by the registry-wide dispatch test
    /// and by documentation tooling.
    fn example() -> Value;

    /// Fields that have a documented default, as a params object. Injected as
    /// `default` into the exported parameter schema.
    fn defaults() -> Value {
        json!({})
    }

    /// Checks that cannot be expressed by the generated schema (for example a
    /// pattern on a map's keys). Paths are `/params/...`.
    fn semantic_checks(_params: &Value) -> Vec<String> {
        Vec::new()
    }
}

/// A workspace's control state (`ownership.json`, contract K2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    /// The agent owns the workspace.
    Agent,
    /// The human has taken over; agents are hard-stopped.
    User,
    /// The agent handed control to the human.
    AgentToUser,
}

/// Workspace state machine (design 0005 §3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EnvState {
    Creating,
    Starting,
    Ready,
    Stopping,
    Stopped,
    Failed,
    Checkpointing,
    /// Removed, but its checkpoints are kept because something still refers
    /// to them (contract L12). It has no live disk, takes no budget and can
    /// never be started again; `env.list` shows it only with `all`.
    Archived,
}

impl EnvState {
    /// The spelling used on the wire and in `workspace.json`.
    pub fn as_str(self) -> &'static str {
        match self {
            EnvState::Creating => "creating",
            EnvState::Starting => "starting",
            EnvState::Ready => "ready",
            EnvState::Stopping => "stopping",
            EnvState::Stopped => "stopped",
            EnvState::Failed => "failed",
            EnvState::Checkpointing => "checkpointing",
            EnvState::Archived => "archived",
        }
    }
}

/// Repository sharing mode (design 0005 §6.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RepoMode {
    #[default]
    Rw,
    Ro,
    None,
}

/// Network mode (design 0005 §6.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NetworkMode {
    #[default]
    On,
    Off,
}

/// Credential sharing mode. M1 fixes this to `none` (contract K2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CredentialsMode {
    #[default]
    None,
}

/// The three channels of a workspace (design 0005 §6.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Channels {
    pub repo: RepoMode,
    pub network: NetworkMode,
    pub credentials: CredentialsMode,
}

/// Repository share as reported in `workspace.json` (contract K2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RepoStatus {
    /// Host path.
    pub host: String,
    /// Guest mount point.
    pub guest: String,
    /// Access mode.
    pub access: RepoMode,
    /// Host uid used for the share.
    pub host_uid: u32,
    /// Host gid used for the share.
    pub host_gid: u32,
}

/// SSH access information (M0 `env.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SshAccess {
    pub host: String,
    pub port: u16,
    pub user: String,
    /// Host path of the private key.
    pub key: String,
    /// Host path of `known_hosts`.
    pub known_hosts: String,
    /// Ready-to-run `ssh` command.
    pub command: String,
}

/// The base image a workspace disk was cloned from (M0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BaseImageRef {
    /// Manifest reference, e.g. `sysemble-vm:0.3.0`.
    #[serde(rename = "ref")]
    pub image_ref: String,
    /// SHA-256 of the base disk.
    pub disk_sha256: String,
}

/// Fields of the helper-written `state.json` (contract K2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelperStatus {
    pub state: String,
    pub pid: i32,
    pub boot_id: String,
    pub ready: bool,
    pub paused: bool,
    pub stop_reason: Option<String>,
    pub shutdown_graceful: Option<bool>,
    pub shutdown_ms: Option<u64>,
}
