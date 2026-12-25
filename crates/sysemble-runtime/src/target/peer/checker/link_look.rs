//! The second thing a connection of the checker's can be used for: instead
//! of being carried to the SSH service of the machine being judged, it asks
//! what one port of that machine does (design 0035 §2).
//!
//! The first byte on a waiting connection says which: [`LOGIN`] as before,
//! or [`LOOK`] with the port in two more bytes, high one first. The answer
//! to a look is one line of JSON, and the connection ends. The runtime looks
//! only at ports the check names: a checker that asks for another is told
//! so, it is counted, and nothing is sent to the machine being judged.

use std::collections::BTreeSet;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use sysemble_api::OUTSIDE_PROBE_TIMEOUT_S;

use super::super::net::ports::{PortAnswer, PortProbe, PortSeen};

/// "Carry this one to the SSH service."
pub const LOGIN: u8 = 1;
/// "What does this port do?"
pub const LOOK: u8 = 2;

/// Which ports may be looked at, how, and what was asked.
#[derive(Default)]
pub(super) struct Looks {
    named: BTreeSet<u16>,
    /// The machine being judged, in its present boot.
    ports: Mutex<Option<Arc<dyn PortProbe>>>,
    looked: AtomicU64,
    not_named: AtomicU64,
}

/// What the evidence says of the ports, when the check names any.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LookStats {
    /// The ports the check names, the only ones that may be looked at.
    pub named: Vec<u16>,
    pub looked: u64,
    /// Requests for any other port, which went nowhere.
    pub not_named: u64,
}

impl Looks {
    pub(super) fn at(named: BTreeSet<u16>) -> Looks {
        Looks {
            named,
            ..Looks::default()
        }
    }

    pub(super) fn set_ports(&self, ports: Option<Arc<dyn PortProbe>>) {
        *self
            .ports
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = ports;
    }

    pub(super) fn stats(&self) -> LookStats {
        LookStats {
            named: self.named.iter().copied().collect(),
            looked: self.looked.load(Ordering::Relaxed),
            not_named: self.not_named.load(Ordering::Relaxed),
        }
    }

    /// Answer the look that begins on `checker`.
    pub(super) fn answer(
        &self,
        mut checker: &UnixStream,
        wanted: &dyn Fn() -> bool,
    ) -> io::Result<()> {
        let mut port = [0u8; 2];
        checker.read_exact(&mut port)?;
        let said = self.look(u16::from_be_bytes(port), wanted);
        checker.write_all(format!("{said}\n").as_bytes())?;
        checker.shutdown(Shutdown::Both)
    }

    fn look(&self, port: u16, wanted: &dyn Fn() -> bool) -> serde_json::Value {
        if !self.named.contains(&port) {
            self.not_named.fetch_add(1, Ordering::Relaxed);
            return json!({"seen": "not_named"});
        }
        self.looked.fetch_add(1, Ordering::Relaxed);
        let ports = self
            .ports
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let Some(ports) = ports else {
            return json!({"seen": "nobody", "elapsed_ms": 0});
        };
        told(ports.look(port, Duration::from_secs(OUTSIDE_PROBE_TIMEOUT_S), wanted))
    }
}

fn told(answer: PortAnswer) -> serde_json::Value {
    let (seen, by) = match (answer.seen, answer.icmp) {
        (PortSeen::Open, _) => ("open", Some("syn_ack".to_string())),
        (PortSeen::Refused, None) => ("closed", Some("reset".to_string())),
        (PortSeen::Refused, Some(code)) => ("closed", Some(format!("icmp_3_{code}"))),
        (PortSeen::Silent, _) => ("no_answer", None),
        (PortSeen::Nobody | PortSeen::Ended, _) => ("nobody", None),
    };
    let mut said = json!({"seen": seen, "elapsed_ms": answer.elapsed_ms});
    if let Some(by) = by {
        said["by"] = json!(by);
    }
    said
}

#[cfg(test)]
mod tests {
    use super::super::link::Link;
    use super::*;
    use std::os::unix::net::UnixListener;

    /// Remembers what it was asked; port 443 is open, 23 closed.
    #[derive(Default)]
    struct Told(Mutex<Vec<u16>>);

    impl PortProbe for Told {
        fn look(&self, port: u16, limit: Duration, wanted: &dyn Fn() -> bool) -> PortAnswer {
            assert_eq!(limit, Duration::from_secs(OUTSIDE_PROBE_TIMEOUT_S));
            self.0.lock().unwrap().push(port);
            let (seen, icmp) = match port {
                443 => (PortSeen::Open, None),
                23 => (PortSeen::Refused, None),
                24 => (PortSeen::Refused, Some(13)),
                80 => (PortSeen::Silent, None),
                _ => {
                    while wanted() {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    (PortSeen::Ended, None)
                }
            };
            PortAnswer {
                seen,
                icmp,
                elapsed_ms: 7,
            }
        }
    }

    #[test]
    fn only_a_port_the_check_names_is_looked_at() {
        let dir = std::env::temp_dir().join(format!("sysemble-looks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let checker = UnixListener::bind(dir.join("c.sock")).unwrap();
        let judged = UnixListener::bind(dir.join("t.sock")).unwrap();
        judged.set_nonblocking(true).unwrap();
        let link = Link::start_naming(dir.join("c.sock"), BTreeSet::from([23, 24, 80, 443, 9999]))
            .unwrap();
        let ask = |bytes: &[u8]| {
            let (mut one, _) = checker.accept().unwrap();
            one.write_all(bytes).unwrap();
            let mut said = String::new();
            one.read_to_string(&mut said).unwrap();
            serde_json::from_str::<serde_json::Value>(&said).unwrap_or_default()
        };
        let port = |port: u16| {
            let [high, low] = port.to_be_bytes();
            ask(&[LOOK, high, low])
        };
        // No machine to judge yet.
        assert_eq!(port(443)["seen"], "nobody");
        let told = Arc::new(Told::default());
        link.set_target(dir.join("t.sock"));
        link.set_ports(Some(Arc::clone(&told) as Arc<dyn PortProbe>));
        assert_eq!(
            port(443),
            json!({"seen": "open", "by": "syn_ack", "elapsed_ms": 7})
        );
        assert_eq!(
            port(23),
            json!({"seen": "closed", "by": "reset", "elapsed_ms": 7})
        );
        assert_eq!(port(24)["by"], "icmp_3_13");
        assert_eq!(port(80), json!({"seen": "no_answer", "elapsed_ms": 7}));
        // The SSH port is no exception, nor is any other.
        for other in [0, 22, 444, 8080, 65535] {
            assert_eq!(port(other), json!({"seen": "not_named"}), "{other}");
        }
        // A request that is neither of the two ends without a word.
        assert_eq!(ask(&[3]), serde_json::Value::Null);
        assert_eq!(*told.0.lock().unwrap(), [443, 23, 24, 80]);
        assert!(judged.accept().is_err(), "a look is not carried");
        assert_eq!(
            link.look_stats(),
            LookStats {
                named: vec![23, 24, 80, 443, 9999],
                looked: 5,
                not_named: 5
            }
        );
        // One under way ends with the link.
        let (mut one, _) = checker.accept().unwrap();
        one.write_all(&[LOOK, 0x27, 0x0f]).unwrap();
        while told.0.lock().unwrap().len() < 5 {
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(link);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
