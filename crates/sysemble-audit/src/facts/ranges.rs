//! Numbers that somebody may use besides his own: the lines of `/etc/subuid`
//! and `/etc/subgid`, read the way `newuidmap` and `newgidmap` read them. They
//! are for the accounts inside of a container. A range with 0 in it has the real
//! root in it, so that is the only number asked for here.

use std::collections::BTreeSet;

use super::accounts::{switch, FILE_MAX};
use crate::text::shown;
use crate::tree::Tree;

/// Somebody who is given the number 0.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct WithZero {
    /// The name of an account, or its number.
    pub owner: String,
    /// 0 stands there for how many they are. The programs counted one back from
    /// that and came to every number, up to 4.20 of shadow; and the `useradd` of
    /// its 4.9 wrote such lines by itself.
    pub all: bool,
}

/// Everybody whom a file gives a range that begins with 0.
pub(crate) fn with_zero(tree: &Tree, file: &str, unseen: &mut Vec<String>) -> Vec<WithZero> {
    let bytes = tree.says(file.as_bytes(), FILE_MAX, unseen);
    let (mut found, mut seen) = (Vec::new(), BTreeSet::new());
    for line in bytes.unwrap_or_default().split(|b| *b == b'\n') {
        // What stands behind the third field nobody reads.
        let mut fields = line.split(|b| *b == b':');
        let (Some(owner), Some(first), Some(count)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (Some(true), Some(none)) = (is_zero(first), is_zero(count)) else {
            continue;
        };
        if !owner.is_empty() && seen.insert(owner.to_vec()) {
            let owner = shown(owner);
            found.push(WithZero { owner, all: none });
        }
    }
    found
}

/// Whether a number is 0, in all the ways C lets one write it: ` +0`, `00`,
/// `0x0`. `None` for what is no number.
fn is_zero(field: &[u8]) -> Option<bool> {
    let digits = field.trim_ascii_start();
    let signed = digits.strip_prefix(b"+").or(digits.strip_prefix(b"-"));
    let digits = signed.unwrap_or(digits);
    let hex = digits.strip_prefix(b"0x").or(digits.strip_prefix(b"0X"));
    let digits = hex.unwrap_or(digits);
    let fits = |digit: &u8| digit.is_ascii_digit() || hex.is_some() && digit.is_ascii_hexdigit();
    let is_one = !digits.is_empty() && digits.iter().all(fits);
    is_one.then(|| digits.iter().all(|digit| *digit == b'0'))
}

/// Who has the ranges when it is not these files: `subid: sss` in the settings
/// of the C library, which has the programs ask the library `libsubid_sss.so`.
pub(crate) fn asked_from(tree: &Tree) -> Option<String> {
    let text = tree
        .read(switch(tree).as_bytes(), FILE_MAX)
        .there()?
        .clone();
    let text = String::from_utf8_lossy(&text).into_owned();
    let mut sources = text.lines().filter_map(|line| {
        let (what, sources) = line.split_once(':')?;
        let source = sources.split_whitespace().next()?;
        what.eq_ignore_ascii_case("subid").then_some(source)
    });
    let source = sources.next().filter(|source| *source != "files");
    source.map(|source| shown(source.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    /// Each of these was tried with the programs themselves.
    #[test]
    fn a_range_is_read_like_the_programs_read_it() {
        let given = |line: &str| {
            let little = Little::new();
            little.file("/etc/subuid", 0o644, format!("{line}\n"));
            let found = with_zero(&little.tree, "/etc/subuid", &mut Vec::new());
            found.into_iter().next().map(|one| (one.owner, one.all))
        };
        for (line, all) in [
            ("ann:0:65536", false),
            ("ann:00:1", false),
            ("ann:0x0:0x10", false),
            ("ann: 0:1", false),
            ("ann:+0:1", false),
            ("ann:-0:1", false),
            ("ann:0:65536:more", false),
            ("ann:0:0", true),
        ] {
            assert_eq!(given(line), Some(("ann".to_string(), all)), "{line}");
        }
        for line in [
            "",
            "ann:100000:65536",
            "ann:5:0",
            "ann:0",
            "ann::1",
            "ann:0:",
            "ann:0:1 ",
            "ann:0x:1",
            "ann:0:1x",
            ":0:1",
        ] {
            assert_eq!(given(line), None, "{line}");
        }
    }
}
