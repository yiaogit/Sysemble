//! Memory is counted from before a machine is launched until it is gone (MP
//! contract item 6, MP2 contract item 8): starts that ask for the last room
//! at the same time, and what gives the room back.

mod checker_support;
mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use checker_support::{Bench, EXEC};
use serde_json::{json, Value};
use support::*;
use sysemble_runtime::supervisor::BudgetLimits;

/// A bench on a host with `spare` MiB more than its workspace `dev` takes.
fn bench_with(
    tag: &str,
    spare: u64,
    change: impl FnOnce(&mut sysemble_runtime::supervisor::SupervisorConfig),
) -> Bench {
    Bench::with(tag, |config| {
        config.limits = BudgetLimits {
            max_count: 10,
            max_memory_mb: 4096 + spare,
        };
        change(config);
    })
}

/// Who takes memory, without the sentence about other programs.
fn taking(bench: &Bench) -> String {
    let said = bench.occupants();
    said.split(';').next().unwrap_or_default().to_string()
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn target_up(client: &Client, env: &str) -> Value {
    client.call("target.up", json!({"env": env, "file": "peer.yaml"}))
}

fn refused_beside(frame: &Value, occupant: &str) {
    assert_eq!(error_code(frame), "SYSEMBLE_BUDGET_EXCEEDED", "{frame}");
    assert!(error_message(frame).contains(occupant), "{frame}");
}

#[test]
fn of_two_targets_started_at_once_for_the_last_room_one_is_refused() {
    // The second workspace, and one target of 512 MiB.
    let bench = bench_with("room-race", 2048 + 700, |_| {});
    let waited = bench
        .client
        .up("other", &bench.fixture.repo, json!({"memory_mb": 2048}));
    assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
    let machines = &bench.host.others;
    // One after the other in both orders, then both at once.
    for round in 0..8 {
        let before = machines.with(|state| {
            state.starts_held = true;
            state.launched.len()
        });
        let order = if round % 2 == 0 {
            ["dev", "other"]
        } else {
            ["other", "dev"]
        };
        let (told, answers) = mpsc::channel();
        std::thread::scope(|scope| {
            for (position, env) in order.into_iter().enumerate() {
                let (told, client) = (told.clone(), &bench.client);
                scope.spawn(move || told.send((env, target_up(client, env))).unwrap());
                if round < 2 && position == 0 {
                    until("the first was never launched", || {
                        machines.with(|state| state.launched.len()) == before + 1
                    });
                }
            }
            // The one that was let in waits; what comes now is the refusal.
            let (loser, frame) = answers.recv_timeout(Duration::from_secs(30)).unwrap();
            let winner = if loser == "dev" { "other" } else { "dev" };
            machines.with(|state| state.starts_held = false);
            refused_beside(&frame, &format!("starting {winner}/main (512 MiB)"));
            if round < 2 {
                assert_eq!(winner, order[0]);
            }
            let (env, frame) = answers.recv_timeout(Duration::from_secs(30)).unwrap();
            assert_eq!(env, winner);
            assert!(frame.get("result").is_some(), "{frame}");
            // Up, it is named without that word.
            refused_beside(
                &target_up(&bench.client, loser),
                &format!(", {winner}/main (512 MiB)"),
            );
            let down = bench.client.call("target.down", json!({"env": winner}));
            assert!(down.get("result").is_some(), "{down}");
        });
        assert_eq!(machines.with(|state| state.launched.len()), before + 1);
    }
}

#[test]
fn a_target_that_does_not_start_gives_its_room_back() {
    let bench = bench_with("room-failed", 700, |_| {});
    for late in [false, true] {
        bench.host.others.with(|state| {
            state.never_up = late;
            state.fail_start = (!late).then(|| "no virtualization".to_string());
        });
        let frame = target_up(&bench.client, "dev");
        assert!(frame.get("error").is_some(), "{frame}");
        assert_eq!(taking(&bench), "dev (4096 MiB)", "{late}");
    }
    let frame = target_up(&bench.client, "dev");
    assert!(frame.get("result").is_some(), "{frame}");
}

#[test]
fn a_verdict_has_the_room_of_both_its_machines_before_either_is_launched() {
    let (reached, go) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (told, wait) = (Arc::clone(&reached), Arc::clone(&go));
    // Room for the verdict's 512 and 512 MiB and no third.
    let bench = bench_with("room-verdict", 1024 + 100, |config| {
        config.peer_verdict_before_take = Some(Arc::new(move || {
            told.store(true, Ordering::SeqCst);
            while !wait.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
            }
        }));
    });
    let job = bench.start(EXEC);
    until("the verdict never began", || reached.load(Ordering::SeqCst));
    assert_eq!(bench.host.others.with(|state| state.launched.len()), 0);
    assert_eq!(bench.host.with(|state| state.launched.len()), 0);
    let both = format!("dev (4096 MiB), checker:{job} (512 MiB), verdict:{job} (512 MiB)");
    assert_eq!(taking(&bench), both);
    refused_beside(&target_up(&bench.client, "dev"), &both);

    // Cancelled before there is a machine: both rooms are free.
    bench.client.call("job.cancel", json!({"job": job}));
    go.store(true, Ordering::SeqCst);
    let waited = bench.client.wait_job(&job, 60);
    assert_eq!(waited["result"]["state"], "cancelled", "{waited}");
    assert_eq!(taking(&bench), "dev (4096 MiB)");

    // The other way round: a target that is being started keeps it out.
    bench.host.others.with(|state| state.starts_held = true);
    std::thread::scope(|scope| {
        let up = scope.spawn(|| target_up(&bench.client, "dev"));
        until("the target was never launched", || {
            bench.host.others.with(|state| state.launched.len()) == 1
        });
        let frame = bench
            .client
            .call("verify.run", json!({"env": "dev", "file": "check.yaml"}));
        bench.host.others.with(|state| state.starts_held = false);
        refused_beside(&frame, "starting dev/main (512 MiB)");
        let up = up.join().unwrap();
        assert!(up.get("result").is_some(), "{up}");
    });
}

#[test]
fn of_two_workspaces_let_in_at_once_for_the_last_room_one_is_refused() {
    let bench = bench_with("room-workspaces", 2048 + 700, |config| {
        // The time between the answer and the record.
        config.up_test_pause = Some(Duration::from_millis(300));
    });
    let up = |name: &str| {
        bench.client.call(
            "env.up",
            json!({"name": name, "repo": bench.fixture.repo.display().to_string(), "memory_mb": 2048}),
        )
    };
    for round in 0..3 {
        let names = [format!("a{round}"), format!("b{round}")];
        let frames: Vec<Value> = std::thread::scope(|scope| {
            let asked: Vec<_> = names.iter().map(|name| scope.spawn(|| up(name))).collect();
            asked.into_iter().map(|one| one.join().unwrap()).collect()
        });
        let winner = usize::from(frames[0].get("error").is_some());
        refused_beside(
            &frames[1 - winner],
            &format!("starting {} (2048 MiB)", names[winner]),
        );
        let job = frames[winner]["result"]["job"].as_str().expect("a job");
        let waited = bench.client.wait_job(job, 60);
        assert_eq!(waited["result"]["state"], "succeeded", "{waited}");
        let gone = bench.client.call("env.down", json!({"env": names[winner]}));
        assert!(gone.get("error").is_none(), "{gone}");
    }
}
