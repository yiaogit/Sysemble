//! What the executor works on: a bench with one target on it, and the rig
//! that holds the benches of one definition (design 0013 §10).
//!
//! Every method is one of the capabilities of the M2 contract's method table
//! and answers what that capability answers. A self-test's bench is the
//! target of a workspace; a sealed verdict's is the target inside a verifier;
//! a test's is a script. The executor is the same for all three, which is
//! what makes a self-test say something about the verdict to come.

use std::time::Duration;

use sysemble_api::{
    About, ApiError, AuditStep, ErrorCode, InputSink, Outcome, SbomVia, TargetCopyResult,
    TargetExecResult, TargetStatusResult, TargetUiResult, TargetWaitResult, DEFAULT_TARGET_NAME,
};

use crate::audit::Look;
use crate::target::wait::{Condition, Sight};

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
    /// A `wait` had no more time; and what it saw of the screen last.
    OutOfTime(ApiError, Sight),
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
    /// Look at the target from the checker machine of a sealed verdict
    /// (`assert: {probe: …}`, design 0035).
    fn look_from_outside(
        &self,
        _question: crate::target::outside::Question,
    ) -> Result<sysemble_api::OutsideProbeRecord, Refusal> {
        Err(not_here("look at its target from outside").into())
    }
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

    // The faults of `check/v2` that act on one target (contract N6, N7). A
    // bench of `check/v1` keeps these as they are: the definitions it runs
    // cannot contain them.

    /// The memory the target's definition gives it, in MiB.
    fn memory_mb(&self) -> u64 {
        0
    }
    /// Change the interface on network `net` (`target link`). Returns what
    /// was read back, as lines for the record.
    fn link(&self, _net: &str, _change: &LinkChange) -> Result<Vec<String>, ApiError> {
        Err(not_here("change a link"))
    }
    /// Make writes to disk `disk` fail, or not (`target fault disk-error`).
    /// Returns what was read back.
    fn disk_error(&self, _disk: u32, _on: bool) -> Result<Vec<String>, ApiError> {
        Err(not_here("make a disk fail"))
    }
    /// Ask the balloon for `mb` MiB, or with `None` only read it. Returns
    /// its actual size. Does not wait for it to get there.
    fn balloon(&self, _mb: Option<u64>) -> Result<u64, ApiError> {
        Err(not_here("press on memory"))
    }
    /// Move the hardware clock of the target, which is stopped or has not
    /// been created yet (then it takes effect when it is). Returns the
    /// offset from real time it will start with, in milliseconds.
    fn clock(&self, _change: &ClockChange) -> Result<i64, ApiError> {
        Err(not_here("move a clock"))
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

    // For the software inventory (design 0036).

    /// Run one of the inventory's own queries: [`exec`](Bench::exec), but
    /// not as the command of a step whose output the bench keeps.
    fn ask(&self, command: &str, timeout: Duration) -> Result<Asked, Refusal> {
        self.exec(command, timeout).map(|ran| Asked {
            exit_code: ran.exit_code,
            stdout: ran.stdout.into_bytes(),
            stdout_dropped: ran.stdout_dropped_bytes,
        })
    }
    /// Which way commands go into the target.
    fn via(&self) -> SbomVia {
        SbomVia::Guest
    }
    /// Keep the inventory of the step in progress, and the raw answers it
    /// was made from by a file name each. Returns where the inventory is in
    /// the evidence; `None` on a bench that keeps no evidence.
    fn keep_inventory(
        &self,
        _document: &[u8],
        _raw: &[(String, Vec<u8>)],
    ) -> std::io::Result<Option<String>> {
        Ok(None)
    }

    // For the look at the disk (docs/plan/AU-contract.md).

    /// Have a reader machine look at the target's disk as it was handed in,
    /// before anything of this check ran on it. Takes no part of the target:
    /// that may run, be stopped or not be there. An error is for what kept a
    /// reader from being asked at all.
    fn look_at_disk(
        &self,
        _step: &AuditStep,
        _wanted: &dyn Fn() -> bool,
    ) -> Result<Look, ApiError> {
        Err(not_here("have a disk looked at"))
    }
    /// Keep what came of the look of the step in progress; `report` is the
    /// reader's, when it wrote one. Returns where that is in the evidence;
    /// `None` when there is none, or on a bench that keeps no evidence.
    fn keep_look(&self, _look: &Look, _report: Option<&[u8]>) -> std::io::Result<Option<String>> {
        Ok(None)
    }
}

/// What one query of an inventory printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stdout_dropped: u64,
}

pub use crate::target::change::{ClockChange, LinkChange, Probe, ProbeOutcome};

pub(crate) fn not_here(what: &str) -> ApiError {
    ApiError::internal(format!("this bench cannot {what}"))
}

/// The targets of one definition and the networks between them (design
/// 0013 §10.1). A `check/v1` definition's rig is [`Lone`]: one bench,
/// called `main`, and no networks.
pub trait Rig {
    /// The bench of the target called `name`.
    fn bench(&self, name: &str) -> Option<&dyn Bench>;
    /// A new execution begins: whatever an earlier one (or an earlier
    /// self-test) left of this definition's targets and networks is
    /// removed, and its networks are made anew.
    fn begin_run(&self, run: u32) -> Result<(), ApiError>;
    /// Connect from the probe of network `net` to `address`:`port`.
    fn probe(
        &self,
        _net: &str,
        _address: &str,
        _port: u16,
        _timeout: Duration,
    ) -> Result<Probe, ApiError> {
        Err(not_here("probe a port"))
    }
    /// See [`Bench::out_of_memory`]: for any of the targets.
    fn out_of_memory(&self) -> Option<String> {
        None
    }
    /// See [`Bench::step_began`]; `target` is the target the step acts on.
    fn step_began(&self, _run: u32, _index: u32, _kind: sysemble_api::StepKind, _target: &str) {}
    /// See [`Bench::step_ended`].
    fn step_ended(&self, _run: u32, _index: u32, _outcome: Outcome, _target: &str) -> Vec<u32> {
        Vec::new()
    }
    /// See [`Bench::run_ended`].
    fn run_ended(&self, _run: u32) {}
}

/// The rig of a `check/v1` definition: its one bench, as M2 had it.
pub struct Lone<'a>(pub &'a dyn Bench);

impl Rig for Lone<'_> {
    fn bench(&self, name: &str) -> Option<&dyn Bench> {
        (name == DEFAULT_TARGET_NAME).then_some(self.0)
    }

    fn begin_run(&self, _run: u32) -> Result<(), ApiError> {
        self.0.remove()
    }

    fn out_of_memory(&self) -> Option<String> {
        self.0.out_of_memory()
    }

    fn step_began(&self, run: u32, index: u32, kind: sysemble_api::StepKind, _target: &str) {
        self.0.step_began(run, index, kind);
    }

    fn step_ended(&self, run: u32, index: u32, outcome: Outcome, _target: &str) -> Vec<u32> {
        self.0.step_ended(run, index, outcome)
    }

    fn run_ended(&self, run: u32) {
        self.0.run_ended(run);
    }
}

/// Whether an error means "there is no such target" — for a fault on a
/// target that has not been created yet.
pub fn is_absent(error: &ApiError) -> bool {
    error.code == ErrorCode::SysembleNotFound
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
