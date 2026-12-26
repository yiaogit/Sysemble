//! How often the bodies of a script are gone through: those of its functions
//! and loops, and the files it reads in.
//!
//! A script calls its functions over and over, and these call others. Gone
//! through with everything they are given, small ones take longer than the
//! system needs to start. So each body may cost only so much, and all of a
//! script, too. From then on it is gone through in general: its words are not
//! known, and neither is a variable that has another text by now than the last
//! time, when it asked for that. What comes of this holds for every other call
//! as long as nothing that it asks for is otherwise, and until then it is not
//! gone through again. Nothing that a script does is left out by that; which of
//! its words it is done with is open.

use std::collections::BTreeSet;
use std::rc::Rc;

use super::run::{Ends, Runner, Runs, STEPS_MAX};
use super::variables::{Asked, Leaves, Value, Words};
use super::{Command, MARK};

/// So much may one body cost with what it is given, and so much all that a
/// script does: in steps of [`Runner::spend`], and in commands.
const OF_ONE: usize = 128 * 1024;
const OF_ALL: usize = 1024 * 1024;
const COMMANDS_MAX: usize = 10_000;

#[derive(Default)]
pub(super) struct Body {
    /// What it cost so far, without the bodies in it.
    cost: usize,
    general: Option<Rc<General>>,
    /// It is gone through in general right now.
    is_open: bool,
}

/// What came of a body for whatever it is given.
struct General {
    is_certain: bool,
    /// Variables of which nobody asks any more what they have in them, or
    /// whether that is sure; and the same for its words and for where it is.
    any: BTreeSet<Vec<u8>>,
    unsure: BTreeSet<Vec<u8>>,
    any_words: bool,
    any_place: bool,
    asked: Asked,
    leaves: Leaves,
    /// Whether the script or the function that it is in ends there, and with
    /// what.
    script: Runs,
    function: Runs,
    returned: Option<Option<bool>>,
    status: Option<bool>,
}

/// What a body is, for [`Runner::body`].
#[derive(Clone, Copy)]
pub(super) enum Whose<'n> {
    /// With its name.
    Function(&'n [u8]),
    Loop,
    File,
}

impl Runner<'_> {
    /// Whether a body is only gone through in general from now on.
    pub fn is_dear(&self, number: usize) -> bool {
        let is_one = |body: &Body| body.cost > OF_ONE;
        self.steps < STEPS_MAX - OF_ALL
            || self.found.len() > COMMANDS_MAX
            || self.bodies.get(&number).is_some_and(is_one)
    }

    /// Go through a body, unless what comes of it is known by now. Then
    /// nothing is new, and the second one of these is `false`.
    pub fn body(
        &mut self,
        number: usize,
        kind: Whose,
        look: &mut dyn FnMut(&mut Self) -> Option<bool>,
    ) -> (Option<bool>, bool) {
        if self.is_dear(number) {
            return self.in_general(number, kind, look);
        }
        (self.counted(number, look), true)
    }

    /// Count what it costs.
    fn counted<T>(&mut self, number: usize, look: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.steps;
        self.costs.push(0);
        let said = look(self);
        let whole = before - self.steps;
        let of_others = self.costs.pop().unwrap_or_default();
        self.bodies.entry(number).or_default().cost += whole.saturating_sub(of_others);
        if let Some(outer) = self.costs.last_mut() {
            *outer += whole;
        }
        said
    }

    fn in_general(
        &mut self,
        number: usize,
        kind: Whose,
        look: &mut dyn FnMut(&mut Self) -> Option<bool>,
    ) -> (Option<bool>, bool) {
        let is_function = matches!(kind, Whose::Function(_));
        let is_certain = self.now().is_certain();
        let body = self.bodies.entry(number).or_default();
        if body.is_open {
            return (None, false);
        }
        let before = body.general.clone();
        let (mut any, mut unsure) = (BTreeSet::new(), BTreeSet::new());
        let (mut any_words, mut any_place) = (is_function, false);
        if let Some(before) = before {
            let other = before.asked.otherwise(self.known);
            let is_new = |name: &Vec<u8>| !before.any.contains(name);
            let values: Vec<Vec<u8>> = other.values.into_iter().filter(is_new).collect();
            let is_new = |name: &Vec<u8>| !before.unsure.contains(name);
            let less: Vec<Vec<u8>> = other.less_sure.into_iter().filter(is_new).collect();
            let words = other.words && !before.any_words;
            let place = other.went && !before.any_place;
            let is_the_same = values.is_empty() && less.is_empty() && !words && !place;
            if is_the_same && !other.others && (before.is_certain || !is_certain) {
                return (self.as_before(&before, kind), false);
            }
            any = before.any.iter().cloned().chain(values).collect();
            unsure = before.unsure.iter().cloned().chain(less).collect();
            any_words |= before.any_words || words;
            any_place |= before.any_place || place;
        }
        let mut kept: Vec<(Vec<u8>, Option<Value>, Option<Value>)> = Vec::new();
        for name in any.iter().chain(&unsure) {
            let own = self.known.value(name).cloned();
            match any.contains(name) {
                true => {
                    let open = [&[MARK][..], b"$", name, &[MARK]].concat();
                    self.known.set(name.clone(), Value::of(open, false));
                }
                false => self.known.is_unsure(name),
            }
            let now = self.known.value(name).cloned();
            kept.push((name.clone(), own, now));
        }
        let place = self.known.went.clone();
        let words = self.known.words.clone();
        if any_place {
            self.known.went = None;
        }
        if any_words {
            self.known.words = Words::unknown().into();
        }
        // What ended before says why this may not be run; what ends in here is
        // told apart from that.
        let script = std::mem::take(&mut self.goes_on.script);
        let function = std::mem::take(&mut self.goes_on.function);
        let here = self.moves_to(script.and(&function).and(&self.here));
        let returned = self.returned.take();
        self.bodies.entry(number).or_default().is_open = true;
        self.known.begins_a_part();
        let status = self.counted(number, look);
        let (asked, leaves) = self.known.ends_a_part(is_function).unwrap_or_default();
        self.moves_to(here);
        let script = std::mem::replace(&mut self.goes_on.script, script);
        let function = std::mem::replace(&mut self.goes_on.function, function);
        let returned = std::mem::replace(&mut self.returned, returned);
        // What it did not change is as it was.
        for (name, own, then) in kept {
            if self.known.value(&name) == then.as_ref() {
                self.known.put_back(name, own);
            }
        }
        if leaves.went.is_none() {
            self.known.went = place;
        }
        if leaves.words.is_none() {
            self.known.words = words;
        }
        let general = General {
            is_certain,
            any,
            unsure,
            any_words,
            any_place,
            asked,
            leaves,
            script,
            function,
            returned,
            status,
        };
        self.ends_as(&general);
        let body = self.bodies.entry(number).or_default();
        body.is_open = false;
        body.general = Some(Rc::new(general));
        (status, true)
    }

    /// The same comes of it again.
    fn as_before(&mut self, before: &General, kind: Whose) -> Option<bool> {
        let is_function = matches!(kind, Whose::Function(_));
        self.known
            .is_left_by(&before.asked, &before.leaves, is_function);
        self.ends_as(before);
        // What it says goes somewhere, and that is not the same text.
        let name = match kind {
            Whose::Function(name) => name,
            Whose::Loop => b"done",
            Whose::File => return before.status,
        };
        if self.is_heard {
            let open = [&[MARK][..], b"$@", &[MARK]].concat();
            self.push(Command {
                words: vec![name.to_vec(), b"$@".to_vec()],
                open: vec![name.to_vec(), open],
                ..Command::default()
            });
        }
        before.status
    }

    /// `exit` and `return` in it are some out here.
    fn ends_as(&mut self, general: &General) {
        if let Some(returned) = &general.returned {
            self.returned = Some(*returned);
        }
        for (runs, what) in [
            (&general.script, Ends::Script),
            (&general.function, Ends::Function),
        ] {
            match runs {
                Runs::Yes => {}
                Runs::No => self.ends(what),
                Runs::Only(_) => {
                    let own = match what {
                        Ends::Script => &mut self.goes_on.script,
                        _ => &mut self.goes_on.function,
                    };
                    *own = own.and(runs);
                }
            }
        }
    }
}
