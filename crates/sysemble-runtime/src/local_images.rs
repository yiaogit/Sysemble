//! Local images: the disks a person installed a system on (design 0031 §2,
//! §4). Each is a directory of the runtime's own with the disk, the
//! firmware's variable store and a manifest. A peer target's definition
//! names one with `image: local:<name>` and gets a clone of both files,
//! after the files have been compared with the manifest's digests.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError, RwLock};

use serde::{Deserialize, Serialize};
use sysemble_api::{Actor, LocalImage, LocalImageIso, LOCAL_IMAGE_PREFIX};

use crate::disks::{self, Stamp};
use crate::target::peer::clone::{self, OpenedImage};

pub const MANIFEST_FILE: &str = "manifest.json";
/// The firmware's variable store, by the name the helper gives it.
pub const EFI_FILE: &str = "efi-vars.fd";
const DISK_FILE: &str = clone::DISK_NAME;

/// What an image being filed is called until all of it is there.
const NEW_PREFIX: &str = ".new-";
/// What one is called that is being removed.
const GONE_PREFIX: &str = ".gone-";

const VERSION: u32 = 1;
/// A variable store is a few hundred KiB; more is not one.
const EFI_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub name: String,
    /// The installation it came from.
    pub install: String,
    pub bytes: u64,
    pub sha256: String,
    pub created_at: String,
    pub created_by: Actor,
    pub iso: LocalImageIso,
    pub efi: EfiStore,
    pub cpus: u32,
    pub memory_mb: u64,
    /// Being grown: the file may be longer than `bytes`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub growing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EfiStore {
    pub bytes: u64,
    pub sha256: String,
}

impl EfiStore {
    pub fn of(contents: &[u8]) -> Self {
        Self {
            bytes: contents.len() as u64,
            sha256: crate::oplog::sha256_hex(contents),
        }
    }
}

impl Manifest {
    /// As the interface shows it.
    pub fn shown(&self) -> LocalImage {
        LocalImage {
            name: self.name.clone(),
            reference: format!("{LOCAL_IMAGE_PREFIX}{}", self.name),
            bytes: self.bytes,
            sha256: self.sha256.clone(),
            created_at: self.created_at.clone(),
            created_by: self.created_by,
            iso: self.iso.clone(),
            cpus: self.cpus,
            memory_mb: self.memory_mb,
            progress: None,
        }
    }
}

/// What a new image is made of, besides the disk.
#[derive(Debug, Clone)]
pub struct NewImage {
    pub name: String,
    pub install: String,
    pub bytes: u64,
    pub sha256: String,
    pub iso: LocalImageIso,
    pub cpus: u32,
    pub memory_mb: u64,
}

/// An image that was compared with its manifest, ready to be cloned.
#[derive(Debug)]
pub struct OpenedLocal {
    pub image: OpenedImage,
    pub efi: Vec<u8>,
}

/// Why an image cannot be used. The message names the field, as the
/// refusals of [`clone`] do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    /// There is none of that name; those there are.
    Missing(String),
    /// Its files are not what the manifest says, or cannot be read.
    Damaged(String),
}

impl Unusable {
    pub fn message(&self) -> &str {
        match self {
            Unusable::Missing(message) | Unusable::Damaged(message) => message,
        }
    }
}

/// The store, at `<home>/local-images`.
#[derive(Debug)]
pub struct LocalImages {
    root: PathBuf,
    /// The disks compared with their manifests since the runtime started: a
    /// file that has not changed since is not read through again.
    verified: Mutex<HashMap<String, (Stamp, String)>>,
    /// Read while an image is opened, written while one is changed.
    changing: RwLock<()>,
}

impl LocalImages {
    pub fn new(home: &Path) -> Self {
        Self {
            root: home.join("local-images"),
            verified: Mutex::default(),
            changing: RwLock::default(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Where the disk of `name` is below [`root`](Self::root).
    pub fn disk_below_root(name: &str) -> String {
        format!("{name}/{DISK_FILE}")
    }

    /// The manifest of `name`; `None` when there is no such image. A name
    /// no image can have is none.
    pub fn manifest(&self, name: &str) -> Option<Manifest> {
        if !sysemble_api::is_env_name(name) {
            return None;
        }
        read_manifest(&self.dir(name))
    }

    /// Whether the name is taken, by an image that can be read or not.
    pub fn exists(&self, name: &str) -> bool {
        self.dir(name).symlink_metadata().is_ok()
    }

    /// Every image, by name.
    pub fn list(&self) -> Vec<Manifest> {
        let mut all: Vec<Manifest> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| self.manifest(entry.file_name().to_str()?))
            .collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }

    /// The manifest of `name`, or why there is none, naming those there are.
    pub fn look(&self, name: &str) -> Result<Manifest, Unusable> {
        let manifest = self.manifest(name).ok_or_else(|| {
            if self.exists(name) {
                return Unusable::Damaged(format!(
                    "image: the manifest of the local image `{name}` cannot be read"
                ));
            }
            let there: Vec<String> = self.list().into_iter().map(|image| image.name).collect();
            Unusable::Missing(format!(
                "image: there is no local image `{name}` (local images: {}); only the user can make one, in the app",
                if there.is_empty() {
                    "none".to_string()
                } else {
                    there.join(", ")
                }
            ))
        })?;
        if manifest.growing {
            return Err(Unusable::Damaged(format!(
                "image: the local image `{name}` is being grown"
            )));
        }
        Ok(manifest)
    }

    /// Open `name` for a target to be made from: its disk and variable
    /// store, both compared with the manifest.
    pub fn open(&self, name: &str) -> Result<OpenedLocal, Unusable> {
        let _reading = self.changing.read().unwrap_or_else(PoisonError::into_inner);
        let manifest = self.look(name)?;
        let damaged =
            |why: String| Unusable::Damaged(format!("image: the local image `{name}` {why}"));
        let file = crate::artifacts::open_plain(&self.root, &Self::disk_below_root(name))
            .map_err(|error| damaged(format!("cannot be opened: {error}")))?;
        let image = OpenedImage::checked(file, &manifest.shown().reference)
            .map_err(|refusal| Unusable::Damaged(refusal.0))?;
        let stamp =
            Stamp::of(image.file()).map_err(|error| damaged(format!("cannot be read: {error}")))?;
        let known = self
            .verified
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .is_some_and(|(seen, sha256)| *seen == stamp && *sha256 == manifest.sha256);
        if !known {
            let sha256 = disks::sha256_of(image.file(), &mut |_| {})
                .map_err(|error| damaged(format!("cannot be read: {error}")))?;
            if image.bytes != manifest.bytes || sha256 != manifest.sha256 {
                return Err(damaged(
                    "is not what it was when it was made: its SHA-256 differs from its manifest's"
                        .to_string(),
                ));
            }
            // Only what was the same file all the while.
            if Stamp::of(image.file()).ok().as_ref() == Some(&stamp) {
                self.remember(name, stamp, sha256);
            }
        }
        let efi = self.efi_store(&manifest)?;
        Ok(OpenedLocal { image, efi })
    }

    /// The variable store of the image whose disk has the digest `sha256`,
    /// for a verdict that has taken that disk already.
    pub fn efi_beside(&self, name: &str, sha256: &str) -> Result<Vec<u8>, Unusable> {
        let _reading = self.changing.read().unwrap_or_else(PoisonError::into_inner);
        let manifest = self.look(name)?;
        if manifest.sha256 != sha256 {
            return Err(Unusable::Damaged(format!(
                "image: the local image `{name}` is not what its manifest says, or was changed meanwhile"
            )));
        }
        self.efi_store(&manifest)
    }

    fn efi_store(&self, manifest: &Manifest) -> Result<Vec<u8>, Unusable> {
        let name = &manifest.name;
        let contents = read_efi(&self.dir(name).join(EFI_FILE)).map_err(|error| {
            Unusable::Damaged(format!(
                "image: the variable store of the local image `{name}` cannot be read: {error}"
            ))
        })?;
        if EfiStore::of(&contents) != manifest.efi {
            return Err(Unusable::Damaged(format!(
                "image: the variable store of the local image `{name}` is not what it was when it was made"
            )));
        }
        Ok(contents)
    }

    fn remember(&self, name: &str, stamp: Stamp, sha256: String) {
        self.verified
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_string(), (stamp, sha256));
    }

    /// File the disk at `disk` as a new image. The disk is moved, last of
    /// all, so that a directory with a disk in it is complete: what a crash
    /// leaves is finished or cleared by [`sweep`](Self::sweep). On a failure
    /// the disk is where it was.
    pub fn file(&self, new: NewImage, disk: &Path, efi: &[u8]) -> io::Result<Manifest> {
        let _changing = self
            .changing
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let place = self.dir(&new.name);
        if place.symlink_metadata().is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let manifest = Manifest {
            version: VERSION,
            name: new.name,
            install: new.install,
            bytes: new.bytes,
            sha256: new.sha256,
            created_at: crate::oplog::now_timestamp(),
            created_by: Actor::User,
            iso: new.iso,
            efi: EfiStore::of(efi),
            cpus: new.cpus,
            memory_mb: new.memory_mb,
            growing: false,
        };
        let staging = self.root.join(format!("{NEW_PREFIX}{}", manifest.name));
        let _ = fs::remove_dir_all(&staging);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&staging)?;
        let moved = (|| {
            crate::supervisor::write_json_atomic(&staging.join(MANIFEST_FILE), &manifest)?;
            crate::supervisor::write_bytes_atomic(&staging.join(EFI_FILE), efi)?;
            protect(&staging.join(EFI_FILE))?;
            fs::rename(disk, staging.join(DISK_FILE))
        })();
        if let Err(error) = moved {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
        let filed = protect(&staging.join(DISK_FILE)).and_then(|()| fs::rename(&staging, &place));
        if let Err(error) = filed {
            // Back where it was, before the directory it is in goes.
            if fs::rename(staging.join(DISK_FILE), disk).is_ok() {
                let _ = fs::set_permissions(disk, fs::Permissions::from_mode(0o600));
                let _ = fs::remove_dir_all(&staging);
            }
            return Err(error);
        }
        // It was read through a moment ago.
        if let Ok(stamp) = File::open(place.join(DISK_FILE)).and_then(|file| Stamp::of(&file)) {
            self.remember(&manifest.name, stamp, manifest.sha256.clone());
        }
        Ok(manifest)
    }

    /// Remove an image. Targets made from it have disks of their own.
    pub fn remove(&self, name: &str) -> io::Result<()> {
        let _changing = self
            .changing
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        self.verified
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(name);
        // Gone at once, whatever becomes of removing its files.
        let gone = self.root.join(format!("{GONE_PREFIX}{name}"));
        let _ = fs::remove_dir_all(&gone);
        fs::rename(self.dir(name), &gone)?;
        fs::remove_dir_all(&gone)
    }

    /// Give an image's disk a new, larger length and the digest it then
    /// has. The manifest says so first: an interrupted one is undone by
    /// [`sweep`](Self::sweep).
    /// `progress` is told how many bytes were read: the disk is read as it is
    /// and as it then is, so in the end that is the sum of the two lengths.
    /// While the new digest is taken the image is marked and nobody starts from it ([`look`](Self::look) says
    /// why); the other images are free all the while.
    pub fn grow(
        &self,
        name: &str,
        bytes: u64,
        progress: &mut dyn FnMut(u64),
    ) -> io::Result<Manifest> {
        let changing = || {
            self.changing
                .write()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let dir = self.dir(name);
        let before = read_manifest(&dir).ok_or(io::ErrorKind::NotFound)?;
        let disk = dir.join(DISK_FILE);
        // What is there must be what was made, or growing it would give a
        // damaged disk a good digest.
        let file = File::open(&disk)?;
        if file.metadata()?.len() != before.bytes
            || disks::sha256_of(&file, progress)? != before.sha256
        {
            return Err(io::Error::other(
                "its SHA-256 differs from its manifest's; it is damaged",
            ));
        }
        let write = |manifest: &Manifest| {
            crate::supervisor::write_json_atomic(&dir.join(MANIFEST_FILE), manifest)
        };
        {
            // Whoever is opening it is done first.
            let _changing = changing();
            write(&Manifest {
                growing: true,
                ..before.clone()
            })?;
        }
        let grown = (|| {
            fs::set_permissions(&disk, fs::Permissions::from_mode(0o600))?;
            disks::set_length(&disk, bytes)?;
            let file = File::open(&disk)?;
            let sha256 = disks::sha256_of(&file, &mut |done| progress(before.bytes + done))?;
            protect(&disk)?;
            let after = Manifest {
                bytes,
                sha256: sha256.clone(),
                ..before.clone()
            };
            let _changing = changing();
            write(&after)?;
            self.remember(name, Stamp::of(&file)?, sha256);
            Ok(after)
        })();
        if grown.is_err() {
            let _ = undo_growth(&dir, &before);
        }
        grown
    }

    /// Finish or clear what an earlier run left half done. Called when the
    /// runtime starts, before anything uses an image. Each is reported by
    /// its path.
    pub fn sweep(&self) -> Vec<PathBuf> {
        let mut touched = Vec::new();
        for entry in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            let dir = entry.path();
            if let Some(name) = file_name.strip_prefix(NEW_PREFIX) {
                let place = self.dir(name);
                let whole = dir.join(DISK_FILE).is_file();
                if whole && place.symlink_metadata().is_err() {
                    let _ = protect(&dir.join(DISK_FILE));
                    let _ = fs::rename(&dir, &place);
                } else if !whole {
                    let _ = fs::remove_dir_all(&dir);
                }
                touched.push(dir);
            } else if file_name.starts_with(GONE_PREFIX) {
                let _ = fs::remove_dir_all(&dir);
                touched.push(dir);
            } else if let Some(manifest) = read_manifest(&dir).filter(|image| image.growing) {
                let _ = undo_growth(&dir, &manifest);
                touched.push(dir);
            }
        }
        touched
    }
}

/// Put an image's disk back to the length its manifest has. What was added
/// is zeros nobody has used.
fn undo_growth(dir: &Path, manifest: &Manifest) -> io::Result<()> {
    let disk = dir.join(DISK_FILE);
    if fs::metadata(&disk)?.len() > manifest.bytes {
        fs::set_permissions(&disk, fs::Permissions::from_mode(0o600))?;
        disks::set_length(&disk, manifest.bytes)?;
    }
    protect(&disk)?;
    crate::supervisor::write_json_atomic(
        &dir.join(MANIFEST_FILE),
        &Manifest {
            growing: false,
            ..manifest.clone()
        },
    )
}

fn protect(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o400))
}

fn read_manifest(dir: &Path) -> Option<Manifest> {
    serde_json::from_slice::<Manifest>(&fs::read(dir.join(MANIFEST_FILE)).ok()?)
        .ok()
        .filter(|manifest| manifest.version == VERSION)
}

/// Read a variable store.
pub fn read_efi(path: &Path) -> io::Result<Vec<u8>> {
    let bytes = fs::symlink_metadata(path)?;
    if !bytes.is_file() || bytes.len() == 0 || bytes.len() > EFI_MAX_BYTES {
        return Err(io::Error::other("it is not a variable store"));
    }
    fs::read(path)
}

/// Put a variable store in a target's directory, for its helper to use
/// instead of making one.
pub fn place_efi(dir: &Path, contents: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let path = dir.join(EFI_FILE);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    file.write_all(contents)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Bench {
        home: PathBuf,
        images: LocalImages,
    }

    const EFI: &[u8] = b"variables";

    impl Bench {
        fn new(tag: &str) -> Bench {
            let home = std::env::temp_dir().join(format!(
                "sysemble-local-images-{tag}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&home);
            fs::create_dir_all(&home).unwrap();
            Bench {
                images: LocalImages::new(&home),
                home,
            }
        }

        fn file(&self, name: &str) -> Manifest {
            let disk = self.home.join("disk.img");
            fs::write(&disk, vec![7u8; 4096]).unwrap();
            let new = NewImage {
                name: name.to_string(),
                install: "i1".to_string(),
                bytes: 4096,
                sha256: crate::oplog::sha256_hex(&[7u8; 4096]),
                iso: LocalImageIso {
                    file: "a.iso".to_string(),
                    sha256: "00".to_string(),
                },
                cpus: 2,
                memory_mb: 1024,
            };
            let manifest = self.images.file(new, &disk, EFI).unwrap();
            assert!(!disk.exists(), "the disk is moved");
            manifest
        }

        fn overwrite(&self, below: &str, contents: &[u8]) {
            let path = self.images.root.join(below);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            fs::write(path, contents).unwrap();
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.home);
        }
    }

    #[test]
    fn while_an_image_grows_it_says_so_and_the_others_can_be_opened() {
        let bench = Bench::new("local-grow-meanwhile");
        bench.file("deb");
        bench.file("arch");
        let mut looks = 0;
        let mut told = Vec::new();
        let grown = bench.images.grow("deb", 8192, &mut |done| {
            told.push(done);
            // First what is there is held against its digest: nothing has
            // changed so far, and whoever wants it can have it.
            if done <= 4096 {
                assert!(bench.images.open("deb").is_ok());
                return;
            }
            looks += 1;
            assert!(bench.images.changing.try_read().is_ok(), "all are kept out");
            assert!(bench.images.open("arch").is_ok());
            let refused = bench.images.open("deb").unwrap_err();
            assert!(refused.message().contains("is being grown"), "{refused:?}");
        });
        assert!(looks > 0);
        // Both readings are in what is told.
        assert!(told.is_sorted() && told[0] <= 4096, "{told:?}");
        assert_eq!(told.last(), Some(&(4096 + 8192)));
        assert_eq!(grown.unwrap().bytes, 8192);
        assert_eq!(bench.images.open("deb").unwrap().image.bytes, 8192);
    }

    #[test]
    fn an_image_is_filed_listed_opened_and_removed() {
        let bench = Bench::new("round");
        assert!(bench.images.list().is_empty());
        let made = bench.file("deb");
        assert_eq!(bench.images.list(), std::slice::from_ref(&made));
        assert_eq!(made.shown().reference, "local:deb");
        let opened = bench.images.open("deb").unwrap();
        assert_eq!((opened.image.bytes, opened.efi.as_slice()), (4096, EFI));
        let mode = |file: &str| {
            fs::metadata(bench.images.root.join("deb").join(file))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!((mode(DISK_FILE), mode(EFI_FILE)), (0o400, 0o400));
        bench.images.remove("deb").unwrap();
        let gone = bench.images.open("deb").unwrap_err();
        assert!(matches!(gone, Unusable::Missing(_)), "{gone:?}");
        assert!(gone.message().contains("local images: none"), "{gone:?}");
        for name in ["../deb", "", "Deb"] {
            assert!(bench.images.manifest(name).is_none(), "{name}");
        }
    }

    #[test]
    fn a_disk_or_a_variable_store_that_was_changed_is_refused_also_after_it_was_good() {
        let bench = Bench::new("changed");
        bench.file("deb");
        bench.images.open("deb").unwrap();
        // The same length, other bytes.
        bench.overwrite("deb/disk.img", &[8u8; 4096]);
        let refused = bench.images.open("deb").unwrap_err();
        assert!(refused.message().contains("SHA-256 differs"), "{refused:?}");
        assert!(bench.images.grow("deb", 8192, &mut |_| {}).is_err());
        assert!(!bench.images.manifest("deb").unwrap().growing);
        bench.overwrite("deb/disk.img", &[7u8; 4096]);
        bench.images.open("deb").unwrap();
        bench.overwrite("deb/efi-vars.fd", b"other");
        let refused = bench.images.open("deb").unwrap_err();
        assert!(refused.message().contains("variable store"), "{refused:?}");
    }

    #[test]
    fn a_grown_image_has_the_digest_of_what_it_is_now() {
        let bench = Bench::new("grown");
        let before = bench.file("deb");
        let after = bench.images.grow("deb", 8192, &mut |_| {}).unwrap();
        let mut whole = vec![7u8; 4096];
        whole.resize(8192, 0);
        assert_eq!(after.bytes, 8192);
        assert_eq!(after.sha256, crate::oplog::sha256_hex(&whole));
        assert_eq!(bench.images.open("deb").unwrap().image.bytes, 8192);
        // A verdict that took the disk before it was grown gets no variable
        // store for it.
        assert!(bench.images.efi_beside("deb", &before.sha256).is_err());
        assert_eq!(bench.images.efi_beside("deb", &after.sha256).unwrap(), EFI);
    }

    #[test]
    fn what_a_crash_left_is_finished_undone_or_cleared() {
        let bench = Bench::new("crash");
        let manifest = bench.file("whole");
        // Stopped before the last rename: everything is there.
        let root = &bench.images.root;
        fs::rename(root.join("whole"), root.join(".new-whole")).unwrap();
        // Stopped before the disk was moved: the installation still has it.
        fs::create_dir_all(root.join(".new-half")).unwrap();
        fs::write(root.join(".new-half").join(MANIFEST_FILE), b"{}").unwrap();
        // Stopped while growing.
        bench.file("long");
        let long = root.join("long");
        let growing = Manifest {
            growing: true,
            ..read_manifest(&long).unwrap()
        };
        crate::supervisor::write_json_atomic(&long.join(MANIFEST_FILE), &growing).unwrap();
        fs::set_permissions(long.join(DISK_FILE), fs::Permissions::from_mode(0o600)).unwrap();
        disks::set_length(&long.join(DISK_FILE), 9000 * 512).unwrap();
        assert!(bench.images.open("long").is_err());

        assert_eq!(bench.images.sweep().len(), 3);
        assert_eq!(bench.images.manifest("whole"), Some(manifest));
        bench.images.open("whole").unwrap();
        assert_eq!(bench.images.open("long").unwrap().image.bytes, 4096);
        assert!(!bench.images.exists("half"));
        assert!(bench.images.sweep().is_empty());
        assert_eq!(bench.images.list().len(), 2);
    }

    #[test]
    fn a_name_that_is_taken_leaves_the_disk_where_it_was() {
        let bench = Bench::new("taken");
        let made = bench.file("deb");
        let disk = bench.home.join("other.img");
        fs::write(&disk, b"other").unwrap();
        let again = NewImage {
            name: "deb".to_string(),
            install: "i2".to_string(),
            bytes: 5,
            sha256: String::new(),
            iso: made.iso.clone(),
            cpus: 1,
            memory_mb: 512,
        };
        assert!(bench.images.file(again, &disk, EFI).is_err());
        assert_eq!(fs::read(&disk).unwrap(), b"other");
        assert_eq!(bench.images.manifest("deb"), Some(made));
    }
}
