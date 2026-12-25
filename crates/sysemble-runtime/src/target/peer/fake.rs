//! A stand-in for the helper of peer targets, in memory, for tests: it
//! answers the control channel the way `sysemble-vm serve --mode target`
//! does, and keeps what it was asked so a test can look.

use std::fs;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixDatagram;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{
    PeerHost, PeerProcess, PeerSpec, Refused, WindowAction, WindowCause, WindowGone, WindowWaiter,
};

/// What the stand-in was asked and what it is to answer, shared by every
/// helper it starts.
#[derive(Debug, Default)]
pub struct FakePeerState {
    /// Every spec a helper was started with, in order.
    pub launched: Vec<PeerSpec>,
    /// Every question asked, in order, as JSON.
    pub asked: Vec<Value>,
    /// The presses of every `keys`, in order.
    pub presses: Vec<Value>,
    /// The actions of every `pointer`, in order.
    pub pointer: Vec<Value>,
    /// What was written to the serial port.
    pub serial_in: Vec<u8>,
    /// The picture `frame` writes; `None`: "no picture yet".
    pub picture: Option<(Vec<u8>, u32, u32)>,
    /// The size the guest has given its screen, for `pointer`; `None`: the
    /// one the helper was started with.
    pub screen: Option<(u32, u32)>,
    /// The next start fails with this.
    pub fail_start: Option<String>,
    /// Machines that were launched are not up yet, for as long as this is
    /// set: each start waits.
    pub starts_held: bool,
    /// The next machine that is launched is not up in time.
    pub never_up: bool,
    /// The running machine stops by itself (as a guest that powered off).
    pub guest_stops: bool,
    /// The running machine is paused.
    pub paused: bool,
    /// What the serial port says when the machine starts.
    pub serial_on_start: Vec<u8>,
    /// The guest takes no notice of the power button.
    pub ignores_power: bool,
    /// How many helpers were stopped.
    pub stopped: usize,
    /// The network card's other end of the last machine started with one:
    /// a test plays the guest on it.
    pub wire: Option<UnixDatagram>,
}

/// The stand-in host. Clones share one state.
#[derive(Clone, Default)]
pub struct FakePeerHost {
    pub state: Arc<Mutex<FakePeerState>>,
}

impl FakePeerHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with<T>(&self, look: impl FnOnce(&mut FakePeerState) -> T) -> T {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        look(&mut state)
    }
}

impl PeerHost for FakePeerHost {
    fn launch(
        &self,
        spec: &PeerSpec,
        net: Option<OwnedFd>,
    ) -> Result<Box<dyn PeerProcess>, String> {
        if spec.network != net.is_some() {
            return Err("a network card without its other end, or the other way round".to_string());
        }
        let failure = self.with(|state| {
            state.launched.push(spec.clone());
            if let Some(net) = net {
                state.wire = Some(UnixDatagram::from(net));
            }
            state.fail_start.take()
        });
        if let Some(failure) = failure {
            return Err(failure);
        }
        let serial = self.with(|state| state.serial_on_start.clone());
        let mut log = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(spec.dir.join(super::SERIAL_LOG))
            .map_err(|error| error.to_string())?;
        log.write_all(&serial).map_err(|error| error.to_string())?;
        let _ = fs::write(&spec.log, b"fake peer helper\n");
        // The real one makes a variable store where there is none.
        let efi = spec.dir.join(crate::local_images::EFI_FILE);
        if !efi.exists() {
            let _ = fs::write(efi, b"fresh variables");
        }
        Ok(Box::new(FakePeerProcess {
            host: self.clone(),
            spec: spec.clone(),
            ended: None,
        }))
    }
}

struct FakePeerProcess {
    host: FakePeerHost,
    spec: PeerSpec,
    ended: Option<Option<i32>>,
}

fn refused(message: &str, kind: Option<&str>) -> Result<Value, Result<Refused, String>> {
    Err(Ok(Refused {
        message: message.to_string(),
        kind: kind.map(str::to_string),
    }))
}

impl PeerProcess for FakePeerProcess {
    fn wait_started(&mut self, timeout: Duration) -> Result<String, String> {
        if self.host.with(|state| std::mem::take(&mut state.never_up)) {
            return Err("it did not say so in time".to_string());
        }
        let begun = Instant::now();
        while self.host.with(|state| state.starts_held) {
            if begun.elapsed() >= timeout {
                return Err("it did not say so in time".to_string());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(crate::oplog::now_timestamp())
    }

    fn ask(
        &mut self,
        question: &Value,
        _timeout: Duration,
    ) -> Result<Value, Result<Refused, String>> {
        if self.exited().is_some() {
            return Err(Err("helper closed its stdout".to_string()));
        }
        let host = self.host.clone();
        let mut state = host
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.asked.push(question.clone());
        let (width, height) = state.screen.unwrap_or(self.spec.display);
        match question.get("cmd").and_then(Value::as_str) {
            Some("status") => Ok(json!({"ok": true, "cmd": "status", "paused": state.paused})),
            Some("shutdown") => {
                if state.paused {
                    return refused("the machine is paused", Some("paused"));
                }
                if !state.ignores_power {
                    drop(state);
                    self.ended = Some(Some(0));
                }
                Ok(json!({"ok": true, "cmd": "shutdown"}))
            }
            Some("frame") => {
                let Some((png, w, h)) = state.picture.clone() else {
                    return refused("no picture yet", Some("no_picture"));
                };
                let path = question.get("path").and_then(Value::as_str).unwrap_or("");
                if fs::write(path, &png).is_err() {
                    return refused("cannot write the picture", None);
                }
                Ok(json!({"ok": true, "cmd": "frame", "width": w, "height": h, "seed": "1"}))
            }
            Some("keys") => {
                if state.paused {
                    return refused("the machine is paused", Some("paused"));
                }
                let presses = question
                    .get("presses")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let sent = presses.len();
                state.presses.extend(presses);
                Ok(json!({"ok": true, "cmd": "keys", "sent": sent}))
            }
            Some("pointer") => {
                if state.paused {
                    return refused("the machine is paused", Some("paused"));
                }
                let actions = question
                    .get("actions")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let outside = actions.iter().any(|action| {
                    action
                        .get("x")
                        .and_then(Value::as_u64)
                        .is_some_and(|x| x >= u64::from(width))
                        || action
                            .get("y")
                            .and_then(Value::as_u64)
                            .is_some_and(|y| y >= u64::from(height))
                });
                if outside {
                    return refused(
                        &format!(
                            "a position is outside the {width}x{height} screen; nothing was sent"
                        ),
                        Some("invalid"),
                    );
                }
                let sent = actions.len();
                state.pointer.extend(actions);
                Ok(
                    json!({"ok": true, "cmd": "pointer", "sent": sent, "width": width, "height": height}),
                )
            }
            Some("serial") => {
                if state.paused {
                    return refused("the machine is paused", Some("paused"));
                }
                let data = question.get("data").and_then(Value::as_str).unwrap_or("");
                let Ok(bytes) = sysemble_api::base64_decode(data) else {
                    return refused("`data` is not base64", Some("invalid"));
                };
                let sent = bytes.len();
                state.serial_in.extend(bytes);
                Ok(json!({"ok": true, "cmd": "serial", "sent": sent}))
            }
            Some(other) => refused(&format!("unknown command: {other}"), None),
            None => refused("malformed command line", None),
        }
    }

    /// The stand-in keeps no window and is in no ledger: there is nobody to
    /// take the command.
    fn send_window(
        &mut self,
        _id: u64,
        _action: WindowAction<'_>,
        _cause: WindowCause,
    ) -> Result<WindowWaiter, WindowGone> {
        Err(WindowGone)
    }

    fn exited(&mut self) -> Option<Option<i32>> {
        if self.ended.is_none() && self.host.with(|state| state.guest_stops) {
            self.ended = Some(Some(0));
        }
        self.ended
    }

    fn stop(&mut self) -> Option<i32> {
        if self.ended.is_none() {
            self.ended = Some(Some(0));
            self.host.with(|state| state.stopped += 1);
        }
        self.ended.flatten()
    }

    fn pid(&self) -> u32 {
        4242
    }

    fn log_tail(&self) -> String {
        "fake peer helper".to_string()
    }
}
