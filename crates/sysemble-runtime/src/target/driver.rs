//! The driver interface (design 0008 §4, §5.1): one method per subcommand of
//! `sysemble-guest target`.
//!
//! Two things implement it: the real one, which runs the tool inside the
//! virtual machine that hosts the emulator, and a stand-in for tests. The
//! host records which target exists and which one it is; the driver is asked
//! every time whether it is running — what the host remembered from last time
//! is never taken for the present state.

use std::time::Duration;

use sysemble_api::{PointerAction, TargetWindowStatus};

use super::launch::{Instance, LaunchSpec};

/// What a driver says after pointer actions went out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerReceipt {
    /// How many actions went out.
    pub sent: u32,
    /// The size of the screen the positions were measured against.
    pub width: u32,
    pub height: u32,
}

/// Most keys one `keys` call may carry (design 0008 §4.8). A longer text is
/// sent in several calls so that a frame can be taken in between.
pub const KEYS_PER_CALL: usize = 32;

/// The pause between the emulator events of pointer actions, in
/// milliseconds: long enough for a guest to see a press before its release.
pub const POINTER_GAP_MS: u64 = 10;

/// The most lines all the `scroll` actions of one call scroll together.
/// Every line is two events with a pause after each.
pub const SCROLL_LINES_PER_CALL: u32 = 200;

/// Most bytes one `serial-write` call may carry.
pub const SERIAL_WRITE_MAX: usize = 65_536;

/// Default and largest size of one `serial` read.
pub const SERIAL_READ_DEFAULT: u64 = 1_048_576;
pub const SERIAL_READ_MAX: u64 = 16_777_216;

/// Most bytes of one command's output the tool keeps on each stream.
pub const OUTPUT_MAX: u64 = 65_536;
/// Most bytes one copy may move in either direction.
pub const COPY_MAX: u64 = 67_108_864;

/// Pause between two key presses, and how long each is held (contract L6;
/// design 0008 §4.8).
pub const KEY_GAP_MS: u32 = 50;
pub const KEY_HOLD_MS: u32 = 50;

/// What went wrong, as the driver names it. What a method answers for each
/// is decided per method (design 0008 §5.5), not here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverErrorKind {
    /// The call itself was malformed. The host should never send such a call.
    Usage,
    /// The launch description or the request is not acceptable.
    Invalid,
    /// This target does not exist, or a file the launch description refers
    /// to does not.
    NotFound,
    /// The target has to be running for this, and it is stopped.
    NotRunning,
    /// The target has to be stopped or absent for this, and it is running.
    Running,
    /// Running, but the emulator cannot give what was asked right now.
    NotReady,
    /// This kind of machine cannot do this.
    Unsupported,
    /// A lock could not be taken.
    Busy,
    /// The target is reachable, but the shell command it ran refused the
    /// operation (for example `cat` could not read a path).
    Refused,
    /// The subcommand's own time limit ran out.
    Timeout,
    /// The emulator did not come up (only `up`).
    StartFailed,
    /// The state directory's filesystem has no room for what the call
    /// would write (design 0012 §2.7).
    NoSpace,
    /// A save point is not what was recorded when it was taken, or would
    /// not pass the checks made before a restart (design 0012 §2.7).
    Mismatch,
    /// Anything else the driver reports.
    Internal,
    /// The driver's answer was not what this runtime understands. Never
    /// reported by the driver itself; the host says this when it refuses to
    /// believe what came back (design 0008 §5.2).
    Malformed,
    /// The virtual machine could not be reached to run the driver at all.
    Unreachable,
}

impl DriverErrorKind {
    /// The kinds the tool itself reports, with their wire name and the exit
    /// code that goes with it (design 0008 §4.1).
    pub const WIRE: [(DriverErrorKind, &'static str, i32); 15] = [
        (DriverErrorKind::Usage, "usage", 2),
        (DriverErrorKind::Invalid, "invalid", 20),
        (DriverErrorKind::NotFound, "not_found", 21),
        (DriverErrorKind::NotRunning, "not_running", 22),
        (DriverErrorKind::Running, "running", 23),
        (DriverErrorKind::NotReady, "not_ready", 24),
        (DriverErrorKind::Unsupported, "unsupported", 25),
        (DriverErrorKind::Busy, "busy", 26),
        (DriverErrorKind::Timeout, "timeout", 27),
        (DriverErrorKind::StartFailed, "start_failed", 28),
        (DriverErrorKind::Unreachable, "unreachable", 29),
        (DriverErrorKind::Refused, "refused", 30),
        (DriverErrorKind::NoSpace, "no_space", 31),
        (DriverErrorKind::Mismatch, "mismatch", 32),
        (DriverErrorKind::Internal, "internal", 1),
    ];

    /// The kind for a wire name and exit code. Both have to name the same
    /// kind; anything else is not an answer of the tool.
    pub fn from_wire(code: &str, exit_code: i32) -> Option<Self> {
        Self::WIRE
            .iter()
            .find(|(_, name, exit)| *name == code && *exit == exit_code)
            .map(|(kind, _, _)| *kind)
    }
}

/// A failed driver call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverError {
    pub kind: DriverErrorKind,
    /// One sentence for a person. Already cut to length and free of control
    /// characters when it came from the tool.
    pub message: String,
    /// Only with [`DriverErrorKind::StartFailed`]: the last lines of the
    /// emulator's standard error.
    pub stderr_tail: Vec<String>,
    /// How far a call got before it failed: with [`DriverErrorKind::Invalid`]
    /// from `keys`, how many keys had gone out; with
    /// [`DriverErrorKind::Timeout`] from `serial-write`, how many bytes the
    /// target had taken (the rest stays queued for it).
    pub sent: Option<u32>,
}

impl DriverError {
    pub fn new(kind: DriverErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            stderr_tail: Vec::new(),
            sent: None,
        }
    }

    /// The host refusing an answer it does not understand.
    pub fn malformed(what: impl Into<String>) -> Self {
        Self::new(
            DriverErrorKind::Malformed,
            format!(
                "the target driver's answer is not what this runtime understands: {}",
                what.into()
            ),
        )
    }
}

impl std::fmt::Display for DriverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for DriverError {}

/// One login to a target: a user and either a password or a private-key path
/// inside the hosting workspace.
///
/// The password is never part of `Debug`: callers may log a driver call or an
/// error, and none of those may carry it.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub user: String,
    pub secret: LoginSecret,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login")
            .field("user", &self.user)
            .field("secret", &"<redacted>")
            .finish()
    }
}

/// The secret half of a [`Login`].
#[derive(Clone, PartialEq, Eq)]
pub enum LoginSecret {
    Password(String),
    /// Absolute path inside the hosting workspace.
    Key(String),
}

/// What one `exec` reported. Outputs are the last [`OUTPUT_MAX`] bytes of
/// each stream; the counts are the bytes the target wrote and the bytes the
/// tool dropped before the tail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecReport {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_bytes: u64,
    pub stdout_sha256: String,
    pub stderr_bytes: u64,
    pub stderr_sha256: String,
    pub stdout_dropped: u64,
    pub stderr_dropped: u64,
    pub duration_ms: u64,
}

/// What one `put`, `get` or `file_sha256` moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub bytes: u64,
    pub sha256: String,
}

/// Who ended the emulator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitBy {
    /// The target shut itself down, or the emulator exited by itself.
    Itself,
    /// `target down`.
    Down,
    /// A power cut made by a check.
    Cut,
    /// Nobody was there to record it (the hosting machine restarted).
    Unknown,
}

/// How the emulator ended. Exactly one of `code` and `signal` is set, except
/// when `by` is [`ExitBy::Unknown`], where neither is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub by: ExitBy,
}

/// The emulator that was started. Goes into evidence as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmulatorInfo {
    pub binary: String,
    pub version: String,
    pub machine: String,
    pub accel: String,
    pub argv: Vec<String>,
}

/// A target that is now running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpReport {
    pub boot: u32,
    pub pid: u32,
    pub started_at: String,
    pub emulator: EmulatorInfo,
    /// The forwarded SSH port inside the hosting machine, if one was opened.
    pub ssh_port: Option<u16>,
    /// A peer target whose image could not be cloned: the bytes it was
    /// copied with instead (MP contract item 3). `None` otherwise.
    pub disk_copied_bytes: Option<u64>,
}

/// What `status` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusReport {
    /// No such target here.
    Absent,
    Present(PresentStatus),
}

/// A target that exists, running or stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresentStatus {
    pub running: bool,
    pub boot: u32,
    pub pid: Option<u32>,
    pub started_at: String,
    pub stopped_at: Option<String>,
    /// Set exactly when not running.
    pub exit: Option<ExitInfo>,
    /// Length of this boot's serial log.
    pub serial_bytes: u64,
    pub ssh_port: Option<u16>,
    /// The target's own save points, `t1`, `t2`, …
    pub saves: Vec<String>,
    /// Launch version 2 only (design 0008 §8.5), and only while running:
    /// held by the emulator because its storage filled up.
    pub paused: bool,
    /// The balloon's actual size, MiB.
    pub balloon_mb: Option<u64>,
    /// The disks writes to which fail.
    pub disk_errors: Vec<u32>,
    /// Each interface on a named network.
    pub links: Vec<LinkSeen>,
    /// A peer target's window; `None` from every other driver. Its `known`
    /// says whether the helper answered this time: when it did not, the
    /// status is still given, and the window is the last one reported.
    pub window: Option<Box<TargetWindowStatus>>,
}

/// One interface on a named network, as `status` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkSeen {
    /// 1 to 4, the order of the definition's `networks`.
    pub nic: u8,
    pub unplugged: bool,
    /// Whether any conditions are on it (the values are the host's).
    pub conditions: bool,
}

/// What `link` read back (design 0008 §8.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkReport {
    pub nic: u8,
    pub unplugged: bool,
    /// `tc qdisc show` of the tap and the `ifb`, line by line: data only.
    pub qdisc: Vec<String>,
}

/// What a target was before `down`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Was {
    Running,
    Stopped,
    Absent,
}

/// What `down` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownReport {
    /// `true`: nothing is left; `false`: stopped and kept.
    pub now_absent: bool,
    pub was: Was,
    /// How it ended, when it was kept.
    pub exit: Option<ExitInfo>,
}

/// Why `down` is called. It only decides what is recorded as the cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Down,
    Cut,
}

impl StopReason {
    pub fn as_str(self) -> &'static str {
        match self {
            StopReason::Down => "down",
            StopReason::Cut => "cut",
        }
    }
}

/// A piece of one boot's serial log: raw bytes, nothing removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialChunk {
    /// Which boot these bytes belong to. When it differs from the boot the
    /// caller was reading, the target was started again in between and the
    /// caller starts over from offset 0.
    pub boot: u32,
    pub since: u64,
    /// The offset to ask from next time.
    pub next: u64,
    /// The length of the log when it was read. `next < size` means there is
    /// more to fetch.
    pub size: u64,
    pub bytes: Vec<u8>,
}

/// One screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// SHA-256 of `png`, lowercase hexadecimal; checked by the host.
    pub sha256: String,
    pub taken_at: String,
    pub png: Vec<u8>,
}

/// The text buffer of the display: `cols × rows` cells of two bytes each,
/// character first, attribute second. Whether the display is in text mode at
/// all is not the driver's to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBuffer {
    pub cols: u32,
    pub rows: u32,
    pub taken_at: String,
    pub cells: Vec<u8>,
}

/// The most files a save point can hold: the overlay, 32 blank disks and
/// the firmware's variable store (design 0012 §3.1).
pub const SAVE_FILES_MAX: usize = 34;
/// The largest comparison report the host reads back (design 0012 §3.1).
pub const DIFF_REPORT_MAX: u64 = 16 * 1024 * 1024;
/// The time limit handed to `save`, `load` and `diff` (design 0012 §3.1).
pub const SAVE_TIME_LIMIT: Duration = Duration::from_secs(300);

/// At most this many paths are asked about in one `probe`.
pub const PROBE_FILES_MAX: usize = 64;

/// What a path in the workspace is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbedKind {
    /// A regular file, in the end.
    File,
    Dir,
    /// Some part of the path does not exist.
    Missing,
    /// Anything else, a path that leads out of `/work` included.
    Other,
}

/// One answer of `probe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probed {
    pub path: String,
    pub kind: ProbedKind,
    /// A regular file's length.
    pub bytes: u64,
    /// Whether a regular file can be opened for reading.
    pub readable: bool,
}

/// One file of a save point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedFile {
    /// `overlay.qcow2`, `disk-<k>.qcow2` or `vars.fd`.
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

/// What `save` made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// `t1`, `t2`, …
    pub id: String,
    /// How many times the target had been started when it was taken.
    pub boot: u32,
    pub bytes: u64,
    pub files: Vec<SavedFile>,
}

/// What `load` put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    pub id: String,
    pub files: u32,
    pub bytes: u64,
}

/// One method per subcommand of `sysemble-guest target` (design 0008 §4).
///
/// Every call names the target it means; a state directory that carries a
/// different identity is "no such target" — [`StatusReport::Absent`] from
/// `status`, [`Was::Absent`] from `down`, [`DriverErrorKind::NotFound`] from
/// the rest.
pub trait TargetDriver: Send + Sync {
    /// Create and start a new target.
    fn up(&self, launch: &LaunchSpec) -> Result<UpReport, DriverError>;

    /// Start a stopped target again on the disks it has.
    fn resume(&self, instance: &Instance) -> Result<UpReport, DriverError>;

    fn status(&self, instance: &Instance) -> Result<StatusReport, DriverError>;

    /// End the emulator at once — the same thing as cutting the power — and,
    /// unless `keep`, remove everything.
    fn down(
        &self,
        instance: &Instance,
        keep: bool,
        reason: StopReason,
    ) -> Result<DownReport, DriverError>;

    /// Bytes of the current boot's serial log from `since` on, at most
    /// `max_bytes`.
    fn serial(
        &self,
        instance: &Instance,
        since: u64,
        max_bytes: u64,
    ) -> Result<SerialChunk, DriverError>;

    fn frame(&self, instance: &Instance) -> Result<Frame, DriverError>;

    fn textbuf(&self, instance: &Instance) -> Result<TextBuffer, DriverError>;

    /// Press keys, each entry the keys held down together, as the emulator
    /// names them. At most [`KEYS_PER_CALL`] entries. Returns how many went
    /// out.
    fn keys(&self, instance: &Instance, keys: &[Vec<String>]) -> Result<u32, DriverError>;

    /// Send pointer actions, in order. Positions are pixels of the screen
    /// as it is when the call arrives; one outside it refuses the whole
    /// call before anything is sent. At most
    /// [`sysemble_api::POINTER_ACTIONS_MAX`].
    fn pointer(
        &self,
        _instance: &Instance,
        _actions: &[PointerAction],
    ) -> Result<PointerReceipt, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver has no pointing device",
        ))
    }

    /// Write bytes to the serial port as they are. At most
    /// [`SERIAL_WRITE_MAX`]. Returns how many were written.
    fn serial_write(&self, instance: &Instance, bytes: &[u8]) -> Result<u64, DriverError>;

    /// Run one command in the target's login shell. Outputs are cut to their
    /// last [`OUTPUT_MAX`] bytes; a non-zero command exit is not an error.
    fn exec(
        &self,
        _instance: &Instance,
        _login: &Login,
        _command: &str,
        _timeout: Duration,
    ) -> Result<ExecReport, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver cannot reach into its target",
        ))
    }

    /// Copy a file from the hosting workspace into the target.
    fn put(
        &self,
        _instance: &Instance,
        _login: &Login,
        _from_guest_path: &str,
        _to: &str,
        _timeout: Duration,
    ) -> Result<Moved, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver cannot reach into its target",
        ))
    }

    /// Copy a file out of the target into the hosting workspace.
    fn get(
        &self,
        _instance: &Instance,
        _login: &Login,
        _from: &str,
        _to_guest_path: &str,
        _timeout: Duration,
    ) -> Result<Moved, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver cannot reach into its target",
        ))
    }

    /// What each of `files` — paths under the workspace's `/work` — is, as
    /// seen inside the workspace (design 0013 §3.3). Needs no target.
    fn probe(&self, _files: &[String]) -> Result<Vec<Probed>, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver cannot look at the workspace's files",
        ))
    }

    /// A place in the hosting machine where one file can be left for the
    /// host: the name to take it by, and its path in that machine. For
    /// files brought out of a target that are not to land in a shared
    /// directory (a sealed verdict's go into its evidence).
    fn outbox(&self) -> Result<(String, String), DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver has no place to hand a file over",
        ))
    }

    /// Take the file left under `name` (from [`outbox`](Self::outbox)), at
    /// most `max` bytes of it; it is gone from the machine afterwards.
    fn take_out(&self, _name: &str, _max: u64) -> Result<Vec<u8>, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver has no place to hand a file over",
        ))
    }

    /// SHA-256 and length of a file inside the target, without writing it.
    fn file_sha256(
        &self,
        _instance: &Instance,
        _login: &Login,
        _path: &str,
        _timeout: Duration,
    ) -> Result<Moved, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver cannot reach into its target",
        ))
    }

    /// Look at the running target from outside (design 0035). Only a
    /// checker machine can.
    fn look_from_outside(
        &self,
        _instance: &Instance,
        _question: super::outside::Question,
    ) -> Result<sysemble_api::OutsideProbeRecord, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "only the checker machine of a sealed verdict looks at a target from outside",
        ))
    }

    /// Keep a copy of the stopped target's disks as a new save point.
    fn save(&self, _instance: &Instance) -> Result<Saved, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver keeps no save points",
        ))
    }

    /// Put the disks of the save point `id` back in place of the current
    /// ones. Either all of them are replaced or none is.
    fn load(&self, _instance: &Instance, _id: &str) -> Result<Loaded, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver keeps no save points",
        ))
    }

    /// What differs between the save point `from` and the save point `to`,
    /// or the current disks when `to` is `None` (design 0012 §2.5). The
    /// report is data from inside the workspace: checked for its shape, not
    /// believed.
    fn diff(
        &self,
        _instance: &Instance,
        _from: &str,
        _to: Option<&str>,
    ) -> Result<serde_json::Value, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver keeps no save points",
        ))
    }

    /// The driver of another target, called `name`, in the same hosting
    /// machine — for a driver that keeps its targets itself (the stand-in).
    /// `None`: the caller makes one (the real driver: another state
    /// directory).
    fn beside(&self, _name: &str) -> Option<std::sync::Arc<dyn TargetDriver>> {
        None
    }

    /// The socket file in the hosting machine at which this driver's target
    /// serves its remote display while it runs (design 0023 §2). `None`: it
    /// serves none.
    fn display_socket(&self) -> Option<String> {
        None
    }

    /// What `target.status` says of a peer target besides the rest (MP
    /// contract item 7). `None` from every driver but a peer target's, and
    /// from that one when it has no such target.
    fn peer_status(&self, _instance: &Instance) -> Option<sysemble_api::PeerTargetStatus> {
        None
    }

    /// Make named network `net.id` exist in the hosting machine as asked:
    /// what is there decides, what is missing is made (design 0008 §8.4).
    /// Not about any one target; every target's driver can do it.
    fn net_up(&self, _net: &NetUp) -> Result<NetUpReport, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver makes no networks",
        ))
    }

    /// Change interface `nic` of a running target (design 0008 §8.5).
    fn link(
        &self,
        _instance: &Instance,
        _nic: u8,
        _change: &super::change::LinkChange,
    ) -> Result<LinkReport, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver changes no links",
        ))
    }

    /// Make writes to disk `disk` fail, or not. Returns whether they do.
    fn disk_error(&self, _instance: &Instance, _disk: u32, _on: bool) -> Result<bool, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver makes no disk fail",
        ))
    }

    /// Ask the balloon for `mb` MiB (`None`: only read it). Returns its
    /// actual size; does not wait.
    fn balloon(&self, _instance: &Instance, _mb: Option<u64>) -> Result<u64, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver has no balloon",
        ))
    }

    /// Set the clock offset a stopped target starts with next time.
    fn clock(&self, _instance: &Instance, _offset_ms: i64) -> Result<i64, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver moves no clock",
        ))
    }

    /// Connect from the probe of network `id` (design 0008 §8.4).
    fn net_probe(
        &self,
        _id: u8,
        _address: std::net::Ipv4Addr,
        _port: u16,
        _timeout: Duration,
    ) -> Result<super::change::Probe, DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver has no probe",
        ))
    }

    /// Take named network `id` apart; nothing there is not an error.
    /// [`DriverErrorKind::Running`] while a target's interface is on it.
    fn net_down(&self, _id: u8) -> Result<(), DriverError> {
        Err(DriverError::new(
            DriverErrorKind::Unsupported,
            "this driver makes no networks",
        ))
    }
}

/// What `net up` is asked to make (design 0008 §8.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetUp {
    /// 1 to 4: the network's number in the hosting machine.
    pub id: u8,
    pub subnet: sysemble_api::Ipv4Subnet,
    /// The workspace takes the highest address of the subnet.
    pub attach: bool,
}

/// What `net up` found or made. Checked against what was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetUpReport {
    pub bridge: String,
    pub probe: std::net::Ipv4Addr,
    pub workspace: Option<std::net::Ipv4Addr>,
    /// Which of `bridge`, `probe`, `workspace` this call made.
    pub created: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wire_name_and_an_exit_code_must_name_the_same_kind() {
        for (kind, name, exit) in DriverErrorKind::WIRE {
            assert_eq!(DriverErrorKind::from_wire(name, exit), Some(kind));
        }
        assert_eq!(DriverErrorKind::from_wire("busy", 27), None);
        assert_eq!(DriverErrorKind::from_wire("busy", 0), None);
        assert_eq!(DriverErrorKind::from_wire("malformed", 1), None);
        assert_eq!(DriverErrorKind::from_wire("unreachable", 1), None);
        assert_eq!(DriverErrorKind::from_wire("", 1), None);
        // Names and exit codes are each used once.
        for (index, (_, name, exit)) in DriverErrorKind::WIRE.iter().enumerate() {
            for (_, other_name, other_exit) in &DriverErrorKind::WIRE[index + 1..] {
                assert_ne!(name, other_name);
                assert_ne!(exit, other_exit);
            }
            assert_ne!(*exit, 0);
        }
    }
}
