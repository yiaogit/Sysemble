//! Debian / Ubuntu package database (`/var/lib/dpkg`).
//!
//! `/var/lib/dpkg/status` lists installed packages; `/var/lib/dpkg/info/*.list`
//! lists the files each package owns. Both are plain text files on the disk, so
//! this works offline and does not run `dpkg`.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use super::{Adapter, Database, PackageInfo};

pub struct Dpkg;

impl Adapter for Dpkg {
    fn manager(&self) -> &'static str {
        "dpkg"
    }

    fn database_hint(&self) -> &'static str {
        "/var/lib/dpkg/status"
    }

    fn load(&self, root: &Path) -> Result<Option<Database>, String> {
        let status_path = root.join("var/lib/dpkg/status");
        if !status_path.is_file() {
            return Ok(None);
        }
        let text = fs::read_to_string(&status_path)
            .map_err(|err| format!("read {}: {err}", status_path.display()))?;

        let mut packages: BTreeMap<String, PackageInfo> = BTreeMap::new();
        for block in text.split("\n\n") {
            let mut name = String::new();
            let mut version = String::new();
            let mut arch = String::new();
            let mut installed = false;
            for line in block.lines() {
                // Continuation lines of a multi-line field start with a space.
                if line.starts_with(' ') {
                    continue;
                }
                let Some((key, value)) = line.split_once(':') else {
                    continue;
                };
                let value = value.trim();
                match key.trim() {
                    "Package" => name = value.to_string(),
                    "Version" => version = value.to_string(),
                    "Architecture" => arch = value.to_string(),
                    "Status" => {
                        // "want flag status", for example "install ok installed".
                        installed = value.split_whitespace().nth(2) == Some("installed");
                    }
                    _ => {}
                }
            }
            if name.is_empty() || !installed {
                continue;
            }
            packages.insert(
                name.clone(),
                PackageInfo {
                    name,
                    version,
                    arch,
                    files: Vec::new(),
                },
            );
        }
        if packages.is_empty() {
            return Err("status parsed but it lists no installed packages".to_string());
        }

        let mut owners: HashMap<Vec<u8>, String> = HashMap::new();
        let info_dir = root.join("var/lib/dpkg/info");
        if let Ok(entries) = fs::read_dir(&info_dir) {
            for entry in entries.flatten() {
                let file_name = entry.file_name();
                let Some(file_name) = file_name.to_str() else {
                    continue;
                };
                let Some(stem) = file_name.strip_suffix(".list") else {
                    continue;
                };
                // Multi-arch databases use `name:arch.list`.
                let package_name = stem.split(':').next().unwrap_or(stem);
                let Some(package) = packages.get_mut(package_name) else {
                    continue;
                };
                let Ok(contents) = fs::read_to_string(entry.path()) else {
                    continue;
                };
                for line in contents.lines() {
                    let path = line.trim_end_matches('/');
                    // dpkg lists the root itself as "/."; it owns no entry we
                    // scan (the scanner never yields the root).
                    if path.is_empty() || !path.starts_with('/') || path == "/." || path == "/" {
                        continue;
                    }
                    let bytes = path.as_bytes().to_vec();
                    package.files.push(bytes.clone());
                    owners
                        .entry(bytes)
                        .or_insert_with(|| package_name.to_string());
                }
            }
        }

        Ok(Some(Database {
            manager: "dpkg",
            packages,
            owners,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sysemble-guest-dpkg-{}-{}",
            std::process::id(),
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("var/lib/dpkg/info")).unwrap();
        dir
    }

    #[test]
    fn parses_installed_packages_and_owned_files() {
        let root = temp_dir("parse");
        fs::write(
            root.join("var/lib/dpkg/status"),
            "Package: basesystem\nStatus: install ok installed\nVersion: 13-1\nArchitecture: all\n\n\
             Package: tree\nStatus: install ok installed\nVersion: 2.2.1-1\nArchitecture: arm64\n\n\
             Package: removed\nStatus: deinstall ok config-files\nVersion: 1\n\n",
        )
        .unwrap();
        fs::write(
            root.join("var/lib/dpkg/info/tree.list"),
            "/.\n/usr\n/usr/bin\n/usr/bin/tree\n/usr/share/doc/tree/\n",
        )
        .unwrap();
        fs::write(root.join("var/lib/dpkg/info/tree:arm64.list"), "").unwrap();
        let database = Dpkg.load(&root).unwrap().unwrap();
        assert_eq!(database.manager, "dpkg");
        assert_eq!(database.packages.len(), 2);
        assert!(!database.packages.contains_key("removed"));
        let tree = &database.packages["tree"];
        assert_eq!(tree.version, "2.2.1-1");
        assert_eq!(
            tree.files,
            vec![
                b"/usr".to_vec(),
                b"/usr/bin".to_vec(),
                b"/usr/bin/tree".to_vec(),
                b"/usr/share/doc/tree".to_vec(),
            ]
        );
        assert_eq!(
            database
                .owners
                .get(b"/usr/bin/tree".as_slice())
                .map(String::as_str),
            Some("tree")
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn missing_database_is_not_an_error() {
        let root =
            std::env::temp_dir().join(format!("sysemble-guest-dpkg-none-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        assert!(Dpkg.load(&root).unwrap().is_none());
        let _ = fs::remove_dir_all(root);
    }
}
