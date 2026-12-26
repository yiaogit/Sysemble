//! Evidence of a sealed verdict (`evidence.*`) and the manifest that goes
//! with it. M2 contract L10.
//!
//! One `verify.run` leaves one directory, `evidence/<id>/`, read-only once
//! written. Its digest is registered in the operation log; the manifest
//! inside it does not carry its own digest, because the manifest is part of
//! what is digested.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::check::{Reason, RunRecord, Tally, Verdict};
use super::target::Arch;
use super::MethodParams;

/// The operation-log method name under which a digest is registered. It is
/// not a method anyone can call; only the runtime appends it.
pub const EVIDENCE_SEAL_METHOD: &str = "evidence.seal";

/// File name of the manifest inside an evidence directory.
pub const EVIDENCE_MANIFEST_FILE: &str = "manifest.json";

/// Whether `id` looks like an evidence id: `e` and a positive integer.
pub fn is_evidence_id(id: &str) -> bool {
    id.strip_prefix('e').is_some_and(|digits| {
        !digits.is_empty()
            && !digits.starts_with('0')
            && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// The text whose SHA-256 is the digest of an evidence directory (L10,
/// "摘要怎么算").
///
/// `files` is every file under the directory as (relative path, SHA-256 of
/// the file in hex). The paths are sorted by their bytes; each file gives one
/// line, `<sha256><two spaces><path>\n`. The caller hashes the returned
/// text. Keeping the rule here, where it can be tested without a filesystem,
/// means the runtime that writes evidence and the one that verifies it
/// cannot disagree about it.
pub fn evidence_listing(files: &[(String, String)]) -> String {
    let mut sorted: Vec<&(String, String)> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut text = String::new();
    for (path, sha256) in sorted {
        text.push_str(sha256);
        text.push_str("  ");
        text.push_str(path);
        text.push('\n');
    }
    text
}

/// The `summary` field of the operation-log line that registers a digest.
/// For people only: the verdict that counts is the one in the manifest.
pub fn evidence_seal_summary(verdict: Verdict, workspace: &str) -> String {
    let verdict = match verdict {
        Verdict::Pass => "pass",
        Verdict::Fail => "fail",
        Verdict::Inconclusive => "inconclusive",
    };
    format!("verdict={verdict} workspace={workspace}")
}

// ---------------------------------------------------------------------------
// manifest.json
// ---------------------------------------------------------------------------

/// A file that went into the verdict, as registered before anything ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputFile {
    /// What the file was used as: `image`, `disk`, `key`, `copy_src`,
    /// `system`.
    pub role: InputRole,
    /// The path as written in the definitions, relative to `/work`.
    pub path: String,
    /// SHA-256, hex.
    pub sha256: String,
    pub size: u64,
}

/// What an input file was used as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputRole {
    Image,
    Disk,
    Key,
    CopySrc,
    /// A system's declaration, for an `audit` step.
    System,
}

/// The emulator a target ran in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmulatorInfo {
    /// The version string the emulator reports.
    pub version: String,
    /// The machine type it was started with.
    pub machine: String,
    /// How instructions were executed, for example `tcg`.
    pub accel: String,
    pub arch: Arch,
}

/// The helper a peer target of a verdict ran in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MachineHelper {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub sha256: String,
}

/// The host a verdict's peer target ran on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MachineHost {
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub build: String,
}

/// The display a verdict's peer target was given.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MachineDisplay {
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
}

/// The devices a verdict's peer target was given.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MachineDevices {
    #[serde(default)]
    pub disk: String,
    #[serde(default)]
    pub keyboard: String,
    #[serde(default)]
    pub pointer: String,
    #[serde(default)]
    pub serial: String,
    #[serde(default)]
    pub network: Option<String>,
}

/// The machine a `virtualized` verdict ran in (MP2 contract item 9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MachineRecord {
    #[serde(default)]
    pub helper: MachineHelper,
    #[serde(default)]
    pub host: MachineHost,
    #[serde(default = "machine_arch_default")]
    pub arch: Arch,
    #[serde(default)]
    pub cpus: u32,
    #[serde(default)]
    pub memory_mb: u64,
    #[serde(default)]
    pub display: MachineDisplay,
    #[serde(default)]
    pub devices: MachineDevices,
    #[serde(default)]
    pub boot: String,
    #[serde(default)]
    pub recognizer: String,
    /// SHA-256 of the disk that was judged, holes counted as zeros, when it
    /// was a workspace's own as of a checkpoint. Other verdicts have none,
    /// and neither has evidence from before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_sha256: Option<String>,
}

fn machine_arch_default() -> Arch {
    Arch::Aarch64
}

/// Everything the verdict rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceInputs {
    pub files: Vec<InputFile>,
    /// SHA-256 of the check definition as written.
    pub check_sha256: String,
    /// The check definition's file as the call named it, relative to
    /// `/work` (M4 contract revision 2). Evidence from before M4 has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_file: Option<String>,
    /// SHA-256 of the target definition as written, before redaction. The
    /// copy stored next to the manifest has passwords replaced.
    pub target_sha256: String,
    /// The base image the verifier ran, as `name:version`, and its digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_image_sha256: Option<String>,
    pub runtime_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emulator: Option<EmulatorInfo>,
}

/// What kind of environment the target ran in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceEnvironment {
    /// An emulated machine.
    Simulated,
    /// A peer target on the host, without a verifier.
    Virtualized,
}

/// Where the checked image came from, when the verdict is tied to a node
/// (design 0006 §3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceOrigin {
    pub workspace: String,
    /// The save point taken automatically before the verdict.
    pub checkpoint: Option<String>,
    pub stage: Option<String>,
}

/// The evidence registered just before this one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviousEvidence {
    pub id: String,
    pub digest: String,
}

/// The protection level of evidence. There is exactly one: a self-test
/// leaves no evidence, so a manifest that says anything else does not parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sealed {
    #[default]
    Sealed,
}

/// `manifest.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceManifest {
    /// `e1`, `e2`, …
    pub id: String,
    /// RFC 3339 UTC.
    pub created_at: String,
    /// The job that produced it.
    pub job: String,
    /// The workspace the verdict was asked from.
    pub workspace: String,
    pub inputs: EvidenceInputs,
    pub environment: EvidenceEnvironment,
    /// Always `sealed`: self-tests leave no evidence.
    pub protection: Sealed,
    pub origin: Option<EvidenceOrigin>,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
    pub tally: Tally,
    pub runs: Vec<RunRecord>,
    /// Approximate sources that were used, and anything that could not be
    /// obtained, one line each.
    pub limitations: Vec<String>,
    /// `null` for the first evidence ever registered.
    pub previous: Option<PreviousEvidence>,
    /// `check/v2`（N11）：每台被测机。`check/v1` 的证据没有这一项，它的一台在 `inputs` 里。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<TargetRecord>,
    /// `check/v2`：每个网络。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub networks: Vec<NetworkRecord>,
    /// 矩阵的一格（N10）：哪个任务的第几格、各键的取值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matrix: Option<MatrixLabel>,
    /// 二分的一步（N13）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bisect: Option<BisectLabel>,
    /// A baseline check's evidence: for which job, baseline and check (M4
    /// contract Q8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<super::BaselineLabel>,
    /// The machine a `virtualized` verdict ran in (MP2 contract item 9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineRecord>,
}

/// One target of a `check/v2` verdict (N11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetRecord {
    pub name: String,
    /// 定义原文的 SHA-256。
    pub definition_sha256: String,
    pub emulator: EmulatorInfo,
    /// 模拟器完整的命令行（含 `-rtc base=` 的实际取值）。
    pub argv: Vec<String>,
    /// 硬件时钟比真实时间快多少毫秒。
    pub clock_offset_ms: i64,
    /// 这台被测机在各网络上的网卡。
    pub interfaces: Vec<InterfaceRecord>,
}

/// One interface of a target on a named network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InterfaceRecord {
    pub net: String,
    pub mac: String,
}

/// One network of a `check/v2` verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetworkRecord {
    pub name: String,
    pub subnet: String,
}

/// Which matrix cell a piece of evidence is (N10, N11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MatrixLabel {
    pub job: String,
    pub cell: u32,
    pub cells: u32,
    /// 这一格各键的取值，键照矩阵里的写法（`<被测机名>.<字段>`，只有一台时也写全）。
    pub values: std::collections::BTreeMap<String, super::MatrixValue>,
}

impl MatrixLabel {
    /// The label of one cell from its settings.
    pub fn of(job: &str, cell: u32, cells: u32, settings: &[super::MatrixSetting]) -> Self {
        MatrixLabel {
            job: job.to_string(),
            cell,
            cells,
            values: settings
                .iter()
                .map(|setting| {
                    (
                        format!("{}.{}", setting.target, setting.field),
                        setting.value.clone(),
                    )
                })
                .collect(),
        }
    }
}

/// Which bisection step a piece of evidence is (N11, N13). The commit is
/// what the workspace reported; the tool did not check it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BisectLabel {
    pub job: String,
    pub commit: String,
    /// Always `workspace`.
    pub commit_source: String,
}

// ---------------------------------------------------------------------------
// evidence.list / evidence.get / evidence.verify
// ---------------------------------------------------------------------------

/// Parameters of `evidence.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceListParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 1000))]
    pub limit: Option<u32>,
}

impl MethodParams for EvidenceListParams {
    fn example() -> Value {
        json!({})
    }
}

/// One row of `evidence.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceSummary {
    pub id: String,
    pub created_at: String,
    pub workspace: String,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
    pub job: String,
    /// 判定时调用给的检验文件名（清单里的 `inputs.check_file`，M4 契约修订 4）；
    /// M4 之前的证据、以及清单读不了的，是 `null`。
    #[serde(default)]
    pub check_file: Option<String>,
    /// 这条证据登记在链上，但它的目录不在了、或清单读不了时，这里写明是哪一种；
    /// 这时上面几项来自链上那一行（`reason` 为空）。没有问题时为 `null`。
    #[serde(default)]
    pub problem: Option<String>,
    /// 这份证据属于哪一次对照或探测；普通的判定没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<super::EvidencePair>,
}

/// Result of `evidence.list`, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceListResult {
    pub evidence: Vec<EvidenceSummary>,
}

/// Parameters of `evidence.get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceGetParams {
    #[schemars(regex(pattern = "^e[1-9][0-9]*$"))]
    pub id: String,
}

impl MethodParams for EvidenceGetParams {
    fn example() -> Value {
        json!({"id": "e1"})
    }
}

/// One file of an evidence directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceFile {
    /// Relative to the evidence directory.
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// Result of `evidence.get`. The contents of the files are read by the
/// caller straight from `dir`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceGetResult {
    pub manifest: EvidenceManifest,
    pub files: Vec<EvidenceFile>,
    /// The digest registered in the operation log.
    pub digest: String,
    /// The evidence directory on the host.
    pub dir: String,
    /// 这份证据属于哪一次对照或探测；普通的判定没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<super::EvidencePair>,
}

/// Parameters of `evidence.verify`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceVerifyParams {
    /// 不给就核对全部。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^e[1-9][0-9]*$"))]
    pub id: Option<String>,
}

impl MethodParams for EvidenceVerifyParams {
    fn example() -> Value {
        json!({})
    }
}

/// Result of `evidence.verify` when everything matches. A mismatch is the
/// error `SYSEMBLE_INTEGRITY`, which lists the ids that do not match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceVerifyResult {
    /// The ids that were checked, oldest first.
    pub checked: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_ids() {
        for good in ["e1", "e2", "e10", "e4096"] {
            assert!(is_evidence_id(good), "{good}");
        }
        for bad in ["", "e", "e0", "e01", "E1", "t1", "e1a", "e-1", "e 1"] {
            assert!(!is_evidence_id(bad), "{bad}");
        }
    }

    #[test]
    fn the_listing_sorts_by_bytes_and_uses_two_spaces() {
        let files = vec![
            ("steps/2/stdout".to_string(), "bb".to_string()),
            ("manifest.json".to_string(), "aa".to_string()),
            ("frames/10.png".to_string(), "dd".to_string()),
            ("frames/2.png".to_string(), "cc".to_string()),
            ("check.yaml".to_string(), "ee".to_string()),
            ("Zed".to_string(), "ff".to_string()),
        ];
        // Byte order: uppercase before lowercase, `1` before `2`, so
        // `frames/10.png` comes before `frames/2.png`.
        assert_eq!(
            evidence_listing(&files),
            "ff  Zed\nee  check.yaml\ndd  frames/10.png\ncc  frames/2.png\naa  manifest.json\nbb  steps/2/stdout\n"
        );
        // The order the files are handed over in does not matter.
        let mut reversed = files.clone();
        reversed.reverse();
        assert_eq!(evidence_listing(&reversed), evidence_listing(&files));
        assert_eq!(evidence_listing(&[]), "");
    }

    #[test]
    fn a_change_to_any_file_or_any_name_changes_the_listing() {
        let files = vec![
            ("a".to_string(), "11".to_string()),
            ("b".to_string(), "22".to_string()),
        ];
        let base = evidence_listing(&files);
        let mut changed = files.clone();
        changed[1].1 = "23".to_string();
        assert_ne!(evidence_listing(&changed), base);
        let mut renamed = files.clone();
        renamed[1].0 = "c".to_string();
        assert_ne!(evidence_listing(&renamed), base);
        let mut added = files.clone();
        added.push(("c".to_string(), "33".to_string()));
        assert_ne!(evidence_listing(&added), base);
    }

    #[test]
    fn the_seal_summary_is_the_contracts() {
        assert_eq!(
            evidence_seal_summary(Verdict::Pass, "dev"),
            "verdict=pass workspace=dev"
        );
        assert_eq!(
            evidence_seal_summary(Verdict::Inconclusive, "build-7"),
            "verdict=inconclusive workspace=build-7"
        );
        assert_eq!(EVIDENCE_SEAL_METHOD, "evidence.seal");
    }

    #[test]
    fn a_manifest_round_trips() {
        let manifest = EvidenceManifest {
            id: "e1".to_string(),
            created_at: "2026-12-04T03:00:00Z".to_string(),
            job: "jabcdefghij".to_string(),
            workspace: "dev".to_string(),
            inputs: EvidenceInputs {
                files: vec![InputFile {
                    role: InputRole::Image,
                    path: "out/disk.img".to_string(),
                    sha256: "0".repeat(64),
                    size: 1024,
                }],
                check_file: Some("checks/boot.yaml".to_string()),
                check_sha256: "1".repeat(64),
                target_sha256: "2".repeat(64),
                base_image: Some("sysemble-vm:0.5.0".to_string()),
                base_image_sha256: Some("3".repeat(64)),
                runtime_version: "0.0.1".to_string(),
                emulator: Some(EmulatorInfo {
                    version: "10.0.13".to_string(),
                    machine: "q35".to_string(),
                    accel: "tcg".to_string(),
                    arch: Arch::X86_64,
                }),
            },
            environment: EvidenceEnvironment::Simulated,
            protection: Sealed::Sealed,
            origin: Some(EvidenceOrigin {
                workspace: "dev".to_string(),
                checkpoint: Some("c3".to_string()),
                stage: None,
            }),
            verdict: Verdict::Inconclusive,
            reason: Some(Reason::NoAssert),
            tally: Tally {
                pass: 0,
                fail: 0,
                inconclusive: 1,
            },
            runs: Vec::new(),
            limitations: vec!["wait --text was satisfied by recognition".to_string()],
            previous: None,
            targets: Vec::new(),
            networks: Vec::new(),
            matrix: None,
            bisect: None,
            baseline: None,
            machine: None,
        };
        let value = serde_json::to_value(&manifest).unwrap();
        assert_eq!(value["environment"], json!("simulated"));
        assert_eq!(value["protection"], json!("sealed"));
        assert_eq!(value["inputs"]["files"][0]["role"], json!("image"));
        assert_eq!(value["previous"], Value::Null);
        // The manifest never carries its own digest.
        assert!(value.get("digest").is_none());
        let back: EvidenceManifest = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(back, manifest);

        // Evidence is sealed or it is not evidence.
        let mut self_test = value;
        self_test["protection"] = json!("self_test");
        assert!(serde_json::from_value::<EvidenceManifest>(self_test).is_err());
    }

    #[test]
    fn method_results_round_trip() {
        let list = EvidenceListResult {
            evidence: vec![EvidenceSummary {
                id: "e1".to_string(),
                created_at: "2026-12-04T03:00:00Z".to_string(),
                workspace: "dev".to_string(),
                verdict: Verdict::Inconclusive,
                reason: Some(Reason::NoAccess),
                job: "jabcdefghij".to_string(),
                check_file: None,
                problem: None,
                pair: None,
            }],
        };
        let value = serde_json::to_value(&list).unwrap();
        assert_eq!(value["evidence"][0]["reason"], json!("no_access"));
        // Nothing wrong with it: the field is there and says so.
        assert_eq!(value["evidence"][0]["problem"], Value::Null);
        // A row written before the field existed still reads.
        let old: EvidenceSummary = serde_json::from_value(json!({
            "id": "e1", "created_at": "2026-12-04T03:00:00Z", "workspace": "dev",
            "verdict": "pass", "reason": null, "job": "jabcdefghij"
        }))
        .unwrap();
        assert_eq!(old.problem, None);
        assert_eq!(
            serde_json::from_value::<EvidenceListResult>(value).unwrap(),
            list
        );

        let verify = EvidenceVerifyResult {
            checked: vec!["e1".to_string(), "e2".to_string()],
        };
        let value = serde_json::to_value(&verify).unwrap();
        assert_eq!(
            serde_json::from_value::<EvidenceVerifyResult>(value).unwrap(),
            verify
        );

        let file = EvidenceFile {
            path: "frames/1.png".to_string(),
            size: 2048,
            sha256: "a".repeat(64),
        };
        let value = serde_json::to_value(&file).unwrap();
        assert_eq!(serde_json::from_value::<EvidenceFile>(value).unwrap(), file);
        for bad in ["e0", "1", "t1"] {
            let schema = serde_json::to_value(schemars::schema_for!(EvidenceGetParams)).unwrap();
            assert_eq!(
                schema["properties"]["id"]["pattern"],
                json!("^e[1-9][0-9]*$")
            );
            assert!(!is_evidence_id(bad));
        }
    }

    #[test]
    fn examples_deserialize_into_their_types() {
        serde_json::from_value::<EvidenceListParams>(EvidenceListParams::example()).unwrap();
        serde_json::from_value::<EvidenceGetParams>(EvidenceGetParams::example()).unwrap();
        serde_json::from_value::<EvidenceVerifyParams>(EvidenceVerifyParams::example()).unwrap();
    }

    const FULL_EMULATED_MANIFEST: &str = r#"{
  "id": "e7",
  "created_at": "2026-12-04T03:00:00.000Z",
  "job": "jabcdefghij",
  "workspace": "dev",
  "inputs": {
    "files": [
      {
        "role": "image",
        "path": "out/disk.img",
        "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
        "size": 1024
      },
      {
        "role": "disk",
        "path": "out/data.img",
        "sha256": "1111111111111111111111111111111111111111111111111111111111111111",
        "size": 2048
      },
      {
        "role": "key",
        "path": "id_ed25519",
        "sha256": "2222222222222222222222222222222222222222222222222222222222222222",
        "size": 32
      },
      {
        "role": "copy_src",
        "path": "tools/run.sh",
        "sha256": "3333333333333333333333333333333333333333333333333333333333333333",
        "size": 10
      }
    ],
    "check_sha256": "4444444444444444444444444444444444444444444444444444444444444444",
    "check_file": "checks/boot.yaml",
    "target_sha256": "5555555555555555555555555555555555555555555555555555555555555555",
    "base_image": "sysemble-vm:0.5.0",
    "base_image_sha256": "6666666666666666666666666666666666666666666666666666666666666666",
    "runtime_version": "0.0.1",
    "emulator": {
      "version": "9",
      "machine": "q35",
      "accel": "tcg",
      "arch": "x86_64"
    }
  },
  "environment": "simulated",
  "protection": "sealed",
  "origin": {
    "workspace": "dev",
    "checkpoint": "c2",
    "stage": "login"
  },
  "verdict": "inconclusive",
  "reason": "cancelled",
  "tally": {
    "pass": 1,
    "fail": 0,
    "inconclusive": 1
  },
  "runs": [
    {
      "run": 1,
      "verdict": "inconclusive",
      "reason": "cancelled",
      "steps": [
        {
          "index": 2,
          "kind": "assert",
          "params": {
            "exec": "true"
          },
          "verdict": "inconclusive",
          "reason": "approximate_only",
          "detail": "a detail",
          "started_at": "2026-12-04T03:00:01.000Z",
          "finished_at": "2026-12-04T03:00:02.000Z",
          "source": "ocr",
          "frames": [
            1,
            2
          ],
          "serial_range": {
            "start": 0,
            "end": 12
          },
          "exit_code": 0,
          "target": "main",
          "fault": {
            "kind": "memory",
            "readback": [
              "512 MiB"
            ],
            "released": {
              "at": "2026-12-04T03:00:03.000Z",
              "before_mb": 256,
              "after_mb": 512
            }
          },
          "probe": {
            "net": "lan",
            "address": "10.0.0.2",
            "port": 22,
            "outcome": "open",
            "elapsed_ms": 5
          }
        }
      ]
    }
  ],
  "limitations": [
    "one limitation",
    "another limitation"
  ],
  "previous": {
    "id": "e6",
    "digest": "7777777777777777777777777777777777777777777777777777777777777777"
  },
  "targets": [
    {
      "name": "main",
      "definition_sha256": "8888888888888888888888888888888888888888888888888888888888888888",
      "emulator": {
        "version": "9",
        "machine": "q35",
        "accel": "tcg",
        "arch": "x86_64"
      },
      "argv": [
        "qemu-system-aarch64",
        "-m",
        "512"
      ],
      "clock_offset_ms": 0,
      "interfaces": [
        {
          "net": "lan",
          "mac": "02:00:00:00:00:02"
        }
      ]
    }
  ],
  "networks": [
    {
      "name": "lan",
      "subnet": "10.0.0.0/24"
    }
  ],
  "matrix": {
    "job": "jabcdefghij",
    "cell": 2,
    "cells": 4,
    "values": {
      "main.cpus": 2,
      "main.memory_mb": 512
    }
  },
  "bisect": {
    "job": "jabcdefghij",
    "commit": "abc123",
    "commit_source": "workspace"
  },
  "baseline": {
    "job": "jabcdefghij",
    "name": "mini",
    "check": "ok"
  }
}"#;

    #[test]
    fn an_emulated_manifest_serializes_to_the_same_bytes_as_before() {
        let manifest: EvidenceManifest = serde_json::from_str(FULL_EMULATED_MANIFEST).unwrap();
        assert_eq!(manifest.environment, EvidenceEnvironment::Simulated);
        assert!(manifest.machine.is_none());
        assert!(manifest.inputs.base_image.is_some());
        assert!(manifest.inputs.base_image_sha256.is_some());
        assert!(manifest.inputs.emulator.is_some());
        assert_eq!(manifest.targets.len(), 1);
        assert_eq!(manifest.networks.len(), 1);
        assert!(manifest.matrix.is_some());
        assert!(manifest.bisect.is_some());
        assert!(manifest.baseline.is_some());
        assert_eq!(
            serde_json::to_string_pretty(&manifest).unwrap().as_bytes(),
            FULL_EMULATED_MANIFEST.as_bytes()
        );
    }

    #[test]
    fn an_old_manifest_without_the_new_fields_still_reads() {
        let old = include_str!(
            "../../../../apps/desktop/src-tauri/tests/fixtures/evidence-manifest.json"
        );
        let manifest: EvidenceManifest = serde_json::from_str(old).unwrap();
        assert_eq!(manifest.id, "e3");
        assert_eq!(manifest.environment, EvidenceEnvironment::Simulated);
        assert_eq!(
            manifest.inputs.base_image.as_deref(),
            Some("sysemble-vm:0.5.0")
        );
        assert!(manifest.inputs.emulator.is_some());
        assert!(manifest.machine.is_none());
        assert!(manifest.targets.is_empty());
        assert!(manifest.networks.is_empty());
        assert!(manifest.matrix.is_none());
        assert!(serde_json::to_value(&manifest)
            .unwrap()
            .get("machine")
            .is_none());
    }
}
