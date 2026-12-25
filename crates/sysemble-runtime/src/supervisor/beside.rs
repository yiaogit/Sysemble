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

/// `boot` of the machine record of a peer verdict: the firmware, where it is
/// not the system's own, and the variable store the machine started with, a
/// new one or that of the local image `image_variables` is the digest of. On a
/// Linux host the firmware is unknown when no target was started.
pub(super) fn boot(firmware: Option<&Firmware>, image_variables: Option<&str>) -> String {
    let code = match firmware {
        Some(Firmware { code, .. }) => format!("{code}, "),
        None if cfg!(target_os = "linux") => "firmware unknown, ".to_string(),
        None => String::new(),
    };
    let variables = match (image_variables, firmware) {
        (Some(sha256), _) => of_the_image(sha256),
        (None, Some(Firmware { variables, .. })) => {
            format!("new variable store from {variables}")
        }
        (None, None) => "new variable store".to_string(),
    };
    format!("efi, {code}{variables}")
}

/// Whether `boot` of some evidence says that its machine started with this
/// variable store of a local image, whatever the firmware.
pub(super) fn started_with(boot: &Value, image_variables: &str) -> bool {
    boot.as_str().is_some_and(|boot| {
        boot.strip_suffix(&of_the_image(image_variables))
            .is_some_and(|before| before.starts_with("efi, "))
    })
}

fn of_the_image(sha256: &str) -> String {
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
        let said = boot(say().as_ref(), None);
        assert_eq!(
            said,
            "efi, CODE.fd sha256 5694d08a2e53ffcae0c3103e5ad6f6076abd960eb1f8a56577040bc1028f702b, \
             new variable store from VARS.fd sha256 7af0b3e47c35820fabef69cc542392bd2d0f6e37c349851728f0c683013563ce"
        );
        assert!(!said.contains(&*dir.to_string_lossy()));
        let said = json!(boot(say().as_ref(), Some("abc")));
        assert_eq!(
            said,
            "efi, CODE.fd sha256 5694d08a2e53ffcae0c3103e5ad6f6076abd960eb1f8a56577040bc1028f702b, \
             variable store of the local image, sha256 abc"
        );
        assert!(started_with(&said, "abc"));
        assert!(!started_with(&said, "bc") && !started_with(&said, "abcd"));
        let unknown = json!(boot(None, Some("abc")));
        assert!(started_with(&unknown, "abc"), "{unknown}");
        assert!(!started_with(&json!(boot(None, None)), "abc"));
        assert!(!started_with(&Value::Null, "abc"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
