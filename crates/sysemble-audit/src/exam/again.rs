//! Asking one rule about a copy without reading the whole disk once more.
//!
//! In a copy everything is as on the disk but what was planted, and the only
//! hand that plants remembers where ([`Soil`](super::soil::Soil)). So what is
//! in the other files is taken from the first look, and with it what they are.
//! Nothing is ever kept from a look at a copy. What was planted, and every
//! directory on the way to it, is listed and read anew by the same code as in
//! the first look, so that what this code cannot see is not seen here either.
//!
//! Which packages there are, what starts by itself and which version a packed
//! kernel is takes long to work out, too. The first look noted every place it asked for that, there or not
//! ([`Asked`](crate::tree::Asked)); where something was planted at one of them
//! it is worked out again. All else that single files tell is read each time.

use std::collections::HashMap;
use std::sync::Arc;

use super::ground::Ground;
use crate::catalogue::Rule;
use crate::facts::accounts::Accounts;
use crate::facts::kernel::Kernels;
use crate::facts::packages::Packages;
use crate::facts::startup::Startup;
use crate::facts::{changed_at_start, contents, Facts, Slow};
use crate::look::{Kept, Look};
use crate::report::{Partition, RuleResult};
use crate::tree::{split, walk_again, Known, Touched, Tree};

pub(super) struct Again<'a> {
    look: &'a Look<'a>,
    kept: &'a Kept,
    known: Known<'a>,
    /// Directories that are the same one under several names.
    twins: Vec<Vec<&'a [u8]>>,
    /// Files that have several names: which file it is by each of them, and all
    /// that it has.
    numbers: HashMap<&'a [u8], (u64, u64)>,
    names: HashMap<(u64, u64), Vec<&'a [u8]>>,
}

impl<'a> Again<'a> {
    pub fn of(tree: &Tree, look: &'a Look<'a>, kept: &'a Kept, ground: &'a Ground) -> Again<'a> {
        let made_of_others = ground.directories.iter().filter(|one| {
            let above = ground.directory(split(&one.path).0);
            let its_own = above.is_some_and(|above| above.meta.place.0 != one.meta.place.0);
            its_own && tree.is_laid_over_others(&one.path)
        });
        let made_of_others = made_of_others.map(|one| one.path.clone()).collect();
        // They are read when somebody asks, and that must not be in a copy.
        kept.slow.packages.named_by_scripts(tree);
        let (mut numbers, mut names) = (HashMap::new(), HashMap::new());
        let all = kept.slow.walk.entries.iter();
        for entry in all.filter(|one| one.meta.links > 1 && !one.meta.is_directory()) {
            let (path, number) = (&entry.path[..], entry.meta.place);
            numbers.insert(path, number);
            names.entry(number).or_insert_with(Vec::new).push(path);
        }
        Again {
            look,
            kept,
            known: Known::of(&kept.slow.walk, made_of_others),
            twins: ground.twins(),
            numbers,
            names,
        }
    }

    /// Those of the disk that is looked at, as far as they are known.
    pub fn partitions(&self) -> &'a [Partition] {
        self.look.partitions
    }

    /// What this rule says of a copy in which nothing but this was touched.
    pub fn look(&self, copy: &Tree, touched: Touched, rule: &Rule) -> RuleResult {
        crate::rules::one(rule, &self.facts(copy, touched))
    }

    pub fn facts<'c>(&'c self, copy: &'c Tree, touched: Touched) -> Facts<'c> {
        let touched = self.with_twins(self.with_names(touched));
        let Kept {
            slow,
            hangs_on,
            faults,
            ..
        } = self.kept;
        // What the disk gave an error for is not read again.
        copy.expect_faults(faults.iter().filter(|(place, _)| !touched.has(place)));
        let lists = changed_at_start(copy);
        let (walk, from) = walk_again(copy, &self.known, &touched);
        let contents = contents::read_again(copy, &walk.entries, &from, &slow.contents);
        // Some say with a name whom a file belongs to.
        let by_name = slow.packages.names_owners() && hangs_on.accounts.is_about(&touched);
        let others = by_name
            || hangs_on.packages.is_about(&touched)
            || copy.written_later() != hangs_on.written_later;
        let packages = match others {
            true => Arc::new(Packages::read(copy, &Accounts::read(copy))),
            false => Arc::clone(&slow.packages),
        };
        let beside = self.look.beside;
        let startup = match others || hangs_on.startup.is_about(&touched) {
            true => {
                let start = Startup::of_a_copy(copy, beside, &hangs_on.start, &touched);
                Arc::new(start)
            }
            false => Arc::clone(&slow.startup),
        };
        let kernels = match others || hangs_on.kernels.is_about(&touched) {
            true => Arc::new(Kernels::read(copy)),
            false => Arc::clone(&slow.kernels),
        };
        let slow = Slow {
            walk,
            contents,
            packages,
            startup,
            kernels,
        };
        Facts::with(copy, self.look, lists, slow)
    }

    /// With every other name of a file that was touched by one of them.
    fn with_names(&self, mut touched: Touched) -> Touched {
        touched.with_all_names(|place| Some(&self.names.get(self.numbers.get(place)?)?[..]));
        touched
    }

    /// With every other name of a directory something was touched in.
    fn with_twins(&self, touched: Touched) -> Touched {
        if self.twins.is_empty() {
            return touched;
        }
        let mut all = touched.clone();
        for place in touched.iter() {
            let mut above = place;
            while above.len() > 1 {
                above = split(above).0;
                let names = self.twins.iter().find(|names| names.contains(&above));
                if let Some(names) = names {
                    for other in names.iter().filter(|name| **name != above) {
                        all.add([other, &place[above.len()..]].concat());
                    }
                    break;
                }
            }
        }
        all
    }
}
