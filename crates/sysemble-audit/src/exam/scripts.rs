//! The scripts that a start comes to, and what they name, read by a few lines of
//! the exam's own. An inittab, the first program itself, a unit: each can name a
//! script that lies anywhere, and that one the next. What is done by one of them is
//! done by no file that an administrator writes to, and a defect in such a file is
//! none where a script says the same after it, or where nobody reads the file.
//!
//! No script is run here in any sense. A word is taken for what it says, a variable
//! has each value that is put into it somewhere in the same script, and a function
//! each word that it is called with. So more can be found than is done; where
//! something hangs on a single command, it is one that is run in any case.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::system::{GoesOn, System, UNITS};
use crate::text::shown;
use crate::tree::{join, name, split, Found, Tree};

/// No script that is written by hand is longer, and no list for one.
const MOST: u64 = 1 << 20;
const LIST_MOST: u64 = 1 << 18;
/// So many of each are read.
const FILES_MAX: usize = 400;
/// So many values one word can have, and so many variables stand in each other.
const VALUES_MAX: usize = 50;
const DEEP: usize = 6;
/// So often one script is asked for the values of a variable.
const ASKED_MAX: usize = 20_000;

const INITTAB: &[u8] = b"/etc/inittab";
/// What BusyBox starts where there is no inittab.
const USUAL: &[u8] = b"/etc/init.d/rcS";
/// What an inittab does before the system is up, each once.
const AT_BOOT: [&str; 5] = ["sysinit", "bootwait", "boot", "wait", "once"];

/// One command as it stands in a script.
#[derive(Debug, Clone, Default)]
pub(super) struct Statement {
    /// Its words without the quotes around them, and without the files it writes to.
    pub words: Vec<String>,
    /// The same as it is written.
    pub text: String,
    /// It is run each time that its script is: it stands in no branch, no loop and
    /// no function, and nothing before it ends the script.
    is_sure: bool,
    /// The function that it stands in.
    function: Option<String>,
    /// The branches that it stands in: of which `if` or `case`, and the how many-th.
    branches: Vec<(usize, usize)>,
}

/// How the start comes to a script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Comes {
    /// Each time.
    Surely,
    /// Something that is started names it.
    Perhaps,
    /// It lies where scripts of a start are, or is named by one of those.
    Nobody,
}

/// A text that the start comes to.
#[derive(Debug, Clone)]
struct Script {
    path: Vec<u8>,
    text: String,
    statements: Vec<Statement>,
    comes: Comes,
}

/// Something that a script mounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mounting {
    /// The script, and its command as it stands there.
    pub by: Vec<u8>,
    pub text: String,
    pub at: String,
    /// `None` where it does not say of which kind it is.
    pub kind: Option<String>,
    pub options: Vec<String>,
    /// It does so at each start, all its words say what they mean, and the command
    /// stands there only once.
    pub is_sure: bool,
    /// The script is one that an inittab waits for, or the first program itself.
    pub is_first: bool,
}

#[derive(Debug, Default)]
pub(super) struct Scripts {
    scripts: Vec<Script>,
    /// Other texts that they name: what they read line by line, or hand on. Each with
    /// how the start comes to the first script that does.
    lists: Vec<(Vec<u8>, String, Comes)>,
}

/// A word of a shell, or what stands between two commands.
#[derive(Debug, PartialEq)]
enum Token {
    /// Without its quotes, and where it is.
    Word(String, usize, usize),
    /// A file that the command reads, `< x`, or one that it writes: `2>/dev/null`.
    File(Option<String>),
    /// `name()`
    Function(String),
    /// What only stands in front of the next command: `;`, `&`, a new line.
    Next,
    /// `;;`
    Branch,
    /// What the next one hangs on: `&&`, `||`.
    Hangs,
    Open,
    Close,
}

/// The words of a script. What is between quotes or in `$( … )` is a part of one.
fn tokens(text: &str) -> Vec<Token> {
    let letters: Vec<(usize, char)> = text.char_indices().collect();
    let at = |index: usize| letters.get(index).map_or(text.len(), |(at, _)| *at);
    let letter = |index: usize| letters.get(index).map(|(_, letter)| *letter);
    let mut found = Vec::new();
    // What a command is given to read stands below its line: `<<END`.
    let mut ends: VecDeque<String> = VecDeque::new();
    let mut index = 0;
    while let Some(now) = letter(index) {
        match now {
            '\\' if letter(index + 1) == Some('\n') => index += 2,
            '\n' => {
                found.push(Token::Next);
                index += 1;
                while let Some(end) = ends.pop_front() {
                    while index < letters.len() {
                        let line = text[at(index)..].lines().next().unwrap_or_default();
                        index += line.chars().count() + 1;
                        if line.trim() == end {
                            break;
                        }
                    }
                }
            }
            _ if now.is_whitespace() => index += 1,
            '#' => {
                while letter(index).is_some_and(|letter| letter != '\n') {
                    index += 1;
                }
            }
            ';' => {
                let is_double = letter(index + 1) == Some(now);
                found.push(if is_double {
                    Token::Branch
                } else {
                    Token::Next
                });
                index += 1 + usize::from(is_double);
            }
            '&' | '|' => {
                let is_double = letter(index + 1) == Some(now);
                found.push(if is_double { Token::Hangs } else { Token::Next });
                index += 1 + usize::from(is_double);
            }
            '(' => {
                let close = (index + 1..)
                    .find(|next| letter(*next) != Some(' '))
                    .unwrap_or(index);
                match (letter(close), found.pop()) {
                    (Some(')'), Some(Token::Word(name, ..))) => {
                        found.push(Token::Function(name));
                        index = close;
                    }
                    (_, last) => {
                        found.extend(last);
                        found.push(Token::Open);
                    }
                }
                index += 1;
            }
            ')' => {
                found.push(Token::Close);
                index += 1;
            }
            _ => {
                let from = index;
                let (word, file, next) = word_at(&letters, index);
                index = next.max(index + 1);
                match file {
                    None => found.push(Token::Word(word, at(from), at(index))),
                    Some(goes) => {
                        // The file stands behind the sign, or behind a space.
                        let mut its = word;
                        if its.is_empty() {
                            while letter(index).is_some_and(|letter| " \t".contains(letter)) {
                                index += 1;
                            }
                            let (word, _, next) = word_at(&letters, index);
                            (its, index) = (word, next.max(index));
                        }
                        match goes {
                            Goes::In => found.push(Token::File(Some(its))),
                            Goes::Out => found.push(Token::File(None)),
                            Goes::Below => ends.push_back(its),
                        }
                    }
                }
            }
        }
    }
    found
}

/// What a sign in front of the name of a file says of it: `<`, `>`, and `<<` for a
/// text that stands below.
#[derive(Clone, Copy)]
enum Goes {
    In,
    Out,
    Below,
}

/// The word that begins here, without its quotes; where it has such a sign only what
/// stands behind it; and where it ends.
fn word_at(letters: &[(usize, char)], from: usize) -> (String, Option<Goes>, usize) {
    let letter = |index: usize| letters.get(index).map(|(_, letter)| *letter);
    let (mut word, mut index) = (String::new(), from);
    let (mut quote, mut open) = (None, 0);
    let mut file = None;
    while let Some(now) = letter(index) {
        match (quote, now) {
            (Some('\''), '\'') | (Some('"'), '"') if open == 0 => quote = None,
            (Some('\''), _) => word.push(now),
            (_, '\\') => {
                word.extend(letter(index + 1).filter(|next| *next != '\n'));
                index += 1;
            }
            (None, '\'' | '"') if open == 0 => quote = Some(now),
            (_, '$') if letter(index + 1).is_some_and(|next| "({".contains(next)) => {
                word.push(now);
                word.extend(letter(index + 1));
                open += 1;
                index += 1;
            }
            (_, '(' | '{') if open > 0 => {
                word.push(now);
                open += 1;
            }
            (_, ')' | '}') if open > 0 => {
                word.push(now);
                open -= 1;
            }
            (_, '`') => {
                word.push(now);
                let end = (index + 1..letters.len()).find(|next| letter(*next) == Some('`'));
                let end = end.unwrap_or(letters.len());
                word.extend(letters[index + 1..end].iter().map(|(_, letter)| *letter));
                word.push(now);
                index = end;
            }
            (None, '<' | '>') if open == 0 => {
                // `2>&1`, `>>x`, `<<-END`
                file = Some(match (now, letter(index + 1)) {
                    ('<', Some('<')) => Goes::Below,
                    ('<', _) => Goes::In,
                    _ => Goes::Out,
                });
                while letter(index + 1).is_some_and(|next| "<>&-|".contains(next)) {
                    index += 1;
                }
                word.clear();
            }
            (None, _) if open == 0 && (now.is_whitespace() || ";&|()".contains(now)) => break,
            _ => word.push(now),
        }
        index += 1;
    }
    (word, file, index)
}

/// Words that only stand in front of a command, those that begin something with
/// more commands in it, and those that end it.
const IN_FRONT: [&str; 6] = ["then", "do", "else", "elif", "!", "time"];
const BEGINS: [&str; 7] = ["if", "while", "until", "for", "case", "select", "{"];
const ENDS: [&str; 4] = ["fi", "done", "esac", "}"];

/// What a shell is told that only hands a command on.
const HANDS_ON: [&str; 8] = [
    "busybox", "command", "exec", "nice", "nohup", "setsid", "sudo", "env",
];

fn statements(text: &str) -> Vec<Statement> {
    let mut found = Vec::new();
    let (mut deep, mut apart) = (0_usize, 0_usize);
    let (mut hangs, mut is_over) = (false, false);
    // Those that are open, and how deep each began.
    let mut functions: Vec<(String, usize)> = Vec::new();
    let (mut branches, mut choices): (Vec<(usize, usize)>, usize) = (Vec::new(), 0);
    let mut named: Option<String> = None;
    let mut words: Vec<(String, usize, usize)> = Vec::new();
    for token in tokens(text).into_iter().chain([Token::Next]) {
        let hangs_on_this = match token {
            Token::Word(word, from, to) => {
                words.push((word, from, to));
                continue;
            }
            Token::File(file) => {
                // A command by itself here: what is read there is no word of any.
                found.extend(file.map(|file| Statement {
                    words: vec!["<".to_string(), file],
                    ..Statement::default()
                }));
                continue;
            }
            Token::Function(name) => {
                named = Some(name);
                words.clear();
                continue;
            }
            Token::Hangs => true,
            Token::Next | Token::Branch | Token::Open | Token::Close => false,
        };
        let mut rest = &words[..];
        while let Some(((word, ..), others)) = rest.split_first() {
            if ["fi", "esac"].contains(&&word[..]) {
                branches.pop();
            }
            if let ("else" | "elif", Some((_, branch))) = (&word[..], branches.last_mut()) {
                *branch += 1;
            }
            if ENDS.contains(&&word[..]) {
                deep = deep.saturating_sub(1);
                if functions.last().is_some_and(|(_, begins)| *begins == deep) {
                    functions.pop();
                }
            } else if BEGINS.contains(&&word[..]) {
                if let Some(name) = named.take_if(|_| word == "{") {
                    functions.push((name, deep));
                }
                deep += 1;
                if ["if", "case"].contains(&&word[..]) {
                    choices += 1;
                    branches.push((choices, 0));
                }
                // `for x in a b`, `case x in` and what stands behind them.
                if ["for", "case", "select"].contains(&&word[..]) {
                    break;
                }
            } else if !IN_FRONT.contains(&&word[..]) {
                break;
            }
            rest = others;
        }
        if let (Some((_, from, _)), Some((_, _, to))) = (rest.first(), rest.last()) {
            let one = Statement {
                words: rest.iter().map(|(word, ..)| word.clone()).collect(),
                text: text[*from..*to].to_string(),
                is_sure: deep + apart == 0 && !hangs && !is_over,
                function: functions.last().map(|(name, _)| name.clone()),
                branches: branches.clone(),
            };
            // `exec 2>/dev/console` only says where things go.
            let ends_it = match &one.words[0][..] {
                "exit" | "return" => true,
                "exec" => one.words.len() > 1,
                _ => false,
            };
            is_over |= one.is_sure && ends_it;
            found.push(one);
        }
        words.clear();
        hangs = hangs_on_this;
        match token {
            Token::Open => apart += 1,
            Token::Close => apart = apart.saturating_sub(1),
            Token::Branch => {
                if let Some((_, branch)) = branches.last_mut() {
                    *branch += 1;
                }
            }
            _ => {}
        }
    }
    found
}

/// `NAME=value`
fn set_by(word: &str) -> Option<(&str, &str)> {
    let (called, value) = word.split_once('=')?;
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let is_one = !called.is_empty() && !called.starts_with(|c: char| c.is_ascii_digit());
    (is_one && called.chars().all(is_name)).then_some((called, value))
}

impl Statement {
    /// Its words from the program on: without variables in front that are for it
    /// alone, and without one that only hands it on.
    fn command(&self) -> &[String] {
        let is_before = |word: &String| {
            let program = word.rsplit('/').next().unwrap_or(word);
            set_by(word).is_some() || HANDS_ON.contains(&program)
        };
        let from = self.words.iter().position(|word| !is_before(word));
        &self.words[from.unwrap_or(self.words.len())..]
    }

    /// The name of the program.
    fn program(&self) -> &str {
        let first = self.command().first().map_or("", String::as_str);
        first.rsplit('/').next().unwrap_or(first)
    }

    /// Whether both can be come to one after the other: in one function, and not in
    /// two branches of the same choice.
    fn goes_with(&self, other: &Statement) -> bool {
        let is_other = |(choice, branch): &(usize, usize)| {
            let mut all = other.branches.iter();
            all.any(|(its, one)| its == choice && one != branch)
        };
        self.function == other.function && !self.branches.iter().any(is_other)
    }

    /// What a shell is given to do: `sh -c "…"`.
    fn for_a_shell(&self) -> Option<&str> {
        let is_one = ["sh", "bash", "ash", "dash"].contains(&self.program());
        let mut words = self.command().iter().filter(|_| is_one);
        words.find(|word| word.starts_with('-') && word.ends_with('c'))?;
        words.next().map(String::as_str)
    }
}

impl Script {
    fn of(path: Vec<u8>, text: String, comes: Comes) -> Script {
        let mut all = match &path[..] == INITTAB {
            true => of_an_inittab(&text),
            false if is_of_a_unit(&path) => of_a_unit(&text),
            false => statements(&text),
        };
        // What is given to another shell is done as if it stood here.
        let mut from = 0;
        while from < all.len() && all.len() < 100_000 {
            if let Some(more) = all[from].for_a_shell().map(statements) {
                let outer = all[from].clone();
                all.extend(more.into_iter().map(|one| Statement {
                    is_sure: one.is_sure && outer.is_sure,
                    function: outer.function.clone(),
                    branches: outer.branches.clone(),
                    ..one
                }));
            }
            from += 1;
        }
        Script {
            path,
            text,
            statements: all,
            comes,
        }
    }

    /// The words that this script hands to a function at this place.
    fn handed_to(&self, function: &str, number: usize) -> Vec<&str> {
        let all = self.statements.iter().map(Statement::command);
        let calls = all.filter(|words| words.first().is_some_and(|first| first == function));
        let words = calls.filter_map(|words| words.get(number));
        words.map(String::as_str).collect()
    }

    /// Every value that this script puts into a variable.
    fn values(&self, called: &str) -> Vec<&str> {
        let mut found = Vec::new();
        for one in &self.statements {
            match &one.words[..] {
                [first, variable, among, values @ ..]
                    if first == "for" && variable == called && among == "in" =>
                {
                    found.extend(values.iter().map(String::as_str));
                }
                words => {
                    let sets = words.iter().filter_map(|word| set_by(word));
                    found.extend(
                        sets.filter(|(own, _)| *own == called)
                            .map(|(_, value)| value),
                    );
                }
            }
        }
        found
    }
}

/// Whoever fills in the variables of one script. What that one does not say, others
/// may: it reads them in, or is read in by them.
struct FillsIn<'s> {
    script: &'s Script,
    all: &'s [Script],
    /// How often a value may still be asked for.
    left: usize,
}

impl FillsIn<'_> {
    fn values(&self, called: &str, function: Option<&str>) -> Vec<String> {
        let own = std::iter::once(self.script);
        let all = own.chain(self.all);
        let found: Vec<&str> = match (called.parse::<usize>(), function) {
            (Ok(number), Some(function)) => {
                let all = self.all.iter();
                all.flat_map(|one| one.handed_to(function, number))
                    .collect()
            }
            // What the script itself is given.
            (Ok(_), None) => Vec::new(),
            _ => {
                let mut all = all.map(|one| one.values(called));
                all.find(|values| !values.is_empty()).unwrap_or_default()
            }
        };
        let found = found.into_iter().take(VALUES_MAX);
        found.map(str::to_string).collect()
    }

    /// Each text that a word can be, as far as the scripts say it.
    fn each(&mut self, word: &str, function: Option<&str>, deep: usize) -> Vec<String> {
        let Some(at) = word.find('$') else {
            return match word.contains('`') {
                true => Vec::new(),
                false => vec![word.to_string()],
            };
        };
        let (before, rest) = (&word[..at], &word[at + 1..]);
        let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let (called, usual, behind) = match rest.strip_prefix('{') {
            Some(inner) => {
                let Some((inner, behind)) = inner.split_once('}') else {
                    return Vec::new();
                };
                let end = inner.find(|c| !is_name(c)).unwrap_or(inner.len());
                let (called, more) = inner.split_at(end);
                let usual = more.strip_prefix(":-").or_else(|| more.strip_prefix('-'));
                if !more.is_empty() && usual.is_none() {
                    return Vec::new();
                }
                (called, usual, behind)
            }
            None => {
                let is_number = rest.starts_with(|c: char| c.is_ascii_digit());
                let end = match is_number {
                    true => 1,
                    false => rest.find(|c| !is_name(c)).unwrap_or(rest.len()),
                };
                (&rest[..end], None, &rest[end..])
            }
        };
        if called.is_empty() || deep >= DEEP || self.left == 0 {
            return Vec::new();
        }
        self.left -= 1;
        let mut values = self.values(called, function);
        values.extend(usual.map(str::to_string));
        let mut found = Vec::new();
        for value in values {
            for value in self.each(&value, function, deep + 1) {
                let whole = format!("{before}{value}{behind}");
                found.extend(self.each(&whole, function, deep + 1));
            }
            if found.len() > VALUES_MAX {
                break;
            }
        }
        found
    }

    /// What this script mounts and does not take away again.
    fn mounts(&mut self) -> Vec<Mounting> {
        let script = self.script;
        let mut found: Vec<(&Statement, Mounting)> = Vec::new();
        for one in &script.statements {
            let mut each = |word: &str| self.each(word, one.function.as_deref(), 0);
            match one.program() {
                "mount" => {
                    let Some(told) = told_to_mount(one.command()) else {
                        continue;
                    };
                    let is_plain = !one.text.contains(['$', '`', '\\'])
                        && script.text.matches(&one.text).count() == 1;
                    let kind = told.kind.as_ref().and_then(|kind| each(kind).pop());
                    let options: Vec<String> =
                        told.options.iter().flat_map(|word| each(word)).collect();
                    let options = options.iter().flat_map(|all| all.split(','));
                    let options: Vec<String> = options.map(|own| own.trim().to_string()).collect();
                    for at in each(&told.at).into_iter().filter(|at| at.starts_with('/')) {
                        let its = Mounting {
                            by: script.path.clone(),
                            text: one.text.clone(),
                            at: plain(&at),
                            kind: kind.clone(),
                            options: options.clone(),
                            is_sure: script.comes == Comes::Surely && one.is_sure && is_plain,
                            is_first: script.comes == Comes::Surely,
                        };
                        found.push((one, its));
                    }
                }
                "umount" => {
                    let words = one.command()[1..].iter();
                    let words = words.filter(|word| !word.starts_with('-'));
                    let gone: Vec<String> = words.flat_map(|word| each(word)).collect();
                    found.retain(|(by, its)| {
                        !by.goes_with(one) || !gone.iter().any(|at| plain(at) == its.at)
                    });
                }
                _ => {}
            }
        }
        found.into_iter().map(|(_, its)| its).collect()
    }
}

/// What a `mount` is told: where, of which kind, and its options.
#[derive(Default)]
struct Told {
    at: String,
    kind: Option<String>,
    options: Vec<String>,
}

fn told_to_mount(words: &[String]) -> Option<Told> {
    let mut told = Told::default();
    let mut plain = Vec::new();
    let mut words = words[1..].iter();
    while let Some(word) = words.next() {
        match &word[..] {
            "-t" | "--types" => told.kind = words.next().cloned(),
            "-o" | "--options" => told.options.extend(words.next().cloned()),
            "-L" | "-U" | "-T" | "-O" | "--label" | "--uuid" | "--fstab" => _ = words.next(),
            "--target" => plain.extend(words.next()),
            "-a" | "--all" | "--make-private" | "--make-rprivate" | "--make-shared"
            | "--make-rshared" => return None,
            _ if word.starts_with("-o") => told.options.push(word[2..].to_string()),
            _ if word.starts_with("-t") => told.kind = Some(word[2..].to_string()),
            _ if word.starts_with("--options=") => told.options.push(word[10..].to_string()),
            _ if word.starts_with("--types=") => told.kind = Some(word[8..].to_string()),
            _ if word.starts_with("--target=") => told.at = word[9..].to_string(),
            _ if word.starts_with('-') => {}
            _ => plain.push(word),
        }
    }
    if told.at.is_empty() {
        told.at = plain.pop()?.clone();
    }
    Some(told)
}

/// `//tmp/` is `/tmp`.
fn plain(at: &str) -> String {
    let parts = at.split('/').filter(|part| !part.is_empty());
    let parts: Vec<&str> = parts.collect();
    format!("/{}", parts.join("/"))
}

/// The commands of an inittab. Those before the system is up come each time.
fn of_an_inittab(text: &str) -> Vec<Statement> {
    let lines = text.lines().filter(|line| !line.starts_with('#'));
    let commands = lines.filter_map(|line| {
        let mut fields = line.splitn(4, ':').skip(2);
        let (action, command) = (fields.next()?, fields.next()?);
        let is_sure = AT_BOOT.contains(&action);
        let command = command.trim_start_matches(['-', '@']);
        let all = statements(command).into_iter();
        Some(all.map(move |one| Statement {
            is_sure: one.is_sure && is_sure,
            ..one
        }))
    });
    commands.flatten().collect()
}

/// Whether a file is a unit for a service, or dropped in beside one.
fn is_of_a_unit(path: &[u8]) -> bool {
    path.ends_with(b".service") || split(path).0.ends_with(b".service.d")
}

/// The commands of a unit of systemd. One that asks for something first may not be
/// started.
fn of_a_unit(text: &str) -> Vec<Statement> {
    let asks = |line: &str| line.starts_with("Condition") || line.starts_with("Assert");
    let is_sure = !text.lines().any(asks);
    let text = text.replace("\\\n", " ");
    let commands = text.lines().filter_map(|line| {
        let (key, command) = line.split_once('=')?;
        let starts = ["ExecStartPre", "ExecStart", "ExecStartPost"].contains(&key.trim());
        let command = command.trim_start_matches(['-', '@', ':', '+', '!', ' ']);
        starts.then(|| statements(command))
    });
    let commands = commands.flatten().map(|one| Statement {
        is_sure: one.is_sure && is_sure,
        ..one
    });
    commands.collect()
}

/// Where programs are that somebody calls by their name alone.
const PROGRAMS: [&str; 6] = [
    "/sbin",
    "/bin",
    "/usr/sbin",
    "/usr/bin",
    "/usr/local/sbin",
    "/usr/local/bin",
];

impl Scripts {
    pub fn of(tree: &Tree, system: &System) -> Scripts {
        let goes_on = system.first.as_ref().map(|first| first.goes_on);
        let has_inittab = tree.stat(INITTAB).is_some();
        // What is run at each start, what may be, and what else there is.
        let mut ahead: BTreeMap<Comes, VecDeque<Vec<u8>>> = BTreeMap::new();
        let mut sure: VecDeque<Vec<u8>> = VecDeque::new();
        match (&system.first, goes_on) {
            (Some(first), Some(GoesOn::Script)) => sure.push_back(first.real.clone()),
            (_, Some(GoesOn::Busybox)) if !has_inittab => sure.push_back(USUAL.to_vec()),
            (_, Some(GoesOn::Busybox | GoesOn::SystemV | GoesOn::Procd)) => {
                sure.push_back(INITTAB.to_vec());
            }
            (_, Some(GoesOn::Runit)) => sure.push_back(b"/etc/runit/1".to_vec()),
            (_, Some(GoesOn::Units)) => sure.extend(units(tree, &system.services)),
            _ => {}
        }
        ahead.insert(Comes::Surely, sure);
        let inside = |place: &str| -> Vec<Vec<u8>> {
            let names = tree.list(place.as_bytes()).into_iter();
            names.map(|name| join(place.as_bytes(), &name)).collect()
        };
        // Scripts with a number, those of a runlevel, jobs, and the files of the
        // others, each of which names what it starts.
        let mut perhaps: VecDeque<Vec<u8>> = VecDeque::new();
        for service in &system.services {
            perhaps.push_back(format!("/etc/init.d/{service}").into_bytes());
            perhaps.push_back(format!("/etc/init/{service}.conf").into_bytes());
        }
        if let Some(services) = &system.services_in {
            let each = inside(services).into_iter();
            perhaps.extend(each.map(|one| join(&one, b"run")));
        }
        for place in ["/etc/dinit.d", "/etc/finit.d", "/etc/local.d"] {
            perhaps.extend(inside(place));
        }
        perhaps.push_back(b"/etc/finit.conf".to_vec());
        perhaps.push_back(b"/etc/runit/2".to_vec());
        ahead.insert(Comes::Perhaps, perhaps);
        let usual = ["/etc/init.d", "/etc/rc.d", "/lib/preinit"];
        let others = [
            "/etc/inittab",
            "/etc/preinit",
            "/etc/rc.local",
            "/sbin/init",
        ];
        let others = others.iter().map(|path| path.as_bytes().to_vec());
        let usual = usual.into_iter().flat_map(inside).chain(others);
        ahead.insert(Comes::Nobody, usual.collect());
        let mut found = Scripts::default();
        let mut seen: BTreeSet<Vec<u8>> = BTreeSet::new();
        // The sure ones first, and all that comes of them.
        while let Some((comes, path)) = ahead
            .iter_mut()
            .find_map(|(comes, all)| Some((*comes, all.pop_front()?)))
        {
            let Some((real, meta)) = tree.stat(&path) else {
                continue;
            };
            let is_full = found.scripts.len() + found.lists.len() > FILES_MAX;
            if is_full || !meta.is_file() || meta.size > MOST || !seen.insert(real.clone()) {
                continue;
            }
            let Found::There(bytes) = tree.read(&real, MOST) else {
                continue;
            };
            if bytes.contains(&0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let script = Script::of(real, text, comes);
            for one in &script.statements {
                let named = named_in(tree, &script.path, one);
                for (program, is_run) in named.scripts {
                    let comes = match one.is_sure && is_run {
                        true => comes,
                        false => comes.max(Comes::Perhaps),
                    };
                    ahead.entry(comes).or_default().push_back(program);
                }
                for list in named.lists {
                    found.take(tree, list, comes, &seen);
                }
            }
            found.scripts.push(script);
        }
        found
    }

    /// A text that a script names and that is none itself.
    fn take(&mut self, tree: &Tree, path: Vec<u8>, by: Comes, scripts: &BTreeSet<Vec<u8>>) {
        let is_known = self.lists.iter().any(|(own, ..)| *own == path);
        if is_known || scripts.contains(&path) || self.lists.len() > FILES_MAX {
            return;
        }
        if let Found::There(bytes) = tree.read(&path, LIST_MOST) {
            if !bytes.contains(&0) {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                self.lists.push((path, text, by));
            }
        }
    }

    /// Everything they mount, in no order that counts.
    pub fn mounts(&self) -> Vec<Mounting> {
        let by_commands = self.scripts.iter().flat_map(|script| {
            let mut fills_in = FillsIn {
                script,
                all: &self.scripts,
                left: ASKED_MAX,
            };
            fills_in.mounts()
        });
        // `mount -a -T list`, and `while read what at kind options; do mount …`.
        let lists = self.lists.iter().filter(|(path, ..)| path != b"/etc/fstab");
        let by_lists = lists.flat_map(|(path, text, by)| {
            text.lines().filter_map(move |line| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                let [what, at, kind, options, ..] = fields[..] else {
                    return None;
                };
                let is_one = !what.starts_with('#') && at.starts_with('/');
                let is_kind = kind.chars().all(|c| c.is_ascii_alphanumeric());
                (is_one && is_kind).then(|| Mounting {
                    by: path.clone(),
                    text: line.to_string(),
                    at: plain(at),
                    kind: Some(kind.to_string()),
                    options: options.split(',').map(str::to_string).collect(),
                    is_sure: false,
                    is_first: *by == Comes::Surely,
                })
            })
        });
        by_commands.chain(by_lists).collect()
    }

    /// The files in which a word stands by itself, in a line that counts.
    pub fn that_say(&self, word: &str) -> Vec<Vec<u8>> {
        let says = |text: &str| {
            let lines = text.lines();
            let mut lines = lines.filter(|line| !line.trim_start().starts_with('#'));
            lines.any(|line| !places_of(line, word).is_empty())
        };
        let scripts = self.scripts.iter();
        let scripts = scripts.filter(|one| says(&one.text)).map(|one| &one.path);
        let lists = self.lists.iter().filter(|(_, text, _)| says(text));
        scripts
            .chain(lists.map(|(path, ..)| path))
            .cloned()
            .collect()
    }

    /// The texts of those that the start comes to.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        let started = self.scripts.iter();
        let started = started.filter(|one| one.comes != Comes::Nobody);
        started.map(|one| &one.text[..])
    }

    /// Whether one that the start comes to, or a list that it names, has this in a
    /// line that counts.
    pub fn speak_of(&self, what: &str) -> bool {
        let lists = self.lists.iter();
        let lists = lists.filter(|(.., by)| *by != Comes::Nobody);
        let lists = lists.map(|(_, text, _)| &text[..]);
        self.texts().chain(lists).any(|text| {
            let lines = text.lines();
            let mut lines = lines.filter(|line| !line.trim_start().starts_with('#'));
            lines.any(|line| line.contains(what))
        })
    }

    /// Whether the start comes to a program of this name by them.
    pub fn start(&self, program: &str) -> bool {
        let started = self.scripts.iter();
        let started = started.filter(|one| one.comes != Comes::Nobody);
        let mut all = started.flat_map(|one| &one.statements);
        all.any(|one| one.program() == program)
    }
}

/// Where a word stands by itself in a text: `panic` is not in `panic_on_oops`.
fn places_of(text: &str, word: &str) -> Vec<usize> {
    let is_part = |letter: Option<char>| letter.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let all = text.match_indices(word).map(|(at, _)| at);
    let by_itself = |at: &usize| {
        let (before, behind) = (&text[..*at], &text[at + word.len()..]);
        !is_part(before.chars().next_back()) && !is_part(behind.chars().next())
    };
    all.filter(by_itself).collect()
}

/// A text in which this word is another one.
pub(super) fn without(text: Vec<u8>, word: &str) -> Vec<u8> {
    let text = String::from_utf8_lossy(&text).into_owned();
    let (mut found, mut from) = (String::new(), 0);
    for at in places_of(&text, word) {
        found.push_str(&text[from..at]);
        found.push('x');
        from = at;
    }
    found.push_str(&text[from..]);
    found.into_bytes()
}

/// What a command names.
#[derive(Default)]
struct Named {
    /// Each with whether it is started or read in by that.
    scripts: Vec<(Vec<u8>, bool)>,
    /// Other texts.
    lists: Vec<Vec<u8>>,
}

fn named_in(tree: &Tree, by: &[u8], one: &Statement) -> Named {
    let mut named = Named::default();
    let reads_in = ["sh", "ash", "bash", "dash", ".", "source"].contains(&one.program());
    // `command=/usr/sbin/x`, which somebody else starts.
    let set = one.words.iter().filter_map(|word| set_by(word));
    let set = set.map(|(_, value)| (usize::MAX, value));
    let words = one.command().iter().map(String::as_str).enumerate();
    for (at, word) in words.chain(set.filter(|(_, value)| value.starts_with('/'))) {
        let is_run = at == 0 || at == 1 && reads_in;
        let mut paths: Vec<Vec<u8>> = Vec::new();
        let is_open = word.contains(['$', '`']);
        if word.starts_with('/') && !is_open {
            match word.contains(['*', '?', '[']) {
                true => paths = tree.glob(word.as_bytes(), &mut Vec::new()),
                false => paths.push(word.as_bytes().to_vec()),
            }
        } else if let Some((_, called)) =
            word.rsplit_once('/').filter(|(_, own)| !own.contains('$'))
        {
            // `./next`, `$(dirname $0)/next`, `"$d"/*`
            let beside = join(split(by).0, called.as_bytes());
            match called.contains(['*', '?', '[']) {
                true => paths = tree.glob(&beside, &mut Vec::new()),
                false => paths.push(beside),
            }
        } else if at == 0 && !is_open {
            let places = PROGRAMS
                .iter()
                .map(|place| join(place.as_bytes(), word.as_bytes()));
            paths.extend(places.filter(|path| tree.stat(path).is_some()).take(1));
        }
        for path in paths {
            let Some((real, meta)) = tree.stat(&path) else {
                continue;
            };
            if meta.is_directory() {
                // `run-parts /etc/start.d`
                let names = tree.list(&real).into_iter();
                let is_of_parts = name(&real).ends_with(b".d");
                let all = names.filter(|_| is_of_parts).map(|name| join(&real, &name));
                let all = all.filter(|path| is_a_script(tree, path));
                named.scripts.extend(all.map(|path| (path, false)));
            } else if is_a_script(tree, &real) || reads_in && at == 1 {
                named.scripts.push((real, is_run));
            } else if meta.is_file() {
                named.lists.push(real);
            }
        }
    }
    named
}

fn is_a_script(tree: &Tree, path: &[u8]) -> bool {
    let mut head = [0; 2];
    let read = tree.stat(path).filter(|(_, meta)| meta.is_file());
    let file = read.and_then(|(real, _)| tree.open(&real).ok());
    file.is_some_and(|file| file.read_at(&mut head, 0).is_ok_and(|read| read == 2))
        && head == *b"#!"
}

/// The units of these services, and what is dropped in beside them.
fn units(tree: &Tree, services: &BTreeSet<String>) -> Vec<Vec<u8>> {
    let mut found: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut more = Vec::new();
    for place in UNITS {
        for file in tree.list(place.as_bytes()) {
            let called = shown(&file);
            let path = join(place.as_bytes(), &file);
            let stem = called.strip_suffix(".service");
            if stem.is_some_and(|stem| services.contains(stem)) {
                found.entry(called).or_insert(path);
            } else if called
                .strip_suffix(".service.d")
                .is_some_and(|stem| services.contains(stem))
            {
                let names = tree.list(&path).into_iter();
                more.extend(names.map(|name| join(&path, &name)));
            }
        }
    }
    found.into_values().chain(more).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    /// Each command on a line of its own, `!` in front of one that is run in any
    /// case.
    fn told(text: &str) -> String {
        let one = |one: Statement| {
            let sure = if one.is_sure { "!" } else { "" };
            format!("{sure}{}", one.words.join("|"))
        };
        let all: Vec<String> = statements(text).into_iter().map(one).collect();
        all.join("; ")
    }

    #[test]
    fn a_script_is_read_command_by_command() {
        for (text, wanted) in [
            ("a b # c\nd", "!a|b; !d"),
            ("a \"b c\" 'd e' $f \"$(g h)\"", "!a|b c|d e|$f|$(g h)"),
            ("a > /x 2>&1 b; c 2>/dev/null", "!a|b; !c"),
            ("a && b || c; d", "!a; b; c; !d"),
            ("if a; then b; else c; fi; d", "a; b; c; !d"),
            ("for x in 1 2; do a $x; done; b", "for|x|in|1|2; a|$x; !b"),
            ("f() { a \"$1\"; }\nf b\n", "a|$1; !f|b"),
            ("f ()\n{\n  a\n}\nb", "a; !b"),
            (
                "case $1 in\n start) a;;\n *) b;;\nesac\nc",
                "case|$1|in; start; a; *; b; !c",
            ),
            ("(a; b); c", "a; b; !c"),
            ("a \\\n b\nc", "!a|b; !c"),
            ("a; exit 0; b", "!a; !exit|0; b"),
            ("[ -e x ] && exit; a", "![|-e|x|]; exit; !a"),
            ("cat <<END | a\nb c\nEND\nd", "!cat; !a; !d"),
            ("a=1 b c; d='x y'", "!a=1|b|c; !d=x y"),
            (
                "while read a; do b $a; done < /x; c",
                "read|a; b|$a; <|/x; !c",
            ),
            (
                "exec 2>/dev/console; a; exec b -c; d",
                "!exec; !a; !exec|b|-c; d",
            ),
            ("a | b & c", "!a; !b; !c"),
            ("a `b c` d", "!a|`b c`|d"),
        ] {
            assert_eq!(told(text), wanted, "{text}");
        }
    }

    fn mounts_of(text: &str) -> Vec<String> {
        let script = Script::of(b"/begin".to_vec(), text.to_string(), Comes::Surely);
        let scripts = Scripts {
            scripts: vec![script],
            ..Scripts::default()
        };
        let one = |one: Mounting| {
            let sure = if one.is_sure { "!" } else { "" };
            let kind = one.kind.unwrap_or_else(|| "-".to_string());
            format!("{sure}{} {kind} {}", one.at, one.options.join(","))
        };
        scripts.mounts().into_iter().map(one).collect()
    }

    #[test]
    fn what_a_script_mounts_is_found_in_each_way_to_say_it() {
        for (text, wanted) in [
            ("mount -t tmpfs -o nosuid,noexec t /tmp", &["!/tmp tmpfs nosuid,noexec"][..]),
            ("busybox mount -o nosuid LABEL=x /srv/", &["!/srv - nosuid"]),
            ("[ -d /srv ] && mount /dev/sda3 //srv -o nodev", &["/srv - nodev"]),
            (
                "for d in /tmp /var/tmp; do mount -t tmpfs -o nosuid t $d; done",
                &["/tmp tmpfs nosuid", "/var/tmp tmpfs nosuid"],
            ),
            ("D=/var; O=nosuid\nmount -o $O,nodev \"$x\" ${D}/log", &["/var/log - nosuid,nodev"]),
            (
                "m() { mount -t \"$1\" -o \"$3\" t \"$2\"; }\nm tmpfs /tmp nosuid\nm tmpfs /x noexec",
                &["/tmp tmpfs nosuid,noexec", "/x tmpfs nosuid,noexec"],
            ),
            ("mount --bind /a /b", &["!/b - "]),
            // The same words stand in a remark, and nobody runs that.
            ("# mount /dev/a /b\nmount /dev/a /b", &["/b - "]),
            ("sh -c 'mount -t tmpfs t /tmp'", &["!/tmp tmpfs "]),
            ("for at in /a /b; do\n\tmount -o $O x $at\ndone < /x", &["/a - ", "/b - "]),
            // It is there for a while only, or nobody can say where.
            ("mount /dev/a /mnt; cp /mnt/x /run; umount /mnt", &[]),
            ("if mount /dev/a /mnt; then umount /mnt; fi", &[]),
            // Another time than this, or another branch.
            (
                "case $1 in\nstart) mount /dev/a /srv;;\nstop) umount /srv;;\nesac",
                &["/srv - "],
            ),
            ("a() { mount /dev/a /srv; }\nb() { umount /srv; }\na", &["/srv - "]),
            ("if x; then umount /srv; else mount /dev/a /srv; fi", &["/srv - "]),
            ("if x; then mount /dev/a /srv; else umount /srv; fi", &["/srv - "]),
            ("mount /dev/a \"$(cat /run/x)\"", &[]),
            ("mount -a; mount --make-rprivate /; echo mount /a /b", &[]),
        ] {
            assert_eq!(mounts_of(text), wanted, "{text}");
        }
    }

    fn system_of(little: &Little) -> System {
        let root = little.path("/");
        let look = crate::look::Look {
            root: &root,
            system: None,
            partitions: &[],
            partition_ids: &[],
            beside: &[],
        };
        let ground = super::super::ground::Ground::of(&little.tree).unwrap();
        System::of(&little.tree, &look, &ground)
    }

    #[test]
    fn a_start_is_followed_from_one_script_to_the_next() {
        let little = Little::new();
        let script = |path: &str, lines: &str| {
            little.file(path, 0o755, format!("#!/bin/sh\n{lines}\n"));
        };
        little
            .file("/bin/busybox", 0o755, "\x7fELF\0")
            .link("/sbin/init", "../bin/busybox")
            .file(
                "/etc/inittab",
                0o644,
                "::sysinit:/box/begin\n::respawn:/box/serve -f\n",
            )
            .file(
                "/box/kernel.list",
                0o644,
                "kernel/sysrq 0\n# kernel/panic 1\n",
            )
            .file("/box/more", 0o644, "mount -t tmpfs t /srv\n");
        script(
            "/box/begin",
            "[ -x /box/a ] && /box/a\n. /box/more\nset-up\nfor s in /box/start.d/*; do $s; done",
        );
        script("/box/a", "while read k v; do echo $v > /proc/sys/$k; done < /box/kernel.list\n\"$(dirname $0)/b\" /box/kernel.list");
        script("/box/b", "sysctl -w kernel.panic_on_oops=1");
        script("/box/start.d/10-x", "mount -o nosuid /dev/sda3 /home");
        script("/box/serve", "watchdog /dev/watchdog");
        script("/usr/sbin/set-up", "mount -t tmpfs t /opt");
        script("/box/other", "mount -t tmpfs t /nowhere");
        let scripts = Scripts::of(&little.tree, &system_of(&little));
        let mut all: Vec<String> = scripts
            .scripts
            .iter()
            .map(|one| {
                let sure = if one.comes == Comes::Surely { "!" } else { "" };
                format!("{sure}{}", shown(&one.path))
            })
            .collect();
        all.sort();
        assert_eq!(
            all,
            [
                "!/box/begin",
                "!/box/more",
                "!/etc/inittab",
                "!/usr/sbin/set-up",
                "/box/a",
                "/box/b",
                "/box/serve",
                "/box/start.d/10-x",
            ]
        );
        let at: BTreeSet<String> = scripts.mounts().into_iter().map(|one| one.at).collect();
        assert_eq!(at, ["/home", "/opt", "/srv"].map(str::to_string).into());
        let say = |word: &str| -> Vec<String> {
            scripts
                .that_say(word)
                .iter()
                .map(|path| shown(path))
                .collect()
        };
        assert_eq!(say("sysrq"), ["/box/kernel.list"]);
        assert_eq!(say("panic"), [""; 0]);
        assert_eq!(say("panic_on_oops"), ["/box/b"]);
        assert!(scripts.start("watchdog") && !scripts.start("/dev/watchdog"));
    }

    #[test]
    fn a_word_that_stands_by_itself_is_made_another_one() {
        let of = |text: &str, word: &str| {
            String::from_utf8(without(text.as_bytes().to_vec(), word)).unwrap()
        };
        assert_eq!(
            of("p kernel/panic 1; p kernel/panic_on_oops 1", "panic"),
            "p kernel/xpanic 1; p kernel/panic_on_oops 1"
        );
        assert_eq!(of("a.b=1 a_b=2 ab", "b"), "a.xb=1 a_b=2 ab");
    }
}
