//! A look at a system's disk: what `audit` found, the rules it goes by, and
//! what a check says of its own look.
//!
//! The names in a report are those a stranger gave his files, so every word
//! of it goes through [`plain`] or [`line`].

use std::cmp::Reverse;
use std::collections::BTreeMap;

use serde_json::Value;
use sysemble_api::{
    audit_severity, is_unproven, judge_audit, plain_text as plain, worst_finding, AuditCounts,
    AuditNeeds, AuditOpenRule, AuditRecord, AuditRule, AuditRulesResult, AuditRunResult,
};
use sysemble_audit::catalogue::Severity;
use sysemble_audit::report::{Exam, Finding, Openscap, Outcome, Report, RuleResult};

/// At most this many places of one rule, and this many of OpenSCAP's rules,
/// are written out; what the report has is all in `--json`.
const PLACES_MAX: usize = 20;
/// At most this many rules below the step of a check.
const STEP_MAX: usize = 10;
/// The longest line made of the reader's words.
const LINE_MAX: usize = 300;

/// Whether a job's result is that of `audit.run`: `job.wait` hands back the
/// result without saying what kind of job produced it.
pub(crate) fn is_result(result: &Value) -> bool {
    ["statement", "fail_on", "verdict", "image"]
        .iter()
        .all(|field| result.get(field).is_some_and(Value::is_string))
        && result.get("reader").is_some_and(Value::is_object)
}

pub(crate) fn result_lines(result: &Value) -> Vec<String> {
    match serde_json::from_value::<AuditRunResult>(result.clone()) {
        Ok(said) => told(&said, &word(result, "verdict"), &word(result, "reason")),
        // Of a runtime that says something this command line does not know.
        Err(_) => super::pretty(result),
    }
}

/// `text`, no longer than a person reads.
fn line(text: &str) -> String {
    let text = plain(text);
    if text.chars().count() <= LINE_MAX {
        return text;
    }
    let mut short: String = text.chars().take(LINE_MAX - 1).collect();
    short.push('…');
    short
}

/// A field of the result that is one of a few words.
fn word(result: &Value, field: &str) -> String {
    plain(result[field].as_str().unwrap_or_default())
}

fn told(result: &AuditRunResult, verdict: &str, reason: &str) -> Vec<String> {
    let mut first = format!("audit: {verdict}");
    if !reason.is_empty() {
        first.push_str(&format!(" ({reason})"));
    }
    if let Some(detail) = result.detail.as_deref().filter(|_| !explained(result)) {
        first.push_str(&format!(": {}", plain(detail)));
    }
    let mut lines = vec![first];
    if let Some(report) = &result.report {
        lines.push(format!("disk: {}", disk(report)));
        lines.push(format!("rules: {}", counted(report)));
        lines.extend(wrong(report, result.fail_on));
        lines.extend(accepted(report));
        lines.extend(uncounted(report));
        lines.extend(absent(report));
        if let Some(openscap) = &report.openscap {
            lines.extend(ready_made(openscap));
        }
        lines.extend(section(
            "not looked at",
            report.limits.iter().map(|said| line(said)),
        ));
    }
    lines.push(plain(&result.statement));
    lines
}

/// Whether what is said of the rules is why the verdict is what it is: not
/// without a report, nor when a rule of others was asked to pass.
fn explained(result: &AuditRunResult) -> bool {
    result.report.as_ref().is_some_and(|report| {
        let (outcome, _) = judge_audit(report, result.fail_on, &[]);
        (outcome.verdict, outcome.reason) == (result.verdict, result.reason)
    })
}

fn disk(report: &Report) -> String {
    let (system, disk) = (&report.system, &report.disk);
    let name = system.pretty_name.as_ref().or(system.id.as_ref());
    let mut said = match name {
        Some(name) => line(name),
        None => "a system that does not say its name".to_string(),
    };
    if let Some(arch) = &system.arch {
        said.push_str(&format!(" ({})", line(arch)));
    }
    said.push_str(&format!(": {} on ", line(&disk.root_filesystem)));
    said.push_str(&match disk.root {
        Some(number) => format!("partition {number} ({})", line(&disk.table)),
        None => "the bare disk".to_string(),
    });
    said.push_str(&format!(
        ", {} files in {} directories; ",
        disk.files, disk.directories
    ));
    said.push_str(&match &system.declared {
        Some(declared) => format!("held against the declaration of {}", line(declared)),
        None => "no declaration, so the rules that need one say nothing".to_string(),
    });
    said
}

fn counted(report: &Report) -> String {
    let counts = AuditCounts::of(report);
    let said = tally(&counts);
    match counts.unexamined {
        0 => said,
        _ if is_without_exam(report) => format!("{said}; nothing was examined"),
        some => format!("{said}; {some} of those that pass were not examined"),
    }
}

/// Each rule once.
fn tally(counts: &AuditCounts) -> String {
    format!(
        "{} pass, {} fail, {} not applicable, {} not answered",
        counts.pass, counts.fail, counts.not_applicable, counts.not_answered
    )
}

/// Nobody asked for an exam: then that is one thing to say, not one of each
/// rule.
fn is_without_exam(report: &Report) -> bool {
    report
        .rules
        .iter()
        .all(|rule| rule.exam == Exam::NotExamined)
}

/// `heading` with `items` below it; nothing when there are none.
fn section(heading: &str, items: impl Iterator<Item = String>) -> Vec<String> {
    let mut lines: Vec<String> = items.map(|item| format!("  {item}")).collect();
    if !lines.is_empty() {
        lines.insert(0, format!("{heading}:"));
    }
    lines
}

/// What each rule is called in the language of this command line.
fn titles() -> BTreeMap<String, String> {
    AuditRulesResult::in_language(crate::lang::current())
        .rules
        .into_iter()
        .map(|rule| (rule.id, rule.title))
        .collect()
}

/// `count` things, of which `shown` were written.
fn and_more(shown: usize, count: u64) -> Option<String> {
    let more = count.saturating_sub(shown as u64);
    (more > 0).then(|| format!("  and {more} more; what the report has of them is in --json"))
}

/// The rules with something in them that nobody has accepted, worst first.
fn wrong(report: &Report, fail_on: Severity) -> Vec<String> {
    let titles = titles();
    let mut rules: Vec<(Severity, &RuleResult)> = report
        .rules
        .iter()
        .filter_map(|rule| worst_finding(rule).map(|worst| (worst, rule)))
        .collect();
    rules.sort_by_key(|(worst, _)| Reverse(*worst));
    let mut items = Vec::new();
    for (worst, rule) in rules {
        let mut said = format!("{} {}", worst.as_str(), line(&rule.id));
        if let Some(title) = titles.get(&rule.id) {
            said.push_str(&format!(": {title}"));
        }
        if worst < fail_on {
            said.push_str(&format!(" (below {}: no reason to fail)", fail_on.as_str()));
        }
        items.push(said);
        let shown = rule.findings.len().min(PLACES_MAX);
        for finding in &rule.findings[..shown] {
            items.push(format!("  {}", place(rule, finding)));
        }
        items.extend(and_more(shown, rule.count));
    }
    section("does not hold", items.into_iter())
}

/// `toor: Its user number is 0.`
fn place(rule: &RuleResult, finding: &Finding) -> String {
    let mut said = format!("{}: {}", line(&finding.what), line(&finding.why));
    let own = finding.severity;
    if let Some(own) = own.filter(|own| *own != audit_severity(&rule.id)) {
        said.push_str(&format!(" [{}]", own.as_str()));
    }
    if let Some(because) = &finding.accepted {
        said.push_str(&format!(" (accepted: {})", line(because)));
    }
    said
}

/// What the declaration accepts, of the rules that have nothing else.
fn accepted(report: &Report) -> Vec<String> {
    let items = report
        .rules
        .iter()
        .filter(|rule| rule.count > 0 && worst_finding(rule).is_none())
        .flat_map(|rule| {
            let shown = rule.findings.len().min(PLACES_MAX);
            rule.findings[..shown]
                .iter()
                .map(|finding| format!("{}: {}", line(&rule.id), place(rule, finding)))
                .chain(and_more(shown, rule.count))
        });
    section("accepted in the declaration", items)
}

/// The rules whose word is worth nothing here, or not all of it, and why.
fn uncounted(report: &Report) -> Vec<String> {
    let without_exam = is_without_exam(report);
    let mut items: Vec<String> = Vec::new();
    if without_exam && AuditCounts::of(report).pass > 0 {
        items.push(
            "nothing was examined: that a rule passes only says that it found nothing".to_string(),
        );
    }
    for rule in &report.rules {
        let said = note(rule);
        let mut why = Vec::new();
        if rule.outcome == Outcome::NotAnswered {
            why.push("not answered".to_string());
        }
        if !rule.unanswered.is_empty() {
            why.push(format!(
                "{} of its requirements were not answered",
                rule.unanswered.len()
            ));
        }
        if rule.exam == Exam::Missed {
            let missed = missed(rule.noticed, rule.planted);
            match rule.outcome {
                // The reader says so itself, and where one was.
                Outcome::NotAnswered if said.is_some() => {}
                Outcome::NotAnswered => why.push(missed),
                Outcome::Fail => why.push(format!("{missed}, so there may be more")),
                _ => why.push(format!("{missed}, so its word says nothing")),
            }
        } else if is_unproven(rule) && !without_exam {
            why.push("not examined, so its word says nothing".to_string());
        }
        if !why.is_empty() {
            // Why there is no answer, or where a defect was that it did not see.
            let said = said.map_or(String::new(), |said| format!(" ({said})"));
            items.push(format!("{}: {}{said}", line(&rule.id), why.join("; ")));
        }
    }
    section("does not count", items.into_iter())
}

fn missed(noticed: u32, planted: u32) -> String {
    match planted {
        0 | 1 => "did not notice the defect planted for it".to_string(),
        planted => format!("noticed {noticed} of the {planted} defects planted for it"),
    }
}

fn note(rule: &RuleResult) -> Option<String> {
    rule.note
        .as_deref()
        .filter(|note| !note.is_empty())
        .map(line)
}

fn absent(report: &Report) -> Vec<String> {
    let items = report
        .rules
        .iter()
        .filter(|rule| rule.outcome == Outcome::NotApplicable)
        .map(|rule| match note(rule) {
            Some(note) => format!("{}: {note}", line(&rule.id)),
            None => line(&rule.id),
        });
    section("does not apply, which is no pass", items)
}

/// What OpenSCAP found beside the rules.
fn ready_made(openscap: &Openscap) -> Vec<String> {
    let counts = AuditCounts::of_openscap(openscap);
    let untried = match counts.unexamined {
        0 => String::new(),
        some => format!("; {some} of those that pass were not put to the test"),
    };
    let mut lines = vec![format!(
        "openscap: {}{untried}; profile {} of {} {}",
        tally(&counts),
        line(&openscap.profile),
        line(&openscap.content),
        line(&openscap.content_version)
    )];
    let rank = |severity: &str| match severity {
        "high" => 0,
        "medium" => 1,
        "low" => 2,
        _ => 3,
    };
    let mut failed: Vec<_> = openscap
        .rules
        .iter()
        .filter(|rule| rule.outcome == Outcome::Fail)
        .collect();
    failed.sort_by_key(|rule| rank(&rule.severity));
    let shown = failed.len().min(PLACES_MAX);
    lines.extend(failed[..shown].iter().map(|rule| {
        format!(
            "  {} {}: {}",
            line(&rule.severity),
            line(&rule.id),
            line(&rule.title)
        )
    }));
    lines.extend(and_more(shown, failed.len() as u64));
    lines
}

/// Below the line of an `audit` step: the rules that did not simply hold, as
/// far as the record of the step names them, those that fail first.
pub(super) fn step_lines(step: &Value) -> Vec<String> {
    let Some(Ok(record)) = step
        .get("audit")
        .filter(|record| record.is_object())
        .map(|record| serde_json::from_value::<AuditRecord>(record.clone()))
    else {
        return Vec::new();
    };
    let fails = |rule: &AuditOpenRule| rule.outcome == Outcome::Fail && rule.count > rule.accepted;
    let mut open: Vec<&AuditOpenRule> = record.open.iter().collect();
    open.sort_by_key(|rule| (Reverse(fails(rule)), Reverse(rule.severity)));
    let shown = open.len().min(STEP_MAX);
    let mut lines: Vec<String> = open[..shown]
        .iter()
        .map(|rule| format!("       {}", open_line(rule)))
        .collect();
    if open.len() > shown {
        lines.push(format!("       and {} more rules", open.len() - shown));
    }
    lines
}

/// `one-root-account (high): fails: toor, x, y and 2 more; 1 accepted`.
fn open_line(rule: &AuditOpenRule) -> String {
    let mut said = Vec::new();
    let open = rule.count.saturating_sub(rule.accepted);
    if rule.outcome == Outcome::Fail && (open > 0 || rule.count == 0) {
        let mut places: Vec<String> = rule.first.iter().map(|what| line(what)).collect();
        let more = open.saturating_sub(places.len() as u64);
        if more > 0 {
            places.push(format!("{more} more"));
        }
        said.push(format!("fails: {}", places.join(", ")));
    }
    if rule.accepted > 0 {
        said.push(format!("{} accepted", rule.accepted));
    }
    if rule.outcome == Outcome::NotAnswered {
        said.push("not answered".to_string());
    }
    if rule.exam == Exam::Missed {
        said.push(missed(rule.noticed, rule.planted));
    }
    if said.is_empty() {
        said.push("was not examined".to_string());
    }
    format!(
        "{} ({}): {}",
        line(&rule.id),
        rule.severity.as_str(),
        said.join("; ")
    )
}

/// `audit --rules`: all of them by what they are about, in the language of
/// the one who asks.
pub(super) fn rules(data: &Value) -> Vec<String> {
    let Ok(result) = serde_json::from_value::<AuditRulesResult>(data.clone()) else {
        return super::fallback(data);
    };
    let mut lines = Vec::new();
    let mut group = None;
    for rule in &result.rules {
        if group != Some(&rule.group) {
            lines.push(format!("{}:", rule.group));
            group = Some(&rule.group);
        }
        lines.push(format!("  {}", about(rule)));
        lines.push(format!("    {}", rule.title));
        lines.push(format!("    {}", rule.why));
        for row in &rule.rows {
            let severity = row.severity.as_str();
            lines.push(format!("      {} ({severity}): {}", row.id, row.title));
        }
    }
    lines
}

fn about(rule: &AuditRule) -> String {
    let needs = match rule.needs {
        AuditNeeds::Nothing => "",
        AuditNeeds::Declaration => "; needs the declaration",
        AuditNeeds::Origins => "; needs the declaration's components or a package database",
    };
    format!("{} ({}{needs})", rule.id, rule.severity.as_str())
}

#[cfg(test)]
#[path = "audit_tests.rs"]
mod tests;
