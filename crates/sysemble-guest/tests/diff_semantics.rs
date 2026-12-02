//! Service and account sections (acceptance rows 6 and 7).

mod support;

use support::*;

fn systemd_tree(label: &str, links: &[(&str, &str)]) -> TempDir {
    let tree = TempDir::new(label);
    for unit in ["sshd.service", "cron.service", "getty@tty2.service"] {
        tree.write(&format!("usr/lib/systemd/system/{unit}"), b"[Unit]\n");
    }
    for (target_dir, unit) in links {
        tree.mkdir(&format!("etc/systemd/system/{target_dir}"));
        let link = tree.join(&format!("etc/systemd/system/{target_dir}/{unit}"));
        std::os::unix::fs::symlink(format!("/usr/lib/systemd/system/{unit}"), link).unwrap();
    }
    tree
}

#[test]
fn systemd_enable_and_disable_are_reported() {
    let old = systemd_tree(
        "systemd-old",
        &[("multi-user.target.wants", "sshd.service")],
    );
    let new = systemd_tree("systemd-new", &[("timers.target.wants", "cron.service")]);
    let json = diff_json(old.path(), new.path());
    assert_eq!(json["services"]["manager"], "systemd");
    assert_eq!(json["services"]["status"], "ok");
    let enabled = &json["services"]["enabled"][0];
    assert_eq!(enabled["scope"], "timers.target");
    assert_eq!(enabled["unit"], "cron.service");
    assert_eq!(enabled["manager"], "systemd");
    let disabled = &json["services"]["disabled"][0];
    assert_eq!(disabled["unit"], "sshd.service");

    // The enablement links themselves are not repeated as file changes.
    for list in ["added", "removed", "modified"] {
        for path in paths(&json, "files", list) {
            assert!(
                !path.contains("/etc/systemd/system/"),
                "{path} should be folded into services"
            );
        }
    }
    assert!(json["stats"]["service_links_suppressed"].as_u64().unwrap() >= 1);
}

#[test]
fn openrc_runlevel_changes_are_reported() {
    let old = TempDir::new("openrc-old");
    let new = TempDir::new("openrc-new");
    for tree in [&old, &new] {
        tree.write("etc/init.d/s9dummy", b"#!/sbin/openrc-run\n");
        tree.mkdir("etc/runlevels/boot");
        tree.mkdir("etc/runlevels/default");
    }
    std::os::unix::fs::symlink(
        "/etc/init.d/s9dummy",
        new.join("etc/runlevels/default/s9dummy"),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        "/etc/init.d/bootmisc",
        old.join("etc/runlevels/boot/bootmisc"),
    )
    .unwrap();

    let json = diff_json(old.path(), new.path());
    assert_eq!(json["services"]["manager"], "openrc");
    assert_eq!(json["services"]["enabled"][0]["scope"], "default");
    assert_eq!(json["services"]["enabled"][0]["unit"], "s9dummy");
    assert_eq!(json["services"]["disabled"][0]["scope"], "boot");
    assert_eq!(json["services"]["disabled"][0]["unit"], "bootmisc");
}

#[test]
fn no_service_manager_is_null_and_explained() {
    let old = TempDir::new("srv-none-old");
    let new = TempDir::new("srv-none-new");
    old.write("etc/conf", b"a\n");
    new.write("etc/conf", b"b\n");
    let json = diff_json(old.path(), new.path());
    assert!(json["services"]["manager"].is_null());
    assert_eq!(json["services"]["status"], "skipped");
    assert!(skipped(&json)
        .iter()
        .any(|reason| reason.starts_with("services: no systemd unit tree")));
}

#[test]
fn account_changes_are_reported_without_hashes() {
    let old = TempDir::new("accounts-old");
    let new = TempDir::new("accounts-new");
    old.write(
        "etc/passwd",
        b"root:x:0:0:root:/root:/bin/bash\nalice:x:1000:1000::/home/alice:/bin/sh\nbob:x:1001:1001::/home/bob:/bin/sh\n",
    );
    old.write("etc/group", b"root:x:0:\nusers:x:100:alice\n");
    old.write(
        "etc/shadow",
        b"root:secret-hash-root:19000:0:99999:7:::\nalice:secret-hash-old:19000:0:99999:7:::\nbob:secret-hash-bob:19000:0:99999:7:::\n",
    );
    old.write("etc/gshadow", b"root:*::\nusers:!:alice:\n");
    old.write("etc/subuid", b"");

    new.write(
        "etc/passwd",
        b"root:x:0:0:root:/root:/bin/bash\nalice:x:1000:1000::/home/alice:/bin/zsh\ncarol:x:1002:1002::/home/carol:/bin/sh\n",
    );
    new.write(
        "etc/group",
        b"root:x:0:\nusers:x:100:alice,bob\ncarol:x:1002:\n",
    );
    new.write(
        "etc/shadow",
        b"root:secret-hash-root:19000:0:99999:7:::\nalice:secret-hash-new:19001:0:99999:7:::\ncarol:!:19001:0:99999:7:::\n",
    );
    new.write("etc/gshadow", b"root:*::\nusers:!:alice,bob:\n");
    new.write("etc/subuid", b"carol:100000:65536\n");

    let run = diff(old.path(), new.path(), &["--json"]);
    assert_eq!(run.code(), 0, "{}", run.stderr);
    let json: serde_json::Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(json["accounts"]["status"], "ok");
    assert_eq!(json["accounts"]["users_added"][0]["name"], "carol");
    assert_eq!(json["accounts"]["users_added"][0]["uid"], "1002");
    assert_eq!(json["accounts"]["users_removed"][0]["name"], "bob");
    let alice = json["accounts"]["users_modified"]
        .as_array()
        .unwrap()
        .iter()
        .find(|user| user["name"] == "alice")
        .expect("alice modified");
    let fields: Vec<&str> = alice["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.as_str().unwrap())
        .collect();
    assert!(fields.contains(&"shell"), "fields: {fields:?}");
    assert!(fields.contains(&"password"), "fields: {fields:?}");
    let users_group = json["accounts"]["groups_modified"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "users")
        .expect("users group modified");
    assert!(users_group["fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|field| field == "members"));
    assert_eq!(json["accounts"]["groups_added"][0]["name"], "carol");
    assert_eq!(json["accounts"]["id_ranges"][0]["file"], "subuid");
    assert_eq!(json["accounts"]["id_ranges"][0]["name"], "carol");

    // The hashes never appear in any output.
    assert!(!run.stdout.contains("secret-hash"), "hash leaked into JSON");
    // Account files (including the shadow file) are not repeated as files.
    for list in ["added", "removed", "modified"] {
        for path in paths(&json, "files", list) {
            assert!(
                !path.starts_with("/etc/passwd")
                    && !path.starts_with("/etc/shadow")
                    && !path.starts_with("/etc/group")
                    && !path.starts_with("/etc/gshadow")
                    && !path.starts_with("/etc/subuid"),
                "{path} should be folded into accounts"
            );
        }
    }
    assert!(json["stats"]["account_files_suppressed"].as_u64().unwrap() >= 1);

    let text = diff(old.path(), new.path(), &[]);
    assert!(!text.stdout.contains("secret-hash"));
    assert!(text.stdout.contains("~ user alice [shell,password]"));
}

#[test]
fn shadow_contents_are_never_printed_even_when_accounts_cannot_be_compared() {
    let old = TempDir::new("shadow-old");
    let new = TempDir::new("shadow-new");
    old.write("etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
    old.write("etc/group", b"root:x:0:\n");
    old.write("etc/shadow", b"root:SECRET-OLD-HASH:19000:0:99999:7:::\n");
    old.write(
        "etc/shadow-",
        b"root:SECRET-OLD-BACKUP:19000:0:99999:7:::\n",
    );
    old.write("etc/gshadow-", b"root:SECRET-OLD-GSHADOW:\n");
    // The newer root has no /etc/passwd, so the account adapter reports
    // skipped and no longer suppresses the account files.
    new.write("etc/group", b"root:x:0:\n");
    new.write(
        "etc/shadow",
        b"root:SECRET-NEW-HASH-LONGER:19001:0:99999:7:::\n",
    );
    // Both sides have the `-` backups and they differ, so the files are really
    // "modified" (not added/removed) and must still not get a line diff.
    new.write(
        "etc/shadow-",
        b"root:SECRET-NEW-BACKUP-EVEN-LONGER:19001:0:99999:7:::\n",
    );
    new.write("etc/gshadow-", b"root:SECRET-NEW-GSHADOW-EVEN-LONGER:\n");

    let run = diff(old.path(), new.path(), &["--json"]);
    assert_eq!(run.code(), 0, "{}", run.stderr);
    assert!(
        !run.stdout.contains("SECRET"),
        "a password hash leaked: {}",
        run.stdout
    );
    let json: serde_json::Value = serde_json::from_str(&run.stdout).unwrap();
    let shadow = json["files"]["modified"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["path"] == "/etc/shadow")
        .expect("/etc/shadow should still be reported as a changed file");
    assert!(
        shadow.get("diff").is_none(),
        "no line diff may be generated for /etc/shadow: {shadow}"
    );
    for backup in ["/etc/shadow-", "/etc/gshadow-"] {
        let entry = json["files"]["modified"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["path"] == backup)
            .unwrap_or_else(|| panic!("{backup} should be a modified file"));
        assert!(
            entry.get("diff").is_none(),
            "no line diff may be generated for {backup}: {entry}"
        );
    }
    assert!(!run.stderr.contains("SECRET"));
}

#[test]
fn group_member_change_is_reported() {
    let old = TempDir::new("group-old");
    let new = TempDir::new("group-new");
    for tree in [&old, &new] {
        tree.write("etc/passwd", b"root:x:0:0:root:/root:/bin/sh\n");
        tree.write("etc/shadow", b"root:!:19000:0:99999:7:::\n");
    }
    old.write("etc/group", b"root:x:0:\nwheel:x:10:alice\n");
    new.write("etc/group", b"root:x:0:\nwheel:x:10:alice,bob\n");
    let json = diff_json(old.path(), new.path());
    let wheel = json["accounts"]["groups_modified"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "wheel")
        .expect("wheel modified");
    assert!(wheel["fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|field| field == "members"));
}
