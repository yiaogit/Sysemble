//! Every requirement there is, for whoever compares ours with others'.

use serde::Serialize;

use crate::catalogue::{Severity, RULES};

/// One requirement: a row of a rule that is a table, or a rule that is one
/// requirement by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Requirement {
    /// The rule of the catalogue it belongs to.
    pub rule: &'static str,
    /// What the row is called in a report; `null` for a rule that is no table.
    pub id: Option<&'static str>,
    pub severity: Severity,
    pub title: &'static str,
    pub references: Vec<&'static str>,
    /// The rules of the SCAP Security Guide it stands for, without their
    /// common prefix.
    pub upstream: Vec<&'static str>,
}

/// All of them, in the order of the catalogue.
pub fn requirements() -> Vec<Requirement> {
    let mut all = Vec::new();
    for rule in RULES {
        let rows = crate::rules::rows(rule.id);
        if rows.is_empty() {
            all.push(Requirement {
                rule: rule.id,
                id: None,
                severity: rule.severity,
                title: rule.title.en,
                references: rule.references.to_vec(),
                upstream: crate::rules::upstream(rule.id).to_vec(),
            });
        }
        for row in rows {
            all.push(Requirement {
                rule: rule.id,
                id: Some(row.id),
                severity: row.severity,
                title: row.title,
                references: row.references.to_vec(),
                upstream: row.upstream.to_vec(),
            });
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_requirement_is_told_apart_and_says_what_it_is() {
        let all = requirements();
        let rules: BTreeSet<&str> = all.iter().map(|one| one.rule).collect();
        assert_eq!(rules.len(), RULES.len());
        let mut seen = BTreeSet::new();
        for one in &all {
            let called = format!("{}/{:?}", one.rule, one.id);
            assert!(seen.insert((one.rule, one.id)), "{called} is there twice");
            assert!(
                one.title.len() > 10 && !one.title.ends_with('.'),
                "{called}"
            );
            // One plain sentence: it is shown in a table and on a page, where a
            // mark for code is only a mark.
            assert!(one.title.is_ascii(), "{called}");
            assert!(!one.title.contains('`'), "{called}");
            assert!(
                one.title.starts_with(|c: char| c.is_uppercase()),
                "{called}"
            );
            assert!(one.title.len() <= 120, "{called}: {}", one.title.len());
            for reference in &one.references {
                assert!(reference.len() > 8, "{called}: {reference}");
            }
            // The rule is as severe as the worst of its rows.
            let rule = crate::catalogue::find(one.rule).unwrap();
            assert!(one.severity <= rule.severity, "{called}");
        }
    }
}
