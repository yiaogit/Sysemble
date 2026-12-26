//! Looking at a target from outside (design 0035): the two questions a
//! checker machine can be asked, and how its answers are read; and the one
//! the runtime answers itself, at the target's network card (design 0038).
//!
//! What comes back is believed as far as any answer of a checker is: it has
//! to be one of the few that are possible, or it is none.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};
pub use sysemble_api::OutsideSeen;
use sysemble_api::{
    AssertStep, CheckDefinition, CheckStep, EveryPortRecord, OutsideProbe, OutsideProbeRecord,
    ProbeFrom, EVERY_PORT_TIMEOUT_S, OPEN_PORTS_MAX, OUTSIDE_PROBE_TIMEOUT_S,
};

use super::driver::{DriverError, DriverErrorKind};
use super::peer::net::sweep::{SweepAnswer, SweepEnd};

/// The checker's own way to the link and back, on top of a port's time.
const TCP_LIMIT: Duration = Duration::from_secs(OUTSIDE_PROBE_TIMEOUT_S + 15);
/// For the SSH client to connect, agree on keys and ask.
const SSH_LIMIT: Duration = Duration::from_secs(30);
/// An SSH service names a handful of ways to log in, by short names.
const METHODS_MAX: usize = 32;
const METHOD_NAME_MAX: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// Does this TCP port take a connection?
    Tcp(u16),
    /// Which ways to log in does the SSH service offer?
    SshLogins,
    /// Which of all TCP ports take a connection? No checker is asked.
    EveryPort,
}

/// The probe of a step, when it is one.
pub fn probe_of(step: &CheckStep) -> Option<&OutsideProbe> {
    match step {
        CheckStep::Assert(AssertStep { probe, .. }) => probe.as_ref(),
        _ => None,
    }
}

/// The ports a check names, the only ones that may be looked at.
pub fn ports_named(check: &CheckDefinition) -> std::collections::BTreeSet<u16> {
    check
        .steps
        .iter()
        .filter_map(probe_of)
        .filter_map(|probe| probe.tcp)
        .collect()
}

impl Question {
    pub fn of(probe: &OutsideProbe) -> Option<Question> {
        match (probe.tcp, &probe.tcp_only, probe.ssh_password) {
            (Some(port), None, None) => Some(Question::Tcp(port)),
            (None, Some(_), None) => Some(Question::EveryPort),
            (None, None, Some(_)) => Some(Question::SshLogins),
            _ => None,
        }
    }

    pub fn limit(self) -> Duration {
        match self {
            Question::Tcp(_) => TCP_LIMIT,
            Question::SshLogins => SSH_LIMIT,
            Question::EveryPort => Duration::from_secs(EVERY_PORT_TIMEOUT_S),
        }
    }

    /// The request to the checker; `None` for what it is not asked.
    pub fn request(self) -> Option<Value> {
        match self {
            Question::Tcp(port) => Some(json!({"op": "probe_tcp", "port": port})),
            Question::SshLogins => Some(json!({"op": "probe_ssh"})),
            Question::EveryPort => None,
        }
    }

    /// What the checker saw, from what it answered.
    pub fn read(self, answer: Value) -> Result<OutsideProbeRecord, DriverError> {
        #[derive(Deserialize)]
        struct Said {
            seen: String,
            #[serde(default)]
            by: Option<String>,
            #[serde(default)]
            offered: Option<Vec<String>>,
            #[serde(default)]
            elapsed_ms: u64,
        }
        let odd = || DriverError::malformed("not an answer to what the checker was asked");
        let said: Said = serde_json::from_value(answer).map_err(|_| odd())?;
        let record = |seen| OutsideProbeRecord {
            from: ProbeFrom::Checker,
            seen,
            tcp: match self {
                Question::Tcp(port) => Some(port),
                Question::SshLogins | Question::EveryPort => None,
            },
            by: None,
            offered: None,
            ports: None,
            // A clock of the checker's cannot make this larger than it was.
            elapsed_ms: said.elapsed_ms.min(self.limit().as_millis() as u64),
        };
        match (self, said.seen.as_str()) {
            (Question::Tcp(_), "open") if said.by.as_deref() == Some("syn_ack") => {
                Ok(OutsideProbeRecord {
                    by: said.by,
                    ..record(OutsideSeen::Open)
                })
            }
            (Question::Tcp(_), "closed")
                if matches!(
                    said.by.as_deref(),
                    Some("reset" | "icmp_3_3" | "icmp_3_9" | "icmp_3_10" | "icmp_3_13")
                ) =>
            {
                Ok(OutsideProbeRecord {
                    by: said.by,
                    ..record(OutsideSeen::Closed)
                })
            }
            (Question::Tcp(_), "no_answer") => Ok(record(OutsideSeen::NoAnswer)),
            (Question::Tcp(port), "nobody") => Err(DriverError::new(
                DriverErrorKind::Unreachable,
                format!(
                    "looking at port {port}, nothing at the machine's address answered at all within {OUTSIDE_PROBE_TIMEOUT_S} s, so its silence says nothing about the port; its network may not be up yet"
                ),
            )),
            (Question::SshLogins, "let_in") => Ok(record(OutsideSeen::LetIn)),
            (Question::SshLogins, "methods") => {
                let offered = said.offered.filter(|names| plausible(names)).ok_or_else(odd)?;
                Ok(OutsideProbeRecord {
                    offered: Some(offered),
                    ..record(OutsideSeen::Methods)
                })
            }
            _ => Err(odd()),
        }
    }
}

/// What a look at every port came to.
pub fn every_port(answer: SweepAnswer) -> Result<OutsideProbeRecord, DriverError> {
    let unreachable = |why: String| Err(DriverError::new(DriverErrorKind::Unreachable, why));
    match answer.end {
        SweepEnd::Whole => {}
        SweepEnd::Nobody => {
            return unreachable(
                "looking at every port, nothing at the machine's address answered at all, so the silence says nothing about its ports; its network may not be up yet".to_string(),
            )
        }
        SweepEnd::Short => {
            return unreachable(format!(
                "not every port could be asked within {EVERY_PORT_TIMEOUT_S} s: {} are open so far, {} refused, {} have not answered",
                answer.open.len(),
                answer.refused,
                answer.silent
            ))
        }
        SweepEnd::Ended => {
            return Err(DriverError::new(
                DriverErrorKind::NotRunning,
                "the machine ended while its ports were being looked at",
            ))
        }
    }
    let open_count = answer.open.len() as u32;
    let mut open = answer.open;
    open.truncate(OPEN_PORTS_MAX);
    Ok(OutsideProbeRecord {
        from: ProbeFrom::Runtime,
        seen: OutsideSeen::EveryPort,
        tcp: None,
        by: None,
        offered: None,
        ports: Some(EveryPortRecord {
            open,
            open_count,
            closed: answer.refused,
            no_answer: answer.silent,
        }),
        elapsed_ms: answer.elapsed_ms,
    })
}

/// Names of SSH authentication methods (RFC 4250 §4.6.1): at least one, each
/// of printable ASCII without a comma or a blank.
fn plausible(names: &[String]) -> bool {
    (1..=METHODS_MAX).contains(&names.len())
        && names.iter().all(|name| {
            (1..=METHOD_NAME_MAX).contains(&name.len())
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() && byte != b',')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_answers_there_can_be_are_read() {
        let tcp = Question::Tcp(443);
        for (answer, seen) in [
            (
                json!({"seen": "open", "by": "syn_ack", "elapsed_ms": 2}),
                OutsideSeen::Open,
            ),
            (
                json!({"seen": "closed", "by": "reset", "elapsed_ms": 2}),
                OutsideSeen::Closed,
            ),
            (
                json!({"seen": "closed", "by": "icmp_3_13", "elapsed_ms": 2}),
                OutsideSeen::Closed,
            ),
            (
                json!({"seen": "no_answer", "elapsed_ms": 2}),
                OutsideSeen::NoAnswer,
            ),
        ] {
            let record = tcp.read(answer.clone()).unwrap();
            assert_eq!((record.seen, record.tcp), (seen, Some(443)));
            assert_eq!(record.by.as_deref(), answer["by"].as_str());
        }
        let nobody = tcp.read(json!({"seen": "nobody"})).unwrap_err();
        assert_eq!(nobody.kind, DriverErrorKind::Unreachable);
        for answer in [
            json!({}),
            json!({"seen": "open"}),
            json!({"seen": "closed"}),
            json!({"seen": "closed", "by": "a rumour"}),
            json!({"seen": "not_named"}),
            json!({"seen": "methods", "offered": ["publickey"]}),
        ] {
            let error = tcp.read(answer.clone()).unwrap_err();
            assert_eq!(error.kind, DriverErrorKind::Malformed, "{answer}");
        }

        let ssh = Question::SshLogins;
        let record = ssh
            .read(json!({"seen": "methods", "offered": ["publickey", "a@b.example"], "elapsed_ms": 1}))
            .unwrap();
        assert_eq!(record.offered.unwrap().len(), 2);
        assert_eq!(
            ssh.read(json!({"seen": "let_in"})).unwrap().seen,
            OutsideSeen::LetIn
        );
        for offered in [
            json!(null),
            json!([]),
            json!([""]),
            json!(["public key"]),
            json!(["a,password"]),
            json!(["x".repeat(65)]),
            json!(vec!["x"; 33]),
            json!("publickey"),
        ] {
            let answer = json!({"seen": "methods", "offered": offered});
            assert!(ssh.read(answer.clone()).is_err(), "{answer}");
        }
        assert!(ssh.read(json!({"seen": "open", "by": "syn_ack"})).is_err());
    }
}
