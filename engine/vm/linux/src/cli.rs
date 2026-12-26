//! Arguments to [`Command`]. Unknown options, missing values, values out of
//! form and options that exclude each other all exit 2 here, before anything is
//! touched. The grammar and the wording are the macOS helper's (`CLI.swift`).

use std::ffi::{CStr, CString, OsStr, OsString};
use std::os::fd::RawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::error::HelperError;
use crate::options::{Command, ExtraDisk, MacAddress, Mode, ServeOptions};
use crate::target::{storage, TargetOptions};

pub const USAGE: &str = "\
sysemble-vm - Linux VM helper for Sysemble (QEMU and KVM)

Usage:
  sysemble-vm probe [--json] [--image-dir <dir>]
  sysemble-vm serve --image-dir <dir> --state-dir <dir> --name <env>
                [--repo <dir> [--repo-ro] | --no-repo]
                [--cpus 4] [--memory-mb 4096] [--ready-timeout 180]
                [--mac <addr>] [--net-fd <n>]
                [--mode env|runner] [--egress on|off]
                [--display <width>x<height> [--window-program <path>]]
                [--extra-disk <path>[:ro]]... [--control-stdin]
                [--shutdown-timeout 10] [--json]
  sysemble-vm serve --mode target --state-dir <dir> --name <target>
                --disk <raw image> [--cpus 2] [--memory-mb 2048]
                [--display 1280x800] [--window-program <path>]
                [--net-fd <n> --mac <addr>]
                [--outbound-mac <addr>] [--data-disk <file>]...
                [--disc <file>] [--usb-disk <file> | --usb-disk-ro <file>]...
                --control-stdin
  sysemble-vm connect <socket>
  sysemble-vm --help

probe:
  Report whether this host can run a machine: /dev/kvm, QEMU and virtiofsd,
  and passt for workspaces that may reach the network. Always exits 0 unless
  the arguments are invalid.
  --image-dir <dir> also reads <dir>/sysemble-vm.json and reports its
  guest.build_mode. Without the flag, probe honours SYSEMBLE_VM_IMAGE_DIR and
  then engine/vm/image/build below the current directory.

serve:
  Boot a workspace or a closed runner and stay in the foreground until told to
  stop.
  --repo is shared at /work, read-write by default and read-only with
  --repo-ro (host-enforced); <state-dir>/control is shared read-write at
  /run/sysemble. The serial console goes to <state-dir>/logs/serial.log.
  --no-repo shares no repository; it excludes --repo and --repo-ro.
  The kernel command line is the frozen one with sysemble.mode=env, then, in
  this order: sysemble.repo=ro (--repo-ro), sysemble.norepo=1 (--no-repo),
  sysemble.egress=off (--egress off, not repeated for a runner) and
  sysemble.runner=1 (--mode runner).
  --egress off and --mode runner cut the guest off from the network and from
  this host. Any other workspace needs passt, unless --net-fd brings a network.
  --mac <addr> sets the network card's address (xx:xx:xx:xx:xx:xx); without it
  a random one is used.
  --net-fd <n> uses an inherited datagram socket, descriptor <n>, as the
  network card's other end; it needs --mac. The helper then makes no network
  of its own and offers no SSH socket.
  --extra-disk <path>[:ro] may be repeated; the disks become /dev/vdb,
  /dev/vdc, ... in the order given, and \":ro\" attaches one read-only. The path
  must name an existing regular file.
  Host inputs: <state-dir>/control/authorized_keys.
  Guest outputs (atomically renamed): ready, failed, ip.txt,
  host_ed25519.pub, bootstrap.log.
  --display <width>x<height> gives the workspace a screen of that size (even
  numbers, 640-1920 by 480-1080), a keyboard and a pointer, and ends the kernel
  command line with sysemble.display=1: an image with a desktop starts it. Not
  available with --mode runner. `frame` on the control channel writes the
  picture as a PNG into the state directory.
  --window-program <path>, absolute, is what draws the machine's window when
  the control channel asks for one: `window` starts it with two connected
  sockets, one of them the machine's picture, keyboard and pointer. Without it
  `window` is refused. QEMU listens nowhere either way.
  --control-stdin turns stdin into a JSON command channel (pause, resume,
  stop, status, frame, window) and stdout into one complete JSON object per line: replies
  carry \"cmd\", lifecycle events carry \"event\" (ready, window, teardown). Closing
  stdin starts the teardown. Without this flag stdin is not read.
  Teardown (stdin EOF, `stop`, SIGTERM/SIGINT): resume if paused, press the
  power button, wait --shutdown-timeout seconds (default 10), force stop, write
  state.json, exit 0.
  <state-dir>/state.json is written atomically with the fields state, pid,
  boot_id, ready, paused, stop_reason, shutdown_graceful, shutdown_ms,
  guest_ip, ssh_port, serial_log and started_at; ssh_socket while the guest can
  be reached through one, and error after a failure.
  The disk is <state-dir>/vm-disk.img: cloned from the image by the first serve
  and reused afterwards.

serve --mode target:
  Boot the raw disk image of a machine under test through UEFI. It shares no
  directory and is not waited for: `ready` says that it has started. It needs
  OVMF, which it finds by the distribution's own descriptions
  (/usr/share/qemu/firmware); the machine's variables are kept in
  <state-dir>/efi-vars.fd, its serial console goes to <state-dir>/serial.log.
  <state-dir>/firmware.json names the files it was started with.
  --display <width>x<height> is the size of its screen (default 1280x800),
  --window-program <path> what draws its window, as for a workspace.
  --net-fd and --mac give it a network card whose other end the runtime holds;
  without them it has none. --outbound-mac <addr> gives it another one that
  reaches out, through passt; nothing leads in through it.
  --data-disk, --disc, --usb-disk and --usb-disk-ro attach more raw images
  beside --disk, which stays /dev/vda: the data disks (virtio, read-write),
  then the one installation disc (in a CD-ROM drive), then the sticks (USB mass
  storage, \"-ro\" read-only), each kind in the order given. Every path
  must name an existing regular file whose length is a positive multiple of 512
  bytes, and no file may be given twice.
  Commands besides pause, resume, stop and status: frame (the picture as a PNG
  in the state directory), window, keys, pointer, serial and shutdown, which presses
  the power button and does not wait. Stopping it cuts its power. A guest that
  powers off ends the helper with exit 0.
  --sound and --restore are not available on Linux yet.

connect:
  Join stdin and stdout to the socket that serve reports as ssh_socket. ssh
  runs this as its ProxyCommand.

Not available on Linux (exit 3): run, recognize, and for a workspace
--sound and --restore.

Exit codes:
  0   success (probe: always unless arguments are invalid; serve: teardown)
  1   serve: guest bootstrap failed (`failed`), VM crash, or unexpected stop
  2   usage error
  3   image or path error, or something this host lacks
  4   the VM could not start or was not ready in time
";

/// The error of a wrong command line carries the usage text, as the macOS
/// helper prints it.
pub fn parse(arguments: &[OsString]) -> Result<Command, HelperError> {
    parse_command(arguments).map_err(|error| match error.code {
        2 => HelperError::usage(format!("{error}\n\n{}", USAGE.trim_end())),
        _ => error,
    })
}

fn parse_command(arguments: &[OsString]) -> Result<Command, HelperError> {
    let Some((command, rest)) = arguments.split_first() else {
        return Err(HelperError::usage("missing command"));
    };
    match command.to_str() {
        Some("--help" | "-h") => Ok(Command::Help),
        Some("probe") => probe(rest),
        Some("serve") => serve(rest),
        Some("connect") => match one_path("connect", "socket", rest)? {
            Some(path) => Ok(Command::Connect {
                socket: absolute(&path)?,
            }),
            None => Ok(Command::Help),
        },
        Some("run") => run(rest),
        Some("recognize") => Ok(match one_path("recognize", "PNG file", rest)? {
            Some(_) => Command::Unavailable { what: "recognize" },
            None => Command::Help,
        }),
        _ => Err(HelperError::usage(format!(
            "unknown command: {}",
            command.to_string_lossy()
        ))),
    }
}

/// The options one command knows.
struct Grammar {
    command: &'static str,
    flags: &'static [&'static str],
    valued: &'static [&'static str],
}

const PROBE: Grammar = Grammar {
    command: "probe",
    flags: &["--json"],
    valued: &["--image-dir"],
};

const RUN: Grammar = Grammar {
    command: "run",
    flags: &["--json", "--no-clone", "--rosetta", "--dry-run"],
    valued: &[
        "--image-dir",
        "--repo",
        "--out",
        "--plan",
        "--cpus",
        "--memory-mb",
        "--ready-timeout",
        "--timeout",
        "--job",
        "--engine-image",
    ],
};

const SERVE: Grammar = Grammar {
    command: "serve",
    flags: &[
        "--json",
        "--control-stdin",
        "--no-repo",
        "--repo-ro",
        "--sound",
    ],
    valued: &[
        "--extra-disk",
        "--image-dir",
        "--repo",
        "--state-dir",
        "--name",
        "--cpus",
        "--memory-mb",
        "--ready-timeout",
        "--mac",
        "--shutdown-timeout",
        "--mode",
        "--egress",
        "--display",
        "--window-program",
        "--disk",
        "--net-fd",
        "--outbound-mac",
        "--restore",
        "--data-disk",
        "--disc",
        "--usb-disk",
        "--usb-disk-ro",
    ],
};

/// What was given, in order; flags have no value.
struct Given(Vec<(&'static str, Option<OsString>)>);

impl Grammar {
    /// `None`: help was asked for. Both `--option value` and `--option=value`.
    fn scan(&self, arguments: &[OsString]) -> Result<Option<Given>, HelperError> {
        let known = |list: &[&'static str], name: &OsStr| {
            list.iter()
                .copied()
                .find(|option| name == OsStr::new(option))
        };
        let mut given = Vec::new();
        let mut arguments = arguments.iter();
        while let Some(raw) = arguments.next() {
            let (name, inline) = split_option(raw);
            let flag = known(self.flags, name);
            let help = name == OsStr::new("--help") || name == OsStr::new("-h");
            if (help || flag.is_some()) && inline.is_some() {
                return Err(HelperError::usage(format!(
                    "{} does not take a value",
                    name.to_string_lossy()
                )));
            }
            if help {
                return Ok(None);
            }
            if let Some(flag) = flag {
                given.push((flag, None));
            } else if let Some(option) = known(self.valued, name) {
                let value = match inline {
                    Some(value) => value,
                    None => arguments
                        .next()
                        .ok_or_else(|| HelperError::usage(format!("{option} requires a value")))?,
                };
                if value.is_empty() {
                    return Err(HelperError::usage(format!(
                        "{option} requires a non-empty value"
                    )));
                }
                given.push((option, Some(value.to_owned())));
            } else {
                // `probe` has always called both the same.
                let what = if self.command != "probe" && raw.as_bytes().starts_with(b"-") {
                    "unknown option"
                } else {
                    "unexpected argument"
                };
                return Err(HelperError::usage(format!(
                    "{what} for {}: {}",
                    self.command,
                    raw.to_string_lossy()
                )));
            }
        }
        Ok(Some(Given(given)))
    }
}

fn split_option(argument: &OsStr) -> (&OsStr, Option<&OsStr>) {
    let bytes = argument.as_bytes();
    match bytes.iter().position(|byte| *byte == b'=') {
        Some(at) if bytes.starts_with(b"--") => (
            OsStr::from_bytes(&bytes[..at]),
            Some(OsStr::from_bytes(&bytes[at + 1..])),
        ),
        _ => (argument, None),
    }
}

impl Given {
    fn has(&self, name: &str) -> bool {
        self.0.iter().any(|(given, _)| *given == name)
    }

    fn all<'a>(&'a self, name: &'a str) -> impl DoubleEndedIterator<Item = &'a OsStr> {
        self.0
            .iter()
            .filter(move |(given, _)| *given == name)
            .filter_map(|(_, value)| value.as_deref())
    }

    /// The last one counts.
    fn value(&self, name: &str) -> Option<&OsStr> {
        self.0
            .iter()
            .rev()
            .find(|(given, _)| *given == name)
            .and_then(|(_, value)| value.as_deref())
    }

    /// For values that are compared with or read as plain text, which one that
    /// is not UTF-8 cannot match anyway.
    fn text(&self, name: &str) -> Option<String> {
        self.value(name)
            .map(|value| value.to_string_lossy().into_owned())
    }

    fn required(&self, name: &str) -> Result<&OsStr, HelperError> {
        self.value(name)
            .ok_or_else(|| HelperError::usage(format!("missing required option {name}")))
    }

    fn positive(&self, name: &str, default: u64) -> Result<u64, HelperError> {
        let Some(text) = self.text(name) else {
            return Ok(default);
        };
        // A signed number, so that the largest one is the macOS helper's.
        match text.parse::<i64>() {
            Ok(value) if value > 0 => Ok(value.unsigned_abs()),
            _ => Err(HelperError::usage(format!(
                "{name} requires a positive integer, got '{text}'"
            ))),
        }
    }

    /// `launcher.check` refuses what this host does not have.
    fn cpus(&self, default: u64) -> Result<u32, HelperError> {
        Ok(self
            .positive("--cpus", default)?
            .try_into()
            .unwrap_or(u32::MAX))
    }

    fn state_dir(&self) -> Result<PathBuf, HelperError> {
        let path = absolute(self.required("--state-dir")?)?;
        if path == Path::new("/") {
            return Err(HelperError::usage(
                "--state-dir must not resolve to the filesystem root",
            ));
        }
        Ok(path)
    }
}

/// Exactly one argument and no options except help, which gives `None`.
fn one_path(
    command: &str,
    what: &str,
    arguments: &[OsString],
) -> Result<Option<OsString>, HelperError> {
    let mut path = None;
    for raw in arguments {
        let text = raw.to_string_lossy();
        if text == "--help" || text == "-h" {
            return Ok(None);
        }
        let problem = if text.starts_with('-') {
            format!("unknown option for {command}: {text}")
        } else if path.is_some() {
            format!("unexpected argument for {command}: {text}")
        } else if raw.is_empty() {
            format!("{command} requires a non-empty path")
        } else {
            path = Some(raw.to_owned());
            continue;
        };
        return Err(HelperError::usage(problem));
    }
    path.map(Some)
        .ok_or_else(|| HelperError::usage(format!("{command} requires one {what}")))
}

fn probe(arguments: &[OsString]) -> Result<Command, HelperError> {
    let Some(given) = PROBE.scan(arguments)? else {
        return Ok(Command::Help);
    };
    Ok(Command::Probe {
        json: given.has("--json"),
        image_dir: given.value("--image-dir").map(absolute).transpose()?,
    })
}

/// The build mode does not exist here; a wrong command line is still told apart
/// from one that a Mac would have run.
fn run(arguments: &[OsString]) -> Result<Command, HelperError> {
    let Some(given) = RUN.scan(arguments)? else {
        return Ok(Command::Help);
    };
    for option in ["--image-dir", "--repo", "--out", "--plan"] {
        given.required(option)?;
    }
    for option in ["--cpus", "--memory-mb", "--ready-timeout", "--timeout"] {
        given.positive(option, 1)?;
    }
    Ok(Command::Unavailable { what: "run" })
}

fn serve(arguments: &[OsString]) -> Result<Command, HelperError> {
    let Some(given) = SERVE.scan(arguments)? else {
        return Ok(Command::Help);
    };
    let mode = match given.text("--mode").as_deref() {
        None | Some("env") => Mode::Env,
        Some("runner") => Mode::Runner,
        Some("target") => return target(&given),
        Some(other) => {
            return Err(HelperError::usage(format!(
                "--mode must be 'env', 'runner' or 'target', got '{other}'"
            )))
        }
    };
    if given.has("--disk") {
        return Err(HelperError::usage("--disk is only for --mode target"));
    }
    if given.has("--outbound-mac") {
        return Err(HelperError::usage(
            "--outbound-mac is only for --mode target",
        ));
    }
    if let Some(disk) = storage::KINDS.iter().find(|kind| given.has(kind.option())) {
        return Err(HelperError::usage(format!(
            "{} is only for --mode target",
            disk.option()
        )));
    }
    for option in ["--image-dir", "--state-dir", "--name"] {
        given.required(option)?;
    }
    let repo = given.value("--repo");
    let no_repo = given.has("--no-repo");
    let repo_read_only = given.has("--repo-ro");
    let problem = match (repo.is_some(), no_repo) {
        (true, true) => Some("--repo and --no-repo are mutually exclusive"),
        (false, true) if repo_read_only => Some("--repo-ro and --no-repo are mutually exclusive"),
        (false, false) if repo_read_only => Some("--repo-ro requires --repo"),
        (false, false) => Some("missing required option --repo (or pass --no-repo)"),
        _ => None,
    };
    if let Some(problem) = problem {
        return Err(HelperError::usage(problem));
    }

    let name = given.required("--name")?;
    let name = name
        .to_str()
        .filter(|name| !name.contains('/'))
        .ok_or_else(|| {
            HelperError::usage(format!(
                "--name must be a non-empty environment name without '/': '{}'",
                name.to_string_lossy()
            ))
        })?;
    let state_dir = given.state_dir()?;
    let mac = match given.text("--mac") {
        Some(text) => Some(mac_address(&text).ok_or_else(|| {
            HelperError::usage(format!(
                "--mac '{text}' is not a valid MAC address (expected xx:xx:xx:xx:xx:xx)"
            ))
        })?),
        None => None,
    };
    // A card of its own is fine without a descriptor, but not the other way
    // round: the runtime's network knows its guest by the address.
    let net_fd = match given.text("--net-fd") {
        Some(_) if mac.is_none() => {
            return Err(HelperError::usage("--net-fd and --mac go together"))
        }
        Some(text) => Some(datagram_socket(&text)?),
        None => None,
    };
    let egress_off = match given.text("--egress").as_deref() {
        None | Some("on") => false,
        Some("off") => true,
        Some(other) => {
            return Err(HelperError::usage(format!(
                "--egress must be 'on' or 'off', got '{other}'"
            )))
        }
    };
    let display = display(&given)?;
    if display.is_some() && mode == Mode::Runner {
        return Err(HelperError::usage(
            "--display is not available with --mode runner",
        ));
    }
    let window_program = window_program(&given)?;
    if window_program.is_some() && display.is_none() {
        return Err(HelperError::usage("--window-program needs --display"));
    }
    let extra_disks = given
        .all("--extra-disk")
        .map(extra_disk)
        .collect::<Result<Vec<_>, _>>()?;
    let seconds = |name, default| given.positive(name, default).map(Duration::from_secs);
    let options = ServeOptions {
        image_dir: absolute(given.required("--image-dir")?)?,
        state_dir,
        name: name.to_owned(),
        repo: repo.map(absolute).transpose()?,
        repo_read_only,
        cpus: given.cpus(4)?,
        memory_mb: given.positive("--memory-mb", 4096)?,
        ready_timeout: seconds("--ready-timeout", 180)?,
        shutdown_timeout: seconds("--shutdown-timeout", 10)?,
        mac,
        mode,
        egress_off,
        display,
        window_program,
        extra_disks,
        net_fd,
        control_stdin: given.has("--control-stdin"),
        json: given.has("--json"),
    };
    if let Some(what) = missing(&given) {
        return Ok(Command::Unavailable { what });
    }
    Ok(Command::Serve(Box::new(options)))
}

/// What the macOS helper can do for either kind of machine and this one cannot.
fn missing(given: &Given) -> Option<&'static str> {
    ["--sound", "--restore"]
        .into_iter()
        .find(|option| given.has(option))
}

/// `serve --mode target`, with the macOS helper's rules and words.
fn target(given: &Given) -> Result<Command, HelperError> {
    const REFUSED: [(&str, &str); 9] = [
        (
            "--image-dir",
            "a target boots its own disk, not an image directory",
        ),
        ("--repo", "a target shares no directory"),
        ("--repo-ro", "a target shares no directory"),
        ("--no-repo", "a target shares no directory anyway"),
        (
            "--egress",
            "a target's network card lets SSH in and nothing out",
        ),
        (
            "--extra-disk",
            "a target's disks beside --disk are --data-disk",
        ),
        ("--ready-timeout", "a target is not waited for"),
        ("--shutdown-timeout", "stopping a target cuts its power"),
        ("--json", "a target answers on the control channel only"),
    ];
    if let Some((option, why)) = REFUSED.iter().find(|(option, _)| given.has(option)) {
        return Err(HelperError::usage(format!(
            "{option} is not available with --mode target: {why}"
        )));
    }
    for option in ["--state-dir", "--name", "--disk"] {
        if !given.has(option) {
            return Err(HelperError::usage(format!(
                "missing required option {option} for --mode target"
            )));
        }
    }
    if !given.has("--control-stdin") {
        return Err(HelperError::usage("--mode target needs --control-stdin"));
    }
    let name = given.text("--name").unwrap_or_default();
    if name.contains('/') {
        return Err(HelperError::usage(format!(
            "--name must be a non-empty name without '/': '{name}'"
        )));
    }
    let state_dir = given.state_dir()?;
    let display = display(given)?.unwrap_or((1280, 800));
    let network = match (given.text("--net-fd"), given.text("--mac")) {
        (None, None) => None,
        (Some(fd), Some(mac)) => {
            descriptor(&fd)?;
            Some((card_address("--mac", &mac)?, datagram_socket(&fd)?))
        }
        _ => return Err(HelperError::usage("--net-fd and --mac go together")),
    };
    let outbound = given
        .text("--outbound-mac")
        .map(|mac| card_address("--outbound-mac", &mac))
        .transpose()?;
    let options = TargetOptions {
        storage: further_disks(given)?,
        state_dir,
        name,
        disk: absolute(given.required("--disk")?)?,
        cpus: given.cpus(2)?,
        memory_mb: given.positive("--memory-mb", 2048)?,
        display,
        window_program: window_program(given)?,
        network: network.map(|(mac, fd)| (fd, mac)),
        outbound,
    };
    Ok(match missing(given) {
        Some(what) => Command::Unavailable { what },
        None => Command::Target(Box::new(options)),
    })
}

fn further_disks(given: &Given) -> Result<Vec<storage::Disk>, HelperError> {
    let mut disks = Vec::new();
    for (name, value) in &given.0 {
        let kind = storage::KINDS
            .into_iter()
            .find(|kind| kind.option() == *name);
        if let (Some(kind), Some(value)) = (kind, value) {
            let path = absolute(value)?;
            disks.push(storage::Disk { kind, path });
        }
    }
    storage::in_order(disks)
}

fn card_address(option: &str, text: &str) -> Result<MacAddress, HelperError> {
    mac_address(text).ok_or_else(|| {
        HelperError::usage(format!(
            "{option} must be six two-digit hexadecimal groups, got '{text}'"
        ))
    })
}

/// The program that draws the machine's window. Whether it is there and can be
/// started is seen when a window is asked for: the machine runs without it.
fn window_program(given: &Given) -> Result<Option<PathBuf>, HelperError> {
    let program = given.value("--window-program").map(PathBuf::from);
    match program {
        Some(path) if !path.is_absolute() => Err(HelperError::usage(format!(
            "--window-program must be an absolute path, got '{}'",
            path.display()
        ))),
        program => Ok(program),
    }
}

/// The display that was asked for, in a size the macOS helper accepts.
fn display(given: &Given) -> Result<Option<(u32, u32)>, HelperError> {
    let Some(text) = given.text("--display") else {
        return Ok(None);
    };
    let side = |text: &str, smallest: u32, largest: u32| {
        text.parse::<u32>().ok().filter(|size| {
            // Only the plain spelling: no sign, no leading zero.
            size.to_string() == text && (smallest..=largest).contains(size) && size % 2 == 0
        })
    };
    let size = text
        .split_once('x')
        .and_then(|(width, height)| Some((side(width, 640, 1920)?, side(height, 480, 1080)?)));
    if size.is_some() {
        return Ok(size);
    }
    Err(HelperError::usage(format!(
        "--display must be <width>x<height> with an even width from 640 to 1920 \
         and an even height from 480 to 1080, got '{text}'"
    )))
}

/// Six colon-separated two-digit hexadecimal groups.
fn mac_address(text: &str) -> Option<MacAddress> {
    let mut address = [0; 6];
    let mut groups = text.split(':');
    for byte in &mut address {
        let group = groups.next()?;
        if group.len() != 2 || !group.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            return None;
        }
        *byte = u8::from_str_radix(group, 16).ok()?;
    }
    groups.next().is_none().then_some(MacAddress(address))
}

/// 0, 1 and 2 are taken: stdin and stdout are the control channel.
fn descriptor(text: &str) -> Result<RawFd, HelperError> {
    text.parse()
        .ok()
        .filter(|fd| *fd > libc::STDERR_FILENO)
        .ok_or_else(|| {
            HelperError::usage(format!(
                "--net-fd must be a descriptor number above 2, got '{text}'"
            ))
        })
}

fn datagram_socket(text: &str) -> Result<RawFd, HelperError> {
    let fd = descriptor(text)?;
    let mut kind: libc::c_int = 0;
    let mut length = std::mem::size_of_val(&kind) as libc::socklen_t;
    // SAFETY: the pointers are to live values and the length is that of `kind`;
    // a number that is no open descriptor only makes the call fail.
    let answer = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&raw mut kind).cast(),
            &mut length,
        )
    };
    if answer != 0 || kind != libc::SOCK_DGRAM {
        return Err(HelperError::usage(format!(
            "--net-fd {fd} is not a datagram socket"
        )));
    }
    Ok(fd)
}

/// Only an exact `:ro` at the end is a mark; every other colon belongs to the
/// path.
fn extra_disk(value: &OsStr) -> Result<ExtraDisk, HelperError> {
    let marked = value.as_bytes().strip_suffix(b":ro");
    let path = marked.unwrap_or(value.as_bytes());
    if path.is_empty() {
        return Err(HelperError::usage(
            "--extra-disk requires a path before ':ro'",
        ));
    }
    Ok(ExtraDisk {
        path: absolute(OsStr::from_bytes(path))?,
        read_only: marked.is_some(),
    })
}

/// Expand `~`, take out `.` and `..`, and make the path absolute, all without
/// following links: the path the caller named is what is checked and reported.
fn absolute(value: &OsStr) -> Result<PathBuf, HelperError> {
    let expanded = expand_tilde(value, home_of);
    let whole = if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()
            .map_err(|error| {
                HelperError::paths(format!(
                    "cannot tell the current directory for {}: {error}",
                    value.to_string_lossy()
                ))
            })?
            .join(expanded)
    };
    Ok(tidy(&whole))
}

fn tidy(path: &Path) -> PathBuf {
    let mut tidy = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::Normal(name) => tidy.push(name),
            Component::ParentDir => {
                tidy.pop();
            }
            Component::Prefix(_) | Component::RootDir | Component::CurDir => {}
        }
    }
    tidy
}

/// `~` and `~user`, when that home is known; otherwise the text as it is.
fn expand_tilde(value: &OsStr, home: impl Fn(&OsStr) -> Option<PathBuf>) -> PathBuf {
    let Some(rest) = value.as_bytes().strip_prefix(b"~") else {
        return value.into();
    };
    let end = rest.iter().position(|byte| *byte == b'/');
    let (user, below) = rest.split_at(end.unwrap_or(rest.len()));
    match home(OsStr::from_bytes(user)) {
        Some(home) => {
            let mut whole = home.into_os_string().into_vec();
            whole.extend_from_slice(below);
            OsString::from_vec(whole).into()
        }
        None => value.into(),
    }
}

/// The home directory of a user; of the caller when the name is empty.
fn home_of(user: &OsStr) -> Option<PathBuf> {
    if user.is_empty() {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if home.as_ref().is_some_and(|home| home.is_absolute()) {
            return home;
        }
    }
    let name = CString::new(user.as_bytes()).ok()?;
    let mut buffer = vec![0; 16 * 1024];
    let mut found = std::ptr::null_mut();
    // SAFETY: `entry` and `found` outlive the calls, `buffer` is as long as they
    // are told, and what `entry` points to is copied before `buffer` goes.
    unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        let answer = if user.is_empty() {
            libc::getpwuid_r(
                libc::getuid(),
                &mut entry,
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut found,
            )
        } else {
            libc::getpwnam_r(
                name.as_ptr(),
                &mut entry,
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut found,
            )
        };
        if answer != 0 || found.is_null() || entry.pw_dir.is_null() {
            return None;
        }
        let home = OsStr::from_bytes(CStr::from_ptr(entry.pw_dir).to_bytes());
        Some(PathBuf::from(home)).filter(|home| home.is_absolute())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixDatagram;

    fn arguments(line: &str) -> Vec<OsString> {
        line.split_whitespace().map(OsString::from).collect()
    }

    fn parsed(line: &str) -> Command {
        parse_command(&arguments(line)).unwrap_or_else(|error| panic!("{line}: {error}"))
    }

    fn served(line: &str) -> ServeOptions {
        match parsed(&format!(
            "serve --image-dir /i --state-dir /s --name dev {line}"
        )) {
            Command::Serve(options) => *options,
            other => panic!("{line}: {other:?}"),
        }
    }

    fn refused(line: &str) -> String {
        let error = parse_command(&arguments(line)).expect_err(line);
        assert_eq!(error.code, 2, "{line}: {error}");
        error.message
    }

    /// A `serve` command line that is fine but for `line`.
    fn refused_serve(line: &str) -> String {
        refused(&format!(
            "serve --image-dir /i --state-dir /s --name dev {line}"
        ))
    }

    fn unavailable(line: &str) -> &'static str {
        match parsed(line) {
            Command::Unavailable { what } => what,
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn the_defaults_are_the_macos_helpers() {
        let options = served("--repo /r");
        assert_eq!(options.image_dir, Path::new("/i"));
        assert_eq!(options.state_dir, Path::new("/s"));
        assert_eq!(options.name, "dev");
        assert_eq!(options.repo.as_deref(), Some(Path::new("/r")));
        assert!(!options.repo_read_only);
        assert_eq!((options.cpus, options.memory_mb), (4, 4096));
        assert_eq!(options.ready_timeout, Duration::from_secs(180));
        assert_eq!(options.shutdown_timeout, Duration::from_secs(10));
        assert_eq!(options.mac, None);
        assert_eq!(options.mode, Mode::Env);
        assert!(!options.egress_off);
        assert_eq!(options.extra_disks, []);
        assert_eq!(options.net_fd, None);
        assert!(!options.control_stdin);
        assert!(!options.json);
    }

    #[test]
    fn the_runtimes_command_line_is_understood() {
        let options = served(
            "--cpus 2 --memory-mb 2048 --mac 02:00:00:00:00:0A --control-stdin \
             --shutdown-timeout 15 --no-repo --mode runner --extra-disk /d.img:ro --egress off",
        );
        assert_eq!((options.cpus, options.memory_mb), (2, 2048));
        assert_eq!(options.mac, Some(MacAddress([2, 0, 0, 0, 0, 10])));
        assert!(options.control_stdin);
        assert_eq!(options.shutdown_timeout, Duration::from_secs(15));
        assert_eq!(options.repo, None);
        assert_eq!(options.mode, Mode::Runner);
        assert!(options.egress_off);
        assert_eq!(
            options.extra_disks,
            [ExtraDisk {
                path: "/d.img".into(),
                read_only: true
            }]
        );
    }

    #[test]
    fn a_value_can_follow_an_equals_sign_and_the_last_one_counts() {
        let options = served("--repo=/one=1 --cpus=1 --cpus 3 --ready-timeout=+7 --json");
        assert_eq!(options.repo.as_deref(), Some(Path::new("/one=1")));
        assert_eq!(options.cpus, 3);
        assert_eq!(options.ready_timeout, Duration::from_secs(7));
        assert!(options.json);
        // A value may look like an option.
        assert_eq!(
            served("--no-repo --mac 02:00:00:00:00:01 --name --x").name,
            "--x"
        );
    }

    #[test]
    fn help_is_given_wherever_it_is_asked_for() {
        for line in [
            "--help",
            "-h",
            "--help whatever",
            "probe --help",
            "serve --help",
            "serve --name dev -h",
            "run --help",
            "recognize --help",
            "connect -h",
        ] {
            assert!(matches!(parsed(line), Command::Help), "{line}");
        }
        assert_eq!(refused("serve --help=1"), "--help does not take a value");
        assert_eq!(refused("serve --x --help"), "unknown option for serve: --x");
    }

    #[test]
    fn the_usage_text_names_what_the_macos_checks_look_for() {
        for word in [
            "sysemble.mode=env",
            "sysemble.norepo=1",
            "sysemble.repo=ro",
            "sysemble.egress=off",
            "sysemble.runner=1",
        ]
        .iter()
        .chain(SERVE.flags)
        .chain(SERVE.valued.iter().filter(|option| **option != "--disk"))
        {
            assert!(USAGE.contains(word), "{word}");
        }
    }

    #[test]
    fn a_wrong_command_line_is_answered_with_the_usage_text() {
        let error = parse(&arguments("frobnicate")).expect_err("must fail");
        assert_eq!(error.code, 2);
        assert!(error
            .message
            .starts_with("unknown command: frobnicate\n\nsysemble-vm - Linux VM helper"));
        assert_eq!(refused(""), "missing command");
    }

    #[test]
    fn unknown_words_and_missing_values_are_named() {
        assert_eq!(
            refused("probe --bogus"),
            "unexpected argument for probe: --bogus"
        );
        assert_eq!(
            refused("serve --bogus"),
            "unknown option for serve: --bogus"
        );
        assert_eq!(refused("serve x"), "unexpected argument for serve: x");
        assert_eq!(refused("serve --name"), "--name requires a value");
        assert_eq!(
            refused("serve --name="),
            "--name requires a non-empty value"
        );
        assert_eq!(
            refused("probe --image-dir="),
            "--image-dir requires a non-empty value"
        );
        for flag in ["--control-stdin", "--no-repo", "--repo-ro", "--json"] {
            assert_eq!(
                refused(&format!("serve {flag}=1")),
                format!("{flag} does not take a value")
            );
        }
        for option in ["--image-dir", "--state-dir", "--name"] {
            let line = "serve --image-dir=/i --state-dir=/s --name=dev --repo=/r";
            let kept: Vec<&str> = line
                .split(' ')
                .filter(|word| !word.starts_with(option))
                .collect();
            assert_eq!(
                refused(&kept.join(" ")),
                format!("missing required option {option}")
            );
        }
    }

    #[test]
    fn the_repository_options_exclude_each_other() {
        assert_eq!(
            refused_serve(""),
            "missing required option --repo (or pass --no-repo)"
        );
        assert_eq!(
            refused_serve("--repo /r --no-repo"),
            "--repo and --no-repo are mutually exclusive"
        );
        assert_eq!(
            refused_serve("--repo /r --no-repo --repo-ro"),
            "--repo and --no-repo are mutually exclusive"
        );
        assert_eq!(
            refused_serve("--no-repo --repo-ro"),
            "--repo-ro and --no-repo are mutually exclusive"
        );
        assert_eq!(refused_serve("--repo-ro"), "--repo-ro requires --repo");
        assert!(served("--repo /r --repo-ro").repo_read_only);
    }

    #[test]
    fn values_out_of_form_are_refused() {
        for (line, message) in [
            ("--cpus 0", "--cpus requires a positive integer, got '0'"),
            ("--cpus -1", "--cpus requires a positive integer, got '-1'"),
            (
                "--memory-mb 2G",
                "--memory-mb requires a positive integer, got '2G'",
            ),
            (
                "--ready-timeout 1.5",
                "--ready-timeout requires a positive integer, got '1.5'",
            ),
            (
                "--shutdown-timeout abc",
                "--shutdown-timeout requires a positive integer, got 'abc'",
            ),
            (
                "--memory-mb 9223372036854775808",
                "--memory-mb requires a positive integer, got '9223372036854775808'",
            ),
            (
                "--mode bogus",
                "--mode must be 'env', 'runner' or 'target', got 'bogus'",
            ),
            (
                "--egress bogus",
                "--egress must be 'on' or 'off', got 'bogus'",
            ),
            (
                "--mac 02:11:22:33:44",
                "--mac '02:11:22:33:44' is not a valid MAC address (expected xx:xx:xx:xx:xx:xx)",
            ),
            (
                "--name a/b",
                "--name must be a non-empty environment name without '/': 'a/b'",
            ),
            (
                "--state-dir /x/..",
                "--state-dir must not resolve to the filesystem root",
            ),
            (
                "--extra-disk=:ro",
                "--extra-disk requires a path before ':ro'",
            ),
            ("--disk /d", "--disk is only for --mode target"),
            (
                "--outbound-mac 02:00:00:00:00:01",
                "--outbound-mac is only for --mode target",
            ),
        ] {
            assert_eq!(refused_serve(&format!("--repo /r {line}")), message);
        }
        for mac in [
            "",
            "0:0:0:0:0:0",
            "02:11:22:33:44:5g",
            "02:11:22:33:44:55:66",
            "+2:11:22:33:44:55",
        ] {
            assert_eq!(mac_address(mac), None, "{mac}");
        }
        assert_eq!(served("--no-repo --cpus 5000000000").cpus, u32::MAX);
    }

    #[test]
    fn extra_disks_keep_their_order_and_their_colons() {
        let disks =
            served("--no-repo --extra-disk /a:b --extra-disk=/c.img:ro --extra-disk /d:ro:ro")
                .extra_disks;
        let found: Vec<_> = disks
            .iter()
            .map(|disk| (disk.path.to_str().expect("text"), disk.read_only))
            .collect();
        assert_eq!(found, [("/a:b", false), ("/c.img", true), ("/d:ro", true)]);
    }

    #[test]
    fn an_inherited_network_needs_a_datagram_socket_and_an_address() {
        let (socket, _other) = UnixDatagram::pair().expect("a pair");
        let fd = socket.as_raw_fd();
        assert!(fd > 2);
        for mode in ["env", "runner"] {
            let options = served(&format!(
                "--no-repo --mode {mode} --net-fd {fd} --mac 02:33:00:00:00:02"
            ));
            assert_eq!(options.net_fd, Some(fd));
            assert_eq!(options.mac, Some(MacAddress([2, 0x33, 0, 0, 0, 2])));
        }
        assert_eq!(
            refused_serve(&format!("--no-repo --net-fd {fd}")),
            "--net-fd and --mac go together"
        );
        for text in ["2", "0", "-1", "three", "99999999999"] {
            assert_eq!(
                refused_serve(&format!(
                    "--no-repo --mac 02:33:00:00:00:02 --net-fd {text}"
                )),
                format!("--net-fd must be a descriptor number above 2, got '{text}'")
            );
        }
        let (stream, _other) = crate::sys::stream_pair().expect("a pair");
        let file = std::fs::File::open("/dev/null").expect("a file");
        for fd in [stream.as_raw_fd(), file.as_raw_fd(), 1_000_000] {
            assert_eq!(
                refused_serve(&format!("--no-repo --mac 02:33:00:00:00:02 --net-fd {fd}")),
                format!("--net-fd {fd} is not a datagram socket")
            );
        }
    }

    #[test]
    fn what_linux_does_not_have_is_unavailable_once_the_line_is_well_formed() {
        assert_eq!(unavailable("recognize a.png"), "recognize");
        assert_eq!(
            unavailable("run --image-dir /i --repo /r --out /o --plan /p --rosetta"),
            "run"
        );
        let serve = "serve --image-dir /i --state-dir /s --name dev --repo /r";
        for option in ["--sound", "--restore"] {
            let value = match option {
                "--sound" => "",
                "--restore" => "/m",
                _ => "02:00:00:00:00:02",
            };
            let line = format!("{TARGET} {option} {value}");
            assert_eq!(unavailable(&line), option);
        }
        assert_eq!(unavailable(&format!("{serve} --sound")), "--sound");

        assert_eq!(refused("recognize"), "recognize requires one PNG file");
        assert_eq!(
            refused("recognize a b"),
            "unexpected argument for recognize: b"
        );
        assert_eq!(refused("recognize -x"), "unknown option for recognize: -x");
        assert_eq!(refused("run"), "missing required option --image-dir");
        assert_eq!(refused("run --cpus"), "--cpus requires a value");
        for size in [
            "1281x800",
            "638x480",
            "1280x1082",
            "1280",
            "1280x",
            "01280x800",
            "1280x800x2",
        ] {
            assert!(
                refused(&format!("{serve} --display {size}")).starts_with("--display must be"),
                "{size}"
            );
        }
        assert_eq!(
            refused(&format!("{serve} --display 1280x800 --mode runner")),
            "--display is not available with --mode runner"
        );
    }

    #[test]
    fn a_workspace_can_have_a_screen() {
        let serve = "serve --image-dir /i --state-dir /s --name dev --repo /r";
        for (line, expected) in [
            ("", None),
            ("--display 1280x800", Some((1280, 800))),
            ("--display 640x480", Some((640, 480))),
        ] {
            match parsed(&format!("{serve} {line}")) {
                Command::Serve(options) => assert_eq!(options.display, expected),
                other => panic!("{line}: {other:?}"),
            }
        }
    }

    const TARGET: &str = "serve --mode target --state-dir /s --name t --disk /d --control-stdin";

    fn targeted(line: &str) -> TargetOptions {
        match parsed(&format!("{TARGET} {line}")) {
            Command::Target(options) => *options,
            other => panic!("{line}: {other:?}"),
        }
    }

    #[test]
    fn a_target_has_the_macos_helpers_defaults() {
        let options = targeted("");
        assert_eq!(options.state_dir, Path::new("/s"));
        assert_eq!(options.disk, Path::new("/d"));
        assert_eq!((options.cpus, options.memory_mb), (2, 2048));
        assert_eq!(options.display, (1280, 800));
        assert!(options.network.is_none());

        let (one, _other) = UnixDatagram::pair().expect("a pair");
        let options = targeted(&format!(
            "--cpus 1 --memory-mb 512 --display 800x600 --net-fd {} --mac 02:00:00:00:00:0A",
            one.as_raw_fd()
        ));
        assert_eq!((options.cpus, options.memory_mb), (1, 512));
        assert_eq!(options.display, (800, 600));
        let (fd, mac) = options.network.expect("a card");
        assert_eq!(fd, one.as_raw_fd());
        assert_eq!(mac.to_string(), "02:00:00:00:00:0a");
        assert_eq!(
            refused(&format!("{TARGET} --outbound-mac x")),
            "--outbound-mac must be six two-digit hexadecimal groups, got 'x'"
        );
    }

    #[test]
    fn a_target_can_have_more_disks_in_an_order_of_their_own() {
        let options = targeted("--disc /i.iso --data-disk /a --usb-disk-ro /u --data-disk=b/../c");
        let said: Vec<String> = options
            .storage
            .iter()
            .map(|disk| format!("{} {}", disk.kind.option(), disk.path.display()))
            .collect();
        let here = std::env::current_dir().expect("a directory").join("c");
        assert_eq!(
            said,
            [
                "--data-disk /a".to_owned(),
                format!("--data-disk {}", here.display()),
                "--disc /i.iso".to_owned(),
                "--usb-disk-ro /u".to_owned(),
            ]
        );
        assert!(targeted("").storage.is_empty());
        assert_eq!(
            refused(&format!("{TARGET} --disc /a --disc /b")),
            "--disc may be given only once: there is one installation disc"
        );
        for option in ["--data-disk", "--disc", "--usb-disk", "--usb-disk-ro"] {
            assert_eq!(
                refused(&format!("{TARGET} {option}")),
                format!("{option} requires a value")
            );
            assert_eq!(
                refused(&format!(
                    "serve --image-dir /i --state-dir /s --name dev --no-repo {option} /a"
                )),
                format!("{option} is only for --mode target")
            );
        }
    }

    #[test]
    fn a_malformed_target_is_a_usage_error() {
        let target = |line: &str| refused(&format!("serve --mode target {line}"));
        assert_eq!(
            target("--repo /r"),
            "--repo is not available with --mode target: a target shares no directory"
        );
        assert_eq!(
            target("--state-dir /s --name t"),
            "missing required option --disk for --mode target"
        );
        assert_eq!(
            target("--state-dir /s --name t --disk /d"),
            "--mode target needs --control-stdin"
        );
        let whole = "--state-dir /s --name t --disk /d --control-stdin";
        assert_eq!(
            target(&format!("{whole} --mac 02:00:00:00:00:01")),
            "--net-fd and --mac go together"
        );
        assert_eq!(
            target(&format!("{whole} --net-fd 3 --mac x")),
            "--mac must be six two-digit hexadecimal groups, got 'x'"
        );
    }

    #[test]
    fn connect_takes_one_socket() {
        match parsed("connect /run/user/1000/sysemble/x/../ab.ssh") {
            Command::Connect { socket } => {
                assert_eq!(socket, Path::new("/run/user/1000/sysemble/ab.ssh"))
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(refused("connect"), "connect requires one socket");
        assert_eq!(refused("connect a b"), "unexpected argument for connect: b");
        assert_eq!(refused("connect --x"), "unknown option for connect: --x");
    }

    #[test]
    fn paths_become_absolute_without_following_links() {
        let here = std::env::current_dir().expect("a directory");
        for (given, expected) in [
            ("/a//b/./c/", PathBuf::from("/a/b/c")),
            ("/a/../../b", "/b".into()),
            ("/", "/".into()),
            ("x/../y", here.join("y")),
            (".", here.clone()),
            ("~no-such-user-here/x", here.join("~no-such-user-here/x")),
            ("a~b", here.join("a~b")),
            ("/项目/a b", "/项目/a b".into()),
        ] {
            assert_eq!(
                absolute(OsStr::new(given)).expect(given),
                expected,
                "{given}"
            );
        }
    }

    #[test]
    fn a_tilde_is_a_home_directory() {
        let home = |user: &OsStr| match user.to_str() {
            Some("") => Some(PathBuf::from("/home/me")),
            Some("root") => Some(PathBuf::from("/root")),
            _ => None,
        };
        for (given, expected) in [
            ("~", "/home/me"),
            ("~/x/y", "/home/me/x/y"),
            ("~root/x", "/root/x"),
            ("~other/x", "~other/x"),
            ("/~/x", "/~/x"),
        ] {
            assert_eq!(expand_tilde(OsStr::new(given), home), Path::new(expected));
        }
        assert_eq!(
            home_of(OsStr::new("root")).as_deref(),
            Some(Path::new("/root"))
        );
        assert!(home_of(OsStr::new("")).is_some());
    }

    #[test]
    fn names_that_are_not_text_stay_as_they_are() {
        let name = OsStr::from_bytes(b"/\xff\xfe/repo");
        let mut line = arguments("serve --image-dir /i --state-dir /s --name dev --repo");
        line.push(name.to_owned());
        let mut disk = OsString::from("--extra-disk=");
        disk.push(name);
        disk.push(":ro");
        line.push(disk);
        match parse_command(&line).expect("a command") {
            Command::Serve(options) => {
                assert_eq!(options.repo.as_deref(), Some(Path::new(name)));
                assert_eq!(options.extra_disks[0].path, Path::new(name));
                assert!(options.extra_disks[0].read_only);
            }
            other => panic!("{other:?}"),
        }
        line.extend(["--name".into(), OsString::from_vec(b"\xff".to_vec())]);
        assert_eq!(parse_command(&line).expect_err("must fail").code, 2);
    }

    #[test]
    fn probe_takes_json_and_a_directory() {
        match parsed("probe --json --image-dir /i/") {
            Command::Probe { json, image_dir } => {
                assert!(json);
                assert_eq!(image_dir.as_deref(), Some(Path::new("/i")));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            parsed("probe"),
            Command::Probe {
                json: false,
                image_dir: None
            }
        ));
    }
}
