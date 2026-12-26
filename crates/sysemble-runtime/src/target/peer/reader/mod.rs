//! The reader of a system's disk (docs/plan/AU-contract.md, items 5 to 9): a
//! machine without a network card that gets a clone of the disk, looks at it
//! and ends by itself.
//!
//! * [`image`] — which image, and whether it may be used.
//! * [`Reader`] — one look, from the start of the machine to its end.
//! * [`fake`] — a stand-in for tests.
//!
//! It is asked and answers over a small disk of its own, the exchange disk
//! ([`sysemble_audit::job`]). What it prints is noise; the end of it is kept
//! for a person. An answer is taken only whole, and even then it comes from a
//! machine that has mounted a disk made by somebody else: it says what was
//! seen there and nothing about this host.

pub mod fake;
pub mod image;
#[cfg(test)]
mod tests;

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sysemble_audit::job::{
    answer_from_disk, answer_length, AnswerFile, Job, ANSWER_AT, EXCHANGE_BYTES, HEAD,
};

use super::{clone, Attached, PeerDisk, PeerDiskKind, PeerDriver};
use crate::target::driver::{StopReason, TargetDriver};
use crate::target::launch::Instance;

/// What the runtime and the program in the reader agree on.
pub const PROTOCOL: u64 = 1;
pub const MEMORY_MB: u64 = 1536;
pub const CPUS: u32 = 2;
/// A look takes seconds; one with everything at a large disk, minutes.
pub const TIME_LIMIT: Duration = Duration::from_secs(600);
/// This much of the end of what it printed is kept.
pub const CONSOLE_KEPT: u64 = 64 * 1024;

/// More than any kernel has to say: one that prints this much is stopped
/// before it fills the host's disk.
const CONSOLE_MAX: u64 = 64 * 1024 * 1024;
const LOOK: Duration = Duration::from_millis(20);

/// Below the reader's directory: where the clone of the disk to look at is
/// put, as [`clone::DISK_NAME`], and the exchange disk.
const JUDGED_DIR: &str = "judged";
const EXCHANGE_FILE: &str = "exchange.img";

/// Why a look came to nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoAnswer {
    /// Nobody wanted it any more.
    Cancelled,
    /// The reader's own failure; begins with `the reader machine`.
    Broken(String),
}

fn broken(why: impl std::fmt::Display) -> NoAnswer {
    NoAnswer::Broken(format!("the reader machine {why}"))
}

/// Where the clone of the disk to look at belongs in the reader's directory.
pub fn judged_dir(dir: &Path) -> PathBuf {
    dir.join(JUDGED_DIR)
}

/// One reader, for one look.
pub struct Reader {
    driver: PeerDriver,
    instance: Instance,
    exchange: PathBuf,
    limit: Duration,
}

impl Reader {
    /// The reader in `dir`: its own disk is in place there, as a preloaded
    /// peer driver's is, and the disk to look at in [`judged_dir`]. `driver`
    /// is one on `dir`.
    pub fn new(driver: PeerDriver, dir: &Path, limit: Duration) -> Self {
        let exchange = dir.join(EXCHANGE_FILE);
        // In this order they are `vdb` and `vdc` there.
        let disks =
            [judged_dir(dir).join(clone::DISK_NAME), exchange.clone()].map(|path| PeerDisk {
                path,
                kind: PeerDiskKind::Data,
            });
        Self {
            driver: driver.preloaded().with_attached(Attached {
                disc: None,
                disks: disks.to_vec(),
            }),
            instance: Instance::generate(),
            exchange,
            limit,
        }
    }

    /// Have it do `job` and take its answer. The machine is gone when this
    /// returns, however it ended; `keep_going` is asked meanwhile.
    pub fn run(
        &self,
        job: &Job,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<Vec<AnswerFile>, NoAnswer> {
        write_job(&self.exchange, job)
            .map_err(|why| broken(format!("cannot be given its job: {why}")))?;
        if !keep_going() {
            return Err(NoAnswer::Cancelled);
        }
        self.driver
            .start_on_disk(&self.instance, CPUS, MEMORY_MB)
            .map_err(|error| broken(format!("did not start: {}", error.message)))?;
        let ended = self.wait(keep_going);
        // Whatever it was doing, it writes nothing more once this is back.
        let _ = self.driver.down(&self.instance, true, StopReason::Down);
        ended?;
        read_answer(&self.exchange).map_err(|why| broken(format!("ended with {why}")))
    }

    fn wait(&self, keep_going: &dyn Fn() -> bool) -> Result<(), NoAnswer> {
        let started = Instant::now();
        let console = self.driver.serial_path();
        while self.driver.is_running(&self.instance) {
            if !keep_going() {
                return Err(NoAnswer::Cancelled);
            }
            if started.elapsed() >= self.limit {
                return Err(broken(format!(
                    "was not done within {} s and was stopped",
                    self.limit.as_secs()
                )));
            }
            if fs::metadata(&console).is_ok_and(|log| log.len() > CONSOLE_MAX) {
                return Err(broken("printed without end and was stopped"));
            }
            std::thread::sleep(LOOK);
        }
        Ok(())
    }

    /// The end of what it printed.
    pub fn console(&self) -> Vec<u8> {
        tail(&self.driver.serial_path(), CONSOLE_KEPT).unwrap_or_default()
    }
}

/// A new exchange disk with `job` at its start and nothing else on it.
fn write_job(path: &Path, job: &Job) -> Result<(), String> {
    let bytes = job.to_disk()?;
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| {
            file.set_len(EXCHANGE_BYTES)?;
            file.write_all(&bytes)
        });
    written.map_err(|error| error.to_string())
}

/// The answer on the exchange disk: its head first, then as much as that
/// announces and the disk can hold.
fn read_answer(path: &Path) -> Result<Vec<AnswerFile>, String> {
    let unreadable = |error: io::Error| format!("no answer that can be read: {error}");
    let mut file = File::open(path).map_err(unreadable)?;
    file.seek(SeekFrom::Start(ANSWER_AT)).map_err(unreadable)?;
    let mut bytes = vec![0; HEAD];
    file.read_exact(&mut bytes).map_err(unreadable)?;
    let length = answer_length(&bytes)?;
    bytes.resize(length as usize, 0);
    file.read_exact(&mut bytes[HEAD..]).map_err(unreadable)?;
    answer_from_disk(&bytes)
}

/// The last `most` bytes of a file.
fn tail(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(most)))?;
    let mut bytes = Vec::new();
    file.take(most).read_to_end(&mut bytes)?;
    Ok(bytes)
}
