//! Account database comparison: `/etc/passwd`, `/etc/group`, `/etc/shadow`,
//! `/etc/gshadow`, `/etc/subuid`, `/etc/subgid`.
//!
//! These are plain colon-separated files, so this works for any distribution.
//! Password hashes are compared but never emitted: the output says only that a
//! user's password state changed.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UserOut {
    pub name: String,
    pub uid: String,
    pub gid: String,
    pub home: String,
    pub shell: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GroupOut {
    pub name: String,
    pub gid: String,
    pub members: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FieldChange {
    pub name: String,
    pub fields: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IdRangeChange {
    pub file: String,
    pub name: String,
    pub from: String,
    pub to: String,
}

pub struct AccountsDiff {
    pub ok: bool,
    pub status_detail: String,
    pub users_added: Vec<UserOut>,
    pub users_removed: Vec<UserOut>,
    pub users_modified: Vec<FieldChange>,
    pub groups_added: Vec<GroupOut>,
    pub groups_removed: Vec<GroupOut>,
    pub groups_modified: Vec<FieldChange>,
    pub id_ranges: Vec<IdRangeChange>,
    /// Account files (and the `-` backups useradd/userdel create) are
    /// represented by this section, so they are not repeated as file changes.
    pub suppress_paths: Vec<Vec<u8>>,
    pub notes: Vec<String>,
}

type Entries = BTreeMap<String, Vec<String>>;

const ACCOUNT_FILES: &[&str] = &[
    "/etc/passwd",
    "/etc/group",
    "/etc/shadow",
    "/etc/gshadow",
    "/etc/subuid",
    "/etc/subgid",
];

pub fn compare(old_root: &Path, new_root: &Path) -> AccountsDiff {
    let old = read_database(old_root);
    let new = read_database(new_root);
    let mut suppress_paths = Vec::new();
    for base in ["passwd", "group", "shadow", "gshadow", "subuid", "subgid"] {
        for suffix in ["", "-"] {
            suppress_paths.push(format!("/etc/{base}{suffix}").into_bytes());
        }
    }

    let mut diff = AccountsDiff {
        ok: true,
        status_detail: String::new(),
        users_added: Vec::new(),
        users_removed: Vec::new(),
        users_modified: Vec::new(),
        groups_added: Vec::new(),
        groups_removed: Vec::new(),
        groups_modified: Vec::new(),
        id_ranges: Vec::new(),
        suppress_paths,
        notes: Vec::new(),
    };

    let Some(passwd_old) = old.get("/etc/passwd") else {
        diff.ok = false;
        diff.status_detail = "no readable /etc/passwd; account comparison skipped".to_string();
        return diff;
    };
    let Some(passwd_new) = new.get("/etc/passwd") else {
        diff.ok = false;
        diff.status_detail =
            "no readable /etc/passwd in the newer root; account comparison skipped".to_string();
        return diff;
    };

    let empty = Entries::new();
    let groups_old = old.get("/etc/group").unwrap_or(&empty);
    let groups_new = new.get("/etc/group").unwrap_or(&empty);
    let shadow_old = old.get("/etc/shadow").unwrap_or(&empty);
    let shadow_new = new.get("/etc/shadow").unwrap_or(&empty);
    let gshadow_old = old.get("/etc/gshadow").unwrap_or(&empty);
    let gshadow_new = new.get("/etc/gshadow").unwrap_or(&empty);

    for name in union_names(passwd_old, passwd_new) {
        match (passwd_old.get(&name), passwd_new.get(&name)) {
            (None, Some(fields)) => diff.users_added.push(user_out(&name, fields)),
            (Some(fields), None) => diff.users_removed.push(user_out(&name, fields)),
            (Some(before), Some(after)) => {
                let mut changed = Vec::new();
                // Field 0 is the password placeholder ("x"); never compare its
                // value in the output beyond saying that it changed.
                for (index, field) in [
                    (0usize, "password"),
                    (2, "uid"),
                    (3, "gid"),
                    (4, "gecos"),
                    (5, "home"),
                    (6, "shell"),
                ] {
                    if field_value(before, index) != field_value(after, index) {
                        changed.push(field.to_string());
                    }
                }
                if let (Some(shadow_before), Some(shadow_after)) =
                    (shadow_old.get(&name), shadow_new.get(&name))
                {
                    // Hash, last-change day and expiry all describe the same
                    // thing: whether the password state changed. The hash
                    // itself is never included.
                    if (field_value(shadow_before, 1) != field_value(shadow_after, 1)
                        || field_value(shadow_before, 2) != field_value(shadow_after, 2)
                        || field_value(shadow_before, 7) != field_value(shadow_after, 7))
                        && !changed.iter().any(|field| field == "password")
                    {
                        changed.push("password".to_string());
                    }
                }
                if !changed.is_empty() {
                    diff.users_modified.push(FieldChange {
                        name,
                        fields: changed,
                    });
                }
            }
            (None, None) => {}
        }
    }

    for name in union_names(groups_old, groups_new) {
        match (groups_old.get(&name), groups_new.get(&name)) {
            (None, Some(fields)) => diff.groups_added.push(group_out(&name, fields)),
            (Some(fields), None) => diff.groups_removed.push(group_out(&name, fields)),
            (Some(before), Some(after)) => {
                let mut changed = Vec::new();
                if field_value(before, 2) != field_value(after, 2) {
                    changed.push("gid".to_string());
                }
                if field_value(before, 3) != field_value(after, 3) {
                    changed.push("members".to_string());
                }
                if let (Some(gshadow_before), Some(gshadow_after)) =
                    (gshadow_old.get(&name), gshadow_new.get(&name))
                {
                    if field_value(gshadow_before, 1) != field_value(gshadow_after, 1) {
                        changed.push("password".to_string());
                    }
                    if field_value(gshadow_before, 2) != field_value(gshadow_after, 2) {
                        changed.push("admins".to_string());
                    }
                    if field_value(gshadow_before, 3) != field_value(gshadow_after, 3) {
                        changed.push("members".to_string());
                    }
                }
                if !changed.is_empty() {
                    diff.groups_modified.push(FieldChange {
                        name,
                        fields: changed,
                    });
                }
            }
            (None, None) => {}
        }
    }

    let empty = Entries::new();
    for (path, label) in [("/etc/subuid", "subuid"), ("/etc/subgid", "subgid")] {
        let before = old.get(path).unwrap_or(&empty);
        let after = new.get(path).unwrap_or(&empty);
        for name in union_names(before, after) {
            let from = range_value(before.get(&name));
            let to = range_value(after.get(&name));
            if from != to {
                diff.id_ranges.push(IdRangeChange {
                    file: label.to_string(),
                    name,
                    from,
                    to,
                });
            }
        }
    }

    diff.status_detail = format!(
        "{} users, {} groups compared",
        passwd_old.len().max(passwd_new.len()),
        groups_old.len().max(groups_new.len())
    );
    if !shadow_old.is_empty() || !shadow_new.is_empty() {
        diff.notes
            .push("password hashes are compared but never included in the output".to_string());
    }
    diff
}

fn read_database(root: &Path) -> BTreeMap<&'static str, Entries> {
    let mut files = BTreeMap::new();
    for path in ACCOUNT_FILES {
        let full = root.join(path.trim_start_matches('/'));
        if full.is_file() {
            files.insert(*path, parse_colon_file(&full));
        }
    }
    files
}

fn parse_colon_file(path: &Path) -> Entries {
    let mut entries = BTreeMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return entries;
    };
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<String> = line.split(':').map(str::to_string).collect();
        if let Some(name) = fields.first() {
            entries.insert(name.clone(), fields);
        }
    }
    entries
}

fn union_names(a: &Entries, b: &Entries) -> Vec<String> {
    let mut names: Vec<String> = a.keys().chain(b.keys()).cloned().collect();
    names.sort();
    names.dedup();
    names
}

fn field_value(fields: &[String], index: usize) -> &str {
    fields.get(index).map(String::as_str).unwrap_or("")
}

fn range_value(fields: Option<&Vec<String>>) -> String {
    match fields {
        Some(fields) => fields.iter().skip(1).cloned().collect::<Vec<_>>().join(":"),
        None => String::new(),
    }
}

fn user_out(name: &str, fields: &[String]) -> UserOut {
    UserOut {
        name: name.to_string(),
        uid: field_value(fields, 2).to_string(),
        gid: field_value(fields, 3).to_string(),
        home: field_value(fields, 5).to_string(),
        shell: field_value(fields, 6).to_string(),
    }
}

fn group_out(name: &str, fields: &[String]) -> GroupOut {
    GroupOut {
        name: name.to_string(),
        gid: field_value(fields, 2).to_string(),
        members: field_value(fields, 3).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn root(name: &str, passwd: &str, group: &str, shadow: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sysemble-guest-accounts-{}-{}",
            std::process::id(),
            name
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("etc/passwd"), passwd).unwrap();
        fs::write(root.join("etc/group"), group).unwrap();
        fs::write(root.join("etc/shadow"), shadow).unwrap();
        root
    }

    #[test]
    fn users_groups_and_passwords() {
        let old = root(
            "old",
            "root:x:0:0:root:/root:/bin/bash\nalice:x:1000:1000::/home/alice:/bin/sh\nbob:x:1001:1001::/home/bob:/bin/sh\n",
            "root:x:0:\nusers:x:100:alice\n",
            "root:$6$aaa:19000:0:99999:7:::\nalice:$6$bbb:19000:0:99999:7:::\nbob:$6$ccc:19000:0:99999:7:::\n",
        );
        let new = root(
            "new",
            "root:x:0:0:root:/root:/bin/bash\nalice:x:1000:1001::/home/alice:/bin/zsh\ncarol:x:1002:1002::/home/carol:/bin/sh\n",
            "root:x:0:\nusers:x:100:alice,bob\ncarol:x:1002:\n",
            "root:$6$aaa:19000:0:99999:7:::\nalice:$6$NEW:19001:0:99999:7:::\ncarol:!:19001:0:99999:7:::\n",
        );
        let diff = compare(&old, &new);
        assert!(diff.ok);
        assert_eq!(diff.users_added.len(), 1);
        assert_eq!(diff.users_added[0].name, "carol");
        assert_eq!(diff.users_removed.len(), 1);
        assert_eq!(diff.users_removed[0].name, "bob");
        assert_eq!(diff.users_removed[0].uid, "1001");
        let alice = diff
            .users_modified
            .iter()
            .find(|user| user.name == "alice")
            .unwrap();
        assert!(alice.fields.contains(&"shell".to_string()));
        assert!(alice.fields.contains(&"password".to_string()));
        assert!(!alice.fields.iter().any(|field| field.contains("$6$")));
        let users_group = diff
            .groups_modified
            .iter()
            .find(|group| group.name == "users")
            .unwrap();
        assert!(users_group.fields.contains(&"members".to_string()));
        assert!(diff
            .suppress_paths
            .iter()
            .any(|path| path.as_slice() == b"/etc/shadow"));
        let _ = fs::remove_dir_all(old);
        let _ = fs::remove_dir_all(new);
    }

    #[test]
    fn no_passwd_is_skipped() {
        let old = std::env::temp_dir().join(format!(
            "sysemble-guest-accounts-none-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&old);
        fs::create_dir_all(&old).unwrap();
        let diff = compare(&old, &old);
        assert!(!diff.ok);
        assert!(diff.status_detail.contains("skipped"));
        let _ = fs::remove_dir_all(old);
    }
}
