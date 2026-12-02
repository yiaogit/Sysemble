//! Exclusion list behaviour (acceptance row 8): the default table is data,
//! excluded paths never appear in the result, they are counted in `stats`, and
//! `--exclude-file` replaces the default list instead of extending it.

mod support;

use support::*;

#[test]
fn default_excludes_hide_and_are_counted() {
    let old = TempDir::new("exclude-old");
    let new = TempDir::new("exclude-new");
    for tree in [&old, &new] {
        tree.write("etc/conf", b"same\n");
    }
    old.write("var/log/syslog", b"quiet\n");
    new.write("var/log/syslog", b"noisier now\n");

    let run = diff(old.path(), new.path(), &["--json"]);
    assert_eq!(run.code(), 0, "{}", run.stderr);
    let json: serde_json::Value = serde_json::from_str(&run.stdout).unwrap();
    for list in ["added", "removed", "modified"] {
        for path in paths(&json, "files", list) {
            assert!(
                !path.starts_with("/var/log/"),
                "{path} should have been excluded"
            );
        }
    }
    assert!(
        json["stats"]["excluded_entries"].as_u64().unwrap() >= 2,
        "stats: {}",
        json["stats"]
    );

    let text = diff(old.path(), new.path(), &[]);
    assert!(text.stdout.contains("37 rules from <built-in default>"));
}

#[test]
fn exclude_file_replaces_the_default_list() {
    let old = TempDir::new("exclude-custom-old");
    let new = TempDir::new("exclude-custom-new");
    for tree in [&old, &new] {
        tree.write("etc/conf", b"same\n");
    }
    old.write("etc/keepme", b"old\n");
    new.write("etc/keepme", b"new\n");
    old.write("var/log/syslog", b"quiet\n");
    new.write("var/log/syslog", b"noisier now\n");

    let config = TempDir::new("exclude-config");
    let exclude_file = config.join("exclude.txt");
    std::fs::write(&exclude_file, b"# custom\n/etc/keepme\n").unwrap();
    let run = diff(
        old.path(),
        new.path(),
        &["--json", "--exclude-file", exclude_file.to_str().unwrap()],
    );
    assert_eq!(run.code(), 0, "{}", run.stderr);
    let json: serde_json::Value = serde_json::from_str(&run.stdout).unwrap();
    let file_paths: Vec<String> = ["added", "removed", "modified"]
        .iter()
        .flat_map(|list| paths(&json, "files", list))
        .collect();
    assert!(!file_paths.contains(&"/etc/keepme".to_string()));
    // The default table is gone: /var/log/syslog is now compared.
    assert!(
        file_paths.contains(&"/var/log/syslog".to_string()),
        "file paths: {file_paths:?}"
    );
    let text = diff(
        old.path(),
        new.path(),
        &["--exclude-file", exclude_file.to_str().unwrap()],
    );
    assert!(text.stdout.contains("rules from"));

    let missing = diff(
        old.path(),
        new.path(),
        &["--exclude-file", old.join("nope.txt").to_str().unwrap()],
    );
    assert_eq!(missing.code(), 2);
    assert!(missing.stderr.contains("cannot read exclude file"));
}
