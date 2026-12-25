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

/// The version of the launch description of M2. A target created then is
/// started again from the description it has; the host never writes one.
pub const LAUNCH_VERSION_V1: u32 = 1;

/// The version the host writes from M3 on (design 0008 §8.2).
pub const LAUNCH_VERSION: u32 = 2;

/// Version 2 with a pointing device (MH contract Q2). Written only for a
/// definition that asks for one, so every other target's launch description
/// is what it was.
pub const LAUNCH_VERSION_POINTER: u32 = 3;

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
    /// A peer target's stick that may be written to (design 0031 §6.1).
    /// Never in what the tool in the workspace is given.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub writable: bool,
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
    /// Version 2: the port it is forwarded to inside the hosting machine,
    /// one per target (design 0008 §8.1). Present exactly when
    /// `ssh_guest_port` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_host_port: Option<u16>,
    /// Version 2: the interfaces on named networks, in the definition's
    /// order (always present, maybe empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nics: Option<Vec<LaunchNic>>,
    /// Version 2: how far the hardware clock is ahead of real time, in
    /// milliseconds (always present, 0 without a clock).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_offset_ms: Option<i64>,
    /// Version 3: an absolute pointing device. Present (and `true`) exactly
    /// in version 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<bool>,
}

/// One interface on a named network (design 0008 §8.2). The names of the
/// tap and the bridge are the host's; nothing of the definition is in them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchNic {
    pub net: String,
    pub tap: String,
    pub bridge: String,
    pub mac: String,
}

/// What a launch description takes besides the definition: where the target
/// sits in the hosting machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    /// The target's number, 1 to 8 (design 0008 §8.1).
    pub slot: u8,
    pub nics: Vec<LaunchNic>,
    pub clock_offset_ms: i64,
}

impl Seat {
    /// The seat of a lone target: number 1, no networks, the clock of the
    /// definition taken at `now_ms` (Unix milliseconds).
    pub fn lone(definition: &TargetDefinition, now_ms: i64) -> Seat {
        Seat {
            slot: 1,
            nics: Vec::new(),
            clock_offset_ms: clock_offset_ms(definition, now_ms),
        }
    }
}

/// The milliseconds since the Unix epoch, now.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// How far ahead of real time the hardware clock of a target being created
/// at `now_ms` starts (contract N7.4): `start` minus now, `offset_s`, or 0.
/// The definition has been checked, so `start` parses.
pub fn clock_offset_ms(definition: &TargetDefinition, now_ms: i64) -> i64 {
    match &definition.clock {
        Some(clock) => match (&clock.start, clock.offset_s) {
            (Some(start), _) => sysemble_api::parse_utc_seconds(start)
                .map(|seconds| seconds.saturating_mul(1000).saturating_sub(now_ms))
                .unwrap_or(0),
            (None, Some(seconds)) => seconds.saturating_mul(1000),
            (None, None) => 0,
        },
        None => 0,
    }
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
    seat: &Seat,
) -> LaunchSpec {
    let ssh_guest_port = definition
        .access
        .as_ref()
        .and_then(|access| access.ssh.as_ref())
        .map(|ssh| ssh.port());
    LaunchSpec {
        version: if definition.pointer() {
            LAUNCH_VERSION_POINTER
        } else {
            LAUNCH_VERSION
        },
        instance: instance.clone(),
        arch: definition.written_arch(),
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
                    writable: definition.is_peer() && disk.readonly == Some(false),
                },
                (size, None) => LaunchDisk {
                    blank_gb: Some(size.unwrap_or(1)),
                    path: None,
                    writable: false,
                },
            })
            .collect(),
        ssh_guest_port,
        ssh_host_port: ssh_guest_port.map(|_| super::roster::ssh_host_port_of(seat.slot)),
        nics: Some(seat.nics.clone()),
        clock_offset_ms: Some(seat.clock_offset_ms),
        pointer: definition.pointer().then_some(true),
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
        let launch = translate(
            &definition,
            &fixed(),
            &in_workspace,
            &Seat::lone(&definition, 0),
        );
        assert_eq!(
            serde_json::to_value(&launch).unwrap(),
            json!({
                "version": 2,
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
                "ssh_guest_port": 22,
                "ssh_host_port": 2222,
                "nics": [],
                "clock_offset_ms": 0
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
        let launch = translate(
            &definition,
            &fixed(),
            &|relative| format!("/dev/disk/{relative}"),
            &Seat::lone(&definition, 0),
        );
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
        assert!(value.get("ssh_host_port").is_none(), "{value}");

        let with_port = self::definition(json!({
            "apiVersion": "sysemble.dev/target/v1",
            "image": "disk.img",
            "arch": "x86_64",
            "firmware": "bios",
            "access": {"ssh": {"user": "u", "key": "keys/id", "port": 2200}}
        }));
        let launch = translate(
            &with_port,
            &fixed(),
            &in_workspace,
            &Seat::lone(&with_port, 0),
        );
        assert_eq!(launch.firmware, Firmware::Bios);
        assert_eq!(launch.ssh_guest_port, Some(2200));
    }

    #[test]
    fn a_launch_description_with_an_unknown_field_is_not_read() {
        let plain = definition(json!({
            "apiVersion": "sysemble.dev/target/v1",
            "image": "disk.img",
            "arch": "x86_64"
        }));
        let mut value = serde_json::to_value(translate(
            &plain,
            &fixed(),
            &in_workspace,
            &Seat::lone(&plain, 0),
        ))
        .unwrap();
        value["extra"] = json!(1);
        assert!(serde_json::from_value::<LaunchSpec>(value).is_err());
    }

    #[test]
    fn a_pointing_device_is_version_3_and_nothing_else_changes() {
        let seat = Seat {
            slot: 1,
            nics: Vec::new(),
            clock_offset_ms: 0,
        };
        let plain = json!({
            "apiVersion": "sysemble.dev/target/v1", "image": "out/disk.img", "arch": "x86_64"
        });
        let mut pointing = plain.clone();
        pointing["pointer"] = json!(true);
        let mut explicit_off = plain.clone();
        explicit_off["pointer"] = json!(false);

        let without = serde_json::to_value(translate(
            &definition(plain),
            &fixed(),
            &in_workspace,
            &seat,
        ))
        .unwrap();
        // A definition without the switch, or with it off, is described
        // exactly as before: version 2 and no such field at all.
        assert_eq!(without["version"], 2);
        assert!(without.get("pointer").is_none(), "{without}");
        assert_eq!(
            without,
            serde_json::to_value(translate(
                &definition(explicit_off),
                &fixed(),
                &in_workspace,
                &seat
            ))
            .unwrap()
        );

        let with = definition(pointing);
        assert!(with.problems().is_empty(), "{:?}", with.problems());
        let mut with =
            serde_json::to_value(translate(&with, &fixed(), &in_workspace, &seat)).unwrap();
        assert_eq!(with["version"], 3);
        assert_eq!(with["pointer"], true);
        // Apart from those two it is the same description.
        with["version"] = json!(2);
        with.as_object_mut().unwrap().remove("pointer");
        assert_eq!(with, without);

        // No display, no pointing device.
        let blind = definition(json!({
            "apiVersion": "sysemble.dev/target/v1", "image": "out/disk.img", "arch": "x86_64",
            "display": false, "pointer": true
        }));
        assert!(
            blind
                .problems()
                .iter()
                .any(|problem| problem.starts_with("pointer:")),
            "{:?}",
            blind.problems()
        );
    }

    #[test]
    fn a_seat_with_networks_and_a_clock_goes_into_version_2() {
        let definition = definition(json!({
            "apiVersion": "sysemble.dev/target/v2",
            "image": "out/disk.img",
            "arch": "x86_64",
            "access": {"ssh": {"user": "dev", "key": "keys/id"}},
            "networks": [{"name": "lan"}, {"name": "wan", "mac": "52:54:00:aa:bb:01"}],
            "clock": {"start": "2030-01-01T00:00:00Z"}
        }));
        assert!(
            definition.problems().is_empty(),
            "{:?}",
            definition.problems()
        );
        // 2026-12-06T12:00:00Z
        let now = 1_796_558_400_000;
        let seat = Seat {
            slot: 3,
            nics: vec![
                LaunchNic {
                    net: "lan".into(),
                    tap: "sxt-3-1".into(),
                    bridge: "sxb-2".into(),
                    mac: definition.mac_on("client", "lan").unwrap(),
                },
                LaunchNic {
                    net: "wan".into(),
                    tap: "sxt-3-2".into(),
                    bridge: "sxb-1".into(),
                    mac: definition.mac_on("client", "wan").unwrap(),
                },
            ],
            clock_offset_ms: clock_offset_ms(&definition, now),
        };
        let launch = translate(&definition, &fixed(), &in_workspace, &seat);
        let value = serde_json::to_value(&launch).unwrap();
        assert_eq!(value["version"], 2);
        assert_eq!(value["ssh_host_port"], 2224);
        assert_eq!(value["nics"][1]["mac"], "52:54:00:aa:bb:01");
        assert_eq!(value["nics"][0]["tap"], "sxt-3-1");
        assert_eq!(value["clock_offset_ms"], 1_893_456_000_000_i64 - now);
        assert_eq!(serde_json::from_value::<LaunchSpec>(value).unwrap(), launch);
    }

    #[test]
    fn the_clock_offset_is_start_minus_now_or_the_offset_or_nothing() {
        let with = |clock: serde_json::Value| {
            definition(json!({
                "apiVersion": "sysemble.dev/target/v2",
                "image": "disk.img",
                "arch": "x86_64",
                "clock": clock
            }))
        };
        assert_eq!(clock_offset_ms(&with(json!({"offset_s": -60})), 5), -60_000);
        assert_eq!(
            clock_offset_ms(&with(json!({"start": "1970-01-01T00:01:00Z"})), 1_000),
            59_000
        );
        let none = definition(json!({
            "apiVersion": "sysemble.dev/target/v1",
            "image": "disk.img",
            "arch": "x86_64"
        }));
        assert_eq!(clock_offset_ms(&none, 123), 0);
    }
}
