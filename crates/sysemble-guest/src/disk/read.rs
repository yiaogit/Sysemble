//! One look at one disk, from the job to the answer.

use std::collections::HashSet;
use std::ffi::OsString;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sysemble_audit::job::{AnswerFile, Job, DRAFT_FILE, FINDINGS_FILE, REPORT_FILE};
use sysemble_audit::report::{self, Openscap, Outcome, Report, RuleResult, Took, REPORT_VERSION};
use sysemble_audit::{no_answer_about_each_file, plant_for_published, Draw, Look, TEXT_MAX};

use super::device::Device;
use super::exchange::Exchange;
use super::find::Mounted;
use super::mount::Work;
use super::{note, scap};
use crate::exit;

/// So many limits are written out. The system's own fstab can bring any
/// number of them.
const LIMITS_MAX: usize = 60;
/// After so much time since the beginning no more copies are made for the exam:
/// who waits for the answer gives up after ten minutes, and what was found until
/// then is worth more than nothing. OpenSCAP comes after it, and needs some too.
const EXAM_UNTIL: Duration = Duration::from_secs(480);
const WITH_OPENSCAP: Duration = Duration::from_secs(330);
/// The last copy has to be done so long after that.
const LAST_COPY: Duration = Duration::from_secs(90);

/// Until when copies are made, where the look itself took so long. A copy can
/// take nearly as long again, and two of them are looked at side by side: with a
/// system that has very many scripts the last one is begun earlier.
fn copies_until(look: Duration, openscap: bool) -> Duration {
    let latest = match openscap {
        true => WITH_OPENSCAP,
        false => EXAM_UNTIL,
    };
    let one = look + look / 4;
    latest.min((latest + LAST_COPY).saturating_sub(one))
}

pub struct Options {
    judged: PathBuf,
    exchange: PathBuf,
}

impl Options {
    pub fn parse(args: Vec<OsString>) -> Result<Options, String> {
        let mut args = args.into_iter();
        if args.next().as_deref() != Some("read".as_ref()) {
            return Err("`disk` has one command: read".to_string());
        }
        let (mut judged, mut exchange) = (None, None);
        while let Some(name) = args.next() {
            let place = match name.to_str() {
                Some("--judged") => &mut judged,
                Some("--exchange") => &mut exchange,
                _ => return Err(format!("unknown option: {}", name.to_string_lossy())),
            };
            let value = args
                .next()
                .ok_or_else(|| format!("{} needs a value", name.to_string_lossy()))?;
            *place = Some(PathBuf::from(value));
        }
        Ok(Options {
            judged: judged.ok_or("--judged is needed")?,
            exchange: exchange.ok_or("--exchange is needed")?,
        })
    }
}

pub fn run(options: &Options) -> u8 {
    let started = Instant::now();
    let exchange = match Exchange::open(&options.exchange) {
        Ok(exchange) => exchange,
        Err(why) => {
            note(&why);
            return exit::IO_ERROR;
        }
    };
    if exchange.answered() {
        note("there is an answer already: this machine was started again");
        return exit::DISK_NOT_READ;
    }
    // A damaged file system can stop the machine itself. Then this is what is
    // found there.
    let stopped = "the reader did not come to an end: its machine stopped in the middle, as a damaged or malicious file system can make it";
    if let Err(why) = exchange.answer(Err(stopped.to_string())) {
        note(&why);
        return exit::IO_ERROR;
    }
    let files = exchange
        .job()
        .and_then(|job| attempt(|| look_at(&options.judged, &job, started)).and_then(|done| done));
    let failed = files.as_ref().err().cloned();
    if let Err(why) = exchange.answer(files) {
        note(&why);
        return exit::IO_ERROR;
    }
    match failed {
        None => exit::OK,
        Some(why) => {
            note(&format!("no report: {why}"));
            exit::DISK_NOT_READ
        }
    }
}

/// Run a part of the look. If it gives up in the middle, that is an answer to
/// this part, and the others still count.
fn attempt<T>(part: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(part)).map_err(|panic| {
        let why = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied());
        format!(
            "the reader gave up: {}",
            why.unwrap_or("it does not say why")
        )
    })
}

fn look_at(judged: &Path, job: &Job, started: Instant) -> Result<Vec<AnswerFile>, String> {
    let device = Device::open(judged)?;
    let work = Work::new()?;
    let wanted = job.system.as_ref().and_then(|system| system.root_partition);
    let mut limits = Vec::new();
    let mounted = Mounted::find(&device, work.path(), wanted, &mut limits)?;
    let (unlike, perhaps) = (mounted.unlike(), mounted.perhaps);
    let (tree, mut disk, left_out) = (mounted.tree, mounted.disk, mounted.left_out);
    let mut took = Took {
        mount: millis(started),
        ..Took::default()
    };
    note(&format!(
        "{}, {} partitions; root: {} ({}); {} ms",
        disk.table,
        disk.partitions.len(),
        disk.root
            .map_or("the whole disk".to_string(), |number| number.to_string()),
        disk.root_filesystem,
        took.mount
    ));

    let at = Instant::now();
    let look = Look {
        root: &tree.root,
        system: job.system.as_ref(),
        partitions: &disk.partitions,
        partition_ids: &mounted.ids,
        beside: &mounted.beside,
    };
    let mut seen = sysemble_audit::look_with(&look, mounted.starts);
    let draft = job.draft.then(|| sysemble_audit::draft(&look));
    took.rules = millis(at);
    // Where it is stopped later, this is the last that is heard of it.
    note(&format!("looked at: {} ms", millis(started)));
    let until = copies_until(started.elapsed(), job.openscap.is_some());

    let at = Instant::now();
    let (mut copies, mut drawn) = (None, None);
    let draw = Draw::of_this_program(job.draw.as_deref())
        .map_err(|error| format!("this program cannot read itself: {error}"));
    if job.exam {
        let examined = attempt(|| {
            let (draw, mut own) = (draw.as_ref().map_err(String::clone)?, tree.copies()?);
            limits.append(&mut own.limits);
            let fresh = || match started.elapsed() < until {
                true => own.fresh(),
                false => Err(format!(
                    "there was no time left after {} s",
                    until.as_secs()
                )),
            };
            let drawn = sysemble_audit::examine(&mut seen, &look, draw, fresh)?;
            Ok((own, drawn))
        });
        match examined.and_then(|done| done) {
            Ok((own, its)) => (copies, drawn) = (Some(own), Some(its)),
            Err(why) => {
                sysemble_audit::not_examined(&mut seen, &why);
                limits.push(format!("the rules were not examined: {why}"));
            }
        }
    }
    for why in tree.not_found(&seen) {
        no_answer_about_each_file(&mut seen.rules, &sentence(&why));
        limits.push(why);
    }
    // The limits have these already.
    for why in &left_out {
        no_answer_about_each_file(&mut seen.rules, &sentence(why));
    }
    took.exam = millis(at);

    let at = Instant::now();
    let mut openscap = None;
    if let Some(asked) = &job.openscap {
        // Its rules have a copy of their own, with something in it for each.
        let copy = copies.as_ref().map(|copies| {
            let copy = copies.fresh()?;
            let draw = draw.as_ref().map_err(String::clone)?;
            let have_to = plant_for_published(&look, draw, copy.as_ref())?;
            Ok((copy, have_to))
        });
        let copy = copy.and_then(|copy: Result<_, String>| {
            let failed = |why| limits.push(format!("OpenSCAP's rules were not examined: {why}"));
            copy.map_err(failed).ok()
        });
        let copy = copy.as_ref();
        let copy = copy.map(|(copy, have_to)| (&copy.tree, &have_to[..]));
        openscap = attempt(|| scap::look(asked, &tree, copy, &mut limits))
            .and_then(|done| done)
            .map_err(|why| limits.push(why))
            .ok();
        took.openscap = millis(at);
    }
    let (mut openscap, more) = openscap.unzip();

    if !unlike.is_empty() || !perhaps.is_empty() {
        nothing_passes(&mut seen.rules, openscap.as_mut(), !unlike.is_empty());
    }
    let unlike = unlike.iter().map(|why| ("finds", why));
    let perhaps = perhaps.iter().map(|why| ("may find", why));
    let first = unlike.chain(perhaps).map(|(finds, why)| {
        format!(
            "at its next start the system {finds} other files than were looked at, so no rule passes: {why}"
        )
    });
    limits.splice(0..0, first);

    disk.files = seen.files;
    disk.directories = seen.directories;
    disk.bytes = seen.bytes;
    let count = |outcome| {
        let same = seen.rules.iter().filter(|rule| rule.outcome == outcome);
        same.count()
    };
    note(&format!(
        "{} files; {} rules pass, {} fail, {} do not apply, {} have no answer; {} ms",
        disk.files,
        count(Outcome::Pass),
        count(Outcome::Fail),
        count(Outcome::NotApplicable),
        count(Outcome::NotAnswered),
        millis(started)
    ));
    // Two scripts can do the same, and one can do it twice.
    let mut said = HashSet::new();
    limits.retain(|limit| said.insert(limit.clone()));
    let mut limits = in_bounds(limits);
    limits.extend(seen.limits);
    let list = report::list(&seen.rules);
    limits.extend(list.limits);
    let report = Report {
        version: REPORT_VERSION,
        disk,
        system: seen.system,
        rules: seen.rules,
        openscap,
        limits,
        took_ms: took,
        exam: drawn,
    };
    let mut files = vec![json_file(REPORT_FILE, &report)?];
    files.push(AnswerFile {
        name: FINDINGS_FILE.to_string(),
        bytes: list.bytes,
    });
    files.extend(more.into_iter().flatten());
    if let Some(draft) = draft {
        files.push(json_file(DRAFT_FILE, &draft)?);
    }
    Ok(files)
}

/// The files that were looked at are not those the system finds at its next
/// start, or may not be. That nothing was found in them says nothing.
fn nothing_passes(rules: &mut [RuleResult], openscap: Option<&mut Openscap>, is_sure: bool) {
    let why = format!(
        "The system {} other files when it starts than were looked at; the first limit says why.",
        if is_sure { "finds" } else { "may find" }
    );
    for rule in rules {
        rule.unanswered.append(&mut rule.held);
        if rule.outcome == Outcome::Pass {
            rule.outcome = Outcome::NotAnswered;
            rule.note = Some(match rule.note.take() {
                Some(note) => one_line(&format!("{why} {note}")),
                None => why.clone(),
            });
        }
    }
    for rule in openscap.into_iter().flat_map(|scap| &mut scap.rules) {
        if rule.outcome == Outcome::Pass {
            rule.outcome = Outcome::NotAnswered;
        }
    }
}

/// `the file …` as `The file ….`, for the note of a rule.
fn sentence(why: &str) -> String {
    let mut letters = why.chars();
    let first = letters.next().map(char::to_uppercase);
    let first: String = first.into_iter().flatten().collect();
    format!("{first}{}.", letters.as_str())
}

fn in_bounds(limits: Vec<String>) -> Vec<String> {
    let more = limits.len().saturating_sub(LIMITS_MAX);
    let mut limits: Vec<String> = limits
        .iter()
        .take(LIMITS_MAX)
        .map(|limit| one_line(limit))
        .collect();
    if more > 0 {
        limits.push(format!("and {more} more like these"));
    }
    limits
}

/// A text of the report: names in it are the system's, and may hold anything.
fn one_line(text: &str) -> String {
    let mut line = String::new();
    for letter in text.chars() {
        match letter.is_control() {
            true => line.extend(letter.escape_default()),
            false => line.push(letter),
        }
    }
    if line.len() > TEXT_MAX {
        let mark = "…";
        let mut end = TEXT_MAX - mark.len();
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        line.truncate(end);
        line.push_str(mark);
    }
    line
}

fn json_file(name: &str, value: &impl serde::Serialize) -> Result<AnswerFile, String> {
    Ok(AnswerFile {
        name: name.to_string(),
        bytes: serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?,
    })
}

fn millis(since: Instant) -> u64 {
    since.elapsed().as_millis() as u64
}

#[cfg(test)]
mod tests {
    use sysemble_audit::report::Exam;

    use super::*;

    #[test]
    fn a_part_that_gives_up_says_why_and_ends_nothing_else() {
        assert_eq!(attempt(|| 7), Ok(7));
        let why = attempt(|| -> u8 { panic!("a file of {} bytes", 5) }).unwrap_err();
        assert_eq!(why, "the reader gave up: a file of 5 bytes");
        let why = attempt(|| -> u8 { panic!("plain") }).unwrap_err();
        assert_eq!(why, "the reader gave up: plain");
    }

    /// The answer has to be there after ten minutes, whatever the system is like.
    #[test]
    fn a_slow_look_ends_its_exam_earlier() {
        const TEN_MINUTES: u64 = 600;
        let until =
            |look: u64, openscap| copies_until(Duration::from_secs(look), openscap).as_secs();
        for look in [1, 30, 72] {
            assert_eq!((until(look, false), until(look, true)), (480, 330));
        }
        for look in [100, 200, 400, 599] {
            let last = until(look, false) + look + look / 4;
            assert!(last < TEN_MINUTES || until(look, false) == 0, "{look}");
            assert!(until(look, true) <= until(look, false), "{look}");
        }
    }

    #[test]
    fn nothing_passes_of_files_the_system_does_not_find() {
        let rule = |outcome, held: &[&str], note: Option<&str>| RuleResult {
            exam: Exam::Noticed,
            planted: 1,
            noticed: 1,
            note: note.map(str::to_string),
            held: held.iter().map(ToString::to_string).collect(),
            ..RuleResult::unexamined("x", outcome)
        };
        let mut rules = [
            rule(Outcome::Pass, &["a row"], Some("Looked at 3.")),
            rule(Outcome::Fail, &["a row"], None),
            rule(Outcome::NotApplicable, &[], None),
        ];
        nothing_passes(&mut rules, None, true);
        let outcomes: Vec<Outcome> = rules.iter().map(|rule| rule.outcome).collect();
        assert_eq!(
            outcomes,
            [Outcome::NotAnswered, Outcome::Fail, Outcome::NotApplicable]
        );
        assert!(rules
            .iter()
            .all(|rule| rule.held.is_empty() && !rule.proven()));
        assert_eq!(rules[0].unanswered, ["a row"]);
        let note = rules[0].note.as_deref().unwrap();
        assert!(note.contains("the first limit says why") && note.ends_with("Looked at 3."));
    }

    #[test]
    fn what_a_system_writes_cannot_flood_the_report() {
        let limits = in_bounds(vec!["`\u{1b}[2J` ä".repeat(200); LIMITS_MAX + 7]);
        assert_eq!(limits.len(), LIMITS_MAX + 1);
        assert!(limits[0].starts_with("`\\u{1b}[2J` ä`") && limits[0].len() <= TEXT_MAX);
        assert_eq!(limits[LIMITS_MAX], "and 7 more like these");
        assert_eq!(in_bounds(vec!["one".to_string()]), ["one"]);
    }
}
