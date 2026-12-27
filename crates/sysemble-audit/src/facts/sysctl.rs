//! What the running kernel is told at every start: by its loader when nothing
//! else runs yet, by the files `sysctl.d` and `sysctl.conf`, and after these by
//! whatever is started: a command, a line of `tmpfiles.d`, a rule for a device,
//! the profile of `tuned`, a kept credential.

use std::collections::BTreeSet;

use super::startup::{udev, words_put_out, Started, Startup};
use super::tmpfiles::Lists;
use crate::text::{fits, shown};
use crate::tree::{join, name, tell, Tree};

const PLACES: &[&[u8]] = &[
    b"/etc/sysctl.d",
    b"/usr/local/lib/sysctl.d",
    b"/usr/lib/sysctl.d",
    b"/lib/sysctl.d",
];
/// The older place. systemd reads it only where a link in the first leads to
/// it; the others read it last.
const OLD: &[u8] = b"/etc/sysctl.conf";
const FILE_MAX: u64 = 16 * 1024 * 1024;

#[derive(Debug, Default)]
pub(crate) struct Sysctl {
    /// Key, value, and the file that says so, in their order. A key can be a
    /// pattern; one without a value is taken out of all patterns.
    lines: Vec<(String, Option<String>, String)>,
    /// What the loader says: where no file says something later.
    first: Vec<(String, String, String)>,
    /// What is said once these files were read. Nobody can see which of them
    /// comes last, so each one counts.
    later: Vec<Later>,
    /// systemd reads the files, and writes only the last of what they say of a
    /// key. Others may write each line as they come to it.
    by_systemd: bool,
    pub unseen: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct Later {
    /// Can be a pattern.
    key: String,
    /// `None` where only the running system knows it.
    value: Option<String>,
    by: String,
}

/// `net.ipv4.ip_forward` as `net/ipv4/ip_forward`. Which of the two signs comes
/// first says which one parts the names.
fn plain(key: &str) -> String {
    if key.find('/') < key.find('.') && key.contains('/') || !key.contains('.') {
        return key.to_string();
    }
    let swapped = key.chars().map(|letter| match letter {
        '.' => '/',
        '/' => '.',
        other => other,
    });
    swapped.collect()
}

/// `net/ipv4/ip_forward` as people write it.
pub(crate) fn dotted(key: &str) -> String {
    key.replace('/', ".")
}

impl Sysctl {
    pub fn read(tree: &Tree, startup: &Startup, lists: &Lists) -> Sysctl {
        let (systemd, line) = (startup.first.is_called(b"systemd"), &startup.kernel_line);
        let mut found = Sysctl {
            by_systemd: systemd,
            ..Sysctl::default()
        };
        for word in line.words() {
            // The kernel has a word of its own for this one.
            if word.text == "norandmaps" {
                let key = "kernel/randomize_va_space".to_string();
                found.first.push((key, "0".to_string(), word.by));
            }
        }
        for one in line.sysctl() {
            found.first.push((plain(&one.name), one.value, one.by));
        }
        let mut files = tree.first_of_each_name(PLACES, b".conf");
        if !systemd {
            files.push(OLD.to_vec());
        }
        for file in files {
            let Some(bytes) = tree.says(&file, FILE_MAX, &mut found.unseen) else {
                continue;
            };
            let its = lines(&bytes).into_iter();
            let its = its.map(|(key, value)| (key, value, shown(&file)));
            found.lines.extend(its);
        }
        found.once_it_runs(tree, startup, lists);
        // With this word the kernel no longer asks what it is told about them.
        let words = line.words();
        let always = words
            .iter()
            .find(|word| word.text == "sysrq_always_enabled");
        found.later.extend(always.map(|word| Later {
            key: "kernel/sysrq".to_string(),
            value: Some("1".to_string()),
            by: word.by.clone(),
        }));
        found
    }

    /// What is told after the files.
    fn once_it_runs(&mut self, tree: &Tree, startup: &Startup, lists: &Lists) {
        let later = |key: &str, value: Option<String>, by: &[u8]| Later {
            key: plain(key),
            value,
            by: shown(by),
        };
        for (by, text) in &startup.told_the_kernel {
            let its = lines(text).into_iter();
            let its = its.filter_map(|(key, value)| Some(later(&key, Some(value?), by)));
            self.later.extend(its);
        }
        for list in &startup.by_lists {
            let its = list.settings.iter();
            self.later.extend(its.map(|key| later(key, None, &list.by)));
        }
        for (path, value, by) in lists.written_to(b"/proc/sys/") {
            let (key, value) = (String::from_utf8_lossy(path), value.map(text_of));
            self.later.push(Later {
                key: key.into_owned(),
                value,
                by: by.to_string(),
            });
        }
        let at_every_start = |one: &&Started| one.as_root && one.when.on_the_way_up();
        let started = || startup.started.iter().filter(at_every_start);
        for one in started() {
            for path in &one.to {
                if let Some(key) = path.strip_prefix(b"/proc/sys/") {
                    let key = String::from_utf8_lossy(key);
                    self.later.push(Later {
                        key: with_stars(&key),
                        value: put_out(one),
                        by: shown(&one.by),
                    });
                }
            }
            self.commands_of(tree, one);
        }
        // The kernel takes nothing for no answer: `sysctl -w a=$1` in a script
        // that is given nothing.
        self.later
            .retain(|told| !told.value.as_ref().is_some_and(String::is_empty));
        // By the name it is called with too: one can be a link to another.
        let runs = |called: &[&str]| {
            let is_one = |path: &[u8]| called.iter().any(|one| one.as_bytes() == name(path));
            startup.started.iter().any(|one| {
                let first = one.words.first().map(Vec::as_slice);
                first.is_some_and(is_one) || one.program.as_deref().is_some_and(is_one)
            })
        };
        if runs(udev::CALLED) {
            for (path, bytes) in udev::rules(tree, &mut self.unseen) {
                let its = udev::for_the_kernel(&bytes).into_iter();
                self.later
                    .extend(its.map(|(key, value)| later(&key, Some(value), &path)));
            }
        }
        if runs(&["ufw-init"]) {
            self.of_the_firewall(tree);
        }
        if runs(&["tuned"]) {
            self.profile_of_tuned(tree);
        }
    }

    /// `sysctl -w a=b`, `sysctl -p file`.
    fn commands_of(&mut self, tree: &Tree, one: &Started) {
        let Some(at) = one.words.iter().position(|word| name(word) == b"sysctl") else {
            return;
        };
        let (mut reads, mut files) = (false, Vec::new());
        for (index, word) in one.words.iter().enumerate().skip(at + 1) {
            let open = one.open.get(index).is_some_and(|open| open.contains(&0));
            if let Some(file) = word.strip_prefix(b"--load=") {
                (reads, files) = (true, vec![file.to_vec()]);
            } else if word.starts_with(b"-") && !word.contains(&b'=') {
                let short = !word.starts_with(b"--") && word.iter().any(|b| b"pf".contains(b));
                reads |= short || word == b"--load";
            } else if let Some(sign) = word.iter().position(|b| *b == b'=') {
                let (key, value) = (&word[..sign], &word[sign + 1..]);
                self.later.push(Later {
                    key: with_stars(&plain(&text_of(key.trim_ascii()))),
                    value: (!open).then(|| text_of(value.trim_ascii())),
                    by: shown(&one.by),
                });
            } else {
                files.push(word.clone());
            }
        }
        if !reads {
            return;
        }
        if files.is_empty() {
            files.push(OLD.to_vec());
        }
        for file in files {
            // `sysctl -p $conf`, in the script that goes through the files.
            self.of_a_file(tree, &file);
        }
    }

    /// `ufw` has settings of its own, and says them once more when it is started
    /// and switched on.
    fn of_the_firewall(&mut self, tree: &Tree) {
        let mut told = |path: &[u8], key: &str| {
            let text = text_of(&tree.says(path, FILE_MAX, &mut self.unseen)?);
            let mut values = text
                .lines()
                .filter_map(|line| line.trim().strip_prefix(key));
            let value = values.next_back()?.strip_prefix('=')?;
            Some(value.trim_matches(['"', '\'']).to_string())
        };
        let on = told(b"/etc/ufw/ufw.conf", "ENABLED");
        let file = told(b"/etc/default/ufw", "IPT_SYSCTL");
        if on.is_some_and(|on| on.eq_ignore_ascii_case("yes")) {
            self.of_a_file(tree, file.unwrap_or_default().as_bytes());
        }
    }

    /// The settings of files that a command reads, by a pattern.
    fn of_a_file(&mut self, tree: &Tree, files: &[u8]) {
        for path in tree.glob(files, &mut self.unseen) {
            let Some(bytes) = tree.says(&path, FILE_MAX, &mut self.unseen) else {
                continue;
            };
            let its = lines(&bytes).into_iter().filter_map(|(key, value)| {
                let (value, by) = (Some(value?), shown(&path));
                Some(Later { key, value, by })
            });
            self.later.extend(its);
        }
    }

    /// The part `[sysctl]` of the profile that `tuned` was told to take, and of
    /// those that one is made from.
    fn profile_of_tuned(&mut self, tree: &Tree) {
        const PROFILES: usize = 32;
        let file = |path: &[u8], unseen: &mut Vec<String>| tree.says(path, FILE_MAX, unseen);
        let told = file(b"/etc/tuned/active_profile", &mut self.unseen).unwrap_or_default();
        let names = |text: &str| -> Vec<String> {
            let parts = text.split([' ', ',', '\t', '\n']);
            parts
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect()
        };
        let mut wanted = names(&text_of(&told));
        let mut at = 0;
        while let Some(profile) = wanted.get(at).cloned().filter(|_| at < PROFILES) {
            at += 1;
            let places = [
                "/etc/tuned/profiles",
                "/etc/tuned",
                "/usr/lib/tuned/profiles",
                "/usr/lib/tuned",
            ];
            let mut places = places
                .iter()
                .map(|place| join(&join(place.as_bytes(), profile.as_bytes()), b"tuned.conf"));
            let Some(path) = places.find(|path| tree.stat(path).is_some()) else {
                continue;
            };
            let Some(bytes) = file(&path, &mut self.unseen) else {
                continue;
            };
            let mut of_the_kernel = false;
            for (section, key, value) in parts_of(&text_of(&bytes)) {
                let Some(value) = value else {
                    of_the_kernel = section == "sysctl";
                    continue;
                };
                match (section.as_str(), key.as_str()) {
                    ("main", "include") => {
                        let new = names(&value).into_iter();
                        let new: Vec<String> = new.filter(|one| !wanted.contains(one)).collect();
                        wanted.extend(new);
                    }
                    // Any part can be one of this kind.
                    (_, "type") => of_the_kernel = value == "sysctl",
                    _ if of_the_kernel => self.later.push(Later {
                        key: plain(&key),
                        value: (!value.contains(['$', '>', '<'])).then_some(value),
                        by: shown(&path),
                    }),
                    _ => {}
                }
            }
        }
        if at >= PROFILES {
            let says = "the profile of `tuned` is made from more others than are read";
            tell(&mut self.unseen, says.to_string());
        }
    }

    /// Everything a key is set to once the system runs, and by what: without a
    /// value where only the running system knows that. Empty when nothing on
    /// the disk sets it.
    pub fn values(&self, key: &str) -> Vec<(Option<&str>, &str)> {
        let of_a_file = self.by_a_file(key).or_else(|| self.by_the_loader(key));
        let mut found: Vec<_> = of_a_file
            .into_iter()
            .map(|(value, by)| (Some(value), by))
            .collect();
        let later = self.later.iter().filter(|one| is_like(&one.key, key));
        for one in later {
            let one = (one.value.as_deref(), one.by.as_str());
            if !found.contains(&one) {
                found.push(one);
            }
        }
        found
    }

    /// What a key is set to, and by which file.
    pub fn value(&self, key: &str) -> Option<(&str, &str)> {
        let mut values = self.values(key).into_iter().rev();
        values.find_map(|(value, by)| Some((value?, by)))
    }

    /// Whether a key is set to this at some time of the start, whatever else is
    /// said of it before or after.
    pub fn once(&self, key: &str, value: &str) -> bool {
        let mut first = self.first.iter();
        first.any(|(one, says, _)| one == key && says == value)
            || self
                .values(key)
                .iter()
                .any(|(says, _)| *says == Some(value))
    }

    /// The file that sets a key to this in a line before the one that counts,
    /// where that line may be written as well.
    pub fn before(&self, key: &str, value: &str) -> Option<&str> {
        let mut lines = self.lines.iter().filter(|_| !self.by_systemd);
        let is_one = |(one, says, _): &&(String, Option<String>, String)| {
            one == key && says.as_deref() == Some(value)
        };
        lines.find(is_one).map(|(.., by)| by.as_str())
    }

    /// The same setting of single networks, for each that something names:
    /// `net/ipv4/conf/eth0/rp_filter` for `net/ipv4/conf/all/rp_filter`. One
    /// that is a pattern means all those that have no name of their own there.
    pub fn of_single_networks(&self, key: &str) -> BTreeSet<&str> {
        // `all` and `default` have rows of their own, and nothing from outside
        // comes by way of `lo`.
        const NOT_ONE: [&str; 3] = ["all", "default", "lo"];
        let parts = |key: &str| {
            let (before, behind) = key.split_once("/conf/")?;
            let (network, what) = behind.split_once('/')?;
            Some([before, network, what].map(str::to_string))
        };
        let Some([family, _, setting]) = parts(key) else {
            return BTreeSet::new();
        };
        let of_the_loader = self.first.iter().map(|(key, ..)| key);
        let of_files = self.lines.iter().filter(|line| line.1.is_some());
        let of_files = of_files.map(|(key, ..)| key);
        let told = of_the_loader.chain(of_files);
        told.chain(self.later.iter().map(|one| &one.key))
            .map(String::as_str)
            .filter(|told| {
                parts(told).is_some_and(|[its, network, what]| {
                    its == family && what == setting && !NOT_ONE.contains(&&network[..])
                })
            })
            .collect()
    }

    fn by_the_loader(&self, key: &str) -> Option<(&str, &str)> {
        let mut told = self.first.iter().rev();
        let (_, value, by) = told.find(|(one, ..)| one == key)?;
        Some((value, by))
    }

    /// One that is named counts before any pattern, and of several the last.
    fn by_a_file(&self, key: &str) -> Option<(&str, &str)> {
        let lines = || self.lines.iter().rev();
        let is_a_name = !key.contains(['*', '?', '[']);
        if let Some((_, value, by)) = lines().find(|(one, ..)| is_a_name && one == key) {
            return value.as_deref().map(|value| (value, by.as_str()));
        }
        let like = |one: &str| is_like(one, key);
        let (_, value, by) = lines().find(|(one, value, _)| value.is_some() && like(one))?;
        Some((value.as_deref()?, by))
    }
}

/// Whether a key is one of those a pattern means, part by part.
fn is_like(pattern: &str, key: &str) -> bool {
    let (mut pattern, mut key) = (pattern.split('/'), key.split('/'));
    pattern.clone().count() == key.clone().count()
        && pattern.all(|part| {
            key.next()
                .is_some_and(|k| fits(part.as_bytes(), k.as_bytes()))
        })
}

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The settings of a file: a key, and a value where it has one.
fn lines(bytes: &[u8]) -> Vec<(String, Option<String>)> {
    let mut found = Vec::new();
    for line in String::from_utf8_lossy(bytes).lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        let (key, value) = match line.split_once('=') {
            Some((key, value)) => (key.trim(), Some(value.trim().to_string())),
            None => (line, None),
        };
        let quiet = key.strip_prefix('-');
        if value.is_some() || quiet.is_some() {
            found.push((plain(quiet.unwrap_or(key)), value));
        }
    }
    found
}

/// `[part]`, and `key = value` in one: each with the name of its part; the line
/// of a part itself has neither key nor value.
fn parts_of(text: &str) -> Vec<(String, String, Option<String>)> {
    let (mut section, mut found) = (String::new(), Vec::new());
    for line in text.lines().map(str::trim) {
        let part = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'));
        if let Some(part) = part {
            section = part.trim().to_string();
            found.push((section.clone(), String::new(), None));
        } else if let Some((key, value)) = line.split_once('=') {
            if !line.starts_with(['#', ';']) {
                let value = Some(value.trim().to_string());
                found.push((section.clone(), key.trim().to_string(), value));
            }
        }
    }
    found
}

/// `net/ipv4/conf/$i/rp_filter`: any name can stand where a variable does.
fn with_stars(key: &str) -> String {
    let parts = key.split('/').filter(|part| !part.is_empty());
    let parts = parts.map(|part| if part.contains('$') { "*" } else { part });
    parts.collect::<Vec<_>>().join("/")
}

/// What `echo 0 > /proc/sys/…` writes there. What other commands put out is
/// not known.
fn put_out(one: &Started) -> Option<String> {
    let words = words_put_out(&one.words)?;
    if one.open.iter().any(|word| word.contains(&0)) {
        return None;
    }
    let words: Vec<String> = words.iter().map(|word| text_of(word)).collect();
    let all = words.join(" ");
    Some(all.trim_end_matches("\\n").trim().to_string())
}
