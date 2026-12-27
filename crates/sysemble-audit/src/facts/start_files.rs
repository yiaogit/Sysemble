//! Files that a command of the start puts where something is started by them:
//! written out of a script, copied, moved, linked, fetched or changed in place.

use std::collections::{BTreeSet, HashMap};

use super::mounts;
use super::start_accounts::{is_known, own_word, All, Edits, Work};
use super::start_accounts::{COMMAND, WORK_MAX};
use super::start_names::{can_be_here, is_harmless, path_of};
use super::startup::made::{What, Written};
use super::startup::shell::{unmarked, At, MARK};
use super::startup::Started;
use super::unpackers::{fills, Fills};
use crate::text::{fits, has_pattern};
use crate::tree::{join, made_later, name, split, within, Tree};

/// Those that are followed.
const PROGRAMS: &[&str] = &[
    "tee", "cp", "mv", "install", "ln", "rsync", "sed", "crontab", "tar", "cpio", "mkdir",
];
/// Those that put something there of which nothing is known here, with the
/// options behind which its place stands; without one it is any word.
const OTHERS: &[(&str, &[&str])] = &[
    (
        "wget",
        &["-O", "--output-document", "-P", "--directory-prefix"],
    ),
    ("curl", &["-o", "--output", "--output-dir"]),
    ("dd", &["of"]),
    ("unzip", &["-d"]),
    ("unsquashfs", &["-d", "-dest"]),
    ("patch", &["-d", "--directory", "-o"]),
    ("tftp", &["-l"]),
    ("scp", &[]),
    ("ed", &[]),
    ("ex", &[]),
    ("sponge", &[]),
    ("truncate", &[]),
];
/// Directories in directories.
const DEEP: usize = 16;
/// Names a file can have of which only the running system knows the name, for
/// places that take only some.
const ANY_NAMES: &[&str] = &[
    "x",
    "x.conf",
    "x.service",
    "x.rules",
    "S50x",
    "x.start",
    "x.sh",
];

fn puts(word: &[u8]) -> bool {
    let is = |own: &&str| own.as_bytes() == name(word);
    PROGRAMS.iter().any(is) || OTHERS.iter().map(|(own, _)| own).any(is)
}

/// What commands put into the places that somebody asks for: each thing a file
/// can be when its command has run.
pub(super) fn written(
    tree: &Tree,
    started: &[Started],
    wanted: impl Fn(&[u8]) -> bool,
) -> Vec<Written> {
    let runs = |one: &Started| one.root.is_empty() && !one.uncalled;
    let can = |one: &Started| {
        runs(one) && (!one.to.is_empty() || one.words.iter().any(|word| puts(word)))
    };
    if !started.iter().any(can) {
        return Vec::new();
    }
    let all = All::of(started);
    let mut found: Vec<Written> = Vec::new();
    let mut last: HashMap<(Vec<u8>, &Vec<u8>), usize> = HashMap::new();
    let mut puts = Puts {
        work: Work::of(WORK_MAX, tree),
        tree,
        wanted: &wanted,
        made: BTreeSet::new(),
        found: Vec::new(),
    };
    for (index, one) in started.iter().enumerate().filter(|(_, one)| runs(one)) {
        let _ = puts.work.command(one, &all, index);
        puts.of(one, &all, index, one.went.as_deref());
        let left = puts.work.spend(COMMAND);
        for (path, what, behind) in std::mem::take(&mut puts.found) {
            let new = Written {
                by: one.by.clone(),
                when: one.when,
                what: what.filter(|_| left),
                path,
            };
            // What is put behind it has the text before it in it.
            let key = (new.path.clone(), &one.by);
            match last.get(&key).filter(|_| behind) {
                Some(at) => found[*at] = new,
                None => {
                    last.insert(key, found.len());
                    found.push(new);
                }
            }
        }
    }
    found
}

/// Something that a command makes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Target {
    /// This, with a star for what is not known of it.
    Path(Vec<u8>),
    /// Whatever is below it.
    Below(Vec<u8>),
}

#[derive(Debug, Default)]
pub(super) struct Targets {
    pub made: Vec<Target>,
    /// Places where something is mounted of which only the running system knows
    /// what it is.
    pub mounted: Vec<Vec<u8>>,
}

/// All that these commands may make: what they write to, and each path that a
/// program is told which is not known to leave it alone. What `cp` and the like
/// put into a directory has a name that is known.
pub(super) fn targets(started: &[Started]) -> Targets {
    let mut all = Targets::default();
    for one in started.iter().filter(|one| !one.uncalled) {
        let went = one.went.as_deref();
        let place = |word: &[u8]| path_of(word, went).map(|path| with_stars(&path));
        for into in &one.into {
            all.made.extend(place(into).map(Target::Path));
        }
        let words = match one.open.is_empty() {
            true => &one.words,
            false => &one.open,
        };
        let Some(own) = own_word(words, puts).filter(|_| !one.is_not_there) else {
            continue;
        };
        let (program, rest) = (name(&words[own]), &words[own + 1..]);
        if let Some(at) = mounts::somewhere_unknown(one) {
            all.mounted.push(at);
            continue;
        }
        if mounts::adds_nothing(one) {
            continue;
        }
        let makes = [&b"mkdir"[..], b"touch", b"checkpath"].contains(&program);
        if is_harmless(program, rest) && !makes {
            continue;
        }
        let plain: Vec<&Vec<u8>> = rest.iter().filter(|word| !word.starts_with(b"-")).collect();
        let is_a_directory = |word: &Vec<u8>| word.starts_with(b"-") && word.contains(&b'd');
        let program = match program {
            // `install -d a b`, and what the scripts of OpenRC have for it.
            b"install" if rest.iter().any(is_a_directory) => b"mkdir",
            b"checkpath" => b"mkdir",
            program => program,
        };
        match program {
            b"cp" | b"mv" | b"ln" | b"install" | b"rsync" | b"scp" => {
                let Some((into, sources)) = plain.split_last() else {
                    continue;
                };
                let Some(into) = place(into) else {
                    continue;
                };
                for source in sources {
                    // `dir/.`: whatever is in it.
                    let is_whole = source.ends_with(b"/.") || source.ends_with(b"/");
                    all.made.push(match is_whole {
                        true => Target::Below(into.clone()),
                        false => Target::Path(join(&into, &with_stars(name(source)))),
                    });
                    // What comes with a directory.
                    let below = join(&into, &with_stars(name(source)));
                    all.made.push(Target::Below(below));
                }
                all.made.push(Target::Path(into));
            }
            b"mkdir" | b"touch" | b"mknod" | b"mkfifo" => {
                for path in plain.iter().filter_map(|word| place(word)) {
                    let mut above = &path[..];
                    while above.len() > 1 {
                        all.made.push(Target::Path(above.to_vec()));
                        above = split(above).0;
                    }
                }
            }
            _ => {
                let own: Vec<&[u8]> = rest.iter().map(Vec::as_slice).collect();
                let fills = fills(program, &own);
                let values = rest.iter().filter_map(|word| {
                    let sign = word.iter().position(|b| *b == b'=')?;
                    Some(&word[sign + 1..])
                });
                let paths = plain.iter().map(|word| &word[..]).chain(values);
                for path in paths.filter_map(place) {
                    if path == b"/" && fills == Fills::None {
                        continue;
                    }
                    all.made.push(Target::Below(path));
                }
                if fills == Fills::Here {
                    all.made
                        .extend(went.map(|went| Target::Below(went.to_vec())));
                }
            }
        }
    }
    all.made.sort();
    all.made.dedup();
    all
}

/// Whether a command makes just this, and not only something that it may put
/// anywhere: `mkdir -p "$d"` before `mount … "$d"`. Of `touch "$1"` nothing is
/// known but that something is made.
pub(super) fn makes(started: &[Started], path: &[u8]) -> bool {
    targets(started).made.iter().any(|target| match target {
        Target::Path(own) if has_pattern(own) => has_a_name(own) && fits(own, path),
        Target::Path(own) => own == path,
        Target::Below(_) => false,
    })
}

/// The command of the start that takes a file away or makes it empty, and one
/// that is run each time before any other: `rm -f /etc/ssh/ssh_host_*`.
pub(crate) fn taken_away<'s>(started: &'s [Started], path: &[u8]) -> Option<&'s Started> {
    let takes = |one: &&Started| {
        let is_then = one.when.is_of_the_start() && one.as_root && one.root.is_empty();
        if !is_then || one.uncalled || one.is_not_there {
            return false;
        }
        let words = match one.open.is_empty() {
            true => &one.words,
            false => &one.open,
        };
        let went = one.went.as_deref();
        let is_it = |word: &[u8], and_below: bool| {
            let target = path_of(word, went).filter(|target| is_known(target));
            target.is_some_and(|target| fits(&target, path) || (and_below && within(path, &target)))
        };
        // `> /etc/machine-id`
        let mut into = one.into.iter().zip(&one.goes);
        if into.any(|(word, goes)| goes.at == At::New && goes.is_out && is_it(word, false)) {
            return true;
        }
        let takes = |word: &Vec<u8>| [&b"rm"[..], b"unlink", b"shred"].contains(&name(word));
        let Some(own) = words.iter().position(takes) else {
            return false;
        };
        let (options, rest): (Vec<&Vec<u8>>, Vec<&Vec<u8>>) = words[own + 1..]
            .iter()
            .partition(|word| word.starts_with(b"-"));
        let is_deep = |word: &&Vec<u8>| match word.starts_with(b"--") {
            true => word[..] == b"--recursive"[..],
            false => word.contains(&b'r') || word.contains(&b'R'),
        };
        let and_below = name(&words[own]) == b"rm" && options.iter().any(is_deep);
        rest.into_iter().any(|word| is_it(word, and_below))
    };
    let all: Vec<&Started> = started.iter().filter(takes).collect();
    let each_time = all.iter().find(|one| one.only.is_none());
    each_time.or(all.first()).copied()
}

/// Whether anything is known of where something is made: `/etc/*`, and not `/*`.
pub(super) fn has_a_name(target: &[u8]) -> bool {
    target.iter().any(u8::is_ascii_alphanumeric)
}

/// `/etc/$x` as a pattern.
fn with_stars(path: &[u8]) -> Vec<u8> {
    let parts = path.split(|b| *b == MARK).enumerate();
    let parts = parts.map(|(index, part)| if index % 2 == 1 { &b"*"[..] } else { part });
    parts.collect::<Vec<_>>().concat()
}

struct Puts<'t, 'w> {
    work: Work<'t>,
    tree: &'t Tree,
    wanted: &'w dyn Fn(&[u8]) -> bool,
    /// Directories that commands made.
    made: BTreeSet<Vec<u8>>,
    /// The path, what is there then, and whether that has in it what was there
    /// before.
    found: Vec<(Vec<u8>, Option<What>, bool)>,
}

impl Puts<'_, '_> {
    /// Whether something is started by what is at this path. A service of runit
    /// is a directory with one file in it that counts.
    fn is_wanted(&self, path: &[u8]) -> bool {
        let below = |name: &[u8]| (self.wanted)(&join(path, name));
        (self.wanted)(path) || (below(b"run") && !below(b"x"))
    }

    /// With a name in the place of what is not known: `/etc/cron.d/$x`. Nobody
    /// knows whether `$x/etc/cron.d/y` is a file of this system.
    fn put(&mut self, path: &[u8], what: Option<What>) {
        let (path, what) = match path.starts_with(&[MARK]) {
            true => match can_be_here(path) {
                Some(rest) => (rest, None),
                None => return,
            },
            false => (path, what),
        };
        if self.is_wanted(&unmarked(path)) {
            self.found.push((unmarked(path), what, false));
        }
    }

    /// Something of any name gets into a directory.
    fn put_into(&mut self, directory: &[u8]) {
        let directory = match directory.starts_with(&[MARK]) {
            true => match can_be_here(directory) {
                Some(rest) => rest,
                None => return,
            },
            false => directory,
        };
        let any = |name: &&&str| self.is_wanted(&join(directory, name.as_bytes()));
        if let Some(one) = ANY_NAMES.iter().find(any) {
            let path = join(directory, one.as_bytes());
            self.found.push((path, None, false));
        }
    }

    fn of(&mut self, one: &Started, all: &All, index: usize, went: Option<&[u8]>) {
        for (into, goes) in one.into.iter().zip(&one.goes) {
            let whole = path_of(into, went).unwrap_or_default();
            if whole.starts_with(&[MARK]) {
                self.put(&whole, None);
                continue;
            }
            let whole = unmarked(&whole);
            if (self.wanted)(&whole) {
                let text = self.work.put_there(&whole).flatten();
                let keeps = goes.at != At::New;
                self.found.push((whole, text.map(What::Text), keeps));
            }
        }
        let words = if one.open.is_empty() {
            &one.words
        } else {
            &one.open
        };
        let Some(own) = own_word(words, puts).filter(|_| !one.is_not_there) else {
            return;
        };
        let (program, rest) = (name(&words[own]), &words[own + 1..]);
        let words: Vec<&[u8]> = rest.iter().map(Vec::as_slice).collect();
        let plain = || words.iter().copied().filter(|word| !word.starts_with(b"-"));
        let paths = || plain().filter_map(|word| path_of(word, went));
        match program {
            b"mkdir" => self.made.extend(paths()),
            b"tee" => {
                let behind = words
                    .iter()
                    .any(|word| [&b"-a"[..], b"--append"].contains(word));
                for path in paths() {
                    if path.starts_with(&[MARK]) {
                        self.put(&path, None);
                        continue;
                    }
                    let path = unmarked(&path);
                    if (self.wanted)(&path) {
                        let text = self.work.put_there(&path).flatten();
                        self.found.push((path, text.map(What::Text), behind));
                    }
                }
            }
            b"cp" | b"mv" | b"install" | b"rsync" | b"ln" => self.copies(program, &words, went),
            b"sed" if words.iter().any(|word| Edits::is_in_place(word)) => {
                for path in paths().filter(|path| is_known(path)) {
                    if (self.wanted)(&path) {
                        self.edited(&words, path);
                    }
                }
            }
            b"crontab" => {
                let (path, from) = self.work.crontab(&words);
                let text = match from.as_deref() {
                    None => return,
                    Some(b"-") => self.work.input(all, index, 0),
                    Some(from) => {
                        let from = path_of(from, went);
                        from.and_then(|from| self.work.content(&from)).flatten()
                    }
                };
                self.found.push((path, text.map(What::Text), false));
            }
            b"tar" | b"cpio" => {
                if let Some(into) = self.work.unpacks(program, &words, one) {
                    self.found.push((into, None, false));
                }
            }
            program => {
                let own = |(known, _): &&(&str, &[&str])| known.as_bytes() == program;
                if let Some((_, options)) = OTHERS.iter().find(own) {
                    self.fetched(&words, options, went);
                }
            }
        }
    }

    /// `wget -O /etc/cron.d/x`, `dd of=/etc/rc.local`, `unzip -d /etc x`
    fn fetched(&mut self, words: &[&[u8]], options: &[&str], went: Option<&[u8]>) {
        for (index, word) in words.iter().enumerate() {
            let is_one = |key: &[u8]| options.iter().any(|option| option.as_bytes() == key);
            let before = index.checked_sub(1).map_or(&b""[..], |at| words[at]);
            let sign = word.iter().position(|b| *b == b'=');
            let value = match sign {
                _ if options.is_empty() || is_one(before) => word,
                Some(at) if is_one(&word[..at]) => &word[at + 1..],
                _ => continue,
            };
            let Some(path) = path_of(value, went) else {
                continue;
            };
            let over = [&b"/"[..], b"/etc"].contains(&&path[..]);
            if over {
                self.found.push((path, None, false));
            } else if self.is_wanted(&unmarked(&path)) {
                self.put(&path, None);
            } else {
                self.put_into(&path);
            }
        }
    }

    /// `sed -i x /etc/crontab`
    fn edited(&mut self, words: &[&[u8]], path: Vec<u8>) {
        // Where it is not there is nothing to change.
        let Some(before) = self.work.content(&path) else {
            return;
        };
        let new = before.zip(Edits::read(words));
        let new = new.and_then(|(text, told)| self.work.edited(&told.script, told.how, &text));
        self.found.push((path, new.map(What::Text), false));
    }

    /// `cp`, `mv`, `install`, `rsync` and `ln`.
    fn copies(&mut self, program: &[u8], words: &[&[u8]], went: Option<&[u8]>) {
        let (mut plain, mut into, mut rest) = (Vec::new(), None, words.iter().copied());
        let (mut letters, mut is_file) = (Vec::new(), false);
        while let Some(word) = rest.next() {
            match word {
                b"-t" => into = rest.next(),
                b"-m" | b"-o" | b"-g" if program == b"install" => _ = rest.next(),
                b"-S" => _ = rest.next(),
                b"-T" | b"--no-target-directory" => is_file = true,
                b"--symbolic" => letters.push(b's'),
                b"--directory" => letters.push(b'd'),
                b"--recursive" | b"--archive" => letters.push(b'r'),
                _ if word.starts_with(b"--target-directory=") => into = Some(&word[19..]),
                _ if word.starts_with(b"--") => {}
                _ if word.starts_with(b"-") && word.len() > 1 => letters.extend(&word[1..]),
                _ => plain.push(word),
            }
        }
        if program == b"install" && letters.contains(&b'd') {
            let made = plain.into_iter().filter_map(|path| path_of(path, went));
            self.made.extend(made);
            return;
        }
        let Some(told) = into.or_else(|| plain.pop()) else {
            return;
        };
        let Some(place) = path_of(told, went) else {
            return;
        };
        let mut sources: Vec<Vec<u8>> = Vec::new();
        for source in plain {
            match is_known(source) && has_pattern(source) {
                true => sources.extend(self.work.files_like(source)),
                false => sources.push(source.to_vec()),
            }
        }
        let is_directory = into.is_some()
            || told.ends_with(b"/")
            || sources.len() > 1
            || self.tree.directory(&place).is_some()
            || self.made.contains(&place);
        for source in sources {
            // `dir/.`, and for `rsync` also `dir/`: what is in it.
            let whole = source.strip_suffix(b"/.");
            let whole = whole.or_else(|| source.strip_suffix(b"/").filter(|_| program == b"rsync"));
            let called = name(whole.unwrap_or(&source));
            let to = match whole {
                None if is_directory && !is_file && !is_known(called) => {
                    self.put_into(&place);
                    continue;
                }
                None if is_directory && !is_file => join(&place, called),
                _ => place.clone(),
            };
            let source = whole.unwrap_or(&source).to_vec();
            if program == b"ln" && letters.contains(&b's') {
                let known = is_known(&source).then_some(What::Link(source));
                self.put(&to, known);
                continue;
            }
            let all = program != b"cp" || letters.iter().any(|b| b"raR".contains(b));
            let from = path_of(&source, went).filter(|from| is_known(from));
            // `$dir/x` is below the root only where that is there.
            let is_there = |from: &Vec<u8>| is_known(&source) || self.tree.stat(from).is_some();
            match from.filter(is_there) {
                Some(from) => self.copied(from, to, if all { DEEP } else { 0 }),
                None => self.put(&to, None),
            }
        }
    }

    /// One file or directory comes to be at another place.
    fn copied(&mut self, source: Vec<u8>, to: Vec<u8>, deep: usize) {
        if let Some(text) = self.work.put_there(&source) {
            self.put(&to, text.map(What::Text));
            return;
        }
        match self.tree.stat(&source) {
            Some((real, meta)) if meta.is_directory() => {
                for file in self.work.names_in(&real).into_iter().filter(|_| deep > 0) {
                    self.copied(join(&source, &file), join(&to, &file), deep - 1);
                }
            }
            Some((_, meta)) if self.is_wanted(&unmarked(&to)) => {
                // It can be made one that may be started when it is there.
                let text = match meta.starts() {
                    true => None,
                    false => self.work.content(&source).flatten(),
                };
                self.put(&to, Some(text.map_or(What::Copy(source), What::Text)));
            }
            Some(_) => {}
            None => {
                let later = ["/mnt", "/media", "/tmp", "/var/tmp"];
                let later = later.iter().any(|place| within(&source, place.as_bytes()));
                if later || made_later(&source) {
                    self.put(&to, None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::startup::Startup;
    use crate::little::Little;

    #[test]
    fn a_file_comes_to_be_where_it_is_put() {
        let of = |script: &str| -> Vec<String> {
            let little = Little::new();
            little
                .file("/usr/share/x/a.conf", 0o644, "text\n")
                .file("/usr/share/x/tree/cron.d/b", 0o644, "more\n")
                .file("/usr/share/x/prog", 0o755, "#!/bin/sh\n")
                .file("/etc/rc.local", 0o755, "#!/bin/sh\nexit 0\n")
                .dir("/etc/cron.d", 0o755)
                .file("/sbin/init", 0o755, format!("#!/bin/sh\n{script}\n"))
                .tools();
            let started = Startup::read(&little.tree).started;
            let wanted = |path: &[u8]| {
                path == b"/etc/rc.local"
                    || (path.starts_with(b"/etc/cron.d/") && path.len() > 12)
                    || path.starts_with(b"/var/spool/cron/")
                    || (path.starts_with(b"/etc/wants/") && path.ends_with(b".service"))
            };
            let all = written(&little.tree, &started, wanted).into_iter();
            let one = |one: Written| {
                let what = match one.what {
                    None => "?".to_string(),
                    Some(What::Text(text)) => crate::text::shown(&text).replace("\\n", "|"),
                    Some(What::Link(to)) => format!("-> {}", crate::text::shown(&to)),
                    Some(What::Copy(from)) => format!("= {}", crate::text::shown(&from)),
                };
                format!("{} {what}", crate::text::shown(&one.path))
            };
            all.map(one).collect()
        };
        let mut wrong = Vec::new();
        for (script, wanted) in [
            (
                "cp /usr/share/x/a.conf /etc/cron.d/",
                "/etc/cron.d/a.conf text|",
            ),
            (
                "cp /usr/share/x/a.conf /etc/cron.d/y",
                "/etc/cron.d/y text|",
            ),
            (
                "install -m 755 /usr/share/x/prog /etc/cron.d",
                "/etc/cron.d/prog = /usr/share/x/prog",
            ),
            ("cp -a /usr/share/x/tree/. /etc", "/etc/cron.d/b more|"),
            ("rsync -a /usr/share/x/tree/ /etc/", "/etc/cron.d/b more|"),
            ("cp -r /usr/share/x/tree/cron.d /etc", "/etc/cron.d/b more|"),
            (
                "cd /usr/share/x; mv a.conf /etc/cron.d",
                "/etc/cron.d/a.conf text|",
            ),
            (
                "echo new > /tmp/x; mv /tmp/x /etc/cron.d/x",
                "/etc/cron.d/x new|",
            ),
            (
                "ln -s /lib/x.service /etc/wants/",
                "/etc/wants/x.service -> /lib/x.service",
            ),
            (
                "cd /etc/wants; ln -sf ../x.service y.service",
                "/etc/wants/y.service -> ../x.service",
            ),
            (
                "mkdir -p /etc/wants; ln -s /lib/x.service /etc/wants",
                "/etc/wants/x.service -> /lib/x.service",
            ),
            (
                "sed -i '/^exit/i /bin/x' /etc/rc.local",
                "/etc/rc.local #!/bin/sh|/bin/x|exit 0|",
            ),
            (
                "(crontab -l; echo '@reboot /bin/x') | crontab -",
                "/var/spool/cron/crontabs/root @reboot /bin/x|",
            ),
            (
                "crontab -u www /usr/share/x/a.conf",
                "/var/spool/cron/crontabs/www text|",
            ),
            ("echo x | tee -a /etc/cron.d/y", "/etc/cron.d/y x|"),
            // Only the running system knows what, or what it is called.
            ("cp $1 /etc/cron.d/", "/etc/cron.d/x ?"),
            ("cp $1/y /etc/cron.d/", "/etc/cron.d/y ?"),
            (
                "ln -s /lib/$1.service /etc/wants/",
                "/etc/wants/x.service ?",
            ),
            ("cp /mnt/a /etc/cron.d/b", "/etc/cron.d/b ?"),
            (
                "cp /usr/share/x/a.conf \"/etc/cron.d/$1\"",
                "/etc/cron.d/$1 text|",
            ),
            ("wget -O /etc/cron.d/x http://y", "/etc/cron.d/x ?"),
            ("unzip -d /etc/cron.d /usr/share/x/z", "/etc/cron.d/x ?"),
            ("sed -i s/a/b/w /etc/rc.local", "/etc/rc.local ?"),
            ("curl http://y | tar xz -C /", "/ ?"),
            // Elsewhere, or not there.
            ("cp /usr/share/x/a.conf /srv/", ""),
            ("cp /usr/share/none /etc/cron.d/", ""),
            ("cp /etc/cron.d/x /srv; cp /usr/share/x/tree /etc", ""),
            ("cp \"$1\" \"$2\"; ln -s \"$1\" \"$2/x.service\"", ""),
            ("sed s/a/b/ /etc/rc.local; crontab -l", ""),
            ("d=$(mktemp -d); cp /usr/share/x/a.conf $d/etc/cron.d/", ""),
        ] {
            let found = of(script).join(" ; ");
            if found != wanted {
                wrong.push(format!("{script}\n  {found}\n  {wanted}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
