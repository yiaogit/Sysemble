//! M3 driver pieces: launch version 2, networks, taps, links, write errors,
//! balloon and clock.
#![cfg(target_os = "linux")]

mod support;

use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;

use serde_json::{json, Value};
use support::target::{error_code, json as json_run, Target};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn fake_tools(target: &mut Target) {
    target.set_env("SYSEMBLE_TARGET_IP", fixture("fake-ip.py"));
    target.set_env("SYSEMBLE_TARGET_TC", fixture("fake-tc.py"));
    target.set_env("FAKE_IP_STATE", target.dir.join("fake-ip.json"));
    target.set_env("FAKE_IP_LOG", target.dir.join("fake-ip.log"));
    target.set_env("FAKE_TC_STATE", target.dir.join("fake-tc.json"));
    target.set_env("FAKE_TC_LOG", target.dir.join("fake-tc.log"));
    target.set_env("FAKE_TARGET_QMP_LOG", target.dir.join("fake-qmp.log"));
    target.set_env("SYSEMBLE_TARGET_NET_DIR", target.dir.join("net-state"));
    target.set_env("SYSEMBLE_TARGET_IP_FORWARD", "0");
}

fn empty_ip_state(target: &Target, bridges: &[&str]) {
    let mut links = serde_json::Map::new();
    for bridge in bridges {
        links.insert((*bridge).to_string(), json!({}));
    }
    fs::write(
        target.dir.join("fake-ip.json"),
        serde_json::to_vec(&json!({
            "links": links,
            "namespaces": [],
            "addresses": {},
        }))
        .unwrap(),
    )
    .unwrap();
}

fn v2_launch(target: &Target, clock_offset_ms: i64, nics: Value) -> PathBuf {
    let main = target.write("main.img", b"raw\n");
    let value = json!({
        "version": 2,
        "instance": target.instance,
        "arch": "x86_64",
        "firmware": "bios",
        "cpus": 2,
        "memory_mb": 2048,
        "display": true,
        "main": {"path": main.to_string_lossy(), "media": "disk"},
        "disks": [],
        "nics": nics,
        "clock_offset_ms": clock_offset_ms,
    });
    let path = target.dir.join("launch-v2.json");
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    path
}

fn start_v2(label: &str) -> (Target, PathBuf) {
    let mut target = Target::new(label);
    fake_tools(&mut target);
    empty_ip_state(&target, &["sxb-1"]);
    let launch = v2_launch(
        &target,
        0,
        json!([{"net":"lan","tap":"sxt-1-1","bridge":"sxb-1","mac":"52:54:00:12:34:56"}]),
    );
    let run = target.up_new(&launch);
    assert_eq!(run.code(), 0, "up={} {}", run.stdout, run.stderr);
    (target, launch)
}

fn call(target: &Target, args: &[&str]) -> support::Run {
    target.run_os(&target.args(args[0], &args[1..]))
}

fn assert_ok(run: &support::Run) -> Value {
    assert_eq!(run.code(), 0, "stdout={} stderr={}", run.stdout, run.stderr);
    assert_eq!(run.stdout.lines().count(), 1, "{}", run.stdout);
    json_run(run)
}

#[test]
fn v2_command_line_has_three_part_disks_balloon_tap_and_rtc() {
    let mut target = Target::new("m3-v2-argv");
    fake_tools(&mut target);
    empty_ip_state(&target, &["sxb-1"]);
    let launch = v2_launch(
        &target,
        1000,
        json!([{"net":"lan","tap":"sxt-1-1","bridge":"sxb-1","mac":"52:54:00:12:34:56"}]),
    );
    let run = target.up_new(&launch);
    assert_eq!(run.code(), 0, "{}", run.stdout);
    let args = target.last_args_with_program(&target.emulator_x86);
    let joined = args.join("\n");
    let state = target.state_dir.to_string_lossy();
    assert!(joined.contains(&format!(
        "driver=file,node-name=d0-file,filename={state}/overlay.qcow2"
    )));
    assert!(joined.contains("driver=qcow2,node-name=d0-fmt,file=d0-file"));
    assert!(joined.contains("driver=raw,node-name=d0,file=d0-fmt"));
    assert!(joined.contains("virtio-blk-pci,drive=d0,bootindex=0"));
    assert!(args
        .iter()
        .any(|arg| arg == "virtio-balloon-pci,id=balloon0"));
    assert!(args.iter().any(|arg| arg == "user,id=net0,restrict=on"));
    assert!(args
        .iter()
        .any(|arg| arg == "tap,id=nic1,ifname=sxt-1-1,script=no,downscript=no"));
    assert!(args
        .iter()
        .any(|arg| arg == "virtio-net-pci,netdev=nic1,mac=52:54:00:12:34:56"));
    assert!(args.iter().any(|arg| arg.starts_with("base=")), "{args:?}");
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn v2_without_a_clock_offset_does_not_add_rtc() {
    let (target, _) = start_v2("m3-v2-no-rtc");
    let args = target.last_args_with_program(&target.emulator_x86);
    assert!(!args.iter().any(|arg| arg == "-rtc"), "{args:?}");
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn v2_rejects_bad_ssh_host_ports_nics_and_clock_offsets() {
    let target = Target::new("m3-v2-invalid");
    for (name, mutate) in [
        (
            "host-port",
            Box::new(|value: &mut Value| value["ssh_host_port"] = json!(2221))
                as Box<dyn Fn(&mut Value)>,
        ),
        (
            "tap",
            Box::new(|value: &mut Value| value["nics"][0]["tap"] = json!("bad")),
        ),
        (
            "mac",
            Box::new(|value: &mut Value| value["nics"][0]["mac"] = json!("01:00:00:00:00:00")),
        ),
        (
            "clock",
            Box::new(|value: &mut Value| value["clock_offset_ms"] = json!(9_999_999_999_999i64)),
        ),
    ] {
        let main = target.write("main.img", b"raw\n");
        let mut value = json!({
            "version": 2,
            "instance": target.instance,
            "arch": "x86_64",
            "firmware": "bios",
            "cpus": 2,
            "memory_mb": 2048,
            "display": true,
            "main": {"path": main.to_string_lossy(), "media": "disk"},
            "disks": [],
            "nics": [{"net":"lan","tap":"sxt-1-1","bridge":"sxb-1","mac":"52:54:00:12:34:56"}],
        });
        mutate(&mut value);
        let path = target.dir.join(&format!("bad-{name}.json"));
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let run = target.up_new(&path);
        assert_eq!(error_code(&run), "invalid", "{name}: {}", run.stdout);
    }
}

#[test]
fn clock_can_be_moved_while_stopped_and_is_used_on_resume() {
    let (target, _) = start_v2("m3-clock");
    assert_eq!(target.down(true, None).code(), 0);
    let run = call(&target, &["clock", "--offset-ms", "2500"]);
    let value = assert_ok(&run);
    assert_eq!(value["clock_offset_ms"], 2500);
    let launch: Value =
        serde_json::from_slice(&fs::read(target.state_dir.join("launch.json")).unwrap()).unwrap();
    assert_eq!(launch["clock_offset_ms"], 2500);
    assert_eq!(target.up_resume().code(), 0);
    let args = target.last_args_with_program(&target.emulator_x86);
    assert!(args.iter().any(|arg| arg == "-rtc"), "{args:?}");
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn link_set_clear_and_unplug_are_read_back() {
    let (target, _) = start_v2("m3-link");
    let set = assert_ok(&call(
        &target,
        &[
            "link",
            "--nic",
            "1",
            "--set",
            "{\"delay_ms\":100,\"jitter_ms\":10,\"loss_pct\":0.5,\"direction\":\"both\"}",
        ],
    ));
    assert_eq!(set["nic"], 1);
    assert_eq!(set["unplugged"], false);
    assert!(set["qdisc"].as_array().unwrap().iter().any(|line| {
        line.as_str()
            .unwrap()
            .contains("delay 100ms 10ms loss 0.5%")
    }));
    let tc_log = fs::read_to_string(target.dir.join("fake-tc.log")).unwrap();
    assert!(tc_log.contains("matchall"));
    assert!(tc_log.contains("mirred"));
    assert!(tc_log.contains("\"handle\""));
    assert!(tc_log.contains("ffff:"));
    assert!(tc_log.contains("ingress"));
    assert!(tc_log.contains("sxf-1-1"));
    let calls: Vec<Vec<String>> = tc_log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let netem = |device: &str| {
        calls
            .iter()
            .find(|call| {
                call.starts_with(&[
                    "qdisc".to_string(),
                    "add".to_string(),
                    "dev".to_string(),
                    device.to_string(),
                    "root".to_string(),
                    "netem".to_string(),
                ])
            })
            .unwrap()
            .clone()
    };
    assert_eq!(
        &netem("sxt-1-1")[6..],
        &["delay", "100ms", "10ms", "loss", "0.5%"]
    );
    assert_eq!(
        &netem("sxf-1-1")[6..],
        &["delay", "100ms", "10ms", "loss", "0.5%"]
    );
    let status = assert_ok(&call(&target, &["status"]));
    assert_eq!(status["links"][0]["conditions"], true);
    let unplug = assert_ok(&call(&target, &["link", "--nic", "1", "--unplug"]));
    assert_eq!(unplug["unplugged"], true);
    let plug = assert_ok(&call(&target, &["link", "--nic", "1", "--plug"]));
    assert_eq!(plug["unplugged"], false);
    let clear = assert_ok(&call(&target, &["link", "--nic", "1", "--clear"]));
    assert!(clear["qdisc"]
        .as_array()
        .unwrap()
        .iter()
        .all(|line| { !line.as_str().unwrap().contains("netem") }));
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn disk_error_toggles_the_named_blkdebug_node() {
    let (target, _) = start_v2("m3-disk-error");
    let on = assert_ok(&call(&target, &["disk-error", "--disk", "0", "--on"]));
    assert_eq!(on["disk"], 0);
    assert_eq!(on["on"], true);
    let off = assert_ok(&call(&target, &["disk-error", "--disk", "0", "--off"]));
    assert_eq!(off["on"], false);
    let invalid = call(&target, &["disk-error", "--disk", "1", "--on"]);
    assert_eq!(error_code(&invalid), "invalid");
    let qmp = fs::read_to_string(target.dir.join("fake-qmp.log")).unwrap_or_default();
    assert!(qmp.contains("blockdev-add"));
    assert!(qmp.contains("blockdev-reopen"));
    assert!(qmp.contains("blockdev-del"));
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn balloon_query_and_set_report_actual_megabytes() {
    let (target, _) = start_v2("m3-balloon");
    let query = assert_ok(&call(&target, &["balloon", "--query"]));
    assert_eq!(query["actual_mb"], 2048);
    let set = assert_ok(&call(&target, &["balloon", "--mb", "512"]));
    assert_eq!(set["actual_mb"], 512);
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn status_reports_m3_fields_and_io_error() {
    let (mut target, _) = start_v2("m3-status");
    let status = assert_ok(&call(&target, &["status"]));
    assert_eq!(status["state"], "running");
    assert_eq!(status["balloon_mb"], 2048);
    assert_eq!(status["disk_errors"], json!([]));
    assert_eq!(status["links"][0]["unplugged"], false);
    assert_eq!(status["links"][0]["conditions"], false);
    assert_eq!(target.down(true, None).code(), 0);
    target.set_env("FAKE_TARGET_QUERY_STATUS", "io-error");
    assert_eq!(target.up_resume().code(), 0);
    let paused = assert_ok(&call(&target, &["status"]));
    assert_eq!(paused["state"], "paused");
    assert_eq!(paused["paused_reason"], "io_error");
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn v2_ssh_host_port_is_the_assigned_port_everywhere() {
    let mut target = Target::new("m3-ssh-port");
    fake_tools(&mut target);
    empty_ip_state(&target, &[]);
    let main = target.write("main.img", b"raw\n");
    let value = json!({
        "version": 2,
        "instance": target.instance,
        "arch": "x86_64",
        "firmware": "bios",
        "cpus": 2,
        "memory_mb": 2048,
        "display": false,
        "main": {"path": main.to_string_lossy(), "media": "disk"},
        "disks": [],
        "ssh_guest_port": 22,
        "ssh_host_port": 2223,
    });
    let path = target.dir.join("launch-ssh.json");
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    let run = target.up_new(&path);
    assert_eq!(run.code(), 0, "{}", run.stdout);
    let args = target.last_args_with_program(&target.emulator_x86);
    assert!(args
        .iter()
        .any(|arg| arg == "user,id=net0,restrict=on,hostfwd=tcp:127.0.0.1:2223-:22"));
    let status = assert_ok(&call(&target, &["status"]));
    assert_eq!(status["ssh_port"], 2223);
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn loss_rates_are_accepted_with_one_decimal_and_written_as_hundredths() {
    let (target, _) = start_v2("m3-loss");
    for (json, expected) in [
        ("0.3", "0.3%"),
        ("0.7", "0.7%"),
        ("12.7", "12.7%"),
        ("100", "100%"),
    ] {
        let out = assert_ok(&call(
            &target,
            &[
                "link",
                "--nic",
                "1",
                "--set",
                &format!("{{\"loss_pct\":{json},\"direction\":\"to\"}}"),
            ],
        ));
        assert!(out["qdisc"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| { line.as_str().unwrap().contains(&format!("loss {expected}")) }));
        let log = fs::read_to_string(target.dir.join("fake-tc.log")).unwrap();
        let calls: Vec<Vec<String>> = log
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let last = calls
            .iter()
            .rev()
            .find(|call| {
                call.get(5).map(String::as_str) == Some("netem")
                    && call.first().map(String::as_str) == Some("qdisc")
            })
            .unwrap();
        assert_eq!(&last[6..], &["loss", expected]);
    }
    for bad in ["0.25", "100.1", "-1"] {
        let run = call(
            &target,
            &[
                "link",
                "--nic",
                "1",
                "--set",
                &format!("{{\"loss_pct\":{bad},\"direction\":\"to\"}}"),
            ],
        );
        assert_eq!(error_code(&run), "invalid", "{bad}: {}", run.stdout);
    }
    assert_eq!(target.down(false, None).code(), 0);
}

#[test]
fn the_watcher_removes_taps_and_links_when_the_emulator_exits() {
    let mut target = Target::new("m3-watcher-cleanup");
    fake_tools(&mut target);
    target.set_mode("self-exit");
    target.set_env("FAKE_TARGET_SELF_EXIT_MS", "100");
    empty_ip_state(&target, &["sxb-1"]);
    let launch = v2_launch(
        &target,
        0,
        json!([{"net":"lan","tap":"sxt-1-1","bridge":"sxb-1","mac":"52:54:00:12:34:56"}]),
    );
    let run = target.up_new(&launch);
    assert_eq!(run.code(), 0, "{}", run.stdout);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let state: Value =
            serde_json::from_slice(&fs::read(target.state_dir.join("state.json")).unwrap())
                .unwrap();
        if !state["exit"].is_null() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the fake emulator did not exit"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let log = fs::read_to_string(target.dir.join("fake-ip.log")).unwrap();
    assert!(log
        .lines()
        .any(|line| line.contains("\"del\"") && line.contains("sxt-1-1")));
    assert!(log
        .lines()
        .any(|line| line.contains("\"del\"") && line.contains("sxf-1-1")));
    assert!(!target.state_dir.join("links.json").exists());
    let down = call(&target, &["down"]);
    assert_ok(&down);
}

#[test]
fn net_up_and_down_use_the_documented_names_and_clean_up() {
    let mut target = Target::new("m3-net");
    fake_tools(&mut target);
    empty_ip_state(&target, &[]);
    let up = target.run_os(&[
        "net".to_string(),
        "up".to_string(),
        "--id".to_string(),
        "1".to_string(),
        "--subnet".to_string(),
        "10.80.0.0/24".to_string(),
        "--attach".to_string(),
    ]);
    for hook in [
        "SYSEMBLE_TARGET_NET_DIR",
        "SYSEMBLE_TARGET_IP_FORWARD",
        "SYSEMBLE_TARGET_IP",
        "SYSEMBLE_TARGET_TC",
    ] {
        assert!(up.stderr.contains(hook), "{}", up.stderr);
    }
    let value = assert_ok(&up);
    assert_eq!(value["workspace"], "10.80.0.254");
    assert_eq!(value["probe"], "10.80.0.253");
    let log = fs::read_to_string(target.dir.join("fake-ip.log")).unwrap();
    assert!(log.contains("sxb-1"));
    assert!(log.contains("sxns-1"));
    assert!(log.contains("sxp-1"));
    assert!(log.contains("sxq-1"));
    assert!(log.contains("10.80.0.254/24"));
    assert!(log.contains("10.80.0.253/24"));
    let refused = target.run_os(&[
        "net".to_string(),
        "probe".to_string(),
        "--id".to_string(),
        "1".to_string(),
        "--address".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        "9".to_string(),
        "--timeout-ms".to_string(),
        "250".to_string(),
    ]);
    let refused = assert_ok(&refused);
    assert_eq!(refused["outcome"], "refused");
    let mut state: Value =
        serde_json::from_slice(&fs::read(target.dir.join("fake-ip.json")).unwrap()).unwrap();
    state["links"]["sxt-9-1"] = json!({"master": "sxb-1"});
    fs::write(
        target.dir.join("fake-ip.json"),
        serde_json::to_vec(&state).unwrap(),
    )
    .unwrap();
    let busy = target.run_os(&[
        "net".to_string(),
        "down".to_string(),
        "--id".to_string(),
        "1".to_string(),
    ]);
    assert_eq!(error_code(&busy), "running");
    state["links"].as_object_mut().unwrap().remove("sxt-9-1");
    fs::write(
        target.dir.join("fake-ip.json"),
        serde_json::to_vec(&state).unwrap(),
    )
    .unwrap();
    let down = target.run_os(&[
        "net".to_string(),
        "down".to_string(),
        "--id".to_string(),
        "1".to_string(),
    ]);
    assert_ok(&down);
    let absent = target.run_os(&[
        "net".to_string(),
        "probe".to_string(),
        "--id".to_string(),
        "2".to_string(),
        "--address".to_string(),
        "10.80.0.253".to_string(),
        "--port".to_string(),
        "9".to_string(),
        "--timeout-ms".to_string(),
        "100".to_string(),
    ]);
    assert_eq!(error_code(&absent), "not_found");
    assert!(!target.dir.join("net-state/1.json").exists());
    let up_again = assert_ok(&target.run_os(&[
        "net".to_string(),
        "up".to_string(),
        "--id".to_string(),
        "1".to_string(),
        "--subnet".to_string(),
        "10.80.0.0/24".to_string(),
    ]));
    assert!(up_again["workspace"].is_null());
    assert_ok(&target.run_os(&[
        "net".to_string(),
        "down".to_string(),
        "--id".to_string(),
        "1".to_string(),
    ]));
}

#[test]
fn probe_connect_opens_a_listener_and_refuses_a_closed_port() {
    let target = Target::new("m3-probe-connect");
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let open = target.run_os(&[
        "net".to_string(),
        "probe-connect".to_string(),
        "--address".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "--timeout-ms".to_string(),
        "1000".to_string(),
    ]);
    let open = assert_ok(&open);
    assert_eq!(open["outcome"], "open");
    drop(listener);
    let refused = target.run_os(&[
        "net".to_string(),
        "probe-connect".to_string(),
        "--address".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "--timeout-ms".to_string(),
        "1000".to_string(),
    ]);
    let refused = assert_ok(&refused);
    assert_eq!(refused["outcome"], "refused");
}
