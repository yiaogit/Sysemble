//! The files of a suspended machine (design 0028 §6): its memory, a clone of
//! its disk as it was at that moment, and the record that pairs them.
//!
//! They lie in the machine's own directory. `suspending/` is being made and
//! counts for nothing; renaming it to `suspended/` is what makes a machine
//! suspended. Renaming that to `suspended.gone-N/` is what ends it: the
//! memory has been used or dropped, and removing the files is only tidying.
//! So whatever moment the runtime goes away at, the next one finds a machine
//! that is suspended with everything it needs, or one that is not.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::checkpoint::clone_disk;
use super::record::{read_typed, write_json_atomic};

const MAKING: &str = "suspending";
const KEPT: &str = "suspended";
const GONE: &str = "suspended.gone-";
const MEMORY: &str = "memory.vzstate";
const RECORD: &str = "suspended.json";
const DISK: &str = "disk.img";

/// The only version of the record there is.
const VERSION: u32 = 1;

/// `suspended.json`: what the memory belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedRecord {
    pub version: u32,
    /// RFC 3339, UTC.
    pub since: String,
    pub memory_bytes: u64,
    /// How long the helper took to write the memory.
    pub save_ms: u64,
    #[serde(flatten)]
    pub belongs: Belongs,
}

impl SavedRecord {
    pub fn new(belongs: Belongs, memory_bytes: u64, save_ms: u64) -> Self {
        Self {
            version: VERSION,
            since: crate::oplog::now_timestamp(),
            memory_bytes,
            save_ms,
            belongs,
        }
    }
}

/// What must be the same for the memory to be used again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Belongs {
    /// A digest of the host's identity.
    pub host: String,
    /// The build of the host's system.
    pub system: String,
    /// SHA-256 of the helper's file.
    pub helper: String,
    /// The machine's configuration, by the name of each part.
    pub machine: BTreeMap<String, String>,
}

impl Belongs {
    /// A machine with this configuration, here and now.
    pub fn here(helper: &Path, machine: BTreeMap<String, String>) -> Self {
        let (host, system) = this_host().clone();
        Self {
            host,
            system,
            helper: digest_of(helper),
            machine,
        }
    }

    /// The names of what differs in `now`: `host`, `system`, `helper`, and
    /// the parts of the configuration.
    pub fn changed(&self, now: &Belongs) -> Vec<String> {
        let mut changed = Vec::new();
        for (name, then, now) in [
            ("host", &self.host, &now.host),
            ("system", &self.system, &now.system),
            ("helper", &self.helper, &now.helper),
        ] {
            if then != now {
                changed.push(name.to_string());
            }
        }
        for name in self.machine.keys().chain(
            now.machine
                .keys()
                .filter(|k| !self.machine.contains_key(*k)),
        ) {
            if self.machine.get(name) != now.machine.get(name) {
                changed.push(name.clone());
            }
        }
        changed
    }
}

/// A machine's directory, and which of the files in it the machine changes
/// while it runs: its disk first, then what else goes with the disk.
#[derive(Debug, Clone)]
pub struct Place {
    dir: PathBuf,
    disk: &'static str,
    beside: Vec<String>,
}

impl Place {
    pub fn workspace(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            disk: "vm-disk.img",
            beside: Vec::new(),
        }
    }

    /// `dir`: the peer target's own directory (`<store>/peer`). `disks`:
    /// those in it beside the main one that the machine can write to (design
    /// 0031 §6.1): what the guest has open on them belongs to its memory too.
    pub fn peer(dir: &Path, disks: impl IntoIterator<Item = String>) -> Self {
        Self {
            dir: dir.to_path_buf(),
            disk: crate::target::peer::clone::DISK_NAME,
            beside: std::iter::once(crate::local_images::EFI_FILE.to_string())
                .chain(disks)
                .collect(),
        }
    }

    /// The machine's files and what each is called among the kept ones. A
    /// file beside the disk that is not in `from` is passed over.
    fn files<'a>(&'a self, from: &'a Path) -> impl Iterator<Item = (PathBuf, &'a str)> + 'a {
        std::iter::once((self.dir.join(self.disk), DISK)).chain(
            self.beside
                .iter()
                .map(|name| (self.dir.join(name), name.as_str()))
                .filter(move |(_, kept)| from.join(kept).exists()),
        )
    }

    /// The machine's memory, once it is suspended.
    pub fn memory(&self) -> PathBuf {
        self.dir.join(KEPT).join(MEMORY)
    }

    /// The size of the machine's files that are kept, for hosts that copy
    /// them.
    pub fn disk_bytes(&self) -> u64 {
        self.files(&self.dir)
            .map(|(file, _)| fs::metadata(file).map_or(0, |file| file.len()))
            .sum()
    }

    /// Begin: a new empty directory, and the file the memory is to go to.
    pub fn begin(&self) -> io::Result<PathBuf> {
        let making = self.dir.join(MAKING);
        remove(&making)?;
        fs::DirBuilder::new().mode(0o700).create(&making)?;
        Ok(making.join(MEMORY))
    }

    /// The memory has been written and the machine is still paused: clone
    /// its disk beside the memory, write the record, and make it count.
    pub fn commit(&self, record: &SavedRecord) -> io::Result<()> {
        let making = self.dir.join(MAKING);
        let memory = making.join(MEMORY);
        if fs::symlink_metadata(&memory)?.len() != record.memory_bytes {
            return Err(io::Error::other("the memory file has another size"));
        }
        fs::set_permissions(&memory, fs::Permissions::from_mode(0o600))?;
        for (file, kept) in self.files(&self.dir) {
            clone_disk(&file, &making.join(kept))?;
            fs::File::open(making.join(kept))?.sync_all()?;
        }
        fs::File::open(&memory)?.sync_all()?;
        write_json_atomic(&making.join(RECORD), record)?;
        remove(&self.dir.join(KEPT))?;
        fs::rename(&making, self.dir.join(KEPT))
    }

    /// What was begun comes to nothing.
    pub fn abandon(&self) {
        let _ = remove(&self.dir.join(MAKING));
    }

    /// The record, when the machine is suspended and nothing is missing.
    pub fn load(&self) -> Option<SavedRecord> {
        let kept = self.dir.join(KEPT);
        let record: SavedRecord = read_typed(&kept.join(RECORD)).ok().flatten()?;
        let whole = record.version == VERSION
            && fs::metadata(kept.join(MEMORY))
                .is_ok_and(|file| file.is_file() && file.len() == record.memory_bytes)
            && kept.join(DISK).is_file();
        whole.then_some(record)
    }

    /// Give the machine the disk that belongs to its memory. The kept one
    /// stays as it is, so this can be done again.
    pub fn put_disk_in_place(&self) -> io::Result<()> {
        self.replace(|kept, disk| clone_disk(kept, disk).map(drop))
    }

    fn replace(&self, bring: impl Fn(&Path, &Path) -> io::Result<()>) -> io::Result<()> {
        let kept = self.dir.join(KEPT);
        // The disk last: without it among the kept files the machine is no
        // longer suspended.
        let mut files: Vec<_> = self.files(&kept).collect();
        files.reverse();
        for (file, name) in files {
            let mut temporary = file.clone().into_os_string();
            temporary.push(".resuming");
            let temporary = PathBuf::from(temporary);
            remove(&temporary)?;
            bring(&kept.join(name), &temporary)
                .and_then(|()| fs::rename(&temporary, &file))
                .inspect_err(|_| {
                    let _ = fs::remove_file(&temporary);
                })?;
        }
        Ok(())
    }

    /// The machine runs from the memory: it cannot be used a second time.
    pub fn used(&self) -> io::Result<()> {
        let number = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let gone = self.dir.join(format!("{GONE}{number}"));
        fs::rename(self.dir.join(KEPT), &gone)?;
        let _ = remove(&gone);
        Ok(())
    }

    /// Drop the memory; the machine gets the disk it had when it was
    /// suspended, whatever a failed resume has done to the one in place.
    pub fn discard(&self) -> io::Result<()> {
        self.replace(|kept, file| fs::rename(kept, file))?;
        self.used()
    }

    /// When the runtime starts: remove what is half made, half removed or
    /// not whole. `true` when a suspend had been cut short.
    pub fn sweep(&self) -> bool {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return false;
        };
        let mut cut_short = false;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name == MAKING {
                cut_short = true;
            } else if !(name.starts_with(GONE)
                || name.ends_with(".resuming")
                || (name == KEPT && self.load().is_none()))
            {
                continue;
            }
            let _ = remove(&entry.path());
        }
        cut_short
    }
}

/// Remove a file or a directory; nothing there is fine. A link is removed
/// as a link.
fn remove(path: &Path) -> io::Result<()> {
    let removed = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// This host's identity (only a digest of it is kept) and the build of its
/// system. What cannot be read is empty.
fn this_host() -> &'static (String, String) {
    static HOST: OnceLock<(String, String)> = OnceLock::new();
    HOST.get_or_init(|| {
        let id = host::id()
            .map(|id| hex(&Sha256::digest(id)[..16]))
            .unwrap_or_default();
        (id, host::system().unwrap_or_default())
    })
}

#[cfg(target_os = "macos")]
mod host {
    use std::ffi::CString;

    extern "C" {
        fn gethostuuid(id: *mut u8, wait: *const libc::timespec) -> libc::c_int;
    }

    pub fn id() -> Option<Vec<u8>> {
        let mut id = [0u8; 16];
        let wait = libc::timespec {
            tv_sec: 1,
            tv_nsec: 0,
        };
        // SAFETY: the call writes 16 bytes to `id` and only reads `wait`.
        let result = unsafe { gethostuuid(id.as_mut_ptr(), &wait) };
        (result == 0).then(|| id.to_vec())
    }

    pub fn system() -> Option<String> {
        let name = CString::new("kern.osversion").ok()?;
        let mut text = [0u8; 64];
        let mut length: libc::size_t = text.len();
        // SAFETY: `text` has `length` bytes, and nothing is written to the
        // system.
        let result = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                text.as_mut_ptr().cast(),
                &mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        (result == 0).then(|| {
            String::from_utf8_lossy(&text[..length.min(text.len())])
                .trim_end_matches('\0')
                .to_string()
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod host {
    pub fn id() -> Option<Vec<u8>> {
        std::fs::read("/etc/machine-id").ok()
    }

    pub fn system() -> Option<String> {
        std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .ok()
            .map(|text| text.trim().to_string())
    }
}

/// SHA-256 of a file; empty when it cannot be read. It is asked for with
/// every status of a suspended machine, so the last answer is kept for as
/// long as the file looks the same.
fn digest_of(path: &Path) -> String {
    type Seen = (PathBuf, u64, Option<SystemTime>, String);
    static LAST: Mutex<Option<Seen>> = Mutex::new(None);
    let Ok(file) = fs::metadata(path) else {
        return String::new();
    };
    let (length, changed) = (file.len(), file.modified().ok());
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((of, was, at, digest)) = last.as_ref() {
        if of == path && *was == length && *at == changed && changed.is_some() {
            return digest.clone();
        }
    }
    let Ok(bytes) = fs::read(path) else {
        return String::new();
    };
    let digest = hex(&Sha256::digest(&bytes));
    *last = Some((path.to_path_buf(), length, changed, digest.clone()));
    digest
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("sysemble-suspended-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .unwrap()
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn belongs() -> Belongs {
        Belongs::here(
            Path::new("/bin/sh"),
            BTreeMap::from([("cpus".to_string(), "2".to_string())]),
        )
    }

    /// A peer target's directory, suspended with the disk `then`.
    fn suspended(tag: &str) -> (Dir, Place, SavedRecord) {
        let dir = Dir::new(tag);
        let place = Place::peer(&dir.0, []);
        fs::write(dir.0.join(place.disk), "disk then").unwrap();
        fs::write(dir.0.join("efi-vars.fd"), "variables then").unwrap();
        fs::write(place.begin().unwrap(), "memory").unwrap();
        let record = SavedRecord::new(belongs(), 6, 1);
        place.commit(&record).unwrap();
        (dir, place, record)
    }

    fn read(dir: &Dir, name: &str) -> String {
        fs::read_to_string(dir.0.join(name)).unwrap()
    }

    #[test]
    fn what_was_committed_is_loaded_and_only_the_owner_can_read_it() {
        let (dir, place, record) = suspended("commit");
        assert_eq!(place.load(), Some(record));
        assert!(!place.sweep());
        assert!(place.load().is_some());
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.0.join(KEPT)), 0o700);
        assert_eq!(mode(&place.memory()), 0o600);
    }

    #[test]
    fn the_disk_that_belongs_to_the_memory_can_be_put_in_place_again_and_again() {
        let (dir, place, _) = suspended("again");
        for _ in 0..2 {
            // What a resume that failed half way has left.
            fs::write(dir.0.join(place.disk), "disk after").unwrap();
            fs::write(dir.0.join("efi-vars.fd"), "variables after").unwrap();
            place.put_disk_in_place().unwrap();
            assert_eq!(read(&dir, place.disk), "disk then");
            assert_eq!(read(&dir, "efi-vars.fd"), "variables then");
            assert!(place.load().is_some());
        }
        fs::write(dir.0.join(place.disk), "disk after").unwrap();
        place.used().unwrap();
        assert!(place.load().is_none());
        assert_eq!(read(&dir, place.disk), "disk after");
        assert_eq!(dir.names(), [place.disk, "efi-vars.fd"]);
    }

    #[test]
    fn discarding_gives_the_machine_the_disk_of_that_moment() {
        let (dir, place, _) = suspended("discard");
        fs::write(dir.0.join(place.disk), "disk after").unwrap();
        fs::write(dir.0.join("efi-vars.fd"), "variables after").unwrap();
        place.discard().unwrap();
        assert!(place.load().is_none());
        assert_eq!(read(&dir, place.disk), "disk then");
        assert_eq!(read(&dir, "efi-vars.fd"), "variables then");
        assert_eq!(dir.names(), [place.disk, "efi-vars.fd"]);
    }

    #[test]
    fn a_half_made_one_counts_for_nothing_and_is_swept() {
        let dir = Dir::new("half");
        let place = Place::workspace(&dir.0);
        fs::write(dir.0.join("vm-disk.img"), "disk").unwrap();
        fs::write(place.begin().unwrap(), "mem").unwrap();
        assert!(place.load().is_none());
        // The record says another size than the file has: not committed.
        let error = place
            .commit(&SavedRecord::new(belongs(), 6, 1))
            .unwrap_err();
        assert!(error.to_string().contains("another size"), "{error}");
        assert!(place.load().is_none());
        assert!(place.sweep());
        assert_eq!(dir.names(), ["vm-disk.img"]);
        assert!(!place.sweep());
    }

    #[test]
    fn one_with_something_missing_is_not_suspended_and_is_swept() {
        for missing in [MEMORY, DISK, RECORD] {
            let (dir, place, _) = suspended(&format!("missing-{missing}"));
            fs::remove_file(dir.0.join(KEPT).join(missing)).unwrap();
            assert!(place.load().is_none(), "{missing}");
            assert!(!place.sweep(), "{missing}");
            assert_eq!(dir.names(), [place.disk, "efi-vars.fd"], "{missing}");
        }
        let (_dir, place, _) = suspended("short");
        fs::write(place.memory(), "mem").unwrap();
        assert!(place.load().is_none());
    }

    #[test]
    fn what_changed_is_named() {
        let then = belongs();
        assert_eq!(then.changed(&then), Vec::<String>::new());
        let mut now = then.clone();
        now.system.push('x');
        now.helper.push('x');
        now.machine.insert("cpus".to_string(), "4".to_string());
        now.machine.insert("mac".to_string(), "m".to_string());
        assert_eq!(then.changed(&now), ["system", "helper", "cpus", "mac"]);
        now.host.push('x');
        assert_eq!(then.changed(&now)[0], "host");
        assert_eq!(then.helper.len(), 64);
    }
}
