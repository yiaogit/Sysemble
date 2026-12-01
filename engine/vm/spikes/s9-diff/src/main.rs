//! s9diff: compare two read-only mounted Linux root filesystems.
//!
//! Design constraints (spike S9):
//!   * distribution independent by default: files, accounts, and service
//!     enablement come from plain on-disk data;
//!   * package comparison is an optional adapter, skipped with a reason when
//!     the database type is not recognised;
//!   * content is only read when metadata suggests a change (unless
//!     --hash-all), so the common case costs one walk over each tree.

mod acct;
mod diff;
mod exclude;
mod hash;
mod json;
mod model;
mod pkg;
mod report;
mod scan;
mod svc;
mod textdiff;
mod util;
mod xattr;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use diff::DiffOptions;
use exclude::Exclusions;
use model::{Change, FileChange, Kind};
use report::{Options, ReportInput, Timings};

struct Args {
    before: PathBuf,
    after: PathBuf,
    json: Option<PathBuf>,
    exclude: Option<PathBuf>,
    no_default_excludes: bool,
    hash_all: bool,
    quiet: bool,
    content_max_bytes: u64,
    max_diff_lines: usize,
}

fn usage() -> &'static str {
    "usage: s9diff --before DIR --after DIR [--json FILE] [--exclude FILE]\n\
     \x20              [--no-default-excludes] [--hash-all] [--quiet]\n\
     \x20              [--content-max-bytes N] [--max-diff-lines N]"
}

fn parse_args() -> Result<Args, String> {
    let mut before = None;
    let mut after = None;
    let mut json = None;
    let mut exclude = None;
    let mut no_default_excludes = false;
    let mut hash_all = false;
    let mut quiet = false;
    let mut content_max_bytes = textdiff::DEFAULT_CONTENT_MAX_BYTES;
    let mut max_diff_lines = 60usize;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut next = |name: &str| -> Result<String, String> {
            it.next()
                .ok_or_else(|| format!("{name} requires a value"))
        };
        match arg.as_str() {
            "--before" => before = Some(PathBuf::from(next("--before")?)),
            "--after" => after = Some(PathBuf::from(next("--after")?)),
            "--json" => json = Some(PathBuf::from(next("--json")?)),
            "--exclude" => exclude = Some(PathBuf::from(next("--exclude")?)),
            "--no-default-excludes" => no_default_excludes = true,
            "--hash-all" => hash_all = true,
            "--quiet" => quiet = true,
            "--content-max-bytes" => {
                content_max_bytes = next("--content-max-bytes")?
                    .parse()
                    .map_err(|_| "--content-max-bytes must be a number".to_string())?
            }
            "--max-diff-lines" => {
                max_diff_lines = next("--max-diff-lines")?
                    .parse()
                    .map_err(|_| "--max-diff-lines must be a number".to_string())?
            }
            "-h" | "--help" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}\n{}", usage())),
        }
    }
    Ok(Args {
        before: before.ok_or("missing --before")?,
        after: after.ok_or("missing --after")?,
        json,
        exclude,
        no_default_excludes,
        hash_all,
        quiet,
        content_max_bytes,
        max_diff_lines,
    })
}

fn is_config_path(path: &[u8]) -> bool {
    path.starts_with(b"/etc/")
        || path == b"/etc"
        || path.starts_with(b"/usr/local/etc/")
        || path.starts_with(b"/boot/")
}

/// Resolve a symlink target inside a checkpoint, following chains *within*
/// the mounted tree. Absolute targets must not be resolved against the
/// checker's own root, which is the classic mistake here.
fn resolve_in_tree(root: &std::path::Path, start: &[u8]) -> Option<Vec<u8>> {
    fn normalize(path: &[u8]) -> Vec<u8> {
        let mut parts: Vec<&[u8]> = Vec::new();
        for part in path.split(|b| *b == b'/') {
            match part {
                b"" | b"." => {}
                b".." => {
                    parts.pop();
                }
                p => parts.push(p),
            }
        }
        let mut out = b"/".to_vec();
        out.extend_from_slice(&parts.join(&b'/'));
        out
    }
    fn parent(path: &[u8]) -> &[u8] {
        match path.iter().rposition(|b| *b == b'/') {
            Some(0) | None => b"/",
            Some(i) => &path[..i],
        }
    }
    let mut cur = normalize(start);
    for _ in 0..16 {
        let p = diff::join_root(root, &cur);
        match fs::symlink_metadata(&p) {
            Ok(md) if md.file_type().is_symlink() => {
                let target = fs::read_link(&p).ok()?;
                let tb = std::os::unix::ffi::OsStrExt::as_bytes(target.as_os_str());
                let next = if tb.starts_with(b"/") {
                    tb.to_vec()
                } else {
                    let mut q = parent(&cur).to_vec();
                    q.push(b'/');
                    q.extend_from_slice(tb);
                    q
                };
                cur = normalize(&next);
            }
            Ok(_) => return Some(cur),
            Err(_) => return Some(cur),
        }
    }
    None
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("s9diff: {e}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<(), String> {
    let started = Instant::now();
    let args = parse_args()?;
    for p in [&args.before, &args.after] {
        if !p.is_dir() {
            return Err(format!("not a directory: {}", p.display()));
        }
    }
    let exclusions = if args.no_default_excludes {
        Exclusions::from_str("", "<none>")
    } else if let Some(path) = &args.exclude {
        Exclusions::from_file(path).map_err(|e| format!("exclude file: {e}"))?
    } else {
        Exclusions::from_default()
    };

    // Walk both checkpoints in parallel. The images are mounted read-only.
    let (before_scan, after_scan) = thread::scope(|s| {
        let h = s.spawn(|| scan::scan_tree(&args.before, &exclusions));
        let after = scan::scan_tree(&args.after, &exclusions);
        (h.join().expect("scan thread panicked"), after)
    });

    let (mut files, stats) = diff::compare(
        &before_scan,
        &after_scan,
        &args.before,
        &args.after,
        &DiffOptions {
            hash_all: args.hash_all,
        },
    );

    let t = Instant::now();
    let before_pkg = pkg::detect(&args.before);
    let after_pkg = pkg::detect(&args.after);
    let pkg_diff = pkg::diff(&before_pkg, &after_pkg);
    let packages_ms = t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    let before_svc = svc::detect(&args.before);
    let after_svc = svc::detect(&args.after);
    let svc_diff = svc::diff(&before_svc, &after_svc);
    let services_ms = t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    let before_acct = acct::detect(&args.before);
    let after_acct = acct::detect(&args.after);
    let acct_diff = acct::diff(&before_acct, &after_acct);
    let accounts_ms = t.elapsed().as_secs_f64() * 1000.0;

    // Fold package payloads, package state, service links and account files
    // into their semantic category so they are not double-reported as files.
    let mut folded: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut pkg_state_suppressed = 0usize;
    if pkg_diff.status == "ok" {
        files.retain(|fc| {
            if let Some(p) = pkg_diff.fold.get(&fc.path) {
                *folded.entry(p.clone()).or_insert(0) += 1;
                return false;
            }
            if pkg_diff
                .suppress
                .iter()
                .any(|p| fc.path.starts_with(p.as_slice()))
            {
                pkg_state_suppressed += 1;
                return false;
            }
            true
        });
    }
    // Post-install scripts create symlinks (e.g. update-alternatives) that the
    // package database does not own. Fold an added/removed symlink when its
    // ultimate target is a file owned by a changed package.
    let mut side_effect_folded = 0usize;
    if pkg_diff.status == "ok" {
        let before_real = fs::canonicalize(&args.before).ok();
        let after_real = fs::canonicalize(&args.after).ok();
        let mut kept: Vec<FileChange> = Vec::new();
        for fc in files.drain(..) {
            let mut target_pkg: Option<String> = None;
            if matches!(fc.change, Change::Added | Change::Removed) {
                let (entry, root) = match fc.change {
                    Change::Added => (fc.new.as_ref(), after_real.as_ref()),
                    Change::Removed => (fc.old.as_ref(), before_real.as_ref()),
                    Change::Modified => (None, None),
                };
                if let (Some(e), Some(root)) = (entry, root) {
                    if e.kind == Kind::Symlink && fc.change == Change::Added {
                        if let Some(t) = &e.target {
                            if let Some(final_path) = resolve_in_tree(root, t) {
                                if let Some(p) = pkg_diff.fold.get(&final_path) {
                                    target_pkg = Some(p.clone());
                                }
                            }
                        }
                    } else if e.kind == Kind::Symlink && fc.change == Change::Removed {
                        if let Some(t) = &e.target {
                            if let Some(final_path) = resolve_in_tree(root, t) {
                                if let Some(p) = pkg_diff.fold.get(&final_path) {
                                    target_pkg = Some(p.clone());
                                }
                            }
                        }
                    }
                }
            }
            match target_pkg {
                Some(p) => {
                    *folded.entry(p).or_insert(0) += 1;
                    side_effect_folded += 1;
                }
                None => kept.push(fc),
            }
        }
        files = kept;
    }

    let mut svc_links_suppressed = 0usize;
    if svc_diff.status == "ok" {
        files.retain(|fc| {
            if svc_diff.paths.contains(&fc.path) {
                svc_links_suppressed += 1;
                return false;
            }
            true
        });
    }
    let mut acct_files_suppressed = 0usize;
    if acct_diff.status == "ok" {
        files.retain(|fc| {
            if acct_diff
                .suppress
                .iter()
                .any(|p| p.as_slice() == fc.path.as_slice())
            {
                acct_files_suppressed += 1;
                return false;
            }
            true
        });
    }

    // Bounded content comparison for text configuration files.
    let t = Instant::now();
    let mut content_files = 0usize;
    for fc in files.iter_mut() {
        if fc.diff.is_some() || !is_config_path(&fc.path) {
            continue;
        }
        let (added, removed) = match fc.change {
            Change::Added => (true, false),
            Change::Removed => (false, true),
            Change::Modified => {
                if !fc.content_changed {
                    continue;
                }
                (false, false)
            }
        };
        let kind = fc.new.as_ref().or(fc.old.as_ref()).map(|e| e.kind);
        if kind != Some(Kind::File) {
            continue;
        }
        if content_files >= 100 {
            break;
        }
        let old_path = fc.old.as_ref().map(|e| diff::join_root(&args.before, &e.path));
        let new_path = fc.new.as_ref().map(|e| diff::join_root(&args.after, &e.path));
        let d = if added {
            textdiff::make_diff(None, new_path.as_deref(), args.content_max_bytes, args.max_diff_lines)
        } else if removed {
            textdiff::make_diff(old_path.as_deref(), None, args.content_max_bytes, args.max_diff_lines)
        } else {
            textdiff::make_diff(
                old_path.as_deref(),
                new_path.as_deref(),
                args.content_max_bytes,
                args.max_diff_lines,
            )
        };
        if d.is_some() {
            content_files += 1;
            fc.diff = d;
        }
    }
    let content_ms = t.elapsed().as_secs_f64() * 1000.0;

    let mut notes = Vec::new();
    notes.push(format!(
        "exclude list: {} rules from {}; {} excluded entries skipped (tree boundaries, not recursive counts)",
        exclusions.rule_count(),
        exclusions.source,
        before_scan.excluded_boundaries + after_scan.excluded_boundaries
    ));
    if let Some(n) = pkg_diff.notes.first() {
        notes.push(n.clone());
    }
    if pkg_diff.status == "ok" && !folded.is_empty() {
        notes.push(format!(
            "{} file changes folded into {} package changes; files owned by changed packages are not repeated in the file category",
            folded.values().sum::<usize>(),
            folded.len()
        ));
    }
    if pkg_state_suppressed > 0 {
        notes.push(format!(
            "{} package-database state files suppressed from the file category (already represented by package changes)",
            pkg_state_suppressed
        ));
    }
    if side_effect_folded > 0 {
        notes.push(format!(
            "{} symlinks created/removed by package post-install scripts were folded into the owning package by following their target to a package-owned file",
            side_effect_folded
        ));
    }
    if svc_links_suppressed > 0 {
        notes.push(format!(
            "{} service enablement links suppressed from the file category (reported as service changes)",
            svc_links_suppressed
        ));
    }
    if acct_files_suppressed > 0 {
        notes.push(format!(
            "{} account files suppressed from the file category (reported as account changes)",
            acct_files_suppressed
        ));
    }
    if content_files > 0 {
        notes.push(format!(
            "content diffs generated for {} text files under /etc, /usr/local/etc or /boot (max {} bytes each)",
            content_files, args.content_max_bytes
        ));
    }
    if args.hash_all {
        notes.push("--hash-all: every regular file on both sides was read and hashed".to_string());
    }

    // Summary counts must reflect what is actually reported (after folding),
    // not the raw pre-fold diff set.
    let mut stats = stats;
    stats.added = files.iter().filter(|f| f.change == Change::Added).count();
    stats.removed = files.iter().filter(|f| f.change == Change::Removed).count();
    stats.modified_content = files
        .iter()
        .filter(|f| f.change == Change::Modified && f.content_changed)
        .count();
    stats.modified_metadata = files
        .iter()
        .filter(|f| f.change == Change::Modified && !f.content_changed)
        .count();
    stats.type_changed = files
        .iter()
        .filter(|f| f.reasons.contains(&"type"))
        .count();

    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let timings = Timings {
        total_ms,
        scan_before_ms: before_scan.elapsed_ms,
        scan_after_ms: after_scan.elapsed_ms,
        compare_ms: stats.compare_ms,
        digest_ms: stats.digest_ms,
        packages_ms,
        services_ms,
        accounts_ms,
        content_ms,
    };
    let options = Options {
        hash_all: args.hash_all,
        exclude_source: exclusions.source.clone(),
        exclude_rules: exclusions.rule_count(),
        content_max_bytes: args.content_max_bytes,
        max_diff_lines: args.max_diff_lines,
        generated_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };

    let mut warnings: Vec<String> = Vec::new();
    warnings.extend(before_scan.warnings.iter().cloned());
    warnings.extend(after_scan.warnings.iter().cloned());

    let before_str = args.before.display().to_string();
    let after_str = args.after.display().to_string();
    let input = ReportInput {
        before: &before_str,
        after: &after_str,
        options: &options,
        before_scan: &before_scan,
        after_scan: &after_scan,
        stats: &stats,
        files: &files,
        pkg: &pkg_diff,
        svc: &svc_diff,
        acct: &acct_diff,
        timings: &timings,
        folded: &folded,
        notes: &notes,
        warnings: &warnings,
    };

    if let Some(path) = &args.json {
        let doc = report::build_json(&input);
        fs::write(path, doc).map_err(|e| format!("write {}: {e}", path.display()))?;
    }
    if !args.quiet {
        for line in report::build_text(&input) {
            println!("{line}");
        }
    }
    for w in &warnings {
        eprintln!("warning: {w}");
    }
    Ok(())
}
