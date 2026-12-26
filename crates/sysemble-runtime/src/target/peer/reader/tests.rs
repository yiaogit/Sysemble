use std::cell::Cell;
use std::sync::Arc;

use sysemble_audit::job::{OpenscapJob, ERROR_FILE, JOB_VERSION, REPORT_FILE};
use sysemble_audit::report::Report;

use super::super::fake::FakePeerHost;
use super::super::{PeerMachines, PEER_DIR};
use super::fake::{FakeReaderHost, Trouble};
use super::*;

const LABEL: &str = "reader:jtest";

struct Bench {
    dir: PathBuf,
    machines: Arc<PeerMachines>,
    host: FakeReaderHost,
}

impl Bench {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sysemble-look-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (part, bytes) in [
            (PathBuf::from(PEER_DIR), [1u8; 512]),
            (judged_dir(Path::new("")), [2u8; 512]),
        ] {
            fs::create_dir_all(dir.join(&part)).unwrap();
            fs::write(dir.join(part).join(clone::DISK_NAME), bytes).unwrap();
        }
        Self {
            dir,
            machines: Arc::new(PeerMachines::new()),
            host: FakeReaderHost::new(Arc::new(FakePeerHost::new())),
        }
    }

    fn reader(&self, limit: Duration) -> Reader {
        let driver = PeerDriver::new(
            &self.dir,
            None,
            LABEL,
            Arc::clone(&self.machines),
            Arc::new(self.host.clone()),
        );
        Reader::new(driver, &self.dir, limit)
    }

    fn troubled(&self, trouble: Trouble) -> String {
        self.host.with(|state| state.trouble = trouble);
        let _ = fs::remove_file(self.dir.join(EXCHANGE_FILE));
        match self.reader(TIME_LIMIT).run(&job(), &|| true) {
            Err(NoAnswer::Broken(why)) => {
                assert!(why.starts_with("the reader machine "), "{why}");
                assert_eq!(self.machines.running(), 0, "{trouble:?}");
                assert!(self.machines.occupants().is_empty(), "{trouble:?}");
                why
            }
            other => panic!("{trouble:?}: {other:?}"),
        }
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn job() -> Job {
    Job {
        version: JOB_VERSION,
        system: None,
        openscap: Some(OpenscapJob::default()),
        exam: true,
        draw: None,
        draft: false,
    }
}

#[test]
fn a_job_goes_in_on_its_disk_and_the_answer_comes_back_on_it() {
    let bench = Bench::new("whole");
    let reader = bench.reader(TIME_LIMIT);
    let files = reader.run(&job(), &|| true).unwrap();
    assert_eq!(files[0].name, REPORT_FILE);
    let report: Report = serde_json::from_slice(&files[0].bytes).unwrap();
    assert!(report.openscap.is_some());
    assert!(reader.console().starts_with(b"[    0.000000]"));
    bench.host.with(|state| {
        assert_eq!(state.jobs, [job()]);
        let spec = &state.launched[0];
        assert_eq!((spec.cpus, spec.memory_mb), (CPUS, MEMORY_MB));
        assert_eq!(spec.disk, bench.dir.join(PEER_DIR).join(clone::DISK_NAME));
        let extras: Vec<_> = spec.extras.iter().map(|disk| disk.path.clone()).collect();
        assert_eq!(
            extras,
            [
                judged_dir(&bench.dir).join(clone::DISK_NAME),
                bench.dir.join(EXCHANGE_FILE)
            ]
        );
        assert_eq!(state.stopped, 0, "it ended by itself");
    });
    assert_eq!(bench.machines.running(), 0);
    assert!(bench.machines.occupants().is_empty());
    // Its disk is blank but for the job, and nobody else's to read.
    use std::os::unix::fs::MetadataExt;
    let exchange = fs::metadata(bench.dir.join(EXCHANGE_FILE)).unwrap();
    assert_eq!(
        (exchange.len(), exchange.mode() & 0o777),
        (EXCHANGE_BYTES, 0o600)
    );
}

#[test]
fn an_answer_that_is_not_whole_is_none() {
    let bench = Bench::new("torn");
    for (trouble, words) in [
        (Trouble::NoStart, "did not start"),
        (Trouble::Dies, "nothing was written there"),
        (Trouble::Torn, "its digest does not fit"),
        (Trouble::Boasts, "bytes are announced"),
    ] {
        let why = bench.troubled(trouble);
        assert!(why.contains(words), "{trouble:?}: {why}");
        // A start that failed took the directory of the machine with it.
        fs::create_dir_all(bench.dir.join(PEER_DIR)).unwrap();
        fs::write(bench.dir.join(PEER_DIR).join(clone::DISK_NAME), [1u8; 512]).unwrap();
    }
    // One that says why it could not read the disk has answered.
    bench.host.with(|state| state.trouble = Trouble::Unreadable);
    fs::remove_file(bench.dir.join(EXCHANGE_FILE)).unwrap();
    let files = bench.reader(TIME_LIMIT).run(&job(), &|| true).unwrap();
    assert_eq!(files[0].name, ERROR_FILE);
}

#[test]
fn it_is_stopped_when_its_time_is_over_or_nobody_wants_it() {
    let bench = Bench::new("late");
    bench.host.with(|state| state.trouble = Trouble::Hangs);
    let limit = Duration::from_millis(60);
    let NoAnswer::Broken(why) = bench.reader(limit).run(&job(), &|| true).unwrap_err() else {
        panic!("not cancelled by anybody");
    };
    assert!(why.contains("was not done within"), "{why}");
    assert_eq!(bench.host.with(|state| state.stopped), 1);

    fs::remove_file(bench.dir.join(EXCHANGE_FILE)).unwrap();
    let asked = Cell::new(0);
    let wanted = || {
        asked.set(asked.get() + 1);
        // While it runs its memory is taken, under its own name.
        if asked.get() == 3 {
            assert_eq!(bench.machines.occupants(), [(LABEL.to_string(), MEMORY_MB)]);
        }
        asked.get() < 4
    };
    let ended = bench.reader(TIME_LIMIT).run(&job(), &wanted);
    assert_eq!(ended, Err(NoAnswer::Cancelled));
    assert_eq!(bench.host.with(|state| state.stopped), 2);
    assert_eq!(bench.machines.running(), 0);
    assert!(bench.machines.occupants().is_empty());

    // Cancelled before it began: nothing is started.
    fs::remove_file(bench.dir.join(EXCHANGE_FILE)).unwrap();
    let ended = bench.reader(TIME_LIMIT).run(&job(), &|| false);
    assert_eq!(ended, Err(NoAnswer::Cancelled));
    assert_eq!(bench.host.with(|state| state.launched.len()), 2);
}

#[test]
fn only_the_end_of_a_long_console_is_kept() {
    let bench = Bench::new("console");
    let log = bench.dir.join("log");
    fs::write(&log, [vec![b'a'; 100], vec![b'b'; 10]].concat()).unwrap();
    assert_eq!(tail(&log, 12).unwrap(), b"aabbbbbbbbbb");
    assert_eq!(tail(&log, 500).unwrap().len(), 110);
}
