//! `state.json`: what the runtime reads to tell which process serves a machine
//! and how it ended. Written atomically, always with every field.

use std::io::{self, Write};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// The guest's SSH port, as the runtime expects to read it. The host reaches it
/// through `ssh_socket`.
const SSH_PORT: u16 = 22;

/// The helper's own life, not the guest's: pausing does not change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lifecycle {
    Starting,
    Running,
    Stopped,
    Failed,
    Crashed,
}

impl Lifecycle {
    pub fn as_str(self) -> &'static str {
        match self {
            Lifecycle::Starting => "starting",
            Lifecycle::Running => "running",
            Lifecycle::Stopped => "stopped",
            Lifecycle::Failed => "failed",
            Lifecycle::Crashed => "crashed",
        }
    }
}

/// How a machine that was told to stop ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ending {
    pub reason: &'static str,
    /// The guest powered off by itself within the time it was given.
    pub graceful: bool,
    /// The whole teardown, resuming a paused machine included.
    pub millis: u64,
}

/// Everything the helper tells about itself. One value lives as long as the
/// helper; `state.json`, the events and the replies are all made from it.
#[derive(Debug, Clone)]
pub struct Record {
    pub state: Lifecycle,
    pub ready: bool,
    pub paused: bool,
    pub guest_ip: Option<Ipv4Addr>,
    /// Only while there is a machine that has one.
    pub ssh_socket: Option<PathBuf>,
    /// What the user should know about this start though it worked. The runtime
    /// shows them as they are.
    pub warnings: Vec<String>,
    /// `None` while the machine lives, and after a failure.
    pub ending: Option<Ending>,
    pub error: Option<String>,
    serial_log: PathBuf,
    boot_id: String,
    started_at: String,
}

impl Record {
    pub fn new(serial_log: PathBuf) -> io::Result<Self> {
        Ok(Self {
            state: Lifecycle::Starting,
            ready: false,
            paused: false,
            guest_ip: None,
            ssh_socket: None,
            warnings: Vec::new(),
            ending: None,
            error: None,
            serial_log,
            boot_id: new_boot_id()?,
            started_at: utc_now(),
        })
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let mut bytes = serde_json::to_vec_pretty(&self.to_json())?;
        bytes.push(b'\n');
        replace(path, &bytes)
    }

    /// The fixed fields are always there, as `null` where there is nothing to
    /// say yet; only `error`, `ssh_socket` and `warnings` come and go.
    fn to_json(&self) -> Value {
        let ending = self.ending.as_ref();
        let mut object = self.identity();
        object.insert("ready".into(), json!(self.ready));
        object.insert("paused".into(), json!(self.paused));
        object.insert(
            "stop_reason".into(),
            json!(ending.map(|ending| ending.reason)),
        );
        object.insert(
            "shutdown_graceful".into(),
            json!(ending.map(|ending| ending.graceful)),
        );
        object.insert(
            "shutdown_ms".into(),
            json!(ending.map(|ending| ending.millis)),
        );
        if let Some(error) = &self.error {
            object.insert("error".into(), json!(error));
        }
        Value::Object(object)
    }

    /// What `serve` prints once the guest is ready; as an event of the control
    /// channel it also carries `"event":"ready"`.
    pub fn ready_object(&self, name: &str) -> Map<String, Value> {
        let mut object = self.identity();
        object.insert("name".into(), json!(name));
        object
    }

    fn identity(&self) -> Map<String, Value> {
        let mut object = Map::new();
        object.insert("state".into(), json!(self.state.as_str()));
        object.insert("pid".into(), json!(std::process::id()));
        object.insert("boot_id".into(), json!(self.boot_id));
        object.insert(
            "guest_ip".into(),
            json!(self
                .guest_ip
                .map(|address| address.to_string())
                .unwrap_or_default()),
        );
        object.insert("ssh_port".into(), json!(SSH_PORT));
        object.insert(
            "serial_log".into(),
            json!(self.serial_log.to_string_lossy()),
        );
        object.insert("started_at".into(), json!(self.started_at));
        if let Some(socket) = &self.ssh_socket {
            object.insert("ssh_socket".into(), json!(socket.to_string_lossy()));
        }
        if !self.warnings.is_empty() {
            object.insert("warnings".into(), json!(self.warnings));
        }
        object
    }
}

/// Upper case, as the macOS helper writes it; the runtime only compares it.
pub(crate) fn new_boot_id() -> io::Result<String> {
    let text = std::fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    Ok(text.trim().to_ascii_uppercase())
}

pub(crate) fn utc_now() -> String {
    utc(now())
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// `2026-12-25T10:11:12Z`.
fn utc(seconds: i64) -> String {
    let seconds = seconds as libc::time_t;
    // SAFETY: a `tm` of zeros is valid, and both pointers are to live values.
    let parts = unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::gmtime_r(&seconds, &mut parts);
        parts
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        parts.tm_year + 1900,
        parts.tm_mon + 1,
        parts.tm_mday,
        parts.tm_hour,
        parts.tm_min,
        parts.tm_sec
    )
}

/// Put `bytes` in the place of `path` in one step: a reader sees the old file
/// or the new one, and a failure leaves the old one and nothing else.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
    let result = std::fs::File::create(&temporary)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| std::fs::rename(&temporary, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::tests::TempDir;

    fn record() -> Record {
        Record::new("/状态/logs/serial.log".into()).expect("a record")
    }

    fn keys(value: &Value) -> Vec<&str> {
        value
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect()
    }

    const FIXED: [&str; 12] = [
        "boot_id",
        "guest_ip",
        "paused",
        "pid",
        "ready",
        "serial_log",
        "shutdown_graceful",
        "shutdown_ms",
        "ssh_port",
        "started_at",
        "state",
        "stop_reason",
    ];

    #[test]
    fn a_new_record_has_every_field_and_null_for_what_has_not_happened() {
        let value = record().to_json();
        assert_eq!(keys(&value), FIXED);
        for field in ["stop_reason", "shutdown_graceful", "shutdown_ms"] {
            assert_eq!(value[field], Value::Null, "{field}");
        }
        assert_eq!(value["state"], "starting");
        assert_eq!(value["pid"], std::process::id());
        assert_eq!(value["guest_ip"], "");
        assert_eq!(value["ssh_port"], 22);
        assert_eq!(value["serial_log"], "/状态/logs/serial.log");
        assert_eq!(value["ready"], false);
        assert_eq!(value["paused"], false);
    }

    #[test]
    fn the_socket_the_error_and_warnings_are_there_only_when_there_are_any() {
        let mut record = record();
        record.ssh_socket = Some("/run/user/1000/sysemble/ab.ssh".into());
        record.error = Some("it broke".into());
        record.warnings = vec!["It works, but slowly.".into()];
        let value = record.to_json();
        assert_eq!(value["ssh_socket"], "/run/user/1000/sysemble/ab.ssh");
        assert_eq!(value["error"], "it broke");
        assert_eq!(value["warnings"], json!(["It works, but slowly."]));
        assert_eq!(keys(&value).len(), FIXED.len() + 3);
    }

    #[test]
    fn an_ending_fills_the_three_fields() {
        let mut record = record();
        record.state = Lifecycle::Stopped;
        record.ending = Some(Ending {
            reason: "stdin-eof",
            graceful: false,
            millis: 1234,
        });
        let value = record.to_json();
        assert_eq!(value["state"], "stopped");
        assert_eq!(value["stop_reason"], "stdin-eof");
        assert_eq!(value["shutdown_graceful"], false);
        assert_eq!(value["shutdown_ms"], 1234);
    }

    #[test]
    fn the_ready_object_has_the_macos_fields() {
        let mut record = record();
        record.state = Lifecycle::Running;
        record.guest_ip = Some(Ipv4Addr::new(192, 168, 64, 200));
        let value = Value::Object(record.ready_object("dev"));
        assert_eq!(
            keys(&value),
            [
                "boot_id",
                "guest_ip",
                "name",
                "pid",
                "serial_log",
                "ssh_port",
                "started_at",
                "state"
            ]
        );
        assert_eq!(value["guest_ip"], "192.168.64.200");
        assert_eq!(value["name"], "dev");
    }

    #[test]
    fn every_boot_has_its_own_upper_case_uuid() {
        let one = new_boot_id().expect("an id");
        assert_ne!(one, new_boot_id().expect("another id"));
        let groups: Vec<usize> = one.split('-').map(str::len).collect();
        assert_eq!(groups, [8, 4, 4, 4, 12]);
        assert!(one
            .chars()
            .all(|c| c == '-' || c.is_ascii_digit() || ('A'..='F').contains(&c)));
    }

    #[test]
    fn times_are_utc_to_the_second() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(1_709_210_096), "2024-02-29T12:34:56Z");
    }

    #[test]
    fn the_file_is_replaced_and_nothing_else_is_left() {
        let directory = TempDir::new("state");
        let path = directory.0.join("state.json");
        let mut record = record();
        record.write(&path).expect("the first");
        record.state = Lifecycle::Running;
        record.write(&path).expect("the second");
        let text = std::fs::read_to_string(&path).expect("the file");
        let value: Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(value["state"], "running");
        assert!(text.contains("\n  \"boot_id\""), "readable: {text}");
        assert!(!text.contains("\\/"), "slashes as they are: {text}");
        assert_eq!(std::fs::read_dir(&directory.0).expect("a list").count(), 1);
    }

    #[test]
    fn a_failed_write_leaves_nothing_behind() {
        let directory = TempDir::new("state-failure");
        // A directory cannot be replaced by a file, whoever runs the test.
        let path = directory.0.join("state.json");
        std::fs::create_dir(&path).expect("a directory in the way");
        record().write(&path).expect_err("must fail");
        assert_eq!(std::fs::read_dir(&directory.0).expect("a list").count(), 1);
        record()
            .write(&directory.0.join("missing/state.json"))
            .expect_err("no such directory");
    }
}
