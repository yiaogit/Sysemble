//! Alpine package database (`/lib/apk/db/installed`).
//!
//! The database is a plain text file of records separated by blank lines:
//! `P:` package, `V:` version, `A:` architecture, `F:` directory and `R:` a
//! file or directory relative to the last `F:`. No `apk` binary is involved.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use super::{Adapter, Database, PackageInfo};

pub struct Apk;

impl Adapter for Apk {
    fn manager(&self) -> &'static str {
        "apk"
    }

    fn database_hint(&self) -> &'static str {
        "/lib/apk/db/installed"
    }

    fn load(&self, root: &Path) -> Result<Option<Database>, String> {
        let database_path = root.join("lib/apk/db/installed");
        if !database_path.is_file() {
            return Ok(None);
        }
        let text = fs::read_to_string(&database_path)
            .map_err(|err| format!("read {}: {err}", database_path.display()))?;

        let mut packages: BTreeMap<String, PackageInfo> = BTreeMap::new();
        let mut owners: HashMap<Vec<u8>, String> = HashMap::new();
        for block in text.split("\n\n") {
            let mut name = String::new();
            let mut version = String::new();
            let mut arch = String::new();
            let mut files: Vec<Vec<u8>> = Vec::new();
            let mut directory = String::new();
            for line in block.lines() {
                let bytes = line.as_bytes();
                if bytes.len() < 2 || bytes[1] != b':' {
                    continue;
                }
                let value = &line[2..];
                match bytes[0] {
                    b'P' => name = value.to_string(),
                    b'V' => version = value.to_string(),
                    b'A' => arch = value.to_string(),
                    b'F' => directory = value.to_string(),
                    b'R' => {
                        let path = if directory.is_empty() {
                            format!("/{value}")
                        } else {
                            format!("/{directory}/{value}")
                        };
                        files.push(path.trim_end_matches('/').as_bytes().to_vec());
                    }
                    _ => {}
                }
            }
            if name.is_empty() {
                continue;
            }
            for path in &files {
                owners.insert(path.clone(), name.clone());
            }
            packages.insert(
                name.clone(),
                PackageInfo {
                    name,
                    version,
                    arch,
                    files,
                },
            );
        }
        if packages.is_empty() {
            return Err("installed database parsed but it lists no packages".to_string());
        }
        Ok(Some(Database {
            manager: "apk",
            packages,
            owners,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_records_and_relative_files() {
        let root =
            std::env::temp_dir().join(format!("sysemble-guest-apk-parse-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("lib/apk/db")).unwrap();
        fs::write(
            root.join("lib/apk/db/installed"),
            "P:musl\nV:1.2.5-r0\nA:aarch64\nF:lib\nR:ld-musl-aarch64.so.1\n\n\
             P:tree\nV:2.1.1-r0\nA:aarch64\nF:usr/bin\nR:tree\nF:usr/share/doc/tree\nR:README\n\n",
        )
        .unwrap();
        let database = Apk.load(&root).unwrap().unwrap();
        assert_eq!(database.packages.len(), 2);
        let tree = &database.packages["tree"];
        assert_eq!(tree.version, "2.1.1-r0");
        assert_eq!(
            tree.files,
            vec![
                b"/usr/bin/tree".to_vec(),
                b"/usr/share/doc/tree/README".to_vec()
            ]
        );
        assert_eq!(
            database
                .owners
                .get(b"/lib/ld-musl-aarch64.so.1".as_slice())
                .map(String::as_str),
            Some("musl")
        );
        let _ = fs::remove_dir_all(root);
    }
}
