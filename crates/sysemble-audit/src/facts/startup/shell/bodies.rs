//! How often the bodies of a script are gone through: those of its functions
//! and loops, and the files it reads in.
//!
//! A script calls its functions over and over, and these call others. Gone
//! through with everything they are given, small ones take longer than the
//! system needs to start. So each body may cost only so much, and all of a
//! script, too. From then on it is gone through in general: with a few of the
//! word lists that it is given, and then as if nobody knew them, and neither is
//! a variable known that has another text by now than the last time, when it
//! asked for that. What comes of this holds for every other call
//! as long as nothing that it asks for is otherwise, and until then it is not
//! gone through again. Nothing that a script does is left out by that; which of
//! its words it is done with is open.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use super::run::{Ends, Runner, Runs, STEPS_MAX};
use super::variables::{Asked, Leaves, Value, Words};
use super::{Command, MARK};

/// So much may one body cost with what it is given, and so much all that a
/// script does: in steps of [`Runner::spend`], and in commands.
const OF_ONE: usize = 128 * 1024;
const OF_ALL: usize = 4 * 1024 * 1024;
const COMMANDS_MAX: usize = 10_000;
/// And only this part of it where there are too many scripts to go through each
/// of them so closely.
pub(super) const GENERAL: usize = 16;
/// With so many lists of words a function is gone through in general before
/// they are open. Most are called with few, and of a file that is written to a
/// place that they name nobody could say where it is.
const LISTS_MAX: usize = 4;
/// So much of what came of one is kept, the last ones.
const KEPT_MAX: usize = 8;

#[derive(Default)]
pub(super) struct Body {
    /// What it cost so far, without the bodies in it.
    cost: usize,
    general: Vec<Rc<General>>,
    /// The words that a function was gone through with in general.
    lists: Vec<Arc<Words>>,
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
        let in_general = self.disk.is_some_and(|disk| disk.in_general());
        let part = if in_general { GENERAL } else { 1 };
        let is_one = |body: &Body| body.cost > OF_ONE / part;
        self.steps < STEPS_MAX - OF_ALL / part
            || self.found.len() > COMMANDS_MAX / part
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
        let holds = |one: &&Rc<General>| {
            let may = |name: &Vec<u8>, is_less: bool| match is_less {
                true => one.unsure.contains(name),
                false => one.any.contains(name),
            };
            (one.is_certain || !is_certain)
                && (one.asked).is_still(self.known, one.any_words, one.any_place, may)
        };
        if let Some(one) = body.general.iter().rev().find(holds).cloned() {
            return (self.as_before(&one, kind), false);
        }
        let (mut any, mut unsure) = (BTreeSet::new(), BTreeSet::new());
        let (mut any_words, mut any_place) = (false, false);
        if let Some(last) = body.general.last() {
            let other = last.asked.otherwise(self.known);
            any = last.any.iter().cloned().chain(other.values).collect();
            unsure = last.unsure.iter().cloned().chain(other.less_sure).collect();
            any_words = last.any_words || (other.words && !is_function);
            any_place = last.any_place || other.went;
        }
        if is_function && !any_words && !body.lists.contains(&self.known.words) {
            any_words = body.lists.len() >= LISTS_MAX;
            body.lists.push(self.known.words.clone());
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
        if body.general.len() >= KEPT_MAX {
            body.general.remove(0);
        }
        body.general.push(Rc::new(general));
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
            self.returns(*returned);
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
