//! The checker's image: a directory with `sysemble-checker.json` and the raw
//! disk it names (MP2b contract item 5). Built by `engine/vm/checker`.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use sysemble_api::Arch;

use super::PROTOCOL;
use crate::supervisor::arch::{named, wrong_image};

pub const IMAGE_NAME: &str = "sysemble-checker";
/// The version this runtime uses; the same as `engine/vm/checker/version`.
pub const IMAGE_VERSION: &str = "1.1.0";
pub const MANIFEST_FILE: &str = "sysemble-checker.json";
/// Names the directory of an image to use before any other.
pub const IMAGE_DIR_ENV: &str = "SYSEMBLE_CHECKER_IMAGE_DIR";
/// A checker's image is a few tens of megabytes; one of this size is not one.
pub const DISK_MAX: u64 = 1 << 30;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Disk {
    pub path: String,
    pub size_bytes: u64,
    pub sha256: String,
}

/// The parts of the manifest the runtime goes by.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub schema: u64,
    pub name: String,
    pub version: String,
    pub protocol: u64,
    pub arch: String,
    pub disk: Disk,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckerImage {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// The image in `dir`, or why there is none to use on a host with the
/// processor `host` (`None`: not known, and not looked at). Whether the disk
/// is the one the manifest names is known once it has been taken and hashed.
pub fn load(dir: &Path, host: Option<Arch>) -> Result<CheckerImage, String> {
    let text = std::fs::read(dir.join(MANIFEST_FILE))
        .map_err(|error| format!("{MANIFEST_FILE} cannot be read: {error}"))?;
    let manifest: Manifest = serde_json::from_slice(&text)
        .map_err(|error| format!("{MANIFEST_FILE} is not a checker's manifest: {error}"))?;
    if manifest.schema != 1 || manifest.name != IMAGE_NAME || named(&manifest.arch).is_none() {
        return Err(format!("{MANIFEST_FILE} is not a checker's"));
    }
    if let Some(why) = wrong_image(Some(&manifest.arch), host) {
        return Err(why);
    }
    if manifest.version != IMAGE_VERSION || manifest.protocol != PROTOCOL {
        return Err(format!(
            "it is version {} (protocol {}), and this runtime uses {IMAGE_VERSION} (protocol {PROTOCOL})",
            manifest.version, manifest.protocol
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
    if size != disk.size_bytes || size == 0 || size > DISK_MAX || !size.is_multiple_of(512) {
        return Err(format!(
            "{} is {size} bytes, the manifest says {}",
            disk.path, disk.size_bytes
        ));
    }
    Ok(CheckerImage {
        dir: dir.to_path_buf(),
        manifest,
    })
}

/// The first of `dirs` with an image to use on `host`, or each with why not.
pub fn find(dirs: &[PathBuf], host: Option<Arch>) -> Result<CheckerImage, String> {
    let mut reasons = Vec::new();
    for dir in dirs {
        match load(dir, host) {
            Ok(image) => return Ok(image),
            Err(why) => reasons.push(format!("{}: {why}", dir.display())),
        }
    }
    Err(reasons.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn the_version_is_the_recipes() {
        let recipe = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/vm/checker/version");
        assert_eq!(
            std::fs::read_to_string(recipe).unwrap().trim(),
            IMAGE_VERSION
        );
    }

    #[test]
    fn an_image_is_used_only_when_its_manifest_fits_it_and_this_runtime() {
        let dir = std::env::temp_dir().join(format!("sysemble-checker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("checker.img"), [1u8; 1024]).unwrap();
        let good = json!({
            "schema": 1, "name": IMAGE_NAME, "version": IMAGE_VERSION, "protocol": PROTOCOL,
            "arch": "arm64", "kernel": "ignored",
            "disk": {"path": "checker.img", "size_bytes": 1024, "sha256": "a".repeat(64)},
        });
        let load_with = |change: &dyn Fn(&mut Value)| {
            let mut manifest = good.clone();
            change(&mut manifest);
            std::fs::write(dir.join(MANIFEST_FILE), manifest.to_string()).unwrap();
            load(&dir, Some(Arch::Aarch64))
        };
        assert_eq!(load_with(&|_| {}).unwrap().manifest.disk.size_bytes, 1024);
        type Change = &'static dyn Fn(&mut Value);
        let changes: [(&str, Change); 9] = [
            ("an image for x86_64 hosts", &|m| m["arch"] = json!("amd64")),
            ("an image for x86_64 hosts", &|m| {
                m["arch"] = json!("x86_64")
            }),
            ("not a checker's", &|m| m["arch"] = json!("riscv64")),
            ("not a checker's", &|m| m["name"] = json!("sysemble-vm")),
            ("this runtime uses", &|m| m["version"] = json!("0.9.0")),
            ("this runtime uses", &|m| m["protocol"] = json!(99)),
            ("plain file name", &|m| m["disk"]["path"] = json!("../x")),
            ("digest", &|m| m["disk"]["sha256"] = json!("short")),
            ("bytes", &|m| m["disk"]["size_bytes"] = json!(512)),
        ];
        for (word, change) in changes {
            let why = load_with(change).unwrap_err();
            assert!(why.contains(word), "{why}");
        }
        let missing = dir.join("none");
        let dirs = [missing.clone(), dir.clone()];
        let why = find(&dirs, Some(Arch::Aarch64)).unwrap_err();
        assert!(why.contains(&missing.display().to_string()), "{why}");
        load_with(&|_| {}).unwrap();
        assert_eq!(find(&dirs, Some(Arch::Aarch64)).unwrap().dir, dir);
        // The same one on a host of the other kind, and the other one there.
        let why = find(&dirs, Some(Arch::X86_64)).unwrap_err();
        assert!(why.contains("an image for aarch64 hosts, and this one is x86_64"));
        load_with(&|m| m["arch"] = json!("amd64")).unwrap_err();
        assert_eq!(find(&dirs, Some(Arch::X86_64)).unwrap().dir, dir);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
