//! A guest played on the other end of a stand-in peer target's network card,
//! for the tests that need one that answers.

use std::os::unix::net::UnixDatagram;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn sum(data: &[u8]) -> u32 {
    data.chunks(2)
        .map(|pair| u32::from(pair[0]) << 8 | u32::from(*pair.get(1).unwrap_or(&0)))
        .sum()
}

fn fold(mut sum: u32) -> [u8; 2] {
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    (!(sum as u16)).to_be_bytes()
}

/// The guest behind a peer target's card, on `wire`: it answers address
/// resolution, takes connections to the ports `open` and sends back what it
/// gets, and resets those to any other. No frame is lost here, so nothing is
/// repeated.
pub fn play_guest(wire: UnixDatagram, open: &[u16], stop: Arc<AtomicBool>) {
    const MAC: [u8; 6] = [0x02, 0x33, 0, 0, 0, 2];
    const GATEWAY: [u8; 6] = [0x02, 0x33, 0, 0, 0, 1];
    const US: [u8; 4] = [192, 168, 127, 2];
    const THEM: [u8; 4] = [192, 168, 127, 1];
    let send = |segment: Vec<u8>| {
        let mut pseudo = [US, THEM].concat();
        pseudo.extend_from_slice(&[0, 6]);
        pseudo.extend_from_slice(&(segment.len() as u16).to_be_bytes());
        let mut segment = segment;
        let check = fold(sum(&pseudo) + sum(&segment));
        segment[16..18].copy_from_slice(&check);
        let mut ip = vec![0x45, 0];
        ip.extend_from_slice(&((20 + segment.len()) as u16).to_be_bytes());
        ip.extend_from_slice(&[0, 1, 0x40, 0, 64, 6, 0, 0]);
        ip.extend_from_slice(&US);
        ip.extend_from_slice(&THEM);
        let check = fold(sum(&ip));
        ip[10..12].copy_from_slice(&check);
        let frame = [&GATEWAY[..], &MAC, &[8, 0], &ip, &segment].concat();
        let _ = wire.send(&frame);
    };
    wire.set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let mut buffer = vec![0u8; 65536];
    while !stop.load(Ordering::SeqCst) {
        let Ok(n) = wire.recv(&mut buffer) else {
            continue;
        };
        let frame = &buffer[..n];
        if frame[12..14] == [8, 6] {
            if frame[21] == 1 && frame[38..42] == US {
                let mut arp = [&GATEWAY[..], &MAC, &[8, 6, 0, 1, 8, 0, 6, 4, 0, 2]].concat();
                arp.extend([&MAC[..], &US, &GATEWAY, &THEM].concat());
                arp.resize(60, 0);
                let _ = wire.send(&arp);
            }
            continue;
        }
        let ip = &frame[14..];
        if frame[12..14] != [8, 0] || ip[9] != 6 {
            continue;
        }
        let total = usize::from(u16::from_be_bytes([ip[2], ip[3]]));
        let tcp = &ip[20..total];
        let word = |at: usize| u32::from_be_bytes(tcp[at..at + 4].try_into().unwrap());
        let (seq, ack, flags) = (word(4), word(8), tcp[13]);
        let data = &tcp[usize::from(tcp[12] >> 4) * 4..];
        let to = u16::from_be_bytes([tcp[2], tcp[3]]);
        let answer = |seq: u32, ack: u32, flags: u8, data: &[u8]| {
            let mut out = [&tcp[2..4], &tcp[0..2]].concat();
            out.extend_from_slice(&seq.to_be_bytes());
            out.extend_from_slice(&ack.to_be_bytes());
            out.extend_from_slice(&[0x50, flags, 0xff, 0xff, 0, 0, 0, 0]);
            out.extend_from_slice(data);
            send(out);
        };
        const FIN: u8 = 1;
        const SYN: u8 = 2;
        const RST: u8 = 4;
        const ACK: u8 = 16;
        if flags & RST != 0 {
            continue;
        }
        if flags & SYN != 0 {
            if open.contains(&to) {
                answer(1000, seq.wrapping_add(1), SYN | ACK, &[]);
            } else {
                answer(0, seq.wrapping_add(1), RST | ACK, &[]);
            }
            continue;
        }
        let end = seq.wrapping_add(data.len() as u32);
        if !data.is_empty() {
            answer(ack, end, ACK, data);
        }
        if flags & FIN != 0 {
            let sent = ack.wrapping_add(data.len() as u32);
            answer(sent, end.wrapping_add(1), ACK | FIN, &[]);
        }
    }
}
