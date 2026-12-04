//! The launch description handed to the in-guest driver (design 0008 §3).
//!
//! A definition says what is wanted; a launch description says where things
//! are inside the virtual machine the emulator runs in. Passwords and keys
//! are not part of it: starting a target does not need them.

use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sysemble_api::TargetDefinition;
/// The two types of a launch description that the definition already has.
pub use sysemble_api::{Arch, Firmware};

/// The only version of the launch description there is.
pub const LAUNCH_VERSION: u32 = 1;

/// Where the target's SSH port is forwarded to inside the hosting virtual
/// machine (loopback only).
pub const HOST_SSH_PORT: u16 = 2222;

/// Which target this is: 32 lowercase hexadecimal digits, made by the host
/// each time a target is created. The driver treats a state directory that
/// carries a different one as "no such target", so a directory brought back
/// by restoring the workspace's disk is never taken for the current target.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Instance(String);

impl Instance {
    /// A new, unpredictable-enough identity. It only has to be unique, not
    /// secret: the operating system's randomness when it can be read, and in
    /// any case the time, the process and a counter.
    pub fn generate() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let mut hasher = Sha256::new();
        let mut random = [0u8; 16];
        if let Ok(mut source) = std::fs::File::open("/dev/urandom") {
            use std::io::Read;
            let _ = source.read_exact(&mut random);
        }
        hasher.update(random);
        hasher.update(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .to_le_bytes(),
        );
        hasher.update(std::process::id().to_le_bytes());
        hasher.update(COUNTER.fetch_add(1, Ordering::SeqCst).to_le_bytes());
        let digest = hasher.finalize();
        let mut text = String::with_capacity(32);
        for byte in &digest[..16] {
            text.push_str(&format!("{byte:02x}"));
        }
        Instance(text)
    }

    /// Accepts exactly 32 lowercase hexadecimal digits.
    pub fn parse(text: &str) -> Option<Self> {
        (text.len() == 32
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
        .then(|| Instance(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Instance {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Instance::parse(&text).ok_or_else(|| "not 32 lowercase hexadecimal digits".to_string())
    }
}

impl From<Instance> for String {
    fn from(instance: Instance) -> String {
        instance.0
    }
}

impl std::fmt::Display for Instance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// How the main image is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Media {
    /// A disk; the target writes to an overlay on top of it.
    Disk,
    /// A read-only optical drive the target starts from.
    Cdrom,
}

/// The main image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MainImage {
    pub path: String,
    pub media: Media,
}

/// One extra disk: either `{"blank_gb": N}` or `{"path": "…"}`. An existing
/// image is always attached as a read-only disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchDisk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blank_gb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// `launch.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchSpec {
    pub version: u32,
    pub instance: Instance,
    pub arch: Arch,
    pub firmware: Firmware,
    pub cpus: u32,
    pub memory_mb: u64,
    pub display: bool,
    pub main: MainImage,
    pub disks: Vec<LaunchDisk>,
    /// The port of the SSH service inside the target. Present only when the
    /// definition gives SSH access; only then is a port forwarded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_guest_port: Option<u16>,
}

/// Whether the main image is an optical image. Only the file name decides
/// (contract L4, amendment 4): it ends in `.iso`, in any letter case. The
/// contents are not looked at — one file can be both a valid optical image
/// and a valid disk, and where a target starts from must not depend on what
/// an image says about itself.
pub fn media_of(image: &str) -> Media {
    let name = image.rsplit('/').next().unwrap_or(image);
    let is_iso = name.len() > 4
        && name
            .get(name.len() - 4..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".iso"));
    if is_iso {
        Media::Cdrom
    } else {
        Media::Disk
    }
}

/// Turn a definition into a launch description. `place` maps a path the
/// definition gives (relative to the workspace's `/work`) to where that file
/// is in the virtual machine the emulator will run in.
///
/// The definition must already have been checked
/// ([`TargetDefinition::problems`]); this does not check it again.
pub fn translate(
    definition: &TargetDefinition,
    instance: &Instance,
    place: &dyn Fn(&str) -> String,
) -> LaunchSpec {
    LaunchSpec {
        version: LAUNCH_VERSION,
        instance: instance.clone(),
        arch: definition.arch,
        firmware: definition.firmware(),
        cpus: definition.cpus(),
        memory_mb: definition.memory_mb(),
        display: definition.display(),
        main: MainImage {
            path: place(&definition.image),
            media: media_of(&definition.image),
        },
        disks: definition
            .disks
            .iter()
            .map(|disk| match (&disk.size_gb, &disk.image) {
                (_, Some(image)) => LaunchDisk {
                    blank_gb: None,
                    path: Some(place(image)),
                },
                (size, None) => LaunchDisk {
                    blank_gb: Some(size.unwrap_or(1)),
                    path: None,
                },
            })
            .collect(),
        ssh_guest_port: definition
            .access
            .as_ref()
            .and_then(|access| access.ssh.as_ref())
            .map(|ssh| ssh.port()),
    }
}

/// Where a path of the definition is inside a workspace.
pub fn in_workspace(relative: &str) -> String {
    format!("/work/{relative}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn definition(value: serde_json::Value) -> TargetDefinition {
        serde_json::from_value(value).expect("a definition")
    }

    fn fixed() -> Instance {
        Instance::parse("5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5f").unwrap()
    }

    #[test]
    fn an_instance_is_32_lowercase_hex_digits_and_nothing_else() {
        let made = Instance::generate();
        assert!(Instance::parse(made.as_str()).is_some(), "{made}");
        assert_ne!(Instance::generate(), Instance::generate());
        for bad in [
            "",
            "5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5",
            "5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5f0",
            "5F0C2A9E7B1D4C3A8E6F0A1B2C3D4E5F",
            "5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5g",
            "../../../../../../../../etc/pass",
        ] {
            assert!(Instance::parse(bad).is_none(), "{bad}");
            assert!(
                serde_json::from_value::<Instance>(json!(bad)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn only_the_file_name_of_the_main_image_decides_optical_or_disk() {
        for (image, media) in [
            ("out/install.iso", Media::Cdrom),
            ("out/INSTALL.ISO", Media::Cdrom),
            ("install.Iso", Media::Cdrom),
            ("out/disk.img", Media::Disk),
            ("out/disk.qcow2", Media::Disk),
            ("images.iso/disk.img", Media::Disk),
            ("out/disk.iso.img", Media::Disk),
            ("out/iso", Media::Disk),
            ("out/.iso", Media::Disk),
            ("out/diskiso", Media::Disk),
        ] {
            assert_eq!(media_of(image), media, "{image}");
        }
    }

    #[test]
    fn the_contract_example_becomes_the_documented_launch_description() {
        let definition = definition(json!({
            "apiVersion": "sysemble.dev/target/v1",
            "image": "out/disk.img",
            "arch": "x86_64",
            "disks": [
                {"size_gb": 8},
                {"image": "out/seed.iso", "readonly": true}
            ],
            "access": {"ssh": {"user": "root", "password": "not-in-the-launch"}}
        }));
        assert!(
            definition.problems().is_empty(),
            "{:?}",
            definition.problems()
        );
        let launch = translate(&definition, &fixed(), &in_workspace);
        assert_eq!(
            serde_json::to_value(&launch).unwrap(),
            json!({
                "version": 1,
                "instance": "5f0c2a9e7b1d4c3a8e6f0a1b2c3d4e5f",
                "arch": "x86_64",
                "firmware": "uefi",
                "cpus": 2,
                "memory_mb": 2048,
                "display": true,
                "main": {"path": "/work/out/disk.img", "media": "disk"},
                "disks": [
                    {"blank_gb": 8},
                    // An existing image stays a disk whatever it is called.
                    {"path": "/work/out/seed.iso"}
                ],
                "ssh_guest_port": 22
            })
        );
        let text = serde_json::to_string(&launch).unwrap();
        assert!(!text.contains("not-in-the-launch"), "{text}");
        assert!(!text.contains("root"), "{text}");
        // What was written reads back as the same thing.
        assert_eq!(serde_json::from_str::<LaunchSpec>(&text).unwrap(), launch);
    }

    #[test]
    fn everything_the_definition_sets_is_carried_and_no_ssh_means_no_port() {
        let definition = definition(json!({
            "apiVersion": "sysemble.dev/target/v1",
            "image": "out/netinst.iso",
            "arch": "aarch64",
            "cpus": 4,
            "memory_mb": 512,
            "display": false,
            "access": {"serial": {"user": "root", "password": ""}}
        }));
        let launch = translate(&definition, &fixed(), &|relative| {
            format!("/dev/disk/{relative}")
        });
        assert_eq!(launch.arch, Arch::Aarch64);
        assert_eq!(launch.firmware, Firmware::Uefi);
        assert_eq!(
            (launch.cpus, launch.memory_mb, launch.display),
            (4, 512, false)
        );
        assert_eq!(launch.main.media, Media::Cdrom);
        assert_eq!(launch.main.path, "/dev/disk/out/netinst.iso");
        assert!(launch.disks.is_empty());
        assert_eq!(launch.ssh_guest_port, None);
        let value = serde_json::to_value(&launch).unwrap();
        assert!(value.get("ssh_guest_port").is_none(), "{value}");

        let with_port = self::definition(json!({
            "apiVersion": "sysemble.dev/target/v1",
            "image": "disk.img",
            "arch": "x86_64",
            "firmware": "bios",
            "access": {"ssh": {"user": "u", "key": "keys/id", "port": 2200}}
        }));
        let launch = translate(&with_port, &fixed(), &in_workspace);
        assert_eq!(launch.firmware, Firmware::Bios);
        assert_eq!(launch.ssh_guest_port, Some(2200));
    }

    #[test]
    fn a_launch_description_with_an_unknown_field_is_not_read() {
        let mut value = serde_json::to_value(translate(
            &definition(json!({
                "apiVersion": "sysemble.dev/target/v1",
                "image": "disk.img",
                "arch": "x86_64"
            })),
            &fixed(),
            &in_workspace,
        ))
        .unwrap();
        value["extra"] = json!(1);
        assert!(serde_json::from_value::<LaunchSpec>(value).is_err());
    }
}
