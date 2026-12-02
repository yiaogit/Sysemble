//! Per-workspace SSH keys, behind an interface so tests need no `ssh-keygen`.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct WorkspaceKey {
    pub private: PathBuf,
    pub public: PathBuf,
    pub public_text: String,
}

pub trait KeyProvider: Send + Sync + 'static {
    fn ensure(&self, base_dir: &Path, ssh_dir: &Path, label: &str) -> Result<WorkspaceKey, String>;
}

/// Production provider: `ssh-keygen -t ed25519` through `sysemble-env`.
pub struct SshKeygenProvider;

impl KeyProvider for SshKeygenProvider {
    fn ensure(&self, base_dir: &Path, ssh_dir: &Path, label: &str) -> Result<WorkspaceKey, String> {
        let keygen = sysemble_env::find_ssh_keygen()
            .ok_or_else(|| "ssh-keygen not found on PATH".to_string())?;
        let pair = sysemble_env::ensure_keypair(None, base_dir, ssh_dir, Some(&keygen), label)
            .map_err(|error| error.to_string())?;
        let public_text =
            sysemble_env::public_key_text(&pair).map_err(|error| error.to_string())?;
        Ok(WorkspaceKey {
            private: pair.private,
            public: pair.public,
            public_text,
        })
    }
}

/// Test provider: deterministic placeholder keys; never used in production.
pub struct StaticKeyProvider;

impl KeyProvider for StaticKeyProvider {
    fn ensure(
        &self,
        _base_dir: &Path,
        ssh_dir: &Path,
        label: &str,
    ) -> Result<WorkspaceKey, String> {
        std::fs::create_dir_all(ssh_dir).map_err(|error| error.to_string())?;
        let private = ssh_dir.join("id_ed25519");
        let public = ssh_dir.join("id_ed25519.pub");
        let text = format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI{label} test@{label}");
        std::fs::write(
            &private,
            "-----BEGIN OPENSSH PRIVATE KEY-----\ntest\n-----END OPENSSH PRIVATE KEY-----\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(&public, format!("{text}\n")).map_err(|error| error.to_string())?;
        Ok(WorkspaceKey {
            private,
            public,
            public_text: text,
        })
    }
}
