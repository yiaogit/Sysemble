//! Launch-spec validation and the exact emulator command line (0008 3, 4.2).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::target::error::Failure;

pub const X86_64: &str = "x86_64";
pub const AARCH64: &str = "aarch64";

#[derive(Debug, Clone)]
pub enum MainDisk {
    Disk { path: PathBuf, format: String },
    Cdrom { path: PathBuf },
}

#[derive(Debug, Clone)]
pub enum ExtraDisk {
    Blank { gb: u64 },
    Path { path: PathBuf, format: String },
}

#[derive(Debug, Clone)]
pub struct Nic {
    #[allow(dead_code)] // kept for diagnostics; the host names the network
    pub net: String,
    pub tap: String,
    pub bridge: String,
    pub mac: String,
}

#[derive(Debug, Clone)]
pub struct Launch {
    pub raw: Vec<u8>,
    pub version: u64,
    pub arch: String,
    pub firmware: String,
    pub cpus: u64,
    pub memory_mb: u64,
    pub display: bool,
    /// An absolute pointing device (launch version 3).
    pub pointer: bool,
    pub main: MainDisk,
    pub disks: Vec<ExtraDisk>,
    pub ssh_guest_port: Option<u16>,
    pub ssh_host_port: Option<u16>,
    pub nics: Vec<Nic>,
    pub clock_offset_ms: i64,
}

#[derive(Debug, Clone)]
pub struct Emulator {
    pub binary: PathBuf,
    pub version: String,
    pub machine: String,
    pub accel: String,
    pub argv: Vec<String>,
}

/// Read only the instance and version from a launch document. Used before
/// touching an existing state directory so an instance mismatch is a usage
/// error without destructive cleanup.
pub fn instance_from_raw(raw: &[u8]) -> Result<String, Failure> {
    let value: Value = serde_json::from_slice(raw)
        .map_err(|error| Failure::invalid(format!("launch.json is not valid JSON: {error}")))?;
    let object = value
        .as_object()
        .ok_or_else(|| Failure::invalid("launch.json must be a JSON object"))?;
    if !matches!(
        object.get("version").and_then(Value::as_u64),
        Some(1) | Some(2) | Some(3)
    ) {
        return Err(Failure::invalid("launch.json version must be 1, 2 or 3"));
    }
    string_field(object, "instance")
}

pub fn parse(raw: Vec<u8>) -> Result<Launch, Failure> {
    let value: Value = serde_json::from_slice(&raw)
        .map_err(|error| Failure::invalid(format!("launch.json is not valid JSON: {error}")))?;
    let object = value
        .as_object()
        .ok_or_else(|| Failure::invalid("launch.json must be a JSON object"))?;
    let version = object
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| Failure::invalid("launch.json version must be 1, 2 or 3"))?;
    if !(1..=3).contains(&version) {
        return Err(Failure::invalid("launch.json version must be 1, 2 or 3"));
    }
    // Version 3 is version 2 with a pointing device.
    let pointer = match (version, object.get("pointer")) {
        (3, Some(Value::Bool(true))) => true,
        (3, _) => {
            return Err(Failure::invalid(
                "launch.json version 3 must have pointer: true",
            ))
        }
        (_, None) => false,
        (_, Some(_)) => {
            return Err(Failure::invalid(
                "launch.json pointer is only for version 3",
            ))
        }
    };
    // Everything else about version 3 is version 2; the rest of this tool
    // asks "is it version 2" in many places and gets the same answer.
    let version = if version == 3 { 2 } else { version };
    string_field(object, "instance")?;
    let arch = string_field(object, "arch")?;
    if arch != X86_64 && arch != AARCH64 {
        return Err(Failure::invalid(
            "launch.json arch must be `x86_64` or `aarch64`",
        ));
    }
    let firmware = object
        .get("firmware")
        .map(|value| string_value(value, "firmware"))
        .transpose()?
        .unwrap_or_else(|| "uefi".to_string());
    if firmware != "uefi" && firmware != "bios" {
        return Err(Failure::invalid(
            "launch.json firmware must be `uefi` or `bios`",
        ));
    }
    if arch == AARCH64 && firmware != "uefi" {
        return Err(Failure::invalid(
            "aarch64 launch.json only supports uefi firmware",
        ));
    }
    let cpus = number_field(object, "cpus")?.unwrap_or(2);
    if !(1..=8).contains(&cpus) {
        return Err(Failure::invalid("launch.json cpus must be between 1 and 8"));
    }
    let memory_mb = number_field(object, "memory_mb")?.unwrap_or(2048);
    if memory_mb < 128 {
        return Err(Failure::invalid(
            "launch.json memory_mb must be at least 128",
        ));
    }
    let display = object
        .get("display")
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| Failure::invalid("launch.json display must be a boolean"))
        })
        .transpose()?
        .unwrap_or(true);
    let main = parse_main(object.get("main"))?;
    let disks = parse_extra_disks(object.get("disks"))?;
    let ssh_guest_port = object
        .get("ssh_guest_port")
        .map(|value| {
            let port = value
                .as_u64()
                .ok_or_else(|| Failure::invalid("launch.json ssh_guest_port must be an integer"))?;
            if port == 0 || port > 65_535 {
                return Err(Failure::invalid(
                    "launch.json ssh_guest_port must be between 1 and 65535",
                ));
            }
            Ok(port as u16)
        })
        .transpose()?;
    let mut ssh_host_port = None;
    let mut nics = Vec::new();
    let mut clock_offset_ms = 0i64;
    if version == 2 {
        ssh_host_port = match object.get("ssh_host_port") {
            None => None,
            Some(value) => {
                let port = value.as_u64().ok_or_else(|| {
                    Failure::invalid("launch.json ssh_host_port must be an integer")
                })?;
                if !(2222..=2229).contains(&port) {
                    return Err(Failure::invalid(
                        "launch.json ssh_host_port must be between 2222 and 2229",
                    ));
                }
                Some(port as u16)
            }
        };
        if ssh_guest_port.is_some() != ssh_host_port.is_some() {
            return Err(Failure::invalid(
                "launch.json ssh_host_port is required exactly when ssh_guest_port is given",
            ));
        }
        nics = parse_nics(object.get("nics"))?;
        if let Some(value) = object.get("clock_offset_ms") {
            let offset = value.as_i64().ok_or_else(|| {
                Failure::invalid("launch.json clock_offset_ms must be an integer")
            })?;
            let limit: i64 = 3_155_760_000_000;
            if offset.unsigned_abs() > limit as u64 {
                return Err(Failure::invalid(
                    "launch.json clock_offset_ms must be within 100 years",
                ));
            }
            clock_offset_ms = offset;
        }
    }
    Ok(Launch {
        raw,
        version,
        arch,
        firmware,
        cpus,
        memory_mb,
        display,
        pointer,
        main,
        disks,
        ssh_guest_port,
        ssh_host_port,
        nics,
        clock_offset_ms,
    })
}

fn parse_nics(value: Option<&Value>) -> Result<Vec<Nic>, Failure> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let array = value
        .as_array()
        .ok_or_else(|| Failure::invalid("launch.json nics must be an array"))?;
    if array.len() > 4 {
        return Err(Failure::invalid(
            "launch.json nics must have at most 4 entries",
        ));
    }
    let mut nics = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let object = item.as_object().ok_or_else(|| {
            Failure::invalid(format!("launch.json nics[{index}] must be an object"))
        })?;
        let net = string_field(object, "net")?;
        let tap = string_field(object, "tap")?;
        let bridge = string_field(object, "bridge")?;
        let mac = string_field(object, "mac")?;
        if !valid_interface_name(&tap) || !valid_interface_name(&bridge) {
            return Err(Failure::invalid(format!(
                "launch.json nics[{index}] tap and bridge must match ^sx[a-z0-9-]{{1,13}}$"
            )));
        }
        if !valid_unicast_mac(&mac) {
            return Err(Failure::invalid(format!(
                "launch.json nics[{index}] mac must be a unicast six-octet address"
            )));
        }
        nics.push(Nic {
            net,
            tap,
            bridge,
            mac,
        });
    }
    Ok(nics)
}

fn valid_interface_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("sx") else {
        return false;
    };
    !rest.is_empty()
        && rest.len() <= 13
        && rest
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn valid_unicast_mac(mac: &str) -> bool {
    let parts: Vec<&str> = mac.split(':').collect();
    if parts.len() != 6
        || parts
            .iter()
            .any(|part| part.len() != 2 || !part.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return false;
    }
    let first = u8::from_str_radix(parts[0], 16).unwrap_or(1);
    first & 1 == 0
}

fn string_field(object: &serde_json::Map<String, Value>, name: &str) -> Result<String, Failure> {
    object
        .get(name)
        .ok_or_else(|| Failure::invalid(format!("launch.json is missing {name}")))
        .and_then(|value| string_value(value, name))
}

fn string_value(value: &Value, name: &str) -> Result<String, Failure> {
    value
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| Failure::invalid(format!("launch.json {name} must be a string")))
}

fn number_field(
    object: &serde_json::Map<String, Value>,
    name: &str,
) -> Result<Option<u64>, Failure> {
    match object.get(name) {
        None => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| Failure::invalid(format!("launch.json {name} must be an integer"))),
    }
}

fn parse_main(value: Option<&Value>) -> Result<MainDisk, Failure> {
    let object = value
        .and_then(Value::as_object)
        .ok_or_else(|| Failure::invalid("launch.json main must be an object"))?;
    let path = absolute_path(object.get("path"), "main.path")?;
    let media = object
        .get("media")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::invalid("launch.json main.media must be `disk` or `cdrom`"))?;
    match media {
        "disk" => {
            let format = probe_image(&path)?;
            Ok(MainDisk::Disk { path, format })
        }
        "cdrom" => Ok(MainDisk::Cdrom { path }),
        _ => Err(Failure::invalid(
            "launch.json main.media must be `disk` or `cdrom`",
        )),
    }
}

fn parse_extra_disks(value: Option<&Value>) -> Result<Vec<ExtraDisk>, Failure> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let array = value
        .as_array()
        .ok_or_else(|| Failure::invalid("launch.json disks must be an array"))?;
    let mut disks = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let object = item.as_object().ok_or_else(|| {
            Failure::invalid(format!("launch.json disks[{index}] must be an object"))
        })?;
        if object.contains_key("blank_gb") {
            if object.contains_key("path") {
                return Err(Failure::invalid(format!(
                    "launch.json disks[{index}] has both blank_gb and path"
                )));
            }
            let gb = object
                .get("blank_gb")
                .and_then(Value::as_u64)
                .ok_or_else(|| {
                    Failure::invalid(format!(
                        "launch.json disks[{index}].blank_gb is not an integer"
                    ))
                })?;
            if !(1..=1024).contains(&gb) {
                return Err(Failure::invalid(format!(
                    "launch.json disks[{index}].blank_gb must be between 1 and 1024"
                )));
            }
            disks.push(ExtraDisk::Blank { gb });
        } else if object.contains_key("path") {
            let path = absolute_path(object.get("path"), &format!("disks[{index}].path"))?;
            let format = probe_image(&path)?;
            disks.push(ExtraDisk::Path { path, format });
        } else {
            return Err(Failure::invalid(format!(
                "launch.json disks[{index}] needs blank_gb or path"
            )));
        }
    }
    Ok(disks)
}

fn absolute_path(value: Option<&Value>, field: &str) -> Result<PathBuf, Failure> {
    let text = value
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::invalid(format!("launch.json {field} must be a string")))?;
    if text.is_empty() || text.contains('\0') {
        return Err(Failure::invalid(format!(
            "launch.json {field} must be a non-empty path without NUL"
        )));
    }
    let path = PathBuf::from(text);
    if !path.is_absolute() {
        return Err(Failure::invalid(format!(
            "launch.json {field} must be an absolute path"
        )));
    }
    if !path.exists() {
        return Err(Failure::not_found(format!(
            "launch.json {field} does not exist: {}",
            path.display()
        )));
    }
    if !crate::target::util::is_regular_or_block(&path) {
        return Err(Failure::invalid(format!(
            "launch.json {field} is not a regular file or block device: {}",
            path.display()
        )));
    }
    Ok(path)
}

/// Run `qemu-img info --output=json` and enforce the external-reference rules.
pub fn probe_image(path: &Path) -> Result<String, Failure> {
    let info = qemu_img_json(path)?;
    validate_plain_image(path, &info)?;
    let format = info.get("format").and_then(Value::as_str).ok_or_else(|| {
        Failure::invalid(format!("cannot identify the format of {}", path.display()))
    })?;
    if format != "raw" && format != "qcow2" {
        return Err(Failure::invalid(format!(
            "unsupported image format `{format}` for {}",
            path.display()
        )));
    }
    Ok(format.to_string())
}

fn validate_plain_image(path: &Path, info: &Value) -> Result<(), Failure> {
    if let Some(value) = info.get("format") {
        if value.as_str().is_none() {
            return Err(Failure::invalid(format!(
                "qemu-img did not report a format for {}",
                path.display()
            )));
        }
    }
    for key in ["backing-filename", "full-backing-filename"] {
        if info.get(key).map(|value| !value.is_null()).unwrap_or(false) {
            return Err(Failure::invalid(format!(
                "{} has {key}; backing files are not allowed",
                path.display()
            )));
        }
    }
    if info.get("encrypted").and_then(Value::as_bool) == Some(true) {
        return Err(Failure::invalid(format!(
            "{} is encrypted; encrypted images are not allowed",
            path.display()
        )));
    }
    if info
        .get("format-specific")
        .and_then(|value| value.get("data"))
        .and_then(|value| value.get("data-file"))
        .map(|value| !value.is_null())
        .unwrap_or(false)
    {
        return Err(Failure::invalid(format!(
            "{} has an external data file; external data files are not allowed",
            path.display()
        )));
    }
    Ok(())
}

pub fn qemu_img_json(path: &Path) -> Result<Value, Failure> {
    let program = qemu_img_program()?;
    let output = Command::new(&program)
        .args(["info", "--output=json"])
        .arg(path)
        .output()
        .map_err(|error| {
            Failure::internal(format!(
                "cannot run qemu-img ({}): {error}",
                program.display()
            ))
        })?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(Failure::invalid(format!(
            "qemu-img cannot read {}: {message}",
            path.display()
        )));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| {
        Failure::invalid(format!(
            "qemu-img returned invalid JSON for {}: {error}",
            path.display()
        ))
    })
}

pub fn create_overlay(main: &Path, format: &str, overlay: &Path) -> Result<(), Failure> {
    let program = qemu_img_program()?;
    let output = Command::new(&program)
        .args(["create", "-f", "qcow2", "-b"])
        .arg(main)
        .args(["-F", format])
        .arg(overlay)
        .output()
        .map_err(|error| Failure::internal(format!("cannot run qemu-img: {error}")))?;
    if !output.status.success() {
        return Err(Failure::internal(format!(
            "qemu-img create failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

pub fn create_blank(path: &Path, gb: u64) -> Result<(), Failure> {
    let program = qemu_img_program()?;
    let output = Command::new(&program)
        .args(["create", "-f", "qcow2"])
        .arg(path)
        .arg(format!("{gb}G"))
        .output()
        .map_err(|error| Failure::internal(format!("cannot run qemu-img: {error}")))?;
    if !output.status.success() {
        return Err(Failure::internal(format!(
            "qemu-img create failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

pub fn qemu_img_program() -> Result<PathBuf, Failure> {
    if let Some(value) = std::env::var_os("SYSEMBLE_TARGET_QEMU_IMG") {
        return Ok(PathBuf::from(value));
    }
    find_in_path("qemu-img").ok_or_else(|| Failure::internal("qemu-img was not found in PATH"))
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    for directory in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let candidate = directory.join(name);
        if let Ok(metadata) = fs::metadata(&candidate) {
            if metadata.is_file() && metadata.permissions().mode() & 0o111 != 0 {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn emulator_program(arch: &str) -> Result<PathBuf, Failure> {
    let variable = if arch == X86_64 {
        "SYSEMBLE_TARGET_QEMU_X86_64"
    } else {
        "SYSEMBLE_TARGET_QEMU_AARCH64"
    };
    if let Some(value) = std::env::var_os(variable) {
        return Ok(PathBuf::from(value));
    }
    let name = if arch == X86_64 {
        "qemu-system-x86_64"
    } else {
        "qemu-system-aarch64"
    };
    find_in_path(name).ok_or_else(|| {
        Failure::start_failed(
            format!("emulator `{name}` was not found in PATH"),
            Vec::new(),
        )
    })
}

pub fn emulator_version(binary: &Path) -> Result<String, Failure> {
    let output = Command::new(binary)
        .arg("--version")
        .output()
        .map_err(|error| {
            Failure::start_failed(format!("cannot run the emulator: {error}"), Vec::new())
        })?;
    if !output.status.success() {
        return Err(Failure::start_failed(
            "the emulator did not answer --version",
            crate::target::util::stderr_tail_from_bytes(&output.stderr, 20),
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_version(&text)
        .ok_or_else(|| Failure::start_failed("the emulator did not report a version", Vec::new()))
}

fn parse_version(text: &str) -> Option<String> {
    let line = text.lines().next()?.trim();
    let after = line.find("version ").map(|index| &line[index + 8..])?;
    let token = after
        .split_whitespace()
        .next()?
        .trim_matches(|ch| ch == '(' || ch == ')');
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

pub fn firmware_paths(arch: &str) -> (PathBuf, PathBuf) {
    let (code, vars) = if arch == X86_64 {
        (
            "/usr/share/OVMF/OVMF_CODE_4M.fd",
            "/usr/share/OVMF/OVMF_VARS_4M.fd",
        )
    } else {
        (
            "/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd",
            "/usr/share/AAVMF/AAVMF_VARS.fd",
        )
    };
    if let Some(root) = std::env::var_os("SYSEMBLE_TARGET_FIRMWARE_ROOT") {
        let root = PathBuf::from(root);
        return (
            root.join(code.trim_start_matches('/')),
            root.join(vars.trim_start_matches('/')),
        );
    }
    (PathBuf::from(code), PathBuf::from(vars))
}

/// A path as it goes into one of the emulator's comma-separated option
/// strings. The emulator ends a value at a comma and takes what follows as
/// the next option, so a comma inside a path is written twice; without this
/// a path such as `a.img,readonly=off` would add an option of its own.
fn option_path(path: &Path) -> String {
    path.to_string_lossy().replace(',', ",,")
}

fn push_writable_disk(argv: &mut Vec<String>, number: u64, path: &Path, boot: bool) {
    let node = format!("d{number}");
    argv.push("-blockdev".to_string());
    argv.push(format!(
        "driver=file,node-name={node}-file,filename={}",
        option_path(path)
    ));
    argv.push("-blockdev".to_string());
    argv.push(format!(
        "driver=qcow2,node-name={node}-fmt,file={node}-file"
    ));
    argv.push("-blockdev".to_string());
    argv.push(format!("driver=raw,node-name={node},file={node}-fmt"));
    argv.push("-device".to_string());
    if boot {
        argv.push(format!("virtio-blk-pci,drive={node},bootindex=0"));
    } else {
        argv.push(format!("virtio-blk-pci,drive={node}"));
    }
}

/// The emulator's `-rtc base` value: UTC now plus the offset, truncated to
/// the whole second.
pub fn clock_base(offset_ms: i64, now: SystemTime) -> String {
    let now_ms = match now.duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_millis() as i128,
        Err(error) => -(error.duration().as_millis() as i128),
    };
    let seconds = (now_ms + offset_ms as i128).div_euclid(1000) as i64;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let time = seconds as libc::time_t;
    if unsafe { libc::gmtime_r(&time, &mut tm) }.is_null() {
        return "1970-01-01T00:00:00".to_string();
    }
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

pub fn build_emulator(launch: &Launch, state_dir: &Path, boot: u64) -> Result<Emulator, Failure> {
    let binary = emulator_program(&launch.arch)?;
    let version = emulator_version(&binary)?;
    let machine = match (launch.arch.as_str(), launch.firmware.as_str()) {
        (X86_64, "uefi") => "q35",
        (X86_64, _) => "pc",
        (AARCH64, _) => "virt",
        _ => "pc",
    };
    let mut argv: Vec<String> = Vec::new();
    let program = binary.to_string_lossy().into_owned();
    argv.push(program.clone());
    argv.push("-machine".to_string());
    argv.push(machine.to_string());
    if launch.arch == AARCH64 {
        argv.push("-cpu".to_string());
        argv.push("cortex-a72".to_string());
    }
    argv.push("-accel".to_string());
    argv.push("tcg,thread=multi".to_string());
    argv.push("-m".to_string());
    argv.push(launch.memory_mb.to_string());
    argv.push("-smp".to_string());
    argv.push(launch.cpus.to_string());
    argv.push("-netdev".to_string());
    let mut netdev = "user,id=net0".to_string();
    if launch.version == 2 {
        netdev.push_str(",restrict=on");
    }
    if let Some(port) = launch.ssh_guest_port {
        let host = if launch.version == 2 {
            launch.ssh_host_port.unwrap_or(2222)
        } else {
            2222
        };
        netdev.push_str(&format!(",hostfwd=tcp:127.0.0.1:{host}-:{port}"));
    }
    argv.push(netdev);
    argv.push("-device".to_string());
    argv.push("virtio-net-pci,netdev=net0".to_string());
    if launch.version == 2 {
        for (index, nic) in launch.nics.iter().enumerate() {
            let number = index + 1;
            argv.push("-netdev".to_string());
            argv.push(format!(
                "tap,id=nic{number},ifname={},script=no,downscript=no",
                nic.tap
            ));
            argv.push("-device".to_string());
            argv.push(format!("virtio-net-pci,netdev=nic{number},mac={}", nic.mac));
        }
    }

    if launch.display {
        if launch.arch == X86_64 {
            argv.push("-display".to_string());
            argv.push("none".to_string());
            argv.push("-vga".to_string());
            argv.push("std".to_string());
        } else {
            argv.push("-display".to_string());
            argv.push("none".to_string());
            // A plain framebuffer that the firmware hands over to the kernel.
            // Not virtio-gpu: seen with a real system, its picture ends when
            // the kernel starts unless that kernel has a driver for it, and
            // the kernels of cloud images do not.
            argv.push("-device".to_string());
            argv.push("ramfb".to_string());
            argv.push("-device".to_string());
            argv.push("qemu-xhci".to_string());
            argv.push("-device".to_string());
            argv.push("usb-kbd".to_string());
            // Two keyboards. The firmware reads the USB one; a kernel may
            // have a driver for only one of the two (seen with a real
            // system: a cloud image's kernel had none for USB). Keys go to
            // the one whose driver came up last.
            argv.push("-device".to_string());
            argv.push("virtio-keyboard-pci".to_string());
        }
        if super::state::display_socket_mark(state_dir).is_file() {
            // The emulator's own remote display, on a socket file only: no
            // network port. The workspace's host asks for it; a sealed
            // verifier's never does. It adds no hardware to the target.
            argv.push("-vnc".to_string());
            argv.push(format!(
                "unix:{}",
                super::state::display_socket(state_dir).display()
            ));
        }
        if launch.pointer {
            // An absolute pointing device a kernel without USB drivers also
            // has a driver for (seen with a cloud image: the USB tablet did
            // not appear, this one did).
            argv.push("-device".to_string());
            argv.push("virtio-tablet-pci".to_string());
        }
    } else {
        argv.push("-display".to_string());
        argv.push("none".to_string());
        argv.push("-vga".to_string());
        argv.push("none".to_string());
    }

    let serial_log = state_dir.join("serial").join(format!("boot-{boot}.log"));
    // Output goes straight into the log file; input comes from a named pipe.
    // Not a socket with a log on the side: seen on a real emulator, bytes
    // are written to such a log twice when a connected reader falls behind,
    // and the serial log is what verdicts rest on. Nor is anything lost or
    // stuck this way when whoever writes input goes away (design 0008 §4.2).
    let chardev = format!(
        "file,id=ser,path={},input-path={}",
        option_path(&serial_log),
        option_path(&state_dir.join("serial.in"))
    );
    argv.push("-chardev".to_string());
    argv.push(chardev);
    argv.push("-serial".to_string());
    argv.push("chardev:ser".to_string());

    match &launch.main {
        MainDisk::Disk { .. } => {
            let overlay = state_dir.join("overlay.qcow2");
            if launch.version == 2 {
                push_writable_disk(&mut argv, 0, &overlay, true);
            } else {
                argv.push("-drive".to_string());
                argv.push(format!(
                    "file={},if=none,id=main,format=qcow2",
                    option_path(&overlay)
                ));
                argv.push("-device".to_string());
                argv.push("virtio-blk-pci,drive=main,bootindex=0".to_string());
            }
        }
        MainDisk::Cdrom { path } => {
            argv.push("-drive".to_string());
            argv.push(format!(
                "file={},if=none,id=main,media=cdrom,readonly=on,format=raw",
                option_path(path)
            ));
            argv.push("-device".to_string());
            argv.push("ide-cd,drive=main,bootindex=0".to_string());
        }
    }

    for (index, disk) in launch.disks.iter().enumerate() {
        let number = index + 1;
        let (path, format) = match disk {
            ExtraDisk::Blank { .. } => (
                state_dir.join(format!("disk-{number}.qcow2")),
                "qcow2".to_string(),
            ),
            ExtraDisk::Path { path, format } => (path.clone(), format.clone()),
        };
        if launch.version == 2 && matches!(disk, ExtraDisk::Blank { .. }) {
            push_writable_disk(&mut argv, number as u64, &path, false);
        } else {
            argv.push("-drive".to_string());
            let mut drive = format!(
                "file={},if=none,id=disk{number},format={}",
                option_path(&path),
                format
            );
            if matches!(disk, ExtraDisk::Path { .. }) {
                drive.push_str(",readonly=on");
            }
            argv.push(drive);
            argv.push("-device".to_string());
            argv.push(format!("virtio-blk-pci,drive=disk{number}"));
        }
    }
    if launch.version == 2 {
        argv.push("-device".to_string());
        argv.push("virtio-balloon-pci,id=balloon0".to_string());
    }

    if launch.firmware == "uefi" {
        let (code, vars_template) = firmware_paths(&launch.arch);
        let vars = state_dir.join("vars.fd");
        let _ = vars_template;
        argv.push("-drive".to_string());
        argv.push(format!(
            "if=pflash,format=raw,unit=0,readonly=on,file={}",
            option_path(&code)
        ));
        argv.push("-drive".to_string());
        argv.push(format!(
            "if=pflash,format=raw,unit=1,file={}",
            option_path(&vars)
        ));
    }

    if launch.version == 2 && launch.clock_offset_ms != 0 {
        argv.push("-rtc".to_string());
        argv.push(format!(
            "base={}",
            clock_base(launch.clock_offset_ms, SystemTime::now())
        ));
    }
    argv.push("-qmp".to_string());
    argv.push(format!(
        "unix:{},server=on,wait=off",
        option_path(&state_dir.join("qmp.sock"))
    ));
    argv.push("-monitor".to_string());
    argv.push("none".to_string());
    argv.push("-S".to_string());

    Ok(Emulator {
        binary,
        version,
        machine: machine.to_string(),
        accel: "tcg".to_string(),
        argv,
    })
}

pub fn copy_vars_file(launch: &Launch, state_dir: &Path) -> Result<(), Failure> {
    if launch.firmware != "uefi" {
        return Ok(());
    }
    let (_, vars) = firmware_paths(&launch.arch);
    let target = state_dir.join("vars.fd");
    fs::copy(&vars, &target).map_err(|error| {
        Failure::start_failed(
            format!("cannot copy the UEFI variable template: {error}"),
            Vec::new(),
        )
    })?;
    Ok(())
}

/// Validate an overlay created earlier for a resumed target.
pub fn validate_overlay(overlay: &Path, main: &Path, format: &str) -> Result<(), Failure> {
    let info = qemu_img_json(overlay)?;
    if info.get("format").and_then(Value::as_str) != Some("qcow2") {
        return Err(Failure::invalid(format!(
            "{} is not a qcow2 overlay",
            overlay.display()
        )));
    }
    if info.get("encrypted").and_then(Value::as_bool) == Some(true) {
        return Err(Failure::invalid(format!(
            "{} is encrypted",
            overlay.display()
        )));
    }
    if info
        .get("format-specific")
        .and_then(|value| value.get("data"))
        .and_then(|value| value.get("data-file"))
        .map(|value| !value.is_null())
        .unwrap_or(false)
    {
        return Err(Failure::invalid(format!(
            "{} has an external data file",
            overlay.display()
        )));
    }
    let backing = info
        .get("backing-filename")
        .or_else(|| info.get("full-backing-filename"))
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::invalid(format!("{} has no backing file", overlay.display())))?;
    if backing != main.to_string_lossy() {
        return Err(Failure::invalid(format!(
            "{} points at backing file `{backing}`, not `{}`",
            overlay.display(),
            main.display()
        )));
    }
    if let Some(value) = info.get("backing-filename-format").and_then(Value::as_str) {
        if value != format {
            return Err(Failure::invalid(format!(
                "{} records backing format `{value}`, not `{format}`",
                overlay.display()
            )));
        }
    } else {
        return Err(Failure::invalid(format!(
            "{} does not record its backing format",
            overlay.display()
        )));
    }
    Ok(())
}

pub fn validate_blank_disk(path: &Path) -> Result<(), Failure> {
    let info = qemu_img_json(path)?;
    if info.get("format").and_then(Value::as_str) != Some("qcow2") {
        return Err(Failure::invalid(format!(
            "{} is not a qcow2 disk",
            path.display()
        )));
    }
    validate_plain_image(path, &info)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::clock_base;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn clock_base_truncates_to_whole_seconds_and_keeps_the_sign() {
        let epoch = UNIX_EPOCH;
        assert_eq!(clock_base(0, epoch), "1970-01-01T00:00:00");
        assert_eq!(
            clock_base(0, epoch + Duration::from_millis(1_999)),
            "1970-01-01T00:00:01"
        );
        assert_eq!(
            clock_base(1_001, epoch + Duration::from_millis(999)),
            "1970-01-01T00:00:02"
        );
        assert_eq!(
            clock_base(-2_001, epoch + Duration::from_millis(999)),
            "1969-12-31T23:59:58"
        );
        assert_eq!(
            clock_base(0, epoch + Duration::from_secs(1_000_000_000)),
            "2001-09-09T01:46:40"
        );
    }
}
