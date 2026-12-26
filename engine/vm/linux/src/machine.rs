//! What `serve` needs from a virtual machine, and nothing about how it is run.
//! `qemu` implements it; tests of `serve` use a pretend one.

use std::os::fd::{OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::HelperError;
use crate::options::ServeOptions;
use crate::screen::Picture;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MachineState {
    Running,
    Paused,
    /// The guest powered off, or the machine was stopped.
    Stopped,
    /// The machine ended in a way nobody asked for; the text says how.
    Failed(String),
}

/// Everything `serve` has settled before the machine is started.
#[derive(Debug)]
pub struct LaunchPlan<'a> {
    pub options: &'a ServeOptions,
    /// The machine's own disk, already in place (`disk::prepare`).
    pub disk: PathBuf,
    /// The complete kernel command line, the test-only addition included.
    pub kernel_command_line: String,
    /// Test only: a file or FIFO to use as the console's input.
    pub serial_input: Option<PathBuf>,
}

pub trait Launcher {
    /// Refuse what this host cannot do, before anything is touched: no KVM, a
    /// missing program (named), resources out of range. Exit 3 for what is
    /// missing, 2 for a value out of range.
    fn check(&self, options: &ServeOptions) -> Result<(), HelperError>;

    /// Start every process and wait until the guest's processors run. On an
    /// error nothing is left behind: no process, no socket file.
    fn launch(&self, plan: &LaunchPlan<'_>) -> Result<Box<dyn Machine>, HelperError>;
}

pub trait Machine {
    /// The state as of now. Never blocks; called on every turn of the loop.
    fn poll(&mut self) -> MachineState;

    /// A descriptor that becomes readable when `poll` has news, if there is one.
    fn event_fd(&self) -> Option<RawFd>;

    /// Pause; returns once the processors have really stopped. Pausing a paused
    /// machine succeeds.
    fn pause(&mut self, timeout: Duration) -> Result<(), String>;

    /// The counterpart of `pause`, with the same rules.
    fn resume(&mut self, timeout: Duration) -> Result<(), String>;

    /// Press the power button. The guest's answer shows up in `poll`.
    fn request_power_off(&mut self) -> Result<(), String>;

    /// End the machine now, and with it every process that belongs to it, and
    /// remove its socket files. Also the last step after a normal power-off.
    /// Must work whatever state the machine is in, and more than once.
    fn stop(&mut self, timeout: Duration) -> Result<(), String>;

    /// What is on the screen; `None` as long as the guest shows nothing. Asked
    /// only of a machine that was started with one, and that has not ended.
    fn picture(&mut self) -> Result<Option<Picture>, String>;

    /// Whoever holds the other end of `socket` sees the screen and has the
    /// keyboard and the pointer, until that end is closed. Asked only of a
    /// machine that was started for a window.
    fn watch(&mut self, socket: OwnedFd) -> Result<(), String>;

    /// Where `sysemble-vm connect` reaches the guest's port 22. `None` when the
    /// runtime brought its own network (`--net-fd`).
    fn ssh_socket(&self) -> Option<&Path>;

    /// What the user should know about how it runs.
    fn warnings(&self) -> Vec<String>;
}
