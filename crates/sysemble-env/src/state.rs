//! State directory layout, records, atomic writes, and the per-env lock.
//!
//! Layout (one directory per environment):
//!
//! ```text
//! <root>/<name>/
//!   env.json              EnvRecord (atomic write)
//!   lock                  concurrent up/down guard (O_EXCL)
//!   vm-disk.img           helper-owned APFS clone (kept after down)
//!   ssh/id_ed25519{,.pub} environment key pair
//!   known_hosts           `<guest_ip> <host public key>`
//!   control/              virtiofs to the guest at /run/sysemble
//!   state.json            helper-owned runtime state
//!   logs/serial.log       guest console
//!   logs/helper.log       helper stdout/stderr
//! ```

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::envfile::absolutize;
use crate::error::EnvError;
use crate::process;

/// Root of all environment state directories.
pub fn envs_root() -> PathBuf {
    envs_root_from_override(std::env::var_os("SYSEMBLE_ENVS_DIR").as_deref())
}

/// Testable form of [`envs_root`].
pub fn envs_root_from_override(value: Option<&OsStr>) -> PathBuf {
    match value {
        Some(value) if !value.is_empty() => absolutize(Path::new(value)),
        _ => default_envs_root(),
    }
}

/// Platform default: `~/Library/Application Support/Sysemble/envs` on macOS,
/// `$XDG_DATA_HOME/sysemble/envs` (or `~/.local/share/sysemble/envs`) elsewhere.
pub fn default_envs_root() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "macos") {
        home.join("Library")
            .join("Application Support")
            .join("Sysemble")
            .join("envs")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .map(|dir| dir.join("sysemble").join("envs"))
            .unwrap_or_else(|| {
                home.join(".local")
                    .join("share")
                    .join("sysemble")
                    .join("envs")
            })
    }
}

/// Paths inside one environment's state directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnvPaths {
    root: PathBuf,
    name: String,
}

impl EnvPaths {
    pub fn new(root: impl Into<PathBuf>, name: impl Into<String>) -> Self {
        Self {
            root: root.into(),
            name: name.into(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn dir(&self) -> PathBuf {
        self.root.join(&self.name)
    }

    pub fn env_json(&self) -> PathBuf {
        self.dir().join("env.json")
    }

    pub fn lock(&self) -> PathBuf {
        self.dir().join("lock")
    }

    pub fn disk(&self) -> PathBuf {
        self.dir().join("vm-disk.img")
    }

    pub fn ssh_dir(&self) -> PathBuf {
        self.dir().join("ssh")
    }

    pub fn private_key(&self) -> PathBuf {
        self.ssh_dir().join("id_ed25519")
    }

    pub fn public_key(&self) -> PathBuf {
        self.ssh_dir().join("id_ed25519.pub")
    }

    pub fn known_hosts(&self) -> PathBuf {
        self.dir().join("known_hosts")
    }

    pub fn control_dir(&self) -> PathBuf {
        self.dir().join("control")
    }

    pub fn state_json(&self) -> PathBuf {
        self.dir().join("state.json")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.dir().join("logs")
    }

    pub fn serial_log(&self) -> PathBuf {
        self.logs_dir().join("serial.log")
    }

    pub fn helper_log(&self) -> PathBuf {
        self.logs_dir().join("helper.log")
    }

    /// Create `dir`, `ssh/`, `control/`, and `logs/`.
    pub fn ensure_layout(&self) -> Result<(), EnvError> {
        for path in [
            self.dir(),
            self.ssh_dir(),
            self.control_dir(),
            self.logs_dir(),
        ] {
            std::fs::create_dir_all(&path).map_err(|source| EnvError::Io {
                path: path.clone(),
                source,
            })?;
        }
        Ok(())
    }

    /// Stable, human-readable id: `<name>-<6 lowercase hex>`.
    pub fn id(&self) -> String {
        let digest = sha256_hex(self.dir().to_string_lossy().as_bytes());
        format!("{}-{}", self.name, &digest[..6])
    }
}

/// The image generation the cloned disk was made from (M0-C6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseRecord {
    /// Manifest `ref`, e.g. `sysemble-vm:0.3.0`.
    #[serde(rename = "ref")]
    pub image_ref: String,
    /// Manifest `disk.sha256` of the base disk that was cloned.
    pub disk_sha256: String,
}

/// Repository share as reported in `env.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRecord {
    pub host: String,
    pub guest: String,
    pub access: String,
    pub host_uid: u32,
    pub host_gid: u32,
}

/// SSH access as reported in `env.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshRecord {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub key: String,
    pub known_hosts: String,
    pub command: String,
}

/// The persisted `env.json` record and the `--json` output shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvRecord {
    #[serde(rename = "apiVersion")]
    pub api_version: String,
    pub name: String,
    pub id: String,
    pub state: String,
    pub runtime: String,
    /// Buildspec path, `null` when `env.yaml` has no `spec`.
    pub spec: Option<String>,
    /// Buildspec SHA-256, `null` when `env.yaml` has no `spec`.
    pub spec_sha256: Option<String>,
    pub env_file: String,
    pub env_sha256: String,
    pub repo: RepoRecord,
    pub image: String,
    pub image_dir: String,
    /// Persisted locally-administered MAC (`02:xx:...`), reused by every boot.
    pub mac: String,
    /// Image generation that `vm-disk.img` was cloned from.
    pub base: BaseRecord,
    pub ssh: SshRecord,
    /// Helper process id; `null` after `down` or a failed boot.
    pub helper_pid: Option<i32>,
    /// Helper instance id from `state.json`, used to detect pid reuse (M0-C6/L2).
    #[serde(default)]
    pub boot_id: Option<String>,
    pub started_at: Option<String>,
    pub state_dir: String,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// The helper-written `state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperState {
    pub state: String,
    #[serde(default)]
    pub pid: i32,
    #[serde(default)]
    pub boot_id: String,
    #[serde(default)]
    pub guest_ip: String,
    #[serde(default)]
    pub ssh_port: u16,
    #[serde(default)]
    pub serial_log: String,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub error: Option<String>,
}

/// Hex SHA-256 of a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Hex SHA-256 of a file's contents.
pub fn sha256_file(path: &Path) -> Result<String, EnvError> {
    let bytes = std::fs::read(path).map_err(|source| EnvError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(sha256_hex(&bytes))
}

/// Atomically replace `path` with `bytes` (same-directory temp file + rename).
pub fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), EnvError> {
    let parent = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&parent).map_err(|source| EnvError::Io {
        path: parent.clone(),
        source,
    })?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "state".to_string());
    let temp = parent.join(format!(
        ".{file_name}.tmp-{}-{}",
        process::current_pid(),
        unique_suffix()
    ));

    let write = (|| -> std::io::Result<()> {
        let mut file = File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(source) = write {
        let _ = std::fs::remove_file(&temp);
        return Err(EnvError::Io { path: temp, source });
    }

    if let Err(source) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(EnvError::Io {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
}

fn unique_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Atomically write a value as pretty JSON.
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), EnvError> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|error| EnvError::State {
        message: format!("cannot encode JSON for `{}`: {error}", path.display()),
    })?;
    bytes.push(b'\n');
    write_bytes_atomic(path, &bytes)
}

/// Read and decode a JSON file.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, EnvError> {
    let text = std::fs::read_to_string(path).map_err(|source| EnvError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|error| EnvError::State {
        message: format!("cannot parse `{}`: {error}", path.display()),
    })
}

/// Read a JSON file when it exists; `None` when it does not.
pub fn read_json_optional<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, EnvError> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|error| EnvError::State {
                message: format!("cannot parse `{}`: {error}", path.display()),
            }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(EnvError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Read the persisted env record.
pub fn read_record(paths: &EnvPaths) -> Result<EnvRecord, EnvError> {
    read_json(&paths.env_json())
}

/// Read the helper state, if the helper has written one.
pub fn read_helper_state(paths: &EnvPaths) -> Result<Option<HelperState>, EnvError> {
    read_json_optional(&paths.state_json())
}

/// Names of every environment with an `env.json`, sorted.
pub fn list_env_names(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().join("env.json").is_file())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();
    names
}

/// An exclusive per-environment lock backed by an `O_EXCL` lock file.
///
/// A lock whose recorded pid is no longer alive is removed and retried once, so
/// a crashed `env up` does not wedge the environment forever.
#[derive(Debug)]
pub struct Lock {
    path: PathBuf,
}

impl Lock {
    pub fn acquire(path: &Path) -> Result<Self, EnvError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| EnvError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        for attempt in 0..2 {
            match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", process::current_pid());
                    return Ok(Self {
                        path: path.to_path_buf(),
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let holder = std::fs::read_to_string(path)
                        .ok()
                        .and_then(|text| text.trim().parse::<i32>().ok());
                    if let Some(pid) = holder {
                        if pid > 0 && process::alive(pid) {
                            return Err(EnvError::state(format!(
                                "another env operation is in progress (pid {pid}, lock `{}`); \
                                 wait for it to finish, or remove the lock file if it is stale",
                                path.display()
                            )));
                        }
                    }
                    let _ = std::fs::remove_file(path);
                    if attempt == 1 {
                        return Err(EnvError::state(format!(
                            "cannot acquire the env lock `{}` after removing a stale lock",
                            path.display()
                        )));
                    }
                }
                Err(source) => {
                    return Err(EnvError::Io {
                        path: path.to_path_buf(),
                        source,
                    })
                }
            }
        }
        Err(EnvError::state(format!(
            "cannot acquire the env lock `{}`",
            path.display()
        )))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        static NEXT_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "sysemble-state-{}-{id}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lays_out_the_documented_state_directory() {
        let root = temp_root("layout");
        let paths = EnvPaths::new(&root, "dev");
        assert_eq!(paths.dir(), root.join("dev"));
        assert_eq!(paths.env_json(), root.join("dev/env.json"));
        assert_eq!(paths.lock(), root.join("dev/lock"));
        assert_eq!(paths.disk(), root.join("dev/vm-disk.img"));
        assert_eq!(paths.private_key(), root.join("dev/ssh/id_ed25519"));
        assert_eq!(paths.public_key(), root.join("dev/ssh/id_ed25519.pub"));
        assert_eq!(paths.known_hosts(), root.join("dev/known_hosts"));
        assert_eq!(paths.control_dir(), root.join("dev/control"));
        assert_eq!(paths.state_json(), root.join("dev/state.json"));
        assert_eq!(paths.serial_log(), root.join("dev/logs/serial.log"));
        assert_eq!(paths.helper_log(), root.join("dev/logs/helper.log"));

        paths.ensure_layout().unwrap();
        for path in [
            paths.dir(),
            paths.ssh_dir(),
            paths.control_dir(),
            paths.logs_dir(),
        ] {
            assert!(path.is_dir(), "{} should be a directory", path.display());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn derives_a_stable_six_hex_id() {
        let paths = EnvPaths::new("/tmp/envs", "dev");
        let id = paths.id();
        assert!(id.starts_with("dev-"), "{id}");
        assert_eq!(id.len(), 10, "{id}");
        assert!(id[4..].chars().all(|c| c.is_ascii_hexdigit()), "{id}");
        assert_eq!(id, paths.id(), "the id must be stable");
        assert_ne!(
            id,
            EnvPaths::new("/tmp/other", "dev").id(),
            "different roots get different ids"
        );
    }

    #[test]
    fn sha256_matches_the_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn atomic_writes_replace_the_file_without_leaving_temporaries() {
        let root = temp_root("atomic");
        let path = root.join("nested/env.json");
        write_bytes_atomic(&path, b"first").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        write_bytes_atomic(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");

        let leftovers: Vec<_> = std::fs::read_dir(root.join("nested"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "temporary files left behind");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn json_records_round_trip() {
        let root = temp_root("record");
        let paths = EnvPaths::new(&root, "dev");
        paths.ensure_layout().unwrap();
        let record = EnvRecord {
            api_version: crate::ENV_API_VERSION.to_string(),
            name: "dev".into(),
            id: paths.id(),
            state: "running".into(),
            runtime: "vm".into(),
            spec: Some("/tmp/buildspec.yaml".into()),
            spec_sha256: Some("a".repeat(64)),
            env_file: "/tmp/env.yaml".into(),
            env_sha256: "b".repeat(64),
            repo: RepoRecord {
                host: "/tmp/repo".into(),
                guest: "/work".into(),
                access: "rw".into(),
                host_uid: 501,
                host_gid: 20,
            },
            image: "sysemble-vm:0.3.0".into(),
            image_dir: "/tmp/image".into(),
            mac: "02:11:22:33:44:55".into(),
            base: BaseRecord {
                image_ref: "sysemble-vm:0.3.0".into(),
                disk_sha256: "c".repeat(64),
            },
            ssh: SshRecord {
                host: "192.168.64.5".into(),
                port: 22,
                user: "dev".into(),
                key: "/tmp/key".into(),
                known_hosts: "/tmp/kh".into(),
                command: "ssh dev@192.168.64.5".into(),
            },
            helper_pid: Some(1234),
            boot_id: Some("helper-boot".into()),
            started_at: Some("2026-11-30T00:00:00Z".into()),
            state_dir: paths.dir().to_string_lossy().into_owned(),
            warnings: vec!["note".into()],
        };
        write_json_atomic(&paths.env_json(), &record).unwrap();
        let loaded: EnvRecord = read_record(&paths).unwrap();
        assert_eq!(loaded, record);
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(paths.env_json()).unwrap()).unwrap();
        assert_eq!(json["mac"], "02:11:22:33:44:55");
        assert_eq!(json["base"]["ref"], "sysemble-vm:0.3.0");
        assert_eq!(json["base"]["disk_sha256"], "c".repeat(64));
        assert!(json["spec"].is_string());
        assert!(!json.as_object().unwrap().contains_key("ports"));
        assert!(!json.as_object().unwrap().contains_key("profile"));

        let state = HelperState {
            state: "running".into(),
            pid: 1234,
            boot_id: "uuid".into(),
            guest_ip: "192.168.64.5".into(),
            ssh_port: 22,
            serial_log: "/tmp/serial.log".into(),
            started_at: "2026-11-30T00:00:00Z".into(),
            ready: true,
            error: None,
        };
        write_json_atomic(&paths.state_json(), &state).unwrap();
        assert_eq!(read_helper_state(&paths).unwrap(), Some(state));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lists_env_names_in_order() {
        let root = temp_root("list");
        for name in ["beta", "alpha"] {
            let paths = EnvPaths::new(&root, name);
            paths.ensure_layout().unwrap();
            std::fs::write(paths.env_json(), "{}").unwrap();
        }
        std::fs::create_dir_all(root.join("no-record")).unwrap();
        assert_eq!(list_env_names(&root), vec!["alpha", "beta"]);
        assert!(list_env_names(&root.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn lock_is_exclusive_and_stale_locks_are_reclaimed() {
        let root = temp_root("lock");
        let path = root.join("dev/lock");

        let lock = Lock::acquire(&path).unwrap();
        assert!(path.is_file());
        let error = Lock::acquire(&path).expect_err("a held lock must be exclusive");
        assert!(error.to_string().contains("in progress"), "{error}");
        drop(lock);
        assert!(!path.exists(), "dropping the lock must remove the file");

        // A dead pid is a stale lock and must be reclaimed.
        std::fs::write(&path, "999999\n").unwrap();
        let lock = Lock::acquire(&path).unwrap();
        assert!(path.is_file());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap().trim(),
            process::current_pid().to_string()
        );
        drop(lock);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn default_roots_follow_the_platform() {
        let overridden = envs_root_from_override(Some(OsStr::new("/tmp/sysemble-envs-test")));
        assert_eq!(overridden, PathBuf::from("/tmp/sysemble-envs-test"));
        let default = envs_root_from_override(None);
        assert!(default.is_absolute(), "{}", default.display());
        if cfg!(target_os = "macos") {
            assert!(default.ends_with("Library/Application Support/Sysemble/envs"));
        } else {
            assert!(default.ends_with("sysemble/envs"));
        }
    }
}
