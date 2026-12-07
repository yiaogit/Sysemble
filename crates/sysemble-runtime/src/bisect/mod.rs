//! Regression bisection (contract N13, design 0015).
//!
//! [`Search`] is the whole of how a bisection walks: which commit to try
//! next, what a result means for the range still open, and when to stop.
//! It knows positions only — candidate `0` is the oldest commit after the
//! good end, candidate `n - 1` the bad end — and nothing of workspaces,
//! builds or verdicts, so every case can be tried in a table.
//!
//! [`workbench`] is what a bisection needs from the workspace (design 0015
//! §3), as a trait; the job in `supervisor::bisect` drives the two.

pub mod workbench;

#[cfg(test)]
mod tests;

use std::ops::RangeInclusive;

use sysemble_api::{BisectClass, BISECT_VERDICTS_MAX};

/// Where a step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    /// The good end, which is not a candidate.
    GoodEnd,
    /// Candidate `i`; the bad end is candidate `n - 1`.
    Candidate(usize),
}

/// What to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Try(At),
    Done(Ending),
}

/// How a bisection that ran its course ended (design 0015 §6, §8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    /// `first_bad` is the first bad candidate; `last_good` the candidate
    /// before it, or `None` for the good end.
    Found {
        first_bad: usize,
        last_good: Option<usize>,
    },
    /// Skipped candidates, or the limit of verdicts, are in the way: any of
    /// `remaining` may be the first bad one, and `last_good` is the last
    /// known good (`None` for the good end).
    Ambiguous {
        remaining: RangeInclusive<usize>,
        last_good: Option<usize>,
    },
    /// The good end was not good, or the bad end was not bad.
    EndpointsInvalid,
}

/// The state of one bisection over `n` candidates.
#[derive(Debug, Clone)]
pub struct Search {
    n: usize,
    /// The last known good candidate; `None` is the good end.
    lo: Option<usize>,
    /// The first known bad candidate.
    hi: usize,
    tried: Vec<bool>,
    good_end: Option<BisectClass>,
    bad_end: Option<BisectClass>,
    verdicts: u32,
    limit: u32,
}

impl Search {
    /// A bisection over `n` candidates, at least one (the bad end), with the
    /// contract's limit of verdicts.
    pub fn new(n: usize) -> Self {
        Self::with_limit(n, BISECT_VERDICTS_MAX)
    }

    /// The same with another limit of verdicts, for tests.
    pub fn with_limit(n: usize, limit: u32) -> Self {
        assert!(
            n >= 1,
            "a bisection has at least the bad end as a candidate"
        );
        Self {
            n,
            lo: None,
            hi: n - 1,
            tried: vec![false; n],
            good_end: None,
            bad_end: None,
            verdicts: 0,
            limit,
        }
    }

    /// How many candidates there are.
    pub fn candidates(&self) -> usize {
        self.n
    }

    /// How many steps reached a verdict so far, the two ends included.
    pub fn verdicts(&self) -> u32 {
        self.verdicts
    }

    /// Whether both ends have been tried and are a good and a bad one.
    pub fn ends_hold(&self) -> bool {
        self.good_end == Some(BisectClass::Good) && self.bad_end == Some(BisectClass::Bad)
    }

    /// The candidates that may still be the first bad one, oldest first —
    /// once both ends hold; before that, none.
    pub fn remaining(&self) -> Option<RangeInclusive<usize>> {
        self.ends_hold()
            .then(|| self.lo.map_or(0, |lo| lo + 1)..=self.hi)
    }

    /// What to do next.
    pub fn next(&self) -> Next {
        if self.good_end.is_none() {
            return Next::Try(At::GoodEnd);
        }
        if self.bad_end.is_none() {
            return Next::Try(At::Candidate(self.n - 1));
        }
        if !self.ends_hold() {
            return Next::Done(Ending::EndpointsInvalid);
        }
        if self.verdicts >= self.limit {
            return Next::Done(self.stopped());
        }
        match self.pick() {
            Some(index) => Next::Try(At::Candidate(index)),
            None => Next::Done(self.stopped()),
        }
    }

    /// Record how the step at `at` was classed. `judged` says whether it
    /// reached a verdict (a skipped build did not); only those count
    /// towards the limit.
    ///
    /// Panics on a step that [`next`](Self::next) would not have asked for:
    /// that is a mistake in the caller, not something a workspace can bring
    /// about.
    pub fn record(&mut self, at: At, class: BisectClass, judged: bool) {
        if judged {
            self.verdicts += 1;
        }
        match at {
            At::GoodEnd => {
                assert!(self.good_end.is_none(), "the good end is tried once");
                self.good_end = Some(class);
            }
            At::Candidate(index) if self.bad_end.is_none() => {
                assert_eq!(index, self.n - 1, "the bad end is tried second");
                self.tried[index] = true;
                self.bad_end = Some(class);
            }
            At::Candidate(index) => {
                let low = self.lo.map_or(0, |lo| lo + 1);
                assert!(
                    (low..self.hi).contains(&index) && !self.tried[index],
                    "candidate {index} is not one still to try"
                );
                self.tried[index] = true;
                match class {
                    BisectClass::Good => self.lo = Some(index),
                    BisectClass::Bad => self.hi = index,
                    BisectClass::Skipped => {}
                }
            }
        }
    }

    /// The next candidate between the last known good and the first known
    /// bad: the middle, or else the nearest one not tried yet, looking on
    /// the good side first and then on the bad side, alternately.
    fn pick(&self) -> Option<usize> {
        let lo = self.lo.map_or(-1, |lo| lo as i64);
        let hi = self.hi as i64;
        if hi - lo < 2 {
            return None;
        }
        let open = |index: i64| index > lo && index < hi && !self.tried[index as usize];
        let middle = lo + (hi - lo) / 2;
        if open(middle) {
            return Some(middle as usize);
        }
        for distance in 1..(hi - lo) {
            for index in [middle - distance, middle + distance] {
                if open(index) {
                    return Some(index as usize);
                }
            }
        }
        None
    }

    /// How a bisection whose ends hold ends when it stops now.
    fn stopped(&self) -> Ending {
        let low = self.lo.map_or(0, |lo| lo + 1);
        if low == self.hi {
            Ending::Found {
                first_bad: self.hi,
                last_good: self.lo,
            }
        } else {
            Ending::Ambiguous {
                remaining: low..=self.hi,
                last_good: self.lo,
            }
        }
    }
}
