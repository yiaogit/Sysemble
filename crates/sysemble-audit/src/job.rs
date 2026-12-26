//! What the disk reader is asked and what it gives back, and the small disk
//! both travel on.
//!
//! The runtime writes the job at the start of an empty file, the reader reads
//! it from there and writes its answer behind it, and the runtime reads that
//! once the machine has ended. No file system is on that disk: what comes back
//! is bytes with a length and a digest in front.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::system::SystemDeclaration;

pub const JOB_VERSION: u32 = 1;

/// The longest `draw`.
pub const DRAW_MAX: usize = 64;

/// The size of the exchange disk.
pub const EXCHANGE_BYTES: u64 = 64 * 1024 * 1024;
/// Where the answer begins.
pub const ANSWER_AT: u64 = 16 * 1024 * 1024;

const JOB_MARK: &[u8; 16] = b"sysemble-job-1\n\0";
const ANSWER_MARK: &[u8; 16] = b"sysemble-ans-1\n\0";
/// The mark, the length (big-endian) and the SHA-256.
pub const HEAD: usize = 16 + 8 + 32;

/// The report's file in an answer.
pub const REPORT_FILE: &str = "report.json";
/// All findings, one a line: the report has only the first of each rule.
pub const FINDINGS_FILE: &str = "findings.jsonl";
/// The drafted declaration, when the job asks for one.
pub const DRAFT_FILE: &str = "draft.json";
/// What OpenSCAP wrote: its result data stream, compressed, and its own lines.
pub const SCAP_ARF_FILE: &str = "openscap/arf.xml.gz";
pub const SCAP_RESULTS_FILE: &str = "openscap/results.txt";
/// Instead of a report: `{"error": "…"}`, why there is none.
pub const ERROR_FILE: &str = "error.json";

/// One look at one disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub version: u32,
    /// Without one, only the rules that need none say anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<SystemDeclaration>,
    /// `None`: OpenSCAP is not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openscap: Option<OpenscapJob>,
    /// Plant defects for every rule in copies and see which it reports there.
    pub exam: bool,
    /// Any number, or other word, of at most [`DRAW_MAX`] letters that decides
    /// together with the disk and the reader where defects are planted: whoever
    /// names one after both are settled has places nobody could foresee. `None`
    /// is the same as `0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draw: Option<String>,
    /// Also write a declaration from what is on the disk, as `draft.json`.
    #[serde(default)]
    pub draft: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenscapJob {
    /// The end of the profile's identifier (`cis_level1_server`); `None`:
    /// `cis_level1_server` where the content has it, else `standard`, else
    /// `general`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// One file of an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerFile {
    /// `report.json`, `openscap/arf.xml.gz`: a plain relative path.
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Listed {
    name: String,
    bytes: u64,
}

fn framed(mark: &[u8; 16], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEAD + body.len());
    out.extend_from_slice(mark);
    out.extend_from_slice(&(body.len() as u64).to_be_bytes());
    out.extend_from_slice(&Sha256::digest(body));
    out.extend_from_slice(body);
    out
}

/// The body length a head announces.
fn announced(mark: &[u8; 16], head: &[u8], room: u64) -> Result<u64, String> {
    if head.len() < HEAD || &head[..16] != mark {
        return Err("nothing was written there".to_string());
    }
    let length = u64::from_be_bytes(head[16..24].try_into().expect("eight bytes"));
    if length > room {
        return Err(format!("{length} bytes are announced; {room} fit"));
    }
    Ok(length)
}

fn unframed<'a>(mark: &[u8; 16], bytes: &'a [u8], room: u64) -> Result<&'a [u8], String> {
    let length = announced(mark, bytes, room)? as usize;
    let body = bytes
        .get(HEAD..HEAD + length)
        .ok_or("it ends before its announced length")?;
    if Sha256::digest(body).as_slice() != &bytes[24..HEAD] {
        return Err("its digest does not fit".to_string());
    }
    Ok(body)
}

impl Job {
    /// The bytes for the start of the exchange disk.
    pub fn to_disk(&self) -> Result<Vec<u8>, String> {
        let body = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        let room = ANSWER_AT - HEAD as u64;
        if body.len() as u64 > room {
            return Err(format!("the job is {} bytes long; {room} fit", body.len()));
        }
        Ok(framed(JOB_MARK, &body))
    }

    /// Read from the first [`ANSWER_AT`] bytes of the exchange disk.
    pub fn from_disk(bytes: &[u8]) -> Result<Job, String> {
        let body = unframed(JOB_MARK, bytes, ANSWER_AT - HEAD as u64)
            .map_err(|why| format!("no job: {why}"))?;
        let job: Job = serde_json::from_slice(body).map_err(|error| format!("no job: {error}"))?;
        if job.version != JOB_VERSION {
            return Err(format!(
                "a job of version {}, not {JOB_VERSION}",
                job.version
            ));
        }
        if let Some(why) = job.draw.as_deref().and_then(draw_problem) {
            return Err(format!("no job: {why}"));
        }
        Ok(job)
    }
}

/// What is wrong with a `draw`: it stands in the report, in one line.
pub fn draw_problem(draw: &str) -> Option<String> {
    let letters = draw.chars().count();
    if draw.is_empty() || letters > DRAW_MAX {
        return Some(format!("`draw` has 1 to {DRAW_MAX} letters, not {letters}"));
    }
    let odd = draw.chars().any(char::is_control);
    odd.then(|| "`draw` has a letter in it that cannot be seen".to_string())
}

/// A name that is a plain relative path of ordinary characters.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        })
}

/// The bytes for [`ANSWER_AT`] of the exchange disk.
pub fn answer_to_disk(files: &[AnswerFile]) -> Result<Vec<u8>, String> {
    let listed: Vec<Listed> = files
        .iter()
        .map(|file| Listed {
            name: file.name.clone(),
            bytes: file.bytes.len() as u64,
        })
        .collect();
    if let Some(bad) = listed.iter().find(|file| !plain_name(&file.name)) {
        return Err(format!("`{}` is not a plain name", bad.name));
    }
    let list = serde_json::to_vec(&listed).map_err(|error| error.to_string())?;
    let mut body = Vec::new();
    body.extend_from_slice(&(list.len() as u32).to_be_bytes());
    body.extend_from_slice(&list);
    for file in files {
        body.extend_from_slice(&file.bytes);
    }
    let room = EXCHANGE_BYTES - ANSWER_AT - HEAD as u64;
    if body.len() as u64 > room {
        return Err(format!(
            "the answer is {} bytes long; {room} fit",
            body.len()
        ));
    }
    Ok(framed(ANSWER_MARK, &body))
}

/// How many bytes from [`ANSWER_AT`] on the answer takes, by its first
/// [`HEAD`] bytes.
pub fn answer_length(head: &[u8]) -> Result<u64, String> {
    announced(ANSWER_MARK, head, EXCHANGE_BYTES - ANSWER_AT - HEAD as u64)
        .map(|length| HEAD as u64 + length)
        .map_err(|why| format!("no answer: {why}"))
}

/// The files of an answer, from the bytes at [`ANSWER_AT`].
pub fn answer_from_disk(bytes: &[u8]) -> Result<Vec<AnswerFile>, String> {
    let bad = |why: String| format!("no answer: {why}");
    let body =
        unframed(ANSWER_MARK, bytes, EXCHANGE_BYTES - ANSWER_AT - HEAD as u64).map_err(bad)?;
    let short = || "no answer: its list of files does not fit".to_string();
    let length = body.get(..4).ok_or_else(short)?;
    let length = u32::from_be_bytes(length.try_into().expect("four bytes")) as usize;
    let list = body
        .get(4..4usize.saturating_add(length))
        .ok_or_else(short)?;
    let listed: Vec<Listed> =
        serde_json::from_slice(list).map_err(|error| bad(error.to_string()))?;
    let mut rest = &body[4 + length..];
    let mut files: Vec<AnswerFile> = Vec::new();
    for file in listed {
        if !plain_name(&file.name) || files.iter().any(|other| other.name == file.name) {
            return Err(bad(format!("a file is called {:?}", file.name)));
        }
        if file.bytes > rest.len() as u64 {
            return Err(short());
        }
        let (its, after) = rest.split_at(file.bytes as usize);
        files.push(AnswerFile {
            name: file.name,
            bytes: its.to_vec(),
        });
        rest = after;
    }
    if !rest.is_empty() {
        return Err(short());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        Job {
            version: JOB_VERSION,
            system: Some(SystemDeclaration {
                api_version: crate::system::SYSTEM_API_VERSION.to_string(),
                name: "Fieldbox".to_string(),
                version: None,
                arch: None,
                root_partition: None,
                components: Vec::new(),
                accounts: Default::default(),
                ports: Default::default(),
                privileged: Default::default(),
                shared_directories: Default::default(),
                secrets: Default::default(),
                accept: Vec::new(),
            }),
            openscap: Some(OpenscapJob::default()),
            exam: true,
            draw: Some("2026-12-26, thrown by six people".to_string()),
            draft: false,
        }
    }

    #[test]
    fn a_draw_is_a_short_word_and_need_not_be_there() {
        for (draw, good) in [
            ("0", true),
            ("ä".repeat(DRAW_MAX).as_str(), true),
            ("ä".repeat(DRAW_MAX + 1).as_str(), false),
            ("", false),
            ("1\n2", false),
        ] {
            assert_eq!(draw_problem(draw).is_none(), good, "{draw:?}");
            let job = Job {
                draw: Some(draw.to_string()),
                ..job()
            };
            assert_eq!(Job::from_disk(&job.to_disk().unwrap()).is_ok(), good);
        }
        // One from before there was such a thing.
        let old = br#"{"version":1,"exam":true}"#;
        assert_eq!(Job::from_disk(&framed(JOB_MARK, old)).unwrap().draw, None);
    }

    #[test]
    fn a_job_and_an_answer_come_through_unchanged() {
        let mut disk = job().to_disk().unwrap();
        disk.resize(ANSWER_AT as usize, 0);
        assert_eq!(Job::from_disk(&disk).unwrap(), job());

        let files = vec![
            AnswerFile {
                name: REPORT_FILE.to_string(),
                bytes: b"{}".to_vec(),
            },
            AnswerFile {
                name: "openscap/arf.xml.gz".to_string(),
                bytes: vec![0, 1, 2, 255],
            },
            AnswerFile {
                name: "empty".to_string(),
                bytes: Vec::new(),
            },
        ];
        let mut disk = answer_to_disk(&files).unwrap();
        let length = answer_length(&disk[..HEAD]).unwrap();
        assert_eq!(length, disk.len() as u64);
        disk.extend_from_slice(&[0; 100]);
        assert_eq!(answer_from_disk(&disk).unwrap(), files);
    }

    #[test]
    fn what_is_not_whole_is_nothing() {
        assert!(Job::from_disk(&[0; 4096])
            .unwrap_err()
            .contains("nothing was written"));
        assert!(answer_from_disk(&[0; 4096])
            .unwrap_err()
            .contains("nothing was written"));
        let good = answer_to_disk(&[AnswerFile {
            name: "a".to_string(),
            bytes: vec![7; 64],
        }])
        .unwrap();
        assert!(answer_from_disk(&good[..good.len() - 1])
            .unwrap_err()
            .contains("ends before"));
        let mut flipped = good.clone();
        *flipped.last_mut().unwrap() ^= 1;
        assert!(answer_from_disk(&flipped).unwrap_err().contains("digest"));
        let mut long = good;
        long[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
        assert!(answer_length(&long[..HEAD]).unwrap_err().contains("fit"));
        assert!(answer_from_disk(&long).unwrap_err().contains("fit"));
    }

    #[test]
    fn a_name_cannot_lead_anywhere_else() {
        for name in [
            "",
            "/etc/passwd",
            "../x",
            "a//b",
            "a/../b",
            ".hidden",
            "a b",
            "a\nb",
        ] {
            let file = AnswerFile {
                name: name.to_string(),
                bytes: Vec::new(),
            };
            assert!(answer_to_disk(&[file]).is_err(), "{name:?}");
        }
        // Also when the other side did write one.
        let list = br#"[{"name":"../x","bytes":0}]"#;
        let mut body = (list.len() as u32).to_be_bytes().to_vec();
        body.extend_from_slice(list);
        assert!(answer_from_disk(&framed(ANSWER_MARK, &body))
            .unwrap_err()
            .contains("../x"));
        let list = br#"[{"name":"a","bytes":0},{"name":"a","bytes":0}]"#;
        let mut body = (list.len() as u32).to_be_bytes().to_vec();
        body.extend_from_slice(list);
        assert!(answer_from_disk(&framed(ANSWER_MARK, &body)).is_err());
    }
}
