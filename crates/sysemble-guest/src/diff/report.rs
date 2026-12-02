//! Output builders: the JSON document (`--json`) and the bounded text report.
//!
//! The JSON structure is the one the contract (K9) fixes:
//! `files`, `packages`, `services`, `accounts`, `skipped`, `stats`. Lists are
//! sorted, so the same input produces the same document apart from the
//! measured `stats.timings_ms` values (they are measurements, not data).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::diff::accounts::AccountsDiff;
use crate::diff::model::{Change, Entry, FileChange, TextDiff};
use crate::diff::packages::PackagesDiff;
use crate::diff::services::ServicesDiff;
use crate::util::{escape_bytes, hex, human_size, mode_string, needs_hex, truncate_chars};

/// Hard line cap for the text report (contract K9).
pub const TEXT_MAX_LINES: usize = 60;

#[derive(Clone, Copy, Debug, Default)]
pub struct Timings {
    pub total_ms: f64,
    pub scan_old_ms: f64,
    pub scan_new_ms: f64,
    pub compare_ms: f64,
    pub digest_ms: f64,
    pub packages_ms: f64,
    pub services_ms: f64,
    pub accounts_ms: f64,
    pub content_ms: f64,
}

#[derive(Default)]
pub struct Counters {
    pub files_folded: usize,
    pub package_state_files_suppressed: usize,
    pub service_links_suppressed: usize,
    pub account_files_suppressed: usize,
    pub content_diffs: usize,
}

pub struct ReportInput<'a> {
    pub old_spec: &'a str,
    pub new_spec: &'a str,
    pub files: &'a [FileChange],
    pub packages: &'a PackagesDiff,
    pub services: &'a ServicesDiff,
    pub accounts: &'a AccountsDiff,
    pub skipped: &'a [String],
    pub stats: &'a crate::diff::model::FileStats,
    pub timings: &'a Timings,
    pub counters: &'a Counters,
    pub excluded_entries: usize,
    pub skipped_entries: usize,
    pub excluded_source: &'a str,
    pub excluded_rules: usize,
    pub full: bool,
    /// package name -> number of this diff's file changes folded into it
    pub folded_per_package: &'a BTreeMap<String, usize>,
}

#[derive(Serialize)]
struct Report {
    files: FilesSection,
    packages: PackagesSection,
    services: ServicesSection,
    accounts: AccountsSection,
    skipped: Vec<String>,
    stats: StatsSection,
}

#[derive(Serialize)]
struct FilesSection {
    added: Vec<PathEntry>,
    removed: Vec<PathEntry>,
    modified: Vec<ModifiedEntry>,
}

#[derive(Serialize)]
struct PathEntry {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path_hex: Option<String>,
    kind: &'static str,
    mode: String,
    uid: u32,
    gid: u32,
    size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    symlink_target: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hardlinks: Vec<String>,
}

#[derive(Serialize)]
struct ModifiedEntry {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path_hex: Option<String>,
    kind: &'static str,
    reasons: Vec<&'static str>,
    content_changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    trigger: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256_old: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256_new: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hardlinks: Vec<String>,
    before: EntryDetail,
    after: EntryDetail,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<TextDiffOut>,
}

#[derive(Serialize)]
struct EntryDetail {
    kind: &'static str,
    mode: String,
    uid: u32,
    gid: u32,
    size: u64,
    mtime: i64,
    mtime_ns: i64,
    ctime: i64,
    ctime_ns: i64,
    nlink: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    symlink_target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rdev: Option<String>,
}

#[derive(Serialize)]
struct TextDiffOut {
    lines: Vec<DiffLine>,
    omitted_lines: usize,
    truncated: bool,
}

#[derive(Serialize)]
struct DiffLine {
    op: String,
    text: String,
}

#[derive(Serialize)]
struct PackagesSection {
    manager: Option<&'static str>,
    status: &'static str,
    detail: String,
    installed: Vec<PackageAdded>,
    removed: Vec<PackageAdded>,
    changed: Vec<PackageChanged>,
}

#[derive(Serialize)]
struct PackageAdded {
    name: String,
    version: String,
    arch: String,
    files_known: usize,
    files_folded: usize,
}

#[derive(Serialize)]
struct PackageChanged {
    name: String,
    from: String,
    to: String,
    files_known: usize,
    files_folded: usize,
}

#[derive(Serialize)]
struct ServicesSection {
    manager: Option<String>,
    status: &'static str,
    detail: String,
    enabled: Vec<ServiceEntry>,
    disabled: Vec<ServiceEntry>,
}

#[derive(Serialize)]
struct ServiceEntry {
    manager: &'static str,
    scope: String,
    unit: String,
}

#[derive(Serialize)]
struct AccountsSection {
    status: &'static str,
    detail: String,
    users_added: Vec<crate::diff::accounts::UserOut>,
    users_removed: Vec<crate::diff::accounts::UserOut>,
    users_modified: Vec<crate::diff::accounts::FieldChange>,
    groups_added: Vec<crate::diff::accounts::GroupOut>,
    groups_removed: Vec<crate::diff::accounts::GroupOut>,
    groups_modified: Vec<crate::diff::accounts::FieldChange>,
    id_ranges: Vec<crate::diff::accounts::IdRangeChange>,
}

#[derive(Serialize)]
struct StatsSection {
    old_entries: usize,
    new_entries: usize,
    unchanged_entries: usize,
    excluded_entries: usize,
    skipped_entries: usize,
    files_digested: usize,
    digests_computed: usize,
    digest_bytes: u64,
    files_folded: usize,
    package_state_files_suppressed: usize,
    service_links_suppressed: usize,
    account_files_suppressed: usize,
    content_diffs: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    timings_ms: Option<TimingSection>,
}

#[derive(Serialize)]
struct TimingSection {
    total: f64,
    scan_old: f64,
    scan_new: f64,
    compare: f64,
    digest: f64,
    packages: f64,
    services: f64,
    accounts: f64,
    content: f64,
}

pub fn build_json(input: &ReportInput<'_>) -> String {
    let report = Report {
        files: build_files(input.files),
        packages: build_packages(input.packages, input.folded_per_package),
        services: build_services(input.services),
        accounts: build_accounts(input.accounts),
        skipped: input.skipped.to_vec(),
        stats: StatsSection {
            old_entries: input.stats.old_entries,
            new_entries: input.stats.new_entries,
            unchanged_entries: input.stats.unchanged,
            excluded_entries: input.excluded_entries,
            skipped_entries: input.skipped_entries,
            files_digested: input.stats.files_digested,
            digests_computed: input.stats.digests_computed,
            digest_bytes: input.stats.digest_bytes,
            files_folded: input.counters.files_folded,
            package_state_files_suppressed: input.counters.package_state_files_suppressed,
            service_links_suppressed: input.counters.service_links_suppressed,
            account_files_suppressed: input.counters.account_files_suppressed,
            content_diffs: input.counters.content_diffs,
            timings_ms: Some(TimingSection {
                total: round(input.timings.total_ms),
                scan_old: round(input.timings.scan_old_ms),
                scan_new: round(input.timings.scan_new_ms),
                compare: round(input.timings.compare_ms),
                digest: round(input.timings.digest_ms),
                packages: round(input.timings.packages_ms),
                services: round(input.timings.services_ms),
                accounts: round(input.timings.accounts_ms),
                content: round(input.timings.content_ms),
            }),
        },
    };
    let mut text = serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string());
    text.push('\n');
    text
}

fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn build_files(files: &[FileChange]) -> FilesSection {
    let mut section = FilesSection {
        added: Vec::new(),
        removed: Vec::new(),
        modified: Vec::new(),
    };
    for change in files {
        match change.change {
            Change::Added => {
                if let Some(entry) = &change.new {
                    section
                        .added
                        .push(path_entry(entry, &change.hardlink_siblings));
                }
            }
            Change::Removed => {
                if let Some(entry) = &change.old {
                    section
                        .removed
                        .push(path_entry(entry, &change.hardlink_siblings));
                }
            }
            Change::Modified => {
                if let (Some(before), Some(after)) = (&change.old, &change.new) {
                    section.modified.push(modified_entry(change, before, after));
                }
            }
        }
    }
    section
}

fn path_entry(entry: &Entry, siblings: &[Vec<u8>]) -> PathEntry {
    PathEntry {
        path: escape_bytes(&entry.path),
        path_hex: path_hex(&entry.path),
        kind: entry.kind.as_str(),
        mode: mode_string(entry.mode),
        uid: entry.uid,
        gid: entry.gid,
        size: entry.size,
        symlink_target: entry
            .symlink_target
            .as_ref()
            .map(|target| escape_bytes(target)),
        hardlinks: siblings
            .iter()
            .map(|sibling| escape_bytes(sibling))
            .collect(),
    }
}

fn modified_entry(change: &FileChange, before: &Entry, after: &Entry) -> ModifiedEntry {
    ModifiedEntry {
        path: escape_bytes(&change.path),
        path_hex: path_hex(&change.path),
        kind: after.kind.as_str(),
        reasons: change.reasons.clone(),
        content_changed: change.content_changed,
        trigger: change.trigger,
        sha256_old: change.digest_old.map(|digest| hex(&digest)),
        sha256_new: change.digest_new.map(|digest| hex(&digest)),
        hardlinks: change
            .hardlink_siblings
            .iter()
            .map(|sibling| escape_bytes(sibling))
            .collect(),
        before: entry_detail(before),
        after: entry_detail(after),
        diff: change.diff.as_ref().map(text_diff_out),
    }
}

fn entry_detail(entry: &Entry) -> EntryDetail {
    EntryDetail {
        kind: entry.kind.as_str(),
        mode: mode_string(entry.mode),
        uid: entry.uid,
        gid: entry.gid,
        size: entry.size,
        mtime: entry.mtime,
        mtime_ns: entry.mtime_ns,
        ctime: entry.ctime,
        ctime_ns: entry.ctime_ns,
        nlink: entry.nlink,
        symlink_target: entry
            .symlink_target
            .as_ref()
            .map(|target| escape_bytes(target)),
        rdev: if entry.rdev != 0 {
            Some(format!(
                "{}:{}",
                (entry.rdev >> 8) & 0xfff,
                (entry.rdev & 0xff) | ((entry.rdev >> 12) & 0xfff00)
            ))
        } else {
            None
        },
    }
}

fn text_diff_out(diff: &TextDiff) -> TextDiffOut {
    TextDiffOut {
        lines: diff
            .lines
            .iter()
            .map(|(op, text)| DiffLine {
                op: op.to_string(),
                text: truncate_chars(text, 200),
            })
            .collect(),
        omitted_lines: diff.omitted_lines,
        truncated: diff.truncated,
    }
}

fn path_hex(path: &[u8]) -> Option<String> {
    if needs_hex(path) {
        Some(hex(path))
    } else {
        None
    }
}

fn build_packages(
    diff: &PackagesDiff,
    folded_per_package: &BTreeMap<String, usize>,
) -> PackagesSection {
    let folded = |name: &str| folded_per_package.get(name).copied().unwrap_or(0);
    PackagesSection {
        manager: diff.manager,
        status: if diff.ok { "ok" } else { "skipped" },
        detail: diff.status_detail.clone(),
        installed: diff
            .installed
            .iter()
            .map(|package| PackageAdded {
                name: package.name.clone(),
                version: package.version.clone(),
                arch: package.arch.clone(),
                files_known: package.files,
                files_folded: folded(&package.name),
            })
            .collect(),
        removed: diff
            .removed
            .iter()
            .map(|package| PackageAdded {
                name: package.name.clone(),
                version: package.version.clone(),
                arch: package.arch.clone(),
                files_known: package.files,
                files_folded: folded(&package.name),
            })
            .collect(),
        changed: diff
            .changed
            .iter()
            .map(|package| PackageChanged {
                name: package.name.clone(),
                from: package.from.clone(),
                to: package.to.clone(),
                files_known: package.files,
                files_folded: folded(&package.name),
            })
            .collect(),
    }
}

fn build_services(diff: &ServicesDiff) -> ServicesSection {
    let map = |service: &crate::diff::services::ServiceRef| ServiceEntry {
        manager: service.manager,
        scope: service.scope.clone(),
        unit: service.unit.clone(),
    };
    ServicesSection {
        manager: diff.manager_string(),
        status: if diff.ok { "ok" } else { "skipped" },
        detail: diff.status_detail.clone(),
        enabled: diff.enabled.iter().map(map).collect(),
        disabled: diff.disabled.iter().map(map).collect(),
    }
}

fn build_accounts(diff: &AccountsDiff) -> AccountsSection {
    AccountsSection {
        status: if diff.ok { "ok" } else { "skipped" },
        detail: diff.status_detail.clone(),
        users_added: diff.users_added.clone(),
        users_removed: diff.users_removed.clone(),
        users_modified: diff.users_modified.clone(),
        groups_added: diff.groups_added.clone(),
        groups_removed: diff.groups_removed.clone(),
        groups_modified: diff.groups_modified.clone(),
        id_ranges: diff.id_ranges.clone(),
    }
}

/// Build the human-readable report. It never returns more than
/// [`TEXT_MAX_LINES`] lines; when detail is cut, the last line says how many
/// lines were omitted and points at `--json`.
pub fn build_text(input: &ReportInput<'_>) -> Vec<String> {
    let mut head: Vec<String> = Vec::new();
    head.push(format!(
        "sysemble-guest diff {} -> {}",
        input.old_spec, input.new_spec
    ));
    let modified = input
        .files
        .iter()
        .filter(|change| change.change == Change::Modified)
        .count();
    let content = input
        .files
        .iter()
        .filter(|change| change.change == Change::Modified && change.content_changed)
        .count();
    head.push(format!(
        "files: +{} -{} ~{} (content {}, metadata/type {})   entries {} / {} (excluded {}, skipped {})",
        input.files.iter().filter(|c| c.change == Change::Added).count(),
        input
            .files
            .iter()
            .filter(|c| c.change == Change::Removed)
            .count(),
        modified,
        content,
        modified - content,
        input.stats.old_entries,
        input.stats.new_entries,
        input.excluded_entries,
        input.skipped_entries
    ));
    head.push(format!(
        "packages: {} (+{} -{} ^{})   services: {} (+{} -{})   accounts: {} (+{} users, +{} groups)",
        package_summary(input.packages),
        input.packages.installed.len(),
        input.packages.removed.len(),
        input.packages.changed.len(),
        input.services.manager_string().unwrap_or_else(|| "none".to_string()),
        input.services.enabled.len(),
        input.services.disabled.len(),
        if input.accounts.ok { "ok" } else { "skipped" },
        input.accounts.users_added.len(),
        input.accounts.groups_added.len(),
    ));
    head.push(format!(
        "timings: total {:.1} ms = scan {:.1}+{:.1}, compare {:.1}, digest {:.1}, packages {:.1}, services {:.1}, accounts {:.1}, content {:.1}; {} digests ({} bytes)",
        input.timings.total_ms,
        input.timings.scan_old_ms,
        input.timings.scan_new_ms,
        input.timings.compare_ms,
        input.timings.digest_ms,
        input.timings.packages_ms,
        input.timings.services_ms,
        input.timings.accounts_ms,
        input.timings.content_ms,
        input.stats.digests_computed,
        input.stats.digest_bytes
    ));

    let mut detail: Vec<String> = Vec::new();
    if !input.skipped.is_empty() {
        detail.push("skipped:".to_string());
        for reason in input.skipped {
            detail.push(format!("  - {}", truncate_chars(reason, 200)));
        }
    }
    if !input.packages.installed.is_empty()
        || !input.packages.removed.is_empty()
        || !input.packages.changed.is_empty()
    {
        detail.push("package changes:".to_string());
        let manager = input.packages.manager.unwrap_or("?");
        let folded = |name: &str| input.folded_per_package.get(name).copied().unwrap_or(0);
        for package in &input.packages.installed {
            detail.push(format!(
                "  + {} {} ({manager}, {} files, {} folded)",
                package.name,
                package.version,
                package.files,
                folded(&package.name)
            ));
        }
        for package in &input.packages.removed {
            detail.push(format!(
                "  - {} {} ({manager}, {} files, {} folded)",
                package.name,
                package.version,
                package.files,
                folded(&package.name)
            ));
        }
        for package in &input.packages.changed {
            detail.push(format!(
                "  ^ {} {} -> {} ({manager}, {} files, {} folded)",
                package.name,
                package.from,
                package.to,
                package.files,
                folded(&package.name)
            ));
        }
    }
    if !input.services.enabled.is_empty() || !input.services.disabled.is_empty() {
        detail.push("service changes:".to_string());
        for service in &input.services.enabled {
            detail.push(format!(
                "  + {}: {} ({})",
                service.scope, service.unit, service.manager
            ));
        }
        for service in &input.services.disabled {
            detail.push(format!(
                "  - {}: {} ({})",
                service.scope, service.unit, service.manager
            ));
        }
    }
    if !input.accounts.users_added.is_empty()
        || !input.accounts.users_removed.is_empty()
        || !input.accounts.users_modified.is_empty()
        || !input.accounts.groups_added.is_empty()
        || !input.accounts.groups_removed.is_empty()
        || !input.accounts.groups_modified.is_empty()
        || !input.accounts.id_ranges.is_empty()
    {
        detail.push("account changes:".to_string());
        for user in &input.accounts.users_added {
            detail.push(format!(
                "  + user {} (uid {}, gid {}, shell {})",
                user.name, user.uid, user.gid, user.shell
            ));
        }
        for user in &input.accounts.users_removed {
            detail.push(format!("  - user {} (uid {})", user.name, user.uid));
        }
        for change in &input.accounts.users_modified {
            detail.push(format!(
                "  ~ user {} [{}]",
                change.name,
                change.fields.join(",")
            ));
        }
        for group in &input.accounts.groups_added {
            detail.push(format!("  + group {} (gid {})", group.name, group.gid));
        }
        for group in &input.accounts.groups_removed {
            detail.push(format!("  - group {} (gid {})", group.name, group.gid));
        }
        for change in &input.accounts.groups_modified {
            detail.push(format!(
                "  ~ group {} [{}]",
                change.name,
                change.fields.join(",")
            ));
        }
        for range in &input.accounts.id_ranges {
            let sign = if range.from.is_empty() {
                "+"
            } else if range.to.is_empty() {
                "-"
            } else {
                "~"
            };
            detail.push(format!(
                "  {sign} {} {} {} -> {}",
                range.file, range.name, range.from, range.to
            ));
        }
    }
    if !input.files.is_empty() {
        detail.push("file changes:".to_string());
        let mut diff_budget = 6usize;
        for change in input.files {
            let entry = change.new.as_ref().or(change.old.as_ref());
            let path = escape_bytes(&change.path);
            match change.change {
                Change::Added => detail.push(format!(
                    "  + {} ({})",
                    path,
                    human_size(entry.map(|e| e.size).unwrap_or(0))
                )),
                Change::Removed => detail.push(format!(
                    "  - {} ({})",
                    path,
                    human_size(entry.map(|e| e.size).unwrap_or(0))
                )),
                Change::Modified => {
                    let kind = entry.map(|e| e.kind.as_str()).unwrap_or("?");
                    detail.push(format!(
                        "  ~ {} [{}] ({})",
                        path,
                        change.reasons.join(","),
                        kind
                    ));
                    if let Some(diff) = &change.diff {
                        if diff_budget > 0 {
                            for (op, text) in diff.lines.iter().take(4) {
                                detail.push(truncate_chars(&format!("      {op} {text}"), 160));
                                diff_budget = diff_budget.saturating_sub(1);
                                if diff_budget == 0 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            if !change.hardlink_siblings.is_empty() {
                detail.push(format!(
                    "      hardlinked with: {}",
                    change
                        .hardlink_siblings
                        .iter()
                        .map(|sibling| escape_bytes(sibling))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
    }

    let mut notes: Vec<String> = Vec::new();
    notes.push(format!(
        "exclude list: {} rules from {}; {} excluded entries skipped (tree boundaries, not recursive counts)",
        input.excluded_rules, input.excluded_source, input.excluded_entries
    ));
    if input.counters.files_folded > 0 {
        notes.push(format!(
            "{} file changes folded into package changes; files owned by changed packages are not repeated in the file section",
            input.counters.files_folded
        ));
    }
    if input.counters.package_state_files_suppressed > 0 {
        notes.push(format!(
            "{} package-database state files suppressed (already represented by package changes)",
            input.counters.package_state_files_suppressed
        ));
    }
    if input.counters.service_links_suppressed > 0 {
        notes.push(format!(
            "{} service enablement links suppressed (reported as service changes)",
            input.counters.service_links_suppressed
        ));
    }
    if input.counters.account_files_suppressed > 0 {
        notes.push(format!(
            "{} account files suppressed (reported as account changes)",
            input.counters.account_files_suppressed
        ));
    }
    notes.extend(input.packages.notes.iter().cloned());
    notes.extend(input.accounts.notes.iter().cloned());
    if input.full {
        notes.push("--full: every regular file was read and hashed".to_string());
    }
    if !notes.is_empty() {
        detail.push("notes:".to_string());
        for note in &notes {
            detail.push(format!("  - {note}"));
        }
    }

    let mut out = head;
    let detail_budget = TEXT_MAX_LINES.saturating_sub(out.len() + 1);
    if detail.len() <= detail_budget {
        out.extend(detail);
    } else {
        let omitted = detail.len() - detail_budget;
        out.extend(detail.into_iter().take(detail_budget));
        out.push(format!(
            "... {omitted} more lines omitted; use --json for the full result"
        ));
    }
    out
}

fn package_summary(diff: &PackagesDiff) -> String {
    match (diff.ok, diff.manager) {
        (true, Some(manager)) => format!("{manager} ok"),
        (false, Some(manager)) => format!("{manager} skipped"),
        (_, None) => "none (skipped)".to_string(),
    }
}
