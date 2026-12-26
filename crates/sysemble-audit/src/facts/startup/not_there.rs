//! What scripts ask the disk for and is not there: `[ -f /etc/factory ]`.
//!
//! When the system starts it is not there either, unless something that is
//! started makes it before. So the start is read as if none of it were there,
//! and once more with what the commands make that are run then, until nothing
//! new comes of it. What a program makes without being told stands on no disk:
//! below `/run` and among what the kernel shows nobody knows what there is.

use std::collections::BTreeSet;
use std::ops::Bound;

use super::Started;
use crate::facts::start_files::{targets, Target};
use crate::look::Beside;
use crate::text::{fits, has_pattern, shown};
use crate::tree::{join, made_later, split, within, Tree};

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
}

/// What may be there all the same once the system starts.
pub(super) struct Makes<'b> {
    beside: &'b [Beside],
    pub made: Made,
}

/// What was asked for and is not there: paths, and patterns that none fits.
#[derive(Debug, Default)]
pub(super) struct Asked(pub BTreeSet<Vec<u8>>);

impl Made {
    fn and(&mut self, started: &[Started]) {
        let all = targets(started);
        for target in all.made {
            match target {
                Target::Path(path) if has_pattern(&path) => self.fitting.insert(path),
                Target::Path(path) => self.paths.insert(path),
                Target::Below(path) => self.below.insert(path),
            };
        }
        self.mounted.extend(all.mounted);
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
    pub fn and(&mut self, started: &[Started], asked: &Asked) -> bool {
        let before: Vec<&Vec<u8>> = asked.0.iter().filter(|path| !self.can_make(path)).collect();
        self.made.and(started);
        before.into_iter().any(|path| self.can_make(path))
    }

    /// Whether these commands make just that, as far as somebody asked for it.
    pub fn is_what_they_make(&self, started: &[Started], asked: &Asked) -> bool {
        let mut own = Makes::with(self.beside, Made::default());
        own.made.and(started);
        let is_the_same = |path: &Vec<u8>| own.can_make(path) == self.can_make(path);
        asked.0.iter().all(is_the_same)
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
