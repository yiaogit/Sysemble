//! The `sbom` step (design 0036): take the inventory on the bench, keep it,
//! hold it against what the check expects.
//!
//! Without `expect` it never fails. What keeps an inventory from being
//! taken is never the fault of what is judged: also a query that takes too
//! long is no conclusion, not a `fail`.

use sysemble_api::{
    outcome_of_error, Outcome, Reason, SbomRecord, SbomStep, StepAction, Verdict, SBOM_STATEMENT,
};
use sysemble_verify::sha256_hex;

use super::steps::{Done, Hands};
use crate::inventory::{self, NotTaken};

/// The sentence of the record when a system does not say what it is.
const NAMELESS: &str = "the system has no os-release, so the inventory names no distribution";

pub(super) fn run(hands: &Hands<'_>, step: &SbomStep) -> Done {
    let bench = hands.bench;
    let without = |why: String| Done::of(Outcome::inconclusive(Reason::NoInventory), why);
    let taken = match inventory::take(&|command, limit| bench.ask(command, limit), hands.wanted) {
        Ok(taken) => taken,
        Err(NotTaken::Cancelled) => return Done::cancelled(),
        Err(NotTaken::Unusable(why)) => return without(format!("no inventory: {why}")),
        Err(NotTaken::Refused(refusal)) => {
            let outcome =
                outcome_of_error(StepAction::AssertExec, refusal.error.code, refusal.about);
            let why = format!("no inventory: {}", refusal.error.message);
            return match outcome.verdict {
                Verdict::Inconclusive => Done::of(outcome, why),
                _ => without(why),
            };
        }
    };
    let file = match bench.keep_inventory(&taken.document, &taken.raw) {
        Ok(file) => file,
        Err(error) => return without(format!("the inventory could not be kept: {error}")),
    };
    let from: Vec<String> = taken
        .sources
        .iter()
        .map(|source| format!("{} {}", source.name, source.packages))
        .collect();
    let counted = format!(
        "{} packages ({}) of {}",
        taken.components,
        from.join(", "),
        taken.os.as_deref().unwrap_or("a system without a name")
    );
    let unmet = inventory::unmet(step, &taken.packages);
    let mut done = if unmet.is_empty() {
        Done::of(Outcome::PASS, counted)
    } else {
        Done::of(Outcome::FAIL, format!("{}; {counted}", unmet.join("; ")))
    };
    if taken.os.is_none() {
        done.limitation = Some(NAMELESS.to_string());
    }
    done.sbom = Some(SbomRecord {
        file,
        sha256: sha256_hex(&taken.document),
        components: taken.components,
        os: taken.os,
        sources: taken.sources,
        via: bench.via(),
        statement: SBOM_STATEMENT.to_string(),
    });
    done
}
