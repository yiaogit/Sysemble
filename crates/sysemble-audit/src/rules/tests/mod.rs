//! Every rule both ways, on small systems.

mod accounts;
mod another_root;
mod at_start;
mod disks;
mod drivers;
mod files;
mod kernel;
mod links;
mod looked_at;
mod mounted;
mod programs;
mod real;
mod refuted;
mod runtime;
mod sensitive;
mod ssh;
mod start_accounts;
mod start_commands;
mod startup;
pub(crate) mod ways;

pub(crate) use files::in_base64;

use serde_json::json;

use crate::catalogue::RULES;
use crate::elf::make::Make;
use crate::elf::X86_64;
use crate::little::{Little, Work};
use crate::report::{Outcome, RuleResult};
use crate::system::{SystemDeclaration, SYSTEM_API_VERSION};

pub(crate) const LOADER: &str = "/lib/ld-linux-x86-64.so.2";

/// A program linked with the C library of [`good`].
pub(crate) fn linked() -> Make {
    Make {
        interpreter: Some(LOADER.to_string()),
        needed: vec!["libc.so.6".to_string()],
        wanted: vec![("libc.so.6".to_string(), "GLIBC_2.34".to_string())],
        ..Make::program(X86_64)
    }
}

pub(crate) fn library(soname: &str) -> Make {
    Make {
        soname: Some(soname.to_string()),
        ..Make::program(X86_64)
    }
}

/// A small system with nothing wrong in it.
pub(crate) fn good() -> Little {
    let little = Little::new();
    let libc = Make {
        offers: vec!["GLIBC_2.2.5".to_string(), "GLIBC_2.34".to_string()],
        ..library("libc.so.6")
    };
    little
        .file("/bin/busybox", 0o755, Make::program(X86_64).bytes())
        .link("/bin/sh", "busybox")
        .link("/sbin/init", "../bin/busybox")
        .file(LOADER, 0o755, library("ld-linux-x86-64.so.2").bytes())
        .file("/lib/libc.so.6", 0o755, libc.bytes())
        .file("/usr/bin/tool", 0o755, linked().bytes())
        .file(
            "/etc/passwd",
            0o644,
            "root:x:0:0:root:/root:/bin/sh\nwww:x:990:990::/srv/www:/bin/false\n",
        )
        .file("/etc/group", 0o644, "root:x:0:\nwww:x:990:\n")
        .file(
            "/etc/shadow",
            0o600,
            "root:!:20000::::::\nwww:!:20000::::::\n",
        )
        .file(
            "/etc/inittab",
            0o644,
            "::sysinit:/etc/init.d/rcS\n::respawn:/bin/httpd -f -u www\n",
        )
        .file(
            "/etc/init.d/rcS",
            0o755,
            "#!/bin/sh\nmount -t proc -o nosuid,nodev,noexec proc /proc\n",
        )
        .link("/bin/httpd", "busybox")
        .file("/srv/www/index.html", 0o644, "hello")
        .dir("/proc", 0o555)
        .dir("/root", 0o700)
        .dir("/tmp", 0o1777);
    little
}

pub(crate) fn declared() -> SystemDeclaration {
    let system: SystemDeclaration = serde_json::from_value(json!({
        "apiVersion": SYSTEM_API_VERSION,
        "name": "Fieldbox",
        "version": "0.3",
        "components": [
            {"name": "busybox", "version": "1.37.0", "files": ["/bin/", "/sbin/"]},
            {"name": "libc", "version": "2.41", "files": ["/lib/"]},
            {"name": "fieldbox", "version": "0.3", "files": ["/usr/bin/tool", "/etc/init.d/"]}
        ],
        "accounts": {"root": {"uid": 0}, "www": {"uid": 990}},
        "ports": [80],
        "shared_directories": ["/tmp"]
    }))
    .unwrap();
    assert_eq!(system.problems(), Vec::<String>::new());
    system
}

pub(crate) fn of<'a>(rules: &'a [RuleResult], id: &str) -> &'a RuleResult {
    rules.iter().find(|rule| rule.id == id).unwrap()
}

/// An SSH server of this release: `9.9p1`.
pub(crate) fn server(release: &str) -> Vec<u8> {
    let says = format!("\0sshd version %s, %s\0OpenSSH_{release}\0OpenSSH_6.6.1*\0");
    [linked().bytes(), says.into_bytes()].concat()
}

/// The same with an SSH server of today that is set up like this.
pub(crate) fn with_ssh(config: &str) -> Little {
    let little = good();
    little
        .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
        .file("/etc/ssh/sshd_config", 0o600, config)
        // `!` would keep root out of a server that does not ask PAM.
        .file(
            "/etc/shadow",
            0o600,
            "root:*:20000::::::\nwww:!:20000::::::\n",
        );
    little
}

/// What a rule says of a system: `pass`, or what its findings are about.
pub(crate) fn says(little: &Little, system: Option<&SystemDeclaration>, id: &str) -> Vec<String> {
    let rules = little.look(system);
    let rule = of(&rules, id);
    match rule.outcome {
        Outcome::Fail => {
            assert_eq!(rule.count as usize, rule.findings.len());
            rule.findings.iter().map(|one| one.what.clone()).collect()
        }
        other => {
            assert!(rule.findings.is_empty(), "{rule:?}");
            // Whatever is no answer says why.
            assert!(other == Outcome::Pass || rule.note.is_some(), "{rule:?}");
            vec![other.as_str().to_string()]
        }
    }
}

/// The same with the declaration that goes with [`good`].
pub(crate) fn with(little: &Little, id: &str) -> Vec<String> {
    says(little, Some(&declared()), id)
}

/// Why the only finding of a rule is one.
pub(crate) fn why(little: &Little, id: &str) -> String {
    let rules = little.look(Some(&declared()));
    let rule = of(&rules, id);
    assert_eq!(rule.findings.len(), 1, "{rule:?}");
    rule.findings[0].why.clone()
}

#[test]
fn a_system_with_nothing_wrong_has_no_finding() {
    let little = good();
    let rules = little.look(Some(&declared()));
    let ids: Vec<&str> = rules.iter().map(|rule| rule.id.as_str()).collect();
    let all: Vec<&str> = RULES.iter().map(|rule| rule.id).collect();
    assert_eq!(ids, all);
    let failed: Vec<&RuleResult> = rules
        .iter()
        .filter(|rule| matches!(rule.outcome, Outcome::Fail | Outcome::NotAnswered))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
    let empty: Vec<&str> = rules
        .iter()
        .filter(|rule| rule.outcome == Outcome::NotApplicable)
        .map(|rule| rule.id.as_str())
        .collect();
    assert_eq!(
        empty,
        [
            "ssh-server-settings",
            "kernel-has-its-modules",
            "kernel-settings",
            "kernel-runtime-settings",
            "unneeded-drivers-kept-out",
            "mounts-restricted",
        ]
    );
}

#[test]
fn every_rule_of_the_catalogue_is_written() {
    let rules = Little::new().look(None);
    for (rule, result) in RULES.iter().zip(&rules) {
        let note = result.note.as_deref().unwrap_or_default();
        assert!(!note.contains("is not written"), "{}", rule.id);
    }
}

#[test]
fn a_rule_without_its_declaration_does_not_apply() {
    let little = good();
    for rule in RULES {
        let says = says(&little, None, rule.id);
        if rule.needs != crate::catalogue::Needs::Nothing {
            assert_eq!(says, ["not_applicable"], "{}", rule.id);
        }
    }
}

/// Nothing at all is there: that is no pass of anything.
#[test]
fn an_empty_disk_passes_no_rule_about_what_is_on_it() {
    let little = Little::new();
    let rules = little.look(Some(&declared()));
    let passed: Vec<&str> = rules
        .iter()
        .filter(|rule| rule.outcome == Outcome::Pass)
        .map(|rule| rule.id.as_str())
        .collect();
    assert_eq!(passed, Vec::<&str>::new());
    assert_eq!(with(&little, "init-can-start"), ["/sbin/init"]);
    // An `/etc` without accounts is another matter.
    little.file("/etc/hostname", 0o644, "x");
    assert_eq!(with(&little, "one-root-account"), ["not_answered"]);
    assert_eq!(with(&little, "programs-can-start"), ["not_answered"]);
}

#[test]
fn an_accepted_finding_stays_and_says_why() {
    let little = good();
    little
        .file("/etc/open", 0o666, "")
        .file("/etc/open2", 0o666, "");
    let mut system = declared();
    system.accept = serde_json::from_value(json!([
        {"rule": "no-file-anyone-can-change", "what": "/etc/open", "because": "a test"}
    ]))
    .unwrap();
    let rules = little.look(Some(&system));
    let rule = of(&rules, "no-file-anyone-can-change");
    assert_eq!(rule.outcome, Outcome::Fail);
    assert_eq!((rule.count, rule.accepted, rule.open()), (2, 1, 1));
    // What nobody accepted comes first.
    assert_eq!(rule.findings[0].what, "/etc/open2");
    assert_eq!(rule.findings[1].accepted.as_deref(), Some("a test"));
}

#[test]
fn all_findings_are_counted_and_only_some_are_written() {
    let little = good();
    for number in 0..crate::FINDINGS_MAX + 7 {
        little.file(&format!("/etc/open{number:03}"), 0o666, "");
    }
    let rules = little.look(Some(&declared()));
    let rule = of(&rules, "no-file-anyone-can-change");
    assert_eq!(rule.count as usize, crate::FINDINGS_MAX + 7);
    let written = serde_json::to_value(rule).unwrap();
    let findings = written["findings"].as_array().unwrap();
    assert_eq!(findings.len(), crate::FINDINGS_MAX);
    assert_eq!(findings[0]["what"], "/etc/open000");
}

#[test]
fn the_same_disk_gives_the_same_result() {
    let little = good();
    little
        .file("/etc/open", 0o666, "")
        .file("/opt/a/b", 0o644, "")
        .file("/opt/a/c", 0o644, "");
    let system = declared();
    assert_eq!(little.look(Some(&system)), little.look(Some(&system)));
}
