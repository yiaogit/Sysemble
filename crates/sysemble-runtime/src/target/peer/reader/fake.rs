//! A stand-in for the reader machine, in memory, for tests: it reads its job
//! off the exchange disk and writes an answer there, the way the real one
//! does, without looking at anything. Every other machine is started by the
//! stand-in helper it is given.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sysemble_audit::catalogue::RULES;
use sysemble_audit::job::{
    answer_to_disk, AnswerFile, Job, ANSWER_AT, DRAFT_FILE, ERROR_FILE, EXCHANGE_BYTES,
    FINDINGS_FILE, HEAD, REPORT_FILE, SCAP_ARF_FILE, SCAP_RESULTS_FILE,
};
use sysemble_audit::report::{
    Disk, Drawn, Exam, Finding, Openscap, Outcome, Report, RuleResult, ScapResult, System, Took,
    REPORT_VERSION,
};
use sysemble_audit::system::{SystemDeclaration, SYSTEM_API_VERSION};

use super::super::{
    hex_sha256, PeerDiskKind, PeerHost, PeerProcess, PeerSpec, Refused, WindowAction, WindowCause,
    WindowGone, WindowWaiter, SERIAL_LOG,
};

/// How the names of readers begin.
pub const NAME_PREFIX: &str = "reader:";

/// What is wrong with the reader.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Trouble {
    #[default]
    None,
    /// The helper cannot start it.
    NoStart,
    /// It never ends.
    Hangs,
    /// It ends and has written nothing.
    Dies,
    /// A part of its answer is missing.
    Torn,
    /// It announces more than the disk can hold.
    Boasts,
    /// It finds no system on the disk.
    Unreadable,
    /// Its answer is whole and holds no report.
    Empty,
    /// Its report is not one.
    Garbled,
}

type Change = Arc<dyn Fn(&mut Report) + Send + Sync>;

#[derive(Default)]
pub struct FakeReaderState {
    /// Every reader started.
    pub launched: Vec<PeerSpec>,
    /// How many were stopped before they had ended by themselves.
    pub stopped: usize,
    /// What each was asked.
    pub jobs: Vec<Job>,
    /// The digest of the disk each was given to look at.
    pub looked_at: Vec<String>,
    pub trouble: Trouble,
    /// What the report says otherwise than [`clean_report`].
    pub change: Option<Change>,
}

/// The stand-in host. Clones share one state.
#[derive(Clone)]
pub struct FakeReaderHost {
    pub others: Arc<dyn PeerHost>,
    pub state: Arc<Mutex<FakeReaderState>>,
}

impl FakeReaderHost {
    pub fn new(others: Arc<dyn PeerHost>) -> Self {
        Self {
            others,
            state: Arc::default(),
        }
    }

    pub fn with<T>(&self, look: impl FnOnce(&mut FakeReaderState) -> T) -> T {
        look(
            &mut self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    /// The reports from now on differ from a clean one by `change`.
    pub fn finds(&self, change: impl Fn(&mut Report) + Send + Sync + 'static) {
        self.with(|state| state.change = Some(Arc::new(change)));
    }
}

/// What a real one would say of a system that has nothing wrong with it.
pub fn clean_report(job: &Job) -> Report {
    let (exam, planted) = if job.exam {
        (Exam::Noticed, 59)
    } else {
        (Exam::NotExamined, 0)
    };
    Report {
        version: REPORT_VERSION,
        disk: Disk {
            table: "gpt".to_string(),
            partitions: Vec::new(),
            root: Some(2),
            root_filesystem: "ext4".to_string(),
            root_subvolume: None,
            files: 1200,
            directories: 80,
            bytes: 64 * 1024 * 1024,
        },
        system: System {
            pretty_name: Some("Fieldbox 0.3".to_string()),
            declared: job.system.as_ref().map(sysemble_api::declared_name),
            arch: Some("aarch64".to_string()),
            ..System::default()
        },
        rules: RULES
            .iter()
            .map(|rule| {
                from_data::<RuleResult>(json!({
                    "id": rule.id, "outcome": Outcome::Pass, "exam": exam,
                    "planted": planted, "noticed": planted,
                    "count": 0, "findings": [], "accepted": 0,
                }))
            })
            .collect(),
        openscap: job.openscap.as_ref().map(|asked| Openscap {
            program: "OpenSCAP command line tool (oscap) 1.4.2".to_string(),
            content: "ssg-linux-general-ds.xml".to_string(),
            content_sha256: "c".repeat(64),
            content_version: "0.1.80".to_string(),
            profile: asked
                .profile
                .clone()
                .unwrap_or_else(|| "general".to_string()),
            profile_title: "Rules for any Linux system".to_string(),
            written_for: "general".to_string(),
            rules: [
                ("accounts_no_uid_except_zero", Outcome::Pass),
                ("package_telnetd_removed", Outcome::Fail),
            ]
            .map(|(id, outcome)| ScapResult {
                id: id.to_string(),
                title: id.replace('_', " "),
                severity: "high".to_string(),
                outcome,
                exam,
                references: vec!["NIST SP 800-53: IA-2".to_string()],
            })
            .to_vec(),
        }),
        limits: Vec::new(),
        took_ms: Took {
            mount: 40,
            rules: 300,
            exam: 500,
            openscap: 0,
        },
        exam: job.exam.then(|| Drawn {
            names: "a".repeat(64),
            program: "b".repeat(64),
            draw: job.draw.clone().unwrap_or_else(|| "0".to_string()),
            directories: 9,
        }),
    }
}

/// `rule` does not hold, with a finding for each of `what`; the second of a
/// pair is why it is accepted.
pub fn finding(report: &mut Report, rule: &str, what: &[(&str, Option<&str>)]) {
    let result = report
        .rules
        .iter_mut()
        .find(|one| one.id == rule)
        .unwrap_or_else(|| panic!("there is no rule {rule}"));
    result.outcome = Outcome::Fail;
    result.count = what.len() as u64;
    result.accepted = what.iter().filter(|(_, because)| because.is_some()).count() as u64;
    result.findings = what
        .iter()
        .map(|(what, because)| {
            from_data::<Finding>(json!({
                "what": what, "accepted": because,
                "why": "The stand-in was told to find it.",
            }))
        })
        .collect();
}

/// The shared types gain optional fields from time to time; a value made from
/// data, as a real answer is, does not have to name them.
fn from_data<T: serde::de::DeserializeOwned>(data: Value) -> T {
    serde_json::from_value(data).expect("a value of the shared types")
}

fn answer(state: &FakeReaderState, job: &Job) -> Vec<AnswerFile> {
    let file = |name: &str, bytes: Vec<u8>| AnswerFile {
        name: name.to_string(),
        bytes,
    };
    match state.trouble {
        Trouble::Unreadable => {
            let error = json!({"error": "no partition holds a root file system"});
            return vec![file(ERROR_FILE, error.to_string().into_bytes())];
        }
        Trouble::Empty => return vec![file("notes.txt", b"nothing".to_vec())],
        Trouble::Garbled => return vec![file(REPORT_FILE, b"{\"version\":1}".to_vec())],
        _ => {}
    }
    let mut report = clean_report(job);
    if let Some(change) = &state.change {
        change(&mut report);
    }
    let mut text = serde_json::to_vec_pretty(&report).expect("a report serializes");
    text.push(b'\n');
    let list = sysemble_audit::report::list(&report.rules);
    let mut files = vec![file(REPORT_FILE, text), file(FINDINGS_FILE, list.bytes)];
    if job.draft {
        let draft: SystemDeclaration = serde_json::from_value(json!({
            "apiVersion": SYSTEM_API_VERSION, "name": "Fieldbox",
            "accounts": {"root": {"uid": 0, "login": "password"}}, "ports": [23],
        }))
        .expect("a draft");
        files.push(file(
            DRAFT_FILE,
            serde_json::to_vec(&draft).expect("a draft serializes"),
        ));
    }
    if report.openscap.is_some() {
        files.push(file(SCAP_ARF_FILE, b"\x1f\x8bnot really".to_vec()));
        files.push(file(SCAP_RESULTS_FILE, b"Rule\tResult\n".to_vec()));
    }
    files
}

fn job_on(exchange: &Path) -> Result<Job, String> {
    let mut bytes = Vec::new();
    fs::File::open(exchange)
        .and_then(|file| file.take(ANSWER_AT).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    Job::from_disk(&bytes)
}

fn write_answer(exchange: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut disk = fs::OpenOptions::new().write(true).open(exchange)?;
    disk.seek(SeekFrom::Start(ANSWER_AT))?;
    disk.write_all(bytes)
}

impl PeerHost for FakeReaderHost {
    fn launch(
        &self,
        spec: &PeerSpec,
        net: Option<OwnedFd>,
    ) -> Result<Box<dyn PeerProcess>, String> {
        if !spec.name.starts_with(NAME_PREFIX) {
            return self.others.launch(spec, net);
        }
        let [judged, exchange] = spec.extras.as_slice() else {
            return Err(format!("a reader with the disks {:?}", spec.extras));
        };
        let plain = [judged, exchange]
            .iter()
            .all(|disk| disk.kind == PeerDiskKind::Data);
        if spec.network || net.is_some() || spec.window.is_some() || !plain {
            return Err("a reader has two more disks and nothing else".to_string());
        }
        let size = |path: &Path| fs::metadata(path).map(|file| file.len()).unwrap_or(0);
        if size(&spec.disk) == 0 || size(&exchange.path) != EXCHANGE_BYTES {
            return Err("a disk of the reader is not in place".to_string());
        }
        let job = job_on(&exchange.path)?;
        let looked_at = hex_sha256(&fs::read(&judged.path).map_err(|error| error.to_string())?);
        let (trouble, files) = self.with(|state| {
            state.launched.push(spec.clone());
            state.jobs.push(job.clone());
            state.looked_at.push(looked_at);
            (state.trouble, answer(state, &job))
        });
        let _ = fs::write(&spec.log, b"fake reader helper\n");
        let mut console = b"[    0.000000] Booting Linux\n".to_vec();
        let mut answer = answer_to_disk(&files)?;
        match trouble {
            Trouble::NoStart => return Err("the stand-in helper cannot start the reader".into()),
            Trouble::Hangs => answer.clear(),
            Trouble::Dies => {
                answer.clear();
                console.extend_from_slice(b"Kernel panic - not syncing: \x1b[31mno init\n");
            }
            Trouble::Torn => {
                let end = answer.len();
                answer[end - 40..].fill(0);
            }
            Trouble::Boasts => answer[16..24].copy_from_slice(&u64::MAX.to_be_bytes()),
            _ => {}
        }
        debug_assert!(answer.is_empty() || answer.len() > HEAD);
        write_answer(&exchange.path, &answer).map_err(|error| error.to_string())?;
        fs::write(spec.dir.join(SERIAL_LOG), &console).map_err(|error| error.to_string())?;
        Ok(Box::new(FakeReader {
            host: self.clone(),
            ended: trouble != Trouble::Hangs,
        }))
    }
}

struct FakeReader {
    host: FakeReaderHost,
    ended: bool,
}

impl PeerProcess for FakeReader {
    fn wait_started(&mut self, _timeout: Duration) -> Result<String, String> {
        Ok(crate::oplog::now_timestamp())
    }

    fn ask(
        &mut self,
        _question: &Value,
        _timeout: Duration,
    ) -> Result<Value, Result<Refused, String>> {
        Err(Ok(Refused {
            message: "a reader is not asked anything".to_string(),
            kind: None,
        }))
    }

    fn send_window(
        &mut self,
        _id: u64,
        _action: WindowAction<'_>,
        _cause: WindowCause,
    ) -> Result<WindowWaiter, WindowGone> {
        Err(WindowGone)
    }

    fn exited(&mut self) -> Option<Option<i32>> {
        self.ended.then_some(Some(0))
    }

    fn stop(&mut self) -> Option<i32> {
        if !self.ended {
            self.ended = true;
            self.host.with(|state| state.stopped += 1);
        }
        Some(0)
    }

    fn pid(&self) -> u32 {
        4444
    }

    fn log_tail(&self) -> String {
        "fake reader helper".to_string()
    }
}
