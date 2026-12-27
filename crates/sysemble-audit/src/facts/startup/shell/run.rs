//! What a script does, as far as its text and the files on the disk say so.
//!
//! It is gone through as a shell would: loops with each of their words,
//! functions with the words they are called with, and of branches those that
//! are taken. Where only the running system knows which one that is, each is
//! gone through, and [`Command::only`] says so. Nothing is run by that: a
//! command is taken to do what it is for, and only the shell's own ones change
//! anything here.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use super::bodies::{Body, Whose};
use super::conditions::{answer, either, is_one};
use super::line::{finds, goes_by_the_line, is_told};
use super::options::sorted;
use super::sums::{self, names, sum, Sum};
use super::syntax::{number, Arm, Document, How, Joined, Kind, List, Loop, Node, Of, Over};
use super::syntax::{Parser, Part, Pipe, Seen, Set, Statement, Word};
use super::variables::{Changed, Function, Value, Variables, Words};
use super::{assigned, unmarked, whole, Command, Joint, COMMANDS_MAX, MARK};
use crate::facts::start_names::is_of_its_own;
use crate::text::{has_pattern, shown};
use crate::tree::{name, split};

/// What a script can ask the disk.
pub(crate) trait Disk {
    /// Where a file really is, and its text: one that a script reads in.
    /// `None` in it when there is none, and else when nobody knows.
    fn read_in(&self, path: &[u8]) -> Option<Option<(Vec<u8>, Vec<u8>)>>;
    /// `[ -x path ]`. Nobody knows of what may only be made later.
    fn is(&self, sign: u8, path: &[u8]) -> Option<bool>;
    /// The files that fit a pattern. Nobody knows of those made later.
    fn fit(&self, pattern: &[u8]) -> Option<Vec<Vec<u8>>>;
    /// Whether there is time for so many letters more. It is one for all
    /// scripts together.
    fn spend(&self, letters: usize) -> bool;
    /// Whether a function is known by what it does, whatever is in it.
    fn is_known(&self, function: &[u8]) -> bool;
    /// Whether to leave out what the shell does by itself and nobody else sees:
    /// `[ -e x ]`, `shift`, `echo x` to nobody.
    fn leaves_out(&self) -> bool {
        false
    }
    /// What is in a file that goes by the words for the kernel, where it is known
    /// which these are.
    fn told(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
    /// A script reads one of these in a way that is not followed here.
    fn line_is_lost(&self) {}
}

/// Commands in commands, functions in functions, and all of that together. In
/// the largest scripts it is some twenty.
const DEEP: usize = 60;
/// Functions that are open at a time.
const CALLS_MAX: usize = 16;
/// What a command costs, and so many letters that are only written once more
/// cost as much as one that is read.
const STEP: usize = 64;
const LETTERS: usize = 8;
/// What one script may cost: the largest ones that systems bring need a quarter
/// of it.
pub(super) const STEPS_MAX: usize = 8 * 1024 * 1024;
/// A file that is longer is not kept for the next time that it is read in.
const FILE_MAX: usize = 256 * 1024;
/// So often a loop is gone through whose condition is known each time.
const ROUNDS_MAX: usize = 64;
/// So many other values are tried for one command.
const OTHERS_MAX: usize = 8;
/// In a function that is tried with another value nothing else is tried: there
/// a question has no answer.
const TRYING_MAX: usize = 1;
/// Of two variables all pairs are tried as long as there are no more than so
/// many.
const PAIRS_MAX: usize = 4;

/// Commands that only say something: with another word they say another thing.
const SAYS: &[&str] = &[
    "echo", "printf", "[", "[[", "test", ":", "true", "false", "logger", "exit", "return", "shift",
    "set", "unset", "local", "export", "readonly", "declare", "typeset", "read", "sleep", "cd",
];

/// Programs that only read and say something, too.
const READS: &[&str] = &[
    "grep", "egrep", "fgrep", "cat", "cut", "tr", "head", "tail", "wc", "sort", "uniq", "ls",
    "basename", "dirname", "readlink", "realpath", "expr", "seq", "date", "uname", "id", "which",
    "type", "stat", "getent", "tty", "locale", "hostname", "whoami", "kill", "wait", "tput",
];

/// Those of the first ones that neither write nor start anything, wherever what
/// they say goes.
const SILENT: &[&str] = &[
    "[", "[[", "test", ":", "false", "exit", "return", "shift", "set", "unset", "break",
    "continue", "sleep", "cd",
];

/// Functions that others call than the script they are in, by the first line of
/// it: those that are called when the system starts, and the first of which is
/// enough where it is there; and those that are called at other times.
type Frame = (
    &'static str,
    &'static [&'static [&'static str]],
    &'static [&'static str],
);
const OF_FRAMES: &[Frame] = &[
    (
        // `/etc/rc.common`
        "rc.common",
        &[
            &["boot", "start", "start_service"],
            &["service_triggers"],
            &["service_started"],
        ],
        &[
            "start",
            "start_service",
            "reload",
            "reload_service",
            "restart",
        ],
    ),
    (
        // `openrc-run(8)`
        "openrc-run",
        &[&["start_pre"], &["start"], &["start_post"]],
        &["reload", "restart"],
    ),
    (
        "runscript",
        &[&["start_pre"], &["start"], &["start_post"]],
        &["reload", "restart"],
    ),
];

/// Whether the shell does this by itself, without a program.
pub(crate) fn is_of_the_shell(word: &[u8]) -> bool {
    const OTHERS: &[&str] = &[
        ".",
        "source",
        "eval",
        "exec",
        "trap",
        "command",
        "builtin",
        "type",
        "ulimit",
        "umask",
        "wait",
        "jobs",
        "bg",
        "fg",
        "kill",
        "getopts",
        "hash",
        "alias",
        "unalias",
        "let",
        "pwd",
        "pushd",
        "popd",
        "dirs",
        "mapfile",
        "readarray",
        "enable",
        "shopt",
        "times",
        "history",
        "bind",
        "complete",
        "compgen",
        "caller",
        "disown",
        "suspend",
        "logout",
        "fc",
        "help",
        "function",
        "chdir",
        "break",
        "continue",
    ];
    let all = [SAYS, SILENT, OTHERS].into_iter().flatten();
    all.clone()
        .any(|own| own.as_bytes() == word && *own != "logger")
}

/// The same, and a program of that name is no other thing: `/usr/bin/getopts` is
/// there because a standard asks for a file, and no shell starts it.
pub(crate) fn is_only_of_the_shell(word: &[u8]) -> bool {
    const PROGRAMS_TOO: &[&str] = &[
        "echo", "printf", "[", "test", "true", "false", "sleep", "kill", "pwd", "logger", "help",
        "let", "bind", "history", "enable", "suspend", "logout",
    ];
    is_of_the_shell(word) && !PROGRAMS_TOO.iter().any(|own| own.as_bytes() == word)
}

/// Why something is not run each time, and what is so where it is not.
#[derive(Debug)]
pub(super) struct Only {
    then: Arc<str>,
    otherwise: Arc<str>,
}

/// Whether something is run when its script is.
#[derive(Debug, Clone, Default)]
pub(super) enum Runs {
    #[default]
    Yes,
    No,
    /// Only the running system knows.
    Only(Rc<Only>),
}

impl Runs {
    fn only(then: String, otherwise: String) -> Runs {
        Runs::Only(Rc::new(Only {
            then: then.into(),
            otherwise: otherwise.into(),
        }))
    }

    /// Where a command succeeds, or one word is another.
    fn of(is_so: Option<bool>, only: impl FnOnce() -> Runs) -> Runs {
        match is_so {
            Some(true) => Runs::Yes,
            Some(false) => Runs::No,
            None => only(),
        }
    }

    fn succeeds(command: &[u8]) -> Runs {
        let command = short(command);
        Runs::only(
            format!("only where `{command}` succeeds"),
            format!("only where `{command}` fails"),
        )
    }

    fn is(word: &[u8], other: &[u8]) -> Runs {
        let (word, other) = (short(word.trim_ascii()), short(other));
        let word = word.trim_matches('"');
        if other.is_empty() {
            return Runs::only(
                format!("only where `{word}` is empty"),
                format!("only where `{word}` is not empty"),
            );
        }
        Runs::only(
            format!("only where `{word}` is `{other}`"),
            format!("only where `{word}` is not `{other}`"),
        )
    }

    fn in_a_loop(says: String) -> Runs {
        let otherwise = "only where it has not ended in a loop before".to_string();
        Runs::only(says, otherwise)
    }

    /// The innermost one says most.
    pub fn and(&self, inner: &Runs) -> Runs {
        match (self, inner) {
            (Runs::No, _) | (_, Runs::No) => Runs::No,
            (own, Runs::Yes) => own.clone(),
            (_, inner) => inner.clone(),
        }
    }

    fn not(&self) -> Runs {
        match self {
            Runs::Yes => Runs::No,
            Runs::No => Runs::Yes,
            Runs::Only(only) => Runs::Only(Rc::new(Only {
                then: Arc::clone(&only.otherwise),
                otherwise: Arc::clone(&only.then),
            })),
        }
    }

    fn is_never(&self) -> bool {
        matches!(self, Runs::No)
    }

    pub fn is_certain(&self) -> bool {
        matches!(self, Runs::Yes)
    }

    fn is_the_same(&self, other: &Runs) -> bool {
        match (self, other) {
            (Runs::Yes, Runs::Yes) | (Runs::No, Runs::No) => true,
            (Runs::Only(own), Runs::Only(other)) => Rc::ptr_eq(own, other),
            _ => false,
        }
    }

    /// This is what has to be so by now: what of it was not where `begins` was.
    fn since(&self, begins: &Runs) -> Runs {
        match self.is_the_same(begins) {
            true => Runs::Yes,
            false => self.clone(),
        }
    }

    fn says(&self) -> Option<Arc<str>> {
        match self {
            Runs::Only(only) => Some(Arc::clone(&only.then)),
            _ => None,
        }
    }
}

fn short(text: &[u8]) -> String {
    const MOST: usize = 80;
    let line: Vec<&[u8]> = text
        .split(|b| b.is_ascii_whitespace())
        .filter(|word| !word.is_empty())
        .collect();
    let line = without_marks(&line.join(&b' '));
    match line.len() > MOST {
        true => shown(&[&line[..MOST], "…".as_bytes()].concat()),
        false => shown(&line),
    }
}

/// As it was written: `\0$x\0` is `$x`.
fn without_marks(text: &[u8]) -> Vec<u8> {
    text.iter().copied().filter(|b| *b != MARK).collect()
}

/// What of a script is over once it has come to `exit`, `return`, `break` or
/// `continue`.
#[derive(Debug, Clone, Default)]
pub(super) struct GoesOn {
    pub script: Runs,
    pub function: Runs,
    /// Each loop that is open.
    loops: Vec<OfALoop>,
    /// [`Runner::here`] where the function begins: what hangs on that alone is
    /// done each time that the function is.
    begins: Runs,
    late: Late,
}

#[derive(Debug, Clone, Default)]
struct OfALoop {
    goes_on: Runs,
    round: Runs,
    /// The same as above, for all of it and for the round it is in.
    begins: Runs,
    round_begins: Runs,
    late: Late,
}

/// What variables had before something was put into them behind a `continue`,
/// a `break` or a `return` that only the running system decides about: behind
/// the loop or the function they may still have that.
type Late = Vec<(Vec<u8>, Option<Value>)>;

#[derive(Clone, Copy)]
pub(super) enum Ends {
    Script,
    Function,
    Loop,
    Round,
}

/// One word, once the values are filled in.
#[derive(Debug, Clone, Default)]
pub(super) struct Field {
    /// With marks.
    pub text: Vec<u8>,
    pub is_quoted: bool,
    /// There is a star in it that is none of a text.
    pub is_pattern: bool,
    /// Nothing else can be there.
    pub is_sure: bool,
}

type Kept = Vec<(Vec<u8>, Option<Value>)>;

pub(super) struct Runner<'a> {
    pub known: &'a mut Variables,
    pub found: Vec<Command>,
    pub is_whole: bool,
    disk: Option<&'a dyn Disk>,
    /// Whether what comes next is run, by the branches it stands in.
    pub here: Runs,
    pub goes_on: GoesOn,
    /// The rest of this branch is never come to.
    is_over: bool,
    /// Not everything in it has its place: nothing is certain then.
    is_guessed: bool,
    /// What is said here goes somewhere: into a file, a pipe or a variable.
    pub is_heard: bool,
    /// The file that is read in now.
    by: Option<Arc<[u8]>>,
    /// The function nobody calls that is looked at now.
    function: Option<Arc<[u8]>>,
    /// The functions of this script, and before which command each is written.
    defined: Vec<(Vec<u8>, usize)>,
    called: BTreeSet<Vec<u8>>,
    /// Those that a command is told the name of, and by which: `config_foreach f`.
    handed_on: BTreeMap<Vec<u8>, Vec<u8>>,
    /// Whether one only says something, whatever words it is given.
    quiet: BTreeMap<Vec<u8>, bool>,
    /// What a `getopt` put out, where only the running system knows some of it.
    options: Vec<Vec<u8>>,
    /// Those that are open, with their words.
    calls: Vec<(Vec<u8>, Words)>,
    /// What the variables of its own had before, for each of them.
    own: Vec<Kept>,
    /// What `return` said.
    pub returned: Option<Option<bool>>,
    /// Whether the last `$(…)` succeeded.
    heard: Option<bool>,
    /// The bodies that were gone through, by their numbers.
    pub bodies: HashMap<usize, Body>,
    /// For each of those that are open what the ones in it cost.
    pub costs: Vec<usize>,
    /// The files that were read in, by where they are.
    files: HashMap<Vec<u8>, Rc<File>>,
    /// Where the commands of the last statement begin.
    begin: usize,
    pipes: usize,
    deep: usize,
    pub steps: usize,
    /// Variables with other values that were asked for, and those that were in
    /// a question: `[ "$x" ]`.
    unsure: Vec<Vec<u8>>,
    tested: Vec<Vec<u8>>,
    /// Those of the first ones that something stands for where they have none:
    /// `${x:-y}`, or `y` in `$x y`.
    instead: Vec<Vec<u8>>,
    /// A word was left out that may be there: `$x`, of which nobody knows
    /// whether there is something in it.
    vanished: bool,
    /// So many times one of these values is tried now, one in another.
    trying: usize,
    /// The file that comes out of the pipe, when it goes by the words for the
    /// kernel.
    piped: Option<Vec<u8>>,
    /// So often a script reads these words in a way that is not followed.
    pub not_followed: usize,
}

/// A file that is read in.
struct File {
    number: usize,
    statements: Vec<Statement>,
    is_whole: bool,
}

impl<'a> Runner<'a> {
    pub fn of(known: &'a mut Variables, disk: Option<&'a dyn Disk>) -> Runner<'a> {
        Runner {
            known,
            found: Vec::new(),
            is_whole: true,
            disk,
            here: Runs::Yes,
            goes_on: GoesOn::default(),
            is_over: false,
            is_guessed: false,
            is_heard: false,
            by: None,
            function: None,
            defined: Vec::new(),
            called: BTreeSet::new(),
            handed_on: BTreeMap::new(),
            quiet: BTreeMap::new(),
            options: Vec::new(),
            calls: Vec::new(),
            own: Vec::new(),
            returned: None,
            heard: None,
            bodies: HashMap::new(),
            costs: Vec::new(),
            files: HashMap::new(),
            begin: 0,
            pipes: 0,
            deep: 0,
            steps: STEPS_MAX,
            unsure: Vec::new(),
            tested: Vec::new(),
            instead: Vec::new(),
            vanished: false,
            trying: 0,
            piped: None,
            not_followed: 0,
        }
    }

    /// All of a script, and what others call in it.
    pub fn script(&mut self, text: &[u8]) {
        self.text(text);
        let first = text.split(|b| *b == b'\n').next().unwrap_or_default();
        let frame = OF_FRAMES.iter().find(|(frame, ..)| {
            let mut words = first.split(|b| b.is_ascii_whitespace() || *b == b'/');
            first.starts_with(b"#!") && words.any(|word| word == frame.as_bytes())
        });
        if let Some((_, at_the_start, at_other_times)) = frame {
            // It has functions of its own for them.
            self.known.and_functions = true;
            for names in *at_the_start {
                let is_there = |name: &&&str| self.is_a_function(name.as_bytes());
                if let Some(name) = names.iter().find(is_there) {
                    self.call_by_itself(name.as_bytes(), &Runs::Yes);
                }
            }
            for name in at_other_times.iter().map(|name| name.as_bytes()) {
                if self.is_a_function(name) && !self.called.contains(name) {
                    let says = format!("only when it is told to `{}`", shown(name));
                    let runs = Runs::only(says.clone(), says);
                    // What it leaves is nothing to the program that was started
                    // long before.
                    self.apart(|it| it.call_by_itself(name, &runs));
                }
            }
        }
        while let Some((name, by)) = self.handed_on.pop_first() {
            if self.is_a_function(&name) && !self.called.contains(&name) {
                let says = format!(
                    "only when `{}` calls the function `{}` that it is told",
                    short(&by),
                    shown(&name)
                );
                self.call_by_itself(&name, &Runs::only(says.clone(), says));
            }
        }
        self.functions_nobody_calls();
    }

    /// Somebody else calls it, and with which words nobody knows.
    fn call_by_itself(&mut self, name: &[u8], runs: &Runs) {
        let goes_on = std::mem::take(&mut self.goes_on);
        self.is_over = false;
        let mut words = vec![self.unknown(b"$@"); 2];
        words[0].text = name.to_vec();
        self.where_it_is(runs, |it| it.call(&words, &[], false));
        self.goes_on = goes_on;
    }

    /// What stands in them is not left out: somebody may call them whom nobody
    /// sees here. Their commands get to where the function is written.
    fn functions_nobody_calls(&mut self) {
        let defined = std::mem::take(&mut self.defined);
        let found = std::mem::take(&mut self.found);
        let mut each: Vec<(usize, Vec<Command>)> = Vec::new();
        self.goes_on = GoesOn::default();
        for (name, at) in defined {
            // Another one can have called it by now.
            if !self.called.insert(name.clone()) {
                continue;
            }
            let says = format!(
                "nothing is seen to call the function `{}` that it stands in",
                shown(&name)
            );
            self.function = Some(name.as_slice().into());
            self.known.words = Arc::new(Words::unknown());
            self.is_over = false;
            let bodies = self.known.functions.get(&name).cloned().unwrap_or_default();
            let runs = Runs::only(says.clone(), says);
            self.apart(|it| {
                for one in &bodies {
                    it.where_it_is(&runs, |it| it.node(&one.body, false));
                }
            });
            each.push((at, std::mem::take(&mut self.found)));
        }
        self.function = None;
        if each.is_empty() {
            self.found = found;
            return;
        }
        let mut each = each.into_iter().peekable();
        for (index, command) in found.into_iter().enumerate() {
            while let Some((_, commands)) = each.next_if(|(at, _)| *at <= index) {
                self.found.extend(commands);
            }
            self.found.push(command);
        }
        self.found.extend(each.flat_map(|(_, commands)| commands));
    }

    fn is_a_function(&self, name: &[u8]) -> bool {
        self.known.functions.contains_key(name)
            && !self.disk.is_some_and(|disk| disk.is_known(name))
    }

    /// All commands of a text, one after the other.
    fn text(&mut self, text: &[u8]) -> Option<bool> {
        if self.deep >= DEEP || !self.spend(text.len()) {
            self.is_whole = false;
            return None;
        }
        let mut parser = Parser::of(text);
        let mut status = Some(true);
        while let Some(statement) = parser.next() {
            if self.deep == 0 {
                self.begin = self.found.len();
            }
            status = self.statement(&statement);
            if self.is_over || self.now().is_never() || self.steps == 0 {
                break;
            }
        }
        self.is_whole &= parser.is_whole;
        status
    }

    /// Whether what comes next is run, all in all.
    pub fn now(&self) -> Runs {
        let mut now = self.goes_on.script.and(&self.goes_on.function);
        for one in &self.goes_on.loops {
            now = now.and(&one.goes_on).and(&one.round);
        }
        now.and(&self.here)
    }

    /// Something else has to be so for all that comes next, and what began here
    /// begins there now. Gives back what it was.
    pub fn moves_to(&mut self, here: Runs) -> Runs {
        let before = std::mem::replace(&mut self.here, here);
        let of_loops = self.goes_on.loops.iter_mut();
        let of_loops = of_loops.flat_map(|one| [&mut one.begins, &mut one.round_begins]);
        for begins in of_loops.chain([&mut self.goes_on.begins]) {
            if begins.is_the_same(&before) {
                begins.clone_from(&self.here);
            }
        }
        before
    }

    /// Whether there is something left of what a script may cost.
    pub fn spend(&mut self, letters: usize) -> bool {
        let has_room = self.found.len() < COMMANDS_MAX;
        let has_time = self.disk.is_none_or(|disk| disk.spend(letters));
        self.steps = self.steps.saturating_sub(letters);
        if !has_room || !has_time {
            self.steps = 0;
        }
        self.is_whole &= self.steps > 0;
        self.steps > 0
    }

    /// Something that is only run where this is so.
    fn where_it_is<T: Default>(&mut self, runs: &Runs, look: impl FnOnce(&mut Self) -> T) -> T {
        let here = self.here.and(runs);
        if here.is_never() {
            return T::default();
        }
        if runs.is_certain() {
            let is_over = std::mem::take(&mut self.is_over);
            let said = look(self);
            self.is_over = is_over;
            return said;
        }
        let (said, end) = self.a_branch(runs, look);
        self.known.after_one_of(&Vec::from_iter(end), true);
        said
    }

    /// A branch by itself: what it changes, unless the script ends in it.
    /// Behind it all is as it was before.
    fn a_branch<T>(
        &mut self,
        runs: &Runs,
        look: impl FnOnce(&mut Self) -> T,
    ) -> (T, Option<Changed>) {
        let here = self.here.and(runs);
        let here = std::mem::replace(&mut self.here, here);
        let is_over = std::mem::take(&mut self.is_over);
        let begin = self.known.begin();
        let said = look(self);
        let end = self.known.end_of_a_branch(&begin);
        let ends_here = std::mem::replace(&mut self.is_over, is_over);
        self.here = here;
        (said, (!ends_here).then_some(end))
    }

    /// Something that changes nothing out here: `( … )`, `$(…)`, the parts of a
    /// pipe.
    fn apart<T>(&mut self, look: impl FnOnce(&mut Self) -> T) -> T {
        let (goes_on, is_over) = (self.goes_on.clone(), std::mem::take(&mut self.is_over));
        let begin = self.known.begin();
        let said = look(self);
        self.known.back_to(&begin);
        (self.goes_on, self.is_over) = (goes_on, is_over);
        said
    }

    /// `exit`, `return`, `break`, `continue`
    pub fn ends(&mut self, what: Ends) {
        // Where a branch may end elsewhere nothing is over.
        if self.is_guessed {
            return;
        }
        // Whether it comes to this each time that what ends here is run. That
        // something around it may not be run is another matter.
        let GoesOn {
            function,
            loops,
            begins,
            ..
        } = &self.goes_on;
        let of_loops = loops
            .iter()
            .fold(Runs::Yes, |all, one| all.and(&one.goes_on).and(&one.round));
        let is_come_to = match (what, loops.last()) {
            (Ends::Script, _) => function.and(&of_loops).and(&self.here),
            (Ends::Function, _) => of_loops.and(&self.here.since(begins)),
            (Ends::Loop, Some(one)) => one.round.and(&self.here.since(&one.begins)),
            (Ends::Round, Some(one)) => self.here.since(&one.round_begins),
            (Ends::Loop | Ends::Round, None) => return,
        };
        let last = self.goes_on.loops.last_mut();
        let ends = match (what, last) {
            (Ends::Script, _) => &mut self.goes_on.script,
            (Ends::Function, _) => &mut self.goes_on.function,
            (Ends::Loop, Some(one)) => &mut one.goes_on,
            (Ends::Round, Some(one)) => &mut one.round,
            (Ends::Loop | Ends::Round, None) => return,
        };
        *ends = ends.and(&is_come_to.not());
        self.is_over = true;
    }

    /// `return 1`. Where an earlier one is come to at times the function says
    /// one of both.
    pub fn returns(&mut self, status: Option<bool>) {
        let earlier = self
            .returned
            .filter(|_| !self.goes_on.function.is_certain());
        self.returned = Some(match earlier {
            Some(earlier) => status.filter(|_| earlier == status),
            None => status,
        });
    }

    fn begins_a_loop(&mut self) {
        self.goes_on.loops.push(OfALoop {
            begins: self.here.clone(),
            ..OfALoop::default()
        });
    }

    // ---- What stands together.

    fn list(&mut self, list: &List) -> Option<bool> {
        let mut status = Some(true);
        for statement in &list.0 {
            if self.is_over || self.steps == 0 || self.now().is_never() {
                break;
            }
            status = self.statement(statement);
        }
        status
    }

    fn statement(&mut self, statement: &Statement) -> Option<bool> {
        if statement.is_guessed && !self.is_guessed {
            self.is_guessed = true;
            let says = "it is not clear what belongs to what in that script".to_string();
            let runs = Runs::only(says.clone(), says);
            self.where_it_is(&runs, |it| it.and_or(statement));
            self.is_guessed = false;
            return None;
        }
        self.and_or(statement)
    }

    /// `a && b || c`
    fn and_or(&mut self, statement: &Statement) -> Option<bool> {
        let mut status = self.pipe(&statement.first);
        for next in &statement.rest {
            if self.is_over || self.now().is_never() {
                break;
            }
            let is_and = next.is_and;
            match status {
                Some(succeeds) if succeeds == is_and => status = self.pipe(&next.pipe),
                Some(_) => {}
                None => {
                    let succeeds = Runs::succeeds(&next.behind);
                    let runs = if is_and { succeeds } else { succeeds.not() };
                    let after = self.where_it_is(&runs, |it| it.pipe(&next.pipe));
                    status = after.filter(|succeeds| *succeeds != is_and);
                }
            }
        }
        status
    }

    fn pipe(&mut self, pipe: &Pipe) -> Option<bool> {
        let mut status = None;
        if let [alone] = &pipe.parts[..] {
            status = self.node(alone, false);
        } else {
            self.pipes += 1;
            let number = self.pipes;
            // `cat x |`
            let says = |part: &Node| match &part.kind {
                Kind::Simple(sets, words) if sets.is_empty() && part.joined.is_empty() => {
                    match &words.iter().map(Word::plain).collect::<Vec<_>>()[..] {
                        [Some(b"cat"), Some(file)] if is_told(file) => Some(file.to_vec()),
                        _ => None,
                    }
                }
                _ => None,
            };
            let first = says(&pipe.parts[0]);
            for (index, part) in pipe.parts.iter().enumerate() {
                self.piped = first.clone().filter(|_| index == 1);
                let from = self.found.len();
                // All that says something into the pipe belongs to it, and at
                // its end what reads first.
                let is_last = index + 1 == pipe.parts.len();
                let before = self.is_heard;
                self.is_heard |= !is_last;
                status = self.apart(|it| it.node(part, index > 0));
                self.is_heard = before;
                let most = if is_last { 1 } else { usize::MAX };
                let own = out_here(&mut self.found[from..]).take(most);
                own.for_each(|command| command.pipe = number);
            }
            self.piped = None;
        }
        let status = status.filter(|_| !self.is_guessed);
        status.map(|succeeds| succeeds != pipe.is_not)
    }

    fn node(&mut self, node: &Node, is_piped: bool) -> Option<bool> {
        if self.deep >= DEEP || !self.spend(STEP) {
            self.is_whole = false;
            return None;
        }
        self.deep += 1;
        let from = self.found.len();
        let is_heard = self.is_heard;
        self.is_heard |= has_a_file(&node.joined);
        let status = match &node.kind {
            Kind::Simple(sets, words) => {
                let status = self.simple(sets, words, &node.joined, is_piped);
                self.is_heard = is_heard;
                self.deep -= 1;
                return status;
            }
            Kind::Together(list) => self.list(list),
            Kind::Apart(list) => self.apart(|it| it.list(list)),
            Kind::If(arms, other) => self.branches(arms, other.as_ref()),
            Kind::For(one) => {
                self.each(one);
                None
            }
            Kind::While(one) => {
                self.again_and_again(one);
                None
            }
            Kind::Case(word, all, says) => {
                self.cases(word, all, says);
                None
            }
            Kind::Function(name, body, number) => {
                self.function_is(name, body, *number);
                self.deep -= 1;
                return Some(true);
            }
            Kind::Count(text) => {
                self.unsure.clear();
                let (sum, is_sure) = self.counts(text);
                sum.filter(|_| is_sure).map(|sum| sum != 0)
            }
            Kind::Open(lists) => {
                lists.iter().for_each(|list| _ = self.list(list));
                self.deep -= 1;
                return None;
            }
        };
        self.is_heard = is_heard;
        self.deep -= 1;
        self.closed(from, is_piped, &node.joined);
        status
    }

    /// The commands from there on stand in brackets of some kind.
    fn closed(&mut self, from: usize, is_piped: bool, joined: &[Joined]) {
        let has_one = self.found.len() > from;
        if has_one {
            let first = &mut self.found[from];
            first.before.insert(0, Joint::List);
            if is_piped {
                first.before.insert(0, Joint::Pipe);
            }
            let last = self.found.last_mut();
            last.unwrap().after.push(Joint::List);
        }
        self.goes_into(joined, has_one);
    }

    /// `{ x; } > y`: the files that a list goes to.
    fn goes_into(&mut self, joined: &[Joined], has_one: bool) {
        if joined.is_empty() || self.now().is_never() {
            return;
        }
        let mut command = self.joined(joined);
        if !command.to.is_empty() {
            command.before.extend(has_one.then_some(Joint::Into));
            self.push(command);
        }
    }

    fn branches(&mut self, arms: &[Arm], other: Option<&List>) -> Option<bool> {
        let (mut rest, mut ends) = (Runs::Yes, Vec::new());
        for arm in arms {
            let succeeds = self.where_it_is(&rest, |it| it.list(&arm.condition));
            let succeeds = succeeds.filter(|_| !self.is_guessed);
            let runs = Runs::of(succeeds, || Runs::succeeds(&arm.says));
            let own = rest.and(&runs);
            if own.is_certain() {
                return self.where_it_is(&own, |it| it.list(&arm.body));
            }
            if !own.is_never() {
                ends.extend(self.a_branch(&own, |it| it.list(&arm.body)).1);
            }
            rest = rest.and(&runs.not());
            if rest.is_never() {
                break;
            }
        }
        match other.filter(|_| !rest.is_never()) {
            Some(other) if rest.is_certain() => {
                return self.where_it_is(&rest, |it| it.list(other));
            }
            Some(other) => ends.extend(self.a_branch(&rest, |it| it.list(other)).1),
            None => {}
        }
        let or_none = other.is_none() && !rest.is_never();
        self.known.after_one_of(&ends, or_none);
        None
    }

    fn cases(&mut self, word: &Word, all: &[Of], says: &[u8]) {
        let word = self.together(&word.0);
        let (mut rest, mut goes_on) = (Runs::Yes, Runs::No);
        let mut ends = Vec::new();
        for of in all {
            let mut fits = Some(false);
            for pattern in &of.patterns {
                let pattern = self.pattern(&pattern.0);
                fits = either(fits, is_one(&pattern, &word));
            }
            let is_it = Runs::of(fits, || Runs::is(says, &of.says));
            let runs = match goes_on {
                Runs::No => rest.and(&is_it),
                before => before,
            };
            match () {
                () if runs.is_never() => {}
                // The next one goes on with what this one changed.
                () if runs.is_certain() || of.goes_on => {
                    _ = self.where_it_is(&runs, |it| it.list(&of.body));
                }
                () => ends.extend(self.a_branch(&runs, |it| it.list(&of.body)).1),
            }
            goes_on = if of.goes_on { runs } else { Runs::No };
            rest = rest.and(&is_it.not());
        }
        self.known.after_one_of(&ends, !rest.is_never());
    }

    /// `for x in a b; do c; done`: with each of them.
    fn each(&mut self, one: &Over) {
        let (name, body) = (&one.name[..], &one.body);
        let words = one.words.as_deref();
        let mut fields = Vec::new();
        self.unsure.clear();
        match words {
            Some(words) => {
                for word in words {
                    self.fields(word, &mut fields);
                }
            }
            None => {
                self.known.asks_words();
                let all = self.known.words.all().into_iter();
                fields.extend(all.map(|(text, is_sure)| Field {
                    text,
                    is_sure,
                    ..Field::default()
                }));
            }
        }
        // Other values that a variable in these words can have.
        let others = self.with_others(false, |it| {
            let mut fields = Vec::new();
            for word in words.unwrap_or_default() {
                it.fields(word, &mut fields);
            }
            fields
        });
        for field in others.into_iter().flatten() {
            if !fields.iter().any(|own| own.text == field.text) {
                fields.push(Field {
                    is_sure: false,
                    ..field
                });
            }
        }
        // What it is, whether that is sure, and whether there is one in any case.
        let mut rounds: Vec<(Vec<u8>, bool, bool)> = Vec::new();
        // As it is written.
        let open = [&[MARK][..], b"$", name, &[MARK]].concat();
        for field in fields {
            let Field { text, is_sure, .. } = &field;
            if !field.is_pattern {
                let mut parts = text.split(|b| *b == MARK).step_by(2);
                let has_letters = parts.any(|part| !part.is_empty());
                rounds.push(match text.contains(&MARK) && !has_letters {
                    true => (open.clone(), false, false),
                    false => (text.clone(), *is_sure, *is_sure || text.contains(&MARK)),
                });
                continue;
            }
            match self.files(&field) {
                Some(files) => {
                    let each = files.into_iter();
                    rounds.extend(each.map(|path| (path, *is_sure, *is_sure)));
                }
                None => {
                    // Which files there are is not known; in which directory is.
                    let (directory, last) = split(&field.text);
                    let is_below = has_pattern(last) && !has_pattern(directory);
                    let is_below = is_below && field.text.contains(&b'/');
                    rounds.push((
                        match is_below {
                            true => [directory, b"/", &open].concat(),
                            false => open.clone(),
                        },
                        false,
                        false,
                    ));
                }
            }
        }
        let (mut asks, mut set) = (false, BTreeSet::new());
        body.each(&mut |seen| match seen {
            Seen::Value(other) => asks |= other == name,
            Seen::Set(other) => _ = set.insert(other),
            Seen::Command(words) => set.extend(set_by(words)),
            Seen::File => {}
        });
        // What does not ask for the word is the same each time.
        if !asks && rounds.len() > 1 {
            let is_there = rounds.iter().any(|(.., is_there)| *is_there);
            rounds.truncate(1);
            rounds[0].2 = is_there;
        }
        if rounds.iter().any(|(.., is_there)| !is_there) {
            set.iter().for_each(|name| self.known.is_unsure(name));
        }
        self.begins_a_loop();
        let mut rounds = rounds.into_iter();
        while let Some((mut text, mut is_sure, is_there)) = rounds.next() {
            // All that are left are one of which nobody knows the word.
            let is_one = self.is_dear(one.number);
            if is_one && rounds.len() > 0 {
                (text, is_sure) = (open.clone(), false);
            }
            let runs = Runs::of(is_there.then_some(true), || {
                Runs::in_a_loop(format!("only for what is in `{}` then", short(&one.says)))
            });
            let value = Value::of(text, is_sure);
            let is_over = self.a_round(one.number, &runs, &mut |it| {
                it.is_whole &= it.known.set(name.to_vec(), value.clone());
                it.list(body)
            });
            if is_one || is_over {
                break;
            }
        }
        self.goes_on.loops.pop();
    }

    /// One round of a loop, and for one that is only gone through in general as
    /// many as it takes: what one leaves the next one asks for. Whether the loop
    /// is over by that.
    fn a_round(
        &mut self,
        number: usize,
        runs: &Runs,
        look: &mut dyn FnMut(&mut Self) -> Option<bool>,
    ) -> bool {
        /// Nothing that anybody writes has something new more often.
        const MOST: usize = 16;
        for round in 0..=MOST {
            let is_dear = self.is_dear(number);
            let is_new = self.where_it_is(runs, |it| {
                let here = it.here.clone();
                if let Some(one) = it.goes_on.loops.last_mut() {
                    one.round_begins = here;
                }
                it.body(number, Whose::Loop, look).1
            });
            let (mut is_over, mut late) = (false, Late::new());
            if let Some(one) = self.goes_on.loops.last_mut() {
                one.round = Runs::Yes;
                is_over = one.goes_on.is_never();
                late = std::mem::take(&mut one.late);
            }
            self.were_late(late);
            is_over |= self.now().is_never() || self.steps == 0;
            if is_over || !is_dear || !is_new {
                return is_over;
            }
            self.is_whole &= round < MOST;
        }
        false
    }

    /// `while a; do b; done`: as long as the answer is known each time, and
    /// once more where it is not.
    fn again_and_again(&mut self, one: &Loop) {
        let (mut set, mut shifts, mut went) = (BTreeSet::new(), false, false);
        let mut asked = BTreeSet::new();
        let mut look = |seen: Seen| match seen {
            Seen::Value(name) => _ = asked.insert(name.to_vec()),
            Seen::File => {}
            Seen::Set(name) => _ = set.insert(name.to_vec()),
            Seen::Command(words) => {
                set.extend(set_by(words).into_iter().map(<[u8]>::to_vec));
                let first = words.first().and_then(Word::plain).unwrap_or_default();
                shifts |= first == b"shift" || first == b"set";
                went |= first == b"cd";
            }
        };
        one.condition.each(&mut look);
        one.body.each(&mut look);
        let step = one.step.as_deref().unwrap_or_default();
        for (name, is_set) in names(step) {
            asked.insert(name.to_vec());
            is_set.then(|| set.insert(name.to_vec()));
        }
        let changes = shifts || went || set.iter().any(|name| asked.contains(name));
        // `while true`: that comes to no end here.
        let mut asks = false;
        one.condition
            .each(&mut |seen| asks |= matches!(seen, Seen::Value(_)));
        let most = if asks { ROUNDS_MAX } else { 1 };
        let says = |until: bool| {
            let word = if until { "until" } else { "while" };
            Runs::in_a_loop(format!("only {word} `{}` succeeds", short(&one.says)))
        };
        self.begins_a_loop();
        let mut look = |it: &mut Self| it.list(&one.body);
        let mut rounds = 0;
        loop {
            let succeeds = self.list(&one.condition).filter(|_| !self.is_guessed);
            let runs = succeeds.map(|succeeds| succeeds != one.is_until);
            match runs {
                Some(false) => break,
                Some(true) if rounds == 0 || (rounds < most && changes) => {
                    let is_dear = self.is_dear(one.number);
                    let is_over = self.a_round(one.number, &Runs::Yes, &mut look);
                    if is_dear || is_over {
                        break;
                    }
                    self.counts(step);
                    rounds += 1;
                }
                // Nothing would be another way the next time.
                Some(true) if !changes => break,
                _ => {
                    set.iter().for_each(|name| self.known.is_unsure(name));
                    if shifts {
                        self.known.words = Arc::new(Words::unknown());
                    }
                    if went {
                        self.known.went = None;
                    }
                    self.a_round(one.number, &says(one.is_until), &mut look);
                    set.iter().for_each(|name| self.known.is_unsure(name));
                    break;
                }
            }
        }
        self.goes_on.loops.pop();
    }

    fn function_is(&mut self, name: &[u8], body: &Arc<Node>, number: usize) {
        let is_certain = self.now().is_certain();
        self.known.defines(name);
        let ways = self.known.functions.entry(name.to_vec()).or_default();
        if is_certain {
            ways.clear();
        }
        if ways.iter().all(|way| way.number != number) {
            ways.push(Function {
                number,
                body: Arc::clone(body),
                by: self.by.clone(),
            });
        }
        self.quiet.clear();
        if self.function.is_some() {
            // One in one that nobody calls: only the outer one is told.
            self.node(body, false);
        } else if self.by.is_none() {
            self.defined.push((name.to_vec(), self.begin));
        }
    }

    /// `f a b`: what the function does with these words.
    fn call(&mut self, words: &[Field], joined: &[Joined], is_piped: bool) -> Option<bool> {
        let name = words[0].text.clone();
        let bodies = self.known.functions.get(&name).cloned()?;
        self.called.insert(name.clone());
        let mut words = of_fields_behind(&words[1..]);
        // One that calls itself, and nobody knows how often: with any words.
        let open = self.calls.iter().filter(|(own, _)| *own == name).count();
        if open > 1 && !self.now().is_certain() {
            words = Words::unknown();
        }
        let words_name = name.clone();
        let call = (name, words.clone());
        // With the same words it does the same again.
        if self.calls.contains(&call) {
            return None;
        }
        if self.calls.len() >= CALLS_MAX {
            self.is_whole = false;
            return None;
        }
        let from = self.found.len();
        let here = std::mem::take(&mut self.here);
        let script = self.goes_on.script.clone();
        let goes_on = std::mem::replace(
            &mut self.goes_on,
            GoesOn {
                script,
                ..GoesOn::default()
            },
        );
        self.here = goes_on.function.and(&here);
        for one in &goes_on.loops {
            self.here = one.goes_on.and(&one.round).and(&self.here);
        }
        self.goes_on.begins = self.here.clone();
        let before = std::mem::replace(&mut self.known.words, Arc::new(words));
        let returned = self.returned.take();
        self.calls.push(call);
        self.own.push(Kept::new());
        let mut status = None;
        // One in brackets is a list by itself.
        let is_list = matches!(&bodies[..], [one] if one.body.joined.is_empty());
        for one in &bodies {
            let runs = Runs::of((bodies.len() == 1).then_some(true), || {
                let name = shown(&self.calls.last().unwrap().0);
                let says =
                    format!("only in one of the ways in which the function `{name}` is written");
                Runs::only(says.clone(), says)
            });
            let by = std::mem::replace(&mut self.by, one.by.clone());
            let name = words_name.clone();
            let mut look = |it: &mut Self| it.node(&one.body, is_list && is_piped);
            status = self.where_it_is(&runs, |it| {
                it.body(one.number, Whose::Function(&name), &mut look).0
            });
            self.by = by;
        }
        let status = match &self.goes_on.function {
            _ if bodies.len() > 1 => None,
            Runs::Yes => status,
            Runs::No => self.returned.take().flatten(),
            Runs::Only(_) => None,
        };
        let late = std::mem::take(&mut self.goes_on.late);
        self.were_late(late);
        for (name, value) in self.own.pop().unwrap_or_default().into_iter().rev() {
            self.known.put_back(name, value);
        }
        self.calls.pop();
        (self.returned, self.known.words, self.here) = (returned, before, here);
        let script = std::mem::take(&mut self.goes_on.script);
        self.goes_on = GoesOn { script, ..goes_on };
        match is_list {
            true => self.goes_into(joined, self.found.len() > from),
            false => self.closed(from, is_piped, joined),
        }
        status
    }

    // ---- One command.

    pub fn push(&mut self, mut command: Command) {
        let first = command.words.first().map_or(&b""[..], Vec::as_slice);
        let is_one = |list: &[&str]| list.iter().any(|own| own.as_bytes() == first);
        let nobody_sees = is_one(SILENT)
            || (!self.is_heard && is_one(&["echo", "printf"]))
            || command.words == [&b"exec"[..]];
        if nobody_sees && command.to.is_empty() && self.disk.is_some_and(|disk| disk.leaves_out()) {
            return;
        }
        command.only = self.now().says();
        command.by.clone_from(&self.by);
        command.function.clone_from(&self.function);
        command.went.clone_from(&self.known.went);
        self.pipes += 1;
        command.pipe = self.pipes;
        self.found.push(command);
    }

    fn simple(
        &mut self,
        sets: &[Set],
        words: &[Word],
        joined: &[Joined],
        is_piped: bool,
    ) -> Option<bool> {
        self.unsure.clear();
        self.tested.clear();
        self.instead.clear();
        let status = self.once(sets, words, joined, is_piped);
        let tested = std::mem::take(&mut self.tested);
        if !tested.is_empty() {
            // A question is asked again for each value; nobody has to be told.
            let from = self.found.len();
            self.unsure = tested;
            let all = self.with_others(true, |it| it.once(sets, words, joined, is_piped));
            self.found.truncate(from);
            let first = all.first().copied().flatten();
            return first.filter(|_| all.iter().all(|one| *one == first));
        }
        let has_others = !self.unsure.is_empty();
        let others = self.with_others(false, |it| it.once(sets, words, joined, is_piped));
        let is_the_same = others.iter().all(|other| *other == status);
        status.filter(|_| is_the_same && !(has_others && others.is_empty()))
    }

    /// Do something again for each other value of the variables that were
    /// asked for in it, as if they had that one, and where these are few with
    /// each value of one beside each of the other; `also_now`: for the values
    /// that they have now as well. Where that is too often, the last time is for
    /// all that is left, and stands for values that nobody knows.
    fn with_others<T: Default>(
        &mut self,
        also_now: bool,
        mut look: impl FnMut(&mut Self) -> T,
    ) -> Vec<T> {
        let unsure = std::mem::take(&mut self.unsure);
        let instead = std::mem::take(&mut self.instead);
        if self.trying >= TRYING_MAX {
            return Vec::new();
        }
        let mut asked: Vec<(Vec<u8>, Value, Vec<Vec<u8>>)> = Vec::new();
        for name in unsure {
            let Some(value) = self.known.value(&name).cloned() else {
                continue;
            };
            if value.is_late && !also_now && !instead.contains(&name) {
                continue;
            }
            let mut texts = vec![value.text().clone()];
            texts.extend(value.others.iter().cloned());
            // Without it there would be another command, and not only another
            // word: `$DEBUG rm x`, `${x:-y}`.
            let or_nothing = value.or_nothing && (also_now || instead.contains(&name));
            texts.extend(or_nothing.then(Vec::new));
            asked.push((name, value, texts));
        }
        let mut ways: Vec<Vec<usize>> = vec![vec![0; asked.len()]];
        for (index, (_, _, texts)) in asked.iter().enumerate() {
            let few = ways.len() * texts.len() <= PAIRS_MAX;
            let others = if few {
                ways.clone()
            } else {
                vec![vec![0; asked.len()]]
            };
            for at in 1..texts.len() {
                ways.extend(others.iter().map(|way| {
                    let mut way = way.clone();
                    way[index] = at;
                    way
                }));
            }
        }
        let is_cut = ways.len() > OTHERS_MAX;
        ways.truncate(OTHERS_MAX);
        let ways = ways.into_iter().skip(usize::from(!also_now)).map(Some);
        let mut found = Vec::new();
        for way in ways.chain(is_cut.then_some(None)) {
            let mut runs = Runs::Yes;
            let is_rest = way.is_none();
            let way = way.unwrap_or_else(|| vec![0; asked.len()]);
            for ((name, _, texts), at) in asked.iter().zip(way) {
                let own = [b"$", &name[..]].concat();
                let (value, says) = match is_rest {
                    true => (
                        Value::of(self.unknown(&own).text, false),
                        &b"\xe2\x80\xa6"[..],
                    ),
                    false => (Value::of(texts[at].clone(), true), &texts[at][..]),
                };
                self.known.set(name.clone(), value);
                if at > 0 || is_rest {
                    runs = runs.and(&Runs::is(&own, says));
                }
            }
            self.trying += 1;
            found.push(self.where_it_is(&runs, &mut look));
            self.trying -= 1;
        }
        for (name, value, _) in asked {
            self.known.set(name, value);
        }
        self.unsure.clear();
        found
    }

    /// Whether this only holds for the last of several values.
    fn as_it_is_now(&self) -> Runs {
        let last = self.unsure.last();
        let value = last.and_then(|name| Some((name, self.known.value(name)?)));
        value.map_or(Runs::Yes, |(name, value)| {
            Runs::is(&[b"$", &name[..]].concat(), value.text())
        })
    }

    fn once(
        &mut self,
        sets: &[Set],
        words: &[Word],
        joined: &[Joined],
        is_piped: bool,
    ) -> Option<bool> {
        self.heard = Some(true);
        self.vanished = false;
        let mut fields: Vec<Field> = Vec::new();
        // How many variables were asked for up to the program.
        let mut of_the_program = None;
        let is_a_test = words.first().and_then(Word::plain) == Some(b"[[");
        for word in words {
            // `[[ -n $x ]]`: there it stays one word, also when it is empty.
            if is_a_test {
                let is_text = |part: &Part| matches!(part, Part::Quoted(_) | Part::Together(_));
                fields.push(Field {
                    is_quoted: word.0.iter().any(is_text),
                    ..self.together(&word.0)
                });
                of_the_program.get_or_insert(0);
                continue;
            }
            // `export X=$y`: that does not fall apart.
            let is_set = match word.0.first() {
                Some(Part::Text(text)) => assigned(text).is_some(),
                _ => false,
            };
            match is_set && fields.first().is_some_and(|first| declares(&first.text)) {
                true => fields.push(self.together(&word.0)),
                false => self.fields(word, &mut fields),
            }
            if fields
                .last()
                .is_some_and(|last| !super::super::is_wrapped(&last.text))
            {
                of_the_program.get_or_insert(self.unsure.len());
            }
        }
        // `builtin cd x`: what the shell does by itself, whichever function is
        // called like that.
        let by_itself = match &fields[..] {
            [first, second, ..] => {
                [&b"builtin"[..], b"command"].contains(&&first.text[..])
                    && is_only_of_the_shell(&second.text)
            }
            _ => false,
        };
        if by_itself {
            fields.remove(0);
        }
        let letters: usize = fields.iter().map(|field| field.text.len()).sum();
        self.spend(letters / LETTERS);
        if fields.is_empty() {
            let mut command = self.joined(joined);
            sets.iter().for_each(|set| self.set(set));
            if !command.to.is_empty() {
                if is_piped {
                    command.before.push(Joint::Pipe);
                }
                self.push(command);
            }
            let hangs = !words.is_empty() && (self.vanished || !self.unsure.is_empty());
            return self.heard.filter(|_| !hangs);
        }
        // For this command alone. What stands in front of all programs counts
        // for the whole script, to whom it matters.
        let mut kept = Kept::new();
        for set in sets {
            if !set.name.starts_with(b"LD_") {
                kept.push((set.name.clone(), self.known.value(&set.name).cloned()));
            }
            self.set(set);
        }
        let first = fields[0].text.clone();
        let asks = [&b"["[..], b"[[", b"test"].contains(&&first[..]);
        let is_open = (asks && self.vanished) || !(fields[0].is_sure || first.contains(&MARK));
        // What is said to somebody, or changes something, counts for each value.
        let counts = matches!(&first[..], b"set" | b"cd")
            || declares(&first)
            || (self.is_heard && [&b"echo"[..], b"printf"].contains(&&first[..]));
        if self.only_says(&first) && !has_a_file(joined) && !counts {
            let names = std::mem::take(&mut self.unsure);
            if asks {
                self.tested = names;
            }
        }
        // Which program it is hangs on a branch, or only what it is told.
        let is_the_program = of_the_program != Some(0);
        let in_front = of_the_program.unwrap_or(0).min(self.unsure.len());
        self.instead.extend_from_slice(&self.unsure[..in_front]);
        let so = self.as_it_is_now();
        let mut unsure = std::mem::take(&mut self.unsure);
        let is_known = !first.contains(&MARK);
        self.known.asks_function(&first);
        let status = match is_known && !by_itself && self.is_a_function(&first) {
            true => self.where_it_is(&so, |it| it.call(&fields, joined, is_piped)),
            false => {
                if !self.only_says(&first) {
                    for word in fields[1..].iter().filter(|word| word.is_sure) {
                        if self.is_a_function(&word.text) {
                            let name = word.text.clone();
                            self.handed_on.entry(name).or_insert_with(|| first.clone());
                        }
                    }
                }
                let runs = if is_the_program { &so } else { &Runs::Yes };
                let mut command = Command {
                    before: Vec::from_iter(is_piped.then_some(Joint::Pipe)),
                    ..of_fields(&fields)
                };
                let files = self.joined(joined);
                for name in std::mem::take(&mut self.unsure) {
                    if !unsure.contains(&name) {
                        unsure.push(name);
                    }
                }
                command.takes(files);
                command.only_so = so.says().filter(|_| !is_the_program);
                self.where_it_is(runs, |it| it.of_the_shell(&fields, command))
            }
        };
        for (name, value) in kept.into_iter().rev() {
            self.known.put_back(name, value);
        }
        self.unsure = unsure;
        status.filter(|_| !is_open)
    }

    /// Whether it makes no difference to others what a command or a function is
    /// told.
    fn only_says(&mut self, called: &[u8]) -> bool {
        let is = |own: &&str| own.as_bytes() == called;
        if !self.is_a_function(called) {
            return SAYS.iter().any(is) || READS.iter().any(is);
        }
        if let Some(is_quiet) = self.quiet.get(called) {
            return *is_quiet;
        }
        // One that calls itself does nothing more by that.
        self.quiet.insert(called.to_vec(), true);
        let bodies = self
            .known
            .functions
            .get(called)
            .cloned()
            .unwrap_or_default();
        let (mut names, mut is_quiet) = (BTreeSet::new(), true);
        for one in &bodies {
            one.body.each(&mut |seen| match seen {
                Seen::Command([]) | Seen::Value(_) | Seen::Set(_) => {}
                Seen::Command([first, ..]) => match first.plain() {
                    Some(first) => _ = names.insert(first.to_vec()),
                    None => is_quiet = false,
                },
                Seen::File => is_quiet = false,
            });
        }
        let is_quiet = is_quiet && names.iter().all(|name| self.only_says(name));
        self.quiet.insert(called.to_vec(), is_quiet);
        is_quiet
    }

    /// Put a command to the others, and do what the shell itself does by it.
    fn of_the_shell(&mut self, fields: &[Field], mut command: Command) -> Option<bool> {
        let rest = &fields[1..];
        let is_option = |field: &&Field| field.text.len() > 1 && field.text.starts_with(b"-");
        let plain = || rest.iter().filter(move |field| !is_option(field));
        let first = &fields[0].text[..];
        if declares(first) {
            let is_name_of = |field: &Field| {
                let word = &field.text[..];
                word.starts_with(b"-") && !word.starts_with(b"--") && word.contains(&b'n')
            };
            if first != b"export" && rest.iter().any(is_name_of) {
                // `declare -n x=y`: what `x` gets from now on `y` gets, too.
                self.known.is_open();
            }
            for field in rest {
                let sign = assigned(&field.text);
                let name = &field.text[..sign.unwrap_or(field.text.len())];
                if let (b"local", Some(own)) = (first, self.own.last_mut()) {
                    own.push((name.to_vec(), self.known.value(name).cloned()));
                }
                if let Some(sign) = sign {
                    let value = field.text[sign + 1..].to_vec();
                    self.is_now(name, value, field.is_sure);
                }
                if first == b"export" && !self.now().is_never() {
                    self.known.exports(name);
                }
            }
            return Some(true);
        }
        let has_text = !command.reads.is_empty();
        let text = command.reads.clone();
        let read_in = match first {
            b"." | b"source" => self.read_in(plain().next()),
            _ => None,
        };
        if let Some(Some((real, _))) = &read_in {
            let given = &rest[rest.len().min(1)..];
            command.file = Some(real.clone());
            command.given = Some(match given.is_empty() {
                true => self.known.words(),
                false => of_fields_behind(given),
            });
        }
        let writes = !command.to.is_empty();
        // Whether it reads a file that goes by the words for the kernel.
        let given = command.of_file.clone().filter(|file| is_told(file));
        let named = rest.iter().find(|field| goes_by_the_line(&field.text));
        let named = named.filter(|_| ![&b"["[..], b"[[", b"test", b"echo"].contains(&first));
        self.not_followed += usize::from(named.is_some());
        let named = named.map(|field| field.text.clone());
        let piped = self.piped.take();
        self.push(command);
        match first {
            b":" | b"true" => Some(true),
            b"false" => Some(false),
            b"printf" if rest.first().is_some_and(|word| word.text == b"-v") => {
                if let Some(name) = rest.get(1).map(|word| word.text.clone()) {
                    let value = self.unknown(&[b"$", &name[..]].concat()).text;
                    self.is_now(&name, value, false);
                }
                None
            }
            b"echo" | b"printf" => (!writes).then_some(true),
            b"let" => {
                let mut status = None;
                for word in rest {
                    let (sum, is_sure) = self.counts(&word.text);
                    let is_sure = is_sure && word.is_sure;
                    status = sum.filter(|_| is_sure).map(|sum| sum != 0);
                }
                status
            }
            b"[" | b"test" | b"[[" => {
                let last = rest.last().filter(|_| first != b"test");
                let rest = &rest[..rest.len() - usize::from(last.is_some())];
                answer(rest, self.disk, self.known.went.as_deref())
            }
            b"exit" => {
                self.ends(Ends::Script);
                None
            }
            b"return" => {
                let status = plain().next().and_then(|field| {
                    let is_known = field.is_sure && !field.text.contains(&MARK);
                    is_known.then_some(field.text == b"0")
                });
                self.returns(status);
                self.ends(Ends::Function);
                None
            }
            b"break" => {
                self.ends(Ends::Loop);
                None
            }
            b"continue" => {
                self.ends(Ends::Round);
                None
            }
            b"exec" => {
                if plain().next().is_some() {
                    self.ends(Ends::Script);
                }
                None
            }
            b"cd" | b"pushd" | b"popd" | b"chdir" => self.goes_to(first, plain().next()),
            b"shift" => {
                let count = plain().next().map_or(Some(1), |field| {
                    let text = std::str::from_utf8(&field.text).ok()?;
                    text.parse::<usize>().ok()
                });
                let left = count.map(|count| self.known.words.without(count));
                self.known.words = Arc::new(left.unwrap_or_else(Words::unknown));
                Some(true)
            }
            b"set" => {
                let at = rest.iter().position(|field| field.text == b"--");
                let begin = rest.first().map(|field| &field.text[..]);
                let from = match (at, begin) {
                    (Some(at), _) => at + 1,
                    (_, Some(word)) if !word.starts_with(b"-") && !word.starts_with(b"+") => 0,
                    _ => return Some(true),
                };
                self.known.words = Arc::new(of_fields_behind(&rest[from..]));
                Some(true)
            }
            b"unset" => {
                for field in plain() {
                    self.is_now(&field.text, Vec::new(), true);
                }
                Some(true)
            }
            b"grep" | b"egrep" | b"fgrep"
                if given.is_some() || named.is_some() || piped.is_some() =>
            {
                let is_given = named.is_none();
                let file = named.or(given).or(piped)?;
                let text = self.disk?.told(&file)?;
                let is = finds(first, rest, is_given, (&file, &text));
                self.not_followed -= usize::from(is.is_some());
                is
            }
            b"read"
                if given.is_some()
                    && !rest
                        .iter()
                        .any(|field| is_option(&field) && field.text != b"-r") =>
            {
                let text = given.and_then(|file| self.disk?.told(&file));
                self.not_followed -= usize::from(text.is_some());
                let names: Vec<Vec<u8>> = plain().map(|field| field.text.clone()).collect();
                let mut words = text
                    .as_deref()
                    .map(|text| text.splitn(names.len(), |b| *b == b' '));
                for name in names {
                    if assigned(&[&name[..], b"="].concat()).is_none() {
                        continue;
                    }
                    let value = match &mut words {
                        Some(words) => words.next().unwrap_or_default().to_vec(),
                        None => self.unknown(&[b"$", &name[..]].concat()).text,
                    };
                    self.is_now(&name, value, words.is_some());
                }
                text.map(|_| true)
            }
            b"read" | b"mapfile" | b"readarray" | b"getopts" => {
                let mut names: Vec<Vec<u8>> = plain().map(|field| field.text.clone()).collect();
                names.extend((first == b"getopts").then(|| b"OPTARG".to_vec()));
                for name in names
                    .into_iter()
                    .filter(|name| assigned(&[&name[..], b"="].concat()).is_some())
                {
                    let value = self.unknown(&[b"$", &name[..]].concat()).text;
                    self.is_now(&name, value, false);
                }
                None
            }
            b"eval" => {
                let code: Vec<&[u8]> = rest.iter().map(|field| &field.text[..]).collect();
                let code = code.join(&b' ');
                let status = self.text(&code);
                // `getopt` has put quotes around each word.
                let mut options = self.options.iter();
                let behind = options.find_map(|own| code.strip_suffix(&own[..]));
                if behind.unwrap_or(&code).contains(&MARK) {
                    self.known.is_open();
                }
                status
            }
            b"." | b"source" => {
                let at = rest.iter().position(|field| !is_option(&field));
                let words = at.map(|at| &rest[at + 1..]).unwrap_or_default();
                let words = (!words.is_empty()).then(|| of_fields_behind(words));
                match read_in {
                    Some(Some((real, text))) => self.reads_in(&real, &text, words),
                    Some(None) => None,
                    None => {
                        self.known.is_open();
                        None
                    }
                }
            }
            b"trap" => {
                let code = plain()
                    .next()
                    .map(|field| field.text.clone())
                    .unwrap_or_default();
                let at_the_end = plain()
                    .skip(1)
                    .any(|field| [&b"0"[..], b"EXIT"].contains(&&field.text[..]));
                let runs = Runs::of(at_the_end.then_some(true), || {
                    let says = "only when it gets a signal".to_string();
                    Runs::only(says.clone(), says)
                });
                if !code.iter().all(u8::is_ascii_digit) && code != b"-" {
                    self.apart(|it| it.where_it_is(&runs, |it| it.text(&code)));
                }
                Some(true)
            }
            _ if has_text && is_a_shell_that_reads(fields) => {
                // `sh <<END`: another shell, and what it is given.
                self.apart(|it| it.text(&text));
                None
            }
            _ => None,
        }
    }

    /// `. /etc/x`: what it says is as if it stood here.
    fn reads_in(&mut self, real: &[u8], text: &[u8], words: Option<Words>) -> Option<bool> {
        let by = self.by.replace(real.into());
        let function = std::mem::take(&mut self.goes_on.function);
        let before = words.map(|words| {
            let words = Arc::new(words);
            std::mem::replace(&mut self.known.words, words)
        });
        let here = function.and(&self.here);
        let here = std::mem::replace(&mut self.here, here);
        let begins = std::mem::replace(&mut self.goes_on.begins, self.here.clone());
        let late = std::mem::take(&mut self.goes_on.late);
        let status = match text.len() > FILE_MAX {
            true => self.text(text),
            false => {
                let file = self.file(real, text);
                self.is_whole &= file.is_whole;
                let mut look = |it: &mut Self| it.file_once(&file);
                self.body(file.number, Whose::File, &mut look).0
            }
        };
        self.here = here;
        if let Some(before) = before {
            self.known.words = before;
        }
        self.goes_on.function = function;
        self.goes_on.begins = begins;
        let late = std::mem::replace(&mut self.goes_on.late, late);
        self.were_late(late);
        self.is_over = false;
        self.by = by;
        status
    }

    /// A file in its parts, the same ones each time.
    fn file(&mut self, real: &[u8], text: &[u8]) -> Rc<File> {
        if let Some(file) = self.files.get(real) {
            return Rc::clone(file);
        }
        let mut parser = Parser::of(text);
        let statements = std::iter::from_fn(|| parser.next()).collect();
        let file = Rc::new(File {
            number: number(),
            statements,
            is_whole: parser.is_whole,
        });
        self.spend(text.len());
        self.files.insert(real.to_vec(), Rc::clone(&file));
        file
    }

    fn file_once(&mut self, file: &File) -> Option<bool> {
        if self.deep >= DEEP || !self.spend(STEP) {
            self.is_whole = false;
            return None;
        }
        let mut status = Some(true);
        for statement in &file.statements {
            status = self.statement(statement);
            if self.is_over || self.now().is_never() || self.steps == 0 {
                break;
            }
        }
        status
    }

    fn read_in(&self, path: Option<&Field>) -> Option<Option<(Vec<u8>, Vec<u8>)>> {
        let path = path.filter(|path| !path.text.contains(&MARK))?;
        let path = whole(&path.text, self.known.went.as_deref())?;
        self.disk?.read_in(&path)
    }

    fn goes_to(&mut self, how: &[u8], to: Option<&Field>) -> Option<bool> {
        let to = to.filter(|to| how != b"popd" && to.text != b"-");
        let to = to.and_then(|to| match to.text.contains(&MARK) {
            // A directory that was only made for this is no other one, and
            // where it is not said it lies with what is kept for a while.
            true if !is_of_its_own(&to.text) => None,
            true if to.text.starts_with(&[MARK]) => Some([b"/tmp/", &to.text[..]].concat()),
            true => whole(&to.text, self.known.went.as_deref()),
            false => whole(&to.text, self.known.went.as_deref()),
        });
        let is_there = to.as_ref().and_then(|to| self.disk?.is(b'd', to));
        self.known.went = to;
        is_there.filter(|is_there| *is_there)
    }

    /// The files a command is joined to.
    fn joined(&mut self, all: &[Joined]) -> Command {
        let mut command = Command::default();
        for joined in all {
            match joined {
                Joined::To(word, goes) => {
                    let mut to = self.together(&word.0);
                    to.is_quoted |= word.0.iter().any(|part| matches!(part, Part::Together(_)));
                    command.away |= goes.is_out;
                    let plain = unmarked(&to.text);
                    if plain.is_empty() && !to.is_quoted {
                        continue;
                    }
                    command.to.push(plain);
                    command.into.push(to.text);
                    command.goes.push(*goes);
                }
                Joined::From(word) => {
                    let file = self.together(&word.0).text;
                    self.not_followed += usize::from(is_told(&file));
                    command.of_file = Some(file);
                }
                Joined::Text(word) => {
                    let text = self.together(&word.0).text;
                    command.reads = [&text[..], b"\n"].concat();
                }
                Joined::Document(document) => {
                    if let Some(Document { text, parts }) = document.get() {
                        command.reads.extend(match parts {
                            Some(parts) => self.together(parts).text,
                            None => text.clone(),
                        });
                    }
                }
                Joined::Elsewhere(away) => command.away |= away,
            }
        }
        self.spend(command.reads.len() / LETTERS);
        command
    }

    // ---- Words and values.

    fn unknown(&self, says: &[u8]) -> Field {
        Field {
            text: [&[MARK][..], says, &[MARK]].concat(),
            ..Field::default()
        }
    }

    fn set(&mut self, set: &Set) {
        let field = self.together(&set.value.0);
        let mut text = field.text;
        // Which one of several `$x` is hangs on the number.
        let mut is_sure = field.is_sure && !set.has_an_index;
        if set.is_more {
            self.known.asks(&set.name);
            if let Some(before) = self.known.value(&set.name) {
                is_sure &= before.is_sure;
                // One more of several stands by itself.
                let is_one = set.has_an_index || matches!(set.value.0[..], [Part::Several(_)]);
                let between = is_one && !before.text().is_empty() && !text.is_empty();
                let between = if between { &b"\n"[..] } else { b"" };
                text = [&before.text()[..], between, &text].concat();
            }
        }
        // Where another branch gave it another value, this one has, too.
        let unsure = std::mem::take(&mut self.unsure);
        self.is_now(&set.name, text, is_sure);
        self.unsure = unsure;
        let others = self.with_others(false, |it| it.together(&set.value.0).text);
        if !others.is_empty() && !set.is_more {
            let others = others.into_iter().rev();
            let mut all: Vec<_> = others.map(|text| Some(Value::of(text, false))).collect();
            all.push(self.known.value(&set.name).cloned());
            self.known
                .put_back(set.name.clone(), Value::one_of(&set.name, &all));
        }
    }

    /// A variable gets a value here.
    fn is_now(&mut self, name: &[u8], text: Vec<u8>, is_sure: bool) {
        if !self.now().is_never() {
            self.is_late(name);
            let mut value = Value::of(text, is_sure);
            value.by = self.by.clone().filter(|_| name.starts_with(b"LD_"));
            self.is_whole &= self.known.set(name.to_vec(), value);
        }
    }

    fn is_late(&mut self, name: &[u8]) {
        let is_open = |runs: &Runs| matches!(runs, Runs::Only(_));
        let of_loops = self.goes_on.loops.iter_mut();
        let of_loops = of_loops.filter(|one| is_open(&one.goes_on) || is_open(&one.round));
        let of_loops = of_loops.map(|one| &mut one.late);
        let of_all = is_open(&self.goes_on.function).then_some(&mut self.goes_on.late);
        for late in of_loops.chain(of_all) {
            if !late.iter().any(|(own, _)| own == name) {
                late.push((name.to_vec(), self.known.value(name).cloned()));
            }
        }
    }

    /// Behind the loop or the function: either way.
    fn were_late(&mut self, late: Late) {
        for (name, before) in late {
            let now = self.known.value(&name).cloned();
            if now != before {
                let is_one = |value: &Value| value.others.is_empty() && !value.or_nothing;
                let is_late = now.as_ref().is_some_and(is_one);
                let mut value = Value::one_of(&name, &[before, now]);
                if let Some(value) = &mut value {
                    value.is_late = is_late;
                }
                self.known.put_back(name, value);
            }
        }
    }

    /// The value of `$x`, and whether it is this one for sure.
    fn value(&mut self, name: &[u8]) -> Option<(Vec<u8>, bool)> {
        let of_the_words =
            matches!(name, b"@" | b"*" | b"#") || name.iter().all(u8::is_ascii_digit);
        match of_the_words {
            true => self.known.asks_words(),
            false => self.known.asks(name),
        }
        let words = &self.known.words;
        match name {
            b"@" | b"*" => {
                let all = words.all();
                let is_sure = all.iter().all(|(_, is_sure)| *is_sure);
                let all: Vec<Vec<u8>> = all.into_iter().map(|(text, _)| text).collect();
                return Some((all.join(&b' '), is_sure));
            }
            b"#" => return Some((words.count()?.to_string().into_bytes(), true)),
            [b'?' | b'$' | b'!' | b'-'] => return None,
            [b'0'] => return None,
            _ if name.iter().all(u8::is_ascii_digit) => {
                let at: usize = std::str::from_utf8(name).ok()?.parse().ok()?;
                return words.at(at.checked_sub(1)?);
            }
            _ => {}
        }
        let Some(value) = self.known.value(name) else {
            let has_nothing = self.known.has_nothing(name);
            return has_nothing.then(|| (Vec::new(), true));
        };
        let found = (value.text().clone(), value.is_sure);
        let has_others = value.or_nothing || !value.others.is_empty();
        if has_others && !self.unsure.iter().any(|own| own == name) {
            self.unsure.push(name.to_vec());
        }
        Some(found)
    }

    /// What stands in the place of `${x…}`.
    fn made_of(&mut self, name: &[u8], how: &How, says: &[u8]) -> Field {
        let value = self.value(name);
        let field = |(text, is_sure): (Vec<u8>, bool)| Field {
            text,
            is_sure,
            ..Field::default()
        };
        let is_open = |(text, _): &(Vec<u8>, bool)| text.contains(&MARK);
        match (how, value) {
            (How::Plain | How::All, Some(value)) => field(value),
            (How::Or(other, also_empty, sets), value) => {
                self.instead.push(name.to_vec());
                let has_one = |value: &(Vec<u8>, bool)| !(*also_empty && value.0.is_empty());
                // Where nobody is seen to set it somebody else can have done so.
                let is_sure = value.as_ref().is_some_and(|value| value.1);
                if let Some(value) = value.filter(has_one) {
                    return field(value);
                }
                let mut other = self.together(other);
                other.is_sure &= is_sure;
                if *sets {
                    self.is_now(name, other.text.clone(), other.is_sure);
                }
                other
            }
            (How::Then(other, also_empty), Some(value)) if !is_open(&value) => {
                match *also_empty && value.0.is_empty() {
                    true => field((Vec::new(), value.1)),
                    false => {
                        let mut other = self.together(other);
                        other.is_sure &= value.1;
                        other
                    }
                }
            }
            (How::Without(pattern, from_behind, most), Some(value)) if !is_open(&value) => {
                /// Of more letters nobody takes some away.
                const MOST: usize = 1024;
                let pattern = self.pattern(pattern);
                let is_known = !pattern.text.contains(&MARK) && value.0.len() <= MOST;
                match !is_known || !self.spend(value.0.len() * pattern.text.len()) {
                    true => self.unknown(says),
                    false => {
                        let left = without(&value.0, &pattern.text, *from_behind, *most);
                        field((left, value.1 && pattern.is_sure))
                    }
                }
            }
            (How::Length, Some(value)) if !is_open(&value) => {
                let length = match name {
                    b"@" | b"*" => return self.made_of(b"#", &How::Plain, says),
                    _ => value.0.len(),
                };
                field((length.to_string().into_bytes(), value.1))
            }
            _ => self.unknown(says),
        }
    }

    /// The text of `$(…)`, once its commands are put to the others.
    fn output(&mut self, list: &List, says: &[u8]) -> Field {
        let from = self.found.len();
        let is_heard = std::mem::replace(&mut self.is_heard, true);
        let unsure = std::mem::take(&mut self.unsure);
        let instead = std::mem::take(&mut self.instead);
        let not_followed = self.not_followed;
        let status = self.apart(|it| it.list(list));
        self.is_heard = is_heard;
        self.heard = status;
        if self.found.len() > from {
            self.found[from].before.insert(0, Joint::Word);
            let last = self.found.last_mut();
            last.unwrap().after.push(Joint::Word);
        }
        self.unsure.clear();
        self.instead = instead;
        let said = self.said(list);
        if said.is_some() {
            self.not_followed = not_followed;
        }
        // What it puts out is another text for each value in it.
        let asked = std::mem::replace(&mut self.unsure, unsure);
        for name in asked.into_iter().filter(|_| said.is_some()) {
            if !self.unsure.contains(&name) {
                self.unsure.push(name);
            }
        }
        said.unwrap_or_else(|| {
            const MOST: usize = 256;
            self.unknown(&says[..says.len().min(MOST)])
        })
    }

    /// What a command puts out that only does something with its words.
    fn said(&mut self, list: &List) -> Option<Field> {
        let [statement] = &list.0[..] else {
            return None;
        };
        let [node] = &statement.first.parts[..] else {
            return None;
        };
        let Kind::Simple(_, words) = &node.kind else {
            return None;
        };
        let of_the_file = |file: &[u8]| {
            let text = self.disk?.told(file)?;
            Some(Field {
                text,
                is_sure: true,
                ..Field::default()
            })
        };
        if let ([], [Joined::From(word)]) = (&words[..], &node.joined[..]) {
            // `$(< x)`
            let file = word.plain().filter(|_| statement.rest.is_empty())?;
            return of_the_file(file);
        }
        let has_a_file = |joined: &Joined| match joined {
            Joined::To(_, goes) => goes.is_out,
            joined => !matches!(joined, Joined::Elsewhere(_)),
        };
        if !statement.rest.is_empty() || node.joined.iter().any(has_a_file) {
            return None;
        }
        let known = [
            "basename", "dirname", "echo", "pwd", "which", "command", "getopt",
        ];
        let first = words.first()?.plain()?;
        let mut plain = words.iter().filter_map(Word::plain);
        if let Some(file) = plain.find(|word| is_told(word)) {
            if first == b"cat" && words.len() == 2 && !self.is_a_function(first) {
                return of_the_file(file);
            }
            let is_grep = [&b"grep"[..], b"egrep", b"fgrep"].contains(&first);
            let text = self.disk.filter(|_| is_grep && !self.is_a_function(first));
            let text = text?.told(file)?;
            let mut fields = Vec::new();
            let before = self.found.len();
            words[1..]
                .iter()
                .for_each(|word| self.fields(word, &mut fields));
            self.found.truncate(before);
            // Nothing is put out where nothing fits.
            let is_empty = finds(first, &fields, false, (file, &text)) == Some(false);
            return is_empty.then(|| Field {
                is_sure: true,
                ..Field::default()
            });
        }
        if !known.iter().any(|own| own.as_bytes() == first) || self.is_a_function(first) {
            return None;
        }
        let mut fields = Vec::new();
        // The commands in them were put to the others before.
        let before = self.found.len();
        words.iter().for_each(|word| self.fields(word, &mut fields));
        self.found.truncate(before);
        let is_sure = fields.iter().all(|field| field.is_sure);
        if first == b"getopt" && !fields.iter().any(|field| field.is_pattern) {
            self.spend(fields.iter().map(|field| field.text.len()).sum());
            // It minds which options there are, and not which values they have.
            let is_one = |field: &Field| field.is_sure || field.text.contains(&MARK);
            let is_one = fields.iter().all(is_one);
            let words = fields
                .into_iter()
                .map(|field| (field.text, field.is_quoted));
            let (text, knows_all) = sorted(&words.collect::<Vec<_>>())?;
            self.heard = is_one.then_some(knows_all);
            if text.contains(&MARK) && !self.options.contains(&text) {
                self.options.push(text.clone());
            }
            return Some(Field {
                text,
                is_sure,
                ..Field::default()
            });
        }
        let is_open = |field: &Field| field.text.contains(&MARK) || field.is_pattern;
        if fields.iter().any(is_open) {
            return None;
        }
        let words: Vec<&[u8]> = fields.iter().map(|field| &field.text[..]).collect();
        let text = match &words[..] {
            [b"basename", path] => name(path.strip_suffix(b"/").unwrap_or(path)).to_vec(),
            [b"basename", path, end] => {
                let name = name(path);
                name.strip_suffix(*end).unwrap_or(name).to_vec()
            }
            [b"dirname", path] if path.contains(&b'/') => match split(path).0 {
                b"" => b"/".to_vec(),
                directory => directory.to_vec(),
            },
            [b"echo", rest @ ..] if !rest.first().is_some_and(|word| word.starts_with(b"-")) => {
                rest.join(&b' ')
            }
            [b"pwd"] => self.known.went.clone()?,
            [b"which", program] | [b"command", b"-v", program] => program.to_vec(),
            _ => return None,
        };
        // Whether there is such a program is another question.
        if ![&b"which"[..], b"command"].contains(&first) {
            self.heard = Some(true);
        }
        Some(Field {
            text,
            is_sure,
            ..Field::default()
        })
    }

    /// What such a text comes to, and whether that is so for sure. The variables
    /// that it sets have their values from then on.
    fn counts(&mut self, text: &[u8]) -> (Option<i64>, bool) {
        if !self.spend(text.len()) {
            return (None, false);
        }
        let mut is_sure = true;
        let Sum { value, set } = sum(text, &mut |name| {
            let (text, sure) = self.value(name)?;
            is_sure &= sure;
            sums::number(&text)
        });
        for (name, value) in set {
            let is_known = value.is_some() && is_sure && self.trying == 0;
            let text = match value {
                Some(value) => value.to_string().into_bytes(),
                None => self.unknown(&[b"$", &name[..]].concat()).text,
            };
            self.is_now(&name, text, is_known);
        }
        (value, is_sure)
    }

    fn count(&mut self, text: &[u8], says: &[u8]) -> Field {
        let (sum, is_sure) = self.counts(text);
        match sum {
            Some(sum) => Field {
                text: sum.to_string().into_bytes(),
                is_sure,
                ..Field::default()
            },
            None => self.unknown(says),
        }
    }

    /// One part, as it is where nothing falls apart.
    fn part(&mut self, part: &Part) -> Field {
        let text = |text: &[u8]| Field {
            text: text.to_vec(),
            is_sure: true,
            ..Field::default()
        };
        match part {
            Part::Text(own) | Part::Quoted(own) => text(own),
            Part::Together(parts) => self.together(parts),
            Part::Value(name, how, says) => self.made_of(name, how, says),
            Part::Output(list, says) => self.output(list, says),
            Part::Count(own, says) => self.count(own, says),
            Part::Unknown(says) => self.unknown(says),
            Part::Several(words) => {
                let mut fields = Vec::new();
                words.iter().for_each(|word| self.fields(word, &mut fields));
                let is_sure = fields.iter().all(|field| field.is_sure);
                let mut words: Vec<Vec<u8>> = Vec::new();
                for field in fields {
                    // Nobody knows how many it is.
                    let is_open = !field.is_quoted && is_all_open(&field.text);
                    words.push(field.text);
                    words.extend(is_open.then(|| MORE.to_vec()));
                }
                Field {
                    is_sure,
                    ..text(&words.join(&b'\n'))
                }
            }
        }
    }

    /// One text, as between quotes.
    fn together(&mut self, parts: &[Part]) -> Field {
        let mut all = Field {
            is_sure: true,
            ..Field::default()
        };
        for part in parts {
            let next = self.part(part);
            all.text.extend(next.text);
            all.is_sure &= next.is_sure;
        }
        if !self.spend(all.text.len() / LETTERS) {
            all.text.clear();
        }
        all
    }

    /// The same for a pattern: a star between quotes is a star.
    fn pattern(&mut self, parts: &[Part]) -> Field {
        let mut all = Field {
            is_sure: true,
            ..Field::default()
        };
        for part in parts {
            let next = self.part(part);
            all.is_sure &= next.is_sure;
            let is_text = matches!(part, Part::Quoted(_) | Part::Together(_));
            all.is_quoted |= is_text;
            for byte in next.text {
                if is_text && b"*?[]\\".contains(&byte) {
                    all.text.push(b'\\');
                }
                all.text.push(byte);
            }
        }
        all
    }

    /// The words that one word becomes: a value falls apart outside of quotes.
    fn fields(&mut self, word: &Word, found: &mut Vec<Field>) {
        let mut now: Option<Field> = None;
        let add = |now: &mut Option<Field>, next: &[u8], is_quoted: bool, is_sure: bool| {
            let own = now.get_or_insert_with(|| Field {
                is_sure: true,
                ..Field::default()
            });
            own.text.extend_from_slice(next);
            own.is_quoted |= is_quoted;
            own.is_sure &= is_sure;
        };
        for part in &word.0 {
            match part {
                Part::Text(text) => {
                    add(&mut now, text, false, true);
                    now.as_mut().unwrap().is_pattern |= has_pattern(text);
                }
                Part::Quoted(text) => add(&mut now, text, true, true),
                // `"$@"`: each of them as it is.
                Part::Together(parts) if are_all_words(parts) => {
                    self.known.asks_words();
                    let words = Arc::clone(&self.known.words);
                    for (index, (word, is_sure)) in words.all().into_iter().enumerate() {
                        if index > 0 {
                            found.extend(now.take());
                        }
                        add(&mut now, &word, words.is_one(index), is_sure);
                    }
                }
                // `"${x[@]}"`: the same.
                Part::Together(parts) if matches!(parts[..], [Part::Value(_, How::All, _)]) => {
                    let next = self.together(parts);
                    let words = fall_apart(&next.text, |b| b == b'\n');
                    let words = words.into_iter().filter(|word| !word.is_empty());
                    for (index, word) in words.enumerate() {
                        if index > 0 {
                            found.extend(now.take());
                        }
                        let is_open = is_all_open(word) && !next.text.contains(&b'\n');
                        add(&mut now, word, word != MORE && !is_open, next.is_sure);
                    }
                }
                Part::Together(parts) => {
                    let next = self.together(parts);
                    add(&mut now, &next.text, true, next.is_sure);
                }
                part => {
                    let next = self.part(part);
                    self.vanished |= !next.is_sure && next.text.trim_ascii().is_empty();
                    let words = fall_apart(&next.text, |b| b.is_ascii_whitespace());
                    let mut words = words.into_iter().peekable();
                    while let Some(word) = words.next() {
                        if !word.is_empty() {
                            add(&mut now, word, false, next.is_sure);
                            let is_pattern = !word.contains(&MARK) && has_pattern(word);
                            now.as_mut().unwrap().is_pattern |= is_pattern;
                        }
                        if words.peek().is_some() {
                            found.extend(now.take());
                        }
                    }
                }
            }
        }
        found.extend(now);
    }

    /// The files that a word stands for.
    fn files(&self, field: &Field) -> Option<Vec<Vec<u8>>> {
        let pattern = Some(&field.text).filter(|text| !text.contains(&MARK))?;
        let pattern = whole(pattern, self.known.went.as_deref())?;
        self.disk?.fit(&pattern)
    }
}

/// `"$@"`
fn are_all_words(parts: &[Part]) -> bool {
    matches!(parts, [Part::Value(name, How::Plain, _)] if name == b"@")
}

fn of_fields_behind(fields: &[Field]) -> Words {
    let all = fields.iter();
    Words::of(all.map(|field| (field.text.clone(), field.is_quoted, field.is_sure)))
}

/// Whether what a command puts out goes into a file.
fn has_a_file(joined: &[Joined]) -> bool {
    joined
        .iter()
        .any(|joined| matches!(joined, Joined::To(_, goes) if goes.is_out))
}

/// Words that give variables a value.
fn declares(word: &[u8]) -> bool {
    [
        &b"export"[..],
        b"local",
        b"readonly",
        b"declare",
        b"typeset",
    ]
    .contains(&word)
}

/// The variables that a command of the shell gives another value.
fn set_by(words: &[Word]) -> Vec<&[u8]> {
    let first = words.first().and_then(Word::plain).unwrap_or_default();
    let rest = words.iter().skip(1);
    match first {
        // `let x=$y`: the name stands in the first part.
        b"let" => {
            let begins = rest.filter_map(|word| match word.0.first() {
                Some(Part::Text(text) | Part::Quoted(text)) => Some(&text[..]),
                Some(Part::Together(parts)) => match parts.first() {
                    Some(Part::Text(text)) => Some(&text[..]),
                    _ => None,
                },
                _ => None,
            });
            let all = begins.flat_map(names);
            all.filter(|(_, is_set)| *is_set)
                .map(|(name, _)| name)
                .collect()
        }
        b"printf" => {
            let words: Vec<&[u8]> = rest.take(2).filter_map(Word::plain).collect();
            match words[..] {
                [b"-v", name] => vec![name],
                _ => Vec::new(),
            }
        }
        b"read" | b"mapfile" | b"readarray" | b"getopts" | b"unset" => {
            let names = rest.filter_map(Word::plain);
            names.filter(|word| !word.starts_with(b"-")).collect()
        }
        first if declares(first) => {
            let names = rest.filter_map(Word::plain);
            names.filter(|word| !word.starts_with(b"-")).collect()
        }
        _ => Vec::new(),
    }
}

/// `sh`, `sh -s`: one without a script or a text of its own.
fn is_a_shell_that_reads(fields: &[Field]) -> bool {
    let mut words = fields.iter().map(|field| &field.text[..]);
    let first = words.next().unwrap_or_default();
    super::super::is_shell(name(first))
        && words.all(|word| word.starts_with(b"-") && !word.ends_with(b"c"))
}

/// The commands out here among these, and not those of a `$(…)` in them.
fn out_here(commands: &mut [Command]) -> impl Iterator<Item = &mut Command> {
    let mut deep = 0usize;
    commands.iter_mut().filter(move |command| {
        let words = |joints: &[Joint]| joints.iter().filter(|joint| **joint == Joint::Word).count();
        deep += words(&command.before);
        let is_one = deep == 0;
        deep = deep.saturating_sub(words(&command.after));
        is_one
    })
}

/// The words of a command: as all others see them, and with marks where some
/// are not known. `$(x)`: whether there is a word is only known once it runs.
fn of_fields(fields: &[Field]) -> Command {
    let mut command = Command::default();
    for field in fields {
        let plain = unmarked(&field.text);
        if !plain.is_empty() || field.is_quoted {
            command.words.push(plain);
        }
    }
    if fields.iter().any(|field| field.text.contains(&MARK)) {
        command.open = fields.iter().map(|field| field.text.clone()).collect();
        command.is_one = fields.iter().map(|field| field.is_quoted).collect();
    }
    command
}

/// `$@`: words of which nobody knows how many they are.
const MORE: &[u8] = b"\0$@\0";

/// Whether nothing of it is known.
fn is_all_open(text: &[u8]) -> bool {
    let mut known = text.split(|b| *b == MARK).step_by(2);
    text.contains(&MARK) && known.all(<[u8]>::is_empty)
}

/// Where a value falls into words that stands outside of quotes.
fn fall_apart(value: &[u8], ends: fn(u8) -> bool) -> Vec<&[u8]> {
    let (mut found, mut begin, mut marked) = (Vec::new(), 0, false);
    for (at, byte) in value.iter().enumerate() {
        marked ^= *byte == MARK;
        if ends(*byte) && !marked {
            found.push(&value[begin..at]);
            begin = at + 1;
        }
    }
    found.push(&value[begin..]);
    found
}

/// `${x##*/}`, `${x%.sh}`
fn without(text: &[u8], pattern: &[u8], from_behind: bool, most: bool) -> Vec<u8> {
    let fits = |part: &[u8]| crate::text::fits(&[b"x", pattern].concat(), &[b"x", part].concat());
    let mut lengths: Vec<usize> = (0..=text.len()).collect();
    if most {
        lengths.reverse();
    }
    for length in lengths {
        let (part, left) = match from_behind {
            true => (&text[text.len() - length..], &text[..text.len() - length]),
            false => (&text[..length], &text[length..]),
        };
        if fits(part) {
            return left.to_vec();
        }
    }
    text.to_vec()
}
