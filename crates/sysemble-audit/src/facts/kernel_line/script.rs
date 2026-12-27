//! The scripts of GRUB and U-Boot, as far as they decide which kernel is
//! started and what it is told.
//!
//! They are gone through as the boot loader does: variables are set, and of
//! the branches of an `if` the one is taken whose condition holds. Where that
//! cannot be known from the disk (which buttons are pressed, which firmware it
//! is) all of them are, and what they set is only one of several values.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// Commands inside of commands.
const DEEP: usize = 40;
/// A script that does more than this is not gone through to its end.
const STEPS_MAX: usize = 100_000;
/// All values that are set together.
const VALUES_MAX: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    /// A variable, and whether it stands in quotes: outside of them its value
    /// falls into words.
    Variable(String, bool),
}
type Word = Vec<Part>;

#[derive(Debug, Clone)]
enum Node {
    Command(Vec<Word>),
    /// Conditions with what is done when they hold, and what is done else.
    If(Vec<(Vec<Node>, Vec<Node>)>, Vec<Node>),
    /// `menuentry 'x' { … }`, `function x { … }`
    Group(Vec<Word>, Vec<Node>),
    Loop(Vec<Node>),
}

/// The word as it is written, when nothing in it stands for something else.
fn plain(word: &Word) -> &str {
    match &word[..] {
        [Part::Text(text)] => text,
        _ => "",
    }
}

enum Token {
    Word(Word),
    /// The end of a command: `;` or the end of the line, `&&`, `||`.
    End(&'static str),
}

fn tokens(text: &str) -> Vec<Token> {
    let letters: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut word: Option<Word> = None;
    let mut at = 0;
    fn put(word: &mut Option<Word>, letter: char) {
        let word = word.get_or_insert_default();
        match word.last_mut() {
            Some(Part::Text(text)) => text.push(letter),
            _ => word.push(Part::Text(letter.to_string())),
        }
    }
    let mut quote = None;
    while let Some(letter) = letters.get(at).copied() {
        at += 1;
        let next = letters.get(at).copied();
        match (quote, letter) {
            (Some(sign), letter) if letter == sign => quote = None,
            (Some('\''), letter) => put(&mut word, letter),
            (_, '\\') => {
                at += 1;
                match next {
                    Some('\n') | None => {}
                    Some(next) => {
                        // In quotes only a few signs lose their meaning by it.
                        if quote.is_some() && !"\"$\\".contains(next) {
                            put(&mut word, '\\');
                        }
                        put(&mut word, next);
                    }
                }
            }
            (None, '"' | '\'') => {
                quote = Some(letter);
                let word = word.get_or_insert_default();
                if word.is_empty() {
                    word.push(Part::Text(String::new()));
                }
            }
            (_, '$') => {
                let braces = next == Some('{');
                let start = at + usize::from(braces);
                let own = |c: &&char| match braces {
                    true => **c != '}' && **c != '\n',
                    false => c.is_ascii_alphanumeric() || **c == '_' || **c == '?',
                };
                let name: String = letters[start..].iter().take_while(own).collect();
                if name.is_empty() {
                    put(&mut word, '$');
                    continue;
                }
                at = start + name.chars().count() + usize::from(braces);
                let one = Part::Variable(name, quote.is_some());
                word.get_or_insert_default().push(one);
            }
            (Some(_), letter) => put(&mut word, letter),
            (None, '#') if word.is_none() => {
                while letters.get(at).is_some_and(|c| *c != '\n') {
                    at += 1;
                }
            }
            (None, '\n' | ';') => {
                found.extend(word.take().map(Token::Word));
                found.push(Token::End(";"));
            }
            (None, '&' | '|') if next == Some(letter) => {
                at += 1;
                found.extend(word.take().map(Token::Word));
                found.push(Token::End(if letter == '&' { "&&" } else { "||" }));
            }
            (None, letter) if letter.is_whitespace() => found.extend(word.take().map(Token::Word)),
            (None, letter) => put(&mut word, letter),
        }
    }
    found.extend(word.map(Token::Word));
    found.push(Token::End(";"));
    found
}

struct Parser {
    tokens: std::iter::Peekable<std::vec::IntoIter<Token>>,
    whole: bool,
}

impl Parser {
    /// The commands up to one of these words, and which of them it was.
    fn commands(&mut self, until: &[&str], deep: usize) -> (Vec<Node>, String) {
        let mut found: Vec<Node> = Vec::new();
        // `a && b`: `b` is only done when `a` went well.
        let mut only: Option<&str> = None;
        while let Some(token) = self.tokens.next() {
            let Token::Word(first) = token else {
                continue;
            };
            let word = plain(&first).to_string();
            if until.contains(&word.as_str()) {
                return (found, word);
            }
            if deep > DEEP {
                self.whole = false;
                return (found, String::new());
            }
            let mut end = ";";
            let node = match word.as_str() {
                "if" => {
                    let (mut branches, mut other) = (Vec::new(), Vec::new());
                    loop {
                        let (condition, _) = self.commands(&["then"], deep + 1);
                        let (body, stop) = self.commands(&["elif", "else", "fi"], deep + 1);
                        branches.push((condition, body));
                        match stop.as_str() {
                            "elif" => continue,
                            "else" => other = self.commands(&["fi"], deep + 1).0,
                            _ => {}
                        }
                        break;
                    }
                    Node::If(branches, other)
                }
                "while" | "until" | "for" => {
                    self.commands(&["do"], deep + 1);
                    Node::Loop(self.commands(&["done"], deep + 1).0)
                }
                _ => {
                    let mut words = vec![first];
                    let mut group = None;
                    if word == "{" {
                        words.clear();
                        group = Some(self.commands(&["}"], deep + 1).0);
                    }
                    while group.is_none() {
                        // It closes what is around the command.
                        let close = |token: &Token| matches!(token, Token::Word(word) if plain(word) == "}");
                        if until.contains(&"}") && self.tokens.peek().is_some_and(close) {
                            break;
                        }
                        match self.tokens.next() {
                            Some(Token::Word(word)) if plain(&word) == "{" => {
                                group = Some(self.commands(&["}"], deep + 1).0);
                            }
                            Some(Token::Word(word)) => words.push(word),
                            Some(Token::End(sign)) => {
                                end = sign;
                                break;
                            }
                            None => break,
                        }
                    }
                    match group {
                        Some(body) => Node::Group(words, body),
                        None => Node::Command(words),
                    }
                }
            };
            match (only.take(), found.pop()) {
                (Some("&&"), Some(before)) => {
                    found.push(Node::If(vec![(vec![before], vec![node])], Vec::new()));
                }
                (Some(_), Some(before)) => {
                    found.push(Node::If(vec![(vec![before], Vec::new())], vec![node]));
                }
                (_, before) => {
                    found.extend(before);
                    found.push(node);
                }
            }
            only = Some(end).filter(|end| *end != ";");
        }
        (found, String::new())
    }
}

/// One line of the menu.
#[derive(Debug, Clone, Default)]
pub(super) struct Entry {
    pub title: String,
    pub id: String,
    pub inside: Inside,
}

#[derive(Debug, Clone, Default)]
pub(super) enum Inside {
    /// What is done when it is chosen.
    Body(Body),
    Menu(Vec<Entry>),
    /// The entries of the Boot Loader Specification stand here.
    #[default]
    Others,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Body(Vec<Node>);

/// A kernel that is started, and the words it is told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Start {
    pub kernel: String,
    pub words: Vec<String>,
    pub device_tree: Option<String>,
    /// The files of its initial memory disk.
    pub memory: Vec<String>,
    /// The partitions that are looked for before.
    pub searches: Vec<String>,
    /// It is not known whether it comes to this.
    pub perhaps: bool,
}

/// What a file says that lies beside a script.
pub(super) type Beside<'r> = &'r dyn Fn(&str) -> Option<String>;
/// Whether a file of this name is seen, whatever is in it.
pub(super) type There<'r> = &'r dyn Fn(&str) -> bool;

/// A script while it is gone through.
#[derive(Default)]
pub(super) struct Script<'r> {
    pub variables: BTreeMap<String, String>,
    /// Those that were set where nobody knows whether it comes to that, with
    /// the values they had before.
    pub several: BTreeMap<String, BTreeSet<String>>,
    functions: BTreeMap<String, Rc<Vec<Node>>>,
    pub menu: Vec<Entry>,
    /// Kernels started without a menu.
    pub starts: Vec<Start>,
    /// The partitions GRUB surely looks for, as an fstab writes them.
    pub searches: Vec<String>,
    /// What a file beside the script says: `source`, `load_env`.
    pub beside: Option<Beside<'r>>,
    pub there: Option<There<'r>>,
    /// Files it surely reads, and that are not seen.
    pub missing: BTreeSet<String>,
    /// Blocks of the disk that it reads instead of a file.
    pub blocks: BTreeSet<String>,
    /// Files with a menu that it goes on with instead of its own, and whether it
    /// surely does: `configfile`.
    pub goes_on: Vec<(String, bool)>,
    /// The file U-Boot has in its memory.
    loaded: String,
    /// Those among them that look like an initial memory disk.
    memory: Vec<String>,
    steps: usize,
    /// How much was put into variables.
    filled: usize,
    pub whole: bool,
}

/// What a variable of GRUB's own holds is only known once it runs.
fn is_grubs_own(name: &str) -> bool {
    [
        "grub_platform",
        "grub_cpu",
        "root",
        "cmdpath",
        "net_default_mac",
        "net_default_ip",
        "chosen",
        "boot_once",
        "shim_lock",
        "secureboot",
    ]
    .contains(&name)
}

impl<'r> Script<'r> {
    pub fn new(beside: Option<Beside<'r>>) -> Script<'r> {
        Script {
            beside,
            whole: true,
            ..Script::default()
        }
    }

    pub fn run(&mut self, text: &str) {
        let nodes = self.parsed(text);
        let mut menu = Vec::new();
        self.go(&nodes, true, &mut menu, 0);
        self.menu.extend(menu);
    }

    fn parsed(&mut self, text: &str) -> Vec<Node> {
        let mut parser = Parser {
            tokens: tokens(text).into_iter().peekable(),
            whole: true,
        };
        let (nodes, _) = parser.commands(&[], 0);
        self.whole &= parser.whole;
        nodes
    }

    /// What an entry does when it is chosen.
    pub fn chosen(&self, body: &Body) -> Script<'r> {
        let mut inner = Script {
            variables: self.variables.clone(),
            functions: self.functions.clone(),
            beside: self.beside,
            there: self.there,
            whole: true,
            ..Script::default()
        };
        inner.go(&body.0, true, &mut Vec::new(), 1);
        inner
    }

    fn value(&self, name: &str) -> Option<String> {
        match self.variables.get(name) {
            Some(value) => Some(value.clone()),
            None if name.starts_with("feature_") => Some("y".to_string()),
            None if is_grubs_own(name) => None,
            None => Some(String::new()),
        }
    }

    /// The words of a command with the values of the variables in them, each with
    /// whether it is known, and whether all is known of what came to no word.
    fn known(&self, words: &[Word]) -> (Vec<(String, bool)>, bool) {
        let (mut out, mut nothing_lost) = (Vec::new(), true);
        for word in words {
            let (mut now, mut known): (Option<String>, bool) = (None, true);
            for part in word {
                match part {
                    Part::Text(text) => now.get_or_insert_default().push_str(text),
                    Part::Variable(name, quoted) => {
                        let value = self.value(name);
                        known &= value.is_some() && !self.several.contains_key(name);
                        let value = value.unwrap_or_else(|| format!("${{{name}}}"));
                        if *quoted {
                            now.get_or_insert_default().push_str(&value);
                            continue;
                        }
                        let mut parts = value.split(char::is_whitespace).peekable();
                        while let Some(part) = parts.next() {
                            if !part.is_empty() {
                                now.get_or_insert_default().push_str(part);
                            }
                            if parts.peek().is_some() {
                                out.extend(now.take().map(|now| (now, known)));
                            }
                        }
                    }
                }
            }
            nothing_lost &= known || now.is_some();
            out.extend(now.map(|now| (now, known)));
        }
        (out, nothing_lost)
    }

    fn filled_in(&self, words: &[Word]) -> Vec<String> {
        let (words, _) = self.known(words);
        words.into_iter().map(|(word, _)| word).collect()
    }

    /// Whether a condition holds; `None` when that is only known at the start.
    fn holds(&self, condition: &[Node]) -> Option<bool> {
        let Some(Node::Command(words)) = condition.last() else {
            return None;
        };
        let (words, nothing_lost) = self.known(words);
        let signs = words.iter().take_while(|(word, _)| word == "!").count();
        let (command, rest) = words[signs..].split_first()?;
        let result = match command.0.as_str() {
            "[" if nothing_lost => self.tests(match rest {
                [rest @ .., (end, _)] if end == "]" => rest,
                _ => rest,
            }),
            "test" if nothing_lost => self.test(rest),
            "true" => Some(true),
            "false" => Some(false),
            name if name.ends_with("load") => self.is_there(&words.last()?.0),
            _ => None,
        };
        result.map(|result| result == (signs % 2 == 0))
    }

    fn is_there(&self, file: &str) -> Option<bool> {
        // These lie beside the script, or nowhere.
        let mut names = ["grubenv", "custom.cfg", "Env.txt"].iter();
        if names.any(|end| file.ends_with(end)) {
            return self.beside.map(|beside| beside(file).is_some());
        }
        // Any other may be on a partition that is not seen.
        self.there.filter(|there| there(file)).map(|_| true)
    }

    /// What is in a file that it reads at this place.
    fn asked_for(&mut self, file: &str, certain: bool) -> Option<String> {
        let text = self.beside.and_then(|beside| beside(file));
        // GRUB makes that one when it has something to remember.
        if text.is_none() && certain && !file.ends_with("grubenv") {
            let of_these = match blocks_in(file) {
                Some(_) => &mut self.blocks,
                None => &mut self.missing,
            };
            of_these.insert(blocks_in(file).unwrap_or(file).to_string());
        }
        text
    }

    /// `[ a -o b -a c ]` of GRUB: `a`, or `b` and `c`. One side that is known can
    /// be enough. U-Boot has no `[`, and its `test` goes from left to right.
    fn tests(&self, words: &[(String, bool)]) -> Option<bool> {
        let both = |one: Option<bool>, other: Option<bool>, enough: bool| match (one, other) {
            _ if one == Some(enough) || other == Some(enough) => Some(enough),
            (Some(_), Some(_)) => Some(!enough),
            _ => None,
        };
        let (mut any, mut all) = (Some(false), Some(true));
        let mut start = 0;
        for end in 0..=words.len() {
            let sign = words.get(end).map(|(word, _)| word.as_str());
            // Behind one of these it is a text like any other.
            let is_text = end.checked_sub(1).is_some_and(|before| {
                ["=", "==", "!=", "-n", "-z"].contains(&words[before].0.as_str())
            });
            if sign.is_some_and(|sign| is_text || !["-a", "-o"].contains(&sign)) {
                continue;
            }
            all = both(all, self.test(&words[start..end]), false);
            start = end + 1;
            if sign != Some("-a") {
                any = both(any, all, true);
                all = Some(true);
            }
        }
        any
    }

    /// One test, with nothing joined to it.
    fn test(&self, words: &[(String, bool)]) -> Option<bool> {
        let signs = words.iter().take_while(|(word, _)| word == "!").count();
        let known = words.iter().all(|(_, known)| *known);
        let words: Vec<&str> = words[signs..].iter().map(|(word, _)| &word[..]).collect();
        let result = match words[..] {
            // U-Boot has the disk and its part before the file.
            ["-s" | "-f" | "-e", file] | ["-e", _, _, file] => self.is_there(file)?,
            _ if !known => return None,
            [] => false,
            ["-n", text] | [text] => !text.is_empty(),
            ["-z", text] => text.is_empty(),
            [one, "=" | "==", other] => one == other,
            [one, "!=", other] => one != other,
            // An empty word in front was nothing at all.
            ["=" | "==", other] => other.is_empty(),
            ["!=", other] => !other.is_empty(),
            _ => return None,
        };
        Some(result == (signs % 2 == 0))
    }

    fn set(&mut self, name: &str, value: String, certain: bool) {
        self.filled += name.len() + value.len();
        if self.filled > VALUES_MAX {
            self.whole = false;
            return;
        }
        if certain {
            self.several.remove(name);
        } else {
            let before = self.value(name).unwrap_or_default();
            let all = self.several.entry(name.to_string()).or_default();
            all.insert(before);
            all.insert(value.clone());
        }
        self.variables.insert(name.to_string(), value);
    }

    fn go(&mut self, nodes: &[Node], certain: bool, menu: &mut Vec<Entry>, deep: usize) {
        if deep > DEEP {
            self.whole = false;
            return;
        }
        for node in nodes {
            self.steps += 1;
            if self.steps > STEPS_MAX {
                self.whole = false;
                return;
            }
            match node {
                Node::If(branches, other) => {
                    let mut certain = certain;
                    let mut done = false;
                    for (condition, body) in branches {
                        match self.holds(condition) {
                            Some(true) => {
                                self.go(condition, certain, menu, deep + 1);
                                self.go(body, certain, menu, deep + 1);
                                done = true;
                                break;
                            }
                            Some(false) => {}
                            None => {
                                certain = false;
                                self.go(condition, false, menu, deep + 1);
                                self.go(body, false, menu, deep + 1);
                            }
                        }
                    }
                    if !done {
                        self.go(other, certain, menu, deep + 1);
                    }
                }
                Node::Loop(body) => self.go(body, false, menu, deep + 1),
                Node::Group(words, body) => self.group(words, body, certain, menu, deep),
                Node::Command(words) => {
                    let (words, nothing_lost) = self.known(words);
                    let known = nothing_lost && words.iter().all(|(_, known)| *known);
                    let words: Vec<String> = words.into_iter().map(|(word, _)| word).collect();
                    self.command(&words, certain, known, menu, deep);
                }
            }
        }
    }

    fn group(
        &mut self,
        words: &[Word],
        body: &[Node],
        certain: bool,
        menu: &mut Vec<Entry>,
        deep: usize,
    ) {
        let words = self.filled_in(words);
        let kind = words.first().map(String::as_str).unwrap_or_default();
        match kind {
            "menuentry" | "submenu" => {
                let mut entry = Entry::default();
                let mut rest = words[1..].iter();
                while let Some(word) = rest.next() {
                    match word.as_str() {
                        "--id" => entry.id = rest.next().cloned().unwrap_or_default(),
                        "--class" | "--users" | "--hotkey" | "--source" => {
                            rest.next();
                        }
                        word if word.starts_with("--id=") => entry.id = word[5..].to_string(),
                        word if word.starts_with("--") => {}
                        word if entry.title.is_empty() => entry.title = word.to_string(),
                        _ => {}
                    }
                }
                entry.inside = if kind == "submenu" {
                    let mut inner = Vec::new();
                    self.go(body, certain, &mut inner, deep + 1);
                    Inside::Menu(inner)
                } else {
                    Inside::Body(Body(body.to_vec()))
                };
                menu.push(entry);
            }
            "function" => {
                if let Some(name) = words.get(1) {
                    self.functions.insert(name.clone(), Rc::new(body.to_vec()));
                }
            }
            _ => self.go(body, certain, menu, deep + 1),
        }
    }

    /// `known`: nothing in its words is only known once it runs.
    fn command(
        &mut self,
        words: &[String],
        certain: bool,
        known: bool,
        menu: &mut Vec<Entry>,
        deep: usize,
    ) {
        let Some((first, rest)) = words.split_first() else {
            return;
        };
        let start = |kernel: &str, words: &[String], tree: Option<String>| Start {
            kernel: kernel.to_string(),
            words: words.to_vec(),
            device_tree: tree,
            memory: Vec::new(),
            searches: Vec::new(),
            perhaps: !certain,
        };
        match first.as_str() {
            "set" | "export" => {
                for word in rest {
                    if let Some((name, value)) = word.split_once('=') {
                        self.set(name, value.to_string(), certain && known);
                    }
                }
            }
            "increment" | "decrement" => {
                let step = if first == "increment" { 1 } else { -1 };
                for name in rest {
                    let value = self.value(name).unwrap_or_default().parse::<i64>();
                    if let Some(value) = value.ok().and_then(|value| value.checked_add(step)) {
                        self.set(name, value.to_string(), certain && known);
                    }
                }
            }
            "setenv" | "env" => {
                let rest = match first.as_str() {
                    "env" if rest.first().is_some_and(|word| word == "set") => &rest[1..],
                    "env" if rest.first().is_some_and(|word| word == "import") => {
                        let text = self.beside.and_then(|beside| beside(&self.loaded));
                        for (name, value) in grubenv(&text.unwrap_or_default()) {
                            self.set(&name, value.trim_end().to_string(), certain);
                        }
                        return;
                    }
                    "env" => return,
                    _ => rest,
                };
                let rest: Vec<&String> = rest.iter().filter(|word| *word != "-f").collect();
                if let Some((name, value)) = rest.split_first() {
                    let value: Vec<&str> = value.iter().map(|word| word.as_str()).collect();
                    self.set(name, value.join(" "), certain);
                }
            }
            "unset" => {
                for name in rest {
                    self.set(name, String::new(), certain);
                }
            }
            "load_env" => {
                let (file, only) = of_load_env(rest);
                let text = self.asked_for(file, certain);
                for (name, value) in grubenv(&text.unwrap_or_default()) {
                    if only.is_empty() || only.contains(&&name) {
                        self.set(&name, value, certain);
                    }
                }
            }
            "source" | "." => {
                // U-Boot has only the place in its memory where a file is.
                let named = rest.first().cloned().unwrap_or_default();
                let file = Some(&self.loaded).filter(|loaded| !loaded.is_empty());
                let file = file.cloned().unwrap_or(named);
                if let Some(text) = self.asked_for(&file, certain) {
                    let nodes = self.parsed(&text);
                    self.go(&nodes, certain, menu, deep + 1);
                }
            }
            // U-Boot: the commands are what these variables hold. What it has of
            // its own is on no disk, and may tell the kernel anything.
            "run" => {
                for name in rest {
                    let others = self.several.get(name).cloned().unwrap_or_default();
                    let own = self.value(name).unwrap_or_default();
                    let is_sure = certain && known && others.is_empty();
                    if own.is_empty() && others.is_empty() {
                        let told = self.value("bootargs").unwrap_or_default();
                        self.several
                            .insert("bootargs".to_string(), BTreeSet::from([told]));
                    }
                    for text in others.into_iter().chain([own]) {
                        let nodes = self.parsed(&text);
                        self.go(&nodes, is_sure, menu, deep + 1);
                    }
                }
            }
            "eval" => {
                let nodes = self.parsed(&rest.join(" "));
                self.go(&nodes, certain && known, menu, deep + 1);
            }
            name if name.ends_with("load") && !rest.is_empty() => {
                self.loaded.clone_from(&rest[rest.len() - 1]);
                // Only its name tells what it is for.
                let its = self.loaded.to_ascii_lowercase();
                if ["initrd", "initramfs", "ramdisk"]
                    .iter()
                    .any(|part| its.contains(part))
                {
                    self.memory.push(self.loaded.clone());
                }
            }
            "blscfg" => menu.push(Entry::default()),
            "configfile" | "normal" => {
                let file = rest.last().filter(|word| !word.starts_with("--"));
                self.goes_on
                    .extend(file.map(|file| (file.clone(), certain)));
            }
            "search" | "search.fs_uuid" | "search.fs_label" if certain && known => {
                self.searches.extend(looked_for(words));
            }
            "linux" | "linux16" | "linuxefi" | "kernel" => {
                if let Some((kernel, words)) = rest.split_first() {
                    self.starts.push(start(kernel, words, None));
                }
            }
            // Below another kernel, Xen: the first one is Linux.
            "module" | "module2" => {
                let own = rest.iter().find(|word| !word.starts_with("--"));
                let linux = own.is_some_and(|word| word.contains("linu"));
                let words = rest.iter().filter(|word| !word.starts_with("--")).skip(1);
                let words: Vec<String> = words.filter(|w| *w != "placeholder").cloned().collect();
                if let Some(kernel) = own.filter(|_| linux) {
                    self.starts.push(start(kernel, &words, None));
                } else if let Some(last) = self.starts.last_mut() {
                    // What comes behind Linux is for it.
                    last.memory.extend(own.cloned());
                }
            }
            "initrd" | "initrd16" | "initrdefi" => {
                if let Some(last) = self.starts.last_mut() {
                    let files = rest.iter().filter(|word| !word.starts_with("--"));
                    last.memory.extend(files.cloned());
                }
            }
            "devicetree" => {
                if let (Some(last), Some(tree)) = (self.starts.last_mut(), rest.first()) {
                    last.device_tree = Some(tree.clone());
                }
            }
            // U-Boot: what the kernel is told is a variable.
            "booti" | "bootz" | "bootm" | "bootefi" => {
                let told = self.value("bootargs").unwrap_or_default();
                let mut one = start("", &super::words(&told), None);
                one.perhaps |= self.several.contains_key("bootargs");
                one.memory.clone_from(&self.memory);
                self.starts.push(one);
            }
            name => {
                if let Some(body) = self.functions.get(name).cloned() {
                    for (index, word) in rest.iter().enumerate() {
                        self.variables.insert((index + 1).to_string(), word.clone());
                    }
                    self.go(&body, certain, menu, deep + 1);
                } else if let Some((name, value)) = name.split_once('=') {
                    self.set(name, value.to_string(), certain && known);
                }
            }
        }
    }
}

/// `search --fs-uuid --set=root 1234`: the first word that is no option, and none
/// of `--hint`. Which partition has a file is left out.
fn looked_for(words: &[String]) -> Option<String> {
    let (command, rest) = words.split_first()?;
    let is_one = |names: &[&str]| rest.iter().any(|word| names.contains(&word.as_str()));
    let key = if command == "search.fs_uuid" || is_one(&["--fs-uuid", "-u"]) {
        "UUID"
    } else if command == "search.fs_label" || is_one(&["--label", "-l"]) {
        "LABEL"
    } else {
        return None;
    };
    let mut rest = rest.iter();
    while let Some(word) = rest.next() {
        match word.as_str() {
            "--hint" | "-h" => drop(rest.next()),
            word if word.starts_with('-') || word.is_empty() => {}
            word => return Some(format!("{key}={word}")),
        }
    }
    None
}

/// `load_env -f /boot/any.cfg a b`: the file, and the only variables that are
/// taken from it. Without a file it is the one GRUB writes itself.
fn of_load_env(rest: &[String]) -> (&str, Vec<&String>) {
    let (mut file, mut only) = ("grubenv", Vec::new());
    let mut rest = rest.iter();
    while let Some(word) = rest.next() {
        match word.as_str() {
            "-f" | "--file" => file = rest.next().map_or(file, String::as_str),
            option if option.starts_with('-') => {
                file = option.strip_prefix("--file=").unwrap_or(file);
            }
            _ => only.push(word),
        }
    }
    (file, only)
}

/// `(hd0,gpt3)512+1`: a place on the disk that belongs to no file. On a file
/// system it cannot write to, GRUB remembers there.
fn blocks_in(file: &str) -> Option<&str> {
    let blocks = file.rsplit(')').next()?;
    let mut letters = blocks.bytes();
    let are_blocks = letters.all(|b| b.is_ascii_digit() || matches!(b, b'+' | b','));
    (are_blocks && blocks.contains('+')).then_some(blocks)
}

/// The variables GRUB keeps from one start to the next, and those in a file for
/// U-Boot.
fn grubenv(text: &str) -> Vec<(String, String)> {
    let lines = text.lines().filter(|line| !line.starts_with('#'));
    let pairs = lines.filter_map(|line| line.split_once('='));
    pairs
        .map(|(name, value)| (name.to_string(), value.replace("\\\\", "\\")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(entries: &[Entry]) -> String {
        let one = |entry: &Entry| match &entry.inside {
            Inside::Body(_) => format!("{}/{}", entry.title, entry.id),
            Inside::Menu(inner) => format!("{}({})", entry.title, menu(inner)),
            Inside::Others => "*".to_string(),
        };
        entries.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_menu_is_gone_through_as_the_boot_loader_does() {
        let text = "if [ -s $prefix/grubenv ]; then\n  load_env\nfi\n\
            if [ \"${next_entry}\" ] ; then set default=\"${next_entry}\"; else set default=\"${saved_entry}\"; fi\n\
            if [ x\"${feature_menuentry_id}\" = xy ]; then menuentry_id_option=\"--id\"; else menuentry_id_option=\"\"; fi\n\
            function gfx { set load=\"${1}\"; if [ \"$1\" = \"keep\" ]; then set more=vt=7; fi; }\n\
            if sleep --interruptible 5 ; then set timeout=1; fi\n\
            menuentry 'One two' --class os $menuentry_id_option 'one' { gfx keep\n linux /k1 root=/a \\\n quiet \"x=y z\" $more\n initrd /i }\n\
            submenu 'More' { menuentry \"Three\" { linux /k2 single; devicetree /x.dtb } }\nblscfg\n";
        let beside = |file: &str| {
            (file.ends_with("grubenv")).then(|| "# x\nsaved_entry=one\n####".to_string())
        };
        let mut script = Script::new(Some(&beside));
        script.run(text);
        assert_eq!(menu(&script.menu), "One two/one More(Three/) *");
        assert_eq!(script.variables["default"], "one");
        assert!(script.whole && !script.several.contains_key("default"));
        assert!(script.several.contains_key("timeout"));
        let Inside::Body(body) = &script.menu[0].inside else {
            panic!("an entry")
        };
        let start = script.chosen(body).starts.pop().unwrap();
        assert_eq!(start.kernel, "/k1");
        assert_eq!(start.words, ["root=/a", "quiet", "x=y z", "vt=7"]);
    }

    #[test]
    fn conditions_hold_or_do_not_or_are_not_known() {
        let mut script = Script::new(None);
        script.set("a", "x".to_string(), true);
        for (text, wanted) in [
            ("[ \"${a}\" = x ]", Some(true)),
            ("[ \"${a}\" != x ]", Some(false)),
            ("[ x$b = xy ]", Some(false)),
            ("[ -z \"$b\" ]", Some(true)),
            ("[ \"$b\" ]", Some(false)),
            ("[ $b = \"\" ]", Some(true)),
            ("! [ -n \"$a\" ]", Some(false)),
            ("test ! -n \"$a\"", Some(false)),
            ("[ \"$grub_platform\" = efi ]", None),
            ("[ -e /x ]", None),
            ("loadfont x", None),
            ("true", Some(true)),
            // Several in one: `-o` parts what `-a` joins, and `!` is for the next.
            ("[ -n \"$b\" -a \"$b\" = \"0\" ]", Some(false)),
            ("[ -n \"$a\" -a \"$a\" = \"x\" ]", Some(true)),
            ("[ \"$b\" = \"1\" -o \"$a\" = \"x\" ]", Some(true)),
            ("[ \"$b\" = \"1\" -o \"$b\" = \"2\" ]", Some(false)),
            ("[ ! -z \"$a\" -a ! \"$b\" ]", Some(true)),
            ("[ ! \"$a\" -o \"$a\" ]", Some(true)),
            ("[ \"$a\" -o \"$a\" -a \"$b\" ]", Some(true)),
            ("[ \"$a\" = \"-a\" ]", Some(false)),
            ("[ x$a = xx -a x$b = x ]", Some(true)),
            ("[ -n \"-1\" -a \"-1\" = \"-1\" ]", Some(true)),
            // One that is known can be enough, and else nobody knows.
            ("[ \"$b\" -a \"$grub_platform\" = efi ]", Some(false)),
            ("[ \"$grub_platform\" = efi -o \"$a\" ]", Some(true)),
            ("[ \"$a\" -a \"$grub_platform\" = efi ]", None),
            ("[ \"$b\" -o \"$grub_platform\" = efi ]", None),
            ("[ \"$a\" -a -e /x ]", None),
        ] {
            let nodes = script.parsed(text);
            assert_eq!(script.holds(&nodes), wanted, "{text}");
        }
    }

    /// What is put together from something nobody knows is not known either.
    #[test]
    fn a_value_is_only_known_with_all_that_is_in_it() {
        let mut script = Script::new(None);
        script.run("set a=$grub_platform\nset b=x$grub_cpu\nset c=plain\nset d=$a\n");
        for (name, known) in [("a", false), ("b", false), ("c", true), ("d", false)] {
            let nodes = script.parsed(&format!("[ \"${name}\" = plain ]"));
            let wanted = known.then_some(true);
            assert_eq!(script.holds(&nodes), wanted, "{name}");
        }
        // A kernel is none the less started where its place is not known.
        script.run("linux ($root)/vmlinuz root=/dev/sda1\n");
        assert!(!script.starts[0].perhaps);
    }

    #[test]
    fn a_counter_goes_up_and_down() {
        let mut script = Script::new(None);
        script.run("set a=2\ndecrement a\nset b=2\nincrement b\nset c=x\nincrement c\n");
        let value = |name: &str| script.variables[name].as_str();
        assert_eq!([value("a"), value("b"), value("c")], ["1", "3", "x"]);
    }

    #[test]
    fn a_script_of_uboot_says_what_the_kernel_is_told() {
        let mut script = Script::new(None);
        script.set("rootdev", "/dev/mmcblk0p2".to_string(), true);
        script.run(
            "# x\nsetenv overlay \"\"\nif test \"${console}\" = \"\"; then setenv console both; fi\n\
             setenv bootargs \"root=${rootdev} rootwait console=${console}\"\n\
             test -e mmc 0 x && setenv bootargs \"${bootargs} more\"\nload mmc 0 a b\nbooti a - b\n",
        );
        let start = script.starts.last().unwrap();
        assert!(start.perhaps);
        assert_eq!(
            start.words[..3],
            ["root=/dev/mmcblk0p2", "rootwait", "console=both"]
        );
    }

    #[test]
    fn a_file_with_variables_counts_from_where_it_is_taken_in() {
        let beside = |file: &str| {
            file.ends_with("armbianEnv.txt")
                .then(|| "rootdev=/dev/sda1\n".to_string())
        };
        for condition in [
            "test -e mmc 0 ${prefix}armbianEnv.txt",
            "load mmc 0 1 armbianEnv.txt",
        ] {
            let mut script = Script::new(Some(&beside));
            script.run(&format!(
                "setenv rootdev /dev/none\nif {condition}; then load mmc 0 1 /boot/armbianEnv.txt; \
                 env import -t 1 ${{filesize}}; fi\nsetenv bootargs root=${{rootdev}}\nbootz 1 2 3\n"
            ));
            let start = script.starts.last().unwrap();
            assert_eq!(start.words, ["root=/dev/sda1"], "{condition}");
            assert!(!start.perhaps, "{condition}");
        }
    }

    #[test]
    fn any_script_comes_to_an_end() {
        let mut state = 3u32;
        let parts = [
            "if ",
            "then ",
            "fi ",
            "{ ",
            "} ",
            "menuentry x ",
            "$a",
            "${",
            "'",
            "\"",
            "\\",
            "\n",
            ";",
            "set a=$a$a ",
            "function f ",
            "f ",
            "&& ",
            "|| ",
            "while ",
            "do ",
            "done ",
            "[ -n x ] ",
            "else ",
        ];
        for _ in 0..3000 {
            let text: String = (0..60)
                .map(|_| {
                    state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    parts[(state >> 16) as usize % parts.len()]
                })
                .collect();
            Script::new(None).run(&text);
        }
        let mut script = Script::new(None);
        script.run("function f { f; f; }\nf\n");
        assert!(!script.whole);
        let mut script = Script::new(None);
        script.run(&format!("set a=xxxxxxxx\n{}", "set a=$a$a\n".repeat(100)));
        assert!(!script.whole);
    }
}
