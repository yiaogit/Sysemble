use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sysemble_runtime::oplog::{Oplog, OplogEntry, QueryFilters};

fn main() {
    let n: u64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let dir = std::env::args().nth(2).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let log = Oplog::open(&dir).unwrap();
    let start = UNIX_EPOCH + Duration::from_secs(1_767_225_600); // 2026-01-01
    let span = 365 * 86400u64;
    let t0 = Instant::now();
    let methods = [
        "env.exec",
        "env.up",
        "target.ui",
        "verify.run",
        "evidence.seal",
        "env.checkpoint",
    ];
    for i in 0..n {
        let at: SystemTime = start + Duration::from_millis(i * span * 1000 / n);
        let m = methods[(i % 6) as usize];
        log.append_at(
            OplogEntry {
                session: "s".into(),
                actor: sysemble_api::Actor::Agent,
                method: m.into(),
                target: format!("w{}", i % 20),
                params_sha256: "0".repeat(64),
                summary: format!("{m}: something about step {i}"),
                result: if i % 50 == 0 {
                    "SYSEMBLE_TIMEOUT".into()
                } else {
                    "ok".into()
                },
                duration_ms: i % 1000,
                job: None,
            },
            at,
        )
        .unwrap();
    }
    let append = t0.elapsed();
    let bytes: u64 = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().metadata().unwrap().len())
        .sum();
    let q = |f: QueryFilters| {
        let t = Instant::now();
        let out = log.query(&f).unwrap();
        (t.elapsed(), out.matched)
    };
    let last50 = q(QueryFilters {
        limit: 50,
        ..Default::default()
    });
    let env = q(QueryFilters {
        env: Some("w3".into()),
        limit: 50,
        ..Default::default()
    });
    let method = q(QueryFilters {
        method: Some("evidence.seal".into()),
        ..Default::default()
    });
    let since = q(QueryFilters {
        since_ms: Some(1_767_225_600_000 + 350 * 86_400_000),
        limit: 50,
        ..Default::default()
    });
    let t = Instant::now();
    let v = log.verify().unwrap();
    let verify = t.elapsed();
    let t = Instant::now();
    let reopened = Oplog::open(&dir).unwrap();
    let open = t.elapsed();
    let _ = reopened.last_seq();
    println!(
        "n={n} bytes={bytes} append={:.1}s ({:.0}/s)",
        append.as_secs_f64(),
        n as f64 / append.as_secs_f64()
    );
    println!("query last50 {:?} matched {}", last50.0, last50.1);
    println!("query env    {:?} matched {}", env.0, env.1);
    println!("query method {:?} matched {}", method.0, method.1);
    println!("query since  {:?} matched {}", since.0, since.1);
    println!("verify       {:?} lines {:?}", verify, v.lines);
    println!("open         {:?}", open);
}
