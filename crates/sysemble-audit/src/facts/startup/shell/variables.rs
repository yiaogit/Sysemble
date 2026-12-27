//! What a script knows by name: variables, functions, and the words it was
//! given.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use super::syntax::Node;
use super::{unmarked, MARK};

/// A variable with more in it is left as it was.
const VALUE_MAX: usize = 64 * 1024;
/// Stands in a file that a script writes for what only the running system
/// knows.
pub(crate) const UNKNOWN: &[u8] = b"unknown";
/// So many other values of one are remembered that are known.
const OTHERS_MAX: usize = 4;

/// What a variable has in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Value {
    /// As all others see it: without what only the running system knows.
    plain: Vec<u8>,
    /// The same with marks around that, when there is any.
    marked: Option<Vec<u8>>,
    /// Nothing else can be in it.
    pub is_sure: bool,
    /// What it has where another branch was taken.
    pub others: Vec<Vec<u8>>,
    /// Where another one was taken it has nothing in it.
    pub or_nothing: bool,
    /// All of that only because its script may have ended a function or a round
    /// before it was set. That is asked for in questions and in the name of a
    /// program; to do everything else twice for it takes too long.
    pub is_late: bool,
    /// Programs that are started get it, too: `export`, or it was given to this
    /// one in the same way.
    is_exported: bool,
    /// For those that decide what is loaded: the file that sets it, when that is
    /// one that its script reads in.
    pub by: Option<Arc<[u8]>>,
}

impl Value {
    pub fn of(text: Vec<u8>, is_sure: bool) -> Value {
        let is_marked = text.contains(&MARK);
        Value {
            plain: unmarked(&text),
            marked: is_marked.then_some(text),
            is_sure,
            ..Value::default()
        }
    }

    pub fn text(&self) -> &Vec<u8> {
        self.marked.as_ref().unwrap_or(&self.plain)
    }

    /// Whether what holds for this one holds for the other one, too. `None` for a
    /// variable without any.
    fn covers(own: Option<&Value>, other: Option<&Value>) -> bool {
        match (own, other) {
            (Some(own), Some(other)) => (own.is_sure <= other.is_sure) && own.is_like(other),
            (own, other) => own == other,
        }
    }

    /// The same text, whether that is sure or not.
    fn is_like(&self, other: &Value) -> bool {
        self.text() == other.text()
            && self.others == other.others
            && self.or_nothing == other.or_nothing
            && self.is_late == other.is_late
            && self.is_exported == other.is_exported
    }

    /// One of these, of which only the running system knows which: `None` where
    /// a branch leaves it without any.
    pub fn one_of(name: &[u8], all: &[Option<Value>]) -> Option<Value> {
        let there: Vec<&Value> = all.iter().flatten().collect();
        let last = *there.last()?;
        let is_the_same = |value: &&&Value| value.is_sure && value.text() == last.text();
        let is_exported = there.iter().all(|value| value.is_exported);
        if there.iter().filter(is_the_same).count() == all.len() {
            return Some(Value {
                is_exported,
                ..last.clone()
            });
        }
        let mut one = Value {
            is_sure: false,
            is_exported,
            is_late: false,
            others: Vec::new(),
            or_nothing: there.len() < all.len() || there.iter().any(|value| value.or_nothing),
            ..last.clone()
        };
        let texts = |value: &&Value| {
            [value.text().clone()]
                .into_iter()
                .chain(value.others.clone())
        };
        for text in there.iter().rev().flat_map(texts) {
            // Of two that nobody knows one is enough.
            let is_open = |text: &Vec<u8>| text.contains(&MARK);
            let is_new = match is_open(&text) {
                true => !is_open(one.text()) && !one.others.iter().any(is_open),
                false => text != *one.text() && !one.others.contains(&text),
            };
            if is_new && one.others.len() <= OTHERS_MAX {
                one.others.push(text);
            } else if is_new && !one.others.iter().any(is_open) {
                // One for all that are left.
                one.others.push([&[MARK][..], b"$", name, &[MARK]].concat());
            }
        }
        Some(one)
    }
}

/// What a branch of a script leaves otherwise than it was.
#[derive(Debug, Default)]
pub(super) struct Changed {
    values: BTreeMap<Vec<u8>, Option<Value>>,
    words: Option<Arc<Words>>,
    went: Option<Option<Vec<u8>>>,
}

type Before = (Vec<u8>, Option<Value>);

/// One of the ways in which a function is written.
#[derive(Debug, Clone)]
pub(super) struct Function {
    /// That of its body: [`super::syntax::number`].
    pub number: usize,
    pub body: Arc<Node>,
    /// The file it stands in, when that is one that was read in.
    pub by: Option<Arc<[u8]>>,
}

/// The words that a script or a function is given: `$1` and so on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(crate) struct Words {
    /// Each with its marks, and whether it stands there for sure: what comes
    /// behind `$x` stands elsewhere when that is empty.
    known: Vec<(Vec<u8>, bool)>,
    /// Whether each of them is one word whatever is in it.
    are_one: Vec<bool>,
    /// There can be more.
    and_more: bool,
}

impl Words {
    pub fn none() -> Words {
        Words::default()
    }

    /// Nobody knows how it is called.
    pub fn unknown() -> Words {
        Words {
            and_more: true,
            ..Words::none()
        }
    }

    /// `quoted` says whether a word is one in any case, whatever is in it.
    pub fn of(all: impl Iterator<Item = (Vec<u8>, bool, bool)>) -> Words {
        let mut words = Words::none();
        for (text, is_quoted, is_sure) in all {
            let mut letters = text.split(|b| *b == MARK).step_by(2);
            let is_open = text.contains(&MARK) && letters.all(<[u8]>::is_empty) && !is_quoted;
            words.known.push((text, is_sure && !words.and_more));
            words.are_one.push(!is_open);
            words.and_more |= is_open;
        }
        words
    }

    /// `$1`, and whether that is it for sure; `None` when nobody knows.
    pub(super) fn at(&self, index: usize) -> Option<(Vec<u8>, bool)> {
        let one = self.known.get(index).cloned();
        one.or_else(|| (!self.and_more).then(|| (Vec::new(), true)))
    }

    /// Of those of [`Words::all`]: it is no more than one, and no less.
    pub(super) fn is_one(&self, index: usize) -> bool {
        self.are_one.get(index).copied().unwrap_or(false)
    }

    /// `$#`
    pub(super) fn count(&self) -> Option<usize> {
        (!self.and_more).then_some(self.known.len())
    }

    /// `$@`, one after the other.
    pub(super) fn all(&self) -> Vec<(Vec<u8>, bool)> {
        let more = [&[MARK][..], b"$@", &[MARK]].concat();
        let more = self.and_more.then_some((more, false));
        self.known.iter().cloned().chain(more).collect()
    }

    /// `shift 2`
    pub(super) fn without(&self, count: usize) -> Words {
        match self.known.get(count..) {
            Some(rest) => Words {
                known: rest.to_vec(),
                are_one: self.are_one[count..].to_vec(),
                and_more: self.and_more,
            },
            None if self.and_more => Words::unknown(),
            None => self.clone(),
        }
    }
}

/// All that is known by name where a script runs.
#[derive(Debug, Clone)]
pub(crate) struct Variables {
    values: HashMap<Vec<u8>, Value>,
    /// Each with all the ways in which it is written: another branch can have
    /// another one.
    pub(super) functions: HashMap<Vec<u8>, Vec<Function>>,
    /// The words it was given.
    pub(super) words: Arc<Words>,
    /// The directory that a script is in; `None` when nobody knows.
    pub(super) went: Option<Vec<u8>>,
    /// All that there are are known: another one is empty.
    pub(super) are_all: bool,
    /// What starts it gives it no name with a small letter that is not among
    /// these: [`Variables::of_a_service`].
    are_all_small: bool,
    /// Something was read in that nobody could read, or this is only a part of
    /// a script: a name can be a function that is not among these.
    pub(super) and_functions: bool,
    /// What there was before the brackets that are open: it is so again behind
    /// them.
    before: Vec<Before>,
    open: usize,
    /// While somebody wants to know what a part of a script asks for and
    /// changes: one for each part, the inner ones last.
    parts: Vec<Asked>,
}

/// What a part of a script asks for and what it changes, each with what that was
/// where the part begins.
#[derive(Debug, Clone, Default)]
pub(super) struct Asked {
    values: BTreeMap<Vec<u8>, Option<Value>>,
    /// Functions, by the numbers of their bodies.
    functions: BTreeMap<Vec<u8>, Vec<usize>>,
    /// `$1`, `$@`
    has_words: bool,
    changed: BTreeMap<Vec<u8>, Option<Value>>,
    defined: BTreeMap<Vec<u8>, Vec<usize>>,
    is_open: bool,
    words: Arc<Words>,
    went: Option<Vec<u8>>,
    /// Whether other variables and functions can be there.
    and_more: (bool, bool),
}

/// What is not as it was when a part was gone through.
#[derive(Debug, Default)]
pub(super) struct Otherwise {
    /// Variables with another text, and those that are only less sure.
    pub values: Vec<Vec<u8>>,
    pub less_sure: Vec<Vec<u8>>,
    pub words: bool,
    pub went: bool,
    /// Another function has one of the names, or there can be more of them.
    pub others: bool,
}

/// What a part of a script leaves behind it.
#[derive(Debug, Default)]
pub(super) struct Leaves {
    values: Vec<(Vec<u8>, Option<Value>)>,
    functions: Vec<(Vec<u8>, Vec<Function>)>,
    pub words: Option<Arc<Words>>,
    pub went: Option<Option<Vec<u8>>>,
    is_open: bool,
}

impl Asked {
    /// What of all this is not so any more.
    pub fn otherwise(&self, known: &Variables) -> Otherwise {
        let mut other = Otherwise {
            words: self.has_words && self.words != known.words,
            went: self.went != known.went,
            others: self.and_more != (known.are_all, known.and_functions),
            ..Otherwise::default()
        };
        for (name, value) in &self.values {
            let now = known.values.get(name);
            if !Value::covers(value.as_ref(), now) {
                let is_like = value
                    .as_ref()
                    .zip(now)
                    .is_some_and(|(own, now)| own.is_like(now));
                match is_like {
                    true => other.less_sure.push(name.clone()),
                    false => other.values.push(name.clone()),
                }
            }
        }
        let is_another = |(name, own): (&Vec<u8>, &Vec<usize>)| *own != known.numbers(name);
        other.others |= self.functions.iter().any(is_another);
        other
    }

    /// Whether all of this is still so, but for the words and the place where
    /// they may be others, and for the variables that `may` be: it is told
    /// whether one is only less sure. It ends with the first that is not.
    pub fn is_still(
        &self,
        known: &Variables,
        any_words: bool,
        any_place: bool,
        may: impl Fn(&Vec<u8>, bool) -> bool,
    ) -> bool {
        let same_words = any_words
            || !self.has_words
            || Arc::ptr_eq(&self.words, &known.words)
            || self.words == known.words;
        let holds = |(name, value): (&Vec<u8>, &Option<Value>)| {
            let now = known.values.get(name);
            if Value::covers(value.as_ref(), now) {
                return true;
            }
            let both = value.as_ref().zip(now);
            may(name, both.is_some_and(|(own, now)| own.is_like(now)))
        };
        same_words
            && (any_place || self.went == known.went)
            && self.and_more == (known.are_all, known.and_functions)
            && self.values.iter().all(holds)
            && (self.functions.iter()).all(|(name, own)| *own == known.numbers(name))
    }
}

impl Default for Variables {
    fn default() -> Variables {
        Variables {
            values: HashMap::new(),
            functions: HashMap::new(),
            words: Arc::new(Words::unknown()),
            went: None,
            are_all: false,
            are_all_small: false,
            and_functions: false,
            before: Vec::new(),
            open: 0,
            parts: Vec::new(),
        }
    }
}

impl Variables {
    pub fn new() -> Variables {
        Variables::default()
    }

    /// The first program is in `/`, and so is what it starts, as long as nobody
    /// says something else.
    pub fn at_the_root() -> Variables {
        Variables {
            went: Some(b"/".to_vec()),
            ..Variables::default()
        }
    }

    /// Text without marks.
    pub fn get(&self, name: &[u8]) -> Option<&Vec<u8>> {
        self.values.get(name).map(|value| &value.plain)
    }

    /// The file that sets it, when its script reads that in.
    pub fn set_by(&self, name: &[u8]) -> Option<&[u8]> {
        self.values.get(name)?.by.as_deref()
    }

    pub fn insert(&mut self, name: Vec<u8>, text: Vec<u8>) {
        let value = Value {
            is_exported: true,
            ..Value::of(text, true)
        };
        self.set(name, value);
    }

    /// `export x`
    pub(super) fn exports(&mut self, name: &[u8]) {
        if let Some(value) = self.values.get(name).filter(|value| !value.is_exported) {
            let value = Value {
                is_exported: true,
                ..value.clone()
            };
            self.set(name.to_vec(), value);
        }
    }

    pub fn remove(&mut self, name: &[u8]) {
        self.take(name);
    }

    pub fn texts(&self) -> BTreeMap<&Vec<u8>, &Vec<u8>> {
        let all = self.values.iter();
        all.map(|(name, value)| (name, &value.plain)).collect()
    }

    /// Whether a script that is given these does the same as with those.
    pub fn is_same(&self, other: &Variables) -> bool {
        let is_one = |(name, ways): (&Vec<u8>, &Vec<Function>)| {
            let by = |ways: &'_ [Function]| -> Vec<Option<Arc<[u8]>>> {
                ways.iter().map(|way| way.by.clone()).collect()
            };
            let others = other.functions.get(name);
            others.is_some_and(|others| by(ways) == by(others))
                && self.numbers(name) == other.numbers(name)
        };
        self.values == other.values
            && self.words == other.words
            && self.went == other.went
            && (self.are_all, self.and_functions) == (other.are_all, other.and_functions)
            && self.are_all_small == other.are_all_small
            && self.functions.len() == other.functions.len()
            && self.functions.iter().all(is_one)
    }

    /// All that one can have in it in the end, with marks: one for each branch
    /// that gives it something else.
    pub fn each(&self, name: &[u8]) -> Vec<Vec<u8>> {
        let Some(value) = self.values.get(name) else {
            return Vec::new();
        };
        let all = [value.text()].into_iter().chain(&value.others);
        let mut all: Vec<Vec<u8>> = all.cloned().collect();
        if value.or_nothing && !all.iter().any(Vec::is_empty) {
            all.push(Vec::new());
        }
        all
    }

    /// How many letters there are in all of them.
    pub fn size(&self) -> usize {
        let one = |(name, value): (&Vec<u8>, &Value)| name.len() + value.text().len();
        self.values.iter().map(one).sum()
    }

    /// With these words, in this directory.
    pub fn given(mut self, words: Words, went: Option<Vec<u8>>) -> Variables {
        self.words = Arc::new(words);
        self.went = went;
        self
    }

    pub fn words(&self) -> Words {
        (*self.words).clone()
    }

    pub fn are_all(&self) -> bool {
        self.are_all
    }

    /// Whether a name can be a function that nobody saw.
    pub fn and_functions(&self) -> bool {
        self.and_functions
    }

    pub fn of_a_part(self) -> Variables {
        Variables {
            and_functions: true,
            ..self
        }
    }

    pub fn went(&self) -> Option<Vec<u8>> {
        self.went.clone()
    }

    /// What another program gets of all this: no functions, and of what is not
    /// known to be exported nobody can say whether it gets it.
    pub fn for_another(&self) -> Variables {
        let mut values = self.values.clone();
        let all = values.values_mut();
        all.for_each(|value| value.is_sure &= value.is_exported);
        Variables {
            values,
            are_all_small: self.are_all_small,
            ..Variables::default()
        }
    }

    /// systemd gives a service what its unit says, and by itself only names in
    /// capital letters: `systemd.exec(5)`, "Environment Variables in Spawned
    /// Processes".
    pub fn of_a_service(self) -> Variables {
        Variables {
            are_all_small: true,
            ..self
        }
    }

    /// Whether nobody gives a service this one: its unit says all that it gets,
    /// and it is none of those that systemd sets by itself. Systemd puts nothing
    /// in its place then.
    pub fn is_given_by_nobody(&self, name: &[u8]) -> bool {
        // The same page of the manual.
        const ITS_OWN: &[&str] = &[
            "PATH",
            "LANG",
            "USER",
            "LOGNAME",
            "HOME",
            "SHELL",
            "INVOCATION_ID",
            "XDG_RUNTIME_DIR",
            "MAINPID",
            "MANAGERPID",
            "NOTIFY_SOCKET",
            "SYSTEMD_EXEC_PID",
            "TERM",
            "COLORTERM",
            "NO_COLOR",
            "LOG_NAMESPACE",
            "JOURNAL_STREAM",
            "SERVICE_RESULT",
            "EXIT_CODE",
            "EXIT_STATUS",
            "PIDFILE",
            "DEBUG_INVOCATION",
            "FDSTORE",
        ];
        const BEGIN: [&str; 8] = [
            "LC_",
            "LISTEN_",
            "WATCHDOG_",
            "MONITOR_",
            "REMOTE_",
            "TRIGGER_",
            "MEMORY_",
            "SYSTEMD_",
        ];
        let is_its_own = ITS_OWN.iter().any(|own| own.as_bytes() == name)
            || name == UNKNOWN
            || BEGIN.iter().any(|begin| name.starts_with(begin.as_bytes()))
            || name.ends_with(b"_DIRECTORY");
        self.are_all_small && !is_its_own
    }

    /// Whether a variable that is not among these has nothing in it: all are, or
    /// nobody that is seen gives it a value.
    pub(super) fn has_nothing(&self, name: &[u8]) -> bool {
        // What scripts of others look for although nobody sets it here.
        const KNOWN: &[&str] = &[
            "container",
            "http_proxy",
            "https_proxy",
            "ftp_proxy",
            "no_proxy",
            "all_proxy",
        ];
        let is_small = name.iter().any(u8::is_ascii_lowercase)
            && !KNOWN.iter().any(|known| known.as_bytes() == name);
        self.are_all || (self.are_all_small && !self.and_functions && is_small)
    }

    /// Another one than these is empty.
    pub fn only_these(self) -> Variables {
        Variables {
            are_all: true,
            ..self
        }
    }

    pub(super) fn value(&self, name: &[u8]) -> Option<&Value> {
        self.values.get(name)
    }

    /// Whether there was room for it.
    pub(super) fn set(&mut self, name: Vec<u8>, mut value: Value) -> bool {
        if value.text().len() > VALUE_MAX {
            return false;
        }
        value.is_exported |= self.values.get(&name).is_some_and(|own| own.is_exported);
        let before = self.values.insert(name.clone(), value);
        self.changes(&name, &before);
        if self.open > 0 {
            self.before.push((name, before));
        }
        true
    }

    pub(super) fn take(&mut self, name: &[u8]) -> Option<Value> {
        let before = self.values.remove(name);
        self.changes(name, &before);
        if self.open > 0 {
            self.before.push((name.to_vec(), before.clone()));
        }
        before
    }

    /// Give it back what it had.
    pub(super) fn put_back(&mut self, name: Vec<u8>, before: Option<Value>) {
        match before {
            Some(value) => _ = self.set(name, value),
            None => _ = self.take(&name),
        }
    }

    /// The end of a branch: what it changed, and all is as it was before it.
    pub(super) fn end_of_a_branch(&mut self, begin: &Begin) -> Changed {
        let names = self.before[begin.at..].iter().map(|(name, _)| name);
        let values = names.map(|name| (name.clone(), self.values.get(name).cloned()));
        let values: BTreeMap<Vec<u8>, Option<Value>> = values.collect();
        let words = (self.words != begin.words).then(|| Arc::clone(&self.words));
        let went = (self.went != begin.went).then(|| self.went.clone());
        self.back_to(begin);
        Changed {
            values,
            words,
            went,
        }
    }

    /// One of these branches was taken, or none where that can be, too.
    pub(super) fn after_one_of(&mut self, ends: &[Changed], or_none: bool) {
        let names: BTreeSet<&Vec<u8>> = ends.iter().flat_map(|end| end.values.keys()).collect();
        for name in names {
            let before = self.values.get(name).cloned();
            let of = |end: &Changed| end.values.get(name).cloned().unwrap_or(before.clone());
            let mut all: Vec<Option<Value>> = or_none.then(|| before.clone()).into_iter().collect();
            all.extend(ends.iter().map(of));
            self.put_back(name.clone(), Value::one_of(name, &all));
        }
        let first = ends.first().and_then(|end| end.words.clone());
        let is_one = !or_none && ends.iter().all(|end| end.words == first);
        if ends.iter().any(|end| end.words.is_some()) {
            let same = first.filter(|_| is_one);
            self.words = same.unwrap_or_else(|| Arc::new(Words::unknown()));
        }
        let first = ends.first().and_then(|end| end.went.clone());
        let is_one = !or_none && ends.iter().all(|end| end.went == first);
        if ends.iter().any(|end| end.went.is_some()) {
            self.went = first.flatten().filter(|_| is_one);
        }
    }

    /// Somebody may have set any of them.
    pub(super) fn is_open(&mut self) {
        if let Some(part) = self.parts.last_mut() {
            part.is_open = true;
        }
        self.are_all = false;
        self.and_functions = true;
        self.values
            .values_mut()
            .for_each(|value| value.is_sure = false);
    }

    pub(super) fn is_unsure(&mut self, name: &[u8]) {
        if let Some(value) = self.values.get(name).filter(|value| value.is_sure) {
            let value = Value {
                is_sure: false,
                ..value.clone()
            };
            self.set(name.to_vec(), value);
        }
    }

    // ---- What a part of a script asks for and changes.

    /// From now on it is noted, up to [`Variables::ends_a_part`].
    pub(super) fn begins_a_part(&mut self) {
        self.parts.push(Asked {
            words: Arc::clone(&self.words),
            went: self.went.clone(),
            and_more: (self.are_all, self.and_functions),
            ..Asked::default()
        });
    }

    /// What the part asked for, and what it leaves. All of it belongs to the
    /// one around it as well, but for the words of a function.
    pub(super) fn ends_a_part(&mut self, is_function: bool) -> Option<(Asked, Leaves)> {
        let asked = self.parts.pop()?;
        let now = |(name, before): (&Vec<u8>, &Option<Value>)| {
            let now = self.values.get(name).cloned();
            (now != *before).then(|| (name.clone(), now))
        };
        let of_now = |(name, before): (&Vec<u8>, &Vec<usize>)| {
            let now = self.functions.get(name).cloned().unwrap_or_default();
            (*before != self.numbers(name)).then(|| (name.clone(), now))
        };
        let leaves = Leaves {
            values: asked.changed.iter().filter_map(now).collect(),
            functions: asked.defined.iter().filter_map(of_now).collect(),
            words: (self.words != asked.words).then(|| Arc::clone(&self.words)),
            went: (self.went != asked.went).then(|| self.went.clone()),
            is_open: asked.is_open,
        };
        if let Some(outer) = self.parts.last_mut() {
            for (name, value) in &asked.values {
                if !outer.values.contains_key(name) {
                    let value = outer.changed.get(name).unwrap_or(value).clone();
                    outer.values.insert(name.clone(), value);
                }
            }
            for (name, numbers) in &asked.functions {
                if !outer.functions.contains_key(name) {
                    let numbers = outer.defined.get(name).unwrap_or(numbers).clone();
                    outer.functions.insert(name.clone(), numbers);
                }
            }
            for (name, value) in &asked.changed {
                if !outer.changed.contains_key(name) {
                    outer.changed.insert(name.clone(), value.clone());
                }
            }
            for (name, numbers) in &asked.defined {
                if !outer.defined.contains_key(name) {
                    outer.defined.insert(name.clone(), numbers.clone());
                }
            }
            outer.is_open |= asked.is_open;
            outer.has_words |= asked.has_words && !is_function;
        }
        Some((asked, leaves))
    }

    /// The same again without going through it.
    pub(super) fn is_left_by(&mut self, asked: &Asked, leaves: &Leaves, is_function: bool) {
        if !self.parts.is_empty() {
            asked.values.keys().for_each(|name| self.asks(name));
            asked
                .functions
                .keys()
                .for_each(|name| self.asks_function(name));
            if asked.has_words && !is_function {
                self.asks_words();
            }
        }
        if leaves.is_open {
            self.is_open();
        }
        for (name, value) in &leaves.values {
            self.put_back(name.clone(), value.clone());
        }
        for (name, ways) in &leaves.functions {
            self.defines(name);
            self.functions.insert(name.clone(), ways.clone());
        }
        if let Some(words) = &leaves.words {
            self.words = Arc::clone(words);
        }
        if let Some(went) = &leaves.went {
            self.went.clone_from(went);
        }
    }

    pub(super) fn asks(&mut self, name: &[u8]) {
        let Some(part) = self.parts.last_mut() else {
            return;
        };
        if !part.values.contains_key(name) {
            let before = part.changed.get(name);
            let value = before
                .cloned()
                .unwrap_or_else(|| self.values.get(name).cloned());
            part.values.insert(name.to_vec(), value);
        }
    }

    pub(super) fn asks_words(&mut self) {
        if let Some(part) = self.parts.last_mut() {
            part.has_words = true;
        }
    }

    pub(super) fn asks_function(&mut self, name: &[u8]) {
        let is_known = |part: &Asked| part.functions.contains_key(name);
        if self.parts.last().is_none_or(is_known) {
            return;
        }
        let numbers = self.numbers(name);
        if let Some(part) = self.parts.last_mut() {
            let numbers = part.defined.get(name).cloned().unwrap_or(numbers);
            part.functions.insert(name.to_vec(), numbers);
        }
    }

    fn changes(&mut self, name: &[u8], before: &Option<Value>) {
        if let Some(part) = self.parts.last_mut() {
            if !part.changed.contains_key(name) {
                part.changed.insert(name.to_vec(), before.clone());
            }
        }
    }

    /// A function of this name is about to become another one.
    pub(super) fn defines(&mut self, name: &[u8]) {
        let is_known = |part: &Asked| part.defined.contains_key(name);
        if self.parts.last().is_none_or(is_known) {
            return;
        }
        let numbers = self.numbers(name);
        if let Some(part) = self.parts.last_mut() {
            part.defined.insert(name.to_vec(), numbers);
        }
    }

    fn numbers(&self, function: &[u8]) -> Vec<usize> {
        let ways = self.functions.get(function).into_iter().flatten();
        ways.map(|one| one.number).collect()
    }

    /// What is changed from now on is so only up to [`Variables::back_to`].
    pub(super) fn begin(&mut self) -> Begin {
        self.open += 1;
        Begin {
            at: self.before.len(),
            words: Arc::clone(&self.words),
            went: self.went.clone(),
        }
    }

    pub(super) fn back_to(&mut self, begin: &Begin) {
        while self.before.len() > begin.at {
            let Some((name, value)) = self.before.pop() else {
                break;
            };
            match value {
                Some(value) => self.values.insert(name, value),
                None => self.values.remove(&name),
            };
        }
        self.open -= 1;
        self.words = Arc::clone(&begin.words);
        self.went.clone_from(&begin.went);
    }
}

/// How it was where a branch or a bracket begins.
pub(super) struct Begin {
    at: usize,
    words: Arc<Words>,
    went: Option<Vec<u8>>,
}
