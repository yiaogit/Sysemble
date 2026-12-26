//! What a rule does not notice yet. Only tests know of it.
//!
//! On a real system the exam plants all of this, and the rule has no answer
//! there until it has learnt to see it. The other tests go on without it, so
//! that they still tell what else is wrong. Nothing stays here for good: a test
//! in `left_out.rs` plants each, and fails as soon as the rule sees it.

use super::Plan;
use crate::text::shown;

struct Gap {
    rule: &'static str,
    /// Without one it is about every kind of defect.
    kinds: &'static [&'static str],
    /// Where the rule passes over it.
    there: fn(&str) -> bool,
}

const GAPS: &[Gap] = &[];

/// Whether this rule does not notice this yet.
pub(super) fn is_one(rule: &str, plan: &Plan) -> bool {
    let path = plan.path.as_deref().map(shown);
    let path = path.unwrap_or_else(|| plan.what.clone());
    GAPS.iter().any(|gap| {
        let its_kind = gap.kinds.is_empty() || gap.kinds.contains(&plan.shape);
        gap.rule == rule && its_kind && (gap.there)(&path)
    })
}

/// The rules that have some.
pub(super) fn rules() -> impl Iterator<Item = &'static str> {
    GAPS.iter().map(|gap| gap.rule)
}
