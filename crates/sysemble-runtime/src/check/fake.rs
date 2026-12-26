//! A bench that answers from a script, and a clock that does not wait: what
//! the executor's tests run on. No emulator, no workspace.
//!
//! Without a script the bench behaves like a target that simply works:
//! `start_new` makes it run, `cut_power` stops it, a wait comes true on the
//! serial port at once, a command exits 0 with no output. A test queues the
//! answers that matter to it with [`FakeBench::on`]; each call takes the next
//! answer queued for its method, and may change the target's state as it
//! does.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use sysemble_api::{
    About, AccessChannel, ApiError, AuditStep, DisplayMode, ErrorCode, FrameInfo, InputSink,
    LinkConditions, Stage, StageReached, TargetCopyResult, TargetExecResult, TargetState,
    TargetStatusResult, TargetUiResult, TargetWaitResult, TextSource, UiLine,
};

use super::bench::{
    Bench, Clock, ClockChange, LinkChange, Probe, ProbeOutcome, Refusal, Rig, Stopped,
};
use crate::audit::Look;
use crate::target::wait::{Condition, Sight};

/// One scripted answer.
pub enum Reply {
    /// The call succeeds the way an unscripted one would.
    Fine,
    /// The call fails with this error.
    Error(ApiError),
    /// The call fails with this error, which is about this.
    Refused(ApiError, About),
    /// The caller stopped wanting the result (`wait` and `input`).
    NotWanted,
    /// `wait` comes true like this.
    Hit(TargetWaitResult),
    /// `wait` has no more time, having seen this of the screen last.
    OutOfTime(Sight),
    /// `exec` ran like this.
    Ran(TargetExecResult),
    /// `sha256` is this.
    Digest(String),
    /// `look_at_disk` came to this.
    Looked(Box<Look>),
    /// `keep_look` put the report here.
    Kept(String),
}

type Change = Box<dyn FnOnce(&mut State)>;
/// The answers queued for one method, each with the change it brings.
type Queue = VecDeque<(Reply, Option<Change>)>;

/// The target on the bench, as far as the executor can tell.
#[derive(Default)]
pub struct State {
    pub present: bool,
    pub running: bool,
    /// Held by its emulator after the storage filled up.
    pub paused: bool,
    /// Its interfaces, by network: unplugged, and the conditions set.
    pub links: BTreeMap<String, (bool, Option<LinkConditions>)>,
    pub disk_errors: Vec<u32>,
    /// The memory of its definition.
    pub memory_mb: u64,
    /// What the balloon was asked for, and where it is.
    pub balloon_goal: Option<u64>,
    pub balloon_actual: Option<u64>,
    /// How far the balloon moves each time it is read; `Some(0)`: it does
    /// not move at all (no driver in the target). `None`: it is there at
    /// once.
    pub balloon_step: Option<u64>,
    /// The clock offset it has, or will be created with.
    pub clock_offset_ms: i64,
    pub stages: Vec<StageReached>,
    pub serial: Vec<String>,
    pub screen_mode: Option<DisplayMode>,
    pub screen: Vec<String>,
    pub serial_offset: Option<u64>,
}

#[derive(Default)]
pub struct FakeBench {
    state: RefCell<State>,
    script: RefCell<BTreeMap<&'static str, Queue>>,
    calls: RefCell<Vec<String>>,
    /// What the executor told the bench about where it was, in order. Kept
    /// apart from `calls`: these are not things done to the target.
    told: RefCell<Vec<String>>,
    /// The frames to hand back for a step, by (run, index).
    frames: RefCell<BTreeMap<(u32, u32), Vec<u32>>>,
    /// What to say when asked whether the emulator was killed for lack of
    /// memory, and how often that was asked.
    shortage: RefCell<Option<String>>,
    asked_about_memory: std::cell::Cell<u32>,
}

pub fn error(code: ErrorCode, message: &str) -> ApiError {
    ApiError::new(code, message)
}

pub fn stage(stage: Stage, source: TextSource) -> StageReached {
    StageReached {
        stage,
        source,
        at: "2026-12-05T00:00:00.000Z".to_string(),
        rule: "test".to_string(),
        line: format!("{} seen", stage.as_str()),
    }
}

pub fn ran(exit_code: i32, stdout: &str) -> TargetExecResult {
    TargetExecResult {
        exit_code,
        stdout: stdout.to_string(),
        stderr: String::new(),
        stdout_dropped_bytes: 0,
        stderr_dropped_bytes: 0,
        duration_ms: 5,
        channel: AccessChannel::Ssh,
    }
}

pub fn hit(source: TextSource, line: Option<&str>, stage: Option<Stage>) -> TargetWaitResult {
    TargetWaitResult {
        source,
        line: line.map(str::to_string),
        frame_digest: None,
        stage,
        waited_ms: 1200,
    }
}

impl FakeBench {
    pub fn new() -> FakeBench {
        FakeBench::default()
    }

    /// Queue the answer to the next unanswered call of `method`.
    pub fn on(&self, method: &'static str, reply: Reply) -> &FakeBench {
        self.script
            .borrow_mut()
            .entry(method)
            .or_default()
            .push_back((reply, None));
        self
    }

    /// Like [`on`](Self::on), changing the target's state as the call is
    /// answered.
    pub fn on_with(
        &self,
        method: &'static str,
        reply: Reply,
        change: impl FnOnce(&mut State) + 'static,
    ) -> &FakeBench {
        self.script
            .borrow_mut()
            .entry(method)
            .or_default()
            .push_back((reply, Some(Box::new(change))));
        self
    }

    /// Change the target directly.
    pub fn set(&self, change: impl FnOnce(&mut State)) -> &FakeBench {
        change(&mut self.state.borrow_mut());
        self
    }

    /// What the executor has told the bench: `began r.i`, `ended r.i <how>`,
    /// `run-ended r`.
    pub fn told(&self) -> Vec<String> {
        self.told.borrow().clone()
    }

    /// From now on the bench says the emulator was killed for lack of
    /// memory, in these words.
    pub fn set_shortage(&self, words: &str) -> &FakeBench {
        *self.shortage.borrow_mut() = Some(words.to_string());
        self
    }

    /// How often the executor asked about memory.
    pub fn asked_about_memory(&self) -> u32 {
        self.asked_about_memory.get()
    }

    /// The frames kept for step `index` of execution `run`.
    pub fn set_frames(&self, run: u32, index: u32, frames: Vec<u32>) -> &FakeBench {
        self.frames.borrow_mut().insert((run, index), frames);
        self
    }

    /// The calls made so far, each as `method` or `method(arguments)`.
    pub fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }

    pub fn running(&self) -> bool {
        self.state.borrow().running
    }

    pub fn present(&self) -> bool {
        self.state.borrow().present
    }

    fn take(&self, method: &'static str, call: String) -> Reply {
        self.calls.borrow_mut().push(call);
        let next = self
            .script
            .borrow_mut()
            .get_mut(method)
            .and_then(VecDeque::pop_front);
        match next {
            Some((reply, change)) => {
                if let Some(change) = change {
                    change(&mut self.state.borrow_mut());
                }
                reply
            }
            None => Reply::Fine,
        }
    }

    fn plain(&self, method: &'static str, call: String) -> Result<(), ApiError> {
        match self.take(method, call) {
            Reply::Fine => Ok(()),
            Reply::Error(error) | Reply::Refused(error, _) => Err(error),
            _ => panic!("the script has an answer for `{method}` that it cannot give"),
        }
    }

    fn refusal(&self, method: &'static str, reply: Reply) -> Result<(), Refusal> {
        match reply {
            Reply::Fine => Ok(()),
            Reply::Error(error) => Err(Refusal::from(error)),
            Reply::Refused(error, about) => Err(Refusal { error, about }),
            _ => panic!("the script has an answer for `{method}` that it cannot give"),
        }
    }
}

impl Bench for FakeBench {
    fn status(&self) -> Result<Option<TargetStatusResult>, ApiError> {
        self.plain("status", "status".to_string())?;
        let state = self.state.borrow();
        if !state.present {
            return Ok(None);
        }
        Ok(Some(TargetStatusResult {
            state: match (state.running, state.paused) {
                (true, true) => TargetState::Paused,
                (true, false) => TargetState::Running,
                _ => TargetState::Stopped,
            },
            exit_code: None,
            stopped_at: None,
            started_at: "2026-12-05T00:00:00.000Z".to_string(),
            stages: state.stages.clone(),
            display_mode: state.screen_mode.unwrap_or(DisplayMode::Text),
            last_frame_at: None,
            access: Some(AccessChannel::Ssh),
            checkpoints: Vec::new(),
            paused_reason: None,
            interfaces: Vec::new(),
            disk_errors: Vec::new(),
            balloon: None,
            clock_offset_ms: None,
            backend: sysemble_api::TargetBackend::Emulated,
            peer: None,
            window: None,
            forwards: Vec::new(),
            suspend: None,
            warnings: Vec::new(),
        }))
    }

    fn remove(&self) -> Result<(), ApiError> {
        self.plain("remove", "remove".to_string())?;
        let memory_mb = self.state.borrow().memory_mb;
        let balloon_step = self.state.borrow().balloon_step;
        *self.state.borrow_mut() = State {
            memory_mb,
            balloon_step,
            ..State::default()
        };
        Ok(())
    }

    fn start_new(&self) -> Result<(), ApiError> {
        self.plain("start_new", "start_new".to_string())?;
        let mut state = self.state.borrow_mut();
        state.present = true;
        state.running = true;
        Ok(())
    }

    fn start_again(&self) -> Result<(), ApiError> {
        self.plain("start_again", "start_again".to_string())?;
        let mut state = self.state.borrow_mut();
        state.running = true;
        state.stages.clear();
        state.serial.clear();
        Ok(())
    }

    fn cut_power(&self) -> Result<(), ApiError> {
        self.plain("cut_power", "cut_power".to_string())?;
        let mut state = self.state.borrow_mut();
        state.running = false;
        state.paused = false;
        // Its interfaces and balloon went with the emulator.
        state.links.clear();
        state.disk_errors.clear();
        state.balloon_goal = None;
        state.balloon_actual = None;
        Ok(())
    }

    fn wait(
        &self,
        condition: &Condition,
        limit: Option<Duration>,
        wanted: &dyn Fn() -> bool,
    ) -> Result<TargetWaitResult, Stopped> {
        let (what, default) = match condition {
            Condition::Serial(text) => (
                format!("serial {text:?}"),
                hit(TextSource::Serial, Some(text), None),
            ),
            Condition::Text(text) => (
                format!("text {text:?}"),
                hit(TextSource::Textbuf, Some(text), None),
            ),
            Condition::Stage(stage) => (
                format!("stage {}", stage.as_str()),
                hit(TextSource::Serial, None, Some(*stage)),
            ),
        };
        let limit = limit.map_or("default".to_string(), |limit| limit.as_secs().to_string());
        match self.take("wait", format!("wait({what}, {limit})")) {
            Reply::Fine if !wanted() => Err(Stopped::NotWanted),
            Reply::Fine => Ok(default),
            Reply::Hit(hit) => Ok(hit),
            Reply::Error(error) | Reply::Refused(error, _) => Err(Stopped::Failed(error)),
            Reply::NotWanted => Err(Stopped::NotWanted),
            Reply::OutOfTime(sight) => Err(Stopped::OutOfTime(
                ApiError::new(
                    ErrorCode::SysembleTimeout,
                    format!("waited 9 s and did not see {what}\n--- where things stand ---"),
                ),
                sight,
            )),
            _ => panic!("the script has an answer for `wait` that it cannot give"),
        }
    }

    fn serial_has(&self, text: &str) -> Result<Option<String>, ApiError> {
        self.plain("serial_has", format!("serial_has({text:?})"))?;
        Ok(self
            .state
            .borrow()
            .serial
            .iter()
            .find(|line| line.contains(text))
            .cloned())
    }

    fn screen(&self) -> Result<TargetUiResult, ApiError> {
        self.plain("screen", "screen".to_string())?;
        let state = self.state.borrow();
        let mode = state.screen_mode.unwrap_or(DisplayMode::Text);
        Ok(TargetUiResult {
            mode,
            source: if mode == DisplayMode::Text {
                TextSource::Textbuf
            } else {
                TextSource::Ocr
            },
            lines: state
                .screen
                .iter()
                .enumerate()
                .map(|(index, text)| UiLine {
                    text: text.clone(),
                    cell: None,
                    id: index as u32 + 1,
                })
                .collect(),
            omitted_lines: 0,
            frame: FrameInfo {
                digest: "0".repeat(64),
                width: 720,
                height: 400,
                taken_at: "2026-12-05T00:00:00.000Z".to_string(),
            },
            note: None,
        })
    }

    fn input(
        &self,
        text: Option<&str>,
        keys: &[String],
        to: InputSink,
        _wanted: &dyn Fn() -> bool,
    ) -> Result<(), Stopped> {
        match self.take("input", format!("input({text:?}, {keys:?}, {to:?})")) {
            Reply::Fine => Ok(()),
            Reply::Error(error) | Reply::Refused(error, _) => Err(Stopped::Failed(error)),
            Reply::NotWanted => Err(Stopped::NotWanted),
            _ => panic!("the script has an answer for `input` that it cannot give"),
        }
    }

    fn exec(&self, command: &str, timeout: Duration) -> Result<TargetExecResult, Refusal> {
        match self.take("exec", format!("exec({command:?}, {})", timeout.as_secs())) {
            Reply::Ran(ran) => Ok(ran),
            other => self.refusal("exec", other).map(|()| ran(0, "")),
        }
    }

    fn put(&self, src: &str, to: &str, timeout: Duration) -> Result<TargetCopyResult, Refusal> {
        let reply = self.take("put", format!("put({src}, {to}, {})", timeout.as_secs()));
        self.refusal("put", reply).map(|()| TargetCopyResult {
            bytes: 12,
            sha256: "a".repeat(64),
        })
    }

    fn get(&self, from: &str, dst: &str, timeout: Duration) -> Result<TargetCopyResult, Refusal> {
        let reply = self.take("get", format!("get({from}, {dst}, {})", timeout.as_secs()));
        self.refusal("get", reply).map(|()| TargetCopyResult {
            bytes: 12,
            sha256: "a".repeat(64),
        })
    }

    fn sha256(&self, path: &str, timeout: Duration) -> Result<String, Refusal> {
        match self.take("sha256", format!("sha256({path}, {})", timeout.as_secs())) {
            Reply::Digest(digest) => Ok(digest),
            other => self.refusal("sha256", other).map(|()| "0".repeat(64)),
        }
    }

    fn serial_offset(&self) -> Option<u64> {
        self.state.borrow().serial_offset
    }

    fn memory_mb(&self) -> u64 {
        self.state.borrow().memory_mb
    }

    fn link(&self, net: &str, change: &LinkChange) -> Result<Vec<String>, ApiError> {
        self.plain("link", format!("link({net}, {change:?})"))?;
        let mut state = self.state.borrow_mut();
        if !state.running {
            return Err(error(
                ErrorCode::SysembleTargetExited,
                "the target is not running",
            ));
        }
        let entry = state.links.entry(net.to_string()).or_insert((false, None));
        match change {
            LinkChange::Set(conditions) => entry.1 = Some(conditions.clone()),
            LinkChange::Clear => entry.1 = None,
            LinkChange::Unplug => entry.0 = true,
            LinkChange::Plug => entry.0 = false,
        }
        Ok(vec![format!(
            "unplugged {} conditions {}",
            entry.0,
            entry.1.is_some()
        )])
    }

    fn disk_error(&self, disk: u32, on: bool) -> Result<Vec<String>, ApiError> {
        self.plain("disk_error", format!("disk_error({disk}, {on})"))?;
        let mut state = self.state.borrow_mut();
        if !state.running {
            return Err(error(
                ErrorCode::SysembleTargetExited,
                "the target is not running",
            ));
        }
        state.disk_errors.retain(|other| *other != disk);
        if on {
            state.disk_errors.push(disk);
        }
        Ok(vec![format!("disk {disk} on {on}")])
    }

    fn balloon(&self, mb: Option<u64>) -> Result<u64, ApiError> {
        self.plain("balloon", format!("balloon({mb:?})"))?;
        let mut state = self.state.borrow_mut();
        if !state.running {
            return Err(error(
                ErrorCode::SysembleTargetExited,
                "the target is not running",
            ));
        }
        let full = state.memory_mb;
        let actual = state.balloon_actual.unwrap_or(full);
        match mb {
            Some(goal) => {
                state.balloon_goal = Some(goal);
                state.balloon_actual = Some(actual);
                Ok(actual)
            }
            None => {
                let goal = state.balloon_goal.unwrap_or(full);
                let moved = match state.balloon_step {
                    None => goal,
                    Some(step) if actual > goal => actual.saturating_sub(step).max(goal),
                    Some(step) => (actual + step).min(goal),
                };
                state.balloon_actual = Some(moved);
                Ok(moved)
            }
        }
    }

    fn clock(&self, change: &ClockChange) -> Result<i64, ApiError> {
        self.plain("clock", format!("clock({change:?})"))?;
        let mut state = self.state.borrow_mut();
        if state.running {
            return Err(error(ErrorCode::SysembleBusy, "the target is running"));
        }
        state.clock_offset_ms = match change {
            // The stand-in's "now" is the epoch.
            ClockChange::To(to) => sysemble_api::parse_utc_seconds(to).unwrap_or(0) * 1000,
            ClockChange::By(seconds) => state.clock_offset_ms + seconds * 1000,
        };
        Ok(state.clock_offset_ms)
    }

    fn out_of_memory(&self) -> Option<String> {
        self.asked_about_memory
            .set(self.asked_about_memory.get() + 1);
        self.shortage.borrow().clone()
    }

    fn step_began(&self, run: u32, index: u32, _kind: sysemble_api::StepKind) {
        self.told.borrow_mut().push(format!("began {run}.{index}"));
    }

    fn step_ended(&self, run: u32, index: u32, outcome: sysemble_api::Outcome) -> Vec<u32> {
        let how = match (outcome.verdict, outcome.reason) {
            (sysemble_api::Verdict::Pass, _) => "pass".to_string(),
            (sysemble_api::Verdict::Fail, _) => "fail".to_string(),
            (_, reason) => format!("{reason:?}"),
        };
        self.told
            .borrow_mut()
            .push(format!("ended {run}.{index} {how}"));
        self.frames
            .borrow()
            .get(&(run, index))
            .cloned()
            .unwrap_or_default()
    }

    fn run_ended(&self, run: u32) {
        self.told.borrow_mut().push(format!("run-ended {run}"));
    }

    fn look_at_disk(
        &self,
        _step: &AuditStep,
        _wanted: &dyn Fn() -> bool,
    ) -> Result<Look, ApiError> {
        match self.take("look_at_disk", "look_at_disk".to_string()) {
            Reply::Looked(look) => Ok(*look),
            Reply::Error(error) => Err(error),
            _ => panic!("the script does not say what is on the disk"),
        }
    }

    fn keep_look(&self, _look: &Look, report: Option<&[u8]>) -> std::io::Result<Option<String>> {
        match self.take(
            "keep_look",
            format!("keep_look(report: {})", report.is_some()),
        ) {
            Reply::Kept(file) => Ok(report.map(|_| file)),
            Reply::Error(error) => Err(std::io::Error::other(error.message)),
            _ => Ok(None),
        }
    }
}

/// The benches of several targets and a pretend probe: the rig of a
/// `check/v2` definition, for tests.
#[derive(Default)]
pub struct FakeRig {
    pub benches: BTreeMap<String, FakeBench>,
    /// What the probe answers, by `net address:port`; unscripted: open.
    probes: RefCell<BTreeMap<String, Result<Probe, ApiError>>>,
    /// What the executor did to the rig, in order.
    told: RefCell<Vec<String>>,
    /// The next `begin_run` fails with this.
    fail_begin: RefCell<Option<ApiError>>,
    shortage: RefCell<Option<String>>,
}

impl FakeRig {
    /// A rig with a bench for each name, each with `memory_mb`.
    pub fn of(names: &[&str], memory_mb: u64) -> FakeRig {
        let rig = FakeRig::default();
        let mut rig = rig;
        for name in names {
            let bench = FakeBench::new();
            bench.set(|state| state.memory_mb = memory_mb);
            rig.benches.insert(name.to_string(), bench);
        }
        rig
    }

    pub fn get(&self, name: &str) -> &FakeBench {
        &self.benches[name]
    }

    pub fn answer(&self, net: &str, address: &str, port: u16, answer: Result<Probe, ApiError>) {
        self.probes
            .borrow_mut()
            .insert(format!("{net} {address}:{port}"), answer);
    }

    pub fn fail_next_begin(&self, error: ApiError) {
        *self.fail_begin.borrow_mut() = Some(error);
    }

    pub fn set_shortage(&self, words: &str) {
        *self.shortage.borrow_mut() = Some(words.to_string());
    }

    pub fn told(&self) -> Vec<String> {
        self.told.borrow().clone()
    }
}

impl Rig for FakeRig {
    fn bench(&self, name: &str) -> Option<&dyn Bench> {
        self.benches.get(name).map(|bench| bench as &dyn Bench)
    }

    fn begin_run(&self, run: u32) -> Result<(), ApiError> {
        self.told.borrow_mut().push(format!("begin {run}"));
        if let Some(error) = self.fail_begin.borrow_mut().take() {
            return Err(error);
        }
        for bench in self.benches.values() {
            bench.remove()?;
        }
        Ok(())
    }

    fn probe(
        &self,
        net: &str,
        address: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<Probe, ApiError> {
        let key = format!("{net} {address}:{port}");
        self.told
            .borrow_mut()
            .push(format!("probe {key} {}", timeout.as_secs()));
        self.probes.borrow().get(&key).cloned().unwrap_or(Ok(Probe {
            outcome: ProbeOutcome::Open,
            elapsed_ms: 3,
        }))
    }

    fn out_of_memory(&self) -> Option<String> {
        self.shortage.borrow().clone()
    }

    fn step_began(&self, run: u32, index: u32, _kind: sysemble_api::StepKind, target: &str) {
        self.told
            .borrow_mut()
            .push(format!("began {run}.{index} {target}"));
    }

    fn run_ended(&self, run: u32) {
        self.told.borrow_mut().push(format!("run-ended {run}"));
    }
}

/// A clock whose time passes only when somebody sleeps.
#[derive(Default)]
pub struct FakeClock {
    passed: RefCell<Duration>,
    /// Every sleep, in order.
    pub slept: RefCell<Vec<Duration>>,
}

impl FakeClock {
    pub fn new() -> FakeClock {
        FakeClock::default()
    }
}

impl Clock for FakeClock {
    fn now(&self) -> String {
        format!("T+{:.3}", self.passed.borrow().as_secs_f64())
    }

    fn elapsed(&self) -> Duration {
        *self.passed.borrow()
    }

    fn sleep(&self, duration: Duration) {
        *self.passed.borrow_mut() += duration;
        self.slept.borrow_mut().push(duration);
    }
}
