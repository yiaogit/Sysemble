//! What the executor works on: a bench with one target on it.
//!
//! Every method is one of the capabilities of the M2 contract's method table
//! and answers what that capability answers. A self-test's bench is the
//! target of a workspace; a sealed verdict's is the target inside a verifier;
//! a test's is a script. The executor is the same for all three, which is
//! what makes a self-test say something about the verdict to come.

use std::time::Duration;

use sysemble_api::{
    About, ApiError, InputSink, Outcome, TargetCopyResult, TargetExecResult, TargetStatusResult,
    TargetUiResult, TargetWaitResult,
};

use crate::target::wait::Condition;

/// A failure of one of the calls that go into the target, with what it was
/// about. The contract gives one error code different results depending on
/// that, and whoever words the error is the last to know it.
#[derive(Debug, Clone)]
pub struct Refusal {
    pub error: ApiError,
    pub about: About,
}

impl From<ApiError> for Refusal {
    fn from(error: ApiError) -> Refusal {
        Refusal {
            error,
            about: About::Other,
        }
    }
}

/// How something that takes a while ended without its result.
#[derive(Debug, Clone)]
pub enum Stopped {
    /// The call underneath failed.
    Failed(ApiError),
    /// Nobody wants the result any more: the run was cancelled.
    NotWanted,
}

/// One target and the means to work on it.
///
/// A bench is made for one `check.run`: it holds the definition the target
/// is created from, which is why [`start_new`](Bench::start_new) takes none.
pub trait Bench {
    /// The target as it is now; `None` when there is none.
    fn status(&self) -> Result<Option<TargetStatusResult>, ApiError>;
    /// Remove the target and everything it has (`target down`). Not having
    /// one is not an error.
    fn remove(&self) -> Result<(), ApiError>;
    /// Create the target from the definition and start it.
    fn start_new(&self) -> Result<(), ApiError>;
    /// Start the stopped target again on the disks it has.
    fn start_again(&self) -> Result<(), ApiError>;
    /// End the emulator at once and keep the disks (`target down --keep`).
    fn cut_power(&self) -> Result<(), ApiError>;
    /// Wait for one condition, for `limit` at most (the capability's own
    /// default when `None`), and stop as soon as `wanted` says no.
    fn wait(
        &self,
        condition: &Condition,
        limit: Option<Duration>,
        wanted: &dyn Fn() -> bool,
    ) -> Result<TargetWaitResult, Stopped>;
    /// The line of this boot's serial log that has `text` in it, if any.
    /// Answers for a stopped target too.
    fn serial_has(&self, text: &str) -> Result<Option<String>, ApiError>;
    /// The screen as it is now.
    fn screen(&self) -> Result<TargetUiResult, ApiError>;
    /// Type text or press keys.
    fn input(
        &self,
        text: Option<&str>,
        keys: &[String],
        to: InputSink,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(), Stopped>;
    /// Run a command line in the target's login shell.
    fn exec(&self, command: &str, timeout: Duration) -> Result<TargetExecResult, Refusal>;
    /// Send the workspace's file `src` to `to` in the target.
    fn put(&self, src: &str, to: &str, timeout: Duration) -> Result<TargetCopyResult, Refusal>;
    /// Fetch the target's file `from` to the workspace's `dst`.
    fn get(&self, from: &str, dst: &str, timeout: Duration) -> Result<TargetCopyResult, Refusal>;
    /// The SHA-256 of a file in the target, hex.
    fn sha256(&self, path: &str, timeout: Duration) -> Result<String, Refusal>;
    /// Where the serial log of this boot ends now, in bytes.
    fn serial_offset(&self) -> Option<u64>;

    /// Whether the emulator was killed because the machine it runs in ran
    /// out of memory, and if so a sentence saying so (contract L8: such a
    /// step is `verifier_memory`). Asked only when a step found the target
    /// not running. A workspace's bench never says yes: there the memory is
    /// the agent's to arrange.
    fn out_of_memory(&self) -> Option<String> {
        None
    }

    // What follows is for a bench that keeps a record of the run (a sealed
    // verdict's does: design 0014 §1.3). None of it takes part in judging:
    // the executor tells the bench where it is, and takes back only the
    // numbers of the frames kept during a step, to write them down. The
    // bench of a self-test leaves all three as they are.

    /// A step of this kind is about to be executed.
    fn step_began(&self, _run: u32, _index: u32, _kind: sysemble_api::StepKind) {}
    /// A step has been executed and judged. Returns the numbers of the
    /// frames kept for it.
    fn step_ended(&self, _run: u32, _index: u32, _outcome: Outcome) -> Vec<u32> {
        Vec::new()
    }
    /// One execution of the definition is over; the next one, if any, will
    /// begin by removing the target.
    fn run_ended(&self, _run: u32) {}
}

/// Time, so that a test need not wait for it.
pub trait Clock {
    /// Now, RFC 3339 UTC.
    fn now(&self) -> String;
    /// Time passed since some fixed moment.
    fn elapsed(&self) -> Duration;
    fn sleep(&self, duration: Duration);
}

/// The real clock.
pub struct WallClock {
    started: std::time::Instant,
}

impl WallClock {
    pub fn new() -> WallClock {
        WallClock {
            started: std::time::Instant::now(),
        }
    }
}

impl Default for WallClock {
    fn default() -> WallClock {
        WallClock::new()
    }
}

impl Clock for WallClock {
    fn now(&self) -> String {
        crate::oplog::now_timestamp()
    }

    fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}
