//! The reader's image: a directory with `sysemble-reader.json` and the raw
//! disk it names (AU contract item 7). Built by `engine/vm/reader`.

use sysemble_api::{ApiError, ErrorCode};

use super::super::own_image::Kind;
pub use super::super::own_image::OwnImage as ReaderImage;
use super::PROTOCOL;

pub const IMAGE_NAME: &str = "sysemble-reader";
/// The version this runtime uses; the same as `engine/vm/reader/version`.
pub const IMAGE_VERSION: &str = "1.0.0";
pub const MANIFEST_FILE: &str = "sysemble-reader.json";
/// Names the directory of an image to use before any other.
pub const IMAGE_DIR_ENV: &str = "SYSEMBLE_READER_IMAGE_DIR";
/// What makes one.
pub const BUILD_SCRIPT: &str = "engine/vm/reader/build-reader.sh";
/// Even with OpenSCAP and all its content an image is well below this.
pub const DISK_MAX: u64 = 4 << 30;

pub const KIND: Kind = Kind {
    name: IMAGE_NAME,
    version: IMAGE_VERSION,
    protocol: PROTOCOL,
    manifest_file: MANIFEST_FILE,
    disk_file: "reader.img",
    dir_env: IMAGE_DIR_ENV,
    build_dir: "engine/vm/reader/build",
    disk_max: DISK_MAX,
    machine: "reader",
};

/// Whether the image was built with OpenSCAP and something for it to
/// evaluate. The rules of the tool itself are in every image.
pub fn has_openscap(image: &ReaderImage) -> bool {
    image.manifest.openscap.is_some() && image.manifest.content.is_some()
}

/// Rules of others have to pass, and this image cannot evaluate any: said
/// before anything starts, since no look with it could come to a `pass`.
pub fn refuse_must_pass(image: &ReaderImage) -> Result<(), ApiError> {
    if has_openscap(image) {
        return Ok(());
    }
    Err(ApiError::new(
        ErrorCode::SysembleHostUnsupported,
        format!(
            "openscap.must_pass: the reader's image in {} was built without OpenSCAP, so none of its rules can pass",
            image.dir.display()
        ),
    )
    .with_next(format!(
        "build one with it: {BUILD_SCRIPT} --with-openscap; or leave `must_pass` out"
    )))
}

#[cfg(test)]
mod tests {
    use super::super::super::own_image::{find, load};
    use super::*;
    use serde_json::{json, Value};
    use std::path::Path;
    use sysemble_api::Arch;

    /// Where the recipe is in the same tree, the two agree.
    #[test]
    fn the_version_is_the_recipes() {
        let recipe = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/vm/reader/version");
        if let Ok(version) = std::fs::read_to_string(recipe) {
            assert_eq!(version.trim(), IMAGE_VERSION);
        }
    }

    #[test]
    fn a_manifest_may_say_more_or_nothing_of_openscap() {
        let dir = std::env::temp_dir().join(format!("sysemble-reader-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("reader.img"), [1u8; 1024]).unwrap();
        let good = json!({
            "schema": 1, "name": IMAGE_NAME, "version": IMAGE_VERSION, "protocol": PROTOCOL,
            "arch": "arm64",
            "disk": {"path": "reader.img", "size_bytes": 1024, "sha256": "a".repeat(64)},
        });
        let load_with = |change: &dyn Fn(&mut Value)| {
            let mut manifest = good.clone();
            change(&mut manifest);
            std::fs::write(dir.join(MANIFEST_FILE), manifest.to_string()).unwrap();
            load(&KIND, &dir, Some(Arch::Aarch64))
        };
        // The smallest there is: every rule of the tool's own, no OpenSCAP.
        let plain = load_with(&|_| {}).unwrap();
        assert!(!has_openscap(&plain));
        let refusal = refuse_must_pass(&plain).unwrap_err();
        assert_eq!(refusal.code, ErrorCode::SysembleHostUnsupported);
        assert!(refusal.next.unwrap().contains("--with-openscap"));
        // One that says what else is in it.
        let full = load_with(&|manifest| {
            manifest["filesystems"] = json!(["ext4", "squashfs"]);
            manifest["openscap"] = json!({"version": "1.4.2"});
            manifest["content"] = json!([{"file": "ssg-debian12-ds.xml"}]);
            manifest["kernel"] = json!("6.12");
        })
        .unwrap();
        assert!(has_openscap(&full));
        refuse_must_pass(&full).unwrap();
        // The program without anything to evaluate is of no use either.
        let empty = load_with(&|manifest| manifest["openscap"] = json!({})).unwrap();
        assert!(!has_openscap(&empty));
        // The checker's is not a reader's.
        let why = load_with(&|manifest| manifest["name"] = json!("sysemble-checker")).unwrap_err();
        assert!(why.contains("is not a reader's"), "{why}");
        let why = load_with(&|manifest| manifest["version"] = json!("0.1.0")).unwrap_err();
        assert!(why.contains("this runtime uses"), "{why}");
        let why = find(&KIND, &[dir.join("none")], None).unwrap_err();
        assert!(why.contains(MANIFEST_FILE), "{why}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
