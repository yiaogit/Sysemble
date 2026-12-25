//! QEMU's monitor protocol over a socket the helper made itself, so there is no
//! file another process could connect to.

use std::io;
use std::os::fd::{OwnedFd, RawFd};
use std::time::Duration;

use serde_json::Value;

/// Something QEMU reported by itself: `STOP`, `RESUME`, `SHUTDOWN`…
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub name: String,
    pub data: Value,
}

#[derive(Debug)]
pub struct Qmp {}

impl Qmp {
    /// Read the greeting and leave the capabilities phase.
    pub fn open(_socket: OwnedFd, _timeout: Duration) -> io::Result<Self> {
        Err(io::Error::other("the monitor is not written yet"))
    }

    /// One command and its answer. Events that arrive in between are kept.
    pub fn execute(
        &mut self,
        _command: &str,
        _arguments: Option<Value>,
        _timeout: Duration,
    ) -> Result<Value, String> {
        Err("the monitor is not written yet".into())
    }

    /// One line of the human monitor (`info usernet`), and the text it prints.
    pub fn human(&mut self, _line: &str, _timeout: Duration) -> Result<String, String> {
        Err("the monitor is not written yet".into())
    }

    /// The oldest event that was not taken yet. Never blocks. An error means the
    /// connection is gone, which is how a QEMU that died shows.
    pub fn next_event(&mut self) -> Result<Option<Event>, String> {
        Err("the monitor is not written yet".into())
    }

    /// Wait for this event; others stay for `next_event`.
    pub fn wait_event(&mut self, _name: &str, _timeout: Duration) -> Result<Event, String> {
        Err("the monitor is not written yet".into())
    }

    /// Readable when there may be an event.
    pub fn fd(&self) -> RawFd {
        -1
    }
}
