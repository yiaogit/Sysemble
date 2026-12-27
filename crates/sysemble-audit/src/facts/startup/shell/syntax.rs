//! What belongs to what in a script: lists, branches, loops, functions, and the
//! parts of a word.
//!
//! No script is refused. What has no end ends with the text, and what has no
//! place where it stands is left out: then [`Statement::is_guessed`], and
//! nobody takes for certain what is run of it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use super::sums::names;
use super::{At, Goes, MARK};

/// Lists in lists in lists. Nobody writes more than a dozen.
const DEEP: usize = 60;
/// So many commands and words are kept at a time: those of one function.
const NODES_MAX: usize = 400_000;
/// A text that is only there to be shown.
const SHOWN: usize = 256;

#[derive(Debug, Default)]
pub(super) struct List(pub Vec<Statement>);

/// `a && b || c`
#[derive(Debug)]
pub(super) struct Statement {
    pub first: Pipe,
    pub rest: Vec<Next>,
    /// Something in it has no end, or no place there.
    pub is_guessed: bool,
}

#[derive(Debug)]
pub(super) struct Next {
    /// `&&`, or else `||`.
    pub is_and: bool,
    /// What stands in front of that, as it is written.
    pub behind: Arc<[u8]>,
    pub pipe: Pipe,
}

/// `! a | b`
#[derive(Debug)]
pub(super) struct Pipe {
    pub is_not: bool,
    pub parts: Vec<Node>,
}

/// A command with the files it is joined to.
#[derive(Debug)]
pub(super) struct Node {
    pub kind: Kind,
    pub joined: Vec<Joined>,
}

#[derive(Debug)]
pub(super) enum Kind {
    /// `a=1 b c`
    Simple(Vec<Set>, Vec<Word>),
    /// `{ a; b; }`
    Together(List),
    /// `( a; b )`: what it changes is only so in there.
    Apart(List),
    If(Vec<Arm>, Option<List>),
    For(Over),
    /// Another kind of loop that goes on for as long as something is so.
    While(Loop),
    Case(Word, Vec<Of>, Arc<[u8]>),
    /// With its [`number`].
    Function(Vec<u8>, Arc<Node>, usize),
    /// `(( a + b ))`: what stands between the brackets.
    Count(Vec<u8>),
    /// Something whose end is missing, and the lists in it.
    Open(Vec<List>),
}

/// `if a; then b`
#[derive(Debug)]
pub(super) struct Arm {
    pub condition: List,
    pub says: Arc<[u8]>,
    pub body: List,
}

/// `for x in a b`; without words `for x`, which goes over those that the
/// script was given.
#[derive(Debug)]
pub(super) struct Over {
    pub number: usize,
    pub name: Vec<u8>,
    pub words: Option<Vec<Word>>,
    pub says: Arc<[u8]>,
    pub body: List,
}

#[derive(Debug)]
pub(super) struct Loop {
    pub number: usize,
    pub is_until: bool,
    pub condition: List,
    pub says: Arc<[u8]>,
    pub body: List,
    /// What is counted behind each round: the last part of `for ((a; b; c))`.
    pub step: Option<Vec<u8>>,
}

/// `a|b) c ;;`
#[derive(Debug)]
pub(super) struct Of {
    pub patterns: Vec<Word>,
    pub says: Arc<[u8]>,
    pub body: List,
    /// `;&`: the next one is run as well.
    pub goes_on: bool,
}

/// `name=value`
#[derive(Debug)]
pub(super) struct Set {
    pub name: Vec<u8>,
    /// `name+=value`, or one of several: `name[2]=value`.
    pub is_more: bool,
    pub has_an_index: bool,
    pub value: Word,
}

#[derive(Debug)]
pub(super) enum Joined {
    /// `> x`, `>> x`
    To(Word, Goes),
    /// `< x`
    From(Word),
    /// `<< END`, and the lines below it once they are read.
    Document(Arc<OnceLock<Document>>),
    /// `<<< x`
    Text(Word),
    /// `>&2`: whether what it puts out goes elsewhere by that.
    Elsewhere(bool),
}

#[derive(Debug, Default)]
pub(super) struct Document {
    pub text: Vec<u8>,
    /// The same in its parts, unless the text is taken as it is: `<<'END'`.
    pub parts: Option<Vec<Part>>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Word(pub Vec<Part>);

#[derive(Debug, Clone)]
pub(super) enum Part {
    /// As it stands there, outside of quotes.
    Text(Vec<u8>),
    /// The same in quotes or behind a `\`: a star is a star.
    Quoted(Vec<u8>),
    /// `"a $b"`
    Together(Vec<Part>),
    /// `$x`, `${x:-y}`, and all of it as it is written.
    Value(Vec<u8>, How, Vec<u8>),
    /// `$(a)`: the commands in it, and all of it as it is written.
    Output(Arc<List>, Vec<u8>),
    /// `$((a + 1))`: what is counted, and all of it as it is written.
    Count(Vec<u8>, Vec<u8>),
    /// `(a b)` behind a name and `=`.
    Several(Vec<Word>),
    /// What only the running system knows.
    Unknown(Vec<u8>),
}

/// What is made of the value of a variable.
#[derive(Debug, Clone)]
pub(super) enum How {
    Plain,
    /// `${x[@]}`: each of several.
    All,
    /// `${x:-y}`, `${x=y}`: this where it has none; also where that is empty,
    /// and whether it has it from then on.
    Or(Vec<Part>, bool, bool),
    /// `${x:+y}`: this where it has one.
    Then(Vec<Part>, bool),
    /// `${x#y}`, `${x%%y}`: without what fits, from behind, and the most of it.
    Without(Vec<Part>, bool, bool),
    /// `${#x}`
    Length,
    Other,
}

impl Word {
    /// The text of a word without quotes or values.
    pub fn plain(&self) -> Option<&[u8]> {
        match &self.0[..] {
            [Part::Text(text)] => Some(text),
            _ => None,
        }
    }
}

/// Where the parts of a text end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Until {
    /// A blank, or a sign that stands between commands.
    Blank,
    /// `"`
    Quote,
    /// `}`
    Bracket,
    /// The same between `"`, where `'` is a letter: `"${x:-it's}"`.
    BracketInQuotes,
    /// The end of the text; `"` and `'` are letters.
    End,
}

/// Words that mean something where a command begins.
const RESERVED: &[&str] = &[
    "if", "then", "elif", "else", "fi", "while", "until", "for", "select", "do", "done", "case",
    "esac", "function", "{", "}", "!", "time", "[[", "coproc",
];
/// Those of them that end something.
const ENDS: &[&str] = &["then", "elif", "else", "fi", "do", "done", "esac", "}"];

/// Every body of a loop or a function has one of its own, and so has every file
/// that is read in.
pub(super) fn number() -> usize {
    static LAST: AtomicUsize = AtomicUsize::new(0);
    LAST.fetch_add(1, Ordering::Relaxed)
}

struct Pending {
    cell: Arc<OnceLock<Document>>,
    end: Vec<u8>,
    /// `<<-`: the tabs in front of a line do not count.
    is_dash: bool,
    is_plain: bool,
}

pub(super) struct Parser<'t> {
    text: &'t [u8],
    at: usize,
    /// What the lists end with that are open now.
    ends: Vec<&'static [&'static str]>,
    documents: Vec<Pending>,
    /// Commands that have to wait for the lines below theirs.
    waiting: VecDeque<Statement>,
    is_guessed: bool,
    /// Between `"`, or in a text below a command.
    is_quoted: bool,
    /// Something of the kind stood between the lists, and what comes behind it
    /// may be a part of anything.
    is_lost: bool,
    deep: usize,
    nodes: usize,
    /// How many letters may still be looked at more than once.
    ahead: usize,
    /// Nothing was left out.
    pub is_whole: bool,
}

pub(super) fn is_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r')
}

fn ends_a_word(byte: u8) -> bool {
    is_blank(byte) || matches!(byte, b'\n' | b';' | b'&' | b'|' | b'<' | b'>' | b'(' | b')')
}

impl<'t> Parser<'t> {
    pub fn of(text: &'t [u8]) -> Parser<'t> {
        Parser {
            text,
            at: 0,
            ends: Vec::new(),
            documents: Vec::new(),
            waiting: VecDeque::new(),
            is_guessed: false,
            is_quoted: false,
            is_lost: false,
            deep: 0,
            nodes: NODES_MAX,
            ahead: 8 * text.len() + 1024,
            is_whole: true,
        }
    }

    /// The parts of a text in which quotes are letters: one below a command.
    pub fn document(text: &'t [u8]) -> (Vec<Part>, bool) {
        let mut parser = Parser::of(text);
        parser.is_quoted = true;
        let parts = parser.parts(Until::End);
        (parts, parser.is_whole)
    }

    /// The next one of a script.
    pub fn next(&mut self) -> Option<Statement> {
        while self.waiting.is_empty() || !self.documents.is_empty() {
            let Some(next) = self.one_more() else {
                break;
            };
            self.waiting.push_back(next);
            // What stands below the line belongs to it.
            self.between();
        }
        self.waiting.pop_front()
    }

    fn one_more(&mut self) -> Option<Statement> {
        self.nodes = NODES_MAX;
        while self.between() {
            self.is_lost |= std::mem::take(&mut self.is_guessed);
            let from = self.at;
            let found = self.statement();
            self.is_lost |= found.is_none() || self.is_guessed;
            self.at += usize::from(self.at == from);
            if let Some(mut found) = found {
                found.is_guessed |= self.is_lost;
                self.is_guessed = false;
                return Some(found);
            }
        }
        None
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn sees(&self, text: &[u8]) -> bool {
        self.text[self.at..].starts_with(text)
    }

    fn takes(&mut self, text: &[u8]) -> bool {
        let sees = self.sees(text);
        self.at += if sees { text.len() } else { 0 };
        sees
    }

    /// Nothing more is read: there is more in it than anybody writes.
    fn give_up(&mut self) {
        self.is_whole = false;
        self.at = self.text.len();
    }

    /// Letters that are looked at and not taken.
    fn look_ahead(&mut self, count: usize) {
        match self.ahead.checked_sub(count) {
            Some(left) => self.ahead = left,
            None => self.give_up(),
        }
    }

    fn says(&self, from: usize, to: usize) -> Arc<[u8]> {
        let text = &self.text[from.min(to)..to];
        let end = |b: &u8| b.is_ascii_whitespace() || *b == b';';
        let last = text.iter().rposition(|b| !end(b)).map_or(0, |at| at + 1);
        let text = &text[..last.min(SHOWN)];
        text.trim_ascii_start().into()
    }

    fn blanks(&mut self) {
        loop {
            match self.peek() {
                Some(byte) if is_blank(byte) => self.at += 1,
                Some(b'\\') if self.sees(b"\\\n") => self.at += 2,
                Some(b'#') => {
                    let rest = &self.text[self.at..];
                    self.at += rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
                }
                _ => return,
            }
        }
    }

    /// The end of a line, and the texts below it that belong to its commands.
    fn line_ends(&mut self) {
        self.at += 1;
        for pending in std::mem::take(&mut self.documents) {
            let mut text = Vec::new();
            while self.at < self.text.len() {
                let rest = &self.text[self.at..];
                let length = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
                let line = &rest[..length];
                let tabs = line.iter().take_while(|b| **b == b'\t').count();
                let line = &line[if pending.is_dash { tabs } else { 0 }..];
                self.at += (length + 1).min(rest.len());
                if line == pending.end {
                    break;
                }
                text.extend_from_slice(line);
                text.push(b'\n');
            }
            let parts = (!pending.is_plain).then(|| {
                let (parts, is_whole) = Parser::document(&text);
                self.is_whole &= is_whole;
                parts
            });
            let _ = pending.cell.set(Document { text, parts });
        }
    }

    /// Go on to the next line that says something.
    fn lines(&mut self) {
        loop {
            self.blanks();
            if self.peek() != Some(b'\n') {
                return;
            }
            self.line_ends();
        }
    }

    /// Go on to the next command. Whether there is anything more.
    fn between(&mut self) -> bool {
        loop {
            self.lines();
            match self.peek() {
                None => return false,
                Some(b';') if self.sees(b";;") || self.sees(b";&") => {
                    if self.is_open(";;") {
                        return true;
                    }
                    self.is_guessed = true;
                    self.at += 2;
                }
                Some(b';' | b'&') if !self.sees(b"&>") => self.at += 1,
                _ => return true,
            }
        }
    }

    /// Whether something that is open ends with this.
    fn is_open(&self, end: &str) -> bool {
        self.ends.iter().any(|ends| ends.contains(&end))
    }

    /// The word that stands here, when it is one of the shell's own.
    fn reserved(&self) -> Option<&'static str> {
        let rest = &self.text[self.at..];
        let longest = &rest[..rest.len().min(9)];
        let length = longest.iter().position(|b| ends_a_word(*b));
        let word = match length {
            Some(length) => &longest[..length],
            None if rest.len() < 9 => longest,
            None => return None,
        };
        let mut all = RESERVED.iter();
        all.find(|one| one.as_bytes() == word).copied()
    }

    fn takes_word(&mut self, word: &str) -> bool {
        self.blanks();
        let is_it = self.reserved() == Some(word)
            // `in` means something only in some places.
            || (word == "in" && self.sees(b"in") && {
                let next = self.text.get(self.at + 2);
                next.is_none_or(|b| ends_a_word(*b))
            });
        self.at += if is_it { word.len() } else { 0 };
        is_it
    }

    /// The word that has to come now.
    fn has_to_be(&mut self, word: &str) -> bool {
        self.lines();
        let is_it = self.takes_word(word);
        self.is_guessed |= !is_it;
        is_it
    }

    /// Whether something ends here that is open.
    fn is_end(&self) -> bool {
        match self.peek() {
            None => true,
            Some(b')') => self.is_open(")"),
            Some(b';') => self.is_open(";;"),
            _ => {
                let word = self.reserved().filter(|word| ENDS.contains(word));
                word.is_some_and(|word| self.is_open(word))
            }
        }
    }

    /// `done)`: among the patterns of a `case` this is a word like others.
    fn is_pattern(&self) -> bool {
        let word = self.reserved().map_or(0, str::len);
        let rest = &self.text[self.at + word..];
        let next = rest.iter().find(|b| !is_blank(**b));
        word > 0 && matches!(next, Some(b')' | b'|'))
    }

    /// All commands up to one of these words.
    fn list(&mut self, ends: &'static [&'static str]) -> List {
        self.ends.push(ends);
        let mut all = Vec::new();
        while self.between() && !self.is_end() {
            let (from, before) = (self.at, std::mem::take(&mut self.is_guessed));
            all.extend(self.statement());
            self.is_guessed |= before || self.at == from;
            self.at += usize::from(self.at == from);
        }
        self.ends.pop();
        all.shrink_to_fit();
        List(all)
    }

    fn statement(&mut self) -> Option<Statement> {
        self.blanks();
        let from = self.at;
        let first = self.pipe();
        let mut rest = Vec::new();
        loop {
            self.blanks();
            let is_and = self.sees(b"&&");
            if first.is_none() || !(is_and || self.sees(b"||")) {
                break;
            }
            let behind = self.says(from, self.at);
            self.at += 2;
            self.lines();
            let Some(pipe) = self.pipe() else {
                self.is_guessed = true;
                break;
            };
            rest.push(Next {
                is_and,
                behind,
                pipe,
            });
        }
        Some(Statement {
            first: first?,
            rest,
            is_guessed: self.is_guessed,
        })
    }

    fn pipe(&mut self) -> Option<Pipe> {
        let mut is_not = false;
        loop {
            if self.takes_word("!") {
                is_not = !is_not;
            } else if self.takes_word("time") {
                self.blanks();
                self.takes(b"-p ");
            } else if self.takes_word("coproc") {
                self.name_of_a_part();
            } else {
                break;
            }
        }
        let mut parts = vec![self.node()?];
        loop {
            self.blanks();
            if self.peek() != Some(b'|') || self.sees(b"||") {
                break;
            }
            self.at += 1;
            // `|&`
            self.takes(b"&");
            self.lines();
            while self.takes_word("!") || self.takes_word("time") {}
            match self.node() {
                Some(node) => parts.push(node),
                None => {
                    self.is_guessed = true;
                    break;
                }
            }
        }
        Some(Pipe { is_not, parts })
    }

    /// `coproc x { a; }`: more than one command can have a name.
    fn name_of_a_part(&mut self) {
        self.blanks();
        let before = self.at;
        let rest = &self.text[self.at..];
        self.at += rest.iter().take_while(|b| is_name(**b)).count();
        self.blanks();
        let is_more = |word: &str| !ENDS.contains(&word);
        if self.at == before || !(self.peek() == Some(b'(') || self.reserved().is_some_and(is_more))
        {
            self.at = before;
        }
    }

    fn node(&mut self) -> Option<Node> {
        self.blanks();
        if self.deep >= DEEP || self.nodes == 0 {
            self.give_up();
            return None;
        }
        self.nodes -= 1;
        self.deep += 1;
        let kind = self.kind();
        self.deep -= 1;
        let mut node = match kind? {
            // It has them among its words.
            (kind @ Kind::Simple(..), joined) => return Some(Node { kind, joined }),
            (kind, joined) => Node { kind, joined },
        };
        if !matches!(node.kind, Kind::Function(..)) {
            loop {
                self.blanks();
                match self.joined() {
                    Some(joined) => node.joined.push(joined),
                    None => break,
                }
            }
        }
        Some(node)
    }

    fn kind(&mut self) -> Option<(Kind, Vec<Joined>)> {
        let alone = |kind: Kind| Some((kind, Vec::new()));
        match self.peek()? {
            b'(' => {
                if let Some(length) = self.counted() {
                    let count = self.text[self.at + 2..self.at + length - 2].to_vec();
                    self.at += length;
                    return alone(Kind::Count(count));
                }
                self.at += 1;
                let list = self.list(&[")"]);
                self.is_guessed |= !self.takes(b")");
                return alone(Kind::Apart(list));
            }
            b')' | b';' | b'&' | b'|' | b'\n' if !self.sees(b"&>") => return None,
            _ => {}
        }
        let Some(word) = self.reserved() else {
            return self.simple();
        };
        match word {
            "[[" => self.simple(),
            "{" => {
                self.at += 1;
                let list = self.list(&["}"]);
                alone(match self.has_to_be("}") {
                    true => Kind::Together(list),
                    false => Kind::Open(vec![list]),
                })
            }
            "if" => alone(self.branches()),
            "while" | "until" => {
                self.at += word.len();
                let from = self.at;
                let condition = self.list(&["do"]);
                let says = self.says(from, self.at);
                if !self.has_to_be("do") {
                    return alone(Kind::Open(vec![condition]));
                }
                let body = self.list(&["done"]);
                alone(match self.has_to_be("done") {
                    true => Kind::While(Loop {
                        number: number(),
                        is_until: word == "until",
                        condition,
                        says,
                        body,
                        step: None,
                    }),
                    false => Kind::Open(vec![condition, body]),
                })
            }
            "for" | "select" => alone(self.over()?),
            "case" => alone(self.cases()?),
            "function" => {
                self.at += word.len();
                self.blanks();
                let name = self.word()?.plain()?.to_vec();
                self.blanks();
                if self.takes(b"(") {
                    self.blanks();
                    self.is_guessed |= !self.takes(b")");
                }
                self.function(name)
            }
            // `!` and `time` were taken before; the others belong to something
            // that is not open.
            _ => {
                self.is_guessed = true;
                if !self.is_open(word) {
                    self.at += word.len();
                }
                None
            }
        }
    }

    /// `(( … ))` as a whole, when that is what stands here.
    fn counted(&mut self) -> Option<usize> {
        let rest = &self.text[self.at..];
        if !rest.starts_with(b"((") {
            return None;
        }
        let inner = closing(&rest[2..], b'(', b')');
        let is_one = rest.get(inner + 3) == Some(&b')');
        self.look_ahead(inner);
        is_one.then_some(inner + 4)
    }

    fn branches(&mut self) -> Kind {
        self.at += 2;
        let (mut arms, mut other, mut is_closed) = (Vec::new(), None, false);
        loop {
            let from = self.at;
            let condition = self.list(&["then"]);
            let says = self.says(from, self.at);
            if !self.has_to_be("then") {
                arms.push(Arm {
                    condition,
                    says,
                    body: List::default(),
                });
                break;
            }
            let body = self.list(&["elif", "else", "fi"]);
            arms.push(Arm {
                condition,
                says,
                body,
            });
            if self.takes_word("elif") {
                continue;
            }
            if self.takes_word("else") {
                other = Some(self.list(&["fi"]));
            }
            is_closed = self.has_to_be("fi");
            break;
        }
        if is_closed {
            return Kind::If(arms, other);
        }
        let lists = arms.into_iter().flat_map(|arm| [arm.condition, arm.body]);
        Kind::Open(lists.chain(other).collect())
    }

    /// `for x in a b; do c; done`
    fn over(&mut self) -> Option<Kind> {
        self.at += self.reserved().map_or(0, str::len);
        self.blanks();
        let from = self.at;
        if let Some(length) = self.counted() {
            let counts = &self.text[from + 2..from + length - 2];
            self.at += length;
            let says = self.says(from, self.at);
            return Some(self.while_it_counts(counts, says));
        }
        let name = self.word()?.plain()?.to_vec();
        self.lines();
        let mut words = self.takes_word("in").then(Vec::new);
        let mut says = self.says(from, self.at);
        if let Some(words) = words.as_mut().filter(|words| words.is_empty()) {
            let from = self.at;
            loop {
                self.blanks();
                match self.word() {
                    Some(word) => words.push(word),
                    None => break,
                }
            }
            says = self.says(from, self.at);
        }
        Some(match self.done() {
            Ok(body) => Kind::For(Over {
                number: number(),
                name,
                words,
                says,
                body,
            }),
            Err(open) => open,
        })
    }

    /// `do a; done` behind the first line of a `for`, or `{ a; }`.
    fn done(&mut self) -> Result<List, Kind> {
        self.blanks();
        self.takes(b";");
        self.lines();
        let end = if self.takes_word("{") { "}" } else { "done" };
        if end == "done" && !self.has_to_be("do") {
            return Err(Kind::Open(Vec::new()));
        }
        let body = self.list(if end == "}" { &["}"] } else { &["done"] });
        match self.has_to_be(end) {
            true => Ok(body),
            false => Err(Kind::Open(vec![body])),
        }
    }

    /// `for ((a; b; c)); do d; done` is `((a)); while ((b)); do d; ((c)); done`.
    fn while_it_counts(&mut self, counts: &[u8], says: Arc<[u8]>) -> Kind {
        let body = match self.done() {
            Ok(body) => body,
            Err(open) => return open,
        };
        let count = |text: &[u8]| {
            let kind = Kind::Count(text.to_vec());
            Statement {
                first: Pipe {
                    is_not: false,
                    parts: vec![Node {
                        kind,
                        joined: Vec::new(),
                    }],
                },
                rest: Vec::new(),
                is_guessed: false,
            }
        };
        let mut parts = counts.splitn(3, |b| *b == b';');
        let mut next = || parts.next().unwrap_or_default();
        let (first, condition, step) = (next(), next(), next());
        // Without a condition it goes on for ever.
        let is_none = condition.trim_ascii().is_empty();
        let goes_on = Loop {
            number: number(),
            is_until: false,
            condition: List(vec![count(if is_none { b"1" } else { condition })]),
            says,
            body,
            step: Some(step.to_vec()),
        };
        let mut goes_on_then = count(b"");
        goes_on_then.first.parts[0].kind = Kind::While(goes_on);
        Kind::Together(List(vec![count(first), goes_on_then]))
    }

    fn cases(&mut self) -> Option<Kind> {
        self.at += 4;
        self.blanks();
        let from = self.at;
        let word = self.word()?;
        let says = self.says(from, self.at);
        self.has_to_be("in");
        let mut all = Vec::new();
        loop {
            self.lines();
            if self.takes_word("esac") {
                return Some(Kind::Case(word, all, says));
            }
            if self.at >= self.text.len() || (self.is_end() && !self.is_pattern()) {
                break;
            }
            self.takes(b"(");
            let (from, mut patterns) = (self.at, Vec::new());
            loop {
                self.blanks();
                patterns.push(self.word().unwrap_or_default());
                self.blanks();
                if !self.takes(b"|") {
                    break;
                }
            }
            let of = self.says(from, self.at);
            if !self.takes(b")") {
                // Not a pattern: go on with what is behind it.
                self.is_guessed = true;
                self.at += usize::from(self.at == from);
                continue;
            }
            let body = self.list(&[";;", "esac"]);
            let goes_on = self.sees(b";&") || self.sees(b";;&");
            let _ = self.takes(b";;&") || self.takes(b";;") || self.takes(b";&");
            all.push(Of {
                patterns,
                says: of,
                body,
                goes_on,
            });
        }
        self.is_guessed = true;
        Some(Kind::Open(all.into_iter().map(|of| of.body).collect()))
    }

    fn function(&mut self, name: Vec<u8>) -> Option<(Kind, Vec<Joined>)> {
        self.lines();
        let body = self.node()?;
        let kind = match body.kind {
            Kind::Open(lists) => Kind::Open(lists),
            _ => Kind::Function(name, Arc::new(body), number()),
        };
        Some((kind, Vec::new()))
    }

    fn simple(&mut self) -> Option<(Kind, Vec<Joined>)> {
        let (mut sets, mut words, mut joined) = (Vec::new(), Vec::<Word>::new(), Vec::new());
        // `[[ a < b && ( c || d ) ]]`: there these signs are words.
        let is_test = self.reserved() == Some("[[");
        loop {
            self.blanks();
            if is_test {
                let last = words.last().and_then(Word::plain);
                if last == Some(b"]]") {
                    break;
                }
                let regex = last == Some(b"=~");
                if let Some(word) = self.word_of_a_test(regex) {
                    words.push(word);
                    continue;
                }
                self.is_guessed = true;
                break;
            }
            if let Some(one) = self.joined() {
                joined.push(one);
                continue;
            }
            if words.is_empty() {
                if let Some(set) = self.set() {
                    sets.push(set);
                    continue;
                }
            }
            let Some(mut word) = self.word() else {
                break;
            };
            let is_first = words.is_empty() && sets.is_empty() && joined.is_empty();
            if self.peek() == Some(b'(') {
                // `declare -a x=(a b)`
                let is_set = matches!(&word.0[..], [Part::Text(text)] if text.ends_with(b"="));
                if is_set {
                    let several = self.several();
                    word.0.push(several);
                }
            }
            words.push(word);
            self.nodes = self.nodes.saturating_sub(1);
            if is_first {
                let name = words[0].plain().map(<[u8]>::to_vec);
                let before = self.at;
                self.blanks();
                if let Some(name) = name.filter(|_| self.takes(b"(")) {
                    self.blanks();
                    if self.takes(b")") {
                        return self.function(name);
                    }
                }
                self.at = before;
            }
        }
        self.is_guessed |= self.peek() == Some(b'(');
        let is_none = sets.is_empty() && words.is_empty() && joined.is_empty();
        (!is_none).then_some((Kind::Simple(sets, words), joined))
    }

    /// A word between `[[` and `]]`.
    fn word_of_a_test(&mut self, is_regex: bool) -> Option<Word> {
        self.lines();
        if is_regex {
            // `"a b"|(c d)$`: a blank in quotes or brackets does not end it.
            let from = self.at;
            while let Some(byte) = self.peek() {
                match byte {
                    b'(' => {
                        let inner = closing(&self.text[self.at + 1..], b'(', b')');
                        self.at = (self.at + inner + 2).min(self.text.len());
                    }
                    b'|' => self.at += 1,
                    _ if ends_a_word(byte) => break,
                    _ => drop(self.parts(Until::Blank)),
                }
            }
            let says = self.text[from..self.at].to_vec();
            return Some(Word(vec![Part::Unknown(says)]));
        }
        for sign in ["&&", "||", "(", ")", "<", ">"] {
            if self.takes(sign.as_bytes()) {
                return Some(Word(vec![Part::Text(sign.into())]));
            }
        }
        self.word()
    }

    fn set(&mut self) -> Option<Set> {
        let rest = &self.text[self.at..];
        let length = rest.iter().position(|b| !is_name(*b)).unwrap_or(rest.len());
        if length == 0 || rest[0].is_ascii_digit() {
            return None;
        }
        let mut end = length;
        if rest.get(end) == Some(&b'[') {
            let close = rest[end..].iter().take(SHOWN).position(|b| *b == b']')?;
            end += close + 1;
        }
        let has_an_index = end > length;
        let is_more = has_an_index || rest.get(end) == Some(&b'+');
        end += usize::from(rest.get(end) == Some(&b'+'));
        if rest.get(end) != Some(&b'=') {
            return None;
        }
        let name = rest[..length].to_vec();
        self.at += end + 1;
        while self.takes(b"\\\n") {}
        let value = match self.peek() {
            Some(b'(') => Word(vec![self.several()]),
            _ => self.word().unwrap_or_default(),
        };
        Some(Set {
            name,
            is_more,
            has_an_index,
            value,
        })
    }

    /// `(a b c)`
    fn several(&mut self) -> Part {
        self.at += 1;
        let mut words = Vec::new();
        loop {
            self.lines();
            match self.word() {
                Some(word) => words.push(word),
                None => break,
            }
            self.nodes = self.nodes.saturating_sub(1);
            if self.nodes == 0 {
                self.give_up();
            }
        }
        self.is_guessed |= !self.takes(b")");
        Part::Several(words)
    }

    /// `2>> x`, `< x`, `<<END`, `>&2`
    fn joined(&mut self) -> Option<Joined> {
        let rest = &self.text[self.at..];
        let digits = rest
            .iter()
            .take(4)
            .take_while(|b| b.is_ascii_digit())
            .count();
        // `exec {x}> y`: the shell takes a number, and `x` gets it.
        let digits = match rest.strip_prefix(b"{") {
            Some(inner) => {
                let length = inner.iter().take_while(|b| is_name(**b)).count();
                let is_one = matches!(inner[length..], [b'}', b'<' | b'>', ..]);
                if is_one {
                    length + 2
                } else {
                    0
                }
            }
            None => digits,
        };
        let (number, rest) = rest.split_at(digits);
        // What it puts out, and not what it has to say about how it went.
        let mut is_out = number.is_empty() || number == b"1";
        let both = digits == 0 && rest.starts_with(b"&>");
        let rest = if both { &rest[1..] } else { rest };
        let sign = *rest.first().filter(|b| matches!(b, b'<' | b'>'))?;
        if rest.get(1) == Some(&b'(') {
            return None;
        }
        self.at += digits + usize::from(both) + 1;
        if sign == b'<' && self.takes(b"<<") {
            self.blanks();
            return Some(Joined::Text(self.word().unwrap_or_default()));
        }
        if sign == b'<' && self.takes(b"<") {
            return Some(self.begins_a_document());
        }
        // `<> x` alone is for what it reads.
        let is_over = sign == b'<' && self.takes(b">") && !matches!(number, b"" | b"0");
        let is_behind = sign == b'>' && self.takes(b">");
        let _ = self.takes(b"|");
        if self.takes(b"&") {
            // `>& 2` is `>&2`.
            self.blanks();
            let rest = &self.text[self.at..];
            let number = rest
                .iter()
                .take_while(|b| b.is_ascii_digit() || **b == b'-');
            let number = number.count();
            if number > 0 || sign == b'<' || rest.first() == Some(&b'$') {
                // `2>&1`, `>&-`, `<&3`, `>&$fd`
                let away = sign == b'>' && is_out && rest.first() != Some(&b'1');
                self.at += number;
                if number == 0 {
                    self.word();
                }
                return Some(Joined::Elsewhere(away));
            }
            // `>& file`
            is_out = true;
        }
        self.blanks();
        let word = self.word().unwrap_or_default();
        let at = match (is_over, is_behind) {
            (true, _) => At::Over,
            (_, true) => At::Behind,
            _ => At::New,
        };
        Some(match sign {
            b'<' if !is_over => Joined::From(word),
            _ => Joined::To(
                word,
                Goes {
                    at,
                    is_out: is_out || both,
                },
            ),
        })
    }

    fn begins_a_document(&mut self) -> Joined {
        let is_dash = self.takes(b"-");
        self.blanks();
        let rest = &self.text[self.at..];
        let length = rest
            .iter()
            .position(|b| ends_a_word(*b))
            .unwrap_or(rest.len());
        let word = &rest[..length];
        let is_sign = |b: &&u8| !matches!(b, b'"' | b'\'' | b'\\');
        let end: Vec<u8> = word.iter().filter(is_sign).copied().collect();
        self.at += length;
        let cell = Arc::new(OnceLock::new());
        self.documents.push(Pending {
            cell: Arc::clone(&cell),
            is_plain: end.len() < length,
            end,
            is_dash,
        });
        Joined::Document(cell)
    }

    fn word(&mut self) -> Option<Word> {
        let mut parts = self.parts(Until::Blank);
        // Most words have one part, and there are very many words.
        parts.shrink_to_fit();
        (!parts.is_empty()).then_some(Word(parts))
    }

    fn parts(&mut self, until: Until) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut text: Vec<u8> = Vec::new();
        let is_word = matches!(until, Until::Blank | Until::Bracket);
        while let Some(byte) = self.peek() {
            let ends = match until {
                Until::Blank => ends_a_word(byte),
                Until::Quote => byte == b'"',
                Until::Bracket | Until::BracketInQuotes => byte == b'}',
                Until::End => false,
            };
            let part = match byte {
                // `+(a|b)`: a pattern of bash.
                b'(' if until == Until::Blank
                    && text.last().is_some_and(|b| b"@?*+".contains(b)) =>
                {
                    let inner = closing(&self.text[self.at + 1..], b'(', b')');
                    let end = (self.at + inner + 2).min(self.text.len());
                    let says = self.text[self.at..end].to_vec();
                    self.at = end;
                    Part::Unknown(says)
                }
                // `<(a)`: a file that says what the command does.
                b'<' | b'>'
                    if until == Until::Blank
                        && parts.is_empty()
                        && text.is_empty()
                        && self.text.get(self.at + 1) == Some(&b'(') =>
                {
                    let from = self.at;
                    self.at += 2;
                    let list = self.list(&[")"]);
                    self.is_guessed |= !self.takes(b")");
                    Part::Output(Arc::new(list), self.text[from..self.at].to_vec())
                }
                _ if ends => break,
                MARK => {
                    let rest = &self.text[self.at + 1..];
                    let end = rest.iter().position(|b| *b == MARK).unwrap_or(rest.len());
                    self.at += (end + 2).min(rest.len() + 1);
                    Part::Unknown(rest[..end].to_vec())
                }
                b'\\' => {
                    self.at += 1;
                    let next = self.peek();
                    self.at += usize::from(next.is_some());
                    match next {
                        None | Some(b'\n') => continue,
                        Some(next) if is_word => Part::Quoted(vec![next]),
                        Some(next) => {
                            let is_sign = match until {
                                Until::End => b"$`\\".contains(&next),
                                Until::BracketInQuotes => b"$`\"\\}".contains(&next),
                                _ => b"$`\"\\".contains(&next),
                            };
                            text.extend((!is_sign).then_some(b'\\'));
                            text.push(next);
                            continue;
                        }
                    }
                }
                b'\'' if is_word => {
                    self.at += 1;
                    let rest = &self.text[self.at..];
                    let end = rest.iter().position(|b| *b == b'\'').unwrap_or(rest.len());
                    self.at += (end + 1).min(rest.len());
                    Part::Quoted(rest[..end].to_vec())
                }
                b'"' if is_word || until == Until::BracketInQuotes => {
                    self.at += 1;
                    let inner = self.within(Until::Quote);
                    self.takes(b"\"");
                    Part::Together(inner)
                }
                b'$' => match self.value(is_word) {
                    Some(part) => part,
                    None => {
                        text.push(b'$');
                        continue;
                    }
                },
                b'`' => self.in_backticks(),
                other => {
                    text.push(other);
                    self.at += 1;
                    continue;
                }
            };
            if !text.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut text)));
            }
            parts.push(part);
            self.nodes = self.nodes.saturating_sub(1);
            if self.nodes == 0 {
                self.give_up();
            }
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        parts
    }

    /// Parts inside of others.
    fn within(&mut self, until: Until) -> Vec<Part> {
        if self.deep >= DEEP {
            self.give_up();
            return Vec::new();
        }
        self.deep += 1;
        let was_quoted = self.is_quoted;
        self.is_quoted |= until == Until::Quote;
        let parts = self.parts(until);
        self.is_quoted = was_quoted;
        self.deep -= 1;
        parts
    }

    /// What begins with `$`. Nothing when that is only a letter.
    fn value(&mut self, is_word: bool) -> Option<Part> {
        let from = self.at;
        self.at += 1;
        let first = self.peek();
        let written = |parser: &Self| parser.text[from..parser.at].to_vec();
        match first {
            Some(b'(') => {
                if let Some(length) = self.counted() {
                    let count = self.text[self.at + 2..self.at + length - 2].to_vec();
                    self.at += length;
                    return Some(Part::Count(count, written(self)));
                }
                self.at += 1;
                if self.deep >= DEEP {
                    self.give_up();
                    return Some(Part::Unknown(Vec::new()));
                }
                self.deep += 1;
                let was_quoted = std::mem::take(&mut self.is_quoted);
                let list = self.list(&[")"]);
                self.is_quoted = was_quoted;
                self.deep -= 1;
                self.is_guessed |= !self.takes(b")");
                Some(Part::Output(Arc::new(list), written(self)))
            }
            Some(b'{') => {
                self.at += 1;
                let (name, how) = self.in_brackets();
                Some(Part::Value(name, how, written(self)))
            }
            Some(b'\'') if is_word => {
                self.at += 1;
                Some(Part::Quoted(self.with_signs()))
            }
            Some(b'"') if is_word => Some(Part::Text(Vec::new())),
            Some(byte) if is_name(byte) => {
                let rest = &self.text[self.at..];
                let length = match byte.is_ascii_digit() {
                    true => 1,
                    false => rest.iter().take_while(|b| is_name(**b)).count(),
                };
                let name = rest[..length].to_vec();
                self.at += length;
                Some(Part::Value(name, How::Plain, written(self)))
            }
            Some(byte) if b"@*#?!-$".contains(&byte) => {
                self.at += 1;
                Some(Part::Value(vec![byte], How::Plain, written(self)))
            }
            _ => None,
        }
    }

    /// What stands between `${` and `}`.
    fn in_brackets(&mut self) -> (Vec<u8>, How) {
        let is_length = self.sees(b"#") && !self.sees(b"#}");
        self.at += usize::from(is_length);
        let rest = &self.text[self.at..];
        let mut length = rest.iter().take_while(|b| is_name(**b)).count();
        if length == 0 && rest.first().is_some_and(|b| b"@*#?!-$".contains(b)) {
            length = 1;
        }
        let name = rest[..length].to_vec();
        self.at += length;
        let are_all = self.takes(b"[@]");
        let is_all = are_all || self.takes(b"[*]");
        if self.takes(b"}") {
            return match is_length {
                true if is_all => (name, How::Other),
                true => (name, How::Length),
                false if are_all => (name, How::All),
                false => (name, How::Plain),
            };
        }
        let also_empty = self.takes(b":");
        let sign = self.peek().filter(|b| b"-=+?#%".contains(b));
        let sign =
            sign.filter(|b| !is_length && length > 0 && (!also_empty || b"-=+?".contains(b)));
        self.at += usize::from(sign.is_some());
        let most = matches!(sign, Some(b'#' | b'%')) && self.peek() == sign;
        self.at += usize::from(most);
        // In a pattern a quote is one everywhere.
        let is_text = self.is_quoted && matches!(sign, Some(b'-' | b'=' | b'+' | b'?'));
        let parts = self.within(match is_text {
            true => Until::BracketInQuotes,
            false => Until::Bracket,
        });
        self.is_guessed |= !self.takes(b"}");
        let how = match sign {
            Some(b'-' | b'=') => How::Or(parts, also_empty, sign == Some(b'=')),
            Some(b'+') => How::Then(parts, also_empty),
            // `${x?y}` ends the script where there is none.
            Some(b'?') => How::Plain,
            Some(b'#' | b'%') => How::Without(parts, sign == Some(b'%'), most),
            _ => How::Other,
        };
        (name, how)
    }

    /// `$'a\tb'`
    fn with_signs(&mut self) -> Vec<u8> {
        let mut text = Vec::new();
        while let Some(byte) = self.peek() {
            self.at += 1;
            match byte {
                b'\'' => break,
                b'\\' => {
                    let next = self.peek().unwrap_or(b'\\');
                    self.at += 1;
                    text.push(match next {
                        b'n' => b'\n',
                        b't' => b'\t',
                        b'r' => b'\r',
                        b'e' | b'E' => 0x1b,
                        b'a' => 7,
                        b'x' | b'0'..=b'7' => {
                            let radix = if next == b'x' { 16 } else { 8 };
                            self.at -= usize::from(radix == 8);
                            let rest = &self.text[self.at.min(self.text.len())..];
                            let is_digit = |b: &&u8| char::from(**b).is_digit(radix);
                            let most = if radix == 16 { 2 } else { 3 };
                            let length = rest.iter().take(most).take_while(is_digit).count();
                            self.at += length;
                            let digits = std::str::from_utf8(&rest[..length]).unwrap_or("");
                            let value = u32::from_str_radix(digits, radix).unwrap_or(0);
                            // No shell has a zero in a word.
                            match value as u8 {
                                MARK => continue,
                                value => value,
                            }
                        }
                        other => other,
                    });
                }
                MARK => {}
                other => text.push(other),
            }
        }
        self.at = self.at.min(self.text.len());
        text
    }

    fn in_backticks(&mut self) -> Part {
        self.at += 1;
        let mut text = Vec::new();
        while let Some(byte) = self.peek() {
            self.at += 1;
            match byte {
                b'`' => break,
                b'\\' if self.peek().is_some_and(|b| b"$`\\".contains(&b)) => {
                    text.extend(self.peek());
                    self.at += 1;
                }
                other => text.push(other),
            }
        }
        if self.deep >= DEEP {
            self.give_up();
            return Part::Unknown(Vec::new());
        }
        let mut inner = Parser::of(&text);
        (inner.deep, inner.nodes) = (self.deep + 1, self.nodes);
        let list = inner.list(&[]);
        self.nodes = inner.nodes;
        self.is_whole &= inner.is_whole;
        self.is_guessed |= inner.is_guessed;
        Part::Output(Arc::new(list), [b"$(", &text[..], b")"].concat())
    }
}

/// Where the bracket that was opened before `text` closes.
pub(super) fn closing(text: &[u8], opens: u8, closes: u8) -> usize {
    let mut open = 0;
    let mut quote = None;
    let mut at = 0;
    while at < text.len() {
        let byte = text[at];
        match quote {
            Some(sign) if byte == sign => quote = None,
            Some(b'"') | None if byte == b'\\' => at += 1,
            Some(_) => {}
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None if byte == opens => open += 1,
            None if byte == closes => {
                if open == 0 {
                    return at;
                }
                open -= 1;
            }
            None => {}
        }
        at += 1;
    }
    text.len()
}

/// What is found on the way through a list.
#[derive(Clone, Copy)]
pub(super) enum Seen<'a> {
    /// A variable gets another value here.
    Set(&'a [u8]),
    /// The value of one is asked for.
    Value(&'a [u8]),
    Command(&'a [Word]),
    /// What a command puts out goes into a file.
    File,
}

impl List {
    /// Look at all that is in it, but for the bodies of functions.
    pub fn each<'a>(&'a self, look: &mut dyn FnMut(Seen<'a>)) {
        self.0.iter().for_each(|statement| statement.each(look));
    }
}

impl Statement {
    pub fn each<'a>(&'a self, look: &mut dyn FnMut(Seen<'a>)) {
        let rest = self.rest.iter().map(|next| &next.pipe);
        for pipe in [&self.first].into_iter().chain(rest) {
            pipe.parts.iter().for_each(|node| node.each(look));
        }
    }
}

impl Word {
    /// Whether what is not known in it comes before any `=`.
    pub fn begins_open(&self) -> bool {
        fn of(parts: &[Part]) -> Option<bool> {
            parts.iter().find_map(|part| match part {
                Part::Unknown(_) => Some(true),
                Part::Text(text) | Part::Quoted(text) => text.contains(&b'=').then_some(false),
                Part::Together(parts) => of(parts),
                _ => None,
            })
        }
        of(&self.0) == Some(true)
    }
}

impl Node {
    pub fn each<'a>(&'a self, look: &mut dyn FnMut(Seen<'a>)) {
        match &self.kind {
            Kind::Simple(sets, words) => {
                for set in sets {
                    look(Seen::Set(&set.name));
                    each_of(&set.value.0, look);
                }
                words.iter().for_each(|word| each_of(&word.0, look));
                look(Seen::Command(words));
            }
            Kind::Together(list) | Kind::Apart(list) => list.each(look),
            Kind::If(arms, other) => {
                for arm in arms {
                    arm.condition.each(look);
                    arm.body.each(look);
                }
                other.iter().for_each(|list| list.each(look));
            }
            Kind::For(one) => {
                look(Seen::Set(&one.name));
                let words = one.words.iter().flatten();
                words.for_each(|word| each_of(&word.0, look));
                one.body.each(look);
            }
            Kind::While(one) => {
                one.condition.each(look);
                one.body.each(look);
                each_counted(one.step.as_deref().unwrap_or_default(), look);
            }
            Kind::Case(word, all, _) => {
                each_of(&word.0, look);
                for of in all {
                    of.patterns.iter().for_each(|word| each_of(&word.0, look));
                    of.body.each(look);
                }
            }
            Kind::Count(text) => each_counted(text, look),
            Kind::Function(..) => {}
            Kind::Open(lists) => lists.iter().for_each(|list| list.each(look)),
        }
        for joined in &self.joined {
            match joined {
                Joined::To(word, goes) => {
                    each_of(&word.0, look);
                    if goes.is_out && word.plain() != Some(b"/dev/null") {
                        look(Seen::File);
                    }
                }
                Joined::From(word) | Joined::Text(word) => each_of(&word.0, look),
                Joined::Document(document) => {
                    let parts = document.get().and_then(|one| one.parts.as_ref());
                    each_of(parts.map_or(&[], Vec::as_slice), look);
                }
                Joined::Elsewhere(_) => {}
            }
        }
    }
}

fn each_counted<'a>(text: &'a [u8], look: &mut dyn FnMut(Seen<'a>)) {
    for (name, is_set) in names(text) {
        look(Seen::Value(name));
        if is_set {
            look(Seen::Set(name));
        }
    }
}

fn each_of<'a>(parts: &'a [Part], look: &mut dyn FnMut(Seen<'a>)) {
    for part in parts {
        match part {
            Part::Text(_) | Part::Quoted(_) | Part::Unknown(_) => {}
            Part::Together(parts) => each_of(parts, look),
            Part::Value(name, how, _) => {
                look(Seen::Value(name));
                match how {
                    How::Or(parts, _, sets) => {
                        if *sets {
                            look(Seen::Set(name));
                        }
                        each_of(parts, look);
                    }
                    How::Then(parts, _) | How::Without(parts, ..) => each_of(parts, look),
                    How::Plain | How::All | How::Length | How::Other => {}
                }
            }
            Part::Output(list, _) => list.each(look),
            Part::Count(text, _) => each_counted(text, look),
            Part::Several(words) => words.iter().for_each(|word| each_of(&word.0, look)),
        }
    }
}
