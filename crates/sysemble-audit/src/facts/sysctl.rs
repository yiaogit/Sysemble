//! What the running kernel is told at every start: by its loader when nothing
//! else runs yet, by the files `sysctl.d` and `sysctl.conf`, and after these by
//! whatever is started: a command, a line of `tmpfiles.d`, a rule for a device,
//! the profile of `tuned`, a kept credential.

use std::collections::BTreeSet;

use super::start_accounts::{own_word, All, Work, WORK_MAX};
use super::start_lists::each;
use super::start_names::{can_be_here, path_of};
use super::startup::shell::MARK;
use super::startup::{udev, Started, Startup};
use super::tmpfiles::Lists;
use crate::text::{fits, shown};
use crate::tree::{join, name, split, tell, Tree};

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
        self.by_commands(tree, &startup.started);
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

    /// What commands tell it that root runs at every start.
    fn by_commands(&mut self, tree: &Tree, started: &[Started]) {
        let runs = |one: &Started| {
            one.as_root && one.root.is_empty() && !one.uncalled && one.when.at_every_start()
        };
        let is_about_it = |one: &Started| {
            let mut words = one.into.iter().chain(one.with_marks()).chain(&one.went);
            words.any(|word| speaks_of_them(word) || is_for_settings(word))
        };
        let all = || started.iter().filter(|one| runs(one) && is_about_it(one));
        let texts: BTreeSet<usize> = all().map(|one| one.text).collect();
        // `find … -exec sh -c 'echo 0 >$1'` has another text in the same file.
        let files: BTreeSet<&[u8]> = all().map(|one| &one.by[..]).collect();
        let is_near = |one: &&Started| texts.contains(&one.text) || files.contains(&one.by[..]);
        let started = started.iter().filter(is_near);
        let started: Vec<Started> = started.map(named).collect();

        let mut told: Vec<(usize, Later)> = Vec::new();
        let (all, mut work) = (All::of(&started), Work::of(WORK_MAX, tree));
        for (index, one) in started.iter().enumerate() {
            // What is in a file by then that it reads.
            let _ = work.command(one, &all, index);
            if !runs(one) {
                continue;
            }
            let mut its = Vec::new();
            let mut is_known = true;
            for (path, text) in put_somewhere(one, &all, index, &work) {
                let path = path_of(path, one.went.as_deref()).unwrap_or(path.clone());
                // `{}` stands for what `find` found.
                let is_open = path.starts_with(&[MARK]) || name(&path) == b"{}";
                let here = if is_open { can_be_here(&path) } else { None };
                let path = here.unwrap_or(&path);
                match path.strip_prefix(b"/proc/sys/") {
                    Some(key) => its.push(Later {
                        key: with_stars(&text_of(&with_a_star(key))),
                        value: text
                            .filter(|text| !text.contains(&MARK))
                            .map(|text| text_of(text.trim_ascii())),
                        by: shown(&one.by),
                    }),
                    None => is_known &= !(is_open && is_one_of_them(path, one, &started)),
                }
            }
            is_known &= self.command(tree, (&started, &all, index, &work), &mut its);
            // What a script takes from the files that are read here already is known.
            let reads_them = |other: &Started| {
                let words = other.with_marks().iter().chain(&other.of_file);
                let mut words = words.map(|word| String::from_utf8_lossy(word));
                other.text == one.text
                    && words
                        .any(|word| word.contains("/sysctl.d") || word.contains("/etc/sysctl.conf"))
            };
            if !is_known && !started.iter().any(reads_them) {
                let says = format!(
                    "`{}` tells the kernel something that is not known here: `{}`",
                    shown(&one.by),
                    shown(&one.line())
                );
                tell(&mut self.unseen, says);
            }
            told.extend(its.into_iter().map(|one| (index, one)));
        }

        // Of what one script says of a setting the last counts, where it says that
        // each time. What one command says it says all at once.
        let is_over = |(at, (index, one)): (usize, &(usize, Later))| {
            told[at + 1..].iter().any(|(other, by)| {
                let (first, second) = (&started[*index], &started[*other]);
                let is_next = first.text == second.text && second.only.is_none();
                (index == other || is_next) && is_like(&by.key, &one.key)
            })
        };
        let stay = told.iter().enumerate().map(|one| !is_over(one));
        let stay: Vec<bool> = stay.collect();
        let last = told.into_iter().zip(stay).filter(|(_, stays)| *stays);
        self.later.extend(last.map(|((_, one), _)| one));
    }

    /// `sysctl -w a=b`, `sysctl -p file`: what it says, and whether all of that is
    /// known.
    fn command(
        &mut self,
        tree: &Tree,
        (started, all, index, work): (&[Started], &All, usize, &Work),
        its: &mut Vec<Later>,
    ) -> bool {
        let one = &started[index];
        let words = one.with_marks();
        let own = own_word(words, is_for_settings);
        let Some(at) = own.filter(|at| is_for_settings(&words[*at])) else {
            return true;
        };
        // systemd's reads the files that it is told, and nothing else of them.
        let by_systemd = name(&words[at]) == b"systemd-sysctl";
        let (mut reads, mut writes, mut files) = (by_systemd, false, Vec::new());
        // `while read x; do sysctl -w "$x"; done < list`
        let words = words[at + 1..].iter().flat_map(|word| {
            let each = word
                .contains(&MARK)
                .then(|| each(word, started, all, index, work));
            each.flatten().unwrap_or_else(|| vec![word.clone()])
        });
        let mut is_known = true;
        for word in &words.collect::<Vec<_>>() {
            let sign = word.iter().position(|b| *b == b'=');
            if let Some(file) = word.strip_prefix(b"--load=") {
                reads = true;
                files.push(file.to_vec());
            } else if word.starts_with(b"--") {
                (reads, writes) = (reads || word == b"--load", writes || word == b"--write");
            } else if let (Some(letters), None) = (word.strip_prefix(b"-"), sign) {
                if letters.is_empty() {
                    files.push(word.clone());
                }
                writes |= letters.contains(&b'w');
                if let Some(at) = letters.iter().position(|b| b"pf".contains(b)) {
                    reads = true;
                    // `-p/etc/more.conf`
                    let file = &letters[at + 1..];
                    files.extend(file.contains(&b'/').then(|| file.to_vec()));
                }
            } else if let Some(sign) = sign {
                let (key, value) = (&word[..sign], &word[sign + 1..]);
                let key = with_a_star(key.trim_ascii());
                is_known &= key.is_empty() || key.iter().any(|b| *b != b'*');
                its.push(Later {
                    key: plain(&text_of(&key)),
                    value: (!value.contains(&MARK)).then(|| text_of(value.trim_ascii())),
                    by: shown(&one.by),
                });
            } else {
                files.push(word.clone());
            }
        }
        if reads && files.is_empty() && !by_systemd {
            files.push(OLD.to_vec());
        }
        for file in files {
            is_known &= match &file[..] {
                b"-" | b"/dev/stdin" if reads => {
                    let text = work.input(all, index, 0);
                    let text = text.filter(|text| !text.contains(&MARK));
                    let said = text.iter().flat_map(|text| lines(text));
                    its.extend(said.filter_map(|(key, value)| {
                        let by = shown(&one.by);
                        Some(Later {
                            value: Some(value?),
                            key,
                            by,
                        })
                    }));
                    text.is_some()
                }
                own if by_systemd && !own.contains(&b'/') && !own.contains(&MARK) => {
                    let mut places = PLACES.iter().map(|place| join(place, own));
                    let there = places.find(|path| tree.stat(path).is_some());
                    its.extend(there.map_or_else(Vec::new, |path| self.of_a_file(tree, &path)));
                    true
                }
                _ if reads => match self.of_files(tree, &file, one) {
                    Some(found) => {
                        its.extend(found);
                        true
                    }
                    None => false,
                },
                // Without a sign it is a question.
                word => !writes || !word.contains(&MARK),
            };
        }
        is_known
    }

    /// The files that a command is told to read: `/etc/sysctl-$(uname -r).conf`
    /// is one of those that fit. `None` where nobody can tell which they are.
    fn of_files(&mut self, tree: &Tree, file: &[u8], one: &Started) -> Option<Vec<Later>> {
        let path = path_of(file, one.went.as_deref());
        let path = match (&path, file.starts_with(&[MARK])) {
            // `$ROOT/etc/sysctl.conf`
            (Some(path), true) => can_be_here(path),
            (path, _) => path.as_deref(),
        };
        // `/etc/$x` is any file there, and `/etc/more.d/$x` one of these.
        let is_named = |path: &Vec<u8>| {
            let (above, own) = split(path);
            above.ends_with(b".d") || own.iter().any(|b| *b != b'*')
        };
        let path = path.map(with_a_star).filter(is_named)?;
        Some(self.of_a_file(tree, &path))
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
            let its = self.of_a_file(tree, file.unwrap_or_default().as_bytes());
            self.later.extend(its);
        }
    }

    /// The settings of files that a command reads, by a pattern.
    fn of_a_file(&mut self, tree: &Tree, files: &[u8]) -> Vec<Later> {
        let mut found = Vec::new();
        for path in tree.glob(files, &mut self.unseen) {
            let Some(bytes) = tree.says(&path, FILE_MAX, &mut self.unseen) else {
                continue;
            };
            let its = lines(&bytes).into_iter().filter_map(|(key, value)| {
                let (value, by) = (Some(value?), shown(&path));
                Some(Later { key, value, by })
            });
            found.extend(its);
        }
        found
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

    /// Where a setting of one's own belongs. A system without the directory may
    /// not read it at all.
    pub fn place(&self, tree: &Tree) -> &'static str {
        let is_there = |place: &[u8]| tree.stat(place).is_some();
        match self.by_systemd || is_there(b"/etc/sysctl.d") || !is_there(OLD) {
            true => "/etc/sysctl.d",
            false => "/etc/sysctl.conf",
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
            // What is said last stands last, though it was said before.
            let one = (one.value.as_deref(), one.by.as_str());
            found.retain(|other| *other != one);
            found.push(one);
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

/// `net/ipv4/conf/$i/rp_filter`: with `*` for each part that only the running
/// system knows.
fn with_a_star(word: &[u8]) -> Vec<u8> {
    let parts = word.split(|b| *b == MARK).enumerate();
    let parts = parts.map(|(index, part)| if index % 2 == 1 { &b"*"[..] } else { part });
    parts.collect::<Vec<_>>().concat()
}

/// `net/ipv4/conf/$i/rp_filter`: any name can stand where a variable does.
fn with_stars(key: &str) -> String {
    let parts = key.split('/').filter(|part| !part.is_empty());
    let parts = parts.map(|part| if part.contains('$') { "*" } else { part });
    parts.collect::<Vec<_>>().join("/")
}

fn speaks_of_them(word: &[u8]) -> bool {
    const PLACE: &[u8] = b"/proc/sys";
    word.windows(PLACE.len()).any(|part| part == PLACE)
}

fn is_for_settings(word: &[u8]) -> bool {
    [&b"sysctl"[..], b"systemd-sysctl"].contains(&name(word))
}

/// The files that a command writes to, with marks, and what it puts there.
fn put_somewhere<'s>(
    one: &'s Started,
    all: &All,
    index: usize,
    work: &Work,
) -> Vec<(&'s Vec<u8>, Option<Vec<u8>>)> {
    let its = one.into.iter().zip(&one.goes);
    let mut found: Vec<_> = its
        .map(|(path, goes)| {
            let text = goes.is_out.then(|| work.output(all, index, 0));
            (path, text.flatten())
        })
        .collect();
    let words = one.with_marks();
    let is_one = |word: &[u8]| [&b"tee"[..], b"cp", b"mv", b"install"].contains(&name(word));
    let own = own_word(words, is_one).filter(|at| is_one(&words[*at]) && !one.is_not_there);
    let Some(own) = own else {
        return found;
    };
    let plain = words[own + 1..]
        .iter()
        .filter(|word| !word.starts_with(b"-"));
    let plain: Vec<&Vec<u8>> = plain.collect();
    match (name(&words[own]), &plain[..]) {
        (b"tee", all_of_them) => {
            let text = work.input(all, index, 0);
            found.extend(all_of_them.iter().map(|path| (*path, text.clone())));
        }
        (_, [from, to]) => {
            let from = path_of(from, one.went.as_deref());
            let text = from.and_then(|from| work.content(&from)).flatten();
            found.push((to, text));
        }
        _ => {}
    }
    found
}

/// Whether a file of which nothing is known is a setting all the same: a script
/// goes through what it found there.
fn is_one_of_them(path: &[u8], one: &Started, started: &[Started]) -> bool {
    let only = one.only.as_deref().unwrap_or_default();
    if speaks_of_them(path) || speaks_of_them(only.as_bytes()) {
        return true;
    }
    // `find /proc/sys … | while read x`, `find /proc/sys … -exec sh -c … {}`
    let called = text_of(path.split(|b| *b == MARK).nth(1).unwrap_or_default());
    let called = called.trim_matches(['$', '{', '}']);
    let is_read = only.split('`').any(|asked| {
        let mut words = asked.split_whitespace();
        words.next() == Some("read") && words.any(|word| word == called)
    });
    let is_given = name(path) == b"{}";
    let looks = |other: &Started| {
        let first = other.words.first().map_or(&b""[..], |word| name(word));
        (other.text == one.text || other.by == one.by)
            && [&b"find"[..], b"ls", b"grep"].contains(&first)
            && other.words.iter().any(|word| speaks_of_them(word))
    };
    (is_read || is_given) && started.iter().any(looks)
}

/// The command with the names of the settings where a script only says how it
/// looks for them: `for x in $(find /proc/sys …); do echo 0 >$x; done`
fn named(one: &Started) -> Started {
    let only = one.only.as_deref().unwrap_or_default();
    let list = || {
        let mut parts = only.split('`');
        parts.find(|part| speaks_of_them(part.as_bytes()))
    };
    let asked = |path: &Vec<u8>| -> Option<Vec<String>> {
        let rest = path.strip_prefix(&[MARK])?;
        let end = rest.iter().position(|b| *b == MARK)?;
        let question = match speaks_of_them(&rest[..end]) {
            true => text_of(&rest[..end]),
            false => list()?.to_string(),
        };
        asked_for(&question, &rest[end + 1..])
    };
    let is_asked = |path: &Vec<u8>| asked(path).is_some();
    if !one.into.iter().chain(one.with_marks()).any(is_asked) {
        return one.clone();
    }
    let all = |path: &Vec<u8>| match asked(path) {
        Some(keys) => keys
            .iter()
            .map(|key| [b"/proc/sys/", key.as_bytes()].concat())
            .collect(),
        None => vec![path.clone()],
    };
    one.changed(|command| {
        let into = command.into.iter().map(all).zip(&command.goes);
        let into = into.flat_map(|(paths, goes)| paths.into_iter().map(move |path| (path, *goes)));
        (command.into, command.goes) = into.collect::<Vec<_>>().into_iter().unzip();
        let open = command.open.iter().map(all).zip(&command.is_one);
        let open =
            open.flat_map(|(words, is_one)| words.into_iter().map(move |one| (one, *is_one)));
        (command.open, command.is_one) = open.collect::<Vec<_>>().into_iter().unzip();
    })
}

/// The settings that a script looks for before it goes through them:
/// `$(find /proc/sys/net -name rp_filter)`, `$(ls -d /proc/sys/net/ipv4/conf/*)`
/// with more behind it. As patterns, which stand for a part each.
fn asked_for(question: &str, behind: &[u8]) -> Option<Vec<String>> {
    const DEEP: usize = 4;
    let question = question.trim_matches(['$', '(', ')', '`']);
    let words = question.split_whitespace();
    let words: Vec<&str> = words.map(|word| word.trim_matches(['"', '\''])).collect();
    let (first, rest) = words.split_first()?;
    let below = |word: &&&str| word.starts_with("/proc/sys/");
    let mut found: Vec<String> = Vec::new();
    match name(first.as_bytes()) {
        b"find" => {
            let at = rest.iter().position(|word| *word == "-name")?;
            let called = rest.get(at + 1)?;
            for place in rest[..at].iter().filter(below) {
                let place = place.trim_end_matches('/');
                found
                    .extend((0..DEEP).map(|deep| format!("{place}{}/{called}", "/*".repeat(deep))));
            }
        }
        b"ls" | b"echo" => found.extend(rest.iter().filter(below).map(|word| word.to_string())),
        _ => return None,
    }
    let behind = text_of(&with_a_star(behind));
    let keys = found
        .iter()
        .filter_map(|path| path.strip_prefix("/proc/sys/"));
    let keys: Vec<String> = keys
        .map(|key| with_stars(&format!("{key}{behind}")))
        .collect();
    (!keys.is_empty()).then_some(keys)
}
