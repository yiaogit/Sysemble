//! Evidence that leaves the app (design 0032): the exported bundle, its
//! report, the two standard result formats, and signing with the customer's
//! own key.
//!
//! Everything here reads the runtime's records and never changes them. What
//! other parts of the runtime know about a piece of evidence — the claims
//! that point at it, whether a person confirmed its check, the verdict on
//! the state before — is asked for through [`Ask`], by the public methods'
//! names; a runtime without those methods exports a bundle without them.

mod audit;
mod facts;
mod inventory;
mod junit;
mod report;
mod sarif;
pub mod sign;
mod words;

#[cfg(test)]
mod bundle_tests;

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde_json::Value;
use sysemble_api::{
    ApiError, ErrorCode, EvidenceExportParams, EvidenceExportResult, EvidenceFile, ExportFormat,
    ReportLang,
};
use sysemble_verify as bundle;

use crate::credential::mask::Masker;
use crate::evidence::EvidenceStore;
use crate::oplog::Oplog;

pub(crate) use facts::Facts;

pub const JUNIT_FILE: &str = "junit.xml";
pub const SARIF_FILE: &str = "results.sarif";

/// Ask another method of the runtime; `None` when it is not there or has no
/// answer.
pub(crate) type Ask<'a> = dyn Fn(&str, Value) -> Option<Value> + 'a;

/// What an export reads from.
pub(crate) struct Sources<'a> {
    pub home: &'a Path,
    pub store: &'a EvidenceStore,
    pub oplog: &'a Oplog,
    pub masker: Option<Arc<Masker>>,
    pub ask: &'a Ask<'a>,
}

/// `evidence.export`.
pub(crate) fn export(
    sources: &Sources<'_>,
    params: &EvidenceExportParams,
    cwd: &Path,
    request_lang: ReportLang,
) -> Result<EvidenceExportResult, ApiError> {
    let format = params.format.unwrap_or_default();
    let lang = params.lang.unwrap_or(request_lang);
    let place = destination(sources.home, &cwd.join(&params.out))?;
    let facts = Facts::gather(sources, &params.id)?;
    let staging = Staging::beside(&place)?;
    let manifest_sha256 = match format {
        ExportFormat::Bundle => Some(write_bundle(sources, &facts, lang, staging.path())?),
        ExportFormat::Junit => {
            write(staging.path(), JUNIT_FILE, junit::render(&facts).as_bytes())?;
            None
        }
        ExportFormat::Sarif => {
            let text = pretty(&sarif::render(&facts)?)?;
            write(staging.path(), SARIF_FILE, &text)?;
            None
        }
    };
    // Whatever was put together above passes the same look as the files
    // themselves did.
    refuse_secrets(sources.masker.as_ref(), staging.path())?;
    let files = files_in(staging.path())?;
    staging.put_in(&place)?;
    Ok(EvidenceExportResult {
        id: params.id.clone(),
        dir: place.to_string_lossy().into_owned(),
        format,
        files,
        manifest_sha256,
    })
}

fn write_bundle(
    sources: &Sources<'_>,
    facts: &Facts,
    lang: ReportLang,
    dir: &Path,
) -> Result<String, ApiError> {
    let evidence = dir.join(bundle::EVIDENCE_DIR);
    refuse_secrets(sources.masker.as_ref(), &facts.dir)?;
    for file in &facts.files {
        if !bundle::is_plain_path(&file.path) {
            return Err(ApiError::invalid(format!(
                "evidence `{}` has a file whose name a checksum list cannot carry (a control character or a backslash): {:?}",
                facts.manifest.id, file.path
            )));
        }
        let place = evidence.join(&file.path);
        if let Some(parent) = place.parent() {
            fs::create_dir_all(parent).map_err(cannot_write)?;
        }
        // By content only: the runtime's own files are read-only, and the
        // copies belong to whoever asked for them.
        let mut from = fs::File::open(facts.dir.join(&file.path)).map_err(cannot_write)?;
        let mut to = fs::File::create(&place).map_err(cannot_write)?;
        std::io::copy(&mut from, &mut to).map_err(cannot_write)?;
    }
    write(dir, bundle::HISTORY_FILE, facts.history_text().as_bytes())?;
    write(dir, bundle::VERDICT_FILE, &pretty(&facts.verdict())?)?;
    if let Some(claims) = facts.claims_file() {
        write(dir, bundle::CLAIMS_FILE, &pretty(&claims)?)?;
    }
    write(
        dir,
        bundle::REPORT_FILE,
        report::render(facts, lang).as_bytes(),
    )?;
    let listed: BTreeMap<String, String> = files_in(dir)?
        .into_iter()
        .map(|file| (file.path, file.sha256))
        .collect();
    let manifest = bundle::listing(&listed);
    write(dir, bundle::MANIFEST_FILE, manifest.as_bytes())?;
    // What was copied is what was registered, whatever happened to the
    // directory meanwhile; and the reader's own check passes on it.
    let checked = bundle::check(dir, None);
    if !checked.holds() {
        return Err(ApiError::new(
            ErrorCode::SysembleIntegrity,
            format!(
                "the bundle of evidence `{}` does not pass its own check, so it was not written: {}",
                facts.manifest.id,
                checked.render(bundle::Lang::En).replace('\n', " ").trim()
            ),
        ));
    }
    Ok(bundle::sha256_hex(manifest.as_bytes()))
}

fn cannot_write(error: std::io::Error) -> ApiError {
    ApiError::internal(format!("the export could not be written: {error}"))
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), ApiError> {
    fs::write(dir.join(name), bytes).map_err(cannot_write)
}

fn pretty(value: &Value) -> Result<Vec<u8>, ApiError> {
    let mut text = serde_json::to_vec_pretty(value)
        .map_err(|error| ApiError::internal(format!("cannot encode the export: {error}")))?;
    text.push(b'\n');
    Ok(text)
}

fn files_in(dir: &Path) -> Result<Vec<EvidenceFile>, ApiError> {
    crate::evidence::digest_of(dir)
        .map(|(_, files)| files)
        .map_err(cannot_write)
}

/// Refuse when the value of a credential that is attached now is in a file
/// under `dir`. The seal masks the values attached at that time; one that
/// was attached later may stand in older evidence, and evidence is not
/// changed on its way out.
fn refuse_secrets(masker: Option<&Arc<Masker>>, dir: &Path) -> Result<(), ApiError> {
    let Some(masker) = masker.filter(|masker| masker.active()) else {
        return Ok(());
    };
    for path in bundle::files_below(dir).map_err(cannot_write)? {
        let held = masker.mask_str(&path) != path
            || holds_value(masker, &dir.join(&path)).map_err(cannot_write)?;
        if held {
            return Err(ApiError::new(
                ErrorCode::SysembleProtected,
                format!(
                    "`{}` holds the value of an attached credential, so nothing was exported",
                    masker.mask_str(&path)
                ),
            )
            .with_next(
                "the evidence was sealed before that credential was attached; run the verdict again and export the new evidence",
            ));
        }
    }
    Ok(())
}

fn holds_value(masker: &Arc<Masker>, path: &Path) -> std::io::Result<bool> {
    let mut file = fs::File::open(path)?;
    let mut stream = masker.stream();
    let mut piece = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut piece)?;
        if read == 0 {
            return Ok(stream.finish_counted().1 > 0);
        }
        stream.push(&piece[..read]);
    }
}

/// Where the export goes, with every link in what exists of it resolved.
/// Not inside the runtime's own directory, and nothing that is there is
/// written over.
fn destination(home: &Path, wanted: &Path) -> Result<PathBuf, ApiError> {
    if !wanted.is_absolute() {
        return Err(ApiError::invalid(
            "out: a relative path needs the caller's directory; give an absolute one",
        ));
    }
    if wanted
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(ApiError::invalid("out: write the path without `..`"));
    }
    // The part that exists, and what is still to be made below it.
    let mut there = wanted.to_path_buf();
    let mut missing = Vec::new();
    while fs::symlink_metadata(&there).is_err() {
        let Some(name) = there.file_name().map(|name| name.to_os_string()) else {
            break;
        };
        missing.push(name);
        there.pop();
    }
    let mut place = fs::canonicalize(&there)
        .map_err(|error| ApiError::invalid(format!("out: cannot be reached: {error}")))?;
    if !place.is_dir() {
        return Err(ApiError::invalid("out: it is not a directory"));
    }
    place.extend(missing.iter().rev());
    let home = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    if place.starts_with(&home) {
        return Err(ApiError::invalid(
            "out: it is inside the runtime's own directory; choose another place",
        ));
    }
    if missing.is_empty() {
        let mut entries = fs::read_dir(&place)
            .map_err(|error| ApiError::invalid(format!("out: cannot be read: {error}")))?;
        if entries.next().is_some() {
            return Err(ApiError::invalid(
                "out: the directory is not empty; nothing is written over",
            ));
        }
    }
    Ok(place)
}

/// The export while it is being written: a directory beside its final
/// place, so that a reader never finds half of one.
struct Staging(PathBuf);

impl Staging {
    fn beside(place: &Path) -> Result<Self, ApiError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (Some(parent), Some(name)) = (place.parent(), place.file_name()) else {
            return Err(ApiError::invalid("out: it has no name of its own"));
        };
        fs::create_dir_all(parent)
            .map_err(|error| ApiError::invalid(format!("out: cannot be made: {error}")))?;
        let dir = parent.join(format!(
            ".{}.partial-{}-{}",
            name.to_string_lossy(),
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir(&dir)
            .map_err(|error| ApiError::invalid(format!("out: cannot be written: {error}")))?;
        Ok(Staging(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn put_in(self, place: &Path) -> Result<(), ApiError> {
        // An empty directory is replaced; one that got something meanwhile
        // is not.
        fs::rename(&self.0, place).map_err(cannot_write)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
