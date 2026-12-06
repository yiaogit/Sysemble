//! What is done to a running target from outside it (contract N6, N7;
//! design 0008 §8.5, §8.6), on the stand-in driver: links, disks that
//! fail, the balloon, the clock, and what `target.status` says of them.

use std::path::PathBuf;

use serde_json::json;
use sysemble_api::{ErrorCode, LinkConditions, TargetState};

use super::*;
use crate::target::change::{ClockChange, LinkChange};
use crate::target::fake::FakeTarget;
use crate::target::launch::in_workspace;
use crate::target::roster::{NetworkBook, NetworkEntry};
use crate::target::store::MadeBy;

const DEFINITION: &str = "apiVersion: sysemble.dev/target/v2\nimage: out/disk.img\narch: x86_64\nmemory_mb: 1024\ndisks:\n  - {size_gb: 2}\n  - {image: out/seed.img, readonly: true}\nnetworks:\n  - {name: lan}\naccess:\n  ssh:\n    user: dev\n    key: keys/id\n";

struct Bench {
    root: PathBuf,
    driver: FakeTarget,
    book: NetworkBook,
}

impl Bench {
    fn new(tag: &str) -> Bench {
        let root = std::env::temp_dir().join(format!(
            "sysemble-service-m3-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        Bench {
            root,
            driver: FakeTarget::new(),
            book: NetworkBook {
                version: 1,
                networks: vec![NetworkEntry {
                    name: "lan".into(),
                    subnet: "10.80.0.0/24".into(),
                    id: 1,
                    attach: false,
                    made_by: MadeBy::Agent,
                }],
            },
        }
    }

    fn target(&self) -> Target<'_> {
        Target {
            name: "dev",
            store: TargetStore::new(&self.root.join("targets/dev"), "server").named("server"),
            driver: &self.driver,
        }
    }

    fn up(&self) {
        let mut placement = Placement::alone(4096, &in_workspace);
        placement.networks = &self.book;
        self.target()
            .up_placed(DEFINITION.as_bytes(), &placement, MadeBy::Agent)
            .unwrap();
    }

    fn placement(&self) -> Placement<'_> {
        let mut placement = Placement::alone(4096, &in_workspace);
        placement.networks = &self.book;
        placement
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn delay(ms: u32) -> LinkConditions {
    serde_json::from_value(json!({"delay_ms": ms})).unwrap()
}

#[test]
fn conditions_are_set_read_back_reported_and_gone_after_a_restart() {
    let bench = Bench::new("link");
    bench.up();
    let target = bench.target();
    let changed = target
        .link_change("lan", &LinkChange::Set(delay(100)))
        .unwrap();
    assert_eq!(changed.interface.conditions, Some(delay(100)));
    assert!(
        changed
            .qdisc
            .iter()
            .filter(|line| line.contains("netem"))
            .count()
            == 2
    );
    let changed = target.link_change("lan", &LinkChange::Unplug).unwrap();
    // The conditions stay while the cable is out (N6).
    assert!(changed.interface.unplugged);
    assert_eq!(changed.interface.conditions, Some(delay(100)));
    let status = target.status().unwrap();
    assert_eq!(status.interfaces.len(), 1);
    assert_eq!(status.interfaces[0].net, "lan");
    assert!(status.interfaces[0].unplugged);
    assert_eq!(status.interfaces[0].conditions, Some(delay(100)));
    assert_eq!(
        status.interfaces[0].mac,
        sysemble_api::default_mac("server", "lan")
    );

    // Gone with the emulator (N6): stopped, and started again.
    target.down(true).unwrap();
    let stopped = target.status().unwrap();
    assert!(!stopped.interfaces[0].unplugged);
    assert_eq!(stopped.interfaces[0].conditions, None);
    target.up_again_placed(None, &bench.placement()).unwrap();
    let again = target.status().unwrap();
    assert_eq!(again.interfaces[0].conditions, None);
    assert!(!again.interfaces[0].unplugged);

    let cleared = target.link_change("lan", &LinkChange::Clear).unwrap();
    assert_eq!(cleared.interface.conditions, None);
}

#[test]
fn a_link_change_is_refused_off_the_network_empty_or_on_a_stopped_target() {
    let bench = Bench::new("link-refused");
    bench.up();
    let target = bench.target();
    let off = target
        .link_change("wan", &LinkChange::Set(delay(5)))
        .unwrap_err();
    assert_eq!(off.code, ErrorCode::SysembleInvalidArgument);
    let empty = target
        .link_change("lan", &LinkChange::Set(LinkConditions::default()))
        .unwrap_err();
    assert_eq!(empty.code, ErrorCode::SysembleInvalidArgument);
    let too_much = target
        .link_change(
            "lan",
            &LinkChange::Set(
                serde_json::from_value(json!({"delay_ms": 10, "jitter_ms": 20})).unwrap(),
            ),
        )
        .unwrap_err();
    assert_eq!(too_much.code, ErrorCode::SysembleInvalidArgument);
    target.down(true).unwrap();
    let stopped = target.link_change("lan", &LinkChange::Unplug).unwrap_err();
    assert_eq!(stopped.code, ErrorCode::SysembleTargetExited);
    assert!(stopped.next.as_deref().unwrap().contains("--name server"));
}

#[test]
fn writes_fail_on_a_writable_disk_only() {
    let bench = Bench::new("disk");
    bench.up();
    let target = bench.target();
    assert_eq!(target.disk_error(0, true).unwrap(), [0]);
    assert_eq!(target.disk_error(1, true).unwrap(), [0, 1]);
    assert_eq!(target.status().unwrap().disk_errors, [0, 1]);
    assert_eq!(target.disk_error(0, false).unwrap(), [1]);
    // The second disk is an existing image: read-only.
    assert_eq!(
        target.disk_error(2, true).unwrap_err().code,
        ErrorCode::SysembleInvalidArgument
    );
    assert_eq!(
        target.disk_error(9, true).unwrap_err().code,
        ErrorCode::SysembleInvalidArgument
    );
    target.down(true).unwrap();
    assert_eq!(
        target.disk_error(0, true).unwrap_err().code,
        ErrorCode::SysembleTargetExited
    );
}

#[test]
fn the_balloon_is_asked_read_and_reported_within_its_bounds() {
    let bench = Bench::new("balloon");
    bench.driver.set_balloon_step(Some(256));
    bench.up();
    let target = bench.target();
    assert_eq!(target.status().unwrap().balloon, None);
    assert_eq!(target.balloon(Some(512)).unwrap(), 1024);
    assert_eq!(target.balloon(None).unwrap(), 768);
    let status = target.status().unwrap();
    let balloon = status.balloon.unwrap();
    assert_eq!((balloon.target_mb, balloon.actual_mb), (512, 768));
    for wrong in [127, 1025] {
        assert_eq!(
            target.balloon(Some(wrong)).unwrap_err().code,
            ErrorCode::SysembleInvalidArgument,
            "{wrong}"
        );
    }
    target.down(true).unwrap();
    assert_eq!(target.status().unwrap().balloon, None);
}

#[test]
fn the_clock_of_a_stopped_target_is_moved_and_kept() {
    let bench = Bench::new("clock");
    bench.up();
    let target = bench.target();
    // A clock that reads real time is not reported (and has no `-rtc base`).
    assert_eq!(target.status().unwrap().clock_offset_ms, None);
    let running = target.clock_change(&ClockChange::By(60)).unwrap_err();
    assert_eq!(running.code, ErrorCode::SysembleBusy);
    assert!(running.next.as_deref().unwrap().contains("--keep"));
    target.down(true).unwrap();
    assert_eq!(target.clock_change(&ClockChange::By(60)).unwrap(), 60_000);
    assert_eq!(target.clock_change(&ClockChange::By(-30)).unwrap(), 30_000);
    assert_eq!(bench.driver.clock_offset_ms(), Some(30_000));
    assert_eq!(target.status().unwrap().clock_offset_ms, Some(30_000));
    let far = target
        .clock_change(&ClockChange::By(4_000_000_000))
        .unwrap_err();
    assert_eq!(far.code, ErrorCode::SysembleInvalidArgument);
}

#[test]
fn a_paused_target_is_reported_paused_with_its_reason() {
    let bench = Bench::new("paused");
    bench.up();
    bench.driver.pause();
    let status = bench.target().status().unwrap();
    assert_eq!(status.state, TargetState::Paused);
    assert_eq!(
        status.paused_reason,
        Some(sysemble_api::PausedReason::IoError)
    );
}

#[test]
fn clocks_moved_before_creation_go_into_the_first_launch() {
    let bench = Bench::new("clock-first");
    let mut placement = bench.placement();
    placement.clocks = vec![
        ClockChange::To("2030-01-01T00:00:00Z".into()),
        ClockChange::By(3600),
    ];
    let before = crate::target::launch::now_ms();
    bench
        .target()
        .up_placed(DEFINITION.as_bytes(), &placement, MadeBy::Check)
        .unwrap();
    let offset = bench.driver.clock_offset_ms().unwrap();
    let expected = 1_893_456_000_000 + 3_600_000 - before;
    assert!((offset - expected).abs() < 60_000, "{offset} vs {expected}");
}
