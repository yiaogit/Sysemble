//! Distribution-specific package knowledge lives behind adapters.
//!
//! Each adapter is one module that knows how to recognise one package database
//! on a mounted root filesystem and how to turn it into a list of packages and
//! the files they own. Adding `rpm` or `pacman` later means adding one module
//! and one entry in `ADAPTERS`: nothing else in the comparison changes.
//!
//! Adapters are optional. A root filesystem with no recognised database is not
//! guessed at: the package section reports `manager: null` with an explanation
//! in `skipped`, and files are compared one by one.

pub mod apk;
pub mod dpkg;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct PackageInfo {
    pub name: String,
    pub version: String,
    pub arch: String,
    /// Absolute paths inside the compared root, as recorded by the package
    /// database. Directories are included; they are only used for ownership.
    pub files: Vec<Vec<u8>>,
}

pub struct Database {
    pub manager: &'static str,
    pub packages: BTreeMap<String, PackageInfo>,
    /// path -> package name, for files owned by packages. Kept on the adapter
    /// interface for adapters that need an ownership lookup while loading.
    #[allow(dead_code)]
    pub owners: HashMap<Vec<u8>, String>,
}

/// One package-manager adapter.
pub trait Adapter: Sync {
    /// Short name used in the output: "dpkg", "apk", ...
    fn manager(&self) -> &'static str;
    /// What path this adapter looks for, used when nothing matches.
    fn database_hint(&self) -> &'static str;
    /// `Ok(None)` when this manager's database is not present. `Err` when it
    /// is present but cannot be read or parsed.
    fn load(&self, root: &Path) -> Result<Option<Database>, String>;
}

static DPKG: dpkg::Dpkg = dpkg::Dpkg;
static APK: apk::Apk = apk::Apk;

/// Detection order. First match wins.
static ADAPTERS: [&dyn Adapter; 2] = [&DPKG, &APK];

pub enum Loaded {
    Found(Database),
    NotFound(String),
    Failed {
        manager: &'static str,
        detail: String,
    },
}

pub fn load(root: &Path) -> Loaded {
    let mut hints: Vec<&'static str> = Vec::new();
    for adapter in ADAPTERS {
        match adapter.load(root) {
            Ok(None) => hints.push(adapter.database_hint()),
            Ok(Some(database)) => return Loaded::Found(database),
            Err(detail) => {
                return Loaded::Failed {
                    manager: adapter.manager(),
                    detail,
                }
            }
        }
    }
    Loaded::NotFound(hints.join(", "))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageChange {
    pub name: String,
    pub version: String,
    pub arch: String,
    pub files: usize,
    pub folded: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageUpgrade {
    pub name: String,
    pub from: String,
    pub to: String,
    pub files: usize,
    pub folded: usize,
}

#[derive(Default)]
pub struct PackagesDiff {
    pub manager: Option<&'static str>,
    pub status_detail: String,
    pub installed: Vec<PackageChange>,
    pub removed: Vec<PackageChange>,
    pub changed: Vec<PackageUpgrade>,
    /// path -> package whose change explains the file change.
    pub fold: HashMap<Vec<u8>, String>,
    /// Package-database state that is already represented by the package
    /// section and must not be repeated as file changes.
    pub suppress_prefixes: Vec<Vec<u8>>,
    pub notes: Vec<String>,
    pub ok: bool,
}

impl PackagesDiff {
    pub fn skipped(detail: String) -> Self {
        PackagesDiff {
            manager: None,
            status_detail: detail,
            ok: false,
            ..PackagesDiff::default()
        }
    }

    pub fn skipped_with_manager(manager: &'static str, detail: String) -> Self {
        PackagesDiff {
            manager: Some(manager),
            status_detail: detail,
            ok: false,
            ..PackagesDiff::default()
        }
    }
}

pub fn compare(old_root: &Path, new_root: &Path) -> PackagesDiff {
    let old = load(old_root);
    let new = load(new_root);
    let (old_db, new_db) = match (old, new) {
        (Loaded::Found(old_db), Loaded::Found(new_db)) => (old_db, new_db),
        (Loaded::Failed { manager, detail }, _) => {
            return PackagesDiff::skipped_with_manager(
                manager,
                format!("cannot parse the {manager} database: {detail}"),
            )
        }
        (_, Loaded::Failed { manager, detail }) => {
            return PackagesDiff::skipped_with_manager(
                manager,
                format!("cannot parse the {manager} database: {detail}"),
            )
        }
        (Loaded::NotFound(hints), _) => {
            return PackagesDiff::skipped(format!(
                "no package database recognised (looked for {hints}); package comparison skipped"
            ))
        }
        (_, Loaded::NotFound(hints)) => {
            return PackagesDiff::skipped(format!(
                "no package database recognised (looked for {hints}); package comparison skipped"
            ))
        }
    };
    if old_db.manager != new_db.manager {
        return PackagesDiff::skipped(format!(
            "package database type differs between the two roots ({} vs {}); package comparison skipped",
            old_db.manager, new_db.manager
        ));
    }

    let mut diff = PackagesDiff {
        manager: Some(old_db.manager),
        status_detail: format!(
            "{} -> {} packages",
            old_db.packages.len(),
            new_db.packages.len()
        ),
        ok: true,
        ..PackagesDiff::default()
    };
    include_suppressed_prefixes(&mut diff, old_db.manager);

    let names: Vec<&String> = {
        let mut names: Vec<&String> = old_db
            .packages
            .keys()
            .chain(new_db.packages.keys())
            .collect();
        names.sort();
        names.dedup();
        names
    };

    for name in names {
        match (old_db.packages.get(name), new_db.packages.get(name)) {
            (None, Some(package)) => {
                let folded = fold_all(&mut diff.fold, package, |_| true);
                diff.installed.push(PackageChange {
                    name: package.name.clone(),
                    version: package.version.clone(),
                    arch: package.arch.clone(),
                    files: package.files.len(),
                    folded,
                });
            }
            (Some(package), None) => {
                let folded = fold_all(&mut diff.fold, package, |_| true);
                diff.removed.push(PackageChange {
                    name: package.name.clone(),
                    version: package.version.clone(),
                    arch: package.arch.clone(),
                    files: package.files.len(),
                    folded,
                });
            }
            (Some(old_package), Some(new_package))
                if old_package.version != new_package.version =>
            {
                // A conffile may be replaced by an upgrade; keep files under
                // /etc visible in the file category so the change is not lost.
                let mut kept_conffiles = 0usize;
                let folded_new = fold_all(&mut diff.fold, new_package, |path| {
                    if path.starts_with(b"/etc/") {
                        kept_conffiles += 1;
                        false
                    } else {
                        true
                    }
                });
                // An upgrade can also drop files that only the old package had;
                // those removals belong to the package change as well (except
                // /etc conffiles, which stay visible as configuration changes).
                let folded_old = fold_all(&mut diff.fold, old_package, |path| {
                    if path.starts_with(b"/etc/") {
                        kept_conffiles += 1;
                        false
                    } else {
                        true
                    }
                });
                let folded = folded_new + folded_old;
                if kept_conffiles > 0 {
                    diff.notes.push(format!(
                        "{kept_conffiles} conffiles under /etc owned by an upgraded package are kept in the file category"
                    ));
                }
                diff.changed.push(PackageUpgrade {
                    name: new_package.name.clone(),
                    from: old_package.version.clone(),
                    to: new_package.version.clone(),
                    files: new_package.files.len(),
                    folded,
                });
            }
            _ => {}
        }
    }
    diff
}

fn fold_all(
    fold: &mut HashMap<Vec<u8>, String>,
    package: &PackageInfo,
    mut keep: impl FnMut(&[u8]) -> bool,
) -> usize {
    let mut folded = 0usize;
    for path in &package.files {
        if keep(path) {
            fold.insert(path.clone(), package.name.clone());
            folded += 1;
        }
    }
    folded
}

/// Package-manager state that follows from the package changes already
/// reported. This is not an exclusion: the database is still read, it is only
/// kept out of the file category to avoid reporting the same fact twice.
fn include_suppressed_prefixes(diff: &mut PackagesDiff, manager: &str) {
    let prefixes: &[&[u8]] = match manager {
        "dpkg" => &[b"/var/lib/dpkg/", b"/var/lib/apt/", b"/var/cache/debconf/"],
        "apk" => &[b"/lib/apk/db/", b"/etc/apk/world", b"/var/cache/apk/"],
        _ => &[],
    };
    diff.suppress_prefixes
        .extend(prefixes.iter().map(|prefix| prefix.to_vec()));
}

/// Files whose change is explained by a changed package, mapped to that
/// package. Used by both the fold and the text report.
pub fn is_suppressed(diff: &PackagesDiff, path: &[u8]) -> bool {
    diff.suppress_prefixes
        .iter()
        .any(|prefix| path.starts_with(prefix.as_slice()))
}
