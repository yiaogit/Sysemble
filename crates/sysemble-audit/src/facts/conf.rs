//! The settings of systemd's own programs, `networkd.conf` or `coredump.conf`:
//! one file, and after it the parts by their names. And which release they are
//! of.

use crate::text::shown;
use crate::tree::{join, Tree};

const FILE_MAX: u64 = 1024 * 1024;
/// Where they look, the first of all first.
const PLACES: [&str; 4] = ["/etc", "/usr/local/lib", "/usr/lib", "/lib"];

/// What a file sets these keys to, line by line: the key, the value, the file.
pub(crate) fn lines_of(tree: &Tree, file: &[u8], keys: &[&str]) -> Vec<(String, String, String)> {
    let bytes = tree.says(file, FILE_MAX, &mut Vec::new());
    let text = String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned();
    let pairs = text.lines().filter_map(|line| line.split_once('='));
    let pairs = pairs.map(|(key, value)| (key.trim().to_string(), value.trim().to_string()));
    let own = pairs.filter(|(key, _)| keys.contains(&&key[..]));
    own.map(|(key, value)| (key, value, shown(file))).collect()
}

/// The last value of a key of `called`, and the file that says it.
pub(crate) fn last(tree: &Tree, called: &str, key: &str) -> Option<(String, String)> {
    let whole = PLACES.map(|place| format!("{place}/systemd/{called}"));
    let mut whole = whole.iter().map(String::as_bytes);
    let whole = whole.find(|path| tree.stat(path).is_some());
    let mut files: Vec<Vec<u8>> = whole.map(<[u8]>::to_vec).into_iter().collect();
    files.extend(parts(tree, &format!("systemd/{called}.d")));
    let lines = files
        .iter()
        .flat_map(|file| lines_of(tree, file, &[key]))
        .last();
    lines.map(|(_, value, by)| (value, by))
}

/// The files that are dropped in beside another one.
fn parts(tree: &Tree, below: &str) -> Vec<Vec<u8>> {
    let places = PLACES.map(|place| format!("{place}/{below}"));
    let places = places.each_ref().map(|place| place.as_bytes());
    tree.first_of_each_name(&places, b".conf")
}

/// The files that say how `systemd-networkd` sets up a network, with what is
/// dropped in beside each. Not those that come with it: they are for containers,
/// for machines in this one, and for kinds of networks that somebody makes.
pub(crate) fn networks(tree: &Tree) -> Vec<Vec<u8>> {
    const ITS_OWN: [&str; 5] = [
        "80-6rd-",
        "80-container-",
        "80-namespace-",
        "80-vm-",
        "80-wifi-",
    ];
    let places = PLACES.map(|place| format!("{place}/systemd/network"));
    let places = places.each_ref().map(|place| place.as_bytes());
    let mut found = Vec::new();
    for file in tree.first_of_each_name(&places, b".network") {
        let called = shown(crate::tree::name(&file));
        if !ITS_OWN.iter().any(|own| called.starts_with(own)) {
            found.push(file);
            found.extend(parts(tree, &format!("systemd/network/{called}.d")));
        }
    }
    found
}

/// Its programs share a library that has the release in its name:
/// `libsystemd-shared-257.so`.
pub(crate) fn release(tree: &Tree) -> Option<u32> {
    let mut places: Vec<Vec<u8>> = ["/usr/lib/systemd", "/usr/lib64/systemd", "/lib/systemd"]
        .map(|place| place.as_bytes().to_vec())
        .to_vec();
    places.extend(tree.glob(b"/usr/lib/*/systemd", &mut Vec::new()));
    let numbers = places.iter().flat_map(|place| {
        let names = tree.ending(place, b".so").into_iter();
        names.map(|name| join(place, &name))
    });
    let mut numbers = numbers.filter_map(|path| {
        let called = shown(crate::tree::name(&path));
        let rest = called.strip_prefix("libsystemd-shared-")?;
        let digits = rest.find(|c: char| !c.is_ascii_digit())?;
        rest[..digits].parse().ok()
    });
    numbers.next()
}

/// How systemd reads a word that says yes.
pub(crate) fn is_yes(value: &str) -> bool {
    ["1", "yes", "y", "true", "t", "on"]
        .iter()
        .any(|yes| value.eq_ignore_ascii_case(yes))
}
