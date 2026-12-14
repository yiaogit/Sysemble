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
    assert_eq!(
        p["network"],
        json!({"mode":"none","address":null,"dropped_outbound":0,"dropped_to_gateway":0})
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
        (
            "target.exec",
            json!({"env":"dev","argv":["true"]}),
            "later",
            json!("P1b"),
        ),
        (
            "target.copy",
            json!({"env":"dev","src":"x","to":"/x"}),
            "later",
            json!("P1b"),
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
    assert_eq!(
        first,
        format!(
            "serve --mode target --state-dir {} --name dev.main --disk {} --cpus 2 --memory-mb 512 --display 1280x800 --control-stdin",
            peer.display(),
            peer.join("disk.img").display()
        )
    );
    for forbidden in ["--repo", "--image-dir", "--mac"] {
        assert!(!first.contains(forbidden), "{forbidden}: {first}");
    }
}
