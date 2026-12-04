//! Boot stages (contract L7, design 0010): the rules, and the judgment of
//! how far a boot has been seen to get.

pub mod judge;
pub mod rules;

pub use judge::{at_least, reached, Families, Progress, Reached, LINE_KEEP_MAX, LINE_MATCH_MAX};
pub use rules::{built_in, Bootloader, Family, Init, Rule, RuleSet, RuleSource};
