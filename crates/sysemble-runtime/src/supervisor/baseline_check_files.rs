//! The security baseline checks the repository ships (`checks/baseline/`,
//! design 0033), held to what can be told without a machine: the real loader
//! takes every check file, every check has its planted defect, and the digests
//! a check file holds are those of the files beside it.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};
use sysemble_api::{CheckStep, TargetDefinition};

use super::checks::parse_check;
use crate::target::outside::{ports_named, probe_of};
use crate::target::peer::checker;
use crate::target::service::parse_definition;

/// Where the checks are, as their own paths say it (under `/work`).
const BASELINE: &str = "checks/baseline";

/// The view from outside, by the checker machine of a sealed verdict.
const OUTSIDE: &str = "check.outside.yaml";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn checks() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(root().join(BASELINE))
        .expect("checks/baseline")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.is_dir())
        .collect();
    found.sort();
    found
}

fn check_files(check: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(check)
        .expect("a check's directory")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "yaml")
        })
        .collect();
    found.sort();
    found
}

fn name(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .expect("a name")
}

#[test]
fn the_first_set_is_there() {
    let checks = checks();
    let names: Vec<&str> = checks.iter().map(|path| name(path)).collect();
    assert_eq!(
        names,
        [
            "audit-disk-full",
            "declared-tcp-ports",
            "packet-filter-power-cut",
            "privileged-programs",
            "services-after-reboot",
            "ssh-keys-only",
        ]
    );
}

#[test]
fn the_loader_takes_every_check_file() {
    for check in checks() {
        let files = check_files(&check);
        assert!(files.contains(&check.join("check.yaml")), "{check:?}");
        for file in files {
            let definition = parse_check(read(&file).as_bytes())
                .unwrap_or_else(|error| panic!("{}: {}", file.display(), error.message));
            let targets: BTreeMap<String, TargetDefinition> = definition
                .target_paths()
                .into_iter()
                .map(|(target, path)| {
                    let parsed = parse_definition(read(&root().join(&path)).as_bytes())
                        .unwrap_or_else(|error| panic!("{path}: {}", error.message));
                    (target, parsed)
                })
                .collect();
            assert_eq!(
                definition.problems_with(&targets),
                Vec::<String>::new(),
                "{}",
                file.display()
            );
            assert!(definition.has_assert(), "{}", file.display());
        }
    }
}

/// The outside files (design 0035) only look: every step after the login
/// prompt is a probe, nothing is copied in and nobody logs in. They ask the
/// same thing as the check beside them, under an id of their own.
#[test]
fn the_outside_files_only_look_from_outside() {
    let mut outside = Vec::new();
    for check in checks() {
        let file = check.join(OUTSIDE);
        if !file.is_file() {
            continue;
        }
        let definition = parse_check(read(&file).as_bytes())
            .unwrap_or_else(|error| panic!("{}: {}", file.display(), error.message));
        assert!(checker::needed_by(&definition), "{}", file.display());
        assert!(!checker::logs_in(&definition), "{}", file.display());
        assert!(
            definition.steps[2..]
                .iter()
                .all(|step| probe_of(step).is_some()),
            "{}",
            file.display()
        );
        let mark = definition.security_baseline.expect("security_baseline");
        assert_eq!(mark.id, format!("{}-outside", name(&check)));
        let inside = parse_check(read(&check.join("check.yaml")).as_bytes())
            .expect("the check beside it")
            .security_baseline
            .expect("security_baseline");
        assert_eq!(
            mark.title,
            inside
                .title
                .map(|title| format!("{title}, seen from outside"))
        );
        outside.push(name(&check).to_string());
    }
    assert_eq!(outside, ["declared-tcp-ports", "ssh-keys-only"]);
}

/// The defect of the port check opens a port the outside file names.
#[test]
fn the_planted_port_is_one_the_outside_file_looks_at() {
    let check = root().join(BASELINE).join("declared-tcp-ports");
    let definition = parse_check(read(&check.join(OUTSIDE)).as_bytes()).expect("parses");
    assert!(read(&check.join("defect.sh")).contains("47021"));
    assert!(ports_named(&definition).contains(&47021));
}

/// Every file a check copies in is beside it, and the step after the copy
/// holds it to its digest: `check.yaml` alone says what is checked.
#[test]
fn a_check_file_pins_what_it_copies_in() {
    for file in checks().iter().flat_map(|check| check_files(check)) {
        let definition = parse_check(read(&file).as_bytes()).expect("parses");
        let mut pinned = 0;
        for (index, step) in definition.steps.iter().enumerate() {
            let CheckStep::Copy(copy) = step else {
                continue;
            };
            let src = copy.src.as_deref().expect("a copy into the machine");
            let source = root().join(src);
            assert_eq!(
                Path::new(src).parent(),
                file.parent()
                    .map(name)
                    .map(|check| Path::new(BASELINE).join(check))
                    .as_deref(),
                "{}: {src}",
                file.display()
            );
            let digest: String = Sha256::digest(fs::read(&source).expect("the copied file"))
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let Some(CheckStep::Assert(assert)) = definition.steps.get(index + 1) else {
                panic!("{}: nothing follows the copy of {src}", file.display());
            };
            let held = assert.file_sha256.as_ref().expect("a digest");
            assert_eq!(Some(held.path.as_str()), copy.to.as_deref());
            assert_eq!(
                held.sha256,
                digest,
                "{}: {src} has changed; run `sh {BASELINE}/pin.sh`",
                file.display()
            );
            pinned += 1;
        }
        // A script and its parameters; the view from outside has neither.
        let expected = if name(&file) == OUTSIDE { 0 } else { 2 };
        assert_eq!(pinned, expected, "{}", file.display());
    }
}

#[test]
fn every_check_has_a_defect_that_says_what_it_breaks() {
    let mut names = Vec::new();
    for check in checks() {
        let path = check.join("defect.sh");
        let text = read(&path);
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("#!/bin/sh"), "{}", path.display());
        let defect = lines
            .next()
            .and_then(|line| line.strip_prefix("# defect: "))
            .unwrap_or_else(|| panic!("{}: line 2 is not `# defect: `", path.display()));
        assert!(
            !defect.is_empty()
                && defect
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "{}: `{defect}`",
            path.display()
        );
        let breaks = lines
            .next()
            .and_then(|line| line.strip_prefix("# breaks: "))
            .unwrap_or_else(|| panic!("{}: line 3 is not `# breaks: `", path.display()));
        assert!(breaks.len() > 10, "{}: `{breaks}`", path.display());
        names.push(defect.to_string());
    }
    let count = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), count, "two defects have the same name");
}

#[test]
fn the_sidecar_marks_the_check_and_names_its_files() {
    for check in checks() {
        let path = check.join("meta.json");
        let meta: serde_json::Value = serde_json::from_str(&read(&path)).expect("meta.json");
        assert_eq!(meta["format"], "sysemble.dev/check-meta/v1");
        assert_eq!(meta["name"], name(&check));
        assert_eq!(meta["security_baseline"], true, "{}", path.display());
        assert!(meta["title"]
            .as_str()
            .is_some_and(|title| !title.is_empty()));
        // The check file carries the same mark; that copy is the one that
        // travels with the evidence.
        let definition = parse_check(read(&check.join("check.yaml")).as_bytes())
            .unwrap_or_else(|error| panic!("{}: {}", check.display(), error.message));
        let mark = definition
            .security_baseline
            .unwrap_or_else(|| panic!("{}: no security_baseline", check.display()));
        assert_eq!(mark.id, name(&check));
        assert_eq!(mark.title.as_deref(), meta["title"].as_str());
        for key in ["check", "params", "defect"] {
            let file = meta[key].as_str().unwrap_or_else(|| panic!("no {key}"));
            assert!(check.join(file).is_file(), "{}: {key}", path.display());
        }
        let outside = check.join(OUTSIDE).is_file();
        assert_eq!(meta["outside_check"].as_str(), outside.then_some(OUTSIDE));
        assert_eq!(meta.get("outside_check_waits_for"), None);
        assert!(check.join("README.md").is_file(), "{}", check.display());
    }
}

/// `KEY=value` lines, comments and blank lines; every key the script asks
/// for is there, and every key there is asked for by some script.
#[test]
fn parameters_parse_and_are_the_ones_asked_for() {
    for check in checks() {
        let mut keys = Vec::new();
        for line in read(&check.join("params.conf")).lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .unwrap_or_else(|| panic!("{}: `{line}`", check.display()));
            assert!(
                key.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') && !key.is_empty(),
                "{}: `{line}`",
                check.display()
            );
            assert_eq!(value.trim(), value, "{}: `{line}`", check.display());
            keys.push(key.to_string());
        }
        assert!(!keys.is_empty(), "{}", check.display());
        let mut scripts = String::new();
        let guest = check.join("guest.sh");
        if guest.is_file() {
            scripts.push_str(&read(&guest));
        }
        for key in keys {
            assert!(scripts.contains(&key), "{}: {key}", check.display());
        }
    }
}

#[test]
fn the_scripts_are_well_formed() {
    let mut scripts = vec![root().join(BASELINE).join("pin.sh")];
    for check in checks() {
        for entry in fs::read_dir(&check).expect("a check's directory") {
            let path = entry.expect("entry").path();
            if path.extension().is_some_and(|extension| extension == "sh") {
                scripts.push(path);
            }
        }
    }
    assert!(scripts.len() > 12);
    for script in scripts {
        let output = Command::new("bash")
            .arg("-n")
            .arg(&script)
            .output()
            .expect("bash");
        assert!(
            output.status.success(),
            "{}: {}",
            script.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
