//! Rules that are tables: one row for each requirement, one function that
//! holds a system against all of them.

use super::Verdict;
use crate::catalogue::Severity;
use crate::report::{Finding, Outcome};
use crate::text::{cut, cut_name};

/// What every row has, whatever it is about.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Row {
    /// How the row is called in a report; stays as it is once published.
    pub id: &'static str,
    pub severity: Severity,
    /// What holds when the row does.
    pub title: &'static str,
    /// What happens otherwise.
    pub why: &'static str,
    pub references: &'static [&'static str],
    /// The rules of the SCAP Security Guide it stands for, without their
    /// common prefix.
    pub upstream: &'static [&'static str],
}

/// A published requirement, spelled the same everywhere.
macro_rules! reference {
    (etsi $number:literal) => {
        concat!("ETSI EN 304 626 V1.0.1 (draft): ", $number)
    };
    (nist $number:literal) => {
        concat!("NIST SP 800-53: ", $number)
    };
    (anssi $number:literal) => {
        concat!("ANSSI BP-028: ", $number)
    };
    (cis $number:literal) => {
        concat!("CIS Controls v8: ", $number)
    };
    (cra $number:literal) => {
        concat!("CRA Annex I, Part I ", $number)
    };
}
pub(crate) use reference;

/// `row!(id, severity, title, why, [references], [published rules])`
macro_rules! row {
    ($id:expr, $severity:ident, $title:literal, $why:literal,
     [$($by:ident $number:literal),* $(,)?], [$($upstream:literal),* $(,)?]) => {
        $crate::rules::table::Row {
            id: $id,
            severity: $crate::catalogue::Severity::$severity,
            title: $title,
            why: $why,
            references: &[$($crate::rules::table::reference!($by $number)),*],
            upstream: &[$($upstream),*],
        }
    };
}
pub(crate) use row;

/// What came of holding a system against one row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    Holds,
    /// What it is about, and what is wrong with it: one or more.
    Fails(Vec<(String, String)>),
    CannotTell,
    /// This system has nothing the row is about.
    NotHere,
}

impl Answer {
    /// One thing wrong, called like the row.
    pub fn fails(what: impl Into<String>, why: impl Into<String>) -> Answer {
        Answer::Fails(vec![(what.into(), why.into())])
    }
}

/// The answers to all rows as one verdict. `nothing` is said when no row
/// applies.
pub(crate) fn verdict<'r>(
    answers: impl IntoIterator<Item = (&'r Row, Answer)>,
    of_rule: Severity,
    nothing: &str,
) -> Verdict {
    let mut verdict = Verdict::of(Vec::new());
    for (row, answer) in answers {
        match answer {
            Answer::Holds => verdict.held.push(row.id),
            Answer::CannotTell => verdict.unanswered.push(row.id),
            Answer::NotHere => {}
            Answer::Fails(all) => {
                let findings = all.into_iter().map(|(what, why)| Finding {
                    what: cut_name(what),
                    why: cut(why),
                    accepted: None,
                    row: Some(row.id.to_string()),
                    severity: (row.severity != of_rule).then_some(row.severity),
                    references: row.references.iter().map(|r| r.to_string()).collect(),
                    below: 0,
                });
                verdict.findings.extend(findings);
            }
        }
    }
    if !verdict.findings.is_empty() {
        verdict.outcome = Outcome::Fail;
    } else if !verdict.unanswered.is_empty() {
        verdict.outcome = Outcome::NotAnswered;
    } else if verdict.held.is_empty() {
        return Verdict::not_applicable(nothing);
    }
    verdict
}
