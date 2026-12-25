//! A stand-in driver: one target kept in memory (design 0008 §5.1); the
//! other targets of the same pretend machine are stand-ins of their own
//! ([`FakeTarget::beside`]), and the machine's named networks are shared.
//!
//! It lets everything above the driver — the state machine, waiting, stage
//! rules, the check executor — be tested without an emulator. A test decides
//! what the "target" prints on its serial port, what its screen shows and
//! when it exits; the stand-in answers the driver calls the way the real tool
//! is specified to.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::driver::{
    DownReport, DriverError, DriverErrorKind, EmulatorInfo, ExecReport, ExitBy, ExitInfo, Frame,
    LinkReport, LinkSeen, Loaded, Login, LoginSecret, Moved, NetUp, NetUpReport, PointerReceipt,
    PresentStatus, Probed, ProbedKind, Saved, SavedFile, SerialChunk, StatusReport, StopReason,
    TargetDriver, TextBuffer, UpReport, Was, COPY_MAX, KEYS_PER_CALL, OUTPUT_MAX, SERIAL_READ_MAX,
    SERIAL_WRITE_MAX,
};
use super::launch::{Instance, LaunchSpec, Media, HOST_SSH_PORT};
use super::wire::{TEXTBUF_BYTES, TEXTBUF_COLS, TEXTBUF_ROWS};
use crate::oplog::now_timestamp;
use sysemble_api::Arch;
use sysemble_api::Firmware;
use sysemble_api::PointerAction;

/// Where the fake's outbox is, in its pretend hosting machine.
const OUTBOX_DIR: &str = "/run/sysemble/target";

struct Machine {
    launch: LaunchSpec,
    boot: u32,
    running: bool,
    started_at: String,
    stopped_at: Option<String>,
    exit: Option<ExitInfo>,
    serial: Vec<u8>,
    frame: Option<(u32, u32, Vec<u8>)>,
    textbuf: Vec<u8>,
    /// The save points: for each number, the files the disk held then.
    saves: BTreeMap<u32, BTreeMap<String, Vec<u8>>>,
    /// What goes with the emulator: set while it runs, gone when it ends.
    live: Live,
}

/// What a running emulator has that a stopped one does not (design 0008
/// §8.5): its interfaces' state, the disks that fail, the balloon.
#[derive(Default)]
struct Live {
    /// By interface: unplugged, and how many `netem` queues it has.
    links: BTreeMap<u8, (bool, usize)>,
    disk_errors: Vec<u32>,
    balloon_goal: Option<u64>,
    balloon_actual: Option<u64>,
    paused: bool,
}

#[derive(Default)]
struct State {
    display_socket: Option<String>,
    machine: Option<Machine>,
    fail_next_start: Option<DriverError>,
    fail_next_down: Option<DriverError>,
    fail_next_serial: Option<DriverError>,
    /// Readings of the serial log that still succeed before one fails.
    fail_serial_after: Option<(usize, DriverError)>,
    /// See [`FakeTarget::last_words_after`].
    last_words: Option<(usize, Vec<u8>, i32)>,
    fail_next_frame: Option<DriverError>,
    /// How many more bytes the serial port takes before it stalls.
    serial_room: Option<usize>,
    busy: bool,
    calls: Vec<String>,
    keys: Vec<Vec<String>>,
    pointer: Vec<PointerAction>,
    /// The size of the screen pointer positions are measured against.
    screen: (u32, u32),
    serial_in: Vec<u8>,
    /// What a successful login has to look like. `None` accepts any login.
    login: Option<(String, String)>,
    commands: BTreeMap<String, (Vec<u8>, Vec<u8>, i32, Duration)>,
    files: BTreeMap<String, Vec<u8>>,
    work_files: BTreeMap<String, Vec<u8>>,
    /// What `probe` says of a path, where a test has said so.
    probed: BTreeMap<String, Probed>,
    fail_next_probe: Option<DriverError>,
    fail_next_exec: Option<DriverError>,
    fail_next_put: Option<DriverError>,
    fail_next_get: Option<DriverError>,
    fail_next_take_out: Option<DriverError>,
    /// How many outbox names have been handed out.
    outbox_next: u32,
    fail_next_save: Option<DriverError>,
    fail_next_load: Option<DriverError>,
    fail_next_diff: Option<DriverError>,
    /// Holds `diff` until a test lets it go on.
    hold_diff: Option<std::sync::Arc<std::sync::Barrier>>,
}

/// The named networks of the pretend machine: number → (subnet, attached).
type Networks = BTreeMap<u8, (String, bool)>;

/// What the probe answers, by address and port; anything else is refused.
type Probes = BTreeMap<(std::net::Ipv4Addr, u16), super::change::ProbeOutcome>;

/// The stand-in. Cheap to share: every method takes `&self`.
#[derive(Default)]
pub struct FakeTarget {
    state: Mutex<State>,
    /// The other targets of the same pretend machine, by name.
    beside: Mutex<BTreeMap<String, Arc<FakeTarget>>>,
    /// Shared by every target of the pretend machine.
    networks: Arc<Mutex<Networks>>,
    /// `net up` and `net down` as they were called, shared likewise.
    net_calls: Arc<Mutex<Vec<String>>>,
    probes: Arc<Mutex<Probes>>,
    /// How far a balloon moves each time it is read; `Some(0)`: never
    /// (no driver in the target); `None`: there at once.
    balloon_step: Mutex<Option<u64>>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn not_found() -> DriverError {
    DriverError::new(DriverErrorKind::NotFound, "no such target")
}

fn not_running() -> DriverError {
    DriverError::new(DriverErrorKind::NotRunning, "the target is stopped")
}

impl FakeTarget {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    // ---- what a test makes the target do --------------------------------

    /// The target prints `bytes` on its serial port.
    pub fn print_serial(&self, bytes: &[u8]) {
        if let Some(machine) = self
            .lock()
            .machine
            .as_mut()
            .filter(|machine| machine.running)
        {
            machine.serial.extend_from_slice(bytes);
        }
    }

    /// The screen now shows this picture. The bytes are handed back as the
    /// "PNG"; the stand-in does not look inside them.
    pub fn show(&self, width: u32, height: u32, picture: &[u8]) {
        if let Some(machine) = self.lock().machine.as_mut() {
            machine.frame = Some((width, height, picture.to_vec()));
        }
    }

    /// The text buffer now holds `rows` (each cut or padded to 80 columns;
    /// missing rows are blank), with attribute byte 0x07.
    pub fn show_text(&self, rows: &[&str]) {
        let mut cells = Vec::with_capacity(TEXTBUF_BYTES as usize);
        for row in 0..TEXTBUF_ROWS as usize {
            let text = rows.get(row).copied().unwrap_or("").as_bytes();
            for column in 0..TEXTBUF_COLS as usize {
                cells.push(text.get(column).copied().unwrap_or(b' '));
                cells.push(0x07);
            }
        }
        if let Some(machine) = self.lock().machine.as_mut() {
            machine.textbuf = cells;
        }
    }

    /// The target shuts itself down with this exit code of the emulator.
    pub fn exit_by_itself(&self, code: i32) {
        if let Some(machine) = self
            .lock()
            .machine
            .as_mut()
            .filter(|machine| machine.running)
        {
            machine.running = false;
            machine.stopped_at = Some(now_timestamp());
            machine.exit = Some(ExitInfo {
                code: Some(code),
                signal: None,
                by: ExitBy::Itself,
            });
        }
    }

    /// The hosting machine was restarted under the target: it is stopped and
    /// nobody recorded how.
    pub fn lose_the_emulator(&self) {
        if let Some(machine) = self
            .lock()
            .machine
            .as_mut()
            .filter(|machine| machine.running)
        {
            machine.running = false;
            machine.stopped_at = None;
            machine.exit = Some(ExitInfo {
                code: None,
                signal: None,
                by: ExitBy::Unknown,
            });
        }
    }

    /// The state directory is gone (the workspace's disk was swapped).
    pub fn vanish(&self) {
        self.lock().machine = None;
    }

    /// The next `up` or `resume` fails this way.
    pub fn fail_next_start(&self, error: DriverError) {
        self.lock().fail_next_start = Some(error);
    }

    /// The next `down` fails this way and stops nothing.
    /// From now on the target takes only `bytes` more bytes from its
    /// serial port; a write of more times out, saying how many were taken.
    pub fn stall_serial_after(&self, bytes: usize) {
        self.lock().serial_room = Some(bytes);
    }

    pub fn fail_next_down(&self, error: DriverError) {
        self.lock().fail_next_down = Some(error);
    }

    /// The next taking of a frame fails this way.
    pub fn fail_next_frame(&self, error: DriverError) {
        self.lock().fail_next_frame = Some(error);
    }

    /// After `readings` more readings of the serial log, one fails this way.
    pub fn fail_serial_after(&self, readings: usize, error: DriverError) {
        self.lock().fail_serial_after = Some((readings, error));
    }

    /// Once `readings` more readings of the serial log have been answered,
    /// and the one after them too, the target writes `words` to its serial
    /// port and shuts itself down with `code` — after that reading, so the
    /// reading does not have them. For what a target says between one look
    /// at its log and the next.
    pub fn last_words_after(&self, readings: usize, words: &[u8], code: i32) {
        self.lock().last_words = Some((readings, words.to_vec(), code));
    }

    /// The next reading of the serial log fails this way.
    pub fn fail_next_serial(&self, error: DriverError) {
        self.lock().fail_next_serial = Some(error);
    }

    /// While set, calls that need a lock answer `busy`.
    pub fn set_busy(&self, busy: bool) {
        self.lock().busy = busy;
    }

    /// Require this password (or key path) for the next login.
    pub fn set_login(&self, user: &str, secret: &str) {
        self.lock().login = Some((user.to_string(), secret.to_string()));
    }

    /// What one exact command returns; duration is spent inside `exec`.
    pub fn set_command(
        &self,
        command: &str,
        stdout: &[u8],
        stderr: &[u8],
        exit_code: i32,
        duration: Duration,
    ) {
        self.lock().commands.insert(
            command.to_string(),
            (stdout.to_vec(), stderr.to_vec(), exit_code, duration),
        );
    }

    /// A file that exists inside the target.
    pub fn set_file(&self, path: &str, bytes: &[u8]) {
        self.lock().files.insert(path.to_string(), bytes.to_vec());
    }

    /// A file that exists in the workspace's `/work`.
    pub fn set_work_file(&self, path: &str, bytes: &[u8]) {
        self.lock()
            .work_files
            .insert(path.to_string(), bytes.to_vec());
    }

    /// Read back a file the fake wrote into `/work`.
    pub fn work_file(&self, path: &str) -> Option<Vec<u8>> {
        self.lock().work_files.get(path).cloned()
    }

    pub fn fail_next_take_out(&self, error: DriverError) {
        self.lock().fail_next_take_out = Some(error);
    }

    pub fn fail_next_exec(&self, error: DriverError) {
        self.lock().fail_next_exec = Some(error);
    }

    /// What `probe` is to say of `path` (relative to `/work`). A path nobody
    /// said anything about is a readable regular file: the one put into
    /// `/work` under that name, or else one of a single byte.
    pub fn set_probed(&self, path: &str, kind: ProbedKind, bytes: u64, readable: bool) {
        self.lock().probed.insert(
            path.to_string(),
            Probed {
                path: path.to_string(),
                kind,
                bytes,
                readable,
            },
        );
    }

    pub fn fail_next_probe(&self, error: DriverError) {
        self.lock().fail_next_probe = Some(error);
    }

    pub fn fail_next_put(&self, error: DriverError) {
        self.lock().fail_next_put = Some(error);
    }

    pub fn fail_next_save(&self, error: DriverError) {
        self.lock().fail_next_save = Some(error);
    }

    pub fn fail_next_load(&self, error: DriverError) {
        self.lock().fail_next_load = Some(error);
    }

    pub fn fail_next_diff(&self, error: DriverError) {
        self.lock().fail_next_diff = Some(error);
    }

    /// The next `diff` waits at `barrier` (twice: when it starts and before
    /// it answers), so a test can look around while it is under way.
    pub fn hold_next_diff(&self, barrier: std::sync::Arc<std::sync::Barrier>) {
        self.lock().hold_diff = Some(barrier);
    }

    /// What is on the target's disk right now: the files tests and `put`
    /// placed there. Save points are copies of this.
    pub fn disk_files(&self) -> BTreeMap<String, Vec<u8>> {
        self.lock().files.clone()
    }

    pub fn fail_next_get(&self, error: DriverError) {
        self.lock().fail_next_get = Some(error);
    }

    // ---- what a test can look at ----------------------------------------

    /// The driver calls made so far, by name.
    pub fn calls(&self) -> Vec<String> {
        self.lock().calls.clone()
    }

    /// The stand-in for another target, called `name`, in the same pretend
    /// machine, made the first time it is asked for. (Which target this
    /// stand-in itself is, the caller decides: the supervisor takes it for
    /// `main`.)
    pub fn sibling(&self, name: &str) -> Arc<FakeTarget> {
        let mut beside = self
            .beside
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(beside.entry(name.to_string()).or_insert_with(|| {
            Arc::new(FakeTarget {
                networks: Arc::clone(&self.networks),
                net_calls: Arc::clone(&self.net_calls),
                probes: Arc::clone(&self.probes),
                ..FakeTarget::default()
            })
        }))
    }

    /// The named networks there are: number → (subnet, attached).
    pub fn networks(&self) -> BTreeMap<u8, (String, bool)> {
        self.networks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// `net up 1`, `net down 2`, … in the order they came.
    pub fn net_calls(&self) -> Vec<String> {
        self.net_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// The probe of any network gets `outcome` from `address`:`port`.
    pub fn answer_probe(
        &self,
        address: std::net::Ipv4Addr,
        port: u16,
        outcome: super::change::ProbeOutcome,
    ) {
        self.probes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert((address, port), outcome);
    }

    /// How far the balloon moves each time it is read (`Some(0)`: never).
    pub fn set_balloon_step(&self, step: Option<u64>) {
        *self
            .balloon_step
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = step;
    }

    /// The running target's storage filled up: its emulator holds it.
    pub fn pause(&self) {
        if let Some(machine) = self.lock().machine.as_mut().filter(|m| m.running) {
            machine.live.paused = true;
        }
    }

    /// The clock offset the target's launch description has now.
    pub fn clock_offset_ms(&self) -> Option<i64> {
        self.lock()
            .machine
            .as_ref()
            .and_then(|machine| machine.launch.clock_offset_ms)
    }

    /// The pretend machine restarted: every named network is gone.
    pub fn lose_networks(&self) {
        self.networks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    /// Every key press handed over, in order.
    pub fn keys_received(&self) -> Vec<Vec<String>> {
        self.lock().keys.clone()
    }

    /// Every pointer action handed over, in order.
    pub fn pointer_received(&self) -> Vec<PointerAction> {
        self.lock().pointer.clone()
    }

    /// Say that the remote display is served at this socket file.
    pub fn serve_display_at(&self, socket: &str) {
        self.lock().display_socket = Some(socket.to_string());
    }

    /// Make the screen this size from now on.
    pub fn set_screen(&self, width: u32, height: u32) {
        self.lock().screen = (width, height);
    }

    /// Everything written to the serial port.
    pub fn serial_received(&self) -> Vec<u8> {
        self.lock().serial_in.clone()
    }

    /// The launch description of the target that exists, if one does.
    pub fn launch(&self) -> Option<LaunchSpec> {
        self.lock()
            .machine
            .as_ref()
            .map(|machine| machine.launch.clone())
    }

    fn report(machine: &Machine) -> UpReport {
        let binary = match machine.launch.arch {
            Arch::X86_64 => "/usr/bin/qemu-system-x86_64",
            Arch::Aarch64 => "/usr/bin/qemu-system-aarch64",
        };
        UpReport {
            boot: machine.boot,
            pid: 4000 + machine.boot,
            started_at: machine.started_at.clone(),
            emulator: EmulatorInfo {
                binary: binary.to_string(),
                version: "0.0.0-fake".to_string(),
                machine: "fake".to_string(),
                accel: "tcg".to_string(),
                // Like the real command line, it differs from one target
                // to the next (the real one by its directories and its
                // `-rtc base=`).
                argv: vec![
                    binary.to_string(),
                    "-S".to_string(),
                    format!("instance={}", machine.launch.instance),
                ],
            },
            ssh_port: machine
                .launch
                .ssh_guest_port
                .map(|_| machine.launch.ssh_host_port.unwrap_or(HOST_SSH_PORT)),
            disk_copied_bytes: None,
        }
    }
}

fn login_matches(state: &State, login: &Login) -> bool {
    let Some((user, secret)) = &state.login else {
        return true;
    };
    if user != &login.user {
        return false;
    }
    match &login.secret {
        LoginSecret::Password(password) => password == secret,
        LoginSecret::Key(key) => key == secret,
    }
}

/// The machine named by `instance`, or "no such target".
fn named<'a>(state: &'a mut State, instance: &Instance) -> Option<&'a mut Machine> {
    state
        .machine
        .as_mut()
        .filter(|machine| &machine.launch.instance == instance)
}

impl TargetDriver for FakeTarget {
    fn up(&self, launch: &LaunchSpec) -> Result<UpReport, DriverError> {
        let mut state = self.lock();
        state.calls.push("up".to_string());
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        if state
            .machine
            .as_ref()
            .is_some_and(|machine| machine.running && machine.launch.instance == launch.instance)
        {
            return Err(DriverError::new(
                DriverErrorKind::Running,
                "already running",
            ));
        }
        if launch.main.media == Media::Disk && launch.main.path.ends_with("/missing.img") {
            return Err(DriverError::new(
                DriverErrorKind::NotFound,
                format!("{} does not exist", launch.main.path),
            ));
        }
        if let Some(nics) = &launch.nics {
            let networks = self
                .networks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(nic) = nics.iter().find(|nic| {
                !networks
                    .keys()
                    .any(|id| super::roster::bridge_of(*id) == nic.bridge)
            }) {
                return Err(DriverError::new(
                    DriverErrorKind::Invalid,
                    format!("bridge {} is not there; run net up first", nic.bridge),
                ));
            }
        }
        // Whatever was there belongs to nobody now.
        state.machine = None;
        if let Some(error) = state.fail_next_start.take() {
            return Err(error);
        }
        let machine = Machine {
            launch: launch.clone(),
            boot: 1,
            running: true,
            started_at: now_timestamp(),
            stopped_at: None,
            exit: None,
            serial: Vec::new(),
            frame: None,
            textbuf: vec![0; TEXTBUF_BYTES as usize],
            saves: BTreeMap::new(),
            live: Live::default(),
        };
        let report = Self::report(&machine);
        state.machine = Some(machine);
        Ok(report)
    }

    fn resume(&self, instance: &Instance) -> Result<UpReport, DriverError> {
        let mut state = self.lock();
        state.calls.push("resume".to_string());
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        let failure = state.fail_next_start.take();
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if machine.running {
            return Err(DriverError::new(
                DriverErrorKind::Running,
                "already running",
            ));
        }
        if let Some(error) = failure {
            // A failed restart leaves the target as it was.
            return Err(error);
        }
        machine.boot += 1;
        machine.running = true;
        machine.live = Live::default();
        machine.started_at = now_timestamp();
        machine.stopped_at = None;
        machine.exit = None;
        machine.serial.clear();
        machine.frame = None;
        Ok(Self::report(machine))
    }

    fn status(&self, instance: &Instance) -> Result<StatusReport, DriverError> {
        let mut state = self.lock();
        state.calls.push("status".to_string());
        let Some(machine) = named(&mut state, instance) else {
            return Ok(StatusReport::Absent);
        };
        Ok(StatusReport::Present(PresentStatus {
            running: machine.running,
            boot: machine.boot,
            pid: machine.running.then_some(4000 + machine.boot),
            started_at: machine.started_at.clone(),
            stopped_at: machine.stopped_at.clone(),
            exit: machine.exit,
            serial_bytes: machine.serial.len() as u64,
            ssh_port: machine
                .launch
                .ssh_guest_port
                .map(|_| machine.launch.ssh_host_port.unwrap_or(HOST_SSH_PORT)),
            saves: machine.saves.keys().map(|n| format!("t{n}")).collect(),
            paused: machine.running && machine.live.paused,
            balloon_mb: (machine.running && machine.launch.version >= 2).then(|| {
                machine
                    .live
                    .balloon_actual
                    .unwrap_or(machine.launch.memory_mb)
            }),
            disk_errors: if machine.running {
                machine.live.disk_errors.clone()
            } else {
                Vec::new()
            },
            links: if machine.running {
                (1..=machine.launch.nics.as_ref().map_or(0, Vec::len) as u8)
                    .map(|nic| {
                        let (unplugged, netem) =
                            machine.live.links.get(&nic).copied().unwrap_or((false, 0));
                        LinkSeen {
                            nic,
                            unplugged,
                            conditions: netem > 0,
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            },
            window: None,
        }))
    }

    fn down(
        &self,
        instance: &Instance,
        keep: bool,
        reason: StopReason,
    ) -> Result<DownReport, DriverError> {
        let mut state = self.lock();
        state
            .calls
            .push(if keep { "down --keep" } else { "down" }.to_string());
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        if let Some(error) = state.fail_next_down.take() {
            return Err(error);
        }
        let Some(machine) = named(&mut state, instance) else {
            // Without --keep, whatever is there is removed all the same.
            if !keep {
                state.machine = None;
            }
            return Ok(DownReport {
                now_absent: true,
                was: Was::Absent,
                exit: None,
            });
        };
        let was = if machine.running {
            Was::Running
        } else {
            Was::Stopped
        };
        if machine.running {
            machine.running = false;
            machine.stopped_at = Some(now_timestamp());
            machine.exit = Some(ExitInfo {
                code: None,
                signal: Some(9),
                by: match reason {
                    StopReason::Down => ExitBy::Down,
                    StopReason::Cut => ExitBy::Cut,
                },
            });
        }
        // Like the tool: an exit nobody recorded is not reported by `down`.
        let exit = machine.exit.filter(|exit| exit.by != ExitBy::Unknown);
        if keep {
            Ok(DownReport {
                now_absent: false,
                was,
                exit,
            })
        } else {
            state.machine = None;
            Ok(DownReport {
                now_absent: true,
                was,
                exit: None,
            })
        }
    }

    fn serial(
        &self,
        instance: &Instance,
        since: u64,
        max_bytes: u64,
    ) -> Result<SerialChunk, DriverError> {
        let mut state = self.lock();
        state.calls.push("serial".to_string());
        if let Some(error) = state.fail_next_serial.take() {
            return Err(error);
        }
        match state.fail_serial_after.take() {
            Some((0, error)) => return Err(error),
            Some((left, error)) => state.fail_serial_after = Some((left - 1, error)),
            None => {}
        }
        let last_words = match state.last_words.take() {
            Some((0, words, code)) => Some((words, code)),
            Some((left, words, code)) => {
                state.last_words = Some((left - 1, words, code));
                None
            }
            None => None,
        };
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        let size = machine.serial.len() as u64;
        let start = since.min(size);
        let end = size.min(start + max_bytes.min(SERIAL_READ_MAX));
        let chunk = SerialChunk {
            boot: machine.boot,
            since,
            next: end,
            size,
            bytes: machine.serial[start as usize..end as usize].to_vec(),
        };
        if let Some((words, code)) = last_words {
            if machine.running {
                machine.serial.extend_from_slice(&words);
                machine.running = false;
                machine.stopped_at = Some(now_timestamp());
                machine.exit = Some(ExitInfo {
                    code: Some(code),
                    signal: None,
                    by: ExitBy::Itself,
                });
            }
        }
        Ok(chunk)
    }

    fn frame(&self, instance: &Instance) -> Result<Frame, DriverError> {
        let mut state = self.lock();
        state.calls.push("frame".to_string());
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        if let Some(error) = state.fail_next_frame.take() {
            return Err(error);
        }
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if !machine.running {
            return Err(not_running());
        }
        if !machine.launch.display {
            return Err(DriverError::new(DriverErrorKind::Invalid, "no display"));
        }
        let Some((width, height, picture)) = machine.frame.clone() else {
            return Err(DriverError::new(
                DriverErrorKind::NotReady,
                "nothing has been drawn yet",
            ));
        };
        Ok(Frame {
            width,
            height,
            sha256: hex(&Sha256::digest(&picture)),
            taken_at: now_timestamp(),
            png: picture,
        })
    }

    fn textbuf(&self, instance: &Instance) -> Result<TextBuffer, DriverError> {
        let mut state = self.lock();
        state.calls.push("textbuf".to_string());
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if !machine.running {
            return Err(not_running());
        }
        if !machine.launch.display {
            return Err(DriverError::new(DriverErrorKind::Invalid, "no display"));
        }
        if machine.launch.arch == Arch::Aarch64 {
            return Err(DriverError::new(
                DriverErrorKind::Unsupported,
                "this machine has no text buffer",
            ));
        }
        Ok(TextBuffer {
            cols: TEXTBUF_COLS,
            rows: TEXTBUF_ROWS,
            taken_at: now_timestamp(),
            cells: machine.textbuf.clone(),
        })
    }

    fn keys(&self, instance: &Instance, keys: &[Vec<String>]) -> Result<u32, DriverError> {
        let mut state = self.lock();
        state.calls.push("keys".to_string());
        if keys.len() > KEYS_PER_CALL {
            return Err(DriverError::new(DriverErrorKind::Usage, "too many keys"));
        }
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if !machine.running {
            return Err(not_running());
        }
        if !machine.launch.display {
            return Err(DriverError::new(DriverErrorKind::Invalid, "no keyboard"));
        }
        let mut sent = 0u32;
        for (index, key) in keys.iter().enumerate() {
            if key.is_empty() || key.iter().any(|name| name == "no-such-key") {
                let mut error = DriverError::new(
                    DriverErrorKind::Invalid,
                    format!("key {} is not a key the emulator knows", index + 1),
                );
                error.sent = Some(sent);
                state.keys.extend_from_slice(&keys[..index]);
                return Err(error);
            }
            sent += 1;
        }
        state.keys.extend_from_slice(keys);
        Ok(sent)
    }

    fn pointer(
        &self,
        instance: &Instance,
        actions: &[PointerAction],
    ) -> Result<PointerReceipt, DriverError> {
        let mut state = self.lock();
        state.calls.push("pointer".to_string());
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        // 800 by 600 until a test says otherwise.
        let (width, height) = match state.screen {
            (0, 0) => (800, 600),
            set => set,
        };
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if !machine.running {
            return Err(not_running());
        }
        if machine.launch.pointer != Some(true) {
            return Err(DriverError::new(
                DriverErrorKind::Invalid,
                "this target has no pointing device",
            ));
        }
        // All of them or none, as the real driver does it.
        for (index, action) in actions.iter().enumerate() {
            let position = match *action {
                PointerAction::Move { x, y } | PointerAction::Click { x, y, .. } => Some((x, y)),
                _ => None,
            };
            if let Some((x, y)) = position {
                if x >= width || y >= height {
                    let mut error = DriverError::new(
                        DriverErrorKind::Invalid,
                        format!(
                            "pointer action {}: {x},{y} is outside the {width}x{height} screen",
                            index + 1
                        ),
                    );
                    error.sent = Some(0);
                    return Err(error);
                }
            }
        }
        state.pointer.extend_from_slice(actions);
        Ok(PointerReceipt {
            sent: actions.len() as u32,
            width,
            height,
        })
    }

    fn serial_write(&self, instance: &Instance, bytes: &[u8]) -> Result<u64, DriverError> {
        let mut state = self.lock();
        state.calls.push("serial-write".to_string());
        if bytes.len() > SERIAL_WRITE_MAX {
            return Err(DriverError::new(DriverErrorKind::Usage, "too many bytes"));
        }
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if !machine.running {
            return Err(not_running());
        }
        if let Some(room) = state.serial_room {
            let taken = room.min(bytes.len());
            state.serial_room = Some(room - taken);
            state.serial_in.extend_from_slice(&bytes[..taken]);
            if taken < bytes.len() {
                let mut error = DriverError::new(
                    DriverErrorKind::Timeout,
                    "the target did not take the bytes in time",
                );
                error.sent = Some(taken as u32);
                return Err(error);
            }
            return Ok(taken as u64);
        }
        state.serial_in.extend_from_slice(bytes);
        Ok(bytes.len() as u64)
    }
    fn exec(
        &self,
        instance: &Instance,
        login: &Login,
        command: &str,
        timeout: Duration,
    ) -> Result<ExecReport, DriverError> {
        let mut state = self.lock();
        state.calls.push("exec".to_string());
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        if let Some(error) = state.fail_next_exec.take() {
            return Err(error);
        }
        if !login_matches(&state, login) {
            return Err(DriverError::new(
                DriverErrorKind::Unreachable,
                "login failed",
            ));
        }
        if named(&mut state, instance).is_none() {
            return Err(not_found());
        }
        if !named(&mut state, instance).is_some_and(|machine| machine.running) {
            return Err(not_running());
        }
        let (out, err, code, duration) = state
            .commands
            .get(command)
            .cloned()
            .unwrap_or_else(|| (Vec::new(), Vec::new(), 0, Duration::ZERO));
        drop(state);
        let started = std::time::Instant::now();
        if duration > timeout {
            std::thread::sleep(timeout);
            return Err(DriverError::new(
                DriverErrorKind::Timeout,
                "the command did not finish within the time limit",
            ));
        }
        while started.elapsed() < duration {
            std::thread::sleep(Duration::from_millis(10));
            let state = self.lock();
            if !state
                .machine
                .as_ref()
                .is_some_and(|machine| &machine.launch.instance == instance && machine.running)
            {
                return Err(not_running());
            }
        }
        let mut out = out;
        let mut err = err;
        let stdout_dropped = out.len().saturating_sub(OUTPUT_MAX as usize) as u64;
        let stderr_dropped = err.len().saturating_sub(OUTPUT_MAX as usize) as u64;
        if stdout_dropped > 0 {
            out = out[out.len() - OUTPUT_MAX as usize..].to_vec();
        }
        if stderr_dropped > 0 {
            err = err[err.len() - OUTPUT_MAX as usize..].to_vec();
        }
        let stdout_bytes = out.len() as u64;
        let stderr_bytes = err.len() as u64;
        let stdout_sha256 = hex(&Sha256::digest(&out));
        let stderr_sha256 = hex(&Sha256::digest(&err));
        Ok(ExecReport {
            exit_code: code.clamp(0, 255),
            stdout: out,
            stderr: err,
            stdout_bytes,
            stdout_sha256,
            stderr_bytes,
            stderr_sha256,
            stdout_dropped,
            stderr_dropped,
            duration_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn put(
        &self,
        instance: &Instance,
        login: &Login,
        from_guest_path: &str,
        to: &str,
        _timeout: Duration,
    ) -> Result<Moved, DriverError> {
        let mut state = self.lock();
        state.calls.push("put".to_string());
        if let Some(error) = state.fail_next_put.take() {
            return Err(error);
        }
        if !named(&mut state, instance).is_some_and(|machine| machine.running) {
            return Err(not_running());
        }
        if !login_matches(&state, login) {
            return Err(DriverError::new(
                DriverErrorKind::Unreachable,
                "login failed",
            ));
        }
        let bytes = state
            .work_files
            .get(from_guest_path)
            .cloned()
            .ok_or_else(|| {
                DriverError::new(
                    DriverErrorKind::NotFound,
                    format!("the source file does not exist: {from_guest_path}"),
                )
            })?;
        if bytes.len() as u64 > COPY_MAX {
            return Err(DriverError::new(
                DriverErrorKind::Invalid,
                "source file too large",
            ));
        }
        let digest = hex(&Sha256::digest(&bytes));
        state.files.insert(to.to_string(), bytes.clone());
        Ok(Moved {
            bytes: bytes.len() as u64,
            sha256: digest,
        })
    }

    fn get(
        &self,
        instance: &Instance,
        login: &Login,
        from: &str,
        to_guest_path: &str,
        _timeout: Duration,
    ) -> Result<Moved, DriverError> {
        let mut state = self.lock();
        state.calls.push("get".to_string());
        if let Some(error) = state.fail_next_get.take() {
            return Err(error);
        }
        if !named(&mut state, instance).is_some_and(|machine| machine.running) {
            return Err(not_running());
        }
        if !login_matches(&state, login) {
            return Err(DriverError::new(
                DriverErrorKind::Unreachable,
                "login failed",
            ));
        }
        let bytes = state.files.get(from).cloned().ok_or_else(|| {
            DriverError::new(
                DriverErrorKind::Refused,
                "the target could not read the file",
            )
        })?;
        // Like the tool: the directory to write into has to be there. `/work`
        // itself is, and so is any directory a file was put in.
        let parent = to_guest_path
            .rsplit_once('/')
            .map_or("", |(parent, _)| parent);
        let parent_there = parent == "/work"
            || parent == OUTBOX_DIR
            || state
                .work_files
                .keys()
                .any(|path| path.starts_with(&format!("{parent}/")));
        if !parent_there {
            return Err(DriverError::new(
                DriverErrorKind::NotFound,
                format!("the destination directory does not exist: {parent}"),
            ));
        }
        if bytes.len() as u64 > COPY_MAX {
            return Err(DriverError::new(
                DriverErrorKind::Invalid,
                format!("the received file exceeds the {COPY_MAX}-byte limit"),
            ));
        }
        let digest = hex(&Sha256::digest(&bytes));
        state
            .work_files
            .insert(to_guest_path.to_string(), bytes.clone());
        Ok(Moved {
            bytes: bytes.len() as u64,
            sha256: digest,
        })
    }

    fn outbox(&self) -> Result<(String, String), DriverError> {
        let mut state = self.lock();
        state.outbox_next += 1;
        let name = format!("out-{}", state.outbox_next);
        let path = format!("{OUTBOX_DIR}/{name}");
        Ok((name, path))
    }

    fn take_out(&self, name: &str, max: u64) -> Result<Vec<u8>, DriverError> {
        let mut state = self.lock();
        state.calls.push("take_out".to_string());
        if let Some(error) = state.fail_next_take_out.take() {
            return Err(error);
        }
        let bytes = state
            .work_files
            .remove(&format!("{OUTBOX_DIR}/{name}"))
            .ok_or_else(|| DriverError::malformed("nothing was left under that name"))?;
        if bytes.len() as u64 > max {
            return Err(DriverError::malformed("the file is larger than allowed"));
        }
        Ok(bytes)
    }

    fn probe(&self, files: &[String]) -> Result<Vec<Probed>, DriverError> {
        let mut state = self.lock();
        state.calls.push("probe".to_string());
        if let Some(error) = state.fail_next_probe.take() {
            return Err(error);
        }
        Ok(files
            .iter()
            .map(|path| {
                state.probed.get(path).cloned().unwrap_or_else(|| Probed {
                    path: path.clone(),
                    kind: ProbedKind::File,
                    bytes: state
                        .work_files
                        .get(&format!("/work/{path}"))
                        .map_or(1, |bytes| bytes.len() as u64),
                    readable: true,
                })
            })
            .collect())
    }

    fn file_sha256(
        &self,
        instance: &Instance,
        login: &Login,
        path: &str,
        _timeout: Duration,
    ) -> Result<Moved, DriverError> {
        let mut state = self.lock();
        state.calls.push("sha256".to_string());
        if !named(&mut state, instance).is_some_and(|machine| machine.running) {
            return Err(not_running());
        }
        if !login_matches(&state, login) {
            return Err(DriverError::new(
                DriverErrorKind::Unreachable,
                "login failed",
            ));
        }
        let bytes = state.files.get(path).cloned().ok_or_else(|| {
            DriverError::new(
                DriverErrorKind::Refused,
                "the target could not read the file",
            )
        })?;
        Ok(Moved {
            bytes: bytes.len() as u64,
            sha256: hex(&Sha256::digest(&bytes)),
        })
    }

    fn save(&self, instance: &Instance) -> Result<Saved, DriverError> {
        let mut state = self.lock();
        state.calls.push("save".to_string());
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        if let Some(error) = state.fail_next_save.take() {
            return Err(error);
        }
        let disk = state.files.clone();
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if machine.running {
            return Err(running());
        }
        if !has_changing_disks(&machine.launch) {
            return Err(DriverError::new(
                DriverErrorKind::Invalid,
                "this target has no disk that changes",
            ));
        }
        let number = machine.saves.keys().next_back().map_or(1, |last| last + 1);
        let image = disk_image(&disk);
        machine.saves.insert(number, disk);
        Ok(Saved {
            id: format!("t{number}"),
            boot: machine.boot,
            bytes: image.len() as u64,
            files: vec![SavedFile {
                name: "overlay.qcow2".to_string(),
                bytes: image.len() as u64,
                sha256: hex(&Sha256::digest(&image)),
            }],
        })
    }

    fn load(&self, instance: &Instance, id: &str) -> Result<Loaded, DriverError> {
        let mut state = self.lock();
        state.calls.push(format!("load {id}"));
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        if let Some(error) = state.fail_next_load.take() {
            return Err(error);
        }
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if machine.running {
            return Err(running());
        }
        let disk = save_of(machine, id)?.clone();
        let bytes = disk_image(&disk).len() as u64;
        state.files = disk;
        Ok(Loaded {
            id: id.to_string(),
            files: 1,
            bytes,
        })
    }

    fn diff(
        &self,
        instance: &Instance,
        from: &str,
        to: Option<&str>,
    ) -> Result<serde_json::Value, DriverError> {
        let hold = {
            let mut state = self.lock();
            state.calls.push(match to {
                Some(to) => format!("diff {from} {to}"),
                None => format!("diff {from}"),
            });
            state.hold_diff.take()
        };
        if let Some(barrier) = &hold {
            barrier.wait();
            barrier.wait();
        }
        let mut state = self.lock();
        if state.busy {
            return Err(DriverError::new(DriverErrorKind::Busy, "locked"));
        }
        if let Some(error) = state.fail_next_diff.take() {
            return Err(error);
        }
        let current = state.files.clone();
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if machine.running {
            return Err(running());
        }
        let old = save_of(machine, from)?;
        let new = match to {
            Some(to) => save_of(machine, to)?,
            None => &current,
        };
        let paths = |keep: &dyn Fn(&String, &Vec<u8>) -> bool, side: &BTreeMap<String, Vec<u8>>| {
            side.iter()
                .filter(|(path, bytes)| keep(path, bytes))
                .map(|(path, _)| serde_json::json!({"path": path}))
                .collect::<Vec<_>>()
        };
        let added = paths(&|path, _| !old.contains_key(path), new);
        let removed = paths(&|path, _| !new.contains_key(path), old);
        let modified = paths(
            &|path, bytes| old.get(path).is_some_and(|before| before != bytes),
            new,
        );
        Ok(serde_json::json!({
            "version": 1,
            "from": from,
            "to": to,
            "firmware_vars": null,
            "disks": [{"disk": "main", "partitions": [{
                "number": 1, "start_sector": 2048, "filesystem": "ext4", "system": true,
                "report": {
                    "files": {"added": added, "removed": removed, "modified": modified},
                    "skipped": [],
                },
            }]}],
            "skipped": [],
            "timings_ms": {"total": 1.0},
        }))
    }

    fn net_up(&self, net: &NetUp) -> Result<NetUpReport, DriverError> {
        self.net_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("net up {}", net.id));
        let mut networks = self
            .networks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let subnet = net.subnet.to_string();
        let mut created = Vec::new();
        match networks.get_mut(&net.id) {
            Some((there, _)) if *there != subnet => {
                return Err(DriverError::new(
                    DriverErrorKind::Invalid,
                    format!("network {} is there with another subnet", net.id),
                ))
            }
            Some((_, attached)) => {
                if net.attach && !*attached {
                    created.push("workspace".to_string());
                }
                *attached = net.attach;
            }
            None => {
                created.extend(["bridge".to_string(), "probe".to_string()]);
                if net.attach {
                    created.push("workspace".to_string());
                }
                networks.insert(net.id, (subnet, net.attach));
            }
        }
        Ok(NetUpReport {
            bridge: super::roster::bridge_of(net.id),
            probe: net.subnet.probe_address(),
            workspace: net.attach.then(|| net.subnet.workspace_address()),
            created,
        })
    }

    fn net_down(&self, id: u8) -> Result<(), DriverError> {
        self.net_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("net down {id}"));
        let on_it = |driver: &FakeTarget| {
            driver.lock().machine.as_ref().is_some_and(|machine| {
                machine.running
                    && machine.launch.nics.as_ref().is_some_and(|nics| {
                        nics.iter()
                            .any(|nic| nic.bridge == super::roster::bridge_of(id))
                    })
            })
        };
        let siblings: Vec<Arc<FakeTarget>> = self
            .beside
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .cloned()
            .collect();
        if on_it(self) || siblings.iter().any(|sibling| on_it(sibling)) {
            return Err(DriverError::new(
                DriverErrorKind::Running,
                "a target is still on the network",
            ));
        }
        self.networks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&id);
        Ok(())
    }

    fn beside(&self, name: &str) -> Option<Arc<dyn TargetDriver>> {
        Some(self.sibling(name))
    }

    fn display_socket(&self) -> Option<String> {
        self.lock().display_socket.clone()
    }

    fn link(
        &self,
        instance: &Instance,
        nic: u8,
        change: &super::change::LinkChange,
    ) -> Result<LinkReport, DriverError> {
        use super::change::LinkChange;
        let mut state = self.lock();
        state.calls.push(format!("link {nic}"));
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if !machine.running {
            return Err(not_running());
        }
        let nics = machine.launch.nics.as_ref().map_or(0, Vec::len);
        if nic == 0 || nic as usize > nics {
            return Err(DriverError::new(
                DriverErrorKind::Invalid,
                format!("the target has no interface {nic}"),
            ));
        }
        let entry = machine.live.links.entry(nic).or_insert((false, 0));
        match change {
            LinkChange::Set(conditions) => {
                entry.1 = match conditions.direction.unwrap_or_default() {
                    sysemble_api::LinkDirection::Both => 2,
                    _ => 1,
                }
            }
            LinkChange::Clear => entry.1 = 0,
            LinkChange::Unplug => entry.0 = true,
            LinkChange::Plug => entry.0 = false,
        }
        let mut qdisc = vec!["qdisc pfifo_fast 0: root refcnt 2".to_string()];
        qdisc.extend((0..entry.1).map(|n| format!("qdisc netem 800{n}: root refcnt 2 limit 1000")));
        Ok(LinkReport {
            nic,
            unplugged: entry.0,
            qdisc,
        })
    }

    fn disk_error(&self, instance: &Instance, disk: u32, on: bool) -> Result<bool, DriverError> {
        let mut state = self.lock();
        state.calls.push(format!("disk-error {disk} {on}"));
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if !machine.running {
            return Err(not_running());
        }
        if machine.launch.version < 2 {
            return Err(DriverError::new(
                DriverErrorKind::Unsupported,
                "this target has no writable block nodes",
            ));
        }
        let writable = match disk {
            0 => machine.launch.main.media == Media::Disk,
            k => machine
                .launch
                .disks
                .get(k as usize - 1)
                .is_some_and(|disk| disk.blank_gb.is_some()),
        };
        if !writable {
            return Err(DriverError::new(
                DriverErrorKind::Invalid,
                format!("disk {disk} is not writable"),
            ));
        }
        machine.live.disk_errors.retain(|other| *other != disk);
        if on {
            machine.live.disk_errors.push(disk);
            machine.live.disk_errors.sort_unstable();
        }
        Ok(on)
    }

    fn balloon(&self, instance: &Instance, mb: Option<u64>) -> Result<u64, DriverError> {
        let step = *self
            .balloon_step
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut state = self.lock();
        state.calls.push(format!("balloon {mb:?}"));
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if !machine.running {
            return Err(not_running());
        }
        if machine.launch.version < 2 {
            return Err(DriverError::new(
                DriverErrorKind::Unsupported,
                "this target has no balloon",
            ));
        }
        let full = machine.launch.memory_mb;
        let actual = machine.live.balloon_actual.unwrap_or(full);
        if let Some(goal) = mb {
            machine.live.balloon_goal = Some(goal);
            machine.live.balloon_actual = Some(actual);
            return Ok(actual);
        }
        let goal = machine.live.balloon_goal.unwrap_or(full);
        let moved = match step {
            None => goal,
            Some(step) if actual > goal => actual.saturating_sub(step).max(goal),
            Some(step) => (actual + step).min(goal),
        };
        machine.live.balloon_actual = Some(moved);
        Ok(moved)
    }

    fn clock(&self, instance: &Instance, offset_ms: i64) -> Result<i64, DriverError> {
        let mut state = self.lock();
        state.calls.push(format!("clock {offset_ms}"));
        let machine = named(&mut state, instance).ok_or_else(not_found)?;
        if machine.running {
            return Err(DriverError::new(
                DriverErrorKind::Running,
                "the target is running",
            ));
        }
        if machine.launch.version < 2 {
            return Err(DriverError::new(
                DriverErrorKind::Unsupported,
                "this target's launch description has no clock",
            ));
        }
        machine.launch.clock_offset_ms = Some(offset_ms);
        Ok(offset_ms)
    }

    fn net_probe(
        &self,
        id: u8,
        address: std::net::Ipv4Addr,
        port: u16,
        _timeout: Duration,
    ) -> Result<super::change::Probe, DriverError> {
        self.net_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!("net probe {id} {address}:{port}"));
        if !self
            .networks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(&id)
        {
            return Err(DriverError::new(
                DriverErrorKind::NotFound,
                "no such network",
            ));
        }
        let outcome = self
            .probes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&(address, port))
            .copied()
            .unwrap_or(super::change::ProbeOutcome::Refused);
        Ok(super::change::Probe {
            outcome,
            elapsed_ms: 2,
        })
    }
}

fn running() -> DriverError {
    DriverError::new(DriverErrorKind::Running, "the target is running")
}

/// Whether a target started from `launch` has anything a save point could
/// hold: an overlay, a blank disk, or the firmware's variable store.
fn has_changing_disks(launch: &LaunchSpec) -> bool {
    launch.main.media == Media::Disk
        || launch.firmware == Firmware::Uefi
        || launch.disks.iter().any(|disk| disk.blank_gb.is_some())
}

/// One byte string that stands for the whole disk, so a save point has a
/// length and a digest.
fn disk_image(disk: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut image = Vec::new();
    for (path, bytes) in disk {
        image.extend_from_slice(path.as_bytes());
        image.push(0);
        image.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        image.extend_from_slice(bytes);
    }
    image
}

fn save_of<'a>(
    machine: &'a Machine,
    id: &str,
) -> Result<&'a BTreeMap<String, Vec<u8>>, DriverError> {
    id.strip_prefix('t')
        .and_then(|digits| digits.parse::<u32>().ok())
        .and_then(|number| machine.saves.get(&number))
        .ok_or_else(|| DriverError::new(DriverErrorKind::NotFound, format!("no save point {id}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::launch::{in_workspace, translate};
    use serde_json::json;
    use sysemble_api::TargetDefinition;

    fn launch(instance: &Instance, extra: serde_json::Value) -> LaunchSpec {
        let mut value = json!({
            "apiVersion": "sysemble.dev/target/v1",
            "image": "out/disk.img",
            "arch": "x86_64"
        });
        for (key, item) in extra.as_object().unwrap() {
            value[key] = item.clone();
        }
        let definition: TargetDefinition = serde_json::from_value(value).unwrap();
        translate(
            &definition,
            instance,
            &in_workspace,
            &crate::target::launch::Seat::lone(&definition, 0),
        )
    }

    fn present(driver: &FakeTarget, instance: &Instance) -> PresentStatus {
        match driver.status(instance).unwrap() {
            StatusReport::Present(status) => status,
            StatusReport::Absent => panic!("absent"),
        }
    }

    #[test]
    fn a_target_goes_up_is_seen_running_and_comes_down() {
        let driver = FakeTarget::new();
        let id = Instance::generate();
        assert_eq!(driver.status(&id).unwrap(), StatusReport::Absent);
        let up = driver.up(&launch(&id, json!({}))).unwrap();
        assert_eq!(up.boot, 1);
        assert_eq!(up.ssh_port, None);
        assert!(present(&driver, &id).running);

        let kept = driver.down(&id, true, StopReason::Down).unwrap();
        assert_eq!((kept.now_absent, kept.was), (false, Was::Running));
        assert_eq!(kept.exit.unwrap().by, ExitBy::Down);
        let stopped = present(&driver, &id);
        assert!(!stopped.running);
        assert_eq!(stopped.exit.unwrap().signal, Some(9));

        // Started again: a new boot, a fresh serial log.
        assert_eq!(driver.resume(&id).unwrap().boot, 2);
        let gone = driver.down(&id, false, StopReason::Cut).unwrap();
        assert_eq!((gone.now_absent, gone.was), (true, Was::Running));
        assert_eq!(driver.status(&id).unwrap(), StatusReport::Absent);
        // Stopping what is not there is not an error.
        assert_eq!(
            driver.down(&id, false, StopReason::Down).unwrap().was,
            Was::Absent
        );
    }

    #[test]
    fn another_identity_is_no_such_target() {
        let driver = FakeTarget::new();
        let mine = Instance::generate();
        let other = Instance::generate();
        driver.up(&launch(&mine, json!({}))).unwrap();
        assert_eq!(driver.status(&other).unwrap(), StatusReport::Absent);
        assert_eq!(
            driver.serial(&other, 0, 10).unwrap_err().kind,
            DriverErrorKind::NotFound
        );
        assert_eq!(
            driver.resume(&other).unwrap_err().kind,
            DriverErrorKind::NotFound
        );
        // --keep with another identity touches nothing.
        assert_eq!(
            driver.down(&other, true, StopReason::Down).unwrap().was,
            Was::Absent
        );
        assert!(present(&driver, &mine).running);
        // Without --keep whatever is there goes, and it is reported as "was absent".
        let report = driver.down(&other, false, StopReason::Down).unwrap();
        assert_eq!((report.now_absent, report.was), (true, Was::Absent));
        assert_eq!(driver.status(&mine).unwrap(), StatusReport::Absent);
    }

    #[test]
    fn serial_is_read_in_pieces_and_beyond_the_end_is_empty() {
        let driver = FakeTarget::new();
        let id = Instance::generate();
        driver.up(&launch(&id, json!({}))).unwrap();
        driver.print_serial(b"hello ");
        driver.print_serial(b"login: ");
        let first = driver.serial(&id, 0, 6).unwrap();
        assert_eq!(
            (first.bytes.as_slice(), first.next, first.size),
            (&b"hello "[..], 6, 13)
        );
        let rest = driver.serial(&id, first.next, 100).unwrap();
        assert_eq!((rest.bytes.as_slice(), rest.next), (&b"login: "[..], 13));
        let beyond = driver.serial(&id, 500, 100).unwrap();
        assert_eq!((beyond.bytes.len(), beyond.next, beyond.size), (0, 13, 13));
        // Still readable once stopped; a new boot starts over.
        driver.exit_by_itself(0);
        assert_eq!(driver.serial(&id, 0, 100).unwrap().bytes.len(), 13);
        assert_eq!(present(&driver, &id).exit.unwrap().by, ExitBy::Itself);
        driver.resume(&id).unwrap();
        let fresh = driver.serial(&id, 0, 100).unwrap();
        assert_eq!((fresh.boot, fresh.size), (2, 0));
    }

    #[test]
    fn the_screen_and_the_keyboard_need_a_running_target_with_a_display() {
        let driver = FakeTarget::new();
        let id = Instance::generate();
        driver.up(&launch(&id, json!({}))).unwrap();
        assert_eq!(
            driver.frame(&id).unwrap_err().kind,
            DriverErrorKind::NotReady
        );
        driver.show(720, 400, b"picture one");
        let frame = driver.frame(&id).unwrap();
        assert_eq!((frame.width, frame.height), (720, 400));
        assert_eq!(frame.sha256, hex(&Sha256::digest(b"picture one")));
        driver.show_text(&["login:", "", "x"]);
        let buffer = driver.textbuf(&id).unwrap();
        assert_eq!(buffer.cells.len(), 4000);
        assert_eq!(&buffer.cells[..4], &[b'l', 0x07, b'o', 0x07]);

        assert_eq!(
            driver
                .keys(&id, &[vec!["shift".into(), "a".into()], vec!["ret".into()]])
                .unwrap(),
            2
        );
        let refused = driver
            .keys(
                &id,
                &[
                    vec!["a".into()],
                    vec!["no-such-key".into()],
                    vec!["b".into()],
                ],
            )
            .unwrap_err();
        assert_eq!(
            (refused.kind, refused.sent),
            (DriverErrorKind::Invalid, Some(1))
        );
        assert_eq!(driver.keys_received().len(), 3);
        assert_eq!(driver.serial_write(&id, b"root\n").unwrap(), 5);
        assert_eq!(driver.serial_received(), b"root\n");
        assert_eq!(
            driver
                .keys(&id, &vec![vec!["a".to_string()]; KEYS_PER_CALL + 1])
                .unwrap_err()
                .kind,
            DriverErrorKind::Usage
        );

        driver.set_busy(true);
        assert_eq!(driver.frame(&id).unwrap_err().kind, DriverErrorKind::Busy);
        driver.set_busy(false);

        driver.lose_the_emulator();
        let status = present(&driver, &id);
        assert_eq!(status.exit.unwrap().by, ExitBy::Unknown);
        assert_eq!(status.stopped_at, None);
        for kind in [
            driver.frame(&id).unwrap_err().kind,
            driver.textbuf(&id).unwrap_err().kind,
            driver.keys(&id, &[vec!["a".into()]]).unwrap_err().kind,
            driver.serial_write(&id, b"x").unwrap_err().kind,
        ] {
            assert_eq!(kind, DriverErrorKind::NotRunning);
        }

        let blind = Instance::generate();
        driver
            .up(&launch(&blind, json!({"display": false})))
            .unwrap();
        assert_eq!(
            driver.frame(&blind).unwrap_err().kind,
            DriverErrorKind::Invalid
        );
        assert_eq!(
            driver.keys(&blind, &[vec!["a".into()]]).unwrap_err().kind,
            DriverErrorKind::Invalid
        );
        let arm = Instance::generate();
        driver
            .up(&launch(&arm, json!({"arch": "aarch64"})))
            .unwrap();
        assert_eq!(
            driver.textbuf(&arm).unwrap_err().kind,
            DriverErrorKind::Unsupported
        );
    }

    #[test]
    fn a_failed_start_leaves_nothing_new_and_a_failed_restart_leaves_what_was() {
        let driver = FakeTarget::new();
        let id = Instance::generate();
        let mut failure = DriverError::new(DriverErrorKind::StartFailed, "the emulator exited");
        failure.stderr_tail = vec!["could not bind port 2222".to_string()];
        driver.fail_next_start(failure.clone());
        assert_eq!(driver.up(&launch(&id, json!({}))).unwrap_err(), failure);
        assert_eq!(driver.status(&id).unwrap(), StatusReport::Absent);

        driver.up(&launch(&id, json!({}))).unwrap();
        driver.print_serial(b"installed");
        driver.down(&id, true, StopReason::Down).unwrap();
        driver.fail_next_start(failure.clone());
        assert_eq!(driver.resume(&id).unwrap_err(), failure);
        let status = present(&driver, &id);
        assert!(!status.running);
        assert_eq!((status.boot, status.serial_bytes), (1, 9));
        assert_eq!(driver.resume(&id).unwrap().boot, 2);
        assert_eq!(
            driver.resume(&id).unwrap_err().kind,
            DriverErrorKind::Running
        );
    }

    #[test]
    fn a_forwarded_port_is_reported_only_when_the_definition_has_ssh() {
        let driver = FakeTarget::new();
        let id = Instance::generate();
        let up = driver
            .up(&launch(
                &id,
                json!({"access": {"ssh": {"user": "root", "password": "test"}}}),
            ))
            .unwrap();
        assert_eq!(up.ssh_port, Some(HOST_SSH_PORT));
        assert_eq!(present(&driver, &id).ssh_port, Some(HOST_SSH_PORT));
        assert_eq!(driver.calls(), ["up", "status"].map(String::from).to_vec());
    }
}
