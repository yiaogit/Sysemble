//! The rules on a mounted root, their exam, and a declaration drafted from it.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use crate::exam::Fresh;
use crate::facts::kernel::Kernels;
use crate::facts::kernel_line::KernelLines;
use crate::facts::startup::not_there::Names;
use crate::facts::startup::{Earlier, Startup};
use crate::facts::{changed_at_start, Facts, HangsOn, Slow};
use crate::report::{Drawn, Outcome, Partition, RuleResult, System};
use crate::system::SystemDeclaration;
use crate::text::{cut, shown};
use crate::tree::Tree;

/// How a partition can be called in an fstab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartitionId {
    pub number: u32,
    pub uuid: Option<String>,
    pub label: Option<String>,
    pub partuuid: Option<String>,
    pub partlabel: Option<String>,
}

/// What boot loaders have on a partition that the system mounts nowhere: a
/// kernel, and what it is told. Of all else on it only the names are known.
#[derive(Debug)]
pub struct Beside {
    pub(crate) kernels: Kernels,
    pub(crate) lines: KernelLines,
    pub(crate) names: Names,
}

impl Beside {
    /// `root` is where partition `number` is mounted by itself. Which entries
    /// start another system than the one that is looked at says `another`.
    pub fn read(number: u32, root: &Path, another: impl Fn(&KernelLine) -> bool) -> Beside {
        let (tree, named) = (Tree::at(root), format!("partition {number}: "));
        let lines = KernelLines::beside(&tree, &named, another);
        Beside {
            kernels: Kernels::beside(&tree, &named, &lines.kernels()),
            lines,
            names: Names::read(&tree),
        }
    }
}

/// A mounted system, and what is known about it from elsewhere.
#[derive(Debug, Clone, Copy)]
pub struct Look<'a> {
    /// Where its root is mounted. No link in it is followed out of it.
    pub root: &'a Path,
    pub system: Option<&'a SystemDeclaration>,
    pub partitions: &'a [Partition],
    pub partition_ids: &'a [PartitionId],
    pub beside: &'a [Beside],
}

/// What was seen.
#[derive(Debug)]
pub struct Seen {
    pub system: System,
    pub files: u64,
    pub directories: u64,
    pub bytes: u64,
    /// One for every rule of the catalogue, in its order, `not_examined`.
    pub rules: Vec<RuleResult>,
    pub limits: Vec<String>,
    /// Every planted defect that a rule did not notice, once there was an exam:
    /// for whoever works on the rules. A report has only the first of each.
    pub missed: Vec<String>,
    pub(crate) kept: Kept,
}

/// What takes the longest to read, for the exam: in its copies nearly
/// everything is as it is here.
#[derive(Debug)]
pub(crate) struct Kept {
    pub slow: Slow,
    pub hangs_on: HangsOn,
    /// The places the disk gave an error for.
    pub faults: BTreeMap<Vec<u8>, String>,
}

impl Seen {
    /// The numbers of all files and directories that were seen on one file
    /// system, each once: a file with two names has one number.
    pub fn numbers_on(&self, device: u64) -> std::collections::BTreeSet<u64> {
        let entries = self.kept.slow.walk.entries.iter();
        let places = entries.map(|entry| entry.meta.place);
        let there = places.filter(|(its, _)| *its == device);
        there.map(|(_, number)| number).collect()
    }
}

/// What the places for the exam are drawn from, besides the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draw {
    /// The SHA-256 of the program that has the rules.
    pub program: String,
    /// What somebody named for this look, once the disk and the program were
    /// settled.
    pub number: String,
}

impl Draw {
    /// For the program that is running. Without a number it is `0`.
    pub fn of_this_program(number: Option<&str>) -> std::io::Result<Draw> {
        let program = std::fs::read(std::env::current_exe()?)?;
        let digest = <sha2::Sha256 as sha2::Digest>::digest(program);
        Ok(Draw {
            program: digest.iter().map(|byte| format!("{byte:02x}")).collect(),
            number: number.unwrap_or("0").to_string(),
        })
    }
}

pub use crate::facts::kernel_line::KernelLine;
pub use crate::facts::mounts::BootMount;
pub use crate::facts::startup::another_root::GoesOn;

/// What was read of the start of one system, for whoever asks more than once:
/// nearly all of its scripts do the same each time, and nobody goes through them
/// again.
#[derive(Debug, Default)]
pub struct StartSoFar(Earlier);

impl StartSoFar {
    /// Something was mounted at this place of the system in `root` since then.
    pub fn is_put(&mut self, root: &Path, at: &str) {
        let real = Tree::at(root).directory(at.as_bytes());
        for place in real.iter().map(Vec::as_slice).chain([at.as_bytes()]) {
            self.0.is_put(place);
        }
    }
}

/// Everything the system in `root` mounts when it starts, in the order in which
/// it does: for whoever has to put the disk together as the system does.
pub fn mounts_at_boot(root: &Path) -> Vec<BootMount> {
    mounts_at_boot_with(root, &[], &mut StartSoFar::default())
}

/// The same when boot loaders on other partitions have the kernel's line, which
/// can ask for mounts too.
pub fn mounts_at_boot_with(
    root: &Path,
    beside: &[Beside],
    starts: &mut StartSoFar,
) -> Vec<BootMount> {
    let tree = Tree::at(root);
    changed_at_start(&tree);
    let startup = Startup::once_more(&tree, beside, &mut starts.0);
    crate::facts::mounts::at_boot(&tree, &startup)
}

/// Whether the system in `root` hands over to another one while it starts, by
/// `chroot` and the like: then the one in `root` is not the one that runs, and
/// no rule about it passes. For whoever can go on in the other one.
pub fn goes_on_elsewhere(root: &Path, beside: &[Beside]) -> Option<GoesOn> {
    let tree = Tree::at(root);
    changed_at_start(&tree);
    let startup = Startup::with(&tree, beside);
    startup.goes_on(&crate::facts::mounts::at_boot(&tree, &startup))
}

/// Every command that is known to start by itself, one a line: the file that
/// says so, `-` when root does not run it, the words, and what has to happen
/// before. The first line is the program that the kernel starts. To hold
/// against what really runs on the same system.
pub fn what_starts(root: &Path) -> Vec<String> {
    let tree = Tree::at(root);
    changed_at_start(&tree);
    let startup = Startup::read(&tree);
    let line = |one: &crate::facts::startup::Started| {
        let words: Vec<String> = one.words.iter().map(|word| shown(word)).collect();
        let who = if one.as_root { "" } else { " -" };
        let when = one.when.text().map(|when| format!(" [{when}]"));
        let when = when.unwrap_or_default();
        let only = one.only.as_deref().or(one.only_if);
        let only = only.map(|only| format!(" ({only})")).unwrap_or_default();
        format!("{}:{who} {}{when}{only}", shown(&one.by), words.join(" "))
    };
    let first = startup.first.runs.iter();
    let first = first.map(|path| format!("the kernel: {}", shown(path)));
    first.chain(startup.started.iter().map(line)).collect()
}

/// What the boot loaders on this disk tell the kernel, the entry that is started
/// when nobody chooses first: for whoever has to find the root the kernel will
/// take (`root=`, `rootflags=`, `init=`). `root` is the root of a system, or a
/// boot partition by itself.
pub fn kernel_lines(root: &Path) -> Vec<KernelLine> {
    crate::facts::kernel_line::KernelLines::read(&Tree::at(root)).told()
}

/// Hold the system against every rule.
pub fn look(look: &Look<'_>) -> Seen {
    look_with(look, StartSoFar::default())
}

/// The same for whoever has asked for its start before.
pub fn look_with(look: &Look<'_>, starts: StartSoFar) -> Seen {
    look_at(&Tree::at(look.root), look, starts)
}

pub(crate) fn look_at(tree: &Tree, look: &Look<'_>, starts: StartSoFar) -> Seen {
    let (lists, slow, hangs_on) = Slow::read(tree, look.beside, starts.0);
    let facts = Facts::with(tree, look, lists, slow);
    let rules = crate::rules::all(&facts);
    Seen {
        system: facts.system(),
        files: facts.walk.files,
        directories: facts.walk.directories,
        bytes: facts.walk.bytes,
        rules,
        limits: facts.limits(),
        missed: Vec::new(),
        kept: Kept {
            slow: Slow {
                walk: facts.walk,
                contents: facts.contents,
                packages: facts.packages,
                startup: facts.startup,
                kernels: facts.kernels,
            },
            hangs_on,
            faults: tree.all_faults(),
        },
    }
}

/// A mounted copy, and whatever takes it away again.
struct Mounted<C> {
    tree: Tree,
    _copy: C,
}

impl<C> Fresh for Mounted<C> {
    fn tree(&self) -> &Tree {
        &self.tree
    }
}

/// Examine the rules: put defects into copies of the disk, and see whether each
/// rule reports its own. What came of it is written into the results; what the
/// places were drawn from is given back, for the report.
///
/// `fresh` makes a copy of [`Look::root`] that can be written to and in which
/// nothing was written yet. It is asked for several at a time, and for more
/// than a hundred in all; one that is no longer needed is dropped. What is not
/// done with a copy at `until` is left as it is, and counts as not asked.
pub fn examine<C: AsRef<Path>>(
    seen: &mut Seen,
    look: &Look<'_>,
    draw: &Draw,
    until: Option<Instant>,
    fresh: impl Fn() -> Result<C, String> + Sync,
) -> Result<Drawn, String> {
    let fresh = || {
        let copy = fresh()?;
        Ok(Mounted {
            tree: Tree::at(copy.as_ref()).only_until(until),
            _copy: copy,
        })
    };
    crate::exam::examine(&Tree::at(look.root), look, seen, draw, &fresh)
}

/// What becomes of the results when [`examine`] was asked for and gave back why
/// it came to nothing: no rule passes that nobody saw notice anything.
pub fn not_examined(seen: &mut Seen, why: &str) {
    crate::exam::came_to_nothing(&mut seen.rules, why);
}

/// Put into a writable copy what published rules have to notice: which ones
/// have to fail on it now, those of the SCAP Security Guide by their
/// identifiers without the common prefix.
pub fn plant_for_published(
    look: &Look<'_>,
    draw: &Draw,
    copy: &Path,
) -> Result<Vec<&'static str>, String> {
    let (tree, copy) = (Tree::at(look.root), Tree::at(copy));
    crate::exam::plant_for_published(&tree, look, draw, &copy)
}

/// The rules that speak of each file: of every one there is, wherever it is.
const EACH_FILE: &[&str] = &[
    "privileged-programs-accounted-for",
    "no-file-anyone-can-change",
    "shared-directories-safe",
    "system-files-owned-by-root",
    "every-owner-exists",
    "no-stray-device-files",
    "no-secrets-on-disk",
    "every-file-has-an-origin",
    "programs-can-start",
    "programs-fit-the-machine",
    "programs-hardened",
    "library-paths-safe",
];

/// Not every file was seen, and `why`: then no rule that speaks of each one
/// can say that nothing is wrong. What was found stays found.
pub fn no_answer_about_each_file(rules: &mut [RuleResult], why: &str) {
    let speaks = |rule: &&mut RuleResult| EACH_FILE.contains(&rule.id.as_str());
    for rule in rules.iter_mut().filter(speaks) {
        // One that has no answer yet has one more reason.
        if matches!(rule.outcome, Outcome::Pass | Outcome::NotAnswered) {
            rule.outcome = Outcome::NotAnswered;
            let note = rule.note.take().unwrap_or_default();
            rule.note = Some(cut(format!("{why} {note}").trim_end().to_string()));
        }
    }
}

/// A declaration of what is on the disk, for its maker to correct.
pub fn draft(look: &Look<'_>) -> SystemDeclaration {
    crate::draft::draft(&Facts::gather(&Tree::at(look.root), look))
}
