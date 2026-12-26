//! The window ledger: what the runtime knows about the windows its helpers
//! show, whether input may go in beside them, and the history of what
//! happened to them.
//!
//! The ledger stands on its own. It knows neither the supervisor nor the
//! table of helpers, so a helper's reader thread can update it while a
//! request holds either of those. Its two locks (the table, the history
//! queue) are held for short reads and writes only and never one inside the
//! other; nothing is written to disk or to a helper under them.
//!
//! * A [`WindowSeat`] is what a helper is launched with to take part: the
//!   ledger, the machine's key and its baseline size.
//! * A [`WindowReader`] is the reader thread's end: it registers a new
//!   generation of the machine when the helper is ready, applies every line
//!   that carries a window state, and retires the generation at the end.
//! * Everything else is for requests: [`WindowLedger::begin`],
//!   [`WindowLedger::enter_input`], [`WindowLedger::pin`] and the readers.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_api::i18n::{fill, tr};
use sysemble_api::{Actor, Lang};

use crate::oplog::{now_timestamp, params_sha256, Oplog, OplogEntry};

/// A machine that can have a window: a workspace, or a target in it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowKey {
    pub env: String,
    pub target: Option<String>,
}

impl WindowKey {
    pub fn workspace(env: &str) -> Self {
        Self {
            env: env.to_string(),
            target: None,
        }
    }

    pub fn target(env: &str, target: &str) -> Self {
        Self {
            env: env.to_string(),
            target: Some(target.to_string()),
        }
    }

    /// An installation machine (design 0031). It is in no workspace; what
    /// its key starts with is in no workspace's name.
    pub fn install(name: &str) -> Self {
        Self {
            env: format!("{INSTALL_KEY}{name}"),
            target: None,
        }
    }

    /// The installation this is the machine of.
    pub fn installation(&self) -> Option<&str> {
        self.env.strip_prefix(INSTALL_KEY)
    }
}

/// How the history and the ledger mark an installation.
pub const INSTALL_KEY: &str = "install:";

/// What a helper is launched with so that its machine can have a window and
/// its reader keeps the ledger.
#[derive(Debug, Clone)]
pub struct WindowSeat {
    pub ledger: Arc<WindowLedger>,
    pub key: WindowKey,
    /// The size the machine's screen starts with.
    pub baseline: (u32, u32),
    /// What the helper is to draw the window with, where it does not do that
    /// itself (design 0037 §6.3).
    pub program: Option<PathBuf>,
}

/// The state of a window as a helper reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowState {
    pub seq: u64,
    pub open: bool,
    pub fullscreen: bool,
    pub resizes: bool,
    pub width: u32,
    pub height: u32,
}

impl WindowState {
    /// Read the value of a line's `window`. `None` when a field is missing
    /// or of another type.
    pub fn read(value: &Value) -> Option<Self> {
        let number = |name: &str| value.get(name).and_then(Value::as_u64);
        let flag = |name: &str| value.get(name).and_then(Value::as_bool);
        Some(Self {
            seq: number("seq")?,
            open: flag("open")?,
            fullscreen: flag("fullscreen")?,
            resizes: flag("resizes")?,
            width: u32::try_from(number("width")?).ok()?,
            height: u32::try_from(number("height")?).ok()?,
        })
    }
}

/// The last window state of a machine, and when it was last updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowSnapshot {
    pub state: WindowState,
    /// RFC 3339, UTC, as the operation log writes it.
    pub as_of: String,
    pub boot_id: String,
}

/// Whether input may go into a machine beside its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowGate {
    /// No window: input may enter.
    Closed,
    /// A window command has no result yet, or a handback is under way.
    Pending,
    Open,
}

/// Why the runtime itself closes a window, for the sentence in the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    Handback,
    Checkpoint,
    /// The temporary snapshot of `env.diff` and `review.diff`.
    Diff,
    Restore,
    Reset,
    /// The machine is being stopped.
    Stop,
    /// The machine is being kept with its memory (design 0028).
    Suspend,
}

/// What a command that is about to be sent does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowRequest {
    /// Open, in the language of the request.
    Open(Lang),
    /// Close for a request of the user's.
    Close,
    /// Close on the runtime's own account.
    CloseFor(CloseReason),
}

/// Why a command cannot begin. Nothing has changed in the ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeginError {
    /// No helper runs for this machine.
    NoHelper,
    /// The last command has no result yet, or a handback is under way.
    Pending,
    /// Input was still being sent when the wait was over.
    InputsInFlight,
}

/// The gate was not closed: the input may not be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputRefused(pub WindowGate);

/// The right to update one generation of one machine. Only the reader
/// thread of that generation's helper has it.
#[derive(Debug)]
pub struct WindowTicket {
    key: WindowKey,
    number: u64,
}

struct Generation {
    number: u64,
    boot_id: String,
    baseline: (u32, u32),
    last: Option<(WindowState, String)>,
    gate: WindowGate,
    /// The command whose receipt ends `Pending`.
    awaited: u64,
    next_id: u64,
    inputs: usize,
    pins: usize,
    /// What the guards of inputs and pins carry. It changes when the counts
    /// are reset, so that a guard from before the reset has no effect.
    stamp: u64,
    close_reason: Option<CloseReason>,
}

impl Generation {
    fn gate_from_snapshot(&self) -> WindowGate {
        gate_of(self.last.as_ref().is_some_and(|(state, _)| state.open))
    }
}

fn gate_of(open: bool) -> WindowGate {
    if open {
        WindowGate::Open
    } else {
        WindowGate::Closed
    }
}

#[derive(Default)]
struct Machine {
    generation: Option<Generation>,
    /// The language of the latest `open`. It belongs to the machine's name
    /// and outlives its generations.
    lang: Option<Lang>,
}

#[derive(Default)]
struct Table {
    machines: HashMap<WindowKey, Machine>,
    /// The last number given to a generation or a stamp.
    numbers: u64,
    /// Reader threads that have not reached the end of their helper.
    readers: usize,
}

impl Table {
    fn number(&mut self) -> u64 {
        self.numbers += 1;
        self.numbers
    }

    fn current(&self, key: &WindowKey) -> Option<&Generation> {
        self.machines.get(key)?.generation.as_ref()
    }

    fn current_mut(&mut self, key: &WindowKey) -> Option<&mut Generation> {
        self.machines.get_mut(key)?.generation.as_mut()
    }

    fn stamped(&mut self, key: &WindowKey, stamp: u64) -> Option<&mut Generation> {
        self.current_mut(key)
            .filter(|generation| generation.stamp == stamp)
    }
}

/// The ledger. One per supervisor, shared with the readers of its helpers.
#[derive(Default)]
pub struct WindowLedger {
    table: Mutex<Table>,
    /// Told whenever a gate, a count or the number of readers changes.
    changed: Condvar,
    history: Arc<History>,
}

impl std::fmt::Debug for WindowLedger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WindowLedger")
    }
}

impl WindowLedger {
    /// How long the end of the runtime waits for the queued records.
    pub const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait on the table until `done` answers, at most until `deadline`;
    /// `done` is asked once more when the time is over.
    fn wait_for<T>(
        &self,
        deadline: Instant,
        mut done: impl FnMut(&mut Table) -> Option<T>,
    ) -> Option<T> {
        let mut table = self.table();
        loop {
            if let Some(answer) = done(&mut table) {
                return Some(answer);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            if left.is_zero() {
                return None;
            }
            table = self
                .changed
                .wait_timeout(table, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    // ---- The reader thread's side.

    /// A helper is ready: its machine has a new generation, with no window
    /// state yet, a closed gate, no input in flight and the next command
    /// numbered 1.
    pub fn register(&self, key: &WindowKey, boot_id: &str, baseline: (u32, u32)) -> WindowTicket {
        let mut table = self.table();
        let number = table.number();
        let stamp = table.number();
        table.machines.entry(key.clone()).or_default().generation = Some(Generation {
            number,
            boot_id: boot_id.to_string(),
            baseline,
            last: None,
            gate: WindowGate::Closed,
            awaited: 0,
            next_id: 1,
            inputs: 0,
            pins: 0,
            stamp,
            close_reason: None,
        });
        drop(table);
        self.changed.notify_all();
        WindowTicket {
            key: key.clone(),
            number,
        }
    }

    /// Apply one line of a helper. Lines of a generation that is no longer
    /// the current one change nothing and leave no record.
    pub fn update(&self, ticket: &WindowTicket, line: &Value) {
        let state = line.get("window").and_then(WindowState::read);
        let receipt = (line.get("cmd").and_then(Value::as_str) == Some("window"))
            .then(|| line.get("id").and_then(Value::as_u64))
            .flatten();
        let event = WindowEvent::read(line);
        if state.is_none() && receipt.is_none() && event.is_none() {
            return;
        }
        let as_of = now_timestamp();
        let (lang, reason) = {
            let mut table = self.table();
            let Some(machine) = table.machines.get_mut(&ticket.key) else {
                return;
            };
            let lang = machine.lang.unwrap_or(Lang::UNSTATED);
            let Some(generation) = machine
                .generation
                .as_mut()
                .filter(|generation| generation.number == ticket.number)
            else {
                return;
            };
            if let Some(state) = state {
                if generation
                    .last
                    .as_ref()
                    .is_none_or(|(last, _)| state.seq >= last.seq)
                {
                    generation.last = Some((state, as_of));
                }
            }
            if generation.pins == 0 {
                if generation.gate != WindowGate::Pending {
                    if let Some(state) = state {
                        generation.gate = gate_of(state.open);
                    }
                } else if receipt.is_some_and(|id| id >= generation.awaited) {
                    generation.gate = match state {
                        Some(state) => gate_of(state.open),
                        None => generation.gate_from_snapshot(),
                    };
                }
            }
            (lang, generation.close_reason)
        };
        self.changed.notify_all();
        if let Some(entry) = event.and_then(|event| event.record(&ticket.key, lang, reason)) {
            self.history.push(&ticket.key, entry);
        }
    }

    /// The helper's output has ended: there is no window any more. Does
    /// nothing when a newer generation has taken the place.
    pub fn retire(&self, ticket: WindowTicket) {
        let mut table = self.table();
        if let Some(machine) = table.machines.get_mut(&ticket.key) {
            if machine
                .generation
                .as_ref()
                .is_some_and(|generation| generation.number == ticket.number)
            {
                machine.generation = None;
            }
        }
        drop(table);
        self.changed.notify_all();
    }

    // ---- The requests' side.

    /// Begin a window command and get its `id`. An `open` is refused while
    /// the gate is pending; a `close` never is. While input is in flight
    /// this waits, at most `wait`. Then, in one step with the last look at
    /// the inputs, the gate becomes pending until this command's receipt.
    pub fn begin(
        &self,
        key: &WindowKey,
        request: WindowRequest,
        wait: Duration,
    ) -> Result<u64, BeginError> {
        let id = self
            .wait_for(Instant::now() + wait, |table| {
                let Some(machine) = table.machines.get_mut(key) else {
                    return Some(Err(BeginError::NoHelper));
                };
                let Some(generation) = machine.generation.as_mut() else {
                    return Some(Err(BeginError::NoHelper));
                };
                if generation.gate == WindowGate::Pending
                    && matches!(request, WindowRequest::Open(_))
                {
                    return Some(Err(BeginError::Pending));
                }
                if generation.inputs > 0 {
                    return None;
                }
                let id = generation.next_id;
                generation.next_id += 1;
                generation.awaited = generation.awaited.max(id);
                generation.gate = WindowGate::Pending;
                generation.close_reason = match request {
                    WindowRequest::Open(lang) => {
                        machine.lang = Some(lang);
                        None
                    }
                    WindowRequest::Close => None,
                    WindowRequest::CloseFor(reason) => Some(reason),
                };
                Some(Ok(id))
            })
            .unwrap_or(Err(BeginError::InputsInFlight))?;
        self.changed.notify_all();
        Ok(id)
    }

    /// Wait until no input is being sent into the machine. `false` when
    /// some still was after `timeout`.
    pub fn wait_inputs(&self, key: &WindowKey, timeout: Duration) -> bool {
        self.wait_for(Instant::now() + timeout, |table| {
            table
                .current(key)
                .is_none_or(|generation| generation.inputs == 0)
                .then_some(())
        })
        .is_some()
    }

    /// Count one keyboard or pointer input for as long as the guard lives.
    /// Only while the gate is closed. A machine without a helper in the
    /// ledger has no window, so its input enters and is not counted.
    pub fn enter_input(self: &Arc<Self>, key: &WindowKey) -> Result<InputGuard, InputRefused> {
        let mut table = self.table();
        let stamp = match table.current_mut(key) {
            None => None,
            Some(generation) if generation.gate == WindowGate::Closed => {
                generation.inputs += 1;
                Some(generation.stamp)
            }
            Some(generation) => return Err(InputRefused(generation.gate)),
        };
        drop(table);
        Ok(InputGuard {
            ledger: Arc::clone(self),
            key: key.clone(),
            stamp,
        })
    }

    /// Hold the gates of `keys` pending for a handback: until the guard is
    /// dropped, what the helpers report changes the snapshots only. Machines
    /// without a helper are passed over. Input already in flight goes on;
    /// see [`wait_inputs`](Self::wait_inputs).
    pub fn pin(self: &Arc<Self>, keys: impl IntoIterator<Item = WindowKey>) -> PinGuard {
        let mut table = self.table();
        let mut pinned = Vec::new();
        for key in keys {
            if let Some(generation) = table.current_mut(&key) {
                generation.gate = WindowGate::Pending;
                generation.pins += 1;
                pinned.push((key, generation.stamp));
            }
        }
        drop(table);
        self.changed.notify_all();
        PinGuard {
            ledger: Arc::clone(self),
            pinned,
        }
    }

    /// The machine has been stopped: the gate is closed and no input is in
    /// flight. Guards taken before have no effect any more.
    pub fn reset(&self, key: &WindowKey) {
        let mut table = self.table();
        let stamp = table.number();
        if let Some(generation) = table.current_mut(key) {
            generation.gate = WindowGate::Closed;
            generation.inputs = 0;
            generation.pins = 0;
            generation.stamp = stamp;
        }
        drop(table);
        self.changed.notify_all();
    }

    /// The last window state, when it was last updated and by which boot of
    /// the helper. `None` when no helper runs or it has not said.
    pub fn snapshot(&self, key: &WindowKey) -> Option<WindowSnapshot> {
        let table = self.table();
        let generation = table.current(key)?;
        let (state, as_of) = generation.last.clone()?;
        Some(WindowSnapshot {
            state,
            as_of,
            boot_id: generation.boot_id.clone(),
        })
    }

    /// The machines of workspace `env` that can have a window now: its own
    /// first, then its targets by name. A helper that is ready and has not
    /// said a window state has no display, and so no window; it is not here.
    pub fn machines(&self, env: &str) -> Vec<WindowKey> {
        let table = self.table();
        let mut keys: Vec<WindowKey> = table
            .machines
            .iter()
            .filter(|(key, machine)| {
                key.env == env
                    && machine.generation.as_ref().is_some_and(|generation| {
                        generation.last.is_some() || generation.gate != WindowGate::Closed
                    })
            })
            .map(|(key, _)| key.clone())
            .collect();
        keys.sort();
        keys
    }

    /// The gate; closed when no helper runs.
    pub fn gate(&self, key: &WindowKey) -> WindowGate {
        self.table()
            .current(key)
            .map_or(WindowGate::Closed, |generation| generation.gate)
    }

    /// How many inputs are in flight.
    pub fn inputs(&self, key: &WindowKey) -> usize {
        self.table()
            .current(key)
            .map_or(0, |generation| generation.inputs)
    }

    /// The size the running machine's screen started with.
    pub fn baseline(&self, key: &WindowKey) -> Option<(u32, u32)> {
        self.table()
            .current(key)
            .map(|generation| generation.baseline)
    }

    /// Wait until every reader thread has reached the end of its helper, so
    /// that nothing more is going to be queued. For the runtime's shutdown,
    /// before [`drain`](Self::drain).
    pub fn wait_readers(&self, timeout: Duration) -> bool {
        self.wait_for(Instant::now() + timeout, |table| {
            (table.readers == 0).then_some(())
        })
        .is_some()
    }

    // ---- The history.

    /// Hand over the operation log and start the one thread that writes to
    /// it. Records queued before are written then. Only the first log
    /// counts.
    pub fn attach_oplog(&self, oplog: Arc<Oplog>) {
        self.attach_history(move |entry| {
            oplog
                .append(entry)
                .map(|_| ())
                .map_err(|error| error.to_string())
        });
    }

    /// [`attach_oplog`](Self::attach_oplog) with anything that writes one
    /// record.
    pub fn attach_history(
        &self,
        write: impl FnMut(OplogEntry) -> Result<(), String> + Send + 'static,
    ) {
        self.history.attach(write);
    }

    /// The number of the last record queued; 0 when there was none.
    pub fn last_record(&self) -> u64 {
        self.history.queue().queued
    }

    /// The number of the last record queued for one machine; 0 when there
    /// was none. What other machines queue meanwhile does not change it.
    pub fn last_record_of(&self, key: &WindowKey) -> u64 {
        self.history.queue().last_of.get(key).copied().unwrap_or(0)
    }

    /// Wait until record `number` has been written, or has been lost to a
    /// failed write. `false` when it was not after `timeout`, and at once
    /// when there is no thread to write it.
    pub fn wait_record(&self, number: u64, timeout: Duration) -> bool {
        self.history.wait_done(number, Instant::now() + timeout)
    }

    /// How many records were lost since this was last asked.
    pub fn take_lost_records(&self) -> u64 {
        std::mem::take(&mut self.history.queue().lost)
    }

    /// End the history: wait until everything queued has been written, at
    /// most `timeout` (normally [`DRAIN_TIMEOUT`](Self::DRAIN_TIMEOUT)), and end the writer. How
    /// many records are left, which is also said on standard error.
    pub fn drain(&self, timeout: Duration) -> u64 {
        let left = self.history.drain(Instant::now() + timeout);
        if left > 0 {
            eprintln!(
                "sysemble-runtime: {left} window records were not written to the operation log"
            );
        }
        left
    }
}

impl Drop for WindowLedger {
    fn drop(&mut self) {
        // The writer holds the queue, not the ledger: it writes what is left
        // and ends.
        self.history.queue().closed = true;
        self.history.changed.notify_all();
    }
}

/// One input being sent; dropping it ends the input.
#[must_use = "the input counts only while the guard lives"]
#[derive(Debug)]
pub struct InputGuard {
    ledger: Arc<WindowLedger>,
    key: WindowKey,
    stamp: Option<u64>,
}

impl Drop for InputGuard {
    fn drop(&mut self) {
        let Some(stamp) = self.stamp else { return };
        if let Some(generation) = self.ledger.table().stamped(&self.key, stamp) {
            generation.inputs = generation.inputs.saturating_sub(1);
        }
        self.ledger.changed.notify_all();
    }
}

/// Gates held pending; dropping it sets each from the last window state.
#[must_use = "the gates are held only while the guard lives"]
#[derive(Debug)]
pub struct PinGuard {
    ledger: Arc<WindowLedger>,
    pinned: Vec<(WindowKey, u64)>,
}

impl Drop for PinGuard {
    fn drop(&mut self) {
        let mut table = self.ledger.table();
        for (key, stamp) in &self.pinned {
            if let Some(generation) = table.stamped(key, *stamp) {
                generation.pins = generation.pins.saturating_sub(1);
                if generation.pins == 0 {
                    generation.gate = generation.gate_from_snapshot();
                }
            }
        }
        drop(table);
        self.ledger.changed.notify_all();
    }
}

/// The reader thread's end of the ledger, for one helper. Dropping it, at
/// the end of the helper's output, retires the helper's generation.
#[derive(Debug)]
pub struct WindowReader {
    seat: WindowSeat,
    ticket: Option<WindowTicket>,
}

impl WindowReader {
    pub fn new(seat: WindowSeat) -> Self {
        seat.ledger.table().readers += 1;
        Self { seat, ticket: None }
    }

    /// Take one line, before anyone else sees it.
    pub fn line(&mut self, line: &Value) {
        if line.get("event").and_then(Value::as_str) == Some("ready") {
            let boot_id = line
                .get("boot_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            self.ticket = Some(self.seat.ledger.register(
                &self.seat.key,
                boot_id,
                self.seat.baseline,
            ));
        }
        if let Some(ticket) = &self.ticket {
            self.seat.ledger.update(ticket, line);
        }
    }
}

impl Drop for WindowReader {
    fn drop(&mut self) {
        if let Some(ticket) = self.ticket.take() {
            self.seat.ledger.retire(ticket);
        }
        self.seat.ledger.table().readers -= 1;
        self.seat.ledger.changed.notify_all();
    }
}

/// What a window event says for the history.
struct WindowEvent<'a> {
    kind: &'a str,
    cause: &'a str,
    chars: u64,
}

impl<'a> WindowEvent<'a> {
    fn read(line: &'a Value) -> Option<Self> {
        let text = |name: &str| line.get(name).and_then(Value::as_str);
        if text("event") != Some("window") {
            return None;
        }
        Some(Self {
            kind: text("kind")?,
            cause: text("cause")?,
            chars: line.get("chars").and_then(Value::as_u64).unwrap_or(0),
        })
    }

    /// The event's record; `None` for an event that has none: the request
    /// that caused it has its own, or it is not for the history.
    fn record(
        &self,
        key: &WindowKey,
        lang: Lang,
        reason: Option<CloseReason>,
    ) -> Option<OplogEntry> {
        let (session, actor) = match self.cause {
            "window" => ("ui:window", Actor::User),
            "system" => ("system", Actor::System),
            // What drew the window is gone, and the window with it: one line,
            // for the end; nobody left full screen before.
            "program" if self.kind == "close" => ("system", Actor::System),
            _ => return None,
        };
        let sentence = match self.kind {
            "open" => tr(lang, "窗口打开了").to_string(),
            "close" if self.cause == "window" => tr(lang, "窗口关闭了（关闭按钮）").to_string(),
            "close" if self.cause == "program" => {
                tr(lang, "窗口关闭了（画窗口的程序退出了）").to_string()
            }
            "close" => tr(
                lang,
                match reason {
                    Some(CloseReason::Handback) => "窗口关闭了（交还）",
                    Some(CloseReason::Checkpoint) => "窗口关闭了（检查点）",
                    Some(CloseReason::Diff) => "窗口关闭了（比较改动）",
                    Some(CloseReason::Restore) => "窗口关闭了（恢复）",
                    Some(CloseReason::Reset) => "窗口关闭了（重置）",
                    Some(CloseReason::Stop) => "窗口关闭了（停机）",
                    Some(CloseReason::Suspend) => "窗口关闭了（挂起）",
                    None => "窗口关闭了（由运行时收起）",
                },
            )
            .to_string(),
            "fullscreen_enter" => tr(lang, "进入全屏").to_string(),
            "fullscreen_exit" => tr(lang, "退出全屏").to_string(),
            "typed" => fill(lang, "敲入了 {n} 个字符", &[("n", &self.chars)]),
            "type_cancelled" => fill(lang, "敲入 {n} 个字符后取消", &[("n", &self.chars)]),
            _ => return None,
        };
        let (method, summary) = match &key.target {
            None if key.installation().is_some() => ("install.window", sentence),
            None => ("env.window", sentence),
            Some(target) => ("target.window", format!("{target}: {sentence}")),
        };
        Some(OplogEntry {
            session: session.to_string(),
            actor,
            method: method.to_string(),
            target: key.env.clone(),
            params_sha256: params_sha256(&json!({"kind": self.kind, "cause": self.cause})),
            summary,
            result: "ok".to_string(),
            duration_ms: 0,
            job: None,
        })
    }
}

/// The records on their way to the operation log, in order of arrival.
#[derive(Default)]
struct History {
    queue: Mutex<Queue>,
    changed: Condvar,
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<OplogEntry>,
    /// The number of the last record queued.
    queued: u64,
    /// The number of each machine's last record.
    last_of: HashMap<WindowKey, u64>,
    /// The number of the last record written or lost.
    done: u64,
    lost: u64,
    writer: Writer,
    /// Nothing more is to come: the writer ends when the queue is empty.
    closed: bool,
    /// The writer ends now, whatever is left.
    abandoned: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Writer {
    #[default]
    NotStarted,
    Running,
    Ended,
}

impl History {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, key: &WindowKey, entry: OplogEntry) {
        let mut queue = self.queue();
        if queue.writer == Writer::Ended {
            queue.lost += 1;
            drop(queue);
            eprintln!("sysemble-runtime: a window record came after the history was closed");
            return;
        }
        queue.queued += 1;
        let number = queue.queued;
        queue.last_of.insert(key.clone(), number);
        queue.waiting.push_back(entry);
        drop(queue);
        self.changed.notify_all();
    }

    fn attach(
        self: &Arc<Self>,
        write: impl FnMut(OplogEntry) -> Result<(), String> + Send + 'static,
    ) {
        let mut queue = self.queue();
        if queue.writer != Writer::NotStarted {
            return;
        }
        let history = Arc::clone(self);
        match thread::Builder::new()
            .name("sysemble-window-history".to_string())
            .spawn(move || history.write_all(write))
        {
            Ok(_) => queue.writer = Writer::Running,
            Err(error) => {
                eprintln!("sysemble-runtime: cannot start writing window records: {error}")
            }
        }
    }

    /// The writer thread.
    fn write_all(&self, mut write: impl FnMut(OplogEntry) -> Result<(), String>) {
        let mut queue = self.queue();
        loop {
            if !queue.abandoned {
                if let Some(entry) = queue.waiting.pop_front() {
                    drop(queue);
                    let written = write(entry);
                    if let Err(error) = &written {
                        eprintln!(
                            "sysemble-runtime: cannot write a window record to the operation log: {error}"
                        );
                    }
                    queue = self.queue();
                    queue.done += 1;
                    queue.lost += u64::from(written.is_err());
                    self.changed.notify_all();
                    continue;
                }
            }
            if queue.closed {
                queue.writer = Writer::Ended;
                self.changed.notify_all();
                return;
            }
            queue = self
                .changed
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn wait_done(&self, number: u64, deadline: Instant) -> bool {
        let mut queue = self.queue();
        while queue.done < number {
            let left = deadline.saturating_duration_since(Instant::now());
            if queue.writer != Writer::Running || left.is_zero() {
                return false;
            }
            queue = self
                .changed
                .wait_timeout(queue, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    fn drain(&self, deadline: Instant) -> u64 {
        let last = {
            let mut queue = self.queue();
            queue.closed = true;
            queue.queued
        };
        self.changed.notify_all();
        self.wait_done(last, deadline);
        let mut queue = self.queue();
        queue.abandoned = true;
        let left = queue.queued - queue.done;
        drop(queue);
        self.changed.notify_all();
        left
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    const LONG: Duration = Duration::from_secs(10);
    const SHORT: Duration = Duration::from_millis(30);
    const NOW: Duration = Duration::ZERO;

    fn dev() -> WindowKey {
        WindowKey::workspace("dev")
    }

    fn t1() -> WindowKey {
        WindowKey::target("dev", "t1")
    }

    fn w(seq: u64, open: bool) -> Value {
        json!({"seq": seq, "open": open, "fullscreen": false, "resizes": false,
            "width": 1280, "height": 800})
    }

    fn status(seq: u64, open: bool) -> Value {
        json!({"ok": true, "cmd": "status", "window": w(seq, open)})
    }

    fn receipt(id: u64, ok: bool, seq: u64, open: bool) -> Value {
        json!({"ok": ok, "cmd": "window", "id": id, "window": w(seq, open)})
    }

    fn event(kind: &str, cause: &str, seq: u64, open: bool) -> Value {
        json!({"event": "window", "kind": kind, "cause": cause,
            "at": "2026-12-23T00:00:00Z", "window": w(seq, open)})
    }

    /// A ledger with one running machine.
    fn running(key: &WindowKey) -> (Arc<WindowLedger>, WindowTicket) {
        let ledger = WindowLedger::new();
        let ticket = ledger.register(key, "b1", (1280, 800));
        ledger.update(&ticket, &json!({"event": "ready", "window": w(0, false)}));
        (ledger, ticket)
    }

    fn begin_open(ledger: &WindowLedger, key: &WindowKey) -> Result<u64, BeginError> {
        ledger.begin(key, WindowRequest::Open(Lang::En), NOW)
    }

    /// Write every record into a list.
    fn collect(ledger: &WindowLedger) -> Arc<Mutex<Vec<OplogEntry>>> {
        let records: Arc<Mutex<Vec<OplogEntry>>> = Arc::default();
        let list = Arc::clone(&records);
        ledger.attach_history(move |entry| {
            list.lock().unwrap().push(entry);
            Ok(())
        });
        records
    }

    fn written(ledger: &WindowLedger, records: &Mutex<Vec<OplogEntry>>) -> Vec<OplogEntry> {
        assert!(ledger.wait_record(ledger.last_record(), LONG));
        records.lock().unwrap().clone()
    }

    fn summaries(ledger: &WindowLedger, records: &Mutex<Vec<OplogEntry>>) -> Vec<String> {
        written(ledger, records)
            .into_iter()
            .map(|entry| entry.summary)
            .collect()
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "sysemble-window-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    // ---- Snapshots.

    #[test]
    fn a_smaller_seq_never_replaces_a_larger_one() {
        let (ledger, ticket) = running(&dev());
        ledger.update(&ticket, &status(5, true));
        let five = ledger.snapshot(&dev()).unwrap();
        assert_eq!((five.state.seq, five.state.open), (5, true));
        assert_eq!(five.boot_id, "b1");
        assert!(crate::oplog::parse_timestamp(&five.as_of).is_some());

        thread::sleep(Duration::from_millis(5));
        ledger.update(&ticket, &status(4, true));
        assert_eq!(ledger.snapshot(&dev()).unwrap(), five, "time included");

        ledger.update(&ticket, &status(5, true));
        let again = ledger.snapshot(&dev()).unwrap();
        assert_eq!(again.state, five.state);
        assert!(again.as_of > five.as_of, "an equal seq refreshes the time");

        ledger.update(&ticket, &status(6, false));
        assert_eq!(ledger.snapshot(&dev()).unwrap().state.seq, 6);
    }

    #[test]
    fn a_line_without_a_whole_window_state_changes_nothing() {
        let (ledger, ticket) = running(&dev());
        ledger.update(&ticket, &status(1, true));
        let before = ledger.snapshot(&dev());
        ledger.update(&ticket, &json!({"ok": true, "cmd": "status"}));
        ledger.update(
            &ticket,
            &json!({"cmd": "status", "window": {"seq": 9, "open": false}}),
        );
        assert_eq!(ledger.snapshot(&dev()), before);
        assert_eq!(ledger.gate(&dev()), WindowGate::Open);
    }

    #[test]
    fn an_installations_window_is_recorded_as_its_own() {
        let key = WindowKey::install("deb");
        assert_eq!(key.installation(), Some("deb"));
        assert_eq!(WindowKey::workspace("deb").installation(), None);
        assert_eq!(WindowKey::target("dev", "deb").installation(), None);
        let (ledger, ticket) = running(&key);
        let records = collect(&ledger);
        ledger.update(&ticket, &event("close", "window", 1, false));
        let entry = written(&ledger, &records).remove(0);
        assert_eq!(entry.method, "install.window");
        assert_eq!(entry.target, "install:deb");
        // A workspace of the same name has no part in it.
        assert!(ledger.machines("deb").is_empty());
    }

    #[test]
    fn two_machines_keep_separate_books() {
        let (ledger, own) = running(&dev());
        let peer = ledger.register(&t1(), "b2", (1024, 768));
        ledger.update(&peer, &status(3, true));
        ledger.update(&own, &status(1, false));
        assert_eq!(ledger.gate(&dev()), WindowGate::Closed);
        assert_eq!(ledger.gate(&t1()), WindowGate::Open);
        assert_eq!(ledger.snapshot(&t1()).unwrap().boot_id, "b2");
        assert_eq!(ledger.baseline(&t1()), Some((1024, 768)));
        assert_eq!(ledger.baseline(&dev()), Some((1280, 800)));
    }

    #[test]
    fn the_machines_of_a_workspace_are_those_that_can_have_a_window() {
        let ledger = WindowLedger::new();
        let peer = ledger.register(&t1(), "b1", (1280, 800));
        ledger.update(&peer, &status(0, false));
        let own = ledger.register(&dev(), "b2", (1280, 800));
        // Its helper is ready and has said nothing of a window.
        assert_eq!(ledger.machines("dev"), [t1()]);
        ledger.update(&own, &status(0, false));
        let other = ledger.register(&WindowKey::workspace("devel"), "b3", (1280, 800));
        ledger.update(&other, &status(0, false));
        assert_eq!(ledger.machines("dev"), [dev(), t1()]);
        ledger.retire(peer);
        assert_eq!(ledger.machines("dev"), [dev()]);
        assert!(ledger.machines("ops").is_empty());
    }

    #[test]
    fn each_machine_has_a_last_record_of_its_own() {
        let (ledger, own) = running(&dev());
        let peer = ledger.register(&t1(), "b2", (1280, 800));
        assert_eq!(ledger.last_record_of(&dev()), 0);
        ledger.update(&own, &event("close", "system", 1, false));
        for seq in 1..4 {
            ledger.update(&peer, &event("close", "system", seq, false));
        }
        assert_eq!(ledger.last_record_of(&dev()), 1);
        assert_eq!(ledger.last_record_of(&t1()), 4);
        assert_eq!(ledger.last_record(), 4);
    }

    // ---- The gate.

    #[test]
    fn any_state_sets_a_gate_that_is_not_pending() {
        let (ledger, ticket) = running(&dev());
        assert_eq!(ledger.gate(&dev()), WindowGate::Closed);
        ledger.update(&ticket, &status(1, true));
        assert_eq!(ledger.gate(&dev()), WindowGate::Open);
        // The close button.
        ledger.update(&ticket, &event("close", "window", 2, false));
        assert_eq!(ledger.gate(&dev()), WindowGate::Closed);
        ledger.update(&ticket, &receipt(1, true, 3, true));
        assert_eq!(ledger.gate(&dev()), WindowGate::Open);
    }

    #[test]
    fn a_pending_gate_waits_for_the_receipt_of_its_own_command() {
        let (ledger, ticket) = running(&dev());
        assert_eq!(begin_open(&ledger, &dev()), Ok(1));
        assert_eq!(ledger.gate(&dev()), WindowGate::Pending);
        // The state from before the command, and the command's own event.
        ledger.update(&ticket, &status(0, false));
        assert_eq!(ledger.gate(&dev()), WindowGate::Pending);
        ledger.update(&ticket, &event("open", "app", 1, true));
        assert_eq!(ledger.gate(&dev()), WindowGate::Pending);
        assert!(ledger.snapshot(&dev()).unwrap().state.open);
        ledger.update(&ticket, &receipt(1, true, 1, true));
        assert_eq!(ledger.gate(&dev()), WindowGate::Open);
    }

    #[test]
    fn an_open_is_refused_while_pending_and_a_close_is_not() {
        let (ledger, ticket) = running(&dev());
        assert_eq!(begin_open(&ledger, &dev()), Ok(1));
        assert_eq!(begin_open(&ledger, &dev()), Err(BeginError::Pending));
        assert_eq!(ledger.begin(&dev(), WindowRequest::Close, NOW), Ok(2));
        // The first command's late receipt does not settle the second.
        ledger.update(&ticket, &receipt(1, true, 1, true));
        assert_eq!(ledger.gate(&dev()), WindowGate::Pending);
        assert!(ledger.snapshot(&dev()).unwrap().state.open);
        ledger.update(&ticket, &receipt(2, true, 2, false));
        assert_eq!(ledger.gate(&dev()), WindowGate::Closed);
        assert_eq!(begin_open(&ledger, &dev()), Ok(3), "refusals use no id");
    }

    #[test]
    fn a_failed_receipt_settles_the_gate_too() {
        let (ledger, ticket) = running(&dev());
        begin_open(&ledger, &dev()).unwrap();
        ledger.update(&ticket, &receipt(1, false, 0, false));
        assert_eq!(ledger.gate(&dev()), WindowGate::Closed);
        // Opened, but the full screen did not settle.
        begin_open(&ledger, &dev()).unwrap();
        ledger.update(&ticket, &receipt(2, false, 1, true));
        assert_eq!(ledger.gate(&dev()), WindowGate::Open);
    }

    #[test]
    fn a_receipt_without_a_state_settles_by_the_snapshot() {
        let bare = |id: u64| json!({"ok": false, "cmd": "window", "id": id, "error": "x"});
        let (ledger, ticket) = running(&dev());
        ledger.update(&ticket, &status(1, true));
        ledger.begin(&dev(), WindowRequest::Close, NOW).unwrap();
        ledger.update(&ticket, &bare(1));
        assert_eq!(ledger.gate(&dev()), WindowGate::Open);

        let ledger = WindowLedger::new();
        let ticket = ledger.register(&dev(), "b1", (1280, 800));
        begin_open(&ledger, &dev()).unwrap();
        ledger.update(&ticket, &bare(1));
        assert_eq!(ledger.gate(&dev()), WindowGate::Closed);
        assert_eq!(ledger.snapshot(&dev()), None);
    }

    #[test]
    fn a_command_needs_a_running_helper() {
        let ledger = WindowLedger::new();
        assert_eq!(begin_open(&ledger, &dev()), Err(BeginError::NoHelper));
        let ticket = ledger.register(&dev(), "b1", (1280, 800));
        ledger.retire(ticket);
        assert_eq!(begin_open(&ledger, &dev()), Err(BeginError::NoHelper));
    }

    // ---- Generations.

    #[test]
    fn a_new_generation_starts_afresh_and_ignores_the_old_reader() {
        let (ledger, old) = running(&t1());
        let records = collect(&ledger);
        let _input = ledger.enter_input(&t1()).unwrap();
        ledger.update(&old, &status(7, true));
        ledger.begin(&t1(), WindowRequest::Close, NOW).unwrap_err();

        let new = ledger.register(&t1(), "b2", (1280, 800));
        assert_eq!(ledger.snapshot(&t1()), None);
        assert_eq!(ledger.gate(&t1()), WindowGate::Closed);
        assert_eq!(ledger.inputs(&t1()), 0);

        ledger.update(&old, &status(9, true));
        ledger.update(&old, &event("close", "window", 10, false));
        assert_eq!(ledger.snapshot(&t1()), None);
        assert_eq!(ledger.gate(&t1()), WindowGate::Closed);
        assert!(written(&ledger, &records).is_empty());

        ledger.update(&new, &status(0, false));
        ledger.retire(old);
        assert_eq!(ledger.snapshot(&t1()).unwrap().boot_id, "b2");
        assert_eq!(begin_open(&ledger, &t1()), Ok(1), "numbered from 1 again");

        ledger.retire(new);
        assert_eq!(ledger.snapshot(&t1()), None);
        assert_eq!(ledger.gate(&t1()), WindowGate::Closed);
    }

    // ---- Inputs.

    #[test]
    fn input_enters_only_through_a_closed_gate() {
        let (ledger, ticket) = running(&t1());
        let first = ledger.enter_input(&t1()).unwrap();
        let second = ledger.enter_input(&t1()).unwrap();
        assert_eq!(ledger.inputs(&t1()), 2);
        drop(first);
        assert_eq!(ledger.inputs(&t1()), 1);
        drop(second);
        assert_eq!(ledger.inputs(&t1()), 0);

        begin_open(&ledger, &t1()).unwrap();
        assert_eq!(
            ledger.enter_input(&t1()).unwrap_err(),
            InputRefused(WindowGate::Pending)
        );
        ledger.update(&ticket, &receipt(1, true, 1, true));
        assert_eq!(
            ledger.enter_input(&t1()).unwrap_err(),
            InputRefused(WindowGate::Open)
        );
        assert_eq!(ledger.inputs(&t1()), 0);
        // A machine that is not in the ledger has no window.
        drop(ledger.enter_input(&WindowKey::target("dev", "t2")).unwrap());
    }

    #[test]
    fn a_command_begins_when_the_last_input_has_ended() {
        let (ledger, _ticket) = running(&t1());
        let input = ledger.enter_input(&t1()).unwrap();
        assert!(!ledger.wait_inputs(&t1(), SHORT));
        for request in [WindowRequest::Open(Lang::En), WindowRequest::Close] {
            assert_eq!(
                ledger.begin(&t1(), request, SHORT),
                Err(BeginError::InputsInFlight)
            );
        }
        assert_eq!(ledger.gate(&t1()), WindowGate::Closed, "nothing changed");

        let waiting = Arc::clone(&ledger);
        let (tell, told) = mpsc::channel();
        let thread = thread::spawn(move || {
            assert!(waiting.wait_inputs(&t1(), LONG));
            let id = waiting.begin(&t1(), WindowRequest::Close, LONG);
            tell.send(id).unwrap();
        });
        assert!(told.recv_timeout(SHORT).is_err(), "still waiting");
        drop(input);
        assert_eq!(told.recv_timeout(LONG).unwrap(), Ok(1));
        thread.join().unwrap();
    }

    #[test]
    fn a_guard_from_before_a_reset_does_not_touch_the_new_count() {
        let (ledger, _old) = running(&t1());
        let before_new = ledger.enter_input(&t1()).unwrap();
        let _new = ledger.register(&t1(), "b2", (1280, 800));
        let before_reset = ledger.enter_input(&t1()).unwrap();
        drop(before_new);
        assert_eq!(ledger.inputs(&t1()), 1);

        begin_open(&ledger, &t1()).unwrap_err();
        ledger.reset(&t1());
        assert_eq!(ledger.inputs(&t1()), 0);
        let current = ledger.enter_input(&t1()).unwrap();
        drop(before_reset);
        assert_eq!(ledger.inputs(&t1()), 1);
        drop(current);
        assert_eq!(ledger.inputs(&t1()), 0);
    }

    #[test]
    fn a_reset_ends_a_pending_command_and_a_wait_for_inputs() {
        let (ledger, _ticket) = running(&t1());
        begin_open(&ledger, &t1()).unwrap();
        ledger.reset(&t1());
        assert_eq!(ledger.gate(&t1()), WindowGate::Closed);
        let _input = ledger.enter_input(&t1()).unwrap();
        let waiting = Arc::clone(&ledger);
        let thread = thread::spawn(move || waiting.wait_inputs(&t1(), LONG));
        ledger.reset(&t1());
        assert!(thread.join().unwrap());
    }

    // ---- Pins.

    #[test]
    fn a_pinned_gate_follows_the_snapshot_only_when_it_is_released() {
        let (ledger, own) = running(&dev());
        let peer = ledger.register(&t1(), "b2", (1280, 800));
        ledger.update(&own, &status(1, true));
        ledger.update(&peer, &status(1, true));
        let pin = ledger.pin([dev(), t1(), WindowKey::target("dev", "gone")]);
        assert_eq!(ledger.gate(&dev()), WindowGate::Pending);
        assert_eq!(ledger.gate(&t1()), WindowGate::Pending);
        assert!(ledger.enter_input(&t1()).is_err());
        assert_eq!(begin_open(&ledger, &dev()), Err(BeginError::Pending));

        let close = WindowRequest::CloseFor(CloseReason::Handback);
        let id = ledger.begin(&dev(), close, NOW).unwrap();
        ledger.update(&own, &event("close", "system", 2, false));
        ledger.update(&own, &receipt(id, true, 2, false));
        assert!(!ledger.snapshot(&dev()).unwrap().state.open);
        assert_eq!(ledger.gate(&dev()), WindowGate::Pending, "still pinned");
        ledger.update(&peer, &status(1, true));
        assert_eq!(ledger.gate(&t1()), WindowGate::Pending);

        drop(pin);
        assert_eq!(ledger.gate(&dev()), WindowGate::Closed);
        assert_eq!(ledger.gate(&t1()), WindowGate::Open, "it did not close");
        ledger.update(&peer, &status(2, false));
        assert_eq!(ledger.gate(&t1()), WindowGate::Closed);
    }

    #[test]
    fn a_pin_is_released_on_every_way_out() {
        fn handback(ledger: &Arc<WindowLedger>, way: u8) -> Result<(), ()> {
            let _pin = ledger.pin([dev()]);
            assert_eq!(ledger.gate(&dev()), WindowGate::Pending);
            match way {
                0 => return Ok(()),
                1 => Err(())?,
                2 => panic!("on purpose"),
                _ => {}
            }
            Ok(())
        }
        // No window state was ever reported: closed.
        let ledger = WindowLedger::new();
        let _ticket = ledger.register(&dev(), "b1", (1280, 800));
        for way in 0..4 {
            let outcome = {
                let ledger = Arc::clone(&ledger);
                thread::spawn(move || handback(&ledger, way)).join()
            };
            assert_eq!(outcome.is_err(), way == 2);
            assert_eq!(ledger.gate(&dev()), WindowGate::Closed, "way {way}");
        }
    }

    #[test]
    fn a_pin_from_before_a_new_generation_or_a_reset_has_no_effect() {
        let (ledger, _old) = running(&dev());
        let pin = ledger.pin([dev()]);
        let _new = ledger.register(&dev(), "b2", (1280, 800));
        begin_open(&ledger, &dev()).unwrap();
        drop(pin);
        assert_eq!(ledger.gate(&dev()), WindowGate::Pending);

        let pin = ledger.pin([dev()]);
        ledger.reset(&dev());
        assert_eq!(ledger.gate(&dev()), WindowGate::Closed);
        begin_open(&ledger, &dev()).unwrap();
        drop(pin);
        assert_eq!(ledger.gate(&dev()), WindowGate::Pending);
    }

    // ---- History.

    #[test]
    fn a_workspace_window_is_recorded_field_by_field() {
        let (ledger, ticket) = running(&dev());
        let records = collect(&ledger);
        begin_open(&ledger, &dev()).unwrap();
        ledger.update(&ticket, &receipt(1, true, 1, true));
        ledger.update(&ticket, &event("close", "window", 2, false));
        assert_eq!(
            written(&ledger, &records),
            vec![OplogEntry {
                session: "ui:window".to_string(),
                actor: Actor::User,
                method: "env.window".to_string(),
                target: "dev".to_string(),
                params_sha256: crate::oplog::sha256_hex(br#"{"cause":"window","kind":"close"}"#),
                summary: "window closed (close button)".to_string(),
                result: "ok".to_string(),
                duration_ms: 0,
                job: None,
            }]
        );
    }

    #[test]
    fn a_target_window_is_recorded_under_its_workspace() {
        let (ledger, ticket) = running(&t1());
        let records = collect(&ledger);
        let close = WindowRequest::CloseFor(CloseReason::Handback);
        ledger.begin(&t1(), close, NOW).unwrap();
        // There never was an `open`: Chinese.
        ledger.update(&ticket, &event("close", "system", 1, false));
        ledger.update(&ticket, &receipt(1, true, 1, false));
        begin_open(&ledger, &t1()).unwrap();
        ledger.update(&ticket, &receipt(2, true, 2, true));
        ledger.begin(&t1(), close, NOW).unwrap();
        ledger.update(&ticket, &event("close", "system", 3, false));

        let expected = |summary: &str| OplogEntry {
            session: "system".to_string(),
            actor: Actor::System,
            method: "target.window".to_string(),
            target: "dev".to_string(),
            params_sha256: crate::oplog::sha256_hex(br#"{"cause":"system","kind":"close"}"#),
            summary: summary.to_string(),
            result: "ok".to_string(),
            duration_ms: 0,
            job: None,
        };
        assert_eq!(
            written(&ledger, &records),
            vec![
                expected("t1: 窗口关闭了（交还）"),
                expected("t1: window closed (handback)")
            ]
        );
    }

    #[test]
    fn every_kind_has_its_sentence_in_both_languages_and_in_order() {
        let (ledger, ticket) = running(&dev());
        let records = collect(&ledger);
        let mut typed = event("typed", "window", 3, true);
        typed["chars"] = json!(312);
        let mut cancelled = event("type_cancelled", "window", 3, true);
        cancelled["chars"] = json!(40);
        let lines = [
            event("open", "window", 1, true),
            event("fullscreen_enter", "window", 2, true),
            event("fullscreen_exit", "system", 3, true),
            typed,
            cancelled,
            event("close", "system", 4, false),
        ];
        for (id, lang) in [(1, Lang::Zh), (2, Lang::En)] {
            ledger
                .begin(&dev(), WindowRequest::Open(lang), NOW)
                .unwrap();
            ledger.update(&ticket, &receipt(id, true, 0, false));
            for line in &lines {
                ledger.update(&ticket, line);
            }
        }
        assert_eq!(
            summaries(&ledger, &records),
            [
                "窗口打开了",
                "进入全屏",
                "退出全屏",
                "敲入了 312 个字符",
                "敲入 40 个字符后取消",
                "窗口关闭了（由运行时收起）",
                "window opened",
                "fullscreen entered",
                "fullscreen left",
                "typed 312 characters",
                "typing cancelled after 40 characters",
                "window closed (by the runtime)",
            ]
        );
    }

    #[test]
    fn a_close_by_the_runtime_says_why_and_an_open_forgets_it() {
        let (ledger, ticket) = running(&dev());
        let records = collect(&ledger);
        let mut id = 0;
        for reason in [
            CloseReason::Handback,
            CloseReason::Checkpoint,
            CloseReason::Diff,
            CloseReason::Restore,
            CloseReason::Reset,
            CloseReason::Stop,
        ] {
            begin_open(&ledger, &dev()).unwrap();
            ledger.update(&ticket, &receipt(id + 1, true, 1, true));
            ledger
                .begin(&dev(), WindowRequest::CloseFor(reason), NOW)
                .unwrap();
            ledger.update(&ticket, &event("close", "system", 2, false));
            ledger.update(&ticket, &receipt(id + 2, true, 2, false));
            id += 2;
        }
        begin_open(&ledger, &dev()).unwrap();
        ledger.update(&ticket, &event("close", "system", 3, false));
        assert_eq!(
            summaries(&ledger, &records),
            [
                "window closed (handback)",
                "window closed (checkpoint)",
                "window closed (comparing changes)",
                "window closed (restore)",
                "window closed (reset)",
                "window closed (machine stopping)",
                "window closed (by the runtime)",
            ]
        );
    }

    /// A program that drew the window and is gone (contract MV item 14, on a
    /// Linux host): the history says why the window went, once.
    #[test]
    fn a_window_whose_program_ended_is_closed_and_the_history_says_so() {
        let (ledger, own) = running(&dev());
        let peer = ledger.register(&t1(), "b2", (1280, 800));
        let records = collect(&ledger);
        for (key, ticket, lang) in [(dev(), &own, Lang::Zh), (t1(), &peer, Lang::En)] {
            ledger.begin(&key, WindowRequest::Open(lang), NOW).unwrap();
            ledger.update(ticket, &event("open", "app", 1, true));
            ledger.update(ticket, &receipt(1, true, 1, true));
            assert!(ledger.snapshot(&key).unwrap().state.open);
            ledger.update(ticket, &event("fullscreen_exit", "program", 2, true));
            ledger.update(ticket, &event("close", "program", 3, false));
            assert!(!ledger.snapshot(&key).unwrap().state.open);
            assert!(ledger.enter_input(&key).is_ok(), "input may enter again");
        }
        let entry = |method: &str, summary: &str| OplogEntry {
            session: "system".to_string(),
            actor: Actor::System,
            method: method.to_string(),
            target: "dev".to_string(),
            params_sha256: params_sha256(&json!({"kind": "close", "cause": "program"})),
            summary: summary.to_string(),
            result: "ok".to_string(),
            duration_ms: 0,
            job: None,
        };
        assert_eq!(
            written(&ledger, &records),
            [
                entry("env.window", "窗口关闭了（画窗口的程序退出了）"),
                entry("target.window", "t1: window closed (its program ended)"),
            ]
        );
    }

    #[test]
    fn requests_and_resizes_leave_no_record_but_update_the_snapshot() {
        let (ledger, ticket) = running(&dev());
        ledger.update(&ticket, &event("open", "app", 1, true));
        ledger.update(&ticket, &event("fullscreen_enter", "app", 2, true));
        let mut resize = event("resize", "window", 3, true);
        ledger.update(&ticket, &resize);
        resize.as_object_mut().unwrap().remove("cause");
        resize["window"]["width"] = json!(1024);
        ledger.update(&ticket, &resize);
        assert_eq!(ledger.last_record(), 0);
        assert_eq!(ledger.snapshot(&dev()).unwrap().state.width, 1024);
    }

    #[test]
    fn records_from_before_the_log_are_kept_and_written_in_order() {
        let dir = Dir::new();
        let (ledger, ticket) = running(&dev());
        ledger.update(&ticket, &event("open", "window", 1, true));
        ledger.update(&ticket, &event("close", "window", 2, false));
        assert_eq!(ledger.last_record(), 2);
        assert!(!ledger.wait_record(2, LONG), "at once: nobody writes yet");

        let oplog = Arc::new(Oplog::open(dir.0.join("oplog")).unwrap());
        ledger.attach_oplog(Arc::clone(&oplog));
        assert!(ledger.wait_record(2, LONG));
        assert_eq!(oplog.last_seq(), 2);
        let mut text = String::new();
        for file in crate::oplog::list_files(oplog.dir()).unwrap() {
            text += &fs::read_to_string(file).unwrap();
        }
        let first = text.find("窗口打开了").unwrap();
        assert!(first < text.find("窗口关闭了（关闭按钮）").unwrap());
        // A second log is not taken.
        let other = collect(&ledger);
        ledger.update(&ticket, &event("open", "window", 3, true));
        assert!(ledger.wait_record(3, LONG));
        assert!(other.lock().unwrap().is_empty());
        assert_eq!(oplog.last_seq(), 3);
    }

    #[test]
    fn a_failed_write_is_counted_once_and_the_writer_goes_on() {
        let dir = Dir::new();
        let path = dir.0.join("oplog");
        let (ledger, ticket) = running(&dev());
        let oplog = Arc::new(Oplog::open(&path).unwrap());
        ledger.attach_oplog(Arc::clone(&oplog));
        // A file in the directory's place fails for every user.
        fs::remove_dir_all(&path).unwrap();
        fs::write(&path, "").unwrap();
        ledger.update(&ticket, &event("open", "window", 1, true));
        assert!(ledger.wait_record(1, LONG));
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        ledger.update(&ticket, &event("close", "window", 2, false));
        assert!(ledger.wait_record(2, LONG));
        assert_eq!(oplog.last_seq(), 1);
        assert_eq!(ledger.take_lost_records(), 1);
        assert_eq!(ledger.take_lost_records(), 0);
    }

    #[test]
    fn a_wait_for_a_record_ends_with_it_or_with_the_time() {
        let (ledger, ticket) = running(&dev());
        let (go, gate) = mpsc::channel::<()>();
        ledger.attach_history(move |_| gate.recv().map_err(|error| error.to_string()));
        assert!(ledger.wait_record(0, NOW), "nothing to wait for");
        ledger.update(&ticket, &event("open", "window", 1, true));
        ledger.update(&ticket, &event("close", "window", 2, false));
        assert!(!ledger.wait_record(1, SHORT));
        go.send(()).unwrap();
        assert!(ledger.wait_record(1, LONG));
        assert!(!ledger.wait_record(2, SHORT), "only the first is written");
        go.send(()).unwrap();
        assert!(ledger.wait_record(2, LONG));
    }

    #[test]
    fn the_drain_writes_what_is_queued_or_says_how_much_is_left() {
        let (ledger, ticket) = running(&dev());
        let records = collect(&ledger);
        ledger.update(&ticket, &event("open", "window", 1, true));
        assert_eq!(ledger.drain(LONG), 0);
        assert_eq!(records.lock().unwrap().len(), 1);

        let (ledger, ticket) = running(&dev());
        let (_go, gate) = mpsc::channel::<()>();
        ledger.attach_history(move |_| gate.recv().map_err(|error| error.to_string()));
        for seq in 1..4 {
            ledger.update(&ticket, &event("open", "window", seq, true));
        }
        assert_eq!(ledger.drain(SHORT), 3);

        let (ledger, ticket) = running(&dev());
        ledger.update(&ticket, &event("open", "window", 1, true));
        assert_eq!(ledger.drain(LONG), 1, "at once: there never was a log");
    }

    #[test]
    fn dropping_the_ledger_ends_the_writer_after_the_last_record() {
        let (ledger, ticket) = running(&dev());
        let records = collect(&ledger);
        ledger.update(&ticket, &event("open", "window", 1, true));
        let history = Arc::clone(&ledger.history);
        drop(ledger);
        let deadline = Instant::now() + LONG;
        while history.queue().writer != Writer::Ended {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(records.lock().unwrap().len(), 1);
    }
}
