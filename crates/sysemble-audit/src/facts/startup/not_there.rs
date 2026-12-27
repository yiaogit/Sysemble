//! What scripts ask the disk for and is not there: `[ -f /etc/factory ]`.
//!
//! When the system starts it is not there either, unless something that is
//! started makes it before. So the start is read as if none of it were there,
//! and once more with what the commands make that are run then, until nothing
//! new comes of it. What a program makes without being told stands on no disk:
//! below `/run` and among what the kernel shows nobody knows what there is.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use super::made::What;
use super::shell::only_sets;
use super::Started;
use crate::facts::start_files::{has_a_name, targets, written, Target};
use crate::look::Beside;
use crate::text::{fits, has_pattern, shown};
use crate::tree::{join, made_later, name, split, within, Tree};

/// The names on a partition, some directories deep.
#[derive(Debug, Default)]
pub(crate) struct Names {
    all: BTreeSet<Vec<u8>>,
    /// There are more.
    and_more: bool,
}

impl Names {
    pub fn read(tree: &Tree) -> Names {
        const DEEP: usize = 4;
        const MOST: usize = 20_000;
        let mut names = Names::default();
        let mut ahead = vec![(b"/".to_vec(), 0)];
        while let Some((directory, deep)) = ahead.pop() {
            if names.all.len() > MOST || deep > DEEP {
                names.and_more = true;
                continue;
            }
            for name in tree.list(&directory) {
                let path = join(&directory, &name);
                if tree.entry(&path).is_ok_and(|meta| meta.is_directory()) {
                    ahead.push((path.clone(), deep + 1));
                }
                names.all.insert(path);
            }
        }
        names
    }

    fn can_have(&self, path: &[u8]) -> bool {
        self.and_more || self.all.contains(path)
    }
}

/// What commands make that are run when the system starts.
#[derive(Debug, Clone, Default)]
pub(crate) struct Made {
    paths: BTreeSet<Vec<u8>>,
    /// Those with a star in them, for what is not known.
    fitting: BTreeSet<Vec<u8>>,
    /// Whatever is below these.
    below: BTreeSet<Vec<u8>>,
    /// Places where they mount something that is not known here.
    mounted: BTreeSet<Vec<u8>>,
    /// More is made than was followed.
    pub any: bool,
    /// The names of variables that systemd gives each service from then on:
    /// `systemctl set-environment x=1`.
    pub given: BTreeSet<Vec<u8>>,
    /// Files that a script reads in and that these commands write: the variables
    /// that each sets, or nothing where that is not all that it does or nobody
    /// knows.
    pub sets: BTreeMap<Vec<u8>, Option<Sets>>,
}

/// Variables that get some value, and whether that is exported.
pub(crate) type Sets = BTreeSet<(Vec<u8>, bool)>;

/// What may be there all the same once the system starts.
pub(super) struct Makes<'b> {
    beside: &'b [Beside],
    pub made: Made,
}

/// What was asked for and is not there: paths, and patterns that none fits.
/// Those of the second kind are read in.
#[derive(Debug, Default)]
pub(super) struct Asked(pub BTreeSet<Vec<u8>>, pub BTreeSet<Vec<u8>>);

impl Made {
    pub fn with(sets: BTreeMap<Vec<u8>, Option<Sets>>) -> Made {
        Made {
            sets,
            ..Made::default()
        }
    }

    /// What stands in the files that are asked for to be read in.
    pub(super) fn read_in(&mut self, tree: &Tree, started: &[Started], asked: &Asked) {
        if asked.1.is_empty() {
            return;
        }
        for one in written(tree, started, |path| asked.1.contains(path)) {
            let sets = match &one.what {
                Some(What::Text(text)) => only_sets(text),
                _ => None,
            };
            match self.sets.entry(one.path) {
                Entry::Vacant(entry) => _ = entry.insert(sets),
                Entry::Occupied(mut entry) => {
                    let both = entry.get_mut().take().zip(sets);
                    entry.insert(both.map(|(own, more)| &own | &more));
                }
            }
        }
    }

    fn and(&mut self, started: &[Started]) {
        let all = targets(started);
        for target in all.made {
            match target {
                // `touch "$1"` makes something, and nobody knows what: that it is
                // just what another script asks for is no doubt to be had.
                Target::Path(path) if !has_a_name(&path) => continue,
                Target::Path(path) if has_pattern(&path) => self.fitting.insert(path),
                Target::Path(path) => self.paths.insert(path),
                Target::Below(path) => self.below.insert(path),
            };
        }
        self.mounted.extend(all.mounted);
        self.given.extend(started.iter().flat_map(given_to_all));
    }

    fn has(&self, path: &[u8]) -> bool {
        let is_one = match path.iter().position(|b| b"*?[".contains(b)) {
            Some(sign) => {
                // All that begin like it stand together.
                let begin = &path[..sign];
                let from = (Bound::Included(begin), Bound::Unbounded);
                let fits = |all: &BTreeSet<Vec<u8>>| {
                    let all = all.range::<[u8], _>(from);
                    let mut all = all.take_while(|own| own.starts_with(begin));
                    all.any(|own| fits(path, own))
                };
                fits(&self.paths) || fits(&self.below) || fits(&self.fitting)
            }
            None => self.paths.contains(path) || self.fitting.iter().any(|own| fits(own, path)),
        };
        is_one || self.is_below(path)
    }

    fn is_below(&self, path: &[u8]) -> bool {
        let mut at = path;
        loop {
            if self.below.contains(at) {
                return true;
            }
            if at.len() < 2 {
                return false;
            }
            at = split(at).0;
        }
    }
}

/// `systemctl set-environment x=1`, `systemctl import-environment x`
fn given_to_all(one: &Started) -> Vec<Vec<u8>> {
    let is_it = |word: &Vec<u8>| name(word) == b"systemctl";
    let words = one.words.iter().skip_while(|word| !is_it(word)).skip(1);
    let is_of_a_user = words.clone().any(|word| word == b"--user");
    let sets = |word: &&Vec<u8>| word.ends_with(b"-environment") && !word.starts_with(b"un");
    let words = words.filter(|word| !word.starts_with(b"-") && !is_of_a_user);
    let mut words = words.skip_while(|word| !sets(word));
    // `import-environment` without a name takes all that there are.
    words.next();
    let name = |word: &Vec<u8>| word.split(|b| *b == b'=').next().unwrap_or(word).to_vec();
    words.map(name).collect()
}

impl<'b> Makes<'b> {
    pub fn with(beside: &'b [Beside], made: Made) -> Makes<'b> {
        Makes { beside, made }
    }

    /// Whether only the running system knows what is below this.
    pub fn is_open(path: &[u8]) -> bool {
        made_later(path) && !within(path, b"/tmp")
    }

    /// Whether a file that is not on the disk may be there by then.
    pub fn can_make(&self, path: &[u8]) -> bool {
        let is_beside = |place: &Vec<u8>| {
            let below = path.strip_prefix(&place[..]);
            let below = below.filter(|below| below.starts_with(b"/"));
            below.is_some_and(|below| self.beside.iter().any(|one| one.names.can_have(below)))
        };
        self.made.any || self.made.has(path) || self.made.mounted.iter().any(is_beside)
    }

    /// Take what these commands make, too. Whether something that was asked for
    /// is among it that was not before.
    pub fn and(&mut self, tree: &Tree, started: &[Started], asked: &Asked) -> bool {
        let before: Vec<&Vec<u8>> = asked.0.iter().filter(|path| !self.can_make(path)).collect();
        let (given, sets) = (self.made.given.len(), self.made.sets.clone());
        self.made.and(started);
        self.made.read_in(tree, started, asked);
        given < self.made.given.len()
            || sets != self.made.sets
            || before.into_iter().any(|path| self.can_make(path))
    }

    /// The variables that a file sets which is written by these commands, where
    /// that is all that it does.
    pub fn sets(&self, path: &[u8]) -> Option<&Sets> {
        self.made.sets.get(path)?.as_ref()
    }

    /// Whether these commands make just that, as far as somebody asked for it.
    pub fn is_what_they_make(&self, tree: &Tree, started: &[Started], asked: &Asked) -> bool {
        let mut own = Makes::with(self.beside, Made::default());
        own.made.and(started);
        own.made.read_in(tree, started, asked);
        let is_the_same = |path: &Vec<u8>| own.can_make(path) == self.can_make(path);
        own.made.given == self.made.given
            && asked.0.iter().all(is_the_same)
            && asked.1.iter().all(|path| own.sets(path) == self.sets(path))
    }

    /// What was taken not to be there although something is mounted over it
    /// that nobody looked at.
    pub fn not_looked_at(&self, asked: &Asked) -> Vec<String> {
        if !self.beside.is_empty() {
            return Vec::new();
        }
        let below = |path: &&Vec<u8>| self.made.mounted.iter().any(|place| within(path, place));
        let says = |path: &Vec<u8>| {
            format!(
                "a script asks for `{}` where it mounts something that was not looked at: that was \
                 taken not to be there",
                shown(path)
            )
        };
        asked.0.iter().filter(below).map(says).collect()
    }
}
