//! Checking an exported evidence bundle (design 0032).
//!
//! A bundle is a folder. Four things are checked, each from the files alone:
//! that the files are the ones the manifest lists, that the excerpt of the
//! history is an unbroken piece of its hash chain and registers exactly this
//! evidence, that `verdict.json` says what the evidence says, and — when the
//! bundle is signed — who signed the manifest. The last one uses the
//! reader's own `ssh-keygen`.

mod ssh;
pub mod text;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

pub use ssh::{find_principal, verify_signature, SshError};
pub use text::Lang;

/// `format` of `verdict.json`, and so of the whole bundle.
pub const FORMAT: &str = "sysemble.dev/evidence-bundle/v1";
/// `format` of `claims.json`.
pub const CLAIMS_FORMAT: &str = "sysemble.dev/evidence-claims/v1";
pub const MANIFEST_FILE: &str = "MANIFEST.sha256";
pub const SIGNATURE_FILE: &str = "MANIFEST.sha256.sig";
pub const SIGNERS_FILE: &str = "SIGNERS";
pub const VERDICT_FILE: &str = "verdict.json";
pub const HISTORY_FILE: &str = "history.jsonl";
pub const CLAIMS_FILE: &str = "claims.json";
pub const REPORT_FILE: &str = "report.html";
/// Where the copy of the evidence directory is.
pub const EVIDENCE_DIR: &str = "evidence";
/// The namespace of the signature.
pub const NAMESPACE: &str = "sysemble-evidence";

/// Files that are about the manifest and so are not listed in it.
const BESIDE_THE_MANIFEST: [&str; 3] = [MANIFEST_FILE, SIGNATURE_FILE, SIGNERS_FILE];

/// What a file manager leaves behind when someone looks at the folder. It is
/// no part of the bundle; it is mentioned and not counted against it.
const LEFT_BY_VIEWING: &str = ".DS_Store";

/// A JSON or signature file larger than this is not one of ours.
const TEXT_MAX_BYTES: u64 = 256 * 1024 * 1024;

/// What was looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Files,
    History,
    Verdict,
    Signature,
}

impl Part {
    pub fn key(self) -> &'static str {
        match self {
            Part::Files => "part.files",
            Part::History => "part.history",
            Part::Verdict => "part.verdict",
            Part::Signature => "part.signature",
        }
    }
}

/// One sentence, by its key in the catalogs, with what goes into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub key: &'static str,
    pub vars: Vec<(&'static str, String)>,
}

impl Said {
    fn new(key: &'static str) -> Self {
        Said {
            key,
            vars: Vec::new(),
        }
    }

    fn with(mut self, name: &'static str, value: impl ToString) -> Self {
        self.vars.push((name, value.to_string()));
        self
    }

    pub fn text(&self, lang: Lang) -> String {
        text::fill(lang, self.key, &self.vars)
    }
}

/// What came out for one part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub part: Part,
    pub problems: Vec<Said>,
    /// What the reader should know although it is no problem.
    pub notes: Vec<Said>,
}

impl Finding {
    fn new(part: Part) -> Self {
        Finding {
            part,
            problems: Vec::new(),
            notes: Vec::new(),
        }
    }

    pub fn holds(&self) -> bool {
        self.problems.is_empty()
    }

    fn wrong(&mut self, said: Said) {
        self.problems.push(said);
    }
}

/// The findings on one bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub findings: Vec<Finding>,
    /// The evidence and the verdict that `verdict.json` states, when it can
    /// be read.
    pub evidence: Option<String>,
    pub verdict: Option<String>,
}

impl Report {
    pub fn holds(&self) -> bool {
        self.findings.iter().all(Finding::holds)
    }

    /// The problems' keys, for a caller that decides on them.
    pub fn problems(&self) -> Vec<&'static str> {
        self.findings
            .iter()
            .flat_map(|finding| finding.problems.iter().map(|said| said.key))
            .collect()
    }

    /// The report as text.
    pub fn render(&self, lang: Lang) -> String {
        let mut out = String::new();
        if let (Some(evidence), Some(verdict)) = (&self.evidence, &self.verdict) {
            let verdict = text::get(lang, &format!("verdict.{verdict}")).unwrap_or(verdict);
            out.push_str(&text::fill(
                lang,
                "head",
                &[
                    ("evidence", evidence.clone()),
                    ("verdict", verdict.to_string()),
                ],
            ));
            out.push('\n');
        }
        for finding in &self.findings {
            let state = if finding.holds() { "holds" } else { "broken" };
            out.push_str(&format!(
                "[{}] {}\n",
                text::fill(lang, state, &[]),
                text::fill(lang, finding.part.key(), &[])
            ));
            for said in finding.problems.iter().chain(&finding.notes) {
                // Names come from the bundle: nothing in them may steer the
                // reader's terminal.
                let clean: String = said
                    .text(lang)
                    .chars()
                    .map(|c| if c.is_control() { '\u{fffd}' } else { c })
                    .collect();
                out.push_str(&format!("    {clean}\n"));
            }
        }
        let end = if self.holds() {
            "end.holds"
        } else {
            "end.broken"
        };
        out.push_str(&text::fill(lang, end, &[]));
        out.push('\n');
        out
    }
}

pub fn hex(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(Sha256::digest(bytes))
}

fn sha256_of_file(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut block = vec![0u8; 1024 * 1024];
    loop {
        let read = file.read(&mut block)?;
        if read == 0 {
            break;
        }
        hasher.update(&block[..read]);
    }
    Ok(hex(hasher.finalize()))
}

/// The text of a manifest: one line per file, sorted by the bytes of the
/// path. The digest of an evidence directory is the SHA-256 of the same
/// text over its files.
pub fn listing(files: &BTreeMap<String, String>) -> String {
    // A `BTreeMap` of strings is in byte order already.
    files
        .iter()
        .map(|(path, sha256)| format!("{sha256}  {path}\n"))
        .collect()
}

/// Whether `path` can stand in a manifest: relative, plain, and without
/// the characters that checksum tools write in another way.
pub fn is_plain_path(path: &str) -> bool {
    !path.is_empty()
        && !path.chars().any(|c| c.is_control() || c == '\\')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Read a manifest. The error is the number of the line that is wrong.
pub fn parse_manifest(bytes: &[u8]) -> Result<BTreeMap<String, String>, usize> {
    let text = std::str::from_utf8(bytes).map_err(|_| 1usize)?;
    let mut files = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let (sha256, path) = line.split_once("  ").ok_or(index + 1)?;
        if !is_sha256(sha256)
            || !is_plain_path(path)
            || BESIDE_THE_MANIFEST.contains(&path)
            || files.insert(path.to_string(), sha256.to_string()).is_some()
        {
            return Err(index + 1);
        }
    }
    // Sorted, and nothing else in it: the same files have one manifest.
    if files.is_empty() || listing(&files).as_bytes() != bytes {
        return Err(1);
    }
    Ok(files)
}

/// Every file below `dir` by its path relative to it. A link or anything
/// else that is neither file nor directory is an error naming it.
pub fn files_below(dir: &Path) -> io::Result<BTreeSet<String>> {
    fn walk(dir: &Path, prefix: &str, found: &mut BTreeSet<String>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let relative = format!("{prefix}{}", name.to_string_lossy());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(&entry.path(), &format!("{relative}/"), found)?;
            } else if kind.is_file() && name.to_str().is_some() {
                found.insert(relative);
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{relative}: not a plain file"),
                ));
            }
        }
        Ok(())
    }
    let mut found = BTreeSet::new();
    walk(dir, "", &mut found)?;
    Ok(found)
}

/// Read a file whole, unless it is a link or absurdly large.
fn read_plain(path: &Path) -> io::Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > TEXT_MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a plain file of a sensible size",
        ));
    }
    fs::read(path)
}

/// Check the bundle in `dir`. `signers` is the reader's own list of
/// signers (OpenSSH's allowed-signers format); without it the one in the
/// bundle is used, which says who claims to have signed and no more.
pub fn check(dir: &Path, signers: Option<&Path>) -> Report {
    let manifest_bytes = read_plain(&dir.join(MANIFEST_FILE));
    let (files_finding, listed) = check_files(dir, &manifest_bytes);
    let verdict = read_json(dir, VERDICT_FILE, &listed);
    let history = check_history(dir, &listed, verdict.as_ref().ok());
    let said = |field: &str| {
        verdict
            .as_ref()
            .ok()
            .and_then(|value| value[field].as_str())
            .map(str::to_string)
    };
    let (evidence, stated) = (said("evidence"), said("verdict"));
    let consistency = check_verdict(dir, &listed, &verdict);
    let signature = check_signature(dir, manifest_bytes.as_deref().unwrap_or(&[]), signers);
    Report {
        findings: vec![files_finding, history, consistency, signature],
        evidence,
        verdict: stated,
    }
}

fn check_files(dir: &Path, manifest: &io::Result<Vec<u8>>) -> (Finding, BTreeMap<String, String>) {
    let mut finding = Finding::new(Part::Files);
    let listed = match manifest {
        Err(error) => {
            finding.wrong(Said::new("files.no_manifest").with("error", error));
            return (finding, BTreeMap::new());
        }
        Ok(bytes) => match parse_manifest(bytes) {
            Ok(listed) => listed,
            Err(line) => {
                finding.wrong(Said::new("files.bad_manifest").with("line", line));
                return (finding, BTreeMap::new());
            }
        },
    };
    let present = match files_below(dir) {
        Ok(present) => present,
        Err(error) => {
            finding.wrong(Said::new("files.unreadable").with("error", error));
            return (finding, listed);
        }
    };
    for (path, sha256) in &listed {
        if !present.contains(path) {
            finding.wrong(Said::new("files.missing").with("path", path));
            continue;
        }
        match sha256_of_file(&dir.join(path)) {
            Ok(found) if found == *sha256 => {}
            Ok(_) => finding.wrong(Said::new("files.changed").with("path", path)),
            Err(error) => finding
                .wrong(Said::new("files.unreadable").with("error", format!("{path}: {error}"))),
        }
    }
    for path in &present {
        if listed.contains_key(path) || BESIDE_THE_MANIFEST.contains(&path.as_str()) {
            continue;
        }
        if path.rsplit('/').next() == Some(LEFT_BY_VIEWING) {
            finding
                .notes
                .push(Said::new("files.ignored").with("path", path));
        } else {
            finding.wrong(Said::new("files.unlisted").with("path", path));
        }
    }
    if finding.holds() {
        finding
            .notes
            .push(Said::new("files.count").with("count", listed.len()));
    }
    (finding, listed)
}

fn read_json(dir: &Path, path: &str, listed: &BTreeMap<String, String>) -> Result<Value, Said> {
    if !listed.contains_key(path) {
        return Err(Said::new("verdict.absent").with("path", path));
    }
    let unreadable = |error: &dyn std::fmt::Display| {
        Said::new("verdict.unreadable")
            .with("path", path)
            .with("error", error)
    };
    let bytes = read_plain(&dir.join(path)).map_err(|error| unreadable(&error))?;
    serde_json::from_slice(&bytes).map_err(|error| unreadable(&error))
}

/// The digest of the evidence directory, from the lines the manifest has
/// for it.
fn evidence_digest(listed: &BTreeMap<String, String>) -> String {
    let prefix = format!("{EVIDENCE_DIR}/");
    let inside: BTreeMap<String, String> = listed
        .iter()
        .filter_map(|(path, sha256)| {
            Some((path.strip_prefix(&prefix)?.to_string(), sha256.clone()))
        })
        .collect();
    sha256_hex(listing(&inside).as_bytes())
}

/// The hash a history row should have: the SHA-256 of the row without its
/// `hash`, keys sorted, no white space.
pub fn row_hash(row: &BTreeMap<String, Value>) -> String {
    let mut body = row.clone();
    body.remove("hash");
    sha256_hex(serde_json::to_string(&body).unwrap_or_default().as_bytes())
}

fn check_history(
    dir: &Path,
    listed: &BTreeMap<String, String>,
    verdict: Option<&Value>,
) -> Finding {
    let mut finding = Finding::new(Part::History);
    if !listed.contains_key(HISTORY_FILE) {
        finding.wrong(Said::new("history.absent"));
        return finding;
    }
    let text = match read_plain(&dir.join(HISTORY_FILE))
        .and_then(|bytes| String::from_utf8(bytes).map_err(io::Error::other))
    {
        Ok(text) => text,
        Err(error) => {
            finding.wrong(Said::new("history.unreadable").with("error", error));
            return finding;
        }
    };
    let mut previous: Option<(u64, String)> = None;
    let mut last = None;
    let mut withheld = 0usize;
    let mut rows = 0usize;
    for (index, line) in text.lines().enumerate() {
        let line_number = index + 1;
        let row: Option<BTreeMap<String, Value>> = serde_json::from_str(line).ok();
        let fields = row.as_ref().and_then(|row| {
            Some((
                row.get("seq")?.as_u64()?,
                row.get("prev")?.as_str()?.to_string(),
                row.get("hash")?.as_str()?.to_string(),
            ))
        });
        let (Some(row), Some((seq, prev, hash))) = (row, fields) else {
            finding.wrong(Said::new("history.bad_row").with("line", line_number));
            return finding;
        };
        rows += 1;
        if row.get("withheld") == Some(&Value::Bool(true)) {
            if row.len() != 4 {
                finding.wrong(Said::new("history.bad_row").with("line", line_number));
            }
            withheld += 1;
        } else if row_hash(&row) != hash {
            finding.wrong(Said::new("history.changed").with("line", line_number));
        }
        if let Some((before, before_hash)) = &previous {
            if prev != *before_hash || seq != before + 1 {
                finding.wrong(Said::new("history.broken").with("line", line_number));
            }
        }
        previous = Some((seq, hash));
        last = Some(row);
    }
    let Some(last) = last else {
        finding.wrong(Said::new("history.absent"));
        return finding;
    };
    let field = |name: &str| last.get(name).cloned().unwrap_or(Value::Null);
    let evidence = verdict.map(|value| value["evidence"].clone());
    let registers = field("method") == "evidence.seal"
        && field("result") == "ok"
        && field("target").is_string()
        && Some(field("target")) == evidence;
    if !registers {
        finding.wrong(Said::new("history.not_registered"));
    } else {
        if field("params_sha256") != evidence_digest(listed).as_str() {
            finding.wrong(Said::new("history.other_evidence"));
        }
        let registered = verdict
            .map(|value| value["registered"].clone())
            .unwrap_or_default();
        if registered["seq"] != field("seq")
            || registered["hash"] != field("hash")
            || registered["digest"] != field("params_sha256")
            || registered["at"] != field("ts")
        {
            finding.wrong(Said::new("history.other_row"));
        }
    }
    if finding.holds() {
        finding.notes.push(
            Said::new("history.count")
                .with("count", rows)
                .with("withheld", withheld),
        );
    }
    finding
}

/// What a step of `verdict.json` repeats from the evidence.
const STEP_FIELDS: [&str; 11] = [
    "index",
    "kind",
    "target",
    "verdict",
    "reason",
    "detail",
    "started_at",
    "finished_at",
    "exit_code",
    "sbom",
    "audit",
];

fn check_verdict(
    dir: &Path,
    listed: &BTreeMap<String, String>,
    verdict: &Result<Value, Said>,
) -> Finding {
    let mut finding = Finding::new(Part::Verdict);
    let verdict = match verdict {
        Ok(verdict) => verdict,
        Err(said) => {
            finding.wrong(said.clone());
            return finding;
        }
    };
    if verdict["format"] != FORMAT {
        finding.wrong(
            Said::new("verdict.format")
                .with("format", verdict["format"].as_str().unwrap_or("?"))
                .with("known", FORMAT),
        );
        return finding;
    }
    let sealed = match read_json(dir, &format!("{EVIDENCE_DIR}/manifest.json"), listed) {
        Ok(sealed) => sealed,
        Err(said) => {
            finding.wrong(said);
            return finding;
        }
    };
    let differs = |what: &str| Said::new("verdict.differs").with("what", what);

    for (ours, theirs) in [
        ("/evidence", "/id"),
        ("/job", "/job"),
        ("/created_at", "/created_at"),
        ("/runtime_version", "/inputs/runtime_version"),
        ("/verdict", "/verdict"),
        ("/reason", "/reason"),
        ("/tally", "/tally"),
        ("/limitations", "/limitations"),
        ("/machine/workspace", "/workspace"),
        ("/machine/checkpoint", "/origin/checkpoint"),
        ("/machine/checkpoint_sha256", "/machine/checkpoint_sha256"),
        ("/machine/stage", "/origin/stage"),
        ("/machine/environment", "/environment"),
        ("/machine/base_image", "/inputs/base_image"),
        ("/machine/base_image_sha256", "/inputs/base_image_sha256"),
        ("/check/path", "/inputs/check_file"),
        ("/check/sha256", "/inputs/check_sha256"),
    ] {
        let null = Value::Null;
        if verdict.pointer(ours).unwrap_or(&null) != sealed.pointer(theirs).unwrap_or(&null) {
            finding.wrong(differs(&ours[1..].replace('/', ".")));
        }
    }
    let empty = Vec::new();
    let images: Vec<&Value> = sealed["inputs"]["files"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|file| file["role"] == "image" || file["role"] == "disk")
        .collect();
    let stated: Vec<&Value> = verdict["machine"]["images"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .collect();
    if images != stated {
        finding.wrong(differs("machine.images"));
    }

    // The machine that reached into the system, exactly when there was one.
    let record = format!("{EVIDENCE_DIR}/checker/checker.json");
    let checker = &verdict["machine"]["checker"];
    if listed.contains_key(&record) {
        match read_json(dir, &record, listed) {
            Err(said) => finding.wrong(said),
            Ok(kept) => {
                if checker["file"] != record.as_str()
                    || checker["image"] != kept["image"]
                    || checker["broken"] != kept["broken"]
                {
                    finding.wrong(differs("machine.checker"));
                }
            }
        }
    } else if !checker.is_null() {
        finding.wrong(differs("machine.checker"));
    }

    // Which disk was judged, when it was a workspace's own.
    if let Some(sha256) = sealed["machine"]["checkpoint_sha256"].as_str() {
        finding
            .notes
            .push(Said::new("verdict.state").with("sha256", sha256));
    }

    // The check file: the copy is the one that was read, or it is said that
    // a credential's value was masked in it before it was sealed.
    let check_file = verdict["check"]["file"].as_str().unwrap_or("");
    let copy = listed.get(check_file).map(String::as_str);
    if check_file != format!("{EVIDENCE_DIR}/check.yaml")
        || copy.is_none()
        || verdict["check"]["file_sha256"].as_str() != copy
    {
        finding.wrong(differs("check.file_sha256"));
    } else if copy != sealed["inputs"]["check_sha256"].as_str() {
        let told = sealed["limitations"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter_map(Value::as_str)
            .any(|line| line.starts_with("check.yaml: ") && line.contains("was masked"));
        if told && verdict["check"]["masked"] == true {
            finding.notes.push(Said::new("verdict.masked"));
        } else {
            finding.wrong(Said::new("verdict.other_check"));
        }
    }

    let runs = verdict["runs"].as_array().unwrap_or(&empty);
    let sealed_runs = sealed["runs"].as_array().unwrap_or(&empty);
    let same_runs = runs.len() == sealed_runs.len()
        && runs.iter().zip(sealed_runs).all(|(ours, theirs)| {
            let steps = ours["steps"].as_array().unwrap_or(&empty);
            let sealed_steps = theirs["steps"].as_array().unwrap_or(&empty);
            ["run", "verdict", "reason"]
                .iter()
                .all(|field| ours[field] == theirs[field])
                && steps.len() == sealed_steps.len()
                && steps.iter().zip(sealed_steps).all(|(ours, theirs)| {
                    STEP_FIELDS.iter().all(|field| ours[field] == theirs[field])
                })
        });
    if !same_runs {
        finding.wrong(differs("runs"));
    }
    for file in runs
        .iter()
        .flat_map(|run| run["steps"].as_array().unwrap_or(&empty))
        .flat_map(|step| step["files"].as_array().unwrap_or(&empty))
    {
        let path = file.as_str().unwrap_or("?");
        if !listed.contains_key(path) {
            finding.wrong(Said::new("verdict.absent").with("path", path));
        }
    }

    // A software inventory (design 0036) and the report on a disk are the
    // files their steps recorded, unless a credential's value was masked in
    // one before it was sealed.
    for record in sealed_runs
        .iter()
        .flat_map(|run| run["steps"].as_array().unwrap_or(&empty))
        .flat_map(|step| [&step["sbom"], &step["audit"]])
        .filter(|record| record["file"].is_string())
    {
        let file = record["file"].as_str().unwrap_or("");
        let told = sealed["limitations"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter_map(Value::as_str)
            .any(|line| line.starts_with(&format!("{file}: ")) && line.contains("was masked"));
        let path = format!("{EVIDENCE_DIR}/{file}");
        match listed.get(&path) {
            None => finding.wrong(Said::new("verdict.absent").with("path", path)),
            Some(sha256) if record["sha256"] == sha256.as_str() || told => {}
            Some(_) => finding.wrong(differs(file)),
        }
    }

    // The before/after pair and the claims name this evidence with its own
    // result. What they say of other evidence cannot be checked from here.
    let this = |side: &Value| side["evidence"] == verdict["evidence"];
    let agrees = |side: &Value| side["result"] == verdict["verdict"];
    let pair = &verdict["comparison"];
    if !pair.is_null() {
        let named = match pair["role"].as_str() {
            Some("base") => &pair["base"],
            Some("head") => &pair["head"],
            _ => &Value::Null,
        };
        if !this(named) || !agrees(named) {
            finding.wrong(differs("comparison"));
        }
    }
    if listed.contains_key(CLAIMS_FILE) {
        match read_json(dir, CLAIMS_FILE, listed) {
            Err(said) => finding.wrong(said),
            Ok(claims) => {
                let fine = claims["format"] == CLAIMS_FORMAT
                    && claims["evidence"] == verdict["evidence"]
                    && claims["claims"].as_array().is_some_and(|claims| {
                        claims.iter().all(|claim| {
                            let sides = [&claim["head"], &claim["baseline"]];
                            sides.iter().any(|side| this(side))
                                && sides.iter().all(|side| !this(side) || agrees(side))
                        })
                    });
                if !fine {
                    finding.wrong(differs(CLAIMS_FILE));
                }
            }
        }
    }
    finding
}

fn check_signature(dir: &Path, manifest: &[u8], own: Option<&Path>) -> Finding {
    let mut finding = Finding::new(Part::Signature);
    let signature = dir.join(SIGNATURE_FILE);
    let bundled = dir.join(SIGNERS_FILE);
    let there = |path: &Path| fs::symlink_metadata(path).is_ok();
    if !there(&signature) {
        // Someone who brings a list of signers expects a signature; a list
        // in the bundle without one says that there was one.
        if own.is_some() || there(&bundled) {
            finding.wrong(Said::new("signature.missing"));
        } else {
            finding.notes.push(Said::new("signature.none"));
        }
        return finding;
    }
    let signers = own.unwrap_or(&bundled);
    if !signers.is_file() {
        finding.wrong(Said::new("signature.no_signers"));
        return finding;
    }
    match find_principal(&signature, signers)
        .and_then(|who| verify_signature(manifest, &signature, signers, &who).map(|()| who))
    {
        Ok(who) => {
            finding
                .notes
                .push(Said::new("signature.good").with("who", who));
            if own.is_none() {
                finding.notes.push(Said::new("signature.self_named"));
            }
        }
        Err(SshError::Unavailable(error)) => {
            finding.wrong(Said::new("signature.no_tool").with("error", error))
        }
        Err(SshError::Refused(error)) => {
            finding.wrong(Said::new("signature.bad").with("error", error))
        }
    }
    finding
}
