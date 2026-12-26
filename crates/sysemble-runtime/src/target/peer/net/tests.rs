//! The forwarder against frames made by hand and against a small guest
//! TCP written here, over a loss of frames both ways. What a real guest
//! kernel does with it is the real-machine suite's and the Linux tap
//! test's to show.

use super::*;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::time::Duration;

const GUEST_MAC: [u8; 6] = [0x02, 0x33, 0, 0, 0, 2];
const GW_MAC: [u8; 6] = [0x02, 0x33, 0, 0, 0, 1];
const GW: Ipv4Addr = Ipv4Addr::new(192, 168, 127, 1);
const GUEST: Ipv4Addr = Ipv4Addr::new(192, 168, 127, 2);
const ELSEWHERE: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);

#[derive(Clone, Default)]
struct Wire(Arc<Mutex<Vec<Vec<u8>>>>);

impl FrameOut for Wire {
    fn send(&mut self, frame: &[u8]) -> Sent {
        self.0.lock().unwrap().push(frame.to_vec());
        Sent::Sent
    }
}

impl Wire {
    fn take(&self) -> Vec<Vec<u8>> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn stack() -> (Stack, Wire, Arc<Mutex<Stats>>) {
    let wire = Wire::default();
    let stats = Arc::new(Mutex::new(Stats::default()));
    let stack = Stack::new(
        Config::default(),
        Box::new(wire.clone()),
        Arc::clone(&stats),
    );
    (stack, wire, stats)
}

fn stats_of(stats: &Arc<Mutex<Stats>>) -> Stats {
    *stats.lock().unwrap()
}

/// A directory under the system temporary directory, removed when it goes
/// out of scope, whether the test passed or panicked.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sy-{tag}-{}-{}", std::process::id(), random_u32()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---- frames from the guest ----------------------------------------------

fn checksum(data: &[u8]) -> u16 {
    fold(sum16(data, 0))
}

fn eth(dst: [u8; 6], src: [u8; 6], kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::new();
    frame.extend_from_slice(&dst);
    frame.extend_from_slice(&src);
    frame.extend_from_slice(&kind.to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

fn ipv4(src: Ipv4Addr, dst: Ipv4Addr, protocol: u8, payload: &[u8]) -> Vec<u8> {
    let mut ip = vec![0x45, 0];
    ip.extend_from_slice(&((20 + payload.len()) as u16).to_be_bytes());
    ip.extend_from_slice(&[0, 1, 0x40, 0, 64, protocol, 0, 0]);
    ip.extend_from_slice(&src.octets());
    ip.extend_from_slice(&dst.octets());
    let sum = checksum(&ip);
    ip[10..12].copy_from_slice(&sum.to_be_bytes());
    ip.extend_from_slice(payload);
    ip
}

fn from_guest(dst: Ipv4Addr, protocol: u8, payload: &[u8]) -> Vec<u8> {
    eth(
        GW_MAC,
        GUEST_MAC,
        0x0800,
        &ipv4(GUEST, dst, protocol, payload),
    )
}

#[allow(clippy::too_many_arguments)]
fn tcp_bytes(
    src: Ipv4Addr,
    dst: Ipv4Addr,
    sport: u16,
    dport: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    window: u16,
    options: &[u8],
    payload: &[u8],
) -> Vec<u8> {
    let mut options = options.to_vec();
    while !options.len().is_multiple_of(4) {
        options.push(1);
    }
    let header_len = 20 + options.len();
    let mut tcp = Vec::new();
    tcp.extend_from_slice(&sport.to_be_bytes());
    tcp.extend_from_slice(&dport.to_be_bytes());
    tcp.extend_from_slice(&seq.to_be_bytes());
    tcp.extend_from_slice(&ack.to_be_bytes());
    tcp.push(((header_len / 4) << 4) as u8);
    tcp.push(flags);
    tcp.extend_from_slice(&window.to_be_bytes());
    tcp.extend_from_slice(&[0, 0, 0, 0]);
    tcp.extend_from_slice(&options);
    tcp.extend_from_slice(payload);
    let mut sum = sum16(&src.octets(), 0);
    sum = sum16(&dst.octets(), sum);
    sum += 6 + tcp.len() as u32;
    let sum = fold(sum16(&tcp, sum));
    tcp[16..18].copy_from_slice(&sum.to_be_bytes());
    tcp
}

fn udp_bytes(sport: u16, dport: u16, payload: &[u8]) -> Vec<u8> {
    let mut udp = Vec::new();
    udp.extend_from_slice(&sport.to_be_bytes());
    udp.extend_from_slice(&dport.to_be_bytes());
    udp.extend_from_slice(&((8 + payload.len()) as u16).to_be_bytes());
    udp.extend_from_slice(&[0, 0]);
    udp.extend_from_slice(payload);
    udp
}

fn arp(op: u16, sender_mac: [u8; 6], sender_ip: Ipv4Addr, target_ip: Ipv4Addr) -> Vec<u8> {
    let mut body = vec![0, 1, 0x08, 0, 6, 4];
    body.extend_from_slice(&op.to_be_bytes());
    body.extend_from_slice(&sender_mac);
    body.extend_from_slice(&sender_ip.octets());
    body.extend_from_slice(&[0; 6]);
    body.extend_from_slice(&target_ip.octets());
    eth([0xff; 6], sender_mac, 0x0806, &body)
}

// ---- frames from the gateway, read back with every checksum checked -----

struct Ip {
    protocol: u8,
    src: Ipv4Addr,
    dst: Ipv4Addr,
    payload: Vec<u8>,
}

fn ip_of(frame: &[u8]) -> Option<Ip> {
    assert!(frame.len() >= 60, "frames are padded to the minimum");
    assert_eq!(&frame[6..12], &GW_MAC, "every frame comes from the gateway");
    if be16(frame, 12) != 0x0800 {
        return None;
    }
    let ip = &frame[14..];
    assert_eq!(ip[0], 0x45);
    let total = usize::from(be16(ip, 2));
    assert!(total <= ip.len());
    assert_eq!(checksum(&ip[..20]), 0, "IP header checksum");
    Some(Ip {
        protocol: ip[9],
        src: ip_at(ip, 12),
        dst: ip_at(ip, 16),
        payload: ip[20..total].to_vec(),
    })
}

#[derive(Debug, Clone)]
struct Tcp {
    sport: u16,
    dport: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    window: u16,
    options: Vec<u8>,
    payload: Vec<u8>,
}

fn tcp_of(frame: &[u8]) -> Option<Tcp> {
    let ip = ip_of(frame)?;
    if ip.protocol != 6 {
        return None;
    }
    assert_eq!((ip.src, ip.dst), (GW, GUEST));
    let t = &ip.payload;
    let mut sum = sum16(&ip.src.octets(), 0);
    sum = sum16(&ip.dst.octets(), sum);
    sum += 6 + t.len() as u32;
    assert_eq!(fold(sum16(t, sum)), 0, "TCP checksum");
    let header_len = usize::from(t[12] >> 4) * 4;
    Some(Tcp {
        sport: be16(t, 0),
        dport: be16(t, 2),
        seq: be32(t, 4),
        ack: be32(t, 8),
        flags: t[13],
        window: be16(t, 14),
        options: t[20..header_len].to_vec(),
        payload: t[header_len..].to_vec(),
    })
}

/// The SACK blocks in a segment's options.
fn sack_of(options: &[u8]) -> Vec<(u32, u32)> {
    let mut at = 0;
    while at < options.len() {
        match options[at] {
            0 => break,
            1 => at += 1,
            5 => {
                let len = usize::from(options[at + 1]);
                return options[at + 2..at + len]
                    .chunks(8)
                    .map(|block| (be32(block, 0), be32(block, 4)))
                    .collect();
            }
            _ => at += usize::from(options[at + 1]),
        }
    }
    Vec::new()
}

// ---- a small guest TCP --------------------------------------------------

/// The guest end of one connection: in order only (a segment after a hole
/// is dropped and acknowledged again at once), going back to the first
/// unacknowledged byte on three repeated acknowledgements or a timeout.
struct Guest {
    lport: u16,
    iss: u32,
    snd_una: u32,
    snd_nxt: u32,
    snd_max: u32,
    rcv_nxt: u32,
    window: u16,
    gw_window: u32,
    gw_scale: u32,
    dupacks: u32,
    last_progress: Instant,
    data: Vec<u8>,
    want_fin: bool,
    received: Vec<u8>,
    fin_received: bool,
}

impl Guest {
    /// Answer the gateway's SYN with `window` and `options`.
    fn answer(syn: &Tcp, window: u16, options: &[u8], scaled: bool) -> (Self, Vec<u8>) {
        assert_eq!(syn.flags, F_SYN);
        assert_eq!(syn.dport, 22);
        let guest = Self {
            lport: syn.sport,
            iss: 0x8000_0000,
            snd_una: 0x8000_0001,
            snd_nxt: 0x8000_0001,
            snd_max: 0x8000_0001,
            rcv_nxt: syn.seq.wrapping_add(1),
            window,
            gw_window: u32::from(syn.window),
            gw_scale: if scaled { OUR_SCALE } else { 0 },
            dupacks: 0,
            last_progress: Instant::now(),
            data: Vec::new(),
            want_fin: false,
            received: Vec::new(),
            fin_received: false,
        };
        let frame = guest.frame(guest.iss, F_SYN | F_ACK, options, &[]);
        (guest, frame)
    }

    fn frame(&self, seq: u32, flags: u8, options: &[u8], payload: &[u8]) -> Vec<u8> {
        from_guest(
            GW,
            6,
            &tcp_bytes(
                GUEST,
                GW,
                22,
                self.lport,
                seq,
                self.rcv_nxt,
                flags,
                self.window,
                options,
                payload,
            ),
        )
    }

    fn ack(&self) -> Vec<u8> {
        self.frame(self.snd_nxt, F_ACK, &[], &[])
    }

    fn data_frame(&self, seq: u32, payload: &[u8]) -> Vec<u8> {
        self.frame(seq, F_ACK | F_PSH, &[], payload)
    }

    fn take_in(&mut self, t: &Tcp) -> Vec<Vec<u8>> {
        assert_eq!(t.dport, 22);
        assert_eq!(t.sport, self.lport);
        if t.flags & F_ACK != 0 {
            if seq_lt(self.snd_una, t.ack) && seq_le(t.ack, self.snd_max) {
                self.snd_una = t.ack;
                if seq_lt(self.snd_nxt, t.ack) {
                    self.snd_nxt = t.ack;
                }
                self.dupacks = 0;
                self.last_progress = Instant::now();
            } else if t.ack == self.snd_una
                && t.payload.is_empty()
                && t.flags & F_FIN == 0
                && self.snd_max != self.snd_una
            {
                self.dupacks += 1;
                if self.dupacks == 3 {
                    self.snd_nxt = self.snd_una;
                }
            }
            self.gw_window = u32::from(t.window) << self.gw_scale;
        }
        let end = t.seq.wrapping_add(t.payload.len() as u32);
        let mut answer = false;
        if !t.payload.is_empty() {
            if seq_le(t.seq, self.rcv_nxt) && seq_lt(self.rcv_nxt, end) {
                let skip = self.rcv_nxt.wrapping_sub(t.seq) as usize;
                self.received.extend_from_slice(&t.payload[skip..]);
                self.rcv_nxt = end;
            }
            answer = true;
        }
        if t.flags & F_FIN != 0 && end == self.rcv_nxt && !self.fin_received {
            self.rcv_nxt = self.rcv_nxt.wrapping_add(1);
            self.fin_received = true;
            answer = true;
        }
        if t.flags & F_FIN != 0 && self.fin_received {
            answer = true; // our ACK of the FIN may have been lost
        }
        if answer {
            vec![self.ack()]
        } else {
            Vec::new()
        }
    }

    fn send_more(&mut self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if self.snd_max != self.snd_una
            && self.last_progress.elapsed() >= Duration::from_millis(300)
        {
            self.snd_nxt = self.snd_una;
            self.last_progress = Instant::now();
        }
        let base = self.iss.wrapping_add(1);
        let fin_seq = base.wrapping_add(self.data.len() as u32);
        loop {
            let offset = self.snd_nxt.wrapping_sub(base) as usize;
            let inflight = self.snd_nxt.wrapping_sub(self.snd_una);
            let window = self.gw_window.min(256 << 10);
            if offset >= self.data.len() || inflight >= window {
                break;
            }
            let n = (self.data.len() - offset)
                .min(1460)
                .min((window - inflight) as usize);
            out.push(self.data_frame(self.snd_nxt, &self.data[offset..offset + n]));
            self.snd_nxt = self.snd_nxt.wrapping_add(n as u32);
            if seq_lt(self.snd_max, self.snd_nxt) {
                self.snd_max = self.snd_nxt;
            }
        }
        if self.want_fin && self.snd_nxt == fin_seq {
            out.push(self.frame(fin_seq, F_ACK | F_FIN, &[], &[]));
            self.snd_nxt = fin_seq.wrapping_add(1);
            if seq_lt(self.snd_max, self.snd_nxt) {
                self.snd_max = self.snd_nxt;
            }
        }
        out
    }
}

const SYN_ACK_OPTIONS: [u8; 12] = [2, 4, 0x05, 0xb4, 1, 1, 4, 2, 1, 3, 3, 3];

/// A stack that knows the guest's MAC, with one connection opened and
/// answered; the test's end of the host side, nonblocking.
fn established(window: u16) -> (Stack, Wire, Arc<Mutex<Stats>>, Guest, UnixStream) {
    let (mut stack, wire, stats) = stack();
    stack.frame_in(&arp(1, GUEST_MAC, GUEST, GW));
    wire.take();
    let (ours, theirs) = UnixStream::pair().unwrap();
    theirs.set_nonblocking(true).unwrap();
    stack.open(ours);
    let frames = wire.take();
    assert_eq!(
        frames.len(),
        1,
        "the SYN, and nothing before it: the guest's MAC is known"
    );
    let syn = tcp_of(&frames[0]).unwrap();
    let (guest, syn_ack) = Guest::answer(&syn, window, &SYN_ACK_OPTIONS, true);
    stack.frame_in(&syn_ack);
    stack.turn();
    let frames = wire.take();
    assert_eq!(frames.len(), 1);
    let ack = tcp_of(&frames[0]).unwrap();
    assert_eq!(ack.flags, F_ACK);
    assert_eq!(ack.ack, guest.iss.wrapping_add(1));
    (stack, wire, stats, guest, theirs)
}

fn read_some(stream: &mut UnixStream) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buffer = [0u8; 65536];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buffer[..n]),
            Err(_) => break,
        }
    }
    out
}

// ---- tests --------------------------------------------------------------

#[test]
fn address_resolution_is_answered_for_the_gateway_and_nothing_else() {
    let (mut stack, wire, stats) = stack();
    stack.frame_in(&arp(1, GUEST_MAC, GUEST, GW));
    let frames = wire.take();
    assert_eq!(frames.len(), 1);
    let reply = &frames[0];
    assert_eq!(&reply[0..6], &GUEST_MAC);
    assert_eq!(be16(reply, 12), 0x0806);
    assert_eq!(be16(reply, 20), 2, "a reply");
    assert_eq!(&reply[22..28], &GW_MAC);
    assert_eq!(ip_at(reply, 28), GW);
    assert_eq!(&reply[32..38], &GUEST_MAC);
    assert_eq!(ip_at(reply, 38), GUEST);
    // A question for any other address goes unanswered.
    stack.frame_in(&arp(1, GUEST_MAC, GUEST, ELSEWHERE));
    stack.frame_in(&arp(1, GUEST_MAC, GUEST, Ipv4Addr::new(192, 168, 127, 3)));
    assert!(wire.take().is_empty());
    assert_eq!(stats_of(&stats).arp_replies, 1);
}

#[test]
fn the_guest_is_given_its_one_address_by_dhcp() {
    let (mut stack, wire, stats) = stack();
    let discover = dhcp::client_message(1, GUEST_MAC, None);
    let frame = eth(
        [0xff; 6],
        GUEST_MAC,
        0x0800,
        &ipv4(
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::BROADCAST,
            17,
            &udp_bytes(68, 67, &discover),
        ),
    );
    stack.frame_in(&frame);
    let frames = wire.take();
    assert_eq!(frames.len(), 1);
    assert_eq!(&frames[0][0..6], &GUEST_MAC, "to the client's own MAC");
    let ip = ip_of(&frames[0]).unwrap();
    assert_eq!((ip.protocol, ip.src, ip.dst), (17, GW, GUEST));
    let udp = &ip.payload;
    assert_eq!((be16(udp, 0), be16(udp, 2)), (67, 68));
    let mut sum = sum16(&GW.octets(), 0);
    sum = sum16(&GUEST.octets(), sum);
    sum += 17 + udp.len() as u32;
    assert_eq!(fold(sum16(udp, sum)), 0, "UDP checksum");
    let offer = &udp[8..];
    assert_eq!(&offer[16..20], &GUEST.octets());
    assert!(!stats_of(&stats).address_given);

    let request = dhcp::client_message(3, GUEST_MAC, Some(GUEST));
    let frame = eth(
        [0xff; 6],
        GUEST_MAC,
        0x0800,
        &ipv4(
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::BROADCAST,
            17,
            &udp_bytes(68, 67, &request),
        ),
    );
    stack.frame_in(&frame);
    assert_eq!(wire.take().len(), 1);
    let seen = stats_of(&stats);
    assert_eq!(
        (seen.dhcp_offers, seen.dhcp_acks, seen.dhcp_naks),
        (1, 1, 0)
    );
    assert!(seen.address_given);

    // The MAC is known from the DHCP exchange: a connection starts with
    // its SYN at once.
    let (ours, _theirs) = UnixStream::pair().unwrap();
    stack.open(ours);
    let frames = wire.take();
    assert_eq!(frames.len(), 1);
    assert_eq!(&frames[0][0..6], &GUEST_MAC);
    assert!(tcp_of(&frames[0]).is_some());
}

#[test]
fn every_frame_bound_anywhere_else_is_counted_and_dropped() {
    let (mut stack, wire, stats) = stack();
    let outbound = [
        from_guest(
            ELSEWHERE,
            6,
            &tcp_bytes(GUEST, ELSEWHERE, 50000, 443, 1, 0, F_SYN, 65535, &[], &[]),
        ),
        from_guest(
            Ipv4Addr::new(8, 8, 8, 8),
            17,
            &udp_bytes(5353, 53, b"name?"),
        ),
        from_guest(ELSEWHERE, 1, &[8, 0, 0, 0, 0, 1, 0, 1]),
        eth(GW_MAC, GUEST_MAC, 0x86dd, &[0x60; 40]),
        eth(GW_MAC, GUEST_MAC, 0x88cc, &[0; 46]),
        // DHCP from the client port, but to a server elsewhere.
        from_guest(
            ELSEWHERE,
            17,
            &udp_bytes(68, 67, &dhcp::client_message(1, GUEST_MAC, None)),
        ),
        // To everyone, but not DHCP.
        from_guest(Ipv4Addr::BROADCAST, 17, &udp_bytes(5000, 5000, b"hello")),
    ];
    for frame in &outbound {
        stack.frame_in(frame);
    }
    let to_gateway = [
        from_guest(GW, 1, &[8, 0, 0, 0, 0, 1, 0, 1]),
        from_guest(GW, 17, &udp_bytes(5353, 53, b"name?")),
        from_guest(
            GW,
            6,
            &tcp_bytes(GUEST, GW, 50000, 80, 1, 0, F_SYN, 65535, &[], &[]),
        ),
        // From the SSH port, but there is no such connection.
        from_guest(
            GW,
            6,
            &tcp_bytes(GUEST, GW, 22, 40000, 1, 1, F_ACK, 65535, &[], b"x"),
        ),
        // DHCP of an unknown kind.
        from_guest(GW, 17, &udp_bytes(68, 67, b"not a dhcp message")),
    ];
    for frame in &to_gateway {
        stack.frame_in(frame);
    }
    stack.turn();
    assert!(wire.take().is_empty(), "nothing is answered");
    let seen = stats_of(&stats);
    assert_eq!(seen.drop_outbound, outbound.len() as u64);
    assert_eq!(seen.drop_to_gateway, to_gateway.len() as u64);
    assert_eq!(seen.frames_in, (outbound.len() + to_gateway.len()) as u64);
}

#[test]
fn a_connection_goes_to_the_guests_ssh_port_and_carries_bytes_both_ways() {
    let (mut stack, wire, stats) = stack();
    // Without the guest's MAC, the first thing is a question for it.
    let (ours, mut theirs) = UnixStream::pair().unwrap();
    theirs.set_nonblocking(true).unwrap();
    stack.open(ours);
    let frames = wire.take();
    assert_eq!(frames.len(), 1);
    assert_eq!(be16(&frames[0], 12), 0x0806);
    assert_eq!(&frames[0][0..6], &[0xff; 6]);
    assert_eq!(ip_at(&frames[0], 38), GUEST);
    // The guest answers; the SYN goes when its timer fires again.
    let mut answer = arp(2, GUEST_MAC, GUEST, GW);
    answer[0..6].copy_from_slice(&GW_MAC);
    stack.frame_in(&answer);
    std::thread::sleep(Duration::from_millis(1010));
    stack.turn();
    let frames = wire.take();
    assert_eq!(frames.len(), 1);
    let syn = tcp_of(&frames[0]).unwrap();
    assert_eq!(syn.flags, F_SYN);
    assert_eq!(syn.dport, 22);
    assert!((40000..=60000).contains(&syn.sport));
    // MSS 1460, SACK permitted, window scale 7.
    assert_eq!(syn.options, vec![2, 4, 0x05, 0xb4, 1, 1, 4, 2, 1, 3, 3, 7]);

    let (mut guest, syn_ack) = Guest::answer(&syn, 65535, &SYN_ACK_OPTIONS, true);
    stack.frame_in(&syn_ack);
    stack.turn();
    let ack = tcp_of(&wire.take()[0]).unwrap();
    assert_eq!(
        (ack.flags, ack.seq, ack.ack),
        (F_ACK, syn.seq.wrapping_add(1), guest.iss.wrapping_add(1))
    );
    assert_eq!(
        u32::from(ack.window) << OUR_SCALE,
        TOHOST_CAP as u32 & !(WND_STEP - 1)
    );

    theirs.write_all(b"hello").unwrap();
    stack.host_ready(0, true, false, false);
    let frames = wire.take();
    assert_eq!(frames.len(), 1);
    let data = tcp_of(&frames[0]).unwrap();
    assert_eq!(data.payload, b"hello");
    assert_eq!(data.flags, F_ACK | F_PSH);
    assert!(guest.take_in(&data).len() == 1);
    assert_eq!(guest.received, b"hello");

    let frame = guest.data_frame(guest.snd_nxt, b"world");
    guest.snd_nxt = guest.snd_nxt.wrapping_add(5);
    guest.snd_max = guest.snd_nxt;
    stack.frame_in(&frame);
    stack.turn();
    assert_eq!(read_some(&mut theirs), b"world");
    let frames = wire.take();
    let ack = tcp_of(frames.last().unwrap()).unwrap();
    assert_eq!(ack.ack, guest.snd_nxt);
    let seen = stats_of(&stats);
    assert_eq!(
        (seen.bytes_to_guest, seen.bytes_to_host, seen.conns_opened),
        (5, 5, 1)
    );
}

#[test]
fn segments_after_a_hole_are_kept_and_acknowledged_at_once_with_their_ranges() {
    let (mut stack, wire, stats, guest, mut theirs) = established(65535);
    let base = guest.snd_nxt;
    let (a, b, c) = (b"aaaaa", b"bbbbb", b"ccccc");
    stack.frame_in(&guest.data_frame(base.wrapping_add(5), b));
    let first = wire.take();
    assert_eq!(
        first.len(),
        1,
        "an acknowledgement at once, not merged with others"
    );
    let dup = tcp_of(&first[0]).unwrap();
    assert_eq!(dup.ack, base);
    assert_eq!(
        sack_of(&dup.options),
        vec![(base.wrapping_add(5), base.wrapping_add(10))]
    );

    stack.frame_in(&guest.data_frame(base.wrapping_add(10), c));
    let second = tcp_of(&wire.take()[0]).unwrap();
    assert_eq!(second.ack, base);
    // The two touch: one range.
    assert_eq!(
        sack_of(&second.options),
        vec![(base.wrapping_add(5), base.wrapping_add(15))]
    );
    assert!(read_some(&mut theirs).is_empty());

    stack.frame_in(&guest.data_frame(base, a));
    stack.turn();
    assert_eq!(read_some(&mut theirs), b"aaaaabbbbbccccc");
    let last = wire.take();
    let ack = tcp_of(last.last().unwrap()).unwrap();
    assert_eq!(ack.ack, base.wrapping_add(15));
    assert!(sack_of(&ack.options).is_empty());
    assert_eq!(stats_of(&stats).out_of_order, 2);
}

#[test]
fn three_repeated_acknowledgements_send_again_from_the_first_unacknowledged_byte() {
    let (mut stack, wire, stats, guest, mut theirs) = established(65535);
    // The guest's first acknowledgement after the handshake carries its
    // window scaled: a change of window, not a repeat.
    stack.frame_in(&guest.ack());
    theirs.write_all(&[7u8; 4000]).unwrap();
    stack.host_ready(0, true, false, false);
    let sent: Vec<Tcp> = wire
        .take()
        .iter()
        .filter_map(|frame| tcp_of(frame))
        .collect();
    assert_eq!(sent.len(), 3, "1460 + 1460 + 1080");
    let first = sent[0].seq;
    for _ in 0..3 {
        stack.frame_in(&guest.ack());
    }
    stack.turn();
    let again: Vec<Tcp> = wire
        .take()
        .iter()
        .filter_map(|frame| tcp_of(frame))
        .collect();
    assert_eq!(again[0].seq, first);
    assert_eq!(again[0].payload.len(), 1460);
    assert_eq!(stats_of(&stats).fast_retransmits, 1);
}

#[test]
fn an_acknowledgement_beyond_what_was_sent_again_still_counts() {
    let (mut stack, wire, stats, mut guest, mut theirs) = established(65535);
    theirs.write_all(&[9u8; 2920]).unwrap();
    stack.host_ready(0, true, false, false);
    let sent: Vec<Tcp> = wire
        .take()
        .iter()
        .filter_map(|frame| tcp_of(frame))
        .collect();
    assert_eq!(sent.len(), 2);
    // Nothing comes back for a while: the timer sends again from the start.
    std::thread::sleep(Duration::from_millis(RTO_MIN_MS + 20));
    stack.turn();
    let again: Vec<Tcp> = wire
        .take()
        .iter()
        .filter_map(|frame| tcp_of(frame))
        .collect();
    assert!(!again.is_empty());
    assert_eq!(again[0].seq, sent[0].seq);
    assert_eq!(stats_of(&stats).rto_retransmits, 1);
    // The guest had both all along; its acknowledgement of all of it
    // counts, though it is beyond what was sent again.
    for segment in &sent {
        guest.take_in(segment);
    }
    stack.frame_in(&guest.ack());
    stack.turn();
    let conn = stack.conns[0].as_ref().unwrap();
    assert_eq!(conn.snd_una, sent[1].seq.wrapping_add(1460));
    assert_eq!(conn.snd_una, conn.snd_max);
    assert_eq!(conn.toguest.len, 0);
    std::thread::sleep(Duration::from_millis(RTO_MIN_MS + 20));
    stack.turn();
    assert!(
        wire.take().is_empty(),
        "nothing is outstanding, nothing is sent again"
    );
}

#[test]
fn a_zero_window_is_probed_with_one_byte() {
    let (mut stack, wire, stats, _guest, mut theirs) = {
        let (mut stack, wire, stats) = stack();
        stack.frame_in(&arp(1, GUEST_MAC, GUEST, GW));
        wire.take();
        let (ours, theirs) = UnixStream::pair().unwrap();
        stack.open(ours);
        let syn = tcp_of(&wire.take()[0]).unwrap();
        let (guest, syn_ack) = Guest::answer(&syn, 0, &SYN_ACK_OPTIONS, true);
        stack.frame_in(&syn_ack);
        stack.turn();
        wire.take();
        (stack, wire, stats, guest, theirs)
    };
    theirs.write_all(b"held back").unwrap();
    stack.host_ready(0, true, false, false);
    assert!(wire.take().is_empty(), "the window is shut");
    std::thread::sleep(Duration::from_millis(RTO_MIN_MS + 20));
    stack.turn();
    let probe = tcp_of(&wire.take()[0]).unwrap();
    assert_eq!(probe.payload, b"h");
    assert_eq!(stats_of(&stats).zero_window_probes, 1);
}

#[test]
fn malformed_frames_are_counted_and_never_believed() {
    let (mut stack, wire, stats, guest, _theirs) = established(65535);
    let good_tcp = tcp_bytes(
        GUEST,
        GW,
        22,
        guest.lport,
        guest.snd_nxt,
        guest.rcv_nxt,
        F_ACK,
        100,
        &[],
        b"x",
    );
    let mut bad = Vec::new();
    bad.push(vec![0u8; 13]);
    bad.push(eth(GW_MAC, GUEST_MAC, 0x0806, &[0; 20]));
    // IPv4 header length below 20.
    let mut short_ihl = from_guest(GW, 6, &good_tcp);
    short_ihl[14] = 0x44;
    bad.push(short_ihl);
    // Total length beyond the frame.
    let mut long_total = from_guest(GW, 6, &good_tcp);
    long_total[16..18].copy_from_slice(&2000u16.to_be_bytes());
    bad.push(long_total);
    // Total length shorter than the header.
    let mut tiny_total = from_guest(GW, 6, &good_tcp);
    tiny_total[16..18].copy_from_slice(&10u16.to_be_bytes());
    bad.push(tiny_total);
    // Not version 4.
    let mut version = from_guest(GW, 6, &good_tcp);
    version[14] = 0x65;
    bad.push(version);
    // TCP header length beyond the segment.
    let mut tcp_long = good_tcp.clone();
    tcp_long[12] = 0xf0;
    bad.push(from_guest(GW, 6, &tcp_long));
    // TCP shorter than its fixed header.
    bad.push(from_guest(GW, 6, &good_tcp[..12]));
    // UDP length beyond the datagram, to the DHCP port.
    let mut udp = udp_bytes(68, 67, &dhcp::client_message(1, GUEST_MAC, None));
    udp[4..6].copy_from_slice(&9000u16.to_be_bytes());
    bad.push(from_guest(Ipv4Addr::BROADCAST, 17, &udp));
    for frame in &bad {
        stack.frame_in(frame);
    }
    stack.turn();
    assert!(wire.take().is_empty());
    let seen = stats_of(&stats);
    assert_eq!(seen.bytes_to_host, 0);
    assert!(seen.drop_short >= 8, "{seen:?}");

    // Bytes of every kind and length, some with real headers in front.
    let mut seed = 0x2545_f491_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for round in 0..20_000 {
        let len = (next() % 1600) as usize;
        let mut frame: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        match round % 4 {
            0 if frame.len() >= 14 => frame[12..14].copy_from_slice(&[0x08, 0x00]),
            1 if frame.len() >= 14 => frame[12..14].copy_from_slice(&[0x08, 0x06]),
            2 if frame.len() >= 54 => {
                let head = from_guest(GW, 6, &good_tcp);
                frame[..34].copy_from_slice(&head[..34]);
                frame[16..18].copy_from_slice(&((len - 14) as u16).to_be_bytes());
            }
            3 if frame.len() >= 42 => {
                let head = from_guest(Ipv4Addr::BROADCAST, 17, &udp_bytes(68, 67, &[]));
                frame[..42].copy_from_slice(&head[..42]);
                frame[16..18].copy_from_slice(&((len - 14) as u16).to_be_bytes());
                frame[38..40].copy_from_slice(&((len - 34) as u16).to_be_bytes());
            }
            _ => {}
        }
        stack.frame_in(&frame);
        if round % 64 == 0 {
            stack.turn();
            wire.take();
        }
    }
}

#[test]
fn a_syn_ack_with_broken_options_is_read_without_running_past_them() {
    let (mut stack, wire, _stats) = stack();
    stack.frame_in(&arp(1, GUEST_MAC, GUEST, GW));
    wire.take();
    let (ours, _theirs) = UnixStream::pair().unwrap();
    stack.open(ours);
    let syn = tcp_of(&wire.take()[0]).unwrap();
    // An option of length 0, then one running past the header.
    for options in [vec![2u8, 0, 1, 1], vec![3, 3, 200, 2, 40, 1, 1, 1]] {
        let (_guest, syn_ack) = Guest::answer(&syn, 1000, &options, false);
        stack.frame_in(&syn_ack);
    }
    let conn = stack.conns[0].as_ref().unwrap();
    assert_eq!(conn.state, State::Established);
    assert!(conn.peer_scale <= 14);
    assert!(conn.mss <= 1460);
}

#[test]
fn a_connection_whose_guest_stops_answering_is_given_up() {
    let (mut stack, wire, stats, _guest, mut theirs) = established(65535);
    // Set while the connection is up: macOS refuses socket options on a
    // socket whose other end has gone (EINVAL).
    theirs.set_nonblocking(false).unwrap();
    theirs
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    stack.give_up_ms = 300;
    theirs.write_all(b"nobody acknowledges this").unwrap();
    stack.host_ready(0, true, false, false);
    assert!(!wire.take().is_empty());
    let started = Instant::now();
    while stack.conns[0].is_some() {
        assert!(started.elapsed() < Duration::from_secs(5), "not given up");
        std::thread::sleep(Duration::from_millis(20));
        stack.turn();
    }
    assert!(started.elapsed() >= Duration::from_millis(250));
    assert_eq!(stats_of(&stats).conns_reset, 1);
    // The host side is told: it reads the end.
    let mut rest = Vec::new();
    let read_started = Instant::now();
    let _ = theirs.read_to_end(&mut rest);
    assert!(read_started.elapsed() < Duration::from_secs(2), "no end");
}

#[test]
fn the_loop_ends_when_the_other_end_of_the_card_has_gone() {
    let dir = TempDir::new("gone");
    let listener = UnixListener::bind(dir.path().join("net.sock")).unwrap();
    let (ours, guest_end) = frame_pair().unwrap();
    drop(guest_end);
    let stats = Arc::new(Mutex::new(Stats::default()));
    let stack = Stack::new(
        Config::default(),
        Box::new(ours.try_clone().unwrap()),
        stats,
    );
    let stop = AtomicBool::new(false);
    let started = Instant::now();
    {
        use std::os::fd::AsFd;
        // The first thing it sends (asking for the guest) finds nobody.
        run(stack, ours.as_fd(), &listener, &stop).unwrap();
    }
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// The loop has already asked for the guest (its first send went out), then
/// the other end of the card goes away. The socket reports the close only
/// once, as an error on the next read; the loop must end on it.
///
/// This is what macOS does: a read of a connected datagram socket whose
/// other end has closed reports the end. On Linux the reader gets no signal
/// (poll sees nothing, recv is EAGAIN; only a send fails with ECONNREFUSED),
/// so there the loop ends by its stop flag (see
/// `the_loop_ends_when_the_other_end_of_the_card_has_gone` for the write
/// path). The test only runs where the read sees the end.
#[cfg(target_os = "macos")]
#[test]
fn the_loop_ends_when_the_other_end_goes_after_the_first_question() {
    let dir = TempDir::new("gone-late");
    let path = dir.path().join("net.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (ours, guest_end) = frame_pair().unwrap();
    guest_end
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let stats = Arc::new(Mutex::new(Stats::default()));
    let stack = Stack::new(
        Config::default(),
        Box::new(ours.try_clone().unwrap()),
        stats,
    );
    let stop = Arc::new(AtomicBool::new(false));
    let (done, finished) = std::sync::mpsc::channel();
    let worker = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            use std::os::fd::AsFd;
            let result = run(stack, ours.as_fd(), &listener, &stop);
            let _ = done.send(result.map_err(|error| error.to_string()));
        })
    };

    // The opening question reaches the guest: the card was alive and the
    // first send did not, and could not, learn that the end would go.
    let mut question = [0u8; 2048];
    let n = guest_end.recv(&mut question).unwrap();
    assert_eq!(be16(&question[..n], 12), 0x0806);
    drop(guest_end);

    match finished.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            worker.join().unwrap();
            panic!("the loop failed: {error}");
        }
        Err(_) => {
            stop.store(true, Ordering::Relaxed);
            worker.join().unwrap();
            panic!("the loop waited after the other end of the card had gone");
        }
    }
    worker.join().unwrap();
}

/// A zero-length datagram is a frame, not the close of the card. The loop
/// leaves it to the short-frame path and goes on to the next frame; only
/// the other end really going ends it.
#[test]
fn an_empty_datagram_is_not_the_other_end_gone() {
    let dir = TempDir::new("empty");
    let path = dir.path().join("net.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (ours, guest_end) = frame_pair().unwrap();
    guest_end
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let stats = Arc::new(Mutex::new(Stats::default()));
    let stack = Stack::new(
        Config::default(),
        Box::new(ours.try_clone().unwrap()),
        stats,
    );
    let stop = Arc::new(AtomicBool::new(false));
    let (done, finished) = std::sync::mpsc::channel();
    let worker = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            use std::os::fd::AsFd;
            let result = run(stack, ours.as_fd(), &listener, &stop);
            let _ = done.send(result.map_err(|error| error.to_string()));
        })
    };

    let mut got = [0u8; 2048];
    let n = guest_end.recv(&mut got).unwrap();
    assert_eq!(be16(&got[..n], 12), 0x0806, "the opening question");

    guest_end.send(&[]).unwrap();
    guest_end.send(&arp(1, GUEST_MAC, GUEST, GW)).unwrap();
    let n = guest_end.recv(&mut got).unwrap();
    assert_eq!(be16(&got[..n], 12), 0x0806);
    assert_eq!(be16(&got[..n], 20), 2, "the gateway's answer");
    match finished.try_recv() {
        Err(std::sync::mpsc::TryRecvError::Empty) => {}
        other => panic!("the loop ended after an empty datagram: {other:?}"),
    }

    drop(guest_end);
    #[cfg(not(target_os = "macos"))]
    stop.store(true, Ordering::Relaxed);
    let outcome = finished.recv_timeout(Duration::from_secs(2));
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            worker.join().unwrap();
            panic!("the loop failed: {error}");
        }
        Err(_) => {
            #[cfg(target_os = "macos")]
            stop.store(true, Ordering::Relaxed);
            worker.join().unwrap();
            #[cfg(target_os = "macos")]
            panic!("the loop waited after the other end of the card had gone");
            #[cfg(not(target_os = "macos"))]
            panic!("the loop did not end after its stop flag was set");
        }
    }
    worker.join().unwrap();
}

/// Bytes both ways at once with frames lost in both directions: every byte
/// arrives, in order, and both ends see the other's end.
#[test]
fn every_byte_arrives_in_order_while_frames_are_lost_both_ways() {
    let wire = Wire::default();
    let stats = Arc::new(Mutex::new(Stats::default()));
    let mut stack = Stack::new(
        Config::default(),
        Box::new(wire.clone()),
        Arc::clone(&stats),
    )
    .losing(20, 20);
    stack.frame_in(&arp(1, GUEST_MAC, GUEST, GW));
    wire.take();
    let (ours, mut theirs) = UnixStream::pair().unwrap();
    theirs.set_nonblocking(true).unwrap();
    stack.open(ours);
    let syn = tcp_of(&wire.take()[0]).unwrap();
    let (mut guest, syn_ack) = Guest::answer(&syn, 65535, &SYN_ACK_OPTIONS, true);
    // Guest window: 65535 << 3.
    stack.frame_in(&syn_ack);

    let size = 1 << 20;
    let mut seed = 0x9e37_79b9_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as u8
    };
    let to_guest: Vec<u8> = (0..size).map(|_| next()).collect();
    let to_host: Vec<u8> = (0..size).map(|_| next()).collect();
    guest.data = to_host.clone();
    guest.want_fin = true;

    let mut written = 0;
    let mut host_shut = false;
    let mut from_guest_bytes = Vec::new();
    let mut host_eof = false;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        assert!(Instant::now() < deadline, "stuck: {:?}", stats_of(&stats));
        if written < to_guest.len() {
            match theirs.write(&to_guest[written..(written + 65536).min(to_guest.len())]) {
                Ok(n) => written += n,
                Err(error) => assert_eq!(error.kind(), io::ErrorKind::WouldBlock),
            }
        } else if !host_shut {
            theirs.shutdown(Shutdown::Write).unwrap();
            host_shut = true;
        }
        let mut buffer = [0u8; 65536];
        loop {
            match theirs.read(&mut buffer) {
                Ok(0) => {
                    host_eof = true;
                    break;
                }
                Ok(n) => from_guest_bytes.extend_from_slice(&buffer[..n]),
                Err(_) => break,
            }
        }
        stack.host_ready(0, true, true, false);
        stack.turn();
        let frames = wire.take();
        let busy = !frames.is_empty();
        let mut replies = Vec::new();
        for frame in &frames {
            if let Some(segment) = tcp_of(frame) {
                replies.extend(guest.take_in(&segment));
            }
        }
        replies.extend(guest.send_more());
        let busy = busy || !replies.is_empty();
        for reply in &replies {
            stack.frame_in(reply);
        }
        if guest.fin_received
            && host_eof
            && guest.snd_una == guest.snd_max
            && stack.conns.iter().all(Option::is_none)
        {
            break;
        }
        if !busy {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert!(
        guest.received == to_guest,
        "guest got {} of {} bytes",
        guest.received.len(),
        size
    );
    assert!(
        from_guest_bytes == to_host,
        "host got {} of {} bytes",
        from_guest_bytes.len(),
        size
    );
    let seen = stats_of(&stats);
    assert!(
        seen.test_dropped > 0 && seen.test_dropped_in > 0,
        "{seen:?}"
    );
    assert!(seen.fast_retransmits + seen.rto_retransmits > 0, "{seen:?}");
    assert!(seen.out_of_order > 0, "{seen:?}");
    assert_eq!(
        (seen.conns_opened, seen.conns_closed, seen.conns_reset),
        (1, 1, 0)
    );
    assert_eq!(seen.bytes_to_guest, size as u64);
    assert_eq!(seen.bytes_to_host, size as u64);
}

/// The loop itself, over a real pair of datagram sockets and a real socket
/// file: a connection made to the file reaches the guest and back.
#[test]
fn the_loop_carries_a_connection_from_the_socket_file_to_the_guest() {
    let dir = TempDir::new("net");
    let path = dir.path().join("net.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (ours, guest_end) = frame_pair().unwrap();
    guest_end
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let stats = Arc::new(Mutex::new(Stats::default()));
    let stack = Stack::new(
        Config::default(),
        Box::new(ours.try_clone().unwrap()),
        Arc::clone(&stats),
    );
    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            use std::os::fd::AsFd;
            run(stack, ours.as_fd(), &listener, &stop)
        })
    };
    let mut buffer = vec![0u8; 65600];
    let mut recv_tcp = || -> Tcp {
        loop {
            let n = guest_end
                .recv(&mut buffer)
                .expect("a frame from the gateway");
            if let Some(segment) = tcp_of(&buffer[..n]) {
                return segment;
            }
        }
    };
    // The loop starts by asking for the guest.
    let mut first = vec![0u8; 2048];
    let n = guest_end.recv(&mut first).unwrap();
    assert_eq!(be16(&first[..n], 12), 0x0806);
    guest_end.send(&arp(1, GUEST_MAC, GUEST, GW)).unwrap();
    let n = guest_end.recv(&mut first).unwrap();
    assert_eq!(be16(&first[..n], 20), 2, "the gateway's answer");

    let mut host = UnixStream::connect(&path).unwrap();
    host.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let syn = recv_tcp();
    let (mut guest, syn_ack) = Guest::answer(&syn, 65535, &SYN_ACK_OPTIONS, true);
    guest_end.send(&syn_ack).unwrap();
    let ack = recv_tcp();
    assert_eq!(ack.flags, F_ACK);

    host.write_all(b"SSH-2.0-host\r\n").unwrap();
    let data = recv_tcp();
    assert_eq!(data.payload, b"SSH-2.0-host\r\n");
    for reply in guest.take_in(&data) {
        guest_end.send(&reply).unwrap();
    }
    guest.data = b"SSH-2.0-guest\r\n".to_vec();
    for frame in guest.send_more() {
        guest_end.send(&frame).unwrap();
    }
    let mut got = [0u8; 15];
    host.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"SSH-2.0-guest\r\n");

    stop.store(true, Ordering::Relaxed);
    worker.join().unwrap().unwrap();
    let seen = stats_of(&stats);
    assert_eq!(seen.conns_opened, 1);
    assert_eq!(seen.bytes_to_host, 15);
    drop(host);
}

/// A connection the runtime asks for goes to the port it names, is not
/// mixed up with one to another port, and does not take every place.
#[test]
fn a_dialed_connection_goes_to_the_port_asked_for() {
    let (mut stack, wire, stats) = stack();
    stack.frame_in(&arp(1, GUEST_MAC, GUEST, GW));
    wire.take();
    let (ours, mut theirs) = UnixStream::pair().unwrap();
    theirs.set_nonblocking(true).unwrap();
    stack.open_dialed(ours, 8080);
    let syn = tcp_of(&wire.take()[0]).unwrap();
    assert_eq!((syn.flags, syn.dport), (F_SYN, 8080));
    let from = |port: u16, seq: u32, ack: u32, flags: u8, options: &[u8], payload: &[u8]| {
        let segment = tcp_bytes(
            GUEST, GW, port, syn.sport, seq, ack, flags, 65535, options, payload,
        );
        from_guest(GW, 6, &segment)
    };
    let next = syn.seq.wrapping_add(1);
    // An answer from the SSH port to the same port of ours is nobody's.
    stack.frame_in(&from(22, 7, next, F_SYN | F_ACK, &SYN_ACK_OPTIONS, &[]));
    assert_eq!(stats_of(&stats).drop_to_gateway, 1);
    stack.frame_in(&from(8080, 7, next, F_SYN | F_ACK, &SYN_ACK_OPTIONS, &[]));
    stack.turn();
    theirs.write_all(b"GET /").unwrap();
    stack.host_ready(0, true, false, false);
    let sent = wire.take();
    let data = tcp_of(sent.last().unwrap()).unwrap();
    assert_eq!((data.dport, &data.payload[..]), (8080, &b"GET /"[..]));
    stack.frame_in(&from(
        8080,
        8,
        next.wrapping_add(5),
        F_ACK | F_PSH,
        &[],
        b"200",
    ));
    stack.turn();
    assert_eq!(read_some(&mut theirs), b"200");

    // A port nobody listens on: the guest resets, our side sees the end.
    let (ours, mut refused) = UnixStream::pair().unwrap();
    wire.take();
    stack.open_dialed(ours, 81);
    let other = tcp_of(&wire.take()[0]).unwrap();
    let reset = tcp_bytes(
        GUEST,
        GW,
        81,
        other.sport,
        0,
        other.seq.wrapping_add(1),
        F_RST | F_ACK,
        0,
        &[],
        &[],
    );
    stack.frame_in(&from_guest(GW, 6, &reset));
    assert_eq!(refused.read(&mut [0u8; 1]).unwrap(), 0);

    // Places stay free for SSH.
    let mut held = Vec::new();
    for _ in 0..MAX_CONN {
        let (ours, theirs) = UnixStream::pair().unwrap();
        stack.open_dialed(ours, 8080);
        held.push(theirs);
    }
    assert_eq!(stack.dialed(), dial::DIALED_MAX);
    let failed = stats_of(&stats).conns_failed;
    let (ours, _ssh) = UnixStream::pair().unwrap();
    stack.open(ours);
    assert_eq!(stats_of(&stats).conns_failed, failed);
}

/// A guest with another card that reaches out is not told that this one
/// does.
#[test]
fn beside_a_way_out_the_guest_gets_an_address_and_no_route() {
    for offer_route in [true, false] {
        let wire = Wire(Arc::new(Mutex::new(Vec::new())));
        let mut stack = Stack::new(
            Config {
                offer_route,
                ..Config::default()
            },
            Box::new(Wire(Arc::clone(&wire.0))),
            Arc::new(Mutex::new(Stats::default())),
        );
        let message = dhcp::client_message(3, GUEST_MAC, Some(GUEST));
        let mut packet = from_guest(GW, 17, &udp_bytes(68, 67, &message));
        packet[0..6].copy_from_slice(&[0xff; 6]);
        stack.frame_in(&packet);
        let frames = wire.take();
        let answer = &frames[0][14 + 20 + 8..];
        assert_eq!(&answer[16..20], &GUEST.octets());
        let mut route = None;
        let mut at = 240;
        while answer[at] != 255 {
            let len = usize::from(answer[at + 1]);
            if answer[at] == 3 {
                route = Some(answer[at + 2..at + 2 + len].to_vec());
            }
            at += 2 + len;
        }
        assert_eq!(route, offer_route.then(|| GW.octets().to_vec()));
    }
}

#[path = "ports_tests.rs"]
mod ports_tests;
#[path = "sweep_tests.rs"]
mod sweep_tests;
