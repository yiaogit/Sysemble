//! Claims, verdicts with a control, probes, and a person's confirmation of a
//! check (MC contract).
//!
//! The rules that need nothing but values — what two verdicts make of each
//! other, what a claim comes to — are here as functions; the runtime finds
//! the verdicts and applies them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::check::Verdict;
use super::target::is_work_relative_path;
use super::MethodParams;

/// The longest text of a claim, in characters.
pub const CLAIM_TEXT_MAX: usize = 500;

/// The largest defect script, in bytes.
pub const DEFECT_MAX_BYTES: usize = 32 * 1024;

/// The longest one-line description of a defect, in characters.
pub const DEFECT_DESCRIPTION_MAX: usize = 200;

fn work_path_problem(params: &Value, field: &str) -> Option<String> {
    let path = params.get(field).and_then(Value::as_str)?;
    (!is_work_relative_path(path)).then(|| {
        format!("/params/{field}: `{path}` must be a path under /work (not absolute, no `..`)")
    })
}

// ---------------------------------------------------------------------------
// verify.compare
// ---------------------------------------------------------------------------

/// Parameters of `verify.compare`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerifyCompareParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
    /// 检验定义的路径，相对于工位的 `/work`；它的被测机必须是 `backend: workspace`。
    pub check: String,
    /// 动手之前的检查点，例如 `c3`；必须是 `head` 的祖先。
    pub base: String,
    /// 动手之后的检查点；省略时现在打一个。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// `base` 那一边也重新判，不用以前的判定。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fresh: bool,
}

impl MethodParams for VerifyCompareParams {
    fn example() -> Value {
        json!({"env": "dev", "check": "check.yaml", "base": "c1"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        work_path_problem(params, "check").into_iter().collect()
    }
}

/// One side of a comparison: which state, its evidence, what it came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerdictSide {
    /// 所判的检查点；判的不是工位的状态、当时又没有检查点时是 `null`。
    pub checkpoint: Option<String>,
    /// 证据的编号。
    pub evidence: String,
    pub result: Verdict,
    /// 用的是以前的判定时，那一次是什么时候判的；这一次判的没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judged_at: Option<String>,
}

/// What the same check on two states says about the work between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompareEffect {
    /// Fails before, passes after.
    Caused,
    /// Passes on both.
    AlreadyTrue,
    /// Fails on both.
    Refuted,
    /// Passes before, fails after.
    Regressed,
    /// One side has no conclusion, or was not judged.
    Inconclusive,
}

impl CompareEffect {
    pub fn as_str(self) -> &'static str {
        match self {
            CompareEffect::Caused => "caused",
            CompareEffect::AlreadyTrue => "already_true",
            CompareEffect::Refuted => "refuted",
            CompareEffect::Regressed => "regressed",
            CompareEffect::Inconclusive => "inconclusive",
        }
    }

    /// The effect of a check that came to `base` before and `head` after.
    pub fn of(base: Option<Verdict>, head: Option<Verdict>) -> CompareEffect {
        match (base, head) {
            (Some(Verdict::Fail), Some(Verdict::Pass)) => CompareEffect::Caused,
            (Some(Verdict::Pass), Some(Verdict::Pass)) => CompareEffect::AlreadyTrue,
            (Some(Verdict::Pass), Some(Verdict::Fail)) => CompareEffect::Regressed,
            (Some(Verdict::Fail), Some(Verdict::Fail)) => CompareEffect::Refuted,
            _ => CompareEffect::Inconclusive,
        }
    }

    /// The exit code of the job that found it.
    pub fn exit_code(self) -> i32 {
        match self {
            CompareEffect::Caused | CompareEffect::AlreadyTrue => 0,
            CompareEffect::Refuted | CompareEffect::Regressed => 1,
            CompareEffect::Inconclusive => 2,
        }
    }
}

/// The result of a `verify.compare` job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareResult {
    pub check: String,
    /// 两边所用的同一份检验内容的 SHA-256。
    pub check_sha256: String,
    pub check_confirmed: bool,
    /// 被取消、没有判的那一边是 `null`。
    pub base: Option<VerdictSide>,
    pub head: Option<VerdictSide>,
    pub effect: CompareEffect,
}

// ---------------------------------------------------------------------------
// verify.probe
// ---------------------------------------------------------------------------

/// Parameters of `verify.probe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerifyProbeParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
    /// 检验定义的路径，相对于工位的 `/work`；只能是 `check/v1`。
    pub check: String,
    /// 缺陷脚本的路径，相对于工位的 `/work`；省略时取检验旁边的 `meta.json` 里写的那一个。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defect: Option<String>,
}

impl MethodParams for VerifyProbeParams {
    fn example() -> Value {
        json!({"env": "dev", "check": "check.yaml", "defect": "check.defect.sh"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        ["check", "defect"]
            .iter()
            .filter_map(|field| work_path_problem(params, field))
            .collect()
    }
}

/// What a defect script says about itself, and which content it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DefectInfo {
    pub name: String,
    pub description: String,
    pub file: String,
    pub sha256: String,
}

/// The name and the description in the leading comments of a defect script;
/// otherwise what is wrong with it.
pub fn parse_defect_header(script: &[u8]) -> Result<(String, String), String> {
    if script.len() > DEFECT_MAX_BYTES {
        return Err(format!(
            "the defect script is {} bytes; at most {DEFECT_MAX_BYTES}",
            script.len()
        ));
    }
    let text = std::str::from_utf8(script)
        .map_err(|_| "the defect script is not UTF-8 text".to_string())?;
    if text.contains('\0') {
        return Err("the defect script contains a NUL byte".to_string());
    }
    let (mut name, mut description) = (None, None);
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(comment) = line.strip_prefix('#') else {
            break;
        };
        let comment = comment.trim_start();
        if let Some(value) = comment.strip_prefix("defect:") {
            name.get_or_insert(value.trim().to_string());
        } else if let Some(value) = comment.strip_prefix("breaks:") {
            description.get_or_insert(value.trim().to_string());
        }
    }
    let name =
        name.ok_or("the defect script has no `# defect: <name>` line in its first comments")?;
    if !crate::is_env_name(&name) {
        return Err(format!(
            "defect: `{name}` must match {}",
            crate::ENV_NAME_PATTERN
        ));
    }
    let description = description
        .filter(|text| !text.is_empty())
        .ok_or("the defect script has no `# breaks: <one line>` line in its first comments")?;
    if description.chars().count() > DEFECT_DESCRIPTION_MAX {
        return Err(format!(
            "breaks: longer than {DEFECT_DESCRIPTION_MAX} characters"
        ));
    }
    Ok((name, description))
}

/// The result of a `verify.probe` job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProbeResult {
    pub check: String,
    pub check_sha256: String,
    pub check_confirmed: bool,
    pub defect: DefectInfo,
    /// 同一个状态、不带缺陷的一次；它不过时不再跑带缺陷的一次。
    pub control: Option<VerdictSide>,
    /// 带缺陷的一次的证据；没有跑时是 `null`。
    pub evidence: Option<String>,
    /// 带缺陷的一次的判定；没有跑时是 `null`。
    pub result: Option<Verdict>,
    /// `true`：检验查出了这个缺陷。`false`：带着缺陷照样过。`null`：没有结论。
    pub sensitive: Option<bool>,
    /// `sensitive` 是 `null` 时的原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

// ---------------------------------------------------------------------------
// claim.*
// ---------------------------------------------------------------------------

/// Parameters of `claim.add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimAddParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
    /// 一句关于机器状态的话，一行，1–500 字符。
    #[schemars(length(min = 1, max = 500))]
    pub text: String,
    /// 能证明它的检验定义，相对于工位的 `/work`。
    pub check: String,
    /// 动手之前的检查点，例如 `c3`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

impl MethodParams for ClaimAddParams {
    fn example() -> Value {
        json!({"env": "dev", "text": "the firewall survives a power cut", "check": "check.yaml"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        let mut problems: Vec<String> = work_path_problem(params, "check").into_iter().collect();
        if let Some(text) = params.get("text").and_then(Value::as_str) {
            if text.trim().is_empty() || text.chars().any(char::is_control) {
                problems.push(
                    "/params/text: one line that is not empty, without control characters"
                        .to_string(),
                );
            }
        }
        problems
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimAddResult {
    pub id: String,
}

/// Parameters of `claim.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimListParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
}

impl MethodParams for ClaimListParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Parameters of `claim.withdraw`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimWithdrawParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
    /// 声明的编号，例如 `k1`。
    #[schemars(regex(pattern = "^k[1-9][0-9]{0,8}$"))]
    pub id: String,
}

impl MethodParams for ClaimWithdrawParams {
    fn example() -> Value {
        json!({"env": "dev", "id": "k1"})
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimWithdrawResult {
    pub id: String,
    pub withdrawn_at: String,
}

/// What a claim comes to, from the evidence there is. Never stated by
/// whoever made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClaimEffect {
    Caused,
    AlreadyTrue,
    Refuted,
    Regressed,
    /// No conclusive verdict of the check as it is now on the current
    /// state, or it passes and nothing says what it came to before.
    NoEvidence,
    /// Would be `caused` or `already_true`, but no person has confirmed the
    /// check.
    UnconfirmedCheck,
}

impl ClaimEffect {
    /// What a claim comes to when its check came to `head` on the current
    /// state and to `baseline` on the state before the work (MC contract
    /// item 25). Bad news does not wait for a confirmation.
    pub fn of(head: Option<Verdict>, baseline: Option<Verdict>, confirmed: bool) -> ClaimEffect {
        match (head, baseline) {
            (Some(Verdict::Fail), Some(Verdict::Pass)) => ClaimEffect::Regressed,
            (Some(Verdict::Fail), _) => ClaimEffect::Refuted,
            (Some(Verdict::Pass), Some(Verdict::Pass | Verdict::Fail)) if !confirmed => {
                ClaimEffect::UnconfirmedCheck
            }
            (Some(Verdict::Pass), Some(Verdict::Fail)) => ClaimEffect::Caused,
            (Some(Verdict::Pass), Some(Verdict::Pass)) => ClaimEffect::AlreadyTrue,
            _ => ClaimEffect::NoEvidence,
        }
    }
}

/// How many claims (not withdrawn) come to what.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimCounts {
    pub caused: u32,
    pub already_true: u32,
    pub refuted: u32,
    pub regressed: u32,
    pub no_evidence: u32,
    pub unconfirmed_check: u32,
}

impl ClaimCounts {
    pub fn add(&mut self, effect: ClaimEffect) {
        *match effect {
            ClaimEffect::Caused => &mut self.caused,
            ClaimEffect::AlreadyTrue => &mut self.already_true,
            ClaimEffect::Refuted => &mut self.refuted,
            ClaimEffect::Regressed => &mut self.regressed,
            ClaimEffect::NoEvidence => &mut self.no_evidence,
            ClaimEffect::UnconfirmedCheck => &mut self.unconfirmed_check,
        } += 1;
    }
}

/// One claim, with what the evidence makes of it now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimInfo {
    pub id: String,
    pub text: String,
    pub check: String,
    /// 检验文件现在的内容的 SHA-256；读不出时是 `null`。
    pub check_sha256: Option<String>,
    pub base: Option<String>,
    /// 谁说的：`agent` 或 `user`。
    pub by: crate::Actor,
    pub at: String,
    pub effect: ClaimEffect,
    /// 这份检验在当前状态上最新的一次判定。
    pub head: Option<VerdictSide>,
    /// 这份检验在动手之前的状态上的判定。
    pub baseline: Option<VerdictSide>,
    pub check_confirmed: bool,
    /// 探测是否证明过这份检验查得出毛病；没有探测过、或没有结论时是 `null`。
    pub sensitive: Option<bool>,
    /// 是否已撤回；撤回的不进计数。
    pub withdrawn: bool,
    /// 撤回的时间与谁；没有撤回时两项都没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn_by: Option<crate::Actor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimListResult {
    pub claims: Vec<ClaimInfo>,
    pub counts: ClaimCounts,
}

// ---------------------------------------------------------------------------
// check.confirm, check.status
// ---------------------------------------------------------------------------

/// Parameters of `check.confirm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckConfirmParams {
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: String,
    /// 检验定义的路径，相对于工位的 `/work`。
    pub path: String,
    /// 给人看过的那份内容的 SHA-256；与现在的内容不同时拒绝。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[0-9a-f]{64}$"))]
    pub sha256: Option<String>,
}

impl MethodParams for CheckConfirmParams {
    fn example() -> Value {
        json!({"env": "dev", "path": "check.yaml"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        work_path_problem(params, "path").into_iter().collect()
    }
}

/// Parameters of `check.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckStatusParams {
    /// 工位名；省略规则同 `env.status`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: Option<String>,
    /// 检验定义的路径，相对于工位的 `/work`。
    pub path: String,
}

impl MethodParams for CheckStatusParams {
    fn example() -> Value {
        json!({"env": "dev", "path": "check.yaml"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        work_path_problem(params, "path").into_iter().collect()
    }
}

/// Whether a person has confirmed a check file as it is now: the result of
/// `check.status` and of `check.confirm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckStatusResult {
    /// 文件现在的内容的 SHA-256。
    pub sha256: String,
    /// 现在的内容是否由人确认过。
    pub confirmed: bool,
    /// 最近一次确认的内容；从没确认过时是 `null`。
    pub confirmed_sha256: Option<String>,
    pub confirmed_at: Option<String>,
    /// 确认过，但之后文件改了。
    pub changed_since_confirmed: bool,
}

/// Parameters of `check.show`.
pub type CheckShowParams = CheckStatusParams;

/// The content of a check file, for a person to read before confirming it,
/// and the content confirmed last when that is another. Neither is ever
/// shortened: a file too large to show whole is refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CheckShowResult {
    #[serde(flatten)]
    pub status: CheckStatusResult,
    /// 文件现在的内容，全文。
    pub content: String,
    /// 最近一次确认的内容，全文；与现在的相同、从没确认过、或留底不在了时是 `null`。
    pub confirmed_content: Option<String>,
}

/// Which part of a comparison or a probe a verdict was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PairRole {
    /// The state before the work.
    Base,
    /// The state after it.
    Head,
    /// A probe's run without the defect.
    Control,
    /// A probe's run with it: meant to fail.
    Defect,
}

/// The comparison or probe a piece of evidence belongs to, in
/// `evidence.list` and `evidence.get`: the evidence itself does not say it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidencePair {
    /// 对照或探测的记录的编号，例如 `x1`；同一对的两份证据相同。
    pub id: String,
    pub role: PairRole,
    /// 同一对里另一份证据的编号；没有时是 `null`。
    pub other: Option<String>,
    /// 对照的结论；探测没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<CompareEffect>,
    /// 探测的结论；对照没有这一项，探测没有结论时也没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitive: Option<bool>,
}

/// `format` of the file beside a check that says what belongs to it.
pub const CHECK_META_FORMAT: &str = "sysemble.dev/check-meta/v1";

/// What that file is called.
pub const CHECK_META_FILE: &str = "meta.json";

/// The defect script that `meta`, the text of the [`CHECK_META_FILE`] beside
/// the check file `check` (a path under `/work`), names for it, as a path
/// under `/work`; otherwise what is wrong.
pub fn defect_of_meta(check: &str, meta: &[u8]) -> Result<String, String> {
    let meta: Value = serde_json::from_slice(meta).map_err(|error| error.to_string())?;
    let text = |field: &str| meta.get(field).and_then(Value::as_str);
    if text("format") != Some(CHECK_META_FORMAT) {
        return Err(format!("`format` is not `{CHECK_META_FORMAT}`"));
    }
    let (directory, file) = check.rsplit_once('/').unwrap_or(("", check));
    // The same property may be judged in other forms: from outside, and on a
    // workspace itself. The defect is the same.
    if ["check", "outside_check", "workspace_check"]
        .iter()
        .all(|field| text(field) != Some(file))
    {
        return Err(format!("it is about another check than `{file}`"));
    }
    let defect = text("defect").ok_or("it names no `defect`")?;
    if !is_work_relative_path(defect) {
        return Err("`defect` is not a path beside the check".to_string());
    }
    Ok(if directory.is_empty() {
        defect.to_string()
    } else {
        format!("{directory}/{defect}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: [Option<Verdict>; 4] = [
        None,
        Some(Verdict::Pass),
        Some(Verdict::Fail),
        Some(Verdict::Inconclusive),
    ];

    #[test]
    fn two_verdicts_make_one_of_four_effects_and_anything_less_is_inconclusive() {
        use Verdict::{Fail, Pass};
        for base in V {
            for head in V {
                let expected = match (base, head) {
                    (Some(Fail), Some(Pass)) => CompareEffect::Caused,
                    (Some(Pass), Some(Pass)) => CompareEffect::AlreadyTrue,
                    (Some(Pass), Some(Fail)) => CompareEffect::Regressed,
                    (Some(Fail), Some(Fail)) => CompareEffect::Refuted,
                    _ => CompareEffect::Inconclusive,
                };
                assert_eq!(CompareEffect::of(base, head), expected, "{base:?} {head:?}");
            }
        }
    }

    #[test]
    fn a_claim_needs_both_sides_to_be_good_news_and_one_to_be_bad() {
        use Verdict::{Fail, Inconclusive, Pass};
        let of = ClaimEffect::of;
        assert_eq!(of(Some(Pass), Some(Fail), true), ClaimEffect::Caused);
        assert_eq!(of(Some(Pass), Some(Pass), true), ClaimEffect::AlreadyTrue);
        for before in [Fail, Pass] {
            assert_eq!(
                of(Some(Pass), Some(before), false),
                ClaimEffect::UnconfirmedCheck
            );
        }
        for confirmed in [true, false] {
            assert_eq!(
                of(Some(Fail), Some(Pass), confirmed),
                ClaimEffect::Regressed
            );
            for before in [None, Some(Fail), Some(Inconclusive)] {
                assert_eq!(of(Some(Fail), before, confirmed), ClaimEffect::Refuted);
            }
            for before in [None, Some(Inconclusive)] {
                assert_eq!(of(Some(Pass), before, confirmed), ClaimEffect::NoEvidence);
            }
            for before in V {
                assert_eq!(of(None, before, confirmed), ClaimEffect::NoEvidence);
                assert_eq!(
                    of(Some(Inconclusive), before, confirmed),
                    ClaimEffect::NoEvidence
                );
            }
        }
    }

    #[test]
    fn a_defect_script_names_and_describes_itself_in_its_first_comments() {
        let good = b"#!/bin/sh\n# defect: no-firewall\n#breaks: rules gone\nrm /x\n";
        assert_eq!(
            parse_defect_header(good).unwrap(),
            ("no-firewall".to_string(), "rules gone".to_string())
        );
        for (bad, about) in [
            ("#!/bin/sh\nrm /x\n", "defect"),
            ("rm /x\n# defect: late\n# breaks: x\n", "no `# defect"),
            ("# defect: No Name\n# breaks: x\n", "must match"),
            ("# defect: a\n", "breaks"),
            ("# defect: a\n# breaks:\n", "breaks"),
        ] {
            let error = parse_defect_header(bad.as_bytes()).unwrap_err();
            assert!(error.contains(about), "{bad:?}: {error}");
        }
        assert!(parse_defect_header(&vec![b'#'; DEFECT_MAX_BYTES + 1]).is_err());
        assert!(parse_defect_header(b"# \xff\n").is_err());
    }

    #[test]
    fn the_file_beside_a_check_names_its_defect() {
        let meta = |change: Value| {
            let mut all = json!({"format": CHECK_META_FORMAT, "check": "check.yaml", "defect": "defect.sh", "security_baseline": true});
            for (field, value) in change.as_object().unwrap() {
                all[field] = value.clone();
            }
            all.to_string().into_bytes()
        };
        let good = meta(json!({}));
        assert_eq!(
            defect_of_meta("checks/a/check.yaml", &good).unwrap(),
            "checks/a/defect.sh"
        );
        assert_eq!(defect_of_meta("check.yaml", &good).unwrap(), "defect.sh");
        let both = meta(json!({"workspace_check": "check.workspace.yaml"}));
        for check in ["a/check.yaml", "a/check.workspace.yaml"] {
            assert_eq!(defect_of_meta(check, &both).unwrap(), "a/defect.sh");
        }
        let with_outside = meta(json!({"outside_check": "check.outside.yaml"}));
        assert_eq!(
            defect_of_meta("a/check.outside.yaml", &with_outside).unwrap(),
            "a/defect.sh"
        );
        assert!(defect_of_meta("a/check.outside.yaml", &good).is_err());
        for (check, bad) in [
            ("a/other.yaml", good.clone()),
            ("a/check.yaml", meta(json!({"format": "x"}))),
            ("a/check.yaml", meta(json!({"defect": null}))),
            ("a/check.yaml", meta(json!({"defect": "../../x.sh"}))),
            ("a/check.yaml", meta(json!({"defect": "/x.sh"}))),
            ("a/check.yaml", b"{".to_vec()),
        ] {
            assert!(defect_of_meta(check, &bad).is_err());
        }
    }
}
