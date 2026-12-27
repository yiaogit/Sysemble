//! The file systems of the disk that is looked at, mounted for reading only,
//! and a copy that can be written to and is forgotten afterwards.
//!
//! The disk itself was copied for this look. One thing is written to it: what
//! the journal of a file system still holds, when that was not unmounted
//! cleanly, is put in its place first, by the kernel. That is what the system
//! itself finds at its next start; without it the rules would judge files that
//! nobody will ever see again. Nothing on the disk can be executed, no device
//! file on it works, and no program on it has its owner's rights.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use sysemble_audit::Seen;

use super::device::only_readable;
use super::fstab::inside;

const READ_ONLY: libc::c_ulong = libc::MS_RDONLY | GUARDED;
const GUARDED: libc::c_ulong = libc::MS_NODEV | libc::MS_NOSUID | libc::MS_NOEXEC;
/// What may be written into all copies together, in this machine's memory.
const LAYER: &str = "size=512m,mode=0700";
/// Nothing can be laid over a vfat. Up to so many bytes of what is on one are
/// kept in memory instead, for copies that can be written to.
const DOUBLE_MAX: u64 = 128 << 20;
/// Where there is more, so many of its largest files are in each copy as they
/// are: kernels, and initial memory disks.
const AS_THEY_ARE_MAX: usize = 32;
/// The inode of the root of every subvolume of btrfs.
const SUBVOLUME_INODE: u64 = 256;

/// The file systems this machine's kernel can read from a disk.
pub fn readable() -> Vec<String> {
    fs::read_to_string("/proc/filesystems")
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.starts_with("nodev"))
        .map(|line| line.trim().to_string())
        .collect()
}

fn mount(
    source: &str,
    target: &Path,
    kind: &str,
    flags: libc::c_ulong,
    options: &str,
) -> io::Result<()> {
    let text = |bytes: &[u8]| CString::new(bytes).map_err(io::Error::from);
    let (source, target) = (
        text(source.as_bytes())?,
        text(target.as_os_str().as_bytes())?,
    );
    let (kind, options) = (text(kind.as_bytes())?, text(options.as_bytes())?);
    // SAFETY: four strings that end with a zero and outlive the call.
    let done = unsafe {
        libc::mount(
            source.as_ptr(),
            target.as_ptr(),
            kind.as_ptr(),
            flags,
            options.as_ptr().cast(),
        )
    };
    match done {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The directory everything is mounted below. It goes with the last mount;
/// only empty directories are removed.
pub struct Work(PathBuf);

impl Work {
    pub fn new() -> Result<Work, String> {
        let path = std::env::temp_dir().join(format!("sysemble-disk-{}", std::process::id()));
        fs::create_dir_all(&path)
            .map(|()| Work(path))
            .map_err(|error| format!("no directory to mount in: {error}"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let alone = fs::read_dir(self.0.join("alone"));
        for entry in alone.into_iter().flatten().flatten() {
            let _ = fs::remove_dir(entry.path());
        }
        for name in ["alone", "look", "copies", "layer", ""] {
            let _ = fs::remove_dir(self.0.join(name));
        }
    }
}

/// Mounts that go again, the last one first.
#[derive(Default)]
pub struct Mounts(Vec<PathBuf>);

impl Mounts {
    fn add(
        &mut self,
        source: &str,
        target: &Path,
        kind: &str,
        flags: libc::c_ulong,
        options: &str,
    ) -> io::Result<()> {
        mount(source, target, kind, flags, options)?;
        self.0.push(target.to_path_buf());
        // With systemd whatever is mounted in one of them would turn up in all
        // others that show the same file system, and hide what is there.
        let private = libc::MS_PRIVATE | (flags & libc::MS_REC);
        mount("none", target, "none", private, "")
    }

    fn bind(&mut self, source: &Path, target: &Path) -> io::Result<()> {
        self.bind_as(source, target, libc::MS_BIND)
    }

    fn bind_as(&mut self, source: &Path, target: &Path, flags: libc::c_ulong) -> io::Result<()> {
        let source = source
            .to_str()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        self.add(source, target, "none", flags, "")
    }

    fn undo(&mut self) {
        while let Some(target) = self.0.pop() {
            if let Ok(target) = CString::new(target.as_os_str().as_bytes()) {
                // SAFETY: a string that ends with a zero and outlives the call.
                unsafe { libc::umount2(target.as_ptr(), libc::MNT_DETACH) };
            }
        }
    }
}

impl Mounts {
    /// Put something of the system in `root` in its place there. In a copy,
    /// `layer` is where it can be written to, and the number of this one.
    fn place(
        &mut self,
        root: &Path,
        placed: &Placed,
        layer: Option<(&Path, usize)>,
    ) -> Result<(), String> {
        let there = |path: &Path| {
            inside(root, path).ok_or_else(|| format!("`{}` is not there", path.display()))
        };
        match placed {
            Placed::Volume(_) => Err("a file system is not put there this way".to_string()),
            Placed::Again { source, at, whole } => {
                let (from, to) = (there(source)?, there(at)?);
                if from.is_dir() != to.is_dir() {
                    return Err("one of the two is a directory and the other a file".to_string());
                }
                let below = if *whole { libc::MS_REC } else { 0 };
                self.bind_as(&from, &to, libc::MS_BIND | below)
                    .map_err(|error| error.to_string())
            }
            Placed::Layers { layers, at } => {
                let to = there(at)?;
                let layers = layers
                    .iter()
                    .map(|layer| there(layer))
                    .collect::<Result<Vec<PathBuf>, String>>()?;
                let Some(first) = layers.first() else {
                    return Err("it does not say which directories".to_string());
                };
                let names: Vec<&str> = layers.iter().filter_map(|layer| layer.to_str()).collect();
                // These stand between the names, and nothing here needs them
                // in one.
                if names.len() < layers.len() || names.iter().any(|n| n.contains([':', ',', '\\']))
                {
                    return Err("one of its directories has a name that cannot be used".to_string());
                }
                let mut options = format!("lowerdir={}", names.join(":"));
                let mut flags = GUARDED;
                match layer {
                    Some((layer, index)) => {
                        let (upper, work) = to_write_in(layer, index, first)?;
                        let (upper, work) = (upper.display(), work.display());
                        options.push_str(&format!(",upperdir={upper},workdir={work}"));
                    }
                    None => flags = READ_ONLY,
                }
                self.add("overlay", &to, "overlay", flags, &options)
                    .map_err(|error| error.to_string())
            }
        }
    }
}

/// Two directories in `layer`, for what is written into a copy of `top`.
fn to_write_in(layer: &Path, index: usize, top: &Path) -> Result<(PathBuf, PathBuf), String> {
    let (upper, work) = (
        layer.join(format!("{index}-upper")),
        layer.join(format!("{index}-work")),
    );
    fs::create_dir(&upper)
        .and_then(|()| fs::create_dir(&work))
        .and_then(|()| same_rights(top, &upper))
        .map_err(|error| error.to_string())?;
    Ok((upper, work))
}

impl Drop for Mounts {
    fn drop(&mut self) {
        self.undo();
    }
}

/// One file system of the system that is looked at.
#[derive(Debug, Clone)]
struct Volume {
    device: String,
    kind: String,
    /// Where the system has it: `/` or `/boot`.
    at: PathBuf,
    /// Where it is mounted by itself.
    alone: PathBuf,
    /// Why what its journal still holds is not in its place.
    behind: Option<String>,
}

/// Something that was put into the system, in the order in which it was.
#[derive(Debug, Clone)]
enum Placed {
    Volume(Volume),
    /// Another place of the system, once more at `at`.
    Again {
        source: PathBuf,
        at: PathBuf,
        whole: bool,
    },
    /// Directories of the system laid over each other at `at`, the upper
    /// first.
    Layers {
        layers: Vec<PathBuf>,
        at: PathBuf,
    },
}

/// A system, put together from its file systems as it does itself.
pub struct Tree {
    pub root: PathBuf,
    placed: Vec<Placed>,
    /// Where, what kind and with which options its own fstab has them, also
    /// those that are in memory.
    fstab: Vec<(String, String, Vec<String>)>,
    work: PathBuf,
    mounts: Mounts,
}

/// Mounted by itself, without being anywhere in a system yet.
pub struct Alone {
    volume: Volume,
    mounts: Mounts,
}

impl Alone {
    pub fn path(&self) -> &Path {
        &self.volume.alone
    }

    /// Why what was written last before the system stopped is not in it, when
    /// that is so.
    pub fn behind(&self) -> Option<&str> {
        self.volume.behind.as_deref()
    }

    /// Another mount of the same file system, which goes on as that began.
    pub fn after(mut self, first: &Alone) -> Alone {
        self.volume.behind = self.volume.behind.or(first.volume.behind.clone());
        self
    }

    /// The directories at its top that are subvolumes, when it is a btrfs.
    pub fn subvolumes(&self) -> Vec<Subvolume> {
        if self.volume.kind != "btrfs" {
            return Vec::new();
        }
        let mut found: Vec<Subvolume> = fs::read_dir(self.path())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| {
                let its = entry.metadata();
                its.is_ok_and(|its| its.is_dir() && its.ino() == SUBVOLUME_INODE)
            })
            .filter_map(|entry| {
                Some(Subvolume {
                    name: entry.file_name().into_string().ok()?,
                    system: super::fstab::is_system(&entry.path()),
                })
            })
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name));
        found
    }
}

/// A part of a btrfs that can be mounted by itself.
pub struct Subvolume {
    pub name: String,
    /// There is a system in it.
    pub system: bool,
}

impl Subvolume {
    /// Whether these options of an fstab mount it.
    pub fn is_named_in(&self, options: &[String]) -> bool {
        options
            .iter()
            .filter_map(|option| option.strip_prefix("subvol="))
            .any(|name| name.trim_matches('/') == self.name)
    }

    pub fn shown(&self) -> String {
        match self.system {
            true => format!("`{}` (another system)", self.name),
            false => format!("`{}`", self.name),
        }
    }
}

/// Mount one file system for reading only, by itself, in a directory of
/// `work`. What its journal holds is put in its place; if that cannot be done
/// the journal is left alone and [`Alone::behind`] says why. `options` are
/// those the system's own fstab has for it.
pub fn alone(work: &Path, device: &Path, kind: &str, options: &[String]) -> Result<Alone, String> {
    let device = device.to_str().ok_or("its device has no name")?;
    let own = own_options(kind, options);
    let directory = place(work).map_err(|error| error.to_string())?;
    let (always, left_alone) = match kind {
        // One may ask in its superblock for the kernel to panic when it is
        // damaged.
        "ext4" => ("errors=continue", "noload"),
        // Two systems on a disk may be copies of each other, number and all.
        "xfs" => ("nouuid", "norecovery"),
        "f2fs" => ("", "norecovery"),
        "btrfs" => ("", "rescue=nologreplay"),
        _ => ("", ""),
    };
    let with = |parts: &[&str]| {
        let parts: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
        parts.join(",")
    };
    let mut mounts = Mounts::default();
    let mut behind = None;
    let first = mounts.add(device, &directory, kind, READ_ONLY, &with(&[always, &own]));
    if let Err(error) = first {
        if left_alone.is_empty() {
            return Err(error.to_string());
        }
        mounts
            .add(
                device,
                &directory,
                kind,
                READ_ONLY,
                &with(&[always, &own, left_alone]),
            )
            .map_err(|_| error.to_string())?;
        behind = Some(match only_readable(device) {
            true => "the disk cannot be written to".to_string(),
            false => error.to_string(),
        });
    }
    Ok(Alone {
        volume: Volume {
            device: device.to_string(),
            kind: kind.to_string(),
            at: PathBuf::from("/"),
            alone: directory,
            behind,
        },
        mounts,
    })
}

/// A directory for one mount; they are all removed at the end.
fn place(work: &Path) -> io::Result<PathBuf> {
    let all = work.join("alone");
    fs::create_dir_all(&all)?;
    let place = all.join(fs::read_dir(&all)?.count().to_string());
    fs::create_dir(&place)?;
    Ok(place)
}

/// The options of an fstab that change what is seen: which subvolume of a
/// btrfs, and whose the files on a vfat are and who may do what with them,
/// which that file system itself does not know.
fn own_options(kind: &str, options: &[String]) -> String {
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let counts = |option: &&str| match (kind, option.split_once('=')) {
        ("btrfs", Some(("subvol", name))) => !name.is_empty(),
        ("btrfs", Some(("subvolid", number))) => is_number(number),
        ("vfat", Some(("uid" | "gid" | "umask" | "fmask" | "dmask", number))) => is_number(number),
        _ => false,
    };
    let options: Vec<&str> = options.iter().map(String::as_str).filter(counts).collect();
    options.join(",")
}

impl Tree {
    pub fn new(work: &Path, root: Alone) -> Result<Tree, String> {
        let mut tree = Tree {
            root: work.join("look"),
            placed: Vec::new(),
            fstab: Vec::new(),
            work: work.to_path_buf(),
            mounts: Mounts::default(),
        };
        fs::create_dir_all(&tree.root).map_err(|error| error.to_string())?;
        tree.put(Path::new("/"), root)?;
        Ok(tree)
    }

    /// Where a file system is in the system whose journal was left alone, and
    /// why it was.
    pub fn behind(&self) -> Vec<(String, String)> {
        self.placed
            .iter()
            .filter_map(|placed| match placed {
                Placed::Volume(volume) => {
                    let why = volume.behind.clone()?;
                    Some((volume.at.display().to_string(), why))
                }
                Placed::Again { .. } | Placed::Layers { .. } => None,
            })
            .collect()
    }

    /// Whether there is anything in the directory `at`.
    pub fn has_something_at(&self, at: &str) -> bool {
        inside(&self.root, at)
            .and_then(|place| fs::read_dir(place).ok())
            .is_some_and(|mut entries| entries.next().is_some())
    }

    /// Whether there are files below the directory `at`, which what the system
    /// mounts there hides from it: directories with nothing in them are none.
    pub fn has_files_at(&self, at: &str) -> bool {
        const MOST: usize = 10_000;
        let (mut ahead, mut seen) = (Vec::from_iter(inside(&self.root, at)), 0);
        while let Some(directory) = ahead.pop() {
            for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
                seen += 1;
                if seen > MOST || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    return true;
                }
                ahead.push(entry.path());
            }
        }
        false
    }

    /// Put another place of the system at `at`, as a bind mount does; with
    /// `whole` together with what is mounted below it.
    pub fn put_again(&mut self, source: &str, at: &str, whole: bool) -> Result<(), String> {
        let placed = Placed::Again {
            source: PathBuf::from(source),
            at: PathBuf::from(at),
            whole,
        };
        let root = self.root.clone();
        self.mounts.place(&root, &placed, None)?;
        self.placed.push(placed);
        Ok(())
    }

    /// Put directories of the system at `at`, laid over each other, the upper
    /// one first, as an overlay does.
    pub fn put_layers(&mut self, layers: &[String], at: &str) -> Result<(), String> {
        let placed = Placed::Layers {
            layers: layers.iter().map(PathBuf::from).collect(),
            at: PathBuf::from(at),
        };
        let root = self.root.clone();
        self.mounts.place(&root, &placed, None)?;
        self.placed.push(placed);
        Ok(())
    }

    /// Put a file system where the system has it.
    pub fn put(&mut self, at: &Path, alone: Alone) -> Result<(), String> {
        let target = inside(&self.root, at)
            .filter(|target| target.is_dir())
            .ok_or_else(|| format!("`{}` is not there", at.display()))?;
        let mut volume = alone.volume;
        let mut mounts = alone.mounts;
        self.mounts.0.append(&mut mounts.0);
        self.mounts
            .bind(&volume.alone, &target)
            .map_err(|error| error.to_string())?;
        volume.at = at.to_path_buf();
        self.placed.push(Placed::Volume(volume));
        Ok(())
    }

    /// Get ready to make copies of the whole that can be written to.
    pub fn copies(&self) -> Result<Copies<'_>, String> {
        let layer = self.work.join("layer");
        for directory in [&layer, &self.work.join("copies")] {
            fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        let mut mounts = Mounts::default();
        mounts
            .add("layer", &layer, "tmpfs", GUARDED, LAYER)
            .map_err(|error| format!("no memory for a copy: {error}"))?;
        let mut copies = Copies {
            tree: self,
            layer,
            doubles: BTreeMap::new(),
            count: AtomicUsize::new(0),
            limits: Vec::new(),
            _mounts: mounts,
        };
        for (index, placed) in self.placed.iter().enumerate() {
            let Placed::Volume(volume) = placed else {
                continue;
            };
            if volume.kind != "vfat" {
                continue;
            }
            match copies.double(index, &volume.alone) {
                Ok(double) => {
                    copies.doubles.insert(index, double);
                }
                Err(why) => copies.limits.push(format!(
                    "nothing was planted at `{}` for the exam: {why}",
                    volume.at.display()
                )),
            }
        }
        Ok(copies)
    }

    /// For each ext4 how many of its files and directories nobody has found,
    /// in a sentence, when there are any. The file system counts what is in
    /// use itself; files that have several names count once. Whoever loses a
    /// directory on his way finds less than that.
    pub fn not_found(&self, seen: &Seen) -> Vec<String> {
        let volumes = self.placed.iter().filter_map(|placed| match placed {
            Placed::Volume(volume) if volume.kind == "ext4" && volume.behind.is_none() => {
                Some(volume)
            }
            _ => None,
        });
        let says = |volume: &Volume| {
            let its_own = its_own_inodes(volume)?;
            let used = in_use(&volume.alone)?;
            let mut found = seen.numbers_on(fs::metadata(&volume.alone).ok()?.dev());
            self.covered(volume, &mut found);
            let missing = used.saturating_sub(found.len() as u64 + its_own);
            (missing > 0).then(|| {
                format!(
                    "the file system at `{}` says that {used} files and directories are in use, and {missing} of them were not found: nobody knows what is in them",
                    volume.at.display()
                )
            })
        };
        volumes.filter_map(says).collect()
    }

    /// What is on this file system and hidden: below a place where the system
    /// mounts something else, and where the kernel puts its own files.
    fn covered(&self, volume: &Volume, found: &mut BTreeSet<u64>) {
        let real = |at: &Path| {
            let place = inside(&self.root, at)?;
            place.strip_prefix(&self.root).ok().map(Path::to_path_buf)
        };
        let Some(own) = real(&volume.at) else {
            return;
        };
        for placed in &self.placed {
            let at = match placed {
                Placed::Volume(other) if other.at == volume.at => continue,
                Placed::Volume(other) => &other.at,
                Placed::Again { at, .. } | Placed::Layers { at, .. } => at,
            };
            let below = real(at).and_then(|at| at.strip_prefix(&own).ok().map(Path::to_path_buf));
            if let Some(below) = below {
                inodes_in(&volume.alone.join(below), found);
            }
        }
        if own.as_os_str().is_empty() {
            for name in ["proc", "sys", "dev"] {
                inodes_in(&volume.alone.join(name), found);
            }
        }
    }
}

/// The numbers of a directory and of all that is in it, on one file system.
fn inodes_in(directory: &Path, found: &mut BTreeSet<u64>) {
    let Ok(its) = fs::symlink_metadata(directory) else {
        return;
    };
    let mut ahead = vec![directory.to_path_buf()];
    found.insert(its.ino());
    while let Some(directory) = ahead.pop().filter(|_| its.is_dir()) {
        for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.dev() == its.dev() {
                found.insert(meta.ino());
                if meta.is_dir() {
                    ahead.push(entry.path());
                }
            }
        }
    }
}

/// How many inodes a file system says are in use.
fn in_use(place: &Path) -> Option<u64> {
    let place = CString::new(place.as_os_str().as_bytes()).ok()?;
    // SAFETY: a string that ends with a zero, and a zeroed statvfs is a valid
    // one.
    let says = unsafe {
        let mut says: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(place.as_ptr(), &mut says) == 0).then_some(says)?
    };
    says.f_files.checked_sub(says.f_ffree)
}

/// How many inodes of an ext4 are in use that no name leads to: they hold its
/// journal and other things of its own. `None` when nobody can say.
fn its_own_inodes(volume: &Volume) -> Option<u64> {
    let mut block = [0u8; 1024];
    let device = File::open(&volume.device).ok()?;
    device.read_exact_at(&mut block, 1024).ok()?;
    let word = |at: usize| -> u32 {
        block[at..at + 4]
            .iter()
            .rev()
            .fold(0, |all, byte| (all << 8) | u32::from(*byte))
    };
    // Attributes that are too long for their file have an inode of their own.
    const LONG_ATTRIBUTES: u32 = 0x400;
    if word(0x38) & 0xffff != 0xef53 || word(0x60) & LONG_ATTRIBUTES != 0 {
        return None;
    }
    let first = if word(0x4c) == 0 { 11 } else { word(0x54) };
    // Those before the first free one, without the root; and what was given a
    // later number: quotas, and a list of files that are to be deleted.
    let later = [0x240, 0x244, 0x26c, 0x280].map(word);
    let later = later.iter().filter(|number| **number >= first).count();
    Some(u64::from(first.saturating_sub(2)) + later as u64)
}

/// Copies of a system, each a layer over it. What is written into one stays in
/// this machine's memory and goes with it.
pub struct Copies<'a> {
    tree: &'a Tree,
    layer: PathBuf,
    /// The files of a vfat once more, by the number of what was placed.
    doubles: BTreeMap<usize, Double>,
    count: AtomicUsize,
    /// Where nothing can be written, and why.
    pub limits: Vec<String>,
    _mounts: Mounts,
}

/// What is on a vfat, in memory.
struct Double {
    place: PathBuf,
    /// Files that are too large for that: they are empty in there.
    as_they_are: Vec<PathBuf>,
}

/// One of them.
pub struct Fresh {
    pub tree: Tree,
    layer: PathBuf,
}

impl AsRef<Path> for Fresh {
    fn as_ref(&self) -> &Path {
        &self.tree.root
    }
}

impl Drop for Fresh {
    fn drop(&mut self) {
        self.tree.mounts.undo();
        let _ = fs::remove_dir(&self.tree.root);
        // In memory, and nobody has it mounted any more.
        let _ = fs::remove_dir_all(&self.layer);
    }
}

impl Copies<'_> {
    /// The files of a file system in memory, with the owners and rights it
    /// shows. It knows no difference between `a` and `A`; its double does.
    fn double(&self, index: usize, from: &Path) -> Result<Double, String> {
        let mut bytes = 0;
        let mut ahead = vec![PathBuf::new()];
        let mut all = Vec::new();
        while let Some(directory) = ahead.pop() {
            let entries = fs::read_dir(from.join(&directory)).map_err(|error| error.to_string())?;
            for entry in entries {
                let entry = entry.map_err(|error| error.to_string())?;
                let meta = entry.metadata().map_err(|error| error.to_string())?;
                let path = directory.join(entry.file_name());
                if meta.is_dir() {
                    ahead.push(path.clone());
                }
                let length = if meta.is_dir() { 0 } else { meta.len() };
                bytes += length;
                all.push((path, meta.is_dir(), length));
            }
        }
        let mut large: Vec<_> = all.iter().filter(|(_, is_dir, _)| !is_dir).collect();
        large.sort_by_key(|(_, _, length)| std::cmp::Reverse(*length));
        let mut as_they_are = Vec::new();
        for (path, _, length) in large.into_iter().take(AS_THEY_ARE_MAX) {
            if bytes <= DOUBLE_MAX {
                break;
            }
            bytes -= length;
            as_they_are.push(path.clone());
        }
        if bytes > DOUBLE_MAX {
            return Err(format!(
                "nothing can be laid over a vfat, and {bytes} bytes on it are more than are kept in memory"
            ));
        }
        let double = self.layer.join(format!("double-{index}"));
        let done = || -> io::Result<()> {
            fs::create_dir(&double)?;
            same_rights(from, &double)?;
            // A directory comes before what is in it.
            all.sort();
            for (path, is_directory, _) in &all {
                let (from, to) = (from.join(path), double.join(path));
                match is_directory {
                    true => fs::create_dir(&to)?,
                    false if as_they_are.contains(path) => _ = File::create(&to)?,
                    false => _ = fs::copy(&from, &to)?,
                }
                same_rights(&from, &to)?;
            }
            Ok(())
        };
        let mut done = done;
        done().map_err(|error| format!("what is on it cannot be kept in memory: {error}"))?;
        Ok(Double {
            place: double,
            as_they_are,
        })
    }

    /// A new one, in which nothing was written yet.
    pub fn fresh(&self) -> Result<Fresh, String> {
        let number = self.count.fetch_add(1, Ordering::Relaxed).to_string();
        let mut copy = Fresh {
            tree: Tree {
                root: self.tree.work.join("copies").join(&number),
                placed: self.tree.placed.clone(),
                fstab: self.tree.fstab.clone(),
                work: self.tree.work.clone(),
                mounts: Mounts::default(),
            },
            layer: self.layer.join(&number),
        };
        for directory in [&copy.tree.root, &copy.layer] {
            fs::create_dir(directory).map_err(|error| error.to_string())?;
        }
        let (tree, layer) = (&mut copy.tree, &copy.layer);
        for (index, placed) in self.tree.placed.iter().enumerate() {
            let Placed::Volume(volume) = placed else {
                tree.mounts
                    .place(&tree.root, placed, Some((layer, index)))?;
                continue;
            };
            let target = inside(&tree.root, &volume.at)
                .ok_or_else(|| format!("`{}` is not in the copy", volume.at.display()))?;
            let double = self.doubles.get(&index);
            if volume.kind == "vfat" && double.is_none() {
                tree.mounts
                    .bind(&volume.alone, &target)
                    .map_err(|error| error.to_string())?;
                continue;
            }
            let lower = double.map_or(&volume.alone, |double| &double.place);
            let (upper, work) = to_write_in(layer, index, lower)?;
            let options = format!(
                "lowerdir={},upperdir={},workdir={}",
                lower.display(),
                upper.display(),
                work.display()
            );
            tree.mounts
                .add(&volume.device, &target, "overlay", GUARDED, &options)
                .map_err(|error| {
                    format!(
                        "nothing can be laid over `{}`: {error}",
                        volume.at.display()
                    )
                })?;
            for path in double.iter().flat_map(|double| &double.as_they_are) {
                tree.mounts
                    .bind(&volume.alone.join(path), &target.join(path))
                    .map_err(|error| format!("`{}` is not in the copy: {error}", path.display()))?;
            }
        }
        Ok(copy)
    }
}

/// The options of an fstab that show in the list of mounts, as the kernel has
/// them.
const FLAGS: &[(&str, libc::c_ulong)] = &[
    ("ro", libc::MS_RDONLY),
    ("nodev", libc::MS_NODEV),
    ("nosuid", libc::MS_NOSUID),
    ("noexec", libc::MS_NOEXEC),
    ("noatime", libc::MS_NOATIME),
    ("nodiratime", libc::MS_NODIRATIME),
    ("relatime", libc::MS_RELATIME),
];

impl Tree {
    /// Remember a line of the system's fstab.
    pub fn line(&mut self, at: &str, kind: &str, options: &[String]) {
        self.fstab
            .push((at.to_string(), kind.to_string(), options.to_vec()));
    }

    pub fn fstab(&self) -> &[(String, String, Vec<String>)] {
        &self.fstab
    }

    /// Put the list of mounts of process `number` where the system would have
    /// its own, and nothing else of a `/proc`.
    pub fn show_mounts_of(&self, number: u32) -> Result<Mounts, String> {
        let proc = inside(&self.root, "/proc")
            .filter(|proc| proc.is_dir())
            .ok_or("the system has no directory /proc")?;
        let mut mounts = Mounts::default();
        let list = proc.join("mounts");
        mounts
            .add("proc", &proc, "tmpfs", GUARDED, "size=64k")
            .and_then(|()| File::create(&list))
            .and_then(|_| mounts.bind(Path::new(&format!("/proc/{number}/mounts")), &list))
            .map_err(|error| format!("no list of the system's mounts: {error}"))?;
        Ok(mounts)
    }
}

/// Take on the root of a system, and in a list of mounts of this process
/// alone give each file system the options its fstab has for it. What is in
/// memory there is mounted, too; nobody sees it but the list.
pub fn stand_in<'a>(
    root: &Path,
    lines: impl Iterator<Item = (&'a str, &'a str, &'a str)>,
) -> io::Result<()> {
    // SAFETY: takes no memory of ours.
    if unsafe { libc::unshare(libc::CLONE_NEWNS) } != 0 {
        return Err(io::Error::last_os_error());
    }
    mount(
        "none",
        Path::new("/"),
        "",
        libc::MS_REC | libc::MS_PRIVATE,
        "",
    )?;
    // This machine's own options are not the system's; a root without a line
    // has none.
    mount("", root, "", libc::MS_BIND | libc::MS_REMOUNT, "")?;
    for (at, kind, options) in lines {
        let flags = options
            .split(',')
            .filter_map(|option| FLAGS.iter().find(|(name, _)| *name == option))
            .fold(0, |all, (_, flag)| all | flag);
        let Some(target) = inside(root, at).filter(|target| target.is_dir()) else {
            continue;
        };
        // One that is not mounted here cannot be changed; then it is not in
        // the list, as it was not looked at.
        let _ = match kind {
            "tmpfs" => mount("tmpfs", &target, "tmpfs", flags, "size=4k"),
            _ => mount(
                "",
                &target,
                "",
                libc::MS_BIND | libc::MS_REMOUNT | flags,
                "",
            ),
        };
    }
    std::os::unix::fs::chroot(root)?;
    std::env::set_current_dir("/")
}

/// The top of a copy has the owner and the rights of its upper layer.
fn same_rights(from: &Path, to: &Path) -> io::Result<()> {
    let its = fs::metadata(from)?;
    std::os::unix::fs::chown(to, Some(its.uid()), Some(its.gid()))?;
    fs::set_permissions(to, fs::Permissions::from_mode(its.mode() & 0o7777))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_an_fstab_only_what_changes_the_sight_is_taken() {
        let own = |kind: &str, options: &str| {
            let options: Vec<String> = options.split(',').map(str::to_string).collect();
            own_options(kind, &options)
        };
        assert_eq!(
            own("vfat", "rw,umask=0077,uid=1000,gid=audio,shortname=mixed"),
            "umask=0077,uid=1000"
        );
        assert_eq!(own("btrfs", "compress=zstd,subvol=/@home"), "subvol=/@home");
        assert_eq!(own("btrfs", "subvol=,subvolid=256,umask=0"), "subvolid=256");
        assert_eq!(own("ext4", "data=journal,subvol=x,umask=0,suid"), "");
    }

    #[test]
    fn a_subvolume_is_mounted_by_its_whole_name() {
        let home = Subvolume {
            name: "@home".to_string(),
            system: false,
        };
        let named = |option: &str| home.is_named_in(&["noatime".to_string(), option.to_string()]);
        assert!(named("subvol=@home") && named("subvol=/@home"));
        assert!(!named("subvol=@home/me") && !named("subvol=@") && !named("@home"));
    }

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("sysemble-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    /// A system with one more file system in it than its root, of this kind.
    /// The directories stand in for the disks.
    fn with_a_boot_partition(work: &Path, kind: &str) -> Tree {
        for directory in ["disk/boot", "partition/EFI", "look", "copies"] {
            fs::create_dir_all(work.join(directory)).unwrap();
        }
        fs::write(work.join("partition/EFI/kernel"), "k").unwrap();
        let rights = fs::Permissions::from_mode(0o700);
        fs::set_permissions(work.join("partition/EFI"), rights).unwrap();
        let volume = |kind: &str, at: &str, alone: &str| {
            Placed::Volume(Volume {
                device: "none".to_string(),
                kind: kind.to_string(),
                at: PathBuf::from(at),
                alone: work.join(alone),
                behind: None,
            })
        };
        Tree {
            root: work.join("look"),
            placed: vec![
                volume("ext4", "/", "disk"),
                volume(kind, "/boot", "partition"),
            ],
            fstab: Vec::new(),
            work: work.to_path_buf(),
            mounts: Mounts::default(),
        }
    }

    #[test]
    fn what_no_layer_goes_over_is_kept_in_memory_while_it_is_small() {
        let work = scratch("double");
        let tree = with_a_boot_partition(&work, "vfat");
        let layer = work.join("layer");
        fs::create_dir(&layer).unwrap();
        let copies = Copies {
            tree: &tree,
            layer: layer.clone(),
            doubles: BTreeMap::new(),
            count: AtomicUsize::new(0),
            limits: Vec::new(),
            _mounts: Mounts::default(),
        };
        let from = work.join("partition");
        let double = copies.double(1, &from).unwrap();
        assert_eq!(fs::read(double.place.join("EFI/kernel")).unwrap(), b"k");
        let its = fs::metadata(double.place.join("EFI")).unwrap();
        assert_eq!(its.permissions().mode() & 0o7777, 0o700);
        assert!(double.as_they_are.is_empty());
        // Holes count as well: what is copied has none.
        let large = |name: String, length: u64| {
            let file = File::create(from.join(name)).unwrap();
            file.set_len(length).unwrap();
        };
        large("large".to_string(), DOUBLE_MAX + 1);
        let double = copies.double(2, &from).unwrap();
        assert_eq!(double.as_they_are, [Path::new("large")]);
        assert_eq!(fs::metadata(double.place.join("large")).unwrap().len(), 0);
        assert_eq!(fs::read(double.place.join("EFI/kernel")).unwrap(), b"k");
        // So many of them do not fit all the same.
        (0..AS_THEY_ARE_MAX * 2).for_each(|name| large(name.to_string(), DOUBLE_MAX / 16));
        let why = copies.double(3, &from).err().unwrap();
        assert!(why.contains("more than are kept in memory"), "{why}");
        assert!(!layer.join("double-3").exists());
        fs::remove_dir_all(work).unwrap();
    }

    #[test]
    #[ignore = "mounts layers in memory: needs root"]
    fn a_copy_can_be_written_to_everywhere_and_nothing_stays_of_it() {
        let work = scratch("copies");
        let tree = with_a_boot_partition(&work, "vfat");
        let copies = tree.copies().unwrap();
        assert_eq!(copies.limits, [""; 0]);
        let (one, other) = (copies.fresh().unwrap(), copies.fresh().unwrap());
        let root = one.as_ref();
        for path in ["boot/EFI/planted", "etc"] {
            fs::write(root.join(path), "x").unwrap();
        }
        assert_eq!(fs::read(root.join("boot/EFI/kernel")).unwrap(), b"k");
        // Neither the next copy nor the disk knows of it.
        for elsewhere in [other.as_ref().join("boot"), work.join("partition")] {
            assert!(elsewhere.join("EFI/kernel").exists());
            assert!(!elsewhere.join("EFI/planted").exists());
        }
        let root = root.to_path_buf();
        drop(one);
        assert!(!root.exists());
        drop((other, copies));
        assert_eq!(fs::read_dir(work.join("copies")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(work.join("layer")).unwrap().count(), 0);

        // A file that is too large is in each copy as it is, beside what is
        // written there.
        let of_length = |name: &str, length: u64| {
            let file = File::create(work.join("partition").join(name)).unwrap();
            file.set_len(length).unwrap();
        };
        of_length("large", DOUBLE_MAX + 1);
        let copies = tree.copies().unwrap();
        assert_eq!(copies.limits, [""; 0]);
        let copy = copies.fresh().unwrap();
        let boot = copy.as_ref().join("boot");
        assert_eq!(
            fs::metadata(boot.join("large")).unwrap().len(),
            DOUBLE_MAX + 1
        );
        fs::write(boot.join("EFI/planted"), "x").unwrap();
        assert!(!work.join("partition/EFI/planted").exists());
        drop((copy, copies));
        assert_eq!(fs::read_dir(work.join("copies")).unwrap().count(), 0);

        // Where there are too many of them, that is said.
        (0..AS_THEY_ARE_MAX * 2).for_each(|name| of_length(&name.to_string(), DOUBLE_MAX / 16));
        let copies = tree.copies().unwrap();
        assert!(copies.limits[0].contains("nothing was planted at `/boot`"));
        let copy = copies.fresh().unwrap();
        assert!(copy.as_ref().join("boot/large").exists());
        fs::write(copy.as_ref().join("etc"), "x").unwrap();
        drop((copy, copies));
        fs::remove_dir_all(work).unwrap();
    }
}
