//! What can be carried to another machine and back into one: images,
//! checkpoints as replay states, and running a verdict again from them
//! (`image.*`, `checkpoint.*`, `state.*`, `verify.replay`). Design 0034.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::MethodParams;

/// Whether `id` looks like a replay state's: `rs-` and 12 hex digits.
pub fn is_state_id(id: &str) -> bool {
    id.strip_prefix("rs-").is_some_and(|digits| {
        digits.len() == 12
            && digits
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn not_empty(params: &Value, fields: &[&str]) -> Vec<String> {
    fields
        .iter()
        .filter(|field| params.get(**field).and_then(Value::as_str) == Some(""))
        .map(|field| format!("/params/{field}: must not be empty"))
        .collect()
}

/// Parameters of `image.export`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImageExportParams {
    /// 镜像的引用（`名字:x.y.z`），或一块原始盘的路径（含 `/`）。
    pub image: String,
    /// 写到哪个文件；已经存在时不覆盖。
    pub out: String,
    /// 只用于原始盘：在另一台机器上叫什么（`名字:x.y.z`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 只用于原始盘：它的架构；缺省与宿主相同。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
}

impl MethodParams for ImageExportParams {
    fn example() -> Value {
        json!({"image": "sysemble-vm:0.5.0", "out": "/tmp/sysemble-vm-0.5.0.tar"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        not_empty(params, &["image", "out"])
    }
}

/// Parameters of `image.import`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImageImportParams {
    /// `image.export` 写出的文件。
    pub file: String,
}

impl MethodParams for ImageImportParams {
    fn example() -> Value {
        json!({"file": "/tmp/sysemble-vm-0.5.0.tar"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        not_empty(params, &["file"])
    }
}

/// Parameters of `checkpoint.export`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckpointExportParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 检查点编号。
    pub checkpoint: String,
    /// 写到哪个文件；已经存在时不覆盖。
    pub out: String,
}

impl MethodParams for CheckpointExportParams {
    fn example() -> Value {
        json!({"env": "dev", "checkpoint": "c3", "out": "/tmp/dev-c3.tar"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        not_empty(params, &["out"])
    }
}

/// Parameters of `checkpoint.import`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckpointImportParams {
    /// `checkpoint.export` 写出的文件。
    pub file: String,
}

impl MethodParams for CheckpointImportParams {
    fn example() -> Value {
        json!({"file": "/tmp/dev-c3.tar"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        not_empty(params, &["file"])
    }
}

/// Parameters of `state.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StateListParams {}

impl MethodParams for StateListParams {
    fn example() -> Value {
        json!({})
    }
}

/// Parameters of `state.rm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StateRmParams {
    /// 重放状态的编号：`rs-` 加 12 位十六进制。
    pub state: String,
}

impl MethodParams for StateRmParams {
    fn example() -> Value {
        json!({"state": "rs-0123456789ab"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        state_id_check(params)
    }
}

fn state_id_check(params: &Value) -> Vec<String> {
    match params.get("state").and_then(Value::as_str) {
        Some(id) if !is_state_id(id) => vec![format!(
            "/params/state: `{id}` is not a replay state's id (`rs-` and 12 hex digits)"
        )],
        _ => Vec::new(),
    }
}

/// Parameters of `verify.replay`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerifyReplayParams {
    /// 导出的证据包的目录。
    pub bundle: String,
    /// 重放状态的编号（`checkpoint.import` 的结果，`state.list` 列出）。
    pub state: String,
    /// 自己手里的签名人名单（OpenSSH 的 allowed signers）；不给就用包里带的那一份。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signers: Option<String>,
    /// 归档没有带的东西（私钥、带口令的被测机定义）放在哪个目录，路径与检验定义里写的相同；按摘要核对。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withheld: Option<String>,
}

impl MethodParams for VerifyReplayParams {
    fn example() -> Value {
        json!({"bundle": "/tmp/e7", "state": "rs-0123456789ab"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        let mut problems = not_empty(params, &["bundle", "signers", "withheld"]);
        problems.extend(state_id_check(params));
        problems
    }
}

/// The job that does the work. What it came to is the job's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PortableStarted {
    pub job: String,
}

/// What a job of `image.export` or `checkpoint.export` came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Exported {
    /// The file, as an absolute path.
    pub file: String,
    /// How long it is.
    pub bytes: u64,
    /// SHA-256 of the archive's manifest, which has the digest of every
    /// other member: compare it to be sure of having the same archive.
    pub manifest_sha256: String,
    /// The image exported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The checkpoint exported, as `workspace:checkpoint`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<String>,
    /// The digest of the checkpoint's disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_sha256: Option<String>,
    /// The inputs of its verdicts that are not in the archive.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withheld: Vec<WithheldInput>,
}

/// What a job of `image.import` came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImageImported {
    pub image: String,
    /// `workspace`, `disk`, or the machine of the runtime's own it is for:
    /// `checker` or `reader`.
    pub kind: String,
    pub dir: String,
    /// The same image was there before; nothing was changed.
    pub already_there: bool,
}

/// An input of a verdict that an archive does not hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WithheldInput {
    pub role: super::InputRole,
    pub path: String,
    pub sha256: String,
    /// `secret`, `missing`, or `local_image`: the disk of a local image, which
    /// stays on the host the user installed it on.
    pub reason: String,
}

/// One replay state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplayState {
    pub id: String,
    /// Of which workspace, on the machine it was exported on.
    pub workspace: String,
    pub checkpoint: String,
    pub state_sha256: String,
    /// The image its disk comes from.
    pub base_image: String,
    pub base_image_sha256: String,
    /// Whether that image is here; a replay may need it.
    pub base_image_present: bool,
    /// The verdicts that came from it, as the exporting machine numbers
    /// their evidence.
    pub evidence: Vec<String>,
    pub withheld: Vec<WithheldInput>,
    pub exported_at: String,
    /// Bytes it takes up on disk.
    pub disk_bytes: u64,
}

/// What a job of `checkpoint.import` came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StateImported {
    pub state: ReplayState,
    /// The same archive was imported before; nothing was changed.
    pub already_there: bool,
}

/// The result of `state.list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StateListResult {
    pub states: Vec<ReplayState>,
    /// The replays made here, oldest first.
    pub replays: Vec<ReplayResult>,
}

/// The result of `state.rm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StateRmResult {
    pub state: String,
}

/// What a replay came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReplayOutcome {
    /// The same result, and step by step the same outcomes.
    Reproduced,
    /// Something came out otherwise.
    Differs,
    /// Stopped before it was through; nothing can be said.
    Incomplete,
}

/// The first place where a replay came out otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayDifference {
    /// Which execution and which step, from 1; `null` when no step differs
    /// and the difference is in the whole.
    pub run: Option<u32>,
    pub step: Option<u32>,
    /// The kind of the step, as in the definition.
    pub kind: Option<String>,
    /// What differs: `verdict`, `reason`, `exit_code`, `steps`, `runs`.
    pub field: String,
    pub original: Value,
    pub replayed: Value,
    /// Why such a step may come out otherwise on the same state: `time`,
    /// `hardware`, `command`. It explains nothing away: the outcome is
    /// still `differs`.
    pub may_vary: Option<String>,
}

/// How the bundle of a replay was signed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReplaySignature {
    /// Whether the bundle has a signature. One that does not hold ends the
    /// replay before anything runs.
    pub signed: bool,
    pub signer: Option<String>,
    /// Whose list of signers it was checked against: `given` or `bundle`.
    /// The bundle's own list says only who claims to have signed.
    pub signers: Option<String>,
}

/// The verdict a replay ran again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayedBundle {
    pub evidence: String,
    pub verdict: String,
    pub reason: Option<String>,
    /// The hash of the line the original evidence is registered by.
    pub registered_hash: Option<String>,
    /// SHA-256 of the bundle's `MANIFEST.sha256`.
    pub manifest_sha256: String,
    pub signature: ReplaySignature,
}

/// The state a replay ran on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayedState {
    pub id: String,
    pub state_sha256: String,
    /// What ties the bundle to the state: `state_digest` (the bundle has
    /// the digest of the checkpoint's disk), `input_digests` (it has the
    /// digests of the files that were judged, and the state holds them),
    /// `names` (only the workspace, the checkpoint and the base image's
    /// digest agree).
    pub tied_by: String,
}

/// What a job of `verify.replay` came to, and the record of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayResult {
    /// `sysemble.dev/replay-record/v1`.
    pub format: String,
    pub outcome: ReplayOutcome,
    /// The replay's own evidence.
    pub evidence: Option<String>,
    pub verdict: super::Verdict,
    pub reason: Option<super::Reason>,
    pub original: ReplayedBundle,
    pub state: ReplayedState,
    pub check_sha256: String,
    pub first_difference: Option<ReplayDifference>,
    /// In what the two machines differ, one line each. They are said
    /// whatever the outcome.
    pub environment_differences: Vec<String>,
    pub job: String,
    pub at: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_id_is_rs_and_twelve_hex_digits() {
        assert!(is_state_id("rs-0123456789ab"));
        for not in ["", "rs-", "rs-0123456789AB", "rs-0123456789a", "../x", "e7"] {
            assert!(!is_state_id(not), "{not}");
        }
    }
}
