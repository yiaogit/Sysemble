//! The draw: which places are taken, and what is put there is called.
//!
//! It comes from four things that stand in the report, so that everybody can
//! work it out again: all names on the disk, the program that has the rules,
//! the rule, and a number somebody named after the first two were settled. The
//! seed is the SHA-256 of four lines, each with a line end: the SHA-256 of the
//! names, that of the program, the rule's name, the number that was named. The
//! n-th number is the first eight bytes, the highest first, of the SHA-256 of
//! the seed with n behind it, written the same way.
//!
//! Another program, other places: rules that were mended where they failed
//! are not asked the same again.

use std::collections::HashSet;

use sha2::{Digest, Sha256};

use crate::report::Drawn;

/// Words for the names of what is planted: nothing any rule knows. A test sees
/// to it that none of them is anywhere in the rules.
pub(super) const WORDS: &[&str] = &[
    "amber", "birch", "canal", "cedar", "clover", "copper", "coral", "cotton", "falcon", "fern",
    "garnet", "ginger", "harbor", "hazel", "heron", "indigo", "island", "ivory", "jasper",
    "juniper", "lagoon", "lantern", "lemon", "lilac", "linen", "lotus", "maple", "marble",
    "meadow", "mosaic", "nectar", "olive", "onyx", "orchid", "otter", "pebble", "pepper", "plum",
    "poppy", "quartz", "raven", "ribbon", "saffron", "sierra", "spruce", "thistle", "topaz",
    "tulip", "velvet", "violet", "walnut", "willow", "zephyr",
];

/// Chance that comes out the same every time.
pub(super) struct Draw {
    seed: [u8; 32],
    count: u64,
    named: HashSet<String>,
}

impl Draw {
    pub fn of(drawn: &Drawn, rule: &str) -> Draw {
        let lines = format!(
            "{}\n{}\n{rule}\n{}\n",
            drawn.names, drawn.program, drawn.draw
        );
        Draw {
            seed: Sha256::digest(lines.as_bytes()).into(),
            count: 0,
            named: HashSet::new(),
        }
    }

    pub fn number(&mut self) -> u64 {
        self.count += 1;
        let mut hash = Sha256::new();
        hash.update(self.seed);
        hash.update(self.count.to_be_bytes());
        let hash = hash.finalize();
        let first = hash[..8].iter();
        first.fold(0, |sum, byte| (sum << 8) | u64::from(*byte))
    }

    /// One of `0..n`. The little that is uneven does not matter here.
    pub fn below(&mut self, n: usize) -> usize {
        (self.number() % n.max(1) as u64) as usize
    }

    /// `count` different ones of `0..of`, or all of them when there are not so
    /// many, as they were drawn.
    pub fn some(&mut self, count: usize, of: usize) -> Vec<usize> {
        let mut ahead: Vec<usize> = (0..of).collect();
        let count = count.min(of);
        let one = |_| ahead.swap_remove(self.below(ahead.len()));
        (0..count).map(one).collect()
    }

    /// A name such as somebody gives to a file, a machine or an account; never
    /// the same one twice.
    pub fn name(&mut self) -> String {
        loop {
            let word = WORDS[self.below(WORDS.len())];
            let name = format!("{word}{}", 10 + self.below(9990));
            if self.named.insert(name.clone()) {
                return name;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(names: &str, program: &str, draw: &str) -> Drawn {
        Drawn {
            names: names.to_string(),
            program: program.to_string(),
            draw: draw.to_string(),
            directories: 1,
        }
    }

    #[test]
    fn everything_it_is_made_of_makes_another_one() {
        let numbers = |drawn: &Drawn, rule: &str| -> Vec<u64> {
            let mut draw = Draw::of(drawn, rule);
            (0..5).map(|_| draw.number()).collect()
        };
        let first = numbers(&drawn("a", "b", "0"), "c");
        assert_eq!(first, numbers(&drawn("a", "b", "0"), "c"));
        for other in [
            numbers(&drawn("x", "b", "0"), "c"),
            numbers(&drawn("a", "x", "0"), "c"),
            numbers(&drawn("a", "b", "1"), "c"),
            numbers(&drawn("a", "b", "0"), "x"),
        ] {
            assert_ne!(first, other);
        }
    }

    /// With other tools: `s=$(printf 'a\nb\nc\n0\n' | sha256sum)`, then the
    /// bytes of that with `\0\0\0\0\0\0\0\1` behind them.
    #[test]
    fn anybody_can_work_it_out_again() {
        let mut draw = Draw::of(&drawn("a", "b", "0"), "c");
        assert_eq!(format!("{:016x}", draw.number()), "8e1a8b1a39f305b5");
    }

    #[test]
    fn nothing_is_drawn_twice() {
        let mut draw = Draw::of(&drawn("a", "b", "0"), "c");
        let names: HashSet<String> = (0..500).map(|_| draw.name()).collect();
        assert_eq!(names.len(), 500);
        let some: HashSet<usize> = draw.some(59, 80).into_iter().collect();
        assert_eq!((some.len(), draw.some(5, 3).len()), (59, 3));
    }
}
