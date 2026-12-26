//! Where defects are put: directories drawn at random from those a rule has to
//! look in, those that are hard to get at, and those right below the root, in
//! which most real mistakes are.

use std::collections::HashSet;

use super::draw::Draw;
use super::ground::{Directory, Ground};
use crate::tree::{join, name, within, Tree};

/// Enough to show that a rule misses at most one in twenty, with 95 %
/// confidence, when it notices all of them: 1 - 0.05^(1/59) = 0.05.
pub(super) const AT_RANDOM: usize = 59;
/// So many are planted once more by themselves, each in a copy of its own.
pub(super) const ALONE: usize = 5;
/// A directory with more entries than this is a crowded one.
const CROWDED: usize = 1000;
/// What a very long path has at least; the system takes no more than 4095
/// bytes, and the copy itself is somewhere.
#[cfg(target_os = "linux")]
const LONG: usize = 3000;
/// macOS, on which only little systems are looked at, takes 1023.
#[cfg(not(target_os = "linux"))]
const LONG: usize = 500;

/// A place for one defect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Place {
    /// The directory that was drawn, by its number on the ground.
    pub drawn: usize,
    pub path: Vec<u8>,
    pub kind: &'static str,
}

pub(super) struct Places {
    /// For one copy.
    pub many: Vec<Place>,
    /// Each for a copy of its own.
    pub alone: Vec<Place>,
    /// Those that are hard to get at once more, in other directories: where
    /// nothing can be written, the same kind of place elsewhere has to do.
    pub others: Vec<Place>,
}

pub(super) const RANDOM: &str = "in a directory drawn at random";
pub(super) const RIGHT_BELOW: &str = "in or below a directory right below the root";

/// The places for the defects of one rule in these directories.
pub(super) fn places(tree: &Tree, ground: &Ground, all: &[usize], draw: &mut Draw) -> Places {
    let mut found = Places {
        many: Vec::new(),
        alone: Vec::new(),
        others: Vec::new(),
    };
    if all.is_empty() {
        return found;
    }
    let path = |index: usize| -> &[u8] { &ground.directories[index].path };
    // Each one once, and again from the beginning when there are fewer.
    let mut ahead: Vec<usize> = Vec::new();
    for _ in 0..AT_RANDOM {
        if ahead.is_empty() {
            ahead = draw.some(all.len(), all.len());
        }
        let drawn = all[ahead.pop().unwrap_or_default()];
        found
            .many
            .push(place(drawn, path(drawn), draw.name(), RANDOM));
    }
    // In a small system every one of them, and nothing is left to chance.
    let count = if all.len() < AT_RANDOM {
        all.len()
    } else {
        ALONE
    };
    for index in draw.some(count, all.len()) {
        let drawn = all[index];
        found
            .alone
            .push(place(drawn, path(drawn), draw.name(), RANDOM));
    }
    found.many.extend(hard_ones(ground, all, draw));
    found.many.extend(below_the_root(ground, all, draw));
    found.others = hard_ones(ground, all, draw);
    // Names that are there already are left alone.
    let free = |place: &Place| tree.entry(&place.path).is_err();
    found.many.retain(free);
    found.alone.retain(free);
    found.others.retain(free);
    found
}

/// One in any of these directories.
pub(super) fn one_more(
    tree: &Tree,
    ground: &Ground,
    all: &[usize],
    draw: &mut Draw,
) -> Option<Place> {
    let drawn = *all.get(draw.below(all.len()))?;
    let place = place(drawn, &ground.directories[drawn].path, draw.name(), RANDOM);
    tree.entry(&place.path).is_err().then_some(place)
}

fn place(drawn: usize, directory: &[u8], name: impl Into<Vec<u8>>, kind: &'static str) -> Place {
    Place {
        drawn,
        path: join(directory, &name.into()),
        kind,
    }
}

fn hard_ones(ground: &Ground, all: &[usize], draw: &mut Draw) -> Vec<Place> {
    let directory = |index: usize| -> &Directory { &ground.directories[index] };
    let path = |index: usize| -> &[u8] { &directory(index).path };
    let any = |draw: &mut Draw| all[draw.below(all.len())];
    let mut hard = Vec::new();
    let deep = |index: &&usize| path(**index).iter().filter(|b| **b == b'/').count();
    if let Some(index) = all.iter().max_by_key(deep) {
        hard.push(place(
            *index,
            path(*index),
            draw.name(),
            "in the deepest directory",
        ));
    }
    let hidden = all
        .iter()
        .find(|index| name(path(**index)).starts_with(b"."));
    let (index, within) = match hidden {
        Some(index) => (*index, path(*index).to_vec()),
        None => {
            let index = any(draw);
            let new = format!(".{}", draw.name());
            (index, join(path(index), new.as_bytes()))
        }
    };
    hard.push(place(index, &within, draw.name(), "in a hidden directory"));
    let odd: &[(&[u8], &str)] = &[
        (b" x", "in a file with a space in its name"),
        (b"\nx", "in a file with a line end in its name"),
        // Only Linux takes such a name.
        #[cfg(target_os = "linux")]
        (b"\xff", "in a file whose name is no text"),
    ];
    for (end, kind) in odd {
        let index = any(draw);
        let name = [draw.name().as_bytes(), end].concat();
        hard.push(place(index, path(index), name, kind));
    }
    let index = any(draw);
    let mut long = path(index).to_vec();
    while long.len() < LONG {
        let mut part = draw.name();
        while part.len() < 150 {
            part.push('-');
            part.push_str(&draw.name());
        }
        long = join(&long, part.as_bytes());
    }
    hard.push(place(
        index,
        &long,
        draw.name(),
        "at the end of a very long path",
    ));
    let crowded = all.iter().max_by_key(|index| directory(**index).holds);
    if let Some(index) = crowded.filter(|index| directory(**index).holds >= CROWDED) {
        hard.push(place(
            *index,
            path(*index),
            draw.name(),
            "among very many others",
        ));
    }
    let of_root = ground.directory(b"/").map_or(0, |root| root.meta.place.0);
    let mut seen = HashSet::from([of_root]);
    for index in all {
        if seen.insert(directory(*index).meta.place.0) {
            let name = draw.name();
            hard.push(place(*index, path(*index), name, "on another partition"));
        }
    }
    hard
}

/// One in each directory right below the root, or in one of those below it
/// when only these count.
fn below_the_root(ground: &Ground, all: &[usize], draw: &mut Draw) -> Vec<Place> {
    let path = |index: usize| -> &[u8] { &ground.directories[index].path };
    let mut found = Vec::new();
    for top in &ground.directories {
        if top.path == b"/" || top.path[1..].contains(&b'/') {
            continue;
        }
        let inside: Vec<usize> = all
            .iter()
            .copied()
            .filter(|index| within(path(*index), &top.path))
            .collect();
        let itself = inside.iter().find(|index| path(**index) == top.path);
        let index = match (itself, inside.len()) {
            (Some(index), _) => *index,
            (None, 0) => continue,
            (None, some) => inside[draw.below(some)],
        };
        found.push(place(index, path(index), draw.name(), RIGHT_BELOW));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;
    use crate::report::Drawn;
    use crate::tree::split;

    fn drawn(little: &Little, fits: impl Fn(&Directory) -> bool) -> (Ground, Vec<usize>, Places) {
        let ground = Ground::of(&little.tree).unwrap();
        let count = 0..ground.directories.len();
        let all: Vec<usize> = count.filter(|i| fits(&ground.directories[*i])).collect();
        let drawn = Drawn {
            names: format!("{:?}", ground.digest),
            program: String::new(),
            draw: "0".to_string(),
            directories: 0,
        };
        let mut draw = Draw::of(&drawn, "a-rule");
        let places = places(&little.tree, &ground, &all, &mut draw);
        (ground, all, places)
    }

    #[test]
    fn the_same_disk_gives_the_same_places() {
        let little = Little::new();
        for number in 0..80 {
            little.dir(&format!("/usr/lib/d{number}"), 0o755);
        }
        little.dir("/usr/lib/d7/e/f/g", 0o755).dir("/opt/.x", 0o755);
        let fits =
            |one: &Directory| one.path.starts_with(b"/usr/lib/d") || one.path.starts_with(b"/opt/");
        let (_, _, first) = drawn(&little, fits);
        assert_eq!(first.many, drawn(&little, fits).2.many);
        let at_random: HashSet<&[u8]> = first.many[..AT_RANDOM]
            .iter()
            .map(|place| split(&place.path).0)
            .collect();
        assert_eq!((at_random.len(), first.alone.len()), (AT_RANDOM, ALONE));
        let kinds: HashSet<&str> = first.many.iter().map(|p| p.kind).collect();
        assert!(kinds.len() >= 6, "{kinds:?}");
        let begins = |start: &[u8]| first.many.iter().any(|p| p.path.starts_with(start));
        assert!(begins(b"/usr/lib/d7/e/f/g/") && begins(b"/opt/.x/"));
        assert!(first.many.iter().any(|p| p.path.len() > LONG));
        // One more file, and the draw is another.
        little.file("/usr/new", 0o644, "");
        assert_ne!(first.many, drawn(&little, fits).2.many);
    }

    /// `/etc` is one directory of very many, and mistakes like to be there.
    #[test]
    fn every_directory_right_below_the_root_has_one_of_its_own() {
        let little = Little::new();
        for number in 0..500 {
            little.dir(&format!("/usr/lib/d{number}"), 0o755);
        }
        for top in ["/etc", "/opt", "/srv/www/a", "/var"] {
            little.dir(top, 0o755);
        }
        let (_, _, found) = drawn(&little, |one| one.path != b"/srv" && one.path != b"/var");
        let last = &found.many[found.many.len() - 4..];
        let of: Vec<&[u8]> = last.iter().map(|p| split(&p.path).0).collect();
        assert_eq!(of[..3], [&b"/etc"[..], b"/opt", of[2]]);
        assert!(within(of[2], b"/srv/www") && of[3] == b"/usr");
    }

    #[test]
    fn a_small_system_has_each_of_its_directories_alone() {
        let little = Little::new();
        little.dir("/bin", 0o755).dir("/lib/x", 0o755);
        let (ground, all, found) = drawn(&little, |_| true);
        assert!(found.many.len() > AT_RANDOM);
        let paths: HashSet<&[u8]> = found.many.iter().map(|p| &p.path[..]).collect();
        assert_eq!(paths.len(), found.many.len());
        let alone: HashSet<usize> = found.alone.iter().map(|p| p.drawn).collect();
        assert_eq!((alone.len(), all.len()), (ground.directories.len(), 4));
        let (_, _, none) = drawn(&little, |_| false);
        assert!(none.many.is_empty() && none.alone.is_empty());
    }
}
