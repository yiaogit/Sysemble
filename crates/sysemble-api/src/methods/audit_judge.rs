//! What a look at a disk means for the one who asked (docs/plan/AU-contract.md,
//! item 13): one function from a report to a verdict.
//!
//! The report is another machine's answer about a disk nobody here has read,
//! so nothing is taken for granted in it: a rule that is not in it was not
//! answered, and a rule nobody here knows counts as one that matters.

use sysemble_audit::catalogue::{self, Severity, RULES};
use sysemble_audit::report::{Exam, Finding, Outcome as Answer, Report, RuleResult};

use super::audit::{AuditCounts, AuditOpenRule};
use super::check::{Outcome, Reason};

/// About as much as a step's record keeps of a detail.
const DETAIL_MAX: usize = 480;

/// Of a rule in the record: this many findings, and this many bytes of each.
const OPEN_FIRST_MAX: usize = 3;
const OPEN_TEXT_MAX: usize = 200;

/// `text` with what could move a cursor or turn the reading direction
/// written out. It came from the disk.
pub fn plain_text(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            let hidden = c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
            let written: Vec<char> = if hidden {
                c.escape_unicode().collect()
            } else {
                vec![c]
            };
            written
        })
        .collect()
}

/// `heading: a; b; and 3 more`, never longer than [`DETAIL_MAX`].
fn told(heading: &str, items: &[String]) -> String {
    let mut text = format!("{heading}: ");
    for (index, item) in items.iter().enumerate() {
        let left = items.len() - index;
        let rest = format!("and {left} more");
        let joint = if index == 0 { "" } else { "; " };
        // Room for the rest, should this be the last one that fits.
        let room = DETAIL_MAX.saturating_sub(joint.len() + "; ".len() + rest.len());
        if text.chars().count() + item.chars().count() <= room {
            text.push_str(joint);
            text.push_str(item);
        } else if index == 0 {
            let short: String = item
                .chars()
                .take(room.saturating_sub(text.chars().count() + 1))
                .collect();
            text.push_str(&short);
            text.push('…');
            if left > 1 {
                text.push_str(&format!("; and {} more", left - 1));
            }
            break;
        } else {
            text.push_str(joint);
            text.push_str(&rest);
            break;
        }
    }
    text
}

/// The severity of a rule. One that is not in the catalogue is of a reader
/// that knows more than this runtime: it counts as one that matters.
pub fn audit_severity(rule: &str) -> Severity {
    catalogue::find(rule).map_or(Severity::Critical, |rule| rule.severity)
}

/// The findings of `rule` that are written out and nobody has accepted, each
/// with how grave it is: as its row says, else as the rule.
fn open_findings(rule: &RuleResult) -> impl Iterator<Item = (Severity, &Finding)> {
    let own = audit_severity(&rule.id);
    rule.findings
        .iter()
        .filter(|finding| finding.accepted.is_none())
        .map(move |finding| (finding.severity.unwrap_or(own), finding))
}

/// How grave the worst finding of `rule` is that nobody has accepted; `None`
/// when there is none. Of those that are counted and not written out nothing
/// is known: they are taken to be as grave as the rule, or as the worst that
/// is written. So is a `fail` that does not say what it found.
pub fn worst_finding(rule: &RuleResult) -> Option<Severity> {
    let written = open_findings(rule).map(|(severity, _)| severity).max();
    let unwritten = rule.open() > open_findings(rule).count() as u64
        || (rule.outcome == Answer::Fail && rule.count == 0);
    match written {
        Some(worst) if unwritten => Some(worst.max(audit_severity(&rule.id))),
        None if unwritten => Some(audit_severity(&rule.id)),
        written => written,
    }
}

/// `one-root-account (high): toor and 2 more`.
fn finding_text(rule: &RuleResult, worst: Severity) -> String {
    let mut text = format!("{} ({})", plain_text(&rule.id), worst.as_str());
    let first = open_findings(rule)
        .find(|(severity, _)| *severity == worst)
        .or_else(|| open_findings(rule).next());
    if let Some((_, first)) = first {
        text.push_str(": ");
        text.push_str(&plain_text(&first.what));
        if rule.open() > 1 {
            text.push_str(&format!(" and {} more", rule.open() - 1));
        }
    }
    text
}

/// Whether nothing shows that a rule would have noticed what is wrong here: it
/// passed over a defect that was planted for it, or it passes and nobody tried
/// it. After an exam the second does not happen, for then it has no answer.
pub fn is_unproven(rule: &RuleResult) -> bool {
    rule.exam == Exam::Missed || (rule.outcome == Answer::Pass && rule.exam == Exam::NotExamined)
}

/// Why a rule of enough severity cannot be relied on, when it cannot. Asked
/// only when it has no open finding: a table that has none and a row without
/// an answer was not answered, whether somebody accepted findings of it or
/// not.
fn unproven(rule: &RuleResult) -> Option<String> {
    let named = format!(
        "{} ({})",
        plain_text(&rule.id),
        audit_severity(&rule.id).as_str()
    );
    let rows = rule.unanswered.len();
    let note = rule.note.as_deref().filter(|note| !note.is_empty());
    if rule.outcome == Answer::NotAnswered || rows > 0 {
        Some(match (note, rows) {
            (Some(note), _) => format!("{named} was not answered ({})", plain_text(note)),
            (None, 0) => format!("{named} was not answered"),
            (None, _) => format!("{named} was not answered in {rows} of its requirements"),
        })
    } else if rule.exam == Exam::Missed {
        let mut said = match rule.planted {
            0 | 1 => format!("{named} did not notice the defect planted for it in a copy"),
            planted => format!(
                "{named} noticed {} of the {planted} defects planted for it in a copy",
                rule.noticed
            ),
        };
        // Where one was that it did not see.
        if let Some(note) = note {
            said.push_str(&format!(" ({})", plain_text(note)));
        }
        Some(said)
    } else if is_unproven(rule) {
        Some(match note {
            Some(note) => format!("{named} was not examined ({})", plain_text(note)),
            None => format!("{named} was not examined"),
        })
    } else {
        None
    }
}

/// `text`, or as much of it as fits into `most` bytes.
fn cut(text: &str, most: usize) -> String {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// The rules of `report` that did not simply pass or not apply, in its
/// order: what somebody who reads only the evidence's manifest should know.
pub(super) fn open_rules(report: &Report) -> Vec<AuditOpenRule> {
    report
        .rules
        .iter()
        .filter(|rule| {
            matches!(rule.outcome, Answer::Fail | Answer::NotAnswered)
                || is_unproven(rule)
                || rule.count > 0
        })
        // No answer makes the manifest larger than an honest one would.
        .take(RULES.len())
        .map(|rule| AuditOpenRule {
            id: cut(&rule.id, OPEN_TEXT_MAX),
            severity: worst_finding(rule).unwrap_or_else(|| audit_severity(&rule.id)),
            outcome: rule.outcome,
            exam: rule.exam,
            planted: rule.planted,
            noticed: rule.noticed,
            count: rule.count,
            accepted: rule.accepted,
            first: open_findings(rule)
                .take(OPEN_FIRST_MAX)
                .map(|(_, finding)| cut(&finding.what, OPEN_TEXT_MAX))
                .collect(),
        })
        .collect()
}

/// The verdict on `report` for somebody whose step says `fail_on` and
/// `must_pass`, and one sentence for people.
///
/// * `fail`: there is a finding of severity `fail_on` or more that is not
///   accepted, or a rule of `must_pass` failed;
/// * else `not_read`: a rule of that severity was not answered, in whole or
///   in part, which takes in that it found nothing and was not examined or
///   missed something; or it does not apply, and missed what was planted for
///   it; or there was no exam; or a rule of `must_pass` gave neither `pass`
///   nor `fail`;
/// * else `pass`.
pub fn judge_audit(report: &Report, fail_on: Severity, must_pass: &[String]) -> (Outcome, String) {
    let evaluated = report.openscap.as_ref().map(|openscap| &openscap.rules);
    let asked = |id: &String| evaluated.and_then(|rules| rules.iter().find(|rule| rule.id == *id));

    // Worst first; within one severity in the order of the report.
    let mut wrong: Vec<(Severity, &RuleResult)> = report
        .rules
        .iter()
        .filter_map(|rule| worst_finding(rule).map(|worst| (worst, rule)))
        .filter(|(worst, _)| *worst >= fail_on)
        .collect();
    wrong.sort_by_key(|(worst, _)| std::cmp::Reverse(*worst));
    let mut failed: Vec<String> = wrong
        .into_iter()
        .map(|(worst, rule)| finding_text(rule, worst))
        .collect();
    failed.extend(
        must_pass
            .iter()
            .filter(|id| asked(id).is_some_and(|rule| rule.outcome == Answer::Fail))
            .map(|id| format!("{id} (must_pass) failed")),
    );
    if !failed.is_empty() {
        return (Outcome::FAIL, told("does not hold", &failed));
    }

    let mut relied_on: Vec<&RuleResult> = report
        .rules
        .iter()
        .filter(|rule| audit_severity(&rule.id) >= fail_on)
        .collect();
    relied_on.sort_by_key(|rule| std::cmp::Reverse(audit_severity(&rule.id)));
    let mut unsure = Vec::new();
    // After a look without an exam that is one thing to say, not twenty.
    if report
        .rules
        .iter()
        .all(|rule| rule.exam == Exam::NotExamined)
    {
        let before = relied_on.len();
        relied_on.retain(|rule| rule.outcome != Answer::Pass || !rule.unanswered.is_empty());
        if relied_on.len() < before {
            unsure.push("no rule was examined".to_string());
        }
    }
    unsure.extend(relied_on.into_iter().filter_map(unproven));
    unsure.extend(
        RULES
            .iter()
            .filter(|rule| {
                rule.severity >= fail_on && !report.rules.iter().any(|one| one.id == rule.id)
            })
            .map(|rule| {
                format!(
                    "{} ({}) is not in the answer",
                    rule.id,
                    rule.severity.as_str()
                )
            }),
    );
    unsure.extend(must_pass.iter().filter_map(|id| {
        let why = match (evaluated, asked(id)) {
            (None, _) => "was not evaluated: OpenSCAP did not run".to_string(),
            (_, None) => "is not in what was evaluated".to_string(),
            (_, Some(rule)) => match (rule.outcome, rule.exam) {
                (_, Exam::Missed) => "did not notice the defect planted for it".to_string(),
                (Answer::Pass, _) => return None,
                (other, _) => format!("is `{}`, which is no pass", other.as_str()),
            },
        };
        Some(format!("{id} (must_pass) {why}"))
    }));
    if !unsure.is_empty() {
        return (
            Outcome::inconclusive(Reason::NotRead),
            told("cannot be relied on", &unsure),
        );
    }

    let counts = AuditCounts::of(report);
    let mut text = format!(
        "{} rules hold, {} do not apply",
        counts.pass, counts.not_applicable
    );
    if counts.fail > 0 {
        text.push_str(&format!(
            ", {} do not hold and are accepted or below `{}`",
            counts.fail,
            fail_on.as_str()
        ));
    }
    if counts.not_answered > 0 {
        text.push_str(&format!(
            ", {} below it were not answered",
            counts.not_answered
        ));
    }
    if !must_pass.is_empty() {
        text.push_str(&format!("; {} of must_pass hold", must_pass.len()));
        // They are the rules of others: for most of them nothing is planted.
        let untried = |id: &&String| asked(id).is_some_and(|rule| rule.exam == Exam::NotExamined);
        match must_pass.iter().filter(untried).count() {
            0 => {}
            count => text.push_str(&format!(
                " ({count} of them not examined: whether they would have noticed is not known)"
            )),
        }
    }
    (Outcome::PASS, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Verdict;
    use serde_json::json;
    use sysemble_audit::report::{Disk, Openscap, ScapResult, System, Took};

    const CRITICAL: &str = "no-empty-password";
    const HIGH: &str = "one-root-account";
    const MEDIUM: &str = "kernel-settings";
    const LOW: &str = "every-owner-exists";

    /// Made from data, as a reader's answer is.
    fn rule(id: &str, outcome: Answer, exam: Exam) -> RuleResult {
        serde_json::from_value(json!({
            "id": id, "outcome": outcome, "exam": exam,
            "count": 0, "findings": [], "accepted": 0,
        }))
        .unwrap()
    }

    /// Every rule of the catalogue passes and noticed its planted defect.
    fn clean() -> Report {
        Report {
            version: sysemble_audit::report::REPORT_VERSION,
            disk: Disk::default(),
            system: System::default(),
            rules: RULES
                .iter()
                .map(|one| rule(one.id, Answer::Pass, Exam::Noticed))
                .collect(),
            openscap: None,
            limits: Vec::new(),
            took_ms: Took::default(),
            exam: None,
        }
    }

    /// A rule, and what is otherwise with it.
    type Change<'a> = (&'a str, fn(&mut RuleResult));

    fn with(changes: &[Change<'_>]) -> Report {
        let mut report = clean();
        for (id, change) in changes {
            change(
                report
                    .rules
                    .iter_mut()
                    .find(|rule| rule.id == *id)
                    .unwrap_or_else(|| panic!("no rule {id}")),
            );
        }
        report
    }

    fn found(rule: &mut RuleResult, what: &[(&str, Option<&str>)]) {
        rule.outcome = Answer::Fail;
        rule.count = what.len() as u64;
        rule.accepted = what
            .iter()
            .filter(|(_, accepted)| accepted.is_some())
            .count() as u64;
        rule.findings = what
            .iter()
            .map(|(what, accepted)| {
                serde_json::from_value(
                    json!({"what": what, "why": "it is there", "accepted": accepted}),
                )
                .unwrap()
            })
            .collect();
    }

    fn scap(rules: &[(&str, Answer, Exam)]) -> Option<Openscap> {
        Some(Openscap {
            program: "oscap".to_string(),
            content: "ssg.xml".to_string(),
            content_sha256: String::new(),
            content_version: "0.1.80".to_string(),
            profile: "general".to_string(),
            profile_title: "General".to_string(),
            written_for: "general".to_string(),
            rules: rules
                .iter()
                .map(|(id, outcome, exam)| ScapResult {
                    id: id.to_string(),
                    title: id.to_string(),
                    severity: "medium".to_string(),
                    outcome: *outcome,
                    exam: *exam,
                    references: Vec::new(),
                })
                .collect(),
        })
    }

    fn verdict(report: &Report, fail_on: Severity, must_pass: &[&str]) -> (Outcome, String) {
        let must_pass: Vec<String> = must_pass.iter().map(|id| id.to_string()).collect();
        let (outcome, detail) = judge_audit(report, fail_on, &must_pass);
        assert!(outcome.is_well_formed());
        assert!(
            detail.chars().count() <= 500,
            "{} characters",
            detail.chars().count()
        );
        (outcome, detail)
    }

    const NOT_READ: Outcome = Outcome::inconclusive(Reason::NotRead);

    #[test]
    fn the_severities_the_tests_rely_on() {
        for (id, severity) in [
            (CRITICAL, Severity::Critical),
            (HIGH, Severity::High),
            (MEDIUM, Severity::Medium),
            (LOW, Severity::Low),
        ] {
            assert_eq!(audit_severity(id), severity, "{id}");
        }
    }

    /// Contract item 13, line by line: what is wrong, how grave it is, and
    /// from where on the step fails.
    #[test]
    fn every_line_of_the_table() {
        let open: fn(&mut RuleResult) = |rule| found(rule, &[("/x", None)]);
        let accepted: fn(&mut RuleResult) = |rule| found(rule, &[("/x", Some("known"))]);
        let partly: fn(&mut RuleResult) =
            |rule| found(rule, &[("/x", Some("known")), ("/y", None)]);
        let unanswered: fn(&mut RuleResult) = |rule| rule.outcome = Answer::NotAnswered;
        let absent: fn(&mut RuleResult) = |rule| {
            rule.outcome = Answer::NotApplicable;
            rule.exam = Exam::NotExamined;
        };
        let missed: fn(&mut RuleResult) = |rule| rule.exam = Exam::Missed;
        let no_pass: fn(&mut RuleResult) =
            |rule| (rule.outcome, rule.exam) = (Answer::NotAnswered, Exam::Missed);
        let absent_and_missed: fn(&mut RuleResult) =
            |rule| (rule.outcome, rule.exam) = (Answer::NotApplicable, Exam::Missed);
        let unexamined: fn(&mut RuleResult) = |rule| rule.exam = Exam::NotExamined;
        let accepted_and_missed: fn(&mut RuleResult) = |rule| {
            found(rule, &[("/x", Some("known"))]);
            rule.exam = Exam::Missed;
        };
        type Case = (&'static str, fn(&mut RuleResult), Severity, Outcome);
        let cases: &[Case] = &[
            // A finding nobody accepted, at, above and below the line.
            (MEDIUM, open, Severity::Medium, Outcome::FAIL),
            (CRITICAL, open, Severity::Medium, Outcome::FAIL),
            (LOW, open, Severity::Medium, Outcome::PASS),
            (LOW, open, Severity::Low, Outcome::FAIL),
            (HIGH, open, Severity::Critical, Outcome::PASS),
            // Accepted: no longer one. Partly accepted: still one.
            (HIGH, accepted, Severity::Medium, Outcome::PASS),
            (HIGH, partly, Severity::Medium, Outcome::FAIL),
            // No answer is no pass, where the rule counts.
            (HIGH, unanswered, Severity::Medium, NOT_READ),
            (LOW, unanswered, Severity::Medium, Outcome::PASS),
            // A pass of a rule that missed its planted defect is none, whether
            // the reader says so itself or not.
            (HIGH, no_pass, Severity::Medium, NOT_READ),
            (LOW, no_pass, Severity::Medium, Outcome::PASS),
            (HIGH, missed, Severity::Medium, NOT_READ),
            (LOW, missed, Severity::Medium, Outcome::PASS),
            (HIGH, accepted_and_missed, Severity::Medium, NOT_READ),
            // It says there is nothing of the kind, and was shown some.
            (HIGH, absent_and_missed, Severity::Medium, NOT_READ),
            // Nor is one of a rule nothing could be planted for.
            (HIGH, unexamined, Severity::Medium, NOT_READ),
            (LOW, unexamined, Severity::Medium, Outcome::PASS),
            // Nothing the rule is about does not hinder.
            (HIGH, absent, Severity::Medium, Outcome::PASS),
        ];
        for (index, (id, change, fail_on, expected)) in cases.iter().enumerate() {
            let (outcome, detail) = verdict(&with(&[(id, *change)]), *fail_on, &[]);
            assert_eq!(outcome, *expected, "case {index}, {id}: {detail}");
            if outcome != Outcome::PASS {
                assert!(detail.contains(id), "case {index}: {detail}");
            }
        }
        assert_eq!(verdict(&clean(), Severity::Low, &[]).0, Outcome::PASS);
    }

    #[test]
    fn a_failure_goes_before_what_is_unsure() {
        let report = with(&[
            (CRITICAL, |rule| rule.exam = Exam::Missed),
            (MEDIUM, |rule| found(rule, &[("CONFIG_X", None)])),
        ]);
        let (outcome, detail) = verdict(&report, Severity::Medium, &[]);
        assert_eq!(outcome, Outcome::FAIL);
        assert!(!detail.contains(CRITICAL), "{detail}");
        // And one that has findings and could not look at everything failed.
        let report = with(&[(HIGH, |rule| {
            found(rule, &[("toor", None)]);
            rule.outcome = Answer::NotAnswered;
        })]);
        assert_eq!(verdict(&report, Severity::Medium, &[]).0, Outcome::FAIL);
    }

    #[test]
    fn a_rule_that_is_not_in_the_answer_was_not_answered() {
        let mut report = clean();
        report.rules.retain(|rule| rule.id != HIGH);
        let (outcome, detail) = verdict(&report, Severity::Medium, &[]);
        assert_eq!(outcome, NOT_READ);
        assert!(
            detail.contains("one-root-account (high) is not in the answer"),
            "{detail}"
        );
        report.rules.clear();
        assert_eq!(verdict(&report, Severity::Critical, &[]).0, NOT_READ);
        // One this runtime does not know matters, whatever the line is.
        let mut report = clean();
        report
            .rules
            .push(rule("from-the-future", Answer::Pass, Exam::Noticed));
        assert_eq!(verdict(&report, Severity::Critical, &[]).0, Outcome::PASS);
        report.rules.last_mut().unwrap().outcome = Answer::Fail;
        assert_eq!(verdict(&report, Severity::Critical, &[]).0, Outcome::FAIL);
        report.rules.last_mut().unwrap().outcome = Answer::NotAnswered;
        assert_eq!(verdict(&report, Severity::Critical, &[]).0, NOT_READ);
    }

    #[test]
    fn must_pass_takes_a_pass_and_nothing_else() {
        for (outcome, exam, expected, words) in [
            (
                Answer::Pass,
                Exam::Noticed,
                Outcome::PASS,
                "1 of must_pass hold",
            ),
            (
                Answer::Pass,
                Exam::NotExamined,
                Outcome::PASS,
                "1 of must_pass hold (1 of them not examined: whether they would have noticed is not known)",
            ),
            (Answer::Pass, Exam::Missed, NOT_READ, "did not notice"),
            (
                Answer::NotAnswered,
                Exam::Missed,
                NOT_READ,
                "did not notice",
            ),
            (
                Answer::Fail,
                Exam::Noticed,
                Outcome::FAIL,
                "(must_pass) failed",
            ),
            (
                Answer::Fail,
                Exam::Missed,
                Outcome::FAIL,
                "(must_pass) failed",
            ),
            (
                Answer::NotApplicable,
                Exam::NotExamined,
                NOT_READ,
                "`not_applicable`, which is no pass",
            ),
            (
                Answer::NotAnswered,
                Exam::NotExamined,
                NOT_READ,
                "`not_answered`, which is no pass",
            ),
        ] {
            let mut report = clean();
            report.openscap = scap(&[
                ("wanted", outcome, exam),
                ("other", Answer::Fail, Exam::Noticed),
            ]);
            let (got, detail) = verdict(&report, Severity::Medium, &["wanted"]);
            assert_eq!(got, expected, "{outcome:?} {exam:?}: {detail}");
            assert!(detail.contains(words), "{outcome:?} {exam:?}: {detail}");
            // Not asked for: recorded, and of no consequence.
            assert_eq!(verdict(&report, Severity::Low, &[]).0, Outcome::PASS);
        }
        let mut report = clean();
        let (outcome, detail) = verdict(&report, Severity::Medium, &["wanted"]);
        assert_eq!(outcome, NOT_READ);
        assert!(detail.contains("OpenSCAP did not run"), "{detail}");
        report.openscap = scap(&[("other", Answer::Pass, Exam::Noticed)]);
        let (outcome, detail) = verdict(&report, Severity::Medium, &["wanted"]);
        assert_eq!(outcome, NOT_READ);
        assert!(detail.contains("is not in what was evaluated"), "{detail}");
        // One of several is enough to fail.
        report.openscap = scap(&[
            ("a", Answer::NotAnswered, Exam::NotExamined),
            ("b", Answer::Fail, Exam::Noticed),
        ]);
        assert_eq!(
            verdict(&report, Severity::Medium, &["a", "b"]).0,
            Outcome::FAIL
        );
        // What was tried does not say it.
        report.openscap = scap(&[("a", Answer::Pass, Exam::Noticed)]);
        let (_, detail) = verdict(&report, Severity::Medium, &["a"]);
        assert!(detail.ends_with("1 of must_pass hold"), "{detail}");
    }

    #[test]
    fn the_sentence_names_the_worst_first_and_stays_short() {
        let report = with(&[
            (MEDIUM, |rule| found(rule, &[("CONFIG_X", None)])),
            (LOW, |rule| found(rule, &[("/low", None)])),
            (CRITICAL, |rule| {
                found(
                    rule,
                    &[("root", Some("known")), ("guest", None), ("web", None)],
                )
            }),
        ]);
        let (_, detail) = verdict(&report, Severity::Medium, &[]);
        assert_eq!(
            detail,
            "does not hold: no-empty-password (critical): guest and 1 more; kernel-settings (medium): CONFIG_X"
        );
        // Long names, and more of them than there is room for.
        let mut report = clean();
        for rule in &mut report.rules {
            found(rule, &[("x", None)]);
            rule.findings[0].what = format!("/{}", "long".repeat(40));
        }
        let (_, detail) = verdict(&report, Severity::Low, &[]);
        assert!(detail.contains("; and "), "{detail}");
        assert!(detail.ends_with(" more"), "{detail}");
        for rule in &mut report.rules {
            rule.findings[0].what = "x".repeat(2000);
        }
        let (_, detail) = verdict(&report, Severity::Low, &[]);
        assert!(detail.contains('…'), "{detail}");
    }

    #[test]
    fn what_a_disk_says_cannot_move_a_cursor() {
        let report = with(&[(HIGH, |rule| found(rule, &[("a\u{1b}[2J\n\u{202e}b", None)]))]);
        let (outcome, detail) = verdict(&report, Severity::Medium, &[]);
        assert_eq!(outcome.verdict, Verdict::Fail);
        assert!(detail.ends_with("a\\u{1b}[2J\\u{a}\\u{202e}b"), "{detail}");
    }

    #[test]
    fn a_pass_says_what_it_does_not_cover() {
        let report = with(&[
            (HIGH, |rule| rule.outcome = Answer::NotApplicable),
            (LOW, |rule| found(rule, &[("/low", None)])),
        ]);
        let (outcome, detail) = verdict(&report, Severity::Medium, &[]);
        assert_eq!(outcome, Outcome::PASS);
        assert_eq!(
            detail,
            format!(
                "{} rules hold, 1 do not apply, 1 do not hold and are accepted or below `medium`",
                RULES.len() - 2
            )
        );
    }

    /// Contract item 13 speaks of findings: a row of a table may be graver
    /// than the rule it is in, or less grave.
    #[test]
    fn a_finding_counts_by_its_own_severity() {
        let with_rows = |rows: &[(&str, Severity, bool)]| {
            let mut report = clean();
            let rule = report.rules.iter_mut().find(|rule| rule.id == MEDIUM);
            let rule = rule.unwrap();
            let rows_of: Vec<(&str, Option<&str>)> = rows
                .iter()
                .map(|(what, _, accepted)| (*what, accepted.then_some("known")))
                .collect();
            found(rule, &rows_of);
            for (finding, (_, severity, _)) in rule.findings.iter_mut().zip(rows) {
                finding.severity = Some(*severity);
            }
            report
        };
        let (low, high) = (Severity::Low, Severity::High);
        for (rows, fail_on, expected) in [
            (vec![("a", low, false)], Severity::Medium, Outcome::PASS),
            (vec![("a", high, false)], Severity::High, Outcome::FAIL),
            (vec![("a", high, true)], Severity::High, Outcome::PASS),
            (
                vec![("a", high, true), ("b", low, false)],
                Severity::Medium,
                Outcome::PASS,
            ),
        ] {
            let report = with_rows(&rows);
            let (outcome, detail) = verdict(&report, fail_on, &[]);
            assert_eq!(outcome, expected, "{rows:?}: {detail}");
        }
        let report = with_rows(&[("a", low, false), ("b", high, false)]);
        let (_, detail) = verdict(&report, Severity::Medium, &[]);
        assert_eq!(
            detail,
            "does not hold: kernel-settings (high): b and 1 more"
        );
        // Of those that are counted and not written out, the worst is
        // assumed that the rule or a written one says.
        let mut report = with_rows(&[("a", low, false)]);
        let rule = report.rules.iter_mut().find(|rule| rule.id == MEDIUM);
        rule.unwrap().count = 70;
        assert_eq!(
            verdict(&report, Severity::Medium, &[]).0,
            Outcome::FAIL,
            "the rule is medium"
        );
        assert_eq!(verdict(&report, Severity::High, &[]).0, Outcome::PASS);
    }

    #[test]
    fn a_rule_that_missed_one_of_many_says_how_many_and_where() {
        // It found nothing: the reader says that this is no answer, and why.
        let report = with(&[(HIGH, |rule| {
            (rule.outcome, rule.exam) = (Answer::NotAnswered, Exam::Missed);
            (rule.planted, rule.noticed) = (59, 58);
            rule.note = Some("Nothing was found, but it did not notice `/opt/x`.".to_string());
        })]);
        let (outcome, detail) = verdict(&report, Severity::Medium, &[]);
        assert_eq!(outcome, NOT_READ);
        assert_eq!(
            detail,
            "cannot be relied on: one-root-account (high) was not answered (Nothing was found, but it did not notice `/opt/x`.)"
        );
        // It says that there is nothing it is about.
        let report = with(&[(HIGH, |rule| {
            (rule.outcome, rule.exam) = (Answer::NotApplicable, Exam::Missed);
            (rule.planted, rule.noticed) = (59, 58);
            rule.note = Some("Not seen: /opt/x.".to_string());
        })]);
        let (outcome, detail) = verdict(&report, Severity::Medium, &[]);
        assert_eq!(outcome, NOT_READ);
        assert_eq!(
            detail,
            "cannot be relied on: one-root-account (high) noticed 58 of the 59 defects planted for it in a copy (Not seen: /opt/x.)"
        );
    }

    /// Every rule stands in one place only, and a pass that is none stands with
    /// those without an answer.
    #[test]
    fn each_rule_is_counted_once() {
        let mut report = with(&[
            (CRITICAL, |rule| found(rule, &[("a", None)])),
            (HIGH, |rule| {
                (rule.outcome, rule.exam) = (Answer::NotAnswered, Exam::Missed)
            }),
            (MEDIUM, |rule| rule.exam = Exam::Missed),
            (LOW, |rule| {
                (rule.outcome, rule.exam) = (Answer::NotApplicable, Exam::Missed)
            }),
        ]);
        let all = report.rules.len() as u32;
        let counts = AuditCounts::of(&report);
        let expected = AuditCounts {
            pass: all - 4,
            fail: 1,
            not_applicable: 1,
            not_answered: 2,
            unexamined: 0,
        };
        assert_eq!(counts, expected);
        // Without an exam what was found stands, and none of it was tried.
        for rule in &mut report.rules {
            (rule.outcome, rule.exam) = (Answer::Pass, Exam::NotExamined);
        }
        let counts = AuditCounts::of(&report);
        assert_eq!((counts.pass, counts.unexamined), (all, all));
        assert_eq!(counts.not_answered, 0);
    }

    #[test]
    fn a_look_without_an_exam_proves_nothing_and_says_it_once() {
        let mut report = clean();
        for rule in &mut report.rules {
            rule.exam = Exam::NotExamined;
        }
        let (outcome, detail) = verdict(&report, Severity::Medium, &[]);
        assert_eq!(outcome, NOT_READ);
        assert_eq!(detail, "cannot be relied on: no rule was examined");
        // What it found, it found all the same.
        found(&mut report.rules[0], &[("x", None)]);
        assert_eq!(verdict(&report, Severity::Low, &[]).0, Outcome::FAIL);
        report.rules.clear();
        let (_, detail) = verdict(&report, Severity::Medium, &[]);
        assert!(!detail.contains("no rule was examined"), "{detail}");
    }

    #[test]
    fn a_table_with_a_row_nobody_could_answer_is_not_answered() {
        let rows = |rule: &mut RuleResult| {
            rule.held = vec!["CONFIG_A".to_string()];
            rule.unanswered = vec!["CONFIG_B".to_string(), "CONFIG_C".to_string()];
        };
        let mut report = clean();
        let at = report
            .rules
            .iter()
            .position(|rule| rule.id == MEDIUM)
            .unwrap();
        rows(&mut report.rules[at]);
        report.rules[at].outcome = Answer::NotAnswered;
        let (outcome, detail) = verdict(&report, Severity::Medium, &[]);
        assert_eq!(outcome, NOT_READ);
        assert!(detail.contains("in 2 of its requirements"), "{detail}");
        // Accepting what was found does not answer the rest.
        found(&mut report.rules[at], &[("CONFIG_D", Some("known"))]);
        assert_eq!(verdict(&report, Severity::Medium, &[]).0, NOT_READ);
        found(&mut report.rules[at], &[("CONFIG_D", None)]);
        assert_eq!(verdict(&report, Severity::Medium, &[]).0, Outcome::FAIL);
        assert_eq!(verdict(&report, Severity::High, &[]).0, Outcome::PASS);
    }

    #[test]
    fn the_record_names_every_rule_that_did_not_simply_hold() {
        assert_eq!(open_rules(&clean()), []);
        let mut report = with(&[
            (CRITICAL, |rule| {
                found(
                    rule,
                    &[
                        ("root", Some("known")),
                        ("a", None),
                        ("b", None),
                        ("c", None),
                        ("d", None),
                    ],
                )
            }),
            (HIGH, |rule| {
                (rule.outcome, rule.exam) = (Answer::NotAnswered, Exam::Missed);
                (rule.planted, rule.noticed) = (59, 58);
            }),
            (MEDIUM, |rule| rule.outcome = Answer::NotAnswered),
            (LOW, |rule| rule.outcome = Answer::NotApplicable),
        ]);
        let open = open_rules(&report);
        let of = |id: &str| open.iter().find(|rule| rule.id == id);
        assert_eq!(open.len(), 3);
        assert_eq!(
            serde_json::to_value(of(CRITICAL)).unwrap(),
            json!({
                "id": CRITICAL, "severity": "critical", "outcome": "fail", "exam": "noticed",
                "planted": 0, "noticed": 0, "count": 5, "accepted": 1, "first": ["a", "b", "c"],
            })
        );
        assert_eq!(
            serde_json::to_value(of(HIGH)).unwrap(),
            json!({
                "id": HIGH, "severity": "high", "outcome": "not_answered", "exam": "missed",
                "planted": 59, "noticed": 58, "count": 0, "accepted": 0, "first": [],
            })
        );
        assert_eq!(of(MEDIUM).unwrap().outcome, Answer::NotAnswered);
        assert_eq!(of(LOW), None);
        // In the order of the report, which is the catalogue's.
        let order = |id: &str| RULES.iter().position(|rule| rule.id == id);
        assert!(open
            .windows(2)
            .all(|two| order(&two[0].id) < order(&two[1].id)));

        // Accepted altogether: still there, with its numbers. And no word of
        // the disk's makes the record large.
        for rule in &mut report.rules {
            found(rule, &[("é".repeat(300).as_str(), Some("known"))]);
        }
        let open = open_rules(&report);
        assert_eq!(open.len(), RULES.len());
        assert!(open
            .iter()
            .all(|rule| rule.first.is_empty() && rule.accepted == 1));
        for rule in &mut report.rules {
            found(rule, &[(format!("x{}", "é".repeat(300)).as_str(), None)]);
        }
        let more = report.rules[0].clone();
        report.rules.push(more);
        let open = open_rules(&report);
        assert_eq!(open.len(), RULES.len());
        assert_eq!(open[0].first[0].len(), 199);
        assert!(open[0].first[0].ends_with('é'));
    }
}
