//! OpenSCAP on the system that is looked at, when this image has it.
//!
//! The scanner runs in this machine's own root with this machine's libraries
//! and is told where the other system is (its offline mode, as `oscap-chroot`
//! uses it). It was built without its engine for script checks, so no rule
//! starts a program; those that are only scripts are `not_answered`.
//!
//! In that mode it asks `<root>/proc/mounts` which file systems the system
//! has, finds nothing, and passes every rule that looks through all of them
//! without having looked. So the file is given to it: the list of mounts of a
//! process whose root is the system's, in which each file system has the
//! options its own fstab gives it ([`stand_in`]).

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use sysemble_audit::job::{AnswerFile, OpenscapJob, SCAP_ARF_FILE, SCAP_RESULTS_FILE};
use sysemble_audit::report::{Exam, Openscap, Outcome, ScapResult};

use super::arf;
use super::content::{Index, Release};
use super::mount::{self, Tree};
use crate::exit;

const OSCAP: &str = "/usr/bin/oscap";
const CONTENT: &str = "/usr/share/sysemble-reader/content";
/// The whole look has ten minutes (contract item 9). This takes seconds, and
/// it is somebody else's program on somebody else's disk.
const FIRST_LIMIT: Duration = Duration::from_secs(240);
const EXAM_LIMIT: Duration = Duration::from_secs(120);
/// More of its own lines are not kept.
const LINES_MAX: usize = 1024 * 1024;
/// The report has to fit beside it.
const ARF_MAX: usize = 40 * 1024 * 1024;

/// Run it on `tree`, and on a copy in which the defects are planted that some
/// of its rules have to notice. What the report says of it, and the files
/// that go with the report; or why there is nothing to say.
pub fn look(
    asked: &OpenscapJob,
    tree: &Tree,
    copy: Option<(&Tree, &[&str])>,
    limits: &mut Vec<String>,
) -> Result<(Openscap, Vec<AnswerFile>), String> {
    let scap = Scap::here().ok_or(
        "OpenSCAP was asked for and is not in this image of the disk reader; `engine/vm/reader/build-reader.sh --with-openscap` builds one with it",
    )??;
    let not_run = |why: String| format!("OpenSCAP was not run: {why}");
    let release = Release::of(&tree.root);
    let (content, profile) = scap
        .index
        .choose(&release, asked.profile.as_deref())
        .map_err(not_run)?;
    let mut ran = scap
        .run(tree, &content.name, profile, &[], FIRST_LIMIT)
        .map_err(|why| format!("OpenSCAP gave no results: {why}"))?;
    if ran
        .results
        .iter()
        .all(|rule| rule.outcome == Outcome::NotApplicable)
    {
        limits.push(format!(
            "{} says of all its rules that they are not for this system",
            content.name
        ));
    }

    let (copy, planted) = copy.unzip();
    let named: Vec<&str> = planted
        .into_iter()
        .flatten()
        .copied()
        .filter(|rule| ran.results.iter().any(|result| result.id == *rule))
        .collect();
    if let Some(copy) = copy.filter(|_| !named.is_empty()) {
        match scap.run(copy, &content.name, profile, &named, EXAM_LIMIT) {
            Ok(again) => {
                for result in &mut ran.results {
                    if named.contains(&result.id.as_str()) {
                        let noticed = again
                            .results
                            .iter()
                            .any(|other| other.id == result.id && other.outcome == Outcome::Fail);
                        result.exam = if noticed { Exam::Noticed } else { Exam::Missed };
                        // It found nothing, and would not have found it.
                        if !noticed && result.outcome == Outcome::Pass {
                            result.outcome = Outcome::NotAnswered;
                        }
                    }
                }
            }
            Err(why) => limits.push(format!("OpenSCAP's rules were not examined: {why}")),
        }
    }

    let mut files = vec![AnswerFile {
        name: SCAP_RESULTS_FILE.to_string(),
        bytes: ran.lines.into_bytes(),
    }];
    if ran.arf.len() <= ARF_MAX {
        files.push(AnswerFile {
            name: SCAP_ARF_FILE.to_string(),
            bytes: ran.arf,
        });
    } else {
        limits.push("OpenSCAP's whole result is too large to be kept".to_string());
    }
    Ok((
        Openscap {
            program: scap.program,
            content: content.name.clone(),
            content_sha256: content.sha256.clone(),
            content_version: scap.index.version.clone(),
            profile: profile.to_string(),
            profile_title: content.profiles.get(profile).cloned().unwrap_or_default(),
            written_for: "distribution".to_string(),
            rules: ran.results,
        },
        files,
    ))
}

/// OpenSCAP in this image.
struct Scap {
    index: Index,
    program: String,
}

struct Ran {
    results: Vec<ScapResult>,
    /// The whole result, packed.
    arf: Vec<u8>,
    /// What it printed.
    lines: String,
}

impl Scap {
    /// `None` when this image was built without it.
    fn here() -> Option<Result<Scap, String>> {
        let index = fs::read(Path::new(CONTENT).join("index.json")).ok()?;
        let ask = || -> Result<Scap, String> {
            let said = Command::new(OSCAP)
                .arg("--version")
                .output()
                .map_err(|error| format!("{OSCAP} does not start: {error}"))?;
            let said = String::from_utf8_lossy(&said.stdout).into_owned();
            Ok(Scap {
                index: serde_json::from_slice(&index)
                    .map_err(|error| format!("its list of rules cannot be read: {error}"))?,
                program: said.lines().next().unwrap_or_default().to_string(),
            })
        };
        Some(ask())
    }

    /// Hold `tree` against a profile of `file`; only against `rules`, unless
    /// there are none.
    fn run(
        &self,
        tree: &Tree,
        file: &str,
        profile: &str,
        rules: &[&str],
        limit: Duration,
    ) -> Result<Ran, String> {
        let list = MountList::of(tree)?;
        let work = std::env::temp_dir();
        let (arf, lines) = (work.join("arf.xml"), work.join("oscap.txt"));
        let out = File::create(&lines).map_err(|error| error.to_string())?;
        let both = out.try_clone().map_err(|error| error.to_string())?;
        let mut command = Command::new(OSCAP);
        command
            .args(["xccdf", "eval", "--skip-validation", "--profile"])
            .arg(format!("{}{profile}", arf::PROFILE_PREFIX))
            .arg("--results-arf")
            .arg(&arf);
        for rule in rules {
            command
                .arg("--rule")
                .arg(format!("{}{rule}", arf::RULE_PREFIX));
        }
        command
            .arg(Path::new(CONTENT).join(file))
            .env_clear()
            .env("OSCAP_PROBE_ROOT", &tree.root)
            .env("OSCAP_EVALUATION_TARGET", "the disk that is looked at")
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(both)
            .process_group(0);
        let ended = finish(&mut command, limit);
        drop(list);
        let said = fs::read(&lines).unwrap_or_default();
        let mut said = String::from_utf8_lossy(&said).replace('\r', "");
        // Its errors come last.
        let last = || {
            let line = said.lines().rev().find(|line| !line.trim().is_empty());
            line.unwrap_or("it says nothing").trim().to_string()
        };
        let status = ended?;
        match (status.code(), status.signal()) {
            // 2: a rule failed.
            (Some(0 | 2), _) => {}
            (_, Some(signal)) => return Err(format!("it crashed (signal {signal}): {}", last())),
            _ => return Err(format!("it gave up: {}", last())),
        }
        let text = fs::read_to_string(&arf)
            .map_err(|error| format!("its results cannot be read: {error}"))?;
        let results =
            arf::read(&text).map_err(|why| format!("its results cannot be read: {why}"))?;
        drop(text);
        if said.len() > LINES_MAX {
            let end = (0..=LINES_MAX).rev().find(|at| said.is_char_boundary(*at));
            said.truncate(end.unwrap_or(0));
        }
        let packed = packed(&arf)?;
        let _ = fs::remove_file(&arf);
        let _ = fs::remove_file(&lines);
        Ok(Ran {
            results,
            arf: packed,
            lines: said,
        })
    }
}

/// Wait for it, `limit` at most.
fn finish(command: &mut Command, limit: Duration) -> Result<std::process::ExitStatus, String> {
    let started = Instant::now();
    let mut child = command
        .spawn()
        .map_err(|error| format!("it does not start: {error}"))?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if started.elapsed() < limit => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                // SAFETY: the group was made for this child, which has not
                // been waited for.
                unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
                let _ = child.wait();
                return Err(format!("it did not finish within {} s", limit.as_secs()));
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

fn packed(path: &Path) -> Result<Vec<u8>, String> {
    let failed = |error: std::io::Error| format!("its results cannot be packed: {error}");
    let done = Command::new("/bin/busybox")
        .args(["gzip", "-c"])
        .stdin(File::open(path).map_err(failed)?)
        .output()
        .map_err(failed)?;
    if !done.status.success() {
        return Err("its results cannot be packed".to_string());
    }
    Ok(done.stdout)
}

// ---- the list of the system's own mounts ----------------------------------------

/// `<root>/proc/mounts` as the system would have it, while this lives.
struct MountList {
    stand_in: Child,
    _mounted: mount::Mounts,
}

impl MountList {
    fn of(tree: &Tree) -> Result<MountList, String> {
        let failed = |error: std::io::Error| format!("no list of the system's mounts: {error}");
        let mut command = Command::new("/proc/self/exe");
        command.args(["disk", "stand-in"]).arg(&tree.root);
        for (at, kind, options) in tree.fstab() {
            command.arg(at).arg(kind).arg(options.join(","));
        }
        let mut stand_in = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        let mut ready = String::new();
        if let Some(out) = stand_in.stdout.take() {
            let _ = BufReader::new(out).read_line(&mut ready);
        }
        let mounted = match ready.trim() {
            "ready" => tree.show_mounts_of(stand_in.id()),
            _ => Err("no process stands in for the system".to_string()),
        };
        match mounted {
            Ok(mounted) => Ok(MountList {
                stand_in,
                _mounted: mounted,
            }),
            Err(why) => {
                let _ = stand_in.kill();
                let _ = stand_in.wait();
                Err(why)
            }
        }
    }
}

impl Drop for MountList {
    fn drop(&mut self) {
        let _ = self.stand_in.kill();
        let _ = self.stand_in.wait();
    }
}

/// `disk stand-in <root> (<at> <kind> <options>)...`: a process that has the
/// system's root and its mounts with the options of its fstab, does nothing,
/// and ends with its standard input. Only its `/proc/<number>/mounts` is
/// wanted. It is this program: nothing of the system is executed.
pub fn stand_in(args: Vec<OsString>) -> u8 {
    let mut args = args.into_iter();
    let Some(root) = args.next().map(PathBuf::from) else {
        return exit::USAGE;
    };
    let args: Vec<String> = args.map(|arg| arg.to_string_lossy().into_owned()).collect();
    let (lines, _) = args.as_chunks::<3>();
    let lines = lines
        .iter()
        .map(|[at, kind, options]| (at.as_str(), kind.as_str(), options.as_str()));
    if let Err(error) = mount::stand_in(&root, lines) {
        eprintln!("sysemble-reader: no stand-in for the system: {error}");
        return exit::IO_ERROR;
    }
    println!("ready");
    let _ = std::io::stdout().flush();
    let _ = std::io::stdin().read(&mut [0u8; 1]);
    exit::OK
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]).process_group(0);
        command
    }

    #[test]
    fn a_scanner_that_hangs_is_ended_with_all_it_started() {
        let file = std::env::temp_dir().join(format!("sysemble-scap-{}", std::process::id()));
        let _ = fs::remove_file(&file);
        let started = Instant::now();
        let script = format!("(sleep 2; echo late >{}) & sleep 60", file.display());
        let why = finish(&mut shell(&script), Duration::from_millis(300)).unwrap_err();
        assert!(why.contains("did not finish within"), "{why}");
        assert!(started.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(2500));
        assert!(!file.exists(), "what it started goes on");
    }

    #[test]
    fn how_a_scanner_ended_is_known() {
        let limit = Duration::from_secs(60);
        assert_eq!(finish(&mut shell("exit 2"), limit).unwrap().code(), Some(2));
        let crashed = finish(&mut shell("kill -SEGV $$"), limit).unwrap();
        assert_eq!(crashed.signal(), Some(libc::SIGSEGV));
        let none = finish(&mut Command::new("/nowhere/oscap"), limit).unwrap_err();
        assert!(none.contains("does not start"), "{none}");
    }
}
