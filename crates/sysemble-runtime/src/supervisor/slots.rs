//! Places only one job may hold at a time: the one self-test of a
//! workspace, the one verdict of the host.
//!
//! A place is taken before the job is started and given back when the job's
//! function is dropped — after it ran, or without ever having run (a thread
//! that could not be started, a job closed before its function was called).
//! Tying it to the drop rather than to the function's end is the point: a
//! place that was only given back by a function that ran would stay taken
//! for good the first time one did not.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

struct Held {
    token: u64,
    /// The job holding the place; `None` in the moment between taking the
    /// place and the job having its id.
    job: Option<String>,
}

pub(super) struct Slots<K> {
    held: Arc<Mutex<BTreeMap<K, Held>>>,
    next: AtomicU64,
}

/// A place taken. Give [`Taken::guard`] to the job's function and call
/// [`Taken::named`] with the job's id once there is one.
pub(super) struct Taken<K: Ord + Clone> {
    held: Arc<Mutex<BTreeMap<K, Held>>>,
    key: K,
    token: u64,
}

/// Gives the place back when dropped.
pub(super) struct Guard<K: Ord + Clone> {
    held: Arc<Mutex<BTreeMap<K, Held>>>,
    key: K,
    token: u64,
}

/// The place is taken: by this job, or by one that is just being started.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Occupied(pub Option<String>);

impl<K: Ord + Clone> Default for Slots<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Ord + Clone> Slots<K> {
    pub fn new() -> Self {
        Self {
            held: Arc::new(Mutex::new(BTreeMap::new())),
            next: AtomicU64::new(1),
        }
    }

    /// Take the place `key`, or learn who has it.
    pub fn take(&self, key: K) -> Result<Taken<K>, Occupied> {
        let mut held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(holder) = held.get(&key) {
            return Err(Occupied(holder.job.clone()));
        }
        let token = self.next.fetch_add(1, Ordering::Relaxed);
        held.insert(key.clone(), Held { token, job: None });
        Ok(Taken {
            held: Arc::clone(&self.held),
            key,
            token,
        })
    }

    /// The job holding `key`, if one does and has its id.
    #[cfg(test)]
    pub fn holder(&self, key: &K) -> Option<String> {
        let held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        held.get(key).and_then(|holder| holder.job.clone())
    }

    #[cfg(test)]
    pub fn is_taken(&self, key: &K) -> bool {
        let held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        held.contains_key(key)
    }
}

impl<K: Ord + Clone> Taken<K> {
    pub fn guard(&self) -> Guard<K> {
        Guard {
            held: Arc::clone(&self.held),
            key: self.key.clone(),
            token: self.token,
        }
    }

    /// Say which job holds the place. Nothing happens if the job is over
    /// already and the place given back (or taken again by another).
    pub fn named(self, job: &str) {
        let mut held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(holder) = held.get_mut(&self.key) {
            if holder.token == self.token {
                holder.job = Some(job.to_string());
            }
        }
    }
}

impl<K: Ord + Clone> Drop for Guard<K> {
    fn drop(&mut self) {
        let mut held = self.held.lock().unwrap_or_else(|p| p.into_inner());
        if held
            .get(&self.key)
            .is_some_and(|holder| holder.token == self.token)
        {
            held.remove(&self.key);
        }
    }
}

/// An answer worked out from the operation log, kept for as long as the log
/// has not grown.
///
/// What is registered as evidence is read from the whole log, and it is
/// asked for often (`env.tree`, `summary`). Between two lines of the log no
/// verdict is registered, so an answer that was right at line N is right
/// until line N+1 — except about evidence directories removed or damaged
/// behind the runtime's back, where what is kept still names them: it keeps
/// more, never less.
///
/// An answer kept here is right only up to the line it was read at. Whoever
/// decides a removal from it must also know that nothing is about to be
/// registered — `env.rm` asks [`super::Supervisor::verdict_under_way_of`]
/// first for that reason.
pub(super) struct AtLine<T> {
    kept: Mutex<Option<(u64, T)>>,
}

impl<T: Clone> AtLine<T> {
    pub fn new() -> Self {
        Self {
            kept: Mutex::new(None),
        }
    }

    /// The answer at line `seq`: the kept one, or `work` done now. A new
    /// answer is kept only if `keep` says so (an answer given in doubt is
    /// worked out again the next time).
    pub fn at(&self, seq: u64, work: impl FnOnce() -> T, keep: impl FnOnce(&T) -> bool) -> T {
        let mut kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, answer)) = kept.as_ref() {
            if *at == seq {
                return answer.clone();
            }
        }
        let answer = work();
        *kept = keep(&answer).then(|| (seq, answer.clone()));
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_held_until_the_guard_goes_and_says_who_holds_it() {
        let slots: Slots<String> = Slots::new();
        let taken = slots.take("dev".to_string()).unwrap();
        let guard = taken.guard();
        // Taken, and not yet known by which job.
        assert_eq!(slots.take("dev".to_string()).err(), Some(Occupied(None)));
        taken.named("j7");
        assert_eq!(
            slots.take("dev".to_string()).err(),
            Some(Occupied(Some("j7".to_string())))
        );
        // Another place is free all along.
        let other = slots.take("ops".to_string()).unwrap();
        drop(other.guard());
        drop(guard);
        assert!(!slots.is_taken(&"dev".to_string()));
        assert!(slots.take("dev".to_string()).is_ok());
    }

    #[test]
    fn a_job_whose_function_never_ran_gives_the_place_back_all_the_same() {
        let slots: Slots<()> = Slots::new();
        let taken = slots.take(()).unwrap();
        let guard = taken.guard();
        // What a job that is closed before its function is called does with
        // the function: drops it, and what it captured with it.
        let function = move || drop(guard);
        drop(function);
        assert!(!slots.is_taken(&()));
        // Naming it afterwards does not take the place again.
        taken.named("j1");
        assert!(!slots.is_taken(&()));
        assert_eq!(slots.holder(&()), None);
    }

    #[test]
    fn a_job_that_ended_before_it_was_named_does_not_hold_the_next_ones_place() {
        let slots: Slots<()> = Slots::new();
        let first = slots.take(()).unwrap();
        drop(first.guard());
        let second = slots.take(()).unwrap();
        let guard = second.guard();
        // The first job's id arrives late: the place is the second's.
        first.named("j1");
        assert_eq!(slots.holder(&()), None);
        second.named("j2");
        assert_eq!(slots.holder(&()), Some("j2".to_string()));
        drop(guard);
        assert!(!slots.is_taken(&()));
    }

    #[test]
    fn an_answer_is_kept_until_the_log_grows_and_not_kept_when_in_doubt() {
        use std::cell::Cell;
        let worked = Cell::new(0);
        let answers: AtLine<u32> = AtLine::new();
        let work = || {
            worked.set(worked.get() + 1);
            worked.get()
        };
        assert_eq!(answers.at(5, work, |_| true), 1);
        assert_eq!(answers.at(5, work, |_| true), 1);
        // The log grew.
        assert_eq!(answers.at(6, work, |_| true), 2);
        // An answer in doubt is given and not kept.
        assert_eq!(answers.at(7, work, |_| false), 3);
        assert_eq!(answers.at(7, work, |_| true), 4);
        assert_eq!(answers.at(7, work, |_| true), 4);
    }
}
