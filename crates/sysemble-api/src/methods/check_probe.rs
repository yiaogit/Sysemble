//! `assert: {probe: …}` of `check/v1`: a look at the machine being judged
//! from outside, made by the checker machine of a sealed verdict (MP2b
//! contract, item 22 and revision 1; design 0035).
//!
//! It can do two things and no others: connect to one TCP port the
//! definition names, and ask the SSH service which ways to log in it offers.
//! The third look, at every TCP port, is the runtime's own, at the machine's
//! network card: it needs no checker, and a self-test can make it too
//! (design 0038 §7). What an observation means is decided here, in
//! [`OutsideProbe::judge`].

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::check::{Outcome, PortExpect, ProbeRecord, Reason};

/// How long the checker waits for a port to answer, in seconds. A step
/// cannot name another limit.
pub const OUTSIDE_PROBE_TIMEOUT_S: u64 = 10;

/// How long the look at every port may take, in seconds. A machine whose
/// closed ports refuse takes about 15; one that drops everything, 45.
pub const EVERY_PORT_TIMEOUT_S: u64 = 120;

/// At most this many open ports are written down; all are counted.
pub const OPEN_PORTS_MAX: usize = 1024;

/// The names an SSH service offers when it takes something typed.
pub const TYPED_SSH_METHODS: [&str; 2] = ["password", "keyboard-interactive"];

/// The only thing that can be expected of password logins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SshPasswordExpect {
    Refused,
}

/// `assert: {probe: …}`: exactly one of `tcp`, `tcp_only` and `ssh_password`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutsideProbe {
    /// 从检验机连被测机的这一个 TCP 端口；要写 `expect`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 65535))]
    pub tcp: Option<u16>,
    /// 只与 `tcp` 同用：`open` 连得上才通过；`closed` 对方拒绝才通过，没有回应是 `inconclusive`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<PortExpect>,
    /// 只与 `expect: closed` 同用：没有回应也算通过，证据里仍写明是哪一种。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub or_silent: bool,
    /// 把 65535 个 TCP 端口都连一遍：除了写在这里的，一个都不许开着。写了而没有开着的不算错（要它开着，另写 `tcp`）。自测里也能做。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tcp_only: Option<BTreeSet<u16>>,
    /// 不带凭据去问 SSH 服务肯收哪几种登录：`password` 与 `keyboard-interactive` 都不在里面才通过。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_password: Option<SshPasswordExpect>,
}

/// Who looked. There is no other place a probe is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProbeFrom {
    Checker,
    /// The runtime itself, at the other end of the machine's network card.
    Runtime,
}

/// What the checker saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutsideSeen {
    /// The port took the connection.
    Open,
    /// The other side refused it.
    Closed,
    /// The machine was there, and nothing came back from the port.
    NoAnswer,
    /// The SSH service said which ways to log in it offers.
    Methods,
    /// The SSH service let the checker in without any credentials.
    LetIn,
    /// Every port was asked; `ports` says what they did.
    EveryPort,
}

/// What the 65535 TCP ports did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EveryPortRecord {
    /// 开着的端口，从小到大；最多写 1024 个。
    pub open: Vec<u16>,
    /// 开着的一共有多少。
    pub open_count: u32,
    /// 明确拒绝连接的有多少。
    pub closed: u32,
    /// 问了三遍都没有回应的有多少。
    pub no_answer: u32,
}

/// What an outside probe saw, in the record of its step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutsideProbeRecord {
    /// `checker`：从检验机看的；`runtime`：运行时在被测机网卡的另一头看的。都不是被测机自己说的。
    pub from: ProbeFrom,
    pub seen: OutsideSeen,
    /// 连了哪个端口；问 SSH 登录方式时没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tcp: Option<u16>,
    /// 凭什么这么说：`syn_ack`、`reset`，或 `icmp_3_<代码>`（被测机回的“不可达”）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// SSH 服务报出的登录方式，照它给的次序。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offered: Option<Vec<String>>,
    /// 全部端口各是什么样；只有 `tcp_only` 有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<EveryPortRecord>,
    pub elapsed_ms: u64,
}

/// What a step that connects somewhere saw: the port assertion of
/// `check/v2` from the probe of a network, or the checker from outside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum StepProbe {
    Port(ProbeRecord),
    Outside(OutsideProbeRecord),
}

impl OutsideProbe {
    /// What is wrong with the step as it is written, each under `field`.
    pub fn problems(&self, field: &str, v2: bool) -> Vec<String> {
        let mut problems = Vec::new();
        if v2 {
            problems.push(format!(
                "{field}: only in `{}`; in `{}` write `assert: {{port: …}}`",
                super::CHECK_API_VERSION,
                super::CHECK_API_VERSION_V2
            ));
        }
        match (self.tcp, &self.tcp_only, self.ssh_password) {
            (Some(port), None, None) => {
                if port == 0 {
                    problems.push(format!("{field}.tcp: 0 is not a port"));
                }
                match self.expect {
                    None => problems.push(format!(
                        "{field}.expect: write `expect: open` or `expect: closed`"
                    )),
                    Some(PortExpect::Open) if self.or_silent => problems.push(format!(
                        "{field}.or_silent: only meaningful together with `expect: closed`"
                    )),
                    Some(_) => {}
                }
            }
            (None, only, password) if only.is_some() != password.is_some() => {
                if self.expect.is_some() || self.or_silent {
                    problems.push(format!(
                        "{field}: `expect` and `or_silent` belong to `tcp` only"
                    ));
                }
                if only.as_ref().is_some_and(|ports| ports.contains(&0)) {
                    problems.push(format!("{field}.tcp_only: 0 is not a port"));
                }
                if only
                    .as_ref()
                    .is_some_and(|ports| ports.len() > OPEN_PORTS_MAX)
                {
                    problems.push(format!(
                        "{field}.tcp_only: at most {OPEN_PORTS_MAX} ports can be allowed"
                    ));
                }
            }
            _ => problems.push(format!(
                "{field}: write exactly one of `tcp`, `tcp_only` and `ssh_password`"
            )),
        }
        problems
    }

    /// The open ports that `tcp_only` does not allow, as far as they are
    /// written down.
    pub fn not_allowed(&self, record: &EveryPortRecord) -> Vec<u16> {
        let allowed = self.tcp_only.as_ref();
        record
            .open
            .iter()
            .copied()
            .filter(|port| !allowed.is_some_and(|ports| ports.contains(port)))
            .collect()
    }

    /// Whether only a checker machine can make this look.
    pub fn needs_a_checker(&self) -> bool {
        self.tcp_only.is_none()
    }

    /// The outcome table (MP2b contract, revision 1): what was seen against
    /// what is expected.
    pub fn judge(&self, record: &OutsideProbeRecord) -> Outcome {
        if self.tcp_only.is_some() {
            return match (record.seen, &record.ports) {
                (OutsideSeen::EveryPort, Some(ports)) => {
                    if ports.open_count as usize == ports.open.len()
                        && self.not_allowed(ports).is_empty()
                    {
                        Outcome::PASS
                    } else {
                        Outcome::FAIL
                    }
                }
                _ => Outcome::inconclusive(Reason::ToolError),
            };
        }
        if self.ssh_password.is_some() {
            return match (record.seen, &record.offered) {
                (OutsideSeen::Methods, Some(offered)) if !offered.is_empty() => {
                    if offered
                        .iter()
                        .any(|method| TYPED_SSH_METHODS.contains(&method.as_str()))
                    {
                        Outcome::FAIL
                    } else {
                        Outcome::PASS
                    }
                }
                (OutsideSeen::LetIn, _) => Outcome::FAIL,
                _ => Outcome::inconclusive(Reason::ToolError),
            };
        }
        match (self.expect, record.seen) {
            (Some(PortExpect::Open), OutsideSeen::Open)
            | (Some(PortExpect::Closed), OutsideSeen::Closed) => Outcome::PASS,
            (Some(PortExpect::Open), OutsideSeen::Closed)
            | (Some(PortExpect::Closed), OutsideSeen::Open) => Outcome::FAIL,
            (Some(PortExpect::Closed), OutsideSeen::NoAnswer) if self.or_silent => Outcome::PASS,
            (Some(_), OutsideSeen::NoAnswer) => Outcome::inconclusive(Reason::NoAccess),
            _ => Outcome::inconclusive(Reason::ToolError),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn probe(value: serde_json::Value) -> OutsideProbe {
        serde_json::from_value(value).unwrap()
    }

    fn saw(seen: OutsideSeen, offered: Option<&[&str]>) -> OutsideProbeRecord {
        OutsideProbeRecord {
            from: ProbeFrom::Checker,
            seen,
            tcp: None,
            by: None,
            offered: offered.map(|names| names.iter().map(|name| name.to_string()).collect()),
            ports: None,
            elapsed_ms: 1,
        }
    }

    fn every_port(open: &[u16], open_count: u32) -> OutsideProbeRecord {
        OutsideProbeRecord {
            from: ProbeFrom::Runtime,
            ports: Some(EveryPortRecord {
                open: open.to_vec(),
                open_count,
                closed: 65535 - open_count,
                no_answer: 0,
            }),
            ..saw(OutsideSeen::EveryPort, None)
        }
    }

    #[test]
    fn of_every_port_only_those_allowed_may_be_open() {
        let only = probe(json!({"tcp_only": [22, 443]}));
        assert!(!only.needs_a_checker());
        assert_eq!(only.judge(&every_port(&[22, 443], 2)), Outcome::PASS);
        // One that is allowed and not open is no matter of this step.
        assert_eq!(only.judge(&every_port(&[], 0)), Outcome::PASS);
        assert_eq!(only.judge(&every_port(&[22, 23], 2)), Outcome::FAIL);
        let record = every_port(&[21, 22, 23], 3).ports.unwrap();
        assert_eq!(only.not_allowed(&record), [21, 23]);
        // More are open than could be written down.
        assert_eq!(only.judge(&every_port(&[22, 443], 3)), Outcome::FAIL);
        let none = probe(json!({"tcp_only": []}));
        assert_eq!(none.judge(&every_port(&[], 0)), Outcome::PASS);
        assert_eq!(none.judge(&every_port(&[22], 1)), Outcome::FAIL);
        assert_eq!(
            none.judge(&saw(OutsideSeen::Closed, None)),
            Outcome::inconclusive(Reason::ToolError)
        );
        let one = probe(json!({"tcp": 22, "expect": "open"}));
        assert!(one.needs_a_checker());
        assert_eq!(
            one.judge(&every_port(&[22], 1)),
            Outcome::inconclusive(Reason::ToolError)
        );
    }

    #[test]
    fn every_row_of_the_outcome_table() {
        use OutsideSeen::*;
        let no_access = Outcome::inconclusive(Reason::NoAccess);
        let open = probe(json!({"tcp": 443, "expect": "open"}));
        let closed = probe(json!({"tcp": 443, "expect": "closed"}));
        let silent = probe(json!({"tcp": 443, "expect": "closed", "or_silent": true}));
        for (probe, seen, outcome) in [
            (&open, Open, Outcome::PASS),
            (&open, Closed, Outcome::FAIL),
            (&open, NoAnswer, no_access),
            (&closed, Open, Outcome::FAIL),
            (&closed, Closed, Outcome::PASS),
            (&closed, NoAnswer, no_access),
            (&silent, Open, Outcome::FAIL),
            (&silent, Closed, Outcome::PASS),
            (&silent, NoAnswer, Outcome::PASS),
        ] {
            assert_eq!(probe.judge(&saw(seen, None)), outcome, "{probe:?} {seen:?}");
        }
        let ssh = probe(json!({"ssh_password": "refused"}));
        for (offered, outcome) in [
            (&["publickey"][..], Outcome::PASS),
            (&["publickey", "hostbased"], Outcome::PASS),
            (&["publickey", "password"], Outcome::FAIL),
            (&["keyboard-interactive"], Outcome::FAIL),
            (&[], Outcome::inconclusive(Reason::ToolError)),
        ] {
            assert_eq!(ssh.judge(&saw(Methods, Some(offered))), outcome);
        }
        assert_eq!(ssh.judge(&saw(LetIn, None)), Outcome::FAIL);
        // An answer to another question is none.
        assert_eq!(
            ssh.judge(&saw(Closed, None)),
            Outcome::inconclusive(Reason::ToolError)
        );
        assert_eq!(
            closed.judge(&saw(Methods, Some(&["publickey"]))),
            Outcome::inconclusive(Reason::ToolError)
        );
    }

    #[test]
    fn what_is_written_wrongly_is_told_by_its_field() {
        for (value, words) in [
            (json!({}), "exactly one of"),
            (
                json!({"tcp": 1, "expect": "open", "ssh_password": "refused"}),
                "exactly one of",
            ),
            (json!({"tcp": 0, "expect": "open"}), "p.tcp: 0"),
            (json!({"tcp": 5}), "p.expect"),
            (
                json!({"tcp": 5, "expect": "open", "or_silent": true}),
                "p.or_silent",
            ),
            (
                json!({"ssh_password": "refused", "expect": "closed"}),
                "belong to `tcp` only",
            ),
            (
                json!({"tcp_only": [22], "expect": "open"}),
                "belong to `tcp` only",
            ),
            (
                json!({"tcp_only": [22], "ssh_password": "refused"}),
                "exactly one of",
            ),
            (
                json!({"tcp_only": [22], "tcp": 22, "expect": "open"}),
                "exactly one of",
            ),
            (json!({"tcp_only": [0, 22]}), "p.tcp_only: 0"),
        ] {
            let problems = probe(value.clone()).problems("p", false);
            assert_eq!(problems.len(), 1, "{value}: {problems:?}");
            assert!(problems[0].contains(words), "{value}: {problems:?}");
        }
        for value in [
            json!({"tcp": 443, "expect": "open"}),
            json!({"tcp": 443, "expect": "closed", "or_silent": true}),
            json!({"ssh_password": "refused"}),
            json!({"tcp_only": []}),
            json!({"tcp_only": [22, 443]}),
        ] {
            let probe = probe(value);
            assert!(probe.problems("p", false).is_empty());
            assert!(probe.problems("p", true)[0].contains("check/v2"));
        }
        // No ranges, no other question, no limit of its own.
        for value in [
            json!({"tcp": "1-1024", "expect": "open"}),
            json!({"tcp": [22, 23], "expect": "open"}),
            json!({"tcp": 70000, "expect": "open"}),
            json!({"udp": 53, "expect": "open"}),
            json!({"tcp": 1, "expect": "open", "timeout": 99}),
            json!({"tcp": 1, "expect": "open", "address": "192.168.127.1"}),
            json!({"ssh_password": "accepted"}),
        ] {
            assert!(
                serde_json::from_value::<OutsideProbe>(value.clone()).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn a_step_record_keeps_both_kinds_of_probe_apart() {
        let port = json!({"net": "lan", "address": "10.0.0.2", "port": 80, "outcome": "open", "elapsed_ms": 3});
        let read: StepProbe = serde_json::from_value(port.clone()).unwrap();
        assert!(matches!(read, StepProbe::Port(_)));
        assert_eq!(serde_json::to_value(&read).unwrap(), port);
        let outside =
            json!({"from": "checker", "seen": "closed", "tcp": 80, "by": "reset", "elapsed_ms": 3});
        let read: StepProbe = serde_json::from_value(outside.clone()).unwrap();
        assert!(matches!(read, StepProbe::Outside(_)));
        assert_eq!(serde_json::to_value(&read).unwrap(), outside);
    }
}
