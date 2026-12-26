//! The looks at disks of one job: each from the start of its reader machine
//! to its end. The reader is given a clone of the disk, and everything made
//! for a look is gone when it has ended. What a look needs before there is a
//! job is in `audits.rs`.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sysemble_api::{ApiError, AuditOpenscap, AuditReader, AuditStep, ErrorCode, InputFile};
use sysemble_audit::job::{AnswerFile, Job, JOB_VERSION};
use sysemble_audit::system::SystemDeclaration;

use super::audits::raw_disk;
use super::own_images::TakenOwnImage;
use super::peers::reader_label;
use super::verdicts::{install_runner_dir, make_private_dir, place_verdict_disk};
use super::Supervisor;
use crate::audit::{plain_line, Look};
use crate::home::HomeLayout;
use crate::jobs::HostJobContext;
use crate::target::peer::reader::{image, judged_dir, NoAnswer, Reader};
use crate::target::peer::{PeerDriver, PeerMachines, PEER_DIR};

/// This many lines of the end of a broken reader's console go to the job's
/// log.
const LAST_LINES: usize = 12;

/// A disk to look at, opened: it is this file whatever becomes of its name.
pub(super) struct DiskFile {
    file: File,
    bytes: u64,
    on_disk: u64,
}

impl DiskFile {
    pub(super) fn of(file: File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            bytes: metadata.len(),
            on_disk: metadata.blocks().saturating_mul(512),
            file,
        })
    }

    /// The one at `path`, a file of the runtime's own.
    pub(super) fn open(path: &Path) -> Result<Self, ApiError> {
        File::open(path)
            .and_then(Self::of)
            .map_err(|error| ApiError::internal(format!("the disk cannot be opened: {error}")))
    }
}

/// The look at the disk of one target of a verdict: the looks of the job,
/// and the copy of the image it took.
#[derive(Clone, Copy)]
pub(super) struct AtInput<'a> {
    pub(super) looks: &'a Looks<'a>,
    pub(super) image: &'a InputFile,
}

impl AtInput<'_> {
    pub(super) fn look(
        &self,
        step: &AuditStep,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Look, ApiError> {
        let looks = self.looks;
        let disk = DiskFile::open(&looks.supervisor.artifacts().path_of(&self.image.sha256))?;
        raw_disk(&disk.file, &self.image.path)?;
        looks.for_step(step, &disk, wanted)
    }
}

/// The look at the disk of one target of a self-test: the file its
/// definition names, as it is when the step's turn comes. No machine writes
/// to it: every target has a layer or a clone of its own.
#[derive(Clone, Copy)]
pub(super) struct AtShared<'a> {
    pub(super) looks: &'a Looks<'a>,
    pub(super) root: &'a Path,
    pub(super) image: &'a str,
}

impl AtShared<'_> {
    pub(super) fn look(
        &self,
        step: &AuditStep,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Look, ApiError> {
        let looks = self.looks;
        let disk = looks.supervisor.disk_as_it_is(self.root, self.image)?;
        looks.for_step(step, &disk, wanted)
    }
}

type Answer = Result<Vec<AnswerFile>, NoAnswer>;

/// The looks of one job: what they share, and one after the other.
pub(super) struct Looks<'a> {
    supervisor: &'a Supervisor,
    job: &'a HostJobContext,
    must_pass: bool,
    /// By the paths the check names them with.
    systems: BTreeMap<String, SystemDeclaration>,
    /// Taken into the artifact store once.
    image: OnceCell<Result<TakenOwnImage, ApiError>>,
}

impl<'a> Looks<'a> {
    pub(super) fn new(
        supervisor: &'a Supervisor,
        job: &'a HostJobContext,
        must_pass: bool,
        systems: BTreeMap<String, SystemDeclaration>,
    ) -> Self {
        Self {
            supervisor,
            job,
            must_pass,
            systems,
            image: OnceCell::new(),
        }
    }

    /// The reader's image, in the artifact store.
    pub(super) fn image(&self, keep_going: &dyn Fn() -> bool) -> Result<&TakenOwnImage, ApiError> {
        self.image
            .get_or_init(|| {
                let image = self.supervisor.reader_image(self.must_pass)?;
                self.supervisor
                    .take_own_image(&image::KIND, image, keep_going)
            })
            .as_ref()
            .map_err(ApiError::clone)
    }

    /// The look an `audit` step asks for, at `disk`.
    pub(super) fn for_step(
        &self,
        step: &AuditStep,
        disk: &DiskFile,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Look, ApiError> {
        let system = match &step.system {
            Some(path) => Some(self.systems.get(path).cloned().ok_or_else(|| {
                ApiError::internal(format!("the declaration `{path}` was not read"))
            })?),
            None => None,
        };
        let job = Job {
            version: JOB_VERSION,
            system,
            openscap: step.openscap.as_ref().map(AuditOpenscap::job),
            exam: true,
            draw: Some(drawn_now()?),
            draft: false,
        };
        self.look(disk, job, wanted)
    }

    /// One look. An error is for what keeps a reader from being made at all;
    /// what goes wrong with the reader is in what comes back.
    pub(super) fn look(
        &self,
        disk: &DiskFile,
        job: Job,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<Look, ApiError> {
        let image = self.image(keep_going)?;
        let say = |line: &str| {
            let _ = self.job.progress(line);
        };
        let manifest = &image.image.manifest;
        say(&format!(
            "a reader machine ({}:{}) looks at the disk, {} bytes",
            manifest.name, manifest.version, disk.bytes
        ));
        let began = Instant::now();
        let (answer, console) = match self.read(image, disk, &job, keep_going) {
            Ok(read) => read,
            Err(error) if error.code == ErrorCode::SysembleCancelled => {
                (Err(NoAnswer::Cancelled), Vec::new())
            }
            Err(error) => (
                Err(NoAnswer::Broken(format!(
                    "the reader machine cannot be made: {}",
                    error.message
                ))),
                Vec::new(),
            ),
        };
        let took = began.elapsed();
        match &answer {
            Ok(_) => say(&format!("it was done in {:.1} s", took.as_secs_f64())),
            Err(NoAnswer::Cancelled) => {}
            Err(NoAnswer::Broken(why)) => {
                say(why);
                let text = String::from_utf8_lossy(&console).into_owned();
                let lines: Vec<&str> = text.lines().collect();
                for line in &lines[lines.len().saturating_sub(LAST_LINES)..] {
                    say(&format!("reader: {}", plain_line(line, 200)));
                }
            }
        }
        Ok(Look {
            job,
            reader: AuditReader {
                name: manifest.name.clone(),
                version: manifest.version.clone(),
                sha256: manifest.disk.sha256.clone(),
            },
            took,
            console,
            answer,
        })
    }

    /// Make the machine and its three disks, have it look, and take it all
    /// away again.
    fn read(
        &self,
        image: &TakenOwnImage,
        disk: &DiskFile,
        job: &Job,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<(Answer, Vec<u8>), ApiError> {
        let supervisor = self.supervisor;
        let label = reader_label(&self.job.job);
        let id = crate::runner::new_runner_id();
        let dir = supervisor.runner_paths(&id).dir;
        let _gone = ReaderCleanup {
            dir: dir.clone(),
            machines: Arc::clone(&supervisor.peers),
            label: label.clone(),
        };
        let state = super::HelperStateRecord {
            state: "running".to_string(),
            pid: std::process::id() as i32,
            ..Default::default()
        };
        install_runner_dir(&dir, &state)?;
        make_private_dir(&judged_dir(&dir))?;
        for (file, bytes, on_disk, place) in [
            (&image.file, image.bytes, image.on_disk, dir.join(PEER_DIR)),
            (&disk.file, disk.bytes, disk.on_disk, judged_dir(&dir)),
        ] {
            place_verdict_disk(
                file,
                bytes,
                on_disk,
                &place,
                keep_going,
                supervisor.config.peer_verdict_force_copy,
                None,
            )?;
        }
        let driver = PeerDriver::new(
            &dir,
            None,
            &label,
            Arc::clone(&supervisor.peers),
            supervisor.peer_host(),
        )
        .with_socket_stem(HomeLayout::new(&supervisor.config.home).peer_socket_stem());
        let reader = Reader::new(driver, &dir, supervisor.config.reader.limit);
        let answer = reader.run(job, keep_going);
        Ok((answer, reader.console()))
    }
}

/// The number the places of planted defects are drawn with in a verdict. It
/// comes from the operating system after the disk has been taken: whoever made
/// the disk could not know it. It stands in the report, so the same places can
/// be drawn again.
fn drawn_now() -> Result<String, ApiError> {
    let mut bytes = [0u8; 8];
    File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut bytes))
        .map_err(|error| ApiError::internal(format!("no number can be drawn: {error}")))?;
    Ok(u64::from_be_bytes(bytes).to_string())
}

/// Stops the reader, if it still runs, and removes its directory when the
/// look is over, however it ended.
struct ReaderCleanup {
    dir: PathBuf,
    machines: Arc<PeerMachines>,
    label: String,
}

impl Drop for ReaderCleanup {
    fn drop(&mut self) {
        self.machines.stop_labelled(&self.label);
        crate::runner::remove_dir_eventually(&self.dir, Duration::from_secs(2));
        // What could not be removed is no longer said to be in use, so that
        // `gc` may take it.
        let _ = std::fs::remove_file(self.dir.join("state.json"));
    }
}
