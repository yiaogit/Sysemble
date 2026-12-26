//! Peer targets: a target that runs on the host beside the workspace, in a
//! virtual machine of the host's own virtualization (design 0025; MP
//! contract, first package).
//!
//! The workspace is not involved once the image has been taken from its
//! shared directory: the runtime starts the helper in its target mode
//! (`sysemble-vm serve --mode target`) and talks to it over its control
//! channel. Everything a peer target has lives in one directory of the
//! runtime's, inside the target's own store (`<store>/peer`): the clone of
//! the image, the firmware's variables, the serial log, the last frame.
//!
//! * [`checker`] — the second machine of a sealed verdict, which holds the
//!   SSH client (MP2b contract).
//! * [`clone`] — taking the image without trusting the directory it is in.
//! * [`keymap`] — the emulator's key names as the host's keys.
//! * [`local_images`](crate::local_images) — the images a person installed.
//! * [`net`] — the network card's other end: SSH in, nothing out (P1b).
//! * [`own_image`] — the images of the checker and the reader.
//! * [`reader`] — the machine that looks at a system's disk from outside
//!   (AU contract).
//! * [`room`] — the memory of machines, counted from before their launch.
//! * [`PeerDriver`] — the driver interface for a peer target.

pub mod checker;
pub mod clone;
pub mod devices;
pub mod fake;
pub mod keymap;
pub mod net;
pub mod own_image;
pub mod reader;
pub mod room;
pub mod suspend;

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sysemble_api::{
    local_image_name, PeerNetworkMode, PeerNetworkStatus, PeerTargetStatus, PointerAction,
    TargetWindowStatus, PEER_SILENT_SERIAL_AFTER_S, PEER_SILENT_SERIAL_HINT, POINTER_ACTIONS_MAX,
};

use super::driver::{
    DownReport, DriverError, DriverErrorKind, EmulatorInfo, ExecReport, ExitBy, ExitInfo, Frame,
    Login, Moved, PointerReceipt, PresentStatus, SerialChunk, StatusReport, StopReason,
    TargetDriver, TextBuffer, UpReport, Was, KEYS_PER_CALL, KEY_GAP_MS, KEY_HOLD_MS,
    POINTER_GAP_MS, SERIAL_WRITE_MAX,
};
use super::launch::{Instance, LaunchSpec};
use crate::local_images::{LocalImages, Unusable};
use crate::supervisor::window::{WindowKey, WindowLedger};
use crate::supervisor::window_receipts::{WindowGone, WindowWaiter};
use crate::supervisor::{SaveSupport, WindowAction, WindowCause};
use room::{Occupant, Room, Rooms, Stage};

/// The name of a peer target's directory inside its store.
pub const PEER_DIR: &str = "peer";

/// The size a peer target's screen starts with (MP contract item 4). The
/// guest may change it: [`PeerDriver::screen_size`] is the size it has now.
pub const PEER_DISPLAY: (u32, u32) = (1280, 800);

/// How long the helper may take to have the machine running.
const START_TIMEOUT: Duration = Duration::from_secs(60);
/// How long it may take to have it running from a kept memory, which is
/// gigabytes to read.
const RESTORE_TIMEOUT: Duration = Duration::from_secs(300);
/// How long an ordinary question to the helper may take.
const ASK_TIMEOUT: Duration = Duration::from_secs(20);

const STATE_FILE: &str = "peer.json";
const SERIAL_LOG: &str = "serial.log";
const HELPER_LOG: &str = "helper.log";
const FRAME_FILE: &str = "frame.png";

/// What the helper needs to start a peer target's machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerSpec {
    /// The target's directory: the helper's state directory.
    pub dir: PathBuf,
    /// The target's name, for the helper's log.
    pub name: String,
    pub disk: PathBuf,
    pub cpus: u32,
    pub memory_mb: u64,
    pub display: (u32, u32),
    /// Where the helper's own log goes.
    pub log: PathBuf,
    /// A network card, its other end handed over with the launch (MP
    /// contract item 10); `false`: none.
    pub network: bool,
    /// The target's key in the window ledger; `None`: it can have no window
    /// (a verdict's own target).
    pub window: Option<WindowKey>,
    /// A card that reaches out and sound (design 0029); none by default.
    pub devices: devices::MachineDevices,
    /// The kept memory the machine goes on from instead of booting (design
    /// 0028); `None`: it boots.
    pub restore: Option<PathBuf>,
    /// An installer disc: read-only removable storage (design 0031 §7).
    pub disc: Option<PathBuf>,
    /// The disks beside the main one, in the order the guest sees them.
    pub extras: Vec<PeerDisk>,
}

/// A disk beside the main one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerDisk {
    pub path: PathBuf,
    pub kind: PeerDiskKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerDiskKind {
    /// A disk like the main one.
    Data,
    /// Removable storage: a USB stick.
    Removable { readonly: bool },
}

/// An answer the helper gave that was not `ok`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub message: String,
    /// What kind of refusal, when the helper says: `invalid`, `paused`.
    pub kind: Option<String>,
}

/// Starts helpers. The real one runs `sysemble-vm`; tests put a stand-in.
pub trait PeerHost: Send + Sync {
    /// `net`: the helper's end of the network card's frame pair, exactly
    /// when `spec.network`.
    fn launch(&self, spec: &PeerSpec, net: Option<OwnedFd>)
        -> Result<Box<dyn PeerProcess>, String>;
}

/// How a peer target is reached for a command or a file (MP contract item
/// 11, revision 2): the workspace's own tool, the same as for an emulated
/// target, logs in through the target's socket file forwarded into the
/// workspace. The supervisor provides it; tests put a stand-in.
pub trait PeerReach: Send + Sync {
    /// Make the socket file `local` reachable inside the workspace, under
    /// a name made of `mark`; where it is there, and what keeps it there.
    fn forward(
        &self,
        mark: &str,
        local: &Path,
    ) -> Result<(String, crate::exec::Forward), DriverError>;
    /// How single ports of the target are looked at in this boot, told
    /// before [`forward`](Self::forward). Only a sealed verdict's checker
    /// takes it.
    fn ports(&self, _ports: Arc<dyn net::ports::PortProbe>) {}
    /// The workspace's tool, logging in through `remote` (a path in the
    /// workspace) instead of a forwarded port.
    fn tool(&self, remote: &str) -> Result<Arc<dyn TargetDriver>, DriverError>;
}

/// One running helper.
pub trait PeerProcess: Send {
    /// Wait until the machine runs; its start time (RFC 3339, UTC).
    fn wait_started(&mut self, timeout: Duration) -> Result<String, String>;
    /// One question, one answer. `Err(Ok(refused))` is an answer that is not
    /// `ok`; `Err(Err(message))` no answer at all.
    fn ask(
        &mut self,
        question: &Value,
        timeout: Duration,
    ) -> Result<Value, Result<Refused, String>>;
    /// Send a `window` command. The receipt is waited for at the waiter,
    /// after the process has been let go of; the waiter tells a helper that
    /// went away from one that did not answer in time.
    fn send_window(
        &mut self,
        id: u64,
        action: WindowAction<'_>,
        cause: WindowCause,
    ) -> Result<WindowWaiter, WindowGone>;
    /// `None` while it runs; its exit code once it has ended (`None` inside
    /// when a signal ended it).
    fn exited(&mut self) -> Option<Option<i32>>;
    /// Whether the machine can be kept with its memory, as the helper said
    /// when it had started.
    fn save_support(&self) -> SaveSupport {
        SaveSupport::default()
    }
    /// Cut the power: the machine stops at once and the helper ends. Its
    /// exit code, when it ended by itself in time.
    fn stop(&mut self) -> Option<i32>;
    fn pid(&self) -> u32;
    /// The end of its log, for a message.
    fn log_tail(&self) -> String;
}

/// What is kept in a peer target's directory about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PeerState {
    instance: String,
    boot: u32,
    /// What the definition gave it, for starting it again.
    cpus: u32,
    memory_mb: u64,
    started_at: String,
    #[serde(default)]
    stopped_at: Option<String>,
    #[serde(default)]
    exit_code: Option<i32>,
    /// `itself`, `down`, `cut` or `unknown`.
    #[serde(default)]
    ended_by: Option<String>,
    /// Bytes copied instead of cloned when the image was put in place.
    #[serde(default)]
    copied_bytes: Option<u64>,
    /// The guest port connections are forwarded to; `None`: no network
    /// card (`network: none`, and every target of the first half).
    #[serde(default)]
    network_port: Option<u16>,
    /// What this boot was given beyond the usual devices (design 0029):
    /// going on from its memory takes the same. The next boot is asked
    /// anew.
    #[serde(default)]
    outbound: bool,
    #[serde(default)]
    sound: bool,
    /// The disks beside the main one that its definition gave it; they are
    /// in its directory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    extras: Vec<KeptDisk>,
}

/// A disk beside the main one, in the target's directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct KeptDisk {
    file: String,
    removable: bool,
    readonly: bool,
}

fn by_name(by: ExitBy) -> &'static str {
    match by {
        ExitBy::Itself => "itself",
        ExitBy::Down => "down",
        ExitBy::Cut => "cut",
        ExitBy::Unknown => "unknown",
    }
}

fn by_of(name: Option<&str>) -> ExitBy {
    match name {
        Some("itself") => ExitBy::Itself,
        Some("down") => ExitBy::Down,
        Some("cut") => ExitBy::Cut,
        _ => ExitBy::Unknown,
    }
}

/// A helper the runtime started, with what it needs to answer for it.
struct Machine {
    process: Box<dyn PeerProcess>,
    boot: u32,
    /// `workspace/target`: what its room is held under.
    label: String,
    /// The other end of its network card; dropped with the machine, which
    /// removes the socket file.
    net: Option<net::Forwarder>,
    /// This start's card that reaches out, and its sound.
    outbound: bool,
    sound: bool,
    /// It goes on from a kept memory: the guest has had its address since
    /// before this forwarder was there.
    resumed: bool,
    /// Its socket file forwarded into the workspace, once it has been
    /// reached into: where, and what keeps it there.
    forward: Option<(String, crate::exec::Forward)>,
    /// Its memory in the host's budget, until its helper is gone.
    room: Option<Room>,
}

impl Machine {
    /// Cut its power; its exit code. Its memory is free only then.
    fn stop(&mut self) -> Option<i32> {
        let code = self.process.stop();
        self.room = None;
        code
    }

    /// Whether its helper has ended, and how; one that has takes no memory.
    fn exited(&mut self) -> Option<Option<i32>> {
        let ended = self.process.exited();
        if ended.is_some() {
            self.room = None;
        }
        ended
    }
}

/// The helpers of every peer target this runtime has started, by the
/// target's identity. Owned by the supervisor: they live as long as it.
#[derive(Default)]
pub struct PeerMachines {
    machines: Mutex<BTreeMap<String, Arc<Mutex<Machine>>>>,
    rooms: Arc<Rooms>,
    /// How many ports a millisecond a look at all of them asks; `None`: the
    /// forwarder's own pace.
    sweep_per_ms: Option<u64>,
}

impl PeerMachines {
    pub fn new() -> Self {
        Self::default()
    }

    /// The same, asking all ports of a machine at another pace (tests: a
    /// stand-in has no packet filter to be careful of).
    pub fn sweeping_at(sweep_per_ms: Option<u64>) -> Self {
        let mut machines = Self::default();
        machines.sweep_per_ms = sweep_per_ms;
        machines
    }

    fn get(&self, instance: &Instance) -> Option<Arc<Mutex<Machine>>> {
        self.machines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(instance.as_str())
            .cloned()
    }

    fn insert(&self, instance: &Instance, machine: Machine) {
        self.machines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(instance.as_str().to_string(), Arc::new(Mutex::new(machine)));
    }

    /// A machine that was taken out for a while.
    fn put_back(&self, instance: &Instance, machine: Arc<Mutex<Machine>>) {
        self.machines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(instance.as_str().to_string(), machine);
    }

    fn remove(&self, instance: &Instance) -> Option<Arc<Mutex<Machine>>> {
        self.machines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(instance.as_str())
    }

    /// Where the memory of these machines is held.
    pub fn rooms(&self) -> &Arc<Rooms> {
        &self.rooms
    }

    /// What asks `instance`'s forwarding loop for connections (a port
    /// forward); `None` when it does not run or has no network card.
    pub fn dialer(&self, instance: &Instance) -> Option<net::dial::Dialer> {
        self.get(instance)?
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .net
            .as_ref()
            .map(net::Forwarder::dialer)
    }

    /// Everyone who takes memory: the machines that run or are being
    /// started or stopped, and what is held for those to come.
    pub fn takers(&self) -> Vec<Occupant> {
        let machines: Vec<_> = self
            .machines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .cloned()
            .collect();
        for machine in machines {
            // One that ended by itself gives its room back when it is
            // looked at. One that is being asked something, or is being
            // stopped, is there still.
            match machine.try_lock() {
                Ok(mut machine) => drop(machine.exited()),
                Err(TryLockError::Poisoned(poisoned)) => drop(poisoned.into_inner().exited()),
                Err(TryLockError::WouldBlock) => {}
            }
        }
        self.rooms.occupants()
    }

    /// The labels of [`takers`](Self::takers) and the memory of each, in
    /// that order.
    pub fn occupants(&self) -> Vec<(String, u64)> {
        self.takers()
            .into_iter()
            .map(|one| (one.label, one.memory_mb))
            .collect()
    }

    /// How many are running now.
    pub fn running(&self) -> usize {
        let machines: Vec<_> = self
            .machines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .cloned()
            .collect();
        machines
            .iter()
            .filter(|machine| {
                machine
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .exited()
                    .is_none()
            })
            .count()
    }

    /// Stop every one (the runtime is going away: no machine is left
    /// running without it). Their directories stay, so they can be started
    /// again; what they were is recorded as cut.
    pub fn stop_all(&self) {
        let machines: Vec<_> = std::mem::take(
            &mut *self
                .machines
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
        .into_values()
        .collect();
        for machine in machines {
            stop_machine(&machine);
        }
    }

    /// Stop every one that goes by `label` and let go of what it had open,
    /// its socket file included. Goes by what is in memory alone: it opens
    /// no file, so it works when none can be opened. How many there were.
    pub fn stop_labelled(&self, label: &str) -> usize {
        let machines: Vec<_> = self
            .machines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .map(|(instance, machine)| (instance.clone(), Arc::clone(machine)))
            .collect();
        let mut stopped = 0;
        for (instance, machine) in machines {
            let mine = machine
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .label
                == label;
            if mine {
                self.machines
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .remove(&instance);
                stop_machine(&machine);
                stopped += 1;
            }
        }
        stopped
    }
}

/// Cut its power if it runs; its exit code.
fn stop_machine(machine: &Mutex<Machine>) -> Option<i32> {
    let mut machine = machine
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match machine.exited() {
        None => machine.stop(),
        Some(code) => code,
    }
}

impl Drop for PeerMachines {
    fn drop(&mut self) {
        self.stop_all();
    }
}

/// A disk of a definition, looked at and not yet in place.
enum OpenedExtra {
    Empty(u64),
    Stick {
        image: clone::OpenedImage,
        readonly: bool,
    },
}

fn driver_error(kind: DriverErrorKind, message: impl Into<String>) -> DriverError {
    DriverError::new(kind, message)
}

fn io_error(what: &str, error: io::Error) -> DriverError {
    if error.raw_os_error() == Some(libc::ENOSPC) {
        return driver_error(
            DriverErrorKind::NoSpace,
            format!("{what}: the host's disk is full"),
        );
    }
    driver_error(DriverErrorKind::Internal, format!("{what}: {error}"))
}

/// The driver of one peer target.
pub struct PeerDriver {
    /// `<store>/peer`.
    dir: PathBuf,
    /// The workspace's shared directory on the host, where the image is
    /// taken from; `None` when the workspace shares none.
    repo: Option<PathBuf>,
    /// `workspace/target`: for messages and the budget.
    name: String,
    machines: Arc<PeerMachines>,
    host: Arc<dyn PeerHost>,
    /// Copy the image even where it could be cloned (tests).
    force_copy: bool,
    /// For a new target: the guest port of its network, `None` for no
    /// network card. A target started again keeps what it was made with.
    network_port: Option<u16>,
    /// Where socket files are made: this, 16 characters of the target's
    /// identity and `.sock` (MP contract item 10, revision 2).
    socket_stem: Option<PathBuf>,
    /// How commands and files get in; `None` where nothing is to be
    /// reached (an `up`, a `status`).
    reach: Option<Arc<dyn PeerReach>>,
    /// The disk of a verdict's peer target is put in place before the
    /// target is started: `up` starts it as it is instead of taking the
    /// image from a workspace again.
    preloaded: bool,
    /// The window ledger and the target's key in it, when it is in it. The
    /// ledger refers to nothing of the supervisor's, so holding it here
    /// makes no cycle and reading it takes none of the supervisor's locks.
    window: Option<(Arc<WindowLedger>, WindowKey)>,
    /// The person's yes to a card that reaches out, for the start this
    /// driver makes; and whether to give it sound (design 0029).
    outbound: Option<devices::OutboundGrant>,
    sound: bool,
    /// Where `image: local:<name>` is taken from.
    local_images: Option<Arc<LocalImages>>,
    /// What an installation machine has beside its main disk; said by whoever
    /// starts it, not kept here. `None`: what the definition gave.
    attached: Option<Attached>,
    /// How many bytes a GB of an empty disk is (tests make it small).
    gb: u64,
}

/// What an installation machine has beside its main disk this time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attached {
    pub disc: Option<PathBuf>,
    pub disks: Vec<PeerDisk>,
}

impl PeerDriver {
    pub fn new(
        store_dir: &Path,
        repo: Option<PathBuf>,
        name: &str,
        machines: Arc<PeerMachines>,
        host: Arc<dyn PeerHost>,
    ) -> Self {
        Self {
            dir: store_dir.join(PEER_DIR),
            repo,
            name: name.to_string(),
            machines,
            host,
            force_copy: false,
            network_port: None,
            socket_stem: None,
            reach: None,
            preloaded: false,
            window: None,
            outbound: None,
            sound: false,
            local_images: None,
            attached: None,
            gb: crate::disks::GB,
        }
    }

    pub fn copying(mut self) -> Self {
        self.force_copy = true;
        self
    }

    /// A new target gets a network card that lets connections to `port`
    /// in; `None`: no card.
    pub fn with_network(mut self, port: Option<u16>) -> Self {
        self.network_port = port;
        self
    }

    /// What the start this driver makes gives the machine beyond the usual
    /// devices. It is for this boot, going on from its memory included; the
    /// next boot is asked anew. A verdict's machine gets none of it whatever
    /// is said here.
    pub fn with_devices(mut self, outbound: Option<devices::OutboundGrant>, sound: bool) -> Self {
        self.outbound = outbound;
        self.sound = sound;
        self
    }

    fn devices(&self, instance: &Instance) -> devices::MachineDevices {
        if self.preloaded {
            return devices::MachineDevices::default();
        }
        devices::MachineDevices {
            outbound: self
                .outbound
                .clone()
                .map(|grant| devices::OutboundCard::new(grant, instance.as_str())),
            sound: self.sound,
        }
    }

    pub fn with_socket_stem(mut self, stem: PathBuf) -> Self {
        self.socket_stem = Some(stem);
        self
    }

    pub fn with_reach(mut self, reach: Arc<dyn PeerReach>) -> Self {
        self.reach = Some(reach);
        self
    }

    /// The target may have a window, kept in `ledger` under `key`.
    pub fn with_window(mut self, ledger: Arc<WindowLedger>, key: WindowKey) -> Self {
        self.window = Some((ledger, key));
        self
    }

    /// Take local images from `images`.
    pub fn with_local_images(mut self, images: Arc<LocalImages>) -> Self {
        self.local_images = Some(images);
        self
    }

    /// What the machine has beside its main disk, at every start of this
    /// driver's.
    pub fn with_attached(mut self, attached: Attached) -> Self {
        self.attached = Some(attached);
        self
    }

    pub fn with_gb(mut self, bytes: u64) -> Self {
        self.gb = bytes;
        self
    }

    /// The size of the screen as the helper last reported it; the size it
    /// starts with while the helper has not said, when it does not run, and
    /// for a target without a place in the ledger.
    ///
    /// For what is reported about the target. The pointer does not use it:
    /// the helper checks a position, converts it and answers with the size
    /// from one reading of its own, which this could only lag behind.
    pub fn screen_size(&self) -> (u32, u32) {
        self.window
            .as_ref()
            .and_then(|(ledger, key)| ledger.snapshot(key))
            .map_or(PEER_DISPLAY, |snapshot| {
                (snapshot.state.width, snapshot.state.height)
            })
    }

    /// What `target.status` says of the window. `answered`: whether the
    /// helper has just answered the status question; `None` when the
    /// machine does not run and was not asked (MV contract 2.2 item 8).
    /// Read after the question, whose answer has updated the ledger.
    fn window_status(&self, answered: Option<bool>) -> TargetWindowStatus {
        let last = answered
            .and(self.window.as_ref())
            .and_then(|(ledger, key)| ledger.snapshot(key));
        let known = answered.unwrap_or(true);
        match last {
            Some(last) => TargetWindowStatus {
                known,
                as_of: last.as_of,
                open: last.state.open,
                fullscreen: last.state.fullscreen,
                resizes: last.state.resizes,
                current_width: last.state.width,
                current_height: last.state.height,
            },
            None => TargetWindowStatus {
                known,
                ..no_window_open()
            },
        }
    }

    /// Whether `instance`'s machine runs, without waiting for a question it
    /// is being asked: one that is being asked something runs.
    pub fn is_running(&self, instance: &Instance) -> bool {
        let Some(machine) = self.machines.get(instance) else {
            return false;
        };
        let ended = match machine.try_lock() {
            Ok(mut machine) => machine.exited(),
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().exited(),
            Err(TryLockError::WouldBlock) => None,
        };
        if let Some(code) = ended {
            self.ended(instance, code, ExitBy::Itself);
        }
        ended.is_none()
    }

    /// Send a `window` command to `instance`'s helper. The machine is held
    /// only while the command is written, not while its receipt is awaited.
    pub fn send_window(
        &self,
        instance: &Instance,
        id: u64,
        action: WindowAction<'_>,
        cause: WindowCause,
    ) -> Result<WindowWaiter, WindowGone> {
        let machine = self.machines.get(instance).ok_or(WindowGone)?;
        let mut machine = machine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        machine.process.send_window(id, action, cause)
    }

    /// The disk is already in `self.dir` (a verdict's own clone from the
    /// artifact store): do not clear the directory or clone again.
    pub fn preloaded(mut self) -> Self {
        self.preloaded = true;
        self
    }

    /// Start a peer target whose disk was put in place beforehand (a
    /// verdict's clone of the artifact store's copy).
    fn up_preloaded(&self, launch: &LaunchSpec) -> Result<UpReport, DriverError> {
        self.start_on_disk(&launch.instance, launch.cpus, launch.memory_mb)
    }

    /// Start a new machine on the disk that is in `self.dir`. When it does
    /// not start, nothing is left of the directory.
    pub fn start_on_disk(
        &self,
        instance: &Instance,
        cpus: u32,
        memory_mb: u64,
    ) -> Result<UpReport, DriverError> {
        if self.machines.get(instance).is_some() {
            return Err(driver_error(
                DriverErrorKind::Running,
                format!("the peer target `{}` is running", self.name),
            ));
        }
        if !self.dir.join(clone::DISK_NAME).is_file() {
            return Err(driver_error(
                DriverErrorKind::Invalid,
                "the verdict's disk is not in place",
            ));
        }
        let state = PeerState {
            instance: instance.as_str().to_string(),
            boot: 1,
            cpus,
            memory_mb,
            started_at: now(),
            stopped_at: None,
            exit_code: None,
            ended_by: None,
            copied_bytes: None,
            network_port: self.network_port,
            outbound: false,
            sound: false,
            extras: Vec::new(),
        };
        let made = (|| {
            self.save(&state)?;
            self.start(instance, state)
        })();
        if made.is_err() {
            let _ = fs::remove_dir_all(&self.dir);
        }
        made
    }

    fn open_shared(&self, relative: &str) -> Result<clone::OpenedImage, DriverError> {
        let repo = self.repo.as_deref().ok_or_else(|| {
            driver_error(
                DriverErrorKind::Invalid,
                "image: this workspace shares no directory, so there is no image to take",
            )
        })?;
        clone::open_image(repo, relative)
            .map_err(|refusal| driver_error(DriverErrorKind::Invalid, refusal.0))
    }

    fn open_local(&self, name: &str) -> Result<crate::local_images::OpenedLocal, DriverError> {
        let images = self.local_images.as_ref().ok_or_else(|| {
            driver_error(
                DriverErrorKind::Internal,
                "no place is set to take local images from",
            )
        })?;
        images.open(name).map_err(|unusable| {
            let kind = match unusable {
                Unusable::Missing(_) => DriverErrorKind::NotFound,
                Unusable::Damaged(_) => DriverErrorKind::Invalid,
            };
            driver_error(kind, unusable.message())
        })
    }

    /// Look at the disks a definition gives beside the main one: whether the
    /// empty ones fit, and the images the way the main one is.
    fn open_extras(&self, launch: &LaunchSpec) -> Result<Vec<OpenedExtra>, DriverError> {
        let empty: u64 = launch
            .disks
            .iter()
            .filter_map(|disk| disk.blank_gb)
            .map(|size| u64::from(size).saturating_mul(self.gb))
            .sum();
        if empty > 0 {
            let near = self.dir.ancestors().find(|dir| dir.is_dir());
            if let Err(short) = crate::disks::room_for(near.unwrap_or(&self.dir), empty, None) {
                return Err(driver_error(
                    DriverErrorKind::NoSpace,
                    format!(
                        "disks: the empty disks may take {} bytes, margin included, and {} are free on the host",
                        short.needed, short.free
                    ),
                ));
            }
        }
        launch
            .disks
            .iter()
            .map(|disk| match (&disk.path, disk.blank_gb) {
                (Some(path), _) => self
                    .open_shared(path)
                    .map(|image| OpenedExtra::Stick {
                        image,
                        readonly: !disk.writable,
                    })
                    .map_err(|mut error| {
                        error.message = format!("disks: {}", error.message);
                        error
                    }),
                (None, size) => Ok(OpenedExtra::Empty(
                    u64::from(size.unwrap_or(1)).saturating_mul(self.gb),
                )),
            })
            .collect()
    }

    /// Put them in the target's directory.
    fn place_extras(&self, extras: &[OpenedExtra]) -> Result<Vec<KeptDisk>, DriverError> {
        let placed = |error| io_error("a disk cannot be put in place", error);
        extras
            .iter()
            .enumerate()
            .map(|(index, extra)| {
                let number = index + 1;
                match extra {
                    OpenedExtra::Empty(bytes) => {
                        let file = format!("blank-{number}.img");
                        crate::disks::create_blank(&self.dir.join(&file), *bytes)
                            .map_err(placed)?;
                        Ok(KeptDisk {
                            file,
                            removable: false,
                            readonly: false,
                        })
                    }
                    OpenedExtra::Stick { image, readonly } => {
                        let file = format!("stick-{number}.img");
                        clone::place_as(image, &self.dir, &file, self.force_copy)
                            .map_err(placed)?;
                        Ok(KeptDisk {
                            file,
                            removable: true,
                            readonly: *readonly,
                        })
                    }
                }
            })
            .collect()
    }

    /// Press the power button of `instance`'s machine. The guest decides
    /// what comes of it: whether the machine ends is seen later.
    pub fn press_power(&self, instance: &Instance) -> Result<(), DriverError> {
        self.ask(instance, &json!({"cmd": "shutdown"}), ASK_TIMEOUT)
            .map(|_| ())
    }

    /// The target's mark in the names of its socket files: 16 hexadecimal
    /// characters of its identity.
    pub fn mark(instance: &Instance) -> String {
        hex_sha256(instance.as_str().as_bytes())[..16].to_string()
    }

    /// The socket file of `instance`'s forwarder.
    fn socket_of(&self, instance: &Instance) -> Result<PathBuf, DriverError> {
        let stem = self.socket_stem.as_ref().ok_or_else(|| {
            driver_error(
                DriverErrorKind::Internal,
                "no place is set for a peer target's socket file",
            )
        })?;
        let mut name = stem.as_os_str().to_owned();
        name.push(format!("{}.sock", Self::mark(instance)));
        Ok(PathBuf::from(name))
    }

    /// The socket file through which `instance`'s network lets connections
    /// in while it runs.
    pub fn network_socket(&self, instance: &Instance) -> Result<PathBuf, DriverError> {
        self.socket_of(instance)
    }

    /// The serial log of the present boot, where the helper writes it.
    pub fn serial_path(&self) -> PathBuf {
        self.dir.join(SERIAL_LOG)
    }

    fn state_path(&self) -> PathBuf {
        self.dir.join(STATE_FILE)
    }

    fn load(&self) -> Option<PeerState> {
        let text = fs::read(self.state_path()).ok()?;
        serde_json::from_slice(&text).ok()
    }

    fn save(&self, state: &PeerState) -> Result<(), DriverError> {
        let text = serde_json::to_vec_pretty(state)
            .map_err(|error| driver_error(DriverErrorKind::Internal, error.to_string()))?;
        let temporary = self.dir.join(format!("{STATE_FILE}.tmp"));
        let written =
            fs::write(&temporary, text).and_then(|()| fs::rename(&temporary, self.state_path()));
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written.map_err(|error| io_error("the peer target's state cannot be written", error))
    }

    /// What is kept about `instance`; `None` when the directory is not
    /// that target's (or there is none).
    fn state_of(&self, instance: &Instance) -> Option<PeerState> {
        self.load()
            .filter(|state| state.instance == instance.as_str())
    }

    fn not_found(&self) -> DriverError {
        driver_error(
            DriverErrorKind::NotFound,
            format!("there is no peer target `{}`", self.name),
        )
    }

    fn spec(&self, cpus: u32, memory_mb: u64) -> PeerSpec {
        PeerSpec {
            dir: self.dir.clone(),
            // The helper takes a name without `/`: `workspace.target`.
            name: self.name.replace('/', "."),
            disk: self.dir.join(clone::DISK_NAME),
            cpus,
            memory_mb,
            display: PEER_DISPLAY,
            log: self.dir.join(HELPER_LOG),
            network: false,
            window: self.window.as_ref().map(|(_, key)| key.clone()),
            devices: devices::MachineDevices::default(),
            restore: None,
            disc: None,
            extras: Vec::new(),
        }
    }

    /// Start the helper for `state` (a new boot already counted in it) and
    /// wait until its machine runs.
    fn start(&self, instance: &Instance, state: PeerState) -> Result<UpReport, DriverError> {
        self.start_from(instance, state, None)
    }

    /// [`start`](Self::start), or with `memory` the same boot going on from
    /// it.
    fn start_from(
        &self,
        instance: &Instance,
        mut state: PeerState,
        memory: Option<PathBuf>,
    ) -> Result<UpReport, DriverError> {
        let resumed = memory.is_some();
        // Every boot has its own serial output: what the last one said is
        // not this one's.
        if !resumed {
            let _ = fs::remove_file(self.dir.join(SERIAL_LOG));
        }
        let _ = fs::remove_file(self.dir.join(FRAME_FILE));
        let mut spec = self.spec(state.cpus, state.memory_mb);
        spec.devices = self.devices(instance);
        let (outbound, sound) = (spec.devices.outbound.is_some(), spec.devices.sound);
        spec.restore = memory;
        match &self.attached {
            Some(attached) => {
                spec.disc = attached.disc.clone();
                spec.extras = attached.disks.clone();
            }
            None => {
                spec.extras = state
                    .extras
                    .iter()
                    .map(|disk| PeerDisk {
                        path: self.dir.join(&disk.file),
                        kind: if disk.removable {
                            PeerDiskKind::Removable {
                                readonly: disk.readonly,
                            }
                        } else {
                            PeerDiskKind::Data
                        },
                    })
                    .collect();
            }
        }
        // The forwarder is there before the machine: its card is attached
        // to it from the first frame.
        let (forwarder, card) = match state.network_port {
            Some(port) => {
                let socket = self.socket_of(instance)?;
                let usual = net::Config::default();
                let config = net::Config {
                    port,
                    // Beside a card that reaches out this one is not the way.
                    offer_route: !outbound,
                    sweep_per_ms: self.machines.sweep_per_ms.unwrap_or(usual.sweep_per_ms),
                    ..usual
                };
                let (forwarder, card) = net::Forwarder::start_as(&socket, config)
                    .map_err(|error| io_error("the peer target's network cannot be made", error))?;
                spec.network = true;
                (Some(forwarder), Some(card))
            }
            None => (None, None),
        };
        // In the budget from here on; every return below gives it back,
        // after the process.
        let room = self
            .machines
            .rooms
            .hold(&self.name, state.memory_mb, Stage::Starting);
        let mut process = self
            .host
            .launch(&spec, card)
            .map_err(|message| driver_error(DriverErrorKind::StartFailed, message))?;
        let timeout = if resumed {
            RESTORE_TIMEOUT
        } else {
            START_TIMEOUT
        };
        let started_at = match process.wait_started(timeout) {
            Ok(started_at) => started_at,
            Err(message) => {
                process.stop();
                let tail = process.log_tail();
                let mut error = driver_error(
                    DriverErrorKind::StartFailed,
                    format!("the peer target's machine did not start: {message}"),
                );
                error.stderr_tail = tail.lines().map(str::to_string).collect();
                return Err(error);
            }
        };
        if !resumed {
            state.started_at = started_at.clone();
        }
        state.stopped_at = None;
        state.exit_code = None;
        state.ended_by = None;
        (state.outbound, state.sound) = (outbound, sound);
        if let Err(error) = self.save(&state) {
            process.stop();
            return Err(error);
        }
        let pid = process.pid();
        room.becomes(&self.name, Stage::Running);
        self.machines.insert(
            instance,
            Machine {
                process,
                boot: state.boot,
                label: self.name.clone(),
                net: forwarder,
                outbound,
                sound,
                resumed,
                forward: None,
                room: Some(room),
            },
        );
        Ok(UpReport {
            boot: state.boot,
            pid,
            started_at,
            emulator: EmulatorInfo {
                binary: "sysemble-vm".to_string(),
                version: String::new(),
                machine: "peer".to_string(),
                accel: "host".to_string(),
                argv: Vec::new(),
            },
            ssh_port: None,
            disk_copied_bytes: state.copied_bytes,
        })
    }

    /// The running machine of `instance`, or why there is none: not found
    /// when the directory is not that target's, not running otherwise.
    fn running(&self, instance: &Instance) -> Result<Arc<Mutex<Machine>>, DriverError> {
        if self.state_of(instance).is_none() {
            return Err(self.not_found());
        }
        let machine = self
            .machines
            .get(instance)
            .ok_or_else(|| self.not_running())?;
        let ended = machine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .exited();
        if let Some(code) = ended {
            self.ended(instance, code, ExitBy::Itself);
            return Err(self.not_running());
        }
        Ok(machine)
    }

    fn not_running(&self) -> DriverError {
        driver_error(
            DriverErrorKind::NotRunning,
            format!("the peer target `{}` is not running", self.name),
        )
    }

    /// Its helper is seen to have ended: record how, once.
    fn ended(&self, instance: &Instance, code: Option<i32>, by: ExitBy) {
        self.machines.remove(instance);
        if let Some(mut state) = self.state_of(instance) {
            if state.stopped_at.is_none() {
                state.stopped_at = Some(crate::oplog::now_timestamp());
                state.exit_code = code;
                state.ended_by = Some(by_name(by).to_string());
                let _ = self.save(&state);
            }
        }
    }

    /// Ask the running machine of `instance`.
    fn ask(
        &self,
        instance: &Instance,
        question: &Value,
        timeout: Duration,
    ) -> Result<Value, DriverError> {
        let machine = self.running(instance)?;
        let answer = machine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .process
            .ask(question, timeout);
        answer.map_err(|failure| match failure {
            Ok(refused) => match refused.kind.as_deref() {
                Some("invalid") => driver_error(DriverErrorKind::Invalid, refused.message),
                Some("paused") => driver_error(
                    DriverErrorKind::Invalid,
                    format!(
                        "the peer target `{}` is paused, and what is sent to it now would only arrive once it runs again",
                        self.name
                    ),
                ),
                Some("no_picture") => driver_error(DriverErrorKind::NotReady, refused.message),
                _ => driver_error(
                    DriverErrorKind::Internal,
                    format!("the peer target's helper refused: {}", refused.message),
                ),
            },
            Err(message) => {
                if machine
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .exited()
                    .is_some()
                {
                    return self.not_running();
                }
                driver_error(
                    DriverErrorKind::Timeout,
                    format!("the peer target's helper did not answer: {message}"),
                )
            }
        })
    }

    /// The workspace's tool, reaching the running `instance` through its
    /// socket file forwarded into the workspace: forwarded the first time,
    /// and again when the forward has gone (the workspace was started
    /// again, say).
    fn reached(&self, instance: &Instance) -> Result<Arc<dyn TargetDriver>, DriverError> {
        let reach = self.reach.clone().ok_or_else(|| {
            driver_error(
                DriverErrorKind::Internal,
                "nothing is set to reach into a peer target with",
            )
        })?;
        let machine = self.running(instance)?;
        let (standing, ports) = {
            let mut machine = machine
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(ports) = machine.net.as_ref().map(net::Forwarder::ports) else {
                return Err(driver_error(
                    DriverErrorKind::Invalid,
                    format!(
                        "the peer target `{}` has no way in or out: it has no network card",
                        self.name
                    ),
                ));
            };
            let alive = machine
                .forward
                .as_mut()
                .is_some_and(|(_, forward)| forward.alive());
            let standing = if alive {
                machine.forward.as_ref().map(|(remote, _)| remote.clone())
            } else {
                machine.forward = None;
                None
            };
            (standing, ports)
        };
        let remote = match standing {
            Some(remote) => remote,
            None => {
                // Made without holding the machine: it takes a moment, and
                // the target's status is served meanwhile.
                let socket = self.socket_of(instance)?;
                reach.ports(Arc::new(ports));
                let (remote, forward) = reach.forward(&Self::mark(instance), &socket)?;
                let mut machine = machine
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let first = match machine.forward.as_mut() {
                    Some((first, kept)) => kept.alive().then(|| first.clone()),
                    None => None,
                };
                match first {
                    // Another call made one meanwhile: the first one stays.
                    Some(first) => first,
                    None => {
                        machine.forward = Some((remote.clone(), forward));
                        remote
                    }
                }
            }
        };
        reach.tool(&remote)
    }

    fn serial_bytes(&self) -> u64 {
        fs::metadata(self.dir.join(SERIAL_LOG))
            .map(|metadata| metadata.len())
            .unwrap_or(0)
    }

    fn present(
        &self,
        state: &PeerState,
        running: bool,
        paused: bool,
        pid: Option<u32>,
        window: TargetWindowStatus,
    ) -> PresentStatus {
        PresentStatus {
            running,
            boot: state.boot,
            pid,
            started_at: state.started_at.clone(),
            stopped_at: if running {
                None
            } else {
                state.stopped_at.clone()
            },
            exit: (!running).then(|| ExitInfo {
                code: state.exit_code,
                signal: None,
                by: by_of(state.ended_by.as_deref()),
            }),
            serial_bytes: self.serial_bytes(),
            ssh_port: None,
            saves: Vec::new(),
            paused,
            balloon_mb: None,
            disk_errors: Vec::new(),
            links: Vec::new(),
            window: Some(Box::new(window)),
        }
    }
}

/// The window of a peer target that has none open, now, on the screen it
/// starts with.
pub(super) fn no_window_open() -> TargetWindowStatus {
    let (current_width, current_height) = PEER_DISPLAY;
    TargetWindowStatus {
        known: true,
        as_of: now(),
        open: false,
        fullscreen: false,
        resizes: false,
        current_width,
        current_height,
    }
}

/// The time now, in the record's format.
fn now() -> String {
    crate::oplog::now_timestamp()
}

/// The lowercase hexadecimal SHA-256 of `bytes`.
fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn pointer_action_on_the_wire(action: &PointerAction) -> Value {
    match *action {
        PointerAction::Move { x, y } => json!({"action": "move", "x": x, "y": y}),
        PointerAction::Press(button) => json!({"action": "press", "button": button.as_str()}),
        PointerAction::Release(button) => {
            json!({"action": "release", "button": button.as_str()})
        }
        PointerAction::Click { x, y, button } => {
            json!({"action": "click", "x": x, "y": y, "button": button.as_str()})
        }
        PointerAction::Scroll { lines } => json!({"action": "scroll", "lines": lines}),
    }
}

impl TargetDriver for PeerDriver {
    fn up(&self, launch: &LaunchSpec) -> Result<UpReport, DriverError> {
        if self.preloaded {
            return self.up_preloaded(launch);
        }
        if self.machines.get(&launch.instance).is_some() {
            return Err(driver_error(
                DriverErrorKind::Running,
                format!("the peer target `{}` is running", self.name),
            ));
        }
        // Checked before anything is made (MP contract item 2).
        let (image, efi) = match local_image_name(&launch.main.path) {
            Some(name) => {
                let opened = self.open_local(name)?;
                (opened.image, Some(opened.efi))
            }
            None => (self.open_shared(&launch.main.path)?, None),
        };
        let extras = self.open_extras(launch)?;
        // Whatever an earlier target left here is not this one's.
        match fs::remove_dir_all(&self.dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(io_error(
                    "the old peer target's directory cannot be removed",
                    error,
                ));
            }
            _ => {}
        }
        if let Some(parent) = self.dir.parent() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)
                .map_err(|error| io_error("the target's directory cannot be made", error))?;
        }
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&self.dir)
            .map_err(|error| io_error("the peer target's directory cannot be made", error))?;
        let made = (|| {
            let placed = match &efi {
                // The variables the installation left go with its disk: they
                // say where to start from.
                Some(efi) => crate::local_images::place_efi(&self.dir, efi)
                    .and_then(|()| clone::place_sparse(&image, &self.dir, self.force_copy)),
                None => clone::place(&image, &self.dir, self.force_copy),
            }
            .map_err(|error| io_error("the image cannot be put in place", error))?;
            let extras = self.place_extras(&extras)?;
            let state = PeerState {
                instance: launch.instance.as_str().to_string(),
                boot: 1,
                cpus: launch.cpus,
                memory_mb: launch.memory_mb,
                started_at: now(),
                stopped_at: None,
                exit_code: None,
                ended_by: None,
                copied_bytes: match placed {
                    clone::Placed::Cloned => None,
                    clone::Placed::Copied(bytes) => Some(bytes),
                },
                network_port: self.network_port,
                outbound: false,
                sound: false,
                extras,
            };
            self.save(&state)?;
            self.start(&launch.instance, state)
        })();
        if made.is_err() {
            // A target that did not start leaves nothing (the clone least
            // of all: it can be large).
            let _ = fs::remove_dir_all(&self.dir);
        }
        made
    }

    fn resume(&self, instance: &Instance) -> Result<UpReport, DriverError> {
        let Some(mut state) = self.state_of(instance) else {
            return Err(self.not_found());
        };
        if let Some(machine) = self.machines.get(instance) {
            let ended = machine
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .exited();
            match ended {
                None => {
                    return Err(driver_error(
                        DriverErrorKind::Running,
                        format!("the peer target `{}` is running", self.name),
                    ))
                }
                Some(code) => {
                    self.ended(instance, code, ExitBy::Itself);
                    state = self.state_of(instance).unwrap_or(state);
                }
            }
        }
        if !self.dir.join(clone::DISK_NAME).is_file() {
            return Err(driver_error(
                DriverErrorKind::Invalid,
                "its disk is gone from the runtime's directory",
            ));
        }
        state.boot += 1;
        self.start(instance, state)
    }

    fn status(&self, instance: &Instance) -> Result<StatusReport, DriverError> {
        let Some(state) = self.state_of(instance) else {
            return Ok(StatusReport::Absent);
        };
        if let Some(machine) = self.machines.get(instance) {
            let mut machine = machine
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match machine.exited() {
                None => {
                    // A helper that does not answer does not fail the
                    // status: the report says it was not reached.
                    let answer = machine
                        .process
                        .ask(&json!({"cmd": "status"}), ASK_TIMEOUT)
                        .ok();
                    let paused = answer
                        .as_ref()
                        .and_then(|answer| answer.get("paused").and_then(Value::as_bool))
                        .unwrap_or(false);
                    let pid = Some(machine.process.pid());
                    let boot = machine.boot;
                    drop(machine);
                    let window = self.window_status(Some(answer.is_some()));
                    let mut present = self.present(&state, true, paused, pid, window);
                    present.boot = boot;
                    return Ok(StatusReport::Present(present));
                }
                Some(code) => {
                    drop(machine);
                    self.ended(instance, code, ExitBy::Itself);
                }
            }
        }
        let state = self.state_of(instance).unwrap_or(state);
        Ok(StatusReport::Present(self.present(
            &state,
            false,
            false,
            None,
            self.window_status(None),
        )))
    }

    fn down(
        &self,
        instance: &Instance,
        keep: bool,
        reason: StopReason,
    ) -> Result<DownReport, DriverError> {
        let Some(state) = self.state_of(instance) else {
            // A machine that runs is stopped even when what is kept about it
            // cannot be read (no file can be opened, say): it must not be
            // left behind.
            let Some(machine) = self.machines.remove(instance) else {
                return Ok(DownReport {
                    now_absent: true,
                    was: Was::Absent,
                    exit: None,
                });
            };
            let code = stop_machine(&machine);
            return Ok(DownReport {
                now_absent: false,
                was: Was::Running,
                exit: Some(ExitInfo {
                    code,
                    signal: None,
                    by: match reason {
                        StopReason::Down => ExitBy::Down,
                        StopReason::Cut => ExitBy::Cut,
                    },
                }),
            });
        };
        let by = match reason {
            StopReason::Down => ExitBy::Down,
            StopReason::Cut => ExitBy::Cut,
        };
        let mut was = Was::Stopped;
        let mut exit = (state.stopped_at.is_some()).then(|| ExitInfo {
            code: state.exit_code,
            signal: None,
            by: by_of(state.ended_by.as_deref()),
        });
        if let Some(machine) = self.machines.remove(instance) {
            let mut machine = machine
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match machine.exited() {
                None => {
                    let code = machine.stop();
                    was = Was::Running;
                    exit = Some(ExitInfo {
                        code,
                        signal: None,
                        by,
                    });
                    drop(machine);
                    let mut state = state.clone();
                    state.stopped_at = Some(now());
                    state.exit_code = code;
                    state.ended_by = Some(by_name(by).to_string());
                    let _ = self.save(&state);
                }
                Some(code) => {
                    exit = Some(ExitInfo {
                        code,
                        signal: None,
                        by: ExitBy::Itself,
                    });
                    drop(machine);
                    self.ended(instance, code, ExitBy::Itself);
                }
            }
        }
        if keep {
            return Ok(DownReport {
                now_absent: false,
                was,
                exit,
            });
        }
        fs::remove_dir_all(&self.dir)
            .or_else(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(error)
                }
            })
            .map_err(|error| io_error("the peer target's directory cannot be removed", error))?;
        Ok(DownReport {
            now_absent: true,
            was,
            exit,
        })
    }

    fn serial(
        &self,
        instance: &Instance,
        since: u64,
        max_bytes: u64,
    ) -> Result<SerialChunk, DriverError> {
        let Some(state) = self.state_of(instance) else {
            return Err(self.not_found());
        };
        let bytes = match fs::read(self.dir.join(SERIAL_LOG)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(io_error("the serial log cannot be read", error)),
        };
        let size = bytes.len() as u64;
        let start = since.min(size);
        let end = start.saturating_add(max_bytes).min(size);
        Ok(SerialChunk {
            boot: state.boot,
            since: start,
            next: end,
            size,
            bytes: bytes[start as usize..end as usize].to_vec(),
        })
    }

    /// Always asked without `known`: no earlier frame is kept here, so the
    /// helper writes the picture every time, at the size it has then.
    fn frame(&self, instance: &Instance) -> Result<Frame, DriverError> {
        let path = self.dir.join(FRAME_FILE);
        let answer = self.ask(
            instance,
            &json!({"cmd": "frame", "path": path.to_string_lossy()}),
            ASK_TIMEOUT,
        )?;
        let dimension = |name: &str| {
            answer
                .get(name)
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value > 0)
                .ok_or_else(|| DriverError::malformed(format!("a frame without `{name}`")))
        };
        let (width, height) = (dimension("width")?, dimension("height")?);
        let png = fs::read(&path).map_err(|error| io_error("the frame cannot be read", error))?;
        Ok(Frame {
            width,
            height,
            sha256: hex_sha256(&png),
            taken_at: now(),
            png,
        })
    }

    fn textbuf(&self, _instance: &Instance) -> Result<TextBuffer, DriverError> {
        Err(driver_error(
            DriverErrorKind::Unsupported,
            "a peer target has no text buffer",
        ))
    }

    fn keys(&self, instance: &Instance, keys: &[Vec<String>]) -> Result<u32, DriverError> {
        if keys.len() > KEYS_PER_CALL {
            return Err(driver_error(
                DriverErrorKind::Usage,
                format!("at most {KEYS_PER_CALL} presses go in one call"),
            ));
        }
        let presses = keys
            .iter()
            .map(|press| keymap::press_on_the_wire(press))
            .collect::<Result<Vec<Value>, _>>()
            .map_err(|keymap::NoKey(code)| {
                driver_error(
                    DriverErrorKind::Invalid,
                    format!("a peer target has no key `{code}`"),
                )
            })?;
        let each = u64::from(KEY_HOLD_MS + KEY_GAP_MS);
        let timeout = ASK_TIMEOUT + Duration::from_millis(each * keys.len() as u64);
        let answer = self.ask(
            instance,
            &json!({"cmd": "keys", "presses": presses, "hold_ms": KEY_HOLD_MS, "gap_ms": KEY_GAP_MS}),
            timeout,
        )?;
        answer
            .get("sent")
            .and_then(Value::as_u64)
            .and_then(|sent| u32::try_from(sent).ok())
            .filter(|sent| *sent as usize <= keys.len())
            .ok_or_else(|| DriverError::malformed("`keys` without how many were sent"))
    }

    fn pointer(
        &self,
        instance: &Instance,
        actions: &[PointerAction],
    ) -> Result<PointerReceipt, DriverError> {
        if actions.len() > POINTER_ACTIONS_MAX {
            return Err(driver_error(
                DriverErrorKind::Usage,
                format!("at most {POINTER_ACTIONS_MAX} pointer actions go in one call"),
            ));
        }
        let wire: Vec<Value> = actions.iter().map(pointer_action_on_the_wire).collect();
        let timeout =
            ASK_TIMEOUT + Duration::from_millis(POINTER_GAP_MS * actions.len() as u64 * 3);
        let answer = self.ask(
            instance,
            &json!({"cmd": "pointer", "actions": wire, "gap_ms": POINTER_GAP_MS}),
            timeout,
        )?;
        let number = |name: &str| {
            answer
                .get(name)
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| DriverError::malformed(format!("`pointer` without `{name}`")))
        };
        Ok(PointerReceipt {
            sent: number("sent")?,
            width: number("width")?,
            height: number("height")?,
        })
    }

    fn serial_write(&self, instance: &Instance, bytes: &[u8]) -> Result<u64, DriverError> {
        if bytes.len() > SERIAL_WRITE_MAX {
            return Err(driver_error(
                DriverErrorKind::Usage,
                format!("at most {SERIAL_WRITE_MAX} bytes go in one write"),
            ));
        }
        // The helper writes a few bytes at a time (a console drops what comes
        // in one burst): about a kilobyte a second.
        let timeout = ASK_TIMEOUT + Duration::from_millis(bytes.len() as u64 + 1000);
        let answer = self.ask(
            instance,
            &json!({"cmd": "serial", "data": sysemble_api::base64_encode(bytes)}),
            timeout,
        )?;
        answer
            .get("sent")
            .and_then(Value::as_u64)
            .filter(|sent| *sent <= bytes.len() as u64)
            .ok_or_else(|| DriverError::malformed("`serial` without how many bytes were sent"))
    }

    fn peer_status(&self, instance: &Instance) -> Option<PeerTargetStatus> {
        let state = self.state_of(instance)?;
        // What its forwarder has seen this boot; nothing while it is not
        // running.
        let mut seen = net::Stats::default();
        let (mut outbound, mut sound) = (false, false);
        let mut resumed = false;
        let helper_running = self.machines.get(instance).is_some_and(|machine| {
            let mut machine = machine
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let running = machine.process.exited().is_none();
            if running {
                (outbound, sound) = (machine.outbound, machine.sound);
                if let Some(forwarder) = &machine.net {
                    seen = forwarder.stats();
                }
                resumed = machine.resumed;
            }
            running
        });
        let serial_seen = self.serial_bytes() > 0;
        let silent_for = crate::oplog::parse_timestamp(&state.started_at)
            .zip(crate::oplog::parse_timestamp(&now()))
            .map(|(started, now)| now - started)
            .unwrap_or(0);
        let hint = (!serial_seen && silent_for >= PEER_SILENT_SERIAL_AFTER_S as i64 * 1000)
            .then(|| PEER_SILENT_SERIAL_HINT.to_string());
        let network = match state.network_port {
            None => PeerNetworkStatus::none(),
            Some(_) => PeerNetworkStatus {
                mode: PeerNetworkMode::Ssh,
                address: (seen.address_given || resumed)
                    .then(|| net::Config::default().guest.to_string()),
                dropped_outbound: seen.drop_outbound,
                dropped_to_gateway: seen.drop_to_gateway,
            },
        };
        Some(PeerTargetStatus {
            helper_running,
            serial_seen,
            hint,
            network,
            outbound,
            sound,
        })
    }

    fn exec(
        &self,
        instance: &Instance,
        login: &Login,
        command: &str,
        timeout: Duration,
    ) -> Result<ExecReport, DriverError> {
        self.reached(instance)?
            .exec(instance, login, command, timeout)
    }

    fn put(
        &self,
        instance: &Instance,
        login: &Login,
        from_guest_path: &str,
        to: &str,
        timeout: Duration,
    ) -> Result<Moved, DriverError> {
        self.reached(instance)?
            .put(instance, login, from_guest_path, to, timeout)
    }

    fn get(
        &self,
        instance: &Instance,
        login: &Login,
        from: &str,
        to_guest_path: &str,
        timeout: Duration,
    ) -> Result<Moved, DriverError> {
        self.reached(instance)?
            .get(instance, login, from, to_guest_path, timeout)
    }

    fn file_sha256(
        &self,
        instance: &Instance,
        login: &Login,
        path: &str,
        timeout: Duration,
    ) -> Result<Moved, DriverError> {
        self.reached(instance)?
            .file_sha256(instance, login, path, timeout)
    }

    fn look_from_outside(
        &self,
        instance: &Instance,
        question: super::outside::Question,
    ) -> Result<sysemble_api::OutsideProbeRecord, DriverError> {
        if question != super::outside::Question::EveryPort {
            return self
                .reached(instance)?
                .look_from_outside(instance, question);
        }
        // Not held while the ports are asked: that takes a while, and the
        // machine's status is served meanwhile.
        let ports = self
            .running(instance)?
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .net
            .as_ref()
            .map(net::Forwarder::ports)
            .ok_or_else(|| {
                driver_error(
                    DriverErrorKind::Invalid,
                    format!(
                        "the ports of the peer target `{}` cannot be looked at: it has no network card",
                        self.name
                    ),
                )
            })?;
        super::outside::every_port(ports.sweep(question.limit(), &|| true))
    }
}

/// Remove what peer targets left behind that no record names (MP contract
/// item 3): under `targets_root`, every `<workspace>/<target>/peer` whose
/// record is gone, is not a peer target's, or names another target. Each
/// removal is reported by its path.
pub fn sweep(targets_root: &Path, is_known: &dyn Fn(&Path, &str) -> bool) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let Ok(workspaces) = fs::read_dir(targets_root) else {
        return removed;
    };
    for workspace in workspaces.flatten() {
        let Ok(targets) = fs::read_dir(workspace.path()) else {
            continue;
        };
        for target in targets.flatten() {
            let dir = target.path().join(PEER_DIR);
            if !dir.is_dir() {
                continue;
            }
            let instance = fs::read(dir.join(STATE_FILE))
                .ok()
                .and_then(|text| serde_json::from_slice::<PeerState>(&text).ok())
                .map(|state| state.instance);
            let known = instance
                .as_deref()
                .is_some_and(|instance| is_known(&target.path(), instance));
            if !known && fs::remove_dir_all(&dir).is_ok() {
                removed.push(dir);
            }
        }
    }
    removed
}

/// Whether a method that a peer target does not have is ever going to be
/// there (MP contract item 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// This backend will not have it.
    Never,
    /// Not yet; the package that brings it, when that is settled.
    Later(Option<&'static str>),
}

/// The methods a peer target does not have, what each is called in a
/// message, and the way round it.
const GATED: &[(&str, &str, Availability, &str)] = &[
    (
        "target.checkpoint",
        "save points",
        Availability::Later(None),
        "use an `emulated` target to keep save points",
    ),
    (
        "target.restore",
        "save points",
        Availability::Later(None),
        "use an `emulated` target to keep save points",
    ),
    (
        "target.diff",
        "save points to compare",
        Availability::Later(None),
        "use an `emulated` target to keep and compare save points",
    ),
    (
        "target.fault",
        "fault injection",
        Availability::Later(None),
        "use an `emulated` target to inject faults",
    ),
    (
        "target.link",
        "named networks",
        Availability::Never,
        "a peer target is on no named network; use `emulated` targets to try networks",
    ),
    (
        "target.display",
        "a remote display",
        Availability::Never,
        "watch it frame by frame: `target frame`, or `target ui` to read the screen",
    ),
];

/// The methods that need a way into the target (MP contract items 5 and
/// 11): a network card and `access.ssh`.
pub const NEED_A_WAY_IN: &[&str] = &["target.exec", "target.copy"];

/// The refusal of `method` on a peer target that has no way in or out —
/// `network: none`, or no `access.ssh` — before anything is reserved (MP
/// contract item 5, after P1b).
pub fn no_way_in(method: &str) -> sysemble_api::ApiError {
    sysemble_api::ApiError::invalid("this target has no way in or out")
        .with_next(
            "log in at its serial console (`target input --to serial`); for SSH, remove `network: none` and write `access.ssh`",
        )
        .with_details(json!({
            "backend": "peer",
            "method": method,
            "available": "never",
            "package": null,
        }))
}

/// The refusal of `method` on a peer target, before anything is reserved or
/// started: `SYSEMBLE_INVALID_ARGUMENT`, with what is missing, whether it is
/// coming, and the way round it (MP contract item 5). `None` for a method a
/// peer target has.
pub fn refusal(method: &str) -> Option<sysemble_api::ApiError> {
    let (_, what, availability, next) = GATED.iter().find(|(name, ..)| *name == method)?;
    let (message, available, package) = match availability {
        Availability::Never => (format!("a peer target has no {what}"), "never", None),
        Availability::Later(package) => (
            match package {
                Some(package) => format!("a peer target does not have {what} yet ({package})"),
                None => format!("a peer target does not have {what} yet"),
            },
            "later",
            *package,
        ),
    };
    Some(
        sysemble_api::ApiError::invalid(message)
            .with_next(*next)
            .with_details(json!({
                "backend": "peer",
                "method": method,
                "available": available,
                "package": package,
            })),
    )
}

/// The refusal of a verdict whose definition has a peer target (MP contract
/// item 9).
pub fn verdict_refusal() -> sysemble_api::ApiError {
    sysemble_api::ApiError::invalid("verdicts on a `backend: peer` target are not there yet")
        .with_next("make the verdict with an `emulated` target, or wait for a later version")
        .with_details(json!({"backend": "peer", "available": "later", "package": null}))
}

#[cfg(test)]
mod refusal_tests {
    use super::*;
    use sysemble_api::ErrorCode;

    #[test]
    fn each_method_a_peer_target_lacks_is_refused_as_the_contract_lists_it() {
        let expected = [
            ("target.checkpoint", "later", Value::Null),
            ("target.restore", "later", Value::Null),
            ("target.diff", "later", Value::Null),
            ("target.fault", "later", Value::Null),
            ("target.link", "never", Value::Null),
            ("target.display", "never", Value::Null),
        ];
        let count = expected.len();
        for (method, available, package) in expected {
            let error = refusal(method).unwrap_or_else(|| panic!("{method} is not refused"));
            assert_eq!(error.code, ErrorCode::SysembleInvalidArgument, "{method}");
            assert_eq!(
                error.details,
                Some(
                    json!({"backend": "peer", "method": method, "available": available, "package": package})
                ),
                "{method}"
            );
            assert!(
                error.message.starts_with("a peer target "),
                "{}",
                error.message
            );
            assert!(error.next.is_some(), "{method}");
        }
        assert_eq!(GATED.len(), count);
        for method in [
            "target.status",
            "target.frame",
            "target.input",
            "target.wait",
            "target.ui",
            // P1b: there when the target has a way in (`no_way_in` when not).
            "target.exec",
            "target.copy",
        ] {
            assert!(refusal(method).is_none(), "{method}");
        }
    }

    #[test]
    fn without_a_way_in_commands_and_files_are_refused_for_good() {
        for method in NEED_A_WAY_IN {
            let error = no_way_in(method);
            assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
            assert_eq!(error.message, "this target has no way in or out");
            assert_eq!(
                error.details,
                Some(
                    json!({"backend": "peer", "method": method, "available": "never", "package": null})
                )
            );
            let next = error.next.unwrap();
            assert!(next.contains("serial"), "{next}");
            assert!(next.contains("network: none"), "{next}");
            assert!(next.contains("access.ssh"), "{next}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakePeerHost;
    use super::*;
    use crate::target::launch::{MainImage, Media};
    use std::os::unix::fs::PermissionsExt;
    use sysemble_api::{Arch, Firmware, PointerButton};

    struct Bench {
        root: PathBuf,
        host: FakePeerHost,
        machines: Arc<PeerMachines>,
    }

    impl Bench {
        fn new(tag: &str) -> Bench {
            let root = std::env::temp_dir().join(format!(
                "sysemble-peer-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("repo/images")).unwrap();
            fs::create_dir_all(root.join("targets/dev")).unwrap();
            fs::write(root.join("repo/images/a.img"), vec![5u8; 8192]).unwrap();
            Bench {
                root,
                host: FakePeerHost::new(),
                machines: Arc::new(PeerMachines::new()),
            }
        }

        fn store(&self) -> PathBuf {
            self.root.join("targets/dev/main")
        }

        fn driver(&self) -> PeerDriver {
            PeerDriver::new(
                &self.store(),
                Some(self.root.join("repo")),
                "dev/main",
                Arc::clone(&self.machines),
                Arc::new(self.host.clone()),
            )
            .copying()
        }

        fn launch(&self, image: &str) -> LaunchSpec {
            let definition: sysemble_api::TargetDefinition = serde_json::from_value(json!({
                "apiVersion": "sysemble.dev/target/v1",
                "image": image,
                "arch": "aarch64",
                "backend": "peer",
                "cpus": 3,
                "memory_mb": 1536,
            }))
            .unwrap();
            let mut launch = crate::target::launch::translate(
                &definition,
                &Instance::generate(),
                &|path| path.to_string(),
                &crate::target::launch::Seat {
                    slot: 1,
                    nics: Vec::new(),
                    clock_offset_ms: 0,
                },
            );
            assert_eq!(launch.arch, Arch::Aarch64);
            assert_eq!(launch.firmware, Firmware::Uefi);
            launch.main = MainImage {
                path: image.to_string(),
                media: Media::Disk,
            };
            launch
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            self.machines.stop_all();
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn present(report: StatusReport) -> PresentStatus {
        match report {
            StatusReport::Present(status) => status,
            StatusReport::Absent => panic!("absent"),
        }
    }

    #[test]
    fn up_takes_a_copy_into_a_directory_of_its_own_and_starts_the_helper_on_it() {
        let bench = Bench::new("up");
        let driver = bench.driver();
        let launch = bench.launch("images/a.img");
        let report = driver.up(&launch).unwrap();
        assert_eq!(report.boot, 1);
        assert_eq!(report.disk_copied_bytes, Some(8192));
        let dir = bench.store().join(PEER_DIR);
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::read(dir.join(clone::DISK_NAME)).unwrap(),
            vec![5u8; 8192]
        );
        let spec = bench.host.with(|state| state.launched.clone());
        assert_eq!(spec.len(), 1);
        assert_eq!(spec[0].disk, dir.join(clone::DISK_NAME));
        // The helper refuses a name with `/` in it.
        assert_eq!(spec[0].name, "dev.main");
        assert_eq!((spec[0].cpus, spec[0].memory_mb), (3, 1536));
        assert_eq!(spec[0].display, PEER_DISPLAY);
        // It is in the window ledger only when it was given a key.
        assert_eq!(spec[0].window, None);
        let key = WindowKey::target("dev", "main");
        assert_eq!(
            driver
                .with_window(WindowLedger::new(), key.clone())
                .spec(1, 512)
                .window,
            Some(key)
        );
        let driver = bench.driver();
        let status = present(driver.status(&launch.instance).unwrap());
        assert!(status.running);
        assert_eq!(status.boot, 1);
        assert_eq!(
            bench.machines.occupants(),
            vec![("dev/main".to_string(), 1536)]
        );
        // A second `up` of the same one: running.
        assert_eq!(
            driver.up(&launch).unwrap_err().kind,
            DriverErrorKind::Running
        );
    }

    #[test]
    fn a_refused_image_or_a_failed_start_leaves_nothing_behind() {
        let bench = Bench::new("refused");
        let driver = bench.driver();
        let mut qcow = vec![0u8; 1024];
        qcow[..4].copy_from_slice(b"QFI\xfb");
        fs::write(bench.root.join("repo/images/b.qcow2"), qcow).unwrap();
        let error = driver.up(&bench.launch("images/b.qcow2")).unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Invalid);
        assert!(error.message.starts_with("image: "), "{}", error.message);
        assert!(!bench.store().join(PEER_DIR).exists());
        assert!(bench.host.with(|state| state.launched.is_empty()));

        bench
            .host
            .with(|state| state.fail_start = Some("no virtualization".to_string()));
        let error = driver.up(&bench.launch("images/a.img")).unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::StartFailed);
        assert!(!bench.store().join(PEER_DIR).exists());
    }

    #[test]
    fn a_machine_takes_memory_from_its_launch_and_runs_only_once_it_is_up() {
        let bench = Bench::new("room");
        let driver = bench.driver();
        let launch = bench.launch("images/a.img");
        let taken = |starting| {
            vec![Occupant {
                label: "dev/main".to_string(),
                memory_mb: 1536,
                starting,
            }]
        };
        bench.host.with(|state| state.starts_held = true);
        std::thread::scope(|scope| {
            let up = scope.spawn(|| driver.up(&launch).unwrap());
            while bench.host.with(|state| state.launched.is_empty()) {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(bench.machines.takers(), taken(true));
            assert_eq!(bench.machines.running(), 0);
            assert!(!bench.driver().is_running(&launch.instance));
            bench.host.with(|state| state.starts_held = false);
            up.join().unwrap();
        });
        assert_eq!(bench.machines.takers(), taken(false));
        assert_eq!(bench.machines.running(), 1);

        // One that ended by itself is let go of at the first look.
        bench.host.with(|state| state.guest_stops = true);
        assert!(bench.machines.takers().is_empty());
        bench.host.with(|state| state.guest_stops = false);

        // A start that fails, at the launch or after it, takes nothing.
        for late in [false, true] {
            bench.host.with(|state| {
                state.never_up = late;
                state.fail_start = (!late).then(|| "no virtualization".to_string());
            });
            let error = bench.driver().resume(&launch.instance).unwrap_err();
            assert_eq!(error.kind, DriverErrorKind::StartFailed, "{late}");
            assert!(bench.machines.takers().is_empty(), "{late}");
        }
    }

    #[test]
    fn a_machine_is_stopped_when_what_is_kept_about_it_cannot_be_read() {
        let bench = Bench::new("unreadable");
        let driver = bench.driver();
        for by_label in [false, true] {
            let launch = bench.launch("images/a.img");
            driver.up(&launch).unwrap();
            let label = bench.machines.occupants()[0].0.clone();
            fs::remove_file(driver.state_path()).unwrap();
            if by_label {
                assert_eq!(bench.machines.stop_labelled("another"), 0);
                assert_eq!(bench.machines.running(), 1);
                assert_eq!(bench.machines.stop_labelled(&label), 1);
            } else {
                let down = driver
                    .down(&launch.instance, false, StopReason::Down)
                    .unwrap();
                assert_eq!(down.was, Was::Running);
            }
            assert!(bench.machines.occupants().is_empty(), "{by_label}");
        }
    }

    #[test]
    fn down_keeping_it_then_starting_it_again_counts_boots_and_down_removes_the_clone() {
        let bench = Bench::new("again");
        let driver = bench.driver();
        let launch = bench.launch("images/a.img");
        driver.up(&launch).unwrap();
        let down = driver
            .down(&launch.instance, true, StopReason::Down)
            .unwrap();
        assert_eq!(down.was, Was::Running);
        assert!(!down.now_absent);
        assert_eq!(down.exit.unwrap().by, ExitBy::Down);
        let stopped = present(driver.status(&launch.instance).unwrap());
        assert!(!stopped.running);
        assert_eq!(stopped.exit.unwrap().by, ExitBy::Down);
        assert!(stopped.stopped_at.is_some());
        assert!(bench.machines.occupants().is_empty());

        let again = driver.resume(&launch.instance).unwrap();
        assert_eq!(again.boot, 2);
        assert_eq!(present(driver.status(&launch.instance).unwrap()).boot, 2);
        // What it was given stays.
        let specs = bench.host.with(|state| state.launched.clone());
        assert_eq!((specs[1].cpus, specs[1].memory_mb), (3, 1536));

        let down = driver
            .down(&launch.instance, false, StopReason::Down)
            .unwrap();
        assert!(down.now_absent);
        assert!(!bench.store().join(PEER_DIR).exists());
        assert!(matches!(
            driver.status(&launch.instance).unwrap(),
            StatusReport::Absent
        ));
        assert_eq!(
            driver.resume(&launch.instance).unwrap_err().kind,
            DriverErrorKind::NotFound
        );
    }

    #[test]
    fn a_machine_that_stopped_by_itself_is_seen_stopped_by_itself() {
        let bench = Bench::new("itself");
        let driver = bench.driver();
        let launch = bench.launch("images/a.img");
        driver.up(&launch).unwrap();
        bench.host.with(|state| state.guest_stops = true);
        let status = present(driver.status(&launch.instance).unwrap());
        assert!(!status.running);
        let exit = status.exit.unwrap();
        assert_eq!((exit.code, exit.by), (Some(0), ExitBy::Itself));
        assert_eq!(
            driver
                .keys(&launch.instance, &[vec!["a".to_string()]])
                .unwrap_err()
                .kind,
            DriverErrorKind::NotRunning
        );
    }

    #[test]
    fn keys_pointer_and_serial_go_to_the_helper_and_a_paused_machine_takes_none() {
        let bench = Bench::new("input");
        let driver = bench.driver();
        let launch = bench.launch("images/a.img");
        driver.up(&launch).unwrap();
        let presses = crate::target::keys::presses_for_text("A!").unwrap();
        assert_eq!(driver.keys(&launch.instance, &presses).unwrap(), 2);
        let sent = bench.host.with(|state| state.presses.clone());
        assert_eq!(sent[0]["mods"], json!(["shift"]));
        assert_eq!(sent[0]["keys"][0]["chars"], json!("A"));
        assert_eq!(sent[1]["keys"][0]["chars"], json!("!"));
        assert_eq!(
            driver
                .keys(&launch.instance, &[vec!["sysrq".to_string()]])
                .unwrap_err()
                .kind,
            DriverErrorKind::Invalid
        );

        let receipt = driver
            .pointer(
                &launch.instance,
                &[PointerAction::Click {
                    x: 10,
                    y: 20,
                    button: PointerButton::Left,
                }],
            )
            .unwrap();
        assert_eq!(
            (receipt.sent, receipt.width, receipt.height),
            (1, 1280, 800)
        );
        let outside = driver
            .pointer(&launch.instance, &[PointerAction::Move { x: 1280, y: 0 }])
            .unwrap_err();
        assert_eq!(outside.kind, DriverErrorKind::Invalid);

        assert_eq!(driver.serial_write(&launch.instance, b"root\n").unwrap(), 5);
        assert_eq!(bench.host.with(|state| state.serial_in.clone()), b"root\n");

        bench.host.with(|state| state.paused = true);
        let error = driver.keys(&launch.instance, &presses).unwrap_err();
        assert_eq!(error.kind, DriverErrorKind::Invalid);
        assert!(error.message.contains("paused"), "{}", error.message);
        assert!(present(driver.status(&launch.instance).unwrap()).paused);
    }

    #[test]
    fn the_pointer_and_the_frame_follow_the_size_the_helper_has_now() {
        let bench = Bench::new("resized");
        let driver = bench.driver();
        let launch = bench.launch("images/a.img");
        driver.up(&launch).unwrap();
        let send = |x, y| driver.pointer(&launch.instance, &[PointerAction::Move { x, y }]);
        let picture = |width, height| {
            bench
                .host
                .with(|state| state.picture = Some((b"png!".to_vec(), width, height)));
        };

        // The size it started with.
        picture(1280, 800);
        let before = send(1279, 799).unwrap();
        assert_eq!((before.width, before.height), PEER_DISPLAY);
        assert_eq!(send(1000, 1000).unwrap_err().kind, DriverErrorKind::Invalid);
        let frame = driver.frame(&launch.instance).unwrap();
        assert_eq!((frame.width, frame.height), PEER_DISPLAY);

        // The guest changes it: narrower and taller.
        bench.host.with(|state| state.screen = Some((1024, 1200)));
        picture(1024, 1200);
        let after = send(1000, 1000).unwrap();
        assert_eq!((after.sent, after.width, after.height), (1, 1024, 1200));
        let sent = bench.host.with(|state| state.pointer.last().cloned());
        assert_eq!(sent, Some(json!({"action": "move", "x": 1000, "y": 1000})));
        let outside = send(1279, 799).unwrap_err();
        assert_eq!(outside.kind, DriverErrorKind::Invalid);
        assert!(outside.message.contains("1024x1200"), "{}", outside.message);
        // The frame of the same moment has the same size, and no frame is
        // ever asked for by an earlier one's name.
        let frame = driver.frame(&launch.instance).unwrap();
        assert_eq!((frame.width, frame.height), (after.width, after.height));
        let asked = bench.host.with(|state| state.asked.clone());
        assert!(asked.iter().all(|question| question.get("known").is_none()));
    }

    #[test]
    fn the_screen_size_is_the_ledgers_and_else_the_one_it_started_with() {
        let bench = Bench::new("screen-size");
        // Without a place in the ledger.
        assert_eq!(bench.driver().screen_size(), PEER_DISPLAY);

        let ledger = WindowLedger::new();
        let key = WindowKey::target("dev", "main");
        let driver = bench.driver().with_window(Arc::clone(&ledger), key.clone());
        // No helper, then one that has not said.
        assert_eq!(driver.screen_size(), PEER_DISPLAY);
        let ticket = ledger.register(&key, "boot-1", PEER_DISPLAY);
        assert_eq!(driver.screen_size(), PEER_DISPLAY);

        let resized = |width: u32, height: u32| {
            json!({"event": "window", "kind": "resize", "at": "2026-12-23T00:00:00Z", "window": {
                "seq": 1, "open": false, "fullscreen": false, "resizes": false,
                "width": width, "height": height,
            }})
        };
        ledger.update(&ticket, &resized(1024, 768));
        assert_eq!(driver.screen_size(), (1024, 768));
        // Another target's size is not this one's.
        let other = WindowKey::target("dev", "other");
        let other_ticket = ledger.register(&other, "boot-2", PEER_DISPLAY);
        ledger.update(&other_ticket, &resized(800, 600));
        assert_eq!(driver.screen_size(), (1024, 768));

        // Its helper has ended: the next start has the size it starts with.
        ledger.retire(ticket);
        assert_eq!(driver.screen_size(), PEER_DISPLAY);
    }

    #[test]
    fn frames_serial_and_what_status_says_of_a_peer_target() {
        let bench = Bench::new("look");
        bench
            .host
            .with(|state| state.serial_on_start = b"Booting\n".to_vec());
        let driver = bench.driver();
        let launch = bench.launch("images/a.img");
        driver.up(&launch).unwrap();
        assert_eq!(
            driver.frame(&launch.instance).unwrap_err().kind,
            DriverErrorKind::NotReady
        );
        bench
            .host
            .with(|state| state.picture = Some((b"png!".to_vec(), 1280, 800)));
        let frame = driver.frame(&launch.instance).unwrap();
        assert_eq!((frame.width, frame.height), (1280, 800));
        assert_eq!(frame.png, b"png!");
        assert_eq!(frame.sha256, hex_sha256(b"png!"));
        assert_eq!(
            driver.textbuf(&launch.instance).unwrap_err().kind,
            DriverErrorKind::Unsupported
        );

        let chunk = driver.serial(&launch.instance, 0, 4).unwrap();
        assert_eq!(
            (chunk.bytes.as_slice(), chunk.next, chunk.size),
            (&b"Boot"[..], 4, 8)
        );
        let rest = driver.serial(&launch.instance, 4, 100).unwrap();
        assert_eq!(rest.bytes, b"ing\n");

        let peer = driver.peer_status(&launch.instance).unwrap();
        assert!(peer.helper_running);
        assert!(peer.serial_seen);
        assert_eq!(peer.hint, None);
        assert_eq!(peer.network, PeerNetworkStatus::none());
        assert!(driver.peer_status(&Instance::generate()).is_none());
    }

    #[test]
    fn a_silent_serial_port_earns_the_hint_after_thirty_seconds() {
        let bench = Bench::new("silent");
        let driver = bench.driver();
        let launch = bench.launch("images/a.img");
        driver.up(&launch).unwrap();
        assert_eq!(driver.peer_status(&launch.instance).unwrap().hint, None);
        // As if it had started a minute ago.
        let mut state = driver.load().unwrap();
        let minute_ago =
            crate::oplog::format_timestamp(std::time::SystemTime::now() - Duration::from_secs(60));
        state.started_at = minute_ago;
        driver.save(&state).unwrap();
        let peer = driver.peer_status(&launch.instance).unwrap();
        assert!(!peer.serial_seen);
        assert_eq!(peer.hint.as_deref(), Some(PEER_SILENT_SERIAL_HINT));
    }

    #[test]
    fn the_sweep_removes_what_no_record_names_and_keeps_what_one_does() {
        let bench = Bench::new("sweep");
        let driver = bench.driver();
        let launch = bench.launch("images/a.img");
        driver.up(&launch).unwrap();
        driver
            .down(&launch.instance, true, StopReason::Down)
            .unwrap();
        let orphan = bench.root.join("targets/dev/gone/peer");
        fs::create_dir_all(&orphan).unwrap();
        fs::write(orphan.join(clone::DISK_NAME), b"x").unwrap();
        let instance = launch.instance.as_str().to_string();
        let removed = sweep(&bench.root.join("targets"), &|_, seen| seen == instance);
        assert_eq!(removed, vec![orphan.clone()]);
        assert!(!orphan.exists());
        assert!(bench.store().join(PEER_DIR).join(clone::DISK_NAME).exists());
        // Once no record names it either, it goes too.
        let removed = sweep(&bench.root.join("targets"), &|_, _| false);
        assert_eq!(removed, vec![bench.store().join(PEER_DIR)]);
    }

    #[test]
    fn stopping_every_machine_leaves_none_running() {
        let bench = Bench::new("all");
        let driver = bench.driver();
        let launch = bench.launch("images/a.img");
        driver.up(&launch).unwrap();
        assert_eq!(bench.machines.running(), 1);
        bench.machines.stop_all();
        assert_eq!(bench.machines.running(), 0);
        assert_eq!(bench.host.with(|state| state.stopped), 1);
    }

    #[test]
    fn a_failed_state_save_leaves_no_temporary_file() {
        let bench = Bench::new("state-write-temp");
        let driver = bench.driver();
        let state = PeerState {
            instance: "test-instance".to_string(),
            boot: 0,
            cpus: 1,
            memory_mb: 1,
            started_at: String::new(),
            stopped_at: None,
            exit_code: None,
            ended_by: None,
            copied_bytes: None,
            network_port: None,
            outbound: false,
            sound: false,
            extras: Vec::new(),
        };
        let path = driver.state_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(driver.save(&state).is_err());
        let names: Vec<String> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp"))
            .collect();
        assert!(names.is_empty(), "temporary files left: {names:?}");

        fs::remove_dir(&path).unwrap();
        driver.save(&state).unwrap();
        assert!(path.is_file());
        assert!(fs::read_to_string(&path).unwrap().contains("test-instance"));
        assert!(fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .all(|entry| !entry.file_name().to_string_lossy().contains(".tmp")));
    }
}
