//! Looking at disks from outside (docs/plan/AU-contract.md): what a look
//! needs before there is a job for it, and `audit.run`. The looks themselves
//! are in `audit_looks.rs`.
//!
//! What is looked at is the disk as it was handed in: the copy a verdict
//! took, the disk of the state that is judged, or for a self-test and
//! `audit.run` the file itself.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use sysemble_api::{
    local_image_name, ApiError, AuditCounts, AuditOpenscap, AuditRunParams, AuditRunResult,
    CheckDefinition, CheckRunStarted, ErrorCode, InputFile, Reason, TargetDefinition,
    AUDIT_FAIL_ON, AUDIT_STATEMENT,
};
use sysemble_audit::job::{Job, JOB_VERSION};
use sysemble_audit::system::SystemDeclaration;

use super::audit_looks::{DiskFile, Looks};
use super::peers::kept_for_reader;
use super::Supervisor;
use crate::artifacts;
use crate::audit::declaration;
use crate::check::exit_code_of;
use crate::jobs::{HostJobContext, Judged};
use crate::target::peer::clone;
use crate::target::peer::reader;
use crate::target::peer::reader::image::{self, ReaderImage};
use crate::target::peer::room::Room;

const KIND: &str = "audit.run";

/// What a test or a development host says about readers.
#[derive(Debug, Clone)]
pub struct ReaderSettings {
    /// The directory of the image to use before any other.
    pub image_dir: Option<PathBuf>,
    /// A reader that is not done by then is stopped.
    pub limit: Duration,
}

impl Default for ReaderSettings {
    fn default() -> Self {
        Self {
            image_dir: None,
            limit: reader::TIME_LIMIT,
        }
    }
}

/// Where the first volume descriptor of an ISO 9660 disc has its mark.
const ISO_MARK_AT: u64 = 0x8001;
const ISO_MARK: &[u8; 5] = b"CD001";

/// The reader takes raw disks only. What `name` is in, when it is something
/// else, and how to make a raw disk of it.
pub(super) fn raw_disk(file: &File, name: &str) -> Result<(), ApiError> {
    clone::check_image_file(file, name).map_err(|refusal| ApiError::invalid(refusal.0))?;
    let mut mark = [0u8; ISO_MARK.len()];
    if file.read_exact_at(&mut mark, ISO_MARK_AT).is_ok() && mark == *ISO_MARK {
        return Err(ApiError::invalid(format!(
            "image: `{name}` is an ISO 9660 disc, not a system's disk: the system it starts or installs is packed inside it"
        ))
        .with_next(format!(
            "take the root file system out of it in the workspace and look at that (the name differs from disc to disc): xorriso -osirrox on -indev {name} -extract /live/filesystem.squashfs rootfs.raw"
        )));
    }
    Ok(())
}

/// The declaration in `text`, which `field` names as `path`.
fn declared(text: &[u8], field: &str, path: &str) -> Result<SystemDeclaration, ApiError> {
    declaration::read(text).map_err(|wrong| {
        ApiError::invalid(format!(
            "{field}: `{path}` is not a declaration that can be used: {wrong}"
        ))
        .with_next("see all that is wrong with it: sysemble validate <the file>")
    })
}

/// A small file of the shared directory, opened the careful way.
fn shared_text(root: &Path, field: &str, path: &str) -> Result<Vec<u8>, ApiError> {
    let unreadable = |why: &dyn std::fmt::Display| {
        ApiError::new(
            ErrorCode::SysembleNotFound,
            format!("{field}: `{path}` (under /work) cannot be read: {why}"),
        )
    };
    let file = artifacts::open_plain(root, path).map_err(|error| unreadable(&error))?;
    let mut text = Vec::new();
    file.take(declaration::MAX_BYTES + 1)
        .read_to_end(&mut text)
        .map_err(|error| unreadable(&error))?;
    if text.len() as u64 > declaration::MAX_BYTES {
        return Err(ApiError::invalid(format!(
            "{field}: `{path}` is larger than a declaration may be ({} bytes)",
            declaration::MAX_BYTES
        )));
    }
    Ok(text)
}

fn system_field(index: usize) -> String {
    format!("steps[{index}].audit.system")
}

/// What was worked out about the looks of a check before there was a job.
pub(super) struct LooksAhead {
    pub(super) room: Room,
    must_pass: bool,
    /// By the paths the check names them with.
    systems: BTreeMap<String, SystemDeclaration>,
}

impl LooksAhead {
    /// The looks of a self-test: with the declarations as they were read
    /// then, and the image taken when the first one is due.
    pub(super) fn begin<'a>(
        &self,
        supervisor: &'a Supervisor,
        job: &'a HostJobContext,
    ) -> Looks<'a> {
        kept_for_reader(&self.room, &job.job);
        Looks::new(supervisor, job, self.must_pass, self.systems.clone())
    }
}

impl Supervisor {
    /// The reader's image for one who wants a disk looked at, or that this
    /// host has none. `must_pass`: rules of others have to pass, and only an
    /// image built with OpenSCAP can say so.
    pub(super) fn reader_image(&self, must_pass: bool) -> Result<ReaderImage, ApiError> {
        let image = self
            .reader_image_here()
            .map_err(|error| self.image_missing(error))?;
        if must_pass {
            image::refuse_must_pass(&image)?;
        }
        Ok(image)
    }

    /// The image, for one who only looks (`doctor`).
    pub(super) fn reader_image_here(&self) -> Result<ReaderImage, ApiError> {
        let settings = &self.config.reader;
        self.own_image(&image::KIND, settings.image_dir.as_deref())
            .map_err(|reasons| {
                ApiError::new(
                    ErrorCode::SysembleHostUnsupported,
                    format!(
                        "a system's disk is looked at in a reader machine, whose image (`{}`) is not on this host: {reasons}",
                        image::KIND.reference()
                    ),
                )
                .with_next(format!(
                    "build it with {} and put it under $SYSEMBLE_HOME/images/{}/",
                    image::BUILD_SCRIPT,
                    image::KIND.dir_name()
                ))
            })
    }

    /// Whether the disks `check` wants looked at can be, as far as that can
    /// be told now: the reader's image, the declarations and the images in
    /// the shared directory `root`, and room for the machine, which is held
    /// from here on. `None` when the check looks at none.
    pub(super) fn looks_ahead(
        &self,
        check: &CheckDefinition,
        targets: &BTreeMap<String, TargetDefinition>,
        root: &Path,
        for_verdict: bool,
    ) -> Result<Option<LooksAhead>, ApiError> {
        if check.audits().next().is_none() {
            return Ok(None);
        }
        self.reader_image(wants_openscap(check))?;
        let mut systems = BTreeMap::new();
        for (index, audit) in check.audits() {
            if let Some(path) = &audit.system {
                let field = system_field(index);
                let text = shared_text(root, &field, path)?;
                systems.insert(path.clone(), declared(&text, &field, path)?);
            }
        }
        for image in audited_images(check, targets) {
            let file = artifacts::open_plain(root, &image).map_err(|error| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("`{image}` (under /work) cannot be read: {error}"),
                )
            })?;
            raw_disk(&file, &image)?;
        }
        Ok(Some(LooksAhead {
            room: self.reader_room(for_verdict)?,
            must_pass: wants_openscap(check),
            systems,
        }))
    }

    /// The looks of `check` in a verdict on `inputs`, ready to begin: the
    /// declarations it took and the reader's image. What is wrong with
    /// either ends the job here, while there is no evidence yet.
    pub(super) fn looks_on<'a>(
        &'a self,
        check: &CheckDefinition,
        inputs: &[InputFile],
        job: &'a HostJobContext,
    ) -> Result<Option<Looks<'a>>, ApiError> {
        if check.audits().next().is_none() {
            return Ok(None);
        }
        let mut systems = BTreeMap::new();
        for (index, audit) in check.audits() {
            let Some(path) = &audit.system else { continue };
            let field = system_field(index);
            let input = inputs
                .iter()
                .find(|input| input.path == *path)
                .ok_or_else(|| ApiError::internal(format!("{field}: `{path}` was not taken")))?;
            let text = std::fs::read(self.artifacts().path_of(&input.sha256)).map_err(|error| {
                ApiError::internal(format!("{field}: `{path}` cannot be read back: {error}"))
            })?;
            systems.insert(path.clone(), declared(&text, &field, path)?);
        }
        let looks = Looks::new(self, job, wants_openscap(check), systems);
        looks.image(&|| !job.cancelled())?;
        Ok(Some(looks))
    }

    /// Whether the declarations `check` names can be used, where a file that
    /// cannot be is no reason to stop (a step of a bisection).
    pub(super) fn declarations_problem(
        &self,
        check: &CheckDefinition,
        root: &Path,
        place: &dyn Fn(&str) -> String,
    ) -> Option<String> {
        check.audits().find_map(|(index, audit)| {
            let path = audit.system.as_deref()?;
            let field = system_field(index);
            shared_text(root, &field, &place(path))
                .and_then(|text| declared(&text, &field, path))
                .err()
                .map(|error| error.message)
        })
    }

    /// `audit.run`. Everything that keeps the look from beginning is said
    /// here; then there is a job, and a result whatever is on the disk.
    pub fn audit_run(
        self: &Arc<Self>,
        params: &AuditRunParams,
        session: &str,
    ) -> Result<CheckRunStarted, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let root = self
            .record(&name)
            .map(|record| PathBuf::from(record.repo.host))
            .unwrap_or_default();
        let in_share = local_image_name(&params.image).is_none() || params.system.is_some();
        if in_share && root.as_os_str().is_empty() {
            return Err(ApiError::invalid(format!(
                "workspace `{name}` shares no directory, so there is nothing to read the disk or its declaration from"
            )));
        }
        let must_pass = params
            .openscap
            .as_ref()
            .map(|openscap| openscap.must_pass.clone())
            .unwrap_or_default();
        self.reader_image(!must_pass.is_empty())?;
        let system = params
            .system
            .as_deref()
            .map(|path| declared(&shared_text(&root, "system", path)?, "system", path))
            .transpose()?;
        let disk = self.disk_as_it_is(&root, &params.image)?;
        let room = self.reader_room(false)?;
        let asked = Asked {
            image: params.image.clone(),
            disk,
            job: Job {
                version: JOB_VERSION,
                system,
                openscap: params.openscap.as_ref().map(AuditOpenscap::job),
                exam: params.exam.unwrap_or(true),
                draw: params.draw.clone(),
                draft: params.draft.unwrap_or(false),
            },
            must_pass,
            findings: params.findings.unwrap_or(false),
        };
        let supervisor = Arc::clone(self);
        let job = self
            .jobs
            .spawn_host_judged(KIND, Some(name), session, move |job| {
                let _room = room;
                kept_for_reader(&_room, &job.job);
                supervisor.audit(asked, &job)
            })?;
        Ok(CheckRunStarted { job })
    }

    /// The disk `image` names, a file of the shared directory `root` or a
    /// local image, opened as it is now and found to be a raw one.
    pub(super) fn disk_as_it_is(&self, root: &Path, image: &str) -> Result<DiskFile, ApiError> {
        let opened = match local_image_name(image) {
            Some(name) => {
                self.local_images
                    .open(name)
                    .map_err(super::installs::unusable)?
                    .image
            }
            None => {
                clone::open_image(root, image).map_err(|refusal| ApiError::invalid(refusal.0))?
            }
        };
        raw_disk(opened.file(), image)?;
        opened
            .file()
            .try_clone()
            .and_then(DiskFile::of)
            .map_err(|error| ApiError::internal(format!("`{image}` cannot be read: {error}")))
    }

    /// The job behind `audit.run`.
    fn audit(&self, asked: Asked, job: &HostJobContext) -> Result<Judged, ApiError> {
        let looks = Looks::new(self, job, !asked.must_pass.is_empty(), BTreeMap::new());
        let look = match looks.look(&asked.disk, asked.job, &|| !job.cancelled()) {
            Ok(look) => look,
            // Before its machine was there: nothing to show.
            Err(error) if error.code == ErrorCode::SysembleCancelled && job.cancelled() => {
                return Ok(Judged {
                    result: Value::Null,
                    exit_code: exit_code_of(sysemble_api::Verdict::Inconclusive),
                    stopped_on_request: true,
                })
            }
            Err(error) => return Err(error),
        };
        let judged = look.judge(AUDIT_FAIL_ON, &asked.must_pass);
        let draft = look.draft();
        let findings = asked.findings.then(|| look.findings()).flatten();
        let report = judged.seen.map(|seen| seen.report);
        let result = AuditRunResult {
            image: asked.image,
            verdict: judged.outcome.verdict,
            reason: judged.outcome.reason,
            detail: Some(judged.detail),
            fail_on: AUDIT_FAIL_ON,
            counts: report.as_ref().map(AuditCounts::of),
            report,
            draft,
            findings,
            reader: look.reader,
            statement: AUDIT_STATEMENT.to_string(),
        };
        Ok(Judged {
            exit_code: exit_code_of(result.verdict),
            stopped_on_request: result.reason == Some(Reason::Cancelled),
            result: serde_json::to_value(&result)
                .map_err(|error| ApiError::internal(error.to_string()))?,
        })
    }
}

/// What `audit.run` worked out for its job.
struct Asked {
    image: String,
    disk: DiskFile,
    job: Job,
    must_pass: Vec<String>,
    /// Whether every single finding comes with the result.
    findings: bool,
}

/// Whether rules of others have to pass anywhere in `check`.
pub(super) fn wants_openscap(check: &CheckDefinition) -> bool {
    check
        .audits()
        .any(|(_, audit)| !audit.must_pass().is_empty())
}

/// The files the audited targets of `check` start from, those a matrix gives
/// them too. A workspace's own state and a local image are raw disks of the
/// runtime's own.
fn audited_images(
    check: &CheckDefinition,
    targets: &BTreeMap<String, TargetDefinition>,
) -> BTreeSet<String> {
    let only = (targets.len() == 1)
        .then(|| targets.keys().next())
        .flatten();
    let mut images = BTreeSet::new();
    for (_, audit) in check.audits() {
        let Some(name) = audit.target.as_ref().or(only) else {
            continue;
        };
        let Some(target) = targets.get(name).filter(|target| !target.is_workspace()) else {
            continue;
        };
        images.insert(target.image.clone());
        for settings in check.matrix_cells() {
            for setting in settings {
                if let ("image", sysemble_api::MatrixValue::Text(image)) =
                    (setting.field.as_str(), &setting.value)
                {
                    if setting.target == *name {
                        images.insert(image.clone());
                    }
                }
            }
        }
    }
    images.retain(|image| local_image_name(image).is_none());
    images
}
