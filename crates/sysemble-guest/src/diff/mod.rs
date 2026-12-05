//! `sysemble-guest diff`: compare two root filesystems.
//!
//! Inputs may be directories (compared in place; used by tests and any caller
//! that already has the trees) or block devices (mounted read-only without
//! journal replay; Linux only). The result contains file changes plus package,
//! service and account changes, each produced by its own adapter so that an
//! unrecognised distribution degrades honestly instead of guessing.

pub mod accounts;
pub mod compare;
pub mod digest;
pub mod exclude;
pub mod model;
pub mod mount;
pub mod packages;
pub mod report;
pub mod scan;
pub mod services;
pub mod textdiff;
pub mod xattr;

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Instant;

use crate::diff::compare::CompareOptions;
use crate::diff::exclude::Exclusions;
use crate::diff::model::{Change, FileChange, Kind};
use crate::diff::mount::SideKind;
use crate::diff::report::{Counters, ReportInput, Timings};
use crate::exit;
use crate::util::escape_bytes;

const CONTENT_MAX_BYTES: u64 = textdiff::CONTENT_MAX_BYTES;
const CONTENT_MAX_LINES: usize = 60;
const MAX_CONTENT_FILES: usize = 100;

/// Non-zero when a termination signal arrived; checked between phases.
static CANCEL_SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(signal: libc::c_int) {
    CANCEL_SIGNAL.store(signal, Ordering::SeqCst);
}

struct Options {
    old: PathBuf,
    new: PathBuf,
    json: bool,
    full: bool,
    files_only: bool,
    exclude_file: Option<PathBuf>,
}

enum Parsed {
    Help,
    Run(Options),
}

pub fn cli(args: Vec<OsString>) -> u8 {
    match parse(args) {
        Ok(Parsed::Help) => {
            println!("{}", help());
            exit::OK
        }
        Ok(Parsed::Run(options)) => {
            if let Err(err) = install_signal_handlers() {
                eprintln!("error: cannot install signal handlers: {err}");
                return exit::IO_ERROR;
            }
            match execute(&options) {
                Ok(cleanup_error) => match cleanup_error {
                    Some(message) => {
                        eprintln!("error: {message}");
                        exit::DIFF_FAILED
                    }
                    None => exit::OK,
                },
                Err(failure) => {
                    eprintln!("error: {}", failure.message());
                    failure.exit_code()
                }
            }
        }
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!("{}", help());
            exit::USAGE
        }
    }
}

fn parse(args: Vec<OsString>) -> Result<Parsed, String> {
    let mut old = None;
    let mut new = None;
    let mut json = false;
    let mut full = false;
    let mut files_only = false;
    let mut exclude_file = None;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let Some(text) = arg.to_str() else {
            return Err("arguments must be valid UTF-8 (paths are taken as bytes)".to_string());
        };
        match text {
            "-h" | "--help" => return Ok(Parsed::Help),
            "--json" => json = true,
            "--full" => full = true,
            "--files-only" => files_only = true,
            "--old" => {
                old = Some(PathBuf::from(
                    iter.next()
                        .ok_or_else(|| "--old requires a value".to_string())?,
                ))
            }
            "--new" => {
                new = Some(PathBuf::from(
                    iter.next()
                        .ok_or_else(|| "--new requires a value".to_string())?,
                ))
            }
            "--exclude-file" => {
                exclude_file =
                    Some(PathBuf::from(iter.next().ok_or_else(|| {
                        "--exclude-file requires a value".to_string()
                    })?))
            }
            other => {
                if let Some(value) = other.strip_prefix("--old=") {
                    old = Some(PathBuf::from(value));
                } else if let Some(value) = other.strip_prefix("--new=") {
                    new = Some(PathBuf::from(value));
                } else if let Some(value) = other.strip_prefix("--exclude-file=") {
                    exclude_file = Some(PathBuf::from(value));
                } else {
                    return Err(format!("unknown argument: {other}"));
                }
            }
        }
    }
    Ok(Parsed::Run(Options {
        old: old.ok_or("--old is required")?,
        new: new.ok_or("--new is required")?,
        json,
        full,
        files_only,
        exclude_file,
    }))
}

fn help() -> String {
    "sysemble-guest diff --old <DEVICE|DIR> --new <DEVICE|DIR> [--json] [--full]
                    [--files-only] [--exclude-file <FILE>]

Compare two Linux root filesystems (checkpoints) and report what changed.

options:
  --old <PATH>           older root filesystem: block device or directory
  --new <PATH>           newer root filesystem: block device or directory
  --json                 write the full result as JSON to stdout
  --full                 hash every regular file, not only changed ones
  --exclude-file <FILE>  replace the built-in exclusion list with this file
  -h, --help             print this help

behaviour:
  Block devices are mounted read-only into a temporary mount point and mounted
  without replaying the journal (ext4: ro,noload; xfs: norecovery; btrfs:
  nologreplay), so they are never modified. The mount points are removed on
  every exit path, including errors and SIGTERM/SIGINT/SIGHUP. Directories are
  compared in place.

  Files are compared by size, mtime, ctime, permissions, owner, type and
  symlink target; contents (SHA-256) are read only for files whose metadata
  differs, or for all files with --full. ctime is what finds a content change
  whose size and mtime were restored.

  Package changes are folded: files owned by a changed package are not repeated
  in the file section. dpkg and apk databases are recognised; anything else
  reports packages.manager = null and explains it in `skipped`. Services come
  from systemd .wants/.requires links or OpenRC runlevels; accounts from
  /etc/passwd, group, shadow, gshadow, subuid and subgid (hashes are never
  printed, only whether a password state changed).

  The text report is at most 60 lines and says how many lines were omitted;
  --json is complete.

exit codes:
  0  compared successfully
  2  usage error or invalid input path
  3  block devices need Linux (this build is for a non-Linux platform)
  6  mounting or comparing failed
  130/143/129  interrupted by SIGINT/SIGTERM/SIGHUP (mounts were cleaned up)"
        .to_string()
}

fn install_signal_handlers() -> std::io::Result<()> {
    let handler: extern "C" fn(libc::c_int) = on_signal;
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = handler as usize;
    // No SA_RESTART: a signal should interrupt reads so the phase checks run.
    action.sa_flags = 0;
    unsafe {
        libc::sigemptyset(&mut action.sa_mask);
    }
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        if unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

enum Failure {
    Usage(String),
    Unsupported(String),
    Interrupted(i32),
    Failed(String),
}

impl Failure {
    fn message(&self) -> &str {
        match self {
            Failure::Usage(message) | Failure::Unsupported(message) | Failure::Failed(message) => {
                message
            }
            Failure::Interrupted(_) => "interrupted by a signal",
        }
    }

    fn exit_code(&self) -> u8 {
        match self {
            Failure::Usage(_) => exit::USAGE,
            Failure::Unsupported(_) => exit::UNSUPPORTED,
            Failure::Interrupted(signal) => exit::interrupted(*signal),
            Failure::Failed(_) => exit::DIFF_FAILED,
        }
    }
}

fn execute(options: &Options) -> Result<Option<String>, Failure> {
    let total_started = Instant::now();
    let exclusions = match &options.exclude_file {
        Some(path) => Exclusions::from_file(path).map_err(|err| {
            Failure::Usage(format!(
                "cannot read exclude file {}: {err}",
                path.display()
            ))
        })?,
        None => Exclusions::default_list(),
    };

    let old_kind = classify(&options.old)?;
    let new_kind = classify(&options.new)?;

    let mut mounts: Vec<mount::MountedSide> = Vec::new();
    let old_root = prepare_root(&options.old, old_kind, &mut mounts)?;
    let new_root = prepare_root(&options.new, new_kind, &mut mounts)?;

    // Walk both trees in parallel; read-only, never following symlinks.
    let (old_scan, new_scan) = std::thread::scope(|scope| {
        let old_handle = scope.spawn(|| scan::scan(&old_root, &exclusions, &CANCEL_SIGNAL));
        let new_scan = scan::scan(&new_root, &exclusions, &CANCEL_SIGNAL);
        let old_scan = old_handle.join().unwrap_or(Err(scan::ScanError::Panicked));
        (old_scan, new_scan)
    });
    let old_scan = finish_scan(old_scan)?;
    let new_scan = finish_scan(new_scan)?;
    check_cancel()?;

    let compare_started = Instant::now();
    let comparison = compare::compare(
        &old_scan,
        &new_scan,
        &old_root,
        &new_root,
        CompareOptions { full: options.full },
        &CANCEL_SIGNAL,
    )
    .map_err(Failure::Interrupted)?;
    let compare_ms = compare_started.elapsed().as_secs_f64() * 1000.0;

    let (packages, services, accounts, packages_ms, services_ms, accounts_ms) = if options
        .files_only
    {
        (
            packages::PackagesDiff::skipped("--files-only: semantic views disabled".to_string()),
            services::ServicesDiff {
                managers: Vec::new(),
                ok: false,
                status_detail: "--files-only: semantic views disabled".to_string(),
                enabled: Vec::new(),
                disabled: Vec::new(),
                enablement_paths: HashSet::new(),
            },
            accounts::AccountsDiff {
                ok: false,
                status_detail: "--files-only: semantic views disabled".to_string(),
                users_added: Vec::new(),
                users_removed: Vec::new(),
                users_modified: Vec::new(),
                groups_added: Vec::new(),
                groups_removed: Vec::new(),
                groups_modified: Vec::new(),
                id_ranges: Vec::new(),
                suppress_paths: Vec::new(),
                notes: Vec::new(),
            },
            0.0,
            0.0,
            0.0,
        )
    } else {
        let started = Instant::now();
        let packages = packages::compare(&old_root, &new_root);
        let packages_ms = started.elapsed().as_secs_f64() * 1000.0;
        check_cancel()?;
        let started = Instant::now();
        let services = services::compare(&old_root, &new_root);
        let services_ms = started.elapsed().as_secs_f64() * 1000.0;
        check_cancel()?;
        let started = Instant::now();
        let accounts = accounts::compare(&old_root, &new_root);
        let accounts_ms = started.elapsed().as_secs_f64() * 1000.0;
        check_cancel()?;
        (
            packages,
            services,
            accounts,
            packages_ms,
            services_ms,
            accounts_ms,
        )
    };

    // Fold what the semantic sections already express, so the file section
    // never repeats a package, service or account change. --files-only
    // compares no semantic views and therefore folds nothing.
    let mut counters = Counters::default();
    let mut folded_per_package: BTreeMap<String, usize> = BTreeMap::new();
    let mut files = if options.files_only {
        comparison.changes
    } else {
        fold_files(
            comparison.changes,
            &packages,
            &services,
            &accounts,
            &old_root,
            &new_root,
            &mut counters,
            &mut folded_per_package,
        )
    };
    check_cancel()?;

    let content_started = Instant::now();
    counters.content_diffs = add_content_diffs(&mut files, &old_root, &new_root);
    let content_ms = content_started.elapsed().as_secs_f64() * 1000.0;
    check_cancel()?;

    // Unmount before building the report: reads are done, and a failure to
    // clean up must be visible on stderr and in the exit code.
    let mut cleanup_error: Option<String> = None;
    for side in mounts.iter_mut().rev() {
        if let Err(err) = side.unmount() {
            cleanup_error = Some(match cleanup_error {
                Some(previous) => format!("{previous}; {err}"),
                None => err,
            });
        }
    }
    drop(mounts);

    let mut stats = comparison.stats;
    stats.added = files
        .iter()
        .filter(|change| change.change == Change::Added)
        .count();
    stats.removed = files
        .iter()
        .filter(|change| change.change == Change::Removed)
        .count();
    stats.modified_content = files
        .iter()
        .filter(|change| change.change == Change::Modified && change.content_changed)
        .count();
    stats.modified_metadata = files
        .iter()
        .filter(|change| change.change == Change::Modified && !change.content_changed)
        .count();
    stats.type_changed = files
        .iter()
        .filter(|change| change.reasons.contains(&"type"))
        .count();

    let skipped_items = old_scan.skipped.len() + new_scan.skipped.len() + comparison.skipped.len();
    let mut skipped: Vec<String> = Vec::new();
    for message in &old_scan.skipped {
        skipped.push(format!("old: {message}"));
    }
    for message in &new_scan.skipped {
        skipped.push(format!("new: {message}"));
    }
    skipped.extend(comparison.skipped.iter().cloned());
    if !options.files_only {
        if !packages.ok {
            skipped.push(format!("packages: {}", packages.status_detail));
        }
        if !services.ok {
            skipped.push(format!("services: {}", services.status_detail));
        }
        if !accounts.ok {
            skipped.push(format!("accounts: {}", accounts.status_detail));
        }
    }

    let timings = Timings {
        total_ms: total_started.elapsed().as_secs_f64() * 1000.0,
        scan_old_ms: old_scan.elapsed_ms,
        scan_new_ms: new_scan.elapsed_ms,
        compare_ms,
        digest_ms: stats.digest_ms,
        packages_ms,
        services_ms,
        accounts_ms,
        content_ms,
    };

    let old_spec = escape_bytes(options.old.as_os_str().as_bytes());
    let new_spec = escape_bytes(options.new.as_os_str().as_bytes());
    let input = ReportInput {
        old_spec: &old_spec,
        new_spec: &new_spec,
        files: &files,
        packages: &packages,
        services: &services,
        accounts: &accounts,
        skipped: &skipped,
        stats: &stats,
        timings: &timings,
        counters: &counters,
        excluded_entries: old_scan.excluded + new_scan.excluded,
        skipped_entries: skipped_items,
        excluded_source: &exclusions.source,
        excluded_rules: exclusions.rule_count(),
        full: options.full,
        folded_per_package: &folded_per_package,
    };

    // Write through a locked handle and treat a closed stdout (EPIPE, e.g.
    // `sysemble-guest diff ... | head`) as "the consumer stopped reading": a
    // command-line tool should not panic because its reader went away.
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = if options.json {
        out.write_all(report::build_json(&input).as_bytes())
    } else {
        let text = report::build_text(&input);
        let mut result = Ok(());
        for line in text {
            if let Err(err) = writeln!(out, "{line}") {
                result = Err(err);
                break;
            }
        }
        result
    };
    let _ = out.flush();
    Ok(cleanup_error)
}

fn classify(path: &Path) -> Result<SideKind, Failure> {
    match mount::classify(path) {
        Ok(kind) => Ok(kind),
        Err(mount::ClassifyError::Io(message)) | Err(mount::ClassifyError::NotAnInput(message)) => {
            Err(Failure::Usage(message))
        }
        Err(mount::ClassifyError::Unsupported(message)) => Err(Failure::Unsupported(message)),
    }
}

fn prepare_root(
    path: &Path,
    kind: SideKind,
    mounts: &mut Vec<mount::MountedSide>,
) -> Result<PathBuf, Failure> {
    match kind {
        SideKind::Directory => Ok(path.to_path_buf()),
        SideKind::BlockDevice => {
            let mounted = mount::mount_block_device(path).map_err(Failure::Failed)?;
            let root = mounted.path().to_path_buf();
            mounts.push(mounted);
            Ok(root)
        }
    }
}

fn finish_scan(
    result: Result<scan::ScanResult, scan::ScanError>,
) -> Result<scan::ScanResult, Failure> {
    match result {
        Ok(scan) => Ok(scan),
        Err(scan::ScanError::Interrupted(signal)) => Err(Failure::Interrupted(signal)),
        Err(scan::ScanError::Panicked) => Err(Failure::Failed(
            "internal error: scan thread panicked".to_string(),
        )),
    }
}

fn check_cancel() -> Result<(), Failure> {
    let signal = CANCEL_SIGNAL.load(Ordering::Relaxed);
    if signal == 0 {
        Ok(())
    } else {
        Err(Failure::Interrupted(signal))
    }
}

#[allow(clippy::too_many_arguments)]
fn fold_files(
    changes: Vec<FileChange>,
    packages: &packages::PackagesDiff,
    services: &services::ServicesDiff,
    accounts: &accounts::AccountsDiff,
    old_root: &Path,
    new_root: &Path,
    counters: &mut Counters,
    folded_per_package: &mut BTreeMap<String, usize>,
) -> Vec<FileChange> {
    let mut kept: Vec<FileChange> = Vec::new();
    for change in changes {
        if packages.ok {
            if let Some(owner) = packages.fold.get(&change.path) {
                *folded_per_package.entry(owner.clone()).or_default() += 1;
                counters.files_folded += 1;
                continue;
            }
            if packages::is_suppressed(packages, &change.path) {
                counters.package_state_files_suppressed += 1;
                continue;
            }
            if let Some(owner) = postinst_symlink_owner(packages, &change, old_root, new_root) {
                *folded_per_package.entry(owner).or_default() += 1;
                counters.files_folded += 1;
                continue;
            }
        }
        if services.ok && services.enablement_paths.contains(&change.path) {
            counters.service_links_suppressed += 1;
            continue;
        }
        if accounts.ok
            && accounts
                .suppress_paths
                .iter()
                .any(|path| path.as_slice() == change.path.as_slice())
        {
            counters.account_files_suppressed += 1;
            continue;
        }
        kept.push(change);
    }
    kept
}

/// Package post-install scripts create symlinks (for example `update-
/// alternatives`) that the package database does not list. If the link's
/// ultimate target inside the same tree is a file owned by a changed package,
/// fold it into that package; otherwise leave it in the file section.
fn postinst_symlink_owner(
    packages: &packages::PackagesDiff,
    change: &FileChange,
    old_root: &Path,
    new_root: &Path,
) -> Option<String> {
    let (entry, root) = match change.change {
        Change::Added => (change.new.as_ref()?, new_root),
        Change::Removed => (change.old.as_ref()?, old_root),
        Change::Modified => return None,
    };
    if entry.kind != Kind::Symlink {
        return None;
    }
    let target = entry.symlink_target.as_ref()?;
    let resolved = resolve_in_tree(root, target)?;
    packages.fold.get(&resolved).cloned()
}

fn resolve_in_tree(root: &Path, start: &[u8]) -> Option<Vec<u8>> {
    let mut current = normalize(start);
    for _ in 0..16 {
        let path = compare::join_root(root, &current);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let target = std::fs::read_link(&path).ok()?;
                let target_bytes = std::os::unix::ffi::OsStrExt::as_bytes(target.as_os_str());
                let next = if target_bytes.starts_with(b"/") {
                    target_bytes.to_vec()
                } else {
                    let mut joined = parent_path(&current).to_vec();
                    joined.push(b'/');
                    joined.extend_from_slice(target_bytes);
                    joined
                };
                current = normalize(&next);
            }
            _ => return Some(current),
        }
    }
    None
}

fn normalize(path: &[u8]) -> Vec<u8> {
    let mut parts: Vec<&[u8]> = Vec::new();
    for part in path.split(|byte| *byte == b'/') {
        match part {
            b"" | b"." => {}
            b".." => {
                parts.pop();
            }
            value => parts.push(value),
        }
    }
    let mut out = b"/".to_vec();
    out.extend_from_slice(&parts.join(&b'/'));
    out
}

fn parent_path(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|byte| *byte == b'/') {
        Some(0) | None => b"/",
        Some(index) => &path[..index],
    }
}

fn add_content_diffs(files: &mut [FileChange], old_root: &Path, new_root: &Path) -> usize {
    let mut generated = 0usize;
    for change in files.iter_mut() {
        if generated >= MAX_CONTENT_FILES {
            break;
        }
        // Never put password-family file contents into a line diff, even when
        // the account adapter itself failed (for example because one side has
        // no /etc/passwd): the output must never contain a password hash.
        if change.path.starts_with(b"/etc/shadow") || change.path.starts_with(b"/etc/gshadow") {
            continue;
        }
        if !is_config_path(&change.path) {
            continue;
        }
        let old_entry = change.old.as_ref();
        let new_entry = change.new.as_ref();
        let kind = new_entry.or(old_entry).map(|entry| entry.kind);
        if kind != Some(Kind::File) {
            continue;
        }
        let before_path = old_entry.map(|entry| compare::join_root(old_root, &entry.path));
        let after_path = new_entry.map(|entry| compare::join_root(new_root, &entry.path));
        match change.change {
            Change::Modified if !change.content_changed => continue,
            Change::Modified | Change::Added | Change::Removed => {}
        }
        let diff = textdiff::diff_files(
            before_path.as_deref(),
            after_path.as_deref(),
            CONTENT_MAX_BYTES,
            CONTENT_MAX_LINES,
        );
        if diff.is_some() {
            change.diff = diff;
            generated += 1;
        }
    }
    generated
}

fn is_config_path(path: &[u8]) -> bool {
    path.starts_with(b"/etc/")
        || path == b"/etc"
        || path.starts_with(b"/usr/local/etc/")
        || path.starts_with(b"/boot/")
}
