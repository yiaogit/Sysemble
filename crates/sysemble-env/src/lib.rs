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
//! - [`keys`] manages the SSH key pair and `known_hosts`;
//! - [`launcher`] finds the detached `sysemble-vm` helper;
//! - [`process`] and [`network`] provide the small host primitives shared with
//!   the runtime.
//!
//! The direct `env up/status/down` manager and its state/exec types were
//! removed in the K10 switch; the runtime owns those operations now.

mod envfile;
mod error;
mod image;
mod keys;
mod launcher;
mod network;
mod process;

pub use envfile::{
    env_codes, is_env_name, is_image_path, is_image_ref, load, load_and_validate, EnvFile,
    LoadedEnv, Repo, Resources, Ssh,
};
pub use error::{render_diagnostics, EnvError};
pub use image::{
    default_engine_vm_root, load_image_dir, resolve_image, resolve_ref, ImageDev, ImageDevSsh,
    ImageDisk, ImageManifest, ImageRequest, ImageSource, ResolvedImage, DEFAULT_IMAGE,
    MANIFEST_FILE, REQUIRED_IMAGE_FILES,
};
pub use keys::{
    ensure_keypair, find_ssh_keygen, known_hosts_line, public_key_text, write_known_hosts, KeyPair,
};
pub use launcher::{
    find_helper, helper_missing_message, resolve_helper, LaunchSpec, Launched, Launcher,
    RealLauncher,
};
pub use network::{
    default_guest_network, guest_network, guest_network_from_ifconfig, validate_guest_ip, Ipv4Cidr,
    DEFAULT_GUEST_NETWORK,
};
pub use process::{
    alive, command_line, current_pid, force_stop, gid, terminate, uid, wait_gone, ProcessTable,
    RealProcesses,
};

/// The `env.yaml` format version implemented by this crate.
pub const ENV_API_VERSION: &str = envfile::ENV_API_VERSION;

/// Crate version, wired to `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
