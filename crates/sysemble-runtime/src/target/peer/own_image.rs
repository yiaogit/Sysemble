//! The images of the machines the runtime starts for work of its own: the
//! checker of a sealed verdict and the reader of disks. Each is a directory
//! with a manifest and the raw disk it names, built by a recipe under
//! `engine/vm`, and is used only in the version this runtime was written
//! with.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use sysemble_api::Arch;

use crate::supervisor::arch::{named, wrong_image};

/// Which of those images, and what this runtime expects of it.
#[derive(Debug, Clone, Copy)]
pub struct Kind {
    pub name: &'static str,
    /// The same as the recipe's `version`.
    pub version: &'static str,
    /// What the runtime and the program in the machine agree on.
    pub protocol: u64,
    pub manifest_file: &'static str,
    /// The disk the recipe makes; the manifest names it too.
    pub disk_file: &'static str,
    /// Names the directory of an image to use before any other.
    pub dir_env: &'static str,
    /// Where the recipe puts what it builds, below the source tree.
    pub build_dir: &'static str,
    /// An image larger than this is not one.
    pub disk_max: u64,
    /// Whose image it is: `checker`. Also its kind in an archive of images.
    pub machine: &'static str,
}

impl Kind {
    /// `sysemble-checker:1.1.0`: what the image is called.
    pub fn reference(&self) -> String {
        format!("{}:{}", self.name, self.version)
    }

    /// `sysemble-checker-1.1.0`: its directory below `images`.
    pub fn dir_name(&self) -> String {
        format!("{}-{}", self.name, self.version)
    }

    /// What such a directory holds, the manifest first.
    pub fn files(&self) -> [&'static str; 2] {
        [self.manifest_file, self.disk_file]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Disk {
    pub path: String,
    pub size_bytes: u64,
    pub sha256: String,
}

/// The parts of the manifest the runtime goes by; it may say more.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub schema: u64,
    pub name: String,
    pub version: String,
    pub protocol: u64,
    pub arch: String,
    pub disk: Disk,
    /// Only in a reader's, and only in one that was built with OpenSCAP: the
    /// program, and what it can evaluate.
    #[serde(default)]
    pub openscap: Option<Value>,
    #[serde(default)]
    pub content: Option<Value>,
}

/// An image that may be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnImage {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// The image in `dir`, or why there is none to use on a host with the
/// processor `host` (`None`: not known, and not looked at). Whether the disk
/// is the one the manifest names is known once it has been taken and hashed.
pub fn load(kind: &Kind, dir: &Path, host: Option<Arch>) -> Result<OwnImage, String> {
    let (file, machine) = (kind.manifest_file, kind.machine);
    let text =
        std::fs::read(dir.join(file)).map_err(|error| format!("{file} cannot be read: {error}"))?;
    let manifest: Manifest = serde_json::from_slice(&text)
        .map_err(|error| format!("{file} is not a {machine}'s manifest: {error}"))?;
    if manifest.schema != 1 || manifest.name != kind.name || named(&manifest.arch).is_none() {
        return Err(format!("{file} is not a {machine}'s"));
    }
    if let Some(why) = wrong_image(Some(&manifest.arch), host) {
        return Err(why);
    }
    if manifest.version != kind.version || manifest.protocol != kind.protocol {
        return Err(format!(
            "it is version {} (protocol {}), and this runtime uses {} (protocol {})",
            manifest.version, manifest.protocol, kind.version, kind.protocol
        ));
    }
    let disk = &manifest.disk;
    if disk.path.is_empty() || disk.path.starts_with('.') || disk.path.contains('/') {
        return Err("the manifest's disk is not a plain file name".to_string());
    }
    if disk.sha256.len() != 64 || !disk.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("the manifest's digest is not one".to_string());
    }
    let size = std::fs::symlink_metadata(dir.join(&disk.path))
        .map_err(|error| format!("{} is not there: {error}", disk.path))?
        .len();
    if size != disk.size_bytes || size == 0 || size > kind.disk_max || !size.is_multiple_of(512) {
        return Err(format!(
            "{} is {size} bytes, the manifest says {}",
            disk.path, disk.size_bytes
        ));
    }
    Ok(OwnImage {
        dir: dir.to_path_buf(),
        manifest,
    })
}

/// The first of `dirs` with an image to use on `host`, or each with why not.
pub fn find(kind: &Kind, dirs: &[PathBuf], host: Option<Arch>) -> Result<OwnImage, String> {
    let mut reasons = Vec::new();
    for dir in dirs {
        match load(kind, dir, host) {
            Ok(image) => return Ok(image),
            Err(why) => reasons.push(format!("{}: {why}", dir.display())),
        }
    }
    Err(reasons.join("; "))
}
