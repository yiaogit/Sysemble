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
    About, AccessChannel, ApiError, DisplayMode, ErrorCode, FrameInfo, InputSink, Stage,
    StageReached, TargetCopyResult, TargetExecResult, TargetState, TargetStatusResult,
    TargetUiResult, TargetWaitResult, TextSource, UiLine,
};

use super::bench::{Bench, Clock, Refusal, Stopped};
use crate::target::wait::Condition;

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
    /// `exec` ran like this.
    Ran(TargetExecResult),
    /// `sha256` is this.
    Digest(String),
}

type Change = Box<dyn FnOnce(&mut State)>;
/// The answers queued for one method, each with the change it brings.
type Queue = VecDeque<(Reply, Option<Change>)>;

/// The target on the bench, as far as the executor can tell.
#[derive(Default)]
pub struct State {
    pub present: bool,
    pub running: bool,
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
            state: if state.running {
                TargetState::Running
            } else {
                TargetState::Stopped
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
        }))
    }

    fn remove(&self) -> Result<(), ApiError> {
        self.plain("remove", "remove".to_string())?;
        *self.state.borrow_mut() = State::default();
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
        self.state.borrow_mut().running = false;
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
