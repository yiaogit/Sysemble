//! Runtime home resolution and the K2 directory layout.

use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Environment variable that overrides the runtime home.
pub const HOME_ENV: &str = "SYSEMBLE_HOME";

/// Test/integration override for the short-socket directory. Production uses
/// `/tmp/sysemble-<uid>/`.
pub const SHORT_SOCKET_ROOT_ENV: &str = "SYSEMBLE_SHORT_SOCKET_ROOT";

/// Default runtime home: `~/Library/Application Support/Sysemble` on macOS
/// (contract K2). On other hosts `$XDG_DATA_HOME/sysemble` or
/// `~/.local/share/sysemble` is used instead; the CI Linux run always sets
/// `SYSEMBLE_HOME`.
pub fn default_home() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if cfg!(target_os = "macos") {
            return home
                .join("Library")
                .join("Application Support")
                .join("Sysemble");
        }
        if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
            return PathBuf::from(data).join("sysemble");
        }
        return home.join(".local").join("share").join("sysemble");
    }
    PathBuf::from(".sysemble")
}

/// Resolve the home from `SYSEMBLE_HOME`, falling back to [`default_home`].
pub fn home_from_env() -> PathBuf {
    match std::env::var_os(HOME_ENV) {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => default_home(),
    }
}

/// Paths owned by one runtime instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeLayout {
    root: PathBuf,
}

fn short_socket_root() -> PathBuf {
    match std::env::var_os(SHORT_SOCKET_ROOT_ENV) {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => PathBuf::from(format!("/tmp/sysemble-{}", unsafe { libc::getuid() })),
    }
}

impl HomeLayout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Layout at [`home_from_env`].
    pub fn from_env() -> Self {
        Self::new(home_from_env())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn run_dir(&self) -> PathBuf {
        self.root.join("run")
    }

    /// `run/api.sock`, or the short `/tmp/sysemble-<uid>/api-<digest>.sock`
    /// form when the default path is at least 100 bytes (K16).
    pub fn socket_path(&self) -> PathBuf {
        let normal = self.run_dir().join("api.sock");
        if normal.as_os_str().as_bytes().len() < 100 {
            return normal;
        }
        let normalized = std::fs::canonicalize(&self.root)
            .or_else(|_| std::path::absolute(&self.root))
            .unwrap_or_else(|_| self.root.clone());
        let digest = crate::oplog::sha256_hex(normalized.as_os_str().as_bytes());
        short_socket_root().join(format!("api-{}.sock", &digest[..8]))
    }

    /// Where the socket of an open target display is made (design 0023
    /// §3), without its last part: `run/display-`, which the caller ends
    /// with 16 characters of its own and `.sock`; or, when that would be
    /// at least 100 bytes, `/tmp/sysemble-<uid>/display-<digest>-` — the
    /// same short directory and the same mark of this home as the API
    /// socket's short form (K16).
    pub fn display_socket_stem(&self) -> PathBuf {
        const OWN_PART: usize = 16 + ".sock".len();
        let normal = self.run_dir().join("display-");
        if normal.as_os_str().as_bytes().len() + OWN_PART < 100 {
            return normal;
        }
        let normalized = std::fs::canonicalize(&self.root)
            .or_else(|_| std::path::absolute(&self.root))
            .unwrap_or_else(|_| self.root.clone());
        let digest = crate::oplog::sha256_hex(normalized.as_os_str().as_bytes());
        short_socket_root().join(format!("display-{}-", &digest[..8]))
    }

    /// Where the socket files of peer targets' networks are made (MP
    /// contract item 10, revision 2), without their last part, the same way
    /// as [`display_socket_stem`](Self::display_socket_stem): `run/peer-`,
    /// which the caller ends with 16 characters of the target's identity
    /// and `.sock`; or, when that would be at least 100 bytes,
    /// `/tmp/sysemble-<uid>/peer-<digest>-`.
    pub fn peer_socket_stem(&self) -> PathBuf {
        const OWN_PART: usize = 16 + ".sock".len();
        let normal = self.run_dir().join("peer-");
        if normal.as_os_str().as_bytes().len() + OWN_PART < 100 {
            return normal;
        }
        let normalized = std::fs::canonicalize(&self.root)
            .or_else(|_| std::path::absolute(&self.root))
            .unwrap_or_else(|_| self.root.clone());
        let digest = crate::oplog::sha256_hex(normalized.as_os_str().as_bytes());
        short_socket_root().join(format!("peer-{}-", &digest[..8]))
    }

    /// Remove the socket files of peer targets' networks left by an earlier
    /// run (none of their machines is running now). The files removed, by
    /// path.
    pub fn sweep_peer_sockets(&self) -> Vec<PathBuf> {
        let stem = self.peer_socket_stem();
        let (Some(dir), Some(prefix)) = (stem.parent(), stem.file_name()) else {
            return Vec::new();
        };
        let prefix = prefix.as_bytes();
        let mut removed = Vec::new();
        let Ok(entries) = fs::read_dir(dir) else {
            return removed;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.as_bytes();
            // `<prefix><16 hexadecimal>.sock` and nothing else.
            let ours = name.len() == prefix.len() + 16 + 5
                && name.starts_with(prefix)
                && name.ends_with(b".sock")
                && name[prefix.len()..prefix.len() + 16]
                    .iter()
                    .all(u8::is_ascii_hexdigit);
            if ours && fs::remove_file(entry.path()).is_ok() {
                removed.push(entry.path());
            }
        }
        removed
    }

    /// Diagnostic record of the actual API socket location (written by
    /// [`HomeLayout::ensure`]); only present for the short form.
    pub fn socket_location_file(&self) -> PathBuf {
        self.run_dir().join("api.sock.path")
    }

    /// `run/app.lock` (contract K2).
    pub fn lock_path(&self) -> PathBuf {
        self.run_dir().join("app.lock")
    }

    pub fn oplog_dir(&self) -> PathBuf {
        self.root.join("oplog")
    }

    /// Create the home and `run/`, and force `run/` to mode 0700 (K2).
    pub fn ensure(&self) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        let run = self.run_dir();
        fs::create_dir_all(&run)?;
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700))?;
        let socket = self.socket_path();
        if socket != run.join("api.sock") {
            if let Some(parent) = socket.parent() {
                crate::exec::ssh::ensure_private_directory(parent)
                    .map_err(|error| io::Error::other(error.to_string()))?;
            }
            fs::write(
                self.socket_location_file(),
                format!("{}\n", socket.display()),
            )?;
            fs::set_permissions(
                self.socket_location_file(),
                fs::Permissions::from_mode(0o600),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static SHORT_ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn a_display_socket_is_under_run_or_short_when_that_is_too_long() {
        let near = HomeLayout::new("/tmp/h");
        assert_eq!(
            near.display_socket_stem(),
            PathBuf::from("/tmp/h/run/display-")
        );
        let _env_lock = SHORT_ENV_LOCK.lock().unwrap();
        let previous = std::env::var_os(SHORT_SOCKET_ROOT_ENV);
        std::env::set_var(SHORT_SOCKET_ROOT_ENV, "/tmp/sys-short");
        // 66 bytes of home: with `/run/display-`, 16 characters and
        // `.sock` that is 100.
        let far = HomeLayout::new(format!("/tmp/{}", "h".repeat(61)));
        let stem = far.display_socket_stem();
        let other = HomeLayout::new(format!("/tmp/{}", "g".repeat(61))).display_socket_stem();
        // One byte less of home is still under `run/`.
        let edge = HomeLayout::new(format!("/tmp/{}", "h".repeat(60))).display_socket_stem();
        match previous {
            Some(value) => std::env::set_var(SHORT_SOCKET_ROOT_ENV, value),
            None => std::env::remove_var(SHORT_SOCKET_ROOT_ENV),
        }
        let text = stem.to_string_lossy().into_owned();
        assert!(text.starts_with("/tmp/sys-short/display-"), "{text}");
        assert!(text.ends_with('-'), "{text}");
        assert_eq!(text.len(), "/tmp/sys-short/display-".len() + 9, "{text}");
        // Two homes never share a stem.
        assert_ne!(stem, other);
        assert!(edge.starts_with("/tmp/"), "{}", edge.display());
        assert!(edge.ends_with("run/display-"), "{}", edge.display());
    }

    #[test]
    fn peer_sockets_are_under_run_or_short_and_only_theirs_are_swept() {
        let near = HomeLayout::new("/tmp/h");
        assert_eq!(near.peer_socket_stem(), PathBuf::from("/tmp/h/run/peer-"));
        let _env_lock = SHORT_ENV_LOCK.lock().unwrap();
        let previous = std::env::var_os(SHORT_SOCKET_ROOT_ENV);
        std::env::set_var(SHORT_SOCKET_ROOT_ENV, "/tmp/sys-short");
        // With `/run/peer-`, 16 characters and `.sock`: 100 bytes.
        let far = HomeLayout::new(format!("/tmp/{}", "h".repeat(64))).peer_socket_stem();
        let edge = HomeLayout::new(format!("/tmp/{}", "h".repeat(63))).peer_socket_stem();
        match previous {
            Some(value) => std::env::set_var(SHORT_SOCKET_ROOT_ENV, value),
            None => std::env::remove_var(SHORT_SOCKET_ROOT_ENV),
        }
        let text = far.to_string_lossy().into_owned();
        assert!(text.starts_with("/tmp/sys-short/peer-"), "{text}");
        assert_eq!(text.len(), "/tmp/sys-short/peer-".len() + 9, "{text}");
        assert!(edge.ends_with("run/peer-"), "{}", edge.display());

        let root = PathBuf::from(format!("/tmp/sx-ps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let layout = HomeLayout::new(&root);
        std::fs::create_dir_all(layout.run_dir()).unwrap();
        let run = layout.run_dir();
        let theirs = run.join("peer-0123456789abcdef.sock");
        let others = [
            run.join("api.sock"),
            run.join("peer-0123456789abcdef.sock.keep"),
            run.join("peer-0123.sock"),
            run.join("peer-0123456789abcdeg.sock"),
            run.join("display-0123456789abcdef.sock"),
        ];
        std::fs::write(&theirs, b"").unwrap();
        for other in &others {
            std::fs::write(other, b"").unwrap();
        }
        assert_eq!(layout.sweep_peer_sockets(), vec![theirs.clone()]);
        assert!(!theirs.exists());
        for other in &others {
            assert!(other.exists(), "{}", other.display());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn long_home_uses_a_short_socket_and_records_it() {
        let _env_lock = SHORT_ENV_LOCK.lock().unwrap();
        let previous = std::env::var_os(SHORT_SOCKET_ROOT_ENV);
        let short_root = PathBuf::from(format!(
            "/tmp/sys-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        ));
        std::env::set_var(SHORT_SOCKET_ROOT_ENV, &short_root);
        let root = std::env::temp_dir().join(format!(
            "sysemble-long-home-{}-with spaces and a deliberately long suffix that keeps growing past one hundred bytes so the short socket path must be used",
            std::process::id()
        ));
        let layout = HomeLayout::new(&root);
        layout.ensure().unwrap();
        let socket = layout.socket_path();
        assert!(
            socket.as_os_str().as_bytes().len() < 100,
            "{}",
            socket.display()
        );
        assert!(socket.starts_with(&short_root));
        let recorded = std::fs::read_to_string(layout.socket_location_file()).unwrap();
        assert_eq!(recorded.trim(), socket.display().to_string());
        let other = HomeLayout::new(root.with_file_name(format!(
            "another-long-home-{}-with spaces and another deliberately long suffix that also exceeds one hundred bytes",
            std::process::id()
        )));
        assert!(other.socket_path().starts_with(&short_root));
        assert_ne!(layout.socket_path(), other.socket_path());
        match previous {
            Some(value) => std::env::set_var(SHORT_SOCKET_ROOT_ENV, value),
            None => std::env::remove_var(SHORT_SOCKET_ROOT_ENV),
        }
        let _ = std::fs::remove_dir_all(short_root);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn socket_path_boundary_is_99_normal_and_100_short() {
        let _env_lock = SHORT_ENV_LOCK.lock().unwrap();
        let previous = std::env::var_os(SHORT_SOCKET_ROOT_ENV);
        let short_root = PathBuf::from(format!("/tmp/sysb-{}", std::process::id()));
        std::env::set_var(SHORT_SOCKET_ROOT_ENV, &short_root);
        let suffix = "/run/api.sock";
        for (length, should_be_short) in [(99usize, false), (100usize, true)] {
            let prefix = format!("/tmp/sysbnd-{}", std::process::id());
            let root_len = length - suffix.len();
            assert!(root_len > prefix.len());
            let root = format!("{prefix}{}", "x".repeat(root_len - prefix.len()));
            assert_eq!(root.len() + suffix.len(), length);
            let layout = HomeLayout::new(&root);
            let socket = layout.socket_path();
            if should_be_short {
                assert!(socket.starts_with(&short_root), "{}", socket.display());
                assert_eq!(
                    socket.as_os_str().as_bytes().len(),
                    short_root.as_os_str().as_bytes().len() + "/api-12345678.sock".len()
                );
            } else {
                assert_eq!(socket, layout.run_dir().join("api.sock"));
            }
        }
        match previous {
            Some(value) => std::env::set_var(SHORT_SOCKET_ROOT_ENV, value),
            None => std::env::remove_var(SHORT_SOCKET_ROOT_ENV),
        }
        let _ = std::fs::remove_dir_all(short_root);
    }

    #[test]
    fn layout_paths_match_the_contract() {
        let layout = HomeLayout::new("/tmp/sysemble-home");
        assert_eq!(
            layout.socket_path(),
            Path::new("/tmp/sysemble-home/run/api.sock")
        );
        assert_eq!(
            layout.lock_path(),
            Path::new("/tmp/sysemble-home/run/app.lock")
        );
        assert_eq!(layout.oplog_dir(), Path::new("/tmp/sysemble-home/oplog"));
    }
}
