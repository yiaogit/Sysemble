//! What an earlier reading of the start leaves for the next one.
//!
//! One start is read several times: once more with what its commands make and
//! what they write, and again in every copy that the exam makes of the disk.
//! Nearly all of its scripts do the same each time. What one does hangs on its
//! text, on what it is given and on what it asks the disk. Where all of that is
//! the same, what came of it then is taken, and nobody goes through it again.

use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;

use super::not_there::{Made, Makes};
use super::shell::{Command, Variables};
use crate::tree::{Asked, Touched};

/// No more commands than this are kept, and no more letters of scripts and
/// variables: the others are gone through each time.
const COMMANDS_MAX: usize = 200_000;
const LETTERS_MAX: usize = 64 * 1024 * 1024;

/// A text, and all that a shell is given that goes through it.
#[derive(Clone, Copy)]
pub(super) struct Given<'g> {
    pub text: &'g [u8],
    pub root: &'g [u8],
    pub known: &'g Variables,
    /// The words that the kernel is told, where it is known which these are.
    pub line: Option<&'g [u8]>,
}

/// What came of one.
#[derive(Debug, Default)]
pub(super) struct Done {
    pub commands: Vec<Arc<Command>>,
    /// These are all of them.
    pub is_whole: bool,
    /// What is known by name behind it.
    pub known: Variables,
    /// What it asked for that is not on the disk, and whether that may be there
    /// all the same.
    pub absent: BTreeMap<Vec<u8>, bool>,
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
    done: Arc<Done>,
    asked: Arc<Asked>,
    /// Which of [`Earlier::disks`] it asked.
    disk: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Earlier {
    texts: HashMap<u64, Vec<Kept>>,
    numbers: RandomState,
    commands: usize,
    letters: usize,
    /// The disk as it is, and then as it is with what is written at the start:
    /// for each of them the places at which it is something else than at first.
    disks: Vec<Touched>,
    /// What the commands make in the end.
    pub(super) made: Made,
}

impl Earlier {
    /// For a disk as it is.
    pub(super) fn new() -> Earlier {
        Earlier {
            disks: vec![Touched::default()],
            ..Earlier::default()
        }
    }

    /// From now on it is something else at these places.
    pub(super) fn on_another(&mut self, touched: Touched) {
        self.disks.push(touched);
    }

    fn number(&self, given: Given) -> u64 {
        let own = (given.text, given.root, given.known.size());
        self.numbers.hash_one(own)
    }

    /// What came of the same text, unless it asked for something that is not
    /// the same any more: what may be there by now, or a place among these. On
    /// the disk of this number, when it is one of these, all of them are.
    fn find(
        &self,
        given: Given,
        makes: &Makes,
        touched: &[&Touched],
        disk: Option<usize>,
    ) -> Option<Arc<Done>> {
        let is_the_same = |kept: &&Kept| {
            let own = &self.disks[kept.disk];
            let mut touched = touched.iter().copied().chain([own]);
            let is_so_again = |(path, may_be): (&Vec<u8>, &bool)| makes.can_make(path) == *may_be;
            kept.text == given.text
                && kept.root == given.root
                && kept.known.is_same(given.known)
                && (kept.done.line.as_ref()).is_none_or(|line| line.as_deref() == given.line)
                && (disk == Some(kept.disk) || !touched.any(|touched| kept.asked.is_about(touched)))
                && kept.done.absent.iter().all(is_so_again)
        };
        let all = self.texts.get(&self.number(given))?;
        let found = all.iter().rev().find(is_the_same);
        found.map(|kept| Arc::clone(&kept.done))
    }

    /// The same out of this look, and in a copy out of the one at the disk that
    /// it is one of: there at these places something else is.
    pub(super) fn again(
        &self,
        of_the_disk: Option<(&Earlier, &Touched)>,
        given: Given,
        makes: &Makes,
    ) -> Option<Arc<Done>> {
        let now = self.disks.last()?;
        let own = self.find(given, makes, &[now], Some(self.disks.len() - 1));
        own.or_else(|| {
            let (earlier, touched) = of_the_disk?;
            earlier.find(given, makes, &[now, touched], None)
        })
    }

    pub(super) fn keep(&mut self, given: Given, done: Arc<Done>, asked: Arc<Asked>) {
        let letters = given.text.len() + given.known.size() + done.known.size();
        let commands = self.commands + done.commands.len();
        if commands > COMMANDS_MAX || self.letters + letters > LETTERS_MAX {
            return;
        }
        (self.commands, self.letters) = (commands, self.letters + letters);
        let number = self.number(given);
        self.texts.entry(number).or_default().push(Kept {
            text: given.text.to_vec(),
            root: given.root.to_vec(),
            known: given.known.clone(),
            done,
            asked,
            disk: self.disks.len() - 1,
        });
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
            let (_, earlier) = Startup::with_what_is_left(&little.tree, &[]);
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
