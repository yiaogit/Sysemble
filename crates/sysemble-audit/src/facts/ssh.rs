//! The SSH servers on the disk and how they are set up.

use super::search::Word;
use super::startup::shell::MARK;
use super::startup::{is_wrapped, Started, Startup};
use crate::text::shown;
use crate::tree::{join, made_later, name, split, tell, Found, Tree};

const CONFIG_MAX: u64 = 16 * 1024 * 1024;
const PROGRAM_MAX: u64 = 64 * 1024 * 1024;
/// Files that read in files that read in files: the server goes no deeper.
const DEEP: usize = 16;
/// Not so many files make up the settings of one server.
const FILES_MAX: usize = 10_000;

const PROGRAMS: &[&str] = &[
    "/usr/sbin",
    "/usr/local/sbin",
    "/sbin",
    "/usr/bin",
    "/bin",
    "/usr/lib/ssh",
];

/// How an OpenSSH server calls the file with its settings.
const SETTINGS: Word = Word::new(b"/sshd_config\0");

/// One line of an `sshd_config`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Directive {
    /// In small letters: sshd makes no difference.
    pub key: String,
    pub values: Vec<Vec<u8>>,
    /// The condition it stands under: it then holds for some connections.
    pub only_for: Option<String>,
    pub by: Vec<u8>,
}

impl Directive {
    pub fn is(&self, value: &str) -> bool {
        self.values
            .first()
            .is_some_and(|first| first.eq_ignore_ascii_case(value.as_bytes()))
    }

    pub fn shown(&self) -> String {
        shown(&self.values.join(&b' '))
    }
}

#[derive(Debug)]
pub(crate) struct OpenSsh {
    /// Which release the server is, where the program says so.
    pub release: Option<(u32, u32)>,
    /// Its settings; `Absent` when it has no file and all are the built-in
    /// ones.
    pub config: Found<Vec<Directive>>,
    /// Whether something was found that starts it.
    pub is_started: bool,
    /// Where all that starts it does so only under a condition, the first one:
    /// `only where …`.
    pub only: Option<String>,
}

impl OpenSsh {
    fn directives(&self) -> &[Directive] {
        self.config.there().map_or(&[], Vec::as_slice)
    }

    /// The line that counts for every connection: the first one.
    pub fn value(&self, key: &str) -> Option<&Directive> {
        self.directives()
            .iter()
            .find(|line| line.key == key && line.only_for.is_none())
    }

    /// The first one of these names that is set: old names go on working.
    pub fn first_of(&self, keys: &[&str]) -> Option<&Directive> {
        self.directives()
            .iter()
            .find(|line| keys.contains(&line.key.as_str()) && line.only_for.is_none())
    }

    /// The lines that hold only for some connections.
    pub fn for_some<'a>(&'a self, keys: &'a [&str]) -> impl Iterator<Item = &'a Directive> {
        self.directives()
            .iter()
            .filter(move |line| keys.contains(&line.key.as_str()) && line.only_for.is_some())
    }

    /// The lines that count, the one for every connection first.
    pub fn counting<'a>(&'a self, keys: &'a [&str]) -> impl Iterator<Item = &'a Directive> {
        self.first_of(keys).into_iter().chain(self.for_some(keys))
    }

    /// All lines with this key: those that add to each other.
    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a Directive> {
        self.directives().iter().filter(move |line| line.key == key)
    }
}

#[derive(Debug)]
pub(crate) struct Dropbear {
    /// The letters it is started with; `None` when nothing here starts it.
    pub options: Option<String>,
    pub by: Vec<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct Ssh {
    pub open_ssh: Option<OpenSsh>,
    pub dropbear: Option<Dropbear>,
    /// More servers than one of each kind, where they are.
    pub others: Vec<Vec<u8>>,
    /// There are settings, but no server they are for.
    pub only_settings: bool,
    /// Files with settings that could not be read, and why.
    pub unseen: Vec<String>,
}

impl Ssh {
    /// `programs` are all there are on the disk, for a server that is somewhere
    /// else than usual is known by its name.
    pub fn read(tree: &Tree, startup: &Startup, programs: &[&[u8]]) -> Ssh {
        let commands = |called: &'static str| {
            let starts = move |one: &&Started| is_its_program(one, called);
            startup.started.iter().filter(starts)
        };
        let told =
            |called: &'static str| commands(called).filter_map(move |one| Told::by(one, called));
        let usual = |called: &str| {
            PROGRAMS.iter().find_map(|directory| {
                let there = tree.stat(format!("{directory}/{called}").as_bytes());
                there
                    .filter(|(_, meta)| meta.starts())
                    .map(|(real, _)| real)
            })
        };
        let elsewhere = |called: &'static str| {
            let its = move |path: &&&[u8]| name(path) == called.as_bytes();
            programs.iter().filter(its).map(|path| path.to_vec())
        };
        let mut found = Ssh::default();
        let mut unseen = Vec::new();
        let first = |called: &'static str| {
            let started = || commands(called).find_map(|one| one.program.clone());
            let there = usual(called).map(|path| (path, true));
            there
                .or_else(|| started().map(|path| (path, true)))
                .or_else(|| elsewhere(called).next().map(|path| (path, false)))
        };
        let open_ssh_is = OPEN_SSH
            .iter()
            .find_map(|called| Some((*called, first(called)?)));
        if let Some((called, (server, is_usual))) = open_ssh_is {
            for called in OPEN_SSH {
                let others = elsewhere(called).filter(|path| *path != server);
                found.others.extend(others);
            }
            let told = told(called).collect();
            let mut its = open_ssh(tree, &server, is_usual, told, &mut unseen);
            its.is_started = startup.started.iter().any(is_about_a_server);
            its.only = only_where(startup, called);
            found.open_ssh = Some(its);
        }
        let there = tree.stat(b"/etc/ssh/sshd_config").is_some();
        found.only_settings = found.open_ssh.is_none() && there;
        if let Some((server, _)) = first("dropbear") {
            found
                .others
                .extend(elsewhere("dropbear").filter(|path| *path != server));
            found.dropbear = Some(dropbear(tree, commands("dropbear").next(), &mut unseen));
        }
        found.unseen = unseen;
        found
    }
}

/// The files with settings that stand in the program itself.
fn named_in(bytes: &[u8]) -> Vec<Vec<u8>> {
    let (mut found, mut at) = (Vec::new(), 0);
    while let Some(next) = SETTINGS.find(bytes, at) {
        let end = next + SETTINGS.len() - 1;
        let begin = bytes[..next].iter().rposition(|b| *b <= b' ');
        let path = &bytes[begin.map_or(0, |begin| begin + 1)..end];
        if path.starts_with(b"/") && !found.contains(&path.to_vec()) {
            found.push(path.to_vec());
        }
        at = end;
    }
    found
}

/// The release that stands in the program: `OpenSSH_9.6p1`. Without the `p` it
/// is one of those the server knows from others.
fn release_in(bytes: &[u8]) -> Option<(u32, u32)> {
    const NAME: Word = Word::new(b"OpenSSH_");
    let mut at = 0;
    while let Some(next) = NAME.find(bytes, at) {
        at = next + NAME.len();
        let number = |from: usize| {
            let digits = bytes[from..].iter().take(4);
            let digits = digits.take_while(|b| b.is_ascii_digit()).count();
            let text = std::str::from_utf8(&bytes[from..from + digits]).ok()?;
            Some((text.parse::<u32>().ok()?, from + digits))
        };
        let Some((major, end)) = number(at).filter(|(_, end)| bytes.get(*end) == Some(&b'.'))
        else {
            continue;
        };
        if let Some((minor, _)) = number(end + 1).filter(|(_, end)| bytes.get(*end) == Some(&b'p'))
        {
            return Some((major, minor));
        }
    }
    None
}

/// What the server of OpenSSH is called. Alpine has it twice more, built with
/// other libraries, and its start script takes one of these when it is there.
const OPEN_SSH: &[&str] = &["sshd", "sshd.pam", "sshd.krb5"];

/// Whether a command has to do with a server of OpenSSH that is to run: by the
/// name of a program, or of the unit or the script that it stands in. A command
/// that nobody could follow to its end is one, too.
fn is_about_a_server(one: &Started) -> bool {
    const UNITS: [&[u8]; 5] = [b"ssh", b"sshd", b"sshd@", b"ssh@", b"opensshd"];
    let is_one = |word: &Vec<u8>| {
        OPEN_SSH
            .iter()
            .any(|called| name(word) == called.as_bytes())
    };
    let by = name(&one.by);
    let by = by.strip_suffix(b".service").unwrap_or(by);
    UNITS.contains(&by) || one.words.iter().any(is_one)
}

/// Whether what a command starts is called so: `mkdir /run/sshd` only makes a
/// directory of that name.
fn is_its_program(one: &Started, called: &str) -> bool {
    let is_one = |path: &[u8]| name(path) == called.as_bytes();
    let is_said = || one.words.iter().any(|word| is_one(word));
    let own = || one.words.iter().find(|word| !is_wrapped(word));
    let program = one.program.as_deref();
    program
        .is_some_and(|program| is_one(program) || is_said() && own().is_some_and(|own| is_one(own)))
}

/// Why the server is not started each time, where every command that starts it
/// says so.
fn only_where(startup: &Startup, called: &str) -> Option<String> {
    let starts = |one: &&Started| is_its_program(one, called) && Told::by(one, called).is_some();
    let all = || startup.started.iter().filter(starts);
    // One in a function that nobody calls is no reason where there are others.
    let mut each: Vec<&str> = Vec::new();
    for one in all().filter(|one| !one.uncalled) {
        let only = one.only.as_deref()?;
        if !each.contains(&only) {
            each.push(only);
        }
    }
    // Both branches of a script start it.
    let is_other = |only: &&str| {
        let test = only.strip_suffix(" succeeds");
        test.is_some_and(|test| each.contains(&&*format!("{test} fails")))
    };
    if each.iter().any(is_other) {
        return None;
    }
    match &each[..] {
        [] => {
            let one = all().next()?;
            let called = one
                .function
                .as_deref()
                .map_or_else(String::new, |function| {
                    format!(" `{}` of `{}`", shown(function), shown(&one.by))
                });
            Some(format!(
                "only by a function{called} that nothing is seen to call"
            ))
        }
        [one] => Some(one.to_string()),
        [one, other] => Some(format!("{one}, or {other}")),
        [one, others @ ..] => Some(format!("{one}, or in {} other cases", others.len())),
    }
}

/// What a command says to the server that it starts.
#[derive(Debug, Default)]
struct Told<'a> {
    by: &'a [u8],
    /// `-f`: the last one counts.
    path: Option<Vec<u8>>,
    /// `-o`: settings that come before those of the file.
    lines: Vec<Vec<u8>>,
    /// What only the running system knows, and so may be any of them.
    open: Option<Vec<u8>>,
}

impl Told<'_> {
    /// `None` when the command starts no server: with some options it only looks
    /// at its settings, or says which version it is.
    fn by<'a>(one: &'a Started, called: &str) -> Option<Told<'a>> {
        const WITH_ANOTHER_WORD: &[u8] = b"CEbcfghkopu";
        const ONLY_LOOKS: &[u8] = b"GTVt?";
        let words = match one.open.is_empty() {
            true => &one.words,
            false => &one.open,
        };
        let ends = |word: &&[u8]| [&b"--stop"[..], b"--signal", b"-K"].contains(word);
        let is_it = |word: &Vec<u8>| name(word) == called.as_bytes();
        let at = words.iter().position(is_it)?;
        if words[..at]
            .iter()
            .map(Vec::as_slice)
            .any(|word| ends(&word))
        {
            return None;
        }
        // `start-stop-daemon --exec /usr/sbin/sshd --pidfile /run/x -- -D`: only
        // there others stand in between.
        let starts_others = |word: &Vec<u8>| {
            let called = name(word);
            called == b"daemon" || called.ends_with(b"-daemon")
        };
        let behind = &words[at + 1..];
        let own = behind.iter().position(|word| word == b"--");
        let own = own.filter(|_| words[..at].iter().any(starts_others));
        let mut words = behind[own.map_or(0, |own| own + 1)..].iter();
        let mut told = Told {
            by: &one.by,
            ..Told::default()
        };
        while let Some(word) = words.next() {
            let Some(letters) = word.strip_prefix(b"-") else {
                if word.contains(&MARK) {
                    told.open = Some(word.clone());
                }
                continue;
            };
            let long = letters.starts_with(b"-");
            for (index, letter) in letters.iter().enumerate().filter(|_| !long) {
                if ONLY_LOOKS.contains(letter) {
                    return None;
                }
                if WITH_ANOTHER_WORD.contains(letter) {
                    let value = match &letters[index + 1..] {
                        [] => words.next().cloned(),
                        rest => Some(rest.to_vec()),
                    };
                    match letter {
                        b'f' => told.path = value,
                        b'o' => told.lines.extend(value),
                        _ => {}
                    }
                    break;
                }
            }
        }
        Some(told)
    }
}

/// Whether nobody gives a script this variable: it only asks for it, and so does
/// all that it reads in. Scripts ask for one that a file of settings may have,
/// and go on without that file. `$1` is given by who calls it.
fn is_set_by_nobody(tree: &Tree, by: &[u8], word: &[u8]) -> bool {
    const MOST: u64 = 1 << 20;
    let word: Vec<u8> = word.iter().copied().filter(|b| *b != MARK).collect();
    let own = word.strip_prefix(b"$").unwrap_or_default();
    let own = own
        .strip_prefix(b"{")
        .and_then(|own| own.strip_suffix(b"}"))
        .unwrap_or(own);
    let is_of_a_name = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
    if own.first().is_none_or(u8::is_ascii_digit) || !own.iter().all(is_of_a_name) {
        return false;
    }
    let only_asks = |text: &[u8]| {
        // What is said about it in a comment gives it nothing.
        let lines = text.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
        let text = lines
            .filter(|line| !line.starts_with(b"#"))
            .collect::<Vec<_>>()
            .join(&b'\n');
        let text = &text[..];
        let mut places = text.windows(own.len()).enumerate();
        places.all(|(at, part)| {
            let (before, behind) = (&text[..at], &text[at + own.len()..]);
            let is_whole = !before.last().is_some_and(is_of_a_name)
                && !behind.first().is_some_and(is_of_a_name);
            // `${OPTIONS:=-4}` gives it a value.
            let asks = before.ends_with(b"$")
                || before.ends_with(b"${")
                    && !behind.starts_with(b"=")
                    && !behind.starts_with(b":=");
            part != own || !is_whole || asks
        })
    };
    let Found::There(script) = tree.read(by, MOST) else {
        return false;
    };
    // A unit says itself what it gives, and is no script.
    if !script.starts_with(b"#!") || !only_asks(&script) {
        return false;
    }
    let lines = script.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
    let mut read_in = lines.filter_map(|line| {
        let words = line
            .split(|b| b" \t;&|".contains(b))
            .filter(|word| !word.is_empty());
        let mut words = words.skip_while(|word| ![&b"."[..], b"source"].contains(word));
        words.nth(1)
    });
    read_in.all(|path| match tree.read(path, MOST) {
        _ if !path.starts_with(b"/") || path.contains(&b'$') || made_later(path) => false,
        Found::There(text) => only_asks(&text),
        Found::Absent => true,
        Found::Unread(_) => false,
    })
}

fn open_ssh(
    tree: &Tree,
    server: &[u8],
    is_usual: bool,
    told: Vec<Told>,
    unseen: &mut Vec<String>,
) -> OpenSsh {
    let places = [
        &b"/etc/ssh/sshd_config"[..],
        b"/usr/etc/ssh/sshd_config",
        b"/usr/local/etc/ssh/sshd_config",
        b"/usr/local/etc/sshd_config",
        b"/etc/sshd_config",
    ];
    let bytes = match tree.read(server, PROGRAM_MAX) {
        Found::There(bytes) => bytes,
        _ => Vec::new(),
    };
    let release = release_in(&bytes);
    let mut named = named_in(&bytes);
    if named.is_empty() && is_usual {
        named = places.iter().map(|path| path.to_vec()).collect();
    }
    let base = named.first().map(|path| split(path).0.to_vec());
    let there = |path: &&Vec<u8>| tree.place(path).is_ok_and(|p| tree.entry(&p).is_ok());
    let usual = named.iter().find(there).or(named.first());
    let said = |word: &[u8]| {
        shown(
            &word
                .iter()
                .copied()
                .filter(|b| *b != MARK)
                .collect::<Vec<u8>>(),
        )
    };
    let not_known = |why: String| OpenSsh {
        release,
        config: Found::Unread(why),
        is_started: false,
        only: None,
    };
    // One command after the other. Nothing starts it: it goes by its own file.
    let mut paths: Vec<(&[u8], Option<&Vec<u8>>)> = Vec::new();
    let mut lines = Vec::new();
    for one in &told {
        let open = one.open.as_ref();
        if let Some(word) = open.filter(|word| !is_set_by_nobody(tree, one.by, word)) {
            let says = "to the SSH server, and what that is only the running system knows";
            let says = format!("`{}` says `{}` {says}", shown(one.by), said(word));
            tell(unseen, says);
        }
        for line in &one.lines {
            if line.contains(&MARK) {
                let says = "which only the running system knows whole";
                let line = said(line);
                let by = shown(one.by);
                tell(unseen, format!("`{by}` has the setting `{line}`, {says}"));
            }
            lines.extend(directive(line, None, one.by));
        }
        let path = one.path.as_ref().or(usual);
        if !paths.iter().any(|(_, other)| *other == path) {
            paths.push((one.by, path));
        }
    }
    let (by, path) = match paths.first() {
        Some((by, path)) => (*by, *path),
        None => (server, usual),
    };
    let Some(path) = path else {
        let why = "is an SSH server, and in which file its settings are is not known here";
        return not_known(format!("`{}` {why}", shown(server)));
    };
    if path.contains(&MARK) {
        let why = "and which file that is only the running system knows";
        let by = shown(by);
        return not_known(format!(
            "`{by}` starts the SSH server with the settings in `{}`, {why}",
            said(path)
        ));
    }
    for (by, other) in paths.iter().skip(1) {
        let other = other.map_or_else(
            || "a file of its own".to_string(),
            |path| format!("`{}`", said(path)),
        );
        let says = "was not looked at: only the first of its files was";
        tell(
            unseen,
            format!(
                "`{}` starts the SSH server with the settings in {other}, which {says}",
                shown(by)
            ),
        );
    }
    let config = match tree.read(path, CONFIG_MAX) {
        Found::There(bytes) => {
            let mut reader = Reader {
                tree,
                base: base.unwrap_or_else(|| b"/etc/ssh".to_vec()),
                lines: &mut lines,
                files: 0,
                unseen,
            };
            reader.read_in(path, &bytes, None, 0);
            Found::There(lines)
        }
        Found::Absent if lines.is_empty() => Found::Absent,
        Found::Absent => Found::There(lines),
        Found::Unread(why) => Found::Unread(why),
    };
    OpenSsh {
        release,
        config,
        is_started: false,
        only: None,
    }
}

/// `Key value`, `Key=value`, with quotes around what has spaces in it.
fn directive(line: &[u8], only_for: Option<&String>, by: &[u8]) -> Option<Directive> {
    let line = line.trim_ascii();
    if line.first().is_none_or(|b| *b == b'#') {
        return None;
    }
    let end = line
        .iter()
        .position(|b| b.is_ascii_whitespace() || *b == b'=')
        .unwrap_or(line.len());
    let (key, rest) = line.split_at(end);
    let rest = rest.trim_ascii_start();
    let rest = rest.strip_prefix(b"=").unwrap_or(rest);
    let mut values: Vec<Vec<u8>> = Vec::new();
    let mut word: Option<Vec<u8>> = None;
    let mut quoted = false;
    for byte in rest {
        match byte {
            b'"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            b'#' if !quoted && word.is_none() => break,
            byte if byte.is_ascii_whitespace() && !quoted => values.extend(word.take()),
            byte => word.get_or_insert_default().push(*byte),
        }
    }
    values.extend(word);
    Some(Directive {
        key: shown(key).to_ascii_lowercase(),
        values,
        only_for: only_for.cloned(),
        by: by.to_vec(),
    })
}

struct Reader<'a> {
    tree: &'a Tree,
    /// Where files are that are read in and have no `/` in front.
    base: Vec<u8>,
    lines: &'a mut Vec<Directive>,
    files: usize,
    unseen: &'a mut Vec<String>,
}

impl Reader<'_> {
    fn read_in(&mut self, path: &[u8], bytes: &[u8], outer: Option<&String>, deep: usize) {
        let mut only_for = outer.cloned();
        for line in bytes.split(|b| *b == b'\n') {
            let Some(line) = directive(line, only_for.as_ref(), path) else {
                continue;
            };
            match line.key.as_str() {
                // A condition holds to the end of the file it stands in.
                "match" => {
                    let always = line.values.len() == 1 && line.is("all");
                    only_for = if always && outer.is_none() {
                        None
                    } else {
                        Some(line.shown())
                    };
                }
                "include" if deep >= DEEP || self.files >= FILES_MAX => {
                    let says = format!("`{}` reads in files too many times over", shown(path));
                    tell(self.unseen, says);
                }
                "include" => {
                    for pattern in &line.values {
                        let pattern = if pattern.starts_with(b"/") {
                            pattern.clone()
                        } else {
                            join(&self.base, pattern)
                        };
                        for file in self.tree.glob(&pattern, self.unseen) {
                            self.files += 1;
                            if let Some(bytes) = self.tree.says(&file, CONFIG_MAX, self.unseen) {
                                self.read_in(&file, &bytes, only_for.as_ref(), deep + 1);
                            }
                        }
                    }
                }
                _ => self.lines.push(line),
            }
        }
    }
}

fn dropbear(tree: &Tree, started: Option<&Started>, unseen: &mut Vec<String>) -> Dropbear {
    let mut found = Dropbear {
        options: started.map(|one| {
            // `-s`, `-Rsg`; not the words behind `-p` and the like.
            let mut letters = String::new();
            let mut words = one
                .words
                .iter()
                .skip_while(|word| name(word) != b"dropbear")
                .skip(1);
            while let Some(word) = words.next() {
                let Some(options) = word.strip_prefix(b"-") else {
                    continue;
                };
                letters.push_str(&shown(options));
                if matches!(
                    options,
                    [
                        ..,
                        b'p' | b'r' | b'b' | b'P' | b'W' | b'K' | b'I' | b'c' | b'D'
                    ]
                ) {
                    words.next();
                }
            }
            letters
        }),
        by: started.map(|one| one.by.clone()).unwrap_or_default(),
    };
    // OpenWrt keeps them in a file of its own.
    if let Some(bytes) = tree.says(b"/etc/config/dropbear", CONFIG_MAX, unseen) {
        let mut letters = found.options.take().unwrap_or_default();
        for section in super::uci::sections(&bytes) {
            let said = [
                ("PasswordAuth", 's'),
                ("RootPasswordAuth", 'g'),
                ("RootLogin", 'w'),
            ];
            let off = said.iter().filter(|(option, _)| section.is_off(option));
            letters.extend(off.map(|(_, letter)| letter));
        }
        found.options = Some(letters);
        found.by = b"/etc/config/dropbear".to_vec();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    fn read(little: &Little) -> Ssh {
        with_programs(little, &[])
    }

    fn with_programs(little: &Little, programs: &[&str]) -> Ssh {
        let programs: Vec<&[u8]> = programs.iter().map(|path| path.as_bytes()).collect();
        Ssh::read(&little.tree, &Startup::read(&little.tree), &programs)
    }

    /// Which file it reads stands in the program.
    #[test]
    fn a_server_is_found_by_its_name_and_says_where_its_settings_are() {
        let little = Little::new();
        let own = "/opt/ssh/sbin/sshd";
        little.file(own, 0o755, "a program").file(
            "/opt/ssh/etc/sshd_config",
            0o600,
            "PermitEmptyPasswords yes\nInclude more.conf\n",
        );
        little.file("/opt/ssh/etc/more.conf", 0o600, "PermitRootLogin yes\n");
        assert!(read(&little).open_ssh.is_none());
        // It does not say so.
        let ssh = with_programs(&little, &["/usr/bin/tool", own])
            .open_ssh
            .unwrap();
        let Found::Unread(why) = &ssh.config else {
            panic!("{ssh:?}");
        };
        assert!(why.contains("`/opt/ssh/sbin/sshd`"), "{why}");
        let says = "\0see sshd_config\0/opt/ssh/etc/sshd_config\0/opt/ssh/etc/moduli\0";
        little.file(own, 0o755, says);
        let ssh = with_programs(&little, &[own]).open_ssh.unwrap();
        let open = ssh.value("permitemptypasswords").unwrap();
        assert!(open.is("yes") && open.by == b"/opt/ssh/etc/sshd_config");
        assert!(ssh.value("permitrootlogin").unwrap().is("yes"));
        // One where it usually is comes first, and the other is told.
        little.file("/usr/sbin/sshd", 0o755, "");
        let ssh = with_programs(&little, &[own, "/usr/sbin/sshd"]);
        assert!(matches!(ssh.open_ssh.unwrap().config, Found::Absent));
        assert_eq!(ssh.others, [own.as_bytes()]);
        let little = Little::new();
        let ssh = with_programs(&little, &["/opt/bin/dropbear"]);
        assert!(ssh.dropbear.is_some());
    }

    /// A system whose first program is a shell that runs these lines.
    fn started_by(lines: &str) -> Little {
        let little = Little::new();
        little
            .file("/bin/sh", 0o755, "")
            .file("/usr/sbin/sshd", 0o755, "")
            .file("/sbin/init", 0o755, format!("#!/bin/sh\n{lines}\n"))
            .file("/etc/ssh/sshd_config", 0o600, "PermitRootLogin yes\n")
            .file("/etc/own", 0o600, "PermitRootLogin no\n");
        little
    }

    /// Alpine's script asks the server for its settings, tries them out and
    /// starts it, with a file whose name it has in a variable.
    #[test]
    fn what_starts_the_server_says_which_file_and_what_comes_first() {
        let root = |lines: &str| {
            let ssh = read(&started_by(lines));
            let open_ssh = ssh.open_ssh.unwrap();
            let by_root = open_ssh.value("permitrootlogin").map(Directive::shown);
            match &open_ssh.config {
                Found::Unread(why) => Err(why.clone()),
                _ => Ok((by_root.unwrap_or_default(), ssh.unseen.join("; "))),
            }
        };
        let sure = |lines: &str, value: &str| {
            let sure = Ok((value.to_string(), String::new()));
            assert_eq!(root(lines), sure, "{lines}");
        };
        sure("true", "yes");
        sure("/usr/sbin/sshd -D", "yes");
        sure("/usr/sbin/sshd -D -f /etc/own", "no");
        sure("sshd -Df/etc/own", "no");
        sure(
            "F=/etc/own\nsshd -f \"$F\" -G\nsshd -t -f \"$F\"\nsshd -f \"$F\"",
            "no",
        );
        // Trying a file out, asking for the version or ending it starts nothing.
        sure("sshd -t -f /etc/own\nsshd -D", "yes");
        sure("sshd -f /etc/own -T\nsshd -V", "yes");
        sure(
            "start-stop-daemon --stop --exec /usr/sbin/sshd -- -f /etc/own",
            "yes",
        );
        let wrapped = "start-stop-daemon -S --exec /usr/sbin/sshd --pidfile /run/x --";
        sure(&format!("{wrapped} -f /etc/own"), "no");
        // What stands in the command comes before the file.
        sure("sshd -oPermitRootLogin=no", "no");
        sure("sshd -o 'PermitRootLogin no' -E /var/log/x -D", "no");
        // What only the running system knows is said, and takes no part.
        let knows = "only the running system knows";
        let why = root("sshd -f \"$1\"").unwrap_err();
        assert!(why.contains("`$1`") && why.contains(knows), "{why}");
        for lines in ["sshd -D $1", "sshd -o \"PermitRootLogin $1\""] {
            let (_, unseen) = root(lines).unwrap();
            assert!(unseen.contains(knows), "{lines}: {unseen}");
        }
        let (first, unseen) = root("sshd\nsshd -p 23 -f /etc/own").unwrap();
        assert_eq!(first, "yes");
        assert!(unseen.contains("`/etc/own`"), "{unseen}");
    }

    /// OpenEmbedded's script makes the directory that the server wants first.
    #[test]
    fn a_directory_that_is_called_like_the_server_does_not_start_it() {
        let ssh = |lines: &str| {
            let little = started_by(lines);
            for tool in ["mkdir", "chmod", "systemctl", "pidof"] {
                little.file(format!("/usr/bin/{tool}").as_str(), 0o755, "\x7fELF");
            }
            read(&little)
        };
        let its = "mkdir /run/sshd\n chmod 0755 /run/sshd";
        let lines = format!("if [ ! -d /run/sshd ]; then\n {its}\nfi\nsshd -D");
        assert_eq!(ssh(&lines).open_ssh.unwrap().only, None);
        let lines =
            format!("[ -e /run/x ] || exit 0\nif [ ! -d /run/sshd ]; then\n {its}\nfi\nsshd -D");
        let only = ssh(&lines).open_ssh.unwrap().only.unwrap();
        assert!(only.contains("`[ -e /run/x ]` succeeds"), "{only}");
        // It is asked for its settings, with a file that a loop over its own
        // options may have left empty.
        let asks = "set -- $SSHD_OPTS --\nf=/etc/own\nwhile true; do\n case \"$1\" in\n \
                    -f) f=$2; shift 2 ;;\n --) break ;;\n *) shift ;;\n esac\ndone\n\
                    for key in $(sshd -G -f \"$f\" | cut -d' ' -f2); do ls $key; done";
        for lines in [format!("{asks}\nsshd -D"), "sshd -G -f --\nsshd -D".into()] {
            let open_ssh = ssh(&lines).open_ssh.unwrap();
            assert_eq!(open_ssh.only, None, "{lines}");
            assert!(open_ssh.value("permitrootlogin").unwrap().is("yes"));
        }
        // Neither is one of these a server, where there is none.
        let little = Little::new();
        little
            .file("/bin/sh", 0o755, "")
            .file("/sbin/init", 0o755, "#!/bin/sh\nsystemctl restart sshd\n")
            .file("/usr/bin/systemctl", 0o755, "\x7fELF");
        assert!(read(&little).open_ssh.is_none());
    }

    /// Why it is not started each time is only said where that is so.
    #[test]
    fn what_starts_it_may_all_be_under_conditions() {
        let only = |lines: &str| read(&started_by(lines)).open_ssh.unwrap().only;
        for (lines, wanted) in [
            // One of the two is run each time.
            ("if [ -e /run/x ]; then sshd -D; else sshd -D -e; fi", None),
            (
                "[ -e /run/x ] && sshd -D",
                Some("only where `[ -e /run/x ]` succeeds"),
            ),
            (
                "[ -e /run/x ] && sshd -D\n[ -e /run/y ] || sshd",
                Some("only where `[ -e /run/x ]` succeeds, or only where `[ -e /run/y ]` fails"),
            ),
            (
                "[ -e /run/x ] && sshd\n[ -e /run/y ] && sshd\n[ -e /run/z ] && sshd",
                Some("only where `[ -e /run/x ]` succeeds, or in 2 other cases"),
            ),
            (
                "own() { sshd -D; }",
                Some("only by a function `own` of `/sbin/init` that nothing is seen to call"),
            ),
            (
                "own() { sshd -D; }\n[ -e /run/x ] && sshd -D",
                Some("only where `[ -e /run/x ]` succeeds"),
            ),
        ] {
            assert_eq!(only(lines).as_deref(), wanted, "{lines}");
        }
    }

    /// Alpine has it built in three ways, and starts the one that is there.
    #[test]
    fn a_server_by_another_name_of_its_own_is_one() {
        let little = Little::new();
        little.file("/usr/sbin/sshd.pam", 0o755, "").file(
            "/etc/ssh/sshd_config",
            0o600,
            "PermitRootLogin yes\n",
        );
        let open_ssh = read(&little).open_ssh.unwrap();
        assert!(open_ssh.value("permitrootlogin").unwrap().is("yes"));
    }

    #[test]
    fn the_first_line_counts_and_files_are_read_in() {
        let little = Little::new();
        little
            .file("/usr/sbin/sshd", 0o755, "")
            .file(
                "/etc/ssh/sshd_config",
                0o644,
                "Include /etc/ssh/sshd_config.d/*.conf\n#PermitRootLogin yes\n\
                 PasswordAuthentication yes\nport=22\nBanner \"/etc/a b\" # why\n\
                 Match User dev\n  PasswordAuthentication yes\n  X11Forwarding yes\n\
                 Match all\nX11Forwarding no\n",
            )
            .file(
                "/etc/ssh/sshd_config.d/10-a.conf",
                0o644,
                "passwordauthentication no\nMatch Address 10.0.0.0/8\nPermitRootLogin yes\n",
            )
            .file(
                "/etc/ssh/sshd_config.d/20-b.conf",
                0o644,
                "PermitRootLogin no\n",
            );
        let ssh = read(&little).open_ssh.unwrap();
        assert!(ssh.value("passwordauthentication").unwrap().is("no"));
        // The condition ended with its file.
        assert!(ssh.value("permitrootlogin").unwrap().is("no"));
        assert_eq!(ssh.value("banner").unwrap().shown(), "/etc/a b");
        assert!(ssh.value("port").unwrap().is("22"));
        assert!(ssh.value("x11forwarding").unwrap().is("no"));
        let some: Vec<_> = ssh
            .for_some(&["passwordauthentication", "permitrootlogin"])
            .map(|line| line.only_for.clone().unwrap())
            .collect();
        assert_eq!(some, ["Address 10.0.0.0/8", "User dev"]);
    }

    #[test]
    fn settings_without_a_server_are_only_settings() {
        let little = Little::new();
        assert!(!read(&little).only_settings);
        little.file("/etc/ssh/sshd_config", 0o644, "");
        let ssh = read(&little);
        assert!(ssh.open_ssh.is_none() && ssh.dropbear.is_none() && ssh.only_settings);
        little.file("/usr/sbin/sshd", 0o755, "");
        assert!(read(&little).open_ssh.is_some());
    }

    #[test]
    fn dropbear_is_told_by_letters_or_by_openwrts_file() {
        let little = Little::new();
        little.file("/usr/sbin/dropbear", 0o755, "");
        assert!(read(&little).dropbear.unwrap().options.is_none());
        little.file(
            "/etc/inittab",
            0o644,
            "::respawn:/usr/sbin/dropbear -F -p 22 -sB\n",
        );
        assert_eq!(read(&little).dropbear.unwrap().options.unwrap(), "FpsB");
        little.file(
            "/etc/config/dropbear",
            0o644,
            "config dropbear\n\toption PasswordAuth 'off'\n\toption RootPasswordAuth 'on'\n\
             \toption RootLogin '0'\n",
        );
        assert_eq!(read(&little).dropbear.unwrap().options.unwrap(), "FpsBsw");
    }
}
