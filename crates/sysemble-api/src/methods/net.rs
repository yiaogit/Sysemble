//! Named networks (`net.*`) and what links a target to one (M3 contract N5,
//! N6, N8).
//!
//! A network is a layer-2 segment with an IPv4 subnet. The tool gives no
//! target an address (D-M3-1); it keeps the two highest host addresses of the
//! subnet for itself: the highest for the workspace when it is attached, the
//! next one for the probe that port assertions use.
//!
//! The methods here are registered with their handlers (work package
//! M3-3); until then these types are only the contract in code.

use std::net::Ipv4Addr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::MethodParams;

/// A network or interface name follows the workspace-name rule.
pub use crate::ENV_NAME_PATTERN as NET_NAME_PATTERN;

/// At most this many networks in one workspace or one run (N1).
pub const NETWORKS_MAX: usize = 4;

/// Prefix lengths a subnet may have (N5).
pub const SUBNET_PREFIX: std::ops::RangeInclusive<u8> = 16..=29;

/// The management network of every target (the emulator's user-mode
/// network). No named network may overlap it (N5).
pub const MANAGEMENT_SUBNET: &str = "10.0.2.0/24";

/// An IPv4 subnet written as CIDR, for example `10.80.0.0/24`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ipv4Subnet {
    network: u32,
    prefix: u8,
}

impl Ipv4Subnet {
    /// Parse `a.b.c.d/n`. The address must be the network address itself
    /// (no host bits set) and the prefix in [`SUBNET_PREFIX`].
    pub fn parse(text: &str) -> Result<Self, String> {
        let (address, prefix) = text
            .split_once('/')
            .ok_or_else(|| format!("`{text}` is not written as address/prefix"))?;
        let address: Ipv4Addr = address
            .parse()
            .map_err(|_| format!("`{text}`: `{address}` is not an IPv4 address"))?;
        let prefix: u8 = prefix
            .parse()
            .map_err(|_| format!("`{text}`: `{prefix}` is not a prefix length"))?;
        if !SUBNET_PREFIX.contains(&prefix) {
            return Err(format!(
                "`{text}`: the prefix must be {}–{}",
                SUBNET_PREFIX.start(),
                SUBNET_PREFIX.end()
            ));
        }
        let network = u32::from(address);
        let subnet = Ipv4Subnet { network, prefix };
        if network & !subnet.mask() != 0 {
            return Err(format!(
                "`{text}`: host bits are set; the network address is {}",
                Ipv4Addr::from(network & subnet.mask())
            ));
        }
        Ok(subnet)
    }

    fn mask(self) -> u32 {
        u32::MAX << (32 - u32::from(self.prefix))
    }

    fn broadcast(self) -> u32 {
        self.network | !self.mask()
    }

    /// Whether `address` lies in the subnet.
    pub fn contains(self, address: Ipv4Addr) -> bool {
        u32::from(address) & self.mask() == self.network
    }

    /// Whether the two subnets share any address.
    pub fn overlaps(self, other: Ipv4Subnet) -> bool {
        self.network <= other.broadcast() && other.network <= self.broadcast()
    }

    /// The highest host address: the workspace's when attached (N5).
    pub fn workspace_address(self) -> Ipv4Addr {
        Ipv4Addr::from(self.broadcast() - 1)
    }

    /// The second highest host address: the probe's (N5).
    pub fn probe_address(self) -> Ipv4Addr {
        Ipv4Addr::from(self.broadcast() - 2)
    }

    /// Whether `address` is one a target may use: in the subnet, not the
    /// network or broadcast address, not one of the two kept for the tool.
    pub fn is_target_address(self, address: Ipv4Addr) -> bool {
        let value = u32::from(address);
        self.contains(address)
            && value != self.network
            && value != self.broadcast()
            && address != self.workspace_address()
            && address != self.probe_address()
    }

    pub fn prefix(self) -> u8 {
        self.prefix
    }
}

impl std::fmt::Display for Ipv4Subnet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", Ipv4Addr::from(self.network), self.prefix)
    }
}

/// A network as a check definition declares it (N9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetworkSpec {
    /// IPv4 子网（CIDR），前缀 16 到 29；最高的两个主机地址留给工具。
    pub subnet: String,
}

/// Who made a network or a target in a workspace (N5, N9): the agent with
/// `net.create` or `target.up`, or a self-test following a definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MadeBy {
    Agent,
    Check,
}

// ---------------------------------------------------------------------------
// net.create / net.rm / net.list
// ---------------------------------------------------------------------------

/// Parameters of `net.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetCreateParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 网络名，规则同工位名。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub net: String,
    /// IPv4 子网（CIDR），前缀 16 到 29。
    pub subnet: String,
    /// 工位自己接上这个网络，拿子网里最高的那个地址。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub attach: bool,
}

impl MethodParams for NetCreateParams {
    fn example() -> Value {
        json!({"env": "dev", "net": "lan", "subnet": "10.80.0.0/24"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        match params.get("subnet").and_then(Value::as_str) {
            Some(subnet) => match Ipv4Subnet::parse(subnet) {
                Ok(parsed) => {
                    let management = Ipv4Subnet::parse(MANAGEMENT_SUBNET).expect("constant");
                    if parsed.overlaps(management) {
                        vec![format!(
                            "/params/subnet: `{subnet}` overlaps the management network {MANAGEMENT_SUBNET}"
                        )]
                    } else {
                        Vec::new()
                    }
                }
                Err(problem) => vec![format!("/params/subnet: {problem}")],
            },
            None => Vec::new(),
        }
    }
}

/// One network in a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetworkInfo {
    pub net: String,
    pub subnet: String,
    /// 工位接入时工位的地址；没有接入时是 `null`。
    pub workspace_address: Option<String>,
    pub made_by: MadeBy,
    /// 定义接着它的被测机（运行的与停着的），按名字排。
    pub targets: Vec<String>,
}

/// Result of `net.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetCreateResult {
    pub network: NetworkInfo,
}

/// Parameters of `net.rm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetRmParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub net: String,
}

impl MethodParams for NetRmParams {
    fn example() -> Value {
        json!({"env": "dev", "net": "lan"})
    }
}

/// Result of `net.rm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetRmResult {
    /// 网桥与 tap 是否也拆了（工位在运行时）；工位停着时只删登记，为 `false`。
    pub torn_down: bool,
}

/// Parameters of `net.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetListParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

impl MethodParams for NetListParams {
    fn example() -> Value {
        json!({"env": "dev"})
    }
}

/// Result of `net.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NetListResult {
    /// 按网络名排。
    pub networks: Vec<NetworkInfo>,
}

// ---------------------------------------------------------------------------
// Link conditions (N6)
// ---------------------------------------------------------------------------

/// Which way a link condition acts, seen from the target (N6, S20).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LinkDirection {
    /// 发往这台被测机。
    To,
    /// 这台被测机发出。
    From,
    #[default]
    Both,
}

/// A loss percentage with at most one decimal, kept as tenths of a percent
/// so that definitions compare exactly. Written as a number: `10`, `0.5`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LossPercent {
    tenths: u16,
}

impl LossPercent {
    pub fn from_tenths(tenths: u16) -> Option<Self> {
        (tenths <= 1000).then_some(LossPercent { tenths })
    }

    pub fn tenths(self) -> u16 {
        self.tenths
    }

    pub fn as_f64(self) -> f64 {
        f64::from(self.tenths) / 10.0
    }
}

impl Serialize for LossPercent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.tenths.is_multiple_of(10) {
            serializer.serialize_u64(u64::from(self.tenths / 10))
        } else {
            serializer.serialize_f64(self.as_f64())
        }
    }
}

impl<'de> Deserialize<'de> for LossPercent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f64::deserialize(deserializer)?;
        let tenths = (value * 10.0).round();
        if !(0.0..=100.0).contains(&value) || (value * 10.0 - tenths).abs() > 1e-6 {
            return Err(serde::de::Error::custom(
                "a loss percentage is 0 to 100 with at most one decimal",
            ));
        }
        Ok(LossPercent {
            tenths: tenths as u16,
        })
    }
}

impl JsonSchema for LossPercent {
    fn schema_name() -> String {
        "LossPercent".to_string()
    }

    fn json_schema(_: &mut schemars::gen::SchemaGenerator) -> schemars::schema::Schema {
        let mut schema = schemars::schema::SchemaObject {
            instance_type: Some(schemars::schema::InstanceType::Number.into()),
            ..Default::default()
        };
        schema.number().minimum = Some(0.0);
        schema.number().maximum = Some(100.0);
        schema.number().multiple_of = Some(0.1);
        schema.into()
    }
}

/// The largest delay a link may be given, in milliseconds (N6).
pub const DELAY_MAX_MS: u32 = 10_000;

/// Conditions on one interface. Setting conditions replaces whatever the
/// interface had, in both directions (N6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkConditions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 10000))]
    pub delay_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jitter_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss_pct: Option<LossPercent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<LinkDirection>,
}

impl LinkConditions {
    pub fn is_empty(&self) -> bool {
        self.delay_ms.is_none() && self.jitter_ms.is_none() && self.loss_pct.is_none()
    }

    /// Problems with the values, each prefixed with `field`.
    pub fn problems(&self, field: &str) -> Vec<String> {
        let mut problems = Vec::new();
        if self.is_empty() {
            problems.push(format!(
                "{field}: give at least one of `delay_ms`, `jitter_ms` and `loss_pct`"
            ));
        }
        let delay = self.delay_ms.unwrap_or(0);
        if delay > DELAY_MAX_MS {
            problems.push(format!(
                "{field}.delay_ms: {delay} is more than {DELAY_MAX_MS}"
            ));
        }
        if let Some(jitter) = self.jitter_ms {
            if jitter > delay {
                problems.push(format!(
                    "{field}.jitter_ms: {jitter} is more than the delay ({delay})"
                ));
            }
        }
        problems
    }
}

/// The state of one interface, as `target.status` and `target.link` report
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InterfaceStatus {
    pub net: String,
    pub mac: String,
    /// 拔着线（`unplug`）。
    pub unplugged: bool,
    /// 现在的链路条件；没有时是 `null`。
    pub conditions: Option<LinkConditions>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subnets_parse_and_reserve_the_two_highest_hosts() {
        let lan = Ipv4Subnet::parse("10.80.0.0/24").unwrap();
        assert_eq!(lan.workspace_address(), Ipv4Addr::new(10, 80, 0, 254));
        assert_eq!(lan.probe_address(), Ipv4Addr::new(10, 80, 0, 253));
        assert!(lan.is_target_address(Ipv4Addr::new(10, 80, 0, 2)));
        assert!(!lan.is_target_address(Ipv4Addr::new(10, 80, 0, 253)));
        assert!(!lan.is_target_address(Ipv4Addr::new(10, 80, 0, 254)));
        assert!(!lan.is_target_address(Ipv4Addr::new(10, 80, 0, 255)));
        assert!(!lan.is_target_address(Ipv4Addr::new(10, 80, 0, 0)));
        assert!(!lan.is_target_address(Ipv4Addr::new(10, 81, 0, 2)));
        let small = Ipv4Subnet::parse("192.168.7.8/29").unwrap();
        assert_eq!(small.workspace_address(), Ipv4Addr::new(192, 168, 7, 14));
        assert_eq!(small.probe_address(), Ipv4Addr::new(192, 168, 7, 13));
    }

    #[test]
    fn bad_subnets_are_refused_with_a_reason() {
        for text in [
            "10.80.0.0",
            "10.80.0.0/15",
            "10.80.0.0/30",
            "10.80.0.1/24",
            "x/24",
            "10.80.0.0/z",
        ] {
            assert!(Ipv4Subnet::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn overlap_is_symmetric() {
        let a = Ipv4Subnet::parse("10.0.0.0/16").unwrap();
        let b = Ipv4Subnet::parse("10.0.2.0/24").unwrap();
        let c = Ipv4Subnet::parse("10.1.0.0/16").unwrap();
        assert!(a.overlaps(b) && b.overlaps(a));
        assert!(!a.overlaps(c) && !c.overlaps(a));
    }

    #[test]
    fn loss_keeps_one_decimal() {
        let read = |text: &str| serde_json::from_str::<LossPercent>(text);
        assert_eq!(read("10").unwrap().tenths(), 100);
        assert_eq!(read("0.5").unwrap().tenths(), 5);
        assert_eq!(read("100").unwrap().tenths(), 1000);
        assert!(read("0.25").is_err());
        assert!(read("101").is_err());
        assert!(read("-1").is_err());
        assert_eq!(serde_json::to_string(&read("10").unwrap()).unwrap(), "10");
        assert_eq!(serde_json::to_string(&read("0.5").unwrap()).unwrap(), "0.5");
    }

    #[test]
    fn link_conditions_need_something_and_jitter_within_delay() {
        let none = LinkConditions::default();
        assert_eq!(none.problems("x").len(), 1);
        let loss_only = LinkConditions {
            loss_pct: LossPercent::from_tenths(100),
            ..Default::default()
        };
        assert!(loss_only.problems("x").is_empty());
        let jitter_over = LinkConditions {
            delay_ms: Some(10),
            jitter_ms: Some(20),
            ..Default::default()
        };
        assert_eq!(jitter_over.problems("x").len(), 1);
    }
}
