//! Look at a mounted root from the command line, to try the rules out.
//!
//!     look <root> [<system.json>] [--partitions <partitions.json>]
//!          [--exam <directory> [--missed <file>]] [--draw <number>]
//!          [--findings <file>] [--draft] [--short]
//!     look --requirements
//!     look --measures
//!     look --ways
//!     look --places <places.json>
//!     look --kernel-lines <root>
//!     look --starts <root>
//!     look --mounts <root>
//!     look --changed
//!
//! Prints the report as JSON. `<system.json>` is a declaration.
//! `<partitions.json>` says which partitions the disk has and what they are
//! called, as tools/generality/mounted.sh writes it down: without it nobody
//! knows here whether what is mounted at the start is on the disk. With `--exam`
//! defects are planted in copies of the root, and every result says whether its
//! rule noticed them. The copies are layers in memory over the root and over
//! everything that is mounted below it, made in that empty directory and gone
//! afterwards: this takes root's rights, and Linux. `--missed` names a file for
//! every planted defect that was not noticed, one a line: a note has only the
//! first. `--draw` names the number the places are drawn with, `--findings` a
//! file for all findings, one a line.
//! `--draft` prints a declaration of what is there instead, `--short` a line
//! for each finding. `--requirements` prints every requirement there is,
//! `--measures` the page docs/method/measures.md, `--ways` the page
//! docs/method/ways.md, `--places` the page docs/method/places.md out of
//! docs/method/places.json,
//! `--kernel-lines` what the kernel is told by the boot loaders on a disk,
//! `--starts` every command that starts by itself, `--mounts` everything that is
//! mounted at the start. `--changed` reads paths, one a line, and prints for
//! each when it was changed last and where it really is: not every system that
//! is looked at has a program for that.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use sysemble_audit::job::draw_problem;
use sysemble_audit::report::{list, Disk, Partition, Report, Took, REPORT_VERSION};
use sysemble_audit::system::SystemDeclaration;
use sysemble_audit::{draft, examine, look, Draw, Look, PartitionId};

/// As in the reader, which is built like this.
#[cfg(target_env = "musl")]
#[global_allocator]
static HEAP: sysemble_audit::heap::Heap = sysemble_audit::heap::Heap::new();

fn main() -> ExitCode {
    #[cfg(target_env = "musl")]
    HEAP.has_many_threads();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut exam, mut draw, mut findings, mut missed) = (None, None, None, None);
    let (mut partitions, mut partition_ids) = (Vec::new(), Vec::new());
    let (mut drafted, mut short) = (false, false);
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--requirements" => {
                let all = sysemble_audit::requirements();
                println!("{}", json(&all)?);
                return Ok(());
            }
            "--measures" => {
                print!("{}", sysemble_audit::measures::as_markdown());
                return Ok(());
            }
            "--ways" => {
                print!("{}", sysemble_audit::ways_page());
                return Ok(());
            }
            "--places" => {
                let file = arguments.next().unwrap_or_default();
                let places = std::fs::read(&file).map_err(|error| format!("{file}: {error}"))?;
                print!("{}", sysemble_audit::places_page(&places)?);
                return Ok(());
            }
            "--kernel-lines" => {
                let root = PathBuf::from(arguments.next().unwrap_or_default());
                for line in sysemble_audit::kernel_lines(&root) {
                    let line = serde_json::json!({
                        "loader": line.loader, "by": line.by, "entry": line.entry,
                        "kernel": line.kernel, "words": line.words,
                        "default": line.default, "sure": line.sure,
                    });
                    println!("{line}");
                }
                return Ok(());
            }
            "--mounts" => {
                let root = PathBuf::from(arguments.next().unwrap_or_default());
                for mount in sysemble_audit::mounts_at_boot(&root) {
                    let mount = serde_json::json!({
                        "source": mount.source, "at": mount.at, "kind": mount.kind,
                        "options": mount.options, "by": mount.by, "only": mount.only,
                        "for_a_while": mount.for_a_while,
                    });
                    println!("{mount}");
                }
                return Ok(());
            }
            "--starts" => {
                let root = PathBuf::from(arguments.next().unwrap_or_default());
                for line in sysemble_audit::what_starts(&root) {
                    println!("{line}");
                }
                return Ok(());
            }
            "--changed" => {
                for path in std::io::stdin().lines().map_while(Result::ok) {
                    if let Ok(meta) = std::fs::symlink_metadata(&path) {
                        let real = std::fs::canonicalize(&path);
                        let real = real.unwrap_or_else(|_| PathBuf::from(&path));
                        println!("{}\t{path}\t{}", meta.ctime(), real.display());
                    }
                }
                return Ok(());
            }
            "--partitions" => {
                let file = arguments.next().unwrap_or_default();
                (partitions, partition_ids) =
                    partitions_in(&file).map_err(|why| format!("{file}: {why}"))?;
            }
            "--exam" => exam = arguments.next().map(PathBuf::from),
            "--missed" => missed = arguments.next().map(PathBuf::from),
            "--draw" => draw = arguments.next(),
            "--findings" => findings = arguments.next().map(PathBuf::from),
            "--draft" => drafted = true,
            "--short" => short = true,
            _ => plain.push(argument),
        }
    }
    let (root, system) = match &plain[..] {
        [root] => (PathBuf::from(root), None),
        [root, system] => {
            let text = std::fs::read(system).map_err(|error| format!("{system}: {error}"))?;
            let system: SystemDeclaration =
                serde_json::from_slice(&text).map_err(|error| format!("{system}: {error}"))?;
            let problems = system.problems();
            if !problems.is_empty() {
                return Err(problems.join("\n"));
            }
            (PathBuf::from(root), Some(system))
        }
        _ => return Err("usage: look <root> [<system.json>] [--exam <directory>]".to_string()),
    };
    let one = Look {
        root: &root,
        system: system.as_ref(),
        partitions: &partitions,
        partition_ids: &partition_ids,
        beside: &[],
    };
    if drafted {
        println!("{}", json(&draft(&one))?);
        return Ok(());
    }
    let start = Instant::now();
    let mut seen = look(&one);
    let mut took = Took {
        rules: start.elapsed().as_millis() as u64,
        ..Took::default()
    };
    let mut drawn = None;
    if let Some(place) = &exam {
        if let Some(why) = draw.as_deref().and_then(draw_problem) {
            return Err(why);
        }
        let start = Instant::now();
        let draw = Draw::of_this_program(draw.as_deref()).map_err(|error| error.to_string())?;
        let layers = Layers::in_directory(&root, place)?;
        drawn = Some(examine(&mut seen, &one, &draw, None, || layers.copy())?);
        took.exam = start.elapsed().as_millis() as u64;
        if let Some(file) = &missed {
            let lines: String = seen.missed.iter().map(|one| format!("{one}\n")).collect();
            std::fs::write(file, lines).map_err(|error| format!("{}: {error}", file.display()))?;
        }
    }
    let all = list(&seen.rules);
    seen.limits.extend(all.limits);
    if let Some(file) = &findings {
        std::fs::write(file, &all.bytes).map_err(|error| format!("{}: {error}", file.display()))?;
    }
    if short {
        for rule in &seen.rules {
            println!(
                "{} {}: {} ({} of {} noticed, alone {} of {}) {}",
                rule.outcome.as_str(),
                rule.id,
                rule.count,
                rule.noticed,
                rule.planted,
                rule.noticed_alone,
                rule.planted_alone,
                rule.note.as_deref().unwrap_or_default()
            );
            for finding in rule.written() {
                println!("    {}: {}", finding.what, finding.why);
            }
        }
        for limit in &seen.limits {
            println!("limit: {limit}");
        }
        eprintln!("{} ms, exam {} ms", took.rules, took.exam);
        return Ok(());
    }
    let report = Report {
        version: REPORT_VERSION,
        disk: Disk {
            files: seen.files,
            directories: seen.directories,
            bytes: seen.bytes,
            ..Disk::default()
        },
        system: seen.system,
        rules: seen.rules,
        openscap: None,
        limits: seen.limits,
        took_ms: took,
        exam: drawn,
    };
    println!("{}", json(&report)?);
    Ok(())
}

/// A list with an object for each partition: `number`, `bytes`, `filesystem`,
/// `label` and `mounted_at` as in a report, `uuid`, `partuuid` and `partlabel`
/// as the disk has them.
fn partitions_in(file: &str) -> Result<(Vec<Partition>, Vec<PartitionId>), String> {
    let text = std::fs::read(file).map_err(|error| error.to_string())?;
    let all: Vec<serde_json::Value> =
        serde_json::from_slice(&text).map_err(|error| error.to_string())?;
    let one = |one: &serde_json::Value| {
        let word = |name: &str| Some(one[name].as_str()?.to_string());
        let number = one["number"].as_u64().and_then(|it| u32::try_from(it).ok());
        let number = number.ok_or("a partition without a number")?;
        let partition = Partition {
            number,
            bytes: one["bytes"].as_u64().unwrap_or_default(),
            filesystem: word("filesystem"),
            label: word("label"),
            mounted_at: word("mounted_at"),
        };
        let id = PartitionId {
            number,
            uuid: word("uuid"),
            label: word("label"),
            partuuid: word("partuuid"),
            partlabel: word("partlabel"),
        };
        Ok((partition, id))
    };
    let all: Result<(Vec<Partition>, Vec<PartitionId>), String> = all.iter().map(one).collect();
    // A file system on the bare disk has a name and is no partition.
    all.map(|(mut partitions, ids)| {
        partitions.retain(|partition| partition.number != 0);
        (partitions, ids)
    })
}

fn json(what: &impl serde::Serialize) -> Result<String, String> {
    serde_json::to_string_pretty(what).map_err(|error| error.to_string())
}

/// Copies of a root as layers over it, in a directory with a file system of
/// its own in memory.
struct Layers {
    /// The root itself first.
    parts: Vec<Part>,
    place: PathBuf,
    count: AtomicU32,
}

struct Copy {
    root: PathBuf,
    place: PathBuf,
    mounted: Vec<PathBuf>,
}

/// Nothing can be laid over a vfat: up to so many bytes on one are kept in
/// memory instead, as the disk reader does it. Where there is more, so many of
/// its largest files are in each copy as they are.
const DOUBLE_MAX: u64 = 128 << 20;
const AS_THEY_ARE_MAX: usize = 32;

/// A file system of the system.
struct Part {
    /// What each copy has a layer over, and where that is below the root.
    from: PathBuf,
    below: PathBuf,
    /// Files that are empty there, and where they are.
    as_they_are: Vec<(PathBuf, PathBuf)>,
}

impl Layers {
    fn in_directory(root: &Path, place: &Path) -> Result<Layers, String> {
        mount("tmpfs", place, "tmpfs", "size=512m,mode=0700", 0)?;
        let mut layers = Layers {
            parts: Vec::new(),
            place: place.to_path_buf(),
            count: AtomicU32::new(0),
        };
        let root = root.canonicalize().map_err(|error| error.to_string())?;
        for (number, at) in mounted_below(&root).into_iter().enumerate() {
            let below = at.strip_prefix(&root).unwrap_or(&at).to_path_buf();
            let double = place.join(format!("double{number}"));
            let is_fat = kind_of(&at).as_deref() == Some("vfat");
            let kept = match is_fat.then(|| in_memory(&at, &double)) {
                Some(kept) => kept.map_err(|error| {
                    format!("{} cannot be kept in memory: {error}", at.display())
                })?,
                None => None,
            };
            layers.parts.push(match kept {
                Some(as_they_are) => Part {
                    from: double,
                    below,
                    as_they_are,
                },
                None => Part {
                    from: at,
                    below,
                    as_they_are: Vec::new(),
                },
            });
        }
        Ok(layers)
    }

    fn copy(&self) -> Result<Copy, String> {
        let number = self.count.fetch_add(1, Ordering::Relaxed);
        let place = self.place.join(number.to_string());
        let mut copy = Copy {
            root: place.join("root"),
            place,
            mounted: Vec::new(),
        };
        let make = |path: &Path| std::fs::create_dir(path).map_err(|error| error.to_string());
        make(&copy.place)?;
        make(&copy.root)?;
        for (number, part) in self.parts.iter().enumerate() {
            let (from, below) = (&part.from, &part.below);
            let upper = copy.place.join(format!("upper{number}"));
            let work = copy.place.join(format!("work{number}"));
            make(&upper)?;
            make(&work)?;
            // The top of a copy has the owner and the rights of its upper
            // layer.
            let top = std::fs::metadata(from).map_err(|error| error.to_string())?;
            std::os::unix::fs::chown(&upper, Some(top.uid()), Some(top.gid()))
                .and_then(|()| std::fs::set_permissions(&upper, top.permissions()))
                .map_err(|error| error.to_string())?;
            let options = format!(
                "lowerdir={},upperdir={},workdir={}",
                from.display(),
                upper.display(),
                work.display()
            );
            let at = copy.root.join(below);
            if mount("overlay", &at, "overlay", &options, 0).is_err() {
                // What takes no layer is there as it is, and nothing can be
                // written to it.
                as_it_is(from, &at)?;
            }
            copy.mounted.push(at.clone());
            for (path, own) in &part.as_they_are {
                as_it_is(own, &at.join(path))?;
                copy.mounted.push(at.join(path));
            }
        }
        Ok(copy)
    }
}

/// The lines of this machine's list of mounts: where, and which kind.
fn mounts() -> Vec<(PathBuf, String)> {
    let list = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let one = |line: &str| {
        let mut words = line.split(' ').skip(1);
        let at = words.next()?;
        // What would end a word is written as a number.
        let at = [
            ("\\040", " "),
            ("\\011", "\t"),
            ("\\012", "\n"),
            ("\\134", "\\"),
        ]
        .iter()
        .fold(at.to_string(), |at, (written, meant)| {
            at.replace(written, meant)
        });
        Some((PathBuf::from(at), words.next()?.to_string()))
    };
    list.lines().filter_map(one).collect()
}

fn kind_of(at: &Path) -> Option<String> {
    let all = mounts();
    let last = all.into_iter().rev().find(|(place, _)| place == at);
    last.map(|(_, kind)| kind)
}

/// The root, and every place below it at which something else is mounted but
/// what the kernel makes up.
fn mounted_below(root: &Path) -> Vec<PathBuf> {
    let kernels = ["proc", "sys", "dev"].map(|name| root.join(name));
    let mut found = vec![root.to_path_buf()];
    for (at, _) in mounts() {
        let own = !kernels.iter().any(|place| at.starts_with(place));
        if at.starts_with(root) && own && !found.contains(&at) {
            found.push(at);
        }
    }
    found
}

/// Keep what is in a directory in memory, with its owners and rights. What it
/// gives back are the files that are too large for that, which are empty there;
/// `None` where there are too many of them.
fn in_memory(from: &Path, to: &Path) -> std::io::Result<Option<Vec<(PathBuf, PathBuf)>>> {
    let mut all = vec![(PathBuf::new(), std::fs::metadata(from)?)];
    let mut next = 0;
    while let Some((path, meta)) = all.get(next).cloned() {
        next += 1;
        if meta.is_dir() {
            for entry in std::fs::read_dir(from.join(&path))? {
                let entry = entry?;
                all.push((path.join(entry.file_name()), entry.metadata()?));
            }
        }
    }
    let files = all.iter().filter(|(_, meta)| !meta.is_dir());
    let mut files: Vec<(u64, PathBuf)> = files
        .map(|(path, meta)| (meta.len(), path.clone()))
        .collect();
    files.sort();
    let mut bytes: u64 = files.iter().map(|(length, _)| length).sum();
    let mut large = Vec::new();
    while bytes > DOUBLE_MAX {
        let Some((length, path)) = files.pop().filter(|_| large.len() < AS_THEY_ARE_MAX) else {
            return Ok(None);
        };
        bytes -= length;
        large.push((path.clone(), from.join(path)));
    }
    for (path, meta) in all {
        let own = to.join(&path);
        if meta.is_dir() {
            std::fs::create_dir(&own)?;
        } else if large.iter().any(|(other, _)| *other == path) {
            std::fs::File::create(&own)?;
        } else {
            std::fs::copy(from.join(&path), &own)?;
        }
        std::os::unix::fs::chown(&own, Some(meta.uid()), Some(meta.gid()))?;
        std::fs::set_permissions(&own, meta.permissions())?;
    }
    Ok(Some(large))
}

impl AsRef<Path> for Copy {
    fn as_ref(&self) -> &Path {
        &self.root
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let mut gone = true;
        for at in self.mounted.iter().rev() {
            gone &= unmount(at);
        }
        if gone {
            let _ = std::fs::remove_dir_all(&self.place);
        }
    }
}

impl Drop for Layers {
    fn drop(&mut self) {
        unmount(&self.place);
    }
}

#[cfg(target_os = "linux")]
fn mount(source: &str, target: &Path, kind: &str, options: &str, how: u64) -> Result<(), String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let text = |bytes: &[u8]| CString::new(bytes).map_err(|error| error.to_string());
    let (from, kind) = (text(source.as_bytes())?, text(kind.as_bytes())?);
    let (to, options) = (
        text(target.as_os_str().as_bytes())?,
        text(options.as_bytes())?,
    );
    let flags = libc::MS_NODEV | libc::MS_NOSUID | libc::MS_NOEXEC | how;
    // SAFETY: four strings that end with a zero and outlive the call.
    let done = unsafe {
        libc::mount(
            from.as_ptr(),
            to.as_ptr(),
            kind.as_ptr(),
            flags,
            options.as_ptr().cast(),
        )
    };
    match done {
        0 => Ok(()),
        _ => Err(format!(
            "nothing can be mounted at {}: {}",
            target.display(),
            std::io::Error::last_os_error()
        )),
    }
}

#[cfg(target_os = "linux")]
fn unmount(target: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(target) = std::ffi::CString::new(target.as_os_str().as_bytes()) else {
        return false;
    };
    // Somebody who goes through everything on this machine may be in it: then it
    // goes when he does, and does not stay behind.
    // SAFETY: a string that ends with a zero and outlives the calls.
    unsafe {
        libc::umount2(target.as_ptr(), 0) == 0
            || libc::umount2(target.as_ptr(), libc::MNT_DETACH) == 0
    }
}

/// What is mounted below it from now on is mounted nowhere else.
#[cfg(target_os = "linux")]
fn by_itself(at: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(at.as_os_str().as_bytes());
    let path = path.map_err(|error| error.to_string())?;
    let (from, none) = (c"none", std::ptr::null());
    // SAFETY: strings that end with a zero and outlive the call. No other flag
    // may be there.
    let done = unsafe {
        libc::mount(
            from.as_ptr(),
            path.as_ptr(),
            none,
            libc::MS_PRIVATE,
            none.cast(),
        )
    };
    match done {
        0 => Ok(()),
        _ => Err(format!(
            "{}: {}",
            at.display(),
            std::io::Error::last_os_error()
        )),
    }
}

/// The same directory at another place, and nothing can be written there. What is
/// mounted below it there is mounted only there: a system shares its mounts, and
/// what goes into one copy would else be in every other one, too.
#[cfg(target_os = "linux")]
fn as_it_is(from: &Path, at: &Path) -> Result<(), String> {
    let from = from.to_string_lossy();
    mount(&from, at, "none", "", libc::MS_BIND)?;
    by_itself(at)?;
    let only_read = libc::MS_BIND | libc::MS_REMOUNT | libc::MS_RDONLY;
    mount(&from, at, "none", "", only_read)
}

#[cfg(not(target_os = "linux"))]
fn as_it_is(_: &Path, _: &Path) -> Result<(), String> {
    Err("only on Linux".to_string())
}

#[cfg(not(target_os = "linux"))]
fn mount(_: &str, _: &Path, _: &str, _: &str, _: u64) -> Result<(), String> {
    Err("only Linux can lay a layer over a directory".to_string())
}

#[cfg(not(target_os = "linux"))]
fn unmount(_: &Path) -> bool {
    false
}
