//! Service enablement adapters.
//!
//! The disks are offline, so `systemctl` cannot be run: enablement is read from
//! the `.wants` / `.requires` symlink directories that `systemctl enable`
//! creates, and OpenRC enablement from the `/etc/runlevels/*` links. A root
//! filesystem with neither is reported as "no service manager recognised"
//! (`manager: null` plus an explanation in `skipped`), not as "no services".

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ServiceRef {
    pub manager: &'static str,
    /// systemd target (`multi-user.target`) or OpenRC runlevel (`default`).
    pub scope: String,
    /// Unit name (`sshd.service`) or init script name (`sshd`).
    pub unit: String,
}

struct ServiceState {
    managers: Vec<&'static str>,
    enabled: BTreeSet<ServiceRef>,
    /// Symlink paths that represent enablement; suppressed from the file
    /// category because the service section already reports them.
    paths: HashSet<Vec<u8>>,
    detail: String,
}

pub struct ServicesDiff {
    pub managers: Vec<&'static str>,
    pub ok: bool,
    pub status_detail: String,
    pub enabled: Vec<ServiceRef>,
    pub disabled: Vec<ServiceRef>,
    pub enablement_paths: HashSet<Vec<u8>>,
}

impl ServicesDiff {
    pub fn manager_string(&self) -> Option<String> {
        if self.managers.is_empty() {
            None
        } else {
            Some(
                self.managers
                    .iter()
                    .map(|manager| manager.to_string())
                    .collect::<Vec<_>>()
                    .join("+"),
            )
        }
    }
}

pub fn compare(old_root: &Path, new_root: &Path) -> ServicesDiff {
    let old = detect(old_root);
    let new = detect(new_root);
    if old.managers.is_empty() || new.managers.is_empty() {
        let detail = if old.managers.is_empty() {
            old.detail
        } else {
            new.detail
        };
        return ServicesDiff {
            managers: Vec::new(),
            ok: false,
            status_detail: detail,
            enabled: Vec::new(),
            disabled: Vec::new(),
            enablement_paths: HashSet::new(),
        };
    }
    let enabled: Vec<ServiceRef> = new.enabled.difference(&old.enabled).cloned().collect();
    let disabled: Vec<ServiceRef> = old.enabled.difference(&new.enabled).cloned().collect();
    let mut paths = old.paths.clone();
    paths.extend(new.paths.iter().cloned());
    let mut managers = old.managers.clone();
    for manager in &new.managers {
        if !managers.contains(manager) {
            managers.push(*manager);
        }
    }
    ServicesDiff {
        managers,
        ok: true,
        status_detail: format!(
            "{} enabled link(s) before, {} after",
            old.enabled.len(),
            new.enabled.len()
        ),
        enabled,
        disabled,
        enablement_paths: paths,
    }
}

fn detect(root: &Path) -> ServiceState {
    let mut managers: Vec<&'static str> = Vec::new();
    let mut enabled: BTreeSet<ServiceRef> = BTreeSet::new();
    let mut paths: HashSet<Vec<u8>> = HashSet::new();

    let systemd_present = root.join("etc/systemd/system").is_dir()
        || root.join("usr/lib/systemd/system").is_dir()
        || root.join("lib/systemd/system").is_dir();
    if systemd_present {
        managers.push("systemd");
        scan_systemd(root, &mut enabled, &mut paths);
    }

    if root.join("etc/runlevels").is_dir() {
        managers.push("openrc");
        scan_openrc(root, &mut enabled, &mut paths);
    }

    let detail = if managers.is_empty() {
        "no systemd unit tree and no OpenRC runlevels found; service comparison skipped".to_string()
    } else {
        format!(
            "{} manager(s), {} enabled link(s)",
            managers.len(),
            enabled.len()
        )
    };
    ServiceState {
        managers,
        enabled,
        paths,
        detail,
    }
}

fn scan_systemd(root: &Path, enabled: &mut BTreeSet<ServiceRef>, paths: &mut HashSet<Vec<u8>>) {
    for base in ["/etc/systemd/system", "/etc/systemd/user"] {
        let directory = root.join(base.trim_start_matches('/'));
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let Some(target) = name
                .strip_suffix(".wants")
                .or_else(|| name.strip_suffix(".requires"))
            else {
                continue;
            };
            let Ok(units) = fs::read_dir(entry.path()) else {
                continue;
            };
            for unit in units.flatten() {
                let unit_name = unit.file_name();
                let Some(unit_name) = unit_name.to_str() else {
                    continue;
                };
                let path = format!("{base}/{name}/{unit_name}");
                paths.insert(path.into_bytes());
                enabled.insert(ServiceRef {
                    manager: "systemd",
                    scope: target.to_string(),
                    unit: unit_name.to_string(),
                });
            }
        }
    }
}

fn scan_openrc(root: &Path, enabled: &mut BTreeSet<ServiceRef>, paths: &mut HashSet<Vec<u8>>) {
    let directory = root.join("etc/runlevels");
    let Ok(levels) = fs::read_dir(&directory) else {
        return;
    };
    for level in levels.flatten() {
        if !level.path().is_dir() {
            continue;
        }
        let level_name = level.file_name();
        let Some(level_name) = level_name.to_str() else {
            continue;
        };
        let Ok(services) = fs::read_dir(level.path()) else {
            continue;
        };
        for service in services.flatten() {
            let name = service.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let path = format!("/etc/runlevels/{level_name}/{name}");
            paths.insert(path.into_bytes());
            enabled.insert(ServiceRef {
                manager: "openrc",
                scope: level_name.to_string(),
                unit: name.to_string(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sysemble-guest-services-{}-{}",
            std::process::id(),
            name
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn symlink(target: &str, link: &Path) {
        if let Some(parent) = link.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[test]
    fn systemd_enable_and_disable() {
        let old = root("systemd-old");
        let new = root("systemd-new");
        for dir in ["usr/lib/systemd/system", "etc/systemd/system"] {
            fs::create_dir_all(old.join(dir)).unwrap();
            fs::create_dir_all(new.join(dir)).unwrap();
        }
        fs::write(old.join("usr/lib/systemd/system/sshd.service"), "").unwrap();
        // sshd enabled before, disabled after; cron enabled after.
        symlink(
            "/usr/lib/systemd/system/sshd.service",
            &old.join("etc/systemd/system/multi-user.target.wants/sshd.service"),
        );
        symlink(
            "/usr/lib/systemd/system/sshd.service",
            &new.join("etc/systemd/system/multi-user.target.wants/sshd.service"),
        );
        fs::remove_file(new.join("etc/systemd/system/multi-user.target.wants/sshd.service"))
            .unwrap();
        symlink(
            "/usr/lib/systemd/system/cron.service",
            &new.join("etc/systemd/system/timers.target.wants/cron.service"),
        );
        let diff = compare(&old, &new);
        assert!(diff.ok);
        assert_eq!(diff.manager_string().as_deref(), Some("systemd"));
        assert_eq!(
            diff.enabled,
            vec![ServiceRef {
                manager: "systemd",
                scope: "timers.target".to_string(),
                unit: "cron.service".to_string()
            }]
        );
        assert_eq!(
            diff.disabled,
            vec![ServiceRef {
                manager: "systemd",
                scope: "multi-user.target".to_string(),
                unit: "sshd.service".to_string()
            }]
        );
        assert!(diff
            .enablement_paths
            .contains(b"/etc/systemd/system/timers.target.wants/cron.service".as_slice()));
        let _ = fs::remove_dir_all(old);
        let _ = fs::remove_dir_all(new);
    }

    #[test]
    fn openrc_runlevels() {
        let old = root("openrc-old");
        let new = root("openrc-new");
        for side in [&old, &new] {
            fs::create_dir_all(side.join("etc/runlevels/boot")).unwrap();
            fs::create_dir_all(side.join("etc/runlevels/default")).unwrap();
            fs::create_dir_all(side.join("etc/init.d")).unwrap();
            fs::write(side.join("etc/init.d/s9dummy"), "#!/sbin/openrc-run\n").unwrap();
        }
        symlink(
            "/etc/init.d/s9dummy",
            &new.join("etc/runlevels/default/s9dummy"),
        );
        symlink(
            "/etc/init.d/bootmisc",
            &old.join("etc/runlevels/boot/bootmisc"),
        );
        let diff = compare(&old, &new);
        assert!(diff.ok);
        assert_eq!(diff.manager_string().as_deref(), Some("openrc"));
        assert_eq!(diff.enabled.len(), 1);
        assert_eq!(diff.enabled[0].scope, "default");
        assert_eq!(diff.enabled[0].unit, "s9dummy");
        assert_eq!(diff.disabled.len(), 1);
        assert_eq!(diff.disabled[0].unit, "bootmisc");
        let _ = fs::remove_dir_all(old);
        let _ = fs::remove_dir_all(new);
    }

    #[test]
    fn no_manager_is_reported_as_null_not_empty() {
        let old = root("none-old");
        let new = root("none-new");
        fs::create_dir_all(old.join("etc")).unwrap();
        fs::create_dir_all(new.join("etc")).unwrap();
        let diff = compare(&old, &new);
        assert!(!diff.ok);
        assert_eq!(diff.manager_string(), None);
        assert!(diff.status_detail.contains("service comparison skipped"));
        let _ = fs::remove_dir_all(old);
        let _ = fs::remove_dir_all(new);
    }
}
