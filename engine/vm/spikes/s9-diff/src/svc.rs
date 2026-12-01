//! Service enablement adapters: systemd (.wants/.requires symlinks) and
//! OpenRC (/etc/runlevels). Unknown service managers are skipped, not guessed.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub struct ServiceSet {
    pub adapter: String,
    pub status: String,
    pub detail: String,
    pub enabled: BTreeSet<(String, String)>,
    /// Symlink paths that represent enablement (suppressed from the file list).
    pub paths: HashSet<Vec<u8>>,
}

pub struct ServiceDiff {
    pub adapter: String,
    pub status: String,
    pub detail: String,
    pub enabled: Vec<(String, String)>,
    pub disabled: Vec<(String, String)>,
    pub paths: HashSet<Vec<u8>>,
    pub notes: Vec<String>,
}

fn scan_systemd(root: &Path) -> (BTreeSet<(String, String)>, HashSet<Vec<u8>>) {
    let mut enabled = BTreeSet::new();
    let mut paths = HashSet::new();
    for base in ["etc/systemd/system", "etc/systemd/user"] {
        let dir = root.join(base);
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            let name = ent.file_name();
            let name_s = name.to_string_lossy();
            let Some(target) = name_s
                .strip_suffix(".wants")
                .or_else(|| name_s.strip_suffix(".requires"))
            else {
                continue;
            };
            let want_dir = ent.path();
            let Ok(children) = fs::read_dir(&want_dir) else {
                continue;
            };
            for child in children.flatten() {
                let unit = child.file_name().to_string_lossy().to_string();
                let path = format!("/{base}/{name_s}/{unit}");
                paths.insert(path.into_bytes());
                enabled.insert((target.to_string(), unit));
            }
        }
    }
    (enabled, paths)
}

fn scan_openrc(root: &Path) -> (BTreeSet<(String, String)>, HashSet<Vec<u8>>) {
    let mut enabled = BTreeSet::new();
    let mut paths = HashSet::new();
    let dir = root.join("etc/runlevels");
    let Ok(levels) = fs::read_dir(&dir) else {
        return (enabled, paths);
    };
    for level in levels.flatten() {
        if !level.path().is_dir() {
            continue;
        }
        let level_name = level.file_name().to_string_lossy().to_string();
        let Ok(services) = fs::read_dir(level.path()) else {
            continue;
        };
        for svc in services.flatten() {
            let name = svc.file_name().to_string_lossy().to_string();
            let path = format!("/etc/runlevels/{level_name}/{name}");
            paths.insert(path.into_bytes());
            enabled.insert((level_name.clone(), name));
        }
    }
    (enabled, paths)
}

pub fn detect(root: &Path) -> ServiceSet {
    let systemd_present = root.join("etc/systemd/system").is_dir()
        || root.join("usr/lib/systemd/system").is_dir()
        || root.join("lib/systemd/system").is_dir();
    let openrc_present = root.join("etc/runlevels").is_dir();
    let mut enabled = BTreeSet::new();
    let mut paths = HashSet::new();
    let mut adapters = Vec::new();
    if systemd_present {
        adapters.push("systemd");
        let (e, p) = scan_systemd(root);
        enabled.extend(e);
        paths.extend(p);
    }
    if openrc_present {
        adapters.push("openrc");
        let (e, p) = scan_openrc(root);
        enabled.extend(e);
        paths.extend(p);
    }
    if adapters.is_empty() {
        ServiceSet {
            adapter: "none".to_string(),
            status: "not_found".to_string(),
            detail: "no systemd unit tree and no OpenRC runlevels found; service comparison skipped"
                .to_string(),
            enabled,
            paths,
        }
    } else {
        ServiceSet {
            adapter: adapters.join("+"),
            status: "ok".to_string(),
            detail: format!("{} enabled unit/runlevel links", enabled.len()),
            enabled,
            paths,
        }
    }
}

pub fn diff(before: &ServiceSet, after: &ServiceSet) -> ServiceDiff {
    let mut paths = before.paths.clone();
    paths.extend(after.paths.iter().cloned());
    if before.status != "ok" || after.status != "ok" {
        let detail = if before.status != "ok" {
            before.detail.clone()
        } else {
            after.detail.clone()
        };
        return ServiceDiff {
            adapter: if before.status != "ok" {
                before.adapter.clone()
            } else {
                after.adapter.clone()
            },
            status: "skipped".to_string(),
            detail,
            enabled: Vec::new(),
            disabled: Vec::new(),
            paths: HashSet::new(),
            notes: Vec::new(),
        };
    }
    if before.adapter != after.adapter {
        return ServiceDiff {
            adapter: format!("{}/{}", before.adapter, after.adapter),
            status: "skipped".to_string(),
            detail: format!(
                "service manager type differs between checkpoints ({} vs {})",
                before.adapter, after.adapter
            ),
            enabled: Vec::new(),
            disabled: Vec::new(),
            paths,
            notes: Vec::new(),
        };
    }
    let enabled: Vec<(String, String)> = after
        .enabled
        .difference(&before.enabled)
        .cloned()
        .collect();
    let disabled: Vec<(String, String)> = before
        .enabled
        .difference(&after.enabled)
        .cloned()
        .collect();
    ServiceDiff {
        adapter: before.adapter.clone(),
        status: "ok".to_string(),
        detail: String::new(),
        enabled,
        disabled,
        paths,
        notes: Vec::new(),
    }
}
