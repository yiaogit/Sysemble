//! The exam: whether the rules see, on this very system, what they are for.
//!
//! One defect that is noticed only shows that a rule is not blind here: one
//! that misses nineteen of twenty would still notice it one time in twenty. So
//! rules that go through the files get many: 59 at places drawn at random, for
//! 59 noticed out of 59 show, with 95 % confidence, that a rule misses at most
//! one in twenty, one at each place that is hard to get at, and one in each
//! directory right below the root. Rules about a few files get one for every
//! way their defect can be written, and tables one for every row that applies.
//!
//! The many of a rule are together in a copy of the disk, and no other rule's
//! are in it; what is wrong in more ways than one is so in a copy more for each.
//! Together they can still turn round what a rule goes by: 59 programs for
//! another processor are the most in a system with ten of its own.
//! What counts is one that is alone in a copy. So what is not noticed among the
//! many is planted once more alone, and five others are alone from the start;
//! in a small system there is one alone in every directory. All of them have to
//! be noticed.
//!
//! The exam shares nothing with the rules that a rule could be wrong about: it
//! lists the disk itself ([`ground`]), says itself where a rule has to look
//! ([`scope`]), and reads what a rule found out of the lines that go into the
//! answer ([`answer`]). The names it plants come from the draw ([`draw`]), and
//! the rules know none of them.
//!
//! What this shows holds for places and shapes like those that were drawn. It
//! cannot show what the rule and the one who plants both do not know: that
//! something is an account at all, for instance.

mod accounts;
mod again;
mod answer;
mod draw;
mod files;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod gaps;
mod ground;
mod hardened;
mod kernels;
pub(crate) mod left_out;
mod lists;
mod logins;
mod owners;
mod places;
mod programs;
mod scope;
mod scripts;
mod secrets;
mod sensitive;
mod settings;
mod soil;
mod ssh;
mod starts;
mod system;
mod tables;
#[cfg(test)]
mod tests;
mod ways;

#[cfg(test)]
pub(crate) use self::tables::{all_wrong, protected, OF_SIGNATURES};

use std::collections::{BTreeSet, HashSet};
use std::iter::repeat;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::slice::from_ref;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use self::again::Again;
use self::answer::{noticed, Of, RealPaths, Written};
use self::draw::Draw;
use self::ground::Ground;
use self::scope::Scope;
use self::scripts::{Mounting, Scripts};
use self::soil::{Done, Soil};
use self::system::System;
use crate::catalogue::{Rule, RULES};
use crate::facts::Facts;
use crate::look::{Look, Seen};
use crate::report::{Drawn, Exam, Outcome, RuleResult};
use crate::text::{cut, cut_name, shown};
use crate::tree::{within, Found, Tree};

/// One defect: what a rule has to say of it, and how it is put into a copy.
struct Plan {
    /// For a rule that is a table: which row it breaks.
    pub row: Option<&'static str>,
    /// What the finding is about.
    pub what: String,
    /// Where it is, when it is something new in a directory: a whole directory
    /// may be one finding.
    pub path: Option<Vec<u8>>,
    /// What kind of place it is at; empty where there is only one.
    pub place: &'static str,
    /// In which way it is written.
    pub shape: &'static str,
    /// Rules of the SCAP Security Guide that have to notice it as well.
    pub published: &'static [&'static str],
    pub put: Put,
}

type Put = Box<dyn Fn(&Soil) -> Done + Send + Sync>;

/// A defect, and those that take its place where it cannot be: not every file
/// system keeps rights, and not everywhere others get in. The first of them that
/// is there as it was meant counts.
type Choice = Vec<Arc<Plan>>;

const IN_DOUBT: &str =
    "with one more program for another processor nobody could say which of them \
                        is the system's";

/// In which directories a defect is alone in a copy.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum AloneIn {
    /// In some that were drawn.
    #[default]
    Some,
    /// In each of the few there are, of a kind that was drawn.
    Each,
    /// In each, and that with every kind it can be of.
    EachOfEveryKind,
}

/// What a rule is asked.
#[derive(Default)]
struct Questions {
    /// Together in one copy.
    many: Vec<Choice>,
    /// Together in one more copy each: what is wrong there is wrong among the
    /// many already, in another way.
    more: Vec<Vec<Choice>>,
    /// Each in a copy of its own.
    alone: Vec<Choice>,
    /// Those that are alone are still to be drawn from the many.
    some_alone: bool,
    /// From how many directories they were drawn; 0 when from none.
    places: usize,
    /// How those that are alone are spread over these.
    alone_in: AloneIn,
    /// Kinds of defects that every system can have and that could not be tried
    /// on this one, and why.
    left_out: Vec<(&'static str, &'static str)>,
    /// Why there are none, or what could not be asked.
    without: Option<String>,
    /// For each kind of defect that is drawn: the directories it can be in.
    #[cfg(test)]
    drawn_from: Vec<(&'static str, HashSet<Vec<u8>>)>,
}

impl Questions {
    fn none(why: impl Into<String>) -> Questions {
        Questions {
            without: Some(why.into()),
            ..Questions::default()
        }
    }

    /// One for each way: all of them together, five of them alone, and those
    /// that only fit into a copy of their own.
    fn of_ways(ways: Vec<Plan>, only_alone: Vec<Plan>) -> Questions {
        let each = |plans: Vec<Plan>| plans.into_iter().map(|one| vec![Arc::new(one)]).collect();
        Questions {
            many: each(ways),
            alone: each(only_alone),
            some_alone: true,
            ..Questions::default()
        }
    }

    /// These as well. A finding says what is wrong and not in which way: what is
    /// wrong already in one copy comes into the next one.
    fn and(mut self, (many, alone): (Vec<Plan>, Vec<Plan>)) -> Questions {
        for plan in many {
            let is_new = |copy: &&mut Vec<Choice>| {
                let mut others = copy.iter().flatten();
                !others.any(|other| other.what == plan.what && other.row == plan.row)
            };
            let mut copies = std::iter::once(&mut self.many).chain(&mut self.more);
            let copy = copies.find(is_new);
            let one = vec![Arc::new(plan)];
            match copy {
                Some(copy) => copy.push(one),
                None => self.more.push(vec![one]),
            }
        }
        self.alone
            .extend(Questions::of_ways(Vec::new(), alone).alone);
        self
    }

    /// Without the plans of which this is not so.
    fn keep(&mut self, is_so: impl Fn(&Plan) -> bool) {
        let of_one = [&mut self.many, &mut self.alone].into_iter();
        for copy in of_one.chain(&mut self.more) {
            for choice in &mut *copy {
                choice.retain(|plan| is_so(plan));
            }
            copy.retain(|choice| !choice.is_empty());
        }
        self.more.retain(|copy| !copy.is_empty());
    }

    /// What is in a copy together with others.
    fn together(&self) -> impl Iterator<Item = &Choice> {
        self.many.iter().chain(self.more.iter().flatten())
    }

    /// Five of those that are together, or all when there are not more, are
    /// alone in a copy as well. The others take the place of those that cannot
    /// be there.
    fn draw_some(&mut self, draw: &mut Draw) {
        let mut some: Vec<Choice> = Vec::new();
        let all: Vec<&Choice> = self.together().collect();
        for (index, one) in draw.some(usize::MAX, all.len()).into_iter().enumerate() {
            let one = all[one].iter().map(Arc::clone);
            match index < places::ALONE {
                true => some.push(one.collect()),
                false => some[index % places::ALONE].extend(one),
            }
        }
        self.alone.splice(0..0, some);
    }
}

/// Whoever thinks out the questions, with the disk as it is before him.
struct Examiner<'a> {
    tree: &'a Tree,
    look: &'a Look<'a>,
    ground: &'a Ground,
    scope: Scope,
    system: System,
    drawn: &'a Drawn,
    /// What the rules found already: that proves nothing.
    before: &'a Of,
    /// The words the boot loader gives to the kernel.
    loader: Vec<String>,
    /// Where the disk is covered once the system runs.
    covered: Vec<Vec<u8>>,
    /// Where scripts that lie where those of a start are mount something in memory.
    mounted_by_scripts: BTreeSet<String>,
    /// The scripts that the start comes to, wherever they lie, and what they mount.
    scripts: Scripts,
    mounts: Vec<Mounting>,
    /// Lists that a script of the start may go through, once somebody asked.
    lists: OnceLock<Vec<Vec<u8>>>,
}

/// The rules about what happens once the system runs. The others are about what
/// a disk has on it, whether anybody gets to it then or not.
const ABOUT_THE_RUNNING_SYSTEM: &[&str] = &[
    "account-files-protected",
    "login-keys-as-declared",
    "no-remote-shell-at-boot",
    "sensitive-files-protected",
    "system-files-owned-by-root",
];

impl<'a> Examiner<'a> {
    fn of(
        tree: &'a Tree,
        look: &'a Look<'a>,
        ground: &'a Ground,
        drawn: &'a Drawn,
        before: &'a Of,
    ) -> Examiner<'a> {
        let loader = hardened::what_the_loader_says(tree, look);
        let system = System::of(tree, look, ground);
        let scripts = Scripts::of(tree, &system);
        Examiner {
            tree,
            look,
            ground,
            scope: Scope::of(tree, look, ground),
            system,
            drawn,
            before,
            covered: system::covered(tree, &loader),
            mounted_by_scripts: system::by_scripts(tree),
            mounts: scripts.mounts(),
            scripts,
            lists: OnceLock::new(),
            loader,
        }
    }

    /// Whether what is put at this path is still there for somebody once the
    /// system runs.
    fn is_kept(&self, path: &str) -> bool {
        let is_covered = |real: Vec<u8>| self.covered.iter().any(|place| within(&real, place));
        // Where a link leads to what only the start makes nothing can be put.
        let real = self.tree.place_to_be(path.as_bytes());
        real.is_some_and(|real| !is_covered(real))
    }

    /// The first of these directories in which something stays.
    fn a_place(&self, places: &[&'static str]) -> Option<&'static str> {
        let mut places = places.iter();
        places.find(|place| self.is_kept(place)).copied()
    }

    /// What this rule is asked. The names a rule has in the catalogue are the
    /// only thing the two know of each other.
    fn ask(&self, rule: &'static str) -> Questions {
        let mut draw = Draw::of(self.drawn, rule);
        let mut questions = match rule {
            "one-root-account"
            | "no-empty-password"
            | "password-hash-strong"
            | "accounts-as-declared"
            | "password-login-as-declared"
            | "account-files-protected"
            | "login-keys-as-declared" => {
                let first = self.about_accounts(rule, &mut draw);
                first.and(self.more_about_accounts(rule, &mut draw))
            }
            "init-can-start"
            | "no-remote-shell-at-boot"
            | "ssh-server-settings"
            | "kernel-has-its-modules"
            | "kernel-settings"
            | "fstab-points-at-this-disk" => self.about_settings(rule, &mut draw),
            "unneeded-drivers-kept-out" => self.drivers(&mut draw),
            "mounts-restricted" => self.mounted(&mut draw),
            "kernel-runtime-settings" => self.runtime(&mut draw),
            "sensitive-files-protected" => self.not_everybodys(&mut draw),
            _ => self.about_files(rule, &mut draw),
        };
        if questions.without.is_none() {
            questions = questions.and((self.more_ways(rule, &mut draw), Vec::new()));
        }
        if ABOUT_THE_RUNNING_SYSTEM.contains(&rule) {
            questions.keep(|plan| {
                let file = plan.path.as_deref().map(shown);
                let file = file.unwrap_or_else(|| plan.what.clone());
                let file = file.split(": ").next().unwrap_or(&file);
                !file.starts_with('/') || self.is_kept(file)
            });
        }
        let all = questions.together().count() + questions.alone.len();
        let paths = RealPaths::on(self.tree);
        let known = self.before.named_by(rule, &paths);
        questions.keep(|plan| {
            known.is_empty()
                || !known.contains(&(paths.text(&plan.what), plan.row.map(str::to_string)))
        });
        #[cfg(test)]
        if !self.tree.given.is_everywhere() {
            questions.keep(|plan| !gaps::is_one(rule, plan));
        }
        // Only now: what is wrong already is none of those that are left.
        if questions.some_alone {
            questions.draw_some(&mut draw);
        }
        if questions.together().next().is_none() && questions.alone.is_empty() && all > 0 {
            questions.without = Some("everything that could be planted is wrong already".into());
        }
        questions
    }

    fn is_there(&self, path: &[u8]) -> bool {
        let there = |place: Vec<u8>| self.tree.entry(&place).is_ok();
        self.tree.place(path).is_ok_and(there)
    }

    /// Whether this file has this word in it.
    fn says(&self, file: &[u8], word: &str) -> bool {
        match self.tree.read(file, 1 << 20) {
            Found::There(text) => text.windows(word.len()).any(|one| one == word.as_bytes()),
            _ => false,
        }
    }

    /// Where a path really is once a file is made there, and the directories
    /// that are missing on the way.
    fn real(&self, path: &str) -> String {
        let place = self.tree.place_to_be(path.as_bytes());
        place.map_or_else(|| path.to_string(), |place| shown(&place))
    }

    /// The file that is read when somebody asks for this one, and that is
    /// changed: a link may lead to it, as Red Hat's `/etc/rc.local` does.
    fn read_as(&self, path: &str) -> String {
        let file = self.tree.resolve(path.as_bytes());
        file.map_or_else(|_| self.real(path), |file| shown(&file))
    }
}

/// A defect at a place of its own, for a rule about files.
fn at(path: Vec<u8>, place: &'static str, shape: &'static str, put: Put) -> Plan {
    Plan {
        row: None,
        what: cut_name(shown(&path)),
        path: Some(path),
        place,
        shape,
        published: &[],
        put,
    }
}

/// One of the ways in which something can be wrong that there is once.
fn way(what: impl Into<String>, shape: &'static str, put: Put) -> Plan {
    Plan {
        row: None,
        what: cut_name(what.into()),
        path: None,
        place: "",
        shape,
        published: &[],
        put,
    }
}

/// A copy of the disk that can be written to, and in which nothing was yet. It
/// goes when this goes.
pub(crate) trait Fresh {
    fn tree(&self) -> &Tree;
}

/// What came of asking a rule about one copy, or about several.
#[derive(Default)]
struct Came {
    /// Every defect that was there, and what the rule said of it.
    there: Vec<(Arc<Plan>, Says)>,
    /// Those that could not be there, and why.
    lost: Vec<Lost>,
    /// Why nothing could be asked.
    nothing: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Says {
    Noticed,
    Missed,
    /// It gave no answer at all.
    Nothing,
}

#[derive(Clone)]
struct Lost {
    plan: Arc<Plan>,
    why: String,
    /// Another one is there for it.
    replaced: bool,
}

/// Examine every rule on copies of `tree`, and write into the results what
/// came of it. `again` has what the look at the disk itself read.
pub(crate) fn examine<C: Fresh>(
    tree: &Tree,
    look: &Look<'_>,
    seen: &mut Seen,
    draw: &crate::look::Draw,
    fresh: &(impl Fn() -> Result<C, String> + Sync),
) -> Result<Drawn, String> {
    // The exam goes by what is on the disk, whatever is made of it later.
    tree.is_other_later(Default::default());
    let ground =
        Ground::of(tree).ok_or("there are more files on the disk than an exam has room for")?;
    let drawn = drawn(&ground, draw);
    let before = Of::rules(&seen.rules)?;
    let again = Again::of(tree, look, &seen.kept, &ground);
    let examiner = Examiner::of(tree, look, &ground, &drawn, &before);
    let ask = |rule: &Rule| {
        #[cfg(test)]
        if !tree.given.is_about(rule.id) {
            return Questions::none("this test is not about it");
        }
        examiner.ask(rule.id)
    };
    let questions: Vec<Questions> = RULES.iter().map(ask).collect();

    let ask = |copies: &[InOneCopy], first: &(dyn Fn() + Sync)| {
        ask_all(copies, &before, &again, fresh, first)
    };
    let first: Vec<InOneCopy> = questions
        .iter()
        .enumerate()
        .flat_map(|(rule, of_it)| {
            let many = std::iter::once(&of_it.many).chain(&of_it.more);
            let many = many.map(move |copy| (rule, &copy[..]));
            many.chain(of_it.alone.iter().map(move |one| (rule, from_ref(one))))
        })
        .collect();
    // What a copy shows is worth something only while one into which nothing was
    // put reads like the disk itself. This look is the largest of all, and one
    // more beside the others would be one too many for a small machine.
    let untouched: OnceLock<Result<Of, String>> = OnceLock::new();
    let look_at_it = || {
        let rules = |copy: C| {
            in_time(copy.tree(), || {
                crate::rules::all(&Facts::gather(copy.tree(), look))
            })
        };
        let answers = fresh().and_then(rules).and_then(|rules| Of::rules(&rules));
        let _ = untouched.set(answers);
    };
    let mut came = ask(&first, &look_at_it)?.into_iter();
    let untouched = untouched.into_inner().ok_or("a look at a copy gave up")?;
    let mut results: Vec<Results> = questions
        .iter()
        .map(|of_it| Results {
            many: Came::together(came.by_ref().take(1 + of_it.more.len())),
            alone: came.by_ref().take(of_it.alone.len()).collect(),
            once_more: Vec::new(),
        })
        .collect();
    // Those that were not noticed among the many: alone in a copy. When one of
    // the first few is missed there as well, the others change nothing.
    for (from, to) in [(0, places::ALONE), (places::ALONE, usize::MAX)] {
        let next = |result: &Results| -> Vec<Choice> {
            let settled = result.once_more.iter().any(|came| came.noticed() == 0);
            let to = if settled { 0 } else { to };
            let missed = result.many.missed().take(to).skip(from);
            missed.map(|plan| vec![Arc::clone(plan)]).collect()
        };
        let missed: Vec<Vec<Choice>> = results.iter().map(next).collect();
        let once_more: Vec<InOneCopy> = missed
            .iter()
            .enumerate()
            .flat_map(|(rule, missed)| missed.iter().map(move |one| (rule, from_ref(one))))
            .collect();
        for ((rule, _), came) in once_more.iter().zip(ask(&once_more, &|| {})?) {
            results[*rule].once_more.push(came);
        }
    }
    for ((result, of_it), came) in seen.rules.iter_mut().zip(&questions).zip(&results) {
        let missed = mark(result, of_it, came);
        let named = missed.iter().map(|plan| {
            let row = plan.row.map(|row| format!(" ({row})")).unwrap_or_default();
            format!("{}{row}: {}: {}", result.id, plan.shape, plan.what)
        });
        seen.missed.extend(named);
        let disk = before.rule(&result.id);
        let is_like = |copy: &Of| {
            let both = copy.rule(&result.id).zip(disk);
            both.is_some_and(|(copy, disk)| copy.is_like(disk))
        };
        match &untouched {
            Ok(copy) if is_like(copy) => {}
            Ok(_) => proves_nothing(result, "gives another answer than the disk itself"),
            Err(why) => proves_nothing(result, &format!("could not be looked at: {why}")),
        }
        no_pass_without(result);
    }
    if seen.directories != ground.directories.len() as u64 {
        let why = format!(
            "The rules saw {} directories, and the exam found {} on the disk by itself: what was \
             not seen may hold anything.",
            seen.directories,
            ground.directories.len()
        );
        crate::look::no_answer_about_each_file(&mut seen.rules, &why);
        seen.limits.insert(0, why);
    }
    Ok(drawn)
}

fn workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn drawn(ground: &Ground, draw: &crate::look::Draw) -> Drawn {
    Drawn {
        names: hex(&ground.digest),
        program: draw.program.clone(),
        draw: draw.number.clone(),
        directories: ground.directories.len() as u64,
    }
}

/// A rule by its place in the catalogue, and what one copy has in it for it.
type InOneCopy<'a> = (usize, &'a [Choice]);

/// What was done in a copy, if it was done before the time was over.
fn in_time<T>(copy: &Tree, what: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(what)).map_err(|panic| {
        if !copy.is_over() {
            resume_unwind(panic);
        }
        "there was no time left to look at the copy to its end".to_string()
    })
}

/// Ask about one copy after the other, on every processor; the answers in the
/// same order. One of them does something else first. Those with many defects go
/// before those with one: where the time ends early, they say the most.
fn ask_all<C: Fresh>(
    copies: &[InOneCopy],
    before: &Of,
    again: &Again<'_>,
    fresh: &(impl Fn() -> Result<C, String> + Sync),
    first: &(dyn Fn() + Sync),
) -> Result<Vec<Came>, String> {
    let next = AtomicUsize::new(0);
    let came: Mutex<Vec<(usize, Came)>> = Mutex::default();
    let mut order: Vec<usize> = (0..copies.len()).collect();
    order.sort_by_key(|index| copies[*index].1.len() < 2);
    let ask = || loop {
        let next = order.get(next.fetch_add(1, Ordering::Relaxed));
        let Some((index, (rule, plans))) = next.map(|index| (*index, copies[*index])) else {
            return;
        };
        let answer = ask_about(&RULES[rule], plans, before, again, fresh);
        if let Ok(mut came) = came.lock() {
            came.push((index, answer));
        }
    };
    std::thread::scope(|scope| {
        let with_the_first = || {
            first();
            ask();
        };
        let mut all = vec![scope.spawn(with_the_first)];
        all.extend((1..workers().min(copies.len())).map(|_| scope.spawn(ask)));
        // One that gave up leaves a gap, which is asked for below.
        all.into_iter().for_each(|one| drop(one.join()));
    });
    let mut came = came.into_inner().map_err(|_| "a look at a copy gave up")?;
    if came.len() < copies.len() {
        return Err("a look at a copy gave up".to_string());
    }
    came.sort_by_key(|(index, _)| *index);
    Ok(came.into_iter().map(|(_, came)| came).collect())
}

/// Put these defects into a new copy, and see which of them the rule reports.
fn ask_about<C: Fresh>(
    rule: &Rule,
    choices: &[Choice],
    before: &Of,
    again: &Again<'_>,
    fresh: &impl Fn() -> Result<C, String>,
) -> Came {
    let mut came = Came::default();
    if choices.is_empty() {
        return came;
    }
    let copy = match fresh() {
        Ok(copy) => copy,
        Err(why) => {
            came.nothing = Some(format!("there is no copy to plant one in: {why}"));
            return came;
        }
    };
    in_time(copy.tree(), || {
        ask_in(copy.tree(), rule, choices, before, again)
    })
    .unwrap_or_else(|why| Came {
        nothing: Some(why),
        ..Came::default()
    })
}

/// The same, in this copy.
fn ask_in(copy: &Tree, rule: &Rule, choices: &[Choice], before: &Of, again: &Again<'_>) -> Came {
    let mut came = Came::default();
    let soil = Soil::on(copy, again.partitions());
    let mut there: Vec<&Arc<Plan>> = Vec::new();
    for choice in choices {
        let mut why = None;
        let is_there = choice.iter().find(|plan| {
            let error = (plan.put)(&soil).err().map(|error| error.to_string());
            let is_there = error.is_none();
            why = why.take().or(error);
            is_there
        });
        there.extend(is_there);
        if let (Some(plan), Some(why)) = (choice.first(), why) {
            came.lost.push(Lost {
                plan: Arc::clone(plan),
                why,
                replaced: is_there.is_some(),
            });
        }
    }
    if there.is_empty() {
        return came;
    }
    let result = again.look(copy, soil.touched(), rule);
    let written = match Written::of(&result) {
        Ok(written) => written,
        Err(why) => {
            came.nothing = Some(why);
            return came;
        }
    };
    let plans: Vec<&Plan> = there.iter().map(|plan| &***plan).collect();
    let paths = RealPaths::on(copy);
    let noticed = noticed(&plans, before.rule(rule.id), &written, &paths);
    let says = noticed.into_iter().map(|noticed| match noticed {
        true => Says::Noticed,
        false if written.outcome == Outcome::NotAnswered => Says::Nothing,
        false => Says::Missed,
    });
    came.there = there.into_iter().cloned().zip(says).collect();
    came
}

impl Came {
    /// Several copies as if they were one.
    fn together(all: impl Iterator<Item = Came>) -> Came {
        all.fold(Came::default(), |mut sum, one| {
            sum.there.extend(one.there);
            sum.lost.extend(one.lost);
            sum.nothing = sum.nothing.or(one.nothing);
            sum
        })
    }

    /// Those of which the rule said this.
    fn with(&self, wanted: Says) -> impl Iterator<Item = &Arc<Plan>> {
        let those = self.there.iter().filter(move |(_, says)| *says == wanted);
        those.map(|(plan, _)| plan)
    }

    /// Those the rule did not notice though it gave an answer.
    fn missed(&self) -> impl Iterator<Item = &Arc<Plan>> {
        self.with(Says::Missed)
    }

    fn planted(&self) -> usize {
        self.there.len()
    }

    fn noticed(&self) -> usize {
        self.with(Says::Noticed).count()
    }

    /// With how many it gave no answer.
    fn silent(&self) -> usize {
        self.with(Says::Nothing).count()
    }
}

/// What came of all copies of one rule.
struct Results {
    many: Came,
    alone: Vec<Came>,
    /// Those of the many that were not noticed among them, each by itself: all
    /// of them, or the first few.
    once_more: Vec<Came>,
}

/// Write down what came of the exam of one rule. The defects it did not notice
/// come back, and those it gave no answer with: its note names only the first.
fn mark<'r>(result: &mut RuleResult, of_it: &Questions, came: &'r Results) -> Vec<&'r Arc<Plan>> {
    let sum = |all: &[Came], of: fn(&Came) -> usize| all.iter().map(of).sum::<usize>();
    let again = sum(&came.once_more, Came::noticed);
    result.planted = came.many.planted() as u32;
    result.noticed = (came.many.noticed() + again) as u32;
    result.planted_alone = sum(&came.alone, Came::planted) as u32;
    result.noticed_alone = sum(&came.alone, Came::noticed) as u32;
    result.places = of_it.places as u32;
    let planted = result.planted + result.planted_alone;
    // The many and those that were alone from the beginning.
    let copies = || std::iter::once(&came.many).chain(&came.alone);
    for (plan, _) in copies().flat_map(|came| &came.there) {
        if !result.shapes.iter().any(|shape| shape == plan.shape) {
            result.shapes.push(plan.shape.to_string());
        }
    }
    let once_more = came.once_more.iter().map(Some);
    let among = came.many.missed().zip(once_more.chain(repeat(None)));
    let among = among.filter(|(_, came)| came.is_none_or(|came| came.noticed() == 0));
    // Where there was no copy to ask once more with, nobody knows, and neither of
    // those behind it. Once one was missed alone they were not asked for that.
    let silent = |came: &Came| came.silent() + usize::from(came.nothing.is_some());
    let is_missed = came
        .once_more
        .iter()
        .any(|came| came.noticed() + silent(came) == 0);
    let was_none = came.once_more.iter().any(|came| came.nothing.is_some());
    let of_none = usize::from(was_none && !is_missed);
    let among = among.map(|(plan, came)| (plan, came.map_or(of_none, silent)));
    let (silent, missed): (Vec<_>, Vec<_>) = among.partition(|(_, silent)| *silent > 0);
    let silent = silent.into_iter().map(|(plan, _)| plan);
    let silent: Vec<&Arc<Plan>> = silent
        .chain(copies().flat_map(|came| came.with(Says::Nothing)))
        .collect();
    let missed = missed.into_iter().map(|(plan, _)| plan);
    let missed: Vec<&Arc<Plan>> = missed
        .chain(came.alone.iter().flat_map(Came::missed))
        .collect();
    let nothing = |came: &Came| {
        let lost = came.lost.first();
        let lost = lost.map(|lost| format!("one could not be planted: {}", lost.why));
        came.nothing.clone().or(lost)
    };
    let mut says = Vec::new();
    let one = |plan: &Plan| {
        let at = match plan.place {
            "" => String::new(),
            place => format!(", {place}"),
        };
        format!("the first one was {}{at}: `{}`", plan.shape, plan.what)
    };
    result.exam = if let Some(first) = missed.first() {
        says.push(format!(
            "It did not notice {} of {planted} planted defects; {}.",
            missed.len(),
            one(first)
        ));
        Exam::Missed
    } else if let Some(why) = came.once_more.iter().find_map(|came| came.nothing.as_ref()) {
        says.push(format!(
            "It was not examined whole: beside all others it did not notice {} of {planted} \
             planted defects, and could not be asked about each of them alone: {why}.",
            silent.len()
        ));
        Exam::NotExamined
    } else if let Some(first) = silent.first() {
        says.push(format!(
            "It was not examined: with {} of {planted} planted defects it gave no answer; {}.",
            silent.len(),
            one(first)
        ));
        Exam::NotExamined
    } else if planted == 0 {
        let why = of_it.without.clone().or_else(|| copies().find_map(nothing));
        let why = why.unwrap_or_else(|| "there is nothing to plant".to_string());
        says.push(format!("No defect was planted for it: {why}."));
        Exam::NotExamined
    } else if let Some(why) = &came.many.nothing {
        says.push(format!(
            "It was not examined whole, for the copy with most of them came to nothing: {why}."
        ));
        Exam::NotExamined
    } else if let Some(why) = came.alone.iter().find_map(|came| came.nothing.as_ref()) {
        says.push(format!(
            "It was not examined whole, for a copy with one of them alone came to nothing: {why}."
        ));
        Exam::NotExamined
    } else if result.planted_alone == 0 {
        let why = came.alone.iter().find_map(nothing);
        let why = why.unwrap_or_else(|| "there was none to plant".to_string());
        says.push(format!(
            "It was not examined whole, for no defect was alone in a copy: {why}."
        ));
        Exam::NotExamined
    } else {
        Exam::Noticed
    };
    // What has nowhere to be is no fault of the rule, and nothing it showed.
    let has_it = |plan: &Plan| result.shapes.iter().any(|shape| shape == plan.shape);
    let lost = copies().flat_map(|came| &came.lost);
    let mut lost: Vec<&Lost> = lost
        .filter(|lost| !lost.replaced || !has_it(&lost.plan))
        .collect();
    let mut named = HashSet::new();
    lost.retain(|lost| named.insert(&lost.plan.what));
    if let (Some(first), true) = (lost.first(), planted > 0) {
        let how_many = match lost.len() {
            1 => "One defect cannot be where it was meant to be, and was not planted".to_string(),
            some => format!(
                "{some} defects cannot be where they were meant to be, and were not planted; the \
                 first one"
            ),
        };
        says.push(format!(
            "{how_many}: {}, `{}` ({}).",
            first.plan.shape, first.plan.what, first.why
        ));
    }
    if again > 0 {
        says.push(format!(
            "{again} of them it noticed only when each was alone in a copy: many together change \
             what it goes by."
        ));
    }
    let all = crate::text::counted(of_it.places, "directory", "directories");
    let but = match came.alone.iter().all(|came| came.planted() > 0) {
        true => "",
        false => ", but for what could not be planted",
    };
    match of_it.alone_in {
        AloneIn::Some => {}
        AloneIn::Each => says.push(format!(
            "It has only {all} to look in, and in each there was one defect alone, of a kind that \
             was drawn by lot{but}."
        )),
        AloneIn::EachOfEveryKind => says.push(format!(
            "It has {all} to look in, and in each of them every kind of defect that is one there \
             was alone in a copy{but}."
        )),
    }
    // Halves of a rule that nobody tried would else look as if they held.
    let mut whys: Vec<&str> = of_it.left_out.iter().map(|(_, why)| *why).collect();
    whys.dedup();
    for why in whys {
        let same = of_it.left_out.iter().filter(|(_, its)| *its == why);
        let kinds: Vec<&str> = same.map(|(kind, _)| *kind).collect();
        says.push(format!(
            "Not tried here, because {why}: {}.",
            kinds.join("; ")
        ));
    }
    if !says.is_empty() {
        says.extend(result.note.take());
        result.note = Some(cut(says.join(" ")));
    }
    let mut missed = missed;
    missed.extend(silent);
    missed
}

/// Whoever reads that a rule passes takes it that what the rule is about is in
/// order here. That is only shown where the rule noticed everything that was
/// wrong in the copies: else it found nothing, and that is no answer.
fn no_pass_without(result: &mut RuleResult) {
    if result.outcome != Outcome::Pass || result.exam == Exam::Noticed {
        return;
    }
    result.outcome = Outcome::NotAnswered;
    let note = result.note.take().unwrap_or_default();
    let mut letters = note.chars();
    let first = letters.next().map(|first| first.to_lowercase());
    let rest = first.into_iter().flatten().chain(letters);
    let rest: String = rest.collect();
    result.note = Some(cut(format!("Nothing was found, but {rest}")));
}

/// The exam that was asked for came to nothing: then no rule passes, for nobody
/// saw one of them notice anything.
pub(crate) fn came_to_nothing(results: &mut [RuleResult], why: &str) {
    for result in results {
        if result.exam == Exam::NotExamined && result.outcome == Outcome::Pass {
            let note = result.note.take().unwrap_or_default();
            let says = format!("It was not examined: {why}. {note}");
            result.note = Some(cut(says.trim_end().to_string()));
        }
        no_pass_without(result);
    }
}

/// What a rule notices in copies is no sign of what it would notice on the disk
/// unless they read alike, and that is seen by one that nothing was put into.
fn proves_nothing(result: &mut RuleResult, why: &str) {
    let begins = match result.exam {
        Exam::Noticed => "It was not examined: a copy",
        Exam::Missed => "A copy",
        // There was no copy, or nothing to plant, and that is said already.
        Exam::NotExamined => return,
    };
    if result.exam == Exam::Noticed {
        result.exam = Exam::NotExamined;
    }
    let note = result.note.take().unwrap_or_default();
    let says = format!("{begins} of the disk with nothing planted in it {why}. {note}");
    result.note = Some(cut(says.trim_end().to_string()));
}

/// Put into `copy` everything that rules of the SCAP Security Guide have to
/// notice there. Which ones have to, by their identifiers without the common
/// prefix.
pub(crate) fn plant_for_published(
    tree: &Tree,
    look: &Look<'_>,
    draw: &crate::look::Draw,
    copy: &Tree,
) -> Result<Vec<&'static str>, String> {
    let ground =
        Ground::of(tree).ok_or("there are more files on the disk than an exam has room for")?;
    let drawn = drawn(&ground, draw);
    // What is wrong already has to be noticed by them as well.
    let before = Of::default();
    let examiner = Examiner::of(tree, look, &ground, &drawn, &before);
    let soil = Soil::on(copy, look.partitions);
    let mut have_to = Vec::new();
    let choices = RULES.iter().flat_map(|rule| examiner.ask(rule.id).many);
    let more = examiner.for_published_only().into_iter();
    let more = more.map(|plan| vec![Arc::new(plan)]);
    for choice in choices.chain(more) {
        let mut all = choice.iter().filter(|plan| !plan.published.is_empty());
        if let Some(plan) = all.find(|plan| (plan.put)(&soil).is_ok()) {
            have_to.extend(plan.published);
        }
    }
    copy.forget();
    have_to.sort_unstable();
    have_to.dedup();
    Ok(have_to)
}
