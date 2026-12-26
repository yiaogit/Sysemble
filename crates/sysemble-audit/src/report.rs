//! What a look at a disk found.
//!
//! The reader writes it, the runtime judges by it and keeps it as evidence.
//! Texts are English here; the runtime and the exported report put the rules'
//! titles in the reader's language from the [`catalogue`](crate::catalogue).

use std::cmp::Reverse;

use serde::{Deserialize, Serialize};

use crate::catalogue::Severity;

pub const REPORT_VERSION: u32 = 1;

/// The result of one look.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub version: u32,
    pub disk: Disk,
    pub system: System,
    /// Every rule of the catalogue, in its order.
    pub rules: Vec<RuleResult>,
    /// `null` when OpenSCAP was not asked for or could not be used here; then
    /// `limits` says why.
    pub openscap: Option<Openscap>,
    /// What was not looked at, or only in part.
    pub limits: Vec<String>,
    pub took_ms: Took,
    /// What the places for the exam were drawn from; `null` without an exam.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exam: Option<Drawn>,
}

/// What decides where defects are planted for the exam: whoever has the disk
/// and the program can work out the same places again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Drawn {
    /// SHA-256 of the names of everything on the disk: all paths in the order
    /// of their bytes, each with a zero byte behind it, without what is in
    /// `/proc`, `/sys` and `/dev`.
    pub names: String,
    /// SHA-256 of the program that has the rules: another one draws others.
    pub program: String,
    /// The number somebody named for this look, or `0` when nobody did.
    pub draw: String,
    /// How many directories the exam found on the disk, by a list of its own.
    /// Where the rules saw another number, none that speaks of each file has
    /// an answer.
    pub directories: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Disk {
    /// `gpt`, `mbr`, or `none` for a file system on the bare disk.
    pub table: String,
    pub partitions: Vec<Partition>,
    /// The number of the partition the root file system is on; `null` without
    /// a partition table.
    pub root: Option<u32>,
    pub root_filesystem: String,
    /// The part of a btrfs that was taken for the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_subvolume: Option<String>,
    /// What was looked at below the root, other mounted partitions included.
    pub files: u64,
    pub directories: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Partition {
    pub number: u32,
    pub bytes: u64,
    /// As the kernel calls it; `null` when it is none this machine can read.
    pub filesystem: Option<String>,
    pub label: Option<String>,
    /// Where the system's own fstab puts it and where it was mounted for the
    /// look.
    pub mounted_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct System {
    /// `ID`, `VERSION_ID` and `PRETTY_NAME` of its os-release.
    pub id: Option<String>,
    pub version_id: Option<String>,
    pub pretty_name: Option<String>,
    /// The name and version in the declaration, when there was one.
    pub declared: Option<String>,
    /// The package database it has: `dpkg`, `rpm`, `apk`, `pacman`.
    pub packages: Option<Packages>,
    /// The architecture of most of its programs.
    pub arch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Packages {
    pub manager: String,
    pub installed: u32,
}

/// What came of a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    Fail,
    /// The system has nothing the rule is about, or the rule needs a
    /// declaration and there is none. `note` says which.
    NotApplicable,
    /// The rule could not be answered. Never a pass.
    NotAnswered,
}

/// Whether the rule noticed the defects that were planted for it in a copy of
/// this very system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Exam {
    /// All of them: a pass of it means something here.
    Noticed,
    /// Not all: that it found nothing is no pass then, but no answer. `note`
    /// says where one was that it did not see.
    Missed,
    /// There was no defect to plant for it here, or no exam at all. After an
    /// exam such a rule does not pass either.
    NotExamined,
}

fn is_zero(number: &u32) -> bool {
    *number == 0
}

fn is_none(number: &u64) -> bool {
    *number == 0
}

/// The findings that are written out: all of them, or of too many the gravest
/// that nobody has accepted.
fn written(all: &[Finding]) -> Vec<&Finding> {
    let mut first: Vec<&Finding> = all.iter().collect();
    if first.len() > crate::FINDINGS_MAX {
        gravest_first(&mut first);
        first.truncate(crate::FINDINGS_MAX);
    }
    first
}

/// Those that nobody has accepted, the gravest first. One that does not say
/// how grave it is is as grave as its rule, and none is graver.
fn gravest_first(findings: &mut [&Finding]) {
    let grave = |one: &Finding| one.severity.unwrap_or(Severity::Critical);
    findings.sort_by_key(|one| (one.accepted.is_some(), Reverse(grave(one))));
}

fn those_written<S: serde::Serializer>(all: &[Finding], to: S) -> Result<S::Ok, S::Error> {
    written(all).serialize(to)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RuleResult {
    pub id: String,
    pub outcome: Outcome,
    /// All of them, also those not written out and those accepted.
    pub count: u64,
    /// All of them here; at most [`FINDINGS_MAX`](crate::FINDINGS_MAX) are
    /// written out. The others are in [`list`].
    #[serde(serialize_with = "those_written")]
    pub findings: Vec<Finding>,
    /// How many of `count` the declaration accepts. A rule all of whose
    /// findings are accepted is still `fail`: the judgement leaves it out.
    pub accepted: u64,
    pub exam: Exam,
    /// How many defects of its kind were planted together in one copy, in which
    /// there were none of another rule, and how many of them it noticed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub planted: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub noticed: u32,
    /// The same of those that were each alone in a copy: together some hold up
    /// what the rule goes by.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub planted_alone: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub noticed_alone: u32,
    /// The shapes they had, in words. What has another shape was not examined.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shapes: Vec<String>,
    /// How many directories they were drawn from, for a rule that goes through
    /// all files. With fewer than 59 there was one alone in each of them.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub places: u32,
    /// How many things it went through. A rule that is a table has none: there
    /// the rows say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looked_at: Option<LookedAt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// For a rule that is a table: the rows that were looked at and are as
    /// wanted. A row that is neither here nor in `unanswered` nor named by a
    /// finding does not apply to this system.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<String>,
    /// The rows that could not be answered. With one of them and no finding
    /// the rule is `not_answered`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unanswered: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Finding {
    /// What it is about: a path, an account, a kernel setting. What
    /// `accept[].what` of a declaration is compared with.
    pub what: String,
    /// One sentence, for the person who has to put it right.
    pub why: String,
    /// The reason written in the declaration, when it accepts this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted: Option<String>,
    /// For a rule that is a table: the row it belongs to, called as in
    /// [`requirements`](crate::requirements).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    /// How much is at stake with this one, when its row says something else
    /// than the rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    /// Published requirements its row has to do with; the rule's are in the
    /// catalogue.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
    /// How many entries below it this one stands for as well: a whole directory
    /// with the same thing wrong is one finding.
    #[serde(default, skip_serializing_if = "is_none")]
    pub below: u64,
}

/// The rules of others, evaluated by OpenSCAP on the same mounted disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Openscap {
    /// `oscap --version`, its first line.
    pub program: String,
    /// The data stream's file name and SHA-256, and the version of its source.
    pub content: String,
    pub content_sha256: String,
    pub content_version: String,
    pub profile: String,
    pub profile_title: String,
    /// `distribution`: written for this one; `general`: the rules of the same
    /// source that hold for any Linux system.
    pub written_for: String,
    pub rules: Vec<ScapResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ScapResult {
    /// Without the prefix every one of them has.
    pub id: String,
    pub title: String,
    /// `low`, `medium`, `high` or `unknown`, as its author wrote.
    pub severity: String,
    pub outcome: Outcome,
    pub exam: Exam,
    /// Published requirements it has to do with: `NIST SP 800-53: IA-5(h)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Took {
    /// From the start of the program to the disk being mounted.
    pub mount: u64,
    pub rules: u64,
    /// Planting, and running the rules again.
    pub exam: u64,
    /// OpenSCAP, both times.
    pub openscap: u64,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Pass => "pass",
            Outcome::Fail => "fail",
            Outcome::NotApplicable => "not_applicable",
            Outcome::NotAnswered => "not_answered",
        }
    }
}

/// So many files, programs, accounts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LookedAt {
    pub count: u64,
    /// What they are, in one word or a few: `files`.
    pub of: String,
}

impl RuleResult {
    /// What a rule says that found nothing and was not examined yet.
    pub fn unexamined(id: &str, outcome: Outcome) -> RuleResult {
        RuleResult {
            id: id.to_string(),
            outcome,
            count: 0,
            findings: Vec::new(),
            accepted: 0,
            exam: Exam::NotExamined,
            planted: 0,
            noticed: 0,
            planted_alone: 0,
            noticed_alone: 0,
            shapes: Vec::new(),
            places: 0,
            looked_at: None,
            note: None,
            held: Vec::new(),
            unanswered: Vec::new(),
        }
    }

    /// The findings as the report has them.
    pub fn written(&self) -> Vec<&Finding> {
        written(&self.findings)
    }

    /// Findings that nobody has accepted.
    pub fn open(&self) -> u64 {
        self.count.saturating_sub(self.accepted)
    }

    /// A pass that counts: the rule was answered and noticed its own planted
    /// defect here.
    pub fn proven(&self) -> bool {
        self.outcome == Outcome::Pass && self.exam == Exam::Noticed
    }

    /// A pass that nobody has tried, as there are only in a look without an
    /// exam.
    pub fn untried(&self) -> bool {
        self.outcome == Outcome::Pass && self.exam == Exam::NotExamined
    }
}

/// Room for the list of all findings: the answer has to hold it beside the
/// report and what OpenSCAP wrote.
pub const LIST_MAX: usize = 4 * 1024 * 1024;

/// All findings of some results, as the answer has them in `findings.jsonl`:
/// one a line, each with its rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct List {
    pub bytes: Vec<u8>,
    /// For each rule that found more than there was room for, a sentence.
    pub limits: Vec<String>,
}

#[derive(Serialize)]
struct Line<'a> {
    rule: &'a str,
    #[serde(flatten)]
    finding: &'a Finding,
}

/// Behind the last line of a rule: how many more there are.
#[derive(Serialize)]
struct Cut<'a> {
    rule: &'a str,
    not_listed: u64,
}

fn line(what: &impl Serialize) -> Vec<u8> {
    let mut line = serde_json::to_vec(what).unwrap_or_default();
    line.push(b'\n');
    line
}

/// Write down every finding. Where there are too many each rule gets its share
/// of the room, and what one does not need goes to the others.
pub fn list(rules: &[RuleResult]) -> List {
    list_in(rules, LIST_MAX)
}

fn list_in(rules: &[RuleResult], room: usize) -> List {
    let mut lines: Vec<Vec<Vec<u8>>> = Vec::new();
    for rule in rules {
        let mut findings: Vec<&Finding> = rule.findings.iter().collect();
        let mut of_it = lines_of(&rule.id, &findings, room);
        if of_it.len() < findings.len() {
            gravest_first(&mut findings);
            of_it = lines_of(&rule.id, &findings, room);
        }
        lines.push(of_it);
    }
    let bytes = |lines: &Vec<Vec<u8>>| lines.iter().map(Vec::len).sum::<usize>();
    let mut order: Vec<usize> = (0..rules.len()).collect();
    order.sort_by_key(|index| bytes(&lines[*index]));
    let mut left = room;
    let mut shares = vec![0; rules.len()];
    for (done, index) in order.iter().enumerate() {
        shares[*index] = bytes(&lines[*index]).min(left / (rules.len() - done));
        left -= shares[*index];
    }
    let mut list = List::default();
    for ((rule, lines), share) in rules.iter().zip(lines).zip(shares) {
        let end = list.bytes.len() + share;
        let mut listed = 0;
        for line in lines {
            if list.bytes.len() + line.len() > end {
                break;
            }
            list.bytes.extend(line);
            listed += 1;
        }
        if listed < rule.count {
            let not_listed = rule.count - listed;
            list.bytes.extend(line(&Cut {
                rule: &rule.id,
                not_listed,
            }));
            list.limits.push(format!(
                "The list of findings has room for {listed} of the {} of `{}`; the gravest are in it.",
                rule.count, rule.id
            ));
        }
    }
    list
}

/// The lines of one rule, no more than fit into the whole room.
fn lines_of(rule: &str, findings: &[&Finding], room: usize) -> Vec<Vec<u8>> {
    let mut bytes = 0;
    let lines = findings.iter().map(|finding| line(&Line { rule, finding }));
    lines
        .take_while(|line| {
            bytes += line.len();
            bytes <= room
        })
        .collect()
}

/// What stands in a [`List`] about one rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listed {
    pub findings: Vec<Finding>,
    /// How many more it found than are listed.
    pub not_listed: u64,
}

/// Read the lines of `rule` out of a list.
pub fn listed(bytes: &[u8], rule: &str) -> Result<Listed, String> {
    let mut found = Listed::default();
    for line in bytes.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
        let odd = |error: serde_json::Error| format!("a line of the list is odd: {error}");
        let mut line: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(line).map_err(odd)?;
        if line.remove("rule").as_ref().and_then(|own| own.as_str()) != Some(rule) {
            continue;
        }
        match line.get("not_listed").and_then(serde_json::Value::as_u64) {
            Some(more) => found.not_listed += more,
            None => {
                let finding = serde_json::from_value(line.into()).map_err(odd)?;
                found.findings.push(finding);
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(id: &str, findings: usize) -> RuleResult {
        let one = |number: usize| Finding {
            what: format!("/etc/open{number:05}"),
            why: "Every program on the system can change it.".to_string(),
            accepted: None,
            row: None,
            severity: (!number.is_multiple_of(10)).then_some(Severity::Low),
            references: Vec::new(),
            below: number as u64 % 3,
        };
        RuleResult {
            count: findings as u64,
            findings: (0..findings).map(one).collect(),
            ..RuleResult::unexamined(id, Outcome::Fail)
        }
    }

    #[test]
    fn the_list_has_every_finding_with_its_rule() {
        let rules = [result("a", 60), result("b", 0), result("c", 2)];
        let list = list(&rules);
        assert_eq!(list.limits, [""; 0]);
        let text = String::from_utf8(list.bytes.clone()).unwrap();
        assert_eq!(text.lines().count(), 62);
        assert!(text.starts_with("{\"rule\":\"a\",\"what\":\"/etc/open00000\""));
        for rule in &rules {
            let read = listed(&list.bytes, &rule.id).unwrap();
            assert_eq!((read.findings, read.not_listed), (rule.findings.clone(), 0));
            // The report has the first of them only.
            assert!(rule.written().len() <= crate::FINDINGS_MAX);
        }
        assert!(listed(b"{\"rule\":\"a\",\"odd\":1}\n", "a").is_err());
    }

    #[test]
    fn a_full_list_says_what_it_left_out_and_every_rule_has_its_share() {
        let rules = [result("many", 3000), result("few", 20), result("more", 900)];
        let room = 40_000;
        let list = list_in(&rules, room);
        // The lines that say so come on top.
        assert!(list.bytes.len() < room + 200, "{}", list.bytes.len());
        assert_eq!(listed(&list.bytes, "few").unwrap().findings.len(), 20);
        let (many, more) = (
            listed(&list.bytes, "many").unwrap(),
            listed(&list.bytes, "more").unwrap(),
        );
        assert_eq!(many.findings.len() as u64 + many.not_listed, 3000);
        // Half of what is left for each of the two.
        assert!(many.findings.len() > 100 && more.findings.len() > 100);
        // Those that are graver come first.
        assert!(many.findings[0].severity.is_none() && many.findings[1].severity.is_none());
        assert_eq!(list.limits.len(), 2);
        assert!(
            list.limits[0].contains("of the 3000 of `many`"),
            "{:?}",
            list.limits
        );
    }
}
