//! Looks at every port: a running forwarder on one end of the card, a guest
//! made by hand on the other.

use std::collections::BTreeMap;

use super::super::ports::{PortProbe, PortSeen};
use super::super::sweep::SweepEnd;
use super::ports_tests::{Does, Machine};
use super::*;

const LIMIT: Duration = Duration::from_secs(60);

/// Fast enough for a test: the pace is for the packet filters of real guests.
fn quick() -> Config {
    Config {
        sweep_per_ms: 200,
        ..Config::default()
    }
}

#[test]
fn of_all_ports_those_that_take_a_connection_are_told() {
    // 8080 does not hear of the first segment, 9 of none, 25 is rejected by a
    // firewall, 81 answers what nobody asked.
    let mut asked: BTreeMap<u16, u32> = BTreeMap::new();
    let machine = Machine::ruled("sweep", true, 0, quick(), move |port| {
        let times = asked.entry(port).or_default();
        *times += 1;
        match port {
            1 | 22 | 65535 => Does::Takes,
            8080 if *times > 1 => Does::Takes,
            8080 | 9 => Does::Nothing,
            25 => Does::Says(13),
            81 => Does::Nonsense,
            _ => Does::Resets,
        }
    });
    let answer = machine.forwarder.ports().sweep(LIMIT, &|| true);
    assert_eq!(answer.end, SweepEnd::Whole);
    assert_eq!(answer.open, [1, 22, 8080, 65535]);
    assert_eq!((answer.refused, answer.silent), (65535 - 4 - 2, 2));
    // One port alone can be looked at afterwards, as before.
    let one = machine
        .forwarder
        .ports()
        .look(22, Duration::from_secs(5), &|| true);
    assert_eq!(one.seen, PortSeen::Open);
    assert_eq!(machine.forwarder.stats().conns_opened, 0);

    let sent = machine.sent();
    let to = |port: u16| sent.iter().filter(move |tcp| tcp.dport == port);
    assert_eq!(to(40).count(), 1, "one that refused is done with");
    assert_eq!(to(9).count(), 3);
    let open: Vec<u8> = to(1).map(|tcp| tcp.flags).collect();
    assert_eq!(open, [F_SYN, F_ACK, F_RST | F_ACK]);
    assert!(sent
        .iter()
        .all(|tcp| tcp.payload.is_empty() && tcp.dport != 0));
}

#[test]
fn silence_of_a_machine_that_is_not_there_is_not_silence_of_its_ports() {
    let machine = Machine::ruled("sweep-away", false, 0, quick(), |_| Does::Takes);
    let answer = machine
        .forwarder
        .ports()
        .sweep(Duration::from_millis(700), &|| true);
    assert_eq!(answer.end, SweepEnd::Nobody);
    assert!(answer.open.is_empty());
    drop(machine);
    // Its network comes up a little later.
    let machine = Machine::ruled("sweep-soon", true, 2, quick(), |port| match port {
        443 => Does::Takes,
        _ => Does::Resets,
    });
    let answer = machine.forwarder.ports().sweep(LIMIT, &|| true);
    assert_eq!((answer.end, answer.open), (SweepEnd::Whole, vec![443]));
}

#[test]
fn a_sweep_that_has_no_time_or_nobody_waiting_ends() {
    let slow = Config {
        sweep_per_ms: 1,
        ..Config::default()
    };
    let machine = Machine::ruled("sweep-end", true, 0, slow, |_| Does::Resets);
    let ports = machine.forwarder.ports();
    let answer = ports.sweep(Duration::from_millis(400), &|| true);
    assert_eq!(answer.end, SweepEnd::Short);
    assert!(answer.refused > 0 && answer.refused < 65535, "{answer:?}");
    let began = Instant::now();
    assert_eq!(ports.sweep(LIMIT, &|| false).end, SweepEnd::Ended);
    // The one nobody waits for does not keep the next one waiting.
    let next = ports.sweep(Duration::from_millis(300), &|| true);
    assert_eq!(next.end, SweepEnd::Short);
    std::thread::scope(|scope| {
        let sweeping = scope.spawn(|| ports.sweep(LIMIT, &|| true).end);
        std::thread::sleep(Duration::from_millis(100));
        drop(machine);
        assert_eq!(sweeping.join().unwrap(), SweepEnd::Ended);
    });
    assert_eq!(ports.sweep(LIMIT, &|| true).end, SweepEnd::Ended);
    assert!(began.elapsed() < Duration::from_secs(10));
}
