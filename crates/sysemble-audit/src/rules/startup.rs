//! What starts by itself.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashSet};
use std::io::BufRead;

use super::files::has_conditions;
use super::{finding, Verdict};
use crate::catalogue::Severity;
use crate::facts::contents::Content;
use crate::facts::kernel_line::KernelLine;
use crate::facts::loader::{command, Loaders};
use crate::facts::search::{self, Word};
use crate::facts::startup::decides;
use crate::facts::startup::hooks::{self, plain_lines};
use crate::facts::startup::starts::{ends_it, is_many_in_one, only_speaks, says_when};
use crate::facts::startup::{is_shell, stat_below, How, Started, TOLD_SO};
use crate::facts::Facts;
use crate::text::{counted, listed, sentence, shown};
use crate::tree::{name, tell, Nowhere};

pub(crate) fn first_program(facts: &Facts) -> Verdict {
    let first = &facts.startup.first;
    let Some(path) = &first.path else {
        return Verdict::of(vec![finding("/sbin/init", without_a_first(facts))]);
    };
    let what = shown(path);
    let told = match &first.told_by {
        Some(file) => format!(" The kernel is told to start it by `{}`.", shown(file)),
        None => String::new(),
    };
    let fails = |why: String| Verdict::of(vec![finding(&what, format!("{why}{told}"))]);
    let Some(real) = &first.runs else {
        return fails(match &first.broken {
            Some(Nowhere::Missing(at)) if at != path => {
                format!("It leads to `{}`, which is not there.", shown(at))
            }
            Some(Nowhere::Loop) => "It is a link that leads to itself.".to_string(),
            _ => "It is not there.".to_string(),
        });
    };
    match facts.tree.entry(real) {
        Ok(meta) if meta.starts() => {}
        Ok(meta) if meta.is_file() => {
            return fails("It may not be started by anybody.".to_string())
        }
        _ => return fails("It is not a file.".to_string()),
    }
    let loaders = Loaders::new(facts.tree);
    let content = facts
        .contents
        .programs
        .iter()
        .find(|(index, _)| facts.walk.entries[*index].path == *real)
        .map(|(_, content)| content);
    let why = match content {
        Some(Content::Elf(elf)) if !facts.fits(elf) => Some(format!(
            "It is for another processor ({}).",
            crate::elf::machine_name(elf.machine, elf.wide)
        )),
        Some(Content::Elf(elf)) => loaders.cannot_start(real, elf).map(|cannot| cannot.why),
        Some(Content::Damaged(why)) => Some(format!("It is a program, but {why}.")),
        Some(Content::Script(line)) => loaders.script_cannot_start(line),
        // The form for processors that cannot keep the memory of programs apart.
        None if begins_with_bflt(facts, real) => None,
        None => Some("It is neither a program nor a script.".to_string()),
    };
    let unread = loaders.unseen.borrow().clone();
    let mut verdict = match (why, &facts.machine_unsure) {
        (Some(why), _) => fails(why),
        // It may be the wrong one itself.
        (None, Some(unsure)) => Verdict::not_answered(unsure),
        (None, None) if what == "/init" && first.told_by.is_none() => {
            Verdict::of(Vec::new()).without(&unread).noting(
                "The kernel looks for `/init` only in an initial memory disk; from another disk \
                 it has to be told `init=/init`.",
            )
        }
        (None, None) => Verdict::of(Vec::new()).without(&unread),
    };
    for says in &facts.startup.before {
        verdict = verdict.noting(says.clone());
    }
    verdict
}

fn begins_with_bflt(facts: &Facts, real: &[u8]) -> bool {
    let mut head = [0; 4];
    let read = facts
        .tree
        .open(real)
        .and_then(|file| file.read_at(&mut head, 0));
    read.is_ok() && head == *b"bFLT"
}

/// What there is to say of a disk without a first program where the kernel looks
/// for one: `kernel_init` in its `init/main.c`.
fn without_a_first(facts: &Facts) -> String {
    let there = |path: &[u8]| {
        let stat = facts.tree.stat(path);
        stat.is_some_and(|(_, meta)| meta.starts())
    };
    let entries = facts.kernel_line.possible();
    let is_named = |entry: &KernelLine| entry.words.iter().any(|word| word.starts_with("init=/"));
    let told = match entries.iter().any(|(entry, _)| is_named(entry)) {
        true => {
            "one entry of the boot loader names another program, and whether the system starts \
             with that entry is not known"
        }
        false => "nothing on the disk tells the kernel to start another program first",
    };
    let mut why = format!("There is no `/sbin/init`, `/etc/init` or `/bin/init`, and {told}.");
    const SYSTEMD: &str = "/usr/lib/systemd/systemd";
    if there(SYSTEMD.as_bytes()) {
        why.push_str(&format!(
            " Only an initial memory disk with systemd in it starts `{SYSTEMD}` all the same."
        ));
    }
    if there(b"/bin/sh") {
        why.push_str(
            " A kernel that mounts the root itself starts `/bin/sh` then, and whoever sits there \
             is root.",
        );
    }
    why
}

/// Servers that let somebody log in and send everything as it is typed.
const PLAIN_LOGINS: &[&str] = &[
    "telnetd",
    "in.telnetd",
    "utelnetd",
    "rlogind",
    "in.rlogind",
    "rshd",
    "in.rshd",
    "rexecd",
    "in.rexecd",
    "ftpd",
    "in.ftpd",
    "vsftpd",
    "proftpd",
    "pure-ftpd",
    "bftpd",
];

/// Programs that connect the network with another program.
const CONNECTORS: &[&str] = &[
    "nc",
    "ncat",
    "netcat",
    "nc.traditional",
    "nc.openbsd",
    "socat",
    "tcpsvd",
    "tcpserver",
    "websocketd",
];

/// A shell in a browser.
const WEB_SHELLS: &[&str] = &["ttyd", "gotty", "shellinaboxd", "wetty"];

/// An editor or a notebook in a browser: each has a terminal in it.
const EDITORS: &[&str] = &[
    "code-server",
    "openvscode-server",
    "jupyter",
    "jupyter-lab",
    "jupyter-notebook",
    "jupyter-server",
];

/// The names this rule looks for, by what the programs do.
pub(crate) const LOOKED_FOR: &[(&str, &[&str])] = &[
    ("takes logins as they are typed", PLAIN_LOGINS),
    ("connects the network with another program", CONNECTORS),
    ("gives out a shell in a browser", WEB_SHELLS),
    ("gives out an editor with a terminal in a browser", EDITORS),
];

/// Code that stands in the command itself and connects a shell with the
/// network: `python3 -c 'import socket…["/bin/sh"]'`.
fn connects_a_shell(words: &[Vec<u8>]) -> bool {
    let has = |word: &[u8], parts: &[&str]| {
        let mut parts = parts.iter();
        parts.any(|part| word.windows(part.len()).any(|one| one == part.as_bytes()))
    };
    let network = ["socket", "Socket", "fsockopen", "net.connect", "/inet/tcp/"];
    let shell = [
        "/bin/sh",
        "/bin/bash",
        "/bin/ash",
        "\"sh\"",
        "'sh'",
        "pty.spawn",
        "sh -i",
    ];
    words
        .iter()
        .any(|word| has(word, &network) && has(word, &shell))
}

/// Whether it starts a program that runs code it is told in a word.
fn is_an_interpreter(one: &Started) -> bool {
    let runs = one.program.as_deref().map(name);
    let words = one.words.iter().map(|word| name(word));
    runs.into_iter()
        .chain(words)
        .any(decides::is_an_interpreter)
}

fn called(word: &[u8], list: &[&str]) -> bool {
    list.iter().any(|known| name(word) == known.as_bytes())
}

pub(crate) fn no_remote_shell(facts: &Facts) -> Verdict {
    let startup = &facts.startup;
    let mut search = Search {
        facts,
        on_disk: OnceCell::new(),
        buffer: Vec::new(),
        unread: Vec::new(),
        handed: BTreeSet::new(),
    };
    let mut findings = Vec::new();
    let mut seen = BTreeSet::new();
    let mut started = search.handed_out(&startup.started);
    // One that is started each time says more than the same in a branch.
    started.sort_by_key(|(one, ..)| one.only.is_some());
    for (index, (one, server, Gives { why, severity })) in started.iter().enumerate() {
        let what = format!("{}: {server}", shown(&one.by));
        if seen.insert(what.clone()) {
            let when = match one.when.text() {
                Some(when) => format!(" It is started when {when}."),
                None => String::new(),
            };
            // In another branch the same can be started as well.
            let same = started[index..].iter().filter(|(other, its, gives)| {
                (&other.by, its, &gives.why) == (&one.by, server, why) && other.when == one.when
            });
            let same: Vec<&Started> = same.map(|(one, ..)| *one).collect();
            let only = match &one.only {
                Some(only) if !only.starts_with("only") => says_when(only),
                _ => startup
                    .only_together(&same, None)
                    .map_or(String::new(), |only| says_when(&only)),
            };
            let asks = startup.conditions_of(one).says();
            let asks = asks.map_or(String::new(), |only| says_when(&only));
            let made = made_at_the_start(facts, &one.by);
            let why = format!("{why}{when}{only}{asks}{made}");
            let mut finding = finding(what, why);
            finding.severity = *severity;
            findings.push(finding);
        }
    }
    let mut unsure = Vec::new();
    for (one, server, _) in search.handed_out(&startup.perhaps) {
        let reader = one.only_if.unwrap_or_default();
        tell(&mut unsure, unread_by_anybody(&one.by, &server, reader));
    }
    // What cannot be followed command by command is searched for the names.
    for (path, how) in search.others() {
        for server in search.named_in(&path) {
            let what = format!("{}: {server}", shown(&path));
            if let Some(reader) = how.only_if {
                tell(&mut unsure, unread_by_anybody(&path, server, reader));
            } else if seen.insert(what.clone()) {
                let made = made_at_the_start(facts, &path);
                findings.push(finding(
                    what,
                    format!(
                        "The name stands in this file, which is started by itself. What the file \
                         does with it cannot be told by reading.{made}"
                    ),
                ));
            }
        }
    }
    if startup.started.is_empty() && startup.first.runs.is_none() {
        return Verdict::not_applicable(
            "Nothing starts by itself: there is no first program, and nothing in `/etc` or \
             `/usr/lib/systemd` that one would start.",
        );
    }
    let mut verdict = Verdict::of(findings).without(&startup.unseen);
    verdict = verdict.without(&search.unread).without(&unsure);
    if !search.handed.is_empty() {
        let handed: Vec<&String> = search.handed.iter().collect();
        verdict = verdict.noting(format!(
            "{} what comes over the network to a program: {}. What it does with that was not \
             looked at.",
            counted(handed.len(), "command hands", "commands hand"),
            listed(&handed, 3)
        ));
    }
    let writers: Vec<String> = startup.writers.iter().map(|path| shown(path)).collect();
    if !writers.is_empty() {
        verdict = verdict.noting(format!(
            "{} units at the start: {}; what they start is not known.",
            counted(writers.len(), "program writes", "programs write"),
            listed(&writers, 5)
        ));
    }
    for says in &startup.elsewhere {
        verdict = verdict.noting(sentence(says));
    }
    if let Some(says) = startup.without_a_name() {
        verdict = verdict.noting(sentence(&says));
    }
    let others = search.in_other_settings();
    if !others.is_empty() {
        verdict = verdict.noting(format!(
            "{} one of these programs like a command, and nobody is known here who reads that: \
             {}.",
            counted(others.len(), "file names", "files name"),
            listed(&others, 5)
        ));
    }
    if let Some(says) = &startup.instead {
        verdict = verdict.noting(says.clone());
    }
    let names = LOOKED_FOR
        .iter()
        .map(|(_, names)| names.len())
        .sum::<usize>();
    verdict = verdict.noting(format!(
        "Looked for were {names} programs by their names, such as `telnetd`, `nc` and `ttyd`: one \
         of another name that does the same is not noticed."
    ));
    if !startup.unknown() {
        return match startup.started.is_empty() {
            true => verdict.in_part("not one command that runs at boot was found"),
            false => verdict,
        };
    }
    // Nothing can be started that is not there.
    let first = shown(startup.first.path.as_deref().unwrap_or_default());
    let able = search.on_disk();
    if able.is_empty() {
        return verdict.noting(format!(
            "What `{first}` starts is not known here; no such server is on the disk."
        ));
    }
    verdict.in_part(&format!(
        "what `{first}` starts is not known here, and {} on the disk could be started",
        listed(able, 5)
    ))
}

/// The files of units that ask for something before they start.
pub(super) fn units_with_conditions<'a>(facts: &'a Facts) -> HashSet<&'a [u8]> {
    let units = facts.startup.units.found.values();
    let units = units.filter(|unit| has_conditions(unit));
    units.flat_map(|unit| unit.files()).collect()
}

/// Whoever looks for such a file need not find it, or finds another one.
fn made_at_the_start(facts: &Facts, path: &[u8]) -> String {
    let by = match facts.tree.told_by(path) {
        Some((by, false)) => by,
        _ => match facts.startup.made.get(path) {
            Some(by) => by.clone(),
            None => return String::new(),
        },
    };
    format!(" The file is made like this at every start by `{by}`.")
}

/// A file with one of the names in it that has an effect only if a program is
/// started for which nobody was found who does.
fn unread_by_anybody(path: &[u8], server: &str, reader: &str) -> String {
    if reader == TOLD_SO {
        return format!(
            "`{server}` stands in `{}`, which starts when the kernel is told a word for it, and \
             what the kernel is told is not known",
            shown(path)
        );
    }
    format!(
        "`{server}` stands in `{}`, which starts something once `{reader}` runs, and nothing was \
         found that starts that",
        shown(path)
    )
}

/// All the names the rule looks for.
fn servers() -> impl Iterator<Item = &'static str> {
    let all = LOOKED_FOR.iter().map(|(_, names)| *names);
    all.flatten().copied()
}

/// Those that are on the disk: by their own name, or inside of a program that
/// is many in one.
fn servers_on_disk(facts: &Facts) -> Vec<String> {
    let mut found = BTreeSet::new();
    let mut buffer = Vec::new();
    for entry in &facts.walk.entries {
        let its = name(&entry.path);
        let there = || {
            facts
                .tree
                .stat(&entry.path)
                .is_some_and(|(_, meta)| meta.starts())
        };
        if let Some(server) = servers().find(|server| server.as_bytes() == its) {
            if there() {
                found.insert(server);
            }
        } else if is_many_in_one(its) && entry.meta.starts() {
            // It has a list of their names in it.
            let Ok(file) = facts.tree.open(&entry.path) else {
                continue;
            };
            let _ = search::through(&file, &mut buffer, |bytes, _| {
                let parts = bytes.split(|b| *b == 0);
                let names = parts.filter_map(|part| servers().find(|s| s.as_bytes() == part));
                found.extend(names);
                None::<()>
            });
        }
    }
    found.into_iter().map(str::to_string).collect()
}

/// What a name is a part of.
fn is_a_letter(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_')
}

/// The server a text begins with the name of, as a word of its own.
fn begins_with(bytes: &[u8]) -> Option<&'static str> {
    let length = bytes.iter().take_while(|b| is_a_letter(**b)).count();
    servers().find(|server| server.as_bytes() == &bytes[..length])
}

/// The names in a script. One of two letters can be anything: that has to stand
/// where a program does, in quotes, behind a `/` or in front of an option.
fn names_in(bytes: &[u8], found: &mut BTreeSet<&'static str>) {
    let mut at = 0;
    while at < bytes.len() {
        let length = bytes[at..].iter().take_while(|b| is_a_letter(**b)).count();
        if let Some(server) = begins_with(&bytes[at..]) {
            let before = at.checked_sub(1).map(|before| bytes[before]);
            let behind = &bytes[at + length..];
            let quoted = matches!(before, Some(b'"' | b'\'' | b'/'))
                && matches!(behind.first(), Some(b'"' | b'\'' | b' ' | 0));
            if server.len() > 2 || quoted || behind.starts_with(b" -") {
                found.insert(server);
            }
        }
        at += length + 1;
    }
}

fn names_in_a_script(bytes: &[u8], found: &mut BTreeSet<&'static str>) {
    for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii_start) {
        let marks = [&b"#"[..], b"--", b"//"];
        if !marks.iter().any(|mark| line.starts_with(mark)) {
            names_in(line, found);
        }
    }
}

/// Every place of a sign: programs are large, and the standard library is fast
/// at this.
fn each_place(bytes: &[u8], sign: u8, mut look: impl FnMut(usize)) {
    let (mut rest, mut at) = (bytes, 0);
    while let Ok(passed @ 1..) = rest.skip_until(sign) {
        at += passed;
        if bytes[at - 1] == sign {
            look(at - 1);
        }
    }
}

/// The commands in a compiled program, which is full of words that mean
/// nothing: only `/usr/sbin/x` or `x -l` is one, by itself or in a line of
/// shell.
fn commands_in(bytes: &[u8], found: &mut BTreeSet<&'static str>) {
    let ends = |byte: Option<&u8>| {
        byte.is_none_or(|b| b.is_ascii_whitespace() || b"\0\"'`;|&()<>=".contains(b))
    };
    // Where a word that ends here begins.
    let begin = |end: usize, part: fn(u8) -> bool| {
        end - bytes[..end].iter().rev().take_while(|b| part(**b)).count()
    };
    let before = |at: usize| at.checked_sub(1).and_then(|at| bytes.get(at));
    let mut named: Vec<&'static str> = Vec::new();
    each_place(bytes, b'/', |slash| {
        let behind = &bytes[slash + 1..];
        let there = bytes[..slash].ends_with(b"bin");
        if let Some(server) = there.then(|| begins_with(behind)).flatten() {
            let path = begin(slash, |b| is_a_letter(b) || b == b'/');
            if bytes[path] == b'/' && ends(before(path)) && ends(behind.get(server.len())) {
                named.push(server);
            }
        }
    });
    each_place(bytes, b'-', |dash| {
        let letter = bytes.get(dash + 1).is_some_and(u8::is_ascii_alphabetic);
        if !letter || !bytes[..dash].ends_with(b" ") {
            return;
        }
        let word = begin(dash - 1, is_a_letter);
        if ends(before(word)) {
            named.extend(begins_with(&bytes[word..dash - 1]));
        }
    });
    found.extend(named);
}

struct Search<'f> {
    facts: &'f Facts<'f>,
    /// Those of the servers that are on the disk.
    on_disk: OnceCell<Vec<String>>,
    /// For the files that are searched, one after the other.
    buffer: Vec<u8>,
    unread: Vec<String>,
    /// Programs that get what comes over the network, and are no shells.
    handed: BTreeSet<String>,
}

/// What a command gives to somebody on the network, and how much that weighs
/// when it is less than usual.
struct Gives {
    why: String,
    severity: Option<Severity>,
}

impl From<&str> for Gives {
    fn from(why: &str) -> Gives {
        Gives {
            why: why.to_string(),
            severity: None,
        }
    }
}

/// Whether a shell takes its commands from whoever is before it in a pipe: with
/// no file to read them from, and none among its words.
fn reads_commands(words: &[Vec<u8>]) -> bool {
    let mut behind = words.iter().skip(1);
    let is_told = |word: &Vec<u8>| !word.starts_with(b"-") || word == b"-c";
    !behind.any(is_told)
}

/// The file that a shell reads its commands from, where it has one:
/// `/bin/sh /opt/x.sh`. Then nobody on the network gives it any.
fn script_of(words: &[&[u8]]) -> Option<String> {
    let at = words.iter().position(|word| is_shell(name(word)))?;
    let next = words.get(at + 1)?;
    let is_a_file = !next.starts_with(b"-") && next.contains(&b'/') || next.ends_with(b".sh");
    is_a_file.then(|| shown(next))
}

/// Whether a server only hears this machine, by one of its words.
fn is_only_here(words: &[Vec<u8>]) -> bool {
    const BEFORE: &[&[u8]] = &[
        b"bind=",
        b"address=",
        b"--address=",
        b"--host=",
        b"--interface=",
    ];
    let here = |text: &[u8]| {
        [&b"localhost"[..], b"127.", b"::1", b"[::1]", b"lo"]
            .iter()
            .any(|one| text == *one || one.ends_with(b".") && text.starts_with(one))
    };
    words.iter().any(|word| {
        let mut parts = word.split(|b| *b == b',');
        parts.any(|part| {
            let value = BEFORE.iter().find_map(|start| part.strip_prefix(*start));
            // `TCP:localhost:23`
            let address = part
                .split(|b| *b == b':')
                .nth(1)
                .filter(|_| !part.starts_with(b":"));
            here(value.unwrap_or(part)) || address.is_some_and(here)
        })
    })
}

/// Whether a connector waits for others, and does not call somebody itself.
fn listens(connector: &[u8], words: &[Vec<u8>]) -> bool {
    let connector = name(connector);
    if connector == b"socat" {
        let waits = |word: &Vec<u8>| {
            let word = word.to_ascii_lowercase();
            let mut kind = word.split(|b| *b == b':');
            let kind = kind.next().unwrap_or_default();
            kind.ends_with(b"-listen") || kind.ends_with(b"-l") || kind.starts_with(b"udp-recv")
        };
        return words.iter().any(waits);
    }
    let is_nc = [
        &b"nc"[..],
        b"ncat",
        b"netcat",
        b"nc.traditional",
        b"nc.openbsd",
    ];
    let is_letters = |word: &&Vec<u8>| word.starts_with(b"-") && !word.starts_with(b"--");
    !is_nc.contains(&connector)
        || words.iter().any(|word| word == b"--listen")
        || words
            .iter()
            .filter(is_letters)
            // toybox writes it large, where it goes on listening.
            .any(|word| word.contains(&b'l') || word.contains(&b'L'))
}

/// All that stands in the words of a connector, each by itself: `EXEC:"su -",pty`
/// and `--sh-exec "/bin/bash -i"` have a whole command in one word.
fn parts_of(words: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let is_between = |b: &u8| matches!(b, b':' | b',') || b.is_ascii_whitespace();
    let parts = words.iter().flat_map(|word| word.split(is_between));
    parts
        .filter(|part| !part.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

/// The program that a connector starts for each connection, where its words say
/// so: `nc(1)`, `ncat(1)`, `socat(1)`, `tcpsvd(8)`.
fn started_for_each(connector: &[u8], words: &[Vec<u8>]) -> Option<Vec<u8>> {
    let first = |word: &[u8]| parts_of(&[word.to_vec()]).into_iter().next();
    let is_told = |word: &Vec<u8>| {
        let kind = word.split(|b| *b == b':').next().unwrap_or_default();
        let kind = kind.to_ascii_lowercase();
        word.contains(&b':') && [&b"exec"[..], b"system", b"shell"].contains(&&kind[..])
    };
    let of_nc = [&b"-e"[..], b"-c", b"--exec", b"--sh-exec"];
    match name(connector) {
        b"socat" => {
            let word = words.iter().find(|word| is_told(word))?;
            first(word.splitn(2, |b| *b == b':').nth(1)?)
        }
        b"tcpsvd" | b"tcpserver" | b"websocketd" => {
            words.iter().find(|word| word.starts_with(b"/")).cloned()
        }
        _ => {
            let at = words.iter().position(|word| of_nc.contains(&&word[..]))?;
            first(words.get(at + 1)?)
        }
    }
}

/// Whether one of these lets somebody in who has to say who he is: `login`, and
/// `su` for anybody but root. For root `su` is a shell.
fn asks_who(parts: &[Vec<u8>], as_root: bool) -> bool {
    let has = |called: &[u8]| parts.iter().any(|part| name(part) == called);
    has(b"login") && !parts.iter().any(|part| part == b"-f") || has(b"su") && !as_root
}

/// Whether one of these is a shell, or becomes one without asking for anything.
fn is_a_way_in(parts: &[Vec<u8>], as_root: bool) -> bool {
    let has = |called: &[u8]| parts.iter().any(|part| name(part) == called);
    let is_told = |word: &[u8]| parts.iter().any(|part| part == word);
    parts.iter().any(|part| is_shell(name(part)))
        || has(b"login") && is_told(b"-f")
        || has(b"su") && as_root && !is_told(b"-c")
}

impl<'f> Search<'f> {
    fn on_disk(&self) -> &[String] {
        self.on_disk.get_or_init(|| servers_on_disk(self.facts))
    }

    /// The commands among these that give somebody on the network a shell or a
    /// login, each with the program that does and how.
    fn handed_out<'s>(&mut self, all: &'s [Started]) -> Vec<(&'s Started, String, Gives)> {
        // `sh | nc -l -p 23`: the pipes a shell is a part of. One with a script
        // only sends out what that says.
        let shells = all.iter().filter(|one| {
            let first = one.words.first();
            first.is_some_and(|word| is_shell(name(word))) && reads_commands(&one.words)
        });
        let shells: HashSet<(&[u8], usize)> = shells.map(|one| (&one.by[..], one.pipe)).collect();
        let mut found = Vec::new();
        for one in all {
            let piped = shells.contains(&(&one.by[..], one.pipe));
            if let Some((server, why)) = self.hands_out(one, piped) {
                found.push((one, server, why));
            }
        }
        found
    }

    /// What is started and does not say so command by command: scripts for no
    /// shell, and programs. Those the rule looks for do not name themselves.
    fn others(&self) -> Vec<(Vec<u8>, How)> {
        let startup = &self.facts.startup;
        let scripts = startup.other_scripts.iter();
        let mut found: Vec<(Vec<u8>, How)> =
            scripts.map(|(path, how)| (path.clone(), *how)).collect();
        let is_one = |word: &[u8]| servers().any(|server| server.as_bytes() == name(word));
        let mut programs: BTreeSet<&Vec<u8>> = startup.first.runs.iter().collect();
        let mut themselves: BTreeSet<&Vec<u8>> = BTreeSet::new();
        for one in &startup.started {
            let Some(program) = &one.program else {
                continue;
            };
            programs.insert(program);
            if is_one(program) || one.words.iter().any(|word| is_one(word)) {
                themselves.insert(program);
            }
        }
        for program in programs.difference(&themselves) {
            let read = startup.scripts.contains(*program);
            let known = read || startup.other_scripts.contains_key(*program);
            if !known && !is_many_in_one(name(program)) {
                found.push((program.to_vec(), How::default()));
            }
        }
        found
    }

    /// The names that stand in a file. In a script lines of comment do not
    /// count; in a program only what is written like a command does, and in one
    /// that is many in one nothing.
    fn named_in(&mut self, path: &[u8]) -> BTreeSet<&'static str> {
        let mut found = BTreeSet::new();
        if let Some((_, text, _)) = self.facts.tree.written_then(path) {
            names_in_a_script(&text, &mut found);
            return found;
        }
        let Ok(file) = self.facts.tree.open(path) else {
            tell(
                &mut self.unread,
                format!("`{}` cannot be read", shown(path)),
            );
            return found;
        };
        let mut script = false;
        let mut read = search::through(&file, &mut self.buffer, |bytes, first| {
            script |= first && bytes.starts_with(b"#!");
            match script {
                true => names_in_a_script(bytes, &mut found),
                false => commands_in(bytes, &mut found),
            }
            None
        });
        if !script && !found.is_empty() {
            const MANY: [Word; 2] = [Word::new(b"BusyBox v"), Word::new(b"toybox")];
            read = search::through(&file, &mut self.buffer, |bytes, _| {
                MANY.iter().any(|word| word.is_in(bytes)).then_some(())
            });
        }
        match read {
            Ok(None) => {}
            Ok(Some(())) => found.clear(),
            Err(error) => tell(
                &mut self.unread,
                format!("`{}` cannot be read: {error}", shown(path)),
            ),
        }
        found
    }

    /// Files of settings that no way to start something is known to go through,
    /// and that have one of the programs on this disk in a command.
    fn in_other_settings(&mut self) -> Vec<String> {
        /// More text than that no system keeps for its settings.
        const MOST: u64 = 64 * 1024 * 1024;
        let (facts, mut ahead) = (self.facts, MOST);
        let mut found = Vec::new();
        if self.on_disk().is_empty() {
            return found;
        }
        for entry in &facts.walk.entries {
            let (path, meta) = (&entry.path, &entry.meta);
            let place = facts.tree.is_in(path, &["/etc", "/usr/local/etc"])
                || (facts.tree.is_in(path, &["/opt"]) && !meta.starts());
            let read = facts.startup.scripts.contains(path)
                || facts.startup.other_scripts.contains_key(path);
            if !place || !meta.is_file() || read || hooks::is_known(path) {
                continue;
            }
            if meta.size > ahead {
                found.push(format!("{} and more, not looked at", shown(path)));
                break;
            }
            ahead -= meta.size;
            let mut names = BTreeSet::new();
            let Ok(file) = facts.tree.open(path) else {
                continue;
            };
            let _ = search::through(&file, &mut self.buffer, |bytes, _| {
                plain_lines(bytes).for_each(|line| commands_in(line, &mut names));
                None::<()>
            });
            if names
                .iter()
                .any(|name| self.on_disk().iter().any(|there| there == name))
            {
                found.push(shown(path));
            }
        }
        found
    }

    /// Whether the program a word names is on the disk: only that one can be
    /// started.
    fn is_there(&self, one: &Started, at: usize) -> bool {
        let word = &one.words[at][..];
        let program = one.program.as_deref().map(name);
        if program.is_some_and(|its| its == name(word) || is_many_in_one(its)) {
            return true;
        }
        if word.starts_with(b"/") {
            let there = stat_below(self.facts.tree, &one.root, word);
            return there.is_some_and(|(_, meta)| meta.starts());
        }
        // Where a path begins that is not whole is only known once it runs.
        let somewhere = word.contains(&b'/') || word.contains(&b'$');
        let known = |server: &String| server.as_bytes() == name(word);
        command(self.facts.tree, word).is_some() || (somewhere && self.on_disk().iter().any(known))
    }
}

impl Search<'_> {
    /// Whether a command gives somebody on the network a shell or a login, by
    /// which program, and how.
    fn hands_out(&mut self, one: &Started, piped: bool) -> Option<(String, Gives)> {
        let first = one.words.first()?;
        // `exec 5<>/dev/tcp/10.0.0.1/4444; sh <&5`
        let to_the_network = one
            .words
            .iter()
            .chain(&one.to)
            .any(|word| word.starts_with(b"/dev/tcp/") || word.starts_with(b"/dev/udp/"));
        if to_the_network && one.words.iter().any(|word| is_shell(name(word))) {
            // Only these know such a path; for others it is a file that is not
            // there.
            let mut able = ["bash", "ksh", "ksh93"].iter();
            let is_able = able.any(|shell| command(self.facts.tree, shell.as_bytes()).is_some());
            let gives = match is_able {
                true => Gives::from("It connects a shell with the network by itself."),
                false => Gives {
                    why: "It is written to connect a shell with the network by `/dev/tcp`, which \
                          bash and ksh know, and neither is on the disk."
                        .to_string(),
                    severity: Some(Severity::Medium),
                },
            };
            return Some((shown(name(first)), gives));
        }
        if is_an_interpreter(one) && connects_a_shell(&one.words) {
            let why = "Code in this command connects a shell with the network.";
            return Some((shown(name(first)), why.into()));
        }
        if only_speaks(first) || ends_it(one) {
            return None;
        }
        // What a script of the same name tells the server stands in it.
        let startup = &self.facts.startup;
        let is_a_script = |program: &Vec<u8>| startup.only_has_the_name(program);
        if one.program.as_ref().is_some_and(is_a_script) {
            return None;
        }
        let server = |word: &[u8]| {
            let mut all = LOOKED_FOR.iter();
            all.any(|(_, names)| called(word, names))
        };
        let words = one.words.iter().enumerate();
        let known = words
            .clone()
            .find(|(at, word)| server(word) && self.is_there(one, *at));
        // Under another name: a link that leads to one of them.
        let known = known.map(|(at, word)| (at, &word[..])).or_else(|| {
            let program = one.program.as_deref().filter(|program| server(program))?;
            Some((0, program))
        });
        let (at, word) = known?;
        let server = shown(name(word));
        let after = &one.words[at + 1..];
        if called(word, CONNECTORS) && !goes_to_the_network(word, after) {
            return None;
        }
        if called(word, CONNECTORS) {
            // Behind it is a program to start for each connection.
            let parts = parts_of(after);
            let behind = parts.iter().find(|word| called(word, PLAIN_LOGINS));
            if is_only_here(after) {
                return None;
            }
            let given = is_a_way_in(&parts, one.as_root);
            let login = behind.map(|word| shown(name(word)));
            let login = login.or_else(|| {
                let asks = !given && asks_who(&parts, one.as_root);
                asks.then(|| server.clone())
            });
            if let Some(login) = login {
                let why = "It takes logins over the network without encryption.";
                return Some((login, why.into()));
            }
            if !given && !piped {
                let handed = started_for_each(word, after);
                self.handed.extend(handed.map(|program| {
                    format!("{} for {server} in {}", shown(&program), shown(&one.by))
                }));
                return None;
            }
            let words: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
            let gives = match script_of(&words).filter(|_| given) {
                Some(script) => Gives {
                    why: format!(
                        "It hands what comes over the network to `{script}`, without a password: \
                         what that does with it was not looked at."
                    ),
                    severity: Some(Severity::Medium),
                },
                None if listens(word, after) => {
                    "It connects a shell with the network: whoever reaches it needs no password."
                        .into()
                }
                None => "It connects a shell with another machine by itself: whoever has that one \
                         has this shell, without a password."
                    .into(),
            };
            return Some((server, gives));
        }
        if called(word, WEB_SHELLS) {
            let letters = |options: &[&str]| {
                after
                    .iter()
                    .any(|w| options.iter().any(|o| w == o.as_bytes()))
            };
            let safe = letters(&["-c", "--credential"]) && letters(&["-S", "--ssl", "-t", "--tls"]);
            // The last one encrypts and asks for a login unless told otherwise.
            let asks = server == "wetty" && letters(&["--ssl-key", "--ssl-cert"]);
            if safe || asks || (server == "shellinaboxd" && !letters(&["-t", "--disable-ssl"])) {
                return None;
            }
            // Another server on this machine lets people in, or nobody.
            let by_a_socket = server == "ttyd" && after.iter().any(|w| w.ends_with(b".sock"));
            if is_only_here(after) || by_a_socket || letters(&["--localhost-only"]) {
                return None;
            }
            let why =
                "It gives out a shell over the network, without encryption or without a password.";
            return Some((server, why.into()));
        }
        if called(word, EDITORS) {
            let why = self.is_open(&server, after, one.as_root)?;
            return Some((server, why.into()));
        }
        if encrypts(self.facts, &server, after, &mut self.unread) {
            return None;
        }
        // `telnetd -b 127.0.0.1`
        if is_only_here(after) {
            return None;
        }
        // `telnetd -l /bin/sh`: no login, the shell itself.
        let login = after
            .iter()
            .position(|word| word == b"-l")
            .and_then(|at| after.get(at + 1))
            .or_else(|| after.iter().find(|word| word.starts_with(b"-l/")))
            .map(|word| word.strip_prefix(b"-l").unwrap_or(word));
        let why = match login {
            Some(program) if is_shell(name(program)) => {
                "Whoever connects gets a shell, without a password."
            }
            _ => "It takes logins over the network without encryption.",
        };
        Some((server, why.into()))
    }
}

impl Search<'_> {
    /// Why an editor or a notebook in a browser is open to others, by its words
    /// and its settings. By itself each hears only this machine, and asks for a
    /// password or something like it.
    fn is_open(&mut self, server: &str, words: &[Vec<u8>], as_root: bool) -> Option<&'static str> {
        let words: Vec<String> = words.iter().map(|word| shown(word)).collect();
        let is_a_notebook = server.starts_with("jupyter");
        const SERVE: &[&str] = &["lab", "notebook", "server", "nbclassic"];
        let what = words.iter().find(|word| !word.starts_with('-'));
        if server == "jupyter" && !what.is_some_and(|what| SERVE.contains(&what.as_str())) {
            return None;
        }
        let told = options(&words);
        let own = told.iter().find(|(key, _)| key == "config");
        let mut files: Vec<String> = Vec::new();
        match (is_a_notebook, own) {
            (_, Some((_, file))) => files.push(file.clone()),
            (true, None) => {
                let places = ["/usr/etc/jupyter", "/usr/local/etc/jupyter", "/etc/jupyter"];
                let places = places
                    .into_iter()
                    .chain(as_root.then_some("/root/.jupyter"));
                files.extend(places.map(|place| format!("{place}/jupyter_*_config.*")));
            }
            (false, None) if as_root => {
                files.push(format!("/root/.config/{server}/config.yaml"));
            }
            _ => {}
        }
        let mut all: Vec<(String, String)> = Vec::new();
        for file in files {
            for path in self.facts.tree.glob(file.as_bytes(), &mut self.unread) {
                let text = self
                    .facts
                    .tree
                    .says(&path, 16 * 1024 * 1024, &mut self.unread);
                let text = text.unwrap_or_default();
                all.extend(settings(&String::from_utf8_lossy(&text)));
            }
        }
        // What stands behind the program counts more than its files.
        all.extend(told);
        let last = |wanted: &str| {
            let mut all = all.iter().rev();
            all.find(|(key, _)| key == wanted)
                .map(|(_, value)| &value[..])
        };
        let is_given = |key: &str| last(key).is_some_and(|value| value != "false");
        let address = match is_a_notebook {
            true => last("ip"),
            false => last("host").or_else(|| {
                let address = last("bind-addr")?;
                Some(address.rsplit_once(':').map_or(address, |(host, _)| host))
            }),
        };
        let address = address.unwrap_or_default().trim_matches(['[', ']']);
        let is_here = ["", "localhost", "::1"].contains(&address) || address.starts_with("127.");
        if is_here || !is_a_notebook && is_given("socket") {
            return None;
        }
        let asks = match server {
            "code-server" => last("auth") != Some("none"),
            "openvscode-server" => !is_given("without-connection-token"),
            _ => last("token") != Some("") || last("password").is_some_and(|word| !word.is_empty()),
        };
        let encrypts = is_given("cert") || last("certfile").is_some_and(|file| !file.is_empty());
        match (asks, encrypts) {
            (true, true) => None,
            (true, false) => Some(
                "It has a terminal in it that others get over the network, and the password for it \
                 goes there without encryption.",
            ),
            (false, _) => Some(
                "It has a terminal in it: whoever reaches it over the network has a shell, without \
                 a password.",
            ),
        }
    }
}

/// `ServerApp.ip` and `ip` are the same.
fn option(key: &str) -> String {
    let key = key.trim().trim_matches(['"', '\'']);
    key.rsplit('.').next().unwrap_or(key).to_ascii_lowercase()
}

/// `--ip=x`, `--ip x`, `--allow-root`
fn options(words: &[String]) -> Vec<(String, String)> {
    let mut words = words.iter().peekable();
    let mut found = Vec::new();
    while let Some(word) = words.next() {
        let Some(word) = word.strip_prefix("--") else {
            continue;
        };
        let (key, value) = match word.split_once('=') {
            Some((key, value)) => (key, value.to_string()),
            None => {
                let next = words.next_if(|next| !next.starts_with('-'));
                (word, next.cloned().unwrap_or_default())
            }
        };
        found.push((option(key), value));
    }
    found
}

/// `bind-addr: x`, `c.ServerApp.ip = 'x'`, `"ip": "x",`
fn settings(text: &str) -> Vec<(String, String)> {
    let lines = text.lines().filter_map(|line| {
        let line = line.split(" #").next().unwrap_or_default().trim();
        let at = line.find([':', '=']).filter(|_| !line.starts_with('#'))?;
        let value = line[at + 1..].trim().trim_end_matches(',');
        let value = value.trim_matches(['"', '\'']).to_string();
        Some((option(&line[..at]), value))
    });
    lines.collect()
}

/// Whether a connector uses the network: a socket can also be a file, and then
/// both ends are on this system. `nc(1)`, `ncat(1)`, `socat(1)`.
fn goes_to_the_network(connector: &[u8], words: &[Vec<u8>]) -> bool {
    if name(connector) == b"socat" {
        // What it connects stands before the first `:`, and most of it is on
        // this system.
        const HERE: &[&str] = &[
            "unix", "abstract", "exec", "system", "shell", "fd", "file", "open", "gopen", "create",
            "creat", "pipe", "fifo", "pty", "readline", "posixmq",
        ];
        return words.iter().any(|word| {
            let Some(end) = word.iter().position(|b| *b == b':') else {
                return false;
            };
            let kind = word[..end].to_ascii_lowercase();
            let first = kind.split(|b| *b == b'-').next().unwrap_or_default();
            let here = HERE.iter().any(|here| here.as_bytes() == first);
            !here && !kind.contains(&b'/') && !kind.contains(&b',')
        });
    }
    // Letters can be written as one word, up to one with a value of its own.
    const WITH_A_VALUE: &[u8] = b"ceGgIiMmoOPpqsTVwWXxZ";
    !words.iter().any(|word| match word.strip_prefix(b"-") {
        Some(b"-unixsock") => true,
        Some(letters) if !letters.starts_with(b"-") => {
            let mut own = letters.iter().take_while(|b| !WITH_A_VALUE.contains(b));
            own.any(|b| *b == b'U')
        }
        _ => false,
    })
}

/// Whether one of the servers for files is set up to take only encrypted
/// logins, or none at all.
fn encrypts(facts: &Facts, server: &str, words: &[Vec<u8>], unread: &mut Vec<String>) -> bool {
    let mut lines = |paths: &[&str]| -> Vec<Vec<String>> {
        let paths = paths.iter().map(|path| path.as_bytes());
        let files: Vec<Vec<u8>> = paths.flat_map(|p| facts.tree.glob(p, unread)).collect();
        let texts = files
            .iter()
            .filter_map(|path| facts.tree.says(path, 16 * 1024 * 1024, unread));
        let words = |line: &[u8]| -> Vec<String> {
            let line = shown(line).to_ascii_lowercase();
            let parts = line.split(|c: char| c.is_whitespace() || c == '=');
            parts.filter(|p| !p.is_empty()).map(String::from).collect()
        };
        texts
            .flat_map(|text| text.split(|b| *b == b'\n').map(words).collect::<Vec<_>>())
            .collect()
    };
    let has = |lines: &[Vec<String>], line: &[&str]| lines.iter().any(|one| one == line);
    match server {
        "vsftpd" => {
            let says = lines(&["/etc/vsftpd.conf", "/etc/vsftpd/*.conf"]);
            let only = !has(&says, &["force_local_logins_ssl", "no"]);
            (has(&says, &["ssl_enable", "yes"]) && only) || !has(&says, &["local_enable", "yes"])
        }
        "proftpd" => {
            let says = lines(&[
                "/etc/proftpd.conf",
                "/etc/proftpd/*.conf",
                "/etc/proftpd/conf.d/*",
            ]);
            // Without this line it takes the others too.
            let only = |one: &Vec<String>| one[0] == "tlsrequired" && one[1] != "off";
            has(&says, &["tlsengine", "on"]) && says.iter().any(|one| one.len() > 1 && only(one))
        }
        "pure-ftpd" => {
            // 1 takes both kinds.
            let only = |level: &str| ["2", "3"].contains(&level);
            let words: Vec<String> = words.iter().map(|word| shown(word)).collect();
            let said = words
                .iter()
                .enumerate()
                .any(|(at, word)| match word.as_str() {
                    "-Y" => words.get(at + 1).is_some_and(|level| only(level)),
                    word => word.strip_prefix("--tls=").is_some_and(only),
                });
            let says = lines(&["/etc/pure-ftpd/conf/TLS"]);
            said || says.iter().any(|one| one.len() == 1 && only(&one[0]))
        }
        _ => false,
    }
}
