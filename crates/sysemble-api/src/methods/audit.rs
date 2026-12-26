//! A look at a system's disk from outside (docs/plan/AU-contract.md): the
//! `audit` step of a check, what the evidence says of it, and the methods
//! `audit.run` and `audit.rules`.
//!
//! What is looked for, the declaration and the report are `sysemble-audit`'s;
//! what a report means for somebody who asked is [`judge_audit`]'s.
//!
//! [`judge_audit`]: super::judge_audit

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sysemble_audit::catalogue::{Needs, Severity, RULES};
use sysemble_audit::job::OpenscapJob;
use sysemble_audit::report::{Exam, Openscap, Outcome, Report};
use sysemble_audit::system::SystemDeclaration;

use super::check::{CheckDefinition, CheckStep, Reason, Verdict};
use super::target::is_work_relative_path;
use super::MethodParams;
use crate::Lang;

/// From this severity on a finding fails the step when it names none.
pub const AUDIT_FAIL_ON: Severity = Severity::Medium;

/// At most this many of others' rules in `must_pass`.
pub const AUDIT_MUST_PASS_MAX: usize = 256;

/// What every rule and every profile of the content is called before its own
/// name. A definition writes only the name.
const SCAP_RULE_PREFIX: &str = "xccdf_org.ssgproject.content_rule_";
const SCAP_PROFILE_PREFIX: &str = "xccdf_org.ssgproject.content_profile_";

/// What a look at a disk does not say, in the words that go with every one.
pub const AUDIT_STATEMENT: &str = "This is what was on the disk as it was handed in, not what a running system does: kernel parameters, listening ports and files made at boot are not in it. What a finding says can happen follows from the disk alone; whether something else in the running system prevents it, a security module for one, is not known. Finding nothing means nothing was found by the listed rules; it does not mean that the system is secure or meets a standard, and a reference only says that a rule has to do with it. A file system made to attack the machine that reads it could forge the result.";

/// `audit`: a machine of its own reads the target's disk as it was handed in,
/// before anything ran on it, and holds it against the rules and the
/// declaration. The target need not be able to start.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditStep {
    /// `check/v2`：看哪一台被测机的盘；只有一台时可以省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 系统说明书（`sysemble.dev/system/v1`）的路径，相对于工位的 `/work`。不写时，要靠说明书才说得出话的规则都是 `not_applicable`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// 有一处没有被接受、严重程度到了这一级的问题，这一步就不通过；默认 `medium`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_on: Option<Severity>,
    /// 另外跑 OpenSCAP 的现成规则：不写就不跑；`{}` 跑、只记录；写进 `must_pass` 的几条才参与判定。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openscap: Option<AuditOpenscap>,
}

/// The ready-made rules of others, run by OpenSCAP beside the rules: an
/// extra. Without it OpenSCAP does not run; `{}` runs it and records.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(
    deny_unknown_fields,
    expecting = "a map (`{}` runs it; leave it out to not run it)"
)]
pub struct AuditOpenscap {
    /// profile 的名字，不带前缀，例如 `cis_level1_server`；不写时由读盘机按系统挑一份。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// 这几条要 `pass`，不带前缀；`not_applicable` 与 `not_answered` 都不是通过。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub must_pass: Vec<String>,
}

/// A name the content could give something: what else is written there is a
/// mistake that would otherwise only be noticed once the machine has run.
fn scap_name(field: &str, name: &str, prefix: &str) -> Option<String> {
    if let Some(short) = name.strip_prefix(prefix) {
        return Some(format!("{field}: write `{short}`, without the prefix"));
    }
    let plain = !name.is_empty()
        && name.len() <= 200
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    (!plain).then(|| format!("{field}: {name:?} is not a name (letters, digits, `_`, `-`, `.`)"))
}

impl AuditOpenscap {
    /// What the reader is told.
    pub fn job(&self) -> OpenscapJob {
        OpenscapJob {
            profile: self.profile.clone(),
        }
    }

    /// What is wrong with it at `field`.
    pub fn problems(&self, field: &str) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(profile) = &self.profile {
            problems.extend(scap_name(
                &format!("{field}.profile"),
                profile,
                SCAP_PROFILE_PREFIX,
            ));
        }
        let field = format!("{field}.must_pass");
        if self.must_pass.len() > AUDIT_MUST_PASS_MAX {
            problems.push(format!(
                "{field}: {} rules; at most {AUDIT_MUST_PASS_MAX}",
                self.must_pass.len()
            ));
        }
        let mut seen = BTreeSet::new();
        for rule in &self.must_pass {
            match scap_name(&field, rule, SCAP_RULE_PREFIX) {
                Some(problem) => problems.push(problem),
                None if !seen.insert(rule) => {
                    problems.push(format!("{field}: `{rule}` is written twice"))
                }
                None => {}
            }
        }
        problems
    }
}

/// Where a declaration may be, said the same way for the step and the method.
fn declaration_path(field: &str, path: &str) -> Option<String> {
    (!is_work_relative_path(path))
        .then(|| format!("{field}: `{path}` must be a path under /work (not absolute, no `..`)"))
}

impl AuditStep {
    pub fn fail_on(&self) -> Severity {
        self.fail_on.unwrap_or(AUDIT_FAIL_ON)
    }

    pub fn must_pass(&self) -> &[String] {
        self.openscap
            .as_ref()
            .map_or(&[], |openscap| openscap.must_pass.as_slice())
    }

    /// What is wrong with the step at `field` (`steps[3]`).
    pub fn problems(&self, field: &str) -> Vec<String> {
        let field = format!("{field}.audit");
        let mut problems = Vec::new();
        if let Some(path) = &self.system {
            problems.extend(declaration_path(&format!("{field}.system"), path));
        }
        if let Some(openscap) = &self.openscap {
            problems.extend(openscap.problems(&format!("{field}.openscap")));
        }
        problems
    }
}

/// One look at each target's disk: it is the disk as handed in, so a second
/// one would see the same and have to write over the first one's report.
pub(super) fn repeated_audit(
    check: &CheckDefinition,
    index: usize,
    step: &AuditStep,
) -> Option<String> {
    let paths = check.target_paths();
    let only = (paths.len() == 1)
        .then(|| paths.into_keys().next())
        .flatten();
    let about = |step: &AuditStep| step.target.clone().or_else(|| only.clone());
    let earlier = check.steps[..index].iter().position(
        |other| matches!(other, CheckStep::Audit(other) if about(other) == about(step)),
    )?;
    Some(format!(
        "steps[{index}].audit: steps[{earlier}] looks at the disk of this target already; one check looks at each disk once"
    ))
}

/// How many of a set of rules came out which way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditCounts {
    pub pass: u32,
    /// 不成立的，含问题全都被接受了的。
    pub fail: u32,
    /// 系统里没有它说的东西，或缺说明书：不是通过。
    pub not_applicable: u32,
    /// 没有答案：不是通过。考过以后，没有把埋下的缺陷全认出来的、没有为它埋过的，都在这一项里。
    pub not_answered: u32,
    /// 上面 `pass` 里没有考过的有几条，不另算一项。考过一遍的查看里是 0；不考核的查看里就是全部。OpenSCAP 的规则里，是没有为它埋过缺陷的那些。
    pub unexamined: u32,
}

impl AuditCounts {
    /// Each rule once. A pass of one that passed over a planted defect is none,
    /// whichever reader calls it so.
    fn add(&mut self, outcome: Outcome, exam: Exam) {
        *match (outcome, exam) {
            (Outcome::Pass, Exam::Missed) | (Outcome::NotAnswered, _) => &mut self.not_answered,
            (Outcome::Pass, _) => &mut self.pass,
            (Outcome::Fail, _) => &mut self.fail,
            (Outcome::NotApplicable, _) => &mut self.not_applicable,
        } += 1;
        self.unexamined += u32::from(outcome == Outcome::Pass && exam == Exam::NotExamined);
    }

    /// Over the rules of the report.
    pub fn of(report: &Report) -> Self {
        let mut counts = Self::default();
        for rule in &report.rules {
            counts.add(rule.outcome, rule.exam);
        }
        counts
    }

    /// Over the rules OpenSCAP evaluated.
    pub fn of_openscap(openscap: &Openscap) -> Self {
        let mut counts = Self::default();
        for rule in &openscap.rules {
            counts.add(rule.outcome, rule.exam);
        }
        counts
    }
}

/// A rule that did not simply hold: it failed, had no answer, or did not notice
/// every defect planted for it. All of it is in the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditOpenRule {
    pub id: String,
    /// 没有被接受的各处里最重的一处；都接受了、或一处都没有时是规则自己的。
    pub severity: Severity,
    pub outcome: Outcome,
    pub exam: Exam,
    /// 考核时为它埋了几处缺陷；没有埋时是 0。
    pub planted: u32,
    /// 其中它认出了几处。
    pub noticed: u32,
    /// 一共几处，含被接受的。
    pub count: u64,
    pub accepted: u64,
    /// 没有被接受的头几处，最多三处；原文来自盘上，过长的截短。
    pub first: Vec<String>,
}

/// What OpenSCAP was run with, and how its rules came out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditScapRecord {
    /// 规则内容的文件名。
    pub content: String,
    pub content_version: String,
    pub profile: String,
    pub counts: AuditCounts,
}

/// What the evidence of an `audit` step says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditRecord {
    /// 读盘机的报告在证据目录里的路径；自测不留文件，是 `null`。
    pub file: Option<String>,
    /// 读盘机的报告的 SHA-256。
    pub sha256: String,
    pub counts: AuditCounts,
    /// 说明书里的名字与版本；没有给说明书时是 `null`。
    pub declared: Option<String>,
    /// 根文件系统在第几个分区；盘上没有分区表时是 `null`。
    pub root: Option<u32>,
    /// 不只是“成立”或“不适用”的规则，按报告里的次序：不成立的（全被接受了的也在），没有答案的（没有考过的在这里），没有把所埋的缺陷全认出来的。
    pub open: Vec<AuditOpenRule>,
    /// 用的规则内容与 profile；OpenSCAP 没有跑时是 `null`。
    pub openscap: Option<AuditScapRecord>,
    /// 这一步证明不了什么。
    pub statement: String,
    /// 只在自测里：报告本身。证据里没有这一项，报告是 `file` 那个文件。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
}

impl AuditRecord {
    /// The record of `report`, whose own bytes have the digest `sha256`.
    pub fn of(report: &Report, sha256: String, system: Option<&SystemDeclaration>) -> Self {
        Self {
            file: None,
            sha256,
            counts: AuditCounts::of(report),
            declared: system.map(declared_name),
            root: report.disk.root,
            open: super::audit_judge::open_rules(report),
            openscap: report.openscap.as_ref().map(|openscap| AuditScapRecord {
                content: openscap.content.clone(),
                content_version: openscap.content_version.clone(),
                profile: openscap.profile.clone(),
                counts: AuditCounts::of_openscap(openscap),
            }),
            statement: AUDIT_STATEMENT.to_string(),
            report: None,
        }
    }
}

/// `Fieldbox 0.3`: what a declaration calls its system.
pub fn declared_name(system: &SystemDeclaration) -> String {
    match &system.version {
        Some(version) => format!("{} {version}", system.name),
        None => system.name.clone(),
    }
}

/// Parameters of `audit.run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditRunParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 看哪一块盘：相对于工位 `/work` 的路径，或 `local:<名字>`（本机装好的系统）。只收裸盘。
    pub image: String,
    /// 系统说明书（`sysemble.dev/system/v1`）的路径，相对于工位的 `/work`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// 与检验步骤 `audit` 的 `openscap` 相同：不写就不跑；`{}` 跑、只记录；`{profile, must_pass}`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openscap: Option<AuditOpenscap>,
    /// 考核：在一份副本里为每条规则埋下若干处缺陷，看它认不认得全。默认 `true`；不考核时没有一条“通过”作数，结论最多是 `inconclusive`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exam: Option<bool>,
    /// 抽签用的数：缺陷埋在哪里，由它、盘上全部的名字和规则程序一起决定，报告的 `exam` 里都写着，谁都可以重算。盘和程序定下来以后再报一个，就没有人能事先把盘摆成只在那几处看得见。1 到 64 个看得见的字符。默认 `0`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draw: Option<String>,
    /// 另外从盘上写一份说明书的草稿，放在结果的 `draft` 里。默认 `false`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<bool>,
    /// 另外交回找出来的每一处，放在结果的 `findings` 里：报告里每条规则最多写 50 处。默认 `false`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub findings: Option<bool>,
}

impl MethodParams for AuditRunParams {
    fn example() -> Value {
        json!({"env": "dev", "image": "out/disk.raw", "system": "system.yaml"})
    }

    fn defaults() -> Value {
        json!({"exam": true, "draw": "0", "draft": false, "findings": false})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(image) = params.get("image").and_then(Value::as_str) {
            match super::local_image_name(image) {
                Some(name) if !crate::is_env_name(name) => problems.push(format!(
                    "/params/image: `{image}` does not name a local image; the name after `{}` must match {}",
                    super::LOCAL_IMAGE_PREFIX,
                    crate::ENV_NAME_PATTERN
                )),
                Some(_) => {}
                None => problems.extend(declaration_path("/params/image", image)),
            }
        }
        if let Some(system) = params.get("system").and_then(Value::as_str) {
            problems.extend(declaration_path("/params/system", system));
        }
        let draw = params.get("draw").and_then(Value::as_str);
        let odd = draw.and_then(sysemble_audit::job::draw_problem);
        problems.extend(odd.map(|why| format!("/params/draw: {why}")));
        // One that is not of this shape has been told by its schema.
        if let Some(Ok(openscap)) = params.get("openscap").map(AuditOpenscap::deserialize) {
            problems.extend(openscap.problems("/params/openscap"));
        }
        problems
    }
}

/// The machine that looked: which image it was started from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditReader {
    pub name: String,
    pub version: String,
    pub sha256: String,
}

/// The result of `audit.run`, delivered as the job's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditRunResult {
    /// The disk as it was named in the request.
    pub image: String,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
    /// 给人看的一句说明。
    pub detail: Option<String>,
    /// From which severity on a finding made the verdict `fail`.
    pub fail_on: Severity,
    /// 没有报告时是 `null`。
    pub counts: Option<AuditCounts>,
    /// 读盘机的报告；读不出盘时是 `null`，`detail` 说为什么。
    pub report: Option<Report>,
    /// 从盘上写出的说明书草稿；没有要、或没有写成时是 `null`。
    pub draft: Option<SystemDeclaration>,
    /// 找出来的每一处，一行一处的 JSON，各带规则的名字；放不下时最后一行说还有几处。没有要、或没有报告时是 `null`。
    pub findings: Option<String>,
    pub reader: AuditReader,
    /// 这一次看证明不了什么。
    pub statement: String,
}

/// Parameters of `audit.rules`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditRulesParams {}

impl MethodParams for AuditRulesParams {
    fn example() -> Value {
        json!({})
    }
}

/// What a rule needs besides the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuditNeeds {
    Nothing,
    /// The maker's declaration; without one the rule does not apply.
    Declaration,
    /// The declaration's components, or a package database.
    Origins,
}

/// One rule, in the language of the one who asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditRule {
    /// What `accept[].rule` of a declaration names. Never changes.
    pub id: String,
    pub group: String,
    pub severity: Severity,
    pub needs: AuditNeeds,
    /// What holds when the rule passes.
    pub title: String,
    /// What happens otherwise.
    pub why: String,
    /// Published requirements it has to do with; none is fulfilled by it.
    pub references: Vec<String>,
    /// What it asks for one by one, when it is a table.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<AuditRow>,
}

/// One requirement of a rule that is a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditRow {
    /// Its name in a report: `row` of a finding, `held`, `unanswered`. Never
    /// changes.
    pub id: String,
    pub severity: Severity,
    /// What holds when it does, in English, as reports are.
    pub title: String,
    pub references: Vec<String>,
}

/// Result of `audit.rules`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditRulesResult {
    /// 全部规则，按报告里的次序。
    pub rules: Vec<AuditRule>,
}

impl AuditRulesResult {
    /// The catalogue in `lang`.
    pub fn in_language(lang: Lang) -> Self {
        let own = |list: &[&str]| -> Vec<String> { list.iter().map(ToString::to_string).collect() };
        let requirements = sysemble_audit::requirements();
        let rules = RULES
            .iter()
            .map(|rule| {
                let said = |text: sysemble_audit::catalogue::Text| {
                    match lang {
                        Lang::En => text.en,
                        Lang::Zh => text.zh,
                    }
                    .to_string()
                };
                AuditRule {
                    id: rule.id.to_string(),
                    group: rule.group.to_string(),
                    severity: rule.severity,
                    needs: match rule.needs {
                        Needs::Nothing => AuditNeeds::Nothing,
                        Needs::Declaration => AuditNeeds::Declaration,
                        Needs::Origins => AuditNeeds::Origins,
                    },
                    title: said(rule.title),
                    why: said(rule.why),
                    references: own(rule.references),
                    rows: requirements
                        .iter()
                        .filter(|one| one.rule == rule.id)
                        .filter_map(|one| {
                            Some(AuditRow {
                                id: one.id?.to_string(),
                                severity: one.severity,
                                title: one.title.to_string(),
                                references: own(&one.references),
                            })
                        })
                        .collect(),
                }
            })
            .collect();
        Self { rules }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StepKind, TargetDefinition, CHECK_API_VERSION, CHECK_API_VERSION_V2};

    fn target() -> TargetDefinition {
        serde_json::from_value(json!({
            "apiVersion": crate::TARGET_API_VERSION, "image": "out/disk.img", "arch": "x86_64",
        }))
        .unwrap()
    }

    fn check(steps: Value) -> CheckDefinition {
        serde_json::from_value(json!({
            "apiVersion": CHECK_API_VERSION, "target": "target.yaml", "steps": steps,
        }))
        .unwrap()
    }

    #[test]
    fn a_step_is_an_assertion_and_its_declaration_a_file_to_take() {
        let plain = check(json!([{"boot": {}}, {"audit": {}}]));
        assert_eq!(plain.problems(&target()), Vec::<String>::new());
        assert_eq!(plain.steps[1].kind(), StepKind::Audit);
        assert!(plain.has_assert());
        assert!(plain.referenced_files().is_empty());
        assert_eq!(
            serde_json::to_value(&plain.steps[1]).unwrap(),
            json!({"audit": {}})
        );
        let full = check(json!([{"boot": {}}, {"audit": {
            "system": "system.yaml", "fail_on": "high",
            "openscap": {"profile": "cis_level1_server", "must_pass": ["accounts_no_uid_except_zero"]},
        }}]));
        assert_eq!(full.problems(&target()), Vec::<String>::new());
        assert_eq!(full.referenced_files(), ["system.yaml"]);
        let CheckStep::Audit(step) = &full.steps[1] else {
            panic!("not an audit: {:?}", full.steps[1]);
        };
        assert_eq!(step.fail_on(), Severity::High);
        assert_eq!(step.must_pass(), ["accounts_no_uid_except_zero"]);
    }

    /// The disk is looked at before anything runs on it, so the step may
    /// stand before the first `boot`, or alone: a system that cannot start
    /// yet has a disk all the same.
    #[test]
    fn a_disk_is_looked_at_whether_its_system_starts_or_not() {
        for steps in [
            json!([{"audit": {}}]),
            json!([{"audit": {}}, {"boot": {}}, {"wait": {"stage": "login"}}]),
        ] {
            assert_eq!(check(steps).problems(&target()), Vec::<String>::new());
        }
        let problems =
            check(json!([{"audit": {}}, {"wait": {"stage": "login"}}])).problems(&target());
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("steps[1]:"), "{problems:?}");
        assert!(problems[0].contains("must be `boot`"), "{problems:?}");
    }

    #[test]
    fn openscap_runs_only_when_it_is_written() {
        let step = |value: Value| serde_json::from_value::<AuditStep>(value).unwrap();
        assert_eq!(step(json!({})).openscap, None);
        assert!(step(json!({})).must_pass().is_empty());
        for (openscap, profile, must_pass) in [
            (json!({}), None, vec![]),
            (json!({"must_pass": ["x"]}), None, vec!["x"]),
            (json!({"profile": "standard"}), Some("standard"), vec![]),
        ] {
            let written = step(json!({"openscap": openscap}));
            assert_eq!(
                written.openscap.as_ref().map(AuditOpenscap::job),
                Some(OpenscapJob {
                    profile: profile.map(str::to_string)
                }),
            );
            assert_eq!(written.must_pass(), must_pass);
            // Written back as it was read.
            assert_eq!(
                serde_json::to_value(&written).unwrap(),
                json!({"openscap": openscap})
            );
        }
    }

    #[test]
    fn what_cannot_be_meant_is_refused_before_anything_starts() {
        for (step, field, words) in [
            (
                json!({"system": "/etc/system.yaml"}),
                ".system:",
                "under /work",
            ),
            (
                json!({"system": "../system.yaml"}),
                ".system:",
                "under /work",
            ),
            (
                json!({"openscap": {"profile": "a b"}}),
                ".openscap.profile:",
                "is not a name",
            ),
            (
                json!({"openscap": {"profile": "xccdf_org.ssgproject.content_profile_cis"}}),
                ".openscap.profile:",
                "write `cis`",
            ),
            (
                json!({"openscap": {"must_pass": [""]}}),
                ".openscap.must_pass:",
                "is not a name",
            ),
            (
                json!({"openscap": {"must_pass": ["xccdf_org.ssgproject.content_rule_x"]}}),
                ".openscap.must_pass:",
                "write `x`",
            ),
            (
                json!({"openscap": {"must_pass": ["x", "x"]}}),
                ".openscap.must_pass:",
                "written twice",
            ),
            (
                json!({"openscap": {"must_pass": (0..=AUDIT_MUST_PASS_MAX).map(|n| format!("r{n}")).collect::<Vec<_>>()}}),
                ".openscap.must_pass:",
                "at most 256",
            ),
        ] {
            let problems = check(json!([{"boot": {}}, {"audit": step}])).problems(&target());
            assert_eq!(problems.len(), 1, "{step}: {problems:?}");
            assert!(
                problems[0].starts_with(&format!("steps[1].audit{field}")),
                "{step}: {problems:?}"
            );
            assert!(problems[0].contains(words), "{step}: {problems:?}");
        }
        // What the types do not know is told by its name.
        for (step, words) in [
            (json!({"fail_on": "severe"}), "severe"),
            (json!({"rules": []}), "rules"),
            (json!({"openscap": {"profil": "x"}}), "profil"),
            (json!({"openscap": "cis"}), "a map (`{}` runs it"),
            (json!({"openscap": false}), "leave it out to not run it"),
        ] {
            let error = serde_json::from_value::<CheckDefinition>(json!({
                "apiVersion": CHECK_API_VERSION, "target": "target.yaml",
                "steps": [{"boot": {}}, {"audit": step}],
            }))
            .unwrap_err()
            .to_string();
            assert!(error.contains(words), "{step}: {error}");
        }
    }

    #[test]
    fn each_disk_is_looked_at_once() {
        let twice = check(json!([{"boot": {}}, {"audit": {}}, {"audit": {"fail_on": "low"}}]))
            .problems(&target());
        assert_eq!(twice.len(), 1, "{twice:?}");
        assert!(twice[0].contains("steps[1] looks at the disk"), "{twice:?}");

        let v2 = |targets: Value, steps: Value| -> CheckDefinition {
            serde_json::from_value(json!({
                "apiVersion": CHECK_API_VERSION_V2, "targets": targets, "steps": steps,
            }))
            .unwrap()
        };
        let two = v2(
            json!({"a": "a.yaml", "b": "b.yaml"}),
            json!([
                {"boot": {"target": "a"}}, {"boot": {"target": "b"}},
                {"audit": {"target": "a", "system": "a-system.yaml"}},
                {"audit": {"target": "b", "system": "b-system.yaml"}},
            ]),
        );
        let targets = [("a".to_string(), target()), ("b".to_string(), target())].into();
        assert_eq!(two.problems_with(&targets), Vec::<String>::new());
        assert_eq!(two.referenced_files(), ["a-system.yaml", "b-system.yaml"]);
        // The one target there is, named and not named, is the same one.
        let one = v2(
            json!({"a": "a.yaml"}),
            json!([{"boot": {}}, {"audit": {}}, {"audit": {"target": "a"}}]),
        );
        let problems = one.problems_with(&[("a".to_string(), target())].into());
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("steps[1] looks at the disk"),
            "{problems:?}"
        );
    }

    #[test]
    fn a_request_is_checked_field_by_field() {
        let problems = |params: Value| {
            crate::validate::check_params(crate::find("audit.run").unwrap(), &params)
        };
        assert_eq!(problems(AuditRunParams::example()), Vec::<String>::new());
        assert_eq!(
            problems(json!({"image": "local:box", "openscap": {}, "exam": false})),
            Vec::<String>::new()
        );
        for (params, words) in [
            (json!({}), "missing required field `image`"),
            (json!({"image": "/tmp/x"}), "/params/image:"),
            (
                json!({"image": "local:Box!"}),
                "does not name a local image",
            ),
            (json!({"image": "a", "system": "../x"}), "/params/system:"),
            (
                json!({"image": "a", "openscap": "x"}),
                "/params/openscap: expected object",
            ),
            (
                json!({"image": "a", "openscap": {"x": 1}}),
                "/params/openscap/x: unknown field",
            ),
            (
                json!({"image": "a", "openscap": {"must_pass": [""]}}),
                "/params/openscap.must_pass:",
            ),
            (json!({"image": "a", "exam": 1}), "/params/exam:"),
        ] {
            let problems = problems(params.clone());
            assert_eq!(problems.len(), 1, "{params}: {problems:?}");
            assert!(problems[0].contains(words), "{params}: {problems:?}");
        }
        serde_json::from_value::<AuditRunParams>(AuditRunParams::example()).unwrap();
        serde_json::from_value::<AuditRulesParams>(AuditRulesParams::example()).unwrap();
    }

    #[test]
    fn the_rules_are_told_in_the_language_of_the_one_who_asks() {
        let english = AuditRulesResult::in_language(Lang::En);
        let chinese = AuditRulesResult::in_language(Lang::Zh);
        assert_eq!(english.rules.len(), RULES.len());
        for ((en, zh), rule) in english.rules.iter().zip(&chinese.rules).zip(RULES) {
            assert_eq!((en.id.as_str(), zh.id.as_str()), (rule.id, rule.id));
            assert_eq!(
                (en.title.as_str(), zh.title.as_str()),
                (rule.title.en, rule.title.zh)
            );
            assert_eq!(
                (en.why.as_str(), zh.why.as_str()),
                (rule.why.en, rule.why.zh)
            );
        }
    }
}
