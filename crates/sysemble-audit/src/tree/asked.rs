//! What was asked of a tree while something was worked out from it. In a copy
//! in which none of these places was touched the same steps get the same
//! answers and come to the same end, so nobody has to take them again.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::{split, within, Touched, Tree};
use crate::text::fits;

#[derive(Debug, Clone, Default)]
pub(crate) struct Asked {
    /// Entries that were looked at or opened, whether they are there or not,
    /// and what is on the way to them.
    entries: HashSet<Vec<u8>>,
    /// Directories whose names were read, and which names count.
    listed: HashMap<Vec<u8>, HashSet<Which>>,
    /// Directories that were taken for the root of another tree.
    whole: Vec<Vec<u8>>,
    /// What was asked for parts of it.
    parts: Vec<Arc<Asked>>,
}

/// Which names of a directory count for whoever reads them. Another one that
/// comes to them changes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Which {
    /// All that end so; with nothing it is all of them.
    Ending(&'static [u8]),
    Fitting(Vec<u8>),
}

impl Which {
    fn counts(&self, name: &[u8]) -> bool {
        match self {
            Which::Ending(end) => name.ends_with(end),
            Which::Fitting(pattern) => fits(pattern, name),
        }
    }
}

impl Asked {
    /// Whether one of these places was asked for.
    pub fn is_about(&self, touched: &Touched) -> bool {
        touched.is_all() || touched.iter().any(|place| self.has(place))
    }

    fn has(&self, place: &[u8]) -> bool {
        let (directory, name) = split(place);
        let listed = self.listed.get(directory).into_iter().flatten();
        self.entries.contains(place)
            || listed.into_iter().any(|which| which.counts(name))
            || self.whole.iter().any(|root| within(place, root))
            || self.parts.iter().any(|part| part.has(place))
    }
}

impl Tree {
    /// Do something, and say what was asked for it. One in another is told by
    /// itself, and is a part of that.
    pub fn noting<T>(&self, work: impl FnOnce() -> T) -> (T, Arc<Asked>) {
        if let Ok(mut asked) = self.asked.lock() {
            asked.push(Asked::default());
        }
        self.noting.store(true, Ordering::Relaxed);
        let done = work();
        let mut all = self.asked.lock().ok();
        let asked = all.as_mut().and_then(|all| all.pop()).unwrap_or_default();
        let asked = Arc::new(asked);
        match all.as_mut().and_then(|all| all.last_mut()) {
            Some(whole) => whole.parts.push(Arc::clone(&asked)),
            None => self.noting.store(false, Ordering::Relaxed),
        }
        (done, asked)
    }

    /// What somebody noted who did the same before: nobody asks for it once more.
    pub fn also_asked(&self, asked: Arc<Asked>) {
        self.note(|whole| whole.parts.push(asked));
    }

    pub(super) fn is_noting(&self) -> bool {
        self.noting.load(Ordering::Relaxed)
    }

    fn note(&self, note: impl FnOnce(&mut Asked)) {
        if !self.is_noting() {
            return;
        }
        if let Ok(mut asked) = self.asked.lock() {
            asked.last_mut().map(note);
        }
    }

    pub(super) fn note_entry(&self, path: &[u8]) {
        self.note(|asked| {
            if !asked.entries.contains(path) {
                asked.entries.insert(path.to_vec());
            }
        });
    }

    pub(super) fn note_names(&self, real: &[u8], which: Which) {
        self.note(|asked| {
            asked.listed.entry(real.to_vec()).or_default().insert(which);
        });
    }

    /// A directory of this tree as a root of its own. What is asked of that one
    /// is not told from the rest of it.
    pub fn inner(&self, root: &[u8]) -> Tree {
        self.note(|asked| {
            if asked.whole.iter().all(|one| one != root) {
                asked.whole.push(root.to_vec());
            }
        });
        Tree::at(&self.outside(root))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    #[test]
    fn it_is_known_what_an_answer_hangs_on() {
        let little = Little::new();
        little
            .file("/etc/a", 0o644, "x")
            .link("/etc/l", "a")
            .file("/etc/d/one.list", 0o644, "x")
            .file("/srv/root/x", 0o644, "x");
        let tree = &little.tree;
        let about = |asked: &Asked, place: &str| {
            let mut touched = Touched::default();
            touched.add(place.as_bytes().to_vec());
            asked.is_about(&touched)
        };
        let (_, asked) = tree.noting(|| tree.read(b"/etc/l", 10));
        assert!(about(&asked, "/etc/a") && about(&asked, "/etc/l"));
        assert!(!about(&asked, "/etc/b") && !about(&asked, "/usr"));
        // One that is not there was asked for all the same.
        let (_, asked) = tree.noting(|| tree.stat(b"/etc/none/x"));
        assert!(about(&asked, "/etc/none") && !about(&asked, "/etc/none/x"));
        let (_, asked) = tree.noting(|| tree.list(b"/etc"));
        assert!(about(&asked, "/etc/new") && !about(&asked, "/etc/d/new"));
        let (names, asked) = tree.noting(|| tree.ending(b"/etc/d", b".list"));
        assert_eq!(names, [b"one.list"]);
        assert!(about(&asked, "/etc/d/two.list") && !about(&asked, "/etc/d/two"));
        // Of a pattern only what fits it counts, in each directory.
        let (_, asked) = tree.noting(|| tree.glob(b"/etc/d*/x-*.list", &mut Vec::new()));
        for (place, wanted) in [
            ("/etc/d2", true),
            ("/etc/new", false),
            ("/etc/d/x-1.list", true),
            ("/etc/d/two.list", false),
            ("/etc/d/.x-1.list", false),
        ] {
            assert_eq!(about(&asked, place), wanted, "{place}");
        }
        // What was asked for a part belongs to the whole, and the part has all
        // of it, also what is known by then.
        let (part, whole) = tree.noting(|| {
            tree.stat(b"/etc/a");
            tree.noting(|| tree.stat(b"/etc/d/one.list")).1
        });
        assert!(about(&part, "/etc") && about(&part, "/etc/d/one.list"));
        assert!(!about(&part, "/etc/a") && about(&whole, "/etc/a"));
        assert!(about(&whole, "/etc/d/one.list"));
        let (_, asked) = tree.noting(|| tree.inner(b"/srv/root").stat(b"/x"));
        assert!(about(&asked, "/srv/root/y/z") && !about(&asked, "/srv/other"));
        // Nothing is noted any more, and what is known is asked for again.
        tree.directory(b"/etc/d");
        let (_, asked) = tree.noting(|| tree.directory(b"/etc/d"));
        assert!(about(&asked, "/etc/d"));
        let mut all = Touched::default();
        all.add_all();
        assert!(Asked::default().is_about(&all));
    }
}
