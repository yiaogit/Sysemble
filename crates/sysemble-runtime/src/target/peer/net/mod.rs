//! The network of a peer target (MP contract item 10, design 0025 §6.2).
//!
//! A peer target's one network card is attached to a pair of datagram
//! sockets; this forwarder holds the other end. It is not a network stack:
//! it pretends to be the gateway, gives the guest its one address by DHCP,
//! answers address resolution for itself, and, for each connection accepted
//! on a socket file in the target's directory, opens one TCP connection to
//! the guest's SSH port and copies bytes both ways. Every other frame from
//! the guest is counted and dropped: the guest reaches nothing beyond this.
//! Nothing listens on a network port of the host.
//!
//! What the guest sends is untrusted: every frame is read with its lengths
//! checked against what was received, nothing is believed beyond that.
//!
//! The TCP side is the one measured in S33-N (selective acknowledgements,
//! one acknowledgement at once for every segment after a hole, the window
//! advertised in steps, going back to the first unacknowledged byte on a
//! timeout or three duplicate acknowledgements, probes of a zero window).

pub mod dhcp;
pub mod dial;
pub mod ports;

use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// At most this many connections at once.
const MAX_CONN: usize = 16;
/// Bytes read from the host side, not yet acknowledged by the guest.
const TOGUEST_CAP: usize = 4 << 20;
/// Our receive window: bytes from the guest not yet written to the host.
const TOHOST_CAP: usize = 4 << 20;
/// Bytes in flight towards the guest.
const MAX_INFLIGHT: u32 = 2 << 20;
const RTO_MIN_MS: u64 = 200;
const RTO_MAX_MS: u64 = 3200;
const SYN_TRIES: u32 = 8;
/// A connection with bytes outstanding and no acknowledgement for this long
/// is reset: the guest has stopped, hangs or is paused (an SSH client gives
/// up long before).
const GIVE_UP_MS: u64 = 60_000;
const OUR_SCALE: u32 = 7;
/// Segments from the guest kept while a hole before them is open.
const OOO_MAX: usize = 4096;
/// The window told to the guest goes in steps of this (see `adv_window`).
const WND_STEP: u32 = 256 << 10;

const F_FIN: u8 = 0x01;
const F_SYN: u8 = 0x02;
const F_RST: u8 = 0x04;
const F_PSH: u8 = 0x08;
const F_ACK: u8 = 0x10;

/// The addresses of the little network: the gateway (us), the guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub gateway: Ipv4Addr,
    pub guest: Ipv4Addr,
    pub gateway_mac: [u8; 6],
    pub port: u16,
    pub mtu: usize,
    /// Tell the guest that the gateway is its way out. Not when it has
    /// another card that reaches out: this one leads nowhere, and a guest
    /// with two ways out may take the wrong one (design 0029 §7).
    pub offer_route: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            gateway: Ipv4Addr::new(192, 168, 127, 1),
            guest: Ipv4Addr::new(192, 168, 127, 2),
            gateway_mac: [0x02, 0x33, 0, 0, 0, 1],
            port: 22,
            mtu: 1500,
            offer_route: true,
        }
    }
}

/// The MAC address the helper gives the guest's card.
pub const GUEST_MAC: &str = "02:33:00:00:00:02";

/// What the forwarder has seen, for `target.status` and for tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub frames_in: u64,
    pub frames_out: u64,
    pub arp_replies: u64,
    pub dhcp_offers: u64,
    pub dhcp_acks: u64,
    pub dhcp_naks: u64,
    /// The guest has been given its address (a DHCP acknowledgement went
    /// out).
    pub address_given: bool,
    pub drop_short: u64,
    /// Frames to anything but the gateway (and not DHCP), IPv6 and other
    /// kinds of frame included.
    pub drop_outbound: u64,
    /// Frames to the gateway that belong to no connection (address
    /// resolution and DHCP aside).
    pub drop_to_gateway: u64,
    pub out_of_order: u64,
    pub rto_retransmits: u64,
    pub fast_retransmits: u64,
    pub zero_window_probes: u64,
    pub conns_opened: u64,
    pub conns_closed: u64,
    pub conns_reset: u64,
    pub conns_failed: u64,
    pub bytes_to_guest: u64,
    pub bytes_to_host: u64,
    /// Data segments lost on purpose (testing only).
    pub test_dropped: u64,
    pub test_dropped_in: u64,
}

/// What became of a frame for the guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    Sent,
    /// Not now (no buffer space): the frame is lost, as on a wire, and TCP
    /// sends it again.
    Busy,
    /// Nobody is at the other end any more: the machine has gone.
    Gone,
}

/// Where frames for the guest go.
pub trait FrameOut: Send {
    fn send(&mut self, frame: &[u8]) -> Sent;
}

/// What the card's datagram socket says when the other end is no longer
/// there: a send fails, or a read gets the error the kernel kept for it.
/// The read error is what macOS reports. On Linux a connected datagram
/// socket whose other end is gone gives its reader no signal at all (poll
/// returns nothing, recv is EAGAIN; only a send fails, with ECONNREFUSED),
/// and the loop ends by its stop flag.
fn peer_gone(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::ECONNREFUSED | libc::ENOTCONN | libc::EPIPE | libc::ECONNRESET)
    )
}

impl FrameOut for UnixDatagram {
    fn send(&mut self, frame: &[u8]) -> Sent {
        match UnixDatagram::send(self, frame) {
            Ok(_) => Sent::Sent,
            Err(error) if peer_gone(&error) => Sent::Gone,
            Err(_) => Sent::Busy,
        }
    }
}

/// Frames written to a descriptor one `write` each: a tap device (the
/// tests against a real network stack).
pub struct DeviceOut(pub std::os::fd::OwnedFd);

impl FrameOut for DeviceOut {
    fn send(&mut self, frame: &[u8]) -> Sent {
        // SAFETY: a valid descriptor and a buffer of `frame.len()` bytes.
        let written =
            unsafe { libc::write(self.0.as_raw_fd(), frame.as_ptr().cast(), frame.len()) };
        if written == frame.len() as isize {
            Sent::Sent
        } else {
            Sent::Busy
        }
    }
}

/// Frames that go nowhere (a diagnosis: a card whose other end never says
/// anything).
pub struct Mute;

impl FrameOut for Mute {
    fn send(&mut self, _frame: &[u8]) -> Sent {
        Sent::Sent
    }
}

/// One line about a frame, for a trace: what kind it is, from where to
/// where; DHCP with its message type and whether a boot firmware sent it.
pub fn describe(frame: &[u8]) -> String {
    if frame.len() < 14 {
        return format!("short {}", frame.len());
    }
    let kind = be16(frame, 12);
    match kind {
        0x0806 if frame.len() >= 42 => {
            let arp = &frame[14..];
            format!(
                "arp op={} {} -> {}",
                be16(arp, 6),
                ip_at(arp, 14),
                ip_at(arp, 24)
            )
        }
        0x0800 if frame.len() >= 34 => {
            let ip = &frame[14..];
            let ihl = usize::from(ip[0] & 15) * 4;
            let (src, dst, protocol) = (ip_at(ip, 12), ip_at(ip, 16), ip[9]);
            let rest = ip.get(ihl..).unwrap_or(&[]);
            match protocol {
                17 if rest.len() >= 8 => {
                    let (sport, dport) = (be16(rest, 0), be16(rest, 2));
                    let mut text = format!("udp {src}:{sport} -> {dst}:{dport}");
                    if (sport == 68 && dport == 67) || (sport == 67 && dport == 68) {
                        let bootp = &rest[8..];
                        let mut at = 240;
                        while at + 1 < bootp.len() && bootp[at] != 255 {
                            if bootp[at] == 0 {
                                at += 1;
                                continue;
                            }
                            let len = usize::from(bootp[at + 1]);
                            let value = bootp.get(at + 2..at + 2 + len).unwrap_or(&[]);
                            match bootp[at] {
                                53 if len == 1 => text.push_str(&format!(" dhcp={}", value[0])),
                                60 => text.push_str(&format!(
                                    " class={}",
                                    String::from_utf8_lossy(value)
                                        .chars()
                                        .take(24)
                                        .collect::<String>()
                                )),
                                _ => {}
                            }
                            at += 2 + len;
                        }
                    }
                    text
                }
                6 if rest.len() >= 14 => format!(
                    "tcp {src}:{} -> {dst}:{} flags={:02x} len={}",
                    be16(rest, 0),
                    be16(rest, 2),
                    rest[13],
                    frame.len()
                ),
                other => format!("ip proto={other} {src} -> {dst}"),
            }
        }
        0x86dd => format!("ipv6 len={}", frame.len()),
        other => format!("ethertype={other:04x} len={}", frame.len()),
    }
}

fn set_nonblocking(fd: std::os::fd::RawFd) -> io::Result<()> {
    // SAFETY: plain descriptor flag calls on a descriptor the caller owns.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// A queue of bytes with room for `cap`.
struct ByteQueue {
    buf: Vec<u8>,
    head: usize,
    len: usize,
}

impl ByteQueue {
    fn new(cap: usize) -> Self {
        Self {
            buf: vec![0; cap],
            head: 0,
            len: 0,
        }
    }

    fn room(&self) -> usize {
        self.buf.len() - self.len
    }

    /// Contiguous space for `want` bytes at the end.
    fn tail(&mut self, want: usize) -> &mut [u8] {
        if self.head + self.len + want > self.buf.len() {
            self.buf.copy_within(self.head..self.head + self.len, 0);
            self.head = 0;
        }
        let start = self.head + self.len;
        &mut self.buf[start..start + want]
    }

    fn grow(&mut self, n: usize) {
        self.len += n;
    }

    fn push(&mut self, data: &[u8]) {
        self.tail(data.len()).copy_from_slice(data);
        self.len += data.len();
    }

    fn at(&self, offset: usize, len: usize) -> &[u8] {
        &self.buf[self.head + offset..self.head + offset + len]
    }

    fn drop_front(&mut self, n: usize) {
        if n >= self.len {
            self.head = 0;
            self.len = 0;
        } else {
            self.head += n;
            self.len -= n;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    SynSent,
    Established,
}

struct Segment {
    seq: u32,
    data: Vec<u8>,
}

struct Conn {
    state: State,
    host: UnixStream,
    /// The guest's port.
    port: u16,
    /// Asked for by the runtime (a port forward), not accepted on the
    /// socket file.
    dialed: bool,
    lport: u16,
    iss: u32,
    snd_una: u32,
    snd_nxt: u32,
    /// The highest sequence number sent so far: `snd_nxt` goes back to
    /// `snd_una` to send again, acknowledgements up to this still count.
    snd_max: u32,
    rcv_nxt: u32,
    peer_wnd: u32,
    peer_scale: u32,
    wscale_ok: bool,
    mss: usize,
    toguest: ByteQueue,
    tohost: ByteQueue,
    host_eof: bool,
    host_wr_shut: bool,
    peer_fin: bool,
    fin_acked: bool,
    need_ack: bool,
    dupacks: u32,
    last_adv: u32,
    last_progress: u64,
    /// When the guest last acknowledged anything (new data or not): for
    /// giving the connection up.
    last_ack_seen: u64,
    syn_at: u64,
    rto: u64,
    syn_tries: u32,
    /// Sorted by sequence number.
    ooo: Vec<Segment>,
    /// Bytes held in `ooo`, kept within the receive window.
    ooo_bytes: usize,
    sack_ok: bool,
    last_ooo_seq: u32,
    ooo_fin: Option<u32>,
}

fn seq_lt(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

fn seq_le(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) <= 0
}

fn sum16(data: &[u8], mut sum: u32) -> u32 {
    let (pairs, rest) = data.as_chunks::<2>();
    for pair in pairs {
        sum += u32::from(pair[0]) << 8 | u32::from(pair[1]);
    }
    if let [last] = rest {
        sum += u32::from(*last) << 8;
    }
    sum
}

fn fold(mut sum: u32) -> u16 {
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn be16(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn be32(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

fn ip_at(data: &[u8], at: usize) -> Ipv4Addr {
    Ipv4Addr::new(data[at], data[at + 1], data[at + 2], data[at + 3])
}

/// A source of numbers that only need to be hard to guess for the guest
/// (initial sequence numbers).
fn random_u32() -> u32 {
    let mut bytes = [0u8; 4];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .is_err()
    {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.subsec_nanos())
            .unwrap_or(0);
        return nanos.wrapping_mul(2_654_435_761);
    }
    u32::from_ne_bytes(bytes)
}

/// The forwarder's state: the guest, the connections, the counters. It
/// does no input of its own; the loop in [`run`] feeds it.
pub struct Stack {
    config: Config,
    out: Box<dyn FrameOut>,
    stats: Arc<Mutex<Stats>>,
    guest_mac: Option<[u8; 6]>,
    ip_id: u16,
    conns: Vec<Option<Conn>>,
    next_lport: u16,
    blocked: bool,
    gone: bool,
    /// A connection whose guest acknowledges nothing for this long is given
    /// up (the machine stopped or hangs).
    give_up_ms: u64,
    started: Instant,
    /// Per mille of data segments lost on purpose (testing only).
    test_drop: u32,
    test_drop_in: u32,
    /// A line for every frame each way, with the milliseconds since the
    /// start (a diagnosis).
    trace: Option<Box<dyn Write + Send>>,
    /// Looks at single ports ([`ports`]): asked for, and under way.
    ports: ports::Ports,
    asks: std::sync::mpsc::Receiver<ports::Ask>,
    looks: Vec<ports::Look>,
    /// Frames that came from the guest's own address.
    heard: u64,
}

impl Stack {
    pub fn new(config: Config, out: Box<dyn FrameOut>, stats: Arc<Mutex<Stats>>) -> Self {
        let mut conns = Vec::with_capacity(MAX_CONN);
        conns.resize_with(MAX_CONN, || None);
        let (ports, asks) = ports::channel();
        Self {
            config,
            out,
            stats,
            guest_mac: None,
            ip_id: 1,
            conns,
            next_lport: 40000,
            blocked: false,
            gone: false,
            give_up_ms: GIVE_UP_MS,
            started: Instant::now(),
            test_drop: 0,
            test_drop_in: 0,
            trace: None,
            ports,
            asks,
            looks: Vec::new(),
            heard: 0,
        }
    }

    fn take_lport(&mut self) -> u16 {
        let lport = self.next_lport;
        self.next_lport = if lport >= 60000 { 40000 } else { lport + 1 };
        lport
    }

    /// Write a line for every frame each way to `trace` (a diagnosis).
    pub fn tracing(mut self, trace: Box<dyn Write + Send>) -> Self {
        self.trace = Some(trace);
        self
    }

    fn note(&mut self, way: &str, frame: &[u8], sent: Option<Sent>) {
        if self.trace.is_none() {
            return;
        }
        let line = format!(
            "{} {way} {}{}\n",
            self.now(),
            describe(frame),
            match sent {
                Some(Sent::Busy) => " (busy)",
                Some(Sent::Gone) => " (gone)",
                _ => "",
            }
        );
        if let Some(trace) = self.trace.as_mut() {
            let _ = trace.write_all(line.as_bytes());
            let _ = trace.flush();
        }
    }

    /// Give a connection up after `ms` without progress (tests).
    pub fn giving_up_after(mut self, ms: u64) -> Self {
        self.give_up_ms = ms;
        self
    }

    /// Lose this share (per mille) of the data segments each way (tests).
    pub fn losing(mut self, out_permille: u32, in_permille: u32) -> Self {
        self.test_drop = out_permille;
        self.test_drop_in = in_permille;
        self
    }

    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn count(&self, change: impl FnOnce(&mut Stats)) {
        change(
            &mut self
                .stats
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
    }

    fn send_frame(&mut self, frame: &mut Vec<u8>) -> bool {
        if frame.len() < 60 {
            frame.resize(60, 0);
        }
        let sent = self.out.send(frame);
        self.note("out", frame, Some(sent));
        match sent {
            Sent::Sent => {
                self.count(|stats| stats.frames_out += 1);
                true
            }
            Sent::Busy => {
                self.blocked = true;
                false
            }
            Sent::Gone => {
                self.gone = true;
                false
            }
        }
    }

    /// Whether the other end of the card has gone (the machine stopped):
    /// nothing will be carried any more.
    pub fn gone(&self) -> bool {
        self.gone
    }

    fn eth(&self, dst: &[u8; 6], kind: u16) -> Vec<u8> {
        let mut frame = Vec::with_capacity(1600);
        frame.extend_from_slice(dst);
        frame.extend_from_slice(&self.config.gateway_mac);
        frame.extend_from_slice(&kind.to_be_bytes());
        frame
    }

    fn send_arp(&mut self, op: u16, target_mac: Option<[u8; 6]>, target_ip: Ipv4Addr) {
        let dst = if op == 1 {
            [0xff; 6]
        } else {
            target_mac.unwrap_or([0xff; 6])
        };
        let mut frame = self.eth(&dst, 0x0806);
        frame.extend_from_slice(&[0, 1, 0x08, 0, 6, 4]);
        frame.extend_from_slice(&op.to_be_bytes());
        frame.extend_from_slice(&self.config.gateway_mac);
        frame.extend_from_slice(&self.config.gateway.octets());
        frame.extend_from_slice(&if op == 1 {
            [0; 6]
        } else {
            target_mac.unwrap_or([0; 6])
        });
        frame.extend_from_slice(&target_ip.octets());
        self.send_frame(&mut frame);
    }

    fn ip_header(&mut self, frame: &mut Vec<u8>, protocol: u8, dst: Ipv4Addr, payload_len: usize) {
        let total = 20 + payload_len;
        let start = frame.len();
        frame.extend_from_slice(&[0x45, 0]);
        frame.extend_from_slice(&(total as u16).to_be_bytes());
        frame.extend_from_slice(&self.ip_id.to_be_bytes());
        self.ip_id = self.ip_id.wrapping_add(1);
        frame.extend_from_slice(&[0x40, 0, 64, protocol, 0, 0]);
        frame.extend_from_slice(&self.config.gateway.octets());
        frame.extend_from_slice(&dst.octets());
        let checksum = fold(sum16(&frame[start..start + 20], 0));
        frame[start + 10..start + 12].copy_from_slice(&checksum.to_be_bytes());
    }

    // ---- DHCP ----------------------------------------------------------

    fn dhcp_in(&mut self, payload: &[u8]) {
        let Some(message) = dhcp::parse(payload) else {
            self.count(|stats| stats.drop_to_gateway += 1);
            return;
        };
        let Some(kind) = dhcp::decide(&message, self.config.guest) else {
            return;
        };
        let mut bootp = dhcp::answer(&message, kind, self.config.guest, self.config.gateway);
        if !self.config.offer_route {
            dhcp::without_route(&mut bootp);
        }
        let udp_len = 8 + bootp.len();
        let broadcast = kind == dhcp::Answer::Nak || message.flags[0] & 0x80 != 0;
        let (mac, ip) = if broadcast {
            ([0xff; 6], Ipv4Addr::BROADCAST)
        } else {
            (message.chaddr, self.config.guest)
        };
        let mut frame = self.eth(&mac, 0x0800);
        let ip_start = frame.len();
        self.ip_header(&mut frame, 17, ip, udp_len);
        let udp_start = frame.len();
        frame.extend_from_slice(&67u16.to_be_bytes());
        frame.extend_from_slice(&68u16.to_be_bytes());
        frame.extend_from_slice(&(udp_len as u16).to_be_bytes());
        frame.extend_from_slice(&[0, 0]);
        frame.extend_from_slice(&bootp);
        let mut sum = sum16(&frame[ip_start + 12..ip_start + 20], 0);
        sum += 17 + udp_len as u32;
        sum = sum16(&frame[udp_start..], sum);
        let checksum = match fold(sum) {
            0 => 0xffff,
            other => other,
        };
        frame[udp_start + 6..udp_start + 8].copy_from_slice(&checksum.to_be_bytes());
        if self.send_frame(&mut frame) {
            match kind {
                dhcp::Answer::Offer => self.count(|stats| stats.dhcp_offers += 1),
                dhcp::Answer::Ack => {
                    self.guest_mac = Some(message.chaddr);
                    self.count(|stats| {
                        stats.dhcp_acks += 1;
                        stats.address_given = true;
                    });
                }
                dhcp::Answer::Nak => self.count(|stats| stats.dhcp_naks += 1),
            }
        }
    }

    // ---- TCP towards the guest -------------------------------------------

    fn rcv_window(conn: &Conn) -> u32 {
        (TOHOST_CAP - conn.tohost.len) as u32
    }

    /// The window told to the guest: the free space rounded down to a step,
    /// so that it stays the same from one acknowledgement to the next (a
    /// guest counts repeated acknowledgements as loss only when the window
    /// in them does not change).
    fn adv_window(conn: &Conn) -> u32 {
        Self::rcv_window(conn) & !(WND_STEP - 1)
    }

    /// Up to four ranges of what is held beyond the hole, the one with the
    /// segment received last first (RFC 2018).
    fn sack_blocks(conn: &Conn) -> Vec<(u32, u32)> {
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for segment in &conn.ooo {
            let (start, end) = (
                segment.seq,
                segment.seq.wrapping_add(segment.data.len() as u32),
            );
            match ranges.last_mut() {
                Some(last) if seq_le(start, last.1) => {
                    if seq_lt(last.1, end) {
                        last.1 = end;
                    }
                }
                _ => ranges.push((start, end)),
            }
            if ranges.len() >= 64 {
                break;
            }
        }
        if ranges.is_empty() {
            return ranges;
        }
        let first = ranges
            .iter()
            .position(|(start, end)| {
                seq_le(*start, conn.last_ooo_seq) && seq_lt(conn.last_ooo_seq, *end)
            })
            .unwrap_or(0);
        let mut blocks = vec![ranges[first]];
        blocks.extend(
            ranges
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != first)
                .map(|(_, range)| *range)
                .take(3),
        );
        blocks
    }

    fn should_lose(permille: u32) -> bool {
        permille > 0 && random_u32() % 1000 < permille
    }

    /// Send one segment of connection `index`; `false` when it did not go.
    fn send_seg(
        &mut self,
        index: usize,
        flags: u8,
        seq: u32,
        data_from: Option<(usize, usize)>,
    ) -> bool {
        let Some(guest_mac) = self.guest_mac else {
            return false;
        };
        let Some(conn) = self.conns[index].as_mut() else {
            return false;
        };
        let syn = flags & F_SYN != 0;
        let sack = if !syn && flags & F_ACK != 0 && conn.sack_ok {
            Self::sack_blocks(conn)
        } else {
            Vec::new()
        };
        let header_len = if syn {
            32
        } else if sack.is_empty() {
            20
        } else {
            24 + 8 * sack.len()
        };
        let data: Vec<u8> = match data_from {
            Some((offset, len)) => conn.toguest.at(offset, len).to_vec(),
            None => Vec::new(),
        };
        let ack = if flags & F_ACK != 0 { conn.rcv_nxt } else { 0 };
        let adv = if syn {
            Self::rcv_window(conn)
        } else {
            Self::adv_window(conn)
        };
        let field = if syn {
            adv.min(65535)
        } else if conn.wscale_ok {
            (adv >> OUR_SCALE).min(65535)
        } else {
            adv.min(65535)
        };
        conn.last_adv = if conn.wscale_ok && !syn {
            field << OUR_SCALE
        } else {
            field
        };
        let lport = conn.lport;
        let mss = (self.config.mtu - 40) as u16;
        let port = conn.port;
        let guest = self.config.guest;

        let tcp_len = header_len + data.len();
        let mut frame = self.eth(&guest_mac, 0x0800);
        let ip_start = frame.len();
        self.ip_header(&mut frame, 6, guest, tcp_len);
        let tcp_start = frame.len();
        frame.extend_from_slice(&lport.to_be_bytes());
        frame.extend_from_slice(&port.to_be_bytes());
        frame.extend_from_slice(&seq.to_be_bytes());
        frame.extend_from_slice(&ack.to_be_bytes());
        frame.push(((header_len / 4) << 4) as u8);
        frame.push(flags);
        frame.extend_from_slice(&(field as u16).to_be_bytes());
        frame.extend_from_slice(&[0, 0, 0, 0]);
        if syn {
            frame.extend_from_slice(&[2, 4]);
            frame.extend_from_slice(&mss.to_be_bytes());
            frame.extend_from_slice(&[1, 1, 4, 2, 1, 3, 3, OUR_SCALE as u8]);
        } else if !sack.is_empty() {
            frame.extend_from_slice(&[1, 1, 5, (2 + 8 * sack.len()) as u8]);
            for (start, end) in &sack {
                frame.extend_from_slice(&start.to_be_bytes());
                frame.extend_from_slice(&end.to_be_bytes());
            }
        }
        frame.extend_from_slice(&data);
        let mut sum = sum16(&frame[ip_start + 12..ip_start + 20], 0);
        sum += 6 + tcp_len as u32;
        sum = sum16(&frame[tcp_start..], sum);
        let checksum = fold(sum);
        frame[tcp_start + 16..tcp_start + 18].copy_from_slice(&checksum.to_be_bytes());
        if !data.is_empty() && Self::should_lose(self.test_drop) {
            self.count(|stats| stats.test_dropped += 1);
            return true;
        }
        if !self.send_frame(&mut frame) {
            return false;
        }
        if flags & F_ACK != 0 {
            if let Some(conn) = self.conns[index].as_mut() {
                conn.need_ack = false;
            }
        }
        true
    }

    fn close(&mut self, index: usize) {
        if self.conns[index].take().is_some() {
            self.count(|stats| stats.conns_closed += 1);
        }
    }

    fn reset(&mut self, index: usize) {
        let established = self.conns[index]
            .as_ref()
            .is_some_and(|conn| conn.state == State::Established);
        if established {
            let seq = self.conns[index]
                .as_ref()
                .map(|conn| conn.snd_nxt)
                .unwrap_or(0);
            self.send_seg(index, F_RST | F_ACK, seq, None);
        }
        self.count(|stats| stats.conns_reset += 1);
        self.close(index);
    }

    /// A connection accepted on the socket file.
    pub fn open(&mut self, host: UnixStream) {
        self.open_to(host, self.config.port, false);
    }

    /// A connection the runtime asked for, to the guest's `port`. Beyond
    /// [`dial::DIALED_MAX`] at once it is closed again.
    pub fn open_dialed(&mut self, host: UnixStream, port: u16) {
        if self.dialed() >= dial::DIALED_MAX {
            self.count(|stats| stats.conns_failed += 1);
            return;
        }
        self.open_to(host, port, true);
    }

    /// How many of the connections the runtime asked for are open.
    fn dialed(&self) -> usize {
        self.conns
            .iter()
            .flatten()
            .filter(|conn| conn.dialed)
            .count()
    }

    fn open_to(&mut self, host: UnixStream, port: u16, dialed: bool) {
        let Some(index) = self.conns.iter().position(Option::is_none) else {
            self.count(|stats| stats.conns_failed += 1);
            return;
        };
        if host.set_nonblocking(true).is_err() {
            self.count(|stats| stats.conns_failed += 1);
            return;
        }
        let lport = self.take_lport();
        let iss = random_u32();
        let now = self.now();
        self.conns[index] = Some(Conn {
            state: State::SynSent,
            host,
            port,
            dialed,
            lport,
            iss,
            snd_una: iss,
            snd_nxt: iss.wrapping_add(1),
            snd_max: iss.wrapping_add(1),
            rcv_nxt: 0,
            peer_wnd: 0,
            peer_scale: 0,
            wscale_ok: false,
            mss: self.config.mtu - 40,
            toguest: ByteQueue::new(TOGUEST_CAP),
            tohost: ByteQueue::new(TOHOST_CAP),
            host_eof: false,
            host_wr_shut: false,
            peer_fin: false,
            fin_acked: false,
            need_ack: false,
            dupacks: 0,
            last_adv: 0,
            last_progress: now,
            last_ack_seen: now,
            syn_at: now,
            rto: RTO_MIN_MS,
            syn_tries: 1,
            ooo: Vec::new(),
            ooo_bytes: 0,
            sack_ok: false,
            last_ooo_seq: 0,
            ooo_fin: None,
        });
        self.count(|stats| stats.conns_opened += 1);
        if self.guest_mac.is_none() {
            self.send_arp(1, None, self.config.guest);
        }
        self.send_seg(index, F_SYN, iss, None);
    }

    /// Send what the window allows; a FIN once the host side has ended and
    /// all data is out.
    fn pump(&mut self, index: usize) {
        loop {
            let Some(conn) = self.conns[index].as_ref() else {
                return;
            };
            if conn.state != State::Established {
                return;
            }
            let inflight = conn.snd_nxt.wrapping_sub(conn.snd_una);
            if inflight as usize > conn.toguest.len {
                return; // the FIN is in flight
            }
            let avail = conn.toguest.len - inflight as usize;
            let window = conn.peer_wnd.min(MAX_INFLIGHT);
            let snd_nxt = conn.snd_nxt;
            if avail > 0 {
                if inflight >= window {
                    return;
                }
                let n = avail.min(conn.mss).min((window - inflight) as usize);
                if !self.send_seg(index, F_ACK | F_PSH, snd_nxt, Some((inflight as usize, n))) {
                    return;
                }
                let now = self.now();
                if let Some(conn) = self.conns[index].as_mut() {
                    if conn.snd_max == conn.snd_una {
                        conn.last_progress = now;
                    }
                    conn.snd_nxt = conn.snd_nxt.wrapping_add(n as u32);
                    if seq_lt(conn.snd_max, conn.snd_nxt) {
                        conn.snd_max = conn.snd_nxt;
                    }
                }
                continue;
            }
            if conn.host_eof
                && !conn.fin_acked
                && self.send_seg(index, F_ACK | F_FIN, snd_nxt, None)
            {
                let now = self.now();
                if let Some(conn) = self.conns[index].as_mut() {
                    if conn.snd_max == conn.snd_una {
                        conn.last_progress = now;
                    }
                    conn.snd_nxt = conn.snd_nxt.wrapping_add(1);
                    if seq_lt(conn.snd_max, conn.snd_nxt) {
                        conn.snd_max = conn.snd_nxt;
                    }
                }
            }
            return;
        }
    }

    fn host_write(&mut self, index: usize) {
        let mut written = 0u64;
        let mut failed = false;
        if let Some(conn) = self.conns[index].as_mut() {
            while conn.tohost.len > 0 {
                let len = conn.tohost.len;
                match conn.host.write(conn.tohost.at(0, len)) {
                    Ok(0) => break,
                    Ok(n) => {
                        conn.tohost.drop_front(n);
                        written += n as u64;
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
        }
        if written > 0 {
            self.count(|stats| stats.bytes_to_host += written);
        }
        if failed {
            self.reset(index);
            return;
        }
        let Some(conn) = self.conns[index].as_ref() else {
            return;
        };
        // Tell the guest the window opened again, before it has to probe.
        if conn.state == State::Established && Self::adv_window(conn) > conn.last_adv {
            let seq = conn.snd_nxt;
            self.send_seg(index, F_ACK, seq, None);
        }
        self.shut_host_when_done(index);
    }

    fn shut_host_when_done(&mut self, index: usize) {
        if let Some(conn) = self.conns[index].as_mut() {
            if conn.peer_fin && conn.tohost.len == 0 && !conn.host_wr_shut {
                let _ = conn.host.shutdown(std::net::Shutdown::Write);
                conn.host_wr_shut = true;
            }
        }
    }

    fn host_read(&mut self, index: usize) {
        let mut read_total = 0u64;
        if let Some(conn) = self.conns[index].as_mut() {
            while !conn.host_eof && conn.toguest.room() > 0 {
                let want = conn.toguest.room().min(256 << 10);
                let (host, toguest) = (&mut conn.host, &mut conn.toguest);
                match host.read(toguest.tail(want)) {
                    Ok(0) => conn.host_eof = true,
                    Ok(n) => {
                        conn.toguest.grow(n);
                        read_total += n as u64;
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => conn.host_eof = true,
                }
            }
        }
        if read_total > 0 {
            self.count(|stats| stats.bytes_to_guest += read_total);
        }
        self.pump(index);
    }

    fn maybe_done(&mut self, index: usize) {
        let done = self.conns[index].as_ref().is_some_and(|conn| {
            conn.state == State::Established
                && conn.fin_acked
                && conn.peer_fin
                && conn.tohost.len == 0
        });
        if done {
            self.close(index);
        }
    }

    // ---- frames from the guest -----------------------------------------

    /// One frame from the guest.
    pub fn frame_in(&mut self, frame: &[u8]) {
        self.note("in", frame, None);
        self.count(|stats| stats.frames_in += 1);
        if frame.len() < 14 {
            self.count(|stats| stats.drop_short += 1);
            return;
        }
        match be16(frame, 12) {
            0x0806 => self.arp_in(frame),
            0x0800 => self.ipv4_in(frame),
            _ => self.count(|stats| stats.drop_outbound += 1),
        }
    }

    fn arp_in(&mut self, frame: &[u8]) {
        if frame.len() < 42 {
            self.count(|stats| stats.drop_short += 1);
            return;
        }
        let arp = &frame[14..];
        let op = be16(arp, 6);
        let sender_mac: [u8; 6] = arp[8..14].try_into().unwrap_or([0; 6]);
        let sender_ip = ip_at(arp, 14);
        let target_ip = ip_at(arp, 24);
        if sender_ip == self.config.guest {
            self.heard += 1;
            self.guest_mac = Some(sender_mac);
        }
        if op == 1 && target_ip == self.config.gateway {
            self.send_arp(2, Some(sender_mac), sender_ip);
            self.count(|stats| stats.arp_replies += 1);
        }
    }

    fn ipv4_in(&mut self, frame: &[u8]) {
        let ip = &frame[14..];
        if ip.len() < 20 || ip[0] >> 4 != 4 {
            self.count(|stats| stats.drop_short += 1);
            return;
        }
        let ihl = usize::from(ip[0] & 15) * 4;
        let total = usize::from(be16(ip, 2));
        if ihl < 20 || total < ihl || total > ip.len() {
            self.count(|stats| stats.drop_short += 1);
            return;
        }
        let ip = &ip[..total];
        let protocol = ip[9];
        let src = ip_at(ip, 12);
        let dst = ip_at(ip, 16);
        // DHCP from the guest: to everyone, before it has an address.
        if protocol == 17 && total >= ihl + 8 {
            let udp = &ip[ihl..];
            let (sport, dport) = (be16(udp, 0), be16(udp, 2));
            let udp_len = usize::from(be16(udp, 4));
            if sport == 68
                && dport == 67
                && (dst == Ipv4Addr::BROADCAST || dst == self.config.gateway)
                && udp_len >= 8
                && udp_len <= udp.len()
            {
                self.dhcp_in(&udp[8..udp_len]);
                return;
            }
        }
        if dst != self.config.gateway {
            self.count(|stats| stats.drop_outbound += 1);
            return;
        }
        if src == self.config.guest {
            self.heard += 1;
        }
        if protocol == 1 && src == self.config.guest && self.refuses_a_look(&ip[ihl..]) {
            return;
        }
        if protocol == 6 && src == self.config.guest {
            if self.guest_mac.is_none() {
                self.guest_mac = frame[6..12].try_into().ok();
            }
            self.tcp_in(&ip[ihl..]);
            return;
        }
        self.count(|stats| stats.drop_to_gateway += 1);
    }

    fn tcp_in(&mut self, tcp: &[u8]) {
        if tcp.len() < 20 {
            self.count(|stats| stats.drop_short += 1);
            return;
        }
        let sport = be16(tcp, 0);
        let dport = be16(tcp, 2);
        let seq = be32(tcp, 4);
        let ack = be32(tcp, 8);
        let header_len = usize::from(tcp[12] >> 4) * 4;
        let flags = tcp[13];
        let window = u32::from(be16(tcp, 14));
        if header_len < 20 || header_len > tcp.len() {
            self.count(|stats| stats.drop_short += 1);
            return;
        }
        if self.answers_a_look(tcp) {
            return;
        }
        let payload = &tcp[header_len..];
        if !payload.is_empty() && Self::should_lose(self.test_drop_in) {
            self.count(|stats| stats.test_dropped_in += 1);
            return;
        }
        let index = self.conns.iter().position(|conn| {
            conn.as_ref()
                .is_some_and(|conn| conn.lport == dport && conn.port == sport)
        });
        let Some(index) = index else {
            self.count(|stats| stats.drop_to_gateway += 1);
            return;
        };
        if flags & F_RST != 0 {
            self.count(|stats| stats.conns_reset += 1);
            self.close(index);
            return;
        }
        let now = self.now();
        let conn = self.conns[index].as_mut().expect("found above");
        if conn.state == State::SynSent {
            if flags & (F_SYN | F_ACK) != F_SYN | F_ACK || ack != conn.iss.wrapping_add(1) {
                return;
            }
            conn.rcv_nxt = seq.wrapping_add(1);
            conn.snd_una = ack;
            let mut at = 20;
            while at < header_len {
                match tcp[at] {
                    0 => break,
                    1 => {
                        at += 1;
                        continue;
                    }
                    _ => {}
                }
                let Some(&len) = tcp.get(at + 1) else { break };
                let len = usize::from(len);
                if len < 2 || at + len > header_len {
                    break;
                }
                match (tcp[at], len) {
                    (2, 4) => conn.mss = conn.mss.min(usize::from(be16(tcp, at + 2)).max(64)),
                    (4, 2) => conn.sack_ok = true,
                    (3, 3) => {
                        conn.wscale_ok = true;
                        conn.peer_scale = u32::from(tcp[at + 2]).min(14);
                    }
                    _ => {}
                }
                at += len;
            }
            conn.peer_wnd = window;
            conn.last_ack_seen = now;
            conn.state = State::Established;
            conn.rto = RTO_MIN_MS;
            conn.need_ack = true;
            return;
        }
        if flags & F_SYN != 0 {
            conn.need_ack = true; // a repeated SYN-ACK: our ACK was lost
            return;
        }
        let old_window = conn.peer_wnd;
        let mut fast_retransmit = false;
        if flags & F_ACK != 0 {
            conn.last_ack_seen = now;
            let delta = ack.wrapping_sub(conn.snd_una);
            if seq_lt(conn.snd_una, ack) && seq_le(ack, conn.snd_max) {
                if delta as usize > conn.toguest.len {
                    conn.fin_acked = true;
                    let all = conn.toguest.len;
                    conn.toguest.drop_front(all);
                } else {
                    conn.toguest.drop_front(delta as usize);
                }
                conn.snd_una = ack;
                if seq_lt(conn.snd_nxt, ack) {
                    conn.snd_nxt = ack; // sent again from below what had arrived
                }
                conn.dupacks = 0;
                conn.rto = RTO_MIN_MS;
                conn.last_progress = now;
            }
            conn.peer_wnd = window << conn.peer_scale;
            if delta == 0
                && payload.is_empty()
                && flags & F_FIN == 0
                && conn.snd_max != conn.snd_una
                && conn.peer_wnd == old_window
            {
                conn.dupacks += 1;
                if conn.dupacks == 3 {
                    // Go back and send again from the first unacknowledged byte.
                    conn.snd_nxt = conn.snd_una;
                    fast_retransmit = true;
                }
            }
        }
        let end = seq.wrapping_add(payload.len() as u32);
        let mut dup_ack = false;
        if !payload.is_empty() {
            if seq_le(seq, conn.rcv_nxt) && seq_lt(conn.rcv_nxt, end) {
                // In order, or a retransmission reaching past what we have.
                let skip = conn.rcv_nxt.wrapping_sub(seq) as usize;
                Self::deliver(conn, &payload[skip..]);
                Self::drain_ooo(conn);
            } else if seq_lt(conn.rcv_nxt, seq) {
                Self::keep_ooo(conn, seq, payload);
                dup_ack = true;
            }
            conn.need_ack = true;
        }
        if flags & F_FIN != 0 {
            if end == conn.rcv_nxt && !conn.peer_fin {
                conn.rcv_nxt = conn.rcv_nxt.wrapping_add(1);
                conn.peer_fin = true;
            } else if seq_lt(conn.rcv_nxt, end) {
                // The end, after a hole; taken when the hole is filled.
                conn.ooo_fin = Some(end);
            }
            conn.need_ack = true;
        }
        if fast_retransmit {
            self.count(|stats| stats.fast_retransmits += 1);
        }
        if dup_ack {
            // One acknowledgement for every segment after a hole, at once
            // and not merged: three in a row make the guest send the
            // missing one again.
            self.count(|stats| stats.out_of_order += 1);
            let seq = self.conns[index]
                .as_ref()
                .map(|conn| conn.snd_nxt)
                .unwrap_or(0);
            self.send_seg(index, F_ACK, seq, None);
        }
    }

    fn deliver(conn: &mut Conn, data: &[u8]) {
        let n = data.len().min(conn.tohost.room());
        conn.tohost.push(&data[..n]);
        conn.rcv_nxt = conn.rcv_nxt.wrapping_add(n as u32);
    }

    fn keep_ooo(conn: &mut Conn, seq: u32, data: &[u8]) {
        conn.last_ooo_seq = seq;
        let end = seq.wrapping_add(data.len() as u32);
        if end.wrapping_sub(conn.rcv_nxt) > Self::rcv_window(conn) {
            return; // beyond our window
        }
        let mut at = conn.ooo.len();
        while at > 0 && seq_lt(seq, conn.ooo[at - 1].seq) {
            at -= 1;
        }
        if at > 0 {
            let before = &conn.ooo[at - 1];
            let before_end = before.seq.wrapping_add(before.data.len() as u32);
            if before.seq == seq && before.data.len() >= data.len() {
                return; // have it
            }
            if seq_le(end, before_end) {
                return; // inside one we have
            }
        }
        if conn.ooo.len() == OOO_MAX || conn.ooo_bytes + data.len() > TOHOST_CAP {
            return;
        }
        conn.ooo_bytes += data.len();
        conn.ooo.insert(
            at,
            Segment {
                seq,
                data: data.to_vec(),
            },
        );
    }

    /// Take whatever kept segments now follow on.
    fn drain_ooo(conn: &mut Conn) {
        let mut taken = 0;
        while taken < conn.ooo.len() && seq_le(conn.ooo[taken].seq, conn.rcv_nxt) {
            let (seq, len) = (conn.ooo[taken].seq, conn.ooo[taken].data.len());
            let end = seq.wrapping_add(len as u32);
            if seq_lt(conn.rcv_nxt, end) {
                let skip = conn.rcv_nxt.wrapping_sub(seq) as usize;
                let data = conn.ooo[taken].data[skip..].to_vec();
                Self::deliver(conn, &data);
            }
            conn.ooo_bytes -= len;
            taken += 1;
        }
        conn.ooo.drain(..taken);
        if conn.ooo_fin == Some(conn.rcv_nxt) && !conn.peer_fin {
            conn.rcv_nxt = conn.rcv_nxt.wrapping_add(1);
            conn.peer_fin = true;
        }
    }

    // ---- timers --------------------------------------------------------

    fn timers(&mut self) {
        let now = self.now();
        for index in 0..MAX_CONN {
            let Some(conn) = self.conns[index].as_mut() else {
                continue;
            };
            if conn.state == State::SynSent && now - conn.syn_at >= 1000 {
                if conn.syn_tries >= SYN_TRIES {
                    self.count(|stats| stats.conns_failed += 1);
                    self.close(index);
                    continue;
                }
                conn.syn_tries += 1;
                conn.syn_at = now;
                let iss = conn.iss;
                if self.guest_mac.is_none() {
                    self.send_arp(1, None, self.config.guest);
                }
                self.send_seg(index, F_SYN, iss, None);
                continue;
            }
            if conn.state != State::Established {
                continue;
            }
            let outstanding = conn.snd_max.wrapping_sub(conn.snd_una);
            let waiting = outstanding > 0 || (conn.peer_wnd == 0 && conn.toguest.len > 0);
            if waiting && now - conn.last_ack_seen >= self.give_up_ms {
                self.reset(index);
                continue;
            }
            if outstanding > 0 && now - conn.last_progress >= conn.rto {
                conn.snd_nxt = conn.snd_una;
                conn.last_progress = now;
                conn.rto = (conn.rto * 2).min(RTO_MAX_MS);
                self.count(|stats| stats.rto_retransmits += 1);
                self.pump(index);
            } else if outstanding == 0
                && conn.peer_wnd == 0
                && conn.toguest.len > 0
                && now - conn.last_progress >= conn.rto
            {
                // A zero window: one byte, so that the guest answers with
                // its window.
                conn.last_progress = now;
                let seq = conn.snd_nxt;
                if self.send_seg(index, F_ACK, seq, Some((0, 1))) {
                    if let Some(conn) = self.conns[index].as_mut() {
                        conn.snd_nxt = conn.snd_nxt.wrapping_add(1);
                        conn.snd_max = conn.snd_nxt;
                    }
                    self.count(|stats| stats.zero_window_probes += 1);
                }
            }
        }
    }

    /// One turn of work after the input of a round: write to the host
    /// sides, send what can be sent, acknowledge, close what is done, and
    /// the timers.
    pub fn turn(&mut self) {
        for index in 0..MAX_CONN {
            if self.conns[index].is_none() {
                continue;
            }
            if self.conns[index]
                .as_ref()
                .is_some_and(|conn| conn.tohost.len > 0)
            {
                self.host_write(index);
            }
            if self.conns[index].is_none() {
                continue;
            }
            self.shut_host_when_done(index);
            self.pump(index);
            let ack = self.conns[index]
                .as_ref()
                .filter(|conn| conn.need_ack && conn.state == State::Established)
                .map(|conn| conn.snd_nxt);
            if let Some(seq) = ack {
                self.send_seg(index, F_ACK, seq, None);
            }
            self.maybe_done(index);
        }
        self.look_at_ports();
        self.timers();
    }

    /// Ask who the guest is (once at the start: it may have its address
    /// already, from an earlier boot of the same disk).
    pub fn hello(&mut self) {
        if self.guest_mac.is_none() {
            self.send_arp(1, None, self.config.guest);
        }
    }

    /// The descriptors of the host sides to watch, with whether to wait
    /// for reading and for writing, and which connection each is.
    fn host_interest(&self) -> Vec<(i32, bool, bool, usize)> {
        self.conns
            .iter()
            .enumerate()
            .filter_map(|(index, conn)| {
                conn.as_ref().map(|conn| {
                    let read = conn.state == State::Established
                        && !conn.host_eof
                        && conn.toguest.room() > 0;
                    let write = conn.tohost.len > 0;
                    (conn.host.as_raw_fd(), read, write, index)
                })
            })
            .collect()
    }

    fn host_ready(&mut self, index: usize, readable: bool, writable: bool, hung_up: bool) {
        if writable {
            self.host_write(index);
        }
        let Some(conn) = self.conns[index].as_ref() else {
            return;
        };
        if readable || hung_up {
            if conn.state == State::Established && !conn.host_eof && conn.toguest.room() > 0 {
                self.host_read(index);
            } else if hung_up && conn.state == State::SynSent {
                self.count(|stats| stats.conns_failed += 1);
                self.close(index);
            }
        }
    }
}

/// Run the forwarder until `stop` is set: frames read from `frames` (one
/// frame a read: a datagram socket, or a tap device), connections from
/// `listener`. The stack sends its frames through what it was built with.
pub fn run(
    stack: Stack,
    frames: std::os::fd::BorrowedFd<'_>,
    listener: &UnixListener,
    stop: &AtomicBool,
) -> io::Result<()> {
    run_dialed(stack, frames, listener, None, stop)
}

/// [`run`], with the connections asked for through `dialed` as well.
pub fn run_dialed(
    mut stack: Stack,
    frames: std::os::fd::BorrowedFd<'_>,
    listener: &UnixListener,
    dialed: Option<&dial::Dialed>,
    stop: &AtomicBool,
) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;
    let frames = frames.as_raw_fd();
    set_nonblocking(frames)?;
    listener.set_nonblocking(true)?;
    stack.hello();
    let mut buffer = vec![0u8; 65600];
    while !stop.load(Ordering::Relaxed) && !stack.gone() {
        let hosts = stack.host_interest();
        let mut fds: Vec<libc::pollfd> = Vec::with_capacity(3 + hosts.len());
        fds.push(libc::pollfd {
            fd: frames,
            events: libc::POLLIN,
            revents: 0,
        });
        fds.push(libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        for (fd, read, write, _) in &hosts {
            let mut events = 0;
            if *read {
                events |= libc::POLLIN;
            }
            if *write {
                events |= libc::POLLOUT;
            }
            fds.push(libc::pollfd {
                fd: *fd,
                events,
                revents: 0,
            });
        }
        // Last, so that the places of the others are what they were.
        if let Some(dialed) = dialed {
            fds.push(libc::pollfd {
                fd: dialed.bell(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        let timeout = if std::mem::take(&mut stack.blocked) {
            1
        } else {
            20
        };
        // SAFETY: `fds` is a valid array of `fds.len()` pollfd structures
        // whose descriptors stay open for the call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        if ready > 0 {
            if fds[0].revents != 0 {
                for _ in 0..512 {
                    // SAFETY: a valid descriptor and a buffer of its length.
                    let n = unsafe { libc::read(frames, buffer.as_mut_ptr().cast(), buffer.len()) };
                    if n < 0 {
                        let error = io::Error::last_os_error();
                        if error.kind() == io::ErrorKind::Interrupted {
                            continue;
                        }
                        // On macOS the kernel reports a peer that has gone
                        // once here, as ECONNRESET. On Linux the reader gets
                        // no signal; there the loop ends by its stop flag.
                        if peer_gone(&error) {
                            stack.gone = true;
                        }
                        break;
                    }
                    if n == 0 {
                        // A zero-length datagram is a valid datagram, not the
                        // end of the card; on macOS the poll flags tell a gone
                        // peer apart.
                        break;
                    }
                    stack.frame_in(&buffer[..n as usize]);
                }
                if fds[0].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
                    // macOS reports a gone peer this way too. Linux gives the
                    // reader no event; there the loop ends by its stop flag.
                    stack.gone = true;
                }
            }
            if fds[1].revents != 0 {
                while let Ok((host, _)) = listener.accept() {
                    stack.open(host);
                }
            }
            for (k, (_, _, _, index)) in hosts.iter().enumerate() {
                let revents = fds[2 + k].revents;
                if revents == 0 {
                    continue;
                }
                stack.host_ready(
                    *index,
                    revents & libc::POLLIN != 0,
                    revents & libc::POLLOUT != 0,
                    revents & (libc::POLLHUP | libc::POLLERR) != 0,
                );
            }
            if let Some(dialed) = dialed.filter(|_| fds[2 + hosts.len()].revents != 0) {
                for (host, port) in dialed.take() {
                    stack.open_dialed(host, port);
                }
            }
        }
        stack.turn();
        if let Some(dialed) = dialed {
            dialed.carrying(stack.dialed());
        }
    }
    Ok(())
}

/// A pair of datagram sockets with the buffers the host's virtualization
/// wants (a receive buffer at least twice the send buffer, both holding
/// the largest frame).
pub fn frame_pair() -> io::Result<(UnixDatagram, UnixDatagram)> {
    let (ours, theirs) = UnixDatagram::pair()?;
    for socket in [&ours, &theirs] {
        for (option, size) in [(libc::SO_SNDBUF, 1i32 << 20), (libc::SO_RCVBUF, 4i32 << 20)] {
            // SAFETY: a valid socket, a valid pointer to an int and its size.
            let result = unsafe {
                libc::setsockopt(
                    socket.as_raw_fd(),
                    libc::SOL_SOCKET,
                    option,
                    (&size as *const i32).cast(),
                    std::mem::size_of::<i32>() as libc::socklen_t,
                )
            };
            if result != 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok((ours, theirs))
}

/// One peer target's forwarder, running on a thread of its own from the
/// time its machine is started until it is dropped: the socket file it
/// listens on is removed then, and the thread joined.
pub struct Forwarder {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    stats: Arc<Mutex<Stats>>,
    socket: std::path::PathBuf,
    ports: ports::Ports,
    dialer: dial::Dialer,
}

impl Forwarder {
    /// Listen on `socket` (made 0600; whatever was there is replaced) and
    /// forward each connection to the guest's `port`. The second half is
    /// the helper's end of the frame pair, for its network card.
    pub fn start(socket: &std::path::Path, port: u16) -> io::Result<(Self, std::os::fd::OwnedFd)> {
        let (ours, theirs) = frame_pair()?;
        let out = Box::new(ours.try_clone()?);
        let forwarder = Self::spawn(socket, port, std::os::fd::OwnedFd::from(ours), out, (0, 0))?;
        Ok((forwarder, std::os::fd::OwnedFd::from(theirs)))
    }

    /// The same with other addresses than a peer target's: the machine made
    /// from a workspace's checkpoint keeps the address and the gateway the
    /// workspace has (MC contract item 4). It is just as alone on its wire.
    pub fn start_as(
        socket: &std::path::Path,
        config: Config,
    ) -> io::Result<(Self, std::os::fd::OwnedFd)> {
        let (ours, theirs) = frame_pair()?;
        let out = Box::new(ours.try_clone()?);
        let forwarder = Self::spawn_as(
            socket,
            config,
            std::os::fd::OwnedFd::from(ours),
            out,
            (0, 0),
            None,
        )?;
        Ok((forwarder, std::os::fd::OwnedFd::from(theirs)))
    }

    /// [`start`](Self::start) for a guest that has another card, one that
    /// reaches out: this one does not call itself the way out.
    pub fn start_beside_a_way_out(
        socket: &std::path::Path,
        port: u16,
    ) -> io::Result<(Self, std::os::fd::OwnedFd)> {
        let (ours, theirs) = frame_pair()?;
        let out = Box::new(ours.try_clone()?);
        let config = Config {
            port,
            offer_route: false,
            ..Config::default()
        };
        let forwarder = Self::spawn_as(
            socket,
            config,
            std::os::fd::OwnedFd::from(ours),
            out,
            (0, 0),
            None,
        )?;
        Ok((forwarder, std::os::fd::OwnedFd::from(theirs)))
    }

    /// What asks this forwarder for connections to other ports of the guest
    /// (design 0029 §6). It outlives the forwarder and says when that ended.
    pub fn dialer(&self) -> dial::Dialer {
        self.dialer.clone()
    }

    /// The same, for a diagnosis: every frame each way written to `trace`,
    /// and with `mute` nothing sent to the guest at all.
    pub fn start_diagnosing(
        socket: &std::path::Path,
        port: u16,
        trace: Option<Box<dyn Write + Send>>,
        mute: bool,
    ) -> io::Result<(Self, std::os::fd::OwnedFd)> {
        let (ours, theirs) = frame_pair()?;
        let out: Box<dyn FrameOut> = if mute {
            Box::new(Mute)
        } else {
            Box::new(ours.try_clone()?)
        };
        let forwarder = Self::spawn_traced(
            socket,
            port,
            std::os::fd::OwnedFd::from(ours),
            out,
            (0, 0),
            trace,
        )?;
        Ok((forwarder, std::os::fd::OwnedFd::from(theirs)))
    }

    /// The same on a tap device's descriptor instead of a pair of sockets,
    /// losing `lose` per mille of the data segments each way (out, in): for
    /// the tests against a real network stack.
    pub fn start_on_device(
        socket: &std::path::Path,
        port: u16,
        device: std::os::fd::OwnedFd,
        lose: (u32, u32),
    ) -> io::Result<Self> {
        let out = Box::new(DeviceOut(device.try_clone()?));
        Self::spawn(socket, port, device, out, lose)
    }

    fn spawn(
        socket: &std::path::Path,
        port: u16,
        frames: std::os::fd::OwnedFd,
        out: Box<dyn FrameOut>,
        lose: (u32, u32),
    ) -> io::Result<Self> {
        Self::spawn_traced(socket, port, frames, out, lose, None)
    }

    fn spawn_traced(
        socket: &std::path::Path,
        port: u16,
        frames: std::os::fd::OwnedFd,
        out: Box<dyn FrameOut>,
        lose: (u32, u32),
        trace: Option<Box<dyn Write + Send>>,
    ) -> io::Result<Self> {
        let config = Config {
            port,
            ..Config::default()
        };
        Self::spawn_as(socket, config, frames, out, lose, trace)
    }

    fn spawn_as(
        socket: &std::path::Path,
        config: Config,
        frames: std::os::fd::OwnedFd,
        out: Box<dyn FrameOut>,
        lose: (u32, u32),
        trace: Option<Box<dyn Write + Send>>,
    ) -> io::Result<Self> {
        use std::os::fd::AsFd as _;
        use std::os::unix::fs::PermissionsExt;
        match std::fs::remove_file(socket) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let listener = UnixListener::bind(socket)?;
        let made = (|| {
            std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
            let stats = Arc::new(Mutex::new(Stats::default()));
            let mut stack = Stack::new(config, out, Arc::clone(&stats)).losing(lose.0, lose.1);
            if let Some(trace) = trace {
                stack = stack.tracing(trace);
            }
            let ports = stack.ports();
            let stop = Arc::new(AtomicBool::new(false));
            let (dialer, dialed) = dial::dialer()?;
            let thread = {
                let stop = Arc::clone(&stop);
                std::thread::Builder::new()
                    .name("sysemble-peer-net".to_string())
                    .spawn(move || {
                        let _ = run_dialed(stack, frames.as_fd(), &listener, Some(&dialed), &stop);
                    })?
            };
            Ok(Self {
                stop,
                thread: Some(thread),
                stats,
                socket: socket.to_path_buf(),
                ports,
                dialer,
            })
        })();
        if made.is_err() {
            let _ = std::fs::remove_file(socket);
        }
        made
    }

    /// The way to look at single ports of the guest while this runs.
    pub fn ports(&self) -> ports::Ports {
        self.ports.clone()
    }

    pub fn stats(&self) -> Stats {
        *self
            .stats
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_file(&self.socket);
    }
}

#[cfg(test)]
mod tests;
