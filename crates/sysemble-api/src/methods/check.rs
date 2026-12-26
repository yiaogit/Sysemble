//! Check definitions (`check/v1` and `check/v2`), the three-valued verdict,
//! and the two methods that run a definition: `check.run` (self-test) and
//! `verify.run` (sealed verdict). M2 contract L8–L11; M3 contract N9, N10.
//!
//! This module holds the vocabulary and the rules that can be stated without
//! running anything: what a definition may contain, how a method's error
//! becomes a step's result, and how step results add up. The executor in the
//! runtime applies them; it does not have rules of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::net::{Ipv4Subnet, LinkConditions, NetworkSpec, MANAGEMENT_SUBNET, NETWORKS_MAX};
use super::target::{
    copy_direction, is_key_name, is_target_absolute_path, is_work_relative_path, parse_utc_seconds,
    InputSink, Stage, TargetDefinition, TextSource, BALLOON_DEFAULT_TIMEOUT_S, CLOCK_OFFSET_MAX_S,
    CLOCK_RANGE_S, DEFAULT_TARGET_NAME, MAX_TIMEOUT_S,
};
use super::MethodParams;
use crate::ErrorCode;

/// `apiVersion` of a check definition.
pub const CHECK_API_VERSION: &str = "sysemble.dev/check/v1";

/// `apiVersion` of a check definition with several targets, networks and a
/// matrix (M3 contract N9).
pub const CHECK_API_VERSION_V2: &str = "sysemble.dev/check/v2";

/// At most this many targets in one definition (N1).
pub const TARGETS_MAX: usize = 8;

/// At most this many cells in a matrix, and at most this many runs (cells
/// times `repeat`) in all (N10).
pub const MATRIX_CELLS_MAX: usize = 64;
pub const MATRIX_RUNS_MAX: usize = 256;

/// Each matrix key takes 1 to this many values (N10).
pub const MATRIX_VALUES_MAX: usize = 16;

/// Fields a matrix may vary (N10).
pub const MATRIX_FIELDS: &[&str] = &["image", "firmware", "cpus", "memory_mb"];

/// Default limit of a port assertion, in seconds (N9).
pub const PORT_DEFAULT_TIMEOUT_S: u64 = 10;

/// A definition may be repeated at most this many times (L9).
pub const REPEAT_MAX: u32 = 100;

/// The longest command an `assert: {exec: …}` may carry, in bytes (L9,
/// amendment 7). The same limit holds for `target.exec`.
pub const EXEC_COMMAND_MAX: usize = 65536;

// ---------------------------------------------------------------------------
// check/v1
// ---------------------------------------------------------------------------

/// `boot`: make sure the target is running. Takes no parameters and waits
/// for no stage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BootStep {
    /// `check/v2`：被测机名；只有一台时可以省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// `wait`: synchronise on one condition. Not an assertion.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WaitStep {
    /// `check/v2`：被测机名；只有一台时可以省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// 单位秒。默认：等阶段取被测机定义的 `boot_timeout_s`，等文字 60。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

/// One key or several, so that `key: enter` and `key: [esc, enter]` both
/// read naturally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Keys {
    One(String),
    Many(Vec<String>),
}

impl Keys {
    pub fn names(&self) -> Vec<&str> {
        match self {
            Keys::One(name) => vec![name.as_str()],
            Keys::Many(names) => names.iter().map(String::as_str).collect(),
        }
    }
}

/// `input`: type text or press keys. Exactly one of `type` and `key`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputStep {
    /// `check/v2`：被测机名；只有一台时可以省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Keys>,
    /// 默认 `keyboard`；`serial` 只支持 `type`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<InputSink>,
}

/// `copy`: one file into the target (`to` with `src`) or out of it (`from`
/// with `dst`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopyStep {
    /// `check/v2`：被测机名；只有一台时可以省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dst: Option<String>,
    /// 单位秒，默认 60。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

/// A power cut: the emulator is killed at once, with no notice to the system
/// under test (L11). Exactly one trigger.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PowerCut {
    /// `check/v2`：被测机名；只有一台时可以省略。只断这一台（N7.5）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 从这一步开始计时，多少秒后断电，不超过 3600。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_s: Option<u64>,
    /// 这段文字在这次启动的串口日志里出现的那一刻断电；已经出现过就立即断电。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_serial: Option<String>,
    /// 只与 `when_serial` 同用：等多久，单位秒，默认 300。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

/// Default wait for `when_serial`, in seconds (L11).
pub const POWER_CUT_DEFAULT_TIMEOUT_S: u64 = 300;

/// Conditions on one interface, or `clear` (N6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkFault {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub net: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jitter_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss_pct: Option<super::LossPercent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<super::LinkDirection>,
    /// 撤掉这个接口上的全部条件；与条件不同用。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clear: bool,
}

impl LinkFault {
    pub fn conditions(&self) -> LinkConditions {
        LinkConditions {
            delay_ms: self.delay_ms,
            jitter_ms: self.jitter_ms,
            loss_pct: self.loss_pct,
            direction: self.direction,
        }
    }
}

/// `unplug` or `plug`: one interface's link (N6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlugFault {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub net: String,
}

/// Writes to one disk fail, or `clear` (N7.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiskErrorFault {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 0 是主盘，k 是 `disks` 的第 k 块；只能是可写的盘。
    pub disk: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clear: bool,
}

/// The balloon takes memory down to `mb`, or `clear` (N7.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryFault {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 收到这么多 MiB，128 到被测机的 `memory_mb`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mb: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clear: bool,
    /// 等实际大小到位，单位秒，默认 120。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

impl MemoryFault {
    pub fn timeout(&self) -> u64 {
        self.timeout.unwrap_or(BALLOON_DEFAULT_TIMEOUT_S)
    }
}

/// Set the hardware clock for the next boot (N7.4). Exactly one of the two.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClockFault {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 下次启动时硬件时钟读到这个时间，UTC 的 RFC 3339。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// 在现有偏移上加这么多秒，可以是负的。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_s: Option<i64>,
}

/// `fault`: exactly one kind. `check/v1` has only `power_cut` (L11);
/// `check/v2` adds the rest (N6, N7).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FaultStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_cut: Option<PowerCut>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkFault>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unplug: Option<PlugFault>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plug: Option<PlugFault>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_error: Option<DiskErrorFault>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryFault>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<ClockFault>,
}

/// The kind of a fault, once it is known to be exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FaultKind {
    PowerCut,
    Link,
    Unplug,
    Plug,
    DiskError,
    Memory,
    Clock,
}

impl FaultStep {
    /// The kind, when exactly one is written.
    pub fn kind(&self) -> Option<FaultKind> {
        let kinds = [
            (self.power_cut.is_some(), FaultKind::PowerCut),
            (self.link.is_some(), FaultKind::Link),
            (self.unplug.is_some(), FaultKind::Unplug),
            (self.plug.is_some(), FaultKind::Plug),
            (self.disk_error.is_some(), FaultKind::DiskError),
            (self.memory.is_some(), FaultKind::Memory),
            (self.clock.is_some(), FaultKind::Clock),
        ];
        let mut present = kinds.iter().filter(|(given, _)| *given);
        match (present.next(), present.next()) {
            (Some((_, kind)), None) => Some(*kind),
            _ => None,
        }
    }

    /// The target the fault names, whatever its kind.
    pub fn target(&self) -> Option<&str> {
        [
            self.power_cut.as_ref().and_then(|f| f.target.as_deref()),
            self.link.as_ref().and_then(|f| f.target.as_deref()),
            self.unplug.as_ref().and_then(|f| f.target.as_deref()),
            self.plug.as_ref().and_then(|f| f.target.as_deref()),
            self.disk_error.as_ref().and_then(|f| f.target.as_deref()),
            self.memory.as_ref().and_then(|f| f.target.as_deref()),
            self.clock.as_ref().and_then(|f| f.target.as_deref()),
        ]
        .into_iter()
        .flatten()
        .next()
    }
}

/// Whether a TCP port is expected to accept a connection (N9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PortExpect {
    #[default]
    Open,
    Closed,
}

/// `assert: {port: …}`: a TCP connection from the probe on a named network
/// (N5, N9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PortCheck {
    pub net: String,
    /// 被测机在这个网络上的 IPv4 地址。
    pub address: String,
    #[schemars(range(min = 1, max = 65535))]
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<PortExpect>,
    /// 单位秒，默认 10。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

/// The file whose digest `assert: {file_sha256: …}` compares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileDigest {
    /// 被测机里的绝对路径。
    pub path: String,
    /// 期望的 SHA-256，64 位小写十六进制。
    #[schemars(regex(pattern = "^[0-9a-f]{64}$"))]
    pub sha256: String,
}

/// `assert`: exactly one of the kinds. The `expect_*` fields and
/// `timeout` belong to `exec` only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssertStep {
    /// `check/v2`：被测机名；只有一台时可以省略。`port` 不属于某一台，不写它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_sha256: Option<FileDigest>,
    /// `check/v2`：从探针连一个 TCP 端口。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<PortCheck>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_exit: Option<i32>,
    /// 去掉末尾一个换行后的整体相等。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_stdout: Option<String>,
    /// 子串。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_stdout_contains: Option<String>,
    /// 单位秒，默认 60。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    /// `check/v1`，只在平级被测机的封闭判定里：由检验机从外面看。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<super::OutsideProbe>,
}

/// The kind of an assertion, once it is known to be exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssertKind {
    Serial,
    Text,
    Stage,
    Exec,
    FileSha256,
    Port,
    Probe,
}

impl AssertStep {
    /// The kind, when exactly one is written.
    pub fn kind(&self) -> Option<AssertKind> {
        let kinds = [
            (self.serial.is_some(), AssertKind::Serial),
            (self.text.is_some(), AssertKind::Text),
            (self.stage.is_some(), AssertKind::Stage),
            (self.exec.is_some(), AssertKind::Exec),
            (self.file_sha256.is_some(), AssertKind::FileSha256),
            (self.port.is_some(), AssertKind::Port),
            (self.probe.is_some(), AssertKind::Probe),
        ];
        let mut present = kinds.iter().filter(|(given, _)| *given);
        match (present.next(), present.next()) {
            (Some((_, kind)), None) => Some(*kind),
            _ => None,
        }
    }

    /// The exit code an `exec` assertion expects when nothing at all is
    /// written: no expectation is the same as `expect_exit: 0`.
    pub fn effective_expect_exit(&self) -> Option<i32> {
        if self.expect_exit.is_none()
            && self.expect_stdout.is_none()
            && self.expect_stdout_contains.is_none()
        {
            Some(0)
        } else {
            self.expect_exit
        }
    }
}

/// One step. Written in a definition as a map with a single key, for example
/// `- wait: {stage: login}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStep {
    Boot(BootStep),
    Wait(WaitStep),
    Input(InputStep),
    Copy(CopyStep),
    Fault(FaultStep),
    Assert(AssertStep),
    /// Design 0036.
    Sbom(super::SbomStep),
    /// A look at the target's disk from outside, before anything ran on it.
    Audit(super::AuditStep),
}

/// The kinds of step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Boot,
    Wait,
    Input,
    Copy,
    Fault,
    Assert,
    Sbom,
    Audit,
}

impl CheckStep {
    pub fn kind(&self) -> StepKind {
        match self {
            CheckStep::Boot(_) => StepKind::Boot,
            CheckStep::Wait(_) => StepKind::Wait,
            CheckStep::Input(_) => StepKind::Input,
            CheckStep::Copy(_) => StepKind::Copy,
            CheckStep::Fault(_) => StepKind::Fault,
            CheckStep::Assert(_) => StepKind::Assert,
            CheckStep::Sbom(_) => StepKind::Sbom,
            CheckStep::Audit(_) => StepKind::Audit,
        }
    }
}

impl CheckStep {
    /// The target the step names (`check/v2`), whatever its kind. `None`
    /// both when it names none and for `assert: {port: …}`, which belongs to
    /// a network.
    pub fn target(&self) -> Option<&str> {
        match self {
            CheckStep::Boot(step) => step.target.as_deref(),
            CheckStep::Wait(step) => step.target.as_deref(),
            CheckStep::Input(step) => step.target.as_deref(),
            CheckStep::Copy(step) => step.target.as_deref(),
            CheckStep::Fault(step) => step.target(),
            CheckStep::Assert(step) => step.target.as_deref(),
            CheckStep::Sbom(step) => step.target.as_deref(),
            CheckStep::Audit(step) => step.target.as_deref(),
        }
    }

    /// Whether the step acts on a target (every step but a port assertion).
    pub fn acts_on_a_target(&self) -> bool {
        !matches!(self, CheckStep::Assert(step) if step.port.is_some())
    }
}

/// A value in a matrix: a number (`cpus`, `memory_mb`) or a text (`image`,
/// `firmware`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum MatrixValue {
    Number(u64),
    Text(String),
    /// Read so that a wrong value is reported by name; no field takes one.
    Flag(bool),
}

impl std::fmt::Display for MatrixValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MatrixValue::Number(number) => write!(f, "{number}"),
            MatrixValue::Text(text) => write!(f, "{text}"),
            MatrixValue::Flag(flag) => write!(f, "{flag}"),
        }
    }
}

/// The axes of a matrix, in the order written (N10: cells are numbered in
/// that order). Written as a map from key to a list of values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatrixAxes(pub Vec<(String, Vec<MatrixValue>)>);

impl MatrixAxes {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for MatrixAxes {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, values) in &self.0 {
            map.serialize_entry(key, values)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for MatrixAxes {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Axes;
        impl<'de> serde::de::Visitor<'de> for Axes {
            type Value = MatrixAxes;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map from `<target>.<field>` to a list of values")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<MatrixAxes, A::Error> {
                let mut axes = Vec::new();
                while let Some((key, values)) = map.next_entry::<String, Vec<MatrixValue>>()? {
                    if axes
                        .iter()
                        .any(|(seen, _): &(String, Vec<MatrixValue>)| *seen == key)
                    {
                        return Err(serde::de::Error::custom(format!(
                            "matrix: `{key}` is written twice"
                        )));
                    }
                    axes.push((key, values));
                }
                Ok(MatrixAxes(axes))
            }
        }
        deserializer.deserialize_map(Axes)
    }
}

impl JsonSchema for MatrixAxes {
    fn schema_name() -> String {
        "MatrixAxes".to_string()
    }

    fn json_schema(gen: &mut schemars::gen::SchemaGenerator) -> schemars::schema::Schema {
        <BTreeMap<String, Vec<MatrixValue>>>::json_schema(gen)
    }
}

/// One value a matrix cell gives one field of one target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MatrixSetting {
    pub target: String,
    pub field: String,
    pub value: MatrixValue,
}

/// The target definitions of one matrix cell: every setting replaces the
/// field it names in its target's definition (N10). The settings have been
/// checked (`CheckDefinition::problems_with`); one that names a target or a
/// field that is not there is left out.
pub fn definitions_of_cell(
    targets: &BTreeMap<String, TargetDefinition>,
    settings: &[MatrixSetting],
) -> BTreeMap<String, TargetDefinition> {
    let mut cell = targets.clone();
    for setting in settings {
        let Some(definition) = cell.get_mut(&setting.target) else {
            continue;
        };
        match (setting.field.as_str(), &setting.value) {
            ("image", MatrixValue::Text(path)) => definition.image = path.clone(),
            ("firmware", MatrixValue::Text(text)) if text == "uefi" => {
                definition.firmware = Some(super::target::Firmware::Uefi)
            }
            ("firmware", MatrixValue::Text(text)) if text == "bios" => {
                definition.firmware = Some(super::target::Firmware::Bios)
            }
            ("cpus", MatrixValue::Number(cpus)) => definition.cpus = Some(*cpus as u32),
            ("memory_mb", MatrixValue::Number(memory)) => definition.memory_mb = Some(*memory),
            _ => {}
        }
    }
    cell
}

/// The verdict of a whole matrix (N10): every cell `pass` is a pass; any
/// cell `fail` is a fail; anything else is inconclusive, for the reason of
/// the first cell without a conclusion (`not_run` for one that never began).
pub fn matrix_verdict(cells: &[MatrixCellResult]) -> (Verdict, Option<Reason>) {
    if cells.is_empty() {
        return (Verdict::Inconclusive, Some(Reason::NotRun));
    }
    if cells.iter().any(|cell| cell.verdict == Verdict::Fail) {
        return (Verdict::Fail, None);
    }
    match cells
        .iter()
        .find(|cell| cell.verdict == Verdict::Inconclusive)
    {
        Some(cell) => (
            Verdict::Inconclusive,
            Some(cell.reason.unwrap_or(Reason::NotRun)),
        ),
        None => (Verdict::Pass, None),
    }
}

/// A check definition (`check.yaml`), `check/v1` or `check/v2`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckDefinition {
    #[serde(rename = "apiVersion")]
    pub api_version: String,
    /// `check/v1`：被测机定义的路径，相对于工位的 `/work`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// `check/v2`：被测机名到它的定义的路径，1 到 8 台。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub targets: BTreeMap<String, String>,
    /// `check/v2`：具名网络，最多 4 个。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub networks: BTreeMap<String, NetworkSpec>,
    pub steps: Vec<CheckStep>,
    /// 把整份定义从头执行多少次，1 到 100，默认 1。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 100))]
    pub repeat: Option<u32>,
    /// `check/v2`：矩阵，键是 `<被测机名>.<字段>`（只有一台时可以只写字段），值是取值的列表。
    #[serde(default, skip_serializing_if = "MatrixAxes::is_empty")]
    pub matrix: MatrixAxes,
    /// 这份检验是一条安全基线要求。执行时不看它；导出成 SARIF 时用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_baseline: Option<super::SecurityBaseline>,
}

fn timeout_problem(field: &str, timeout: Option<u64>) -> Option<String> {
    match timeout {
        Some(seconds) if !(1..=MAX_TIMEOUT_S).contains(&seconds) => Some(format!(
            "{field}.timeout: {seconds} is outside 1–{MAX_TIMEOUT_S}"
        )),
        _ => None,
    }
}

/// Where each target stands, as the steps go by, for the rule on where a
/// `clock` step may be (N9).
#[derive(Debug, Clone, Copy, Default)]
struct Placement {
    booted: bool,
    cut_since_boot: bool,
}

impl CheckDefinition {
    pub fn repeat(&self) -> u32 {
        self.repeat.unwrap_or(1)
    }

    /// Whether the definition is a `check/v2` one.
    pub fn is_v2(&self) -> bool {
        self.api_version == CHECK_API_VERSION_V2
    }

    /// The path of the one target definition of a `check/v1` definition.
    pub fn v1_target(&self) -> Option<&str> {
        if self.is_v2() {
            None
        } else {
            self.target.as_deref()
        }
    }

    /// Target names and their definition paths: `check/v2`'s `targets`, or
    /// the one target of `check/v1` under [`DEFAULT_TARGET_NAME`].
    pub fn target_paths(&self) -> BTreeMap<String, String> {
        if self.is_v2() {
            self.targets.clone()
        } else {
            self.target
                .iter()
                .map(|path| (DEFAULT_TARGET_NAME.to_string(), path.clone()))
                .collect()
        }
    }

    /// Whether the definition asserts anything at all. One that does not can
    /// never be a pass (L9).
    pub fn has_assert(&self) -> bool {
        self.steps.iter().any(|step| match step {
            CheckStep::Assert(_) | CheckStep::Audit(_) => true,
            CheckStep::Sbom(sbom) => sbom.asserts(),
            _ => false,
        })
    }

    /// Files under `/work` the steps refer to: the `src` of every copy into
    /// the target, and the declarations. Together with the target
    /// definitions' own files, these are what must exist before anything
    /// starts.
    pub fn referenced_files(&self) -> Vec<&str> {
        self.steps
            .iter()
            .filter_map(|step| match step {
                CheckStep::Copy(copy) if copy.to.is_some() => copy.src.as_deref(),
                CheckStep::Audit(audit) => audit.system.as_deref(),
                _ => None,
            })
            .collect()
    }

    /// The steps that look at a disk, with their place in the definition.
    pub fn audits(&self) -> impl Iterator<Item = (usize, &super::AuditStep)> {
        self.steps
            .iter()
            .enumerate()
            .filter_map(|(index, step)| match step {
                CheckStep::Audit(audit) => Some((index, audit)),
                _ => None,
            })
    }

    /// Images a matrix names, which must exist too (N10).
    pub fn matrix_images(&self) -> Vec<&str> {
        self.matrix
            .0
            .iter()
            .filter(|(key, _)| key == "image" || key.ends_with(".image"))
            .flat_map(|(_, values)| values.iter())
            .filter_map(|value| match value {
                MatrixValue::Text(text) => Some(text.as_str()),
                MatrixValue::Number(_) | MatrixValue::Flag(_) => None,
            })
            .collect()
    }

    /// The matrix's cells in order (N10): each a list of settings. A
    /// definition without a matrix has one empty cell. Keys that do not name
    /// a target and field are skipped here; [`CheckDefinition::problems_with`]
    /// reports them.
    pub fn matrix_cells(&self) -> Vec<Vec<MatrixSetting>> {
        let only = (self.target_paths().len() == 1)
            .then(|| self.target_paths().into_keys().next())
            .flatten();
        let axes: Vec<(String, String, &Vec<MatrixValue>)> = self
            .matrix
            .0
            .iter()
            .filter_map(|(key, values)| {
                let (target, field) = match key.split_once('.') {
                    Some((target, field)) => (target.to_string(), field.to_string()),
                    None => (only.clone()?, key.clone()),
                };
                Some((target, field, values))
            })
            .collect();
        let mut cells: Vec<Vec<MatrixSetting>> = vec![Vec::new()];
        for (target, field, values) in &axes {
            let mut next = Vec::with_capacity(cells.len() * values.len().max(1));
            for cell in &cells {
                for value in values.iter() {
                    let mut grown = cell.clone();
                    grown.push(MatrixSetting {
                        target: target.clone(),
                        field: field.clone(),
                        value: value.clone(),
                    });
                    next.push(grown);
                }
            }
            cells = next;
        }
        cells
    }

    /// Everything that is refused before execution starts and that can be
    /// told from a `check/v1` definition and its one target definition (L9).
    pub fn problems(&self, target: &TargetDefinition) -> Vec<String> {
        let mut targets = BTreeMap::new();
        let name = if self.is_v2() {
            self.targets
                .keys()
                .next()
                .cloned()
                .unwrap_or_else(|| DEFAULT_TARGET_NAME.to_string())
        } else {
            DEFAULT_TARGET_NAME.to_string()
        };
        targets.insert(name, target.clone());
        self.problems_with(&targets)
    }

    /// Everything that is refused before execution starts and that can be
    /// told from the definitions alone (L9; N9, N10 for `check/v2`). Each
    /// problem names its field. `targets` maps each target's name to its
    /// definition as read (before any matrix setting). The size of a file to
    /// be copied in is checked by the runtime, which can see the file.
    pub fn problems_with(&self, targets: &BTreeMap<String, TargetDefinition>) -> Vec<String> {
        let mut problems = Vec::new();
        let v2 = self.is_v2();
        if self.api_version != CHECK_API_VERSION && !v2 {
            problems.push(format!(
                "apiVersion: expected `{CHECK_API_VERSION}` or `{CHECK_API_VERSION_V2}`, found `{}`",
                self.api_version
            ));
        }
        let mut subnets: BTreeMap<&str, Ipv4Subnet> = BTreeMap::new();
        if v2 {
            if self.target.is_some() {
                problems.push(
                    "target: a check/v2 definition names its targets under `targets`".to_string(),
                );
            }
            if self.targets.is_empty() || self.targets.len() > TARGETS_MAX {
                problems.push(format!(
                    "targets: {} targets; there must be 1 to {TARGETS_MAX}",
                    self.targets.len()
                ));
            }
            for (name, path) in &self.targets {
                if !crate::is_env_name(name) {
                    problems.push(format!(
                        "targets.{name}: the name must match {}",
                        crate::ENV_NAME_PATTERN
                    ));
                }
                if !is_work_relative_path(path) {
                    problems.push(format!(
                        "targets.{name}: `{path}` must be a path under /work (not absolute, no `..`)"
                    ));
                }
            }
            if self.networks.len() > NETWORKS_MAX {
                problems.push(format!(
                    "networks: {} networks; at most {NETWORKS_MAX}",
                    self.networks.len()
                ));
            }
            let management = Ipv4Subnet::parse(MANAGEMENT_SUBNET).expect("constant");
            for (name, spec) in &self.networks {
                if !crate::is_env_name(name) {
                    problems.push(format!(
                        "networks.{name}: the name must match {}",
                        crate::ENV_NAME_PATTERN
                    ));
                }
                match Ipv4Subnet::parse(&spec.subnet) {
                    Ok(subnet) => {
                        if subnet.overlaps(management) {
                            problems.push(format!(
                                "networks.{name}.subnet: overlaps the management network {MANAGEMENT_SUBNET}"
                            ));
                        }
                        for (other, seen) in &subnets {
                            if subnet.overlaps(*seen) {
                                problems.push(format!(
                                    "networks.{name}.subnet: overlaps network `{other}`"
                                ));
                            }
                        }
                        subnets.insert(name, subnet);
                    }
                    Err(problem) => problems.push(format!("networks.{name}.subnet: {problem}")),
                }
            }
            let mut used = BTreeSet::new();
            for (name, definition) in targets {
                let mut macs_seen = BTreeSet::new();
                for nic in &definition.networks {
                    used.insert(nic.name.as_str());
                    if !self.networks.contains_key(&nic.name) {
                        problems.push(format!(
                            "targets.{name}: its definition is on network `{}`, which `networks` does not declare",
                            nic.name
                        ));
                    }
                    if let Some(mac) = definition.mac_on(name, &nic.name) {
                        macs_seen.insert((nic.name.clone(), mac));
                    }
                }
                for (other, other_definition) in targets.range::<String, _>((
                    std::ops::Bound::Excluded(name.clone()),
                    std::ops::Bound::Unbounded,
                )) {
                    for nic in &other_definition.networks {
                        let Some(mac) = other_definition.mac_on(other, &nic.name) else {
                            continue;
                        };
                        if macs_seen.contains(&(nic.name.clone(), mac.clone())) {
                            problems.push(format!(
                                "targets.{name}, targets.{other}: both have MAC {mac} on network `{}`; give one of them another `mac`",
                                nic.name
                            ));
                        }
                    }
                }
            }
            for name in self.networks.keys() {
                if !used.contains(name.as_str()) {
                    problems.push(format!("networks.{name}: no target is on this network"));
                }
            }
        } else {
            match &self.target {
                None => problems.push("target: missing".to_string()),
                Some(path) if !is_work_relative_path(path) => problems.push(format!(
                    "target: `{path}` must be a path under /work (not absolute, no `..`)"
                )),
                Some(_) => {}
            }
            if !self.targets.is_empty() {
                problems.push(format!("targets: only in `{CHECK_API_VERSION_V2}`"));
            }
            if !self.networks.is_empty() {
                problems.push(format!("networks: only in `{CHECK_API_VERSION_V2}`"));
            }
            if !self.matrix.is_empty() {
                problems.push(format!("matrix: only in `{CHECK_API_VERSION_V2}`"));
            }
        }
        if !(1..=REPEAT_MAX).contains(&self.repeat()) {
            problems.push(format!(
                "repeat: {} is outside 1–{REPEAT_MAX}",
                self.repeat()
            ));
        }
        // The first step: `boot` (L9). In check/v2 `clock` steps may come
        // before it (N9, the amendment to L9), and in both an `audit`: it is
        // about the disk as handed in and needs no machine that runs, so a
        // definition may also consist of nothing else.
        let first = self.steps.iter().position(|step| match step {
            CheckStep::Fault(fault) => !(v2 && fault.clock.is_some()),
            CheckStep::Audit(_) => false,
            _ => true,
        });
        match first.map(|index| &self.steps[index]) {
            None if self.steps.is_empty() => problems.push("steps: there are no steps".to_string()),
            None if self.audits().next().is_some() => {}
            None => problems.push(
                "steps: there is nothing but `clock`; the first other step must be `boot`"
                    .to_string(),
            ),
            Some(CheckStep::Boot(_)) => {}
            Some(_) => {
                let index = first.unwrap_or(0);
                problems.push(
                    if self.steps[..index]
                        .iter()
                        .any(|step| matches!(step, CheckStep::Audit(_)))
                    {
                        format!("steps[{index}]: the first step that is not `audit` must be `boot`")
                    } else if v2 && index > 0 {
                        format!("steps[{index}]: the first step that is not `clock` must be `boot`")
                    } else {
                        format!("steps[{index}]: the first step must be `boot`")
                    },
                );
            }
        }
        let cells = self.matrix_problems(targets, &mut problems);
        let no_display = "the target has `display: false`, so there is no screen and no keyboard";
        let mut placement: BTreeMap<&str, Placement> = BTreeMap::new();
        for (index, step) in self.steps.iter().enumerate() {
            let field = format!("steps[{index}]");
            // Which target the step is about.
            let named = step.target();
            let target_name: Option<String> = if !step.acts_on_a_target() {
                if named.is_some() {
                    problems.push(format!(
                        "{field}.assert.target: a port assertion is about a network, not a target"
                    ));
                }
                None
            } else if !v2 {
                if named.is_some() {
                    problems.push(format!(
                        "{field}: `target` is only written in `{CHECK_API_VERSION_V2}`"
                    ));
                }
                targets.keys().next().cloned()
            } else {
                match named {
                    Some(name) if targets.contains_key(name) => Some(name.to_string()),
                    Some(name) => {
                        problems.push(format!(
                            "{field}: there is no target `{name}` (targets: {})",
                            targets.keys().cloned().collect::<Vec<_>>().join(", ")
                        ));
                        None
                    }
                    None if targets.len() == 1 => targets.keys().next().cloned(),
                    None => {
                        problems.push(format!(
                            "{field}: write `target`; there are {} targets ({})",
                            targets.len(),
                            targets.keys().cloned().collect::<Vec<_>>().join(", ")
                        ));
                        None
                    }
                }
            };
            let target = target_name.as_deref().and_then(|name| targets.get(name));
            let display = target.is_none_or(TargetDefinition::display);
            match step {
                CheckStep::Boot(_) => {
                    if let Some(name) = target_name.as_deref() {
                        let state = placement
                            .entry(targets.get_key_value(name).expect("known").0)
                            .or_default();
                        state.booted = true;
                        state.cut_since_boot = false;
                    }
                }
                CheckStep::Wait(wait) => {
                    let given = [
                        wait.serial.is_some(),
                        wait.text.is_some(),
                        wait.stage.is_some(),
                    ]
                    .iter()
                    .filter(|given| **given)
                    .count();
                    if given != 1 {
                        problems.push(format!(
                            "{field}.wait: write exactly one of `serial`, `text` and `stage`"
                        ));
                    }
                    if wait.text.is_some() && !display {
                        problems.push(format!("{field}.wait.text: {no_display}"));
                    }
                    problems.extend(timeout_problem(&format!("{field}.wait"), wait.timeout));
                }
                CheckStep::Input(input) => {
                    if input.text.is_some() == input.key.is_some() {
                        problems.push(format!(
                            "{field}.input: write exactly one of `type` and `key`"
                        ));
                    }
                    let sink = input.to.unwrap_or_default();
                    if let Some(keys) = &input.key {
                        if sink == InputSink::Serial {
                            problems.push(format!(
                                "{field}.input.key: keys cannot be sent to the serial port; use `type`"
                            ));
                        }
                        let names = keys.names();
                        if names.is_empty() {
                            problems.push(format!("{field}.input.key: no key is named"));
                        }
                        for name in names {
                            if !is_key_name(name) {
                                problems
                                    .push(format!("{field}.input.key: `{name}` is not a key name"));
                            }
                        }
                    }
                    if sink == InputSink::Keyboard && !display {
                        problems.push(format!("{field}.input: {no_display}"));
                    }
                }
                CheckStep::Copy(copy) => {
                    if let Err(problem) = copy_direction(
                        copy.to.as_deref(),
                        copy.src.as_deref(),
                        copy.from.as_deref(),
                        copy.dst.as_deref(),
                    ) {
                        problems.push(format!("{field}.copy: {problem}"));
                    }
                    problems.extend(timeout_problem(&format!("{field}.copy"), copy.timeout));
                }
                CheckStep::Fault(fault) => {
                    let Some(kind) = fault.kind() else {
                        problems.push(format!(
                            "{field}.fault: write exactly one of `power_cut`, `link`, `unplug`, `plug`, `disk_error`, `memory` and `clock`"
                        ));
                        continue;
                    };
                    if !v2 && kind != FaultKind::PowerCut {
                        problems.push(format!(
                            "{field}.fault: only `power_cut` in `{CHECK_API_VERSION}`; the others are in `{CHECK_API_VERSION_V2}`"
                        ));
                        continue;
                    }
                    self.fault_problems(
                        &field,
                        fault,
                        kind,
                        target_name.as_deref(),
                        target,
                        &cells,
                        &mut placement,
                        &mut problems,
                    );
                }
                CheckStep::Assert(assert) => {
                    let field = format!("{field}.assert");
                    let Some(kind) = assert.kind() else {
                        problems.push(format!(
                            "{field}: write exactly one of `serial`, `text`, `stage`, `exec`, `file_sha256`, `port` and `probe`"
                        ));
                        continue;
                    };
                    if kind != AssertKind::Exec
                        && (assert.expect_exit.is_some()
                            || assert.expect_stdout.is_some()
                            || assert.expect_stdout_contains.is_some()
                            || assert.timeout.is_some())
                    {
                        problems.push(format!(
                            "{field}: `expect_exit`, `expect_stdout`, `expect_stdout_contains` and `timeout` belong to `exec` only"
                        ));
                    }
                    match kind {
                        AssertKind::Text if !display => {
                            problems.push(format!("{field}.text: {no_display}"));
                        }
                        AssertKind::Exec => {
                            let command = assert.exec.as_deref().unwrap_or("");
                            if command.is_empty() {
                                problems.push(format!("{field}.exec: must not be empty"));
                            }
                            if command.len() > EXEC_COMMAND_MAX {
                                problems.push(format!(
                                    "{field}.exec: the command is {} bytes long; the limit is {EXEC_COMMAND_MAX}",
                                    command.len()
                                ));
                            }
                            problems.extend(timeout_problem(&field, assert.timeout));
                        }
                        AssertKind::FileSha256 => {
                            let file = assert.file_sha256.as_ref().expect("kind says so");
                            if !is_target_absolute_path(&file.path) {
                                problems.push(format!(
                                    "{field}.file_sha256.path: `{}` must be an absolute path inside the target",
                                    file.path
                                ));
                            }
                            let hex = file.sha256.len() == 64
                                && file
                                    .sha256
                                    .bytes()
                                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
                            if !hex {
                                problems.push(format!(
                                    "{field}.file_sha256.sha256: must be 64 lowercase hexadecimal digits"
                                ));
                            }
                        }
                        AssertKind::Port => {
                            let port = assert.port.as_ref().expect("kind says so");
                            let field = format!("{field}.port");
                            if !v2 {
                                problems.push(format!("{field}: only in `{CHECK_API_VERSION_V2}`"));
                                continue;
                            }
                            match subnets.get(port.net.as_str()) {
                                None => problems.push(format!(
                                    "{field}.net: `networks` declares no network `{}`",
                                    port.net
                                )),
                                Some(subnet) => match port.address.parse::<Ipv4Addr>() {
                                    Ok(address) if subnet.is_target_address(address) => {}
                                    Ok(_) => problems.push(format!(
                                        "{field}.address: `{}` is not a target's address on {subnet} (not in it, or the network, broadcast, probe or workspace address)",
                                        port.address
                                    )),
                                    Err(_) => problems.push(format!(
                                        "{field}.address: `{}` is not an IPv4 address",
                                        port.address
                                    )),
                                },
                            }
                            if port.port == 0 {
                                problems.push(format!("{field}.port: 0 is not a port"));
                            }
                            problems.extend(timeout_problem(&field, port.timeout));
                        }
                        AssertKind::Probe => {
                            let probe = assert.probe.as_ref().expect("kind says so");
                            problems.extend(probe.problems(&format!("{field}.probe"), v2));
                        }
                        _ => {}
                    }
                }
                CheckStep::Sbom(sbom) => {
                    problems.extend(sbom.problems(&field));
                    problems.extend(super::inventory::repeated_step(self, index, sbom));
                }
                CheckStep::Audit(audit) => {
                    problems.extend(audit.problems(&field));
                    problems.extend(super::audit::repeated_audit(self, index, audit));
                }
            }
        }
        problems
    }

    /// The matrix's own problems (N10), and the cells as settings when it
    /// has none worth stopping for.
    fn matrix_problems(
        &self,
        targets: &BTreeMap<String, TargetDefinition>,
        problems: &mut Vec<String>,
    ) -> Vec<Vec<MatrixSetting>> {
        if self.matrix.is_empty() {
            return vec![Vec::new()];
        }
        let before = problems.len();
        let only = (targets.len() == 1)
            .then(|| targets.keys().next().cloned())
            .flatten();
        for (key, values) in &self.matrix.0 {
            let field = format!("matrix.{key}");
            let (target, name) = match key.split_once('.') {
                Some((target, name)) => (Some(target.to_string()), name),
                None => (only.clone(), key.as_str()),
            };
            let Some(target) = target else {
                problems.push(format!(
                    "{field}: write `<target>.<field>`; there are {} targets",
                    targets.len()
                ));
                continue;
            };
            let Some(definition) = targets.get(&target) else {
                problems.push(format!("{field}: there is no target `{target}`"));
                continue;
            };
            if !MATRIX_FIELDS.contains(&name) {
                problems.push(format!(
                    "{field}: `{name}` cannot be varied; the fields are {}",
                    MATRIX_FIELDS.join(", ")
                ));
                continue;
            }
            if values.is_empty() || values.len() > MATRIX_VALUES_MAX {
                problems.push(format!(
                    "{field}: {} values; there must be 1 to {MATRIX_VALUES_MAX}",
                    values.len()
                ));
            }
            for value in values {
                let wrong = match (name, value) {
                    ("image", MatrixValue::Text(path)) => {
                        if super::local_image_name(path).is_some() {
                            Some(format!(
                                "`{path}` is a local image, and a matrix varies only images under /work"
                            ))
                        } else {
                            (!is_work_relative_path(path)).then(|| {
                                format!(
                                    "`{path}` must be a path under /work (not absolute, no `..`)"
                                )
                            })
                        }
                    }
                    ("firmware", MatrixValue::Text(text)) => match text.as_str() {
                        "uefi" => None,
                        "bios" if definition.arch == Some(super::target::Arch::Aarch64) => {
                            Some("aarch64 targets can only use `uefi`".to_string())
                        }
                        "bios" => None,
                        other => Some(format!("`{other}` is not `uefi` or `bios`")),
                    },
                    ("cpus", MatrixValue::Number(cpus)) => {
                        (!(1..=8).contains(cpus)).then(|| format!("{cpus} is outside 1–8"))
                    }
                    ("memory_mb", MatrixValue::Number(memory)) => {
                        (*memory < 128).then(|| format!("{memory} is below the minimum of 128"))
                    }
                    (_, other) => Some(format!("`{other}` is not a value `{name}` can take")),
                };
                if let Some(wrong) = wrong {
                    problems.push(format!("{field}: {wrong}"));
                }
            }
        }
        let cells = self.matrix_cells();
        if cells.len() > MATRIX_CELLS_MAX {
            problems.push(format!(
                "matrix: {} cells; at most {MATRIX_CELLS_MAX}",
                cells.len()
            ));
        }
        let runs = cells.len().saturating_mul(self.repeat() as usize);
        if runs > MATRIX_RUNS_MAX {
            problems.push(format!(
                "matrix: {} cells times repeat {} is {runs} runs; at most {MATRIX_RUNS_MAX}",
                cells.len(),
                self.repeat()
            ));
        }
        if problems.len() > before || cells.len() > MATRIX_CELLS_MAX {
            vec![Vec::new()]
        } else {
            cells
        }
    }

    /// One fault step's problems (N6, N7, N9), and the clock placement it
    /// leaves behind.
    #[allow(clippy::too_many_arguments)]
    fn fault_problems<'a>(
        &self,
        field: &str,
        fault: &FaultStep,
        kind: FaultKind,
        target_name: Option<&str>,
        target: Option<&'a TargetDefinition>,
        cells: &[Vec<MatrixSetting>],
        placement: &mut BTreeMap<&'a str, Placement>,
        problems: &mut Vec<String>,
    ) where
        Self: 'a,
    {
        match kind {
            FaultKind::PowerCut => {
                let cut = fault.power_cut.as_ref().expect("kind says so");
                let field = format!("{field}.fault.power_cut");
                match (&cut.after_s, &cut.when_serial) {
                    (Some(seconds), None) => {
                        if *seconds > MAX_TIMEOUT_S {
                            problems.push(format!(
                                "{field}.after_s: {seconds} is more than {MAX_TIMEOUT_S}"
                            ));
                        }
                        if cut.timeout.is_some() {
                            problems.push(format!(
                                "{field}.timeout: only meaningful together with `when_serial`"
                            ));
                        }
                    }
                    (None, Some(text)) => {
                        if text.is_empty() {
                            problems.push(format!("{field}.when_serial: must not be empty"));
                        }
                        problems.extend(timeout_problem(&field, cut.timeout));
                    }
                    _ => problems.push(format!(
                        "{field}: write exactly one of `after_s` and `when_serial`"
                    )),
                }
            }
            FaultKind::Link | FaultKind::Unplug | FaultKind::Plug => {
                let (name, net) = match kind {
                    FaultKind::Link => ("link", &fault.link.as_ref().expect("kind").net),
                    FaultKind::Unplug => ("unplug", &fault.unplug.as_ref().expect("kind").net),
                    _ => ("plug", &fault.plug.as_ref().expect("kind").net),
                };
                let field = format!("{field}.fault.{name}");
                if let (Some(definition), Some(target)) = (target, target_name) {
                    if !definition.networks.iter().any(|nic| nic.name == *net) {
                        problems.push(format!(
                            "{field}.net: target `{target}` is not on network `{net}`"
                        ));
                    }
                }
                if let Some(link) = &fault.link {
                    let conditions = link.conditions();
                    if link.clear {
                        if !conditions.is_empty() || conditions.direction.is_some() {
                            problems.push(format!(
                                "{field}: `clear` takes away every condition; write it alone"
                            ));
                        }
                    } else {
                        problems.extend(conditions.problems(&field));
                    }
                }
            }
            FaultKind::DiskError => {
                let disk = fault.disk_error.as_ref().expect("kind says so");
                if let Some(definition) = target {
                    if !definition.disk_is_writable(disk.disk) {
                        problems.push(format!(
                            "{field}.fault.disk_error.disk: {} is not a writable disk of this target (0 is the main disk when it is not a CD; k is the k-th entry of `disks` when it is an empty disk)",
                            disk.disk
                        ));
                    }
                }
            }
            FaultKind::Memory => {
                let memory = fault.memory.as_ref().expect("kind says so");
                let field = format!("{field}.fault.memory");
                match (memory.mb, memory.clear) {
                    (Some(mb), false) => {
                        if mb < 128 {
                            problems.push(format!("{field}.mb: {mb} is below 128"));
                        }
                        if let (Some(definition), Some(target)) = (target, target_name) {
                            for (number, cell) in cells.iter().enumerate() {
                                let memory_mb = cell
                                    .iter()
                                    .rev()
                                    .find(|setting| {
                                        setting.target == target && setting.field == "memory_mb"
                                    })
                                    .and_then(|setting| match setting.value {
                                        MatrixValue::Number(value) => Some(value),
                                        MatrixValue::Text(_) | MatrixValue::Flag(_) => None,
                                    })
                                    .unwrap_or_else(|| definition.memory_mb());
                                if mb > memory_mb {
                                    problems.push(if cells.len() > 1 {
                                        format!("{field}.mb: {mb} is more than the target's memory_mb ({memory_mb}) in matrix cell {}", number + 1)
                                    } else {
                                        format!("{field}.mb: {mb} is more than the target's memory_mb ({memory_mb})")
                                    });
                                    break;
                                }
                            }
                        }
                    }
                    (None, true) => {}
                    _ => problems.push(format!("{field}: write exactly one of `mb` and `clear`")),
                }
                problems.extend(timeout_problem(&field, memory.timeout));
            }
            FaultKind::Clock => {
                let clock = fault.clock.as_ref().expect("kind says so");
                let field = format!("{field}.fault.clock");
                match (&clock.to, &clock.by_s) {
                    (Some(to), None) => match parse_utc_seconds(to) {
                        Some(seconds) if CLOCK_RANGE_S.contains(&seconds) => {}
                        Some(_) => problems.push(format!(
                            "{field}.to: `{to}` is outside 1970-01-01 to 2099-12-31"
                        )),
                        None => problems.push(format!(
                            "{field}.to: `{to}` is not an RFC 3339 time in UTC (for example 2031-01-01T00:00:00Z)"
                        )),
                    },
                    (None, Some(by)) => {
                        if by.unsigned_abs() > CLOCK_OFFSET_MAX_S as u64 {
                            problems.push(format!(
                                "{field}.by_s: {by} is more than {CLOCK_OFFSET_MAX_S} seconds (100 years) either way"
                            ));
                        }
                    }
                    _ => problems.push(format!("{field}: write exactly one of `to` and `by_s`")),
                }
            }
        }
        // Clock placement: only while the target is stopped — before its
        // first boot, or after a power cut and before the next boot (N9).
        if let Some(name) = target_name {
            let state = placement.get(name).copied().unwrap_or_default();
            match kind {
                FaultKind::Clock if state.booted && !state.cut_since_boot => problems.push(format!(
                    "{field}.fault.clock: the target `{name}` is running here; a clock step must come before its first `boot`, or after a `power_cut` of it and before its next `boot`"
                )),
                FaultKind::PowerCut => {
                    if let Some(entry) = placement.iter_mut().find(|(key, _)| **key == name) {
                        entry.1.cut_since_boot = true;
                    }
                }
                _ => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The three-valued verdict
// ---------------------------------------------------------------------------

/// The only three results there are (L9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Inconclusive,
}

/// Why something is inconclusive. The set is closed (L9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Only an approximate source was available.
    ApproximateOnly,
    /// No `access` that can do this, or the login failed.
    NoAccess,
    /// The target was not running and the step needed it to be.
    TargetExited,
    /// The tool's own failure: anything no other reason covers.
    ToolError,
    /// The verifier ran out of memory (L8).
    VerifierMemory,
    /// The run was cancelled by the time this step was due: it was waiting
    /// and stopped, or it had not begun.
    Cancelled,
    /// Not executed: an earlier step failed, or the run was cancelled.
    NotRun,
    /// The whole definition contains no assertion. Only ever on a run, never
    /// on a step.
    NoAssert,
    /// A fault could not be brought about, for example the balloon did not
    /// take the memory back (M3 contract N7.3, N9: the amendment to L9).
    /// Only on a step. Not a reason that stops the run.
    FaultNotApplied,
    /// A baseline check names a target the agent's check has none of (M4
    /// contract Q8 item 2).
    BaselineTargetMissing,
    /// No inventory of the installed software could be taken: no package
    /// manager that is known, or one that did not answer whole (design
    /// 0036). Only on an `sbom` step. Not a reason that stops the run.
    NoInventory,
    /// The disk was not read, or not so that its answer can be relied on: no
    /// root file system was found, the reader broke or ran out of time, or a
    /// rule that counts has no answer or did not notice a defect planted
    /// for it. Only on an `audit` step. Not a reason that stops the run.
    NotRead,
}

impl Reason {
    /// Whether the steps after an inconclusive step with this reason are
    /// still executed. After most reasons they are: the later steps can still
    /// say something. After exactly these three they are not (L9, rule 3).
    pub fn stops_the_run(self) -> bool {
        matches!(
            self,
            Reason::TargetExited | Reason::VerifierMemory | Reason::Cancelled
        )
    }
}

/// The result of one step: a verdict, and a reason exactly when the verdict
/// is inconclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub verdict: Verdict,
    pub reason: Option<Reason>,
}

impl Outcome {
    pub const PASS: Outcome = Outcome {
        verdict: Verdict::Pass,
        reason: None,
    };
    pub const FAIL: Outcome = Outcome {
        verdict: Verdict::Fail,
        reason: None,
    };

    pub const fn inconclusive(reason: Reason) -> Outcome {
        Outcome {
            verdict: Verdict::Inconclusive,
            reason: Some(reason),
        }
    }

    /// Whether the pairing of verdict and reason is one the contract allows.
    pub fn is_well_formed(&self) -> bool {
        match self.verdict {
            Verdict::Inconclusive => self.reason.is_some(),
            _ => self.reason.is_none(),
        }
    }
}

/// What a step was doing when a method returned an error. The same error
/// code means different things in different places, so the mapping needs to
/// know the place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepAction {
    Boot,
    Wait,
    Input,
    CopyInto,
    CopyOutOf,
    FaultAfter,
    FaultWhenSerial,
    AssertSerial,
    AssertText,
    AssertStage,
    AssertExec,
    AssertFileSha256,
    /// `check/v2` (N9): faults that act on a running target, and the port
    /// assertion.
    FaultLink,
    FaultDisk,
    FaultMemory,
    FaultClock,
    AssertPort,
    /// `check/v1` on a peer target: the checker's look from outside.
    AssertProbe,
}

/// What an error from the method underneath was about. The methods report
/// several different things with one code, and the table gives them
/// different results: `INVALID_ARGUMENT` may say that there is no way in, or
/// that a file is too large; `NOT_FOUND` may be about a file in the target
/// or about one in the workspace (amendment 9).
///
/// Whoever turns the failure into an error knows which it was and says so
/// here, so that nothing has to be read out of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum About {
    /// No `access`, or this channel cannot do the operation.
    NoAccess,
    /// A file taken out of the target is larger than the limit.
    FileTooLarge,
    /// The target's side of a file: it is not there or cannot be read, or
    /// it cannot be written (no such directory, no permission, disk full).
    TargetFile,
    /// The workspace's side of a file: the one to send has gone, or the
    /// directory to put one into is not there.
    WorkspaceFile,
    /// Anything else.
    Other,
}

/// How a method's error becomes a step's result: the third table of L9, row
/// for row. Anything the table does not name is the tool's own error.
///
/// `boot` is the one step with a row of its own outside that table: an
/// emulator that does not come up is `target_exited`.
pub fn outcome_of_error(action: StepAction, code: ErrorCode, about: About) -> Outcome {
    use StepAction::*;
    let needs_access = matches!(
        action,
        CopyInto | CopyOutOf | AssertExec | AssertFileSha256 | AssertProbe
    );
    match code {
        ErrorCode::SysembleTimeout
            if matches!(
                action,
                Wait | CopyInto | CopyOutOf | AssertExec | AssertFileSha256 | FaultWhenSerial
            ) =>
        {
            Outcome::FAIL
        }
        // The target's side of a file: what is being tested did not have
        // it, could not show it, or would not take it.
        ErrorCode::SysembleNotFound
            if matches!(action, CopyInto | CopyOutOf | AssertFileSha256)
                && about == About::TargetFile =>
        {
            Outcome::FAIL
        }
        // The workspace's side says nothing about the target: the tool's.
        ErrorCode::SysembleInvalidArgument if needs_access && about == About::NoAccess => {
            Outcome::inconclusive(Reason::NoAccess)
        }
        ErrorCode::SysembleGuestUnreachable if needs_access => {
            Outcome::inconclusive(Reason::NoAccess)
        }
        // The balloon did not get there in time: the fault was not brought
        // about (N7.3).
        ErrorCode::SysembleTimeout if action == FaultMemory => {
            Outcome::inconclusive(Reason::FaultNotApplied)
        }
        ErrorCode::SysembleTargetExited
            if matches!(
                action,
                Boot | Wait
                    | Input
                    | CopyInto
                    | CopyOutOf
                    | FaultAfter
                    | FaultWhenSerial
                    | AssertText
                    | AssertExec
                    | AssertFileSha256
                    | FaultLink
                    | FaultDisk
                    | FaultMemory
                    | AssertProbe
            ) =>
        {
            Outcome::inconclusive(Reason::TargetExited)
        }
        ErrorCode::SysembleCancelled => Outcome::inconclusive(Reason::Cancelled),
        _ => Outcome::inconclusive(Reason::ToolError),
    }
}

/// The verdict of one execution of a definition, from its step results in
/// order (L9, "一次执行的整体判定").
///
/// - any `fail` → `fail`;
/// - otherwise any `inconclusive` → `inconclusive`, with the reason of the
///   first inconclusive step;
/// - otherwise `pass`, unless the definition asserts nothing, which is
///   `inconclusive` / `no_assert`.
///
/// An execution with no step results at all (it never started) is
/// `inconclusive` / `not_run`.
pub fn run_outcome(steps: &[Outcome], has_assert: bool) -> Outcome {
    if steps.is_empty() {
        return Outcome::inconclusive(Reason::NotRun);
    }
    if steps.iter().any(|step| step.verdict == Verdict::Fail) {
        return Outcome::FAIL;
    }
    if let Some(first) = steps
        .iter()
        .find(|step| step.verdict == Verdict::Inconclusive)
    {
        return Outcome::inconclusive(first.reason.unwrap_or(Reason::ToolError));
    }
    if has_assert {
        Outcome::PASS
    } else {
        Outcome::inconclusive(Reason::NoAssert)
    }
}

/// What happens to the step after `previous`: executed, or recorded as not
/// run. A step is not executed after a `fail`, nor after an inconclusive
/// step whose reason stops the run (L9, rules 1 and 3).
///
/// `not_run` is not one of the reasons that stop a run; it is what the steps
/// after the stop are recorded as. A step that follows one that was not run
/// is therefore not run either: the stop carries through to the end.
///
/// After a `wait` only a `pass` goes on, whatever kept it from one (`waited`;
/// revision 13): the steps after it count on what it waited for, and an exact
/// assertion that comes too early would say `fail` of a target that is only
/// not there yet.
pub fn runs_after(previous: Outcome, waited: bool) -> bool {
    match (previous.verdict, previous.reason) {
        (Verdict::Pass, _) => true,
        (Verdict::Fail, _) => false,
        (Verdict::Inconclusive, _) if waited => false,
        (Verdict::Inconclusive, Some(Reason::NotRun)) => false,
        (Verdict::Inconclusive, reason) => !reason.is_some_and(Reason::stops_the_run),
    }
}

/// How many executions ended in each verdict.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tally {
    pub pass: u32,
    pub fail: u32,
    pub inconclusive: u32,
}

impl Tally {
    pub fn of(runs: &[Verdict]) -> Tally {
        let mut tally = Tally::default();
        for verdict in runs {
            match verdict {
                Verdict::Pass => tally.pass += 1,
                Verdict::Fail => tally.fail += 1,
                Verdict::Inconclusive => tally.inconclusive += 1,
            }
        }
        tally
    }

    /// The verdict over all repetitions: `pass` only when every one passed,
    /// `fail` when any one failed, otherwise `inconclusive` (L9, "重复").
    pub fn verdict(&self) -> Verdict {
        if self.fail > 0 {
            Verdict::Fail
        } else if self.inconclusive > 0 || self.pass == 0 {
            Verdict::Inconclusive
        } else {
            Verdict::Pass
        }
    }
}

// ---------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------

/// How far a result can be trusted (0005 §12.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    /// Ran in the workspace, where the agent can reach everything.
    SelfTest,
    /// Ran in a sealed verifier the agent cannot enter.
    Sealed,
}

/// A range of bytes in a serial log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

/// The record of one step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StepRecord {
    /// Position in the definition, from 1.
    pub index: u32,
    pub kind: StepKind,
    /// The step as written. A password never appears here: steps do not
    /// carry one.
    pub params: Value,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
    /// 给人看的一句说明：等到了什么、哪条期望不成立、错误的原文。
    pub detail: Option<String>,
    /// RFC 3339 UTC；没有执行的步骤两项都是 `null`。
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    /// 这一步的结果依据的来源级别；不依据文字的步骤是 `null`。
    pub source: Option<TextSource>,
    /// 相关的帧的序号。
    pub frames: Vec<u32>,
    /// 相关的串口日志的字节范围。
    pub serial_range: Option<ByteRange>,
    /// `exec` 的退出码。
    pub exit_code: Option<i32>,
    /// `check/v2`：这一步作用在哪台被测机上；`check/v1` 与端口断言没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// `check/v2` 的故障：实际落下的与读回的（N11）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault: Option<FaultRecord>,
    /// 端口断言：从探针连的结果（N11）；`probe` 断言：检验机从外面看到的。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<super::StepProbe>,
    /// `sbom` 步骤：清单在哪、有多少、怎么得来的（设计 0036）；别的步骤没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sbom: Option<super::SbomRecord>,
    /// `audit` 步骤：报告在哪、各条规则的结果有几条；没有读出盘时、别的步骤没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit: Option<super::AuditRecord>,
}

/// What a fault step actually did (N11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FaultRecord {
    pub kind: FaultKind,
    /// 读回来的样子，一行一条：链路条件读回的规则、写错误那一层的节点、气球的实际大小与读到的时刻。
    pub readback: Vec<String>,
    /// 气球判了“没造成”之后的放回（N7.3）；没有放回时是 `null`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released: Option<BalloonRelease>,
}

/// The balloon given back after a memory fault was not brought about
/// (N7.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BalloonRelease {
    /// 发出放回的时刻，RFC 3339 UTC。
    pub at: String,
    /// 放回之前、之后各读一次的实际大小，MiB；读不到时是 `null`。
    pub before_mb: Option<u64>,
    pub after_mb: Option<u64>,
}

/// How a port assertion's connection went (N11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProbeRecord {
    pub net: String,
    pub address: String,
    pub port: u16,
    /// `open`：连上了；`refused`：被拒绝；`timeout`：时限内没有回音；`error`：探针自己出错。
    pub outcome: String,
    pub elapsed_ms: u64,
}

/// One cell of a matrix, as the job's result lists it (N10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MatrixCellResult {
    /// From 1, in the order the cells are made.
    pub cell: u32,
    pub settings: Vec<MatrixSetting>,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
    pub tally: Tally,
    /// 判定时这一格的证据；自测、或这一格没能开始（例如预算）时是 `null`。
    pub evidence: Option<String>,
    /// 这一格没能开始的原因，例如 `budget`；开始了是 `null`。
    pub not_started: Option<String>,
    /// 这一格从开始到结束的毫秒数（契约 N10 修订 4）。
    #[serde(default)]
    pub elapsed_ms: u64,
    /// 其中判定本身用的毫秒数：从要检验机到证据封存；没能开始时是 0。
    /// `elapsed_ms - verdict_ms` 是矩阵在判定之外的开销。
    #[serde(default)]
    pub verdict_ms: u64,
}

/// The record of one execution of the definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    /// Which repetition, from 1.
    pub run: u32,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
    pub steps: Vec<StepRecord>,
}

/// The result of `check.run` and of `verify.run`, delivered as the job's
/// result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckResult {
    pub protection: Protection,
    /// 全部重复合起来的判定。
    pub verdict: Verdict,
    /// 只执行一次时是那一次的原因；重复时是第一次没有结论的那一次的原因。
    pub reason: Option<Reason>,
    pub tally: Tally,
    pub runs: Vec<RunRecord>,
    /// 证据的编号；自测没有证据，是 `null`。
    pub evidence: Option<String>,
    /// 用到的近似来源、没能取得的东西，逐条。
    pub limitations: Vec<String>,
    /// 矩阵（N10）：每一格一行；没有矩阵时是空的，上面各项就是那一次的结果。
    /// 有矩阵时上面的 `verdict` 是整张表的总判定，`runs` 为空，`evidence` 是 `null`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<MatrixCellResult>,
    /// With `verify.run --baseline`: the baseline's checks and the
    /// deviations (M4 contract Q8 item 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<super::BaselineRun>,
    /// 判定的结果才有：得出结果时，检验的这份内容是否由人确认过。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_confirmed: Option<bool>,
}

/// Parameters of `check.run` and `verify.run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckRunParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 检验定义的路径，相对于工位的 `/work`。
    pub file: String,
    /// 覆盖定义里的 `repeat`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 100))]
    pub repeat: Option<u32>,
}

impl MethodParams for CheckRunParams {
    fn example() -> Value {
        json!({"env": "dev", "file": "check.yaml"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        match params.get("file").and_then(Value::as_str) {
            Some(file) if !is_work_relative_path(file) => vec![format!(
                "/params/file: `{file}` must be a path under /work (not absolute, no `..`)"
            )],
            _ => Vec::new(),
        }
    }
}

/// Parameters of `verify.run`: those of `check.run`, and a baseline to run
/// after the agent's own check (M4 contract Q8 item 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerifyRunParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 检验定义的路径，相对于工位的 `/work`。
    pub file: String,
    /// 覆盖定义里的 `repeat`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 100))]
    pub repeat: Option<u32>,
    /// 随 App 发的基线的名字；判定完自己的检验之后逐份判定它的检验。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub baseline: Option<String>,
}

impl VerifyRunParams {
    /// The part `check.run` shares.
    pub fn check(&self) -> CheckRunParams {
        CheckRunParams {
            env: self.env.clone(),
            file: self.file.clone(),
            repeat: self.repeat,
        }
    }
}

impl MethodParams for VerifyRunParams {
    fn example() -> Value {
        json!({"env": "dev", "file": "check.yaml"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        CheckRunParams::semantic_checks(params)
    }
}

/// What `check.run` and `verify.run` return at once: the job that carries
/// the [`CheckResult`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckRunStarted {
    pub job: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::methods::target::TARGET_API_VERSION;

    fn target(display: bool) -> TargetDefinition {
        serde_json::from_value(json!({
            "apiVersion": TARGET_API_VERSION,
            "image": "out/disk.img",
            "arch": "x86_64",
            "display": display,
        }))
        .unwrap()
    }

    fn check(steps: Value) -> CheckDefinition {
        serde_json::from_value(json!({
            "apiVersion": CHECK_API_VERSION,
            "target": "target.yaml",
            "steps": steps,
        }))
        .unwrap()
    }

    #[test]
    fn the_example_in_the_contract_parses_and_is_valid() {
        let definition: CheckDefinition = serde_json::from_value(json!({
            "apiVersion": "sysemble.dev/check/v1",
            "target": "target.yaml",
            "steps": [
                {"boot": {}},
                {"wait": {"stage": "login"}},
                {"assert": {"exec": "systemctl is-system-running", "expect_exit": 0}},
                {"fault": {"power_cut": {"when_serial": "Applying update", "timeout": 120}}},
                {"boot": {}},
                {"wait": {"stage": "login"}},
                {"assert": {"exec": "cat /etc/version", "expect_stdout": "1.0"}},
            ],
            "repeat": 1,
        }))
        .unwrap();
        assert_eq!(definition.problems(&target(true)), Vec::<String>::new());
        assert!(definition.has_assert());
        assert_eq!(definition.repeat(), 1);
        let kinds: Vec<StepKind> = definition.steps.iter().map(CheckStep::kind).collect();
        assert_eq!(
            kinds,
            [
                StepKind::Boot,
                StepKind::Wait,
                StepKind::Assert,
                StepKind::Fault,
                StepKind::Boot,
                StepKind::Wait,
                StepKind::Assert
            ]
        );
    }

    #[test]
    fn unknown_steps_and_unknown_assertions_do_not_parse() {
        for steps in [
            json!([{"boot": {}}, {"reboot": {}}]),
            json!([{"boot": {}}, {"assert": {"port": 22}}]),
            json!([{"boot": {"wait": true}}]),
            json!([{"boot": {}}, {"wait": {"stage": "desktop"}}]),
        ] {
            let result = serde_json::from_value::<CheckDefinition>(json!({
                "apiVersion": CHECK_API_VERSION,
                "target": "target.yaml",
                "steps": steps,
            }));
            assert!(result.is_err(), "{steps}");
        }
    }

    fn one_problem(definition: &CheckDefinition, display: bool, starts_with: &str) {
        let problems = definition.problems(&target(display));
        assert_eq!(problems.len(), 1, "{starts_with}: {problems:?}");
        assert!(
            problems[0].starts_with(starts_with),
            "{starts_with}: {problems:?}"
        );
    }

    #[test]
    fn what_is_refused_before_execution_starts() {
        // The first step must be `boot`.
        one_problem(
            &check(json!([{"wait": {"stage": "login"}}])),
            true,
            "steps[0]:",
        );
        one_problem(&check(json!([])), true, "steps:");

        // Missing or contradictory parameters.
        one_problem(
            &check(json!([{"boot": {}}, {"wait": {}}])),
            true,
            "steps[1].wait:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"wait": {"stage": "login", "serial": "x"}}])),
            true,
            "steps[1].wait:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"input": {}}])),
            true,
            "steps[1].input:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"input": {"type": "a", "key": "enter"}}])),
            true,
            "steps[1].input:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"copy": {"to": "/a"}}])),
            true,
            "steps[1].copy:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"fault": {"power_cut": {}}}])),
            true,
            "steps[1].fault.power_cut:",
        );
        one_problem(
            &check(
                json!([{"boot": {}}, {"fault": {"power_cut": {"after_s": 5, "when_serial": "x"}}}]),
            ),
            true,
            "steps[1].fault.power_cut:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"fault": {"power_cut": {"after_s": 3601}}}])),
            true,
            "steps[1].fault.power_cut.after_s",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"assert": {}}])),
            true,
            "steps[1].assert:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"assert": {"serial": "a", "text": "b"}}])),
            true,
            "steps[1].assert:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"assert": {"serial": "a", "expect_exit": 0}}])),
            true,
            "steps[1].assert:",
        );
        one_problem(
            &check(
                json!([{"boot": {}}, {"assert": {"file_sha256": {"path": "etc/x", "sha256": "0".repeat(64)}}}]),
            ),
            true,
            "steps[1].assert.file_sha256.path",
        );
        one_problem(
            &check(
                json!([{"boot": {}}, {"assert": {"file_sha256": {"path": "/etc/x", "sha256": "ABC"}}}]),
            ),
            true,
            "steps[1].assert.file_sha256.sha256",
        );

        // Keys: unknown names, and keys to the serial port.
        one_problem(
            &check(json!([{"boot": {}}, {"input": {"key": ["enter", "return"]}}])),
            true,
            "steps[1].input.key",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"input": {"key": "enter", "to": "serial"}}])),
            true,
            "steps[1].input.key",
        );

        // `repeat` outside 1–100.
        for repeat in [0, 101] {
            let mut definition = check(json!([{"boot": {}}]));
            definition.repeat = Some(repeat);
            one_problem(&definition, true, "repeat:");
        }
    }

    #[test]
    fn limits_and_misplaced_fields_in_steps() {
        // A fault's timeout belongs to `when_serial`.
        one_problem(
            &check(json!([{"boot": {}}, {"fault": {"power_cut": {"after_s": 5, "timeout": 10}}}])),
            true,
            "steps[1].fault.power_cut.timeout",
        );
        one_problem(
            &check(
                json!([{"boot": {}}, {"fault": {"power_cut": {"when_serial": "x", "timeout": 3601}}}]),
            ),
            true,
            "steps[1].fault.power_cut.timeout",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"fault": {"power_cut": {"when_serial": ""}}}])),
            true,
            "steps[1].fault.power_cut.when_serial",
        );
        // The boundaries of `after_s` and of every timeout.
        for (step, ok) in [
            (json!({"fault": {"power_cut": {"after_s": 0}}}), true),
            (json!({"fault": {"power_cut": {"after_s": 3600}}}), true),
            (json!({"wait": {"stage": "login", "timeout": 1}}), true),
            (json!({"wait": {"stage": "login", "timeout": 3600}}), true),
            (json!({"wait": {"stage": "login", "timeout": 0}}), false),
            (json!({"wait": {"stage": "login", "timeout": 3601}}), false),
            (
                json!({"copy": {"to": "/a", "src": "a", "timeout": 0}}),
                false,
            ),
            (json!({"assert": {"exec": "true", "timeout": 3601}}), false),
            (json!({"assert": {"exec": "true", "timeout": 3600}}), true),
        ] {
            let problems = check(json!([{"boot": {}}, step.clone()])).problems(&target(true));
            assert_eq!(problems.is_empty(), ok, "{step}: {problems:?}");
        }
        one_problem(
            &check(json!([{"boot": {}}, {"assert": {"exec": ""}}])),
            true,
            "steps[1].assert.exec",
        );
        // Both directions of a copy, and the kinds of path each takes.
        for (step, ok) in [
            (json!({"copy": {"to": "/tmp/a", "src": "out/a"}}), true),
            (
                json!({"copy": {"from": "/var/log/a", "dst": "logs/a"}}),
                true,
            ),
            (json!({"copy": {"to": "tmp/a", "src": "out/a"}}), false),
            (json!({"copy": {"to": "/tmp/a", "src": "/out/a"}}), false),
            (
                json!({"copy": {"from": "var/log/a", "dst": "logs/a"}}),
                false,
            ),
            (
                json!({"copy": {"from": "/var/log/a", "dst": "../a"}}),
                false,
            ),
            (json!({"copy": {"to": "/tmp/a", "dst": "a"}}), false),
        ] {
            let problems = check(json!([{"boot": {}}, step.clone()])).problems(&target(true));
            assert_eq!(problems.is_empty(), ok, "{step}: {problems:?}");
        }
    }

    #[test]
    fn results_round_trip() {
        let result = CheckResult {
            protection: Protection::SelfTest,
            verdict: Verdict::Fail,
            reason: None,
            tally: Tally {
                pass: 1,
                fail: 1,
                inconclusive: 0,
            },
            runs: vec![RunRecord {
                run: 1,
                verdict: Verdict::Fail,
                reason: None,
                steps: vec![
                    StepRecord {
                        index: 1,
                        kind: StepKind::Boot,
                        params: json!({}),
                        verdict: Verdict::Pass,
                        reason: None,
                        detail: None,
                        started_at: Some("2026-12-04T03:00:00Z".to_string()),
                        finished_at: Some("2026-12-04T03:00:01Z".to_string()),
                        source: None,
                        frames: vec![],
                        serial_range: None,
                        exit_code: None,
                        target: None,
                        fault: None,
                        probe: None,
                        sbom: None,
                        audit: None,
                    },
                    StepRecord {
                        index: 2,
                        kind: StepKind::Assert,
                        params: json!({"exec": "false"}),
                        verdict: Verdict::Fail,
                        reason: None,
                        detail: Some("expected exit 0, got 1".to_string()),
                        started_at: Some("2026-12-04T03:00:01Z".to_string()),
                        finished_at: Some("2026-12-04T03:00:02Z".to_string()),
                        source: None,
                        frames: vec![3, 4],
                        serial_range: Some(ByteRange { start: 10, end: 90 }),
                        exit_code: Some(1),
                        target: None,
                        fault: None,
                        probe: None,
                        sbom: None,
                        audit: None,
                    },
                    StepRecord {
                        index: 3,
                        kind: StepKind::Wait,
                        params: json!({"serial": "done"}),
                        verdict: Verdict::Inconclusive,
                        reason: Some(Reason::NotRun),
                        detail: None,
                        started_at: None,
                        finished_at: None,
                        source: None,
                        frames: vec![],
                        serial_range: None,
                        exit_code: None,
                        target: None,
                        fault: None,
                        probe: None,
                        sbom: None,
                        audit: None,
                    },
                ],
            }],
            evidence: None,
            limitations: vec![],
            cells: Vec::new(),
            baseline: None,
            check_confirmed: None,
        };
        let value = serde_json::to_value(&result).unwrap();
        assert_eq!(value["protection"], json!("self_test"));
        assert_eq!(value["runs"][0]["steps"][2]["reason"], json!("not_run"));
        assert_eq!(value["runs"][0]["steps"][1]["kind"], json!("assert"));
        let back: CheckResult = serde_json::from_value(value).unwrap();
        assert_eq!(back, result);
        // Unknown fields are refused, so a newer writer cannot slip a field
        // past an older reader unnoticed.
        let mut extra = serde_json::to_value(&result).unwrap();
        extra["signature"] = json!("x");
        assert!(serde_json::from_value::<CheckResult>(extra).is_err());
    }

    #[test]
    fn screen_steps_are_refused_when_the_target_has_no_display() {
        let screen_steps = [
            (json!({"wait": {"text": "login"}}), "steps[1].wait.text"),
            (json!({"assert": {"text": "login"}}), "steps[1].assert.text"),
            (json!({"input": {"type": "ls"}}), "steps[1].input:"),
            (json!({"input": {"key": "enter"}}), "steps[1].input:"),
        ];
        for (step, field) in screen_steps {
            let definition = check(json!([{"boot": {}}, step]));
            assert_eq!(definition.problems(&target(true)), Vec::<String>::new());
            one_problem(&definition, false, field);
        }
        // What does not need the screen stays allowed.
        let definition = check(json!([
            {"boot": {}},
            {"wait": {"serial": "login:"}},
            {"wait": {"stage": "login"}},
            {"input": {"type": "root\n", "to": "serial"}},
            {"assert": {"serial": "Linux version"}},
        ]));
        assert_eq!(definition.problems(&target(false)), Vec::<String>::new());
    }

    #[test]
    fn an_exec_assertion_with_no_expectation_expects_exit_zero() {
        let bare: AssertStep = serde_json::from_value(json!({"exec": "true"})).unwrap();
        assert_eq!(bare.effective_expect_exit(), Some(0));
        let exit: AssertStep =
            serde_json::from_value(json!({"exec": "x", "expect_exit": 3})).unwrap();
        assert_eq!(exit.effective_expect_exit(), Some(3));
        // Once any expectation is written, the exit code is only checked if
        // asked for.
        let stdout: AssertStep =
            serde_json::from_value(json!({"exec": "x", "expect_stdout": "1.0"})).unwrap();
        assert_eq!(stdout.effective_expect_exit(), None);
    }

    #[test]
    fn files_to_check_before_starting() {
        let definition = check(json!([
            {"boot": {}},
            {"copy": {"to": "/tmp/a", "src": "tools/a.sh"}},
            {"copy": {"from": "/var/log/b", "dst": "logs/b"}},
        ]));
        assert_eq!(definition.problems(&target(true)), Vec::<String>::new());
        assert_eq!(definition.referenced_files(), ["tools/a.sh"]);
        assert!(!definition.has_assert());
    }

    // ---- the error table of L9, row by row --------------------------------

    use About::{FileTooLarge, NoAccess, Other, TargetFile, WorkspaceFile};
    use ErrorCode::*;
    use StepAction::*;

    const ALL_ACTIONS: [StepAction; 12] = [
        Boot,
        Wait,
        Input,
        CopyInto,
        CopyOutOf,
        FaultAfter,
        FaultWhenSerial,
        AssertSerial,
        AssertText,
        AssertStage,
        AssertExec,
        AssertFileSha256,
    ];

    fn expect_for(code: ErrorCode, invalid: About, expected: &[(StepAction, Outcome)]) {
        for action in ALL_ACTIONS {
            let want = expected
                .iter()
                .find(|(listed, _)| *listed == action)
                .map(|(_, outcome)| *outcome)
                .unwrap_or(Outcome::inconclusive(Reason::ToolError));
            assert_eq!(
                outcome_of_error(action, code, invalid),
                want,
                "{action:?} / {code:?} / {invalid:?}"
            );
        }
    }

    #[test]
    fn a_timeout_is_a_fail_where_the_table_says_so() {
        let fail = Outcome::FAIL;
        expect_for(
            SysembleTimeout,
            Other,
            &[
                (Wait, fail),
                (CopyInto, fail),
                (CopyOutOf, fail),
                (AssertExec, fail),
                (AssertFileSha256, fail),
                (FaultWhenSerial, fail),
            ],
        );
    }

    #[test]
    fn a_file_the_target_lacks_cannot_show_or_will_not_take_is_a_fail() {
        expect_for(
            SysembleNotFound,
            TargetFile,
            &[
                (CopyInto, Outcome::FAIL),
                (CopyOutOf, Outcome::FAIL),
                (AssertFileSha256, Outcome::FAIL),
            ],
        );
    }

    #[test]
    fn a_file_the_workspace_lacks_says_nothing_about_the_target() {
        // The file to send has gone since the run began; the directory to
        // put one into is not there. Both are `NOT_FOUND`, neither is a fail.
        expect_for(SysembleNotFound, WorkspaceFile, &[]);
        // And a `NOT_FOUND` nobody said anything about is not guessed at.
        expect_for(SysembleNotFound, Other, &[]);
        for about in [WorkspaceFile, Other, NoAccess, FileTooLarge] {
            for action in [CopyInto, CopyOutOf, AssertFileSha256] {
                assert_eq!(
                    outcome_of_error(action, SysembleNotFound, about),
                    Outcome::inconclusive(Reason::ToolError),
                    "{action:?} / {about:?}"
                );
            }
        }
    }

    #[test]
    fn a_command_longer_than_the_limit_is_refused_before_anything_starts() {
        let at_the_limit = check(json!([
            {"boot": {}},
            {"assert": {"exec": "x".repeat(EXEC_COMMAND_MAX)}},
        ]));
        assert_eq!(at_the_limit.problems(&target(true)), Vec::<String>::new());
        let over = check(json!([
            {"boot": {}},
            {"assert": {"exec": "x".repeat(EXEC_COMMAND_MAX + 1)}},
        ]));
        let problems = over.problems(&target(true));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("steps[1].assert.exec: the command is 65537 bytes long"));
    }

    #[test]
    fn no_channel_and_no_login_are_no_access() {
        let no_access = Outcome::inconclusive(Reason::NoAccess);
        let rows = [
            (CopyInto, no_access),
            (CopyOutOf, no_access),
            (AssertExec, no_access),
            (AssertFileSha256, no_access),
        ];
        expect_for(SysembleInvalidArgument, NoAccess, &rows);
        expect_for(SysembleGuestUnreachable, Other, &rows);
    }

    #[test]
    fn a_file_too_large_to_take_out_is_the_tools_error() {
        expect_for(SysembleInvalidArgument, FileTooLarge, &[]);
        assert_eq!(
            outcome_of_error(CopyOutOf, SysembleInvalidArgument, FileTooLarge),
            Outcome::inconclusive(Reason::ToolError)
        );
    }

    #[test]
    fn a_target_that_is_not_running_is_target_exited_except_where_it_does_not_matter() {
        let exited = Outcome::inconclusive(Reason::TargetExited);
        expect_for(
            SysembleTargetExited,
            Other,
            &[
                (Boot, exited),
                (Wait, exited),
                (Input, exited),
                (CopyInto, exited),
                (CopyOutOf, exited),
                (FaultAfter, exited),
                (FaultWhenSerial, exited),
                (AssertText, exited),
                (AssertExec, exited),
                (AssertFileSha256, exited),
            ],
        );
        // `assert serial` and `assert stage` only read what is already
        // stored; they never get this error, and if they did it would be the
        // tool's own.
        for action in [AssertSerial, AssertStage] {
            assert_eq!(
                outcome_of_error(action, SysembleTargetExited, Other),
                Outcome::inconclusive(Reason::ToolError)
            );
        }
    }

    #[test]
    fn every_other_error_is_the_tools_error_and_every_outcome_is_well_formed() {
        for code in ErrorCode::ALL {
            for action in ALL_ACTIONS {
                for invalid in [NoAccess, FileTooLarge, Other] {
                    let outcome = outcome_of_error(action, code, invalid);
                    assert!(outcome.is_well_formed(), "{action:?} {code:?}");
                    assert_ne!(outcome.verdict, Verdict::Pass, "an error is never a pass");
                    assert_ne!(outcome.reason, Some(Reason::NoAssert));
                    assert_ne!(outcome.reason, Some(Reason::NotRun));
                }
            }
        }
        for code in [
            SysembleInternal,
            SysembleBusy,
            SysembleIntegrity,
            SysembleNotReady,
        ] {
            expect_for(code, Other, &[]);
        }
        assert_eq!(
            outcome_of_error(Wait, SysembleCancelled, Other),
            Outcome::inconclusive(Reason::Cancelled)
        );
    }

    // ---- adding step results up -------------------------------------------

    const PASS: Outcome = Outcome::PASS;
    const FAIL: Outcome = Outcome::FAIL;
    fn inc(reason: Reason) -> Outcome {
        Outcome::inconclusive(reason)
    }

    #[test]
    fn the_verdict_of_one_execution() {
        // All pass, with an assertion.
        assert_eq!(run_outcome(&[PASS, PASS, PASS], true), PASS);
        // All pass, but nothing was asserted: not a pass.
        assert_eq!(run_outcome(&[PASS, PASS], false), inc(Reason::NoAssert));
        // Any fail is a fail, whatever else there is.
        assert_eq!(run_outcome(&[PASS, FAIL, inc(Reason::NotRun)], true), FAIL);
        assert_eq!(
            run_outcome(&[inc(Reason::NoAccess), PASS, FAIL], true),
            FAIL
        );
        assert_eq!(run_outcome(&[PASS, FAIL], false), FAIL);
        // No fail, something inconclusive: the first reason wins.
        assert_eq!(
            run_outcome(
                &[PASS, inc(Reason::NoAccess), inc(Reason::ApproximateOnly)],
                true
            ),
            inc(Reason::NoAccess)
        );
        // Cancelled with no fail so far.
        assert_eq!(
            run_outcome(&[PASS, inc(Reason::Cancelled), inc(Reason::NotRun)], true),
            inc(Reason::Cancelled)
        );
        // Cancelled after a fail is still a fail.
        assert_eq!(
            run_outcome(&[FAIL, inc(Reason::NotRun), inc(Reason::NotRun)], true),
            FAIL
        );
        // Never started.
        assert_eq!(run_outcome(&[], true), inc(Reason::NotRun));
        // An inconclusive step outranks "no assertion".
        assert_eq!(
            run_outcome(&[PASS, inc(Reason::TargetExited)], false),
            inc(Reason::TargetExited)
        );
    }

    #[test]
    fn which_steps_still_run() {
        assert!(runs_after(PASS, false) && runs_after(PASS, true));
        assert!(!runs_after(FAIL, false) && !runs_after(FAIL, true));
        for reason in [Reason::ApproximateOnly, Reason::NoAccess, Reason::ToolError] {
            assert!(runs_after(inc(reason), false), "{reason:?}");
            assert!(!runs_after(inc(reason), true), "after a wait: {reason:?}");
            assert!(!reason.stops_the_run(), "{reason:?}");
        }
        // Exactly the three reasons the contract names stop a run.
        for reason in [
            Reason::TargetExited,
            Reason::VerifierMemory,
            Reason::Cancelled,
        ] {
            assert!(!runs_after(inc(reason), false), "{reason:?}");
            assert!(reason.stops_the_run(), "{reason:?}");
        }
        // `not_run` is not a fourth: it is how the steps after the stop are
        // recorded, and the stop carries through them.
        assert!(!Reason::NotRun.stops_the_run());
        assert!(!Reason::NoAssert.stops_the_run());
        assert!(!runs_after(inc(Reason::NotRun), false));
    }

    /// Walking a whole run with the two rules gives the records the contract
    /// describes: after a fail everything is `not_run`; after `no_access`
    /// the run goes on; after `target_exited` it does not.
    #[test]
    fn a_run_walked_step_by_step() {
        fn walk(results: &[Outcome]) -> Vec<Outcome> {
            let mut recorded: Vec<Outcome> = Vec::new();
            for result in results {
                let runs = recorded.last().is_none_or(|last| runs_after(*last, false));
                recorded.push(if runs { *result } else { inc(Reason::NotRun) });
            }
            recorded
        }
        assert_eq!(
            walk(&[PASS, FAIL, PASS, PASS]),
            [PASS, FAIL, inc(Reason::NotRun), inc(Reason::NotRun)]
        );
        assert_eq!(
            walk(&[PASS, inc(Reason::NoAccess), PASS, FAIL, PASS]),
            [PASS, inc(Reason::NoAccess), PASS, FAIL, inc(Reason::NotRun)]
        );
        assert_eq!(
            walk(&[PASS, inc(Reason::TargetExited), PASS, PASS]),
            [
                PASS,
                inc(Reason::TargetExited),
                inc(Reason::NotRun),
                inc(Reason::NotRun)
            ]
        );
        assert_eq!(
            run_outcome(&walk(&[PASS, inc(Reason::TargetExited), PASS]), true),
            inc(Reason::TargetExited)
        );
    }

    #[test]
    fn the_verdict_over_repetitions() {
        use Verdict::*;
        assert_eq!(Tally::of(&[Pass, Pass, Pass]).verdict(), Pass);
        // The contract's example: five runs, the third fails.
        let tally = Tally::of(&[Pass, Pass, Fail, Pass, Pass]);
        assert_eq!(
            tally,
            Tally {
                pass: 4,
                fail: 1,
                inconclusive: 0
            }
        );
        assert_eq!(tally.verdict(), Fail);
        assert_eq!(Tally::of(&[Fail, Fail]).verdict(), Fail);
        assert_eq!(Tally::of(&[Pass, Inconclusive]).verdict(), Inconclusive);
        assert_eq!(Tally::of(&[Inconclusive, Fail]).verdict(), Fail);
        assert_eq!(Tally::of(&[]).verdict(), Inconclusive);
    }

    #[test]
    fn the_wire_names_are_the_contracts() {
        assert_eq!(
            serde_json::to_value(Verdict::Inconclusive).unwrap(),
            json!("inconclusive")
        );
        let names: Vec<Value> = [
            Reason::ApproximateOnly,
            Reason::NoAccess,
            Reason::TargetExited,
            Reason::ToolError,
            Reason::VerifierMemory,
            Reason::Cancelled,
            Reason::NotRun,
            Reason::NoAssert,
        ]
        .iter()
        .map(|reason| serde_json::to_value(reason).unwrap())
        .collect();
        assert_eq!(
            names,
            [
                json!("approximate_only"),
                json!("no_access"),
                json!("target_exited"),
                json!("tool_error"),
                json!("verifier_memory"),
                json!("cancelled"),
                json!("not_run"),
                json!("no_assert")
            ]
        );
        assert_eq!(
            serde_json::to_value(Protection::SelfTest).unwrap(),
            json!("self_test")
        );
        assert_eq!(
            serde_json::to_value(AssertKind::FileSha256).unwrap(),
            json!("file_sha256")
        );
        assert!(Outcome::PASS.is_well_formed() && Outcome::FAIL.is_well_formed());
        assert!(!Outcome {
            verdict: Verdict::Inconclusive,
            reason: None
        }
        .is_well_formed());
        assert!(!Outcome {
            verdict: Verdict::Pass,
            reason: Some(Reason::NoAccess)
        }
        .is_well_formed());
    }

    #[test]
    fn run_params() {
        serde_json::from_value::<CheckRunParams>(CheckRunParams::example()).unwrap();
        assert!(CheckRunParams::semantic_checks(&json!({"file": "checks/pass.yaml"})).is_empty());
        assert_eq!(
            CheckRunParams::semantic_checks(&json!({"file": "/etc/check.yaml"})).len(),
            1
        );
    }
}
