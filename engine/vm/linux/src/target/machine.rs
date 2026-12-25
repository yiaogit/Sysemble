//! The QEMU process of one target: its command line, its start, and what the
//! server asks of it.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::firmware::{self, Firmware};
use super::{storage, TargetOptions};
use crate::error::HelperError;
use crate::machine::MachineState;
use crate::net::Outbound;
use crate::qemu::{check_resources, host_memory_mib, host_processors, wait_until_free, with};
use crate::qmp::Qmp;
use crate::sys::{os, ManagedChild, Programs};
use crate::{kvm, state};

const START_PATIENCE: Duration = Duration::from_secs(20);
/// What a definition may ask for at least (`target/v1`).
const LEAST_MEMORY_MIB: u64 = 128;
/// The helper before this one was killed, and its QEMU is still going.
const DISK_PATIENCE: Duration = Duration::from_secs(3);
const ANSWER: Duration = Duration::from_secs(10);
/// QEMU closes its monitor a moment before it ends, but only then.
const SILENT_GRACE: Duration = Duration::from_secs(2);
const NETDEV: &str = "net0";

/// A picture as it is on the screen, as a PNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub trait Guest {
    /// The state as of now. Never blocks.
    fn poll(&mut self) -> MachineState;
    /// Readable when `poll` may have news.
    fn event_fd(&self) -> Option<RawFd>;
    fn pause(&mut self) -> Result<(), String>;
    fn resume(&mut self) -> Result<(), String>;
    /// Press its power button. What the guest makes of it is its own affair.
    fn press_power(&mut self) -> Result<(), String>;
    /// The events of one `input-send-event`.
    fn send(&mut self, events: &[Value]) -> Result<(), String>;
    /// Bytes for the serial port; how many went in. Never blocks.
    fn type_in(&mut self, bytes: &[u8]) -> io::Result<usize>;
    /// What is on the screen, by way of the file `scratch`; `None` as long as
    /// the guest shows nothing.
    fn picture(&mut self, scratch: &Path) -> Result<Option<Picture>, String>;
    /// Cut its power. Works in any state, and more than once.
    fn cut(&mut self);
}

/// Refuse what cannot work, before anything is touched.
pub fn check(options: &TargetOptions, programs: &Programs) -> Result<Firmware, HelperError> {
    check_resources(
        options.cpus,
        options.memory_mb,
        LEAST_MEMORY_MIB,
        host_processors(),
        host_memory_mib(),
    )?;
    if !options.state_dir.is_dir() {
        return Err(HelperError::paths(format!(
            "--state-dir is not a directory: {}",
            options.state_dir.display()
        )));
    }
    if !options.disk.is_file() {
        return Err(HelperError::paths(format!(
            "--disk is not a regular file: {}",
            options.disk.display()
        )));
    }
    storage::check(&options.disk, &options.storage)?;
    if programs.qemu.is_none() {
        return Err(HelperError::environment(
            "QEMU is not installed (qemu-system-x86_64)",
        ));
    }
    if let Some(problem) = kvm::problem() {
        return Err(HelperError::environment(problem));
    }
    if options.outbound.is_some() {
        Outbound::check(programs)?;
    }
    firmware::find()
}

/// The descriptors QEMU inherits.
struct Wiring {
    monitor: RawFd,
    serial_input: RawFd,
    card: Option<RawFd>,
    outbound: Option<RawFd>,
}

fn arguments(
    options: &TargetOptions,
    firmware: &Firmware,
    identity: &str,
    wiring: &Wiring,
) -> Vec<OsString> {
    let mut line = Vec::new();
    let mut add = |name: &str, value: OsString| {
        line.push(os(name));
        line.push(value);
    };
    add(
        "-name",
        with("guest=sysemble-target-", options.name.as_ref()),
    );
    // The same machine at every start, also to the guest.
    add("-uuid", os(identity));
    add(
        "-machine",
        os("q35,accel=kvm,smm=off,vmport=off,pflash0=code,pflash1=variables"),
    );
    add("-cpu", os("host"));
    add("-smp", os(options.cpus.to_string()));
    add("-m", os(format!("{}M", options.memory_mb)));
    add("-display", os("none"));
    add(
        "-sandbox",
        os("on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny"),
    );
    add(
        "-chardev",
        os(format!("socket,id=monitor,fd={}", wiring.monitor)),
    );
    add("-qmp", os("chardev:monitor"));
    let variables = options.variables();
    for (node, flash, path, read_only) in [
        ("code", &firmware.code, firmware.code.path.as_path(), "on"),
        ("variables", &firmware.variables, variables.as_path(), "off"),
    ] {
        let format = &flash.format;
        let prefix = format!(
            "driver={format},node-name={node},read-only={read_only},file.driver=file,file.filename="
        );
        add("-blockdev", with(&prefix, path.as_os_str()));
    }
    // q35 has a PS/2 keyboard of its own, and it stays: QEMU's USB keyboard
    // forgets releases when nobody takes its events for a while (LX15).
    let (width, height) = options.display;
    add(
        "-device",
        os(format!("bochs-display,xres={width},yres={height}")),
    );
    // Room for the pointer and four sticks: with too few ports QEMU puts a hub
    // in between, and a slow one.
    add("-device", os("qemu-xhci,id=usb,p2=8,p3=8"));
    add("-device", os("usb-tablet,bus=usb.0"));
    let console = format!(
        "file,id=console,input-path=/proc/self/fd/{},path=",
        wiring.serial_input
    );
    add("-chardev", with(&console, options.serial_log().as_os_str()));
    add("-device", os("virtio-serial-pci"));
    add("-device", os("virtconsole,chardev=console"));
    add("-device", os("virtio-rng-pci"));
    let disk = "driver=raw,node-name=disk0,file.driver=file,file.filename=";
    add("-blockdev", with(disk, options.disk.as_os_str()));
    // No boot order: the firmware goes by the entries in the machine's
    // variables, which an installer writes (design 0031 §7).
    add("-device", os("virtio-blk-pci,drive=disk0"));
    if let (Some(card), Some((_, mac))) = (wiring.card, &options.network) {
        add(
            "-netdev",
            os(format!("dgram,id={NETDEV},local.type=fd,local.str={card}")),
        );
        add(
            "-device",
            os(format!("virtio-net-pci,netdev={NETDEV},mac={mac},romfile=")),
        );
    }
    if let (Some(card), Some(mac)) = (wiring.outbound, &options.outbound) {
        for (name, value) in Outbound::qemu_arguments(card, mac) {
            add(name, os(value));
        }
    }
    line.extend(storage::qemu_arguments(&options.storage));
    // Not running yet: the screen is looked at first.
    line.extend(["-S", "-nodefaults", "-no-user-config"].map(os));
    line
}

#[derive(Debug)]
pub struct QemuGuest {
    qemu: ManagedChild,
    outbound: Option<Outbound>,
    qmp: Qmp,
    serial: File,
    /// What QEMU itself draws until the guest has set up its display.
    blank: Vec<u8>,
    paused: bool,
    shutdown: Option<String>,
    silent: Option<Instant>,
    cut: bool,
    over: Option<MachineState>,
}

/// Start it. On an error nothing of it is left running.
pub fn start(
    options: &TargetOptions,
    programs: &Programs,
    firmware: &Firmware,
) -> Result<QemuGuest, HelperError> {
    let failed = |what: &str, error: &dyn std::fmt::Display| {
        HelperError::vm(format!("cannot {what}: {error}"))
    };
    wait_until_free(&options.disk, DISK_PATIENCE)?;
    firmware::prepare_variables(&firmware.variables, &options.variables())
        .map_err(|error| failed("make the machine's variables", &error))?;
    firmware
        .record(&options.firmware())
        .map_err(|error| failed("write down the machine's firmware", &error))?;
    let identity = identity(&options.state_dir.join("machine-id"))
        .map_err(|error| failed("name the machine", &error))?;
    let (ours, monitor) =
        crate::sys::stream_pair().map_err(|error| failed("make a socket", &error))?;
    let (serial_input, serial) = pipe().map_err(|error| failed("make a pipe", &error))?;
    // SAFETY: the options have found it open, and the runtime gave it to this
    // process for the machine's card alone.
    let card = options
        .network
        .as_ref()
        .map(|(fd, _)| unsafe { OwnedFd::from_raw_fd(*fd) });
    // Ends with this function when the machine does not come to run.
    let mut outbound = options
        .outbound
        .as_ref()
        .map(|_| Outbound::start(programs, &options.state_dir))
        .transpose()?;
    let wiring = Wiring {
        monitor: monitor.as_raw_fd(),
        serial_input: serial_input.as_raw_fd(),
        card: card.as_ref().map(AsRawFd::as_raw_fd),
        outbound: outbound.as_ref().map(Outbound::card),
    };
    let inherited: Vec<RawFd> = [wiring.monitor, wiring.serial_input]
        .into_iter()
        .chain(wiring.card)
        .chain(wiring.outbound)
        .collect();
    let program = programs
        .qemu
        .as_deref()
        .ok_or_else(|| HelperError::environment("QEMU is not installed (qemu-system-x86_64)"))?;
    let mut qemu = ManagedChild::spawn(
        program,
        &arguments(options, firmware, &identity, &wiring),
        &inherited,
        &options.state_dir.join("qemu.log"),
    )
    .map_err(|error| failed(&format!("start {}", program.display()), &error))?;
    // From here on the end of QEMU is the end of these.
    drop((monitor, serial_input, card));
    if let Some(outbound) = &mut outbound {
        outbound.attached();
    }

    let deadline = Instant::now() + START_PATIENCE;
    let left = || deadline.saturating_duration_since(Instant::now());
    let scratch = options.scratch();
    let begun = Qmp::open(ours, left())
        .map_err(|error| error.to_string())
        .and_then(|mut qmp| {
            let blank = dump(&mut qmp, &scratch, left())?;
            qmp.execute("cont", None, left())?;
            qmp.wait_event("RESUME", left())?;
            Ok((qmp, blank))
        });
    match begun {
        Ok((qmp, blank)) => Ok(QemuGuest {
            qemu,
            outbound,
            qmp,
            serial,
            blank,
            paused: false,
            shutdown: None,
            silent: None,
            cut: false,
            over: None,
        }),
        Err(why) => {
            let ended = qemu.wait_for(Duration::from_millis(500));
            let how = ended.map_or(why, |status| format!("QEMU ended ({status})"));
            Err(HelperError::vm(format!(
                "the machine did not start: {how}\n{}",
                qemu.log_tail()
            )))
        }
    }
}

/// The name the firmware gives the machine: made once, kept in its directory.
fn identity(path: &Path) -> io::Result<String> {
    let known = std::fs::read_to_string(path).unwrap_or_default();
    let known = known.trim();
    if known.len() == 36
        && known
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
    {
        return Ok(known.to_owned());
    }
    let new = state::new_boot_id()?.to_ascii_lowercase();
    std::fs::write(path, format!("{new}\n"))?;
    Ok(new)
}

/// The reading end, and one for writing that never blocks.
fn pipe() -> io::Result<(OwnedFd, File)> {
    let mut ends = [0; 2];
    // SAFETY: `ends` has room for both, which are then owned here.
    unsafe {
        if libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return Err(io::Error::last_os_error());
        }
        let (read, write) = (OwnedFd::from_raw_fd(ends[0]), File::from_raw_fd(ends[1]));
        if libc::fcntl(ends[1], libc::F_SETFL, libc::O_NONBLOCK) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((read, write))
    }
}

/// The screen as it is, as the bytes of a PNG.
fn dump(qmp: &mut Qmp, scratch: &Path, timeout: Duration) -> Result<Vec<u8>, String> {
    // Whatever has that name goes first: nothing is written through a link.
    let _ = std::fs::remove_file(scratch);
    let name = scratch
        .to_str()
        .ok_or("the state directory's name is not text")?;
    let taken = qmp
        .execute(
            "screendump",
            Some(json!({"filename": name, "format": "png"})),
            timeout,
        )
        .and_then(|_| {
            std::fs::read(scratch).map_err(|error| format!("cannot read the picture: {error}"))
        });
    let _ = std::fs::remove_file(scratch);
    taken
}

/// Width and height out of a PNG's first chunk.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let number = |at: usize| Some(u32::from_be_bytes(*png.get(at..)?.first_chunk()?));
    (png.starts_with(b"\x89PNG\r\n\x1a\n") && png.get(12..16) == Some(b"IHDR"))
        .then(|| Some((number(16)?, number(20)?)))
        .flatten()
        .filter(|(width, height)| *width > 0 && *height > 0)
}

impl QemuGuest {
    fn take_events(&mut self) {
        while self.silent.is_none() {
            match self.qmp.next_event() {
                Ok(Some(event)) => match event.name.as_str() {
                    "STOP" => self.paused = true,
                    "RESUME" => self.paused = false,
                    "SHUTDOWN" => {
                        let reason = event.data["reason"].as_str().unwrap_or("unknown");
                        self.shutdown = Some(reason.to_owned());
                    }
                    _ => {}
                },
                Ok(None) => return,
                Err(_) => self.silent = Some(Instant::now()),
            }
        }
    }

    fn change(&mut self, command: &str, event: &str) -> Result<(), String> {
        self.qmp.execute(command, None, ANSWER)?;
        self.qmp.wait_event(event, ANSWER)?;
        Ok(())
    }
}

impl Guest for QemuGuest {
    fn poll(&mut self) -> MachineState {
        if let Some(over) = &self.over {
            return over.clone();
        }
        // In this order: what a QEMU that has ended said is all there by now.
        let ended = self.qemu.poll();
        self.take_events();
        let lost = self.outbound.as_mut().and_then(Outbound::failure);
        let over = match ended {
            Some(_) if self.cut || self.shutdown.as_deref() == Some("guest-shutdown") => {
                MachineState::Stopped
            }
            Some(status) => MachineState::Failed(format!(
                "QEMU ended while the machine was running ({status}{})\n{}",
                self.shutdown
                    .as_ref()
                    .map_or(String::new(), |reason| format!(", reason {reason}")),
                self.qemu.log_tail()
            )),
            None if self
                .silent
                .is_some_and(|since| since.elapsed() > SILENT_GRACE) =>
            {
                MachineState::Failed("QEMU runs but its monitor is gone".into())
            }
            None if lost.is_some() => MachineState::Failed(format!(
                "the network of the card that reaches out has gone: {}",
                lost.unwrap_or_default()
            )),
            None if self.paused => return MachineState::Paused,
            None => return MachineState::Running,
        };
        self.over = Some(over.clone());
        over
    }

    fn event_fd(&self) -> Option<RawFd> {
        // At its end a connection stays readable for ever.
        (self.silent.is_none() && self.over.is_none()).then(|| self.qmp.fd())
    }

    fn pause(&mut self) -> Result<(), String> {
        self.take_events();
        if !self.paused {
            self.change("stop", "STOP")?;
            self.paused = true;
        }
        Ok(())
    }

    fn resume(&mut self) -> Result<(), String> {
        self.take_events();
        if self.paused {
            self.change("cont", "RESUME")?;
            self.paused = false;
        }
        Ok(())
    }

    fn press_power(&mut self) -> Result<(), String> {
        self.qmp.execute("system_powerdown", None, ANSWER).map(drop)
    }

    fn send(&mut self, events: &[Value]) -> Result<(), String> {
        self.qmp
            .execute(
                "input-send-event",
                Some(json!({ "events": events })),
                ANSWER,
            )
            .map(drop)
    }

    fn type_in(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.serial.write(bytes) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(0),
            other => other,
        }
    }

    fn picture(&mut self, scratch: &Path) -> Result<Option<Picture>, String> {
        let png = dump(&mut self.qmp, scratch, ANSWER)?;
        if png == self.blank {
            return Ok(None);
        }
        let (width, height) = png_size(&png).ok_or("QEMU's picture is not a PNG")?;
        Ok(Some(Picture { png, width, height }))
    }

    fn cut(&mut self) {
        self.cut = true;
        self.qemu.end(Duration::ZERO);
        if let Some(outbound) = &mut self.outbound {
            outbound.end();
        }
        self.poll();
    }
}

#[cfg(test)]
mod tests {
    use super::super::firmware::Flash;
    use super::*;
    use crate::options::MacAddress;
    use crate::sys::tests::TempDir;

    fn options() -> TargetOptions {
        TargetOptions {
            state_dir: "/state/one,two".into(),
            name: "web".into(),
            disk: "/state/one,two/disk.img".into(),
            cpus: 2,
            memory_mb: 1024,
            display: (1280, 800),
            network: Some((3, MacAddress([2, 0, 0, 0, 0, 1]))),
            outbound: None,
            storage: Vec::new(),
        }
    }

    fn firmware() -> Firmware {
        let flash = |path: &str, format: &str| Flash {
            path: path.into(),
            format: format.into(),
        };
        Firmware {
            code: flash("/fw/CODE.fd", "raw"),
            variables: flash("/fw/VARS.qcow2", "qcow2"),
        }
    }

    fn line(options: &TargetOptions, card: Option<RawFd>) -> String {
        let wiring = Wiring {
            monitor: 5,
            serial_input: 6,
            card,
            outbound: options.outbound.as_ref().map(|_| 8),
        };
        let arguments = arguments(options, &firmware(), "an-id", &wiring);
        let whole = arguments.join(std::ffi::OsStr::new(" "));
        whole.into_string().expect("plain text")
    }

    #[test]
    fn the_command_line_is_the_one_that_was_tried() {
        assert_eq!(
            line(&options(), Some(7)),
            "-name guest=sysemble-target-web -uuid an-id \
             -machine q35,accel=kvm,smm=off,vmport=off,pflash0=code,pflash1=variables \
             -cpu host -smp 2 -m 1024M -display none \
             -sandbox on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny \
             -chardev socket,id=monitor,fd=5 -qmp chardev:monitor \
             -blockdev driver=raw,node-name=code,read-only=on,file.driver=file,\
             file.filename=/fw/CODE.fd \
             -blockdev driver=qcow2,node-name=variables,read-only=off,file.driver=file,\
             file.filename=/state/one,,two/efi-vars.fd \
             -device bochs-display,xres=1280,yres=800 \
             -device qemu-xhci,id=usb,p2=8,p3=8 -device usb-tablet,bus=usb.0 \
             -chardev file,id=console,input-path=/proc/self/fd/6,path=/state/one,,two/serial.log \
             -device virtio-serial-pci -device virtconsole,chardev=console \
             -device virtio-rng-pci \
             -blockdev driver=raw,node-name=disk0,file.driver=file,\
             file.filename=/state/one,,two/disk.img \
             -device virtio-blk-pci,drive=disk0 \
             -netdev dgram,id=net0,local.type=fd,local.str=7 \
             -device virtio-net-pci,netdev=net0,mac=02:00:00:00:00:01,romfile= \
             -S -nodefaults -no-user-config"
        );
    }

    #[test]
    fn without_a_card_there_is_no_network_at_all() {
        let mut options = options();
        options.network = None;
        let line = line(&options, None);
        assert!(!line.contains("net"), "{line}");
        assert!(!line.contains("usb-kbd"), "{line}");
    }

    #[test]
    fn a_card_that_reaches_out_is_a_second_one() {
        let mut options = options();
        options.outbound = Some(MacAddress([2, 0x34, 0, 0, 0, 1]));
        let both = line(&options, Some(7));
        assert!(
            both.contains(
                "mac=02:00:00:00:00:01,romfile= \
                 -netdev stream,id=net1,server=off,addr.type=fd,addr.str=8 \
                 -device virtio-net-pci,netdev=net1,mac=02:34:00:00:00:01,romfile= -S"
            ),
            "{both}"
        );
        // Neither depends on the other.
        options.network = None;
        let alone = line(&options, None);
        assert!(!alone.contains("net0") && alone.contains("net1"), "{alone}");
    }

    #[test]
    fn further_disks_come_after_the_main_one_and_the_cards() {
        let mut options = options();
        options.storage = vec![storage::Disk {
            kind: storage::Kind::Data,
            path: "/state/one,two/blank-1.img".into(),
        }];
        let line = line(&options, Some(7));
        assert!(
            line.ends_with(
                "romfile= -blockdev driver=raw,node-name=disk1,read-only=off,file.driver=file,\
                 file.filename=/state/one,,two/blank-1.img -device virtio-blk-pci,drive=disk1 \
                 -S -nodefaults -no-user-config"
            ),
            "{line}"
        );
    }

    #[test]
    fn a_machine_keeps_its_name() {
        let directory = TempDir::new("identity");
        let path = directory.0.join("machine-id");
        let first = identity(&path).expect("a name");
        assert_eq!(first.len(), 36);
        assert_eq!(identity(&path).expect("the same"), first);
        std::fs::write(&path, "nonsense").expect("damage");
        assert_ne!(identity(&path).expect("another"), "nonsense");
    }

    #[test]
    fn a_pictures_size_is_in_its_first_chunk() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        assert_eq!(png_size(&png), None);
        png.extend([0, 0, 5, 0, 0, 0, 3, 0x20]);
        assert_eq!(png_size(&png), Some((1280, 800)));
        png[0] = b'x';
        assert_eq!(png_size(&png), None);
    }

    #[test]
    fn the_serial_pipe_never_blocks() {
        let (input, mut output) = pipe().expect("a pipe");
        let chunk = [0; 4096];
        let mut written = 0;
        let error = loop {
            match output.write(&chunk) {
                Ok(count) => written += count,
                Err(error) => break error,
            }
        };
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(written >= 4096);
        drop(input);
    }
}
