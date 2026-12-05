//! What the host keeps about a target (design 0008 §5.3): `targets/<name>/`.
//!
//! ```text
//! target.yaml          the definition as the user gave it
//! target.json          the host's record
//! serial/boot-<k>.raw  serial bytes fetched so far, appended
//! frames/              the latest distinct frames (kept by the screen code)
//! ```
//!
//! Whether a target exists, and which one it is, is decided by this record:
//! no `target.json`, no target. Whether it is running is asked of the driver
//! every time; `state` here is only what was seen last.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sysemble_api::{
    AccessChannel, Arch, DisplayMode, StageReached, TargetState, DEFAULT_BOOT_TIMEOUT_S,
};

use super::driver::ExitBy;
use super::launch::Instance;
use crate::stages::Families;
use crate::supervisor::{write_bytes_atomic, write_json_atomic};

/// The only version of the record there is.
pub const RECORD_VERSION: u32 = 1;

/// Most serial bytes kept per boot. Past this nothing more is appended and
/// the record says so.
pub const SERIAL_KEEP_MAX: u64 = 64 * 1024 * 1024;

/// How far the serial log of one boot has been fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SerialCursor {
    /// The boot the fetched bytes belong to.
    pub boot: u32,
    /// How many bytes of that boot's log the driver has handed over.
    pub fetched: u64,
    /// Bytes beyond [`SERIAL_KEEP_MAX`] were not kept.
    #[serde(default)]
    pub truncated: bool,
    /// How far the kept bytes have been tried against the boot-stage rules:
    /// the offset behind the last line break that was passed (design 0010
    /// §4). What lies behind it is tried again next time.
    #[serde(default)]
    pub scanned: u64,
}

/// The last frame that was taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameMark {
    pub digest: String,
    pub width: u32,
    pub height: u32,
    pub taken_at: String,
    pub mode: DisplayMode,
}

/// Who ended the emulator, as the record keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndedBy {
    Itself,
    Down,
    Cut,
    Unknown,
}

impl From<ExitBy> for EndedBy {
    fn from(by: ExitBy) -> Self {
        match by {
            ExitBy::Itself => EndedBy::Itself,
            ExitBy::Down => EndedBy::Down,
            ExitBy::Cut => EndedBy::Cut,
            ExitBy::Unknown => EndedBy::Unknown,
        }
    }
}

/// `target.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetRecord {
    pub version: u32,
    pub instance: Instance,
    /// SHA-256 of `target.yaml` as it was given.
    pub definition_sha256: String,
    pub arch: Arch,
    pub memory_mb: u64,
    pub display: bool,
    pub access: Option<AccessChannel>,
    /// The boot the host knows of.
    pub boot: u32,
    pub started_at: String,
    /// What the driver said last time it was asked.
    pub state: TargetState,
    pub exit_code: Option<i32>,
    /// Who ended the emulator, when it has ended and somebody recorded it.
    /// Absent in records written before this was kept.
    #[serde(default)]
    pub ended_by: Option<EndedBy>,
    pub stopped_at: Option<String>,
    #[serde(default)]
    pub serial: SerialCursor,
    /// Stages reached in this boot, in the order they were reached.
    #[serde(default)]
    pub stages: Vec<StageReached>,
    /// The bootloader and init system this boot was found to have.
    #[serde(default)]
    pub families: Families,
    /// The definition's limit for a whole boot, in seconds: how long a wait
    /// for a stage goes on when the caller names no limit.
    #[serde(default = "default_boot_timeout_s")]
    pub boot_timeout_s: u64,
    #[serde(default)]
    pub last_frame: Option<FrameMark>,
    /// Whose target this is: one an agent made (or has since put work
    /// into), or one a self-test left behind. A record written before this
    /// was kept is an agent's.
    #[serde(default)]
    pub made_by: MadeBy,
    /// The emulator this target was started in, as the driver reported it.
    /// Absent in records written before this was kept.
    #[serde(default)]
    pub emulator: Option<EmulatorSeen>,
}

/// What the driver said of the emulator it started (design 0008 §4). Kept
/// because a verdict's evidence names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmulatorSeen {
    pub version: String,
    pub machine: String,
    pub accel: String,
}

/// Who a target belongs to (design 0013 §1.3). The next self-test replaces
/// a target a self-test left; it does not touch an agent's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MadeBy {
    #[default]
    Agent,
    Check,
}

fn default_boot_timeout_s() -> u64 {
    DEFAULT_BOOT_TIMEOUT_S
}

impl TargetRecord {
    /// A new boot begins: nothing that was learnt of the one before holds.
    /// The caller forgets the frames and the serial log kept on the host.
    pub fn begin_boot(&mut self, boot: u32) {
        self.boot = boot;
        self.stages.clear();
        self.families = Families::default();
        self.last_frame = None;
        self.serial = SerialCursor {
            boot,
            ..SerialCursor::default()
        };
    }
}

/// The directory of one target on the host.
#[derive(Debug, Clone)]
pub struct TargetStore {
    dir: PathBuf,
    /// How many frames are kept (the most recent ones).
    keep_frames: usize,
}

fn invalid_data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

impl TargetStore {
    /// `targets_root` is `<home>/targets`; `name` the workspace's name, which
    /// is also the target's (one workspace, one target).
    pub fn new(targets_root: &Path, name: &str) -> Self {
        Self {
            dir: targets_root.join(name),
            keep_frames: crate::target::frames::KEEP_DEFAULT,
        }
    }

    /// The same store, keeping up to `frames` frames instead of the few a
    /// target tried by hand needs: a sealed verdict keeps what it saw
    /// (design 0014 §3).
    pub fn keeping_frames(mut self, frames: usize) -> Self {
        self.keep_frames = frames.max(1);
        self
    }

    /// How many frames this store keeps.
    pub fn frames_kept(&self) -> usize {
        self.keep_frames
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn record_path(&self) -> PathBuf {
        self.dir.join("target.json")
    }

    fn serial_path(&self, boot: u32) -> PathBuf {
        self.dir.join("serial").join(format!("boot-{boot}.raw"))
    }

    fn ensure(&self, dir: &Path) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }

    /// The record, `None` when there is no target. A record that is there
    /// but cannot be read is an error: the caller must not take it for "no
    /// target" and start a second one beside whatever is running.
    pub fn load(&self) -> io::Result<Option<TargetRecord>> {
        let text = match fs::read(self.record_path()) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let record: TargetRecord = serde_json::from_slice(&text)
            .map_err(|_| invalid_data("target.json is not a target record"))?;
        if record.version != RECORD_VERSION {
            return Err(invalid_data("target.json has an unknown version"));
        }
        Ok(Some(record))
    }

    /// Write the record (a temporary file first, then renamed over).
    pub fn save(&self, record: &TargetRecord) -> io::Result<()> {
        self.ensure(&self.dir)?;
        write_json_atomic(&self.record_path(), record)
    }

    /// Keep the definition as it was given. It can hold a password, so the
    /// file is readable by the owner only.
    pub fn save_definition(&self, text: &[u8]) -> io::Result<()> {
        self.ensure(&self.dir)?;
        // Written the same way as the record: a temporary file, synced,
        // renamed over, readable by the owner only.
        write_bytes_atomic(&self.dir.join("target.yaml"), text)
    }

    /// The definition as it was given.
    pub fn definition(&self) -> io::Result<Vec<u8>> {
        fs::read(self.dir.join("target.yaml"))
    }

    /// Remove everything about this target: record, definition, serial,
    /// frames. Nothing there is not an error.
    pub fn remove(&self) -> io::Result<()> {
        match fs::remove_dir_all(&self.dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// How many serial bytes of `boot` are kept.
    pub fn serial_len(&self, boot: u32) -> u64 {
        fs::metadata(self.serial_path(boot))
            .map(|metadata| metadata.len())
            .unwrap_or(0)
    }

    /// Append fetched serial bytes of `boot`. Returns `false` when the limit
    /// was reached and (some of) the bytes were not kept.
    pub fn append_serial(&self, boot: u32, bytes: &[u8]) -> io::Result<bool> {
        let path = self.serial_path(boot);
        self.ensure(path.parent().unwrap_or(&self.dir))?;
        let room = SERIAL_KEEP_MAX.saturating_sub(self.serial_len(boot));
        let kept = &bytes[..(bytes.len() as u64).min(room) as usize];
        if !kept.is_empty() {
            let mut file = OpenOptions::new()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(path)?;
            file.write_all(kept)?;
        }
        Ok(kept.len() == bytes.len())
    }

    /// Cut the kept serial bytes of `boot` back to `length`. For when the
    /// file holds more than the record knows of: bytes were appended and the
    /// record that says so was never written.
    pub fn trim_serial(&self, boot: u32, length: u64) -> io::Result<()> {
        if self.serial_len(boot) <= length {
            return Ok(());
        }
        OpenOptions::new()
            .write(true)
            .open(self.serial_path(boot))?
            .set_len(length)
    }

    /// The kept serial bytes of `boot` from `since` on.
    pub fn read_serial(&self, boot: u32, since: u64) -> io::Result<Vec<u8>> {
        let mut file = match File::open(self.serial_path(boot)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        file.seek(SeekFrom::Start(since))?;
        let mut bytes = Vec::new();
        file.take(SERIAL_KEEP_MAX).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// Forget the serial bytes of every boot but `boot` — a restart begins a
    /// new log, and only the latest boot's is ever asked for.
    pub fn keep_only_serial_of(&self, boot: u32) {
        let keep = self.serial_path(boot);
        if let Ok(entries) = fs::read_dir(self.dir.join("serial")) {
            for entry in entries.flatten() {
                if entry.path() != keep {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(tag: &str) -> (PathBuf, TargetStore) {
        let root = std::env::temp_dir().join(format!(
            "sysemble-target-store-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        (root.clone(), TargetStore::new(&root.join("targets"), "dev"))
    }

    fn record() -> TargetRecord {
        TargetRecord {
            version: RECORD_VERSION,
            instance: Instance::parse("5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5f").unwrap(),
            definition_sha256: "0".repeat(64),
            arch: Arch::X86_64,
            memory_mb: 2048,
            display: true,
            access: Some(AccessChannel::Ssh),
            boot: 1,
            started_at: "2026-12-04T06:00:00.000Z".to_string(),
            state: TargetState::Running,
            exit_code: None,
            ended_by: None,
            stopped_at: None,
            serial: SerialCursor::default(),
            stages: Vec::new(),
            families: Families::default(),
            boot_timeout_s: 300,
            last_frame: None,
            made_by: MadeBy::Agent,
            emulator: None,
        }
    }

    #[test]
    fn a_new_boot_forgets_what_was_learnt_of_the_one_before() {
        use crate::stages::Init;
        use sysemble_api::{Stage, TextSource};
        let mut record = record();
        record.stages.push(StageReached {
            stage: Stage::Kernel,
            source: TextSource::Serial,
            at: "2026-12-04T06:00:04.000Z".to_string(),
            rule: "kernel-banner".to_string(),
            line: "Linux version 6".to_string(),
        });
        record.families.init = Some(Init::Systemd);
        record.serial = SerialCursor {
            boot: 1,
            fetched: 900,
            truncated: true,
            scanned: 800,
        };
        record.last_frame = Some(FrameMark {
            digest: "d".repeat(64),
            width: 720,
            height: 400,
            taken_at: "2026-12-04T06:00:05.000Z".to_string(),
            mode: DisplayMode::Text,
        });
        record.begin_boot(2);
        assert_eq!(record.boot, 2);
        assert!(record.stages.is_empty());
        assert_eq!(record.families, Families::default());
        assert_eq!(record.last_frame, None);
        assert_eq!(
            record.serial,
            SerialCursor {
                boot: 2,
                ..SerialCursor::default()
            }
        );
        // What the definition said stays.
        assert_eq!(record.boot_timeout_s, 300);
    }

    #[test]
    fn a_record_written_before_stages_were_judged_still_reads() {
        let (root, store) = store("older");
        let mut older = serde_json::to_value(record()).unwrap();
        let fields = older.as_object_mut().unwrap();
        fields.remove("families");
        fields.remove("boot_timeout_s");
        fields["serial"].as_object_mut().unwrap().remove("scanned");
        std::fs::create_dir_all(store.dir()).unwrap();
        fs::write(store.dir().join("target.json"), older.to_string()).unwrap();
        assert_eq!(store.load().unwrap(), Some(record()));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn no_record_is_no_target_and_a_record_reads_back() {
        let (root, store) = store("roundtrip");
        assert_eq!(store.load().unwrap(), None);
        store.save(&record()).unwrap();
        assert_eq!(store.load().unwrap(), Some(record()));
        store.save_definition(b"image: out/disk.img\n").unwrap();
        assert_eq!(store.definition().unwrap(), b"image: out/disk.img\n");
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(store.dir().join("target.yaml"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
        store.remove().unwrap();
        assert_eq!(store.load().unwrap(), None);
        store.remove().unwrap();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_record_that_cannot_be_read_is_not_taken_for_no_target() {
        let (root, store) = store("broken");
        store.save(&record()).unwrap();
        fs::write(store.dir().join("target.json"), b"{ not json").unwrap();
        assert!(store.load().is_err());
        let mut newer = serde_json::to_value(record()).unwrap();
        newer["version"] = serde_json::json!(2);
        fs::write(store.dir().join("target.json"), newer.to_string()).unwrap();
        assert!(store.load().is_err());
        let mut odd = serde_json::to_value(record()).unwrap();
        odd["instance"] = serde_json::json!("../../etc");
        fs::write(store.dir().join("target.json"), odd.to_string()).unwrap();
        assert!(store.load().is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn serial_bytes_are_appended_per_boot_and_read_from_an_offset() {
        let (root, store) = store("serial");
        assert_eq!(store.serial_len(1), 0);
        assert_eq!(store.read_serial(1, 0).unwrap(), b"");
        assert!(store.append_serial(1, b"hello ").unwrap());
        assert!(store.append_serial(1, b"login: ").unwrap());
        assert_eq!(store.serial_len(1), 13);
        assert_eq!(store.read_serial(1, 0).unwrap(), b"hello login: ");
        assert_eq!(store.read_serial(1, 6).unwrap(), b"login: ");
        assert_eq!(store.read_serial(1, 500).unwrap(), b"");
        // Cut back to what a record knows of; never made longer.
        store.trim_serial(1, 6).unwrap();
        assert_eq!(store.read_serial(1, 0).unwrap(), b"hello ");
        store.trim_serial(1, 600).unwrap();
        assert_eq!(store.serial_len(1), 6);
        store.trim_serial(7, 0).unwrap();
        assert!(store.append_serial(1, b"login: ").unwrap());
        assert!(store.append_serial(2, b"second boot").unwrap());
        store.keep_only_serial_of(2);
        assert_eq!(store.serial_len(1), 0);
        assert_eq!(store.read_serial(2, 0).unwrap(), b"second boot");
        let _ = fs::remove_dir_all(root);
    }
}
