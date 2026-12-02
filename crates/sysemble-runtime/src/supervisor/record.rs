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
    #[serde(default)]
    pub warnings: Vec<String>,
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
            _ => EnvState::Stopped,
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self.state.as_str(),
            "creating" | "starting" | "ready" | "checkpointing" | "stopping"
        )
    }

    /// Fields that make two `env up` requests the same environment.
    pub fn config_diff(&self, other: &WorkspaceRecord) -> Vec<String> {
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
        if self.image.reference != other.image.reference || self.image.dir != other.image.dir {
            differences.push(format!(
                "image {} -> {}",
                self.image.reference, other.image.reference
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
    {
        use std::io::Write;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    fs::rename(&temporary, path)?;
    Ok(())
}

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn write_record(paths: &WorkspacePaths, record: &WorkspaceRecord) -> io::Result<()> {
    write_json_atomic(&paths.workspace_json(), record)
}
