//! Evidence that leaves the app (design 0032): `evidence.export` and
//! `evidence.sign`, and the mark a check file carries when it is a security
//! baseline check.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::evidence::EvidenceFile;
use super::MethodParams;

/// How serious a failed security baseline check is, in SARIF's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BaselineLevel {
    #[default]
    Error,
    Warning,
    Note,
}

impl BaselineLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            BaselineLevel::Error => "error",
            BaselineLevel::Warning => "warning",
            BaselineLevel::Note => "note",
        }
    }
}

/// `security_baseline` of a check definition: the check states one security
/// requirement. Running the check does not look at it; the export does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecurityBaseline {
    /// 规则的编号，跨版本不变，例如 `ssh-no-root-login`；SARIF 里的 `ruleId`。
    pub id: String,
    /// 一句话说明这条要求。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// 不满足时有多严重，默认 `error`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<BaselineLevel>,
}

/// What `evidence.export` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// The whole bundle.
    #[default]
    Bundle,
    /// `junit.xml` alone.
    Junit,
    /// `results.sarif` alone.
    Sarif,
}

impl ExportFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            ExportFormat::Bundle => "bundle",
            ExportFormat::Junit => "junit",
            ExportFormat::Sarif => "sarif",
        }
    }
}

/// The language of the report. One more than the tool itself speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReportLang {
    En,
    Zh,
    Es,
}

impl From<crate::Lang> for ReportLang {
    fn from(lang: crate::Lang) -> Self {
        match lang {
            crate::Lang::En => ReportLang::En,
            crate::Lang::Zh => ReportLang::Zh,
        }
    }
}

/// Parameters of `evidence.export`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceExportParams {
    #[schemars(regex(pattern = "^e[1-9][0-9]*$"))]
    pub id: String,
    /// 写到哪个目录（宿主路径，相对路径以调用者所在的目录为准）；要么还不存在，要么是空的。
    #[schemars(length(min = 1))]
    pub out: String,
    /// 默认 `bundle`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ExportFormat>,
    /// 报告用的语言；不给就用请求的语言。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<ReportLang>,
}

impl MethodParams for EvidenceExportParams {
    fn example() -> Value {
        json!({"id": "e1", "out": "/tmp/sysemble-example/evidence-e1"})
    }
}

/// Result of `evidence.export`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceExportResult {
    pub id: String,
    /// 写好的目录的绝对路径。
    pub dir: String,
    pub format: ExportFormat,
    /// 写了哪些文件，相对于 `dir`。
    pub files: Vec<EvidenceFile>,
    /// 清单 `MANIFEST.sha256` 自己的摘要；只有 `bundle` 有。签的就是它。
    pub manifest_sha256: Option<String>,
}

/// Parameters of `evidence.sign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceSignParams {
    /// `evidence.export` 写出的目录。
    #[schemars(length(min = 1))]
    pub dir: String,
    /// 公钥文件（`.pub`），或旁边有 `.pub` 的钥匙文件。运行时只读公钥；签名由用户自己的 `ssh-keygen` 做。
    #[schemars(length(min = 1))]
    pub key: String,
    /// 签名人写进 `SIGNERS` 的名字；不给就用公钥里的注释。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 200))]
    pub identity: Option<String>,
}

impl MethodParams for EvidenceSignParams {
    fn example() -> Value {
        json!({"dir": "/tmp/sysemble-example/evidence-e1", "key": "/tmp/sysemble-example/id_ed25519.pub"})
    }
}

/// What signing produced: the result of the job that waited for approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceSignResult {
    pub evidence: String,
    pub dir: String,
    pub manifest_sha256: String,
    /// 签名文件的绝对路径。
    pub signature: String,
    /// 签名人名单文件的绝对路径。
    pub signers: String,
    pub identity: String,
    /// `SHA256:…`，与 `ssh-keygen -l` 给的一样。
    pub key_fingerprint: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CheckDefinition;

    #[test]
    fn examples_deserialize_into_their_types() {
        serde_json::from_value::<EvidenceExportParams>(EvidenceExportParams::example()).unwrap();
        serde_json::from_value::<EvidenceSignParams>(EvidenceSignParams::example()).unwrap();
    }

    #[test]
    fn a_check_may_carry_the_mark_and_need_not() {
        let plain = json!({
            "apiVersion": crate::CHECK_API_VERSION,
            "target": "target.yaml",
            "steps": [{"boot": {}}],
        });
        let read: CheckDefinition = serde_json::from_value(plain.clone()).unwrap();
        assert_eq!(read.security_baseline, None);
        assert_eq!(serde_json::to_value(&read).unwrap(), plain);

        let mut marked = plain;
        marked["security_baseline"] = json!({"id": "ssh-no-root-login"});
        let read: CheckDefinition = serde_json::from_value(marked.clone()).unwrap();
        assert_eq!(read.security_baseline.unwrap().id, "ssh-no-root-login");
        marked["security_baseline"] = json!({"title": "no id"});
        assert!(serde_json::from_value::<CheckDefinition>(marked).is_err());
    }
}
