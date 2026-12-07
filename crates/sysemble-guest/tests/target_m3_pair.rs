//! The host side of M3 (design 0008 §8) against the real tool and a real
//! emulator: the launch description the host writes, and every subcommand
//! the host calls, read back the way the host reads them.
//!
//! Ignored unless asked for, like `target_real_emulator`: they need
//! `qemu-system-x86_64`, `qemu-img` and the legacy firmware. The second
//! test also needs root and `ip`, and makes a bridge, a namespace and a tap
//! (all named `sx…`, all removed at the end). Where the kernel has netem it
//! also sets, reads back and clears link conditions; CI sets
//! `SYSEMBLE_REQUIRE_LINK_CONDITIONS=1` so that a missing root, `ip` or netem
//! fails instead of skipping:
//!
//! ```text
//! cargo test -p sysemble-guest --test target_m3_pair -- --ignored
//! ```
#![cfg(target_os = "linux")]

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use support::TempDir;
use sysemble_runtime::exec::{CapturedOutput, ExecError};
use sysemble_runtime::target::change::{LinkChange, ProbeOutcome};
use sysemble_runtime::target::driver::{
    DriverErrorKind, NetUp, StatusReport, StopReason, TargetDriver,
};
use sysemble_runtime::target::exchange::Exchange;
use sysemble_runtime::target::launch::{clock_offset_ms, now_ms, translate, Instance, Seat};
use sysemble_runtime::target::roster::{bridge_of, tap_of, NetworkEntry};
use sysemble_runtime::target::service::parse_definition;
use sysemble_runtime::target::store::MadeBy;
use sysemble_runtime::target::{GuestDriver, LaunchNic, PresentStatus, ToolRunner};

/// Runs the built tool on this machine: `target …` and `net …`.
struct Local;

fn run(group: &str, args: &[String]) -> Result<CapturedOutput, ExecError> {
    let output = Command::new(support::bin())
        .arg(group)
        .args(args)
        .output()
        .map_err(|error| ExecError::Failed(error.to_string()))?;
    Ok(CapturedOutput {
        exit_code: output.status.code().unwrap_or(-1),
        stdout: output.stdout,
    })
}

impl ToolRunner for Local {
    fn run(&self, args: &[String], _timeout: Duration) -> Result<CapturedOutput, ExecError> {
        run("target", args)
    }

    fn run_net(&self, args: &[String], _timeout: Duration) -> Result<CapturedOutput, ExecError> {
        run("net", args)
    }
}

struct Bench {
    dir: TempDir,
    driver: GuestDriver,
    instance: Instance,
}

impl Bench {
    fn new(label: &str) -> Bench {
        let dir = TempDir::new(label);
        dir.mkdir("ctl");
        let exchange_dir = dir.join("ctl/target");
        let exchange = Exchange::open(dir.path(), "ctl", "target", exchange_dir.to_str().unwrap())
            .expect("open the exchange directory");
        let state_dir = dir.join("state");
        let driver =
            GuestDriver::new(Box::new(Local), exchange).with_state_dir(state_dir.to_str().unwrap());
        Bench {
            dir,
            driver,
            instance: Instance::generate(),
        }
    }

    /// A blank main disk and the definition the host would be given, read
    /// the way the host reads one.
    fn definition(
        &self,
        extra: serde_json::Value,
    ) -> sysemble_runtime::target::service::Definition {
        let main = self.dir.join("main.raw");
        std::fs::File::create(&main)
            .unwrap()
            .set_len(64 * 1024 * 1024)
            .unwrap();
        let mut value = serde_json::json!({
            "apiVersion": "sysemble.dev/target/v2",
            "image": "main.raw",
            "arch": "x86_64",
            "firmware": "bios",
            "cpus": 1,
            "memory_mb": 256,
            "display": false,
            "disks": [{"size_gb": 1}]
        });
        for (key, item) in extra.as_object().unwrap() {
            value[key] = item.clone();
        }
        parse_definition(value.to_string().as_bytes()).expect("a definition")
    }

    fn place(&self) -> impl Fn(&str) -> String + '_ {
        move |relative: &str| self.dir.join(relative).to_string_lossy().into_owned()
    }

    fn status(&self) -> PresentStatus {
        match self.driver.status(&self.instance).expect("status") {
            StatusReport::Present(status) => status,
            StatusReport::Absent => panic!("the target is gone"),
        }
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = self.driver.down(&self.instance, false, StopReason::Down);
    }
}

fn base_of(argv: &[String]) -> Option<String> {
    argv.iter()
        .position(|arg| arg == "-rtc")
        .and_then(|at| argv.get(at + 1))
        .cloned()
}

#[test]
#[ignore = "needs qemu-system-x86_64, qemu-img and the legacy firmware"]
fn the_host_side_drives_every_m3_subcommand_of_the_real_tool() {
    let bench = Bench::new("m3-pair");
    let definition = bench.definition(serde_json::json!({"clock": {"offset_s": 3600}}));
    let place = bench.place();
    let seat = Seat {
        slot: 1,
        nics: Vec::new(),
        clock_offset_ms: clock_offset_ms(&definition, now_ms()),
    };
    let launch = translate(&definition, &bench.instance, &place, &seat);
    assert_eq!(launch.version, 2);
    let up = bench.driver.up(&launch).expect("up");
    let argv = &up.emulator.argv;
    assert!(
        argv.iter()
            .any(|arg| arg == "virtio-balloon-pci,id=balloon0"),
        "{argv:?}"
    );
    assert!(
        argv.iter().any(|arg| arg.contains("node-name=d0-fmt")),
        "{argv:?}"
    );
    assert!(
        argv.iter().any(|arg| arg.contains("node-name=d1-fmt")),
        "{argv:?}"
    );
    let first_base = base_of(argv).expect("an -rtc base for an offset of an hour");

    let status = bench.status();
    assert!(status.running && !status.paused);
    assert_eq!(status.balloon_mb, Some(256));
    assert!(status.disk_errors.is_empty() && status.links.is_empty());

    // Writes fail on the main disk and the blank one, and no longer.
    assert!(bench
        .driver
        .disk_error(&bench.instance, 0, true)
        .expect("on"));
    assert!(bench
        .driver
        .disk_error(&bench.instance, 1, true)
        .expect("on"));
    assert_eq!(bench.status().disk_errors, [0, 1]);
    assert!(!bench
        .driver
        .disk_error(&bench.instance, 0, false)
        .expect("off"));
    assert_eq!(bench.status().disk_errors, [1]);
    // The same again is nothing.
    assert!(!bench
        .driver
        .disk_error(&bench.instance, 0, false)
        .expect("off again"));

    // No balloon driver under the firmware: asked, it stays where it is.
    let asked = bench
        .driver
        .balloon(&bench.instance, Some(128))
        .expect("ask");
    assert_eq!(asked, 256);
    assert_eq!(
        bench.driver.balloon(&bench.instance, None).expect("read"),
        256
    );

    // The clock of a running target cannot be moved.
    let running = bench.driver.clock(&bench.instance, 0).unwrap_err();
    assert_eq!(running.kind, DriverErrorKind::Running);

    bench
        .driver
        .down(&bench.instance, true, StopReason::Down)
        .expect("down --keep");
    assert_eq!(
        bench
            .driver
            .clock(&bench.instance, 7_200_000)
            .expect("clock"),
        7_200_000
    );
    let again = bench.driver.resume(&bench.instance).expect("up again");
    let second_base = base_of(&again.emulator.argv).expect("an -rtc base");
    assert!(second_base > first_base, "{first_base} then {second_base}");
}

fn have_root_and_ip() -> bool {
    let root = Command::new("id")
        .arg("-u")
        .output()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).trim() == "0");
    let ip = ["/usr/sbin/ip", "/sbin/ip", "/usr/bin/ip"]
        .iter()
        .any(|path| Path::new(path).exists());
    root && ip
}

/// CI sets this so that a runner without netem fails instead of skipping.
fn require_link_conditions() -> bool {
    std::env::var_os("SYSEMBLE_REQUIRE_LINK_CONDITIONS").is_some_and(|value| value == "1")
}

/// Whether the kernel can make a netem qdisc: tried on a throwaway bridge.
fn netem_available() -> bool {
    let name = format!("sxnt{}", std::process::id() % 100_000);
    let made = Command::new("ip")
        .args(["link", "add", &name, "type", "bridge"])
        .status()
        .is_ok_and(|status| status.success());
    if !made {
        return false;
    }
    let netem = Command::new("tc")
        .args([
            "qdisc", "add", "dev", &name, "root", "netem", "delay", "1ms",
        ])
        .status()
        .is_ok_and(|status| status.success());
    let _ = Command::new("ip").args(["link", "del", &name]).status();
    netem
}

/// Removes the network when the test ends, however it ends.
struct Network<'a>(&'a GuestDriver, u8);

impl Drop for Network<'_> {
    fn drop(&mut self) {
        let _ = self.0.net_down(self.1);
    }
}

#[test]
#[ignore = "needs root, ip, qemu-system-x86_64, qemu-img and the legacy firmware"]
fn a_network_a_tap_the_cable_and_the_probe_with_the_real_tool() {
    if !have_root_and_ip() {
        assert!(
            !require_link_conditions(),
            "SYSEMBLE_REQUIRE_LINK_CONDITIONS=1 but this run has no root or no ip"
        );
        eprintln!("skipped: needs root and ip");
        return;
    }
    let bench = Bench::new("m3-pair-net");
    let state: PathBuf = bench.dir.join("net-state");
    std::env::set_var("SYSEMBLE_TARGET_NET_DIR", &state);
    let id = 4;
    // The host's own reading of a subnet, as `networks.json` holds one.
    let subnet = NetworkEntry {
        name: "lan".into(),
        subnet: "10.87.0.0/24".into(),
        id,
        attach: true,
        made_by: MadeBy::Agent,
    }
    .subnet()
    .unwrap();
    let made = bench
        .driver
        .net_up(&NetUp {
            id,
            subnet,
            attach: true,
        })
        .expect("net up");
    let _network = Network(&bench.driver, id);
    assert_eq!(made.bridge, bridge_of(id));
    assert_eq!(made.probe.to_string(), "10.87.0.253");
    assert_eq!(
        made.workspace.map(|a| a.to_string()).as_deref(),
        Some("10.87.0.254")
    );
    // Asked again, nothing is made.
    let again = bench
        .driver
        .net_up(&NetUp {
            id,
            subnet,
            attach: true,
        })
        .expect("net up again");
    assert!(again.created.is_empty(), "{:?}", again.created);

    let definition = bench.definition(serde_json::json!({"networks": [{"name": "lan"}]}));
    let place = bench.place();
    let seat = Seat {
        slot: 3,
        nics: vec![LaunchNic {
            net: "lan".into(),
            tap: tap_of(3, 1),
            bridge: bridge_of(id),
            mac: definition.mac_on("pair", "lan").unwrap(),
        }],
        clock_offset_ms: 0,
    };
    let launch = translate(&definition, &bench.instance, &place, &seat);
    bench.driver.up(&launch).expect("up on the network");
    let status = bench.status();
    assert_eq!(status.links.len(), 1);
    assert!(!status.links[0].unplugged);

    let unplugged = bench
        .driver
        .link(&bench.instance, 1, &LinkChange::Unplug)
        .expect("unplug");
    assert!(unplugged.unplugged);
    assert!(bench.status().links[0].unplugged);
    let plugged = bench
        .driver
        .link(&bench.instance, 1, &LinkChange::Plug)
        .expect("plug");
    assert!(!plugged.unplugged);

    // Link conditions, read back from `tc` the way the host reads them: both
    // directions put one netem on the tap and one on the ifb behind it.
    if require_link_conditions() || netem_available() {
        let both = bench
            .driver
            .link(
                &bench.instance,
                1,
                &LinkChange::Set(
                    serde_json::from_value(serde_json::json!({
                        "delay_ms": 100, "jitter_ms": 10, "loss_pct": 5, "direction": "both"
                    }))
                    .unwrap(),
                ),
            )
            .expect("set both ways");
        let netem: Vec<&String> = both
            .qdisc
            .iter()
            .filter(|line| line.contains("netem"))
            .collect();
        assert_eq!(netem.len(), 2, "{:?}", both.qdisc);
        assert!(
            netem
                .iter()
                .all(|line| line.contains("delay 100ms") && line.contains("loss 5%")),
            "{:?}",
            both.qdisc
        );
        assert!(bench.status().links[0].conditions);
        // One way replaces both: only the tap keeps a netem.
        let to = bench
            .driver
            .link(
                &bench.instance,
                1,
                &LinkChange::Set(
                    serde_json::from_value(serde_json::json!({
                        "delay_ms": 50, "direction": "to"
                    }))
                    .unwrap(),
                ),
            )
            .expect("set one way");
        let netem: Vec<&String> = to
            .qdisc
            .iter()
            .filter(|line| line.contains("netem"))
            .collect();
        assert_eq!(netem.len(), 1, "{:?}", to.qdisc);
        assert!(netem[0].contains("delay 50ms"), "{:?}", to.qdisc);
        let cleared = bench
            .driver
            .link(&bench.instance, 1, &LinkChange::Clear)
            .expect("clear");
        assert!(
            !cleared.qdisc.iter().any(|line| line.contains("netem")),
            "{:?}",
            cleared.qdisc
        );
        assert!(!bench.status().links[0].conditions);
    } else {
        eprintln!("skipped the link conditions: this kernel has no netem");
    }

    // The workspace's address on the bridge listens on nothing.
    let refused = bench
        .driver
        .net_probe(
            id,
            "10.87.0.254".parse().unwrap(),
            9,
            Duration::from_secs(3),
        )
        .expect("probe the workspace");
    assert_eq!(refused.outcome, ProbeOutcome::Refused);
    // Nobody has this address.
    let nobody = bench
        .driver
        .net_probe(id, "10.87.0.77".parse().unwrap(), 9, Duration::from_secs(1))
        .expect("probe nobody");
    assert!(
        matches!(
            nobody.outcome,
            ProbeOutcome::Timeout | ProbeOutcome::Unreachable
        ),
        "{nobody:?}"
    );

    // The network cannot go while the target is on it.
    let busy = bench.driver.net_down(id).unwrap_err();
    assert_eq!(busy.kind, DriverErrorKind::Running);
    bench
        .driver
        .down(&bench.instance, false, StopReason::Down)
        .expect("down");
    bench.driver.net_down(id).expect("net down");
}
