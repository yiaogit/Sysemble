//! `assert: {probe: {tcp_only: …}}` (design 0038 §7): the runtime looks at
//! every TCP port of a peer target from the other end of its network card, in
//! a self-test and in a sealed verdict, and what the record says of it.

mod checker_support;
mod support;
mod wire_guest;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use checker_support::*;
use serde_json::{json, Value};
use support::*;

/// Says that it is over, also when the test fails: the guests are waited for.
struct Over(Arc<AtomicBool>);

impl Drop for Over {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Plays the guest of every machine that is started while `run` runs.
fn with_guests<T>(bench: &Bench, open: &'static [u16], run: impl FnOnce() -> T) -> T {
    let stop = Arc::new(AtomicBool::new(false));
    std::thread::scope(|scope| {
        let watching = Arc::clone(&stop);
        let others = bench.host.others.clone();
        scope.spawn(move || {
            while !watching.load(Ordering::SeqCst) {
                if let Some(wire) = others.with(|state| state.wire.take()) {
                    let stop = Arc::clone(&watching);
                    scope.spawn(move || wire_guest::play_guest(wire, open, stop));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let _over = Over(Arc::clone(&stop));
        run()
    })
}

fn bench(tag: &str) -> Bench {
    Bench::with(tag, |config| config.sweep_per_ms = Some(200))
}

fn step(only: &str) -> String {
    format!("  - assert: {{probe: {{tcp_only: {only}}}}}\n")
}

fn self_test(bench: &Bench, steps: &str) -> Value {
    bench.write("check.yaml", &check_of(steps));
    let started = bench
        .client
        .call("check.run", json!({"env": "dev", "file": "check.yaml"}));
    assert!(started.get("error").is_none(), "{started}");
    let job = started["result"]["job"].as_str().unwrap();
    bench.client.wait_job(job, 120)["result"]["result"].clone()
}

#[test]
fn a_self_test_looks_at_every_port_without_a_checker() {
    let bench = bench("every-port-self");
    let result = with_guests(&bench, &[22, 8080], || self_test(&bench, &step("[22]")));
    assert_eq!(result["verdict"], "fail", "{result}");
    let record = &result["runs"][0]["steps"][1];
    assert_eq!(record["probe"]["from"], "runtime");
    assert_eq!(record["probe"]["seen"], "every_port");
    assert_eq!(
        record["probe"]["ports"],
        json!({"open": [22, 8080], "open_count": 2, "closed": 65533, "no_answer": 0})
    );
    let detail = record["detail"].as_str().unwrap();
    assert!(
        detail.contains("2 take a connection (22, 8080)"),
        "{detail}"
    );
    assert!(
        detail.ends_with("`tcp_only` does not allow 8080"),
        "{detail}"
    );
    assert!(bench.host.with(|state| state.launched.is_empty()));
}

#[test]
fn only_the_ports_a_check_allows_may_be_open() {
    let bench = bench("every-port");
    with_guests(&bench, &[22, 8080], || {
        let judged = bench.judge(&step("[22, 443, 8080]"));
        assert_eq!(judged.verdict(), "pass", "{}", judged.result);
        assert_eq!(
            judged.manifest["runs"][0]["steps"][1]["probe"]["ports"]["open"],
            json!([22, 8080])
        );
        // The checker is not asked, so no request to it is written down.
        assert!(!judged.files().contains_key("steps/2/checker.json"));
        let judged = bench.judge(&step("[]"));
        assert_eq!(judged.verdict(), "fail", "{}", judged.result);
    });
}

#[test]
fn a_machine_that_is_not_there_is_no_machine_without_open_ports() {
    let bench = bench("every-port-away");
    // Nobody plays the guest.
    let judged = bench.judge(&step("[]"));
    assert_eq!(judged.verdict(), "inconclusive", "{}", judged.result);
    let record = &judged.steps[1];
    assert_eq!(record["reason"], "no_access", "{record}");
    let detail = record["detail"].as_str().unwrap();
    assert!(detail.contains("says nothing about its ports"), "{detail}");
}

#[test]
fn it_is_refused_where_there_is_no_card_to_look_at() {
    let bench = bench("every-port-refused");
    let call = |target: &str, method: &str| {
        bench.write("peer.yaml", target);
        bench.write("check.yaml", &check_of(&step("[22]")));
        bench
            .client
            .call(method, json!({"env": "dev", "file": "check.yaml"}))
    };
    let emulated =
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: aarch64\nmemory_mb: 512\n";
    let without = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: aarch64\nbackend: peer\nmemory_mb: 512\nnetwork: none\n";
    for method in ["check.run", "verify.run"] {
        let frame = call(emulated, method);
        assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
        assert!(error_message(&frame).contains("`tcp_only`"), "{frame}");
        assert_eq!(frame["error"]["details"]["backend"], "emulated");
        let frame = call(without, method);
        assert_eq!(error_code(&frame), "SYSEMBLE_INVALID_ARGUMENT", "{frame}");
        assert_eq!(frame["error"]["details"]["step"], 2, "{frame}");
    }
    // The other probes still need the checker in a self-test, also behind one
    // that does not.
    bench.write("peer.yaml", TARGET);
    bench.write(
        "check.yaml",
        &check_of(&format!(
            "{}  - assert: {{probe: {{tcp: 22, expect: open}}}}\n",
            step("[22]")
        )),
    );
    let frame = bench
        .client
        .call("check.run", json!({"env": "dev", "file": "check.yaml"}));
    assert_eq!(frame["error"]["details"]["step"], 3, "{frame}");
}
