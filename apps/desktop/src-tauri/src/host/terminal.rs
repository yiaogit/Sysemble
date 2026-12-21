//! "Open a terminal" for a workspace the user controls (design 0021 §2.5).
//!
//! The host writes a small script that logs in to the workspace and hands
//! it to the system's terminal program. The script holds the path of the
//! workspace's key, never the key. It is built from the fields of
//! `env.status`, each one checked and quoted here; the ready-made command
//! string in the status is for people to read and is not used.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// Why no script could be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unusable(pub String);

fn single_quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn text<'a>(ssh: &'a Value, field: &str) -> Result<&'a str, Unusable> {
    ssh.get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Unusable(format!("the workspace's login has no `{field}`")))
}

/// The script for the `ssh` object of an `env.status` result.
pub fn script(ssh: &Value) -> Result<String, Unusable> {
    let host = text(ssh, "host")?;
    if !host
        .chars()
        .all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':')
    {
        return Err(Unusable("the workspace's address is not an address".into()));
    }
    let user = text(ssh, "user")?;
    let user_ok = user
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && !user.starts_with('-');
    if !user_ok {
        return Err(Unusable(
            "the workspace's user name is not a user name".into(),
        ));
    }
    let port = ssh
        .get("port")
        .and_then(Value::as_u64)
        .filter(|port| (1..=65535).contains(port))
        .ok_or_else(|| Unusable("the workspace's login has no port".into()))?;
    let key = text(ssh, "key")?;
    let known_hosts = text(ssh, "known_hosts")?;
    for path in [key, known_hosts] {
        // No double quote, backslash or line break: the `-o` value is read
        // once more by ssh, like a line of its configuration file.
        if !path.starts_with('/') || path.contains(['"', '\\', '\n', '\r']) {
            return Err(Unusable(
                "a path of the workspace's login cannot be used".into(),
            ));
        }
    }
    // An `-o` value is read like a line of the configuration file: a path
    // with a space in it has to be in double quotes there.
    let known = format!("UserKnownHostsFile=\"{known_hosts}\"");
    Ok(format!(
        "#!/bin/sh\nexec ssh -i {} -p {port} -o StrictHostKeyChecking=yes -o {} {}\n",
        single_quoted(key),
        single_quoted(&known),
        single_quoted(&format!("{user}@{host}")),
    ))
}

/// Write the script for one workspace under the runtime's home, readable
/// and runnable by the owner only.
pub fn write(home: &Path, env: &str, script: &str) -> io::Result<PathBuf> {
    let directory = home.join("run");
    fs::create_dir_all(&directory)?;
    let path = directory.join(format!("terminal-{env}.command"));
    let temporary = directory.join(format!(".terminal-{env}.{}", std::process::id()));
    let written = (|| -> io::Result<()> {
        fs::write(&temporary, script)?;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o700))?;
        fs::rename(&temporary, &path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written?;
    Ok(path)
}

/// Hand the script to the system's terminal program.
#[cfg(target_os = "macos")]
pub fn open(path: &Path) -> io::Result<()> {
    let status = std::process::Command::new("/usr/bin/open")
        .arg("-a")
        .arg("Terminal")
        .arg(path)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "the terminal program was not started ({status})"
        )))
    }
}

#[cfg(not(target_os = "macos"))]
pub fn open(_path: &Path) -> io::Result<()> {
    Err(io::Error::other("opening a terminal is only done on macOS"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("sysemble-terminal-{}-{tag}", std::process::id()));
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

    fn ssh() -> Value {
        json!({
            "host": "192.168.64.200", "port": 22, "user": "dev",
            "key": "/Users/a/Library/Application Support/Sysemble/workspaces/dev/ssh/id_ed25519",
            "known_hosts": "/Users/a/Library/Application Support/Sysemble/workspaces/dev/ssh/known_hosts",
            "command": "ssh -i ignored"
        })
    }

    #[test]
    fn the_script_logs_in_with_the_key_path_and_the_pinned_host_key() {
        let script = script(&ssh()).unwrap();
        assert_eq!(
            script,
            "#!/bin/sh\nexec ssh -i '/Users/a/Library/Application Support/Sysemble/workspaces/dev/ssh/id_ed25519' \
             -p 22 -o StrictHostKeyChecking=yes \
             -o 'UserKnownHostsFile=\"/Users/a/Library/Application Support/Sysemble/workspaces/dev/ssh/known_hosts\"' \
             'dev@192.168.64.200'\n"
        );
        // The ready-made command string is not what is run.
        assert!(!script.contains("ignored"));
    }

    #[test]
    fn a_login_that_does_not_look_like_one_gives_no_script() {
        for (field, value) in [
            ("host", json!("host; rm -rf /")),
            ("host", json!("")),
            ("user", json!("-oProxyCommand=x")),
            ("user", json!("dev user")),
            ("port", json!(0)),
            ("port", json!("22")),
            ("key", json!("relative/key")),
            ("key", json!("/tmp/a\"b")),
            ("known_hosts", json!("/tmp/a\nb")),
            ("known_hosts", json!("/tmp/a\\b")),
            ("key", json!("/tmp/a\\b")),
        ] {
            let mut ssh = ssh();
            ssh[field] = value.clone();
            assert!(script(&ssh).is_err(), "{field} = {value}");
        }
        let mut missing = ssh();
        missing.as_object_mut().unwrap().remove("key");
        assert!(script(&missing).is_err());
    }

    #[test]
    fn a_quote_in_a_path_cannot_end_the_quoting() {
        let mut ssh = ssh();
        ssh["key"] = json!("/tmp/it's/key");
        let script = script(&ssh).unwrap();
        assert!(script.contains("-i '/tmp/it'\\''s/key' "), "{script}");
    }

    #[test]
    fn the_script_file_is_the_owners_alone() {
        let home = TempDir::new("owner");
        let path = write(&home.0, "dev", "#!/bin/sh\n").unwrap();
        assert_eq!(path, home.0.join("run/terminal-dev.command"));
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert_eq!(fs::read_to_string(&path).unwrap(), "#!/bin/sh\n");
        // Written again: replaced, nothing left beside it.
        write(&home.0, "dev", "#!/bin/sh\n# two\n").unwrap();
        let names: Vec<_> = fs::read_dir(home.0.join("run"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn a_failed_script_write_leaves_no_temporary_file() {
        let home = TempDir::new("write-failure");
        let temporary = home
            .0
            .join("run")
            .join(format!(".terminal-dev.{}", std::process::id()));
        fs::create_dir_all(home.0.join("run")).unwrap();
        fs::create_dir(&temporary).unwrap();
        assert!(write(&home.0, "dev", "#!/bin/sh\n").is_err());
        assert!(temporary.is_dir(), "the pre-existing blocker was removed");
        assert!(!home.0.join("run/terminal-dev.command").exists());

        fs::remove_dir(&temporary).unwrap();
        let target = home.0.join("run/terminal-dev.command");
        fs::create_dir(&target).unwrap();
        assert!(write(&home.0, "dev", "#!/bin/sh\n").is_err());
        assert!(target.is_dir());
        assert!(!temporary.exists(), "temporary script file was left behind");
    }
}
