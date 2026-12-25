//! A peer target kept with its memory (design 0028): taking the running
//! machine down to a file, and going on from it.

use std::io;
use std::time::Duration;

use serde_json::Value;

use super::devices::OutboundGrant;
use super::{by_name, now, ExitBy, Instance, PeerDriver};
use crate::supervisor::save::{keep, NotSaved};
use crate::supervisor::suspended::{Belongs, Place, SavedRecord};
use crate::supervisor::SaveSupport;
use crate::target::driver::{DriverError, StopReason, TargetDriver};

impl PeerDriver {
    /// Where the kept memory of the target is, if it is suspended.
    pub fn saved_place(&self) -> Place {
        let extras = self.load().map(|state| state.extras).unwrap_or_default();
        Place::peer(
            &self.dir,
            extras
                .into_iter()
                .filter(|disk| !disk.readonly)
                .map(|disk| disk.file),
        )
    }

    /// Whether the running machine of `instance` can be kept with its
    /// memory; `None` when it does not run. A machine that is being asked
    /// something is waited for.
    pub fn save_support(&self, instance: &Instance) -> Option<SaveSupport> {
        let machine = self.running(instance).ok()?;
        let support = machine
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .process
            .save_support();
        Some(support)
    }

    /// The parts of the target's configuration its memory depends on.
    pub fn configuration(&self, instance: &Instance) -> Option<Vec<(&'static str, String)>> {
        let state = self.state_of(instance)?;
        let mut parts = vec![
            ("instance", state.instance.clone()),
            ("boot", state.boot.to_string()),
            ("cpus", state.cpus.to_string()),
            ("memory_mb", state.memory_mb.to_string()),
            (
                "display",
                format!("{}x{}", super::PEER_DISPLAY.0, super::PEER_DISPLAY.1),
            ),
            (
                "network",
                state
                    .network_port
                    .map_or("none".to_string(), |port| port.to_string()),
            ),
            ("outbound", state.outbound.to_string()),
            ("sound", state.sound.to_string()),
        ];
        // Said only where there are any, as before there could be.
        if !state.extras.is_empty() {
            let disks: Vec<String> = state
                .extras
                .iter()
                .map(|disk| match (disk.removable, disk.readonly) {
                    (false, _) => disk.file.clone(),
                    (true, false) => format!("{} (usb)", disk.file),
                    (true, true) => format!("{} (usb, read-only)", disk.file),
                })
                .collect();
            parts.push(("disks", disks.join(", ")));
        }
        Some(parts)
    }

    /// This driver with what the boot of `instance` was given (design 0029):
    /// its memory goes on only in a machine with the same devices. The way
    /// out is open again then, so `user` is the user's own word, given by
    /// resuming it.
    pub fn as_it_was(self, instance: &Instance, user: OutboundGrant) -> Self {
        let Some(state) = self.state_of(instance) else {
            return self;
        };
        self.with_devices(state.outbound.then_some(user), state.sound)
    }

    /// Keep the memory of the running `instance` and end its machine. When
    /// it cannot be kept the machine goes on.
    ///
    /// Meanwhile the machine is not in the table of running ones: writing
    /// gigabytes takes a while, and whoever counts them would wait for it.
    pub fn suspend(
        &self,
        instance: &Instance,
        belongs: Belongs,
        timeout: Duration,
    ) -> Result<SavedRecord, NotSaved> {
        let gone = || NotSaved {
            why: "the machine does not run".to_string(),
            silent: true,
        };
        self.running(instance).map_err(|_| gone())?;
        let shared = self.machines.remove(instance).ok_or_else(gone)?;
        let mut machine = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let kept = keep(
            &self.saved_place(),
            belongs,
            timeout,
            &mut |question: &Value, timeout| match machine.process.ask(question, timeout) {
                Ok(answer) => Ok(answer),
                Err(Ok(refused)) => Ok(serde_json::json!({
                    "ok": false, "error": refused.message, "kind": refused.kind,
                })),
                Err(Err(silence)) => Err(silence),
            },
        );
        if kept.is_err() {
            drop(machine);
            self.machines.put_back(instance, shared);
            return kept;
        }
        // Kept: the power is cut, so that the guest writes nothing more.
        let code = machine.process.stop();
        drop(machine);
        if let Some(mut state) = self.state_of(instance) {
            state.stopped_at = Some(now());
            state.exit_code = code;
            state.ended_by = Some(by_name(ExitBy::Cut).to_string());
            let _ = self.save(&state);
        }
        kept
    }

    /// Go on from the kept memory of `instance`, which is then used up. When
    /// this fails the target is suspended as before.
    pub fn resume_saved(&self, instance: &Instance) -> Result<(), DriverError> {
        let place = self.saved_place();
        let state = self.state_of(instance).ok_or_else(|| self.not_found())?;
        let failed = |error: io::Error| super::io_error("the kept memory cannot be used", error);
        place.put_disk_in_place().map_err(failed)?;
        self.start_from(instance, state, Some(place.memory()))?;
        if let Err(error) = place.used() {
            let _ = self.down(instance, true, StopReason::Cut);
            return Err(failed(error));
        }
        Ok(())
    }
}
