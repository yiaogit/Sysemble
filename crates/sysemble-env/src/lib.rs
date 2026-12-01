//! Environment runtime for Sysemble (P2-a2).
//!
//! This crate owns the two P2 contracts around a development environment:
//!
//! - [`envfile`] parses and validates `env.yaml` (`spec/env.schema.json`);
//! - [`image`] resolves the dev image (`--image-dir` > `env.yaml` `image` >
//!   built-in default);
//! - [`network`] validates the IPv4 address the guest reports;
//! - [`state`] defines the per-environment state directory, records, atomic
//!   writes, and the up/down lock;
//! - [`keys`] manages the environment SSH key pair and `known_hosts`;
//! - [`exec`] defines [`ExecBackend`] and ships [`SshExecBackend`];
//! - [`launcher`] finds and starts the detached `sysemble-vm` helper;
//! - [`manager`] orchestrates `env up` / `env status` / `env down`.
//!
//! Nothing in this crate boots a VM by itself: the lifecycle is delegated to the
//! macOS helper, and every dependency is injectable so the orchestration is
//! unit-tested with fakes.

mod envfile;
mod error;
mod exec;
mod image;
mod keys;
mod launcher;
mod manager;
mod network;
mod process;
mod state;

pub use envfile::{
    env_codes, is_env_name, is_image_path, is_image_ref, load, load_and_validate, EnvFile,
    LoadedEnv, Repo, Resources, Ssh,
};
pub use error::{render_diagnostics, EnvError};
pub use exec::{
    is_env_name as is_exec_env_name, remote_command, shell_quote, ssh_argv, validate_env_name,
    ExecBackend, ExecRequest, ExecResult, Health, SshExecBackend, REMOTE_KILL_AFTER_SECS,
};
pub use image::{
    default_engine_vm_root, engine_vm_root_from_env, load_image_dir, resolve_image, resolve_ref,
    ImageDev, ImageDevSsh, ImageDisk, ImageManifest, ImageRequest, ImageSource, ResolvedImage,
    DEFAULT_IMAGE, MANIFEST_FILE, REQUIRED_IMAGE_FILES,
};
pub use keys::{
    ensure_keypair, find_ssh_keygen, known_hosts_line, public_key_text, write_known_hosts, KeyPair,
};
pub use launcher::{
    find_helper, helper_missing_message, resolve_helper, LaunchSpec, Launched, Launcher,
    RealLauncher,
};
pub use manager::{is_valid_mac, ssh_command, BackendFactory, Manager, ManagerConfig, UpOutcome};
pub use network::{
    default_guest_network, guest_network, guest_network_from_ifconfig, validate_guest_ip, Ipv4Cidr,
    DEFAULT_GUEST_NETWORK,
};
pub use process::{
    alive, command_line, current_pid, force_stop, gid, terminate, uid, wait_gone, ProcessTable,
    RealProcesses,
};
pub use state::{
    default_envs_root, envs_root, envs_root_from_override, list_env_names, read_helper_state,
    read_json, read_json_optional, read_record, sha256_file, sha256_hex, write_bytes_atomic,
    write_json_atomic, BaseRecord, EnvPaths, EnvRecord, HelperState, Lock, RepoRecord, SshRecord,
};

/// The `env.yaml` format version implemented by this crate.
pub const ENV_API_VERSION: &str = envfile::ENV_API_VERSION;

/// Crate version, wired to `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
