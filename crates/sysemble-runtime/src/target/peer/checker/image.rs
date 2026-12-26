//! The checker's image: a directory with `sysemble-checker.json` and the raw
//! disk it names (MP2b contract item 5). Built by `engine/vm/checker`.

use std::path::{Path, PathBuf};

use sysemble_api::Arch;

use super::super::own_image::{self, Kind};
pub use super::super::own_image::{Disk, Manifest, OwnImage as CheckerImage};
use super::PROTOCOL;

pub const IMAGE_NAME: &str = "sysemble-checker";
/// The version this runtime uses; the same as `engine/vm/checker/version`.
pub const IMAGE_VERSION: &str = "1.1.0";
pub const MANIFEST_FILE: &str = "sysemble-checker.json";
/// Names the directory of an image to use before any other.
pub const IMAGE_DIR_ENV: &str = "SYSEMBLE_CHECKER_IMAGE_DIR";
/// A checker's image is a few tens of megabytes; one of this size is not one.
pub const DISK_MAX: u64 = 1 << 30;

pub const KIND: Kind = Kind {
    name: IMAGE_NAME,
    version: IMAGE_VERSION,
    protocol: PROTOCOL,
    manifest_file: MANIFEST_FILE,
    disk_file: "checker.img",
    dir_env: IMAGE_DIR_ENV,
    build_dir: "engine/vm/checker/build",
    disk_max: DISK_MAX,
    machine: "checker",
};

/// See [`own_image::load`].
pub fn load(dir: &Path, host: Option<Arch>) -> Result<CheckerImage, String> {
    own_image::load(&KIND, dir, host)
}

/// See [`own_image::find`].
pub fn find(dirs: &[PathBuf], host: Option<Arch>) -> Result<CheckerImage, String> {
    own_image::find(&KIND, dirs, host)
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
