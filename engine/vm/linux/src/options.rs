//! What the arguments say, after `cli` has checked them, and the kernel
//! command line that follows from it.

use std::os::fd::RawFd;
use std::path::PathBuf;
use std::time::Duration;

use crate::screen::Size;
use crate::target::TargetOptions;

#[derive(Debug)]
pub enum Command {
    Help,
    Probe {
        json: bool,
        image_dir: Option<PathBuf>,
    },
    /// `connect <socket>`: join stdin and stdout to the SSH socket.
    Connect {
        socket: PathBuf,
    },
    Serve(Box<ServeOptions>),
    /// `serve --mode target`: a machine under test, with a screen.
    Target(Box<TargetOptions>),
    /// A macOS subcommand or mode that has no Linux counterpart (yet).
    Unavailable {
        what: &'static str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Env,
    Runner,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Env => "env",
            Mode::Runner => "runner",
        }
    }
}

/// One `--extra-disk <path>[:ro]`, in the order given: `/dev/vdb`, `/dev/vdc`…
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraDisk {
    pub path: PathBuf,
    pub read_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MacAddress(pub [u8; 6]);

impl std::fmt::Display for MacAddress {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [a, b, c, d, e, f] = self.0;
        write!(formatter, "{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}")
    }
}

/// `serve` in env or runner mode. Paths are absolute.
#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub image_dir: PathBuf,
    pub state_dir: PathBuf,
    pub name: String,
    /// `None` with `--no-repo`.
    pub repo: Option<PathBuf>,
    pub repo_read_only: bool,
    pub cpus: u32,
    pub memory_mb: u64,
    pub ready_timeout: Duration,
    pub shutdown_timeout: Duration,
    /// Random when not given.
    pub mac: Option<MacAddress>,
    pub mode: Mode,
    pub egress_off: bool,
    /// A screen of this size, a keyboard and a pointer; never in a runner.
    pub display: Option<Size>,
    /// What draws the window of that screen; never without one.
    pub window_program: Option<PathBuf>,
    pub extra_disks: Vec<ExtraDisk>,
    /// The runtime's end of a datagram socket pair, inherited (`--net-fd`,
    /// always with `--mac`). Then the helper makes no network of its own and
    /// offers no SSH socket: the runtime holds the other end.
    pub net_fd: Option<RawFd>,
    pub control_stdin: bool,
    pub json: bool,
}

impl ServeOptions {
    /// Neither a closed runner nor `--egress off` may reach anything.
    pub fn isolated(&self) -> bool {
        self.mode == Mode::Runner || self.egress_off
    }

    pub fn control_dir(&self) -> PathBuf {
        self.state_dir.join("control")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.state_dir.join("logs")
    }

    pub fn serial_log(&self) -> PathBuf {
        self.logs_dir().join("serial.log")
    }

    pub fn disk(&self) -> PathBuf {
        self.state_dir.join("vm-disk.img")
    }

    /// The frozen command line and its markers, in the macOS helper's order
    /// (`ServeCommandLine.swift`).
    pub fn kernel_command_line(&self) -> String {
        let mut line = String::from(
            "console=hvc0 root=/dev/vda rw rootfstype=ext4 systemd.unit=multi-user.target \
             sysemble.mode=env",
        );
        if self.repo_read_only {
            line.push_str(" sysemble.repo=ro");
        }
        if self.repo.is_none() {
            line.push_str(" sysemble.norepo=1");
        }
        if self.egress_off && self.mode != Mode::Runner {
            line.push_str(" sysemble.egress=off");
        }
        if self.mode == Mode::Runner {
            line.push_str(" sysemble.runner=1");
        }
        if self.display.is_some() {
            line.push_str(" sysemble.display=1");
        }
        line
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A plain workspace; tests change what they are about.
    pub(crate) fn sample() -> ServeOptions {
        ServeOptions {
            image_dir: "/images/base".into(),
            state_dir: "/state/one".into(),
            name: "one".into(),
            repo: Some("/repo".into()),
            repo_read_only: false,
            cpus: 2,
            memory_mb: 2048,
            ready_timeout: Duration::from_secs(180),
            shutdown_timeout: Duration::from_secs(10),
            mac: None,
            mode: Mode::Env,
            egress_off: false,
            display: None,
            window_program: None,
            extra_disks: Vec::new(),
            net_fd: None,
            control_stdin: true,
            json: false,
        }
    }

    const BASE: &str = "console=hvc0 root=/dev/vda rw rootfstype=ext4 \
                        systemd.unit=multi-user.target sysemble.mode=env";

    #[test]
    fn the_command_line_of_a_plain_workspace_is_the_frozen_one() {
        assert_eq!(sample().kernel_command_line(), BASE);
    }

    #[test]
    fn the_markers_come_in_the_fixed_order() {
        let mut options = sample();
        options.repo_read_only = true;
        options.egress_off = true;
        assert_eq!(
            options.kernel_command_line(),
            format!("{BASE} sysemble.repo=ro sysemble.egress=off")
        );
        options.repo_read_only = false;
        options.repo = None;
        assert_eq!(
            options.kernel_command_line(),
            format!("{BASE} sysemble.norepo=1 sysemble.egress=off")
        );
    }

    #[test]
    fn a_screen_is_told_to_the_guest_last() {
        let mut options = sample();
        options.egress_off = true;
        options.display = Some((1280, 800));
        assert_eq!(
            options.kernel_command_line(),
            format!("{BASE} sysemble.egress=off sysemble.display=1")
        );
    }

    #[test]
    fn a_runner_does_not_repeat_the_egress_marker() {
        let mut options = sample();
        options.mode = Mode::Runner;
        options.egress_off = true;
        assert_eq!(
            options.kernel_command_line(),
            format!("{BASE} sysemble.runner=1")
        );
        assert!(options.isolated());
    }

    #[test]
    fn a_mac_address_prints_as_six_groups() {
        assert_eq!(
            MacAddress([2, 0x33, 0, 0, 0, 0xab]).to_string(),
            "02:33:00:00:00:ab"
        );
    }
}
