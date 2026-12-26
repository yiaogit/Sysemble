//! What a rule says, read out of what goes into the answer: a finding that is
//! lost on the way there was not reported, whatever the rule found.

use std::collections::{BTreeMap, HashSet};

use super::Plan;
use crate::report::{list, listed, Finding, Outcome, RuleResult};
use crate::text::{cut_name, shown};
use crate::tree::split;

/// One rule, as the answer has it.
#[derive(Debug)]
pub(super) struct Written {
    pub outcome: Outcome,
    findings: Vec<Finding>,
}

impl Written {
    pub fn of(result: &RuleResult) -> Result<Written, String> {
        let report = serde_json::to_vec(result).map_err(|error| error.to_string())?;
        let findings = list(std::slice::from_ref(result)).bytes;
        Written::read(&report, &findings, &result.id)
    }

    /// From the bytes of the two files.
    pub fn read(report: &[u8], findings: &[u8], rule: &str) -> Result<Written, String> {
        let report: RuleResult = serde_json::from_slice(report).map_err(|e| e.to_string())?;
        Ok(Written {
            outcome: report.outcome,
            // A rule that passes and has findings all the same says that there
            // is nothing.
            findings: match report.outcome {
                Outcome::Fail => listed(findings, rule)?.findings,
                _ => Vec::new(),
            },
        })
    }

    /// The same answer about the same places, in whatever words.
    pub fn is_like(&self, other: &Written) -> bool {
        let about = |one: &Finding| (one.what.clone(), one.row.clone(), one.below);
        let (own, others) = (self.findings.iter(), other.findings.iter());
        self.outcome == other.outcome && own.map(about).eq(others.map(about))
    }

    pub fn names(&self, what: &str, row: Option<&str>) -> bool {
        let mut all = self.findings.iter();
        all.any(|one| one.what == what && one.row.as_deref() == row)
    }

    /// How many entries at and below a place the findings speak of.
    fn below(&self, place: &str) -> u64 {
        let inside = |what: &str| {
            let rest = what.trim_end_matches('/').strip_prefix(place);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let counts = |one: &Finding| match one.what.ends_with('/') {
            // `/opt/x/` is not about the directory itself.
            true => one.below,
            false => one.below + 1,
        };
        let all = self.findings.iter().filter(|one| inside(&one.what));
        all.map(counts).sum()
    }
}

/// Every rule, as the answer has it.
#[derive(Debug, Default)]
pub(super) struct Of(BTreeMap<String, Written>);

impl Of {
    pub fn rules(rules: &[RuleResult]) -> Result<Of, String> {
        let one = |rule: &RuleResult| Ok((rule.id.clone(), Written::of(rule)?));
        rules.iter().map(one).collect::<Result<_, _>>().map(Of)
    }

    pub fn rule(&self, id: &str) -> Option<&Written> {
        self.0.get(id)
    }

    pub fn names(&self, rule: &str, what: &str, row: Option<&str>) -> bool {
        self.rule(rule).is_some_and(|own| own.names(what, row))
    }
}

/// Which of these defects a rule reports in a copy, and did not report before
/// they were there. A finding that stands for a whole directory reports those
/// in it when it stands for that many more than before.
pub(super) fn noticed(plans: &[&Plan], before: Option<&Written>, after: &Written) -> Vec<bool> {
    let nothing = Written {
        outcome: Outcome::Pass,
        findings: Vec::new(),
    };
    let before = before.unwrap_or(&nothing);
    let by_itself: HashSet<(&str, Option<&str>)> = after
        .findings
        .iter()
        .map(|one| (one.what.as_str(), one.row.as_deref()))
        .collect();
    // Places that findings about whole directories are about.
    let whole: HashSet<&str> = after
        .findings
        .iter()
        .filter(|one| one.below > 0)
        .map(|one| one.what.trim_end_matches('/'))
        .collect();
    let above = |plan: &Plan| -> Vec<String> {
        let mut found = Vec::new();
        let mut path = plan.path.as_deref().unwrap_or(b"/");
        while path.len() > 1 {
            path = split(path).0;
            found.push(cut_name(shown(path)).trim_end_matches('/').to_string());
        }
        found
    };
    let in_a_whole_one = |plan: &Plan| {
        let above = above(plan);
        let Some(place) = above.iter().find(|place| whole.contains(place.as_str())) else {
            return false;
        };
        let planted = plans.iter().filter(|other| is_below(other, place));
        let more = after.below(place).saturating_sub(before.below(place));
        more >= planted.count() as u64
    };
    plans
        .iter()
        .map(|plan| {
            let alone = by_itself.contains(&(plan.what.as_str(), plan.row));
            let known = before.names(&plan.what, plan.row);
            (alone && !known) || (!alone && !whole.is_empty() && in_a_whole_one(plan))
        })
        .collect()
}

fn is_below(plan: &Plan, place: &str) -> bool {
    let rest = plan.what.strip_prefix(place);
    rest.is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::super::{at, way};
    use super::*;
    use crate::report::Exam;

    fn result(outcome: Outcome, findings: &[(&str, u64)]) -> RuleResult {
        let one = |(what, below): &(&str, u64)| Finding {
            below: *below,
            ..crate::rules::finding(*what, "Because.")
        };
        serde_json::from_value(serde_json::json!({
            "id": "a-rule", "outcome": outcome, "exam": Exam::NotExamined, "accepted": 0,
            "count": findings.len(),
            "findings": findings.iter().map(one).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn written(findings: &[(&str, u64)]) -> Written {
        Written::of(&result(Outcome::Fail, findings)).unwrap()
    }

    fn plan(path: &str) -> Plan {
        at(path.as_bytes().to_vec(), "", "", Box::new(|_| Ok(())))
    }

    #[test]
    fn only_what_is_new_in_the_answer_counts() {
        let (a, b) = (plan("/etc/a"), way("b", "", Box::new(|_| Ok(()))));
        let plans = [&a, &b];
        let after = written(&[("/etc/a", 0), ("b", 0)]);
        assert_eq!(noticed(&plans, None, &after), [true, true]);
        let before = written(&[("b", 0)]);
        assert_eq!(noticed(&plans, Some(&before), &after), [true, false]);
        assert_eq!(noticed(&plans, None, &before), [false, true]);
        // In memory it is there, and the answer says that nothing is wrong.
        let says_pass = Written::of(&result(Outcome::Pass, &[("b", 0)])).unwrap();
        assert_eq!(noticed(&plans, None, &says_pass), [false, false]);
    }

    /// The list is what is read: a line that is not in it was never found.
    #[test]
    fn a_finding_that_is_lost_before_the_answer_is_not_noticed() {
        let result = result(Outcome::Fail, &[("/etc/a", 0), ("/etc/b", 0)]);
        let report = serde_json::to_vec(&result).unwrap();
        let lines = String::from_utf8(list(&[result]).bytes).unwrap();
        let (first, _) = lines.split_once('\n').unwrap();
        let after = Written::read(&report, first.as_bytes(), "a-rule").unwrap();
        let (a, b) = (plan("/etc/a"), plan("/etc/b"));
        assert_eq!(noticed(&[&a, &b], None, &after), [true, false]);
    }

    #[test]
    fn a_finding_for_a_directory_has_to_stand_for_one_more() {
        let (a, b) = (plan("/opt/x/a"), plan("/opt/x/y/b"));
        let plans = [&a, &b];
        let before = written(&[("/opt/x/", 7)]);
        for (below, seen) in [(9, true), (8, false), (7, false)] {
            let after = written(&[("/opt/x/", below)]);
            assert_eq!(
                noticed(&plans, Some(&before), &after),
                [seen, seen],
                "{below}"
            );
        }
        // Two findings became one.
        let before = written(&[("/opt/x/old", 0)]);
        let after = written(&[("/opt/x/", 3)]);
        assert_eq!(noticed(&plans, Some(&before), &after), [true, true]);
        let after = written(&[("/opt/x/", 2)]);
        assert_eq!(noticed(&plans, Some(&before), &after), [false, false]);
        // Another directory, and one that only begins like it.
        let after = written(&[("/opt/x/y/", 3), ("/opt/x/yb/", 3)]);
        assert_eq!(noticed(&plans, None, &after), [false, true]);
        // The whole system is one finding.
        let (before, after) = (written(&[("/", 100)]), written(&[("/", 102)]));
        assert_eq!(noticed(&plans, Some(&before), &after), [true, true]);
    }
}
