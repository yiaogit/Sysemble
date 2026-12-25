//! What a machine beside the emulator is made of on this host, for the
//! evidence of a verdict (MP2 contract item 9).

use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// How such a machine's disk is attached: through the host's cache, and what
/// a flush of the guest's becomes.
pub(super) const DISK: &str = if cfg!(target_os = "linux") {
    "virtio-blk cached+fdatasync"
} else {
    "virtio-blk cached+fsync"
};

/// A peer target's keyboard.
pub(super) const KEYBOARD: &str = if cfg!(target_os = "linux") {
    "ps/2"
} else {
    "usb"
};

/// Where the Linux helper says which firmware it started a target with. The
/// Mac's has the system's, which goes by the system's version.
const FIRMWARE_FILE: &str = "firmware.json";
/// Firmware for a virtual machine is a few megabytes.
const FIRMWARE_MAX: u64 = 64 << 20;

/// A target's firmware on a Linux host: two files of the distribution's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Firmware {
    code: String,
    variables: String,
}

impl Firmware {
    /// That of the machine whose directory is `dir`, as its helper has just
    /// said. The digests are of the files as they are now.
    pub(super) fn used(dir: &Path) -> Option<Self> {
        let said = read(&dir.join(FIRMWARE_FILE), 64 * 1024)?;
        let said: Value = serde_json::from_slice(&said).ok()?;
        Some(Self {
            code: described(&said["code"])?,
            variables: described(&said["variables"])?,
        })
    }
}

/// `boot` of the machine record of a peer verdict. `local`: the digest of the
/// variable store of the local image it started from (design 0031 §6.2);
/// without one the store was new. On a Linux host the firmware is unknown when
/// no target was started.
pub(super) fn boot(firmware: Option<&Firmware>, local: Option<&str>) -> String {
    let (code, template) = match firmware {
        Some(Firmware { code, variables }) => (format!("{code}, "), format!(" from {variables}")),
        None if cfg!(target_os = "linux") => ("firmware unknown, ".to_string(), String::new()),
        None => Default::default(),
    };
    match local {
        Some(sha256) => format!("efi, {code}{}", store_of_a_local_image(sha256)),
        None => format!("efi, {code}new variable store{template}"),
    }
}

/// Whether `boot` in a verdict's evidence says that its machine started with
/// the variable store of a local image that has this digest.
pub(super) fn started_with(boot: &Value, sha256: &str) -> bool {
    boot.as_str()
        .is_some_and(|boot| boot.ends_with(&format!(", {}", store_of_a_local_image(sha256))))
}

fn store_of_a_local_image(sha256: &str) -> String {
    format!("variable store of the local image, sha256 {sha256}")
}

/// The file's name, not where it is: that may name a user.
fn described(flash: &Value) -> Option<String> {
    let path = Path::new(flash["path"].as_str()?);
    let digest = Sha256::digest(read(path, FIRMWARE_MAX)?);
    let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(format!(
        "{} sha256 {digest}",
        path.file_name()?.to_string_lossy()
    ))
}

fn read(path: &Path, most: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(most + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= most).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_firmware_is_told_by_name_and_digest_and_never_by_its_place() {
        let dir = std::env::temp_dir().join(format!("sysemble-beside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Firmware::used(&dir), None);
        std::fs::write(dir.join("CODE.fd"), "code").unwrap();
        let say = || {
            let one = |name: &str| json!({"path": dir.join(name), "format": "raw"});
            let said = json!({"code": one("CODE.fd"), "variables": one("VARS.fd")});
            std::fs::write(dir.join(FIRMWARE_FILE), said.to_string()).unwrap();
            Firmware::used(&dir)
        };
        // Half of it is none of it.
        assert_eq!(say(), None);
        std::fs::write(dir.join("VARS.fd"), "variables").unwrap();
        let used = say();
        let said = boot(used.as_ref(), None);
        assert_eq!(
            said,
            "efi, CODE.fd sha256 5694d08a2e53ffcae0c3103e5ad6f6076abd960eb1f8a56577040bc1028f702b, \
             new variable store from VARS.fd sha256 7af0b3e47c35820fabef69cc542392bd2d0f6e37c349851728f0c683013563ce"
        );
        assert!(!said.contains(&*dir.to_string_lossy()));
        // From a local image it is that one's store, whichever the firmware.
        for firmware in [used.as_ref(), None] {
            let said = json!(boot(firmware, Some("abc")));
            assert!(started_with(&said, "abc"), "{said}");
            assert!(!started_with(&said, "abd") && !started_with(&said, "bc"));
        }
        assert!(!started_with(&json!(said), "abc"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
