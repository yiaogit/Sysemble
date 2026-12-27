//! Looking at the disk of a Linux system from outside (docs/plan/AU-contract.md,
//! design 0038): which accounts it has, which programs run with whose rights,
//! whether its programs can start at all, and whether what is there is what
//! its maker declared.
//!
//! Everything here reads files. Nothing of the system is executed, no link is
//! followed out of its root, and what a file says is data. The program that
//! mounts the disk and calls [`look()`] is `sysemble-guest disk read`, in a
//! machine that is thrown away afterwards; the runtime uses only the types.
//!
//! * [`look()`] — the rules, on a mounted root; [`examine`] — the exam;
//!   [`draft`] — a declaration from what is there; [`mounts_at_boot`] — what
//!   has to be mounted where before a look; [`goes_on_elsewhere`] — whether it
//!   is another root that runs.
//! * [`system`] — the declaration: what the maker says the system is.
//! * [`catalogue`] — the rules: what each looks for, why, and which published
//!   requirements it has to do with; [`requirements()`] — the same with every
//!   row of the rules that are tables.
//! * [`WAYS`] — every way to have something started that is known here.
//! * [`measures`] — the one published list of requirements that holds for every
//!   operating system, and what of it a disk can answer.
//! * [`job`] — what the reader is asked, what it gives back, and the disk both
//!   travel on.
//! * [`report`] — the result.

// The same disk gives the same report: nothing goes through a table whose
// order is another one with every run.
#![warn(clippy::iter_over_hash_type)]

pub mod catalogue;
#[cfg(unix)]
mod draft;
#[cfg(unix)]
mod elf;
#[cfg(unix)]
mod exam;
#[cfg(unix)]
mod facts;
pub mod heap;
pub mod job;
#[cfg(all(test, unix))]
mod little;
#[cfg(unix)]
mod look;
pub mod measures;
#[cfg(unix)]
mod pages;
pub mod report;
#[cfg(unix)]
mod requirements;
#[cfg(unix)]
mod rules;
#[cfg(unix)]
mod sed;
pub mod system;
#[cfg(unix)]
mod text;
#[cfg(unix)]
mod tree;
#[cfg(unix)]
mod zstd;

#[cfg(unix)]
pub use facts::startup::{Known, WAYS};
#[cfg(unix)]
pub use pages::{places_page, ways_page};
#[cfg(unix)]
pub use requirements::{requirements, Requirement};

#[cfg(unix)]
pub use look::{
    draft, examine, goes_on_elsewhere, kernel_lines, look, look_with, mounts_at_boot,
    mounts_at_boot_with, no_answer_about_each_file, not_examined, plant_for_published, what_starts,
    Beside, BootMount, Draw, GoesOn, KernelLine, Look, PartitionId, Seen, StartSoFar,
};

/// The length of one text in a report, at most; longer ones are cut.
pub const TEXT_MAX: usize = 400;
/// The length of all that is said about one rule beside its findings: whole texts
/// of the former kind, as many as there is room for.
pub const NOTE_MAX: usize = 3 * TEXT_MAX;
/// At most this many findings of one rule are written out; all are counted.
pub const FINDINGS_MAX: usize = 50;
