//! The eight rules of a review pack (M4 contract Q6 item 2, revision 2).
//!
//! Pure: everything a rule looks at is gathered first (`pack.rs`), so that
//! each rule can be made to hit and not to hit in a unit test. The rules
//! say what they found; none of them says that something is fine (Q6
//! item 3).

use crate::i18n::{fill, tr};
use sysemble_api::{Quoted, QuotedFrom, ReviewRule, RuleFinding, RuleResult, Verdict, NO_RULE_HIT};

/// One verdict, as far as the rules need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerdictFacts {
    pub evidence: String,
    pub verdict: Verdict,
    /// `None` for evidence from before M4.
    pub check_file: Option<String>,
    pub check_sha256: String,
    /// `assert` steps in the definition it used; `None` when unreadable.
    pub asserts: Option<u32>,
    /// Each run's verdict, in order.
    pub runs: Vec<Verdict>,
    /// Some step passed on recognised text only.
    pub passed_on_recognition: bool,
    /// Some `assert` step passed.
    pub assert_passed: bool,
}

/// One side of the comparison.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SideFacts {
    /// Oldest first.
    pub verdicts: Vec<VerdictFacts>,
    /// Evidence registered for the node whose manifest could not be read.
    pub unreadable: Vec<String>,
    pub repo_dirty: Option<bool>,
}

impl SideFacts {
    fn latest(&self) -> Option<&VerdictFacts> {
        self.verdicts.last()
    }

    /// The latest verdict with each check definition, by name.
    fn latest_by_name(&self) -> Vec<(&str, &VerdictFacts)> {
        let mut found: Vec<(&str, &VerdictFacts)> = Vec::new();
        for verdict in self.verdicts.iter().rev() {
            if let Some(name) = verdict.check_file.as_deref() {
                if !found.iter().any(|(seen, _)| *seen == name) {
                    found.push((name, verdict));
                }
            }
        }
        found.sort_by(|a, b| a.0.cmp(b.0));
        found
    }
}

/// What the shared directory says now about an image a verdict took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageNow {
    /// Same size, not modified after the verdict.
    Unchanged,
    Resized {
        then: u64,
        now: u64,
    },
    ModifiedAfter,
    /// Gone, or no longer a plain file reached without links.
    NotAFile,
    /// Not looked at, and why (in the tool's words).
    NotCompared(String),
}

/// An image input of the node's latest verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageFacts {
    pub path: String,
    pub now: ImageNow,
}

/// Everything the rules look at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleInput {
    pub node: SideFacts,
    /// `None` when the node is the first of its line.
    pub base: Option<SideFacts>,
    pub images: Vec<ImageFacts>,
}

struct Findings {
    hits: Vec<RuleFinding>,
    not_compared: Vec<RuleFinding>,
}

impl Findings {
    fn new() -> Self {
        Findings {
            hits: Vec::new(),
            not_compared: Vec::new(),
        }
    }

    fn hit(&mut self, detail: impl Into<String>, about: Option<Quoted>) {
        self.hits.push(RuleFinding {
            detail: detail.into(),
            about,
        });
    }

    fn skip(&mut self, detail: impl Into<String>, about: Option<Quoted>) {
        self.not_compared.push(RuleFinding {
            detail: detail.into(),
            about,
        });
    }

    fn result(self, rule: ReviewRule) -> RuleResult {
        RuleResult {
            rule,
            hit: !self.hits.is_empty(),
            hits: self.hits,
            not_compared: self.not_compared,
        }
    }
}

fn file(name: &str) -> Option<Quoted> {
    Some(Quoted::new(name, QuotedFrom::CheckFile))
}

/// All eight rules, in the table's order.
pub fn evaluate(input: &RuleInput) -> Vec<RuleResult> {
    ReviewRule::ALL
        .iter()
        .map(|rule| {
            let mut found = Findings::new();
            match rule {
                ReviewRule::FewerAsserts => fewer_asserts(input, &mut found),
                ReviewRule::CheckChanged => check_changed(input, &mut found),
                ReviewRule::NoVerdict => no_verdict(input, &mut found),
                ReviewRule::Inconclusive => inconclusive(input, &mut found),
                ReviewRule::Unstable => unstable(input, &mut found),
                ReviewRule::ApproxOnly => approx_only(input, &mut found),
                ReviewRule::ImageMoved => image_moved(input, &mut found),
                ReviewRule::DirtyRepo => dirty_repo(input, &mut found),
            }
            found.result(*rule)
        })
        .collect()
}

/// The one sentence a pack ends with (Q6 item 3).
pub fn statement(results: &[RuleResult]) -> String {
    let hit: Vec<&str> = results
        .iter()
        .filter(|result| result.hit)
        .map(|result| result.rule.as_str())
        .collect();
    if hit.is_empty() {
        tr(NO_RULE_HIT).to_string()
    } else {
        fill(
            "命中了 {n} 条规则：{rules}",
            &[("n", &hit.len()), ("rules", &hit.join(tr("、")))],
        )
    }
}

/// The pairs both rules on definitions compare: each name the node's
/// verdicts used, with the base's latest verdict of that name. Notes what
/// cannot be compared.
fn pairs<'a>(
    input: &'a RuleInput,
    found: &mut Findings,
) -> Vec<(&'a str, &'a VerdictFacts, &'a VerdictFacts)> {
    let Some(base) = &input.base else {
        if !input.node.verdicts.is_empty() {
            found.skip(tr("这个节点是线的起点，没有可比的节点"), None);
        }
        return Vec::new();
    };
    let unnamed = |side: &SideFacts| side.latest().is_some_and(|v| v.check_file.is_none());
    if unnamed(&input.node) || unnamed(base) {
        found.skip(
            tr("最近一次判定的证据没有记下检验定义的文件名（M4 之前的证据），不比"),
            None,
        );
    }
    let theirs = base.latest_by_name();
    input
        .node
        .latest_by_name()
        .into_iter()
        .filter_map(|(name, mine)| {
            theirs
                .iter()
                .find(|(other, _)| *other == name)
                .map(|(_, other)| (name, mine, *other))
        })
        .collect()
}

fn fewer_asserts(input: &RuleInput, found: &mut Findings) {
    for (name, mine, theirs) in pairs(input, found) {
        match (mine.asserts, theirs.asserts) {
            (Some(now), Some(then)) if now < then => found.hit(
                fill(
                    "断言 {now} 步，比较的节点用同一份检验时是 {then} 步（{mine} 对 {theirs}）",
                    &[
                        ("now", &now),
                        ("then", &then),
                        ("mine", &mine.evidence),
                        ("theirs", &theirs.evidence),
                    ],
                ),
                file(name),
            ),
            (Some(_), Some(_)) => {}
            _ => found.skip(
                fill(
                    "证据 {mine} 或 {theirs} 里的检验定义读不出，数不了断言",
                    &[("mine", &mine.evidence), ("theirs", &theirs.evidence)],
                ),
                file(name),
            ),
        }
    }
}

fn check_changed(input: &RuleInput, found: &mut Findings) {
    for (name, mine, theirs) in pairs(input, found) {
        if mine.check_sha256 != theirs.check_sha256 {
            found.hit(
                fill(
                    "检验定义的摘要不同（{mine} 对 {theirs}）",
                    &[("mine", &mine.evidence), ("theirs", &theirs.evidence)],
                ),
                file(name),
            );
        }
    }
}

fn no_verdict(input: &RuleInput, found: &mut Findings) {
    if input.node.verdicts.is_empty() {
        if input.node.unreadable.is_empty() {
            found.hit(tr("这个节点上没有判定"), None);
        } else {
            found.skip(
                fill(
                    "登记过的证据 {ids} 的清单读不出",
                    &[("ids", &input.node.unreadable.join(tr("、")))],
                ),
                None,
            );
        }
    }
}

fn inconclusive(input: &RuleInput, found: &mut Findings) {
    if let Some(latest) = input.node.latest() {
        if latest.verdict == Verdict::Inconclusive {
            found.hit(
                fill(
                    "最近一次判定 {evidence} 没有结论",
                    &[("evidence", &latest.evidence)],
                ),
                None,
            );
        }
    }
}

fn unstable(input: &RuleInput, found: &mut Findings) {
    for verdict in &input.node.verdicts {
        let first = verdict.runs.first();
        if verdict.runs.iter().any(|run| Some(run) != first) {
            let count = |wanted: Verdict| verdict.runs.iter().filter(|run| **run == wanted).count();
            found.hit(
                fill(
                    "判定 {evidence} 的 {runs} 次执行结果不一致：pass {pass}、fail {fail}、inconclusive {inconclusive}",
                    &[
                        ("evidence", &verdict.evidence),
                        ("runs", &verdict.runs.len()),
                        ("pass", &count(Verdict::Pass)),
                        ("fail", &count(Verdict::Fail)),
                        ("inconclusive", &count(Verdict::Inconclusive)),
                    ],
                ),
                None,
            );
        }
    }
}

fn approx_only(input: &RuleInput, found: &mut Findings) {
    if let Some(latest) = input.node.latest() {
        if latest.passed_on_recognition && !latest.assert_passed {
            found.hit(
                fill(
                    "判定 {evidence} 里有只靠读屏识别通过的步骤，而没有一个断言通过",
                    &[("evidence", &latest.evidence)],
                ),
                None,
            );
        }
    }
}

fn image_moved(input: &RuleInput, found: &mut Findings) {
    for image in &input.images {
        let about = Some(Quoted::new(&image.path, QuotedFrom::InputPath));
        match &image.now {
            ImageNow::Unchanged => {}
            ImageNow::Resized { then, now } => found.hit(
                fill(
                    "共享目录里同一路径的文件现在 {now} 字节，判定时是 {then} 字节",
                    &[("now", now), ("then", then)],
                ),
                about,
            ),
            ImageNow::ModifiedAfter => {
                found.hit(tr("共享目录里同一路径的文件在判定之后被改过"), about)
            }
            ImageNow::NotAFile => found.hit(
                tr("共享目录里同一路径上现在没有这个文件（或者不是不经链接就能到的普通文件）"),
                about,
            ),
            ImageNow::NotCompared(why) => found.skip(why.clone(), about),
        }
    }
}

fn dirty_repo(input: &RuleInput, found: &mut Findings) {
    match input.node.repo_dirty {
        Some(true) => found.hit(tr("打这个节点时仓库有未提交的改动"), None),
        Some(false) => {}
        None => found.skip(tr("打这个节点时没能知道仓库有没有未提交的改动"), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(evidence: &str, verdict: Verdict, file: Option<&str>, sha: &str) -> VerdictFacts {
        VerdictFacts {
            evidence: evidence.to_string(),
            verdict,
            check_file: file.map(str::to_string),
            check_sha256: sha.to_string(),
            asserts: Some(3),
            runs: vec![verdict],
            passed_on_recognition: false,
            assert_passed: verdict == Verdict::Pass,
        }
    }

    fn side(verdicts: Vec<VerdictFacts>) -> SideFacts {
        SideFacts {
            verdicts,
            unreadable: Vec::new(),
            repo_dirty: Some(false),
        }
    }

    /// A node and its base that hit nothing.
    fn quiet() -> RuleInput {
        RuleInput {
            node: side(vec![verdict("e2", Verdict::Pass, Some("boot.yaml"), "a")]),
            base: Some(side(vec![verdict(
                "e1",
                Verdict::Pass,
                Some("boot.yaml"),
                "a",
            )])),
            images: vec![ImageFacts {
                path: "out/disk.img".into(),
                now: ImageNow::Unchanged,
            }],
        }
    }

    fn hits(input: &RuleInput) -> Vec<&'static str> {
        evaluate(input)
            .iter()
            .filter(|result| result.hit)
            .map(|result| result.rule.as_str())
            .collect()
    }

    fn result(input: &RuleInput, rule: ReviewRule) -> RuleResult {
        evaluate(input)
            .into_iter()
            .find(|result| result.rule == rule)
            .unwrap()
    }

    #[test]
    fn a_quiet_node_hits_nothing_and_says_so_without_calling_it_fine() {
        let input = quiet();
        let results = evaluate(&input);
        assert_eq!(
            results.iter().map(|r| r.rule.as_str()).collect::<Vec<_>>(),
            [
                "fewer-asserts",
                "check-changed",
                "no-verdict",
                "inconclusive",
                "unstable",
                "approx-only",
                "image-moved",
                "dirty-repo"
            ]
        );
        assert!(hits(&input).is_empty());
        assert!(
            results.iter().all(|r| r.not_compared.is_empty()),
            "{results:?}"
        );
        assert_eq!(statement(&results), "这些规则都没有命中，不代表没有问题");
    }

    #[test]
    fn findings_and_the_statement_read_in_english_when_asked() {
        let _en = crate::i18n::answer_in(sysemble_api::Lang::En);
        assert_eq!(
            statement(&evaluate(&quiet())),
            "None of these rules hit, which does not mean there is no problem"
        );
        let mut input = quiet();
        input.node.verdicts[0].asserts = Some(2);
        input.node.verdicts[0].check_sha256 = "b".into();
        input.node.repo_dirty = Some(true);
        input.images[0].now = ImageNow::Resized { then: 10, now: 12 };
        let results = evaluate(&input);
        assert_eq!(
            statement(&results),
            "4 rules hit: fewer-asserts, check-changed, image-moved, dirty-repo"
        );
        let details: Vec<&str> = results
            .iter()
            .flat_map(|result| result.hits.iter().chain(&result.not_compared))
            .map(|finding| finding.detail.as_str())
            .collect();
        assert!(
            details.contains(
                &"2 assertion steps, where the node compared with had 3 with the same check (e2 against e1)"
            ),
            "{details:?}"
        );
        for detail in details {
            assert!(!sysemble_api::i18n::has_chinese(detail), "{detail}");
        }
    }

    #[test]
    fn fewer_asserts_hits_only_for_the_same_name() {
        let mut input = quiet();
        input.node.verdicts[0].asserts = Some(2);
        assert_eq!(hits(&input), ["fewer-asserts"]);
        let found = result(&input, ReviewRule::FewerAsserts);
        assert_eq!(
            found.hits[0].about,
            Some(Quoted::new("boot.yaml", QuotedFrom::CheckFile))
        );
        // More is not fewer.
        input.node.verdicts[0].asserts = Some(4);
        assert!(hits(&input).is_empty());
        // A different name is not compared with it, even with the same
        // digest (revision 2: names pair, digests do not).
        let mut other = quiet();
        other.node.verdicts[0].check_file = Some("net.yaml".into());
        other.node.verdicts[0].asserts = Some(1);
        assert!(hits(&other).is_empty());
        other.node.verdicts[0].check_sha256 = "z".into();
        assert!(hits(&other).is_empty());
        // An unreadable copy is said, not guessed.
        let mut unread = quiet();
        unread.node.verdicts[0].asserts = None;
        let found = result(&unread, ReviewRule::FewerAsserts);
        assert!(!found.hit);
        assert_eq!(found.not_compared.len(), 1);
    }

    #[test]
    fn check_changed_hits_on_another_digest_with_the_same_name() {
        let mut input = quiet();
        input.node.verdicts[0].check_sha256 = "b".into();
        assert_eq!(hits(&input), ["check-changed"]);
        // Only the latest verdict of each name counts.
        input
            .node
            .verdicts
            .push(verdict("e3", Verdict::Pass, Some("boot.yaml"), "a"));
        assert!(hits(&input).is_empty());
    }

    #[test]
    fn evidence_without_a_name_is_not_compared_and_says_so() {
        let mut input = quiet();
        input.base = Some(side(vec![verdict("e1", Verdict::Pass, None, "z")]));
        input.node.verdicts[0].asserts = Some(1);
        assert!(hits(&input).is_empty());
        for rule in [ReviewRule::FewerAsserts, ReviewRule::CheckChanged] {
            let found = result(&input, rule);
            assert!(
                found.not_compared[0].detail.contains("M4 之前"),
                "{found:?}"
            );
        }
    }

    #[test]
    fn the_first_node_of_a_line_has_nothing_to_compare_with() {
        let mut input = quiet();
        input.base = None;
        assert!(hits(&input).is_empty());
        let found = result(&input, ReviewRule::CheckChanged);
        assert!(found.not_compared[0].detail.contains("线的起点"));
    }

    #[test]
    fn no_verdict_and_inconclusive() {
        let mut input = quiet();
        input.node.verdicts.clear();
        assert_eq!(hits(&input), ["no-verdict"]);
        // Registered but unreadable: there is a verdict; it is said.
        input.node.unreadable = vec!["e9".into()];
        assert!(hits(&input).is_empty());
        assert_eq!(result(&input, ReviewRule::NoVerdict).not_compared.len(), 1);

        let mut input = quiet();
        input.node.verdicts[0].verdict = Verdict::Inconclusive;
        input.node.verdicts[0].runs = vec![Verdict::Inconclusive];
        input.node.verdicts[0].assert_passed = false;
        assert_eq!(hits(&input), ["inconclusive"]);
        // Only the latest counts.
        input
            .node
            .verdicts
            .push(verdict("e3", Verdict::Fail, Some("boot.yaml"), "a"));
        assert!(!hits(&input).contains(&"inconclusive"));
    }

    #[test]
    fn unstable_looks_at_every_verdict_on_the_node() {
        let mut input = quiet();
        input.node.verdicts[0].runs = vec![Verdict::Pass, Verdict::Fail, Verdict::Pass];
        input
            .node
            .verdicts
            .push(verdict("e3", Verdict::Pass, Some("boot.yaml"), "a"));
        assert_eq!(hits(&input), ["unstable"]);
        let found = result(&input, ReviewRule::Unstable);
        assert_eq!(
            found.hits[0].detail,
            "判定 e2 的 3 次执行结果不一致：pass 2、fail 1、inconclusive 0"
        );
        // The same result every time is stable.
        input.node.verdicts[0].runs = vec![Verdict::Pass; 5];
        assert!(hits(&input).is_empty());
    }

    #[test]
    fn approx_only_needs_a_pass_on_recognition_and_no_assert_passing() {
        let mut input = quiet();
        input.node.verdicts[0].passed_on_recognition = true;
        // An assert passed as well: not only recognition.
        assert!(hits(&input).is_empty());
        input.node.verdicts[0].assert_passed = false;
        assert_eq!(hits(&input), ["approx-only"]);
        input.node.verdicts[0].passed_on_recognition = false;
        assert!(hits(&input).is_empty());
    }

    #[test]
    fn image_moved_in_each_of_its_forms() {
        for (now, hit) in [
            (ImageNow::Resized { then: 10, now: 11 }, true),
            (ImageNow::ModifiedAfter, true),
            (ImageNow::NotAFile, true),
            (ImageNow::NotCompared("二分的证据".into()), false),
            (ImageNow::Unchanged, false),
        ] {
            let mut input = quiet();
            input.images[0].now = now.clone();
            let found = result(&input, ReviewRule::ImageMoved);
            assert_eq!(found.hit, hit, "{now:?}");
            let listed = found.hits.iter().chain(&found.not_compared).next();
            if now != ImageNow::Unchanged {
                assert_eq!(
                    listed.unwrap().about,
                    Some(Quoted::new("out/disk.img", QuotedFrom::InputPath))
                );
            }
        }
    }

    #[test]
    fn dirty_repo_and_what_is_not_known() {
        let mut input = quiet();
        input.node.repo_dirty = Some(true);
        assert_eq!(hits(&input), ["dirty-repo"]);
        input.node.repo_dirty = None;
        assert!(hits(&input).is_empty());
        assert_eq!(result(&input, ReviewRule::DirtyRepo).not_compared.len(), 1);
    }

    #[test]
    fn the_statement_names_what_hit_and_never_says_reviewed_or_fine() {
        let mut input = quiet();
        input.node.repo_dirty = Some(true);
        input.node.verdicts[0].check_sha256 = "b".into();
        let results = evaluate(&input);
        let text = statement(&results);
        assert_eq!(text, "命中了 2 条规则：check-changed、dirty-repo");
        let mut every = String::new();
        for result in &results {
            for finding in result.hits.iter().chain(&result.not_compared) {
                every.push_str(&finding.detail);
            }
        }
        every.push_str(&text);
        for word in ["已审查", "没有问题", "通过审查"] {
            assert!(!every.contains(word), "{word}");
        }
    }
}
