//! Package-database adapters. Each adapter is optional: if the database type
//! is not recognised (or not implemented), package comparison is skipped and
//! said so in the output. Files owned by a changed package are folded into the
//! package change instead of being reported individually.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct PkgInfo {
    pub name: String,
    pub version: String,
    pub arch: String,
    pub files: Vec<Vec<u8>>,
}

pub struct PackageSet {
    pub adapter: String,
    pub status: String,
    pub detail: String,
    pub packages: BTreeMap<String, PkgInfo>,
    pub owners: HashMap<Vec<u8>, String>,
}

#[derive(Clone, Debug)]
pub struct PkgChange {
    pub name: String,
    pub version: String,
    pub arch: String,
    pub file_count: usize,
}

#[derive(Clone, Debug)]
pub struct PkgUpgrade {
    pub name: String,
    pub from: String,
    pub to: String,
}

pub struct PackageDiff {
    pub adapter: String,
    pub status: String,
    pub detail: String,
    pub added: Vec<PkgChange>,
    pub removed: Vec<PkgChange>,
    pub upgraded: Vec<PkgUpgrade>,
    /// path -> package whose change explains this file change
    pub fold: HashMap<Vec<u8>, String>,
    /// package-state directories that should not be re-reported as files
    pub suppress: Vec<Vec<u8>>,
    pub notes: Vec<String>,
}

fn err_set(adapter: &str, status: &str, detail: String) -> PackageSet {
    PackageSet {
        adapter: adapter.to_string(),
        status: status.to_string(),
        detail,
        packages: BTreeMap::new(),
        owners: HashMap::new(),
    }
}

pub fn detect(root: &Path) -> PackageSet {
    if root.join("var/lib/dpkg/status").is_file() {
        return match load_dpkg(root) {
            Ok(s) => s,
            Err(e) => err_set("dpkg", "parse_error", e),
        };
    }
    if root.join("lib/apk/db/installed").is_file() {
        return match load_apk(root) {
            Ok(s) => s,
            Err(e) => err_set("apk", "parse_error", e),
        };
    }
    if root.join("var/lib/pacman/local").is_dir() {
        return match load_pacman(root) {
            Ok(s) => s,
            Err(e) => err_set("pacman", "parse_error", e),
        };
    }
    if root.join("var/lib/rpm").is_dir() {
        return err_set(
            "rpm",
            "unsupported",
            "rpm database found at /var/lib/rpm, but this prototype has no rpm adapter \
             (needs a BDB/SQLite reader); package and owned-file folding skipped"
                .to_string(),
        );
    }
    err_set(
        "none",
        "not_found",
        "no package database recognised (looked for dpkg status, apk installed, \
         pacman local, rpm); package comparison skipped"
            .to_string(),
    )
}

fn read_text(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn load_dpkg(root: &Path) -> Result<PackageSet, String> {
    let status_path = root.join("var/lib/dpkg/status");
    let text = read_text(&status_path)?;
    let mut packages: BTreeMap<String, PkgInfo> = BTreeMap::new();
    for block in text.split("\n\n") {
        let mut name = String::new();
        let mut version = String::new();
        let mut arch = String::new();
        let mut state = String::new();
        for line in block.lines() {
            if line.starts_with(' ') {
                continue;
            }
            if let Some((k, v)) = line.split_once(':') {
                match k.trim() {
                    "Package" => name = v.trim().to_string(),
                    "Version" => version = v.trim().to_string(),
                    "Architecture" => arch = v.trim().to_string(),
                    "Status" => state = v.trim().to_string(),
                    _ => {}
                }
            }
        }
        if name.is_empty() || !state.contains("installed") {
            continue;
        }
        packages.insert(
            name.clone(),
            PkgInfo {
                name,
                version,
                arch,
                files: Vec::new(),
            },
        );
    }
    if packages.is_empty() {
        return Err("dpkg status parsed but no installed packages found".to_string());
    }

    let mut owners: HashMap<Vec<u8>, String> = HashMap::new();
    let info = root.join("var/lib/dpkg/info");
    let mut lists = 0usize;
    if let Ok(rd) = fs::read_dir(&info) {
        for ent in rd.flatten() {
            let fname = ent.file_name();
            let fname = fname.to_string_lossy();
            let Some(stem) = fname.strip_suffix(".list") else {
                continue;
            };
            let pkg_name = stem.split(':').next().unwrap_or(stem).to_string();
            let Some(pkg) = packages.get_mut(&pkg_name) else {
                continue;
            };
            lists += 1;
            let Ok(content) = fs::read_to_string(ent.path()) else {
                continue;
            };
            for line in content.lines() {
                let p = line.trim_end_matches('/');
                if !p.starts_with('/') || p.is_empty() {
                    continue;
                }
                let bytes = p.as_bytes().to_vec();
                pkg.files.push(bytes.clone());
                owners.entry(bytes).or_insert_with(|| pkg_name.clone());
            }
        }
    }
    Ok(PackageSet {
        adapter: "dpkg".to_string(),
        status: "ok".to_string(),
        detail: format!("{} packages, {} .list files", packages.len(), lists),
        packages,
        owners,
    })
}

fn load_apk(root: &Path) -> Result<PackageSet, String> {
    let text = read_text(&root.join("lib/apk/db/installed"))?;
    let mut packages: BTreeMap<String, PkgInfo> = BTreeMap::new();
    let mut owners: HashMap<Vec<u8>, String> = HashMap::new();
    for block in text.split("\n\n") {
        let mut name = String::new();
        let mut version = String::new();
        let mut arch = String::new();
        let mut files: Vec<Vec<u8>> = Vec::new();
        let mut curdir = String::new();
        for line in block.lines() {
            if line.len() < 2 || line.as_bytes()[1] != b':' {
                continue;
            }
            let val = &line[2..];
            match line.as_bytes()[0] {
                b'P' => name = val.to_string(),
                b'V' => version = val.to_string(),
                b'A' => arch = val.to_string(),
                b'F' => curdir = val.to_string(),
                b'R' => {
                    let path = if curdir.is_empty() {
                        format!("/{val}")
                    } else {
                        format!("/{curdir}/{val}")
                    };
                    files.push(path.into_bytes());
                }
                _ => {}
            }
        }
        if name.is_empty() {
            continue;
        }
        for f in &files {
            owners.insert(f.clone(), name.clone());
        }
        packages.insert(
            name.clone(),
            PkgInfo {
                name,
                version,
                arch,
                files,
            },
        );
    }
    if packages.is_empty() {
        return Err("apk installed database parsed but no packages found".to_string());
    }
    Ok(PackageSet {
        adapter: "apk".to_string(),
        status: "ok".to_string(),
        detail: format!("{} packages", packages.len()),
        packages,
        owners,
    })
}

fn load_pacman(root: &Path) -> Result<PackageSet, String> {
    let local = root.join("var/lib/pacman/local");
    let mut packages: BTreeMap<String, PkgInfo> = BTreeMap::new();
    let mut owners: HashMap<Vec<u8>, String> = HashMap::new();
    let rd = fs::read_dir(&local).map_err(|e| format!("read {}: {e}", local.display()))?;
    for ent in rd.flatten() {
        let dir = ent.path();
        if !dir.is_dir() {
            continue;
        }
        let desc = dir.join("desc");
        if !desc.is_file() {
            continue;
        }
        let text = read_text(&desc)?;
        let mut name = String::new();
        let mut version = String::new();
        let mut arch = String::new();
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            match line.trim() {
                "%NAME%" => name = lines.next().unwrap_or("").trim().to_string(),
                "%VERSION%" => version = lines.next().unwrap_or("").trim().to_string(),
                "%ARCH%" => arch = lines.next().unwrap_or("").trim().to_string(),
                _ => {}
            }
        }
        if name.is_empty() {
            continue;
        }
        let mut files = Vec::new();
        if let Ok(fl) = fs::read_to_string(dir.join("files")) {
            let mut in_files = false;
            for line in fl.lines() {
                if line.trim() == "%FILES%" {
                    in_files = true;
                    continue;
                }
                if !in_files || line.trim().is_empty() || line.starts_with('%') {
                    continue;
                }
                let p = format!("/{}", line.trim().trim_end_matches('/'));
                files.push(p.into_bytes());
            }
        }
        for f in &files {
            owners.insert(f.clone(), name.clone());
        }
        packages.insert(
            name.clone(),
            PkgInfo {
                name,
                version,
                arch,
                files,
            },
        );
    }
    if packages.is_empty() {
        return Err("pacman local database parsed but no packages found".to_string());
    }
    Ok(PackageSet {
        adapter: "pacman".to_string(),
        status: "ok".to_string(),
        detail: format!("{} packages", packages.len()),
        packages,
        owners,
    })
}

pub fn diff(before: &PackageSet, after: &PackageSet) -> PackageDiff {
    let mut notes = Vec::new();
    if before.status != "ok" || after.status != "ok" {
        let detail = if before.status != "ok" {
            before.detail.clone()
        } else {
            after.detail.clone()
        };
        return PackageDiff {
            adapter: if before.status != "ok" {
                before.adapter.clone()
            } else {
                after.adapter.clone()
            },
            status: if before.status == "unsupported" || after.status == "unsupported" {
                "unsupported".to_string()
            } else {
                "skipped".to_string()
            },
            detail,
            added: Vec::new(),
            removed: Vec::new(),
            upgraded: Vec::new(),
            fold: HashMap::new(),
            suppress: Vec::new(),
            notes,
        };
    }
    if before.adapter != after.adapter {
        return PackageDiff {
            adapter: format!("{}/{}", before.adapter, after.adapter),
            status: "skipped".to_string(),
            detail: format!(
                "package database type differs between checkpoints ({} vs {}); not compared",
                before.adapter, after.adapter
            ),
            added: Vec::new(),
            removed: Vec::new(),
            upgraded: Vec::new(),
            fold: HashMap::new(),
            suppress: Vec::new(),
            notes,
        };
    }

    let names: BTreeSet<&String> = before
        .packages
        .keys()
        .chain(after.packages.keys())
        .collect();
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut upgraded = Vec::new();
    let mut fold: HashMap<Vec<u8>, String> = HashMap::new();
    let mut upgraded_etc: usize = 0;

    for name in names {
        match (before.packages.get(name), after.packages.get(name)) {
            (None, Some(p)) => {
                added.push(PkgChange {
                    name: p.name.clone(),
                    version: p.version.clone(),
                    arch: p.arch.clone(),
                    file_count: p.files.len(),
                });
                for f in &p.files {
                    fold.insert(f.clone(), p.name.clone());
                }
            }
            (Some(p), None) => {
                removed.push(PkgChange {
                    name: p.name.clone(),
                    version: p.version.clone(),
                    arch: p.arch.clone(),
                    file_count: p.files.len(),
                });
                for f in &p.files {
                    fold.insert(f.clone(), p.name.clone());
                }
            }
            (Some(a), Some(b)) if a.version != b.version => {
                upgraded.push(PkgUpgrade {
                    name: a.name.clone(),
                    from: a.version.clone(),
                    to: b.version.clone(),
                });
                for f in &b.files {
                    if f.starts_with(b"/etc/") {
                        // Config files stay visible: an upgrade may replace a
                        // conffile, and the file diff is where that shows up.
                        upgraded_etc += 1;
                        continue;
                    }
                    fold.insert(f.clone(), b.name.clone());
                }
            }
            _ => {}
        }
    }
    if upgraded_etc > 0 {
        notes.push(format!(
            "{upgraded_etc} files under /etc belonging to upgraded packages are kept in the file category, not folded"
        ));
    }

    let suppress: Vec<Vec<u8>> = match before.adapter.as_str() {
        "dpkg" => vec![
            b"/var/lib/dpkg/".to_vec(),
            b"/var/lib/apt/".to_vec(),
            b"/var/cache/debconf/".to_vec(),
            b"/etc/apt/apt.conf.d/".to_vec(),
        ],
        "apk" => vec![
            b"/lib/apk/db/".to_vec(),
            b"/etc/apk/world".to_vec(),
            b"/var/cache/apk/".to_vec(),
        ],
        "pacman" => vec![
            b"/var/lib/pacman/".to_vec(),
            b"/var/cache/pacman/".to_vec(),
        ],
        _ => Vec::new(),
    };

    PackageDiff {
        adapter: before.adapter.clone(),
        status: "ok".to_string(),
        detail: format!(
            "{} -> {} packages",
            before.packages.len(),
            after.packages.len()
        ),
        added,
        removed,
        upgraded,
        fold,
        suppress,
        notes,
    }
}
