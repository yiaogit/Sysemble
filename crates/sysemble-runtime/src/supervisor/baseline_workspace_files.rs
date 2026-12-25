//! The second form of the shipped baseline checks, for a workspace itself
//! (`check.workspace.yaml`, design 0033): the loader and the rules of such
//! a verdict take every one, and it asks what the first form asks.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use sysemble_api::{defect_of_meta, CheckDefinition, CheckStep, TargetDefinition};

use super::checks::parse_check;
use super::states::entry_refusal;
use super::verdicts::{hex, DefinitionsEntry};
use crate::target::service::parse_definition;

const BASELINE: &str = "checks/baseline";
const FILE: &str = "check.workspace.yaml";
const TARGET: &str = "checks/baseline/target.workspace.yaml";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn parsed(path: &Path) -> CheckDefinition {
    parse_check(&read(path)).unwrap_or_else(|error| panic!("{}: {}", path.display(), error.message))
}

fn target() -> TargetDefinition {
    parse_definition(&read(&root().join(TARGET)))
        .unwrap_or_else(|error| panic!("{}", error.message))
}

/// The directory of every check, by the check's name.
fn checks() -> BTreeMap<String, PathBuf> {
    fs::read_dir(root().join(BASELINE))
        .expect("checks/baseline")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.is_dir())
        .map(|path| {
            let name = path.file_name().expect("a name").to_string_lossy();
            (name.into_owned(), path.clone())
        })
        .collect()
}

#[test]
fn every_check_has_a_form_that_a_verdict_on_a_workspace_takes() {
    let target = target();
    assert!(target.is_workspace());
    // For a workspace of either processor.
    assert_eq!(target.arch, None);
    assert_eq!(checks().len(), 6);
    for (name, check) in checks() {
        let definition = parsed(&check.join(FILE));
        let paths = definition.target_paths();
        assert_eq!(
            paths.values().collect::<Vec<_>>(),
            [TARGET],
            "{name}: its target"
        );
        let targets = paths
            .into_keys()
            .map(|target_name| (target_name, target.clone()))
            .collect();
        assert_eq!(
            definition.problems_with(&targets),
            Vec::<String>::new(),
            "{name}"
        );
        let refused = entry_refusal(DefinitionsEntry::VerifyRun, &definition, &target);
        assert!(refused.is_none(), "{name}: {refused:?}");
        assert!(definition.has_assert(), "{name}");
    }
}

#[test]
fn the_two_forms_differ_in_the_target_alone() {
    for (name, check) in checks() {
        let (peer, own) = (parsed(&check.join("check.yaml")), parsed(&check.join(FILE)));
        assert_eq!(peer.steps, own.steps, "{name}");
        assert_eq!(peer.repeat(), own.repeat(), "{name}");
        assert_eq!(peer.security_baseline, own.security_baseline, "{name}");
        let mark = own.security_baseline.expect("the mark");
        assert_eq!(mark.id, name);
        assert!(mark.title.is_some_and(|title| !title.is_empty()), "{name}");
    }
}

#[test]
fn what_is_copied_in_is_held_to_its_digest() {
    for (name, check) in checks() {
        let definition = parsed(&check.join(FILE));
        let mut copied = Vec::new();
        for pair in definition.steps.windows(2) {
            let CheckStep::Copy(copy) = &pair[0] else {
                continue;
            };
            let src = copy.src.as_deref().expect("a copy into the machine");
            let CheckStep::Assert(assert) = &pair[1] else {
                panic!("{name}: nothing follows the copy of {src}");
            };
            let held = assert.file_sha256.as_ref().expect("a digest");
            assert_eq!(Some(held.path.as_str()), copy.to.as_deref(), "{name}");
            assert_eq!(
                held.sha256,
                hex(Sha256::digest(read(&root().join(src)))),
                "{name}: {src} has changed; run `sh {BASELINE}/pin.sh`"
            );
            copied.push(src.to_string());
        }
        let expected = ["guest.sh", "params.conf"].map(|file| format!("{BASELINE}/{name}/{file}"));
        assert_eq!(copied, expected);
    }
}

#[test]
fn a_probe_finds_the_defect_of_both_forms() {
    for (name, check) in checks() {
        let meta = read(&check.join("meta.json"));
        for file in ["check.yaml", FILE] {
            let path = format!("{BASELINE}/{name}/{file}");
            let defect = defect_of_meta(&path, &meta).unwrap_or_else(|why| panic!("{path}: {why}"));
            assert_eq!(defect, format!("{BASELINE}/{name}/defect.sh"));
        }
    }
}

/// Sysemble's own start-up script loads rules in every sealed copy of a
/// workspace. Were they counted, a machine without a filter would pass.
#[test]
fn the_packet_filter_check_leaves_out_the_tables_of_the_start_up_script() {
    let script =
        String::from_utf8(read(&root().join("engine/vm/guest/sysemble-bootstrap"))).expect("text");
    let params = String::from_utf8(read(
        &checks()["packet-filter-power-cut"].join("params.conf"),
    ))
    .expect("text");
    let tables: Vec<&str> = script
        .lines()
        .filter_map(|line| line.trim().strip_prefix("'table "))
        .filter_map(|line| line.strip_suffix(" {' \\"))
        .collect();
    assert_eq!(tables.len(), 2, "{tables:?}");
    for table in tables {
        assert!(
            params
                .lines()
                .any(|line| line.strip_prefix("IGNORE_TABLE=") == Some(table)),
            "{table}"
        );
    }
}
