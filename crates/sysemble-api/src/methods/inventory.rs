//! The software inventory of a sealed copy (design 0036): the `sbom` step of
//! a check, what the evidence says of it, and `evidence.sbom_diff`.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::check::{CheckDefinition, CheckStep};
use super::MethodParams;

/// At most this many names in each list of `expect`.
pub const SBOM_NAMES_MAX: usize = 256;

/// What an inventory is and what is not in it, in the words that go with
/// every one of them.
pub const SBOM_STATEMENT: &str = "This is what the package manager of the running sealed copy reported. Files copied in by hand, the contents of containers and the packages of language package managers (pip, npm, cargo and the like) are not in it.";

/// `sbom`: ask the package managers of the running target what is
/// installed. The queries are the tool's own; none is taken from the check.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SbomStep {
    /// `check/v2`：被测机名；只有一台时可以省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 对清单的期望；不写时这一步只记录，从不判为不通过。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<SbomExpect>,
}

/// Names that must, or must not, be among the installed packages. A name is
/// compared whole, as the package manager writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SbomExpect {
    /// 这些名字的软件包一个都不能装着。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub absent: Vec<String>,
    /// 这些名字的软件包都要装着。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub present: Vec<String>,
}

/// The way the queries went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SbomVia {
    /// As every other command of the check goes there, without a machine
    /// between: into a sealed copy of a workspace, or from the tool in the
    /// machine that runs the target.
    Guest,
    /// The checker machine of a sealed verdict, over the target's SSH.
    Checker,
}

/// One package manager that was asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SbomSource {
    /// `dpkg`、`rpm`、`pacman` 或 `apk`。
    pub name: String,
    /// 它报告的、写进清单的软件包数。
    pub packages: u32,
    /// 它列出而没有写进清单的条数：只剩配置文件的 dpkg 包、rpm 库里的签名公钥。
    pub left_out: u32,
    /// 实际问的那条命令。
    pub query: String,
    /// 它的原始输出的 SHA-256；原文在这一步的 `sbom/` 目录里。
    pub output_sha256: String,
}

/// What the evidence of an `sbom` step says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SbomRecord {
    /// 清单文件（CycloneDX 1.5 JSON）在证据目录里的路径；自测不留文件，是 `null`。
    pub file: Option<String>,
    /// 清单文件的 SHA-256。
    pub sha256: String,
    /// 清单里有多少个软件包。
    pub components: u32,
    /// 系统自己在 os-release 里写的名字；没有这个文件时是 `null`。
    pub os: Option<String>,
    pub sources: Vec<SbomSource>,
    pub via: SbomVia,
    /// 这份清单是什么、里面没有什么。
    pub statement: String,
}

fn name_problems(field: &str, names: &[String], problems: &mut Vec<String>) {
    if names.len() > SBOM_NAMES_MAX {
        problems.push(format!(
            "{field}: {} names; at most {SBOM_NAMES_MAX}",
            names.len()
        ));
    }
    let mut seen = BTreeSet::new();
    for name in names {
        if name.is_empty()
            || name
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '*' | '?'))
        {
            problems.push(format!(
                "{field}: {name:?} is not the name of a package (whole names only, no patterns)"
            ));
        } else if !seen.insert(name) {
            problems.push(format!("{field}: `{name}` is written twice"));
        }
    }
}

impl SbomStep {
    /// Whether the step can fail, which makes it an assertion.
    pub fn asserts(&self) -> bool {
        self.expect.is_some()
    }

    /// What is wrong with the step at `field` (`steps[3]`).
    pub fn problems(&self, field: &str) -> Vec<String> {
        let mut problems = Vec::new();
        let Some(expect) = &self.expect else {
            return problems;
        };
        let field = format!("{field}.sbom.expect");
        if expect.absent.is_empty() && expect.present.is_empty() {
            problems.push(format!(
                "{field}: write `absent`, `present` or both, or leave `expect` out"
            ));
        }
        name_problems(&format!("{field}.absent"), &expect.absent, &mut problems);
        name_problems(&format!("{field}.present"), &expect.present, &mut problems);
        for name in &expect.absent {
            if expect.present.contains(name) {
                problems.push(format!("{field}: `{name}` is in `absent` and in `present`"));
            }
        }
        problems
    }
}

/// One inventory for each target: a second step on the same one would have
/// to write over the first one's file.
pub(super) fn repeated_step(
    check: &CheckDefinition,
    index: usize,
    step: &SbomStep,
) -> Option<String> {
    let earlier = check.steps[..index]
        .iter()
        .position(|other| matches!(other, CheckStep::Sbom(other) if other.target == step.target))?;
    Some(format!(
        "steps[{index}].sbom: steps[{earlier}] takes the inventory of this target already; one check takes one of each"
    ))
}

/// Parameters of `evidence.sbom_diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceSbomDiffParams {
    /// 之前的那条证据。
    #[schemars(regex(pattern = "^e[1-9][0-9]*$"))]
    pub base: String,
    /// 之后的那条证据。
    #[schemars(regex(pattern = "^e[1-9][0-9]*$"))]
    pub head: String,
    /// 比哪一台被测机的清单；证据里不止一份时必须写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

impl MethodParams for EvidenceSbomDiffParams {
    fn example() -> Value {
        json!({"base": "e1", "head": "e2"})
    }
}

/// The inventory one side of a comparison has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SbomSide {
    pub evidence: String,
    /// 清单文件在证据目录里的路径。
    pub file: String,
    pub sha256: String,
    pub components: u32,
    pub os: Option<String>,
}

/// A package that only one side has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SbomPackage {
    pub name: String,
    pub version: String,
    pub purl: String,
}

/// A package that both sides have, in different versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SbomChange {
    pub name: String,
    pub from: String,
    pub to: String,
    /// 体系结构；包管理器没有报告时是 `null`。
    pub arch: Option<String>,
}

/// Result of `evidence.sbom_diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceSbomDiffResult {
    pub base: SbomSide,
    pub head: SbomSide,
    pub added: Vec<SbomPackage>,
    pub removed: Vec<SbomPackage>,
    pub changed: Vec<SbomChange>,
    /// 两边完全相同的软件包数。
    pub same: u32,
    /// 这份比较说的是什么、里面没有什么。
    pub statement: String,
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
    fn a_step_is_read_and_is_an_assertion_only_with_an_expectation() {
        let plain = check(json!([{"boot": {}}, {"sbom": {}}]));
        assert_eq!(plain.problems(&target()), Vec::<String>::new());
        assert_eq!(plain.steps[1].kind(), StepKind::Sbom);
        assert!(!plain.has_assert());
        assert_eq!(
            serde_json::to_value(&plain.steps[1]).unwrap(),
            json!({"sbom": {}})
        );
        let expecting = check(json!([{"boot": {}}, {"sbom": {"expect": {"absent": ["telnetd"]}}}]));
        assert_eq!(expecting.problems(&target()), Vec::<String>::new());
        assert!(expecting.has_assert());
        // The queries are not the check's to give.
        for bad in [json!({"command": "id"}), json!({"expect": {"max": 3}})] {
            let whole = json!({
                "apiVersion": CHECK_API_VERSION, "target": "target.yaml",
                "steps": [{"boot": {}}, {"sbom": bad}],
            });
            assert!(serde_json::from_value::<CheckDefinition>(whole).is_err());
        }
    }

    #[test]
    fn what_cannot_be_expected_is_refused_before_anything_starts() {
        for (expect, words) in [
            (json!({}), "write `absent`, `present` or both"),
            (json!({"absent": [""]}), "is not the name of a package"),
            (json!({"present": ["lib*"]}), "no patterns"),
            (json!({"present": ["a", "a"]}), "written twice"),
            (
                json!({"absent": ["a"], "present": ["a"]}),
                "in `absent` and in `present`",
            ),
            (
                json!({"absent": (0..=SBOM_NAMES_MAX).map(|n| format!("p{n}")).collect::<Vec<_>>()}),
                "at most 256",
            ),
        ] {
            let problems =
                check(json!([{"boot": {}}, {"sbom": {"expect": expect}}])).problems(&target());
            assert_eq!(problems.len(), 1, "{expect}: {problems:?}");
            assert!(problems[0].starts_with("steps[1].sbom.expect"));
            assert!(problems[0].contains(words), "{expect}: {problems:?}");
        }
        let twice = check(json!([{"boot": {}}, {"sbom": {}}, {"sbom": {}}])).problems(&target());
        assert_eq!(twice.len(), 1);
        assert!(
            twice[0].contains("steps[1] takes the inventory"),
            "{twice:?}"
        );
        let named = check(json!([{"boot": {}}, {"sbom": {"target": "main"}}])).problems(&target());
        assert!(named[0].contains("only written in"), "{named:?}");
    }

    #[test]
    fn each_of_several_targets_may_have_its_own() {
        let definition: CheckDefinition = serde_json::from_value(json!({
            "apiVersion": CHECK_API_VERSION_V2,
            "targets": {"a": "a.yaml", "b": "b.yaml"},
            "steps": [
                {"boot": {"target": "a"}}, {"boot": {"target": "b"}},
                {"sbom": {"target": "a"}}, {"sbom": {"target": "b"}},
            ],
        }))
        .unwrap();
        let targets = [("a".to_string(), target()), ("b".to_string(), target())].into();
        assert_eq!(definition.problems_with(&targets), Vec::<String>::new());
        assert_eq!(definition.steps[3].target(), Some("b"));
    }

    #[test]
    fn examples_deserialize_into_their_types() {
        serde_json::from_value::<EvidenceSbomDiffParams>(EvidenceSbomDiffParams::example())
            .unwrap();
    }
}
