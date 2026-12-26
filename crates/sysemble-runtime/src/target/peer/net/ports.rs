//! One look at one TCP port of the guest: does it take a connection, does
//! it refuse one, or does nothing come back (design 0035).
//!
//! The forwarder carries connections to the guest's SSH port only. This is
//! beside that and carries nothing: a connection is opened, what becomes of
//! it is told, and it is reset. Whoever holds the [`Ports`] of a forwarder
//! decides which port is asked for; a forwarder whose `Ports` nobody uses
//! never sends to any port but its own.
//!
//! Silence of a port says something only when the machine is there. The
//! guest is therefore asked for its hardware address all along, which no
//! packet filter of the IP layer hears of: [`PortSeen::Silent`] needs an
//! answer to that, or another frame from the guest, since the look began,
//! and at least [`TRIES_MIN`] unanswered attempts. Otherwise it is
//! [`PortSeen::Nobody`], and nothing was learnt.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use super::sweep::{SweepAnswer, SweepAsk};
use super::{be16, be32, fold, ip_at, sum16, Stack, F_ACK, F_RST, F_SYN};

/// Attempts in the time allowed, evenly spread.
const TRIES: u64 = 10;
/// Fewer attempts than this without an answer are not a silent port: the
/// guest's network came up as the time ran out.
const TRIES_MIN: u32 = 3;
/// How often a waiting caller looks whether it is still wanted.
const LOOK: Duration = Duration::from_millis(50);

/// What became of a connection to a port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortSeen {
    /// The guest took it.
    Open,
    /// The guest reset it, or said with an ICMP message of its own that the
    /// port cannot be reached.
    Refused,
    /// The guest is there and nothing came back.
    Silent,
    /// Nothing at the guest's address answered, or not for long enough.
    Nobody,
    /// The forwarder has ended (the machine was stopped), or the caller is
    /// no longer wanted.
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortAnswer {
    pub seen: PortSeen,
    /// The code of the ICMP message, when that was the refusal.
    pub icmp: Option<u8>,
    pub elapsed_ms: u64,
}

/// Something that can look at one port of the guest.
pub trait PortProbe: Send + Sync {
    /// Look at `port` for `limit` at most, and stop when `wanted` says no.
    fn look(&self, port: u16, limit: Duration, wanted: &dyn Fn() -> bool) -> PortAnswer;
}

pub(super) struct Ask {
    port: u16,
    limit_ms: u64,
    answer: Sender<PortAnswer>,
}

pub(super) enum Asked {
    One(Ask),
    /// Every port ([`sweep`](super::sweep)).
    All(SweepAsk),
}

/// The way to ask a running forwarder.
#[derive(Clone)]
pub struct Ports(Sender<Asked>);

pub(super) fn channel() -> (Ports, Receiver<Asked>) {
    let (sender, receiver) = mpsc::channel();
    (Ports(sender), receiver)
}

impl Ports {
    /// `false` when the forwarder has ended.
    pub(super) fn ask_all(&self, ask: SweepAsk) -> bool {
        self.0.send(Asked::All(ask)).is_ok()
    }

    /// Look at every TCP port, for `limit` at most, and stop when `wanted`
    /// says no.
    pub fn sweep(&self, limit: Duration, wanted: &dyn Fn() -> bool) -> SweepAnswer {
        super::sweep::ask(self, limit, wanted)
    }
}

impl PortProbe for Ports {
    fn look(&self, port: u16, limit: Duration, wanted: &dyn Fn() -> bool) -> PortAnswer {
        let ended = PortAnswer {
            seen: PortSeen::Ended,
            icmp: None,
            elapsed_ms: 0,
        };
        let (answer, answered) = mpsc::channel();
        let asked = self.0.send(Asked::One(Ask {
            port,
            limit_ms: limit.as_millis() as u64,
            answer,
        }));
        if asked.is_err() {
            return ended;
        }
        loop {
            match answered.recv_timeout(LOOK) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Disconnected) => return ended,
                Err(RecvTimeoutError::Timeout) if !wanted() => return ended,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// A look that is under way.
pub(super) struct Look {
    ask: Ask,
    lport: u16,
    iss: u32,
    began: u64,
    /// How many attempts are due, and how many went out.
    due: u64,
    sent: u32,
    /// What the stack had heard of the guest when this began.
    heard: u64,
}

impl Stack {
    /// The way to ask this stack about ports.
    pub fn ports(&self) -> Ports {
        self.ports.clone()
    }

    /// Begin the looks that were asked for, repeat what is due, and end
    /// those whose time is up.
    pub(super) fn look_at_ports(&mut self) {
        let now = self.now();
        while let Ok(asked) = self.asks.try_recv() {
            let ask = match asked {
                Asked::One(ask) => ask,
                Asked::All(ask) => {
                    self.sweeps_waiting.push_back(ask);
                    continue;
                }
            };
            let lport = self.take_lport();
            self.looks.push(Look {
                ask,
                lport,
                iss: super::random_u32(),
                began: now,
                due: 0,
                sent: 0,
                heard: self.heard,
            });
        }
        let mut index = 0;
        while index < self.looks.len() {
            let look = &self.looks[index];
            let waited = now - look.began;
            if waited >= look.ask.limit_ms {
                let there = self.heard > look.heard && look.sent >= TRIES_MIN;
                let seen = if there {
                    PortSeen::Silent
                } else {
                    PortSeen::Nobody
                };
                self.end_look(index, seen, None);
                continue;
            }
            // The first attempt goes out as soon as the guest is known.
            let due = waited / (look.ask.limit_ms / TRIES).max(1) + 1;
            let first = look.sent == 0 && self.guest_mac.is_some();
            if due > look.due || first {
                let (lport, port, iss) = (look.lport, look.ask.port, look.iss);
                if due > look.due {
                    self.looks[index].due = due;
                    let guest = self.config.guest;
                    self.send_arp(1, None, guest);
                }
                let mss = (self.config.mtu - 40) as u16;
                let [high, low] = mss.to_be_bytes();
                if self.send_bare(lport, port, iss, 0, F_SYN, &[2, 4, high, low]) {
                    self.looks[index].sent += 1;
                }
            }
            index += 1;
        }
    }

    fn end_look(&mut self, index: usize, seen: PortSeen, icmp: Option<u8>) {
        let elapsed_ms = self.now() - self.looks[index].began;
        let look = self.looks.swap_remove(index);
        // Nobody may be waiting any more.
        let _ = look.ask.answer.send(PortAnswer {
            seen,
            icmp,
            elapsed_ms,
        });
    }

    /// A segment from the guest: whether it answers a look.
    pub(super) fn answers_a_look(&mut self, tcp: &[u8]) -> bool {
        let (sport, dport) = (be16(tcp, 0), be16(tcp, 2));
        let Some(index) = self
            .looks
            .iter()
            .position(|look| look.ask.port == sport && look.lport == dport)
        else {
            return false;
        };
        let (seq, ack, flags) = (be32(tcp, 4), be32(tcp, 8), tcp[13]);
        let next = self.looks[index].iss.wrapping_add(1);
        if flags & F_ACK == 0 || ack != next {
            return true; // to this connection, and not an answer to it
        }
        if flags & F_RST != 0 {
            self.end_look(index, PortSeen::Refused, None);
        } else if flags & F_SYN != 0 {
            // Taken, then given up: a whole connection with nothing in it.
            let ack = seq.wrapping_add(1);
            self.send_bare(dport, sport, next, ack, F_ACK, &[]);
            self.send_bare(dport, sport, next, ack, F_RST | F_ACK, &[]);
            self.end_look(index, PortSeen::Open, None);
        }
        true
    }

    /// An ICMP message from the guest: whether it refuses a look. Only the
    /// codes a firewall or a host refuses a port with, and only when the
    /// message quotes the very segment that was sent.
    pub(super) fn refuses_a_look(&mut self, icmp: &[u8]) -> bool {
        if icmp.len() < 8 + 20 + 8 || icmp[0] != 3 || !matches!(icmp[1], 3 | 9 | 10 | 13) {
            return false;
        }
        let quoted = &icmp[8..];
        let ihl = usize::from(quoted[0] & 15) * 4;
        if quoted[0] >> 4 != 4 || ihl < 20 || quoted.len() < ihl + 8 || quoted[9] != 6 {
            return false;
        }
        if ip_at(quoted, 16) != self.config.guest {
            return false;
        }
        let tcp = &quoted[ihl..];
        let (sport, dport, seq) = (be16(tcp, 0), be16(tcp, 2), be32(tcp, 4));
        let found = self
            .looks
            .iter()
            .position(|look| look.lport == sport && look.ask.port == dport && look.iss == seq);
        if let Some(index) = found {
            self.end_look(index, PortSeen::Refused, Some(icmp[1]));
        }
        found.is_some() || self.refuses_the_sweep(sport, dport, seq)
    }

    /// A segment without data to a port of the guest's. `false` when it did
    /// not go.
    pub(super) fn send_bare(
        &mut self,
        lport: u16,
        port: u16,
        seq: u32,
        ack: u32,
        flags: u8,
        options: &[u8],
    ) -> bool {
        let Some(guest_mac) = self.guest_mac else {
            return false;
        };
        debug_assert!(options.len().is_multiple_of(4));
        let guest = self.config.guest;
        let header_len = 20 + options.len();
        let mut frame = self.eth(&guest_mac, 0x0800);
        let ip_start = frame.len();
        self.ip_header(&mut frame, 6, guest, header_len);
        let tcp_start = frame.len();
        frame.extend_from_slice(&lport.to_be_bytes());
        frame.extend_from_slice(&port.to_be_bytes());
        frame.extend_from_slice(&seq.to_be_bytes());
        frame.extend_from_slice(&ack.to_be_bytes());
        frame.push(((header_len / 4) << 4) as u8);
        frame.push(flags);
        frame.extend_from_slice(&u16::MAX.to_be_bytes());
        frame.extend_from_slice(&[0, 0, 0, 0]);
        frame.extend_from_slice(options);
        let mut sum = sum16(&frame[ip_start + 12..ip_start + 20], 0);
        sum += 6 + header_len as u32;
        sum = sum16(&frame[tcp_start..], sum);
        let checksum = fold(sum);
        frame[tcp_start + 16..tcp_start + 18].copy_from_slice(&checksum.to_be_bytes());
        self.send_frame(&mut frame)
    }
}
