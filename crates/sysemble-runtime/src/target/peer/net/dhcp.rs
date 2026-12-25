//! The smallest DHCP server that gives a peer target its one address (MP
//! contract item 10): an offer for a discover, an acknowledgement for a
//! request of that address, a refusal for a request of any other. No name
//! server, no other option a guest could use to reach anything.

use std::net::Ipv4Addr;

/// What the guest's message was, as far as the server cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Discover,
    Request,
    Other(u8),
}

/// A message from a DHCP client, the parts the server reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: Kind,
    pub xid: [u8; 4],
    pub flags: [u8; 2],
    pub chaddr: [u8; 6],
    /// Option 50, when given.
    pub requested: Option<Ipv4Addr>,
    /// `ciaddr`, for a renewal.
    pub ciaddr: Ipv4Addr,
}

const MAGIC: [u8; 4] = [99, 130, 83, 99];
const BOOTP_LEN: usize = 236;

/// Read a client's message from the UDP payload; `None` for anything that
/// is not one.
pub fn parse(payload: &[u8]) -> Option<Message> {
    if payload.len() < BOOTP_LEN + 4 || payload[0] != 1 || payload[1] != 1 || payload[2] != 6 {
        return None;
    }
    if payload[BOOTP_LEN..BOOTP_LEN + 4] != MAGIC {
        return None;
    }
    let mut kind = None;
    let mut requested = None;
    let mut at = BOOTP_LEN + 4;
    while at < payload.len() {
        let code = payload[at];
        if code == 255 {
            break;
        }
        if code == 0 {
            at += 1;
            continue;
        }
        let len = *payload.get(at + 1)? as usize;
        let value = payload.get(at + 2..at + 2 + len)?;
        match (code, len) {
            (53, 1) => {
                kind = Some(match value[0] {
                    1 => Kind::Discover,
                    3 => Kind::Request,
                    other => Kind::Other(other),
                })
            }
            (50, 4) => requested = Some(Ipv4Addr::new(value[0], value[1], value[2], value[3])),
            _ => {}
        }
        at += 2 + len;
    }
    let mut xid = [0u8; 4];
    xid.copy_from_slice(&payload[4..8]);
    let mut flags = [0u8; 2];
    flags.copy_from_slice(&payload[10..12]);
    let mut chaddr = [0u8; 6];
    chaddr.copy_from_slice(&payload[28..34]);
    Some(Message {
        kind: kind?,
        xid,
        flags,
        chaddr,
        requested,
        ciaddr: Ipv4Addr::new(payload[12], payload[13], payload[14], payload[15]),
    })
}

/// What the server answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Offer,
    Ack,
    Nak,
}

/// Decide the answer to `message` for a server that gives out only
/// `address`. `None`: no answer (a message the server leaves alone).
pub fn decide(message: &Message, address: Ipv4Addr) -> Option<Answer> {
    match message.kind {
        Kind::Discover => Some(Answer::Offer),
        Kind::Request => {
            let wanted = message.requested.unwrap_or(message.ciaddr);
            Some(if wanted == address {
                Answer::Ack
            } else {
                Answer::Nak
            })
        }
        Kind::Other(_) => None,
    }
}

/// The lease the server gives, in seconds.
pub const LEASE_S: u32 = 86_400;

/// The BOOTP payload of an answer: `address` given (not for a refusal),
/// `server` as the server, the router and the only thing on the network.
pub fn answer(message: &Message, kind: Answer, address: Ipv4Addr, server: Ipv4Addr) -> Vec<u8> {
    let mut out = vec![0u8; BOOTP_LEN];
    out[0] = 2; // a reply
    out[1] = 1;
    out[2] = 6;
    out[4..8].copy_from_slice(&message.xid);
    out[10..12].copy_from_slice(&message.flags);
    if kind != Answer::Nak {
        out[16..20].copy_from_slice(&address.octets());
        out[20..24].copy_from_slice(&server.octets());
    }
    out[28..34].copy_from_slice(&message.chaddr);
    out.extend_from_slice(&MAGIC);
    let code = match kind {
        Answer::Offer => 2,
        Answer::Ack => 5,
        Answer::Nak => 6,
    };
    out.extend_from_slice(&[53, 1, code]);
    out.extend_from_slice(&[54, 4]);
    out.extend_from_slice(&server.octets());
    if kind != Answer::Nak {
        out.extend_from_slice(&[51, 4]);
        out.extend_from_slice(&LEASE_S.to_be_bytes());
        out.extend_from_slice(&[1, 4, 255, 255, 255, 0]);
        out.extend_from_slice(&[3, 4]);
        out.extend_from_slice(&server.octets());
    }
    out.push(255);
    // Some clients want at least the classic 300 bytes.
    while out.len() < 300 {
        out.push(0);
    }
    out
}

/// Take the gateway out of an [`answer`]: the guest gets an address on this
/// card and no way out by it.
pub fn without_route(answer: &mut Vec<u8>) {
    let mut at = BOOTP_LEN + MAGIC.len();
    while at + 1 < answer.len() && answer[at] != 255 {
        let end = at + 2 + usize::from(answer[at + 1]);
        if answer[at] == 3 && end <= answer.len() {
            answer.drain(at..end);
            answer.resize(answer.len().max(300), 0);
            return;
        }
        at = end;
    }
}

#[cfg(test)]
pub(crate) fn client_message(kind: u8, chaddr: [u8; 6], requested: Option<Ipv4Addr>) -> Vec<u8> {
    let mut out = vec![0u8; BOOTP_LEN];
    out[0] = 1;
    out[1] = 1;
    out[2] = 6;
    out[4..8].copy_from_slice(&[1, 2, 3, 4]);
    out[28..34].copy_from_slice(&chaddr);
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&[53, 1, kind]);
    if let Some(address) = requested {
        out.extend_from_slice(&[50, 4]);
        out.extend_from_slice(&address.octets());
    }
    out.push(255);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: [u8; 6] = [2, 0x33, 0, 0, 0, 2];
    const GIVEN: Ipv4Addr = Ipv4Addr::new(192, 168, 127, 2);
    const SERVER: Ipv4Addr = Ipv4Addr::new(192, 168, 127, 1);

    #[test]
    fn a_discover_is_offered_the_one_address_and_a_request_for_it_acknowledged() {
        let discover = parse(&client_message(1, MAC, None)).unwrap();
        assert_eq!(discover.kind, Kind::Discover);
        assert_eq!(discover.chaddr, MAC);
        assert_eq!(decide(&discover, GIVEN), Some(Answer::Offer));
        let offer = answer(&discover, Answer::Offer, GIVEN, SERVER);
        assert_eq!(offer[0], 2);
        assert_eq!(&offer[16..20], &GIVEN.octets());
        assert_eq!(&offer[4..8], &[1, 2, 3, 4]);
        assert_eq!(&offer[28..34], &MAC);
        let options = &offer[BOOTP_LEN + 4..];
        assert_eq!(&options[..3], &[53, 1, 2]);
        // No name server, no time server, nothing but the four.
        let codes: Vec<u8> = {
            let mut codes = Vec::new();
            let mut at = 0;
            while at < options.len() && options[at] != 255 {
                codes.push(options[at]);
                at += 2 + options[at + 1] as usize;
            }
            codes
        };
        assert_eq!(codes, vec![53, 54, 51, 1, 3]);

        // The same without a way out by this card.
        let mut routeless = offer.clone();
        without_route(&mut routeless);
        assert_eq!(routeless.len(), offer.len());
        let rest: Vec<u8> = offer[BOOTP_LEN + 4..]
            .windows(6)
            .position(|window| window[..2] == [3, 4])
            .map(|at| {
                let mut options = options.to_vec();
                options.drain(at..at + 6);
                options.resize(options.len() + 6, 0);
                options
            })
            .unwrap();
        assert_eq!(&routeless[BOOTP_LEN + 4..], &rest[..]);

        let request = parse(&client_message(3, MAC, Some(GIVEN))).unwrap();
        assert_eq!(decide(&request, GIVEN), Some(Answer::Ack));
        let other = parse(&client_message(3, MAC, Some(Ipv4Addr::new(10, 0, 0, 9)))).unwrap();
        assert_eq!(decide(&other, GIVEN), Some(Answer::Nak));
        let nak = answer(&other, Answer::Nak, GIVEN, SERVER);
        assert_eq!(&nak[16..20], &[0, 0, 0, 0]);
        let release = parse(&client_message(7, MAC, None)).unwrap();
        assert_eq!(decide(&release, GIVEN), None);
    }

    #[test]
    fn what_is_not_a_client_message_is_not_read() {
        assert!(parse(&[]).is_none());
        let mut reply = client_message(1, MAC, None);
        reply[0] = 2;
        assert!(parse(&reply).is_none());
        let mut no_magic = client_message(1, MAC, None);
        no_magic[BOOTP_LEN] = 0;
        assert!(parse(&no_magic).is_none());
        // An option that runs past the end.
        let mut cut = client_message(1, MAC, None);
        cut.pop();
        cut.extend_from_slice(&[12, 40, 1, 2]);
        assert!(parse(&cut).is_none());
    }
}
