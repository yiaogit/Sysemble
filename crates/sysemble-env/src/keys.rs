//! SSH key material and `known_hosts` management.
//!
//! By default each environment gets its own ed25519 key pair under
//! `<state>/ssh/` (0600/0644). `ssh.key` in `env.yaml` points at an existing
//! pair instead; both the private key and its `.pub` must exist.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::envfile::resolve_relative;
use crate::error::EnvError;

/// An SSH key pair on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPair {
    pub private: PathBuf,
    pub public: PathBuf,
}

/// Locate `ssh-keygen` on `PATH`.
pub fn find_ssh_keygen() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join("ssh-keygen");
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Ensure the environment key pair exists and return it.
///
/// * `ssh_key` set in `env.yaml`: both the key and `<key>.pub` must exist; they
///   are never modified.
/// * `ssh_key` omitted: reuse `<ssh_dir>/id_ed25519{,.pub}` when both exist,
///   otherwise generate them with `ssh-keygen -t ed25519`.
pub fn ensure_keypair(
    ssh_key: Option<&str>,
    base_dir: &Path,
    ssh_dir: &Path,
    keygen: Option<&Path>,
    label: &str,
) -> Result<KeyPair, EnvError> {
    if let Some(key) = ssh_key {
        let private = resolve_relative(base_dir, key);
        let public = public_path(&private);
        if !private.is_file() {
            return Err(EnvError::spec(format!(
                "ssh.key `{}` does not exist (resolved to `{}`)",
                key,
                private.display()
            )));
        }
        if !public.is_file() {
            return Err(EnvError::spec(format!(
                "ssh.key `{}` has no public key at `{}`; ssh-keygen writes both files",
                key,
                public.display()
            )));
        }
        return Ok(KeyPair { private, public });
    }

    let private = ssh_dir.join("id_ed25519");
    let public = ssh_dir.join("id_ed25519.pub");
    if private.is_file() && public.is_file() {
        return Ok(KeyPair { private, public });
    }

    let keygen = keygen.ok_or_else(|| {
        EnvError::helper(
            "ssh-keygen was not found on PATH; install OpenSSH or set `ssh.key` in env.yaml \
             to an existing key pair",
        )
    })?;

    // Remove a partial pair from an interrupted run before regenerating: these
    // files live in the env's private state directory, not in ~/.ssh.
    if private.exists() || public.exists() {
        let _ = std::fs::remove_file(&private);
        let _ = std::fs::remove_file(&public);
    }
    std::fs::create_dir_all(ssh_dir).map_err(|source| EnvError::Io {
        path: ssh_dir.to_path_buf(),
        source,
    })?;

    let output = std::process::Command::new(keygen)
        .args(["-q", "-t", "ed25519", "-N", "", "-C", label, "-f"])
        .arg(&private)
        .output()
        .map_err(|source| EnvError::Io {
            path: keygen.to_path_buf(),
            source,
        })?;
    if !output.status.success() {
        return Err(EnvError::helper(format!(
            "ssh-keygen failed (exit {:?}): {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    if !private.is_file() || !public.is_file() {
        return Err(EnvError::helper(format!(
            "ssh-keygen reported success but `{}` or `{}` is missing",
            private.display(),
            public.display()
        )));
    }
    set_mode(&private, 0o600)?;
    set_mode(&public, 0o644)?;
    Ok(KeyPair { private, public })
}

fn public_path(private: &Path) -> PathBuf {
    PathBuf::from(format!("{}.pub", private.display()))
}

fn set_mode(path: &Path, mode: u32) -> Result<(), EnvError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(
            |source| EnvError::Io {
                path: path.to_path_buf(),
                source,
            },
        )?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
    Ok(())
}

/// Contents of the public key file, trimmed of trailing whitespace.
pub fn public_key_text(pair: &KeyPair) -> Result<String, EnvError> {
    let text = std::fs::read_to_string(&pair.public).map_err(|source| EnvError::Io {
        path: pair.public.clone(),
        source,
    })?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(EnvError::spec(format!(
            "public key `{}` is empty",
            pair.public.display()
        )));
    }
    Ok(trimmed.to_string())
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), EnvError> {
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
        .unwrap_or_else(|| "known_hosts".to_string());
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let suffix = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = parent.join(format!(".{file_name}.tmp-{}-{suffix}", std::process::id()));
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

/// One `known_hosts` line: `<host> <public key>`.
pub fn known_hosts_line(host: &str, public_key: &str) -> String {
    format!("{} {}\n", host.trim(), public_key.trim())
}

/// Rewrite `known_hosts` for `host` (one line, atomically).
pub fn write_known_hosts(path: &Path, host: &str, public_key: &str) -> Result<(), EnvError> {
    write_bytes_atomic(path, known_hosts_line(host, public_key).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        static NEXT_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("sysemble-keys-{}-{id}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn formats_known_hosts_lines() {
        assert_eq!(
            known_hosts_line("192.168.64.5", "ssh-ed25519 AAAA comment\n"),
            "192.168.64.5 ssh-ed25519 AAAA comment\n"
        );
    }

    #[test]
    fn generates_a_key_pair_with_documented_permissions_and_known_hosts() {
        let Some(keygen) = find_ssh_keygen() else {
            eprintln!("skipping ssh-keygen test: ssh-keygen is not on PATH");
            return;
        };
        let dir = temp_dir("generate");
        let pair = ensure_keypair(
            None,
            &dir,
            &dir.join("ssh"),
            Some(&keygen),
            "sysemble-env-test",
        )
        .expect("key generation should succeed");

        assert!(pair.private.is_file());
        assert!(pair.public.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let private_mode = std::fs::metadata(&pair.private)
                .unwrap()
                .permissions()
                .mode();
            let public_mode = std::fs::metadata(&pair.public)
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(private_mode & 0o777, 0o600, "private key must be 0600");
            assert_eq!(public_mode & 0o777, 0o644, "public key must be 0644");
        }

        let text = public_key_text(&pair).unwrap();
        assert!(text.starts_with("ssh-ed25519 "), "{text}");
        assert!(text.ends_with("sysemble-env-test"), "{text}");

        let known_hosts = dir.join("known_hosts");
        write_known_hosts(&known_hosts, "192.168.64.5", &text).unwrap();
        let line = std::fs::read_to_string(&known_hosts).unwrap();
        assert!(line.starts_with("192.168.64.5 ssh-ed25519 "), "{line}");
        assert_eq!(line.lines().count(), 1);

        // The second call reuses the same pair.
        let again = ensure_keypair(None, &dir, &dir.join("ssh"), Some(&keygen), "ignored").unwrap();
        assert_eq!(again, pair);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn requires_both_files_for_an_explicit_key() {
        let dir = temp_dir("explicit");
        let key = dir.join("id_ed25519");
        std::fs::write(&key, "private").unwrap();

        let error = ensure_keypair(Some("id_ed25519"), &dir, &dir.join("ssh"), None, "label")
            .expect_err("a private key without .pub must be rejected");
        assert!(error.to_string().contains(".pub"), "{error}");

        std::fs::write(format!("{}.pub", key.display()), "ssh-ed25519 AAAA").unwrap();
        let pair =
            ensure_keypair(Some("id_ed25519"), &dir, &dir.join("ssh"), None, "label").unwrap();
        assert_eq!(pair.private, key);
        assert!(pair.public.to_string_lossy().ends_with(".pub"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reports_a_missing_ssh_keygen() {
        let dir = temp_dir("missing-keygen");
        let error = ensure_keypair(None, &dir, &dir.join("ssh"), None, "label")
            .expect_err("without ssh-keygen generation must fail");
        assert!(error.to_string().contains("ssh-keygen"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
