//! The QEMU process: its command line, its start, and [`Machine`] on top of it.

use crate::error::HelperError;
use crate::machine::{LaunchPlan, Launcher, Machine};
use crate::options::ServeOptions;
use crate::sys::Programs;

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
    fn check(&self, _options: &ServeOptions) -> Result<(), HelperError> {
        Err(HelperError::environment("starting QEMU is not written yet"))
    }

    fn launch(&self, _plan: &LaunchPlan<'_>) -> Result<Box<dyn Machine>, HelperError> {
        Err(HelperError::environment("starting QEMU is not written yet"))
    }
}
