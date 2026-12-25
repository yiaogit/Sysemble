//! How many files a verdict with a checker machine has open: none more once
//! it has ended, however it ended, and not many while it runs. The runtime
//! lives in an app that starts with room for 256.
//!
//! One test in a binary of its own: what is counted is the whole process's.

mod checker_support;
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use checker_support::*;
use serde_json::json;
use sysemble_runtime::target::peer::checker::fake::Trouble;

/// What this process has open, by what it leads to; `None` where there is
/// no way to tell.
fn open_files() -> Option<Vec<String>> {
    let mut found: Vec<String> = fs::read_dir("/proc/self/fd")
        .ok()?
        .flatten()
        .filter_map(|entry| fs::read_link(entry.path()).ok())
        .map(|path| path.to_string_lossy().into_owned())
        // This very listing.
        .filter(|path| !path.starts_with("/proc/"))
        .collect();
    found.sort();
    Some(found)
}

/// The kinds of `files`, for a person.
fn kinds(files: &[String]) -> String {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        *count
            .entry(file.split(['[', '(']).next().unwrap_or(file))
            .or_default() += 1;
    }
    format!("{} open: {count:?}", files.len())
}

/// Wait until no more than `before` are open; what is open then.
fn settled(before: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let now = open_files().unwrap();
        if now.len() <= before || Instant::now() >= deadline {
            return now;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The most that was open while `work` ran.
fn peak_of(work: impl FnOnce()) -> Vec<String> {
    let most = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (most, stop) = (Arc::clone(&most), Arc::clone(&stop));
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let now = open_files().unwrap();
                let mut most = most.lock().unwrap();
                if now.len() > most.len() {
                    *most = now;
                }
                drop(most);
                std::thread::sleep(Duration::from_micros(500));
            }
        })
    };
    work();
    stop.store(true, Ordering::SeqCst);
    watcher.join().unwrap();
    let most = most.lock().unwrap().clone();
    most
}

#[test]
fn a_verdict_leaves_nothing_open_and_holds_little_while_it_runs() {
    if open_files().is_none() {
        eprintln!("skipped: this system has no /proc/self/fd to count by");
        return;
    }
    let bench = Bench::with("checker-files", |config| {
        config.checker.patience.grace = Duration::from_millis(300);
    });
    bench.command("id -un", 0, b"root\n");
    bench
        .host
        .with(|state| state.files.insert("/large".to_string(), vec![5u8; 300_000]));
    let everything = format!("{EXEC}  - copy: {{from: /large, dst: large}}\n{EXEC}");
    // Whatever is opened once, by the first.
    bench.judge(&everything);
    // The stand-in keeps the last card it was given, as the real helper has
    // it in another process.
    let let_go = || bench.host.others.with(|state| state.wire = None);
    let_go();
    let before = settled(0);
    println!("between verdicts: {}", kinds(&before));

    let check = |how: &str, work: &dyn Fn()| {
        let peak = peak_of(work);
        let_go();
        let after = settled(before.len());
        println!("{how}: at most {}", kinds(&peak));
        println!("{how}: after it {}", kinds(&after));
        assert!(
            after.len() <= before.len(),
            "{how} left files open:\n{after:#?}\nbefore:\n{before:#?}"
        );
        let held = peak.len() - before.len();
        println!("{how}: {held} of its own");
        assert!(held <= HELD_MAX, "{how} held {}", kinds(&peak));
    };
    check("a verdict that passes", &|| {
        assert_eq!(bench.judge(&everything).verdict(), "pass");
    });
    check("one that fails", &|| {
        let judged = bench.judge("  - assert: {exec: \"id -un\", expect_stdout: \"nobody\"}\n");
        assert_eq!(judged.verdict(), "fail");
    });
    for trouble in [
        Trouble::NoStart,
        Trouble::Dies,
        Trouble::NeverDone,
        Trouble::BreaksAlways,
    ] {
        bench.host.with(|state| state.trouble = trouble);
        check(&format!("a checker with {trouble:?}"), &|| {
            let judged = bench.judge("  - assert: {exec: \"id -un\", timeout: 1}\n");
            assert_eq!(judged.verdict(), "inconclusive");
        });
    }
    bench.host.with(|state| state.trouble = Trouble::Silent);
    check("one that is cancelled", &|| {
        let started = bench.host.with(|state| state.launched.len());
        let job = bench.start(EXEC);
        let deadline = Instant::now() + Duration::from_secs(20);
        while bench.host.with(|state| state.launched.len()) == started {
            assert!(Instant::now() < deadline, "no checker was started");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
        bench.client.call("job.cancel", json!({"job": job}));
        assert_eq!(bench.finished(&job).state, "cancelled");
    });
    no_file_can_be_opened_from_the_middle_on(&bench);
}

/// The soft limit of open files of this process.
fn limit_to(soft: Option<u64>) -> u64 {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: both calls go by one structure, valid for them.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
        let before = limit.rlim_cur;
        if let Some(soft) = soft {
            limit.rlim_cur = soft;
            assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
        }
        before
    }
}

/// From the moment both machines run until long after the verdict is over
/// not one file can be opened: no record can be read, no evidence written.
/// Both machines are stopped all the same, and nothing of theirs stays that
/// says otherwise.
fn no_file_can_be_opened_from_the_middle_on(bench: &Bench) {
    let (started, stopped) = bench
        .host
        .with(|state| (state.launched.len(), state.stopped));
    // Long enough for the limit to be there when it gives up waiting.
    let job = bench.start("  - assert: {exec: \"id -un\", timeout: 1}\n");
    let deadline = Instant::now() + Duration::from_secs(20);
    while bench.host.with(|state| state.launched.len()) == started {
        assert!(Instant::now() < deadline, "no checker was started");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(300));
    let before = limit_to(Some(1));
    let deadline = Instant::now() + Duration::from_secs(60);
    while bench.host.with(|state| state.stopped) == stopped && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    // Past every retry of the teardown.
    std::thread::sleep(Duration::from_secs(5));
    limit_to(Some(before));
    assert_eq!(bench.host.with(|state| state.stopped), stopped + 1);
    let waited = bench.client.wait_job(&job, 60);
    assert_ne!(waited["result"]["state"], "succeeded", "{waited}");

    let sockets: Vec<_> = fs::read_dir(bench.home().join("run"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("peer-"))
        .collect();
    assert!(sockets.is_empty(), "{sockets:?}");
    let occupants = bench.occupants();
    assert!(!occupants.contains(&job), "{occupants}");
    // A directory that could not be removed is not said to be in use.
    for entry in fs::read_dir(bench.home().join("runners"))
        .unwrap()
        .flatten()
    {
        assert!(!entry.path().join("state.json").exists(), "{entry:?}");
        support::remove_tree(&entry.path());
    }
    // The next one is judged as if nothing had been.
    bench.host.with(|state| state.trouble = Trouble::None);
    assert_eq!(bench.judge(EXEC).verdict(), "pass");
}

/// What one verdict may hold at once, both its machines, the link between
/// them and the evidence being written.
const HELD_MAX: usize = 32;
