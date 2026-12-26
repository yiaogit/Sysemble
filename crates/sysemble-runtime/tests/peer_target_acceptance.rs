//! Peer targets through the socket (MP contract items 1-9, acceptance 4,
//! 5, 5a and the simulated half of 11): the helper is the in-memory
//! stand-in, the workspace the same fake the other tests use.

mod support;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use support::*;
use sysemble_runtime::exec::{CapturedOutput, ExecError, ExecRequest, WorkspaceAccess};
use sysemble_runtime::supervisor::BudgetLimits;
use sysemble_runtime::target::peer::fake::FakePeerHost;
use sysemble_runtime::target::picture::Picture;
use sysemble_runtime::target::recognize::{FakeRecognizer, Found};
use sysemble_runtime::target::FakeTarget;

const PEER: &str = "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\n";
const EMULATED: &str =
    "apiVersion: sysemble.dev/target/v1\nimage: images/a.img\narch: x86_64\nmemory_mb: 512\n";
const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: peer.yaml\nsteps:\n  - boot: {}\n";

struct Bench {
    runtime: sysemble_runtime::RuntimeHandle,
    fixture: Fixture,
    host: FakePeerHost,
    driver: Arc<FakeTarget>,
    recognizer: Arc<FakeRecognizer>,
}

impl Bench {
    fn new(tag: &str, memory_limit: Option<u64>) -> Bench {
        let fixture = Fixture::new(tag);
        let host = FakePeerHost::new();
        let driver = Arc::new(FakeTarget::new());
        let recognizer = Arc::new(FakeRecognizer::new());
        let mut config = fixture
            .config()
            .with_peer_host(Arc::new(host.clone()))
            .with_target_driver(driver.clone())
            .with_recognizer(recognizer.clone());
        config.baselines = Some(fixture.home.path().join("app-baselines"));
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
            driver,
            recognizer,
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
    fn write_check(&self, text: &str) {
        fs::write(self.fixture.repo.join("check.yaml"), text).unwrap();
    }
    fn write(&self, name: &str, text: &str) {
        fs::write(self.fixture.repo.join(name), text).unwrap();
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

/// `target.status` of a peer target with no window open: confirmed, as of
/// now, on the screen it starts with.
fn assert_no_window_open(status: &Value) {
    let mut window = status["window"].clone();
    let as_of = window
        .as_object_mut()
        .unwrap_or_else(|| panic!("no window in {status}"))
        .remove("as_of")
        .unwrap();
    let as_of = as_of.as_str().unwrap();
    let now = sysemble_runtime::oplog::now_timestamp();
    assert!(
        as_of.len() == now.len() && as_of.ends_with('Z') && as_of <= now.as_str(),
        "{as_of}"
    );
    assert_eq!(
        window,
        json!({
            "known": true, "open": false, "fullscreen": false, "resizes": false,
            "current_width": 1280, "current_height": 800
        })
    );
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
    assert_no_window_open(s);
    assert_eq!(bench.host.with(|s| s.launched.len()), 1);
    // Its place in the window ledger.
    let window = bench.host.with(|s| s.launched[0].window.clone()).unwrap();
    assert_eq!(
        (window.env.as_str(), window.target.as_deref()),
        ("dev", Some("main"))
    );
    ok(&c.call("target.down", json!({"env":"dev","keep":true})));
    let stopped = bench.status();
    assert_eq!(ok(&stopped)["state"], "stopped");
    assert_no_window_open(ok(&stopped));
    // The workspace stopped too: answered from the record, the same.
    ok(&c.call("env.down", json!({"env":"dev"})));
    let from_record = bench.status();
    assert!(ok(&from_record).get("peer").is_none(), "{from_record}");
    assert_no_window_open(ok(&from_record));
    bench.workspace();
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

/// MV contract item 29, acceptance 10: once the guest has changed its screen,
/// the range of the pointer and the size in the receipt are the new ones, and
/// the frame of the same moment has that size.
#[test]
fn the_pointer_of_a_peer_target_follows_the_size_of_its_screen() {
    let bench = Bench::new("peer-resized", None);
    let c = bench.workspace();
    bench.write("pointer.yaml", &format!("{PEER}pointer: true\n"));
    ok(&bench.up("pointer.yaml"));
    let show = |width: u32, height: u32| {
        let rgb = vec![40; (width * height * 3) as usize];
        let png = Picture::from_rgb(width, height, rgb).unwrap().encode();
        bench.host.with(|state| {
            state.screen = Some((width, height));
            state.picture = Some((png, width, height));
        });
    };
    let click = |at: &str| {
        c.call(
            "target.input",
            json!({"env": "dev", "pointer": [format!("click:{at}")]}),
        )
    };
    // At each size: a point only this one has, and one only the other has.
    for (width, height, inside, outside) in [
        (1280, 800, "1279,799", "1000,1000"),
        (1024, 1200, "1000,1000", "1279,799"),
    ] {
        show(width, height);
        let sent = click(inside);
        assert_eq!(
            ok(&sent)["screen"],
            json!({"width": width, "height": height}),
            "{sent}"
        );
        let refused = click(outside);
        assert_eq!(
            err(&refused)["code"],
            "SYSEMBLE_INVALID_ARGUMENT",
            "{refused}"
        );
        let frame = c.call("target.frame", json!({"env": "dev"}));
        assert_eq!(ok(&frame)["frame"]["width"], width, "{frame}");
        assert_eq!(ok(&frame)["frame"]["height"], height, "{frame}");
    }
}

#[test]
fn an_emulated_target_has_no_peer_block() {
    let bench = Bench::new("peer-emu", None);
    let _c = bench.workspace();
    ok(&bench.up("emulated.yaml"));
    let st = bench.status();
    assert_eq!(ok(&st)["backend"], "emulated");
    assert!(ok(&st).get("window").is_none(), "{st}");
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
fn verdict_entrypoints_are_gated_by_entry_for_peer_targets() {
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
    // check.run goes on to the made-by check: the target an agent started
    // is BUSY (the same answer as for an emulated target).
    let frame = c.call("check.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_eq!(error_code(&frame), "SYSEMBLE_BUSY", "{frame}");
    assert!(
        err(&frame)["message"]
            .as_str()
            .unwrap()
            .contains("a self-test did not leave there"),
        "{frame}"
    );

    // bisect.run keeps the first package's refusal, word for word.
    let frame = c.call(
        "bisect.run",
        json!({"env": "dev", "good": "a", "bad": "b", "build": "true", "file": "check.yaml"}),
    );
    assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
    assert_eq!(
        error_message(&frame),
        "verdicts on a `backend: peer` target are not there yet"
    );
    assert_eq!(
        frame["error"]["details"],
        json!({"backend": "peer", "available": "later", "package": null})
    );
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
fn the_target_helper_is_told_what_draws_its_window() {
    let fixture = Fixture::new("peer-window-program");
    let mut config = fixture.config();
    config.window_program = Some("/opt/app/window".into());
    let runtime = fixture.start_with(config, true, false, None);
    let client = Client::new(runtime.socket_path());
    let waited = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    fs::create_dir_all(fixture.repo.join("images")).unwrap();
    fs::write(fixture.repo.join("images/a.img"), vec![1u8; 8192]).unwrap();
    fs::write(fixture.repo.join("peer.yaml"), PEER).unwrap();
    ok(&client.call("target.up", json!({"env":"dev","file":"peer.yaml"})));
    let peer = fixture.home.path().join("targets/dev/main/peer");
    let args = fs::read_to_string(peer.join("helper-args.txt")).unwrap();
    let first = args.lines().next().unwrap();
    assert!(
        first.contains(" --control-stdin --window-program /opt/app/window "),
        "{first}"
    );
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

// ---- P2a: the two gates and the refusal table (MP2 contract items 1-2) ----

fn peer_details(method: &str, available: &str, package: Option<&str>, step: Option<u32>) -> Value {
    let mut details = json!({
        "backend": "peer",
        "method": method,
        "available": available,
        "package": package,
    });
    if let Some(step) = step {
        details["step"] = json!(step);
    }
    details
}

fn assert_peer_refusal(
    frame: &Value,
    method: &str,
    available: &str,
    package: Option<&str>,
    step: Option<u32>,
    message: &str,
) {
    assert_eq!(
        error_code(frame),
        "SYSEMBLE_INVALID_ARGUMENT",
        "{method}: {frame}"
    );
    assert_eq!(error_message(frame), message, "{method}: {frame}");
    assert_eq!(
        frame["error"]["details"],
        peer_details(method, available, package, step),
        "{method}: {frame}"
    );
}

/// Read the budget's occupant list by asking for a peer target that cannot
/// fit. The refusal happens before any target is made.
fn budget_occupants(bench: &Bench, c: &Client) -> String {
    bench.write(
        "budget-probe.yaml",
        &PEER.replace("memory_mb: 512", "memory_mb: 100000"),
    );
    let frame = c.call(
        "target.up",
        json!({"env": "dev", "file": "budget-probe.yaml"}),
    );
    assert_eq!(error_code(&frame), "SYSEMBLE_BUDGET_EXCEEDED", "{frame}");
    let message = error_message(&frame);
    message
        .split_once("occupied by: ")
        .expect("a budget refusal with its occupants")
        .1
        .to_string()
}

fn evidence_count(bench: &Bench) -> usize {
    fs::read_dir(bench.fixture.home.path().join("evidence"))
        .map(|entries| entries.count())
        .unwrap_or(0)
}

/// A check/v1 whose target is `target` and whose steps are `steps`.
fn check_v1(target: &str, steps: &str) -> String {
    format!("apiVersion: sysemble.dev/check/v1\ntarget: {target}\nsteps:\n{steps}")
}

const CHECK_V2_PEER: &str = "apiVersion: sysemble.dev/check/v2\ntargets:\n  main: peer.yaml\nsteps:\n  - boot: {}\n  - assert: {serial: \"booted\"}\n";

#[test]
fn the_peer_refusal_table_answers_every_row_for_both_entries() {
    let bench = Bench::new("peer-gate", None);
    let c = bench.workspace();
    let budget_before = budget_occupants(&bench, &c);
    let jobs = c.call("job.list", json!({}))["result"]["jobs"].clone();
    let evidence = evidence_count(&bench);
    let calls = bench.driver.calls().len();
    let target_dir = bench.fixture.home.path().join("targets/dev/main");
    let ssh = "access:\n  ssh:\n    user: dev\n    password: test-only-password\n";

    // Row 1, definition level: check/v2 with a peer target. It is the same
    // for both entries, and it wins over every step-level row.
    bench.write("check-v2.yaml", CHECK_V2_PEER);
    for method in ["check.run", "verify.run"] {
        let frame = c.call(method, json!({"env": "dev", "file": "check-v2.yaml"}));
        assert_peer_refusal(
            &frame,
            method,
            "later",
            None,
            None,
            "平级被测机还不能用在 `check/v2` 里",
        );
        assert_eq!(
            frame["error"]["next"], "改用 `check/v1`，只写一台被测机",
            "{method}: {frame}"
        );
    }
    let with_text = "apiVersion: sysemble.dev/check/v2\ntargets:\n  main: peer.yaml\nsteps:\n  - boot: {}\n  - assert: {text: \"on screen\"}\n";
    bench.write("check-v2-text.yaml", with_text);
    for method in ["check.run", "verify.run"] {
        let frame = c.call(method, json!({"env": "dev", "file": "check-v2-text.yaml"}));
        assert_peer_refusal(
            &frame,
            method,
            "later",
            None,
            None,
            "平级被测机还不能用在 `check/v2` 里",
        );
    }

    // Row 2: `assert text` in both entries, at step 2.
    let text_check = check_v1(
        "peer.yaml",
        "  - boot: {}\n  - assert: {text: \"on screen\"}\n",
    );
    bench.write_check(&text_check);
    for method in ["check.run", "verify.run"] {
        let frame = c.call(method, json!({"env": "dev", "file": "check.yaml"}));
        assert_peer_refusal(
            &frame,
            method,
            "never",
            None,
            Some(2),
            "平级被测机没有文本缓冲区，画面上的字只能识别，这一步得不到“通过”",
        );
        assert_eq!(
            frame["error"]["next"], "改用 `assert serial`，或用 `emulated` 判定画面上的字",
            "{method}: {frame}"
        );
    }

    // The three steps that enter the target have a way in here, and a
    // verdict takes it from a checker machine (MP2b contract): on a host
    // without that machine's image each is refused before anything begins.
    let sha = "0".repeat(64);
    bench.write("peer-way-in.yaml", &format!("{PEER}{ssh}"));
    for steps in [
        "  - boot: {}\n  - copy: {to: /tmp/tool.sh, src: tool.sh}\n".to_string(),
        "  - boot: {}\n  - assert: {exec: \"true\"}\n".to_string(),
        format!(
            "  - boot: {{}}\n  - assert: {{file_sha256: {{path: /etc/x, sha256: \"{sha}\"}}}}\n"
        ),
    ] {
        bench.write_check(&check_v1("peer-way-in.yaml", &steps));
        let frame = c.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
        assert_eq!(error_code(&frame), "SYSEMBLE_HOST_UNSUPPORTED", "{frame}");
        assert!(
            error_message(&frame).contains(&format!(
                "sysemble-checker:{}",
                sysemble_runtime::target::peer::checker::image::IMAGE_VERSION
            )),
            "{frame}"
        );
    }

    // Row 4: no way in (network: none, or no access.ssh), for each of the
    // three steps, the same answer at both entries (MP2b contract item 2).
    bench.write("peer-none.yaml", &format!("{PEER}network: none\n{ssh}"));
    bench.write(
        "peer-serial.yaml",
        &format!("{PEER}access:\n  serial:\n    user: root\n    password: \"\"\n"),
    );
    let step_kinds = [
        ("copy", "  - boot: {}\n  - copy: {to: /tmp/tool.sh, src: tool.sh}\n", 2),
        (
            "exec",
            "  - boot: {}\n  - wait: {serial: \"booted\"}\n  - assert: {exec: \"true\"}\n",
            3,
        ),
        (
            "file_sha256",
            "  - boot: {}\n  - wait: {serial: \"booted\"}\n  - wait: {serial: \"again\"}\n  - assert: {file_sha256: {path: /etc/x, sha256: \"0000000000000000000000000000000000000000000000000000000000000000\"}}\n",
            4,
        ),
    ];
    for (target, _name) in [("peer-none.yaml", "none"), ("peer-serial.yaml", "no-ssh")] {
        for (label, steps, step) in &step_kinds {
            bench.write_check(&check_v1(target, steps));
            for method in ["check.run", "verify.run"] {
                let frame = c.call(method, json!({"env": "dev", "file": "check.yaml"}));
                assert_peer_refusal(
                    &frame,
                    method,
                    "never",
                    None,
                    Some(*step),
                    "这台被测机没有进出的通道",
                );
                assert_eq!(
                    frame["error"]["next"],
                    "log in at its serial console (`target input --to serial`); for SSH, remove `network: none` and write `access.ssh`",
                    "{target}: {label}: {frame}"
                );
            }
        }
    }

    // None of the refusals made a job, evidence, a target record, or
    // started a machine; the driver was not woken for any of them.
    assert_eq!(c.call("job.list", json!({}))["result"]["jobs"], jobs);
    assert_eq!(evidence_count(&bench), evidence);
    assert_eq!(bench.driver.calls().len(), calls);
    assert_eq!(bench.host.with(|state| state.launched.len()), 0);
    assert!(!target_dir.exists());
    assert_eq!(
        budget_occupants(&bench, &c),
        budget_before,
        "the refused calls changed the budget's occupants"
    );
}

#[test]
fn the_peer_refusal_table_reports_only_the_first_hit_in_step_order() {
    let bench = Bench::new("peer-gate-first", None);
    let c = bench.workspace();

    // Step 2 is `assert text`; step 4 is `assert exec` that verify.run
    // would refuse as well. The first is what is reported.
    let check = check_v1(
        "peer.yaml",
        "  - boot: {}\n  - assert: {text: \"on screen\"}\n  - assert: {serial: \"booted\"}\n  - assert: {exec: \"true\"}\n",
    );
    bench.write_check(&check);
    let frame = c.call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_peer_refusal(
        &frame,
        "verify.run",
        "never",
        None,
        Some(2),
        "平级被测机没有文本缓冲区，画面上的字只能识别，这一步得不到“通过”",
    );

    // And a check.run for which the later step would be row 4: still the
    // first step's row.
    bench.write("peer-none.yaml", &format!("{PEER}network: none\n"));
    let check = check_v1(
        "peer-none.yaml",
        "  - boot: {}\n  - assert: {text: \"on screen\"}\n  - copy: {to: /tmp/tool.sh, src: tool.sh}\n",
    );
    bench.write_check(&check);
    let frame = c.call("check.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_peer_refusal(
        &frame,
        "check.run",
        "never",
        None,
        Some(2),
        "平级被测机没有文本缓冲区，画面上的字只能识别，这一步得不到“通过”",
    );
}

#[test]
fn bisect_run_and_baseline_verify_run_keep_the_first_packages_peer_refusal() {
    let bench = Bench::new("peer-gate-old", None);
    let c = bench.workspace();
    let check = check_v1(
        "peer.yaml",
        "  - boot: {}\n  - assert: {serial: \"booted\"}\n",
    );
    bench.write_check(&check);

    // A bisection keeps the first package's refusal, word for word.
    fs::create_dir_all(bench.fixture.repo.join(".git")).unwrap();
    fs::write(
        bench.fixture.repo.join(".git/HEAD"),
        "ref: refs/heads/main\n",
    )
    .unwrap();
    let frame = c.call(
        "bisect.run",
        json!({"env": "dev", "good": "a", "bad": "b", "build": "true", "file": "check.yaml"}),
    );
    assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
    assert_eq!(
        error_message(&frame),
        "verdicts on a `backend: peer` target are not there yet"
    );
    assert_eq!(
        frame["error"]["details"],
        json!({"backend": "peer", "available": "later", "package": null})
    );
    assert_eq!(
        frame["error"]["next"],
        "make the verdict with an `emulated` target, or wait for a later version"
    );

    // So does a verdict with a baseline (which needs a baseline on disk).
    let baselines = bench.fixture.home.path().join("app-baselines/mini");
    fs::create_dir_all(baselines.join("checks")).unwrap();
    fs::write(
        baselines.join("baseline.yaml"),
        "apiVersion: sysemble.dev/baseline/v1\nname: mini\ndescription: a test baseline\nchecks: [one]\n",
    )
    .unwrap();
    fs::write(
        baselines.join("checks/one.yaml"),
        "apiVersion: sysemble.dev/check/v2\ntargets: [main]\nsteps:\n  - boot: {}\n",
    )
    .unwrap();
    let frame = c.call(
        "verify.run",
        json!({"env": "dev", "file": "check.yaml", "baseline": "mini"}),
    );
    assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
    assert_eq!(
        error_message(&frame),
        "verdicts on a `backend: peer` target are not there yet"
    );
    assert_eq!(
        frame["error"]["details"],
        json!({"backend": "peer", "available": "later", "package": null})
    );
    assert_eq!(
        frame["error"]["next"],
        "make the verdict with an `emulated` target, or wait for a later version"
    );
}

// ---- P2a: the peer target's self-test (MP2 contract items 3-6) ------------

const SSH: &str = "access:\n  ssh:\n    user: dev\n    password: test-only-password\n";
const SSH_LOGIN: &[u8] = b"1.0\n";
const TOOL: &[u8] = b"#!/bin/sh\n";

fn scripted_bench(tag: &str) -> (Bench, Arc<ScriptedExecutor>) {
    let fixture = Fixture::new(tag);
    let host = FakePeerHost::new();
    let driver = Arc::new(FakeTarget::new());
    let recognizer = Arc::new(FakeRecognizer::new());
    let executor = Arc::new(ScriptedExecutor::new());
    let mut config = fixture
        .config()
        .with_peer_host(Arc::new(host.clone()))
        .with_target_driver(driver.clone())
        .with_recognizer(recognizer.clone());
    config.baselines = Some(fixture.home.path().join("app-baselines"));
    config.executor = executor.clone();
    let runtime = fixture.start_with(config, true, false, None);
    (
        Bench {
            fixture,
            runtime,
            host,
            driver,
            recognizer,
        },
        executor,
    )
}

fn argument_after<'a>(request: &'a ExecRequest, option: &str) -> Option<&'a str> {
    request
        .argv
        .iter()
        .position(|argument| argument == option)
        .and_then(|at| request.argv.get(at + 1))
        .map(String::as_str)
}

fn guest_subcommand(request: &ExecRequest) -> Option<&str> {
    let group = request
        .argv
        .iter()
        .position(|argument| argument == "target")?;
    request.argv.get(group + 1).map(String::as_str)
}

fn host_exchange_path(access: &WorkspaceAccess, guest: &str) -> Option<PathBuf> {
    let name = guest.strip_prefix("/run/sysemble/target/")?;
    if name.is_empty() || name.contains('/') {
        return None;
    }
    Some(access.control_dir.join("target").join(name))
}

/// Answer the workspace tool's own subcommands, the way the real
/// `sysemble-guest target …` answers over the forwarded socket: one line of
/// JSON and, for `exec`, the two files it names.
fn install_guest_tool_answers(executor: &ScriptedExecutor) {
    executor.set_capture_hook(|access, request| {
        let subcommand = guest_subcommand(request)?;
        let reply = |value: Value| -> Result<CapturedOutput, ExecError> {
            Ok(CapturedOutput {
                exit_code: 0,
                stdout: format!("{value}\n").into_bytes(),
            })
        };
        match subcommand {
            "exec" => {
                let stdout = host_exchange_path(access, argument_after(request, "--stdout")?)?;
                let stderr = host_exchange_path(access, argument_after(request, "--stderr")?)?;
                std::fs::write(stdout, SSH_LOGIN).ok()?;
                std::fs::write(stderr, b"").ok()?;
                Some(reply(json!({
                    "exit_code": 0,
                    "stdout_bytes": SSH_LOGIN.len(),
                    "stdout_sha256": sysemble_runtime::oplog::sha256_hex(SSH_LOGIN),
                    "stdout_dropped": 0,
                    "stderr_bytes": 0,
                    "stderr_sha256": sysemble_runtime::oplog::sha256_hex(b""),
                    "stderr_dropped": 0,
                    "duration_ms": 1,
                })))
            }
            "put" => Some(reply(json!({
                "bytes": TOOL.len(),
                "sha256": sysemble_runtime::oplog::sha256_hex(TOOL),
            }))),
            "get" | "sha256" => Some(reply(json!({
                "bytes": SSH_LOGIN.len(),
                "sha256": sysemble_runtime::oplog::sha256_hex(SSH_LOGIN),
            }))),
            "probe" => {
                let files: Vec<Value> = request
                    .argv
                    .iter()
                    .enumerate()
                    .filter(|(_, argument)| argument.as_str() == "--file")
                    .filter_map(|(at, _)| request.argv.get(at + 1))
                    .map(|path| json!({"path": path, "kind": "file", "bytes": 1, "readable": true}))
                    .collect();
                Some(reply(json!({"files": files})))
            }
            _ => None,
        }
    });
}

fn run_check(client: &Client) -> Value {
    let started = client.call("check.run", json!({"env": "dev", "file": "check.yaml"}));
    let job = started["result"]["job"]
        .as_str()
        .unwrap_or_else(|| panic!("no job in {started}"))
        .to_string();
    let waited = client.wait_job(&job, 60);
    waited["result"].clone()
}

fn check_step_verdicts(job: &Value) -> Vec<String> {
    job["result"]["runs"][0]["steps"]
        .as_array()
        .unwrap_or_else(|| panic!("no steps in {job}"))
        .iter()
        .map(|step| match step["reason"].as_str() {
            Some(reason) => format!("{}/{reason}", step["verdict"].as_str().unwrap()),
            None => step["verdict"].as_str().unwrap().to_string(),
        })
        .collect()
}

const SERIAL_WITH_LOGIN: &[u8] =
    b"BdsDxe: loading Boot0001\n[    0.000000] Linux version 6.1.0\nhost login: \n";

#[test]
fn a_first_self_test_of_a_peer_target_uses_its_driver_and_serial_and_stage_steps_pass() {
    let bench = Bench::new("peer-check-first", None);
    let c = bench.workspace();
    bench.host.with(|state| {
        state.serial_on_start = SERIAL_WITH_LOGIN.to_vec();
    });
    let check = check_v1(
        "peer.yaml",
        "  - boot: {}\n  - wait: {serial: \"Linux version 6.1.0\"}\n  - wait: {stage: login}\n  - assert: {serial: \"host login:\"}\n  - assert: {stage: login}\n",
    );
    bench.write_check(&check);

    let job = run_check(&c);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["exit_code"], 0, "{job}");
    assert_eq!(job["result"]["verdict"], "pass", "{job}");
    assert_eq!(
        check_step_verdicts(&job),
        vec!["pass", "pass", "pass", "pass", "pass"]
    );
    // The first self-test had no record to pick a driver by; it still
    // started the peer target, and not the workspace's stand-in.
    assert_eq!(bench.host.with(|state| state.launched.len()), 1);
    assert!(
        !bench.driver.calls().iter().any(|call| call == "up"),
        "{:?}",
        bench.driver.calls()
    );

    // The same definition with a serial text that was never printed does
    // not pass.
    bench.write_check(&check.replace("host login:", "never printed:"));
    let job = run_check(&c);
    assert_eq!(job["result"]["verdict"], "fail", "{job}");
}

#[test]
fn a_self_test_replaces_what_the_last_one_left_even_an_emulated_main() {
    let bench = Bench::new("peer-check-replace", None);
    let c = bench.workspace();
    bench.host.with(|state| {
        state.serial_on_start = SERIAL_WITH_LOGIN.to_vec();
    });

    // A first self-test on an emulated main leaves its record behind.
    bench
        .driver
        .set_command("cat /etc/version", b"1.0\n", b"", 0, Duration::ZERO);
    bench.write(
        "emulated-ssh.yaml",
        &format!("{EMULATED}access:\n  ssh:\n    user: root\n    password: test-only-password\n"),
    );
    let emulated_check = check_v1(
        "emulated-ssh.yaml",
        "  - boot: {}\n  - assert: {exec: \"cat /etc/version\", expect_stdout: \"1.0\"}\n",
    );
    bench.write_check(&emulated_check);
    let job = run_check(&c);
    assert_eq!(job["result"]["verdict"], "pass", "{job}");
    assert!(bench.driver.calls().contains(&"up".to_string()));
    assert_eq!(bench.host.with(|state| state.launched.len()), 0);

    // The next self-test names a peer target. The emulated main is stopped
    // by the driver of its old record, and the peer starts on its own.
    let before = bench.driver.calls().len();
    let check = check_v1(
        "peer.yaml",
        "  - boot: {}\n  - assert: {serial: \"host login:\"}\n",
    );
    bench.write_check(&check);
    let job = run_check(&c);
    assert_eq!(job["result"]["verdict"], "pass", "{job}");
    assert_eq!(bench.host.with(|state| state.launched.len()), 1);
    assert!(
        bench.driver.calls()[before..]
            .iter()
            .any(|call| call == "down"),
        "{:?}",
        &bench.driver.calls()[before..]
    );
    assert_eq!(bench.host.with(|state| state.stopped), 0);

    // And a second peer self-test clears the peer one too.
    let job = run_check(&c);
    assert_eq!(job["result"]["verdict"], "pass", "{job}");
    assert_eq!(bench.host.with(|state| state.launched.len()), 2);
    assert_eq!(bench.host.with(|state| state.stopped), 1);
}

#[test]
fn a_peer_target_an_agent_started_is_busy_before_the_peer_room_is_asked() {
    let bench = Bench::new("peer-check-busy", None);
    let c = bench.workspace();
    bench.write_check(&check_v1(
        "peer.yaml",
        "  - boot: {}\n  - assert: {serial: \"host login:\"}\n",
    ));
    ok(&bench.up("peer.yaml"));
    let before = bench.host.with(|state| state.launched.len());
    let frame = c.call("check.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_eq!(error_code(&frame), "SYSEMBLE_BUSY", "{frame}");
    assert!(
        error_message(&frame).contains("a self-test did not leave there"),
        "{frame}"
    );
    assert_eq!(bench.host.with(|state| state.launched.len()), before);
}

#[test]
fn the_peer_room_counts_other_peer_targets_before_a_self_test_starts() {
    let bench = Bench::new("peer-check-room", None);
    let c = bench.workspace();
    ok(&c.call(
        "target.up",
        json!({"env": "dev", "file": "peer.yaml", "name": "a"}),
    ));
    ok(&c.call(
        "target.up",
        json!({"env": "dev", "file": "peer.yaml", "name": "b"}),
    ));
    bench.write_check(&check_v1(
        "peer.yaml",
        "  - boot: {}\n  - assert: {serial: \"host login:\"}\n",
    ));
    let jobs = c.call("job.list", json!({}))["result"]["jobs"].clone();
    let launched = bench.host.with(|state| state.launched.len());
    let frame = c.call("check.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_eq!(error_code(&frame), "SYSEMBLE_BUDGET_EXCEEDED", "{frame}");
    assert!(
        error_message(&frame).contains("already has 2 peer targets (a, b)"),
        "{frame}"
    );
    assert_eq!(bench.host.with(|state| state.launched.len()), launched);
    assert_eq!(c.call("job.list", json!({}))["result"]["jobs"], jobs);
}

#[test]
fn a_peer_self_test_is_in_the_memory_budget_with_the_same_words_as_peer_room() {
    // The workspace (4096 MiB by default) leaves 504 MiB of 4600: the
    // peer target's 512 MiB does not fit.
    let bench = Bench::new("peer-check-mem", Some(4600));
    let c = bench.workspace();
    bench.write_check(&check_v1(
        "peer.yaml",
        "  - boot: {}\n  - assert: {serial: \"host login:\"}\n",
    ));
    let frame = c.call("check.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_eq!(error_code(&frame), "SYSEMBLE_BUDGET_EXCEEDED", "{frame}");
    let message = error_message(&frame);
    assert!(message.contains("would become 4608 MiB"), "{message}");
    assert!(message.contains("occupied by: dev (4096 MiB)"), "{message}");
    assert!(
        message.contains("virtual machines of other programs on this host take memory too"),
        "{message}"
    );
    assert_eq!(bench.host.with(|state| state.launched.len()), 0);
}

#[test]
fn a_peer_target_the_agent_made_is_busy_even_when_two_other_peers_fill_the_room() {
    let bench = Bench::new("peer-check-busy-first", None);
    let c = bench.workspace();
    // The agent's main is emulated, so two other peers fit beside it; the
    // check names a peer definition and must answer BUSY, not the budget.
    ok(&c.call("target.up", json!({"env": "dev", "file": "emulated.yaml"})));
    ok(&c.call(
        "target.up",
        json!({"env": "dev", "file": "peer.yaml", "name": "a"}),
    ));
    ok(&c.call(
        "target.up",
        json!({"env": "dev", "file": "peer.yaml", "name": "b"}),
    ));
    bench.write_check(&check_v1(
        "peer.yaml",
        "  - boot: {}\n  - assert: {serial: \"host login:\"}\n",
    ));
    let frame = c.call("check.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_eq!(error_code(&frame), "SYSEMBLE_BUSY", "{frame}");
    assert!(
        error_message(&frame).contains("a self-test did not leave there"),
        "{frame}"
    );
}

#[test]
fn copy_exec_and_file_sha256_go_through_ssh_on_a_peer_self_test() {
    let (bench, executor) = scripted_bench("peer-check-ssh");
    let c = bench.workspace();
    install_guest_tool_answers(&executor);
    fs::create_dir_all(bench.fixture.repo.join("tools")).unwrap();
    fs::write(bench.fixture.repo.join("tools/tool.sh"), TOOL).unwrap();
    bench.write("peer-ssh.yaml", &format!("{PEER}network: ssh\n{SSH}"));

    let check = format!(
        "apiVersion: sysemble.dev/check/v1\ntarget: peer-ssh.yaml\nsteps:\n  - boot: {{}}\n  - copy: {{to: /tmp/tool.sh, src: tools/tool.sh}}\n  - assert: {{exec: \"cat /etc/version\", expect_stdout: \"1.0\"}}\n  - assert: {{file_sha256: {{path: /etc/version, sha256: \"{}\"}}}}\n  - copy: {{from: /etc/version, dst: out/version}}\n",
        sysemble_runtime::oplog::sha256_hex(SSH_LOGIN)
    );
    bench.write_check(&check);
    let job = run_check(&c);
    assert_eq!(job["state"], "succeeded", "{job}");
    assert_eq!(job["exit_code"], 0, "{job}");
    assert_eq!(job["result"]["verdict"], "pass", "{job}");
    assert_eq!(
        check_step_verdicts(&job),
        vec!["pass", "pass", "pass", "pass", "pass"]
    );

    let subcommands: Vec<String> = executor
        .capture_requests
        .lock()
        .unwrap()
        .iter()
        .filter_map(|request| guest_subcommand(request).map(str::to_string))
        .collect();
    for wanted in ["put", "exec", "sha256", "get"] {
        assert!(
            subcommands.iter().any(|subcommand| subcommand == wanted),
            "{wanted} not asked: {subcommands:?}"
        );
    }
}

#[test]
fn a_boot_after_a_power_cut_has_a_network_card_again() {
    let (bench, executor) = scripted_bench("peer-check-cut");
    let c = bench.workspace();
    install_guest_tool_answers(&executor);
    bench.write("peer-ssh.yaml", &format!("{PEER}network: ssh\n{SSH}"));
    bench.host.with(|state| {
        state.serial_on_start = SERIAL_WITH_LOGIN.to_vec();
    });
    let check = "apiVersion: sysemble.dev/check/v1\ntarget: peer-ssh.yaml\nsteps:\n  - boot: {}\n  - fault: {power_cut: {when_serial: \"host login:\"}}\n  - boot: {}\n  - assert: {exec: \"true\"}\n";
    bench.write_check(check);
    let job = run_check(&c);
    assert_eq!(job["result"]["verdict"], "pass", "{job}");
    assert_eq!(
        check_step_verdicts(&job),
        vec!["pass", "pass", "pass", "pass"]
    );
    assert_eq!(bench.host.with(|state| state.launched.len()), 2);
    assert!(
        bench.host.with(|state| state.launched[1].network),
        "the machine started after the cut has no network card"
    );
}

#[test]
fn waiting_for_text_on_a_peer_target_is_only_recognition_and_says_so() {
    let bench = Bench::new("peer-check-text", None);
    let c = bench.workspace();
    let picture = Picture::from_rgb(1280, 800, vec![90u8; 1280 * 800 * 3]).unwrap();
    let png = picture.encode();
    let digest = sysemble_runtime::oplog::sha256_hex(&png);
    bench
        .host
        .with(|state| state.picture = Some((png.clone(), 1280, 800)));
    bench.recognizer.answer(
        &digest,
        Ok(vec![Found {
            text: "host login:".to_string(),
            x: 10,
            y: 10,
            width: 200,
            height: 24,
        }]),
    );
    bench.write_check(&check_v1(
        "peer.yaml",
        "  - boot: {}\n  - wait: {text: \"host login:\"}\n  - assert: {stage: login}\n",
    ));
    let job = run_check(&c);
    assert_eq!(job["result"]["verdict"], "inconclusive", "{job}");
    assert_eq!(job["result"]["reason"], "approximate_only", "{job}");
    assert_eq!(
        check_step_verdicts(&job),
        vec!["pass", "pass", "inconclusive/approximate_only"]
    );
    assert_eq!(job["result"]["runs"][0]["steps"][1]["source"], "ocr");
    let limitations = job["result"]["limitations"].as_array().unwrap();
    assert!(
        limitations.iter().any(|text| text
            .as_str()
            .unwrap_or("")
            .contains("text recognition, which is approximate")),
        "{limitations:?}"
    );
}

#[test]
fn the_peer_refusal_table_answers_in_english_after_translation() {
    let bench = Bench::new("peer-gate-i18n", None);
    let c = bench.workspace();
    let catalog: Value = serde_json::from_str(
        &fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join("sysemble-api/i18n/en/runtime.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let en = |source: &str| catalog[source].as_str().unwrap().to_string();

    bench.write("check-v2.yaml", CHECK_V2_PEER);
    let frame = c.call_in_lang(
        "check.run",
        json!({"env": "dev", "file": "check-v2.yaml"}),
        "en",
    );
    assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
    assert_eq!(
        error_message(&frame),
        en("平级被测机还不能用在 `check/v2` 里"),
        "{frame}"
    );
    assert_eq!(
        frame["error"]["next"],
        en("改用 `check/v1`，只写一台被测机"),
        "{frame}"
    );

    bench.write_check(&check_v1(
        "peer.yaml",
        "  - boot: {}\n  - assert: {text: \"on screen\"}\n",
    ));
    let frame = c.call_in_lang(
        "check.run",
        json!({"env": "dev", "file": "check.yaml"}),
        "en",
    );
    assert_eq!(
        error_message(&frame),
        en("平级被测机没有文本缓冲区，画面上的字只能识别，这一步得不到“通过”"),
        "{frame}"
    );
    assert_eq!(
        frame["error"]["next"],
        en("改用 `assert serial`，或用 `emulated` 判定画面上的字"),
        "{frame}"
    );

    bench.write_check(&check_v1(
        "peer.yaml",
        "  - boot: {}\n  - copy: {to: /tmp/tool.sh, src: tool.sh}\n",
    ));
    let frame = c.call_in_lang(
        "check.run",
        json!({"env": "dev", "file": "check.yaml"}),
        "en",
    );
    assert_eq!(
        error_message(&frame),
        "this target has no way in or out",
        "{frame}"
    );
}
