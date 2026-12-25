//! `serve`: the life of one machine, from the checks to the teardown, over the
//! [`Launcher`] and [`Machine`](crate::machine::Machine) interfaces. The order
//! of the steps, the messages and the exit codes are `Serve.swift`'s.

use crate::machine::Launcher;
use crate::options::ServeOptions;

/// Returns the exit code; every failure has been reported by then.
pub fn run(_options: &ServeOptions, _launcher: &dyn Launcher) -> i32 {
    crate::sys::write_stderr("sysemble-vm: error: serve is not written yet");
    1
}
