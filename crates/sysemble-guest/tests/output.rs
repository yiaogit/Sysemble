//! Output shape (acceptance row 10): the text report is capped at 60 lines and
//! says how much was omitted, `--json` is complete and valid, and `--full`
//! hashes every file.

mod support;

use support::*;

#[test]
fn text_output_is_capped_and_says_how_much_was_omitted() {
    let old = TempDir::new("cap-old");
    let new = TempDir::new("cap-new");
    for index in 0..200 {
        old.write(&format!("etc/conf-{index:03}.conf"), b"old\n");
        new.write(&format!("etc/conf-{index:03}.conf"), b"new content\n");
    }
    let run = diff(old.path(), new.path(), &[]);
    assert_eq!(run.code(), 0, "{}", run.stderr);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert!(
        lines.len() <= 60,
        "text report has {} lines (max 60)",
        lines.len()
    );
    let last = lines.last().copied().unwrap_or("");
    assert!(
        last.contains("more lines omitted") && last.contains("use --json"),
        "last line: {last:?}"
    );
    assert!(run.stdout.contains("files: +0 -0 ~200"));

    // The JSON output is complete: all 200 changes are there.
    let json_run = diff(old.path(), new.path(), &["--json"]);
    assert_eq!(json_run.code(), 0);
    let json: serde_json::Value = serde_json::from_str(&json_run.stdout).unwrap();
    assert_eq!(json["files"]["modified"].as_array().unwrap().len(), 200);
    // Content diffs are capped per run; the JSON itself is complete.
    assert_eq!(json["stats"]["content_diffs"].as_u64().unwrap(), 100);
}

#[test]
fn short_text_output_has_no_omission_line() {
    let old = TempDir::new("short-old");
    let new = TempDir::new("short-new");
    old.write("etc/one", b"old\n");
    new.write("etc/one", b"new content\n");
    let run = diff(old.path(), new.path(), &[]);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert!(lines.len() <= 60);
    assert!(!run.stdout.contains("more lines omitted"));
}

#[test]
fn full_hashes_every_regular_file() {
    let old = TempDir::new("full-old");
    let new = TempDir::new("full-new");
    for index in 0..3 {
        let name = format!("file-{index}");
        old.write(&name, format!("contents {index}\n").as_bytes());
        std::fs::hard_link(old.join(&name), new.join(&name)).unwrap();
    }

    let default = diff_json(old.path(), new.path());
    assert_eq!(default["files"]["modified"].as_array().unwrap().len(), 0);
    assert_eq!(default["stats"]["digests_computed"], 0);

    let full = diff(old.path(), new.path(), &["--json", "--full"]);
    assert_eq!(full.code(), 0, "{}", full.stderr);
    let json: serde_json::Value = serde_json::from_str(&full.stdout).unwrap();
    assert_eq!(json["files"]["modified"].as_array().unwrap().len(), 0);
    assert_eq!(json["stats"]["files_digested"], 3);
    assert_eq!(json["stats"]["digests_computed"], 6);
    assert!(json["stats"]["digest_bytes"].as_u64().unwrap() > 0);
}

#[test]
fn json_has_the_contract_sections() {
    let old = TempDir::new("sections-old");
    let new = TempDir::new("sections-new");
    old.write("etc/conf", b"old\n");
    new.write("etc/conf", b"new content\n");
    let json = diff_json(old.path(), new.path());
    for key in [
        "files", "packages", "services", "accounts", "skipped", "stats",
    ] {
        assert!(json.get(key).is_some(), "missing top-level key {key}");
    }
    for key in ["added", "removed", "modified"] {
        assert!(json["files"][key].is_array(), "files.{key}");
    }
    for key in ["manager", "installed", "removed", "changed"] {
        assert!(json["packages"].get(key).is_some(), "packages.{key}");
    }
    for key in ["manager", "enabled", "disabled"] {
        assert!(json["services"].get(key).is_some(), "services.{key}");
    }
    for key in [
        "users_added",
        "users_removed",
        "users_modified",
        "groups_added",
        "groups_removed",
        "groups_modified",
    ] {
        assert!(json["accounts"].get(key).is_some(), "accounts.{key}");
    }
    for key in [
        "old_entries",
        "new_entries",
        "skipped_entries",
        "excluded_entries",
        "files_digested",
        "digests_computed",
        "digest_bytes",
        "timings_ms",
    ] {
        assert!(json["stats"].get(key).is_some(), "stats.{key}");
    }
    assert!(json["stats"]["timings_ms"]["total"].is_number());
}
