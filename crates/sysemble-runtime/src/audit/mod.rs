//! What came of a look at a disk (docs/plan/AU-contract.md, items 13 to 17):
//! the reader's answer taken apart and judged, for the `audit` step of a
//! check and for `audit.run` alike.
//!
//! * [`declaration`] — the declaration of a system as a file.
//!
//! The reader has mounted a disk that somebody else made. What it says is
//! kept as it came, and believed only as far as it fits the types.

pub mod declaration;
#[cfg(test)]
mod tests;

use std::time::Duration;

use serde_json::{json, Value};
use sysemble_api::{judge_audit, AuditReader, AuditRecord, Outcome, Reason};
use sysemble_audit::catalogue::Severity;
use sysemble_audit::job::{
    AnswerFile, Job, DRAFT_FILE, ERROR_FILE, FINDINGS_FILE, REPORT_FILE, SCAP_ARF_FILE,
    SCAP_RESULTS_FILE,
};
use sysemble_audit::report::{Report, LIST_MAX, REPORT_VERSION};
use sysemble_audit::system::SystemDeclaration;

use crate::target::peer::reader::{self, NoAnswer};

/// At most this much of a sentence of the reader's is repeated.
const SAID_MAX: usize = 300;

/// The rules cut their texts and their lists, so that an honest report stays
/// far below this. It goes into a job's result, which is held in memory.
const REPORT_MAX: usize = 8 * 1024 * 1024;

/// One look at one disk: what was asked, and all that came back.
#[derive(Debug, Clone)]
pub struct Look {
    pub job: Job,
    pub reader: AuditReader,
    pub took: Duration,
    /// The end of what the machine printed.
    pub console: Vec<u8>,
    pub answer: Result<Vec<AnswerFile>, NoAnswer>,
}

/// A report, and the bytes it was read from: those are what is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub report: Report,
    pub bytes: Vec<u8>,
}

/// What a look means for the one who asked.
#[derive(Debug, Clone)]
pub struct Judged {
    pub outcome: Outcome,
    /// One sentence for people.
    pub detail: String,
    pub seen: Option<Seen>,
}

/// Why there is no report.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Unread {
    Cancelled,
    Because(String),
}

/// `text` on one line, with nothing in it that moves a cursor, and not too
/// long: it may have come from the disk.
pub fn plain_line(text: &str, most: usize) -> String {
    let mut line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(most + 1)
        .collect();
    if line.chars().count() > most {
        line = line.chars().take(most.saturating_sub(1)).collect();
        line.push('…');
    }
    line.trim().to_string()
}

impl Look {
    fn file(&self, name: &str) -> Option<&[u8]> {
        self.answer
            .as_ref()
            .ok()?
            .iter()
            .find(|file| file.name == name)
            .map(|file| file.bytes.as_slice())
    }

    fn seen(&self) -> Result<Seen, Unread> {
        let because = |why: String| Err(Unread::Because(why));
        match &self.answer {
            Err(NoAnswer::Cancelled) => return Err(Unread::Cancelled),
            Err(NoAnswer::Broken(why)) => {
                return because(match self.last_words() {
                    Some(last) => format!("{why}; the last it printed: {last}"),
                    None => why.clone(),
                })
            }
            Ok(_) => {}
        }
        if let Some(bytes) = self.file(ERROR_FILE) {
            let said: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
            return because(match said["error"].as_str() {
                Some(error) => plain_line(error, SAID_MAX),
                None => "the reader machine does not say why".to_string(),
            });
        }
        let Some(bytes) = self.file(REPORT_FILE) else {
            return because("the reader machine answered without a report".to_string());
        };
        if bytes.len() > REPORT_MAX {
            return because(format!(
                "the reader machine wrote a report of {} bytes, and none has more than {REPORT_MAX}",
                bytes.len()
            ));
        }
        match serde_json::from_slice::<Report>(bytes) {
            Ok(report) if report.version == REPORT_VERSION => Ok(Seen {
                report,
                bytes: bytes.to_vec(),
            }),
            Ok(report) => because(format!(
                "the reader machine wrote a report of version {}, and this runtime reads {REPORT_VERSION}",
                report.version
            )),
            Err(error) => because(format!(
                "what the reader machine wrote is not a report: {}",
                plain_line(&error.to_string(), SAID_MAX)
            )),
        }
    }

    /// The last line on its console, when it broke: a kernel that gave up
    /// says so there.
    fn last_words(&self) -> Option<String> {
        String::from_utf8_lossy(&self.console)
            .lines()
            .map(|line| plain_line(line, 160))
            .rfind(|line| !line.is_empty())
    }

    /// What it means for somebody whose step says `fail_on` and `must_pass`.
    /// No report is no conclusion, whatever was in the way: it is never the
    /// fault of what is judged.
    pub fn judge(&self, fail_on: Severity, must_pass: &[String]) -> Judged {
        match self.seen() {
            Ok(seen) => {
                let (outcome, detail) = judge_audit(&seen.report, fail_on, must_pass);
                Judged {
                    outcome,
                    detail,
                    seen: Some(seen),
                }
            }
            Err(Unread::Cancelled) => Judged {
                outcome: Outcome::inconclusive(Reason::Cancelled),
                detail: "cancelled while the disk was being read".to_string(),
                seen: None,
            },
            Err(Unread::Because(why)) => Judged {
                outcome: Outcome::inconclusive(Reason::NotRead),
                detail: format!("the disk was not read: {why}"),
                seen: None,
            },
        }
    }

    /// What the evidence says of the look that gave `seen`.
    pub fn record(&self, seen: &Seen) -> AuditRecord {
        AuditRecord::of(
            &seen.report,
            sysemble_verify::sha256_hex(&seen.bytes),
            self.job.system.as_ref(),
        )
    }

    /// Something the reader of the whole result should know: OpenSCAP was
    /// asked for and there is nothing of it.
    pub fn limitation(&self, seen: &Seen) -> Option<String> {
        (self.job.openscap.is_some() && seen.report.openscap.is_none()).then(|| {
            "OpenSCAP was asked for and evaluated nothing; the report's `limits` say why"
                .to_string()
        })
    }

    /// The declaration the reader drafted, when it was asked for one and it
    /// is one that could be given back to it.
    pub fn draft(&self) -> Option<SystemDeclaration> {
        let bytes = self
            .file(DRAFT_FILE)
            .filter(|bytes| bytes.len() as u64 <= declaration::MAX_BYTES)?;
        let draft: SystemDeclaration = serde_json::from_slice(bytes).ok()?;
        draft.problems().is_empty().then_some(draft)
    }

    /// Every finding, one a line, when there is a report they belong to.
    pub fn findings(&self) -> Option<String> {
        self.seen().ok()?;
        // Its lines for what was left out come on top.
        let bytes = self
            .file(FINDINGS_FILE)
            .filter(|bytes| bytes.len() <= LIST_MAX + LIST_MAX / 8)?;
        String::from_utf8(bytes.to_vec()).ok()
    }

    /// What is kept beside the report: by name, below the `audit` directory
    /// of the step.
    pub fn files(&self) -> Vec<(String, Vec<u8>)> {
        let pretty = |value: &Value| {
            let mut text = serde_json::to_vec_pretty(value).unwrap_or_default();
            text.push(b'\n');
            text
        };
        let mut files = Vec::new();
        if let Some(system) = &self.job.system {
            files.push(("system.json".to_string(), pretty(&json!(system))));
        }
        for name in [FINDINGS_FILE, SCAP_ARF_FILE, SCAP_RESULTS_FILE, ERROR_FILE] {
            if let Some(bytes) = self.file(name) {
                files.push((name.to_string(), bytes.to_vec()));
            }
        }
        files.push(("console.log".to_string(), self.console.clone()));
        let broken = match &self.answer {
            Err(NoAnswer::Broken(why)) => Some(why.as_str()),
            _ => None,
        };
        files.push((
            "reader.json".to_string(),
            pretty(&json!({
                "version": 1,
                "image": {
                    "name": self.reader.name,
                    "version": self.reader.version,
                    "sha256": self.reader.sha256,
                },
                "protocol": reader::PROTOCOL,
                "cpus": reader::CPUS,
                "memory_mb": reader::MEMORY_MB,
                "took_ms": self.took.as_millis() as u64,
                "broken": broken,
            })),
        ));
        files
    }
}
