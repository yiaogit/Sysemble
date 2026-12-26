//! Workspace records and the K2 on-disk layout.

use std::fs;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sysemble_api::{EnvState, Owner};

use crate::oplog::now_timestamp;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoConfig {
    pub host: String,
    pub guest: String,
    pub mode: String,
}

/// Where a workspace started from a node came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginRecord {
    pub workspace: String,
    pub checkpoint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageRecord {
    pub reference: String,
    pub dir: String,
    pub base_ref: String,
    pub disk_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshRecord {
    pub user: String,
    pub port: u16,
    pub key: String,
    pub known_hosts: String,
    pub command: String,
    /// On a Linux host: the socket file behind which the guest's SSH port is,
    /// as long as the helper that named it runs (design 0037 §4.2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<SocketRoute>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SocketRoute {
    pub socket: String,
    /// The helper that made the socket: `<helper> connect <socket>`.
    pub helper: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelperIdentity {
    pub pid: i32,
    pub boot_id: String,
    pub started_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceRecord {
    pub name: String,
    pub id: String,
    pub state: String,
    pub address: Option<String>,
    pub mac: String,
    pub cpus: u32,
    pub memory_mb: u64,
    pub repo: RepoConfig,
    pub network: String,
    pub credentials: String,
    pub session: String,
    pub created_at: String,
    pub image: ImageRecord,
    pub ssh: SshRecord,
    #[serde(default)]
    pub helper: Option<HelperIdentity>,
    #[serde(default)]
    pub host_public_key: Option<String>,
    /// Current checkpoint head (last created or restored to).
    #[serde(default)]
    pub head: Option<String>,
    /// Monotonic checkpoint sequence; deleted checkpoints are not reused.
    #[serde(default)]
    pub checkpoint_seq: u64,
    /// The node this workspace was started from (`env.up --from`, contract
    /// L12). Absent for a workspace made from the base image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<OriginRecord>,
    #[serde(default)]
    pub warnings: Vec<String>,
    /// The workspace's display (design 0024). Absent: it has none — every
    /// record written before there were displays reads this way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayRecord>,
    /// Sound output (design 0029); only with a display.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sound: bool,
}

/// The size of a workspace's display, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayRecord {
    pub width: u32,
    pub height: u32,
}

impl WorkspaceRecord {
    pub fn state(&self) -> EnvState {
        match self.state.as_str() {
            "creating" => EnvState::Creating,
            "starting" => EnvState::Starting,
            "ready" => EnvState::Ready,
            "stopping" => EnvState::Stopping,
            "checkpointing" => EnvState::Checkpointing,
            "failed" => EnvState::Failed,
            "archived" => EnvState::Archived,
            _ => EnvState::Stopped,
        }
    }

    /// Removed, with its checkpoints kept because something refers to them
    /// (contract L12). It has no live disk and never runs again.
    pub fn is_archived(&self) -> bool {
        self.state == "archived"
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self.state.as_str(),
            "creating" | "starting" | "ready" | "checkpointing" | "stopping"
        )
    }

    /// Fields that make two `env up` requests the same environment.
    pub fn config_diff(&self, other: &WorkspaceRecord) -> Vec<String> {
        let mut differences = self.settings_diff(other);
        if self.image.reference != other.image.reference || self.image.dir != other.image.dir {
            differences.push(format!(
                "image {} -> {}",
                self.image.reference, other.image.reference
            ));
        }
        differences
    }

    /// What a request can say of a workspace and that differs in `other`.
    pub fn settings_diff(&self, other: &WorkspaceRecord) -> Vec<String> {
        let mut differences = Vec::new();
        if self.cpus != other.cpus {
            differences.push(format!("cpus {} -> {}", self.cpus, other.cpus));
        }
        if self.memory_mb != other.memory_mb {
            differences.push(format!(
                "memory_mb {} -> {}",
                self.memory_mb, other.memory_mb
            ));
        }
        if self.repo.host != other.repo.host || self.repo.mode != other.repo.mode {
            differences.push(format!(
                "repo {} ({}) -> {} ({})",
                self.repo.host, self.repo.mode, other.repo.host, other.repo.mode
            ));
        }
        if self.network != other.network {
            differences.push(format!("network {} -> {}", self.network, other.network));
        }
        if self.display != other.display {
            let show = |display: &Option<DisplayRecord>| match display {
                Some(display) => format!("{}x{}", display.width, display.height),
                None => "none".to_string(),
            };
            differences.push(format!(
                "display {} -> {}",
                show(&self.display),
                show(&other.display)
            ));
        }
        if self.sound != other.sound {
            let show = |sound: bool| if sound { "on" } else { "off" };
            differences.push(format!(
                "sound {} -> {}",
                show(self.sound),
                show(other.sound)
            ));
        }
        differences
    }
}

/// The helper-owned `state.json` (contract K2, exactly eight fields).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HelperStateRecord {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub pid: i32,
    #[serde(default)]
    pub boot_id: String,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub shutdown_graceful: Option<bool>,
    #[serde(default)]
    pub shutdown_ms: Option<u64>,
    // M0 fields are still written by the helper until the third migration wave.
    #[serde(default)]
    pub guest_ip: String,
    #[serde(default)]
    pub ssh_port: u16,
    #[serde(default)]
    pub serial_log: String,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OwnershipRecord {
    pub owner: String,
    pub since: String,
    pub session: String,
}

impl OwnershipRecord {
    pub fn owner(&self) -> Owner {
        match self.owner.as_str() {
            "user" => Owner::User,
            "agent_to_user" => Owner::AgentToUser,
            _ => Owner::Agent,
        }
    }

    pub fn set(&mut self, owner: Owner, session: &str) {
        self.owner = match owner {
            Owner::Agent => "agent",
            Owner::User => "user",
            Owner::AgentToUser => "agent_to_user",
        }
        .to_string();
        self.since = now_timestamp();
        self.session = session.to_string();
    }
}

/// Paths inside one workspace directory.
#[derive(Debug, Clone)]
pub struct WorkspacePaths {
    pub dir: PathBuf,
}

impl WorkspacePaths {
    pub fn new(home: &Path, name: &str) -> Self {
        Self {
            dir: home.join("workspaces").join(name),
        }
    }

    pub fn workspace_json(&self) -> PathBuf {
        self.dir.join("workspace.json")
    }
    pub fn state_json(&self) -> PathBuf {
        self.dir.join("state.json")
    }
    pub fn ownership_json(&self) -> PathBuf {
        self.dir.join("ownership.json")
    }
    pub fn control(&self) -> PathBuf {
        self.dir.join("control")
    }
    pub fn ssh(&self) -> PathBuf {
        self.dir.join("ssh")
    }
    pub fn logs(&self) -> PathBuf {
        self.dir.join("logs")
    }
    pub fn helper_disk(&self) -> PathBuf {
        self.dir.join("vm-disk.img")
    }
    pub fn helper_log(&self) -> PathBuf {
        self.logs().join("helper.log")
    }

    pub fn ensure(&self) -> io::Result<()> {
        for directory in [&self.dir, &self.control(), &self.ssh(), &self.logs()] {
            fs::create_dir_all(directory)?;
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    pub fn read_record(&self) -> Option<WorkspaceRecord> {
        read_typed(&self.workspace_json()).ok().flatten()
    }

    pub fn read_state(&self) -> HelperStateRecord {
        read_typed(&self.state_json())
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn read_ownership(&self) -> OwnershipRecord {
        read_typed(&self.ownership_json())
            .ok()
            .flatten()
            .unwrap_or(OwnershipRecord {
                owner: "agent".to_string(),
                since: now_timestamp(),
                session: String::new(),
            })
    }

    pub fn write_ownership(&self, record: &OwnershipRecord) -> io::Result<()> {
        write_json_atomic(&self.ownership_json(), record)
    }
}

pub fn read_typed<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn read_json(path: &Path) -> io::Result<Option<Value>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Atomic JSON write: same-directory temp file, fsync, rename, mode 0600.
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    write_bytes_atomic(path, &bytes)
}

pub fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let temporary = parent.join(format!(
        ".{}.tmp-{}-{}",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("record"),
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let written = (|| -> io::Result<()> {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn write_record(paths: &WorkspacePaths, record: &WorkspaceRecord) -> io::Result<()> {
    write_json_atomic(&paths.workspace_json(), record)
}

#[cfg(test)]
mod node_record_tests {
    use super::*;
    use sysemble_api::EnvState;

    const M1_RECORD: &str = r#"{"name":"dev","id":"dev-1","state":"stopped","address":null,"mac":"02:00:00:00:00:01","cpus":2,"memory_mb":1024,"repo":{"host":"/tmp/repo","guest":"/work","mode":"rw"},"network":"on","credentials":"none","session":"s","created_at":"2026-12-01T00:00:00.000Z","image":{"reference":"sysemble-vm:0.4.0","dir":"/tmp/image","base_ref":"x","disk_sha256":"x"},"ssh":{"user":"dev","port":22,"key":"/tmp/key","known_hosts":"/tmp/kh","command":"ssh"},"helper":null}"#;

    #[test]
    fn a_record_written_before_m2_reads_without_an_origin() {
        let record: WorkspaceRecord = serde_json::from_str(M1_RECORD).unwrap();
        assert_eq!(record.origin, None);
        assert!(!record.is_archived());
        assert_eq!(record.state(), EnvState::Stopped);
        // Written back, it gains no `origin` key: a record without one stays
        // readable by the runtime that wrote it.
        let written = serde_json::to_value(&record).unwrap();
        assert!(written.get("origin").is_none(), "{written}");
    }

    #[test]
    fn an_origin_and_the_archived_state_round_trip() {
        let mut record: WorkspaceRecord = serde_json::from_str(M1_RECORD).unwrap();
        record.origin = Some(OriginRecord {
            workspace: "base".to_string(),
            checkpoint: "c4".to_string(),
        });
        record.state = "archived".to_string();
        let text = serde_json::to_string(&record).unwrap();
        let back: WorkspaceRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(back.origin, record.origin);
        assert!(back.is_archived());
        assert_eq!(back.state(), EnvState::Archived);
        // Archived is not active: it takes no budget and is not recovered.
        assert!(!back.is_active());
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("sysemble-record-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temporary_names(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect()
    }

    #[test]
    fn a_failed_atomic_write_leaves_no_temporary_file() {
        let dir = TempDir::new("write-failure");
        let target = dir.0.join("blocked");
        fs::create_dir(&target).unwrap();
        assert!(write_bytes_atomic(&target, b"cannot be put in place").is_err());
        assert_eq!(temporary_names(&dir.0), Vec::<String>::new());
    }

    #[test]
    fn a_successful_atomic_write_leaves_no_temporary_file() {
        let dir = TempDir::new("write-success");
        let target = dir.0.join("written.txt");
        write_bytes_atomic(&target, b"the whole content").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"the whole content");
        assert_eq!(temporary_names(&dir.0), Vec::<String>::new());
    }
}
