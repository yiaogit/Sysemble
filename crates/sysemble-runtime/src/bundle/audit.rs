//! The look at a system's disk in an export (docs/plan/AU-contract.md, item
//! 18): which rules do not hold and where, which of them say nothing about
//! this system, and what the whole of it does not prove.
//!
//! The page is made from the reader's report in the evidence. Every word of
//! that came from another machine that had a stranger's disk before it, so
//! none gets into the page but through [`code`] and [`escape`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;

use serde_json::Value;
use sysemble_api::{
    audit_severity, is_unproven, worst_finding, AuditCounts, AuditRecord, EvidenceManifest,
    ReportLang, DEFAULT_TARGET_NAME,
};
use sysemble_audit::catalogue::{self, Severity};
use sysemble_audit::job::FINDINGS_FILE;
use sysemble_audit::report::{Exam, Finding, Openscap, Outcome, Report, RuleResult};
use sysemble_verify as bundle;

use super::report::{code, escape, Page};

/// At most this many places of one rule, and this many of OpenSCAP's rules,
/// are shown; all of them are in the report's file.
const PLACES_MAX: usize = 20;
const SCAP_MAX: usize = 50;
/// The longest sentence shown.
const SENTENCE_MAX: usize = 400;

/// One target's disk, as the first execution that read it found it.
struct Look {
    target: String,
    record: AuditRecord,
    /// From which severity on the step fails.
    fail_on: Severity,
    /// `None` when the file in the evidence cannot be read as one.
    report: Option<Report>,
    /// `reader.json`: which machine looked.
    reader: Value,
    /// Where every single finding stands, one a line; the report has only the
    /// first of each rule.
    list: Option<String>,
}

pub(crate) struct Looks(Vec<Look>);

impl Looks {
    pub(super) fn gather(dir: &Path, manifest: &EvidenceManifest) -> Looks {
        let mut looks: Vec<Look> = Vec::new();
        for run in &manifest.runs {
            for step in &run.steps {
                let target = step.target.as_deref().unwrap_or(DEFAULT_TARGET_NAME);
                let Some(record) = step.audit.clone() else {
                    continue;
                };
                if looks.iter().any(|look| look.target == target) {
                    continue;
                }
                let read = |path: &str| std::fs::read(dir.join(path)).ok();
                let above = if manifest.runs.len() > 1 {
                    format!("run-{}/", run.run)
                } else {
                    String::new()
                };
                looks.push(Look {
                    target: target.to_string(),
                    fail_on: serde_json::from_value(step.params["fail_on"].clone())
                        .unwrap_or(sysemble_api::AUDIT_FAIL_ON),
                    report: record
                        .file
                        .as_deref()
                        .and_then(read)
                        .and_then(|bytes| serde_json::from_slice(&bytes).ok()),
                    reader: read(&format!("steps/{above}{}/audit/reader.json", step.index))
                        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                        .unwrap_or(Value::Null),
                    list: Some(format!("steps/{above}{}/audit/{FINDINGS_FILE}", step.index))
                        .filter(|path| dir.join(path).is_file()),
                    record,
                });
            }
        }
        Looks(looks)
    }

    /// The section on the disks; none when none was read.
    pub(super) fn write(&self, page: &mut Page) {
        if self.0.is_empty() {
            return;
        }
        page.heading("audit.title");
        let about = page.word("audit.about");
        page.paragraph(&about);
        for look in &self.0 {
            if self.0.len() > 1 {
                let whose = page.say("step.on", &[("target", code(&look.target))]);
                page.small_heading_html(&whose);
            }
            look.write(page);
        }
        let not = page.word("audit.not");
        page.paragraph(&not);
    }
}

/// What a rule is called, and what happens when it does not hold, in the
/// language of the page. A rule that has no translation is told in English.
fn words_of(lang: ReportLang, id: &str) -> Option<(String, String)> {
    let rule = catalogue::find(id)?;
    let own = |text: [&str; 2]| (text[0].to_string(), text[1].to_string());
    Some(match lang {
        ReportLang::En => own([rule.title.en, rule.why.en]),
        ReportLang::Zh => own([rule.title.zh, rule.why.zh]),
        ReportLang::Es => spanish()
            .get(id)
            .cloned()
            .unwrap_or_else(|| own([rule.title.en, rule.why.en])),
    })
}

/// The catalogue has two languages; the third is beside the page's other
/// words: from a rule to what it is called and why.
pub(super) fn spanish() -> &'static BTreeMap<String, (String, String)> {
    static ALL: OnceLock<BTreeMap<String, (String, String)>> = OnceLock::new();
    ALL.get_or_init(|| serde_json::from_str(include_str!("text/rules.es.json")).unwrap_or_default())
}

fn severity_word(page: &Page, severity: Severity) -> String {
    page.word(&format!("audit.severity.{}", severity.as_str()))
}

/// A sentence of the reader's.
fn sentence(text: &str) -> String {
    let mut shown: String = text.chars().take(SENTENCE_MAX).collect();
    if shown.len() < text.len() {
        shown.push('…');
    }
    escape(&shown)
}

fn quietly(html: &str) -> String {
    format!("<span class=\"quiet\">{html}</span>")
}

/// `text`, or that `more` of them are not shown.
fn and_more(page: &Page, shown: usize, all: usize) -> Option<String> {
    (all > shown).then(|| page.say("audit.more", &[("count", (all - shown).to_string())]))
}

impl Look {
    fn write(&self, page: &mut Page) {
        let record = &self.record;
        let mut rows = Vec::new();
        if let Some(report) = &self.report {
            rows.push(("audit.system", system(page, report)));
            rows.push(("audit.disk", disk(page, report)));
        }
        let declared = match &record.declared {
            Some(declared) => format!(
                "{}<br>{}",
                code(declared),
                page.word("audit.declared.about")
            ),
            None => page.word("audit.declared.none"),
        };
        rows.push(("audit.declared", declared));
        rows.push(("audit.counts", counted(page, &record.counts)));
        let image = &self.reader["image"];
        if let (Some(name), Some(version), Some(sha256)) = (
            image["name"].as_str(),
            image["version"].as_str(),
            image["sha256"].as_str(),
        ) {
            rows.push((
                "audit.reader",
                format!(
                    "{}<br>SHA-256 {}",
                    code(&format!("{name} {version}")),
                    code(sha256)
                ),
            ));
        }
        rows.push((
            "audit.file",
            format!(
                "{}<br>SHA-256 {}",
                code(&format!(
                    "{}/{}",
                    bundle::EVIDENCE_DIR,
                    record.file.as_deref().unwrap_or("?")
                )),
                code(&record.sha256)
            ),
        ));
        if let Some(list) = &self.list {
            rows.push((
                "audit.list",
                code(&format!("{}/{list}", bundle::EVIDENCE_DIR)),
            ));
        }
        if let Some(drawn) = self.report.as_ref().and_then(|report| report.exam.as_ref()) {
            rows.push(("audit.draw", code(&drawn.draw)));
        }
        page.list(&rows);
        let Some(report) = &self.report else {
            let unreadable = page.word("audit.unreadable");
            page.paragraph(&unreadable);
            return;
        };
        self.write_failures(page, report);
        write_passes(page, report);
        write_tables(page, report);
        // One without an answer says itself what it did not notice.
        write_rules(page, report, "audit.missed", |rule| {
            is_unproven(rule) && rule.outcome != Outcome::NotAnswered
        });
        write_rules(page, report, "audit.unanswered", |rule| {
            rule.outcome == Outcome::NotAnswered
        });
        write_rules(page, report, "audit.absent", |rule| {
            rule.outcome == Outcome::NotApplicable
        });
        if let Some(openscap) = &report.openscap {
            write_openscap(page, openscap);
        }
        if !report.limits.is_empty() {
            page.small_heading("audit.limits");
            let lines: String = report
                .limits
                .iter()
                .map(|line| format!("<li>{}</li>\n", sentence(line)))
                .collect();
            page.raw(&format!("<ul>\n{lines}</ul>\n"));
        }
    }

    /// The rules that do not hold, worst first, each with its places.
    fn write_failures(&self, page: &mut Page, report: &Report) {
        page.small_heading("audit.fail");
        let mut failed: Vec<&RuleResult> = report
            .rules
            .iter()
            .filter(|rule| rule.outcome == Outcome::Fail || rule.count > 0)
            .collect();
        if failed.is_empty() {
            let none = page.word("audit.fail.none");
            page.paragraph(&none);
            return;
        }
        failed.sort_by_key(|rule| std::cmp::Reverse(worst_finding(rule)));
        let rows: String = failed
            .iter()
            .map(|rule| {
                format!(
                    "<tr><td>{}</td><td>{}</td></tr>\n",
                    self.rule_cell(page, rule),
                    places(page, rule)
                )
            })
            .collect();
        write_table(page, ["audit.rule", "audit.where"], &rows);
    }

    fn rule_cell(&self, page: &Page, rule: &RuleResult) -> String {
        let mut lines = vec![named(page, rule)];
        if let Some((_, why)) = words_of(page.lang(), &rule.id) {
            lines.push(written(&why));
        }
        let mut said = severity_word(page, audit_severity(&rule.id));
        if worst_finding(rule).is_some_and(|worst| worst < self.fail_on) {
            said.push_str(&format!(" {}", page.word("audit.below")));
        }
        lines.push(quietly(&said));
        if let Some(rule) = catalogue::find(&rule.id) {
            lines.push(quietly(&related(page, rule.references.iter().copied())));
        }
        let said = page.say("audit.exam.said", &[("said", exam(page, rule))]);
        lines.push(quietly(&said));
        lines.join("<br>")
    }
}

/// How many rules came out which way, each of them once.
fn counted(page: &Page, counts: &AuditCounts) -> String {
    let mut said = page.say(
        "audit.counted",
        &[
            ("pass", counts.pass.to_string()),
            ("fail", counts.fail.to_string()),
            ("not_applicable", counts.not_applicable.to_string()),
            ("not_answered", counts.not_answered.to_string()),
        ],
    );
    if counts.unexamined > 0 {
        let unexamined = [("unexamined", counts.unexamined.to_string())];
        said.push(' ');
        said.push_str(&page.say("audit.counted.unexamined", &unexamined));
    }
    said
}

/// What the exam says of a rule: `58 of 59 noticed`. One plant that is
/// noticed only shows that the rule is not blind altogether, so the reader is
/// told how many there were.
fn exam(page: &Page, rule: &RuleResult) -> String {
    if rule.planted > 0 {
        return page.say(
            "audit.exam.counted",
            &[
                ("noticed", rule.noticed.to_string()),
                ("planted", rule.planted.to_string()),
            ],
        );
    }
    page.word(match rule.exam {
        Exam::Noticed => "audit.exam.noticed",
        Exam::Missed => "audit.exam.missed",
        Exam::NotExamined => "audit.exam.not_examined",
    })
}

/// The rules that hold, each with how far that can be believed. One that did
/// not notice every planted defect, or had none, is not among them, whatever
/// it says.
fn write_passes(page: &mut Page, report: &Report) {
    let rows: String = report
        .rules
        .iter()
        .filter(|rule| rule.outcome == Outcome::Pass && !is_unproven(rule))
        .map(|rule| {
            format!(
                "<tr><td>{}</td><td>{}</td></tr>\n",
                named(page, rule),
                exam(page, rule)
            )
        })
        .collect();
    if rows.is_empty() {
        return;
    }
    page.small_heading("audit.pass");
    write_table(page, ["audit.rule", "audit.exam"], &rows);
}

/// `rows` below the words `heads`.
fn write_table(page: &mut Page, heads: [&str; 2], rows: &str) {
    let heads = heads.map(|key| format!("<th>{}</th>", page.word(key)));
    page.raw(&format!(
        "<table>\n<thead><tr>{}</tr></thead>\n<tbody>\n{rows}</tbody>\n</table>\n",
        heads.concat()
    ));
}

/// `No account in the account files has an empty password (no-empty-password)`.
fn named(page: &Page, rule: &RuleResult) -> String {
    match words_of(page.lang(), &rule.id) {
        Some((title, _)) => format!("{} {}", written(&title), quietly(&code(&rule.id))),
        None => code(&rule.id),
    }
}

/// Words of the catalogue, in which `backticks` stand around a name.
fn written(text: &str) -> String {
    let part = |(index, part): (usize, &str)| match index % 2 {
        0 => escape(part),
        _ => code(part),
    };
    text.split('`').enumerate().map(part).collect()
}

fn related<'a>(page: &Page, references: impl Iterator<Item = &'a str>) -> String {
    let list: Vec<String> = references.map(sentence).collect();
    page.say("audit.related", &[("references", list.join("; "))])
}

fn places(page: &Page, rule: &RuleResult) -> String {
    let shown = rule.findings.len().min(PLACES_MAX);
    let mut out: String = rule.findings[..shown]
        .iter()
        .map(|finding| format!("<p>{}</p>", place(page, rule, finding)))
        .collect();
    let all = usize::try_from(rule.count).unwrap_or(usize::MAX);
    if let Some(more) = and_more(page, shown, all) {
        out.push_str(&format!("<p>{more}</p>"));
    }
    out
}

fn place(page: &Page, rule: &RuleResult, finding: &Finding) -> String {
    let mut lines = vec![code(&finding.what), sentence(&finding.why)];
    if let Some(row) = finding.row.as_ref().filter(|row| **row != finding.what) {
        lines.push(quietly(&page.say("audit.row", &[("row", code(row))])));
    }
    let severity = finding.severity;
    if let Some(own) = severity.filter(|own| *own != audit_severity(&rule.id)) {
        let own = [("severity", severity_word(page, own))];
        lines.push(quietly(&page.say("audit.severity.own", &own)));
    }
    if !finding.references.is_empty() {
        let references = finding.references.iter().map(String::as_str);
        lines.push(quietly(&related(page, references)));
    }
    if let Some(because) = &finding.accepted {
        lines.push(page.say("audit.accepted", &[("because", sentence(because))]));
    }
    lines.join("<br>")
}

/// How many requirements of a table do not hold. One of them can be behind
/// several findings, and of findings that are not written out only their
/// number is known.
fn failed_rows(rule: &RuleResult) -> u64 {
    let rows: BTreeSet<&str> = rule
        .findings
        .iter()
        .map(|finding| finding.row.as_deref().unwrap_or(&finding.what))
        .collect();
    let unwritten = rule.count.saturating_sub(rule.findings.len() as u64);
    rows.len() as u64 + unwritten
}

/// A rule that is a table of requirements: how many of them held, did not
/// and had no answer, whatever the rule as a whole came to.
fn write_tables(page: &mut Page, report: &Report) {
    let tables: Vec<&RuleResult> = report
        .rules
        .iter()
        .filter(|rule| !rule.held.is_empty() || !rule.unanswered.is_empty())
        .collect();
    if tables.is_empty() {
        return;
    }
    page.small_heading("audit.table");
    let rows: String = tables
        .iter()
        .map(|rule| {
            let mut said = page.say(
                "audit.table.counted",
                &[
                    ("rule", named(page, rule)),
                    ("held", rule.held.len().to_string()),
                    ("failed", failed_rows(rule).to_string()),
                    ("unanswered", rule.unanswered.len().to_string()),
                ],
            );
            if !rule.unanswered.is_empty() {
                let shown = rule.unanswered.len().min(PLACES_MAX);
                let mut names: Vec<String> = rule.unanswered[..shown]
                    .iter()
                    .map(|one| code(one))
                    .collect();
                names.extend(and_more(page, shown, rule.unanswered.len()));
                said.push_str(&format!(
                    "<br>{}",
                    quietly(&page.say("audit.table.unanswered", &[("names", names.join(", "))]))
                ));
            }
            format!("<li>{said}</li>\n")
        })
        .collect();
    page.raw(&format!("<ul>\n{rows}</ul>\n"));
}

/// The rules that `which` picks, below the heading `key`, with what that
/// means; nothing when there are none.
fn write_rules(page: &mut Page, report: &Report, key: &str, which: impl Fn(&RuleResult) -> bool) {
    let rows: String = report
        .rules
        .iter()
        .filter(|rule| which(rule))
        .map(|rule| {
            let mut said = named(page, rule);
            if rule.exam == Exam::Missed {
                said.push_str(&format!(": {}", exam(page, rule)));
            }
            if let Some(note) = rule.note.as_deref().filter(|note| !note.is_empty()) {
                said.push_str(&format!("<br>{}", quietly(&sentence(note))));
            }
            format!("<li>{said}</li>\n")
        })
        .collect();
    if rows.is_empty() {
        return;
    }
    page.small_heading(key);
    let about = page.word(&format!("{key}.about"));
    page.quiet(&about);
    page.raw(&format!("<ul>\n{rows}</ul>\n"));
}

/// What OpenSCAP found beside the rules: those of its own that failed, by the
/// severity their authors gave them.
fn write_openscap(page: &mut Page, openscap: &Openscap) {
    page.small_heading("audit.openscap");
    let counts = AuditCounts::of_openscap(openscap);
    let said = page.say(
        "audit.openscap.about",
        &[
            ("profile", sentence(&openscap.profile_title)),
            ("content", code(&openscap.content)),
            ("version", code(&openscap.content_version)),
        ],
    );
    page.paragraph(&said);
    let counted = counted(page, &counts);
    page.paragraph(&counted);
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
    if failed.is_empty() {
        return;
    }
    failed.sort_by_key(|rule| rank(&rule.severity));
    let shown = failed.len().min(SCAP_MAX);
    let rows: String = failed[..shown]
        .iter()
        .map(|rule| {
            let severity = match rank(&rule.severity) {
                3 => page.word("audit.severity.unknown"),
                _ => page.word(&format!("audit.severity.{}", rule.severity)),
            };
            let mut said = format!("{}<br>{}", sentence(&rule.title), quietly(&code(&rule.id)));
            if !rule.references.is_empty() {
                let references = rule.references.iter().map(String::as_str);
                said.push_str(&format!("<br>{}", quietly(&related(page, references))));
            }
            format!("<tr><td>{severity}</td><td>{said}</td></tr>\n")
        })
        .collect();
    write_table(page, ["audit.severity", "audit.rule"], &rows);
    if let Some(more) = and_more(page, shown, failed.len()) {
        page.paragraph(&more);
    }
}

fn system(page: &Page, report: &Report) -> String {
    let system = &report.system;
    let name = system
        .pretty_name
        .as_deref()
        .or(system.id.as_deref())
        .map(code)
        .unwrap_or_else(|| page.word("audit.system.nameless"));
    match &system.arch {
        Some(arch) => format!("{name} ({})", code(arch)),
        None => name,
    }
}

fn disk(page: &Page, report: &Report) -> String {
    let disk = &report.disk;
    let root = match disk.root {
        Some(number) => page.say(
            "audit.disk.partition",
            &[
                ("table", code(&disk.table)),
                ("number", number.to_string()),
                ("filesystem", code(&disk.root_filesystem)),
            ],
        ),
        None => page.say(
            "audit.disk.bare",
            &[("filesystem", code(&disk.root_filesystem))],
        ),
    };
    let size = page.say(
        "audit.disk.size",
        &[
            ("files", disk.files.to_string()),
            ("directories", disk.directories.to_string()),
        ],
    );
    format!("{root}<br>{size}")
}

/// The step in plain words.
pub(super) fn step(page: &Page, params: &Value) -> String {
    let mut said = vec![match params["system"].as_str() {
        Some(system) => page.say("step.audit.declared", &[("system", code(system))]),
        None => page.word("step.audit"),
    }];
    let severity = params["fail_on"]
        .as_str()
        .unwrap_or(sysemble_api::AUDIT_FAIL_ON.as_str());
    said.push(page.say(
        "step.audit.fail_on",
        &[("severity", page.word(&format!("audit.severity.{severity}")))],
    ));
    let must_pass: Vec<String> = params["openscap"]["must_pass"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(code)
        .collect();
    if !must_pass.is_empty() {
        said.push(page.say("step.audit.must_pass", &[("rules", must_pass.join(", "))]));
    }
    said.join(" ")
}
