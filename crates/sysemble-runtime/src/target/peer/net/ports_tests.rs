//! Looks at single ports: a running forwarder on one end of the card, a
//! guest made by hand on the other.

use super::super::ports::{PortAnswer, PortProbe, PortSeen};
use super::*;

/// What the guest does with a connection to a port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Does {
    Takes,
    Resets,
    /// The ICMP message of a firewall that rejects, with this code.
    Says(u8),
    Nothing,
    /// Answers that belong to another connection, or to none.
    Nonsense,
}

const OPEN: u16 = 443;
const CLOSED: u16 = 23;
const REJECTED: u16 = 24;
const PROHIBITED: u16 = 25;
const DROPPED: u16 = 80;
const CONFUSED: u16 = 81;

fn rule(port: u16) -> Does {
    match port {
        OPEN => Does::Takes,
        CLOSED => Does::Resets,
        REJECTED => Does::Says(3),
        PROHIBITED => Does::Says(13),
        CONFUSED => Does::Nonsense,
        _ => Does::Nothing,
    }
}

fn icmp_about(code: u8, sent: &[u8], change_seq: bool) -> Vec<u8> {
    let mut body = vec![3, code, 0, 0, 0, 0, 0, 0];
    body.extend_from_slice(&sent[14..14 + 28]);
    if change_seq {
        body[8 + 24] ^= 1;
    }
    let sum = checksum(&body);
    body[2..4].copy_from_slice(&sum.to_be_bytes());
    from_guest(GW, 1, &body)
}

pub(super) struct Machine {
    pub(super) forwarder: Forwarder,
    _dir: TempDir,
    stop: Arc<AtomicBool>,
    guest: Option<std::thread::JoinHandle<Vec<Tcp>>>,
}

impl Machine {
    /// `there`: whether it answers address resolution; `after`: how many
    /// questions it leaves unanswered first.
    fn new(tag: &str, there: bool, after: u32) -> Machine {
        Machine::ruled(tag, there, after, Config::default(), rule)
    }

    /// The same with another configuration, and `does` for what the guest
    /// does with a connection to a port.
    pub(super) fn ruled(
        tag: &str,
        there: bool,
        after: u32,
        config: Config,
        mut does: impl FnMut(u16) -> Does + Send + 'static,
    ) -> Machine {
        let dir = TempDir::new(tag);
        let (forwarder, card) = Forwarder::start_as(&dir.path().join("n.sock"), config).unwrap();
        let card = UnixDatagram::from(card);
        card.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let guest = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let mut buffer = [0u8; 2048];
            let mut questions = 0;
            while !stopping.load(Ordering::SeqCst) {
                let Ok(n) = card.recv(&mut buffer) else {
                    continue;
                };
                let frame = &buffer[..n];
                if be16(frame, 12) == 0x0806 {
                    questions += 1;
                    if there && questions > after {
                        let _ = card.send(&arp(2, GUEST_MAC, GUEST, GW));
                    }
                    continue;
                }
                let Some(tcp) = tcp_of(frame) else { continue };
                seen.push(tcp.clone());
                if tcp.flags != F_SYN {
                    continue;
                }
                let segment = |flags, ack| {
                    let bytes = tcp_bytes(
                        GUEST,
                        GW,
                        tcp.dport,
                        tcp.sport,
                        7000,
                        ack,
                        flags,
                        1000,
                        &[],
                        &[],
                    );
                    from_guest(GW, 6, &bytes)
                };
                let next = tcp.seq.wrapping_add(1);
                let answers = match does(tcp.dport) {
                    Does::Takes => vec![segment(F_SYN | F_ACK, next)],
                    Does::Resets => vec![segment(F_RST | F_ACK, next)],
                    Does::Says(code) => vec![icmp_about(code, frame, false)],
                    Does::Nothing => Vec::new(),
                    Does::Nonsense => vec![
                        segment(F_RST | F_ACK, next.wrapping_add(9)),
                        segment(F_SYN | F_ACK, next.wrapping_add(9)),
                        segment(F_RST, 0),
                        icmp_about(3, frame, true),
                        icmp_about(4, frame, false),
                        from_guest(GW, 1, &[3, 3, 0]),
                    ],
                };
                for answer in answers {
                    let _ = card.send(&answer);
                }
            }
            seen
        });
        Machine {
            forwarder,
            _dir: dir,
            stop,
            guest: Some(guest),
        }
    }

    fn look(&self, port: u16, limit_ms: u64) -> PortAnswer {
        self.forwarder
            .ports()
            .look(port, Duration::from_millis(limit_ms), &|| true)
    }

    /// Everything the guest was sent over TCP.
    pub(super) fn sent(mut self) -> Vec<Tcp> {
        self.stop.store(true, Ordering::SeqCst);
        self.guest.take().unwrap().join().unwrap()
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(guest) = self.guest.take() {
            let _ = guest.join();
        }
    }
}

#[test]
fn a_port_that_takes_refuses_or_ignores_a_connection_is_told_apart() {
    let machine = Machine::new("ports", true, 0);
    for (port, seen, icmp) in [
        (OPEN, PortSeen::Open, None),
        (CLOSED, PortSeen::Refused, None),
        (REJECTED, PortSeen::Refused, Some(3)),
        (PROHIBITED, PortSeen::Refused, Some(13)),
    ] {
        let answer = machine.look(port, 5000);
        assert_eq!((answer.seen, answer.icmp), (seen, icmp), "port {port}");
        assert!(answer.elapsed_ms < 5000);
    }
    for port in [DROPPED, CONFUSED] {
        let answer = machine.look(port, 600);
        assert_eq!(answer.seen, PortSeen::Silent, "port {port}");
        assert!(answer.elapsed_ms >= 600);
    }
    // Two at once do not get each other's answer.
    std::thread::scope(|scope| {
        let silent = scope.spawn(|| machine.look(DROPPED, 600).seen);
        let open = scope.spawn(|| machine.look(OPEN, 5000).seen);
        assert_eq!(silent.join().unwrap(), PortSeen::Silent);
        assert_eq!(open.join().unwrap(), PortSeen::Open);
    });
    assert_eq!(machine.forwarder.stats().conns_opened, 0);

    let sent = machine.sent();
    // Only the ports asked for; an open one got a whole connection that was
    // then given up, and no data went anywhere.
    let mut ports: Vec<u16> = sent.iter().map(|tcp| tcp.dport).collect();
    ports.sort_unstable();
    ports.dedup();
    assert_eq!(
        ports,
        [CLOSED, REJECTED, PROHIBITED, DROPPED, CONFUSED, OPEN]
    );
    let open: Vec<u8> = sent
        .iter()
        .filter(|tcp| tcp.dport == OPEN)
        .map(|tcp| tcp.flags)
        .collect();
    assert_eq!(open[..3], [F_SYN, F_ACK, F_RST | F_ACK]);
    assert!(sent.iter().all(|tcp| tcp.payload.is_empty()));
    assert!(sent.iter().filter(|tcp| tcp.dport == DROPPED).count() >= 6);
}

#[test]
fn silence_of_a_machine_that_is_not_there_is_not_silence_of_a_port() {
    let machine = Machine::new("ports-away", false, 0);
    assert_eq!(machine.look(DROPPED, 400).seen, PortSeen::Nobody);
    drop(machine);
    // One whose network comes up as the time runs out has said nothing yet.
    let machine = Machine::new("ports-late", true, 9);
    assert_eq!(machine.look(DROPPED, 1000).seen, PortSeen::Nobody);
    drop(machine);
    // One that is there a little later answers all the same.
    let machine = Machine::new("ports-soon", true, 3);
    assert_eq!(machine.look(CLOSED, 3000).seen, PortSeen::Refused);
}

#[test]
fn a_look_ends_with_the_forwarder_and_with_the_caller() {
    let machine = Machine::new("ports-end", true, 0);
    let ports = machine.forwarder.ports();
    let began = Instant::now();
    let answer = ports.look(DROPPED, Duration::from_secs(60), &|| false);
    assert_eq!(answer.seen, PortSeen::Ended);
    std::thread::scope(|scope| {
        let looking = scope.spawn(|| ports.look(DROPPED, Duration::from_secs(60), &|| true));
        std::thread::sleep(Duration::from_millis(100));
        drop(machine);
        assert_eq!(looking.join().unwrap().seen, PortSeen::Ended);
    });
    let answer = ports.look(DROPPED, Duration::from_secs(60), &|| true);
    assert_eq!(answer.seen, PortSeen::Ended);
    assert!(began.elapsed() < Duration::from_secs(10));
}
