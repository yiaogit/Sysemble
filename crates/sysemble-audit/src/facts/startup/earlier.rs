//! What an earlier reading of the start leaves for the next one.
//!
//! One start is read many times: whoever puts a disk together asks it what else
//! is mounted, and then once more with that; the same scripts are read once more
//! with what their commands make and what they write; and all of it again in
//! every copy that the exam makes of the disk. Nearly all of the scripts do the
//! same each time. What one does hangs on its text, on what it is given and on
//! what it asks the disk. Where all of that is the same, what came of it then is
//! taken, and nobody goes through it again.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::not_there::{Made, Makes, Sets};
use super::shell::{Command, Files, Tables, Variables};
use super::Terminal;
use crate::tree::{split, Asked, Later, Then, Touched, Tree};

/// No more different commands than this are kept, and no more letters of scripts
/// and variables: the others are gone through each time. A large system has some
/// ten thousand of them, and what is kept of one takes some two thousand bytes.
const COMMANDS_MAX: usize = 150_000;
const LETTERS_MAX: usize = 64 * 1024 * 1024;

/// A text, and all that a shell is given that goes through it.
#[derive(Clone, Copy)]
pub(super) struct Given<'g> {
    pub text: &'g [u8],
    pub root: &'g [u8],
    pub known: &'g Variables,
    /// The words that the kernel is told, where it is known which these are.
    pub line: Option<&'g [u8]>,
    /// What `uname -m` puts out.
    pub machine: Option<&'static str>,
    /// Whether it is only gone through in general: [`Earlier::in_general`].
    pub in_general: bool,
    /// Whether what stands in functions that nobody calls is gone through.
    pub and_uncalled: bool,
    pub terminal: Terminal,
}

/// What came of one.
#[derive(Debug, Default)]
pub(super) struct Done {
    /// The same one for all that are the same, whichever script says it, and so
    /// without its number of [`Command::pipe`]: that stands beside them.
    pub commands: Vec<Arc<Command>>,
    pub pipes: Vec<usize>,
    /// These are all of them.
    pub is_whole: bool,
    /// What is known by name behind it.
    pub known: Variables,
    /// What it asked for that is not on the disk, and whether that may be there
    /// all the same.
    pub absent: BTreeMap<Vec<u8>, bool>,
    /// What it reads in that is only written at the start, and which variables
    /// that sets.
    pub read_in: BTreeMap<Vec<u8>, Option<Sets>>,
    /// What could not be read of what it asked for.
    pub unseen: Vec<String>,
    /// What it was told of the words for the kernel, when it asked for these,
    /// and whether it reads them in a way that is not followed.
    pub line: Option<Option<Vec<u8>>>,
    pub line_is_lost: bool,
    /// How much it took of what a reader has for all of them.
    pub names: usize,
    pub steps: usize,
}

#[derive(Debug)]
struct Kept {
    text: Vec<u8>,
    root: Vec<u8>,
    known: Variables,
    machine: Option<&'static str>,
    in_general: bool,
    and_uncalled: bool,
    terminal: Terminal,
    done: Arc<Done>,
    asked: Arc<Asked>,
    /// Which of [`Earlier::disks`] it asked.
    disk: usize,
    /// The last of [`Earlier::times`] in which it was of use.
    last: AtomicUsize,
}

impl Kept {
    fn letters(&self) -> usize {
        self.text.len() + self.known.size() + self.done.known.size()
    }
}

/// A disk with what is written to it at the start.
#[derive(Debug, Default, PartialEq, Eq)]
struct Written {
    then: BTreeMap<Vec<u8>, Later>,
    /// The directories that have to be made for each of these.
    above: BTreeMap<Vec<u8>, Vec<Vec<u8>>>,
    /// So much of [`Earlier::put`] was there by then.
    put: usize,
}

impl Written {
    fn of(tree: &Tree, then: BTreeMap<Vec<u8>, Later>, put: usize) -> Written {
        let mut above = BTreeMap::new();
        for path in then.keys() {
            let mut made = Vec::new();
            let mut place = split(path).0;
            while place.len() > 1 && tree.entry(place).is_err() {
                made.push(place.to_vec());
                place = split(place).0;
            }
            if !made.is_empty() {
                above.insert(path.clone(), made);
            }
        }
        Written { then, above, put }
    }

    /// The places at which this is something else than the other one, where these
    /// are for another reason.
    fn unlike(&self, other: &Written, touched: &Touched) -> Touched {
        let mut touched = touched.clone();
        let add = |touched: &mut Touched, path: &Vec<u8>| {
            touched.add(path.clone());
            let above = [self, other]
                .into_iter()
                .filter_map(|one| one.above.get(path));
            above.flatten().for_each(|place| touched.add(place.clone()));
        };
        let all: BTreeSet<&Vec<u8>> = self.then.keys().chain(other.then.keys()).collect();
        let mut others = Vec::new();
        for path in all {
            let own = self.then.get(path);
            if own != other.then.get(path) {
                add(&mut touched, path);
                continue;
            }
            let then = own.and_then(|own| own.then.as_ref());
            if let Some(Then::Copy(from) | Then::Link(from)) = then {
                others.push((path, from));
            }
        }
        // A file can be the copy of another one, and that of another one.
        let is_near = |touched: &Touched, path: &[u8]| {
            let mut above = path;
            while above.len() > 1 && !touched.has(above) {
                above = split(above).0;
            }
            above.len() > 1 || touched.reaches(path)
        };
        loop {
            let before = others.len();
            others.retain(|(path, from)| {
                let is_near = is_near(&touched, from);
                if is_near {
                    add(&mut touched, path);
                }
                !is_near
            });
            if others.len() == before {
                return touched;
            }
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Earlier {
    texts: HashMap<u64, Vec<Kept>>,
    numbers: RandomState,
    commands: HashSet<Arc<Command>>,
    tables: Tables,
    letters: usize,
    /// The disk as it is, and as it is with what is written at the start; and
    /// where something was put on it since the first time, in this order.
    disks: Vec<Written>,
    put: Vec<Vec<u8>>,
    /// Which of these is read now, and where it is something else than each of
    /// them; and in a copy than each of those of its disk.
    now: usize,
    unlike: Vec<Touched>,
    unlike_the_disk: Vec<Touched>,
    /// What was taken apart by now.
    pub(super) files: Files,
    /// So many times somebody asked for the start of this disk, and began to
    /// read it.
    asked: usize,
    times: usize,
    /// What the commands make in the end.
    pub(super) made: Made,
    /// All scripts that are not small are only gone through in general, and not
    /// with all that each of those that start them gives them. Of some systems the
    /// scripts call each other so often that nobody could wait for the end. In a
    /// copy that is so where it is on the disk: or else something would be noticed
    /// that was only read otherwise.
    pub(super) in_general: bool,
    /// One reading took too long to be done again and again.
    pub(super) is_dear: bool,
    /// There is no room for more this time, whatever is given up.
    is_full: bool,
}

impl Earlier {
    /// For a copy: what is only gone through in general is the same there.
    pub(super) fn of_a_copy(of_the_disk: &Earlier) -> Earlier {
        Earlier {
            in_general: of_the_disk.in_general,
            ..Earlier::default()
        }
    }

    /// Whether a script of this size is only gone through in general.
    pub(super) fn is_general(&self, size: u64) -> bool {
        const SMALL: u64 = 4096;
        self.in_general && size > SMALL
    }

    /// From now on something else is at this place of the disk, and below it.
    pub fn is_put(&mut self, place: &[u8]) {
        self.put.push(place.to_vec());
    }

    /// Somebody asks for the start.
    pub(super) fn is_asked(&mut self) {
        self.asked = self.times + 1;
    }

    /// The whole start is read from the beginning.
    pub(super) fn begin(&mut self) {
        /// What is read otherwise from now on had cost so much, in letters.
        const MUCH: usize = 128 * 1024;
        self.times += 1;
        self.is_full = false;
        if std::mem::take(&mut self.is_dear) {
            self.keep_only(|kept| kept.in_general || kept.done.steps <= MUCH);
        }
    }

    fn keep_only(&mut self, is_of_use: impl Fn(&Kept) -> bool) {
        let mut letters = 0;
        self.texts.retain(|_, all| {
            all.retain(&is_of_use);
            letters += all.iter().map(Kept::letters).sum::<usize>();
            !all.is_empty()
        });
        self.letters = letters;
        self.commands.retain(|one| Arc::strong_count(one) > 1);
        self.tables.clear();
    }

    /// The same table of variables, where another one that is kept has it.
    pub(super) fn share(&mut self, known: &mut Variables) {
        self.tables.share(known);
    }

    /// The same command, where it is known here or there already.
    pub(super) fn known(&mut self, of_the_disk: Option<&Earlier>, one: Command) -> Arc<Command> {
        let all = of_the_disk.map(|earlier| &earlier.commands);
        let known = all
            .into_iter()
            .chain([&self.commands])
            .find_map(|all| all.get(&one));
        if let Some(known) = known {
            return Arc::clone(known);
        }
        let one = Arc::new(one);
        self.commands.insert(Arc::clone(&one));
        one
    }

    /// This is written to the disk now. In a copy these places are something else
    /// than on the disk it is one of.
    pub(super) fn on_a_disk_with(
        &mut self,
        tree: &Tree,
        then: BTreeMap<Vec<u8>, Later>,
        of_the_disk: Option<(&Earlier, &Touched)>,
    ) {
        let now = Written::of(tree, then, self.put.len());
        let known = self.disks.iter().position(|disk| *disk == now);
        self.now = known.unwrap_or_else(|| {
            self.disks.push(now);
            self.disks.len() - 1
        });
        let now = &self.disks[self.now];
        let each = self.disks.iter().map(|disk| {
            let mut put = Touched::default();
            let since = disk.put.min(now.put)..disk.put.max(now.put);
            self.put[since]
                .iter()
                .for_each(|place| put.add(place.clone()));
            disk.unlike(now, &put)
        });
        self.unlike = each.collect();
        let of_the_disk = of_the_disk.into_iter();
        let each = of_the_disk
            .flat_map(|(earlier, touched)| earlier.disks.iter().map(move |disk| (disk, touched)));
        self.unlike_the_disk = each
            .map(|(disk, touched)| disk.unlike(now, touched))
            .collect();
    }

    fn number(&self, given: Given) -> u64 {
        let own = (given.text, given.root, given.known.size());
        self.numbers.hash_one(own)
    }

    /// What came of the same text, unless it asked for something that is not
    /// the same any more: what may be there by now, or a place at which the disk
    /// that it asked is something else.
    fn find(&self, given: Given, makes: &Makes, unlike: &[Touched]) -> Option<&Kept> {
        let is_the_same = |kept: &&Kept| {
            let is_so_again = |(path, may_be): (&Vec<u8>, &bool)| makes.can_make(path) == *may_be;
            let sets_the_same =
                |(path, sets): (&Vec<u8>, &Option<Sets>)| makes.sets(path) == sets.as_ref();
            kept.text == given.text
                && kept.root == given.root
                && kept.in_general == given.in_general
                && kept.and_uncalled == given.and_uncalled
                && kept.machine == given.machine
                && kept.terminal == given.terminal
                && kept.known.is_same(given.known)
                && (kept.done.line.as_ref()).is_none_or(|line| line.as_deref() == given.line)
                && !kept.asked.is_about(&unlike[kept.disk])
                && kept.done.absent.iter().all(is_so_again)
                && kept.done.read_in.iter().all(sets_the_same)
        };
        let all = self.texts.get(&self.number(given))?;
        all.iter().rev().find(is_the_same)
    }

    /// The same out of this look, and in a copy out of the one at the disk that
    /// it is one of. What it asked is said where whoever asks for the start now
    /// has not heard of it yet.
    pub(super) fn again(
        &self,
        of_the_disk: Option<&Earlier>,
        given: Given,
        makes: &Makes,
    ) -> Option<(Arc<Done>, Option<Arc<Asked>>)> {
        if let Some(own) = self.find(given, makes, &self.unlike) {
            let last = own.last.swap(self.times, Ordering::Relaxed);
            let is_new = last < self.asked;
            return Some((
                Arc::clone(&own.done),
                is_new.then(|| Arc::clone(&own.asked)),
            ));
        }
        let other = of_the_disk?.find(given, makes, &self.unlike_the_disk)?;
        Some((Arc::clone(&other.done), Some(Arc::clone(&other.asked))))
    }

    pub(super) fn keep(&mut self, given: Given, done: Arc<Done>, asked: Arc<Asked>) {
        if self.is_full {
            return;
        }
        let mut known = given.known.clone();
        self.share(&mut known);
        let kept = Kept {
            text: given.text.to_vec(),
            root: given.root.to_vec(),
            known,
            machine: given.machine,
            in_general: given.in_general,
            and_uncalled: given.and_uncalled,
            terminal: given.terminal,
            done,
            asked,
            disk: self.now,
            last: AtomicUsize::new(self.times),
        };
        let letters = kept.letters();
        let is_full = |own: &Earlier| {
            own.commands.len() > COMMANDS_MAX || own.letters + letters > LETTERS_MAX
        };
        if is_full(self) {
            // What was of no use this time is the first to go.
            let now = self.times;
            self.keep_only(|kept| kept.last.load(Ordering::Relaxed) == now);
        }
        if is_full(self) {
            // Each time that all is read again this is gone through again.
            (self.is_dear, self.is_full) = (true, true);
            return;
        }
        self.letters += letters;
        let number = self.number(given);
        self.texts.entry(number).or_default().push(kept);
    }
}

#[cfg(test)]
mod tests {
    use super::super::Startup;
    use super::*;
    use crate::little::Little;
    use crate::rules::tests::good;

    /// All that is started, one line for each.
    fn lines(startup: &Startup) -> Vec<String> {
        let line = |one: &super::super::Started| {
            let only = one.only.as_deref().unwrap_or("each time");
            let line = String::from_utf8(one.line()).unwrap();
            format!("{line}: {only}")
        };
        startup.started.iter().map(line).collect()
    }

    /// Whatever is another one in a copy: what is read of it with what is left
    /// of the disk's reading is what somebody reads who begins anew.
    #[test]
    fn a_copy_is_read_as_if_nothing_were_known_of_it() {
        const RCS: &str = "/etc/init.d/rcS";
        let system = || {
            let little = good();
            little
                .file(
                    RCS,
                    0o755,
                    "#!/bin/sh\n/etc/init.d/makes\n/etc/init.d/asks\n/etc/init.d/reads\nlast\n",
                )
                .file(
                    "/etc/init.d/makes",
                    0o755,
                    "#!/bin/sh\n[ -e /etc/first ] || cp /x /etc/then\n",
                )
                .file(
                    "/etc/init.d/asks",
                    0o755,
                    "#!/bin/sh\nif [ -e /etc/then ]; then a; else b; fi\n",
                )
                .file(
                    "/etc/init.d/reads",
                    0o755,
                    "#!/bin/sh\n. /etc/names\nfor i in $NAMES /etc/more.d/*; do c $i; done\n",
                )
                .file("/etc/names", 0o644, "NAMES='d e'\n")
                .file("/etc/more.d/f", 0o644, "")
                .tools();
            little
        };
        type Change<'c> = &'c dyn Fn(&Little) -> &'static str;
        let changes: &[(&str, Change)] = &[
            ("nothing that is asked for", &|l| {
                l.file("/etc/other", 0o644, "x");
                "/etc/other"
            }),
            ("a file that is read in", &|l| {
                l.file("/etc/names", 0o644, "NAMES=g\n");
                "/etc/names"
            }),
            ("one more that fits", &|l| {
                l.file("/etc/more.d/h", 0o644, "");
                "/etc/more.d/h"
            }),
            ("another mode", &|l| {
                l.mode("/etc/init.d/asks", 0o644);
                "/etc/init.d/asks"
            }),
            // Then nothing is made any more, and what asks for that is sure.
            ("one that was not there", &|l| {
                l.file("/etc/first", 0o644, "");
                "/etc/first"
            }),
            ("another script", &|l| {
                l.file("/etc/init.d/makes", 0o755, "#!/bin/sh\ntrue\n");
                "/etc/init.d/makes"
            }),
            ("no script", &|l| {
                l.remove("/etc/init.d/makes");
                "/etc/init.d/makes"
            }),
        ];
        let first = lines(&Startup::read(&system().tree));
        for (what, change) in changes {
            let little = system();
            let mut earlier = Earlier::default();
            Startup::once_more(&little.tree, &[], &mut earlier);
            let mut touched = Touched::default();
            touched.add(change(&little).as_bytes().to_vec());
            little.tree.forget();
            let copy = lines(&Startup::of_a_copy(&little.tree, &[], &earlier, &touched));
            let anew = lines(&Startup::read(&little.tree));
            assert_eq!(copy, anew, "{what}");
            let is_asked_for = !what.starts_with("nothing");
            assert_eq!(copy != first, is_asked_for, "{what}: {copy:#?}");
        }
    }
}
