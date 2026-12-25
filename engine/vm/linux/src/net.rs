//! The machine's network, without root (design 0037 §4).
//!
//! | which machine | network |
//! |---|---|
//! | a closed runner, `--egress off` | QEMU's own user network with `restrict=on` |
//! | a workspace that may go out | passt |
//! | `--net-fd` | the datagram socket the runtime handed over |
//!
//! With the first two, the helper listens on a Unix socket and joins every
//! connection to the guest's port 22 through a temporary port on 127.0.0.1.

use std::ffi::OsString;
use std::net::Ipv4Addr;
use std::os::fd::RawFd;
use std::path::Path;

use crate::error::HelperError;
use crate::options::ServeOptions;
use crate::qmp::Qmp;
use crate::sys::Programs;

/// The `id=` of the netdev; the network card in `qemu` refers to it.
pub const NETDEV_ID: &str = "net0";

/// The guest's side of the network, from the control directory's `net` file
/// (`address=<ipv4>/<prefix>`, `gateway=`, `dns=`), which the runtime writes
/// before the start. Without the file: the default subnet and an address in it,
/// which the guest then gets by DHCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestNet {
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub gateway: Ipv4Addr,
    pub dns: Ipv4Addr,
}

/// Refuse a machine whose network needs a program that is not installed.
pub fn check(_options: &ServeOptions, _programs: &Programs) -> Result<(), HelperError> {
    Err(HelperError::environment("the network is not written yet"))
}

#[derive(Debug)]
pub struct Network {}

impl Network {
    /// Everything that comes before QEMU: read `net`, start passt.
    pub fn prepare(_options: &ServeOptions, _programs: &Programs) -> Result<Self, HelperError> {
        Err(HelperError::environment("the network is not written yet"))
    }

    /// `-netdev …` with [`NETDEV_ID`]; asked again before every start of QEMU.
    pub fn qemu_arguments(&self) -> Vec<OsString> {
        Vec::new()
    }

    /// The descriptors QEMU must inherit for them.
    pub fn inherited(&self) -> Vec<RawFd> {
        Vec::new()
    }

    /// QEMU ended before its monitor answered; `log` is what it printed. `true`:
    /// a port was taken, another one has been chosen, start QEMU once more.
    pub fn try_again(&mut self, _log: &str) -> Result<bool, HelperError> {
        Ok(false)
    }

    /// QEMU runs: find out what is still open, then listen on the SSH socket.
    pub fn attach(&mut self, _qmp: &mut Qmp) -> Result<(), HelperError> {
        Err(HelperError::environment("the network is not written yet"))
    }

    pub fn ssh_socket(&self) -> Option<&Path> {
        None
    }

    /// Why the network no longer works, if it does not. Never blocks.
    pub fn failure(&mut self) -> Option<String> {
        None
    }

    /// End passt and the bridge and remove the socket file. More than once is fine.
    pub fn close(&mut self) {}
}
