//! Peer targets through the socket (MP contract items 1-9, acceptance 4,
//! 5, 5a and the simulated half of 11): the helper is the in-memory
//! stand-in, the workspace the same fake the other tests use.

mod support;

use std::fs;
use std::sync::Arc;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::supervisor::BudgetLimits;
use sysemble_runtime::target::peer::fake::FakePeerHost;
use sysemble_runtime::target::FakeTarget;

const PEER: &str = "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\n";
const EMULATED: &str =
    "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: x86_64\nmemory_mb: 512\n";
const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: peer.yaml\nsteps:\n  - boot: {}\n";

struct Bench {
    fixture: Fixture,
    runtime: sysemble_runtime::RuntimeHandle,
    host: FakePeerHost,
}

impl Bench {
    fn new(tag: &str, memory_limit: Option<u64>) -> Bench {
        let fixture = Fixture::new(tag);
        let host = FakePeerHost::new();
        let mut config = fixture
            .config()
            .with_peer_host(Arc::new(host.clone()))
            .with_target_driver(Arc::new(FakeTarget::new()));
        if let Some(limit) = memory_limit {
            config.limits = BudgetLimits {
                max_count: 4,
                max_memory_mb: limit,
            };
        }
        let runtime = fixture.start_with(config, true, false, None);
        Bench {
            fixture,
            runtime,
            host,
        }
    }
    fn client(&self) -> Client {
        Client::new(self.runtime.socket_path())
    }
    fn workspace(&self) -> Client {
        let client = self.client();
        let waited = client.up("dev", &self.fixture.repo, json!({}));
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        fs::create_dir_all(self.fixture.repo.join("images")).unwrap();
        fs::write(self.fixture.repo.join("images/a.img"), vec![7u8; 8192]).unwrap();
        fs::write(self.fixture.repo.join("peer.yaml"), PEER).unwrap();
        fs::write(self.fixture.repo.join("emulated.yaml"), EMULATED).unwrap();
        client
    }
    fn up(&self, file: &str) -> Value {
        self.client()
            .call("target.up", json!({"env":"dev","file":file}))
    }
    fn status(&self) -> Value {
        self.client().call("target.status", json!({"env":"dev"}))
    }
}

fn ok(frame: &Value) -> &Value {
    assert!(frame.get("result").is_some(), "expected result: {frame}");
    &frame["result"]
}
fn err(frame: &Value) -> &Value {
    assert!(frame.get("error").is_some(), "expected error: {frame}");
    &frame["error"]
}

#[test]
fn a_peer_target_goes_up_is_seen_stops_and_is_removed() {
    let bench = Bench::new("peer-life", None);
    let c = bench.workspace();
    let up = bench.up("peer.yaml");
    assert_eq!(ok(&up)["backend"], "peer");
    let st = bench.status();
    let s = ok(&st);
    assert_eq!(s["backend"], "peer");
    let p = &s["peer"];
    assert_eq!(p["helper_running"], true);
    assert!(p["serial_seen"].is_boolean());
    assert!(p["hint"].is_null());
    // P1b: a network card unless `network: none` is written; no address
    // until the guest asks for one.
    assert_eq!(
        p["network"],
        json!({"mode":"ssh","address":null,"dropped_outbound":0,"dropped_to_gateway":0})
    );
    assert_eq!(bench.host.with(|s| s.launched.len()), 1);
    ok(&c.call("target.down", json!({"env":"dev","keep":true})));
    assert_eq!(ok(&bench.status())["state"], "stopped");
    assert!(bench
        .fixture
        .home
        .path()
        .join("targets/dev/main/peer/disk.img")
        .is_file());
    ok(&c.call("target.up", json!({"env":"dev"})));
    assert_eq!(bench.host.with(|s| s.launched.len()), 2);
    ok(&c.call("target.down", json!({"env":"dev"})));
    assert!(!bench
        .fixture
        .home
        .path()
        .join("targets/dev/main/peer")
        .exists());
}

#[test]
fn an_emulated_target_has_no_peer_block() {
    let bench = Bench::new("peer-emu", None);
    let _c = bench.workspace();
    ok(&bench.up("emulated.yaml"));
    let st = bench.status();
    assert_eq!(ok(&st)["backend"], "emulated");
    assert!(ok(&st).get("peer").is_none(), "{st}");
}

#[test]
fn peer_target_refuses_methods_before_jobs_and_questions() {
    let bench = Bench::new("peer-methods", None);
    let c = bench.workspace();
    ok(&bench.up("peer.yaml"));
    let jobs = c.call("job.list", json!({}));
    let asked = bench.host.with(|s| s.asked.len());
    // Each with what MP contract item 5 lists for it.
    let cases = [
        (
            "target.checkpoint",
            json!({"env":"dev"}),
            "later",
            Value::Null,
        ),
        (
            "target.restore",
            json!({"env":"dev","checkpoint":"t1"}),
            "later",
            Value::Null,
        ),
        (
            "target.diff",
            json!({"env":"dev","from":"t1"}),
            "later",
            Value::Null,
        ),
        (
            "target.fault",
            json!({"env":"dev","memory_mb":256}),
            "later",
            Value::Null,
        ),
        (
            "target.link",
            json!({"env":"dev","net":"lan","unplug":true}),
            "never",
            Value::Null,
        ),
        ("target.display", json!({"env":"dev"}), "never", Value::Null),
        // P1b: this definition has no `access.ssh`, so no way in.
        (
            "target.exec",
            json!({"env":"dev","argv":["true"]}),
            "never",
            Value::Null,
        ),
        (
            "target.copy",
            json!({"env":"dev","src":"x","to":"/x"}),
            "never",
            Value::Null,
        ),
    ];
    for (method, params, available, package) in cases {
        let frame = c.call(method, params);
        assert_eq!(
            err(&frame)["code"],
            "SYSEMBLE_INVALID_ARGUMENT",
            "{method}: {frame}"
        );
        assert_eq!(
            err(&frame)["details"],
            json!({"backend": "peer", "method": method, "available": available, "package": package}),
            "{method}: {frame}"
        );
        assert!(err(&frame)["next"].is_string(), "{method}: {frame}");
    }
    assert_eq!(
        c.call("job.list", json!({}))["result"]["jobs"],
        jobs["result"]["jobs"]
    );
    assert_eq!(bench.host.with(|s| s.asked.len()), asked);
}

#[test]
fn a_third_peer_target_on_one_workspace_is_refused() {
    let bench = Bench::new("peer-count", None);
    let _c = bench.workspace();
    let c0 = bench.client();
    ok(&c0.call(
        "target.up",
        json!({"env":"dev","file":"peer.yaml","name":"a"}),
    ));
    fs::write(
        bench.fixture.repo.join("b.yaml"),
        PEER.replace("a.img", "b.img"),
    )
    .unwrap();
    fs::write(
        bench.fixture.repo.join("c.yaml"),
        PEER.replace("a.img", "c.img"),
    )
    .unwrap();
    fs::write(bench.fixture.repo.join("images/b.img"), vec![8u8; 8192]).unwrap();
    fs::write(bench.fixture.repo.join("images/c.img"), vec![9u8; 8192]).unwrap();
    ok(&c0.call("target.up", json!({"env":"dev","file":"b.yaml","name":"b"})));
    let third = c0.call("target.up", json!({"env":"dev","file":"c.yaml","name":"c"}));
    assert_eq!(err(&third)["code"], "SYSEMBLE_BUDGET_EXCEEDED");
    assert!(
        err(&third)["message"]
            .as_str()
            .unwrap()
            .contains("already has 2 peer targets"),
        "{third}"
    );
    assert_eq!(bench.host.with(|s| s.launched.len()), 2);
}

#[test]
fn a_peer_target_over_the_memory_budget_is_refused() {
    let bench = Bench::new("peer-mem", Some(5096));
    let _c = bench.workspace();
    let memdef = PEER.replace("memory_mb: 512", "memory_mb: 5000");
    fs::write(bench.fixture.repo.join("peer.yaml"), memdef).unwrap();
    let frame = bench.up("peer.yaml");
    assert_eq!(err(&frame)["code"], "SYSEMBLE_BUDGET_EXCEEDED");
    let msg = err(&frame)["message"].as_str().unwrap();
    assert!(
        msg.contains("would become") && msg.contains("take memory too"),
        "{frame}"
    );
    assert_eq!(bench.host.with(|s| s.launched.len()), 0);
}

#[test]
fn verdict_entrypoints_refuse_peer_targets() {
    let bench = Bench::new("peer-verdict", None);
    let c = bench.workspace();
    ok(&bench.up("peer.yaml"));
    fs::write(bench.fixture.repo.join("check.yaml"), CHECK).unwrap();
    fs::create_dir_all(bench.fixture.repo.join(".git")).unwrap();
    fs::write(
        bench.fixture.repo.join(".git/HEAD"),
        "ref: refs/heads/main\n",
    )
    .unwrap();
    let evidence = bench.fixture.home.path().join("evidence");
    let before = fs::read_dir(&evidence).map(|d| d.count()).unwrap_or(0);
    let jobs = c.call("job.list", json!({}));
    for (method, params) in [
        ("verify.run", json!({"env":"dev","file":"check.yaml"})),
        ("check.run", json!({"env":"dev","file":"check.yaml"})),
        (
            "bisect.run",
            json!({"env":"dev","good":"a","bad":"b","build":"true","file":"check.yaml"}),
        ),
    ] {
        let frame = c.call(method, params);
        assert_eq!(
            err(&frame)["code"],
            "SYSEMBLE_INVALID_ARGUMENT",
            "{method}: {frame}"
        );
        assert!(
            err(&frame)["message"]
                .as_str()
                .unwrap()
                .contains("verdicts on a `backend: peer` target"),
            "{method}: {frame}"
        );
    }
    let after = fs::read_dir(&evidence).map(|d| d.count()).unwrap_or(0);
    assert_eq!(after, before);
    assert_eq!(
        c.call("job.list", json!({}))["result"]["jobs"],
        jobs["result"]["jobs"]
    );
}

#[test]
fn stopping_the_workspace_stops_the_peer_target() {
    let bench = Bench::new("peer-stop", None);
    let c = bench.workspace();
    ok(&bench.up("peer.yaml"));
    ok(&c.call("env.down", json!({"env":"dev"})));
    assert_eq!(bench.host.with(|s| s.stopped), 1);
    assert_eq!(
        ok(&c.call("target.list", json!({"env":"dev"})))["targets"][0]["state"],
        "stopped"
    );
}

#[test]
fn a_bad_peer_image_or_arch_leaves_nothing() {
    let bench = Bench::new("peer-bad", None);
    let c = bench.workspace();
    fs::write(bench.fixture.repo.join("images/q.img"), {
        let mut v = vec![0u8; 1024];
        v[..4].copy_from_slice(&[0x51, 0x46, 0x49, 0xfb]);
        v
    })
    .unwrap();
    fs::write(
        bench.fixture.repo.join("q.yaml"),
        PEER.replace("a.img", "q.img"),
    )
    .unwrap();
    let q = bench.up("q.yaml");
    assert_eq!(err(&q)["code"], "SYSEMBLE_INVALID_ARGUMENT");
    assert!(err(&q)["message"].as_str().unwrap().starts_with("image:"));
    assert!(err(&q)["message"]
        .as_str()
        .unwrap()
        .contains("qemu-img convert"));
    assert!(!bench
        .fixture
        .home
        .path()
        .join("targets/dev/main/peer")
        .exists());
    fs::write(
        bench.fixture.repo.join("x.yaml"),
        PEER.replace("aarch64", "x86_64"),
    )
    .unwrap();
    let x = bench.up("x.yaml");
    assert_eq!(err(&x)["code"], "SYSEMBLE_INVALID_ARGUMENT");
    assert!(err(&x)["message"].as_str().unwrap().contains("arch:"));
    let _ = c;
}

#[test]
fn the_target_helper_gets_the_peer_command_line() {
    let fixture = Fixture::new("peer-args");
    let config = fixture
        .config()
        .with_target_driver(Arc::new(FakeTarget::new()));
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    fs::create_dir_all(fixture.repo.join("images")).unwrap();
    fs::write(fixture.repo.join("images/a.img"), vec![1u8; 8192]).unwrap();
    fs::write(fixture.repo.join("peer.yaml"), PEER).unwrap();
    let up = client.call("target.up", json!({"env":"dev","file":"peer.yaml"}));
    assert_eq!(ok(&up)["backend"], "peer", "{up}");
    let args = fs::read_to_string(
        fixture
            .home
            .path()
            .join("targets/dev/main/peer/helper-args.txt"),
    )
    .unwrap();
    let first = args.lines().next().unwrap();
    let peer = fixture.home.path().join("targets/dev/main/peer");
    // P1b: with a network card, its other end is descriptor 3.
    assert_eq!(
        first,
        format!(
            "serve --mode target --state-dir {} --name dev.main --disk {} --cpus 2 --memory-mb 512 --display 1280x800 --control-stdin --net-fd 3 --mac 02:33:00:00:00:02",
            peer.display(),
            peer.join("disk.img").display()
        )
    );
    assert!(args.lines().any(|line| line == "fd3=socket"), "{args}");
    for forbidden in ["--repo", "--image-dir"] {
        assert!(!first.contains(forbidden), "{forbidden}: {first}");
    }
    // What goes to the serial port (a password typed at a login prompt)
    // goes over the control channel: in no command line or environment.
    let secret = "serial-secret-7f3a";
    ok(&client.call(
        "target.input",
        json!({"env":"dev","text":format!("{secret}\n"),"to":"serial"}),
    ));
    let env = fs::read_to_string(peer.join("helper-env.txt")).unwrap();
    assert!(!env.contains(secret) && !args.contains(secret));
    assert!(!fs::read_to_string(peer.join("helper-args.txt"))
        .unwrap()
        .contains(secret));
    // `network: none`: no card, nothing at descriptor 3.
    ok(&client.call("target.down", json!({"env":"dev"})));
    fs::write(
        fixture.repo.join("none.yaml"),
        format!("{PEER}network: none\n"),
    )
    .unwrap();
    ok(&client.call("target.up", json!({"env":"dev","file":"none.yaml"})));
    let args = fs::read_to_string(peer.join("helper-args.txt")).unwrap();
    let first = args.lines().next().unwrap();
    assert!(
        first.ends_with("--display 1280x800 --control-stdin"),
        "{first}"
    );
    assert!(args.lines().any(|line| line == "fd3=none"), "{args}");
}

// ---- P1b: the network (MP contract items 10 and 11) ---------------------

const GUEST_MAC: [u8; 6] = [0x02, 0x33, 0, 0, 0, 2];
const GATEWAY_MAC: [u8; 6] = [0x02, 0x33, 0, 0, 0, 1];

fn ipv4_frame(
    src: [u8; 4],
    dst: [u8; 4],
    dst_mac: [u8; 6],
    protocol: u8,
    payload: &[u8],
) -> Vec<u8> {
    let mut ip = vec![0x45, 0];
    ip.extend_from_slice(&((20 + payload.len()) as u16).to_be_bytes());
    ip.extend_from_slice(&[0, 1, 0x40, 0, 64, protocol, 0, 0]);
    ip.extend_from_slice(&src);
    ip.extend_from_slice(&dst);
    let mut sum = 0u32;
    for pair in ip.chunks(2) {
        sum += u32::from(pair[0]) << 8 | u32::from(pair[1]);
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    ip[10..12].copy_from_slice(&(!(sum as u16)).to_be_bytes());
    ip.extend_from_slice(payload);
    let mut frame = dst_mac.to_vec();
    frame.extend_from_slice(&GUEST_MAC);
    frame.extend_from_slice(&[0x08, 0x00]);
    frame.extend_from_slice(&ip);
    frame
}

fn udp(sport: u16, dport: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = sport.to_be_bytes().to_vec();
    out.extend_from_slice(&dport.to_be_bytes());
    out.extend_from_slice(&((8 + payload.len()) as u16).to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(payload);
    out
}

/// A DHCP client's message: `kind` 1 (discover) or 3 (request).
fn dhcp(kind: u8) -> Vec<u8> {
    let mut bootp = vec![0u8; 236];
    bootp[0] = 1;
    bootp[1] = 1;
    bootp[2] = 6;
    bootp[4..8].copy_from_slice(&[9, 9, 9, 9]);
    bootp[28..34].copy_from_slice(&GUEST_MAC);
    bootp.extend_from_slice(&[99, 130, 83, 99, 53, 1, kind]);
    if kind == 3 {
        bootp.extend_from_slice(&[50, 4, 192, 168, 127, 2]);
    }
    bootp.push(255);
    ipv4_frame([0; 4], [255; 4], [0xff; 6], 17, &udp(68, 67, &bootp))
}

/// The socket files of peer targets in the runtime's `run/`.
fn peer_sockets(bench: &Bench) -> Vec<std::path::PathBuf> {
    let run = bench.fixture.home.path().join("run");
    let mut found: Vec<_> = fs::read_dir(&run)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("peer-") && name.ends_with(".sock"))
                })
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// Regular files under `dir` (logs, records, definitions, status files)
/// whose bytes contain `needle`.
fn files_mentioning(dir: &std::path::Path, needle: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                let Ok(bytes) = fs::read(&path) else {
                    continue;
                };
                if bytes
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes())
                {
                    found.push(path);
                }
            }
        }
    }
    found
}

fn network_of(bench: &Bench) -> Value {
    ok(&bench.status())["peer"]["network"].clone()
}

#[test]
fn the_network_gives_the_guest_its_address_and_counts_what_it_drops() {
    use std::os::unix::fs::PermissionsExt;
    let bench = Bench::new("peer-net", None);
    let c = bench.workspace();
    ok(&bench.up("peer.yaml"));
    // The socket file is in `run/`, the runtime's alone, and only for the
    // runtime's user.
    let sockets = peer_sockets(&bench);
    assert_eq!(sockets.len(), 1, "{sockets:?}");
    let mode = fs::metadata(&sockets[0]).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    // Its path is in no answer.
    let status = bench.status().to_string();
    assert!(!status.contains(sockets[0].to_str().unwrap()), "{status}");
    let first_socket = sockets[0].to_str().unwrap().to_string();

    let wire = bench
        .host
        .with(|s| s.wire.take())
        .expect("the card's other end");
    wire.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let mut buffer = vec![0u8; 2048];
    // The forwarder asks who the guest is when it starts.
    let n = wire.recv(&mut buffer).unwrap();
    assert_eq!(&buffer[12..14], &[0x08, 0x06], "{:?}", &buffer[..n]);
    wire.send(&dhcp(1)).unwrap();
    let n = wire.recv(&mut buffer).unwrap();
    assert_eq!(&buffer[0..6], &GUEST_MAC);
    // An offer of the one address.
    assert_eq!(
        &buffer[14 + 20 + 8 + 16..14 + 20 + 8 + 20],
        &[192, 168, 127, 2],
        "{n}"
    );
    assert_eq!(network_of(&bench)["address"], Value::Null);
    wire.send(&dhcp(3)).unwrap();
    wire.recv(&mut buffer).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while network_of(&bench)["address"] != "192.168.127.2" {
        assert!(
            std::time::Instant::now() < deadline,
            "{}",
            network_of(&bench)
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Out to an address elsewhere; to the gateway, but to nothing there.
    let syn = {
        let mut tcp = vec![0u8; 20];
        tcp[0..2].copy_from_slice(&50000u16.to_be_bytes());
        tcp[2..4].copy_from_slice(&443u16.to_be_bytes());
        tcp[12] = 0x50;
        tcp[13] = 0x02;
        tcp
    };
    wire.send(&ipv4_frame(
        [192, 168, 127, 2],
        [1, 1, 1, 1],
        GATEWAY_MAC,
        6,
        &syn,
    ))
    .unwrap();
    wire.send(&ipv4_frame(
        [192, 168, 127, 2],
        [8, 8, 8, 8],
        GATEWAY_MAC,
        17,
        &udp(5353, 53, b"q"),
    ))
    .unwrap();
    wire.send(&ipv4_frame(
        [192, 168, 127, 2],
        [192, 168, 127, 1],
        GATEWAY_MAC,
        1,
        &[8, 0, 0, 0, 0, 1, 0, 1],
    ))
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let network = network_of(&bench);
        if network["dropped_outbound"] == 2 && network["dropped_to_gateway"] == 1 {
            assert_eq!(network["mode"], "ssh");
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{network}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Nothing went back out for any of them.
    wire.set_read_timeout(Some(std::time::Duration::from_millis(200)))
        .unwrap();
    assert!(wire.recv(&mut buffer).is_err());

    // Stopped: the socket file is gone, and so is what was seen.
    ok(&c.call("target.down", json!({"env":"dev","keep":true})));
    assert!(peer_sockets(&bench).is_empty());
    assert_eq!(
        network_of(&bench),
        json!({"mode":"ssh","address":null,"dropped_outbound":0,"dropped_to_gateway":0})
    );
    // Started again: a new card, a new socket file, no address yet.
    ok(&c.call("target.up", json!({"env":"dev"})));
    assert_eq!(peer_sockets(&bench).len(), 1);
    assert!(bench.host.with(|s| s.launched.last().unwrap().network));
    assert_eq!(network_of(&bench)["address"], Value::Null);
    ok(&c.call("target.down", json!({"env":"dev"})));
    assert!(peer_sockets(&bench).is_empty());
    // Nor in any log, record or file the runtime keeps.
    let mentions = files_mentioning(bench.fixture.home.path(), &first_socket);
    assert!(mentions.is_empty(), "{first_socket} in {mentions:?}");
}

#[test]
fn network_none_has_no_card_and_no_socket_file() {
    let bench = Bench::new("peer-none", None);
    let _c = bench.workspace();
    fs::write(
        bench.fixture.repo.join("none.yaml"),
        format!("{PEER}network: none\n"),
    )
    .unwrap();
    ok(&bench.up("none.yaml"));
    assert!(peer_sockets(&bench).is_empty());
    assert!(bench
        .host
        .with(|s| s.wire.is_none() && !s.launched[0].network));
    assert_eq!(
        network_of(&bench),
        json!({"mode":"none","address":null,"dropped_outbound":0,"dropped_to_gateway":0})
    );
    // `network` on an emulated target is refused at the definition.
    fs::write(
        bench.fixture.repo.join("emu-net.yaml"),
        format!("{EMULATED}network: ssh\n"),
    )
    .unwrap();
    let frame = bench.client().call(
        "target.up",
        json!({"env":"dev","file":"emu-net.yaml","name":"e"}),
    );
    assert_eq!(err(&frame)["code"], "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
    assert!(
        err(&frame)["message"]
            .as_str()
            .unwrap()
            .contains("network:"),
        "{frame}"
    );
}

#[test]
fn commands_and_files_need_a_card_and_access_ssh() {
    let bench = Bench::new("peer-way", None);
    let c = bench.workspace();
    fs::write(bench.fixture.repo.join("id"), b"not a key\n").unwrap();
    let ssh = "access:\n  ssh:\n    user: dev\n    key: id\n";
    let refused = [
        (
            "serial.yaml",
            format!("{PEER}access:\n  serial:\n    user: root\n    password: \"\"\n"),
        ),
        ("closed.yaml", format!("{PEER}network: none\n{ssh}")),
    ];
    for (name, definition) in &refused {
        fs::write(bench.fixture.repo.join(name), definition).unwrap();
        ok(&c.call("target.up", json!({"env":"dev","file":name})));
        let jobs = c.call("job.list", json!({}));
        for (method, params) in [
            ("target.exec", json!({"env":"dev","argv":["true"]})),
            ("target.copy", json!({"env":"dev","src":"x","to":"/x"})),
            (
                "target.copy",
                json!({"env":"dev","from":"/etc/os-release","dst":"x"}),
            ),
        ] {
            let frame = c.call(method, params);
            assert_eq!(
                err(&frame)["code"],
                "SYSEMBLE_INVALID_ARGUMENT",
                "{name} {method}: {frame}"
            );
            assert_eq!(
                err(&frame)["message"],
                "this target has no way in or out",
                "{frame}"
            );
            assert_eq!(
                err(&frame)["details"],
                json!({"backend":"peer","method":method,"available":"never","package":null})
            );
        }
        assert_eq!(
            c.call("job.list", json!({}))["result"]["jobs"],
            jobs["result"]["jobs"]
        );
        ok(&c.call("target.down", json!({"env":"dev"})));
    }
    assert!(bench
        .fixture
        .executor
        .calls()
        .iter()
        .all(|call| !call.starts_with("forward ")));

    // With a card and `access.ssh`, the call goes on: the socket file is
    // forwarded into the workspace, and the workspace's tool is asked (here
    // it cannot be run, so the call fails — but not as "no way in").
    fs::write(bench.fixture.repo.join("open.yaml"), format!("{PEER}{ssh}")).unwrap();
    ok(&c.call("target.up", json!({"env":"dev","file":"open.yaml"})));
    let host_socket = peer_sockets(&bench)[0].to_str().unwrap().to_string();
    let frame = c.call("target.exec", json!({"env":"dev","argv":["true"]}));
    assert!(frame.get("error").is_some(), "{frame}");
    assert_ne!(
        err(&frame)["message"],
        "this target has no way in or out",
        "{frame}"
    );
    let forwards: Vec<String> = bench
        .fixture
        .executor
        .calls()
        .into_iter()
        .filter(|call| call.starts_with("forward "))
        .collect();
    assert_eq!(forwards.len(), 1, "{forwards:?}");
    assert!(
        forwards[0].contains("/peer-") && forwards[0].ends_with(".sock"),
        "{forwards:?}"
    );
    // The forward stands for the next call: not made again.
    let _ = c.call("target.exec", json!({"env":"dev","argv":["true"]}));
    let again = bench
        .fixture
        .executor
        .calls()
        .into_iter()
        .filter(|call| call.starts_with("forward "))
        .count();
    assert_eq!(again, 1);
    // The host's path is in no log, record or file the runtime keeps, nor
    // in what the workspace was told beyond the forward itself.
    let mentions = files_mentioning(bench.fixture.home.path(), &host_socket);
    assert!(mentions.is_empty(), "{host_socket} in {mentions:?}");
    let told: Vec<String> = bench
        .fixture
        .executor
        .calls()
        .into_iter()
        .filter(|call| !call.starts_with("forward ") && call.contains(&host_socket))
        .collect();
    assert!(told.is_empty(), "{told:?}");
}
