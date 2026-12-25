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

/// `boot` of the machine record of a peer verdict. On a Linux host the
/// firmware is unknown when no target was started.
pub(super) fn boot(firmware: Option<&Firmware>) -> String {
    match firmware {
        Some(Firmware { code, variables }) => {
            format!("efi, {code}, new variable store from {variables}")
        }
        None if cfg!(target_os = "linux") => {
            "efi, firmware unknown, new variable store".to_string()
        }
        None => "efi, new variable store".to_string(),
    }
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
        let said = boot(say().as_ref());
        assert_eq!(
            said,
            "efi, CODE.fd sha256 5694d08a2e53ffcae0c3103e5ad6f6076abd960eb1f8a56577040bc1028f702b, \
             new variable store from VARS.fd sha256 7af0b3e47c35820fabef69cc542392bd2d0f6e37c349851728f0c683013563ce"
        );
        assert!(!said.contains(&*dir.to_string_lossy()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
