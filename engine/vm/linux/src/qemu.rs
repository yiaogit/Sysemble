//! The QEMU process: its command line, its start, and [`Machine`] on top of it.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::mem::ManuallyDrop;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::error::HelperError;
use crate::kvm;
use crate::machine::{LaunchPlan, Launcher, Machine, MachineState};
use crate::net::{self, Network, NETDEV_ID};
use crate::options::{MacAddress, ServeOptions};
use crate::qmp::Qmp;
use crate::screen::{self, Camera, Picture};
use crate::share::{self, Share, CONTROL_TAG, REPO_TAG};
use crate::sys::{self, os, ManagedChild, Programs};

// The runtime kills the helper two seconds after the time it allows for a
// shutdown, and `serve` has a record to write before that. So everything that
// `stop` waits for must add up to clearly less.
/// QEMU answers `quit` at once and is gone a moment later; one that is not has
/// lost its way.
const QUIT_GRACE: Duration = Duration::from_millis(750);
/// After SIGKILL. Only a disk that takes long to flush can hold it up.
const KILL_GRACE: Duration = Duration::from_millis(250);
/// QEMU closes its monitor a moment before it ends, but only then.
const SILENT_GRACE: Duration = Duration::from_secs(2);
/// virtiofsd ends by itself with QEMU. For all of them together.
const SHARES_GRACE: Duration = Duration::from_millis(200);
/// Nobody is answered while a machine starts, which takes a tenth of a second.
const START_PATIENCE: Duration = Duration::from_secs(20);
/// A QEMU whose helper was killed is dying too, but giving back a guest's memory
/// takes a moment, and until then it holds its disks.
const DISK_PATIENCE: Duration = Duration::from_secs(3);
/// A picture takes a hundredth of a second. While it is taken nothing else is
/// answered, and the runtime waits five seconds.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(4);
/// Less than this and the image's kernel and initrd do not fit.
const MINIMUM_MEMORY_MIB: u64 = 256;

#[derive(Debug)]
pub struct QemuLauncher {
    programs: Programs,
}

impl QemuLauncher {
    pub fn new(programs: Programs) -> Self {
        Self { programs }
    }
}

impl Launcher for QemuLauncher {
    fn check(&self, options: &ServeOptions) -> Result<(), HelperError> {
        check_resources(
            options.cpus,
            options.memory_mb,
            MINIMUM_MEMORY_MIB,
            host_processors(),
            host_memory_mib(),
        )?;
        if self.programs.qemu.is_none() {
            return Err(HelperError::environment(
                "QEMU is not installed (qemu-system-x86_64)",
            ));
        }
        if self.programs.virtiofsd.is_none() {
            return Err(share::missing());
        }
        if let Some(problem) = kvm::problem() {
            return Err(HelperError::environment(problem));
        }
        net::check(options, &self.programs)
    }

    fn launch(&self, plan: &LaunchPlan<'_>) -> Result<Box<dyn Machine>, HelperError> {
        let prepare = || Network::prepare(plan.options, &self.programs);
        Ok(Box::new(start(plan, &self.programs, prepare)?))
    }
}

/// These are usage errors, noticed before anything is touched.
pub(crate) fn check_resources(
    cpus: u32,
    memory_mb: u64,
    least_mib: u64,
    processors: u32,
    memory_mib: u64,
) -> Result<(), HelperError> {
    if !(1..=processors).contains(&cpus) {
        return Err(HelperError::usage(format!(
            "--cpus {cpus} is outside this host's range 1...{processors}"
        )));
    }
    if !(least_mib..=memory_mib).contains(&memory_mb) {
        return Err(HelperError::usage(format!(
            "--memory-mb {memory_mb} is outside this host's range {least_mib}...{memory_mib} MiB"
        )));
    }
    Ok(())
}

fn system_value(name: libc::c_int) -> u64 {
    // SAFETY: the call takes no pointer.
    u64::try_from(unsafe { libc::sysconf(name) }).unwrap_or(0)
}

pub(crate) fn host_processors() -> u32 {
    let processors = system_value(libc::_SC_NPROCESSORS_ONLN);
    u32::try_from(processors).unwrap_or(u32::MAX).max(1)
}

pub(crate) fn host_memory_mib() -> u64 {
    system_value(libc::_SC_PHYS_PAGES) * system_value(libc::_SC_PAGE_SIZE) / (1024 * 1024)
}

/// What this module needs of [`Network`]; the tests put a pretend one in its place.
trait Link: std::fmt::Debug {
    fn qemu_arguments(&self) -> Vec<OsString>;
    fn inherited(&self) -> Vec<RawFd>;
    fn try_again(&mut self, log: &str) -> Result<bool, HelperError>;
    fn attach(&mut self, qmp: &mut Qmp) -> Result<(), HelperError>;
    fn ssh_socket(&self) -> Option<&Path>;
    fn failure(&mut self) -> Option<String>;
    fn close(&mut self);
}

impl Link for Network {
    fn qemu_arguments(&self) -> Vec<OsString> {
        Network::qemu_arguments(self)
    }
    fn inherited(&self) -> Vec<RawFd> {
        Network::inherited(self)
    }
    fn try_again(&mut self, log: &str) -> Result<bool, HelperError> {
        Network::try_again(self, log)
    }
    fn attach(&mut self, qmp: &mut Qmp) -> Result<(), HelperError> {
        Network::attach(self, qmp)
    }
    fn ssh_socket(&self) -> Option<&Path> {
        Network::ssh_socket(self)
    }
    fn failure(&mut self) -> Option<String> {
        Network::failure(self)
    }
    fn close(&mut self) {
        Network::close(self);
    }
}

/// The parts of the command line that are decided at the start.
struct Wiring {
    monitor: RawFd,
    serial_input: Option<RawFd>,
    mac: MacAddress,
    network: Vec<OsString>,
    shares: Vec<OsString>,
}

/// `-run-with exit-with-parent=on` is left out on purpose: on Linux it replaces
/// the SIGKILL at the helper's death, which `ManagedChild` has asked for, by a
/// SIGTERM, and a QEMU that hangs would survive that.
fn arguments(plan: &LaunchPlan<'_>, wiring: Wiring) -> Vec<OsString> {
    let options = plan.options;
    let memory = options.memory_mb;
    let mut line = Vec::new();
    let mut add = |name: &str, value: OsString| {
        line.push(os(name));
        line.push(value);
    };
    add("-name", with("guest=sysemble-", options.name.as_ref()));
    // virtiofsd reads and writes the guest's memory, so it has to be shareable.
    let machine = "q35,accel=kvm,memory-backend=memory";
    add("-machine", os(machine));
    let backend = format!("memory-backend-memfd,id=memory,size={memory}M,share=on");
    add("-object", os(backend));
    add("-m", os(format!("{memory}M")));
    add("-cpu", os("host"));
    add("-smp", os(options.cpus.to_string()));
    add("-display", os("none"));
    let sandbox = "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny";
    add("-sandbox", os(sandbox));
    let monitor = format!("socket,id=monitor,fd={}", wiring.monitor);
    add("-chardev", os(monitor));
    add("-qmp", os("chardev:monitor"));

    add("-kernel", os(options.image_dir.join("vmlinuz")));
    add("-initrd", os(options.image_dir.join("initrd.img")));
    add("-append", os(&plan.kernel_command_line));

    // The devices every machine has come first: a card's place on the bus is
    // part of its name in the guest, and a disk more must not change that.
    let mut console = with("file,id=console,path=", options.serial_log().as_os_str());
    if let Some(input) = wiring.serial_input {
        console.push(format!(",input-path=/proc/self/fd/{input}"));
    }
    add("-chardev", console);
    add("-device", os("virtio-serial-pci"));
    add("-device", os("virtconsole,chardev=console"));
    add("-device", os("virtio-rng-pci"));
    let mac = wiring.mac;
    let card = format!("virtio-net-pci,netdev={NETDEV_ID},mac={mac},romfile=");
    add("-device", os(card));

    let extra = options.extra_disks.iter();
    let disks = std::iter::once((plan.disk.as_path(), false))
        .chain(extra.map(|disk| (disk.path.as_path(), disk.read_only)));
    for (number, (path, read_only)) in disks.enumerate() {
        let read_only = if read_only { "on" } else { "off" };
        let node = format!(
            "driver=raw,node-name=disk{number},read-only={read_only},\
             file.driver=file,file.filename="
        );
        add("-blockdev", with(&node, path.as_os_str()));
        // QEMU's own way with errors is kept: when the host's disk is full, it
        // pauses the machine, and nothing the guest wrote is lost.
        add("-device", os(format!("virtio-blk-pci,drive=disk{number}")));
    }

    line.extend(["-nodefaults", "-no-user-config"].map(os));
    line.extend(wiring.network);
    line.extend(wiring.shares);
    // Behind everything else, so that no other device changes its place.
    if let Some(size) = options.display {
        for (name, value) in screen::qemu_arguments(size) {
            line.extend([os(name), value]);
        }
        if options.window_program.is_some() {
            line.extend(screen::NO_LISTENER.map(os));
        }
        // Not running yet: the screen is looked at first.
        line.push(os("-S"));
    }
    line
}

/// `prefix` and a value in QEMU's option syntax, where a comma in a value is
/// written twice.
pub(crate) fn with(prefix: &str, value: &OsStr) -> OsString {
    let mut bytes = prefix.as_bytes().to_vec();
    for byte in value.as_bytes() {
        bytes.push(*byte);
        if *byte == b',' {
            bytes.push(b',');
        }
    }
    OsString::from_vec(bytes)
}

fn random_mac() -> Result<MacAddress, HelperError> {
    let mut address = [0; 6];
    // SAFETY: the pointer and the length describe `address`.
    let count = unsafe { libc::getrandom(address.as_mut_ptr().cast(), address.len(), 0) };
    if count != address.len() as isize {
        return Err(HelperError::vm(format!(
            "no random network address: {}",
            std::io::Error::last_os_error()
        )));
    }
    // Locally administered, and not a group's address.
    address[0] = address[0] & 0xfc | 0x02;
    Ok(MacAddress(address))
}

/// QEMU and what was started for it.
struct Processes {
    qemu: ManagedChild,
    qmp: Qmp,
    shares: Vec<Share>,
    camera: Option<Camera>,
}

/// Why QEMU does not run.
enum Trouble {
    /// It ended by itself. Another port may help.
    Ended {
        status: ExitStatus,
        log: String,
    },
    Other(HelperError),
}

impl From<HelperError> for Trouble {
    fn from(error: HelperError) -> Self {
        Self::Other(error)
    }
}

fn start<L: Link>(
    plan: &LaunchPlan<'_>,
    programs: &Programs,
    prepare: impl FnOnce() -> Result<L, HelperError>,
) -> Result<QemuMachine<L>, HelperError> {
    let options = plan.options;
    let deadline = Instant::now() + options.ready_timeout.min(START_PATIENCE);
    for disk in &options.extra_disks {
        check_extra_disk(&disk.path)?;
    }
    let writable = options.extra_disks.iter().filter(|disk| !disk.read_only);
    for disk in std::iter::once(&plan.disk).chain(writable.map(|disk| &disk.path)) {
        wait_until_free(disk, DISK_PATIENCE)?;
    }
    let serial_log = options.serial_log();
    File::create(&serial_log).map_err(|error| {
        HelperError::paths(format!(
            "cannot truncate serial log {}: {error}",
            serial_log.display()
        ))
    })?;
    let serial_input = open_serial_input(plan.serial_input.as_deref())?;
    let mac = options.mac.map_or_else(random_mac, Ok)?;

    let mut link = prepare()?;
    let running = loop {
        let trouble = match run_once(plan, programs, &link, serial_input.as_ref(), mac, deadline) {
            Ok(processes) => break Ok(processes),
            Err(trouble) => trouble,
        };
        let (status, log) = match trouble {
            Trouble::Ended { status, log } => (status, log),
            Trouble::Other(error) => break Err(error),
        };
        match link.try_again(&log) {
            Ok(true) if !left(deadline).is_zero() => {}
            Ok(_) => {
                break Err(HelperError::vm(format!(
                    "QEMU ended before the machine ran ({status}):\n{log}"
                )))
            }
            Err(error) => break Err(error),
        }
    };
    let Processes {
        qemu,
        qmp,
        shares,
        camera,
    } = running.inspect_err(|_| link.close())?;
    let mut machine = QemuMachine {
        qemu: ManuallyDrop::new(qemu),
        qmp,
        shares,
        camera,
        link,
        paused: false,
        asked_to_pause: false,
        unsettled: false,
        told_to_end: false,
        taken_down: false,
        shutdown: None,
        disk_error_told: false,
        given_up: None,
        silent: None,
        over: None,
    };
    // If this fails, dropping the machine takes everything down again.
    machine.link.attach(&mut machine.qmp)?;
    Ok(machine)
}

/// One start of QEMU, with a virtiofsd for each share: that serves one
/// connection and ends with it.
fn run_once(
    plan: &LaunchPlan<'_>,
    programs: &Programs,
    link: &impl Link,
    serial_input: Option<&File>,
    mac: MacAddress,
    deadline: Instant,
) -> Result<Processes, Trouble> {
    let options = plan.options;
    let logs = options.logs_dir();
    let failed = |what: &str, error| HelperError::vm(format!("cannot {what}: {error}"));
    let program = programs
        .qemu
        .as_deref()
        .ok_or_else(|| HelperError::environment("QEMU is not installed (qemu-system-x86_64)"))?;

    let mut shares = Vec::new();
    if let Some(repo) = &options.repo {
        let log = logs.join("virtiofsd-repo.log");
        let read_only = options.repo_read_only;
        shares.push(Share::start(REPO_TAG, repo, read_only, programs, &log)?);
    }
    let log = logs.join("virtiofsd-control.log");
    let control = options.control_dir();
    shares.push(Share::start(CONTROL_TAG, &control, false, programs, &log)?);

    let (ours, theirs) = sys::stream_pair().map_err(|error| failed("make a socket", error))?;
    let serial_input = serial_input.map(AsRawFd::as_raw_fd);
    let mut inherited = vec![theirs.as_raw_fd()];
    inherited.extend(serial_input);
    inherited.extend(link.inherited());
    inherited.extend(shares.iter().flat_map(Share::inherited));
    let wiring = Wiring {
        monitor: theirs.as_raw_fd(),
        serial_input,
        mac,
        network: link.qemu_arguments(),
        shares: shares.iter().flat_map(Share::qemu_arguments).collect(),
    };
    let arguments = arguments(plan, wiring);
    let log = logs.join("qemu.log");
    let mut qemu = ManagedChild::spawn(program, &arguments, &inherited, &log)
        .map_err(|error| failed(&format!("start {}", program.display()), error))?;
    // From here on the end of QEMU is the end of these connections.
    drop(theirs);
    shares.iter_mut().for_each(Share::handed_over);

    let running = Qmp::open(ours, left(deadline))
        .map_err(|error| error.to_string())
        .and_then(|mut qmp| {
            let camera = options
                .display
                .map(|_| {
                    let camera = Camera::new(&mut qmp, &options.state_dir, left(deadline))?;
                    qmp.execute("cont", None, left(deadline))?;
                    Ok::<_, String>(camera)
                })
                .transpose()?;
            wait_until_running(&mut qmp, deadline)?;
            Ok((qmp, camera))
        });
    match running {
        Ok((qmp, camera)) => Ok(Processes {
            qemu,
            qmp,
            shares,
            camera,
        }),
        Err(why) => match qemu.wait_for(QUIT_GRACE) {
            Some(status) => Err(Trouble::Ended {
                status,
                log: qemu.log_tail(),
            }),
            None => Err(HelperError::vm(format!(
                "the machine did not start: {why}\n{}",
                qemu.log_tail()
            ))
            .into()),
        },
    }
}

fn wait_until_running(qmp: &mut Qmp, deadline: Instant) -> Result<(), String> {
    loop {
        let status = qmp.execute("query-status", None, left(deadline))?;
        if status["running"] == Value::Bool(true) {
            return Ok(());
        }
        if left(deadline).is_zero() {
            return Err(format!("QEMU reports the state {}", status["status"]));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn check_extra_disk(path: &Path) -> Result<(), HelperError> {
    let cannot = |why: String| {
        HelperError::paths(format!(
            "cannot attach extra disk {}: {why}. Expected a raw image whose size is a multiple \
             of 512 bytes.",
            path.display()
        ))
    };
    let size = std::fs::metadata(path)
        .map_err(|error| cannot(error.to_string()))?
        .len();
    if size.is_multiple_of(512) {
        Ok(())
    } else {
        Err(cannot(format!("its size is {size}")))
    }
}

/// QEMU locks the disks it uses and refuses one that is locked already. That
/// remains the last word; here it is only waited for, and put in plain words.
pub(crate) fn wait_until_free(disk: &Path, patience: Duration) -> Result<(), HelperError> {
    let cannot = |error| HelperError::paths(format!("cannot open {}: {error}", disk.display()));
    let file = File::open(disk).map_err(cannot)?;
    let deadline = Instant::now() + patience;
    loop {
        // SAFETY: all zeros is a valid `flock`: the whole file, from its start.
        let mut lock: libc::flock = unsafe { std::mem::zeroed() };
        lock.l_type = libc::F_WRLCK as _;
        lock.l_whence = libc::SEEK_SET as _;
        // SAFETY: the descriptor is open and `lock` outlives the call. It only
        // asks who is in the way; nothing is locked.
        let asked = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_GETLK, &mut lock) };
        if asked != 0 || lock.l_type == libc::F_UNLCK as libc::c_short {
            return Ok(());
        }
        if left(deadline).is_zero() {
            return Err(HelperError::vm(format!(
                "the disk {} is in use by another machine",
                disk.display()
            )));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opened for writing as well, whatever it is: QEMU opens it by this
/// descriptor, and a FIFO then neither waits for a writer nor ends when one
/// leaves.
fn open_serial_input(path: Option<&Path>) -> Result<Option<File>, HelperError> {
    let Some(path) = path else {
        return Ok(None);
    };
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|error| {
            HelperError::paths(format!(
                "cannot open SYSEMBLE_VM_TEST_SERIAL_INPUT {}: {error}",
                path.display()
            ))
        })?;
    sys::write_stderr(&format!("serial: test input from {}", path.display()));
    Ok(Some(file))
}

fn left(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

#[derive(Debug)]
struct QemuMachine<L: Link> {
    /// Its own `Drop` would wait for the end however long that takes. `stop` has
    /// done all there is to do, and at the helper's end nothing is left anyway.
    qemu: ManuallyDrop<ManagedChild>,
    qmp: Qmp,
    shares: Vec<Share>,
    /// Only a workspace with a screen has one.
    camera: Option<Camera>,
    link: L,
    paused: bool,
    /// A `STOP` that comes now is the helper's doing.
    asked_to_pause: bool,
    /// A pause or resume got no answer: it may still happen.
    unsettled: bool,
    told_to_end: bool,
    /// `stop` has been through everything once.
    taken_down: bool,
    /// Why QEMU is about to end, in its own words.
    shutdown: Option<String>,
    /// Every request that fails is reported; one warning will do until `resume`.
    disk_error_told: bool,
    /// QEMU gave up on the machine; the text is its name for that state.
    given_up: Option<String>,
    /// Since when the monitor is gone.
    silent: Option<Instant>,
    /// How it ended; from then on nothing changes any more.
    over: Option<MachineState>,
}

impl<L: Link> QemuMachine<L> {
    fn take_events(&mut self) {
        while self.silent.is_none() {
            let event = match self.qmp.next_event() {
                Ok(Some(event)) => event,
                Ok(None) => return,
                Err(_) => {
                    self.silent = Some(Instant::now());
                    return;
                }
            };
            match event.name.as_str() {
                "STOP" => {
                    self.paused = true;
                    if !self.asked_to_pause {
                        self.find_out_why();
                    }
                }
                "RESUME" => self.paused = false,
                "SHUTDOWN" => {
                    let reason = event.data["reason"].as_str().unwrap_or("unknown");
                    self.shutdown = Some(reason.to_owned());
                }
                "BLOCK_IO_ERROR" if !self.disk_error_told => {
                    self.disk_error_told = true;
                    let text = |name: &str| event.data[name].as_str().unwrap_or("?").to_owned();
                    let then = match text("action").as_str() {
                        "stop" => "the machine is paused, and `resume` tries again",
                        _ => "the guest gets an error",
                    };
                    sys::write_stderr(&format!(
                        "sysemble-vm: warning: this host cannot {} a disk of the machine ({}); \
                         {then}",
                        text("operation"),
                        text("reason"),
                    ));
                }
                // A guest that restarts (`RESET`) goes on running, as it does on
                // macOS.
                _ => {}
            }
        }
    }

    /// QEMU stopped the processors by itself. With a full disk that is a pause
    /// like any other; anything else cannot be mended. This asks QEMU, which is
    /// rare enough here; an event about the disk may be held back for a second.
    fn find_out_why(&mut self) {
        let answer = self.qmp.execute("query-status", None, KILL_GRACE);
        let status = answer.unwrap_or_default();
        self.given_up = status["status"]
            .as_str()
            .filter(|status| !matches!(*status, "io-error" | "paused"))
            .map(str::to_owned);
    }

    /// QEMU has ended.
    fn verdict(&self, status: ExitStatus) -> MachineState {
        let guest_left = self.shutdown.as_deref() == Some("guest-shutdown");
        if self.told_to_end || guest_left {
            return MachineState::Stopped;
        }
        let reason = match self.shutdown.as_deref() {
            Some("host-signal") => ", told to by a signal from outside".to_owned(),
            Some(reason) => format!(", reason {reason}"),
            None => String::new(),
        };
        let mut why = format!("QEMU ended while the machine was running ({status}{reason})");
        let log = self.qemu.log_tail();
        if !log.is_empty() {
            why.push_str(":\n");
            why.push_str(&log);
        }
        MachineState::Failed(why)
    }

    fn wait_after_kill(&mut self) -> Result<ExitStatus, String> {
        self.qemu.wait_for(KILL_GRACE).ok_or_else(|| {
            let process = self.qemu.id();
            format!("QEMU (process {process}) was killed but has not ended yet")
        })
    }

    /// QEMU has said so, or has closed its monitor.
    fn is_ending(&self) -> bool {
        let closing = |since: Instant| since.elapsed() < SILENT_GRACE;
        self.shutdown.is_some() || self.silent.is_some_and(closing)
    }

    /// What is wrong although QEMU runs.
    fn trouble(&mut self) -> Option<String> {
        if self.silent.is_some() {
            return Some("QEMU runs but its monitor is gone".into());
        }
        if let Some(status) = &self.given_up {
            return Some(format!(
                "QEMU gave up on the machine ({status}):\n{}",
                self.qemu.log_tail()
            ));
        }
        self.shares
            .iter_mut()
            .find_map(Share::failure)
            .or_else(|| self.link.failure())
    }

    /// Once the first pause or resume that got no answer has been cleared up,
    /// `Ok(true)`: it is paused; `Ok(false)`: it runs.
    fn is_paused(&mut self, timeout: Duration) -> Result<bool, String> {
        if self.unsettled {
            // Answered after the command before it.
            let status = self.qmp.execute("query-status", None, timeout)?;
            self.take_events();
            self.paused = status["running"] != Value::Bool(true);
            self.unsettled = false;
        }
        match self.poll() {
            MachineState::Running => Ok(false),
            MachineState::Paused => Ok(true),
            MachineState::Stopped => Err("the machine has stopped".into()),
            MachineState::Failed(why) => Err(why),
        }
    }

    /// Both the answer and the event are needed. When QEMU reports `STOP`, writes
    /// of the guest may still be on their way to the disk; it answers when they
    /// are there and flushed, and a disk may be cloned from then on.
    fn change(&mut self, command: &str, event: &str, deadline: Instant) -> Result<(), String> {
        self.unsettled = true;
        self.qmp.execute(command, None, left(deadline))?;
        self.qmp.wait_event(event, left(deadline))?;
        self.unsettled = false;
        Ok(())
    }
}

impl<L: Link> Machine for QemuMachine<L> {
    fn poll(&mut self) -> MachineState {
        if let Some(over) = &self.over {
            return over.clone();
        }
        // In this order: what a QEMU that has ended said is all there by now.
        let ended = self.qemu.poll();
        self.take_events();
        if let Some(status) = ended {
            let state = self.verdict(status);
            self.over = Some(state.clone());
            return state;
        }
        // When QEMU goes, virtiofsd and passt go too, and they can be faster. If
        // it is about to end, they are no news, and that may have become known
        // only just now.
        if !self.is_ending() {
            if let Some(why) = self.trouble() {
                self.take_events();
                if !self.is_ending() {
                    self.over = Some(MachineState::Failed(why.clone()));
                    return MachineState::Failed(why);
                }
            }
        }
        if self.paused {
            MachineState::Paused
        } else {
            MachineState::Running
        }
    }

    fn event_fd(&self) -> Option<RawFd> {
        // At its end a connection stays readable for ever.
        (self.silent.is_none() && self.over.is_none()).then(|| self.qmp.fd())
    }

    fn pause(&mut self, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        if self.is_paused(timeout)? {
            return Ok(());
        }
        self.asked_to_pause = true;
        self.change("stop", "STOP", deadline)?;
        self.paused = true;
        self.take_events();
        Ok(())
    }

    fn resume(&mut self, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        if !self.is_paused(timeout)? {
            return Ok(());
        }
        self.change("cont", "RESUME", deadline)?;
        self.asked_to_pause = false;
        self.disk_error_told = false;
        self.paused = false;
        // In this order: with a disk that is still full it has stopped again.
        self.take_events();
        Ok(())
    }

    fn request_power_off(&mut self) -> Result<(), String> {
        self.is_paused(QUIT_GRACE)?;
        self.qmp
            .execute("system_powerdown", None, Duration::from_secs(5))
            .map(drop)
    }

    fn stop(&mut self, timeout: Duration) -> Result<(), String> {
        // If it ended before, how it did is still to be told.
        self.poll();
        if self.taken_down {
            return self.wait_after_kill().map(drop);
        }
        let deadline = Instant::now() + timeout.min(QUIT_GRACE);
        if self.qemu.poll().is_none() {
            self.told_to_end = true;
            // Without an answer it is killed below.
            let _ = self.qmp.execute("quit", None, left(deadline));
        }
        if self.qemu.wait_for(left(deadline)).is_none() {
            // SAFETY: the child is not reaped, so the number is still its own.
            unsafe { libc::kill(self.qemu.id() as libc::pid_t, libc::SIGKILL) };
        }
        let ended = self.wait_after_kill();
        let deadline = Instant::now() + SHARES_GRACE;
        for share in &mut self.shares {
            share.end(left(deadline));
        }
        self.link.close();
        self.over.get_or_insert(MachineState::Stopped);
        self.taken_down = true;
        ended.map(drop)
    }

    fn picture(&mut self) -> Result<Option<Picture>, String> {
        self.camera.as_ref().map_or(Ok(None), |camera| {
            camera.take(&mut self.qmp, PICTURE_TIMEOUT)
        })
    }

    fn watch(&mut self, socket: OwnedFd) -> Result<(), String> {
        screen::watch(&mut self.qmp, &socket, PICTURE_TIMEOUT)
    }

    fn ssh_socket(&self) -> Option<&Path> {
        self.link.ssh_socket()
    }

    fn warnings(&self) -> Vec<String> {
        // The same for every share, so once is enough.
        let warning = self.shares.iter().find_map(Share::warning);
        warning.map(str::to_owned).into_iter().collect()
    }
}

impl<L: Link> Drop for QemuMachine<L> {
    fn drop(&mut self) {
        if !self.taken_down {
            let _ = self.stop(QUIT_GRACE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::tests::sample;
    use crate::options::{ExtraDisk, Mode};
    use crate::share::tests::{pretend, pretend_virtiofsd, word_after, LINGER};
    use crate::sys::tests::TempDir;
    use serde_json::json;
    use std::cell::RefCell;
    use std::io::{BufRead, BufReader, Write};
    use std::os::fd::FromRawFd;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::rc::Rc;

    const SOON: Duration = Duration::from_secs(10);

    fn plan(options: &ServeOptions) -> LaunchPlan<'_> {
        LaunchPlan {
            options,
            disk: options.disk(),
            kernel_command_line: options.kernel_command_line(),
            serial_input: None,
        }
    }

    fn wiring() -> Wiring {
        Wiring {
            monitor: 5,
            serial_input: None,
            mac: MacAddress([2, 0, 0, 0, 0, 1]),
            network: vec![os("-netdev"), os("a network")],
            shares: vec![os("-chardev"), os("a share")],
        }
    }

    /// One argument with its value per line.
    fn printed(arguments: &[OsString]) -> String {
        let mut text = String::new();
        for argument in arguments {
            let argument = argument.to_str().expect("text");
            text.push_str(match argument.starts_with('-') {
                true if text.is_empty() => "",
                true => "\n",
                false => " ",
            });
            text.push_str(argument);
        }
        text
    }

    #[test]
    fn the_command_line_of_a_plain_workspace() {
        let options = sample();
        let expected = "\
-name guest=sysemble-one
-machine q35,accel=kvm,memory-backend=memory
-object memory-backend-memfd,id=memory,size=2048M,share=on
-m 2048M
-cpu host
-smp 2
-display none
-sandbox on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny
-chardev socket,id=monitor,fd=5
-qmp chardev:monitor
-kernel /images/base/vmlinuz
-initrd /images/base/initrd.img
-append console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target sysemble.mode=env
-chardev file,id=console,path=/state/one/logs/serial.log
-device virtio-serial-pci
-device virtconsole,chardev=console
-device virtio-rng-pci
-device virtio-net-pci,netdev=net0,mac=02:00:00:00:00:01,romfile=
-blockdev driver=raw,node-name=disk0,read-only=off,file.driver=file,file.filename=/state/one/vm-disk.img
-device virtio-blk-pci,drive=disk0
-nodefaults
-no-user-config
-netdev a network
-chardev a share";
        assert_eq!(printed(&arguments(&plan(&options), wiring())), expected);
    }

    #[test]
    fn a_screen_changes_nothing_before_it() {
        let mut options = sample();
        let plain = printed(&arguments(&plan(&options), wiring()));
        options.display = Some((1024, 768));
        let expected = plain.replace("sysemble.mode=env", "sysemble.mode=env sysemble.display=1")
            + "\n-device bochs-display,xres=1024,yres=768\
               \n-device qemu-xhci,id=usb,p2=8,p3=8\
               \n-device usb-tablet,bus=usb.0\
               \n-S";
        assert_eq!(printed(&arguments(&plan(&options), wiring())), expected);
        options.window_program = Some("/window".into());
        assert_eq!(
            printed(&arguments(&plan(&options), wiring())),
            expected.replace("\n-S", "\n-vnc none\n-S")
        );
    }

    #[test]
    fn a_runner_with_disks_differs_only_where_it_should() {
        let mut options = sample();
        let plain = printed(&arguments(&plan(&options), wiring()));
        options.mode = Mode::Runner;
        options.repo = None;
        options.cpus = 1;
        options.memory_mb = 1024;
        options.extra_disks = vec![
            ExtraDisk {
                path: "/disks/one.img".into(),
                read_only: true,
            },
            ExtraDisk {
                path: "/disks/two.img".into(),
                read_only: false,
            },
        ];
        let runner = printed(&arguments(&plan(&options), wiring()));
        let new: Vec<&str> = runner
            .lines()
            .filter(|line| !plain.lines().any(|other| other == *line))
            .collect();
        assert_eq!(
            new,
            [
                "-object memory-backend-memfd,id=memory,size=1024M,share=on",
                "-m 1024M",
                "-smp 1",
                "-append console=hvc0 root=/dev/vda rw rootfstype=ext4 \
                 systemd.unit=multi-user.target sysemble.mode=env sysemble.norepo=1 \
                 sysemble.runner=1",
                "-blockdev driver=raw,node-name=disk1,read-only=on,file.driver=file,\
                 file.filename=/disks/one.img",
                "-device virtio-blk-pci,drive=disk1",
                "-blockdev driver=raw,node-name=disk2,read-only=off,file.driver=file,\
                 file.filename=/disks/two.img",
                "-device virtio-blk-pci,drive=disk2",
            ]
        );
    }

    #[test]
    fn names_with_commas_spaces_and_other_scripts_stay_whole() {
        let mut options = sample();
        options.name = "a,b".into();
        options.image_dir = "/镜像, 一".into();
        options.state_dir = "/状态,一 二".into();
        options.extra_disks = vec![ExtraDisk {
            path: "/盘,=1.img".into(),
            read_only: true,
        }];
        let mut wiring = wiring();
        wiring.serial_input = Some(9);
        let text = printed(&arguments(&plan(&options), wiring));
        for expected in [
            "-name guest=sysemble-a,,b\n",
            // These two are values as a whole, not options.
            "-kernel /镜像, 一/vmlinuz\n",
            "-initrd /镜像, 一/initrd.img\n",
            "path=/状态,,一 二/logs/serial.log,input-path=/proc/self/fd/9\n",
            "file.filename=/状态,,一 二/vm-disk.img\n",
            "file.filename=/盘,,=1.img\n",
        ] {
            assert!(text.contains(expected), "{expected} in\n{text}");
        }
    }

    #[test]
    fn a_random_address_is_local_and_not_a_groups() {
        let one = random_mac().expect("an address");
        assert_eq!(one.0[0] & 3, 2);
        assert_ne!(one, random_mac().expect("another"));
    }

    #[test]
    fn processors_and_memory_must_fit_the_host() {
        let check = |cpus, memory_mb| {
            let mut options = sample();
            options.cpus = cpus;
            options.memory_mb = memory_mb;
            check_resources(options.cpus, options.memory_mb, 256, 14, 15428)
        };
        for (cpus, memory) in [(1, 256), (14, 15428), (2, 2048)] {
            assert_eq!(check(cpus, memory), Ok(()));
        }
        for cpus in [0, 15] {
            assert_eq!(
                check(cpus, 2048),
                Err(HelperError::usage(format!(
                    "--cpus {cpus} is outside this host's range 1...14"
                )))
            );
        }
        for memory in [0, 255, 15429, u64::MAX] {
            assert_eq!(
                check(2, memory),
                Err(HelperError::usage(format!(
                    "--memory-mb {memory} is outside this host's range 256...15428 MiB"
                )))
            );
        }
        assert!(host_processors() >= 1);
        assert!(host_memory_mib() > 256);
    }

    #[test]
    fn what_the_host_lacks_is_named() {
        let mut options = sample();
        let mut programs = Programs::default();
        let check = |options: &ServeOptions, programs: &Programs| {
            let launcher = QemuLauncher::new(programs.clone());
            launcher.check(options).expect_err("something is missing")
        };
        assert!(check(&options, &programs).message.contains("QEMU"));
        programs.qemu = Some("/bin/true".into());
        assert!(check(&options, &programs).message.contains("virtiofsd"));
        // What the user got wrong comes first.
        options.cpus = 0;
        assert_eq!(check(&options, &programs).code, 2);
    }

    #[test]
    fn an_extra_disk_has_whole_sectors() {
        let directory = TempDir::new("extra");
        let path = directory.0.join("extra.img");
        std::fs::write(&path, [0; 1024]).expect("a disk");
        assert_eq!(check_extra_disk(&path), Ok(()));
        std::fs::write(&path, [0; 1000]).expect("a disk");
        assert_eq!(check_extra_disk(&path).expect_err("a refusal").code, 3);
    }

    #[test]
    fn a_disk_in_use_is_waited_for_and_then_refused() {
        let directory = TempDir::new("locked");
        let path = directory.0.join("disk.img");
        std::fs::write(&path, [0; 512]).expect("a disk");
        assert_eq!(wait_until_free(&path, Duration::ZERO), Ok(()));

        // As QEMU does: a shared lock on a byte far behind the end.
        let holder = File::open(&path).expect("a disk");
        // SAFETY: all zeros is a valid `flock`, and it outlives the call.
        unsafe {
            let mut lock: libc::flock = std::mem::zeroed();
            lock.l_type = libc::F_RDLCK as _;
            lock.l_start = 201;
            lock.l_len = 1;
            assert_eq!(libc::fcntl(holder.as_raw_fd(), libc::F_OFD_SETLK, &lock), 0);
        }
        let error = wait_until_free(&path, Duration::from_millis(20)).expect_err("a refusal");
        assert_eq!(error.code, 4);
        assert!(error.message.contains("in use"), "{error}");

        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(holder);
        });
        assert_eq!(wait_until_free(&path, SOON), Ok(()));
        release.join().expect("released");
    }

    /// How a pretend QEMU differs from an obedient one.
    const HABITS: &str = "SYSEMBLE_VM_PRETEND_HABITS";

    #[test]
    #[ignore = "a pretend program that other tests run"]
    fn pretend_qemu_process() {
        let monitor = std::env::var(crate::share::tests::PRETEND)
            .ok()
            .and_then(|_| word_after("-chardev"));
        let Some(monitor) = monitor else {
            return;
        };
        let fd = monitor.rsplit("fd=").next().and_then(|fd| fd.parse().ok());
        // SAFETY: the test that started this process handed the descriptor over.
        let socket = unsafe { UnixStream::from_raw_fd(fd.expect("a number")) };
        let habits = std::env::var(HABITS).unwrap_or_default();
        let has = |habit: &str| habits.split(' ').any(|word| word == habit);
        let say = |value: Value| {
            let line = format!("{value}\r\n");
            (&socket).write_all(line.as_bytes()).expect("a reader");
        };
        // Started with `-S` it waits to be told.
        let line = std::env::var(crate::share::tests::PRETEND).unwrap_or_default();
        let mut running = !line.split_whitespace().any(|word| word == "-S");
        let mut seen = false;
        let mut full = has("disk-full");
        let mut status = "running";
        say(json!({ "QMP": {} }));
        for line in BufReader::new(&socket).lines() {
            let command: Value = serde_json::from_str(&line.expect("a line")).expect("JSON");
            let id = &command["id"];
            let mut answer = json!({});
            match command["execute"].as_str().expect("a name") {
                "query-status" => answer = json!({ "running": running, "status": status }),
                "stop" => {
                    if has("slow-to-pause") {
                        std::thread::sleep(Duration::from_millis(150));
                    }
                    (running, status) = (false, "paused");
                    say(json!({ "event": "STOP" }));
                }
                "cont" => {
                    (running, status, seen) = (true, "running", true);
                    say(json!({ "event": "RESUME" }));
                    if full {
                        // Still full, once. The other event is not repeated.
                        (running, status, full) = (false, "io-error", false);
                        say(json!({ "event": "STOP" }));
                    }
                }
                "screendump" => {
                    let name = command["arguments"]["filename"].as_str().expect("a name");
                    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\x04\0\0\0\x03\0".to_vec();
                    png.push(u8::from(seen && !has("dark")));
                    std::fs::write(name, png).expect("a picture");
                }
                "quit" if has("ignores-quit") => continue,
                "system_powerdown" if has("closes-its-monitor") => break,
                "quit" => {
                    say(json!({ "return": {}, "id": id }));
                    std::process::exit(0);
                }
                "system_powerdown" => {
                    say(json!({ "event": "POWERDOWN" }));
                    if has("restarts") {
                        say(json!({ "event": "RESET",
                            "data": { "guest": true, "reason": "guest-reset" } }));
                    } else if has("breaks") {
                        // Not `eprintln`: a test's own output is kept back.
                        sys::write_stderr("KVM internal error. Suberror: 1");
                        (running, status) = (false, "internal-error");
                        say(json!({ "event": "STOP" }));
                    } else if full {
                        (running, status) = (false, "io-error");
                        say(
                            json!({ "event": "BLOCK_IO_ERROR", "data": { "action": "stop",
                            "operation": "write", "reason": "No space left on device" } }),
                        );
                        say(json!({ "event": "STOP" }));
                    } else if has("takes-long-to-leave") {
                        say(json!({ "event": "SHUTDOWN",
                            "data": { "guest": true, "reason": "guest-shutdown" } }));
                        say(json!({ "return": {}, "id": id }));
                        std::thread::sleep(Duration::from_millis(200));
                        std::process::exit(0);
                    } else if has("told-to-end") {
                        say(json!({ "event": "SHUTDOWN",
                            "data": { "guest": false, "reason": "host-signal" } }));
                        std::process::exit(0);
                    }
                }
                _ => {}
            }
            say(json!({ "return": answer, "id": id }));
        }
        drop(socket);
        std::thread::sleep(Duration::from_secs(60));
    }

    /// A network that notes what is asked of it.
    #[derive(Debug, Default)]
    struct PretendLink {
        calls: Rc<RefCell<Vec<String>>>,
        /// Another try is worth it this many times.
        ports: u32,
        cannot_attach: bool,
        broken: Rc<RefCell<Option<String>>>,
        socket: PathBuf,
    }

    impl Link for PretendLink {
        fn qemu_arguments(&self) -> Vec<OsString> {
            Vec::new()
        }
        fn inherited(&self) -> Vec<RawFd> {
            Vec::new()
        }
        fn try_again(&mut self, log: &str) -> Result<bool, HelperError> {
            self.calls.borrow_mut().push(format!("again: {log}"));
            self.ports = self.ports.wrapping_sub(1);
            Ok(self.ports != u32::MAX)
        }
        fn attach(&mut self, qmp: &mut Qmp) -> Result<(), HelperError> {
            qmp.execute("query-status", None, SOON)
                .map_err(HelperError::vm)?;
            self.calls.borrow_mut().push("attach".into());
            if self.cannot_attach {
                return Err(HelperError::vm("no way in"));
            }
            Ok(())
        }
        fn ssh_socket(&self) -> Option<&Path> {
            Some(&self.socket)
        }
        fn failure(&mut self) -> Option<String> {
            self.broken.borrow().clone()
        }
        fn close(&mut self) {
            self.calls.borrow_mut().push("close".into());
        }
    }

    /// A state directory, pretend programs that write down their process
    /// numbers, and what is needed to start a machine with them.
    struct Host {
        directory: TempDir,
        options: ServeOptions,
        programs: Programs,
        calls: Rc<RefCell<Vec<String>>>,
        broken: Rc<RefCell<Option<String>>>,
    }

    impl Host {
        fn new(habits: &str) -> Self {
            Self::with(&format!("export {HABITS}='{habits}'"), "")
        }

        fn with(qemu: &str, virtiofsd: &str) -> Self {
            let directory = TempDir::new("qemu");
            let mut options = sample();
            options.state_dir = directory.0.join("state");
            options.repo = Some(directory.0.join("repo"));
            for path in [
                options.logs_dir(),
                options.control_dir(),
                directory.0.join("repo"),
            ] {
                std::fs::create_dir_all(path).expect("a directory");
            }
            std::fs::write(options.disk(), [0; 512]).expect("a disk");
            let note = |who| format!("echo $$ >>'{}/{who}'", directory.0.display());
            let programs = Programs {
                qemu: Some(pretend(
                    &directory.0,
                    "qemu::tests::pretend_qemu_process",
                    &format!("{}\n{qemu}", note("qemu.pids")),
                )),
                virtiofsd: Some(pretend_virtiofsd(
                    &directory.0,
                    &format!("{}\n{virtiofsd}", note("virtiofsd.pids")),
                )),
                passt: None,
            };
            Self {
                directory,
                options,
                programs,
                calls: Rc::default(),
                broken: Rc::default(),
            }
        }

        fn start(&self, link: PretendLink) -> Result<QemuMachine<PretendLink>, HelperError> {
            start(&plan(&self.options), &self.programs, || {
                Ok(PretendLink {
                    calls: self.calls.clone(),
                    broken: self.broken.clone(),
                    socket: "/run/ssh.sock".into(),
                    ..link
                })
            })
        }

        fn running(&self) -> QemuMachine<PretendLink> {
            self.start(PretendLink::default()).expect("a machine")
        }

        fn processes(&self, who: &str) -> Vec<libc::pid_t> {
            std::fs::read_to_string(self.directory.0.join(who))
                .unwrap_or_default()
                .lines()
                .map(|line| line.parse().expect("a number"))
                .collect()
        }

        /// Every process that was started is gone, and reaped.
        fn assert_nothing_left(&self) {
            for process in [
                self.processes("qemu.pids"),
                self.processes("virtiofsd.pids"),
            ]
            .concat()
            {
                assert!(
                    !Path::new(&format!("/proc/{process}")).exists(),
                    "{process} is still there"
                );
            }
        }
    }

    /// `serve` sleeps on this descriptor: were it still readable after `poll`, it
    /// would never sleep.
    fn assert_quiet(machine: &dyn Machine) {
        if let Some(fd) = machine.event_fd() {
            // SAFETY: the machine keeps the descriptor open meanwhile.
            let fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) };
            assert!(!sys::readable(&fd, Duration::ZERO));
        }
    }

    /// Only for machines that say nothing between a `poll` and the look at the
    /// descriptor after it.
    fn until(machine: &mut dyn Machine, done: impl Fn(&MachineState) -> bool) -> MachineState {
        let deadline = Instant::now() + SOON;
        loop {
            let state = machine.poll();
            if done(&state) {
                return state;
            }
            assert!(Instant::now() < deadline, "still {state:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn is_over(state: &MachineState) -> bool {
        matches!(state, MachineState::Stopped | MachineState::Failed(_))
    }

    fn failure(state: MachineState) -> String {
        match state {
            MachineState::Failed(why) => why,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_machine_starts_pauses_resumes_and_stops() {
        let host = Host::new("");
        let mut machine = host.running();
        assert_eq!(*host.calls.borrow(), ["attach"]);
        assert_eq!(machine.ssh_socket(), Some(Path::new("/run/ssh.sock")));
        assert!(machine.event_fd().is_some());
        assert_eq!(machine.poll(), MachineState::Running);
        // Twice each: the second one finds it done.
        for _ in 0..2 {
            assert_eq!(machine.pause(SOON), Ok(()));
            assert_eq!(machine.poll(), MachineState::Paused);
        }
        for _ in 0..2 {
            assert_eq!(machine.resume(SOON), Ok(()));
            assert_eq!(machine.poll(), MachineState::Running);
        }
        assert_eq!(machine.pause(SOON), Ok(()));
        for _ in 0..2 {
            assert_eq!(machine.stop(SOON), Ok(()));
            assert_eq!(machine.poll(), MachineState::Stopped);
        }
        assert_eq!(machine.event_fd(), None);
        assert!(machine.pause(SOON).is_err());
        assert!(machine.resume(SOON).is_err());
        assert!(machine.request_power_off().is_err());
        assert_eq!(host.processes("virtiofsd.pids").len(), 2);
        host.assert_nothing_left();
    }

    #[test]
    fn a_guest_that_powers_off_has_stopped_when_qemu_has() {
        let host = Host::new("takes-long-to-leave");
        let mut machine = host.running();
        assert_eq!(machine.request_power_off(), Ok(()));
        // The disk still belongs to QEMU.
        assert_eq!(machine.poll(), MachineState::Running);
        assert_eq!(until(&mut machine, is_over), MachineState::Stopped);
        assert_eq!(machine.stop(SOON), Ok(()));
        assert_eq!(machine.poll(), MachineState::Stopped);
        host.assert_nothing_left();
    }

    #[test]
    fn a_guest_that_restarts_goes_on_running() {
        let host = Host::new("restarts");
        let mut machine = host.running();
        assert_eq!(machine.request_power_off(), Ok(()));
        assert_eq!(machine.poll(), MachineState::Running);
        assert_eq!(machine.pause(SOON), Ok(()));
    }

    #[test]
    fn an_end_nobody_asked_for_is_a_failure_with_a_reason() {
        let host = Host::new("");
        let mut machine = host.running();
        // SAFETY: the child is not reaped yet, so the number is still its own.
        unsafe { libc::kill(machine.qemu.id() as libc::pid_t, libc::SIGKILL) };
        let why = failure(until(&mut machine, is_over));
        assert!(why.contains("QEMU ended") && why.contains("signal: 9"));
        assert_eq!(machine.event_fd(), None);
        assert_eq!(machine.stop(SOON), Ok(()));
        // Cleaning up does not turn it into a normal end.
        assert_eq!(failure(machine.poll()), why);
        host.assert_nothing_left();

        let host = Host::new("told-to-end");
        let mut machine = host.running();
        let _ = machine.request_power_off();
        let why = failure(until(&mut machine, is_over));
        assert!(why.contains("a signal from outside"), "{why}");
    }

    #[test]
    fn a_machine_qemu_gave_up_on_has_failed() {
        let host = Host::new("breaks");
        let mut machine = host.running();
        assert_eq!(machine.request_power_off(), Ok(()));
        let why = failure(until(&mut machine, is_over));
        assert!(why.contains("KVM internal error"), "{why}");
        assert!(why.contains("(internal-error)"), "{why}");
        // It is QEMU that has to be ended now.
        assert_eq!(machine.stop(SOON), Ok(()));
        host.assert_nothing_left();
    }

    #[test]
    fn a_full_disk_is_a_pause_that_resume_can_end() {
        let host = Host::new("disk-full");
        let mut machine = host.running();
        assert_eq!(machine.request_power_off(), Ok(()));
        until(&mut machine, |state| *state == MachineState::Paused);
        assert_eq!(machine.pause(SOON), Ok(()));
        // It runs, and stops again: there is still no room.
        assert_eq!(machine.resume(SOON), Ok(()));
        until(&mut machine, |state| *state == MachineState::Paused);
        assert_eq!(machine.resume(SOON), Ok(()));
        assert_eq!(machine.poll(), MachineState::Running);
    }

    #[test]
    fn a_screen_is_looked_at_and_qemus_own_picture_is_none() {
        let mut host = Host::new("");
        host.options.display = Some((1024, 768));
        let mut machine = host.running();
        assert_eq!(machine.poll(), MachineState::Running);
        let picture = machine.picture().expect("an answer").expect("a picture");
        assert_eq!((picture.width, picture.height), (1024, 768));
        machine.pause(SOON).expect("paused");
        assert_eq!(machine.picture().expect("an answer"), Some(picture));
        assert!(!host.options.state_dir.join("screen.tmp").exists());
        machine.stop(SOON).expect("stopped");
        assert!(machine.picture().is_err());

        // The guest has not set up its display yet.
        let mut host = Host::new("dark");
        host.options.display = Some((1024, 768));
        let mut machine = host.running();
        assert_eq!(machine.picture(), Ok(None));
        machine.stop(SOON).expect("stopped");
        host.assert_nothing_left();
    }

    #[test]
    fn after_poll_nothing_is_left_to_read() {
        let host = Host::new("takes-long-to-leave");
        let mut machine = host.running();
        machine.poll();
        assert_quiet(&machine);
        assert_eq!(machine.pause(SOON), Ok(()));
        machine.poll();
        assert_quiet(&machine);
        assert_eq!(machine.resume(SOON), Ok(()));
        assert_eq!(machine.request_power_off(), Ok(()));
        // The power-off is announced and QEMU is still there: the same state,
        // again and again, and nothing to wake up for but the end.
        assert_eq!(machine.poll(), MachineState::Running);
        assert_quiet(&machine);
        let mut woken = 0;
        while !is_over(&machine.poll()) {
            if let Some(fd) = machine.event_fd() {
                // SAFETY: the machine keeps the descriptor open meanwhile.
                let fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) };
                woken += u32::from(sys::readable(&fd, SOON));
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        // Its hanging up, and perhaps one more in the middle of it.
        assert!((1..=2).contains(&woken), "woken {woken} times");
        assert_eq!(machine.event_fd(), None);
    }

    #[test]
    fn a_qemu_that_can_no_longer_be_told_anything_has_failed() {
        let host = Host::new("closes-its-monitor");
        let mut machine = host.running();
        assert!(machine.request_power_off().is_err());
        // It could be about to end.
        assert_eq!(machine.poll(), MachineState::Running);
        assert_eq!(machine.event_fd(), None);
        let why = failure(until(&mut machine, is_over));
        assert!(why.contains("its monitor is gone"), "{why}");
        assert_eq!(machine.stop(SOON), Ok(()));
        host.assert_nothing_left();
    }

    #[test]
    fn a_dead_virtiofsd_and_a_broken_network_are_failures() {
        let host = Host::new("");
        let mut machine = host.running();
        for process in host.processes("virtiofsd.pids").into_iter().take(1) {
            // SAFETY: the child is not reaped yet, so the number is still its own.
            unsafe { libc::kill(process, libc::SIGKILL) };
        }
        let why = failure(until(&mut machine, is_over));
        assert!(why.contains("sysemble-repo is gone"), "{why}");
        assert_eq!(machine.stop(SOON), Ok(()));
        host.assert_nothing_left();

        let host = Host::new("");
        let mut machine = host.running();
        *host.broken.borrow_mut() = Some("passt ended".into());
        assert_eq!(failure(machine.poll()), "passt ended");
        assert_eq!(machine.stop(SOON), Ok(()));
        host.assert_nothing_left();
    }

    #[test]
    fn a_pause_that_came_too_late_is_noticed_afterwards() {
        let host = Host::new("slow-to-pause");
        let mut machine = host.running();
        let error = machine.pause(Duration::from_millis(20)).expect_err("late");
        assert!(error.contains("did not answer `stop`"), "{error}");
        // It does happen, and undoing it must not take it for not done.
        assert_eq!(machine.resume(SOON), Ok(()));
        assert_eq!(machine.poll(), MachineState::Running);

        assert!(machine.pause(Duration::from_millis(20)).is_err());
        until(&mut machine, |state| *state == MachineState::Paused);
        assert_eq!(machine.pause(SOON), Ok(()));
        assert_eq!(machine.resume(SOON), Ok(()));
        assert_eq!(machine.poll(), MachineState::Running);
    }

    #[test]
    fn a_qemu_that_does_not_quit_is_killed() {
        // Nor does virtiofsd leave, and the caller has all the time in the world.
        let stays = format!("export {LINGER}=1");
        let habits = format!("export {HABITS}='ignores-quit'");
        for timeout in [Duration::ZERO, Duration::from_secs(60)] {
            let host = Host::with(&habits, &stays);
            let mut machine = host.running();
            let before = Instant::now();
            assert_eq!(machine.stop(timeout), Ok(()));
            // 0.75 s for QEMU, 0.2 s for the shares, and no more on dropping it.
            assert_eq!(machine.poll(), MachineState::Stopped);
            drop(machine);
            let took = before.elapsed();
            assert!(took < Duration::from_millis(1600), "{took:?}");
            host.assert_nothing_left();
        }
    }

    #[test]
    fn a_machine_that_is_dropped_leaves_nothing() {
        let host = Host::new("");
        drop(host.running());
        assert_eq!(host.calls.borrow().last().expect("a call"), "close");
        assert_eq!(host.processes("qemu.pids").len(), 1);
        host.assert_nothing_left();
    }

    #[test]
    fn a_taken_port_means_another_start_with_new_shares() {
        let taken = "test $(wc -l <\"${0%/*}/qemu.pids\") -gt 2 || { echo taken >&2; exit 1; }";
        let host = Host::with(taken, "");
        let link = PretendLink {
            ports: 5,
            ..PretendLink::default()
        };
        let mut machine = host.start(link).expect("a machine");
        assert_eq!(
            *host.calls.borrow(),
            ["again: taken", "again: taken", "attach"]
        );
        assert_eq!(machine.poll(), MachineState::Running);
        assert_eq!(host.processes("virtiofsd.pids").len(), 6);
        assert_eq!(machine.stop(SOON), Ok(()));
        host.assert_nothing_left();
    }

    #[test]
    fn a_failed_start_says_why_and_leaves_nothing() {
        let no_retry = PretendLink::default;
        let host = Host::with("echo 'bad option' >&2; exit 1", "");
        let error = host.start(no_retry()).expect_err("no machine");
        assert_eq!(error.code, 4);
        assert!(error.message.contains("exit status: 1"), "{error}");
        assert!(error.message.contains("bad option"), "{error}");
        assert_eq!(host.calls.borrow().last().expect("a call"), "close");
        host.assert_nothing_left();

        // QEMU runs but its monitor is silent.
        let mut host = Host::with("exec sleep 60", "");
        host.options.ready_timeout = Duration::from_millis(50);
        let error = host.start(no_retry()).expect_err("no machine");
        assert_eq!(error.code, 4);
        assert!(error.message.contains("silent"), "{error}");
        host.assert_nothing_left();

        let host = Host::with("", "echo 'no such directory' >&2; exit 1");
        let error = host.start(no_retry()).expect_err("no machine");
        assert!(error.message.contains("no such directory"), "{error}");
        assert_eq!(*host.calls.borrow(), ["close"]);
        assert!(host.processes("qemu.pids").is_empty());
        host.assert_nothing_left();

        let host = Host::new("");
        let link = PretendLink {
            cannot_attach: true,
            ..PretendLink::default()
        };
        assert_eq!(
            host.start(link).expect_err("no machine").message,
            "no way in"
        );
        assert_eq!(*host.calls.borrow(), ["attach", "close"]);
        host.assert_nothing_left();

        // Before the network is there, nothing has been started at all.
        let host = Host::new("");
        let error = start(
            &plan(&host.options),
            &host.programs,
            || -> Result<PretendLink, _> { Err(HelperError::environment("no passt")) },
        )
        .expect_err("no machine");
        assert_eq!(error.message, "no passt");
        assert!(host.processes("virtiofsd.pids").is_empty());
    }

    #[test]
    fn the_console_starts_afresh_and_its_test_input_must_exist() {
        let host = Host::new("");
        std::fs::write(host.options.serial_log(), "the boot before").expect("a log");
        let machine = host.running();
        assert_eq!(
            std::fs::read(host.options.serial_log()).expect("a log"),
            b""
        );
        drop(machine);

        let mut plan = plan(&host.options);
        plan.serial_input = Some(host.directory.0.join("missing"));
        let error = start(&plan, &host.programs, || Ok(PretendLink::default())).expect_err("none");
        assert_eq!(error.code, 3);
        assert!(
            error.message.contains("SYSEMBLE_VM_TEST_SERIAL_INPUT"),
            "{error}"
        );
    }
}
