//! Installing a system from a disc, local images, and growing disks (design
//! 0031). A person's own: every method here is refused on the socket before
//! it gets this far.
//!
//! An installation machine is a machine of the target kind that belongs to
//! no workspace. The driver of peer targets runs it, on a disk that is put
//! in place first; the window ledger keeps its window under a key of its
//! own. What is known about it is `installs/<name>/install.json`; whether it
//! runs, how often it was started and when it stopped is the driver's to
//! say.
//!
//! One thing is done to an installation at a time: each method takes the
//! installation's lock and none waits for it. Listing takes no lock.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sysemble_api::{
    ApiError, EnvGrowParams, EnvGrowResult, ErrorCode, ImageGrowParams, ImageListResult,
    InstallAttachParams, InstallBeginning, InstallBeginningDisc, InstallDetachParams, InstallDisc,
    InstallDisk, InstallDiskKind, InstallGrowParams, InstallListParams, InstallListResult,
    InstallNameParams, InstallNetwork, InstallPhase, InstallProgress, InstallRemovedResult,
    InstallResumeParams, InstallStartParams, InstallState, InstallStatus, InstallStopParams,
    InstallUnreadable, InstallWindowParams, InstallWindowResult, Lang, LocalImage, LocalImageIso,
    EXTRA_DISKS_MAX, INSTALL_CPUS_DEFAULT, INSTALL_DISK_GB_MAX, INSTALL_MEMORY_MB_DEFAULT,
};

use super::helper::{WindowAction, WindowCause};
use super::record::read_typed;
use super::window::{CloseReason, WindowKey};
use super::window_methods::no_graphical_session;
use super::window_receipts::{WindowGone, WindowWaiter};
use super::{write_json_atomic, Supervisor};
use crate::disks::{self, Stamp};
use crate::i18n::{fill, tr};
use crate::local_images::{read_efi, NewImage, Unusable, EFI_FILE};
use crate::target::driver::{DriverError, DriverErrorKind};
use crate::target::launch::Instance;
use crate::target::peer::clone::{OpenedImage, DISK_NAME};
use crate::target::peer::{Attached, PeerDisk, PeerDiskKind, PeerDriver, PEER_DIR};
use crate::target::roster::Roster;
use crate::target::{StatusReport, StopReason, TargetDriver};

const RECORD_FILE: &str = "install.json";
/// What the driver keeps of the machine, in its directory.
const MACHINE_FILE: &str = "peer.json";
const VERSION: u32 = 1;

/// How often a machine that is to power off is looked at.
const OFF_LOOK: Duration = Duration::from_millis(50);

/// `install.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallRecord {
    version: u32,
    name: String,
    instance: Instance,
    created_at: String,
    cpus: u32,
    memory_mb: u64,
    disc: DiscRecord,
    disc_attached: bool,
    disks: Vec<DiskRecord>,
    /// The number of the next disk: a number is never used again.
    next_disk: u32,
    /// The helper started last: one that outlived its runtime is ended
    /// before the disk is used again.
    pid: u32,
}

/// The disc, and which file its digest was read from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscRecord {
    path: PathBuf,
    sha256: String,
    stamp: Stamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiskRecord {
    id: String,
    kind: InstallDiskKind,
    /// In the machine's directory for an empty disk, the user's own file for
    /// a removable one.
    path: PathBuf,
    readonly: bool,
}

impl InstallRecord {
    /// The user's own files it has, and whether it only reads them: the
    /// disc, in the drive or not, then the sticks.
    fn host_files(&self) -> impl Iterator<Item = (&Path, bool)> {
        std::iter::once((self.disc.path.as_path(), true)).chain(
            self.disks
                .iter()
                .filter(|disk| disk.kind == InstallDiskKind::Removable)
                .map(|disk| (disk.path.as_path(), disk.readonly)),
        )
    }
}

/// The installations something is being done to.
#[derive(Debug, Default)]
pub(super) struct Installs {
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Held from the look at which file is attached where until the record
    /// that attaches one more is written: two installations have two locks.
    attaching: Mutex<()>,
    /// Those being made into an image.
    finishing: Counts<()>,
    /// Local images that are being grown.
    growing: Counts<()>,
    /// Those that were asked for and are not there yet, with what is known
    /// of them; its progress is the count's.
    beginning: Counts<InstallBeginning>,
}

/// How far a disk or a disc has been read, by the name it is read for, and
/// what else there is to say of it.
#[derive(Debug)]
struct Counts<T>(Mutex<HashMap<String, Count<T>>>);

#[derive(Debug, Clone)]
struct Count<T> {
    done: Arc<AtomicU64>,
    total: u64,
    of: T,
}

impl<T> Default for Counts<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T: Clone> Counts<T> {
    fn all(&self) -> MutexGuard<'_, HashMap<String, Count<T>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, name: &str) -> Option<Count<T>> {
        self.all().get(name).cloned()
    }

    /// Say that `total` bytes are being read for `name`, until the mark goes.
    fn mark(&self, name: &str, total: u64, of: T) -> CountMark<'_, T> {
        let done = Arc::new(AtomicU64::new(0));
        let count = Count {
            done: Arc::clone(&done),
            total,
            of,
        };
        self.all().insert(name.to_string(), count);
        CountMark {
            counts: self,
            name: name.to_string(),
            done,
        }
    }
}

impl<T> Count<T> {
    fn progress(&self) -> InstallProgress {
        InstallProgress {
            done_bytes: self.done.load(Ordering::Relaxed),
            total_bytes: self.total,
        }
    }
}

/// Says that something is being read for `name` while it lives.
struct CountMark<'a, T: Clone> {
    counts: &'a Counts<T>,
    name: String,
    done: Arc<AtomicU64>,
}

impl<T: Clone> CountMark<'_, T> {
    fn at(&self, done: u64) {
        self.done.store(done, Ordering::Relaxed);
    }
}

impl<T: Clone> Drop for CountMark<'_, T> {
    fn drop(&mut self) {
        self.counts.all().remove(&self.name);
    }
}

impl Installs {
    fn lock_of(&self, name: &str) -> Arc<Mutex<()>> {
        Arc::clone(
            self.locks
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(name.to_string())
                .or_default(),
        )
    }

    fn attaching(&self) -> MutexGuard<'_, ()> {
        self.attaching
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Those that were asked for and are not there yet, by name.
    fn beginning(&self) -> Vec<InstallBeginning> {
        let mut beginning: Vec<InstallBeginning> = self
            .beginning
            .all()
            .values()
            .map(|count| {
                let progress = count.progress();
                InstallBeginning {
                    phase: if progress.done_bytes < progress.total_bytes {
                        InstallPhase::ReadingDisc
                    } else {
                        InstallPhase::Starting
                    },
                    progress,
                    ..count.of.clone()
                }
            })
            .collect();
        beginning.sort_by(|a, b| a.name.cmp(&b.name));
        beginning
    }
}

/// A file of the user's that is to be attached, looked at.
struct HostFile {
    path: PathBuf,
    file: File,
    stamp: Stamp,
}

impl HostFile {
    /// Whether `path` leads to this file, by whatever name.
    fn is_at(&self, path: &Path) -> bool {
        path == self.path
            || fs::metadata(path)
                .is_ok_and(|other| Stamp::from_metadata(&other).same_file(&self.stamp))
    }
}

/// A machine takes no file twice, not even to read it (design 0031 §6.3,
/// §7): the helper would not start.
fn twice_in_one_machine(file: &HostFile) -> ApiError {
    ApiError::invalid(fill(
        "`{path}` 已经挂在这个安装上，一台机器上同一个文件只能挂一次",
        &[("path", &file.path.display())],
    ))
    .with_next(tr("先去掉那一块，或复制一份"))
}

impl Supervisor {
    fn installs_root(&self) -> PathBuf {
        self.config.home.join("installs")
    }

    fn install_dir(&self, name: &str) -> PathBuf {
        self.installs_root().join(name)
    }

    /// Run `act` as the only thing being done to installation `name`.
    fn with_install_lock<T>(
        &self,
        name: &str,
        act: impl FnOnce() -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let lock = self.installs.lock_of(name);
        let _guard = match lock.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(install_busy(name)),
        };
        act()
    }

    fn load_install(&self, name: &str) -> Result<InstallRecord, ApiError> {
        match self.read_install(name) {
            Ok(Some(record)) => Ok(record),
            Ok(None) => Err(no_such_install(name)),
            Err(why) => Err(record_unreadable(name, RECORD_FILE, &why)),
        }
    }

    /// The record of an installation, `None` when there is none, or why it
    /// cannot be read.
    fn read_install(&self, name: &str) -> Result<Option<InstallRecord>, String> {
        let text = match fs::read(self.install_dir(name).join(RECORD_FILE)) {
            Ok(text) => text,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(None)
            }
            Err(error) => return Err(error.to_string()),
        };
        let record: InstallRecord =
            serde_json::from_slice(&text).map_err(|error| error.to_string())?;
        if record.version != VERSION {
            return Err(fill(
                "它的格式是第 {found} 版，这一版 Sysemble 只认第 {known} 版",
                &[("found", &record.version), ("known", &VERSION)],
            ));
        }
        Ok(Some(record))
    }

    fn save_install(&self, record: &InstallRecord) -> Result<(), ApiError> {
        write_json_atomic(&self.install_dir(&record.name).join(RECORD_FILE), record).map_err(
            |error| ApiError::internal(fill("安装的记录写不进去：{error}", &[("error", &error)])),
        )
    }

    fn install_disk(&self, name: &str) -> PathBuf {
        self.install_dir(name).join(PEER_DIR).join(DISK_NAME)
    }

    /// The driver of an installation machine: the peer targets' own, in a
    /// directory of the installation's, with no workspace to take anything
    /// from or to reach it through.
    fn install_driver(&self, record: &InstallRecord) -> PeerDriver {
        let disks = record
            .disks
            .iter()
            .map(|disk| PeerDisk {
                path: disk.path.clone(),
                kind: match disk.kind {
                    InstallDiskKind::Blank => PeerDiskKind::Data,
                    InstallDiskKind::Removable => PeerDiskKind::Removable {
                        readonly: disk.readonly,
                    },
                },
            })
            .collect();
        let key = WindowKey::install(&record.name);
        PeerDriver::new(
            &self.install_dir(&record.name),
            None,
            &key.env.clone(),
            Arc::clone(&self.peers),
            self.peer_host(),
        )
        .with_window(Arc::clone(&self.windows), key)
        // No network card. One for the time of the installation, asked for
        // and approved, goes here (design 0031 §8).
        .with_network(None)
        .with_attached(Attached {
            disc: record.disc_attached.then(|| record.disc.path.clone()),
            disks,
        })
    }

    fn install_status(&self, record: &InstallRecord) -> Result<InstallStatus, ApiError> {
        let status = match self.install_driver(record).status(&record.instance) {
            Ok(StatusReport::Present(status)) => status,
            Ok(StatusReport::Absent) => {
                return Err(record_unreadable(
                    &record.name,
                    MACHINE_FILE,
                    tr(NO_MACHINE),
                ));
            }
            Err(error) => return Err(ApiError::internal(error.message)),
        };
        let finishing = self.installs.finishing.get(&record.name);
        let state = match (&finishing, status.running) {
            (Some(_), _) => InstallState::Finishing,
            (None, true) => InstallState::Running,
            (None, false) => InstallState::Stopped,
        };
        let window = status
            .window
            .map(|window| *window)
            .ok_or_else(|| ApiError::internal("an installation without a window state"))?;
        Ok(InstallStatus {
            name: record.name.clone(),
            state,
            created_at: record.created_at.clone(),
            cpus: record.cpus,
            memory_mb: record.memory_mb,
            disk_bytes: length_of(&self.install_disk(&record.name)),
            disc: InstallDisc {
                path: record.disc.path.display().to_string(),
                file: file_name(&record.disc.path),
                bytes: record.disc.stamp.bytes,
                sha256: record.disc.sha256.clone(),
                attached: record.disc_attached,
            },
            disks: record
                .disks
                .iter()
                .map(|disk| InstallDisk {
                    id: disk.id.clone(),
                    kind: disk.kind,
                    bytes: length_of(&disk.path),
                    path: (disk.kind == InstallDiskKind::Removable)
                        .then(|| disk.path.display().to_string()),
                    readonly: disk.readonly,
                })
                .collect(),
            network: InstallNetwork::None,
            boots: status.boot,
            started_at: status.started_at,
            stopped_at: status.stopped_at,
            window,
            progress: finishing.map(|finishing| finishing.progress()),
        })
    }

    /// Refuse a name that something a person could mix it up with has.
    fn install_name_free(&self, name: &str) -> Result<(), ApiError> {
        let taken = |what: &str| {
            Err(ApiError::invalid(fill(
                "名字 `{name}` 已经有{what}在用",
                &[("name", &name), ("what", &tr(what))],
            ))
            .with_next(tr("换一个名字")))
        };
        if self.install_dir(name).symlink_metadata().is_ok() {
            return taken("一个安装");
        }
        if self.local_images.exists(name) {
            return taken("一份本机镜像");
        }
        let workspaces: Vec<String> = self.records().keys().cloned().collect();
        if workspaces.iter().any(|workspace| workspace == name)
            || self
                .pending_ups
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(name)
        {
            return taken("一台工位");
        }
        let targets = self.targets_root();
        let is_target = workspaces.iter().any(|workspace| {
            Roster::open(&targets, workspace)
                .and_then(|roster| roster.records())
                .is_ok_and(|records| records.iter().any(|(target, _)| target == name))
        });
        if is_target {
            return taken("一台被测机");
        }
        Ok(())
    }

    /// Open a disk image of the user's by its absolute path: there, a
    /// regular file that can be read, a whole number of sectors, a raw disk
    /// or a disc, and none of the runtime's own files. Links on the way are
    /// the user's own business and are followed once, here.
    fn open_host_file(&self, field: &str, path: &str) -> Result<HostFile, ApiError> {
        let refuse = |why: &str| {
            ApiError::invalid(fill(
                "{field}：`{path}` {why}",
                &[("field", &field), ("path", &path), ("why", &tr(why))],
            ))
        };
        let real = fs::canonicalize(path).map_err(|_| refuse("不在，或者到不了"))?;
        let home = fs::canonicalize(&self.config.home).unwrap_or_else(|_| self.config.home.clone());
        if real.starts_with(&home) {
            return Err(refuse("在运行时自己的目录里").with_next(tr("用别处的文件")));
        }
        // Before it is opened: opening a pipe would wait for its other end.
        if !fs::metadata(&real).is_ok_and(|metadata| metadata.is_file()) {
            return Err(refuse("不是普通文件"));
        }
        let file = File::open(&real).map_err(|_| refuse("读不了"))?;
        let stamp = Stamp::of(&file).map_err(|_| refuse("读不了"))?;
        let image = OpenedImage::checked(file, path).map_err(|refusal| {
            ApiError::invalid(refusal.0.replacen("image:", &format!("{field}:"), 1))
        })?;
        let file = image
            .file()
            .try_clone()
            .map_err(|error| ApiError::internal(error.to_string()))?;
        Ok(HostFile {
            path: real,
            file,
            stamp,
        })
    }

    /// Refuse to attach a file to `installation` that one of the others has,
    /// when one of the two could write to it.
    fn not_shared(
        &self,
        installation: &str,
        wanted: &HostFile,
        readonly: bool,
    ) -> Result<(), ApiError> {
        for record in self.install_records() {
            if record.name == installation {
                continue;
            }
            for (path, other_readonly) in record.host_files() {
                if wanted.is_at(path) && !(readonly && other_readonly) {
                    return Err(ApiError::invalid(fill(
                        "`{path}` 已经挂在安装 `{name}` 上，同一个文件不能一边写一边在别处用",
                        &[("path", &wanted.path.display()), ("name", &record.name)],
                    ))
                    .with_next(tr("两处都只读，或先从那边去掉，或复制一份")));
                }
            }
        }
        Ok(())
    }

    /// Every installation whose record can be read, by name.
    fn install_records(&self) -> Vec<InstallRecord> {
        self.every_install().0
    }

    /// Every installation there is a record of, by name: those that can be
    /// read, and what is wrong with the others.
    fn every_install(&self) -> (Vec<InstallRecord>, Vec<InstallUnreadable>) {
        let (mut records, mut unreadable) = (Vec::new(), Vec::new());
        for entry in fs::read_dir(self.installs_root())
            .into_iter()
            .flatten()
            .flatten()
        {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            match self.read_install(&name) {
                Ok(Some(record)) => records.push(record),
                Ok(None) => {}
                Err(why) => unreadable.push(InstallUnreadable {
                    file: entry.path().join(RECORD_FILE).display().to_string(),
                    name,
                    why,
                }),
            }
        }
        records.sort_by(|a, b| a.name.cmp(&b.name));
        unreadable.sort_by(|a, b| a.name.cmp(&b.name));
        (records, unreadable)
    }

    fn room_for_disk(&self, bytes: u64) -> Result<(), ApiError> {
        disks::room_for(&self.config.home, bytes, self.config.disk_free_bytes).map_err(|short| {
            ApiError::invalid(fill(
                "宿主的盘放不下：连同要留的 1 GB 一共要 {needed}，空闲 {free}",
                &[("needed", &said(short.needed)), ("free", &said(short.free))],
            ))
            .with_next(tr("把盘建小一些，或先腾出地方"))
        })
    }

    fn gb(&self, size: u64) -> u64 {
        size.saturating_mul(self.config.disk_gb)
    }

    // ---- The methods.

    /// `install.start`.
    pub fn install_start(&self, params: &InstallStartParams) -> Result<InstallStatus, ApiError> {
        self.install_can_be_seen()?;
        let name = params.name.as_str();
        self.with_install_lock(name, || {
            self.install_name_free(name)?;
            let iso = self.open_host_file("iso", &params.iso)?;
            self.not_shared(name, &iso, true)?;
            let bytes = self.gb(params.disk_gb);
            self.room_for_disk(bytes)?;
            let memory_mb = params.memory_mb.unwrap_or(INSTALL_MEMORY_MB_DEFAULT);
            let cpus = params.cpus.unwrap_or(INSTALL_CPUS_DEFAULT);
            let _room = self.install_room(&WindowKey::install(name).env, memory_mb)?;
            // Listed from here on, though there is nothing on the disk: until
            // the machine runs, or could not be started.
            let created_at = crate::oplog::now_timestamp();
            let mark = self.installs.beginning.mark(
                name,
                iso.stamp.bytes,
                InstallBeginning {
                    name: name.to_string(),
                    phase: InstallPhase::ReadingDisc,
                    since: created_at.clone(),
                    cpus,
                    memory_mb,
                    disk_bytes: bytes,
                    disc: InstallBeginningDisc {
                        path: iso.path.display().to_string(),
                        file: file_name(&iso.path),
                        bytes: iso.stamp.bytes,
                    },
                    progress: InstallProgress {
                        done_bytes: 0,
                        total_bytes: iso.stamp.bytes,
                    },
                },
            );
            // Read through last: it is what takes time.
            let sha256 = digest_of(&iso, &mut |done| mark.at(done))?;
            // It may have been attached somewhere meanwhile.
            let attaching = self.installs.attaching();
            self.not_shared(name, &iso, true)?;
            let mut record = InstallRecord {
                version: VERSION,
                name: name.to_string(),
                instance: Instance::generate(),
                created_at,
                cpus,
                memory_mb,
                disc: DiscRecord {
                    path: iso.path,
                    sha256,
                    stamp: iso.stamp,
                },
                disc_attached: true,
                disks: Vec::new(),
                next_disk: 1,
                pid: 0,
            };
            let dir = self.install_dir(name);
            let made = (|| {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(dir.join(PEER_DIR))
                    .and_then(|()| disks::create_blank(&self.install_disk(name), bytes))
                    .map_err(|error| {
                        ApiError::internal(fill("新盘建不了：{error}", &[("error", &error)]))
                    })?;
                self.save_install(&record)?;
                drop(attaching);
                let report = self
                    .install_driver(&record)
                    .start_on_disk(&record.instance, record.cpus, record.memory_mb)
                    .map_err(not_started)?;
                record.pid = report.pid;
                self.save_install(&record)?;
                self.install_status(&record)
            })();
            if made.is_err() {
                // One that did not start leaves nothing.
                let _ = self
                    .install_driver(&record)
                    .down(&record.instance, false, StopReason::Cut);
                let _ = fs::remove_dir_all(&dir);
            }
            made
        })
    }

    /// `install.list`.
    pub fn install_list(&self, params: &InstallListParams) -> Result<InstallListResult, ApiError> {
        // Looked at first: one that gets there meanwhile is in the first look
        // or the second, and never missing.
        let mut beginning = self.installs.beginning();
        if let Some(name) = &params.name {
            beginning.retain(|one| one.name == *name);
        }
        let begins = |name: &str| beginning.iter().any(|one| one.name == name);
        let (records, mut unreadable) = match &params.name {
            Some(name) if begins(name) => Default::default(),
            Some(name) => (vec![self.load_install(name)?], Vec::new()),
            None => self.every_install(),
        };
        unreadable.retain(|one| !begins(&one.name));
        let mut installs = Vec::new();
        for record in records.iter().filter(|record| !begins(&record.name)) {
            match self.install_status(record) {
                Ok(status) => installs.push(status),
                Err(error) if params.name.is_some() => return Err(error),
                // One that went away between the two looks is not listed;
                // of one that is still there something cannot be read.
                Err(_) => match self.read_install(&record.name) {
                    Ok(Some(still)) if still.instance == record.instance => {
                        unreadable.push(InstallUnreadable {
                            name: record.name.clone(),
                            file: self
                                .install_dir(&record.name)
                                .join(PEER_DIR)
                                .join(MACHINE_FILE)
                                .display()
                                .to_string(),
                            why: tr(NO_MACHINE).to_string(),
                        });
                    }
                    _ => {}
                },
            }
        }
        unreadable.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(InstallListResult {
            installs,
            beginning,
            unreadable,
        })
    }

    /// `install.window`.
    pub fn install_window(
        &self,
        params: &InstallWindowParams,
        lang: Lang,
    ) -> Result<InstallWindowResult, ApiError> {
        self.with_install_lock(&params.name, || {
            let record = self.load_install(&params.name)?;
            if !self.install_driver(&record).is_running(&record.instance) {
                return Err(
                    ApiError::new(ErrorCode::SysembleTargetExited, tr("安装机停着"))
                        .with_next(tr("先再起安装机，再打开窗口")),
                );
            }
            self.window_of_install(params, lang)
        })
    }

    /// Write a `window` command to an installation's helper.
    pub(super) fn send_install_window(
        &self,
        name: &str,
        id: u64,
        action: WindowAction<'_>,
        cause: WindowCause,
    ) -> Result<WindowWaiter, WindowGone> {
        let record = self.load_install(name).map_err(|_| WindowGone)?;
        self.install_driver(&record)
            .send_window(&record.instance, id, action, cause)
    }

    /// `install.stop`.
    pub fn install_stop(&self, params: &InstallStopParams) -> Result<InstallStatus, ApiError> {
        self.with_install_lock(&params.name, || {
            let record = self.load_install(&params.name)?;
            if params.force {
                self.cut_install(&record)?;
            } else {
                self.power_off_install(&record)?;
            }
            self.install_status(&record)
        })
    }

    /// Cut the power, keeping the disks.
    fn cut_install(&self, record: &InstallRecord) -> Result<(), ApiError> {
        let driver = self.install_driver(record);
        if !driver.is_running(&record.instance) {
            return Ok(());
        }
        let key = WindowKey::install(&record.name);
        // The window goes with the machine, closed or not.
        let _ = self.close_windows_of(
            std::slice::from_ref(&key),
            CloseReason::Stop,
            Duration::ZERO,
        );
        driver
            .down(&record.instance, true, StopReason::Down)
            .map_err(|error| ApiError::internal(error.message))?;
        self.windows.reset(&key);
        Ok(())
    }

    /// Press the power button and wait for the machine to end. It is never
    /// cut instead: a system that has just been installed may still have
    /// something to write.
    fn power_off_install(&self, record: &InstallRecord) -> Result<(), ApiError> {
        let driver = self.install_driver(record);
        if !driver.is_running(&record.instance) {
            return Ok(());
        }
        if let Err(error) = driver.press_power(&record.instance) {
            // Gone while it was asked: that is what was wanted.
            if driver.is_running(&record.instance) {
                return Err(match error.kind {
                    // Nobody in its window can shut it down either.
                    DriverErrorKind::Invalid => ApiError::new(
                        ErrorCode::SysembleBusy,
                        tr("安装机暂停着，按电源键没有用；它还是原来那样"),
                    )
                    .with_next(tr("明确要求断电（没落盘的数据会丢）")),
                    _ => ApiError::internal(fill(
                        "电源键没有按成，安装机还在运行：{error}",
                        &[("error", &error.message)],
                    ))
                    .with_next(tr(POWER_NEXT)),
                });
            }
        }
        let until = Instant::now() + self.config.install_off_wait;
        while driver.is_running(&record.instance) {
            if Instant::now() >= until {
                return Err(ApiError::new(
                    ErrorCode::SysembleBusy,
                    fill(
                        "按了电源键，安装机 {seconds} 秒内没有关机；它还在运行",
                        &[("seconds", &self.config.install_off_wait.as_secs())],
                    ),
                )
                .with_next(tr(POWER_NEXT)));
            }
            std::thread::sleep(OFF_LOOK);
        }
        Ok(())
    }

    /// The record of a stopped installation, for a method that needs it so.
    fn stopped_install(&self, name: &str) -> Result<InstallRecord, ApiError> {
        let record = self.load_install(name)?;
        if self.install_driver(&record).is_running(&record.instance) {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                tr("安装机在运行，这件事要它停着才能做"),
            )
            .with_next(tr("先停下安装机")));
        }
        Ok(record)
    }

    /// `install.resume`.
    pub fn install_resume(&self, params: &InstallResumeParams) -> Result<InstallStatus, ApiError> {
        self.install_can_be_seen()?;
        self.with_install_lock(&params.name, || {
            let mut record = self.stopped_install(&params.name)?;
            // What each path leads to by now: the user may have put another
            // file in the place of one.
            let mut files: Vec<HostFile> = Vec::new();
            if params.disc {
                let (disc, file) = self.disc_again(&record.disc)?;
                record.disc = disc;
                files.push(file);
            }
            record.disc_attached = params.disc;
            for disk in &record.disks {
                if disk.kind == InstallDiskKind::Removable {
                    let file = self
                        .open_host_file("image", &disk.path.display().to_string())
                        .map_err(|error| error.with_next(tr("把文件放回去，或先去掉这块盘")))?;
                    if files.iter().any(|other| other.is_at(&file.path)) {
                        return Err(twice_in_one_machine(&file));
                    }
                    self.not_shared(&record.name, &file, disk.readonly)?;
                    files.push(file);
                }
            }
            let _room =
                self.install_room(&WindowKey::install(&record.name).env, record.memory_mb)?;
            let report = self
                .install_driver(&record)
                .resume(&record.instance)
                .map_err(not_started)?;
            record.pid = report.pid;
            self.save_install(&record)?;
            self.install_status(&record)
        })
    }

    /// Installing is done in the machine's window, so where there is none no
    /// installation machine starts. Asked before anything is looked at.
    fn install_can_be_seen(&self) -> Result<(), ApiError> {
        if self.config.install_window {
            return Ok(());
        }
        if self.config.window_program.is_some() {
            return match self.config.graphical_session {
                true => Ok(()),
                false => Err(no_graphical_session()),
            };
        }
        Err(ApiError::new(
            ErrorCode::SysembleHostUnsupported,
            tr("Linux 宿主上的机器还没有原生窗口，装系统时看不到画面，所以还不能从安装盘装"),
        )
        .with_next(tr("用发行版现成的裸盘镜像（cloud image）起平级被测机")))
    }

    /// The disc as it is now: the file it was, or one with the same bytes.
    fn disc_again(&self, before: &DiscRecord) -> Result<(DiscRecord, HostFile), ApiError> {
        let eject = "不带安装盘起，或放弃这次安装重来";
        let now = self
            .open_host_file("iso", &before.path.display().to_string())
            .map_err(|error| error.with_next(tr(eject)))?;
        // A change of the last field alone is a new name or new permissions.
        let unchanged = Stamp {
            ctime_ns: before.stamp.ctime_ns,
            ..now.stamp.clone()
        } == before.stamp;
        if !unchanged && digest_of(&now, &mut |_| {})? != before.sha256 {
            return Err(ApiError::invalid(fill(
                "安装盘 `{file}` 的内容和开始安装时不一样了",
                &[("file", &file_name(&before.path))],
            ))
            .with_next(tr(eject)));
        }
        let disc = DiscRecord {
            path: now.path.clone(),
            sha256: before.sha256.clone(),
            stamp: now.stamp.clone(),
        };
        Ok((disc, now))
    }

    /// `install.attach`.
    pub fn install_attach(&self, params: &InstallAttachParams) -> Result<InstallStatus, ApiError> {
        self.with_install_lock(&params.name, || {
            let mut record = self.stopped_install(&params.name)?;
            if record.disks.len() >= EXTRA_DISKS_MAX {
                return Err(ApiError::invalid(fill(
                    "一台安装机除主盘外最多 {max} 块盘",
                    &[("max", &EXTRA_DISKS_MAX)],
                ))
                .with_next(tr("先去掉一块")));
            }
            let id = format!("d{}", record.next_disk);
            let _attaching = self.installs.attaching();
            let (disk, made) = match (&params.image, params.size_gb) {
                (Some(image), _) => {
                    let readonly = params.readonly.unwrap_or(true);
                    let file = self.open_host_file("image", image)?;
                    if record.host_files().any(|(path, _)| file.is_at(path)) {
                        return Err(twice_in_one_machine(&file));
                    }
                    self.not_shared(&record.name, &file, readonly)?;
                    if !readonly && fs::OpenOptions::new().write(true).open(&file.path).is_err() {
                        return Err(
                            ApiError::invalid(fill("`{path}` 不能写", &[("path", image)]))
                                .with_next(tr("改成只读挂上")),
                        );
                    }
                    let disk = DiskRecord {
                        id,
                        kind: InstallDiskKind::Removable,
                        path: file.path,
                        readonly,
                    };
                    (disk, None)
                }
                (None, size) => {
                    let bytes = self.gb(size.unwrap_or(1));
                    self.room_for_disk(bytes)?;
                    let path = self
                        .install_dir(&record.name)
                        .join(PEER_DIR)
                        .join(format!("blank-{id}.img"));
                    disks::create_blank(&path, bytes).map_err(|error| {
                        ApiError::internal(fill("新盘建不了：{error}", &[("error", &error)]))
                    })?;
                    let disk = DiskRecord {
                        id,
                        kind: InstallDiskKind::Blank,
                        path: path.clone(),
                        readonly: false,
                    };
                    (disk, Some(path))
                }
            };
            record.disks.push(disk);
            record.next_disk += 1;
            if let Err(error) = self.save_install(&record) {
                if let Some(made) = made {
                    let _ = fs::remove_file(made);
                }
                return Err(error);
            }
            self.install_status(&record)
        })
    }

    /// `install.detach`.
    pub fn install_detach(&self, params: &InstallDetachParams) -> Result<InstallStatus, ApiError> {
        self.with_install_lock(&params.name, || {
            let mut record = self.stopped_install(&params.name)?;
            let at = record
                .disks
                .iter()
                .position(|disk| disk.id == params.disk)
                .ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::SysembleNotFound,
                        fill(
                            "安装 `{name}` 没有编号是 `{disk}` 的盘",
                            &[("name", &params.name), ("disk", &params.disk)],
                        ),
                    )
                })?;
            let disk = record.disks.remove(at);
            // Out of the record first: a file nobody names is only clutter.
            self.save_install(&record)?;
            if disk.kind == InstallDiskKind::Blank {
                fs::remove_file(&disk.path).map_err(|error| {
                    ApiError::internal(fill("盘删不掉：{error}", &[("error", &error)]))
                })?;
            }
            self.install_status(&record)
        })
    }

    /// `install.grow`.
    pub fn install_grow(&self, params: &InstallGrowParams) -> Result<InstallStatus, ApiError> {
        self.with_install_lock(&params.name, || {
            let record = self.stopped_install(&params.name)?;
            let disk = self.install_disk(&record.name);
            let bytes = self.larger(length_of(&disk), params.disk_gb, INSTALL_AGAIN)?;
            disks::set_length(&disk, bytes).map_err(not_grown)?;
            self.install_status(&record)
        })
    }

    /// The new length of a disk of `before` bytes, when that is larger and
    /// what is added fits.
    /// `smaller`: the way to a smaller one.
    fn larger(&self, before: u64, disk_gb: u64, smaller: &str) -> Result<u64, ApiError> {
        let after = self.gb(disk_gb);
        if after <= before {
            return Err(ApiError::invalid(fill(
                "盘现在是 {before}，新的大小是 {after}；只能变大",
                &[("before", &said(before)), ("after", &said(after))],
            ))
            .with_next(tr(smaller)));
        }
        self.room_for_disk(after - before)?;
        Ok(after)
    }

    /// `install.finish`.
    pub fn install_finish(&self, params: &InstallNameParams) -> Result<LocalImage, ApiError> {
        let name = params.name.as_str();
        self.with_install_lock(name, || {
            let record = self.load_install(name)?;
            if record
                .disks
                .iter()
                .any(|disk| disk.kind == InstallDiskKind::Blank)
            {
                return Err(ApiError::invalid(tr("镜像只有主盘，而安装机上还挂着空盘"))
                    .with_next(tr("先把空盘去掉；上面的内容会一起删掉")));
            }
            if self.local_images.exists(name) {
                return Err(ApiError::invalid(fill(
                    "已经有一份叫 `{name}` 的本机镜像",
                    &[("name", &name)],
                ))
                .with_next(tr("先删掉那一份")));
            }
            self.power_off_install(&record)?;
            let disk = self.install_disk(name);
            let failed = |error: io::Error| {
                ApiError::internal(fill("镜像没有做成：{error}", &[("error", &error)]))
                    .with_next(tr("安装还在，看过原因之后可以再完成一次"))
            };
            let file = File::open(&disk).map_err(failed)?;
            let metadata = file.metadata().map_err(failed)?;
            if metadata.blocks() == 0 {
                return Err(ApiError::invalid(tr("盘上还什么都没有写过，像是没有装"))
                    .with_next(tr("再起安装机把系统装完，或放弃这次安装")));
            }
            // On the disk before it is read through: the digest is to be true
            // of what a power cut of the host leaves, too.
            file.sync_all().map_err(failed)?;
            let mark = self.installs.finishing.mark(name, metadata.len(), ());
            let sha256 = disks::sha256_of(&file, &mut |done| mark.at(done)).map_err(failed)?;
            let dir = self.install_dir(name);
            let efi = read_efi(&dir.join(PEER_DIR).join(EFI_FILE)).map_err(failed)?;
            let image = NewImage {
                name: name.to_string(),
                install: record.instance.to_string(),
                bytes: metadata.len(),
                sha256,
                iso: LocalImageIso {
                    file: file_name(&record.disc.path),
                    sha256: record.disc.sha256.clone(),
                },
                cpus: record.cpus,
                memory_mb: record.memory_mb,
            };
            let manifest = self.local_images.file(image, &disk, &efi).map_err(failed)?;
            // The image is there; what is left of the installation is
            // cleared at the next start if it cannot be now.
            let _ = fs::remove_dir_all(&dir);
            Ok(manifest.shown())
        })
    }

    /// `install.abandon`.
    pub fn install_abandon(
        &self,
        params: &InstallNameParams,
    ) -> Result<InstallRemovedResult, ApiError> {
        let name = params.name.as_str();
        self.with_install_lock(name, || {
            match self.load_install(name) {
                Ok(record) => self.cut_install(&record)?,
                Err(error) if error.code == ErrorCode::SysembleNotFound => return Err(error),
                // A record that cannot be read is no reason to keep it. Its
                // machine is known by its label all the same.
                Err(_) => {
                    let key = WindowKey::install(name);
                    self.peers.stop_labelled(&key.env);
                    self.windows.reset(&key);
                }
            }
            // The record first: what is left without one, should this be
            // interrupted, is cleared when the runtime starts.
            let dir = self.install_dir(name);
            fs::remove_file(dir.join(RECORD_FILE))
                .and_then(|()| fs::remove_dir_all(&dir))
                .map_err(|error| {
                    ApiError::internal(fill("安装删不掉：{error}", &[("error", &error)]))
                })?;
            Ok(InstallRemovedResult {
                name: name.to_string(),
                removed: true,
            })
        })
    }

    /// `image.list`.
    pub fn image_list(&self) -> ImageListResult {
        ImageListResult {
            images: self
                .local_images
                .list()
                .iter()
                .map(|manifest| LocalImage {
                    progress: self
                        .installs
                        .growing
                        .get(&manifest.name)
                        .map(|count| count.progress()),
                    ..manifest.shown()
                })
                .collect(),
        }
    }

    /// `image.rm`.
    pub fn image_rm(&self, params: &InstallNameParams) -> Result<InstallRemovedResult, ApiError> {
        let name = params.name.as_str();
        self.with_install_lock(name, || {
            if !self.local_images.exists(name) {
                return Err(no_such_image(name));
            }
            self.local_images.remove(name).map_err(|error| {
                ApiError::internal(fill("镜像删不掉：{error}", &[("error", &error)]))
            })?;
            Ok(InstallRemovedResult {
                name: name.to_string(),
                removed: true,
            })
        })
    }

    /// `image.grow`.
    pub fn image_grow(&self, params: &ImageGrowParams) -> Result<LocalImage, ApiError> {
        let name = params.name.as_str();
        self.with_install_lock(name, || {
            let before = self
                .local_images
                .manifest(name)
                .ok_or_else(|| no_such_image(name))?;
            let bytes = self.larger(before.bytes, params.disk_gb, INSTALL_AGAIN)?;
            let mark = self.installs.growing.mark(name, before.bytes + bytes, ());
            self.local_images
                .grow(name, bytes, &mut |done| mark.at(done))
                .map(|manifest| manifest.shown())
                .map_err(not_grown)
        })
    }

    /// `env.grow`: the main disk of a stopped workspace. Its checkpoints are
    /// whole clones with lengths of their own, so none is touched, and going
    /// back to one brings its length back with it (design 0031 §6.4).
    pub fn env_grow(&self, params: &EnvGrowParams) -> Result<EnvGrowResult, ApiError> {
        let name = self.resolve_existing(Some(&params.env), "")?;
        self.refuse_archived(&name)?;
        let _reservation = self.try_exclusive(&name, "env.grow")?;
        if self
            .record(&name)
            .is_none_or(|record| record.is_active() || record.helper.is_some())
        {
            return Err(
                ApiError::new(ErrorCode::SysembleBusy, tr("工位没有停下，盘不能扩容"))
                    .with_next(tr("先停下工位")),
            );
        }
        // Its kept memory goes with the disk as it is.
        self.refuse_while_suspended(&name)?;
        let disk = self.paths(&name).helper_disk();
        if !disk.is_file() {
            return Err(
                ApiError::invalid(tr("这台工位还没有盘")).with_next(tr("先启动一次工位，再停下它"))
            );
        }
        let before = length_of(&disk);
        let after = self.larger(before, params.disk_gb, "给一个更大的数；工位的盘不能变小")?;
        disks::set_length(&disk, after).map_err(not_grown)?;
        Ok(EnvGrowResult {
            env: name,
            disk_bytes_before: before,
            disk_bytes: after,
            note: tr("工位起来之后，在里面运行 `sudo resize2fs /dev/vda`，文件系统才会用上多出来的部分。恢复到扩容之前的检查点，盘也回到那时的大小。")
                .to_string(),
        })
    }

    // ---- When the runtime starts.

    /// Finish or clear what an earlier run left half done. Nothing runs yet.
    pub(super) fn sweep_installs(&self) {
        self.local_images.sweep();
        for entry in fs::read_dir(self.installs_root())
            .into_iter()
            .flatten()
            .flatten()
        {
            let dir = entry.path();
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let gone = if dir.join(RECORD_FILE).symlink_metadata().is_err() {
                // Stopped before its record was written: never started.
                true
            } else {
                // Made into an image, and stopped before it was cleared.
                self.load_install(&name).is_ok_and(|record| {
                    !self.install_disk(&name).exists()
                        && self
                            .local_images
                            .manifest(&name)
                            .is_some_and(|image| image.install == record.instance.as_str())
                })
            };
            if gone {
                let _ = fs::remove_dir_all(&dir);
            } else if let Ok(record) = self.load_install(&name) {
                self.clear_unnamed_disks(&record);
            }
        }
    }

    /// Remove the empty disks no record names: made for an `install.attach`
    /// that was interrupted, or taken out by an `install.detach` that was.
    /// The next one would find its place taken.
    fn clear_unnamed_disks(&self, record: &InstallRecord) {
        let peer = self.install_dir(&record.name).join(PEER_DIR);
        for entry in fs::read_dir(peer).into_iter().flatten().flatten() {
            let blank = entry.file_name().to_string_lossy().starts_with("blank-");
            let named = record
                .disks
                .iter()
                .any(|disk| disk.path.file_name() == Some(&entry.file_name()));
            if blank && !named {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// End the helpers of installations that outlived the runtime that
    /// started them (it was killed): two machines on one disk would ruin it.
    /// A process is one of them only if its command line names the
    /// installation's own directory. The record has the number of one that
    /// had started; the helper itself writes it down before that.
    pub(super) fn stop_leftover_installs(&self) {
        for entry in fs::read_dir(self.installs_root())
            .into_iter()
            .flatten()
            .flatten()
        {
            let dir = entry.path().join(PEER_DIR);
            let recorded = read_typed::<LastHelper>(&entry.path().join(RECORD_FILE));
            let written = read_typed::<LastHelper>(&dir.join("state.json"));
            for helper in [recorded, written].into_iter().flatten().flatten() {
                stop_leftover(helper.pid, &dir);
            }
        }
    }
}

/// The one field of `install.json` and of a helper's `state.json` that says
/// which process it is about.
#[derive(Deserialize)]
struct LastHelper {
    pid: i32,
}

fn stop_leftover(pid: i32, dir: &Path) {
    let ours = pid > 0
        && sysemble_env::alive(pid)
        && sysemble_env::command_line(pid)
            .is_some_and(|line| line.contains(&*dir.to_string_lossy()));
    if !ours {
        return;
    }
    let _ = sysemble_env::terminate(pid);
    if !sysemble_env::wait_gone(pid, Duration::from_secs(12)) {
        let _ = sysemble_env::force_stop(pid);
        let _ = sysemble_env::wait_gone(pid, Duration::from_secs(2));
    }
}

/// The way out for a disk that is to be smaller than it is.
const INSTALL_AGAIN: &str = "给一个更大的数；要小的盘只能重新装";

/// A size as a person says it: in GB of 2 to the 30th, with one decimal where
/// it is not a whole number of them, in MB below one.
fn said(bytes: u64) -> String {
    match bytes {
        _ if bytes < disks::GB => format!("{} MB", bytes >> 20),
        _ if bytes.is_multiple_of(disks::GB) => format!("{} GB", bytes / disks::GB),
        _ => format!("{:.1} GB", bytes as f64 / disks::GB as f64),
    }
}

/// The way out when a machine does not power off.
const POWER_NEXT: &str = "在窗口里把系统关掉，或者明确要求断电（没落盘的数据会丢）";

fn digest_of(file: &HostFile, progress: &mut dyn FnMut(u64)) -> Result<String, ApiError> {
    disks::sha256_of(&file.file, progress).map_err(|error| {
        ApiError::invalid(fill(
            "`{path}` 读不完：{error}",
            &[("path", &file.path.display()), ("error", &error)],
        ))
    })
}

fn length_of(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |metadata| metadata.len())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A local image a definition names that cannot be used. The words are the
/// store's own, as for any other image.
pub(super) fn unusable(why: Unusable) -> ApiError {
    match why {
        Unusable::Missing(message) => ApiError::new(ErrorCode::SysembleNotFound, message),
        Unusable::Damaged(message) => ApiError::invalid(message),
    }
}

fn install_busy(name: &str) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleBusy,
        fill("`{name}` 上另一个动作还没有做完", &[("name", &name)]),
    )
    .with_next(tr("等它做完再试"))
}

fn no_such_install(name: &str) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleNotFound,
        fill("没有叫 `{name}` 的安装", &[("name", &name)]),
    )
    .with_next(tr("先看有哪些安装"))
}

fn no_such_image(name: &str) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleNotFound,
        fill("没有叫 `{name}` 的本机镜像", &[("name", &name)]),
    )
    .with_next(tr("先看有哪些本机镜像"))
}

/// Why nothing can be said of a machine whose own record is missing, damaged
/// or another machine's.
const NO_MACHINE: &str = "文件不在、读不了，或者说的是另一台机器";

fn record_unreadable(name: &str, file: &str, why: &str) -> ApiError {
    ApiError::internal(fill(
        "安装 `{name}` 的记录 {file} 读不了：{why}",
        &[("name", &name), ("file", &file), ("why", &why)],
    ))
    .with_next(tr("放弃这次安装会把它清掉"))
}

fn not_grown(error: io::Error) -> ApiError {
    ApiError::internal(fill("扩容没有做成：{error}", &[("error", &error)]))
        .with_next(tr("盘上的内容没有变；看过原因之后再试"))
}

/// The machine did not start: what the helper itself said.
fn not_started(error: DriverError) -> ApiError {
    let mut message = fill("安装机没有起来：{error}", &[("error", &error.message)]);
    if !error.stderr_tail.is_empty() {
        message.push('\n');
        message.push_str(&error.stderr_tail.join("\n"));
    }
    match error.kind {
        DriverErrorKind::Running => ApiError::new(ErrorCode::SysembleBusy, message),
        _ => ApiError::internal(message),
    }
    .with_next(tr("看辅助进程说的原因，改了再试"))
}

/// Whether `size` GB is a size a main disk can have; the parameters are held
/// to it before anything here is reached.
const _: () =
    assert!(INSTALL_DISK_GB_MAX * disks::GB == crate::target::peer::clone::IMAGE_MAX_BYTES);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_said_as_a_person_says_them() {
        for (bytes, words) in [
            (0, "0 MB"),
            (5 << 20, "5 MB"),
            (disks::GB, "1 GB"),
            (20 * disks::GB, "20 GB"),
            (disks::GB * 3 / 2, "1.5 GB"),
        ] {
            assert_eq!(said(bytes), words);
        }
    }
}
