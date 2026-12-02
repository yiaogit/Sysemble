//! Package adapter behaviour (acceptance rows 3, 4 and 5):
//! file changes that belong to a changed package are folded into `packages`
//! and not repeated in `files`; unrecognised databases are reported as null.

mod support;

use support::*;

struct Package {
    name: &'static str,
    version: &'static str,
    files: &'static [&'static str],
}

fn dpkg_tree(label: &str, packages: &[Package], manual_files: &[(&str, &str)]) -> TempDir {
    let tree = TempDir::new(label);
    let mut status = String::new();
    for package in packages {
        status.push_str(&format!(
            "Package: {}\nStatus: install ok installed\nVersion: {}\nArchitecture: arm64\nDescription: test package\n\n",
            package.name, package.version
        ));
        let mut list = String::new();
        for path in package.files {
            list.push_str(path);
            list.push('\n');
            tree.write(path.trim_start_matches('/'), b"payload\n");
        }
        tree.write(
            &format!("var/lib/dpkg/info/{}.list", package.name),
            list.as_bytes(),
        );
    }
    tree.write("var/lib/dpkg/status", status.as_bytes());
    // The dpkg database is package-database state; keep a second copy of apt
    // indexes too so the suppression prefixes are exercised.
    tree.write("var/lib/apt/lists/example", b"index\n");
    for (path, contents) in manual_files {
        tree.write(path.trim_start_matches('/'), contents.as_bytes());
    }
    tree
}

fn apk_tree(label: &str, packages: &[Package], manual_files: &[(&str, &str)]) -> TempDir {
    let tree = TempDir::new(label);
    let mut installed = String::new();
    for package in packages {
        installed.push_str(&format!(
            "P:{}\nV:{}\nA:aarch64\nS:1000\n",
            package.name, package.version
        ));
        for path in package.files {
            let (directory, name) = path.rsplit_once('/').unwrap();
            installed.push_str(&format!(
                "F:{}\nR:{}\n",
                directory.trim_start_matches('/'),
                name
            ));
            tree.write(path.trim_start_matches('/'), b"payload\n");
        }
        installed.push('\n');
    }
    tree.write("lib/apk/db/installed", installed.as_bytes());
    tree.write("etc/apk/world", b"busybox\n");
    for (path, contents) in manual_files {
        tree.write(path.trim_start_matches('/'), contents.as_bytes());
    }
    tree
}

fn all_file_paths(json: &serde_json::Value) -> Vec<String> {
    ["added", "removed", "modified"]
        .iter()
        .flat_map(|list| paths(json, "files", list))
        .collect()
}

fn changed_entry<'a>(json: &'a serde_json::Value, path: &str) -> &'a serde_json::Value {
    json["files"]["modified"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["path"] == path)
        .unwrap_or_else(|| panic!("no modified entry for {path}: {json}"))
}

#[test]
fn dpkg_install_remove_and_upgrade_are_folded() {
    let old = dpkg_tree(
        "dpkg-old",
        &[
            Package {
                name: "basesystem",
                version: "1.0-1",
                files: &["/usr/lib/base"],
            },
            Package {
                name: "tool",
                version: "1.0-1",
                files: &["/usr/bin/tool", "/etc/tool.conf"],
            },
            Package {
                name: "leaving",
                version: "0.9-1",
                files: &["/usr/bin/leaving"],
            },
        ],
        &[("/etc/manual.conf", "before\n")],
    );
    let new = dpkg_tree(
        "dpkg-new",
        &[
            Package {
                name: "basesystem",
                version: "1.0-1",
                files: &["/usr/lib/base"],
            },
            Package {
                name: "tool",
                version: "2.0-1",
                files: &["/usr/bin/tool", "/etc/tool.conf"],
            },
            Package {
                name: "tree",
                version: "2.2.1-1",
                files: &["/usr/bin/tree"],
            },
        ],
        &[("/etc/manual.conf", "after\n")],
    );
    // Make the upgraded package's payload and conffile actually differ.
    std::fs::write(new.join("usr/bin/tool"), b"payload v2\n").unwrap();
    std::fs::write(new.join("etc/tool.conf"), b"changed conffile\n").unwrap();

    let json = diff_json(old.path(), new.path());
    assert_eq!(json["packages"]["manager"], "dpkg");
    assert_eq!(json["packages"]["status"], "ok");
    let installed: Vec<&str> = json["packages"]["installed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|package| package["name"].as_str().unwrap())
        .collect();
    assert_eq!(installed, vec!["tree"]);
    let removed: Vec<&str> = json["packages"]["removed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|package| package["name"].as_str().unwrap())
        .collect();
    assert_eq!(removed, vec!["leaving"]);
    let changed = &json["packages"]["changed"][0];
    assert_eq!(changed["name"], "tool");
    assert_eq!(changed["from"], "1.0-1");
    assert_eq!(changed["to"], "2.0-1");

    let file_paths = all_file_paths(&json);
    assert!(!file_paths.contains(&"/usr/bin/tree".to_string()));
    assert!(!file_paths.contains(&"/usr/bin/leaving".to_string()));
    assert!(!file_paths.contains(&"/usr/bin/tool".to_string()));
    assert!(!file_paths
        .iter()
        .any(|path| path.starts_with("/var/lib/dpkg/")));
    assert!(!file_paths
        .iter()
        .any(|path| path.starts_with("/var/lib/apt/")));
    // A conffile of an upgraded package stays visible in the file section.
    assert_eq!(
        changed_entry(&json, "/etc/tool.conf")["content_changed"],
        true
    );
    // A file that belongs to no package stays in the file section too.
    assert_eq!(
        changed_entry(&json, "/etc/manual.conf")["content_changed"],
        true
    );
    assert!(json["stats"]["files_folded"].as_u64().unwrap() >= 3);
    assert_eq!(json["packages"]["installed"][0]["files_folded"], 1);
}

#[test]
fn apk_install_remove_and_upgrade_are_folded() {
    let old = apk_tree(
        "apk-old",
        &[
            Package {
                name: "busybox",
                version: "1.36.1-r0",
                files: &["/bin/busybox"],
            },
            Package {
                name: "tool",
                version: "1.0-r0",
                files: &["/usr/bin/tool", "/etc/tool.conf"],
            },
            Package {
                name: "leaving",
                version: "0.9-r0",
                files: &["/usr/bin/leaving"],
            },
        ],
        &[("/etc/manual.conf", "before\n")],
    );
    let new = apk_tree(
        "apk-new",
        &[
            Package {
                name: "busybox",
                version: "1.36.1-r0",
                files: &["/bin/busybox"],
            },
            Package {
                name: "tool",
                version: "2.0-r0",
                files: &["/usr/bin/tool", "/etc/tool.conf"],
            },
            Package {
                name: "tree",
                version: "2.1.1-r0",
                files: &["/usr/bin/tree"],
            },
        ],
        &[("/etc/manual.conf", "after\n")],
    );
    std::fs::write(new.join("usr/bin/tool"), b"payload v2\n").unwrap();
    std::fs::write(new.join("etc/tool.conf"), b"changed conffile\n").unwrap();

    let json = diff_json(old.path(), new.path());
    assert_eq!(json["packages"]["manager"], "apk");
    assert_eq!(json["packages"]["status"], "ok");
    assert_eq!(json["packages"]["installed"][0]["name"], "tree");
    assert_eq!(json["packages"]["removed"][0]["name"], "leaving");
    assert_eq!(json["packages"]["changed"][0]["name"], "tool");
    assert_eq!(json["packages"]["changed"][0]["from"], "1.0-r0");
    assert_eq!(json["packages"]["changed"][0]["to"], "2.0-r0");

    let file_paths = all_file_paths(&json);
    assert!(!file_paths.contains(&"/usr/bin/tree".to_string()));
    assert!(!file_paths.contains(&"/usr/bin/leaving".to_string()));
    assert!(!file_paths.contains(&"/usr/bin/tool".to_string()));
    assert!(!file_paths
        .iter()
        .any(|path| path.starts_with("/lib/apk/db/")));
    assert_eq!(
        changed_entry(&json, "/etc/tool.conf")["content_changed"],
        true
    );
    assert_eq!(
        changed_entry(&json, "/etc/manual.conf")["content_changed"],
        true
    );
}

#[test]
fn apt_configuration_edits_are_not_hidden_as_package_state() {
    let old = dpkg_tree(
        "aptconf-old",
        &[Package {
            name: "basesystem",
            version: "1.0-1",
            files: &["/usr/lib/base"],
        }],
        &[],
    );
    let new = dpkg_tree(
        "aptconf-new",
        &[Package {
            name: "basesystem",
            version: "1.0-1",
            files: &["/usr/lib/base"],
        }],
        &[],
    );
    // No package changed; a user edit below /etc/apt/apt.conf.d must still show
    // up in the file section (it is configuration, not package state).
    new.write("etc/apt/apt.conf.d/99custom", b"Acquire::Retries \"3\";\n");
    let json = diff_json(old.path(), new.path());
    assert!(all_file_paths(&json).contains(&"/etc/apt/apt.conf.d/99custom".to_string()));
    // The dpkg database files themselves are still suppressed as package state;
    // the point is that an /etc/apt edit is not.
    assert_eq!(json["packages"]["status"], "ok");
}

#[test]
fn upgrade_folds_files_that_only_the_old_package_had() {
    let old = dpkg_tree(
        "upgrade-old",
        &[Package {
            name: "tool",
            version: "1.0-1",
            files: &["/usr/bin/tool", "/usr/lib/tool/old-only"],
        }],
        &[],
    );
    let new = dpkg_tree(
        "upgrade-new",
        &[Package {
            name: "tool",
            version: "2.0-1",
            files: &["/usr/bin/tool"],
        }],
        &[],
    );
    std::fs::write(new.join("usr/bin/tool"), b"payload v2\n").unwrap();
    let json = diff_json(old.path(), new.path());
    assert_eq!(json["packages"]["changed"][0]["name"], "tool");
    let file_paths = all_file_paths(&json);
    assert!(
        !file_paths.contains(&"/usr/lib/tool/old-only".to_string()),
        "a file dropped by an upgraded package must be folded: {file_paths:?}"
    );
    assert!(!file_paths.contains(&"/usr/bin/tool".to_string()));
    assert!(json["stats"]["files_folded"].as_u64().unwrap() >= 2);
}

#[test]
fn unknown_package_manager_is_null_and_explained() {
    let old = TempDir::new("nopkg-old");
    let new = TempDir::new("nopkg-new");
    old.write("etc/conf", b"before\n");
    new.write("etc/conf", b"after\n");
    new.write("root/hello.txt", b"hello\n");

    let json = diff_json(old.path(), new.path());
    assert!(json["packages"]["manager"].is_null());
    assert_eq!(json["packages"]["status"], "skipped");
    assert!(json["packages"]["detail"]
        .as_str()
        .unwrap()
        .contains("no package database recognised"));
    assert!(skipped(&json)
        .iter()
        .any(|reason| reason.starts_with("packages: no package database recognised")));
    let file_paths = all_file_paths(&json);
    assert!(file_paths.contains(&"/etc/conf".to_string()));
    assert!(file_paths.contains(&"/root/hello.txt".to_string()));
    assert_eq!(json["stats"]["files_folded"], 0);
}
