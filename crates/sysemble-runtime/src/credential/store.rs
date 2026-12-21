//! Where credentials live (M4 contract Q7 items 1 and 3; design 0016 §2).
//!
//! The values are in a [`Vault`]: the system keychain when the app hosts
//! the runtime, memory in the test host. Only the names, kinds, hosts and
//! times are in a file, `<home>/credentials.json`; which workspace has which
//! credential attached is the runtime's own state and goes with it (a
//! restart stops the workspaces, and so takes everything off).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use sysemble_api::{CredentialInfo, CredentialKind};

use super::mask::Masker;

/// The values. One entry per credential name.
pub trait Vault: Send + Sync {
    fn put(&self, name: &str, value: &[u8]) -> Result<(), String>;
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String>;
    fn delete(&self, name: &str) -> Result<(), String>;
}

/// For the test host and tests: values in memory, gone with the process.
#[derive(Default)]
pub struct MemoryVault {
    values: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl Vault for MemoryVault {
    fn put(&self, name: &str, value: &[u8]) -> Result<(), String> {
        self.values
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(name.to_string(), value.to_vec());
        Ok(())
    }

    fn get(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self
            .values
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(name)
            .cloned())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        self.values
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(name);
        Ok(())
    }
}

/// Where no keychain is wired in: nothing can be registered.
pub struct NoVault;

impl Vault for NoVault {
    fn put(&self, _name: &str, _value: &[u8]) -> Result<(), String> {
        Err("credentials can only be kept by the Sysemble app".to_string())
    }

    fn get(&self, _name: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }

    fn delete(&self, _name: &str) -> Result<(), String> {
        Ok(())
    }
}

/// One line of `credentials.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub name: String,
    pub kind: CredentialKind,
    pub hosts: Vec<String>,
    pub added_at: String,
}

/// Why a registration was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddError {
    Taken,
    Invalid(String),
    Vault(String),
    File(String),
}

pub struct Store {
    path: PathBuf,
    vault: Arc<dyn Vault>,
    masker: Arc<Masker>,
    entries: Mutex<Vec<Entry>>,
    /// workspace → names attached to it.
    attached: Mutex<BTreeMap<String, BTreeSet<String>>>,
}

impl Store {
    /// Read the names from `<home>/credentials.json`; a missing or unreadable
    /// file is an empty list (the values are not touched).
    pub fn open(home: &Path, vault: Arc<dyn Vault>) -> Self {
        let path = home.join("credentials.json");
        let entries = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<Entry>>(&bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            vault,
            masker: Arc::new(Masker::new()),
            entries: Mutex::new(entries),
            attached: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn masker(&self) -> Arc<Masker> {
        Arc::clone(&self.masker)
    }

    pub fn vault(&self) -> Arc<dyn Vault> {
        Arc::clone(&self.vault)
    }

    pub fn entry(&self, name: &str) -> Option<Entry> {
        self.entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|entry| entry.name == name)
            .cloned()
    }

    pub fn list(&self) -> Vec<CredentialInfo> {
        let attached = self.attached.lock().unwrap_or_else(|p| p.into_inner());
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries
            .into_iter()
            .map(|entry| CredentialInfo {
                attached_to: attached
                    .iter()
                    .filter(|(_, names)| names.contains(&entry.name))
                    .map(|(env, _)| env.clone())
                    .collect(),
                name: entry.name,
                kind: entry.kind,
                hosts: entry.hosts,
                added_at: entry.added_at,
            })
            .collect()
    }

    /// Register a credential: the value into the vault first, then the name
    /// into the file. Nothing is left behind when either fails.
    pub fn add(
        &self,
        name: &str,
        kind: CredentialKind,
        hosts: &[String],
        value: &[u8],
        now: &str,
    ) -> Result<Entry, AddError> {
        check_value(kind, value).map_err(AddError::Invalid)?;
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        if entries.iter().any(|entry| entry.name == name) {
            return Err(AddError::Taken);
        }
        let mut hosts = hosts.to_vec();
        hosts.sort();
        hosts.dedup();
        let entry = Entry {
            name: name.to_string(),
            kind,
            hosts,
            added_at: now.to_string(),
        };
        self.vault.put(name, value).map_err(AddError::Vault)?;
        let mut next = entries.clone();
        next.push(entry.clone());
        if let Err(error) = write_entries(&self.path, &next) {
            let _ = self.vault.delete(name);
            return Err(AddError::File(error.to_string()));
        }
        *entries = next;
        Ok(entry)
    }

    /// Forget a credential: off every workspace (the caller has already
    /// taken down what carried it), out of the file, out of the vault.
    /// Returns the workspaces it was attached to, or `None` if unknown.
    pub fn remove(&self, name: &str) -> Result<Option<Vec<String>>, String> {
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        if !entries.iter().any(|entry| entry.name == name) {
            return Ok(None);
        }
        let detached = {
            let mut attached = self.attached.lock().unwrap_or_else(|p| p.into_inner());
            let mut from = Vec::new();
            for (env, names) in attached.iter_mut() {
                if names.remove(name) {
                    from.push(env.clone());
                }
            }
            attached.retain(|_, names| !names.is_empty());
            from
        };
        let next: Vec<Entry> = entries
            .iter()
            .filter(|entry| entry.name != name)
            .cloned()
            .collect();
        write_entries(&self.path, &next).map_err(|error| error.to_string())?;
        *entries = next;
        drop(entries);
        self.refresh_masks();
        // A vault that will not delete leaves the value without a name;
        // registering the same name again replaces it (design 0016 §2).
        self.vault.delete(name)?;
        Ok(Some(detached))
    }

    pub fn attached_to(&self, env: &str) -> BTreeSet<String> {
        self.attached
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(env)
            .cloned()
            .unwrap_or_default()
    }

    /// Record an attachment (the channel is already up).
    pub fn mark_attached(&self, env: &str, name: &str) {
        self.attached
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(env.to_string())
            .or_default()
            .insert(name.to_string());
        self.refresh_masks();
    }

    /// Record a detachment; `false` when it was not attached.
    pub fn mark_detached(&self, env: &str, name: &str) -> bool {
        let removed = {
            let mut attached = self.attached.lock().unwrap_or_else(|p| p.into_inner());
            let removed = attached
                .get_mut(env)
                .map(|names| names.remove(name))
                .unwrap_or(false);
            attached.retain(|_, names| !names.is_empty());
            removed
        };
        if removed {
            self.refresh_masks();
        }
        removed
    }

    /// Everything off one workspace (it stopped, was restored, reset or
    /// removed). Returns what was attached.
    pub fn clear(&self, env: &str) -> BTreeSet<String> {
        let names = self
            .attached
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(env)
            .unwrap_or_default();
        if !names.is_empty() {
            self.refresh_masks();
        }
        names
    }

    /// The masks follow the tokens attached anywhere (Q7 item 4).
    fn refresh_masks(&self) {
        let names: BTreeSet<String> = self
            .attached
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .flatten()
            .cloned()
            .collect();
        let tokens: Vec<(String, Vec<u8>)> = names
            .into_iter()
            .filter(|name| {
                self.entry(name)
                    .is_some_and(|entry| entry.kind == CredentialKind::Token)
            })
            .filter_map(|name| {
                self.vault
                    .get(&name)
                    .ok()
                    .flatten()
                    .map(|value| (name, value))
            })
            .collect();
        self.masker.set(&tokens);
    }
}

/// What a value must look like for its kind.
pub fn check_value(kind: CredentialKind, value: &[u8]) -> Result<(), String> {
    if value.is_empty() {
        return Err("the value is empty".to_string());
    }
    if value.len() > sysemble_api::CREDENTIAL_VALUE_MAX_BYTES {
        return Err("the value is longer than 16 KiB".to_string());
    }
    let Ok(text) = std::str::from_utf8(value) else {
        return Err("the value is not text".to_string());
    };
    match kind {
        CredentialKind::Token => {
            if value.len() < sysemble_api::TOKEN_MIN_BYTES {
                return Err("a token must be at least 8 characters".to_string());
            }
            if text.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err("a token is one word on one line".to_string());
            }
        }
        CredentialKind::Ssh => {
            let trimmed = text.trim();
            if !(trimmed.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----")
                && trimmed.ends_with("-----END OPENSSH PRIVATE KEY-----"))
            {
                return Err(
                    "an SSH key must be an OpenSSH private key (-----BEGIN OPENSSH PRIVATE KEY-----)"
                        .to_string(),
                );
            }
        }
    }
    Ok(())
}

/// An SSH key must have no passphrase: the agent is fed on standard input
/// and there is no one to type it (design 0016 §2). The OpenSSH format
/// names its cipher right after its magic; `none` means unprotected.
pub fn check_ssh_key_unprotected(value: &[u8]) -> Result<(), String> {
    use base64::Engine;
    let text = std::str::from_utf8(value).map_err(|_| "the key is not text".to_string())?;
    let body: String = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("-----"))
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(body.as_bytes())
        .map_err(|_| "the key's body is not base64".to_string())?;
    const MAGIC: &[u8] = b"openssh-key-v1\0";
    let rest = bytes
        .strip_prefix(MAGIC)
        .ok_or_else(|| "this is not an OpenSSH private key".to_string())?;
    if rest.len() < 4 {
        return Err("the key is cut short".to_string());
    }
    let length = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
    let cipher = rest
        .get(4..4 + length)
        .ok_or_else(|| "the key is cut short".to_string())?;
    if cipher == b"none" {
        Ok(())
    } else {
        Err(
            "this key is protected by a passphrase; give a key without one (ssh-keygen -p can remove it from a copy)"
                .to_string(),
        )
    }
}

fn write_entries(path: &Path, entries: &[Entry]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("json.tmp");
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(entries).map_err(std::io::Error::other)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str =
        "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n";

    fn home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sysemble-cred-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_file_holds_names_and_the_vault_holds_values() {
        let dir = home("file");
        let vault = Arc::new(MemoryVault::default());
        let store = Store::open(&dir, vault.clone());
        store
            .add(
                "forge",
                CredentialKind::Token,
                &["git.example.com".into()],
                b"tok-0123456789",
                "T1",
            )
            .unwrap();
        store
            .add(
                "deploy",
                CredentialKind::Ssh,
                &["b.example".into(), "a.example".into(), "a.example".into()],
                KEY.as_bytes(),
                "T2",
            )
            .unwrap();
        let text = fs::read_to_string(dir.join("credentials.json")).unwrap();
        assert!(
            !text.contains("tok-0123456789") && !text.contains("AAAA"),
            "{text}"
        );
        assert_eq!(vault.get("forge").unwrap().unwrap(), b"tok-0123456789");
        // By name, hosts sorted and without repeats, nothing attached.
        let listed = store.list();
        assert_eq!(listed[0].name, "deploy");
        assert_eq!(listed[0].hosts, ["a.example", "b.example"]);
        assert!(listed[1].attached_to.is_empty());
        // A second store reads the same names.
        let again = Store::open(&dir, vault);
        assert_eq!(again.list().len(), 2);
        assert_eq!(
            again.add(
                "forge",
                CredentialKind::Token,
                &["x".into()],
                b"another-token",
                "T3"
            ),
            Err(AddError::Taken)
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn values_must_fit_their_kind() {
        assert!(check_value(CredentialKind::Token, b"").is_err());
        assert!(check_value(CredentialKind::Token, b"short").is_err());
        assert!(check_value(CredentialKind::Token, b"two words here").is_err());
        assert!(check_value(CredentialKind::Token, b"line\nbreak-here").is_err());
        assert!(check_value(CredentialKind::Token, b"ghp_0123456789").is_ok());
        assert!(check_value(
            CredentialKind::Ssh,
            b"-----BEGIN RSA PRIVATE KEY-----\nx\n-----END RSA PRIVATE KEY-----"
        )
        .is_err());
        assert!(check_value(CredentialKind::Ssh, KEY.as_bytes()).is_ok());
        assert!(check_value(CredentialKind::Token, &vec![b'a'; 16 * 1024 + 1]).is_err());
    }

    #[test]
    fn an_ssh_key_with_a_passphrase_is_refused() {
        let dir = home("keys");
        let make = |passphrase: &str, name: &str| {
            let path = dir.join(name);
            let status = std::process::Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-C", "t", "-N", passphrase, "-f"])
                .arg(&path)
                .status();
            status
                .ok()
                .filter(|s| s.success())
                .map(|_| fs::read(&path).unwrap())
        };
        let (Some(plain), Some(locked)) = (make("", "plain"), make("secret phrase", "locked"))
        else {
            eprintln!("ssh-keygen is not here; skipped");
            return;
        };
        assert_eq!(check_ssh_key_unprotected(&plain), Ok(()));
        assert!(check_ssh_key_unprotected(&locked)
            .unwrap_err()
            .contains("passphrase"));
        assert!(check_ssh_key_unprotected(KEY.as_bytes()).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_vault_that_refuses_leaves_nothing_registered() {
        let dir = home("novault");
        let store = Store::open(&dir, Arc::new(NoVault));
        assert!(matches!(
            store.add(
                "forge",
                CredentialKind::Token,
                &["h".into()],
                b"tok-0123456789",
                "T"
            ),
            Err(AddError::Vault(_))
        ));
        assert!(store.list().is_empty());
        assert!(!dir.join("credentials.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tokens_attached_anywhere_are_masked_and_ssh_keys_are_not() {
        let dir = home("mask");
        let store = Store::open(&dir, Arc::new(MemoryVault::default()));
        store
            .add(
                "forge",
                CredentialKind::Token,
                &["h".into()],
                b"tok-0123456789",
                "T",
            )
            .unwrap();
        store
            .add(
                "deploy",
                CredentialKind::Ssh,
                &["h".into()],
                KEY.as_bytes(),
                "T",
            )
            .unwrap();
        let masker = store.masker();
        assert_eq!(masker.mask_str("x tok-0123456789"), "x tok-0123456789");
        store.mark_attached("dev", "forge");
        store.mark_attached("web", "forge");
        store.mark_attached("dev", "deploy");
        assert_eq!(masker.mask_str("x tok-0123456789"), "x [credential:forge]");
        assert_eq!(masker.mask_str("AAAA"), "AAAA");
        assert_eq!(store.list()[1].attached_to, ["dev", "web"]);
        // Off one workspace it is still on the other: still masked.
        assert!(store.mark_detached("dev", "forge"));
        assert!(!store.mark_detached("dev", "forge"));
        assert_eq!(masker.mask_str("tok-0123456789"), "[credential:forge]");
        assert_eq!(store.clear("web"), BTreeSet::from(["forge".to_string()]));
        assert_eq!(masker.mask_str("tok-0123456789"), "tok-0123456789");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn removing_takes_it_off_everywhere_and_out_of_the_vault() {
        let dir = home("rm");
        let vault = Arc::new(MemoryVault::default());
        let store = Store::open(&dir, vault.clone());
        store
            .add(
                "forge",
                CredentialKind::Token,
                &["h".into()],
                b"tok-0123456789",
                "T",
            )
            .unwrap();
        store.mark_attached("dev", "forge");
        store.mark_attached("web", "forge");
        assert_eq!(
            store.remove("forge").unwrap(),
            Some(vec!["dev".to_string(), "web".to_string()])
        );
        assert!(store.list().is_empty());
        assert_eq!(vault.get("forge").unwrap(), None);
        assert!(store.attached_to("dev").is_empty());
        assert_eq!(store.masker().mask_str("tok-0123456789"), "tok-0123456789");
        assert_eq!(store.remove("forge").unwrap(), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_entries_write_leaves_no_temporary_file() {
        struct TempDir(PathBuf);
        impl TempDir {
            fn new(tag: &str) -> Self {
                let path = std::env::temp_dir()
                    .join(format!("sysemble-cred-temp-{}-{tag}", std::process::id()));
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

        let dir = TempDir::new("write-temp");
        let path = dir.0.join("credentials.json");
        fs::create_dir(&path).unwrap();
        assert!(write_entries(&path, &[]).is_err());
        let names: Vec<String> = fs::read_dir(&dir.0)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp"))
            .collect();
        assert!(names.is_empty(), "temporary files left: {names:?}");

        fs::remove_dir(&path).unwrap();
        write_entries(&path, &[]).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"[]");
        fs::remove_dir_all(&dir.0).unwrap();
    }
}
