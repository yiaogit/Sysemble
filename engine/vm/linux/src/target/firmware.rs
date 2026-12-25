//! The UEFI firmware a target starts with. Where it is, and in which form,
//! every distribution says in the descriptions QEMU has defined for that
//! (`docs/interop/firmware.json` in its sources), so no path is written here.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::error::HelperError;

/// The later ones win over the earlier ones, name by name.
const DIRECTORIES: [&str; 2] = ["/usr/share/qemu/firmware", "/etc/qemu/firmware"];

/// An image for one flash chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flash {
    pub path: PathBuf,
    /// `raw` or `qcow2`.
    pub format: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firmware {
    pub code: Flash,
    /// What a new machine's variables are copied from.
    pub variables: Flash,
}

pub fn find() -> Result<Firmware, HelperError> {
    let mut directories: Vec<PathBuf> = DIRECTORIES.iter().map(PathBuf::from).collect();
    let own = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")));
    directories.extend(own.map(|own| own.join("qemu/firmware")));
    find_in(&directories).ok_or_else(|| {
        HelperError::environment(
            "there is no UEFI firmware for a target (OVMF for q35 without Secure Boot); \
             install it: edk2-ovmf, or ovmf on Debian and Ubuntu",
        )
    })
}

/// The first fitting description, in the order of their names.
fn find_in(directories: &[PathBuf]) -> Option<Firmware> {
    let mut descriptions: BTreeMap<OsString, PathBuf> = BTreeMap::new();
    for directory in directories {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|kind| kind == "json") {
                descriptions.insert(entry.file_name(), path);
            }
        }
    }
    descriptions.values().find_map(|path| {
        // An empty one is there to hide its namesake.
        let text = std::fs::read(path).ok()?;
        let found = fitting(&serde_json::from_slice(&text).ok()?)?;
        (found.code.path.is_file() && found.variables.path.is_file()).then_some(found)
    })
}

/// UEFI for an x86_64 q35 machine, from flash, that needs neither System
/// Management Mode nor signed boot loaders.
fn fitting(description: &Value) -> Option<Firmware> {
    let texts = |value: &Value| -> Vec<String> {
        let list = value.as_array().into_iter().flatten();
        list.filter_map(Value::as_str).map(str::to_owned).collect()
    };
    let mapping = &description["mapping"];
    if !texts(&description["interface-types"]).contains(&"uefi".to_owned())
        || mapping["device"] != "flash"
        || !matches!(mapping["mode"].as_str(), None | Some("split"))
    {
        return None;
    }
    let features = texts(&description["features"]);
    if ["requires-smm", "secure-boot", "enrolled-keys"]
        .iter()
        .any(|no| features.iter().any(|feature| feature == no))
    {
        return None;
    }
    let targets = description["targets"].as_array()?;
    let q35 = |machine: &String| machine == "q35" || machine.starts_with("pc-q35-");
    targets
        .iter()
        .find(|one| one["architecture"] == "x86_64" && texts(&one["machines"]).iter().any(q35))?;
    let flash = |value: &Value| {
        Some(Flash {
            path: value["filename"].as_str()?.into(),
            format: value["format"]
                .as_str()
                .filter(|format| matches!(*format, "raw" | "qcow2"))?
                .to_owned(),
        })
    };
    Some(Firmware {
        code: flash(&mapping["executable"])?,
        variables: flash(&mapping["nvram-template"])?,
    })
}

impl Firmware {
    /// Say in `path` which files the machine is started with, for whoever
    /// writes down what it was: where they are is this host's affair.
    pub fn record(&self, path: &Path) -> io::Result<()> {
        let one = |flash: &Flash| json!({"path": flash.path, "format": flash.format});
        let said = json!({"code": one(&self.code), "variables": one(&self.variables)});
        crate::state::replace(path, format!("{said}\n").as_bytes())
    }
}

/// The machine's own variables: kept from one start to the next, and a copy of
/// the template before the first. `true`: they are new.
pub fn prepare_variables(template: &Flash, own: &Path) -> io::Result<bool> {
    if own.is_file() {
        return Ok(false);
    }
    let content = std::fs::read(&template.path)?;
    // Whole or not at all: half a store would never start.
    let partial = own.with_extension("tmp");
    let _ = std::fs::remove_file(&partial);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&partial)?;
    file.write_all(&content)?;
    file.sync_all()?;
    std::fs::rename(&partial, own)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::tests::TempDir;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;

    fn description(directory: &Path, code: &str, features: &[&str]) -> Value {
        json!({
            "interface-types": ["uefi"],
            "mapping": {
                "device": "flash",
                "executable": {"filename": directory.join(code), "format": "raw"},
                "nvram-template": {"filename": directory.join("VARS.fd"), "format": "raw"},
            },
            "targets": [{"architecture": "x86_64", "machines": ["pc-i440fx-*", "pc-q35-*"]}],
            "features": features,
        })
    }

    fn write(path: &Path, value: &Value) {
        std::fs::write(path, value.to_string()).expect("a description");
    }

    #[test]
    fn the_first_one_that_fits_by_name_is_taken() {
        let one = TempDir::new("firmware");
        for file in ["SECURE.fd", "PLAIN.fd", "LATER.fd", "VARS.fd"] {
            std::fs::write(one.0.join(file), file).expect("a firmware");
        }
        let at = |name: &str| one.0.join(name);
        write(
            &at("50-secure.json"),
            &description(&one.0, "SECURE.fd", &["requires-smm", "secure-boot"]),
        );
        write(&at("55-gone.json"), &description(&one.0, "GONE.fd", &[]));
        write(
            &at("60-plain.json"),
            &description(&one.0, "PLAIN.fd", &["acpi-s3"]),
        );
        write(&at("70-later.json"), &description(&one.0, "LATER.fd", &[]));
        std::fs::write(at("10-broken.json"), "{").expect("a broken one");
        std::fs::write(at("README"), "not one").expect("another file");
        let found = find_in(&[one.0.clone(), "/nowhere".into()]).expect("a firmware");
        assert_eq!(found.code.path, at("PLAIN.fd"));
        assert_eq!(found.code.format, "raw");
        assert_eq!(found.variables.path, at("VARS.fd"));

        // An administrator's empty file of the same name takes it away.
        let two = TempDir::new("firmware-etc");
        std::fs::write(two.0.join("60-plain.json"), "").expect("an empty one");
        let found = find_in(&[one.0.clone(), two.0.clone()]).expect("a firmware");
        assert_eq!(found.code.path, at("LATER.fd"));
        assert_eq!(find_in(std::slice::from_ref(&two.0)), None);
    }

    #[test]
    fn what_does_not_fit_is_left_alone() {
        let directory = Path::new("/f");
        let good = description(directory, "CODE.fd", &[]);
        assert!(fitting(&good).is_some());
        for (pointer, value) in [
            ("/interface-types", json!(["bios"])),
            ("/mapping/device", json!("memory")),
            ("/mapping/mode", json!("stateless")),
            ("/mapping/executable/format", json!("vmdk")),
            ("/targets/0/architecture", json!("aarch64")),
            ("/targets/0/machines", json!(["microvm"])),
            ("/features", json!(["enrolled-keys"])),
        ] {
            let mut other = good.clone();
            if pointer == "/mapping/mode" {
                other["mapping"]["mode"] = value;
            } else {
                *other.pointer_mut(pointer).expect(pointer) = value;
            }
            assert_eq!(fitting(&other), None, "{pointer}");
        }
        let mut split = good;
        split["mapping"]["mode"] = json!("split");
        split["mapping"]["executable"]["format"] = json!("qcow2");
        assert_eq!(fitting(&split).expect("it fits").code.format, "qcow2");
    }

    #[test]
    fn variables_are_copied_once_and_belong_to_the_user_alone() {
        let directory = TempDir::new("variables");
        let template = Flash {
            path: directory.0.join("VARS.fd"),
            format: "raw".into(),
        };
        let own = directory.0.join("efi-vars.fd");
        assert!(prepare_variables(&template, &own).is_err());
        assert!(!own.exists());
        std::fs::write(&template.path, "template").expect("a template");
        std::fs::set_permissions(&template.path, std::fs::Permissions::from_mode(0o444))
            .expect("read-only, as installed");
        assert!(prepare_variables(&template, &own).expect("a copy"));
        let mode = own.metadata().expect("the copy").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::write(&own, "changed").expect("the machine writes");
        assert!(!prepare_variables(&template, &own).expect("kept"));
        assert_eq!(std::fs::read_to_string(&own).expect("it"), "changed");
    }

    #[test]
    fn what_was_used_is_written_down() {
        let directory = TempDir::new("firmware-said");
        let flash = |path: &str| Flash {
            path: path.into(),
            format: "raw".into(),
        };
        let used = Firmware {
            code: flash("/f/CODE.fd"),
            variables: flash("/f/VARS.fd"),
        };
        let path = directory.0.join("firmware.json");
        used.record(&path).expect("a record");
        let said: Value = serde_json::from_slice(&std::fs::read(&path).expect("it")).expect("JSON");
        let expected = json!({
            "code": {"path": "/f/CODE.fd", "format": "raw"},
            "variables": {"path": "/f/VARS.fd", "format": "raw"},
        });
        assert_eq!(said, expected);
    }
}
