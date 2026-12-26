//! A look at every TCP port of the guest at once: which of the 65535 take a
//! connection (design 0038 §7).
//!
//! It is the look of [`ports`](super::ports), once for each port, with one
//! port of the gateway's for all of them. A port that refuses is done with.
//! One that says nothing is asked again in the next round, because a segment
//! can be lost where many come at once; after the last round it is silent.
//!
//! The ports are asked at a fixed pace. A packet filter in the guest that
//! remembers connections keeps each refused one for some seconds, and one
//! whose table is full drops what comes next, to the open ports as well: a
//! faster sweep would miss what it is looking for.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use super::ports::Ports;
use super::{be16, be32, Stack, F_ACK, F_RST, F_SYN};

/// Rounds in which a port that said nothing is asked.
const ROUNDS: u32 = 3;
/// After a round, how long the last answers may take.
const SETTLE_MS: u64 = 1000;
/// Without a word from the guest for this long at the start, nobody is there.
const NOBODY_MS: u64 = 10_000;
/// How often a guest that has not answered yet is asked for its address.
const CALL_MS: u64 = 500;
/// The gateway's port of a sweep; the others begin above it.
const LPORT: u16 = 39_999;
const LAST: u32 = 65_535;
/// How often a waiting caller looks whether it is still wanted.
const LOOK: Duration = Duration::from_millis(50);

/// How a sweep ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SweepEnd {
    /// Every port was asked as often as it had to be.
    Whole,
    /// The time was up before that.
    Short,
    /// Nothing at the guest's address answered.
    Nobody,
    /// The forwarder has ended, or the caller is no longer wanted.
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepAnswer {
    pub end: SweepEnd,
    /// In order.
    pub open: Vec<u16>,
    pub refused: u32,
    /// Asked, and nothing came back.
    pub silent: u32,
    pub elapsed_ms: u64,
}

impl SweepAnswer {
    pub(super) fn ended() -> SweepAnswer {
        SweepAnswer {
            end: SweepEnd::Ended,
            open: Vec::new(),
            refused: 0,
            silent: 0,
            elapsed_ms: 0,
        }
    }
}

pub(super) struct SweepAsk {
    limit_ms: u64,
    answer: Sender<SweepAnswer>,
    /// Nobody waits for the answer any more.
    given_up: Arc<AtomicBool>,
}

/// Ask the forwarder and wait for the end of the sweep.
pub(super) fn ask(ports: &Ports, limit: Duration, wanted: &dyn Fn() -> bool) -> SweepAnswer {
    let (answer, answered) = mpsc::channel();
    let given_up = Arc::new(AtomicBool::new(false));
    let asked = ports.ask_all(SweepAsk {
        limit_ms: limit.as_millis() as u64,
        answer,
        given_up: Arc::clone(&given_up),
    });
    if !asked {
        return SweepAnswer::ended();
    }
    loop {
        match answered.recv_timeout(LOOK) {
            Ok(answer) => return answer,
            Err(RecvTimeoutError::Disconnected) => return SweepAnswer::ended(),
            Err(RecvTimeoutError::Timeout) if !wanted() => {
                given_up.store(true, Ordering::Relaxed);
                return SweepAnswer::ended();
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Port {
    Silent,
    Refused,
    Open,
}

/// The sweep that is under way.
pub(super) struct Sweep {
    ask: SweepAsk,
    /// By port number.
    seen: Vec<Port>,
    /// What the first sequence number of each port's segment is made of.
    salt: u32,
    began: u64,
    /// What the stack had heard of the guest when this began.
    heard: u64,
    called: Option<u64>,
    round: u32,
    /// When this round began, and how many it has asked.
    round_began: u64,
    asked: u64,
    /// The next port of the round; `None` while the last answers come in,
    /// since the time in `round_began`.
    next: Option<u32>,
}

impl Sweep {
    fn iss(&self, port: u16) -> u32 {
        self.salt
            .wrapping_add(u32::from(port).wrapping_mul(0x0101_0101))
    }

    fn count(&self, what: Port) -> u32 {
        self.seen[1..].iter().filter(|seen| **seen == what).count() as u32
    }

    fn answer(&self, end: SweepEnd, now: u64) -> SweepAnswer {
        SweepAnswer {
            end,
            open: (1..=LAST as u16)
                .filter(|port| self.seen[usize::from(*port)] == Port::Open)
                .collect(),
            refused: self.count(Port::Refused),
            silent: self.count(Port::Silent),
            elapsed_ms: now - self.began,
        }
    }
}

impl Stack {
    fn begin_sweep(&mut self, ask: SweepAsk) {
        let now = self.now();
        self.sweep = Some(Sweep {
            ask,
            seen: vec![Port::Silent; LAST as usize + 1],
            salt: super::random_u32(),
            began: now,
            heard: self.heard,
            called: None,
            round: 1,
            round_began: now,
            asked: 0,
            next: Some(1),
        });
    }

    fn end_sweep(&mut self, end: SweepEnd) {
        let now = self.now();
        if let Some(sweep) = self.sweep.take() {
            // Nobody may be waiting any more.
            let _ = sweep.ask.answer.send(sweep.answer(end, now));
        }
    }

    /// Begin the next sweep that was asked for, ask the ports that are due,
    /// and end the round or the sweep.
    pub(super) fn sweep_ports(&mut self) {
        if self.sweep.is_none() {
            if let Some(ask) = self.sweeps_waiting.pop_front() {
                self.begin_sweep(ask);
            }
        }
        let now = self.now();
        let Some(sweep) = self.sweep.as_ref() else {
            return;
        };
        if sweep.ask.given_up.load(Ordering::Relaxed) {
            return self.end_sweep(SweepEnd::Ended);
        }
        let there = self.guest_mac.is_some() && self.heard > sweep.heard;
        if now - sweep.began >= sweep.ask.limit_ms {
            let end = if there {
                SweepEnd::Short
            } else {
                SweepEnd::Nobody
            };
            return self.end_sweep(end);
        }
        if !there {
            // The ports of a machine that is not there are silent too.
            if now - sweep.began >= NOBODY_MS {
                return self.end_sweep(SweepEnd::Nobody);
            }
            if sweep.called.is_none_or(|called| now - called >= CALL_MS) {
                let guest = self.config.guest;
                self.send_arp(1, None, guest);
                if let Some(sweep) = self.sweep.as_mut() {
                    sweep.called = Some(now);
                    sweep.round_began = now;
                }
            }
            return;
        }
        match sweep.next {
            Some(next) => self.ask_ports(next, now),
            None if now - sweep.round_began < SETTLE_MS => {}
            None if sweep.round == ROUNDS || sweep.count(Port::Silent) == 0 => {
                self.end_sweep(SweepEnd::Whole);
            }
            None => {
                if let Some(sweep) = self.sweep.as_mut() {
                    sweep.round += 1;
                    sweep.round_began = now;
                    sweep.asked = 0;
                    sweep.next = Some(1);
                }
            }
        }
    }

    fn ask_ports(&mut self, mut next: u32, now: u64) {
        let Some(sweep) = self.sweep.as_ref() else {
            return;
        };
        let due = (now - sweep.round_began + 1).saturating_mul(self.config.sweep_per_ms);
        let mut asked = sweep.asked;
        let mss = (self.config.mtu - 40) as u16;
        let [high, low] = mss.to_be_bytes();
        while next <= LAST && asked < due {
            let port = next as u16;
            let (silent, iss) = match self.sweep.as_ref() {
                Some(sweep) => (
                    sweep.seen[usize::from(port)] == Port::Silent,
                    sweep.iss(port),
                ),
                None => return,
            };
            if silent {
                if !self.send_bare(LPORT, port, iss, 0, F_SYN, &[2, 4, high, low]) {
                    break; // the card is full: this one again in the next turn
                }
                asked += 1;
            }
            next += 1;
        }
        // More is due before anything comes in: do not wait for that.
        self.blocked = self.blocked || next <= LAST;
        if let Some(sweep) = self.sweep.as_mut() {
            sweep.asked = asked;
            sweep.next = (next <= LAST).then_some(next);
            if sweep.next.is_none() {
                sweep.round_began = now;
            }
        }
    }

    /// A segment from the guest: whether it answers the sweep.
    pub(super) fn answers_the_sweep(&mut self, tcp: &[u8]) -> bool {
        let (port, dport) = (be16(tcp, 0), be16(tcp, 2));
        if dport != LPORT {
            return false;
        }
        let Some(sweep) = self.sweep.as_mut() else {
            return true; // to a sweep that is over
        };
        let (seq, ack, flags) = (be32(tcp, 4), be32(tcp, 8), tcp[13]);
        let mine = sweep.iss(port).wrapping_add(1);
        if flags & F_ACK == 0 || ack != mine {
            return true; // to the sweep, and not an answer to it
        }
        if flags & F_RST != 0 {
            sweep.seen[usize::from(port)] = Port::Refused;
        } else if flags & F_SYN != 0 {
            sweep.seen[usize::from(port)] = Port::Open;
            // Taken, then given up: a whole connection with nothing in it.
            let next = seq.wrapping_add(1);
            self.send_bare(dport, port, mine, next, F_ACK, &[]);
            self.send_bare(dport, port, mine, next, F_RST | F_ACK, &[]);
        }
        true
    }

    /// An ICMP message about a segment from `sport` to `port` with this
    /// sequence number: whether it refuses a port of the sweep.
    pub(super) fn refuses_the_sweep(&mut self, sport: u16, port: u16, seq: u32) -> bool {
        match self.sweep.as_mut() {
            Some(sweep) if sport == LPORT && sweep.iss(port) == seq => {
                sweep.seen[usize::from(port)] = Port::Refused;
                true
            }
            _ => sport == LPORT,
        }
    }
}
