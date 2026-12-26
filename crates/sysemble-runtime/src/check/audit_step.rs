//! The `audit` step: have the target's disk looked at as it was handed in,
//! keep what was found, and say what it means for this check
//! (docs/plan/AU-contract.md, items 13 to 17).
//!
//! The target is not asked anything and need not run: the step may stand
//! before the first `boot`. Whatever keeps the disk from being read is no
//! conclusion, never a `fail`.

use sysemble_api::{AuditStep, ErrorCode, Outcome, Reason};

use super::steps::{Done, Hands};

pub(super) fn run(hands: &Hands<'_>, step: &AuditStep) -> Done {
    let bench = hands.bench;
    let unread = |why: String| Done::of(Outcome::inconclusive(Reason::NotRead), why);
    let look = match bench.look_at_disk(step, hands.wanted) {
        Ok(look) => look,
        Err(error) if error.code == ErrorCode::SysembleCancelled => return Done::cancelled(),
        Err(error) => return unread(format!("the disk was not read: {}", error.message)),
    };
    let judged = look.judge(step.fail_on(), step.must_pass());
    let report = judged.seen.as_ref().map(|seen| seen.bytes.as_slice());
    // Kept also when there is no report: what the reader was and what it
    // printed is all there is to go by then.
    let file = match bench.keep_look(&look, report) {
        Ok(file) => file,
        Err(error) => return unread(format!("what was found could not be kept: {error}")),
    };
    let mut done = Done::of(judged.outcome, judged.detail);
    if let Some(seen) = judged.seen {
        done.limitation = look.limitation(&seen);
        let mut record = look.record(&seen);
        // Where no evidence is kept, the report goes with the result.
        record.report = file.is_none().then_some(seen.report);
        record.file = file;
        done.audit = Some(record);
    }
    done
}
