//! How many files the runtime may have open.
//!
//! A program the system starts for a person gets a soft limit of 256 on
//! macOS, and every machine, connection, command and evidence being written
//! takes some of them. The runtime raises its own soft limit when it starts
//! ([`raise_once`], called by `start_runtime`); what it starts inherits it.

use std::io;
use std::sync::OnceLock;

/// What is asked for. macOS takes no more for a process whose hard limit is
/// "unlimited", unless told by another call.
const WANTED: u64 = 10_240;
/// With less than this `doctor` says so.
const ENOUGH: u64 = 1_024;

/// What became of the soft limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub before: u64,
    pub now: u64,
    pub hard: u64,
}

static RAISED: OnceLock<Option<Limit>> = OnceLock::new();

/// Raise the soft limit of this process, the first time it is called.
/// `None`: the system does not say what the limit is.
pub fn raise_once() -> Option<Limit> {
    *RAISED.get_or_init(|| {
        let (soft, hard) = read()?;
        let now = raise(soft, hard, &mut |wanted| set(wanted, hard));
        Some(Limit {
            before: soft,
            now,
            hard,
        })
    })
}

/// What a person should know, when the limit could not be raised enough.
pub(crate) fn complaint() -> Option<String> {
    (*RAISED.get()?)?.complaint()
}

impl Limit {
    fn complaint(self) -> Option<String> {
        (self.now < ENOUGH).then(|| {
            format!(
                "the runtime may have only {} files open (it started with {}, the hard limit is {}); with several machines at once that can run out",
                self.now, self.before, self.hard
            )
        })
    }
}

/// Ask for as much as is wanted and allowed; the system may refuse a number
/// below the hard limit (macOS has a maximum of its own for each process),
/// so ask for half as much until it agrees. The limit there is then.
fn raise(soft: u64, hard: u64, set: &mut dyn FnMut(u64) -> bool) -> u64 {
    let mut wanted = WANTED.min(hard);
    while wanted > soft {
        if set(wanted) {
            return wanted;
        }
        wanted /= 2;
    }
    soft
}

fn read() -> Option<(u64, u64)> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit fills in the structure it is given.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0;
    if !read {
        eprintln!(
            "sysemble-runtime: the limit of open files cannot be read: {}",
            io::Error::last_os_error()
        );
    }
    read.then_some((limit.rlim_cur, limit.rlim_max))
}

fn set(soft: u64, hard: u64) -> bool {
    let limit = libc::rlimit {
        rlim_cur: soft,
        rlim_max: hard,
    };
    // SAFETY: setrlimit only reads the structure it is given.
    unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A system that takes at most `most`: what is left, and what was asked.
    fn with(soft: u64, hard: u64, most: u64) -> (u64, Vec<u64>) {
        let mut asked = Vec::new();
        let now = raise(soft, hard, &mut |wanted| {
            asked.push(wanted);
            wanted <= most
        });
        (now, asked)
    }

    #[test]
    fn the_limit_is_raised_as_far_as_wanted_and_allowed_and_never_lowered() {
        assert_eq!(with(256, u64::MAX, u64::MAX), (10_240, vec![10_240]));
        assert_eq!(with(256, 4_096, u64::MAX), (4_096, vec![4_096]));
        assert_eq!(with(20_000, 20_000, u64::MAX), (20_000, vec![]));
        assert_eq!(with(256, 256, u64::MAX), (256, vec![]));
    }

    #[test]
    fn a_refusal_is_answered_with_a_smaller_wish() {
        assert_eq!(
            with(256, u64::MAX, 3_000),
            (2_560, vec![10_240, 5_120, 2_560])
        );
        let (now, asked) = with(256, u64::MAX, 0);
        assert_eq!(now, 256);
        assert!(asked.iter().all(|wanted| *wanted > 256), "{asked:?}");
    }

    #[test]
    fn a_person_is_told_only_when_it_stayed_low() {
        let limit = |now| Limit {
            before: 256,
            now,
            hard: 256,
        };
        assert!(limit(256).complaint().unwrap().contains("only 256 files"));
        assert_eq!(limit(1_024).complaint(), None);
    }

    #[test]
    fn it_is_raised_for_this_process() {
        let limit = raise_once().unwrap();
        assert!(limit.now >= limit.before);
        assert_eq!(raise_once(), Some(limit), "once");
        // Another thread's tests do not change it.
        assert_eq!(read().unwrap().0, limit.now);
    }
}
