//! Targets under test (`target.*`) and the `target/v1` and `target/v2`
//! definitions (M2 contract L4–L7; M3 contract N4–N7).
//!
//! These types are the contract in code. The methods are added to the
//! registry one work package at a time, together with their handlers; until
//! then nothing here is reachable from the command line.
//!
//! One rule holds for every path in this module and in [`super::check`]: it
//! is relative to the workspace's `/work`. Absolute paths and paths that
//! climb out with `..` are refused. The only exception is a path *inside the
//! target* (`to` / `from` of a copy, `path` of a file digest), which is
//! absolute in the target's own filesystem.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::MethodParams;

/// `apiVersion` of a target definition.
pub const TARGET_API_VERSION: &str = "sysemble.dev/target/v1";

/// `apiVersion` of a target definition with named networks and a clock (M3
/// contract N4).
pub const TARGET_API_VERSION_V2: &str = "sysemble.dev/target/v2";

/// A target may be on at most this many named networks (N4).
pub const NICS_MAX: usize = 4;

/// The default name of a target in a workspace, and the name the single
/// target of a `check/v1` definition has (N4, N9).
pub const DEFAULT_TARGET_NAME: &str = "main";

/// `clock.start` and `clock: {to}` must fall in this range, as Unix seconds:
/// 1970-01-01T00:00:00Z to 2099-12-31T23:59:59Z (N4).
pub const CLOCK_RANGE_S: std::ops::RangeInclusive<i64> = 0..=4_102_444_799;

/// `clock.offset_s` and `clock: {by_s}` are at most this far either way: 100
/// years of 365.25 days (N4).
pub const CLOCK_OFFSET_MAX_S: i64 = 3_155_760_000;

/// What a redacted secret is replaced with (L4, L10).
pub const REDACTED: &str = "<redacted>";

/// Largest file `target.copy` moves in either direction, in bytes (L5).
pub const COPY_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Each output stream of `target.exec` is cut to this many bytes (L5).
pub const EXEC_OUTPUT_MAX_BYTES: usize = 64 * 1024;

/// `target.ui` returns at most this many lines (L6).
pub const UI_MAX_LINES: usize = 60;

/// Default limit for the whole boot, in seconds (L7).
pub const DEFAULT_BOOT_TIMEOUT_S: u64 = 300;

/// Default limit for waiting on text, running a command and copying a file,
/// in seconds (L5).
pub const DEFAULT_STEP_TIMEOUT_S: u64 = 60;

/// Longest limit accepted anywhere in a definition or request, in seconds.
pub const MAX_TIMEOUT_S: u64 = 3600;

/// Headroom the hosting virtual machine keeps for itself, in MiB: a target
/// may use at most the host machine's memory minus this (L4).
pub const HOST_MEMORY_RESERVE_MB: u64 = 512;

// ---------------------------------------------------------------------------
// target/v1
// ---------------------------------------------------------------------------

/// CPU architecture of a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Arch {
    #[serde(rename = "x86_64")]
    X86_64,
    #[serde(rename = "aarch64")]
    Aarch64,
}

impl Arch {
    /// As a definition writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
        }
    }
}

/// Firmware a target starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Firmware {
    #[default]
    Uefi,
    Bios,
}

/// Where a target runs (design 0025; MP contract item 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TargetBackend {
    /// Emulated inside the workspace: anything boots, slowly.
    #[default]
    Emulated,
    /// On the host, beside the workspace, by the host's virtualization:
    /// images for the host's own processor only, near native speed.
    Peer,
    /// The workspace itself, as one of its checkpoints has it: only for a
    /// sealed verdict (MC contract, section 1).
    Workspace,
}

/// What a `backend: workspace` definition writes as its `image`: the disk of
/// the checkpoint being judged.
pub const CHECKPOINT_IMAGE: &str = "checkpoint";

impl TargetBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            TargetBackend::Emulated => "emulated",
            TargetBackend::Peer => "peer",
            TargetBackend::Workspace => "workspace",
        }
    }
}

/// `backend` as it is read: `emulated` is the same definition as none, so it
/// becomes none (MP contract item 1).
fn backend_normalized<'de, D>(deserializer: D) -> Result<Option<TargetBackend>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let written: Option<TargetBackend> = Option::deserialize(deserializer)?;
    Ok(written.filter(|backend| *backend != TargetBackend::Emulated))
}

/// One extra disk, attached after the main one in the order written.
///
/// Exactly one form: `{size_gb}` for an empty disk, or `{image, readonly:
/// true}` for an existing image. An existing image is only ever attached
/// read-only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetDisk {
    /// 一块空盘的大小，单位 GiB。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 1024))]
    pub size_gb: Option<u32>,
    /// 一份现成的镜像，路径相对于工位的 `/work`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// 现成的镜像必须写 `true`：只能只读接入。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readonly: Option<bool>,
}

/// Login over SSH. Exactly one of `password` and `key`.
///
/// `Debug` never prints the password, so a definition can be logged.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SshLogin {
    pub user: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// 私钥文件的路径，相对于工位的 `/work`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// 被测机里 SSH 服务的端口，默认 22。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 65535))]
    pub port: Option<u16>,
}

impl SshLogin {
    /// The port of the SSH service inside the target.
    pub fn port(&self) -> u16 {
        self.port.unwrap_or(22)
    }
}

impl std::fmt::Debug for SshLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshLogin")
            .field("user", &self.user)
            .field("password", &self.password.as_ref().map(|_| REDACTED))
            .field("key", &self.key)
            .field("port", &self.port)
            .finish()
    }
}

/// Login on the serial console.
///
/// The password may be empty: small systems often have an account without
/// one, and then there is no password prompt to answer. `Debug` never prints
/// the password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SerialLogin {
    pub user: String,
    pub password: String,
}

impl std::fmt::Debug for SerialLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SerialLogin")
            .field("user", &self.user)
            .field("password", &REDACTED)
            .finish()
    }
}

/// The only way the tool gets into a target. Exactly one of the two.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetAccess {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshLogin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<SerialLogin>,
}

/// Which channel an operation used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccessChannel {
    Ssh,
    Serial,
}

impl TargetAccess {
    /// The channel this access describes, when it describes exactly one.
    pub fn channel(&self) -> Option<AccessChannel> {
        match (&self.ssh, &self.serial) {
            (Some(_), None) => Some(AccessChannel::Ssh),
            (None, Some(_)) => Some(AccessChannel::Serial),
            _ => None,
        }
    }
}

/// A target definition (`target.yaml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetDefinition {
    #[serde(rename = "apiVersion")]
    pub api_version: String,
    /// 磁盘镜像（raw 或 qcow2）或 iso；路径相对于工位的 `/work`。是 iso 时从光驱启动。
    /// `backend: peer` 时只能是带 EFI 分区的裸盘，处理器架构与宿主相同，或 `local:<名字>`：用户在 App 里从安装盘装出来的本机镜像。
    pub image: String,
    /// 处理器架构：`x86_64` 或 `aarch64`。只有 `backend: workspace` 可以不写，不写就是工位自己的；写了就必须与它相同。`backend: peer` 时必须与宿主相同。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<Arch>,
    /// 默认 `emulated`：在工位里模拟。`peer`：在宿主上作为与工位平级的虚拟机运行，只接受与宿主同架构的裸盘，
    /// 总有画面与指点设备，没有具名网络与时钟。写了 `emulated` 与不写相同。
    /// `workspace`：工位自己，只用于判定；`image` 写 `checkpoint`，另外只能写 `arch`、`cpus`、`memory_mb`、`boot_timeout_s`。
    #[serde(
        default,
        deserialize_with = "backend_normalized",
        skip_serializing_if = "Option::is_none"
    )]
    pub backend: Option<TargetBackend>,
    /// 默认 `uefi`；`aarch64` 只能是 `uefi`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware: Option<Firmware>,
    /// 默认 2。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 8))]
    pub cpus: Option<u32>,
    /// 内存，单位 MiB，默认 2048。`emulated`：不能超过所在虚拟机的内存减 512。
    /// `peer`：不受工位的内存限制，与工位一起计入宿主的内存预算。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 128))]
    pub memory_mb: Option<u64>,
    /// 默认 `true`；`false` 时没有画面，也没有模拟键盘。`peer` 总有画面。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<bool>,
    /// 默认 `false`；`true` 时被测机多一个绝对定位的指点设备（virtio），`target.input` 的指点动作才送得进去。
    /// 它改变被测机的硬件，所以要写在定义里；需要有画面。`peer` 总有指点设备（默认 `true`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<bool>,
    /// 额外的盘，按顺序接在主盘后面。`peer` 至多 4 块；其中的 `image` 当作 U 盘挂上，被测机写的是它的一份克隆，所以也可以写 `readonly: false`。U 盘之间谁是 `sda` 谁是 `sdb` 每次起机可能不同，按卷标或大小认。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disks: Vec<TargetDisk>,
    /// 整个启动的上限，单位秒，默认 300。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 3600))]
    pub boot_timeout_s: Option<u64>,
    /// 工具进出被测机的唯一办法；不写就没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<TargetAccess>,
    /// `target/v2`：接在哪些具名网络上，按顺序接在管理网卡之后，最多 4 块（N4、N5）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub networks: Vec<TargetNic>,
    /// `target/v2`：硬件时钟的起点（N4、N7.4）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<TargetClock>,
    /// 只对 `backend: peer`：默认 `ssh`，一块只放运行时经 SSH 进来、被测机什么都出不去的网卡（端口是 `access.ssh.port`）；
    /// `none` 时没有网卡，进出只有串口。写了 `ssh` 与不写相同；`emulated` 的被测机不能写。
    #[serde(default, skip_serializing_if = "network_unwritten")]
    pub network: Option<PeerNetworkMode>,
    /// 只对 `backend: peer`（设计 0029）：`true` 时被测机多一块能出网的网卡，每次起机都要用户在 App 里批准。
    /// 默认没有；写 `false` 与不写相同。自测与判定起的机器始终没有。
    #[serde(
        default,
        deserialize_with = "switch_normalized",
        skip_serializing_if = "Option::is_none"
    )]
    pub outbound: Option<bool>,
    /// 只对 `backend: peer`（设计 0029）：`true` 时被测机有声音输出（没有麦克风）。默认没有；写 `false` 与不写相同。
    #[serde(
        default,
        deserialize_with = "switch_normalized",
        skip_serializing_if = "Option::is_none"
    )]
    pub sound: Option<bool>,
}

/// A switch that is off is the same definition as one that is not written.
fn switch_normalized<'de, D>(deserializer: D) -> Result<Option<bool>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.filter(|on| *on))
}

/// `network: ssh` is the same definition as none: it is not written out
/// (MP contract item 10).
fn network_unwritten(network: &Option<PeerNetworkMode>) -> bool {
    !matches!(network, Some(PeerNetworkMode::None))
}

/// One network interface on a named network (N4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetNic {
    /// 网络名，规则同工位名。
    pub name: String,
    /// 不写时由工具按“被测机名/网络名”算出（[`default_mac`]）。单播，六组两位十六进制，冒号分隔。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
}

/// Where the hardware clock starts (N4, N7.4). Exactly one of the two.
///
/// The clock behaves like a battery clock: `start` is what it reads at the
/// target's first boot; from then on it runs with real time, also while the
/// target is stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetClock {
    /// 第一次启动时硬件时钟的读数，UTC 的 RFC 3339，1970 到 2099 年。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    /// 比真实时间快多少秒，可以是负的，绝对值不超过 100 年。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_s: Option<i64>,
}

/// The MAC address the tool gives a network interface that has none
/// written: `52:54:00` followed by the first three bytes of
/// SHA-256(`<target name>/<network name>`) (N4).
pub fn default_mac(target: &str, network: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{target}/{network}").as_bytes());
    format!(
        "52:54:00:{:02x}:{:02x}:{:02x}",
        digest[0], digest[1], digest[2]
    )
}

/// Whether `mac` is six pairs of hexadecimal digits separated by colons and
/// is a unicast address (lowest bit of the first byte clear).
pub fn is_unicast_mac(mac: &str) -> bool {
    let parts: Vec<&str> = mac.split(':').collect();
    if parts.len() != 6
        || !parts
            .iter()
            .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return false;
    }
    u8::from_str_radix(parts[0], 16).is_ok_and(|first| first & 1 == 0)
}

/// Parse an RFC 3339 time in UTC (`Z` or `+00:00`, optional fraction) to
/// Unix seconds. Anything else is `None`.
pub fn parse_utc_seconds(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = text.get(range)?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let mut rest = &text[19..];
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        rest = &fraction[digits..];
    }
    if !matches!(rest, "Z" | "z" | "+00:00") {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days_in_month = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month[(month - 1) as usize]
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    // Days from 1970-01-01 to the given date (proleptic Gregorian).
    let (y, m) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// Whether `path` is acceptable as a path under the workspace's `/work`:
/// not empty, not absolute, no `..` component, no NUL.
pub fn is_work_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\0')
        && path.split('/').all(|part| part != "..")
}

/// Whether `path` is acceptable as a path inside a target: absolute, no NUL.
pub fn is_target_absolute_path(path: &str) -> bool {
    path.starts_with('/') && !path.contains('\0')
}

impl TargetDefinition {
    pub fn firmware(&self) -> Firmware {
        self.firmware.unwrap_or_default()
    }

    /// The architecture an emulated target's or a peer's definition writes:
    /// they always do ([`TargetDefinition::problems`]). A workspace has its
    /// host's, written or not, and only the runtime knows that one.
    pub fn written_arch(&self) -> Arch {
        self.arch.unwrap_or(Arch::X86_64)
    }

    pub fn cpus(&self) -> u32 {
        self.cpus.unwrap_or(2)
    }

    pub fn memory_mb(&self) -> u64 {
        self.memory_mb.unwrap_or(2048)
    }

    pub fn display(&self) -> bool {
        self.display.unwrap_or(true)
    }

    /// A peer target always has one.
    pub fn pointer(&self) -> bool {
        self.pointer.unwrap_or(self.is_peer())
    }

    pub fn backend(&self) -> TargetBackend {
        self.backend.unwrap_or_default()
    }

    pub fn is_peer(&self) -> bool {
        self.backend() == TargetBackend::Peer
    }

    /// The workspace itself, at a checkpoint (MC contract, section 1).
    pub fn is_workspace(&self) -> bool {
        self.backend() == TargetBackend::Workspace
    }

    /// A peer target's network: `ssh` unless `none` is written. `None` for
    /// an emulated target, which has the emulator's own.
    pub fn network(&self) -> Option<PeerNetworkMode> {
        self.is_peer()
            .then(|| self.network.unwrap_or(PeerNetworkMode::Ssh))
    }

    /// Whether the definition asks for a card that reaches out (design 0029
    /// §3). Asking is not having: starting it so takes the user's approval.
    pub fn wants_outbound(&self) -> bool {
        self.is_peer() && self.outbound == Some(true)
    }

    /// Whether the definition asks for sound output (design 0029 §4).
    pub fn wants_sound(&self) -> bool {
        self.is_peer() && self.sound == Some(true)
    }

    /// The same definition with `network: ssh` taken as unwritten (MP
    /// contract item 10): the two are one definition.
    pub fn normalized(mut self) -> Self {
        if self.network == Some(PeerNetworkMode::Ssh) {
            self.network = None;
        }
        self
    }

    pub fn boot_timeout_s(&self) -> u64 {
        self.boot_timeout_s.unwrap_or(DEFAULT_BOOT_TIMEOUT_S)
    }

    /// The channel `access` gives, if any.
    pub fn channel(&self) -> Option<AccessChannel> {
        self.access.as_ref().and_then(TargetAccess::channel)
    }

    /// Whether the definition is a `target/v2` one.
    pub fn is_v2(&self) -> bool {
        self.api_version == TARGET_API_VERSION_V2
    }

    /// The local image a peer target starts from, by name (design 0031).
    pub fn local_image(&self) -> Option<&str> {
        self.is_peer()
            .then(|| super::local_image_name(&self.image))
            .flatten()
    }

    /// Whether the main image is a CD (the file name ends in `.iso`, any
    /// case; contract L4, amendment 4).
    pub fn main_is_cdrom(&self) -> bool {
        self.image.to_ascii_lowercase().ends_with(".iso")
    }

    /// Whether disk `index` can take a write error (N7.2): 0 is the main disk
    /// when it is not a CD; `k` is the `k`-th entry of `disks` when it is an
    /// empty disk.
    pub fn disk_is_writable(&self, index: u32) -> bool {
        match index {
            0 => !self.main_is_cdrom(),
            k => self
                .disks
                .get(k as usize - 1)
                .is_some_and(|disk| disk.size_gb.is_some()),
        }
    }

    /// The MAC address of the interface on `network`, for a target called
    /// `target_name`: the one written, or [`default_mac`].
    pub fn mac_on(&self, target_name: &str, network: &str) -> Option<String> {
        self.networks
            .iter()
            .find(|nic| nic.name == network)
            .map(|nic| {
                nic.mac
                    .clone()
                    .unwrap_or_else(|| default_mac(target_name, network))
            })
    }

    /// Every problem with the definition on its own, each naming its field.
    /// Empty means valid. The memory limit against the hosting machine is a
    /// separate check ([`TargetDefinition::memory_problem`]) because it needs
    /// to know where the target will run.
    pub fn problems(&self) -> Vec<String> {
        self.problems_on(None)
    }

    /// The same, and what is wrong with it on a host with the processor
    /// `host`: a peer target runs on that one or not at all. `None` when
    /// there is no host to go by.
    pub fn problems_on(&self, host: Option<Arch>) -> Vec<String> {
        if self.is_workspace() {
            return self.workspace_problems();
        }
        let mut problems = Vec::new();
        if self.api_version != TARGET_API_VERSION && self.api_version != TARGET_API_VERSION_V2 {
            // What was found is not repeated: a value in the wrong place
            // can be one that must not be shown (contract L4, passwords).
            problems.push(format!(
                "apiVersion: expected `{TARGET_API_VERSION}` or `{TARGET_API_VERSION_V2}`"
            ));
        }
        if self.api_version == TARGET_API_VERSION {
            if !self.networks.is_empty() {
                problems.push(format!(
                    "networks: only a `{TARGET_API_VERSION_V2}` definition may have networks"
                ));
            }
            if self.clock.is_some() {
                problems.push(format!(
                    "clock: only a `{TARGET_API_VERSION_V2}` definition may have a clock"
                ));
            }
        }
        if self.pointer() && !self.display() {
            problems.push("pointer: a target without a display has no pointing device".to_string());
        }
        if self.networks.len() > NICS_MAX {
            problems.push(format!(
                "networks: {} interfaces; at most {NICS_MAX}",
                self.networks.len()
            ));
        }
        for (index, nic) in self.networks.iter().enumerate() {
            if !crate::is_env_name(&nic.name) {
                problems.push(format!(
                    "networks[{index}].name: `{}` must match {}",
                    nic.name,
                    crate::ENV_NAME_PATTERN
                ));
            }
            if self.networks[..index]
                .iter()
                .any(|other| other.name == nic.name)
            {
                problems.push(format!(
                    "networks[{index}].name: `{}` is already on the list",
                    nic.name
                ));
            }
            if let Some(mac) = &nic.mac {
                if !is_unicast_mac(mac) {
                    problems.push(format!(
                        "networks[{index}].mac: `{mac}` must be six pairs of hexadecimal digits separated by colons, and unicast"
                    ));
                }
            }
        }
        if let Some(clock) = &self.clock {
            match (&clock.start, &clock.offset_s) {
                (Some(start), None) => match parse_utc_seconds(start) {
                    Some(seconds) if CLOCK_RANGE_S.contains(&seconds) => {}
                    Some(_) => problems.push(format!(
                        "clock.start: `{start}` is outside 1970-01-01 to 2099-12-31"
                    )),
                    None => problems.push(format!(
                        "clock.start: `{start}` is not an RFC 3339 time in UTC (for example 2030-01-01T00:00:00Z)"
                    )),
                },
                (None, Some(offset)) => {
                    if offset.unsigned_abs() > CLOCK_OFFSET_MAX_S as u64 {
                        problems.push(format!(
                            "clock.offset_s: {offset} is more than {CLOCK_OFFSET_MAX_S} seconds (100 years) either way"
                        ));
                    }
                }
                _ => problems.push("clock: write exactly one of `start` and `offset_s`".to_string()),
            }
        }
        if !is_work_relative_path(&self.image) {
            problems.push(format!(
                "image: `{}` must be a path under /work (not absolute, no `..`)",
                self.image
            ));
        }
        if let Some(name) = super::local_image_name(&self.image) {
            if !self.is_peer() {
                problems.push(
                    "image: only a `backend: peer` target starts from a local image; write `backend: peer`, or name a file under /work"
                        .to_string(),
                );
            } else if !crate::is_env_name(name) {
                problems.push(format!(
                    "image: `{}` does not name a local image; the name after `{}` must match {}",
                    self.image,
                    super::LOCAL_IMAGE_PREFIX,
                    crate::ENV_NAME_PATTERN
                ));
            }
        }
        if self.arch.is_none() {
            problems.push(
                "arch: write `arch: x86_64` or `arch: aarch64`, the processor the image is for (only a `backend: workspace` target may leave it out)"
                    .to_string(),
            );
        }
        if self.arch == Some(Arch::Aarch64) && self.firmware() == Firmware::Bios {
            problems.push("firmware: aarch64 targets can only use `uefi`".to_string());
        }
        if self.is_peer() {
            problems.extend(self.peer_problems(host));
        } else if self.network.is_some() {
            problems.push(
                "network: only a `backend: peer` target has `network`; remove it (an emulated target has the emulator's own network)"
                    .to_string(),
            );
        }
        problems.extend(self.device_problems());
        if !(1..=8).contains(&self.cpus()) {
            problems.push(format!("cpus: {} is outside 1–8", self.cpus()));
        }
        if self.memory_mb() < 128 {
            problems.push(format!(
                "memory_mb: {} is below the minimum of 128",
                self.memory_mb()
            ));
        }
        if !(1..=MAX_TIMEOUT_S).contains(&self.boot_timeout_s()) {
            problems.push(format!(
                "boot_timeout_s: {} is outside 1–{MAX_TIMEOUT_S}",
                self.boot_timeout_s()
            ));
        }
        for (index, disk) in self.disks.iter().enumerate() {
            let field = format!("disks[{index}]");
            match (&disk.size_gb, &disk.image) {
                (Some(size), None) => {
                    if !(1..=1024).contains(size) {
                        problems.push(format!("{field}.size_gb: {size} is outside 1–1024"));
                    }
                    if disk.readonly.is_some() {
                        problems.push(format!(
                            "{field}.readonly: only meaningful together with `image`"
                        ));
                    }
                }
                (None, Some(image)) => {
                    if !is_work_relative_path(image) {
                        problems.push(format!(
                            "{field}.image: `{image}` must be a path under /work (not absolute, no `..`)"
                        ));
                    }
                    if self.is_peer() {
                        // A stick: the target writes to a clone of it.
                        if disk.readonly.is_none() {
                            problems.push(format!(
                                "{field}.readonly: write `readonly: true`, or `readonly: false` to let the target write to its own copy"
                            ));
                        }
                    } else if disk.readonly != Some(true) {
                        problems.push(format!(
                            "{field}.readonly: an existing image can only be attached read-only; write `readonly: true`"
                        ));
                    }
                }
                _ => problems.push(format!(
                    "{field}: write exactly one of `size_gb` (an empty disk) and `image` (an existing image)"
                )),
            }
        }
        if let Some(access) = &self.access {
            match (&access.ssh, &access.serial) {
                (Some(ssh), None) => {
                    if ssh.user.is_empty() {
                        problems.push("access.ssh.user: must not be empty".to_string());
                    }
                    match (&ssh.password, &ssh.key) {
                        (Some(_), None) => {}
                        (None, Some(key)) => {
                            if !is_work_relative_path(key) {
                                // Not repeated: people paste the key
                                // itself where its path belongs.
                                problems.push(
                                    "access.ssh.key: must be a path under /work (not absolute, no `..`)"
                                        .to_string(),
                                );
                            }
                        }
                        _ => problems.push(
                            "access.ssh: write exactly one of `password` and `key`".to_string(),
                        ),
                    }
                    if ssh.port == Some(0) {
                        problems.push("access.ssh.port: 0 is not a port".to_string());
                    }
                }
                (None, Some(serial)) => {
                    if serial.user.is_empty() {
                        problems.push("access.serial.user: must not be empty".to_string());
                    }
                }
                _ => problems.push("access: write exactly one of `ssh` and `serial`".to_string()),
            }
        }
        problems
    }

    /// What a `backend: workspace` definition may say (MC contract, item 1):
    /// its size, and nothing about what the workspace already is. Its `arch`
    /// is that of the host, which only the runtime knows, so it can be left
    /// out: the definition then fits a workspace of either.
    fn workspace_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.api_version != TARGET_API_VERSION {
            problems.push(format!("apiVersion: expected `{TARGET_API_VERSION}`"));
        }
        if self.image != CHECKPOINT_IMAGE {
            problems.push(format!(
                "image: with `backend: workspace` write `image: {CHECKPOINT_IMAGE}`: the disk judged is the checkpoint's"
            ));
        }
        for (written, field) in [
            (self.firmware.is_some(), "firmware"),
            (self.display.is_some(), "display"),
            (self.pointer.is_some(), "pointer"),
            (!self.disks.is_empty(), "disks"),
            (self.access.is_some(), "access"),
            (!self.networks.is_empty(), "networks"),
            (self.clock.is_some(), "clock"),
            (self.network.is_some(), "network"),
        ] {
            if written {
                problems.push(format!(
                    "{field}: a `backend: workspace` target is the workspace as it is; remove `{field}`"
                ));
            }
        }
        if !(1..=8).contains(&self.cpus()) {
            problems.push(format!("cpus: {} is outside 1–8", self.cpus()));
        }
        if self.memory_mb() < 512 {
            problems.push(format!(
                "memory_mb: {} is below the minimum of 512 for a workspace",
                self.memory_mb()
            ));
        }
        if !(1..=MAX_TIMEOUT_S).contains(&self.boot_timeout_s()) {
            problems.push(format!(
                "boot_timeout_s: {} is outside 1–{MAX_TIMEOUT_S}",
                self.boot_timeout_s()
            ));
        }
        problems
    }

    /// `outbound` and `sound` (design 0029): only a peer target's, and
    /// reaching out needs a network.
    fn device_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if !self.is_peer() {
            for (field, asked) in [("outbound", self.outbound), ("sound", self.sound)] {
                if asked == Some(true) {
                    problems.push(format!(
                        "{field}: only a `backend: peer` target may have `{field}: true`; remove it, or write `backend: peer`"
                    ));
                }
            }
        } else if self.wants_outbound() && self.network() == Some(PeerNetworkMode::None) {
            problems.push(
                "outbound: a target with `network: none` has no network card, so it cannot reach out; remove one of the two"
                    .to_string(),
            );
        }
        problems
    }

    /// What a `backend: peer` target cannot have (MP contract item 2), each
    /// naming its field, why, and what to do. Whether the image is a raw
    /// disk is looked at where the file can be read.
    fn peer_problems(&self, host: Option<Arch>) -> Vec<String> {
        let mut problems = Vec::new();
        if let (Some(here), Some(arch)) = (host.map(Arch::as_str), self.arch) {
            if arch.as_str() != here {
                problems.push(format!(
                    "arch: a `backend: peer` target runs on the host's own processor, so it must be `{here}`; write `arch: {here}`, or leave out `backend` to emulate it"
                ));
            }
        }
        // Of an aarch64 one it has been said already.
        if self.firmware() == Firmware::Bios && self.arch != Some(Arch::Aarch64) {
            problems.push(
                "firmware: a `backend: peer` target starts from `uefi`; write `firmware: uefi` or leave it out"
                    .to_string(),
            );
        }
        if self.main_is_cdrom() {
            problems.push(
                "image: a `backend: peer` target starts from a raw disk image, not an ISO; install to a raw disk in the workspace first, or leave out `backend`"
                    .to_string(),
            );
        }
        if self.disks.len() > super::EXTRA_DISKS_MAX {
            problems.push(format!(
                "disks: a `backend: peer` target has at most {} disks beside its main one; remove `disks` beyond that",
                super::EXTRA_DISKS_MAX
            ));
        }
        for (index, disk) in self.disks.iter().enumerate() {
            if disk
                .size_gb
                .is_some_and(|size| u64::from(size) > super::INSTALL_DISK_GB_MAX)
            {
                problems.push(format!(
                    "disks[{index}].size_gb: an empty disk of a `backend: peer` target is at most {} GB",
                    super::INSTALL_DISK_GB_MAX
                ));
            }
        }
        if !self.networks.is_empty() {
            problems.push(
                "networks: a `backend: peer` target is on no named network; remove `networks`"
                    .to_string(),
            );
        }
        if self.clock.is_some() {
            problems.push(
                "clock: the clock of a `backend: peer` target cannot be moved; remove `clock`"
                    .to_string(),
            );
        }
        if self.display == Some(false) {
            problems.push(
                "display: a `backend: peer` target always has a display; remove `display: false`"
                    .to_string(),
            );
        }
        if self.pointer == Some(false) {
            problems.push(
                "pointer: a `backend: peer` target always has a pointing device; remove `pointer: false`"
                    .to_string(),
            );
        }
        problems
    }

    /// The memory rule of L4: a target may use at most the hosting virtual
    /// machine's memory minus [`HOST_MEMORY_RESERVE_MB`]. Returns the message
    /// to refuse with, giving both numbers. A peer target is not in the
    /// workspace and is not held to it: the host's memory budget is.
    pub fn memory_problem(&self, host_memory_mb: u64) -> Option<String> {
        if self.is_peer() {
            return None;
        }
        let limit = host_memory_mb.saturating_sub(HOST_MEMORY_RESERVE_MB);
        (self.memory_mb() > limit).then(|| {
            format!(
                "memory_mb: {} is more than this machine can give a target ({host_memory_mb} MiB minus {HOST_MEMORY_RESERVE_MB} = {limit} MiB)",
                self.memory_mb()
            )
        })
    }

    /// The definition as it is stored in evidence and shown anywhere the tool
    /// writes it out: passwords replaced, everything else as written (L4).
    /// A private key is a path here, so it stays.
    pub fn redacted(&self) -> Self {
        let mut copy = self.clone();
        if let Some(access) = copy.access.as_mut() {
            if let Some(ssh) = access.ssh.as_mut() {
                if ssh.password.is_some() {
                    ssh.password = Some(REDACTED.to_string());
                }
            }
            if let Some(serial) = access.serial.as_mut() {
                serial.password = REDACTED.to_string();
            }
        }
        copy
    }

    /// Every file under `/work` the definition refers to: the main image,
    /// existing disk images, and the private key. A local image is not one:
    /// the runtime keeps it.
    pub fn referenced_files(&self) -> Vec<&str> {
        if self.is_workspace() {
            return Vec::new();
        }
        let mut files = Vec::new();
        if self.local_image().is_none() {
            files.push(self.image.as_str());
        }
        files.extend(self.disks.iter().filter_map(|disk| disk.image.as_deref()));
        if let Some(key) = self
            .access
            .as_ref()
            .and_then(|access| access.ssh.as_ref())
            .and_then(|ssh| ssh.key.as_deref())
        {
            files.push(key);
        }
        files
    }
}

// ---------------------------------------------------------------------------
// Shared vocabulary: stages, sources, frames, keys
// ---------------------------------------------------------------------------

/// Boot stages, in order. A target only ever moves forward (L7).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Firmware,
    Bootloader,
    Kernel,
    Initrd,
    Init,
    Login,
}

impl Stage {
    /// Every stage, in order.
    pub const ALL: [Stage; 6] = [
        Stage::Firmware,
        Stage::Bootloader,
        Stage::Kernel,
        Stage::Initrd,
        Stage::Init,
        Stage::Login,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Firmware => "firmware",
            Stage::Bootloader => "bootloader",
            Stage::Kernel => "kernel",
            Stage::Initrd => "initrd",
            Stage::Init => "init",
            Stage::Login => "login",
        }
    }
}

/// Where a piece of text came from (L6). Only the first two are exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextSource {
    /// The serial log.
    Serial,
    /// The text buffer of the display.
    Textbuf,
    /// Text recognition on the host. Approximate.
    Ocr,
}

impl TextSource {
    /// Whether a verdict may rest on text from this source.
    pub fn is_exact(self) -> bool {
        !matches!(self, TextSource::Ocr)
    }
}

/// What the display is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    /// 720×400 with a non-empty text buffer.
    Text,
    Graphics,
    /// The definition says `display: false`.
    None,
}

/// Whether a target is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TargetState {
    Running,
    Stopped,
    /// The emulator has stopped the target because the storage under it is
    /// full (M3 contract N4, N7.2). Not a fault anyone injects.
    Paused,
}

/// One frame of the display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameInfo {
    /// SHA-256 of the PNG, hex.
    pub digest: String,
    pub width: u32,
    pub height: u32,
    /// When it was taken, RFC 3339 UTC.
    pub taken_at: String,
}

/// A rectangle of a frame, in the frame's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Region {
    /// Parse the command line's `x,y,width,height`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let parts: Vec<&str> = text.split(',').collect();
        let numbers: Option<Vec<u32>> = parts
            .iter()
            .map(|part| part.trim().parse::<u32>().ok())
            .collect();
        match numbers.as_deref() {
            Some([x, y, width, height]) if parts.len() == 4 => Ok(Region {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
            }),
            _ => Err(format!(
                "region `{text}` is not four non-negative integers `x,y,width,height`"
            )),
        }
    }

    /// Whether the rectangle is non-empty and lies inside a frame of the
    /// given size.
    pub fn fits(&self, frame_width: u32, frame_height: u32) -> bool {
        self.width > 0
            && self.height > 0
            && self
                .x
                .checked_add(self.width)
                .is_some_and(|right| right <= frame_width)
            && self
                .y
                .checked_add(self.height)
                .is_some_and(|bottom| bottom <= frame_height)
    }
}

/// Where a recognised line sits on the screen: one of nine cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScreenCell {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    MiddleCenter,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

/// Where typed text or keys are sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputSink {
    /// The emulated keyboard.
    #[default]
    Keyboard,
    /// The serial port; text only.
    Serial,
}

/// Keys that have a name of their own. A key name is one of these, a single
/// ASCII letter or digit, or either of those with modifiers in front, in the
/// order `ctrl-`, `alt-`, `shift-` (for example `ctrl-alt-del`, `ctrl-c`,
/// `shift-tab`).
pub const NAMED_KEYS: &[&str] = &[
    "enter",
    "esc",
    "tab",
    "space",
    "backspace",
    "del",
    "insert",
    "home",
    "end",
    "pgup",
    "pgdn",
    "up",
    "down",
    "left",
    "right",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
];

/// Modifiers, in the only order they may be written.
pub const KEY_MODIFIERS: &[&str] = &["ctrl", "alt", "shift"];

/// The most pointer actions one `target.input` call takes.
pub const POINTER_ACTIONS_MAX: usize = 64;

/// The most lines one `scroll` action scrolls, either way.
pub const SCROLL_LINES_MAX: i32 = 100;

/// A button of the pointing device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
}

impl PointerButton {
    pub fn as_str(self) -> &'static str {
        match self {
            PointerButton::Left => "left",
            PointerButton::Right => "right",
            PointerButton::Middle => "middle",
        }
    }

    fn parse(text: &str) -> Option<PointerButton> {
        match text {
            "left" => Some(PointerButton::Left),
            "right" => Some(PointerButton::Right),
            "middle" => Some(PointerButton::Middle),
            _ => None,
        }
    }
}

/// One pointer action of `target.input`. Positions are pixels of the
/// target's screen, counted from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerAction {
    Move {
        x: u32,
        y: u32,
    },
    Press(PointerButton),
    Release(PointerButton),
    Click {
        x: u32,
        y: u32,
        button: PointerButton,
    },
    /// Positive scrolls down.
    Scroll {
        lines: i32,
    },
}

/// Read one pointer action as it is written in `target.input`:
/// `move:X,Y`, `click:X,Y` or `click:X,Y,BUTTON`, `press:BUTTON`,
/// `release:BUTTON`, `scroll:LINES`. The error says what is wrong.
pub fn parse_pointer_action(text: &str) -> Result<PointerAction, String> {
    const FORMS: &str =
        "the forms are move:X,Y  click:X,Y[,BUTTON]  press:BUTTON  release:BUTTON  scroll:LINES";
    let (kind, rest) = text
        .split_once(':')
        .ok_or_else(|| format!("`{text}` is not a pointer action; {FORMS}"))?;
    let button = |name: &str| {
        PointerButton::parse(name)
            .ok_or_else(|| format!("`{name}` is not a button; the buttons are left, right, middle"))
    };
    let position = |x: &str, y: &str| -> Result<(u32, u32), String> {
        match (x.parse::<u32>(), y.parse::<u32>()) {
            (Ok(x), Ok(y)) => Ok((x, y)),
            _ => Err(format!(
                "`{x},{y}` is not a position; a position is two whole numbers, X,Y"
            )),
        }
    };
    let parts: Vec<&str> = rest.split(',').collect();
    match (kind, parts.as_slice()) {
        ("move", [x, y]) => {
            let (x, y) = position(x, y)?;
            Ok(PointerAction::Move { x, y })
        }
        ("click", [x, y]) => {
            let (x, y) = position(x, y)?;
            Ok(PointerAction::Click {
                x,
                y,
                button: PointerButton::Left,
            })
        }
        ("click", [x, y, name]) => {
            let (x, y) = position(x, y)?;
            Ok(PointerAction::Click {
                x,
                y,
                button: button(name)?,
            })
        }
        ("press", [name]) => Ok(PointerAction::Press(button(name)?)),
        ("release", [name]) => Ok(PointerAction::Release(button(name)?)),
        ("scroll", [lines]) => match lines.parse::<i32>() {
            Ok(lines) if lines != 0 && lines.abs() <= SCROLL_LINES_MAX => {
                Ok(PointerAction::Scroll { lines })
            }
            _ => Err(format!(
                "`{lines}` is not a number of lines; it is a whole number from -{SCROLL_LINES_MAX} to {SCROLL_LINES_MAX}, not 0"
            )),
        },
        _ => Err(format!("`{text}` is not a pointer action; {FORMS}")),
    }
}

/// Whether `name` is a key name (see [`NAMED_KEYS`]).
pub fn is_key_name(name: &str) -> bool {
    let mut rest = name;
    for modifier in KEY_MODIFIERS {
        if let Some(after) = rest
            .strip_prefix(modifier)
            .and_then(|after| after.strip_prefix('-'))
        {
            rest = after;
        }
    }
    if NAMED_KEYS.contains(&rest) {
        return true;
    }
    let mut chars = rest.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(c), None) if c.is_ascii_lowercase() || c.is_ascii_digit()
    )
}

// ---------------------------------------------------------------------------
// target.up / target.down / target.status
// ---------------------------------------------------------------------------

/// Parameters of `target.up`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetUpParams {
    /// 工位名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）。带 `file` 时不给就是 `main`；不带时工位里只有一台可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 被测机定义的路径，相对于工位的 `/work`。给了就新建一台；不给就把已停止的那一台在原来的覆盖层上再次启动。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

impl MethodParams for TargetUpParams {
    fn example() -> Value {
        json!({"env": "dev", "file": "target.yaml"})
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

/// Result of `target.up`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetUpResult {
    /// `true`：按定义新建的；`false`：已停止的那一台再次启动。
    pub created: bool,
    pub arch: Arch,
    pub memory_mb: u64,
    pub display: bool,
    /// 定义里写的通道；没有 `access` 时是 `null`。
    pub access: Option<AccessChannel>,
    /// 被测机在哪里运行：`emulated` 或 `peer`。
    pub backend: TargetBackend,
    /// 平级被测机新建时，宿主的文件系统不能克隆镜像而整份拷贝了它：多占的字节数。克隆了、或不是新建时没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_copied_bytes: Option<u64>,
}

/// Parameters of `target.down`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetDownParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 只停掉，覆盖层、保存点、帧与日志都保留。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
}

impl MethodParams for TargetDownParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `target.down`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetDownResult {
    /// 调用之前的状态；没有被测机时是 `null`（照样算成功）。
    pub was: Option<TargetState>,
    /// 是否还留着（`--keep`）。
    pub kept: bool,
}

/// Parameters shared by the read-only target queries that take nothing but
/// the workspace: `target.status`, `target.ui`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetQueryParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl MethodParams for TargetQueryParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// A stage a target has reached during its current boot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StageReached {
    pub stage: Stage,
    /// Where the rule that matched was looking.
    pub source: TextSource,
    /// 宿主注意到的时刻（不是它发生的时刻），RFC 3339 UTC。
    pub at: String,
    /// 命中的那条规则的 `id`。
    pub rule: String,
    /// 命中的那一行，至多 200 个字符。
    pub line: String,
}

/// Result of `target.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetStatusResult {
    pub state: TargetState,
    /// 已停止时：模拟器的退出码；被信号结束时是 `null`。
    pub exit_code: Option<i32>,
    /// 已停止时：停下的时间。
    pub stopped_at: Option<String>,
    /// 这次启动的时间。
    pub started_at: String,
    /// 这次启动已到的阶段，按阶段的先后；没有观察到的阶段不在里面。每一条的 `at` 是宿主注意到它的时刻，
    /// 所以靠后的阶段的时刻可以早于靠前的（先看到了画面上的登录提示，后来才读串口）。
    pub stages: Vec<StageReached>,
    pub display_mode: DisplayMode,
    /// 最后一帧的时间；还没有帧时是 `null`。
    pub last_frame_at: Option<String>,
    pub access: Option<AccessChannel>,
    /// 现有的保存点，`t1`、`t2`…
    pub checkpoints: Vec<String>,
    /// `state` 是 `paused` 时停住的原因（M3 N4、N7.2）：`io_error`——被测机所在的存储满了，模拟器把它停住。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_reason: Option<PausedReason>,
    /// 具名网卡（M3 N8）：网络、MAC、是否拔着、现在的链路条件。没有具名网卡时是空的。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interfaces: Vec<super::InterfaceStatus>,
    /// 开着写错误的盘（M3 N7.2）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disk_errors: Vec<u32>,
    /// 气球的目标与实际大小（M3 N7.3）；没有动过气球时是 `null`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balloon: Option<BalloonStatus>,
    /// 硬件时钟比真实时间快多少毫秒（M3 N7.4）；与真实时间相同（没有设过时钟，或偏移是 0）时是 `null`，这时启动的命令行里也没有 `-rtc base`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_offset_ms: Option<i64>,
    /// 被测机在哪里运行：`emulated`（工位里模拟）或 `peer`（宿主上与工位平级的虚拟机）。
    pub backend: TargetBackend,
    /// 只有 `backend` 是 `peer` 时才有：宿主上那台虚拟机的情况。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<PeerTargetStatus>,
    /// 只有 `backend` 是 `peer` 时才有：这台被测机的窗口与当前画面的大小。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<TargetWindowStatus>,
    /// 现在开着的、进这台被测机的转发；没有时没有这一项。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forwards: Vec<super::ForwardInfo>,
    /// 只有 `backend` 是 `peer` 时才有：这台被测机是否挂起着，以及能不能挂起。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspend: Option<super::SuspendStatus>,
    /// 工位停着、用记录回答时的说明，或窗口状态这一次没有确认的说明；其他时候没有。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// The window of a peer target, in `target.status` (MV contract 2.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetWindowStatus {
    /// 窗口状态是否确认过。`false`：这一次没有问到，窗口的各项是最后一次收到的值。
    pub known: bool,
    /// 窗口的各项是什么时候的，UTC，毫秒精度。
    pub as_of: String,
    /// 窗口是否开着。先看 `known`：它是 `false` 时，这个值不代表现在。
    pub open: bool,
    /// 窗口是否全屏。
    pub fullscreen: bool,
    /// 客户机的分辨率是否跟随窗口的大小。现在恒为 `false`：窗口拉大时画面等比缩放。
    pub resizes: bool,
    /// 客户机当前画面的宽度，单位像素。
    pub current_width: u32,
    /// 客户机当前画面的高度，单位像素。
    pub current_height: u32,
}

/// What `target.status` says of a peer target besides the rest (MP contract
/// item 7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PeerTargetStatus {
    /// 宿主上运行这台虚拟机的辅助进程是否在运行。
    pub helper_running: bool,
    /// 这次启动串口上是否有过输出。
    pub serial_seen: bool,
    /// 串口上一直没有输出、离这次启动的 `started_at` 已过 30 秒时，说明可能的原因与办法；否则是 `null`。
    pub hint: Option<String>,
    pub network: PeerNetworkStatus,
    /// 这一次启动给了能出网的网卡（设计 0029）；没有给时没有这一项。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outbound: bool,
    /// 这一次启动有声音输出；没有时没有这一项。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sound: bool,
}

/// A peer target's network (MP contract items 7 and 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PeerNetworkStatus {
    /// `ssh`：只放宿主经 SSH 进来，被测机出不去；`none`：没有网卡。
    pub mode: PeerNetworkMode,
    /// 被测机经 DHCP 拿到的地址；还没拿到，或 `mode` 是 `none` 时是 `null`。
    pub address: Option<String>,
    /// 丢掉的、发往网关以外地址的帧数。
    pub dropped_outbound: u64,
    /// 丢掉的、发给网关但不属于任何连接的帧数（不含地址解析与 DHCP）。
    pub dropped_to_gateway: u64,
}

impl PeerNetworkStatus {
    /// A target without a network card.
    pub fn none() -> Self {
        Self {
            mode: PeerNetworkMode::None,
            address: None,
            dropped_outbound: 0,
            dropped_to_gateway: 0,
        }
    }
}

/// How a peer target is networked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PeerNetworkMode {
    Ssh,
    None,
}

/// The hint `target.status` gives for a peer target whose serial port has
/// said nothing 30 seconds after it started (MP contract item 7).
pub const PEER_SILENT_SERIAL_HINT: &str = "this image may not write to the kind of serial port the host's virtualization gives; for a serial console add `console=hvc0` to the kernel command line";

/// How long after `started_at` a silent serial port earns the hint.
pub const PEER_SILENT_SERIAL_AFTER_S: u64 = 30;

/// Why a target is paused (M3 contract N4, N7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PausedReason {
    /// The storage under the target is full; the emulator stopped it.
    IoError,
}

// ---------------------------------------------------------------------------
// target.wait
// ---------------------------------------------------------------------------

/// Parameters of `target.wait`. Exactly one of `serial`, `text`, `stage`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetWaitParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 等串口日志里出现这段文字（从这次启动的开头算起）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// 等画面上出现这段文字。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// 等到达这个启动阶段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// 上限，单位秒。不给：等阶段取定义里的 `boot_timeout_s`，等文字 60。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 3600))]
    pub timeout_s: Option<u64>,
}

impl MethodParams for TargetWaitParams {
    fn example() -> Value {
        json!({"env": "dev", "stage": "login"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        let given = ["serial", "text", "stage"]
            .iter()
            .filter(|key| params.get(**key).is_some_and(|value| !value.is_null()))
            .count();
        if given == 1 {
            Vec::new()
        } else {
            vec!["/params: give exactly one of `serial`, `text` and `stage`".to_string()]
        }
    }
}

/// Result of `target.wait`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetWaitResult {
    /// 条件是在哪一级来源上成立的。
    pub source: TextSource,
    /// 等文字时：命中的那一行。
    pub line: Option<String>,
    /// 等画面文字时：那一帧的摘要。
    pub frame_digest: Option<String>,
    /// 等阶段时：到达的阶段。
    pub stage: Option<Stage>,
    pub waited_ms: u64,
}

// ---------------------------------------------------------------------------
// target.ui / target.frame / target.serial
// ---------------------------------------------------------------------------

/// One line of `target.ui`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiLine {
    pub text: String,
    /// 图形模式：这一行大致在画面的哪一格。文本模式是 `null`。
    pub cell: Option<ScreenCell>,
    /// 图形模式：这一行的编号，只在画面变化之前有效。文本模式是行号（从 1 起）。
    pub id: u32,
}

/// Result of `target.ui`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetUiResult {
    pub mode: DisplayMode,
    pub source: TextSource,
    pub lines: Vec<UiLine>,
    /// 超过 60 行时省略了多少行。
    pub omitted_lines: u32,
    pub frame: FrameInfo,
    /// 识别失败或超时时的原因；这时 `lines` 是空的。
    pub note: Option<String>,
}

/// Parameters of `target.frame`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetFrameParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 只取一块：`x,y,宽,高`，单位是帧的像素。不给就是整帧。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[0-9]+,[0-9]+,[0-9]+,[0-9]+$"))]
    pub region: Option<String>,
    /// 整数倍放大（最近邻），1 到 4，默认 1。先裁剪，再放大。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 4))]
    pub scale: Option<u32>,
}

impl MethodParams for TargetFrameParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Parameters of `target.display`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetDisplayParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl MethodParams for TargetDisplayParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// How long the one-time token of `target.display` is good for, in seconds.
pub const DISPLAY_TOKEN_SECONDS: u32 = 10;

/// Result of `target.display`: where to connect, and the word to say first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetDisplayResult {
    /// 宿主上的套接字文件。连上之后先送 `token` 加换行，再讲远程画面协议。
    pub socket: String,
    /// 一次性口令：只接受第一条连接，10 秒内有效，错一次这次打开就作废。
    pub token: String,
    pub expires_s: u32,
    /// 打开那一刻画面的大小，单位像素。
    pub width: u32,
    pub height: u32,
}

/// Parameters of `target.window` (MV contract 2.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetWindowParams {
    /// 工位名。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: String,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `open`：打开窗口，已经开着就提到最前；`close`：收起窗口。
    pub action: super::WindowAction,
    /// 进入（`true`）或退出（`false`）全屏；只能和 `open` 一起给。不给时，新开的窗口不全屏，开着的窗口不变。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen: Option<bool>,
}

impl MethodParams for TargetWindowParams {
    fn example() -> Value {
        json!({"env": "dev", "action": "open"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        super::env::window_param_problems(params)
    }
}

/// Result of `target.window`: the same shape as `env.window`'s.
pub type TargetWindowResult = super::EnvWindowResult;

/// Result of `target.frame`. The command line writes `png_base64` to `--out`
/// on the caller's side; the runtime's state does not change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetFrameResult {
    /// The picture: the region, enlarged. PNG, base64.
    pub png_base64: String,
    /// 整帧的摘要、尺寸与时间。
    pub frame: FrameInfo,
    /// 取的是哪一块（整帧时就是整帧的范围）。
    pub region: Region,
    pub scale: u32,
    /// 返回的图片的宽与高：块的宽、高各乘以倍数。
    pub width: u32,
    pub height: u32,
}

/// Parameters of `target.serial`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetSerialParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 从这个偏移开始（上一次返回的 `offset`）。超过末尾时返回空内容。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    /// 只要最后这么多行。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 10000))]
    pub tail: Option<u32>,
}

impl MethodParams for TargetSerialParams {
    fn example() -> Value {
        json!({"env": "dev", "tail": 20})
    }
}

/// Result of `target.serial`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetSerialResult {
    /// 已去掉终端控制序列的文字。
    pub text: String,
    /// 日志当前的末尾；下一次把它作为 `since`。
    pub offset: u64,
}

// ---------------------------------------------------------------------------
// target.input / target.exec / target.copy
// ---------------------------------------------------------------------------

/// Parameters of `target.input`. Exactly one of `text` and `keys`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetInputParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 要键入的文字（命令行 `--type`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// 要按的键，按顺序（命令行 `--key`，可重复）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
    /// 指点动作，按顺序（命令行 `--pointer`，可重复）：`move:X,Y`、`click:X,Y`、`click:X,Y,按钮`、
    /// `press:按钮`、`release:按钮`、`scroll:行数`（正数向下）。坐标是画面的像素，原点在左上；
    /// 按钮是 `left`、`right`、`middle`。要被测机的定义里开了 `pointer`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 64))]
    pub pointer: Vec<String>,
    /// 送到哪里，默认模拟键盘。送到串口时只支持文字。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<InputSink>,
}

impl MethodParams for TargetInputParams {
    fn example() -> Value {
        json!({"env": "dev", "keys": ["enter"]})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        let mut problems = Vec::new();
        let has_text = params.get("text").is_some_and(|value| !value.is_null());
        let keys = params
            .get("keys")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let pointer = params
            .get("pointer")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let given = usize::from(has_text)
            + usize::from(!keys.is_empty())
            + usize::from(!pointer.is_empty());
        if given != 1 {
            problems.push("/params: give exactly one of `text`, `keys` and `pointer`".to_string());
        }
        if pointer.len() > POINTER_ACTIONS_MAX {
            problems.push(format!(
                "/params/pointer: {} actions; at most {POINTER_ACTIONS_MAX} go in one call",
                pointer.len()
            ));
        }
        for action in pointer.iter().filter_map(Value::as_str) {
            if let Err(problem) = parse_pointer_action(action) {
                problems.push(format!("/params/pointer: {problem}"));
            }
        }
        if params.get("to").and_then(Value::as_str) == Some("serial") && !pointer.is_empty() {
            problems.push(
                "/params/pointer: pointer actions cannot be sent to the serial port".to_string(),
            );
        }
        for key in keys.iter().filter_map(Value::as_str) {
            if !is_key_name(key) {
                problems.push(format!("/params/keys: `{key}` is not a key name"));
            }
        }
        if params.get("to").and_then(Value::as_str) == Some("serial") && !keys.is_empty() {
            problems.push(
                "/params/keys: keys cannot be sent to the serial port; use `text`".to_string(),
            );
        }
        problems
    }
}

/// Result of `target.input`. Sent is not the same as received.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetInputResult {
    /// 发出了多少次按键（或多少字节，送到串口时；或多少个指点动作）。
    pub sent: u32,
    pub to: InputWent,
    /// 只在指点动作时有：换算坐标时用的画面大小，单位像素。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<ScreenSize>,
}

/// Where the input of one `target.input` call went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputWent {
    Keyboard,
    Serial,
    Pointer,
}

/// The size of a target's screen, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScreenSize {
    pub width: u32,
    pub height: u32,
}

/// Parameters of `target.exec`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetExecParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 命令。只有一项时原样交给被测机的 shell；多项时逐项加引号后连起来。
    #[schemars(length(min = 1))]
    pub argv: Vec<String>,
    /// 上限，单位秒，默认 60。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 3600))]
    pub timeout_s: Option<u64>,
}

impl MethodParams for TargetExecParams {
    fn example() -> Value {
        json!({"env": "dev", "argv": ["true"]})
    }
}

/// Result of `target.exec`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetExecResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    /// 各自被截掉的字节数（每路保留 64 KiB）。
    pub stdout_dropped_bytes: u64,
    pub stderr_dropped_bytes: u64,
    pub duration_ms: u64,
    /// 用的通道。M2 里只会是 `ssh`：串口上不执行命令（契约 L4，修订 1）。
    pub channel: AccessChannel,
}

/// Parameters of `target.copy`. Exactly one pair: `to` with `src` (into the
/// target), or `from` with `dst` (out of it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetCopyParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 送进去：被测机里的绝对路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// 送进去：工位 `/work` 下的路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    /// 取出来：被测机里的绝对路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// 取出来：工位 `/work` 下的路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dst: Option<String>,
    /// 上限，单位秒，默认 60。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 3600))]
    pub timeout_s: Option<u64>,
}

/// The two directions of a copy, after the pairing has been checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyDirection<'a> {
    /// From `/work` into the target.
    Into { to: &'a str, src: &'a str },
    /// Out of the target into `/work`.
    OutOf { from: &'a str, dst: &'a str },
}

/// Check the pairing and the paths of a copy. Shared by `target.copy` and the
/// `copy` step of a check definition.
pub fn copy_direction<'a>(
    to: Option<&'a str>,
    src: Option<&'a str>,
    from: Option<&'a str>,
    dst: Option<&'a str>,
) -> Result<CopyDirection<'a>, String> {
    match (to, src, from, dst) {
        (Some(to), Some(src), None, None) => {
            if !is_target_absolute_path(to) {
                return Err(format!(
                    "to: `{to}` must be an absolute path inside the target"
                ));
            }
            if !is_work_relative_path(src) {
                return Err(format!(
                    "src: `{src}` must be a path under /work (not absolute, no `..`)"
                ));
            }
            Ok(CopyDirection::Into { to, src })
        }
        (None, None, Some(from), Some(dst)) => {
            if !is_target_absolute_path(from) {
                return Err(format!(
                    "from: `{from}` must be an absolute path inside the target"
                ));
            }
            if !is_work_relative_path(dst) {
                return Err(format!(
                    "dst: `{dst}` must be a path under /work (not absolute, no `..`)"
                ));
            }
            Ok(CopyDirection::OutOf { from, dst })
        }
        _ => Err("give exactly one pair: `to` with `src`, or `from` with `dst`".to_string()),
    }
}

impl TargetCopyParams {
    pub fn direction(&self) -> Result<CopyDirection<'_>, String> {
        copy_direction(
            self.to.as_deref(),
            self.src.as_deref(),
            self.from.as_deref(),
            self.dst.as_deref(),
        )
    }
}

impl MethodParams for TargetCopyParams {
    fn example() -> Value {
        json!({"env": "dev", "to": "/tmp/seq-writer.sh", "src": "tools/seq-writer.sh"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        let field = |name: &str| params.get(name).and_then(Value::as_str);
        match copy_direction(field("to"), field("src"), field("from"), field("dst")) {
            Ok(_) => Vec::new(),
            Err(problem) => vec![format!("/params: {problem}")],
        }
    }
}

/// Result of `target.copy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetCopyResult {
    pub bytes: u64,
    /// SHA-256 of the file that was moved, hex.
    pub sha256: String,
}

// ---------------------------------------------------------------------------
// target.checkpoint / target.restore / target.diff
// ---------------------------------------------------------------------------

/// The pattern of a target save point's id, as the parameter schemas of
/// `target.restore` and `target.diff` carry it. [`is_target_checkpoint_id`]
/// decides it.
pub const TARGET_CHECKPOINT_PATTERN: &str = "^t[1-9][0-9]*$";

/// Whether `id` looks like a target save point: `t` and a positive integer.
pub fn is_target_checkpoint_id(id: &str) -> bool {
    id.strip_prefix('t').is_some_and(|digits| {
        !digits.is_empty()
            && !digits.starts_with('0')
            && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// Result of `target.checkpoint` (its parameters are [`TargetQueryParams`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetCheckpointResult {
    /// `t1`、`t2`…
    pub checkpoint: String,
}

/// Parameters of `target.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetRestoreParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[schemars(regex(pattern = "^t[1-9][0-9]*$"))]
    pub checkpoint: String,
}

impl MethodParams for TargetRestoreParams {
    fn example() -> Value {
        json!({"env": "dev", "checkpoint": "t1"})
    }
}

/// Result of `target.restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetRestoreResult {
    pub checkpoint: String,
}

/// Parameters of `target.diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetDiffParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名（N4）；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[schemars(regex(pattern = "^t[1-9][0-9]*$"))]
    pub from: String,
    /// 不给就是到覆盖层当前的内容。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^t[1-9][0-9]*$"))]
    pub to: Option<String>,
}

impl MethodParams for TargetDiffParams {
    fn example() -> Value {
        json!({"env": "dev", "from": "t1"})
    }
}

/// Result of `target.diff`: the job that carries the comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetDiffResult {
    pub job: String,
}

// ---------------------------------------------------------------------------
// M3: several targets in a workspace, links and faults (N4, N6, N7, N8)
//
// These are registered with their handlers in work package M3-3. The `name`
// parameter of the existing `target.*` methods is added there as well.
// ---------------------------------------------------------------------------

/// Parameters of `target.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetListParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

impl MethodParams for TargetListParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// One target in a workspace, as `target.list` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetSummary {
    pub name: String,
    pub state: TargetState,
    pub memory_mb: u64,
    /// 有没有画面（也就是有没有模拟键盘）。
    pub display: bool,
    /// 有没有指点设备。
    pub pointer: bool,
    /// 接着的网络，按定义里的顺序。
    pub networks: Vec<String>,
    pub made_by: super::MadeBy,
    /// 平级被测机是否挂起着（内存存在文件里）；没有挂起时没有这一项，`state` 是 `stopped`。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suspended: bool,
}

/// Result of `target.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetListResult {
    /// 按名字排。
    pub targets: Vec<TargetSummary>,
}

/// What `target.link` does to one interface. Exactly one of setting
/// conditions, `clear`, `unplug` and `plug` (N6, N8).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetLinkParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 被测机名；工位里只有一台时可以不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub net: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jitter_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss_pct: Option<super::LossPercent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<super::LinkDirection>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clear: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unplug: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plug: bool,
}

/// What a `target.link` call asks for, once it is known to be one thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkAction {
    Set,
    Clear,
    Unplug,
    Plug,
}

impl TargetLinkParams {
    /// The conditions as written.
    pub fn conditions(&self) -> super::LinkConditions {
        super::LinkConditions {
            delay_ms: self.delay_ms,
            jitter_ms: self.jitter_ms,
            loss_pct: self.loss_pct,
            direction: self.direction,
        }
    }

    /// The one action asked for, or the problem when there is not exactly
    /// one.
    pub fn action(&self) -> Result<LinkAction, String> {
        let wanted = [
            (!self.conditions().is_empty(), LinkAction::Set),
            (self.clear, LinkAction::Clear),
            (self.unplug, LinkAction::Unplug),
            (self.plug, LinkAction::Plug),
        ];
        let mut given = wanted.iter().filter(|(on, _)| *on);
        match (given.next(), given.next()) {
            (Some((_, action)), None) => {
                if *action != LinkAction::Set && self.direction.is_some() {
                    return Err("`direction` only goes with conditions".to_string());
                }
                Ok(*action)
            }
            _ => Err("give exactly one of conditions (`delay_ms`, `jitter_ms`, `loss_pct`), `clear`, `unplug` and `plug`".to_string()),
        }
    }
}

impl MethodParams for TargetLinkParams {
    fn example() -> Value {
        json!({"env": "dev", "name": "main", "net": "lan", "delay_ms": 100})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        match serde_json::from_value::<TargetLinkParams>(params.clone()) {
            Ok(parsed) => match parsed.action() {
                Ok(_) => parsed
                    .conditions()
                    .problems("link")
                    .into_iter()
                    .map(|problem| format!("/params: {problem}"))
                    .collect(),
                Err(problem) => vec![format!("/params: {problem}")],
            },
            Err(_) => Vec::new(),
        }
    }
}

/// Result of `target.link`: the interface as it is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetLinkResult {
    pub interface: super::InterfaceStatus,
}

/// Parameters of `target.fault`. Exactly one kind (N7, N8).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetFaultParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 存储写错误：盘的序号（0 是主盘，k 是 `disks` 的第 k 块）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_error: Option<u32>,
    /// 内存压力：气球收到这么多 MiB。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    /// 拨表：下次启动时硬件时钟读到这个时间（UTC 的 RFC 3339）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_to: Option<String>,
    /// 拨表：在现有偏移上加这么多秒，可以是负的。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_by_s: Option<i64>,
    /// 撤掉 `disk_error` 或 `memory_mb` 那一种（与它同用）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clear: bool,
    /// `memory_mb` 与它的 `clear` 等实际大小到位的时限，秒，默认 120。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

/// Default limit for the balloon to reach its target, in seconds (N7.3).
pub const BALLOON_DEFAULT_TIMEOUT_S: u64 = 120;

/// How close the balloon must get to count as there, in MiB (N7.3).
pub const BALLOON_TOLERANCE_MB: u64 = 16;

impl MethodParams for TargetFaultParams {
    fn example() -> Value {
        json!({"env": "dev", "name": "main", "disk_error": 0})
    }
}

/// Result of `target.fault`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetFaultResult {
    /// 写错误现在在哪些盘上。
    pub disk_errors: Vec<u32>,
    /// 气球：目标与实际大小，MiB；没有动过气球时是 `null`。
    pub balloon: Option<BalloonStatus>,
    /// 时钟：比真实时间快多少毫秒（下次启动用）。
    pub clock_offset_ms: i64,
}

/// The balloon's target and actual size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BalloonStatus {
    pub target_mb: u64,
    pub actual_mb: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal() -> TargetDefinition {
        serde_json::from_value(json!({
            "apiVersion": TARGET_API_VERSION,
            "image": "out/disk.img",
            "arch": "x86_64",
        }))
        .unwrap()
    }

    /// The attribute on the fields is a literal; this keeps it and the
    /// constant the checker knows from drifting apart, and shows the checker
    /// refuses what the pattern excludes.
    #[test]
    fn a_workspace_target_says_its_size_and_nothing_else() {
        let good = json!({
            "apiVersion": TARGET_API_VERSION, "backend": "workspace",
            "image": "checkpoint", "arch": "aarch64", "memory_mb": 1024, "cpus": 2
        });
        let of = |change: &[(&str, Value)]| -> Vec<String> {
            let mut value = good.clone();
            for (field, to) in change {
                value[*field] = to.clone();
            }
            serde_json::from_value::<TargetDefinition>(value)
                .unwrap()
                .problems()
        };
        assert_eq!(of(&[]), Vec::<String>::new());
        // Which of the two it has to be depends on the host.
        assert_eq!(of(&[("arch", json!("x86_64"))]), Vec::<String>::new());
        let read: TargetDefinition = serde_json::from_value(good.clone()).unwrap();
        assert!(read.is_workspace() && !read.is_peer());
        // Left out, it stays left out: nothing is written for the host's.
        let mut without = good.clone();
        without.as_object_mut().unwrap().remove("arch");
        let left_out: TargetDefinition = serde_json::from_value(without.clone()).unwrap();
        assert_eq!(left_out.problems(), Vec::<String>::new());
        assert_eq!(serde_json::to_value(&left_out).unwrap(), without);
        assert!(read.referenced_files().is_empty());
        for (field, value) in [
            ("image", json!("out/disk.img")),
            ("firmware", json!("uefi")),
            ("display", json!(false)),
            ("pointer", json!(true)),
            ("disks", json!([{"size_gb": 1}])),
            ("access", json!({"serial": {"user": "a", "password": ""}})),
            ("network", json!("none")),
            ("memory_mb", json!(256)),
            ("apiVersion", json!(TARGET_API_VERSION_V2)),
        ] {
            let problems = of(&[(field, value)]);
            assert_eq!(problems.len(), 1, "{field}: {problems:?}");
            assert!(
                problems[0].starts_with(&format!("{field}:")),
                "{problems:?}"
            );
        }
    }

    #[test]
    fn save_point_ids_are_checked_before_a_handler_sees_them() {
        let diff = crate::find("target.diff").unwrap();
        let schema = (diff.params_schema)().to_string();
        assert!(schema.contains(TARGET_CHECKPOINT_PATTERN), "{schema}");
        for (params, fine) in [
            (json!({"from": "t1"}), true),
            (json!({"from": "t12", "to": "t3"}), true),
            (json!({"from": "c1"}), false),
            (json!({"from": "t0"}), false),
            (json!({"from": "t01"}), false),
            (json!({"from": "t1", "to": "../t2"}), false),
            (json!({"to": "t2"}), false),
        ] {
            let problems = crate::validate::check_params(diff, &params);
            assert_eq!(problems.is_empty(), fine, "{params}: {problems:?}");
        }
        let restore = crate::find("target.restore").unwrap();
        assert!(crate::validate::check_params(restore, &json!({"checkpoint": "t2"})).is_empty());
        assert!(!crate::validate::check_params(restore, &json!({"checkpoint": "2"})).is_empty());
        assert!(!crate::validate::check_params(restore, &json!({})).is_empty());
    }

    #[test]
    fn a_minimal_definition_is_valid_and_has_the_documented_defaults() {
        let target = minimal();
        assert_eq!(target.problems(), Vec::<String>::new());
        assert_eq!(target.firmware(), Firmware::Uefi);
        assert_eq!(target.cpus(), 2);
        assert_eq!(target.memory_mb(), 2048);
        assert!(target.display());
        assert_eq!(target.boot_timeout_s(), 300);
        assert_eq!(target.channel(), None);
        assert_eq!(target.referenced_files(), ["out/disk.img"]);
    }

    #[test]
    fn the_example_in_the_contract_parses() {
        let target: TargetDefinition = serde_json::from_value(json!({
            "apiVersion": "sysemble.dev/target/v1",
            "image": "out/disk.img",
            "arch": "x86_64",
            "firmware": "uefi",
            "cpus": 2,
            "memory_mb": 2048,
            "display": true,
            "disks": [{"size_gb": 8}, {"image": "out/seed.iso", "readonly": true}],
            "boot_timeout_s": 300,
            "access": {"ssh": {"user": "dev", "password": "secret", "port": 22}},
        }))
        .unwrap();
        assert_eq!(target.problems(), Vec::<String>::new());
        assert_eq!(target.channel(), Some(AccessChannel::Ssh));
        assert_eq!(target.referenced_files(), ["out/disk.img", "out/seed.iso"]);
    }

    #[test]
    fn unknown_fields_are_refused() {
        let error = serde_json::from_value::<TargetDefinition>(json!({
            "apiVersion": TARGET_API_VERSION,
            "image": "a.img",
            "arch": "x86_64",
            "machine": "q35",
        }))
        .unwrap_err();
        assert!(error.to_string().contains("machine"), "{error}");
    }

    #[test]
    fn backend_emulated_is_the_same_definition_as_none_and_is_never_written() {
        // MP contract item 1: reading `backend: emulated` gives exactly what
        // reading nothing gives, and writing either out is the same bytes.
        // (The runtime reads YAML through the same derive; its tests read
        // the YAML form.)
        let base = json!({
            "apiVersion": TARGET_API_VERSION,
            "image": "out/disk.img",
            "arch": "x86_64",
            "memory_mb": 1024,
        });
        let mut with = base.clone();
        with["backend"] = json!("emulated");
        let plain: TargetDefinition = serde_json::from_value(base).unwrap();
        let written: TargetDefinition = serde_json::from_value(with).unwrap();
        assert_eq!(plain, written);
        assert_eq!(plain.backend, None);
        assert_eq!(
            serde_json::to_vec(&plain).unwrap(),
            serde_json::to_vec(&written).unwrap()
        );
        assert!(!serde_json::to_string(&written).unwrap().contains("backend"));
        assert_eq!(written.backend(), TargetBackend::Emulated);

        let peer = peer();
        assert!(peer.is_peer());
        assert_eq!(
            serde_json::to_value(&peer).unwrap()["backend"],
            json!("peer")
        );
        assert!(serde_json::from_value::<TargetDefinition>(json!({
            "apiVersion": TARGET_API_VERSION,
            "image": "a.img",
            "arch": "aarch64",
            "backend": "native",
        }))
        .is_err());
    }

    fn peer() -> TargetDefinition {
        serde_json::from_value(json!({
            "apiVersion": TARGET_API_VERSION,
            "image": "out/disk.img",
            "arch": "aarch64",
            "backend": "peer",
        }))
        .unwrap()
    }

    #[test]
    fn a_peer_target_always_has_a_display_and_a_pointer_and_no_workspace_memory_limit() {
        let target = peer();
        assert_eq!(target.problems(), Vec::<String>::new());
        assert!(target.display());
        assert!(target.pointer());
        // Not held to the workspace's memory: the host's budget is.
        let mut large = peer();
        large.memory_mb = Some(12_288);
        assert_eq!(large.memory_problem(4096), None);
        assert!(minimal().memory_problem(1024).is_some());
        // `pointer: true` is the same as not writing it.
        let mut pointer = peer();
        pointer.pointer = Some(true);
        assert_eq!(pointer.problems(), Vec::<String>::new());
    }

    #[test]
    fn what_a_peer_target_cannot_have_is_named_with_what_to_do() {
        let of = |change: &dyn Fn(&mut TargetDefinition)| {
            let mut target = peer();
            change(&mut target);
            target.problems_on(Some(Arch::Aarch64))
        };
        let cases: Vec<(Vec<String>, &str, &str)> = vec![
            (
                of(&|t| t.arch = Some(Arch::X86_64)),
                "arch:",
                "write `arch: aarch64`",
            ),
            (
                of(&|t| t.image = "out/install.ISO".to_string()),
                "image:",
                "raw disk",
            ),
            (
                of(&|t| {
                    t.disks = vec![
                        TargetDisk {
                            size_gb: Some(1),
                            image: None,
                            readonly: None,
                        };
                        5
                    ]
                }),
                "disks:",
                "remove `disks`",
            ),
            (
                of(&|t| {
                    t.api_version = TARGET_API_VERSION_V2.to_string();
                    t.networks = vec![TargetNic {
                        name: "lan".to_string(),
                        mac: None,
                    }]
                }),
                "networks:",
                "remove `networks`",
            ),
            (
                of(&|t| {
                    t.api_version = TARGET_API_VERSION_V2.to_string();
                    t.clock = Some(TargetClock {
                        start: None,
                        offset_s: Some(60),
                    })
                }),
                "clock:",
                "remove `clock`",
            ),
            (
                of(&|t| t.display = Some(false)),
                "display:",
                "remove `display: false`",
            ),
            (
                of(&|t| t.pointer = Some(false)),
                "pointer:",
                "remove `pointer: false`",
            ),
        ];
        for (problems, field, next) in cases {
            let ours: Vec<&String> = problems
                .iter()
                .filter(|problem| problem.contains("backend: peer"))
                .collect();
            assert_eq!(ours.len(), 1, "{field}: {problems:?}");
            assert!(ours[0].starts_with(field), "{field}: {problems:?}");
            assert!(ours[0].contains(next), "{field}: {problems:?}");
        }
        // Up to four disks are taken, and a stick may be written to; an
        // emulated target's image may not (design 0031 §6.1).
        let disk = |size_gb: Option<u32>, readonly: Option<bool>| TargetDisk {
            size_gb,
            image: size_gb.is_none().then(|| "out/stick.img".to_string()),
            readonly,
        };
        assert!(of(&|t| {
            t.disks = vec![
                disk(Some(64), None),
                disk(Some(1), None),
                disk(None, Some(true)),
                disk(None, Some(false)),
            ]
        })
        .is_empty());
        for (disks, field) in [
            (vec![disk(Some(65), None)], "disks[0].size_gb"),
            (vec![disk(None, None)], "disks[0].readonly"),
        ] {
            let problems = of(&|t| t.disks = disks.clone());
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(problems[0].starts_with(field), "{problems:?}");
        }
        // A local image is named, by a peer target only.
        assert!(of(&|t| t.image = "local:deb".to_string()).is_empty());
        for (image, backend) in [
            ("local:", Some(TargetBackend::Peer)),
            ("local:Deb", Some(TargetBackend::Peer)),
            ("local:../x", Some(TargetBackend::Peer)),
            ("local:deb", None),
        ] {
            let problems = of(&|t| {
                t.image = image.to_string();
                t.backend = backend;
                t.network = None;
            });
            assert!(
                problems.iter().any(|problem| problem.starts_with("image:")),
                "{image}: {problems:?}"
            );
        }
        let mut local = peer();
        local.image = "local:deb".to_string();
        assert_eq!(local.local_image(), Some("deb"));
        assert!(!local.referenced_files().contains(&"local:deb"));
        // An x86_64 one with `bios`: both named, once each.
        let both = of(&|t| {
            t.arch = Some(Arch::X86_64);
            t.firmware = Some(Firmware::Bios);
        });
        assert_eq!(both.len(), 2, "{both:?}");
        assert!(both[1].starts_with("firmware:"), "{both:?}");
        // On a host with that processor only the firmware is wrong, and it
        // is said once, whichever the processor.
        for (arch, host) in [
            (Arch::X86_64, Some(Arch::X86_64)),
            (Arch::X86_64, None),
            (Arch::Aarch64, Some(Arch::Aarch64)),
        ] {
            let mut target = peer();
            target.arch = Some(arch);
            assert_eq!(target.problems_on(host), Vec::<String>::new());
            target.firmware = Some(Firmware::Bios);
            let problems = target.problems_on(host);
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(problems[0].starts_with("firmware:"), "{problems:?}");
        }
        // And there an aarch64 one is the wrong one.
        let problems = peer().problems_on(Some(Arch::X86_64));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("write `arch: x86_64`, or leave out `backend`"),
            "{problems:?}"
        );
        // The same definition without `backend: peer` has none of them.
        let mut emulated = peer();
        emulated.backend = None;
        emulated.display = Some(false);
        assert_eq!(emulated.problems(), Vec::<String>::new());
    }

    #[test]
    fn network_is_a_peer_targets_and_ssh_is_the_same_as_not_writing_it() {
        let of = |network: Option<&str>, backend: Option<&str>| -> TargetDefinition {
            let mut value = json!({
                "apiVersion": "sysemble.dev/target/v1",
                "image": "out/disk.img",
                "arch": "aarch64",
            });
            if let Some(backend) = backend {
                value["backend"] = json!(backend);
            }
            if let Some(network) = network {
                value["network"] = json!(network);
            }
            serde_json::from_value(value).unwrap()
        };
        let unwritten = of(None, Some("peer"));
        let ssh = of(Some("ssh"), Some("peer"));
        let none = of(Some("none"), Some("peer"));
        assert_eq!(unwritten.network(), Some(PeerNetworkMode::Ssh));
        assert_eq!(ssh.network(), Some(PeerNetworkMode::Ssh));
        assert_eq!(none.network(), Some(PeerNetworkMode::None));
        for target in [&unwritten, &ssh, &none] {
            assert_eq!(target.problems(), Vec::<String>::new());
        }
        // `ssh` is not written out: the same bytes, and once normalized the
        // same definition.
        assert_eq!(
            serde_json::to_vec(&ssh).unwrap(),
            serde_json::to_vec(&unwritten).unwrap()
        );
        assert_eq!(ssh.clone().normalized(), unwritten);
        assert_eq!(none.clone().normalized(), none);
        assert_eq!(
            serde_json::to_value(&none).unwrap()["network"],
            json!("none")
        );
        // An emulated target may not have it, written either way.
        for written in ["ssh", "none"] {
            for backend in [None, Some("emulated")] {
                let target = of(Some(written), backend);
                assert_eq!(target.network(), None);
                let problems = target.problems();
                assert_eq!(problems.len(), 1, "{problems:?}");
                assert!(problems[0].starts_with("network:"), "{problems:?}");
                assert!(problems[0].contains("remove it"), "{problems:?}");
            }
        }
        assert_eq!(of(None, None).network(), None);
        // Anything else is not a network.
        let mut nat = serde_json::to_value(&unwritten).unwrap();
        nat["network"] = json!("nat");
        assert!(serde_json::from_value::<TargetDefinition>(nat).is_err());
    }

    fn problems_of(change: impl FnOnce(&mut TargetDefinition)) -> Vec<String> {
        let mut target = minimal();
        change(&mut target);
        target.problems()
    }

    #[test]
    fn only_a_workspace_may_leave_its_architecture_out() {
        for backend in [
            None,
            Some(TargetBackend::Emulated),
            Some(TargetBackend::Peer),
        ] {
            let mut target = minimal();
            target.backend = backend;
            target.arch = None;
            let problems = target.problems();
            assert_eq!(problems.len(), 1, "{backend:?}: {problems:?}");
            assert!(problems[0].starts_with("arch: write "), "{problems:?}");
        }
    }

    #[test]
    fn each_problem_names_its_field() {
        let cases: Vec<(Vec<String>, &str)> = vec![
            (
                problems_of(|t| t.api_version = "sysemble/target/v1".to_string()),
                "apiVersion",
            ),
            (
                problems_of(|t| t.image = "/abs/disk.img".to_string()),
                "image",
            ),
            (
                problems_of(|t| t.image = "../disk.img".to_string()),
                "image",
            ),
            (
                problems_of(|t| {
                    t.arch = Some(Arch::Aarch64);
                    t.firmware = Some(Firmware::Bios);
                }),
                "firmware",
            ),
            (problems_of(|t| t.cpus = Some(0)), "cpus"),
            (problems_of(|t| t.memory_mb = Some(64)), "memory_mb"),
            (
                problems_of(|t| t.boot_timeout_s = Some(0)),
                "boot_timeout_s",
            ),
            (
                problems_of(|t| {
                    t.disks = vec![TargetDisk {
                        size_gb: None,
                        image: None,
                        readonly: None,
                    }]
                }),
                "disks[0]",
            ),
            (
                problems_of(|t| {
                    t.disks = vec![TargetDisk {
                        size_gb: Some(8),
                        image: Some("seed.iso".to_string()),
                        readonly: Some(true),
                    }]
                }),
                "disks[0]",
            ),
            (
                problems_of(|t| {
                    t.disks = vec![TargetDisk {
                        size_gb: None,
                        image: Some("seed.iso".to_string()),
                        readonly: Some(false),
                    }]
                }),
                "disks[0].readonly",
            ),
            (
                problems_of(|t| {
                    t.disks = vec![TargetDisk {
                        size_gb: None,
                        image: Some("seed.iso".to_string()),
                        readonly: None,
                    }]
                }),
                "disks[0].readonly",
            ),
            (
                problems_of(|t| {
                    t.access = Some(TargetAccess {
                        ssh: None,
                        serial: None,
                    })
                }),
                "access:",
            ),
            (
                problems_of(|t| {
                    t.access = Some(TargetAccess {
                        ssh: Some(SshLogin {
                            user: "dev".to_string(),
                            password: Some("p".to_string()),
                            key: None,
                            port: None,
                        }),
                        serial: Some(SerialLogin {
                            user: "root".to_string(),
                            password: "p".to_string(),
                        }),
                    })
                }),
                "access:",
            ),
            (
                problems_of(|t| {
                    t.access = Some(TargetAccess {
                        ssh: Some(SshLogin {
                            user: "dev".to_string(),
                            password: Some("p".to_string()),
                            key: Some("keys/id".to_string()),
                            port: None,
                        }),
                        serial: None,
                    })
                }),
                "access.ssh:",
            ),
            (
                problems_of(|t| {
                    t.access = Some(TargetAccess {
                        ssh: Some(SshLogin {
                            user: "dev".to_string(),
                            password: None,
                            key: Some("/root/.ssh/id".to_string()),
                            port: None,
                        }),
                        serial: None,
                    })
                }),
                "access.ssh.key",
            ),
        ];
        for (problems, field) in cases {
            assert_eq!(problems.len(), 1, "{field}: {problems:?}");
            assert!(problems[0].starts_with(field), "{field}: {problems:?}");
        }
    }

    #[test]
    fn the_memory_rule_gives_both_numbers() {
        let mut target = minimal();
        target.memory_mb = Some(3584);
        assert_eq!(target.memory_problem(4096), None);
        target.memory_mb = Some(3585);
        let problem = target.memory_problem(4096).expect("one MiB too many");
        assert!(problem.starts_with("memory_mb"), "{problem}");
        assert!(problem.contains("3585") && problem.contains("4096") && problem.contains("3584"));
    }

    #[test]
    fn redaction_replaces_passwords_and_nothing_else() {
        let mut target = minimal();
        target.access = Some(TargetAccess {
            ssh: Some(SshLogin {
                user: "dev".to_string(),
                password: Some("hunter2".to_string()),
                key: None,
                port: Some(2222),
            }),
            serial: None,
        });
        let redacted = target.redacted();
        let text = serde_json::to_string(&redacted).unwrap();
        assert!(!text.contains("hunter2"));
        assert!(text.contains(REDACTED));
        let mut expected = target.clone();
        expected
            .access
            .as_mut()
            .unwrap()
            .ssh
            .as_mut()
            .unwrap()
            .password = Some(REDACTED.to_string());
        assert_eq!(redacted, expected);

        // A key is a path, not a secret; it is kept so the evidence says
        // which key was used.
        let mut with_key = minimal();
        with_key.access = Some(TargetAccess {
            ssh: Some(SshLogin {
                user: "dev".to_string(),
                password: None,
                key: Some("keys/id_ed25519".to_string()),
                port: None,
            }),
            serial: None,
        });
        assert_eq!(with_key.redacted(), with_key);
        assert_eq!(
            with_key.referenced_files(),
            ["out/disk.img", "keys/id_ed25519"]
        );

        let mut serial = minimal();
        serial.access = Some(TargetAccess {
            ssh: None,
            serial: Some(SerialLogin {
                user: "root".to_string(),
                password: "toor".to_string(),
            }),
        });
        assert!(!serde_json::to_string(&serial.redacted())
            .unwrap()
            .contains("toor"));
    }

    #[test]
    fn a_definition_can_be_logged_without_its_passwords() {
        let mut target = minimal();
        target.access = Some(TargetAccess {
            ssh: Some(SshLogin {
                user: "dev".to_string(),
                password: Some("hunter2".to_string()),
                key: None,
                port: None,
            }),
            serial: None,
        });
        let logged = format!("{target:?}");
        assert!(!logged.contains("hunter2"), "{logged}");
        assert!(logged.contains(REDACTED) && logged.contains("dev"));
        assert_eq!(
            target.access.as_ref().unwrap().ssh.as_ref().unwrap().port(),
            22
        );

        target.access = Some(TargetAccess {
            ssh: None,
            serial: Some(SerialLogin {
                user: "root".to_string(),
                password: "toor".to_string(),
            }),
        });
        let logged = format!("{target:?}");
        assert!(!logged.contains("toor"), "{logged}");
        // An account without a password is a valid thing to describe.
        target
            .access
            .as_mut()
            .unwrap()
            .serial
            .as_mut()
            .unwrap()
            .password = String::new();
        assert_eq!(target.problems(), Vec::<String>::new());
    }

    #[test]
    fn the_edges_of_every_range() {
        let ok = |change: &dyn Fn(&mut TargetDefinition)| {
            let mut target = minimal();
            change(&mut target);
            target.problems().is_empty()
        };
        assert!(ok(&|t| t.cpus = Some(1)));
        assert!(ok(&|t| t.cpus = Some(8)));
        assert!(!ok(&|t| t.cpus = Some(9)));
        assert!(ok(&|t| t.memory_mb = Some(128)));
        assert!(!ok(&|t| t.memory_mb = Some(127)));
        assert!(ok(&|t| t.boot_timeout_s = Some(1)));
        assert!(ok(&|t| t.boot_timeout_s = Some(3600)));
        assert!(!ok(&|t| t.boot_timeout_s = Some(3601)));
        let disk = |size| TargetDisk {
            size_gb: Some(size),
            image: None,
            readonly: None,
        };
        assert!(ok(&|t| t.disks = vec![disk(1)]));
        assert!(ok(&|t| t.disks = vec![disk(1024)]));
        assert!(!ok(&|t| t.disks = vec![disk(0)]));
        assert!(!ok(&|t| t.disks = vec![disk(1025)]));
        let ssh_port = |port| {
            Some(TargetAccess {
                ssh: Some(SshLogin {
                    user: "dev".to_string(),
                    password: Some("p".to_string()),
                    key: None,
                    port: Some(port),
                }),
                serial: None,
            })
        };
        assert!(ok(&|t| t.access = ssh_port(1)));
        assert!(ok(&|t| t.access = ssh_port(65535)));
        assert!(!ok(&|t| t.access = ssh_port(0)));
    }

    #[test]
    fn target_up_takes_a_file_under_work_or_none() {
        assert!(TargetUpParams::semantic_checks(&json!({"env": "dev"})).is_empty());
        assert!(TargetUpParams::semantic_checks(&json!({"file": "targets/a.yaml"})).is_empty());
        for bad in ["/etc/target.yaml", "../target.yaml", "a/../../b.yaml", ""] {
            let problems = TargetUpParams::semantic_checks(&json!({"file": bad}));
            assert_eq!(problems.len(), 1, "{bad}");
            assert!(problems[0].starts_with("/params/file"), "{problems:?}");
        }
    }

    #[test]
    fn exec_needs_a_command_and_results_round_trip() {
        let schema = serde_json::to_value(schemars::schema_for!(TargetExecParams)).unwrap();
        assert_eq!(schema["properties"]["argv"]["minItems"], json!(1));
        assert!(serde_json::from_value::<TargetExecParams>(json!({"env": "dev"})).is_err());

        let status = TargetStatusResult {
            state: TargetState::Stopped,
            exit_code: None,
            stopped_at: Some("2026-12-04T03:00:09Z".to_string()),
            started_at: "2026-12-04T03:00:00Z".to_string(),
            stages: vec![StageReached {
                stage: Stage::Kernel,
                source: TextSource::Serial,
                at: "2026-12-04T03:00:04Z".to_string(),
                rule: "kernel-banner".to_string(),
                line: "[    0.000000] Linux version 6.1.0".to_string(),
            }],
            display_mode: DisplayMode::Text,
            last_frame_at: None,
            access: Some(AccessChannel::Serial),
            checkpoints: vec!["t1".to_string()],
            paused_reason: None,
            interfaces: Vec::new(),
            disk_errors: Vec::new(),
            balloon: None,
            clock_offset_ms: None,
            backend: TargetBackend::Emulated,
            peer: None,
            window: None,
            forwards: Vec::new(),
            suspend: None,
            warnings: Vec::new(),
        };
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(value["state"], json!("stopped"));
        assert_eq!(value["stages"][0]["stage"], json!("kernel"));
        assert_eq!(value["display_mode"], json!("text"));
        // The backend is always there; what only a peer target has is not.
        assert_eq!(value["backend"], json!("emulated"));
        assert!(value.get("peer").is_none(), "{value}");
        assert!(value.get("window").is_none(), "{value}");
        assert_eq!(
            serde_json::from_value::<TargetStatusResult>(value).unwrap(),
            status
        );

        // A peer target's: every field there, the ones that are not known
        // as `null` (MP contract item 7).
        let peer = TargetStatusResult {
            backend: TargetBackend::Peer,
            peer: Some(PeerTargetStatus {
                helper_running: true,
                serial_seen: false,
                hint: None,
                network: PeerNetworkStatus::none(),
                outbound: false,
                sound: false,
            }),
            suspend: None,
            window: Some(TargetWindowStatus {
                known: true,
                as_of: "2026-12-04T03:00:10.000Z".to_string(),
                open: false,
                fullscreen: false,
                resizes: false,
                current_width: 1280,
                current_height: 800,
            }),
            ..status.clone()
        };
        let value = serde_json::to_value(&peer).unwrap();
        assert_eq!(value["backend"], json!("peer"));
        assert_eq!(
            value["peer"],
            json!({
                "helper_running": true,
                "serial_seen": false,
                "hint": null,
                "network": {"mode": "none", "address": null, "dropped_outbound": 0, "dropped_to_gateway": 0}
            })
        );
        assert_eq!(
            value["window"],
            json!({
                "known": true, "as_of": "2026-12-04T03:00:10.000Z", "open": false,
                "fullscreen": false, "resizes": false,
                "current_width": 1280, "current_height": 800
            })
        );
        assert_eq!(
            serde_json::from_value::<TargetStatusResult>(value).unwrap(),
            peer
        );

        let exec = TargetExecResult {
            exit_code: 3,
            stdout: "a\n".to_string(),
            stderr: String::new(),
            stdout_dropped_bytes: 0,
            stderr_dropped_bytes: 0,
            duration_ms: 12,
            channel: AccessChannel::Ssh,
        };
        let value = serde_json::to_value(&exec).unwrap();
        assert_eq!(
            serde_json::from_value::<TargetExecResult>(value).unwrap(),
            exec
        );
    }

    #[test]
    fn stages_are_ordered_and_named_as_in_the_contract() {
        let names: Vec<&str> = Stage::ALL.iter().map(|stage| stage.as_str()).collect();
        assert_eq!(
            names,
            [
                "firmware",
                "bootloader",
                "kernel",
                "initrd",
                "init",
                "login"
            ]
        );
        assert!(Stage::Firmware < Stage::Login);
        for stage in Stage::ALL {
            assert_eq!(serde_json::to_value(stage).unwrap(), json!(stage.as_str()));
        }
    }

    #[test]
    fn only_recognition_is_approximate() {
        assert!(TextSource::Serial.is_exact());
        assert!(TextSource::Textbuf.is_exact());
        assert!(!TextSource::Ocr.is_exact());
    }

    #[test]
    fn regions_parse_and_are_checked_against_the_frame() {
        assert_eq!(
            Region::parse("0,0,360,200"),
            Ok(Region {
                x: 0,
                y: 0,
                width: 360,
                height: 200
            })
        );
        for bad in [
            "",
            "1,2,3",
            "1,2,3,4,5",
            "a,b,c,d",
            "-1,0,10,10",
            "1.5,0,1,1",
        ] {
            assert!(Region::parse(bad).is_err(), "{bad}");
        }
        let frame = (720, 400);
        assert!(Region::parse("0,0,720,400").unwrap().fits(frame.0, frame.1));
        assert!(Region::parse("0,0,360,200").unwrap().fits(frame.0, frame.1));
        // The contract's example of a region that must be refused.
        assert!(!Region::parse("700,0,100,100")
            .unwrap()
            .fits(frame.0, frame.1));
        assert!(!Region::parse("0,0,0,10").unwrap().fits(frame.0, frame.1));
        assert!(!Region::parse("4294967295,0,2,1")
            .unwrap()
            .fits(frame.0, frame.1));
    }

    #[test]
    fn key_names() {
        for good in [
            "enter",
            "esc",
            "tab",
            "up",
            "down",
            "f1",
            "f12",
            "ctrl-alt-del",
            "ctrl-c",
            "a",
            "7",
            "shift-tab",
            "alt-f4",
            "ctrl-shift-a",
        ] {
            assert!(is_key_name(good), "{good}");
        }
        for bad in [
            "",
            "Enter",
            "f13",
            "return",
            "ctrl-",
            "alt-ctrl-del",
            "ctrl-ctrl-c",
            "ab",
            "A",
            "-",
        ] {
            assert!(!is_key_name(bad), "{bad}");
        }
    }

    #[test]
    fn wait_takes_exactly_one_condition() {
        assert!(TargetWaitParams::semantic_checks(&json!({"stage": "login"})).is_empty());
        assert!(TargetWaitParams::semantic_checks(&json!({"serial": "x"})).is_empty());
        assert_eq!(TargetWaitParams::semantic_checks(&json!({})).len(), 1);
        assert_eq!(
            TargetWaitParams::semantic_checks(&json!({"stage": "login", "text": "x"})).len(),
            1
        );
    }

    #[test]
    fn input_takes_text_or_keys_and_keys_never_go_to_serial() {
        assert!(TargetInputParams::semantic_checks(&json!({"text": "ls"})).is_empty());
        assert!(TargetInputParams::semantic_checks(&json!({"keys": ["esc", "enter"]})).is_empty());
        assert!(
            TargetInputParams::semantic_checks(&json!({"text": "ls", "to": "serial"})).is_empty()
        );
        assert_eq!(TargetInputParams::semantic_checks(&json!({})).len(), 1);
        assert_eq!(
            TargetInputParams::semantic_checks(&json!({"text": "a", "keys": ["enter"]})).len(),
            1
        );
        let unknown = TargetInputParams::semantic_checks(&json!({"keys": ["enter", "return"]}));
        assert_eq!(unknown.len(), 1);
        assert!(unknown[0].contains("return"));
        assert_eq!(
            TargetInputParams::semantic_checks(&json!({"keys": ["enter"], "to": "serial"})).len(),
            1
        );
    }

    #[test]
    fn copy_takes_exactly_one_pair_with_the_right_kinds_of_path() {
        assert_eq!(
            copy_direction(Some("/tmp/a"), Some("out/a"), None, None),
            Ok(CopyDirection::Into {
                to: "/tmp/a",
                src: "out/a"
            })
        );
        assert_eq!(
            copy_direction(None, None, Some("/var/log/x"), Some("logs/x")),
            Ok(CopyDirection::OutOf {
                from: "/var/log/x",
                dst: "logs/x"
            })
        );
        for (to, src, from, dst) in [
            (None, None, None, None),
            (Some("/a"), None, None, None),
            (Some("/a"), Some("b"), Some("/c"), Some("d")),
            (Some("/a"), None, None, Some("d")),
        ] {
            assert!(copy_direction(to, src, from, dst).is_err());
        }
        assert!(copy_direction(Some("tmp/a"), Some("out/a"), None, None)
            .unwrap_err()
            .starts_with("to"));
        assert!(copy_direction(Some("/tmp/a"), Some("/out/a"), None, None)
            .unwrap_err()
            .starts_with("src"));
        assert!(copy_direction(None, None, Some("x"), Some("d"))
            .unwrap_err()
            .starts_with("from"));
        assert!(copy_direction(None, None, Some("/x"), Some("../d"))
            .unwrap_err()
            .starts_with("dst"));
        assert_eq!(
            TargetCopyParams::semantic_checks(&TargetCopyParams::example()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn target_checkpoint_ids() {
        for good in ["t1", "t2", "t10", "t123"] {
            assert!(is_target_checkpoint_id(good), "{good}");
        }
        for bad in ["", "t", "t0", "t01", "c1", "T1", "t1a", "t-1"] {
            assert!(!is_target_checkpoint_id(bad), "{bad}");
        }
    }

    #[test]
    fn examples_deserialize_into_their_types() {
        serde_json::from_value::<TargetUpParams>(TargetUpParams::example()).unwrap();
        serde_json::from_value::<TargetDownParams>(TargetDownParams::example()).unwrap();
        serde_json::from_value::<TargetQueryParams>(TargetQueryParams::example()).unwrap();
        serde_json::from_value::<TargetWaitParams>(TargetWaitParams::example()).unwrap();
        serde_json::from_value::<TargetFrameParams>(TargetFrameParams::example()).unwrap();
        serde_json::from_value::<TargetSerialParams>(TargetSerialParams::example()).unwrap();
        serde_json::from_value::<TargetInputParams>(TargetInputParams::example()).unwrap();
        serde_json::from_value::<TargetExecParams>(TargetExecParams::example()).unwrap();
        serde_json::from_value::<TargetCopyParams>(TargetCopyParams::example()).unwrap();
        serde_json::from_value::<TargetRestoreParams>(TargetRestoreParams::example()).unwrap();
        serde_json::from_value::<TargetDiffParams>(TargetDiffParams::example()).unwrap();
    }
}
