//! Account database comparison (/etc/passwd, group, shadow, gshadow, subuid,
//! subgid). Distribution independent: these are plain colon-separated files.
//! Password hashes are never emitted, only "changed".

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub struct AccountFile {
    pub path: &'static str,
    pub fields_meaning: &'static [&'static str],
    pub entries: BTreeMap<String, Vec<String>>,
}

pub struct AccountSet {
    pub status: String,
    pub detail: String,
    pub files: Vec<AccountFile>,
}

pub struct UserOut {
    pub name: String,
    pub uid: String,
    pub gid: String,
    pub home: String,
    pub shell: String,
}

pub struct GroupOut {
    pub name: String,
    pub gid: String,
    pub members: String,
}

pub struct IdRangeChange {
    pub file: String,
    pub name: String,
    pub from: String,
    pub to: String,
}

pub struct AccountDiff {
    pub status: String,
    pub detail: String,
    pub users_added: Vec<UserOut>,
    pub users_removed: Vec<UserOut>,
    pub users_modified: Vec<(String, Vec<String>)>,
    pub groups_added: Vec<GroupOut>,
    pub groups_removed: Vec<GroupOut>,
    pub groups_modified: Vec<(String, Vec<String>)>,
    pub id_ranges: Vec<IdRangeChange>,
    pub suppress: Vec<Vec<u8>>,
    pub notes: Vec<String>,
}

const ACCOUNT_FILES: &[(&str, &[&str])] = &[
    ("/etc/passwd", &["password", "uid", "gid", "gecos", "home", "shell"]),
    ("/etc/group", &["password", "gid", "members"]),
    ("/etc/shadow", &["password_hash", "last_change", "min", "max", "warn", "inactive", "expire", "flag"]),
    ("/etc/gshadow", &["password_hash", "admins", "members"]),
    ("/etc/subuid", &[]),
    ("/etc/subgid", &[]),
];

fn parse_colon_file(path: &Path) -> BTreeMap<String, Vec<String>> {
    let mut map = BTreeMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return map;
    };
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<String> = line.split(':').map(|s| s.to_string()).collect();
        if let Some(name) = fields.first() {
            map.insert(name.clone(), fields);
        }
    }
    map
}

pub fn detect(root: &Path) -> AccountSet {
    let mut files = Vec::new();
    for (path, meaning) in ACCOUNT_FILES {
        let full = root.join(path.trim_start_matches('/'));
        if full.is_file() {
            let entries = parse_colon_file(&full);
            files.push(AccountFile {
                path,
                fields_meaning: meaning,
                entries,
            });
        }
    }
    let have_passwd = files.iter().any(|f| f.path == "/etc/passwd" && !f.entries.is_empty());
    if have_passwd {
        AccountSet {
            status: "ok".to_string(),
            detail: format!("{} account files", files.len()),
            files,
        }
    } else {
        AccountSet {
            status: "not_found".to_string(),
            detail: "no parseable /etc/passwd; account comparison skipped".to_string(),
            files,
        }
    }
}

fn file_entries<'a>(set: &'a AccountSet, path: &str) -> Option<&'a BTreeMap<String, Vec<String>>> {
    set.files.iter().find(|f| f.path == path).map(|f| &f.entries)
}

fn get<'a>(e: Option<&'a Vec<String>>, i: usize) -> &'a str {
    e.and_then(|v| v.get(i)).map(|s| s.as_str()).unwrap_or("")
}

pub fn diff(before: &AccountSet, after: &AccountSet) -> AccountDiff {
    // Main account files and the `-` backups useradd/userdel create are all
    // represented by the semantic account diff; hide them from the file list.
    let mut suppress: Vec<Vec<u8>> = Vec::new();
    for base in ["passwd", "group", "shadow", "gshadow", "subuid", "subgid"] {
        for suffix in ["", "-"] {
            suppress.push(format!("/etc/{base}{suffix}").into_bytes());
        }
    }
    if before.status != "ok" || after.status != "ok" {
        return AccountDiff {
            status: "skipped".to_string(),
            detail: if before.status != "ok" {
                before.detail.clone()
            } else {
                after.detail.clone()
            },
            users_added: Vec::new(),
            users_removed: Vec::new(),
            users_modified: Vec::new(),
            groups_added: Vec::new(),
            groups_removed: Vec::new(),
            groups_modified: Vec::new(),
            id_ranges: Vec::new(),
            suppress,
            notes: Vec::new(),
        };
    }

    let empty = BTreeMap::new();
    let p_before = file_entries(before, "/etc/passwd").unwrap_or(&empty);
    let p_after = file_entries(after, "/etc/passwd").unwrap_or(&empty);
    let g_before = file_entries(before, "/etc/group").unwrap_or(&empty);
    let g_after = file_entries(after, "/etc/group").unwrap_or(&empty);
    let s_before = file_entries(before, "/etc/shadow").unwrap_or(&empty);
    let s_after = file_entries(after, "/etc/shadow").unwrap_or(&empty);
    let gs_before = file_entries(before, "/etc/gshadow").unwrap_or(&empty);
    let gs_after = file_entries(after, "/etc/gshadow").unwrap_or(&empty);

    let names: BTreeSet<&String> = p_before.keys().chain(p_after.keys()).collect();
    let mut users_added = Vec::new();
    let mut users_removed = Vec::new();
    let mut users_modified: Vec<(String, Vec<String>)> = Vec::new();
    for name in names {
        match (p_before.get(name), p_after.get(name)) {
            (None, Some(e)) => users_added.push(UserOut {
                name: name.clone(),
                uid: get(Some(e), 2).to_string(),
                gid: get(Some(e), 3).to_string(),
                home: get(Some(e), 5).to_string(),
                shell: get(Some(e), 6).to_string(),
            }),
            (Some(e), None) => users_removed.push(UserOut {
                name: name.clone(),
                uid: get(Some(e), 2).to_string(),
                gid: get(Some(e), 3).to_string(),
                home: get(Some(e), 5).to_string(),
                shell: get(Some(e), 6).to_string(),
            }),
            (Some(a), Some(b)) => {
                let mut changed = Vec::new();
                for (i, field) in ["password", "uid", "gid", "gecos", "home", "shell"]
                    .iter()
                    .enumerate()
                {
                    if get(Some(a), i) != get(Some(b), i) {
                        changed.push((*field).to_string());
                    }
                }
                if let (Some(sa), Some(sb)) = (s_before.get(name), s_after.get(name)) {
                    if get(Some(sa), 1) != get(Some(sb), 1) {
                        changed.push("shadow_password_hash".to_string());
                    }
                    if get(Some(sa), 2) != get(Some(sb), 2) {
                        changed.push("shadow_last_change".to_string());
                    }
                    if get(Some(sa), 7) != get(Some(sb), 7) {
                        changed.push("shadow_expire".to_string());
                    }
                }
                if !changed.is_empty() {
                    users_modified.push((name.clone(), changed));
                }
            }
            (None, None) => {}
        }
    }
    // New/removed shadow entries are already represented by the passwd change.

    let gnames: BTreeSet<&String> = g_before.keys().chain(g_after.keys()).collect();
    let mut groups_added = Vec::new();
    let mut groups_removed = Vec::new();
    let mut groups_modified = Vec::new();
    for name in gnames {
        match (g_before.get(name), g_after.get(name)) {
            (None, Some(e)) => groups_added.push(GroupOut {
                name: name.clone(),
                gid: get(Some(e), 2).to_string(),
                members: get(Some(e), 3).to_string(),
            }),
            (Some(e), None) => groups_removed.push(GroupOut {
                name: name.clone(),
                gid: get(Some(e), 2).to_string(),
                members: get(Some(e), 3).to_string(),
            }),
            (Some(a), Some(b)) => {
                let mut changed = Vec::new();
                if get(Some(a), 2) != get(Some(b), 2) {
                    changed.push("gid".to_string());
                }
                if get(Some(a), 3) != get(Some(b), 3) {
                    changed.push("members".to_string());
                }
                if let (Some(sa), Some(sb)) = (gs_before.get(name), gs_after.get(name)) {
                    if get(Some(sa), 1) != get(Some(sb), 1) {
                        changed.push("gshadow_password_hash".to_string());
                    }
                    if get(Some(sa), 2) != get(Some(sb), 2) {
                        changed.push("gshadow_admins".to_string());
                    }
                    if get(Some(sa), 3) != get(Some(sb), 3) {
                        changed.push("gshadow_members".to_string());
                    }
                }
                if !changed.is_empty() {
                    groups_modified.push((name.clone(), changed));
                }
            }
            (None, None) => {}
        }
    }

    let mut id_ranges = Vec::new();
    for (file, label) in [("/etc/subuid", "subuid"), ("/etc/subgid", "subgid")] {
        let b = file_entries(before, file).unwrap_or(&empty);
        let a = file_entries(after, file).unwrap_or(&empty);
        let names: BTreeSet<&String> = b.keys().chain(a.keys()).collect();
        for name in names {
            let from = b
                .get(name)
                .map(|e| e.iter().skip(1).cloned().collect::<Vec<_>>().join(":"))
                .unwrap_or_default();
            let to = a
                .get(name)
                .map(|e| e.iter().skip(1).cloned().collect::<Vec<_>>().join(":"))
                .unwrap_or_default();
            if from != to {
                id_ranges.push(IdRangeChange {
                    file: label.to_string(),
                    name: name.clone(),
                    from,
                    to,
                });
            }
        }
    }

    let mut notes = Vec::new();
    if let (Some(_), Some(_)) = (s_before.get("root"), s_after.get("root")) {
        // nothing; placeholder keeps the shadow file used
    }
    if !s_before.is_empty() || !s_after.is_empty() {
        notes.push("password hashes are compared but never included in the output".to_string());
    }
    AccountDiff {
        status: "ok".to_string(),
        detail: format!(
            "{} users, {} groups compared",
            p_before.len().max(p_after.len()),
            g_before.len().max(g_after.len())
        ),
        users_added,
        users_removed,
        users_modified,
        groups_added,
        groups_removed,
        groups_modified,
        id_ranges,
        suppress,
        notes,
    }
}
