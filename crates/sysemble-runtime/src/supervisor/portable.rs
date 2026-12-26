//! Images and checkpoints as files that can be carried to another machine
//! (`image.*`, `checkpoint.*`, `state.*`), and what the offline setting
//! stops (design 0034 §2, §3, §5).
//!
//! Every file that is read is opened in the method, before there is a job:
//! what the job then reads is that file, whatever becomes of its name. A
//! checkpoint's disk is never written again, so exporting it holds no lock,
//! and removing its workspace meanwhile does not disturb it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sysemble_api::{
    ApiError, Arch, CheckpointExportParams, CheckpointImportParams, ErrorCode, Exported,
    ImageExportParams, ImageImportParams, ImageImported, InputFile, InputRole, NetworkMode,
    PortableStarted, ReplayState, StateImported, StateRmParams, StateRmResult, WithheldInput,
};
use sysemble_env::{is_image_ref, load_image_dir, ImageSource, ResolvedImage};

use super::record::DisplayRecord;
use super::slots::Slots;
use super::{Supervisor, WorkspaceRecord};
use crate::archive::{self, ArchiveError, Member, Reader, Source};
use crate::artifacts::{free_bytes, SPACE_MARGIN};
use crate::jobs::HostJobContext;
use crate::offline::{self, Ledger};
use crate::oplog::now_timestamp;
use crate::target::peer::own_image::{self, Kind, OwnImage};
use crate::target::peer::{checker, reader};

pub const IMAGE_FORMAT: &str = "sysemble.dev/image-archive/v1";
pub const STATE_FORMAT: &str = "sysemble.dev/replay-state/v1";
pub const DISK_IMAGE_FORMAT: &str = "sysemble.dev/disk-image/v1";
/// Beside the disk of an image that is a disk and nothing else.
pub const DISK_IMAGE_FILE: &str = "sysemble-disk.json";

const VM_MANIFEST: &str = sysemble_env::MANIFEST_FILE;
const DISK: &str = "disk.img";
const IMAGE_FILES: [&str; 4] = [VM_MANIFEST, "vmlinuz", "initrd.img", DISK];
/// The images of the machines of the runtime's own (MP2b contract item 5, AU
/// contract item 7), with what is missing without them.
const OWN_IMAGES: [(&Kind, &str); 2] = [
    (
        &checker::image::KIND,
        "verdicts that go into a peer target need it",
    ),
    (
        &reader::image::KIND,
        "looking at a system's disk, `audit`, needs it",
    ),
];
/// What an import in progress is called, after the prefix every image being
/// installed has.
const IMPORT_MARK: &str = "-import-";
const STATE_TEMP: &str = ".tmp-";
const STATE_FILE: &str = "state.json";

/// What the supervisor keeps for this module.
#[derive(Default)]
pub(super) struct Carried {
    /// Replay states in use, by a replay or by their removal.
    pub(super) states: Slots<String>,
    pub(super) network: Ledger,
    /// Of the disks verdicts are on.
    pub(super) digests: super::state_digest::DiskDigests,
}

#[derive(Serialize, Deserialize)]
struct ImageArchive {
    format: String,
    kind: String,
    reference: String,
    name: String,
    version: String,
    arch: String,
    created_at: String,
    runtime_version: String,
    members: Vec<Member>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct BaseImage {
    pub(super) reference: String,
    pub(super) disk_sha256: String,
}

/// The workspace's definition, as far as a verdict on its state needs it.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct StateMachine {
    pub(super) cpus: u32,
    pub(super) memory_mb: u64,
    pub(super) display: Option<DisplayRecord>,
    pub(super) address: Option<String>,
    pub(super) mac: String,
    pub(super) ssh_user: String,
    pub(super) ssh_port: u16,
    pub(super) network: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct StateTarget {
    pub(super) name: String,
    pub(super) definition_sha256: String,
    pub(super) definition: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct StateVerdict {
    pub(super) evidence: String,
    pub(super) check_sha256: String,
    pub(super) targets: Vec<StateTarget>,
    pub(super) inputs: Vec<InputFile>,
}

/// The manifest of a checkpoint's archive, kept as `state.json`.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct StateArchive {
    pub(super) format: String,
    pub(super) workspace: String,
    pub(super) checkpoint: String,
    pub(super) checkpoint_created_at: String,
    pub(super) state_sha256: String,
    pub(super) base_image: BaseImage,
    pub(super) machine: StateMachine,
    pub(super) verdicts: Vec<StateVerdict>,
    pub(super) withheld: Vec<WithheldInput>,
    pub(super) created_at: String,
    pub(super) runtime_version: String,
    pub(super) members: Vec<Member>,
}

fn input_path(sha256: &str) -> String {
    format!("inputs/{sha256}")
}

impl StateArchive {
    /// What is wrong with it beyond the shell, if anything is.
    fn problem(&self) -> Option<String> {
        let Some((disk, inputs)) = self.members.split_first() else {
            return Some("it lists no members".to_string());
        };
        if disk.path != DISK || disk.sha256 != self.state_sha256 {
            return Some("its first member is not the disk it names".to_string());
        }
        if let Some(odd) = inputs
            .iter()
            .find(|one| one.path != input_path(&one.sha256))
        {
            return Some(format!("`{}` is not named by its digest", odd.path));
        }
        if !sysemble_api::is_env_name(&self.workspace)
            || super::checkpoint::checkpoint_number(&self.checkpoint).is_none()
        {
            return Some("it does not say which checkpoint it is".to_string());
        }
        let held: BTreeSet<&str> = inputs.iter().map(|one| one.sha256.as_str()).collect();
        let withheld: BTreeSet<&str> = self
            .withheld
            .iter()
            .map(|one| one.sha256.as_str())
            .collect();
        self.verdicts
            .iter()
            .flat_map(|verdict| &verdict.inputs)
            .find(|input| {
                !held.contains(input.sha256.as_str()) && !withheld.contains(input.sha256.as_str())
            })
            .map(|input| {
                format!(
                    "the input `{}` is neither there nor said to be left out",
                    input.path
                )
            })
    }

    pub(super) fn holds(&self, sha256: &str) -> bool {
        self.members
            .iter()
            .any(|one| one.path == input_path(sha256))
    }
}

/// A replay state on disk.
pub(super) struct KeptState {
    pub(super) id: String,
    pub(super) dir: PathBuf,
    pub(super) archive: StateArchive,
}

impl KeptState {
    /// The checkpoint's disk.
    pub(super) fn disk(&self) -> PathBuf {
        self.dir.join(DISK)
    }

    /// Where the input with this digest is, relative to the state.
    pub(super) fn input(&self, sha256: &str) -> Option<String> {
        self.archive.holds(sha256).then(|| input_path(sha256))
    }
}

/// An output file made for an export: gone again unless it was finished.
struct OutFile {
    path: PathBuf,
    file: File,
    finished: bool,
}

impl OutFile {
    fn create(path: PathBuf, mode: u32) -> Result<Self, ApiError> {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&path)
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::AlreadyExists => ApiError::invalid(format!(
                    "{} is already there; an export never overwrites a file",
                    path.display()
                ))
                .with_next("choose another name for --out, or remove the file first"),
                _ => ApiError::invalid(format!("cannot create {}: {error}", path.display())),
            })?;
        Ok(Self {
            path,
            file,
            finished: false,
        })
    }

    /// Scan `files`, write them with the manifest made of their members,
    /// and say how long the file is and what the manifest's digest is.
    fn fill(
        mut self,
        files: Vec<(String, File)>,
        manifest: impl FnOnce(&[Member]) -> Result<Value, ApiError>,
        job: &HostJobContext,
    ) -> Result<(u64, String), ApiError> {
        let keep_going = || !job.cancelled();
        let wrong = |error| archive_error(error, "the export", ErrorCode::SysembleInternal);
        let mut sources = Vec::new();
        for (path, file) in files {
            let source = Source::scan(&path, file, &keep_going).map_err(wrong)?;
            let _ = job.progress(&format!(
                "{path}: {} bytes, {} of them data, sha256 {}",
                source.member().size,
                source.data_bytes(),
                source.member().sha256
            ));
            sources.push(source);
        }
        let members: Vec<Member> = sources.iter().map(|one| one.member().clone()).collect();
        let manifest = serde_json::to_vec_pretty(&manifest(&members)?)
            .map_err(|error| ApiError::internal(error.to_string()))?;
        let mut out = BufWriter::with_capacity(1024 * 1024, &self.file);
        archive::write(&mut out, &manifest, &mut sources, &keep_going).map_err(wrong)?;
        let written = out
            .flush()
            .and_then(|()| self.file.sync_all())
            .and_then(|()| self.file.metadata());
        let bytes = written
            .map_err(|error| ApiError::internal(format!("cannot finish the export: {error}")))?
            .len();
        self.finished = true;
        Ok((bytes, crate::oplog::sha256_hex(&manifest)))
    }
}

impl Drop for OutFile {
    fn drop(&mut self) {
        if !self.finished {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// A directory being filled: gone again unless it was put in place.
struct Filling {
    dir: PathBuf,
}

impl Filling {
    /// `<parent>/<prefix><unique>`, private to this user.
    fn create(parent: &Path, prefix: &str) -> Result<Self, ApiError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = parent.join(format!(
            "{prefix}{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|error| {
                ApiError::internal(format!("cannot create {}: {error}", dir.display()))
            })?;
        Ok(Self { dir })
    }

    /// Give it its name, in one step. `false` when that name is taken.
    fn put(self, place: &Path) -> Result<bool, ApiError> {
        let synced = File::open(&self.dir).and_then(|dir| dir.sync_all());
        let renamed = synced.and_then(|()| fs::rename(&self.dir, place));
        match renamed {
            Ok(()) => {
                if let Some(parent) = place.parent() {
                    let _ = File::open(parent).and_then(|dir| dir.sync_all());
                }
                Ok(true)
            }
            Err(_) if place.symlink_metadata().is_ok() => Ok(false),
            Err(error) => Err(ApiError::internal(format!(
                "cannot put {} in place: {error}",
                place.display()
            ))),
        }
    }
}

impl Drop for Filling {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Remove what an import that was cut off left. Called once when the
/// runtime starts, before anything can be importing.
pub(super) fn sweep(home: &Path) {
    let sweep = |dir: PathBuf, ours: &dyn Fn(&str) -> bool| {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_name().to_str().is_some_and(ours) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    };
    sweep(home.join("images"), &|name| {
        name.starts_with(crate::IMAGE_INSTALL_TEMP_PREFIX) && name.contains(IMPORT_MARK)
    });
    sweep(home.join("replay-states"), &|name| {
        name.starts_with(STATE_TEMP)
    });
}

fn archive_error(error: ArchiveError, what: &str, io: ErrorCode) -> ApiError {
    match error {
        ArchiveError::Stopped => ApiError::new(
            ErrorCode::SysembleCancelled,
            format!("{what} was cancelled; nothing of it is left"),
        ),
        ArchiveError::Damaged(why) => ApiError::new(
            ErrorCode::SysembleIntegrity,
            format!("{what} was stopped: {why}; nothing of it is left"),
        ),
        ArchiveError::Io(..) => ApiError::new(io, format!("{what} failed: {error}")),
    }
}

/// Where a path of a request leads: from the caller's directory.
pub(super) fn host_path(path: &str, cwd: &str) -> PathBuf {
    Path::new(cwd).join(path)
}

/// Open a file named in a request. A pipe in its place does not block.
fn open_named(path: &Path) -> Result<File, ApiError> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("cannot open {}: {error}", path.display()),
            )
        })?;
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err(ApiError::invalid(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    Ok(file)
}

/// Open an archive and read its manifest, of the format `format`.
fn open_archive<T: serde::de::DeserializeOwned>(
    path: &Path,
    format: &str,
) -> Result<(Reader<BufReader<File>>, T), ApiError> {
    let file = open_named(path)?;
    let not_one = |why: String| {
        ApiError::new(
            ErrorCode::SysembleIntegrity,
            format!("{} cannot be imported: {why}", path.display()),
        )
    };
    let reader = Reader::open(BufReader::with_capacity(1024 * 1024, file))
        .map_err(|error| not_one(error.to_string()))?;
    let manifest: Value = serde_json::from_slice(reader.manifest())
        .map_err(|error| not_one(format!("its manifest does not parse: {error}")))?;
    let said = manifest["format"].as_str().unwrap_or("no format");
    if said != format {
        return Err(
            ApiError::invalid(format!("{} is `{said}`, not `{format}`", path.display())).with_next(
                match said {
                    IMAGE_FORMAT => "take it in with `sysemble image import`",
                    STATE_FORMAT => "take it in with `sysemble checkpoint import`",
                    _ => "export it again with the version of Sysemble that is to import it",
                },
            ),
        );
    }
    let manifest = serde_json::from_value(manifest)
        .map_err(|error| not_one(format!("its manifest is not complete: {error}")))?;
    Ok((reader, manifest))
}

/// Whether what an archive of `path` unpacks to can be there.
fn room_for(path: &Path, place: &Path) -> Result<(), ApiError> {
    let needed = fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0)
        .saturating_add(SPACE_MARGIN);
    match free_bytes(place) {
        Some(free) if free < needed => Err(ApiError::internal(format!(
            "importing {} needs {needed} bytes free where Sysemble keeps its files, and there are {free}",
            path.display()
        ))
        .with_next("free some space, or remove replay states with `sysemble state rm`")),
        _ => Ok(()),
    }
}

/// Every `{path, sha256}` an image's own manifest has for one of `members`
/// must say what the member is.
fn check_own_digests(own: &Value, members: &[Member]) -> Result<(), String> {
    match own {
        Value::Object(fields) => {
            if let (Some(path), Some(sha256)) = (
                fields.get("path").and_then(Value::as_str),
                fields.get("sha256").and_then(Value::as_str),
            ) {
                if let Some(member) = members.iter().find(|member| member.path == path) {
                    if member.sha256 != sha256 {
                        return Err(format!(
                            "`{path}` has the digest {}, and the image's own manifest says {sha256}",
                            member.sha256
                        ));
                    }
                }
            }
            fields
                .values()
                .try_for_each(|value| check_own_digests(value, members))
        }
        Value::Array(values) => values
            .iter()
            .try_for_each(|value| check_own_digests(value, members)),
        _ => Ok(()),
    }
}

/// An image's disk must have a digest in the image's own manifest.
fn check_image(own: &[u8], members: &[Member]) -> Result<(), ApiError> {
    let wrong = |why: String| ApiError::new(ErrorCode::SysembleIntegrity, why);
    let own: Value = serde_json::from_slice(own)
        .map_err(|error| wrong(format!("the image's own manifest does not parse: {error}")))?;
    if own["disk"]["sha256"].as_str().is_none_or(str::is_empty) {
        return Err(wrong(
            "the image's own manifest has no digest of its disk".to_string(),
        ));
    }
    check_own_digests(&own, members).map_err(wrong)
}

/// A disk image taken in earlier, by its reference.
fn disk_image(home: &Path, reference: &str) -> Option<(PathBuf, Value)> {
    let dir = image_place(home, reference)?;
    let about: Value = serde_json::from_slice(&fs::read(dir.join(DISK_IMAGE_FILE)).ok()?).ok()?;
    (about["reference"] == reference).then_some((dir, about))
}

fn image_place(home: &Path, reference: &str) -> Option<PathBuf> {
    let (name, version) = reference.split_once(':')?;
    is_image_ref(reference).then(|| home.join("images").join(format!("{name}-{version}")))
}

impl Supervisor {
    // ---- images -----------------------------------------------------------

    /// `image.export`.
    pub fn image_export(
        self: &Arc<Self>,
        params: &ImageExportParams,
        session: &str,
        cwd: &str,
    ) -> Result<PortableStarted, ApiError> {
        let open = |dir: &Path, name: &str| {
            open_named(&dir.join(name)).map(|file| (name.to_string(), file))
        };
        let (kind, reference, arch, files) = if params.image.contains('/') {
            let reference = params.name.clone().ok_or_else(|| {
                ApiError::invalid("a raw disk has no name of its own").with_next(
                    "name it: sysemble image export <file> --as <name:x.y.z> --out <file>",
                )
            })?;
            if !is_image_ref(&reference) {
                return Err(ApiError::invalid(format!(
                    "`{reference}` is not a `name:x.y.z` ref"
                )));
            }
            let path = host_path(&params.image, cwd);
            let file = open_named(&path)?;
            crate::target::peer::clone::check_image_file(&file, &params.image)
                .map_err(|refusal| ApiError::invalid(refusal.0))?;
            let arch = params.arch.clone().unwrap_or_else(|| {
                let here = self.config.arch.unwrap_or(Arch::Aarch64);
                here.as_str().to_string()
            });
            ("disk", reference, arch, vec![(DISK.to_string(), file)])
        } else {
            if params.name.is_some() || params.arch.is_some() {
                return Err(ApiError::invalid(
                    "an image that has a reference keeps its name and its architecture",
                ));
            }
            let name = params.image.split(':').next().unwrap_or_default();
            let own = own_kind(|kind| kind.name == name);
            match (disk_image(self.home(), &params.image), own) {
                (None, Some(kind)) => {
                    let image = self.own_image_of(kind)?;
                    let own = kind.reference();
                    if own != params.image {
                        return Err(ApiError::new(
                            ErrorCode::SysembleNotFound,
                            format!(
                                "the {}'s image here is `{own}`, not `{}`",
                                kind.machine, params.image
                            ),
                        ));
                    }
                    let files = kind
                        .files()
                        .iter()
                        .map(|name| open(&image.dir, name))
                        .collect::<Result<_, _>>()?;
                    (kind.machine, own, image.manifest.arch, files)
                }
                (Some((dir, about)), _) => (
                    "disk",
                    params.image.clone(),
                    about["arch"].as_str().unwrap_or("aarch64").to_string(),
                    vec![open(&dir, DISK)?],
                ),
                (None, None) => {
                    let image = self.resolve_image(Some(&params.image))?;
                    let files = IMAGE_FILES
                        .iter()
                        .map(|name| open(&image.dir, name))
                        .collect::<Result<_, _>>()?;
                    (
                        "workspace",
                        image.reference,
                        image.manifest.arch.unwrap_or_default(),
                        files,
                    )
                }
            }
        };
        let out = OutFile::create(host_path(&params.out, cwd), 0o644)?;
        let job = self
            .jobs
            .spawn_host("image.export", None, session, move |job| {
                let file = out.path.display().to_string();
                let own = (kind != "disk")
                    .then(|| read_whole(&files[0].1))
                    .transpose()?;
                let (bytes, manifest_sha256) = out.fill(
                    files,
                    |members| {
                        if let Some(own) = &own {
                            check_image(own, members)?;
                        }
                        let (name, version) = reference.split_once(':').unwrap_or_default();
                        encode(&ImageArchive {
                            format: IMAGE_FORMAT.to_string(),
                            kind: kind.to_string(),
                            reference: reference.clone(),
                            name: name.to_string(),
                            version: version.to_string(),
                            arch,
                            created_at: now_timestamp(),
                            runtime_version: env!("CARGO_PKG_VERSION").to_string(),
                            members: members.to_vec(),
                        })
                    },
                    &job,
                )?;
                encode(&Exported {
                    file,
                    bytes,
                    manifest_sha256,
                    image: Some(reference),
                    checkpoint: None,
                    state_sha256: None,
                    withheld: Vec::new(),
                })
            })?;
        Ok(PortableStarted { job })
    }

    /// `image.import`.
    pub fn image_import(
        self: &Arc<Self>,
        params: &ImageImportParams,
        session: &str,
        cwd: &str,
    ) -> Result<PortableStarted, ApiError> {
        let path = host_path(&params.file, cwd);
        let (reader, manifest): (_, ImageArchive) = open_archive(&path, IMAGE_FORMAT)?;
        let place = image_place(self.home(), &manifest.reference)
            .filter(|_| manifest.reference == format!("{}:{}", manifest.name, manifest.version))
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleIntegrity,
                    format!("`{}` is not a `name:x.y.z` ref", manifest.reference),
                )
            })?;
        let names: Vec<&str> = manifest
            .members
            .iter()
            .map(|one| one.path.as_str())
            .collect();
        let expected: Vec<&str> = match manifest.kind.as_str() {
            "workspace" => IMAGE_FILES.to_vec(),
            "disk" => vec![DISK],
            other => own_kind(|kind| kind.machine == other)
                .map(|kind| kind.files().to_vec())
                .ok_or_else(|| {
                    ApiError::invalid(format!("an image of kind `{other}` is not known here"))
                })?,
        };
        if names != expected {
            return Err(ApiError::new(
                ErrorCode::SysembleIntegrity,
                format!(
                    "an image of kind `{}` has {}, not {}",
                    manifest.kind,
                    expected.join(", "),
                    names.join(", ")
                ),
            ));
        }
        // A bare disk is for a target, and says itself which it is for.
        let why = super::arch::wrong_image(Some(&manifest.arch), self.config.arch)
            .filter(|_| manifest.kind != "disk");
        if let Some(why) = why {
            return Err(ApiError::new(
                ErrorCode::SysembleHostUnsupported,
                format!("`{}` is not imported: {why}", manifest.reference),
            )
            .with_next(format!(
                "get the archive of `{}` that was made for a host like this one",
                manifest.reference
            )));
        }
        room_for(&path, self.home())?;
        let supervisor = Arc::clone(self);
        let job = self
            .jobs
            .spawn_host("image.import", None, session, move |job| {
                supervisor.take_image(reader, &manifest, &place, &job)
            })?;
        Ok(PortableStarted { job })
    }

    fn take_image(
        &self,
        reader: Reader<BufReader<File>>,
        manifest: &ImageArchive,
        place: &Path,
        job: &HostJobContext,
    ) -> Result<Value, ApiError> {
        let name = place
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("image");
        let filling = Filling::create(
            &self.home().join("images"),
            &format!("{}{name}{IMPORT_MARK}", crate::IMAGE_INSTALL_TEMP_PREFIX),
        )?;
        reader
            .unpack(
                &manifest.members,
                &|path| {
                    IMAGE_FILES.contains(&path)
                        || own_kind(|kind| kind.files().contains(&path)).is_some()
                },
                &filling.dir,
                &|| !job.cancelled(),
            )
            .map_err(|error| archive_error(error, "the import", ErrorCode::SysembleInternal))?;
        if manifest.kind == "disk" {
            let disk = &manifest.members[0];
            let file = File::open(filling.dir.join(DISK)).map_err(|error| {
                ApiError::internal(format!("cannot read the disk back: {error}"))
            })?;
            crate::target::peer::clone::check_image_file(&file, DISK)
                .map_err(|refusal| ApiError::invalid(refusal.0))?;
            super::write_json_atomic(
                &filling.dir.join(DISK_IMAGE_FILE),
                &json!({
                    "format": DISK_IMAGE_FORMAT,
                    "reference": manifest.reference,
                    "name": manifest.name,
                    "version": manifest.version,
                    "arch": manifest.arch,
                    "disk": {"path": DISK, "sha256": disk.sha256, "size_bytes": disk.size},
                }),
            )
            .map_err(|error| ApiError::internal(format!("cannot write the image: {error}")))?;
        } else {
            let own = fs::read(filling.dir.join(&manifest.members[0].path))
                .map_err(|error| ApiError::internal(error.to_string()))?;
            check_image(&own, &manifest.members)?;
        }
        if let Some(kind) = own_kind(|kind| kind.machine == manifest.kind) {
            let machine = kind.machine;
            own_image::load(kind, &filling.dir, self.config.arch).map_err(|why| {
                ApiError::new(
                    ErrorCode::SysembleHostUnsupported,
                    format!("the archive holds no {machine}'s image this runtime can use: {why}"),
                )
            })?;
            if manifest.reference != kind.reference() {
                return Err(ApiError::new(
                    ErrorCode::SysembleIntegrity,
                    format!(
                        "the archive calls a {machine}'s image `{}`",
                        manifest.reference
                    ),
                ));
            }
        } else if manifest.kind == "workspace" {
            load_image_dir(
                &filling.dir,
                ImageSource::Default,
                Some(&manifest.reference),
            )
            .map_err(|error| {
                ApiError::new(
                    ErrorCode::SysembleIntegrity,
                    format!("the archive holds no usable image: {error}"),
                )
            })?;
        }
        let already_there = if place.symlink_metadata().is_ok() {
            true
        } else {
            !filling.put(place)?
        };
        if already_there && !same_image(place, manifest) {
            return Err(ApiError::new(
                ErrorCode::SysembleProtected,
                format!(
                    "another image is in {} already; it was not touched, and nothing was imported",
                    place.display()
                ),
            )
            .with_next(
                "remove that directory first if the image in the archive is the one to keep",
            ));
        }
        encode(&ImageImported {
            image: manifest.reference.clone(),
            kind: manifest.kind.clone(),
            dir: place.display().to_string(),
            already_there,
        })
    }

    // ---- checkpoints ------------------------------------------------------

    /// `checkpoint.export`.
    pub fn checkpoint_export(
        self: &Arc<Self>,
        params: &CheckpointExportParams,
        session: &str,
        cwd: &str,
    ) -> Result<PortableStarted, ApiError> {
        let name = self.resolve_existing(params.env.as_deref(), session)?;
        let not_found = |what: String| ApiError::new(ErrorCode::SysembleNotFound, what);
        let record = self
            .record(&name)
            .ok_or_else(|| not_found(format!("there is no workspace `{name}`")))?;
        let meta = self
            .checkpoint_metas(&name)
            .into_iter()
            .find(|meta| meta.id == params.checkpoint)
            .ok_or_else(|| {
                not_found(format!(
                    "workspace `{name}` has no checkpoint `{}`",
                    params.checkpoint
                ))
                .with_next(format!("sysemble env checkpoints {name}"))
            })?;
        let disk = self
            .checkpoint_disk_path(&name, &meta.id)
            .ok_or_else(|| not_found(format!("the disk of {name}:{} is gone", meta.id)))?;
        let mut files = vec![(DISK.to_string(), open_named(&disk)?)];

        // What the verdicts that came from it were given.
        let verdicts = self.verdicts_from(&name, &meta.id)?;
        let mut withheld: Vec<WithheldInput> = Vec::new();
        let secret: BTreeSet<&str> = verdicts
            .iter()
            .flat_map(|verdict| &verdict.inputs)
            .filter(|input| input.role == InputRole::Key)
            .map(|input| input.sha256.as_str())
            .collect();
        let mut held = BTreeSet::new();
        for input in verdicts.iter().flat_map(|verdict| &verdict.inputs) {
            if held.contains(&input.sha256) {
                continue;
            }
            let file = if secret.contains(input.sha256.as_str()) {
                Err("secret")
            } else if input.role == InputRole::Image
                && sysemble_api::local_image_name(&input.path).is_some()
            {
                // A system the user installed. Its disk alone would be of no
                // use elsewhere: the variable store that goes with it is no
                // input (design 0031 §2).
                Err("local_image")
            } else {
                File::open(self.artifacts().path_of(&input.sha256)).map_err(|_| "missing")
            };
            match file {
                Ok(file) => {
                    held.insert(input.sha256.clone());
                    files.push((input_path(&input.sha256), file));
                }
                Err(reason) => {
                    let one = WithheldInput {
                        role: input.role,
                        path: input.path.clone(),
                        sha256: input.sha256.clone(),
                        reason: reason.to_string(),
                    };
                    if !withheld.contains(&one) {
                        withheld.push(one);
                    }
                }
            }
        }

        let out = OutFile::create(host_path(&params.out, cwd), 0o600)?;
        let env = Some(name.clone());
        let job = self
            .jobs
            .spawn_host("checkpoint.export", env, session, move |job| {
                let file = out.path.display().to_string();
                let mut state_sha256 = None;
                let (bytes, manifest_sha256) = out.fill(
                    files,
                    |members| {
                        // An artifact is called by its digest; one that is
                        // something else by now does not travel.
                        if let Some(odd) = members[1..]
                            .iter()
                            .find(|one| one.path != input_path(&one.sha256))
                        {
                            return Err(ApiError::new(
                                ErrorCode::SysembleIntegrity,
                                format!("the kept input {} is damaged", odd.path),
                            ));
                        }
                        let disk = members[0].sha256.clone();
                        state_sha256 = Some(disk.clone());
                        encode(&StateArchive {
                            format: STATE_FORMAT.to_string(),
                            workspace: name.clone(),
                            checkpoint: meta.id.clone(),
                            checkpoint_created_at: meta.created_at.clone(),
                            state_sha256: disk,
                            base_image: BaseImage {
                                reference: meta.base.image_ref.clone(),
                                disk_sha256: meta.base.disk_sha256.clone(),
                            },
                            machine: machine_of(&record),
                            verdicts,
                            withheld: withheld.clone(),
                            created_at: now_timestamp(),
                            runtime_version: env!("CARGO_PKG_VERSION").to_string(),
                            members: members.to_vec(),
                        })
                    },
                    &job,
                )?;
                encode(&Exported {
                    file,
                    bytes,
                    manifest_sha256,
                    image: None,
                    checkpoint: Some(format!("{name}:{}", meta.id)),
                    state_sha256,
                    withheld,
                })
            })?;
        Ok(PortableStarted { job })
    }

    /// The sealed verdicts whose origin is this checkpoint. When it cannot
    /// be told which there are, the export is refused: a state without its
    /// inputs would look like one that had none.
    fn verdicts_from(
        &self,
        workspace: &str,
        checkpoint: &str,
    ) -> Result<Vec<StateVerdict>, ApiError> {
        let registered = self.registered_evidence().ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleIntegrity,
                "the operation log cannot be read through, so it is not known which verdicts came from this checkpoint",
            )
            .with_next("sysemble history verify")
        })?;
        let mut verdicts = Vec::new();
        for one in registered.iter() {
            let Some(manifest) = self.evidence().manifest_of(&one.id) else {
                continue;
            };
            let from_here = manifest.origin.as_ref().is_some_and(|origin| {
                origin.workspace == workspace && origin.checkpoint.as_deref() == Some(checkpoint)
            });
            if !from_here {
                continue;
            }
            let dir = self.evidence().dir_of(&one.id);
            let read = |path: String| fs::read_to_string(dir.join(path)).unwrap_or_default();
            let targets = if manifest.targets.is_empty() {
                vec![StateTarget {
                    name: sysemble_api::DEFAULT_TARGET_NAME.to_string(),
                    definition_sha256: manifest.inputs.target_sha256.clone(),
                    definition: read("target.yaml".to_string()),
                }]
            } else {
                manifest
                    .targets
                    .iter()
                    .map(|target| StateTarget {
                        name: target.name.clone(),
                        definition_sha256: target.definition_sha256.clone(),
                        definition: read(format!("targets/{}/target.yaml", target.name)),
                    })
                    .collect()
            };
            verdicts.push(StateVerdict {
                evidence: one.id.clone(),
                check_sha256: manifest.inputs.check_sha256.clone(),
                targets,
                inputs: manifest.inputs.files.clone(),
            });
        }
        Ok(verdicts)
    }

    /// `checkpoint.import`.
    pub fn checkpoint_import(
        self: &Arc<Self>,
        params: &CheckpointImportParams,
        session: &str,
        cwd: &str,
    ) -> Result<PortableStarted, ApiError> {
        let path = host_path(&params.file, cwd);
        let (reader, archive): (_, StateArchive) = open_archive(&path, STATE_FORMAT)?;
        if let Some(problem) = archive.problem() {
            return Err(ApiError::new(
                ErrorCode::SysembleIntegrity,
                format!("{} cannot be imported: {problem}", path.display()),
            ));
        }
        room_for(&path, self.home())?;
        let supervisor = Arc::clone(self);
        let job = self
            .jobs
            .spawn_host("checkpoint.import", None, session, move |job| {
                supervisor.take_state(reader, &archive, &job)
            })?;
        Ok(PortableStarted { job })
    }

    fn take_state(
        &self,
        reader: Reader<BufReader<File>>,
        archive: &StateArchive,
        job: &HostJobContext,
    ) -> Result<Value, ApiError> {
        let id = format!("rs-{}", &crate::oplog::sha256_hex(reader.manifest())[..12]);
        let states = self.states_dir();
        let filling = Filling::create(&states, STATE_TEMP)?;
        super::write_bytes_atomic(&filling.dir.join(STATE_FILE), reader.manifest())
            .map_err(|error| ApiError::internal(format!("cannot write the state: {error}")))?;
        reader
            .unpack(
                &archive.members,
                &|path| path == DISK || path.starts_with("inputs/"),
                &filling.dir,
                &|| !job.cancelled(),
            )
            .map_err(|error| archive_error(error, "the import", ErrorCode::SysembleInternal))?;
        for member in &archive.members {
            fs::set_permissions(
                filling.dir.join(&member.path),
                fs::Permissions::from_mode(0o400),
            )
            .map_err(|error| ApiError::internal(format!("cannot protect the state: {error}")))?;
        }
        let place = states.join(&id);
        let already_there = place.symlink_metadata().is_ok() || !filling.put(&place)?;
        let state = self.kept_state(&id)?;
        encode(&StateImported {
            state: self.replay_state(&state),
            already_there,
        })
    }

    fn states_dir(&self) -> PathBuf {
        self.home().join("replay-states")
    }

    pub(super) fn kept_state(&self, id: &str) -> Result<KeptState, ApiError> {
        let dir = self.states_dir().join(id);
        let bytes = fs::read(dir.join(STATE_FILE)).map_err(|_| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("there is no replay state `{id}`"),
            )
            .with_next("list them with `sysemble state list`, or take one in with `sysemble checkpoint import <file>`")
        })?;
        let archive: StateArchive = serde_json::from_slice(&bytes).map_err(|error| {
            ApiError::new(
                ErrorCode::SysembleIntegrity,
                format!("the replay state `{id}` cannot be read: {error}"),
            )
        })?;
        Ok(KeptState {
            id: id.to_string(),
            dir,
            archive,
        })
    }

    /// Every replay state that can be read, by id.
    pub(super) fn replay_states(&self) -> Vec<ReplayState> {
        let mut ids: Vec<String> = fs::read_dir(self.states_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| sysemble_api::is_state_id(name))
            .collect();
        ids.sort();
        ids.iter()
            .filter_map(|id| self.kept_state(id).ok())
            .map(|state| self.replay_state(&state))
            .collect()
    }

    fn replay_state(&self, state: &KeptState) -> ReplayState {
        let archive = &state.archive;
        let base = &archive.base_image;
        ReplayState {
            id: state.id.clone(),
            workspace: archive.workspace.clone(),
            checkpoint: archive.checkpoint.clone(),
            state_sha256: archive.state_sha256.clone(),
            base_image: base.reference.clone(),
            base_image_sha256: base.disk_sha256.clone(),
            base_image_present: self
                .resolve_image(Some(&base.reference))
                .is_ok_and(|image| disk_digest(&image) == Some(&base.disk_sha256)),
            evidence: archive
                .verdicts
                .iter()
                .map(|verdict| verdict.evidence.clone())
                .collect(),
            withheld: archive.withheld.clone(),
            exported_at: archive.created_at.clone(),
            disk_bytes: archive
                .members
                .iter()
                .filter_map(|member| fs::metadata(state.dir.join(&member.path)).ok())
                .map(|metadata| metadata.blocks().saturating_mul(512))
                .sum(),
        }
    }

    /// `state.rm`.
    pub fn state_rm(&self, params: &StateRmParams) -> Result<StateRmResult, ApiError> {
        let place = self.states_dir().join(&params.state);
        if place.symlink_metadata().is_err() {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("there is no replay state `{}`", params.state),
            )
            .with_next("sysemble state list"));
        }
        let taken = self.use_state(&params.state)?;
        let _guard = taken.guard();
        // Out of sight in one step; what is left if this is cut off is
        // swept when the runtime starts.
        let gone = Filling::create(&self.states_dir(), STATE_TEMP)?;
        fs::rename(&place, gone.dir.join("state")).map_err(|error| {
            ApiError::internal(format!("cannot remove `{}`: {error}", params.state))
        })?;
        Ok(StateRmResult {
            state: params.state.clone(),
        })
    }

    /// Hold a replay state against its removal.
    pub(super) fn use_state(&self, id: &str) -> Result<super::slots::Taken<String>, ApiError> {
        self.carried.states.take(id.to_string()).map_err(|_| {
            ApiError::new(
                ErrorCode::SysembleBusy,
                format!("the replay state `{id}` is in use"),
            )
            .with_next("see which job uses it: sysemble job list")
        })
    }

    // ---- offline ----------------------------------------------------------

    /// Refuse, before it begins, something that would open a way to the
    /// outside, when the runtime is offline.
    fn refuse_offline(&self, what: &str, next: String) -> Result<(), ApiError> {
        let Some(why) = offline::why(self.home()) else {
            return Ok(());
        };
        self.carried.network.note_refused();
        Err(ApiError::new(
            ErrorCode::SysembleHostUnsupported,
            format!("Sysemble is offline ({why}): {what}"),
        )
        .with_next(next)
        .with_details(json!({"offline": true})))
    }

    /// The network a workspace gets: what is asked for, else `otherwise`;
    /// offline, none unless one is asked for, and then a refusal.
    pub(super) fn network_asked(
        &self,
        asked: Option<NetworkMode>,
        otherwise: NetworkMode,
        warnings: &mut Vec<String>,
    ) -> Result<NetworkMode, ApiError> {
        let network = asked.unwrap_or(otherwise);
        if network == NetworkMode::Off || offline::why(self.home()).is_none() {
            return Ok(network);
        }
        if asked.is_none() {
            warnings.push(
                "Sysemble is offline: this workspace has no network beyond this machine"
                    .to_string(),
            );
            return Ok(NetworkMode::Off);
        }
        self.refuse_offline(
            "a workspace with its network on reaches the internet",
            "start it with `--network off`, or without `--network`".to_string(),
        )?;
        Ok(network)
    }

    /// Whether a workspace defined with this network may be started now.
    pub(super) fn network_allowed(&self, name: &str, network: NetworkMode) -> Result<(), ApiError> {
        if network == NetworkMode::Off {
            return Ok(());
        }
        self.refuse_offline(
            &format!("workspace `{name}` is defined with its network on"),
            format!(
                "stop it if it runs (`sysemble env down {name}`), then start it without: sysemble env up --name {name} --network off"
            ),
        )
    }

    /// Just before a workspace's machine is started: asked once more, and
    /// counted.
    pub(super) fn network_opens(&self, name: &str, network: NetworkMode) -> Result<(), ApiError> {
        self.network_allowed(name, network)?;
        if network == NetworkMode::On {
            self.carried.network.note_opened();
        }
        Ok(())
    }

    /// Before a workspace is stopped to be started again on another disk:
    /// the refusal [`Self::network_opens`] would give, while nothing has
    /// been touched.
    pub(super) fn restart_allowed(&self, record: &WorkspaceRecord) -> Result<(), ApiError> {
        if record.state != "ready" || record.network == "off" {
            return Ok(());
        }
        self.refuse_offline(
            &format!(
                "workspace `{}` runs with its network on and would be started again with it",
                record.name
            ),
            format!(
                "stop it first (`sysemble env down {0}`); after this, start it with `sysemble env up --name {0} --network off`",
                record.name
            ),
        )
    }

    /// An image that is not here: offline, say how it can get here.
    pub(super) fn image_missing(&self, error: ApiError) -> ApiError {
        if error.code != ErrorCode::SysembleHostUnsupported || offline::why(self.home()).is_none() {
            return error;
        }
        self.carried.network.note_refused();
        ApiError::new(
            error.code,
            format!("Sysemble is offline and does not fetch images: {}", error.message),
        )
        .with_next("import the image with `sysemble image import <file>`; on a machine that has it: `sysemble image export <ref> --out <file>`")
        .with_details(json!({"offline": true}))
    }

    /// The image of one of the runtime's own machines, for one who only
    /// looks.
    fn own_image_of_here(&self, kind: &Kind) -> Result<OwnImage, ApiError> {
        if kind.name == reader::image::IMAGE_NAME {
            self.reader_image_here()
        } else {
            self.checker_image_here()
        }
    }

    /// The same, for one who wants it.
    fn own_image_of(&self, kind: &Kind) -> Result<OwnImage, ApiError> {
        self.own_image_of_here(kind)
            .map_err(|error| self.image_missing(error))
    }

    /// For `doctor`: whether everything that is needed is here, and what
    /// would need the network.
    pub fn offline_readiness(&self) -> (bool, String) {
        let why = offline::why(self.home());
        let mut present: BTreeMap<String, ()> = BTreeMap::new();
        for entry in fs::read_dir(self.home().join("images"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let dir = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if let Ok(image) = load_image_dir(&dir, ImageSource::Default, None) {
                present.insert(image.reference, ());
            } else if let Some(reference) = fs::read(dir.join(DISK_IMAGE_FILE))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|about| about["reference"].as_str().map(str::to_string))
            {
                present.insert(format!("{reference} (disk)"), ());
            }
        }
        let default = self.config.default_image_ref.clone();
        // Asked past `image_missing`: looking is not an attempt.
        let have_default = super::resolve_image_with_config(&self.config, Some(&default)).is_ok();
        if have_default {
            present.insert(default.clone(), ());
        }
        let mut needs: Vec<String> = Vec::new();
        if !have_default {
            needs.push(format!(
                "the default image {default} is missing (bring it with `sysemble image import`)"
            ));
        }
        // Only some work needs these, so that one is absent is said and is
        // not unreadiness.
        for (kind, without) in OWN_IMAGES {
            if self.own_image_of_here(kind).is_ok() {
                present.insert(kind.reference(), ());
            } else {
                needs.push(format!(
                    "the {}'s image {} is missing ({without}; bring it with `sysemble image import`)",
                    kind.machine,
                    kind.reference()
                ));
            }
        }
        let connected: Vec<String> = self
            .records()
            .values()
            .filter(|record| record.is_active() && record.network != "off")
            .map(|record| record.name.clone())
            .collect();
        if !connected.is_empty() {
            needs.push(format!(
                "running with their network on: {}",
                connected.join(", ")
            ));
        }
        needs.push("building a distribution downloads packages".to_string());
        let join = |list: Vec<String>| {
            if list.is_empty() {
                "none".to_string()
            } else {
                list.join(", ")
            }
        };
        let detail = format!(
            "{}; images here: {}; needs the network: {}; since the runtime started: {} way(s) to the outside opened, {} refused",
            match &why {
                Some(why) => format!("offline ({why})"),
                None => "not offline (`sysemble config set offline true` or SYSEMBLE_OFFLINE=1)"
                    .to_string(),
            },
            join(present.into_keys().collect()),
            join(needs),
            self.carried.network.opened(),
            self.carried.network.refused(),
        );
        let ready = why.is_none() || (have_default && connected.is_empty());
        (ready, detail)
    }
}

/// The kind among the runtime's own images that `which` picks.
fn own_kind(which: impl Fn(&Kind) -> bool) -> Option<&'static Kind> {
    OWN_IMAGES
        .iter()
        .map(|(kind, _)| *kind)
        .find(|kind| which(kind))
}

pub(super) fn disk_digest(image: &ResolvedImage) -> Option<&String> {
    image.manifest.disk.as_ref().map(|disk| &disk.sha256)
}

fn machine_of(record: &WorkspaceRecord) -> StateMachine {
    StateMachine {
        cpus: record.cpus,
        memory_mb: record.memory_mb,
        display: record.display,
        address: record.address.clone(),
        mac: record.mac.clone(),
        ssh_user: record.ssh.user.clone(),
        ssh_port: record.ssh.port,
        network: record.network.clone(),
    }
}

/// Whether the image in `place` is the one of the archive, by the digests
/// its files are described with.
fn same_image(place: &Path, manifest: &ImageArchive) -> bool {
    let member = &manifest.members[0];
    if manifest.kind == "disk" {
        fs::read(place.join(DISK_IMAGE_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|about| about["disk"]["sha256"] == member.sha256.as_str())
    } else {
        fs::read(place.join(&member.path))
            .is_ok_and(|bytes| crate::oplog::sha256_hex(&bytes) == member.sha256)
    }
}

/// The small file `file`, whole, leaving it as it was.
fn read_whole(file: &File) -> Result<Vec<u8>, ApiError> {
    use std::os::unix::fs::FileExt;
    let length = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    if length > archive::MANIFEST_MAX_BYTES {
        return Err(ApiError::invalid("the image's own manifest is too long"));
    }
    let mut bytes = vec![0u8; length as usize];
    file.read_exact_at(&mut bytes, 0)
        .map_err(|error| ApiError::internal(format!("cannot read the image: {error}")))?;
    Ok(bytes)
}

fn encode<T: Serialize>(value: &T) -> Result<Value, ApiError> {
    serde_json::to_value(value).map_err(|error| ApiError::internal(error.to_string()))
}
