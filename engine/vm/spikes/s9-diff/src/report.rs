//! JSON document and one-screen text summary.

use std::collections::BTreeMap;

use crate::acct::AccountDiff;
use crate::json::J;
use crate::model::{Entry, FileChange, FileStats, Kind};
use crate::pkg::PackageDiff;
use crate::svc::ServiceDiff;
use crate::util::{bytes_display, hex, human_size, mode_string};

pub struct Timings {
    pub total_ms: f64,
    pub scan_before_ms: f64,
    pub scan_after_ms: f64,
    pub compare_ms: f64,
    pub digest_ms: f64,
    pub packages_ms: f64,
    pub services_ms: f64,
    pub accounts_ms: f64,
    pub content_ms: f64,
}

pub struct Options {
    pub hash_all: bool,
    pub exclude_source: String,
    pub exclude_rules: usize,
    pub content_max_bytes: u64,
    pub max_diff_lines: usize,
    pub generated_at: u64,
}

pub struct ReportInput<'a> {
    pub before: &'a str,
    pub after: &'a str,
    pub options: &'a Options,
    pub before_scan: &'a crate::scan::ScanResult,
    pub after_scan: &'a crate::scan::ScanResult,
    pub stats: &'a FileStats,
    pub files: &'a [FileChange],
    pub pkg: &'a PackageDiff,
    pub svc: &'a ServiceDiff,
    pub acct: &'a AccountDiff,
    pub timings: &'a Timings,
    pub folded: &'a BTreeMap<String, usize>,
    pub notes: &'a [String],
    pub warnings: &'a [String],
}

fn clean_path(p: &[u8]) -> bool {
    std::str::from_utf8(p).is_ok() && !p.iter().any(|b| *b < 0x20 || *b == 0x7f)
}

fn path_j(p: &[u8]) -> J {
    if clean_path(p) {
        J::s(std::str::from_utf8(p).unwrap())
    } else {
        J::s(bytes_display(p))
    }
}

fn push_path_field(pairs: &mut Vec<(&'static str, J)>, key: &'static str, p: &[u8]) {
    if clean_path(p) {
        pairs.push((key, J::s(std::str::from_utf8(p).unwrap())));
    } else {
        pairs.push((key, J::s(bytes_display(p))));
        pairs.push(("path_hex", J::s(hex(p))));
    }
}

fn xattr_json(e: &Entry) -> J {
    let mut pairs: Vec<(String, J)> = Vec::new();
    for (k, v) in &e.xattrs {
        let shown = if v.len() > 64 {
            format!("{}...", hex(&v[..64]))
        } else {
            hex(v)
        };
        pairs.push((bytes_display(k), J::s(shown)));
    }
    J::O(pairs)
}

fn meta_json(e: &Entry) -> J {
    let mut pairs: Vec<(&str, J)> = vec![
        ("kind", J::s(e.kind.as_str())),
        ("mode", J::s(mode_string(e.mode))),
        ("uid", J::U(e.uid as u64)),
        ("gid", J::U(e.gid as u64)),
        ("size", J::U(e.size)),
        ("mtime", J::I(e.mtime)),
        ("mtime_ns", J::I(e.mtime_ns)),
        ("ctime", J::I(e.ctime)),
        ("ctime_ns", J::I(e.ctime_ns)),
        ("nlink", J::U(e.nlink)),
    ];
    if let Some(t) = &e.target {
        pairs.push(("target", J::s(bytes_display(t))));
    }
    if !e.xattrs.is_empty() {
        pairs.push(("xattrs", xattr_json(e)));
    }
    if let Some(c) = &e.caps {
        pairs.push(("capabilities", J::s(c.clone())));
    }
    if e.kind == Kind::Char || e.kind == Kind::Block {
        pairs.push(("rdev", J::s(format!("{}:{}", e.rdev >> 8, e.rdev & 0xff))));
    }
    J::o(pairs)
}

fn diff_json(d: &crate::model::TextDiff) -> J {
    let lines = d
        .lines
        .iter()
        .map(|(op, text)| {
            J::o(vec![
                ("op", J::s(op.to_string())),
                ("text", J::s(text.clone())),
            ])
        })
        .collect();
    J::o(vec![
        ("lines", J::A(lines)),
        ("omitted_lines", J::U(d.omitted_lines as u64)),
        ("truncated", J::Bool(d.truncated)),
    ])
}

fn file_json(fc: &FileChange) -> J {
    let mut pairs: Vec<(&'static str, J)> = Vec::new();
    push_path_field(&mut pairs, "path", &fc.path);
    pairs.push(("change", J::s(fc.change.as_str())));
    pairs.push((
        "reasons",
        J::A(fc.reasons.iter().map(|r| J::s(*r)).collect()),
    ));
    let kind = fc
        .new
        .as_ref()
        .or(fc.old.as_ref())
        .map(|e| e.kind.as_str())
        .unwrap_or("unknown");
    pairs.push(("kind", J::s(kind)));
    pairs.push(("content_changed", J::Bool(fc.content_changed)));
    pairs.push((
        "trigger",
        match fc.trigger {
            Some(t) => J::s(t),
            None => J::Null,
        },
    ));
    pairs.push((
        "sha256_before",
        match &fc.digest_old {
            Some(d) => J::s(hex(d)),
            None => J::Null,
        },
    ));
    pairs.push((
        "sha256_after",
        match &fc.digest_new {
            Some(d) => J::s(hex(d)),
            None => J::Null,
        },
    ));
    pairs.push((
        "hardlinks",
        J::A(fc.hardlink_siblings.iter().map(|p| path_j(p)).collect()),
    ));
    pairs.push((
        "before",
        match &fc.old {
            Some(e) => meta_json(e),
            None => J::Null,
        },
    ));
    pairs.push((
        "after",
        match &fc.new {
            Some(e) => meta_json(e),
            None => J::Null,
        },
    ));
    pairs.push((
        "diff",
        match &fc.diff {
            Some(d) => diff_json(d),
            None => J::Null,
        },
    ));
    J::o(pairs)
}

fn pkg_json(p: &PackageDiff, folded: &BTreeMap<String, usize>) -> J {
    let added = p
        .added
        .iter()
        .map(|c| {
            J::o(vec![
                ("name", J::s(c.name.clone())),
                ("version", J::s(c.version.clone())),
                ("arch", J::s(c.arch.clone())),
                ("list_entries", J::U(c.file_count as u64)),
                (
                    "folded_files",
                    J::U(*folded.get(&c.name).unwrap_or(&0) as u64),
                ),
            ])
        })
        .collect();
    let removed = p
        .removed
        .iter()
        .map(|c| {
            J::o(vec![
                ("name", J::s(c.name.clone())),
                ("version", J::s(c.version.clone())),
                ("arch", J::s(c.arch.clone())),
                ("list_entries", J::U(c.file_count as u64)),
                (
                    "folded_files",
                    J::U(*folded.get(&c.name).unwrap_or(&0) as u64),
                ),
            ])
        })
        .collect();
    let upgraded = p
        .upgraded
        .iter()
        .map(|u| {
            J::o(vec![
                ("name", J::s(u.name.clone())),
                ("from", J::s(u.from.clone())),
                ("to", J::s(u.to.clone())),
            ])
        })
        .collect();
    J::o(vec![
        ("adapter", J::s(p.adapter.clone())),
        ("status", J::s(p.status.clone())),
        ("detail", J::s(p.detail.clone())),
        ("added", J::A(added)),
        ("removed", J::A(removed)),
        ("upgraded", J::A(upgraded)),
        (
            "notes",
            J::A(p.notes.iter().map(|n| J::s(n.clone())).collect()),
        ),
    ])
}

fn svc_json(s: &ServiceDiff) -> J {
    let pair = |(t, u): &(String, String)| {
        J::o(vec![("target", J::s(t.clone())), ("unit", J::s(u.clone()))])
    };
    J::o(vec![
        ("adapter", J::s(s.adapter.clone())),
        ("status", J::s(s.status.clone())),
        ("detail", J::s(s.detail.clone())),
        ("enabled", J::A(s.enabled.iter().map(pair).collect())),
        ("disabled", J::A(s.disabled.iter().map(pair).collect())),
    ])
}

fn acct_json(a: &AccountDiff) -> J {
    let users = |v: &Vec<crate::acct::UserOut>| {
        J::A(
            v.iter()
                .map(|u| {
                    J::o(vec![
                        ("name", J::s(u.name.clone())),
                        ("uid", J::s(u.uid.clone())),
                        ("gid", J::s(u.gid.clone())),
                        ("home", J::s(u.home.clone())),
                        ("shell", J::s(u.shell.clone())),
                    ])
                })
                .collect(),
        )
    };
    let groups = |v: &Vec<crate::acct::GroupOut>| {
        J::A(
            v.iter()
                .map(|g| {
                    J::o(vec![
                        ("name", J::s(g.name.clone())),
                        ("gid", J::s(g.gid.clone())),
                        ("members", J::s(g.members.clone())),
                    ])
                })
                .collect(),
        )
    };
    let modified = |v: &Vec<(String, Vec<String>)>| {
        J::A(
            v.iter()
                .map(|(n, fields)| {
                    J::o(vec![
                        ("name", J::s(n.clone())),
                        (
                            "fields",
                            J::A(fields.iter().map(|f| J::s(f.clone())).collect()),
                        ),
                    ])
                })
                .collect(),
        )
    };
    J::o(vec![
        ("status", J::s(a.status.clone())),
        ("detail", J::s(a.detail.clone())),
        ("users_added", users(&a.users_added)),
        ("users_removed", users(&a.users_removed)),
        ("users_modified", modified(&a.users_modified)),
        ("groups_added", groups(&a.groups_added)),
        ("groups_removed", groups(&a.groups_removed)),
        ("groups_modified", modified(&a.groups_modified)),
        (
            "id_ranges",
            J::A(
                a.id_ranges
                    .iter()
                    .map(|r| {
                        J::o(vec![
                            ("file", J::s(r.file.clone())),
                            ("name", J::s(r.name.clone())),
                            ("from", J::s(r.from.clone())),
                            ("to", J::s(r.to.clone())),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "notes",
            J::A(a.notes.iter().map(|n| J::s(n.clone())).collect()),
        ),
    ])
}

pub fn build_json(input: &ReportInput) -> String {
    let files: Vec<J> = input.files.iter().map(file_json).collect();
    let summary = J::o(vec![
        ("unchanged_entries", J::U(input.stats.unchanged as u64)),
        ("entries_before", J::U(input.stats.total_before as u64)),
        ("entries_after", J::U(input.stats.total_after as u64)),
        ("files_added", J::U(input.stats.added as u64)),
        ("files_removed", J::U(input.stats.removed as u64)),
        (
            "files_modified_content",
            J::U(input.stats.modified_content as u64),
        ),
        (
            "files_modified_metadata_only",
            J::U(input.stats.modified_metadata as u64),
        ),
        ("type_changes", J::U(input.stats.type_changed as u64)),
        ("digests_computed", J::U(input.stats.digests_computed as u64)),
        ("digest_bytes", J::U(input.stats.digest_bytes)),
        ("packages_added", J::U(input.pkg.added.len() as u64)),
        ("packages_removed", J::U(input.pkg.removed.len() as u64)),
        ("packages_upgraded", J::U(input.pkg.upgraded.len() as u64)),
        (
            "package_files_folded",
            J::U(input.folded.values().sum::<usize>() as u64),
        ),
        ("services_enabled", J::U(input.svc.enabled.len() as u64)),
        ("services_disabled", J::U(input.svc.disabled.len() as u64)),
        ("users_added", J::U(input.acct.users_added.len() as u64)),
        ("users_removed", J::U(input.acct.users_removed.len() as u64)),
        ("groups_added", J::U(input.acct.groups_added.len() as u64)),
        (
            "excluded_paths_skipped",
            J::U(
                (input.before_scan.excluded_boundaries
                    + input.after_scan.excluded_boundaries) as u64,
            ),
        ),
        ("warnings", J::U(input.warnings.len() as u64)),
    ]);
    let timings = J::o(vec![
        ("total", J::F(input.timings.total_ms)),
        ("scan_before", J::F(input.timings.scan_before_ms)),
        ("scan_after", J::F(input.timings.scan_after_ms)),
        ("compare_metadata", J::F(input.timings.compare_ms)),
        ("digest", J::F(input.timings.digest_ms)),
        ("package_db", J::F(input.timings.packages_ms)),
        ("services", J::F(input.timings.services_ms)),
        ("accounts", J::F(input.timings.accounts_ms)),
        ("content_diff", J::F(input.timings.content_ms)),
    ]);
    let doc = J::o(vec![
        ("schema", J::U(1)),
        ("tool", J::s("s9diff")),
        ("version", J::s(env!("CARGO_PKG_VERSION"))),
        ("generated_at", J::U(input.options.generated_at)),
        ("before", J::s(input.before)),
        ("after", J::s(input.after)),
        (
            "options",
            J::o(vec![
                ("hash_all", J::Bool(input.options.hash_all)),
                ("exclude_source", J::s(input.options.exclude_source.clone())),
                ("exclude_rules", J::U(input.options.exclude_rules as u64)),
                (
                    "content_max_bytes",
                    J::U(input.options.content_max_bytes),
                ),
                (
                    "max_diff_lines",
                    J::U(input.options.max_diff_lines as u64),
                ),
            ]),
        ),
        (
            "environment",
            J::o(vec![
                ("arch", J::s(std::env::consts::ARCH)),
                ("os", J::s(std::env::consts::OS)),
                ("hash", J::s("sha256")),
                ("mounts_read_only", J::Bool(true)),
            ]),
        ),
        ("summary", summary),
        ("timings_ms", timings),
        (
            "changes",
            J::o(vec![
                ("files", J::A(files)),
                ("packages", pkg_json(input.pkg, input.folded)),
                ("services", svc_json(input.svc)),
                ("accounts", acct_json(input.acct)),
            ]),
        ),
        (
            "notes",
            J::A(input.notes.iter().map(|n| J::s(n.clone())).collect()),
        ),
        (
            "warnings",
            J::A(input.warnings.iter().map(|n| J::s(n.clone())).collect()),
        ),
    ]);
    doc.to_string_pretty() + "\n"
}

pub fn build_text(input: &ReportInput) -> Vec<String> {
    let mut head: Vec<String> = Vec::new();
    head.push(format!("s9diff {} -> {}", input.before, input.after));
    head.push(format!(
        "files: +{} -{} ~{} (content {}, metadata/type {})   unchanged {} / {}",
        input.stats.added,
        input.stats.removed,
        input.stats.modified_content + input.stats.modified_metadata,
        input.stats.modified_content,
        input.stats.modified_metadata,
        input.stats.unchanged,
        input.stats.total_after
    ));
    head.push(format!(
        "packages: {} {} (+{} -{} ^{})   services: {} {} (+{} -{})   accounts: {} (+{} users, +{} groups)",
        input.pkg.adapter,
        input.pkg.status,
        input.pkg.added.len(),
        input.pkg.removed.len(),
        input.pkg.upgraded.len(),
        input.svc.adapter,
        input.svc.status,
        input.svc.enabled.len(),
        input.svc.disabled.len(),
        input.acct.status,
        input.acct.users_added.len(),
        input.acct.groups_added.len(),
    ));
    head.push(format!(
        "timings: total {:.1} ms = scan {:.1}+{:.1}, compare {:.1}, digest {:.1}, pkg {:.1}, svc {:.1}, acct {:.1}, content {:.1}",
        input.timings.total_ms,
        input.timings.scan_before_ms,
        input.timings.scan_after_ms,
        input.timings.compare_ms,
        input.timings.digest_ms,
        input.timings.packages_ms,
        input.timings.services_ms,
        input.timings.accounts_ms,
        input.timings.content_ms
    ));
    if input.pkg.status != "ok" {
        head.push(format!(
            "note: packages not compared: {}",
            input.pkg.detail
        ));
    }
    if input.svc.status != "ok" {
        head.push(format!(
            "note: services not compared: {}",
            input.svc.detail
        ));
    }
    head.push(String::new());

    let mut detail: Vec<String> = Vec::new();
    if !input.pkg.added.is_empty() || !input.pkg.removed.is_empty() || !input.pkg.upgraded.is_empty()
    {
        detail.push("package changes:".to_string());
        for c in &input.pkg.added {
            detail.push(format!(
                "  + {} {} ({}, {} list entries, {} folded)",
                c.name,
                c.version,
                input.pkg.adapter,
                c.file_count,
                input.folded.get(&c.name).copied().unwrap_or(0)
            ));
        }
        for c in &input.pkg.removed {
            detail.push(format!(
                "  - {} {} ({} list entries, {} folded)",
                c.name,
                c.version,
                c.file_count,
                input.folded.get(&c.name).copied().unwrap_or(0)
            ));
        }
        for u in &input.pkg.upgraded {
            detail.push(format!("  ^ {} {} -> {}", u.name, u.from, u.to));
        }
    }
    if !input.svc.enabled.is_empty() || !input.svc.disabled.is_empty() {
        detail.push("service changes:".to_string());
        for (target, unit) in &input.svc.enabled {
            detail.push(format!("  + {}: {} ({})", target, unit, input.svc.adapter));
        }
        for (target, unit) in &input.svc.disabled {
            detail.push(format!("  - {}: {} ({})", target, unit, input.svc.adapter));
        }
    }
    if !input.acct.users_added.is_empty()
        || !input.acct.users_removed.is_empty()
        || !input.acct.users_modified.is_empty()
        || !input.acct.groups_added.is_empty()
        || !input.acct.groups_removed.is_empty()
    {
        detail.push("account changes:".to_string());
        for u in &input.acct.users_added {
            detail.push(format!(
                "  + user {} (uid {}, gid {}, shell {})",
                u.name, u.uid, u.gid, u.shell
            ));
        }
        for u in &input.acct.users_removed {
            detail.push(format!("  - user {} (uid {})", u.name, u.uid));
        }
        for g in &input.acct.groups_added {
            detail.push(format!("  + group {} (gid {})", g.name, g.gid));
        }
        for g in &input.acct.groups_removed {
            detail.push(format!("  - group {} (gid {})", g.name, g.gid));
        }
        for (name, fields) in &input.acct.users_modified {
            detail.push(format!("  ~ user {} [{}]", name, fields.join(",")));
        }
        for r in &input.acct.id_ranges {
            if r.from.is_empty() {
                detail.push(format!("  + {} {} {}", r.file, r.name, r.to));
            } else if r.to.is_empty() {
                detail.push(format!("  - {} {} {}", r.file, r.name, r.from));
            } else {
                detail.push(format!(
                    "  ~ {} {} {} -> {}",
                    r.file, r.name, r.from, r.to
                ));
            }
        }
    }
    if !input.files.is_empty() {
        detail.push("file changes:".to_string());
        let mut diff_budget = 10usize;
        for fc in input.files {
            let size = fc
                .new
                .as_ref()
                .or(fc.old.as_ref())
                .map(|e| e.size)
                .unwrap_or(0);
            let path = bytes_display(&fc.path);
            match fc.change {
                crate::model::Change::Added => {
                    detail.push(format!("  + {} ({})", path, human_size(size)))
                }
                crate::model::Change::Removed => {
                    detail.push(format!("  - {} ({})", path, human_size(size)))
                }
                crate::model::Change::Modified => {
                    let e = fc.new.as_ref().unwrap();
                    detail.push(format!(
                        "  ~ {} [{}] ({})",
                        path,
                        fc.reasons.join(","),
                        e.kind.as_str()
                    ));
                    if let Some(d) = &fc.diff {
                        if diff_budget > 0 {
                            diff_budget -= 1;
                            for (op, text) in d.lines.iter().take(8) {
                                let line = format!("      {} {}", op, text);
                                detail.push(truncate_chars(&line, 160));
                                diff_budget = diff_budget.saturating_sub(1);
                                if diff_budget == 0 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if !fc.hardlink_siblings.is_empty() {
                detail.push(format!(
                    "      hardlinked with: {}",
                    fc.hardlink_siblings
                        .iter()
                        .map(|p| bytes_display(p))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
    }
    if !input.notes.is_empty() {
        detail.push("notes:".to_string());
        for n in input.notes {
            detail.push(format!("  - {}", n));
        }
    }

    let budget = 40usize.saturating_sub(head.len() + 1);
    let mut out = head;
    if detail.len() <= budget {
        out.extend(detail);
    } else {
        let omitted = detail.len() - budget;
        out.extend(detail.into_iter().take(budget));
        out.push(format!(
            "... {omitted} more lines omitted; full detail in the JSON output"
        ));
    }
    out
}

fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(n).collect();
        out.push_str("...");
        out
    }
}
