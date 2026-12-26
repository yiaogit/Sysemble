//! The six kinds of step and the six kinds of assertion: what each does on
//! the bench and what its answer means (contract L9, N9; design 0013 §2.3,
//! §10.4).
//!
//! An error from the bench is never judged here. It goes to
//! [`outcome_of_error`] with what the step was doing; the tables of the
//! contract live there.

use std::time::Duration;

use sysemble_api::{
    outcome_of_error, About, ApiError, AssertKind, AssertStep, BalloonRelease, CheckStep,
    ClockFault, CopyStep, DiskErrorFault, DisplayMode, FaultKind, FaultRecord, FaultStep,
    InputSink, InputStep, LinkFault, MemoryFault, Outcome, PlugFault, PortCheck, PortExpect,
    ProbeRecord, Reason, StepAction, StepProbe, TargetState, TextSource, WaitStep,
    BALLOON_DEFAULT_TIMEOUT_S, BALLOON_TOLERANCE_MB, PORT_DEFAULT_TIMEOUT_S,
    POWER_CUT_DEFAULT_TIMEOUT_S,
};

use super::bench::{Bench, Clock, ClockChange, LinkChange, ProbeOutcome, Refusal, Rig, Stopped};
use crate::target::wait::{Condition, Sight};

/// `copy`, `assert exec` and `assert file_sha256` when the definition names
/// no limit (L9). `assert file_sha256` cannot name one.
pub const REACH_DEFAULT: Duration = Duration::from_secs(60);
/// How often a power cut that is waiting for its moment looks whether the
/// target is still there, and whether anybody still wants the run; and how
/// often a balloon is read while it is on its way (contract N7.3).
const FAULT_LOOK: Duration = Duration::from_secs(1);

/// What one step came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub outcome: Outcome,
    /// One sentence for a person.
    pub detail: Option<String>,
    /// The source the result rests on, for the steps that read text.
    pub source: Option<TextSource>,
    /// The exit code of an `exec`.
    pub exit_code: Option<i32>,
    /// Something the reader of the whole result should know about this step.
    pub limitation: Option<String>,
    /// What a fault of `check/v2` read back (contract N11).
    pub fault: Option<FaultRecord>,
    /// What the probe of a port assertion saw.
    pub probe: Option<StepProbe>,
    /// The inventory an `sbom` step took.
    pub sbom: Option<sysemble_api::SbomRecord>,
    /// What an `audit` step found.
    pub audit: Option<sysemble_api::AuditRecord>,
}

impl Done {
    pub(super) fn of(outcome: Outcome, detail: impl Into<String>) -> Done {
        Done {
            outcome,
            detail: Some(detail.into()),
            source: None,
            exit_code: None,
            limitation: None,
            fault: None,
            probe: None,
            sbom: None,
            audit: None,
        }
    }

    fn pass(detail: impl Into<String>) -> Done {
        Done::of(Outcome::PASS, detail)
    }

    fn fail(detail: impl Into<String>) -> Done {
        Done::of(Outcome::FAIL, detail)
    }

    pub(super) fn inconclusive(reason: Reason, detail: impl Into<String>) -> Done {
        Done::of(Outcome::inconclusive(reason), detail)
    }

    fn from(mut self, source: TextSource) -> Done {
        self.source = Some(source);
        self
    }

    fn with_fault(mut self, kind: FaultKind, readback: Vec<String>) -> Done {
        self.fault = Some(FaultRecord {
            kind,
            readback,
            released: None,
        });
        self
    }

    /// The step that was running when the run was cancelled.
    pub fn cancelled() -> Done {
        Done::inconclusive(Reason::Cancelled, "cancelled while this step was running")
    }
}

/// An error of the bench, turned into the step's result by the table.
fn by_the_table(action: StepAction, error: &ApiError, about: About) -> Done {
    Done::of(
        outcome_of_error(action, error.code, about),
        error.message.clone(),
    )
}

pub(super) fn refused(action: StepAction, refusal: &Refusal) -> Done {
    by_the_table(action, &refusal.error, refusal.about)
}

fn stopped(action: StepAction, end: &Stopped) -> Done {
    match end {
        Stopped::Failed(error) | Stopped::OutOfTime(error, _) => {
            by_the_table(action, error, About::Other)
        }
        Stopped::NotWanted => Done::cancelled(),
    }
}

/// Whether one of these stages rests on more than text recognition.
fn told_exactly(stages: &[sysemble_api::StageReached]) -> bool {
    stages.iter().any(|stage| stage.source != TextSource::Ocr)
}

/// Whether the emulator is there: running, or held by it after its storage
/// filled up (contract N7.2: `paused`; the faults still reach it).
fn alive(state: TargetState) -> bool {
    matches!(state, TargetState::Running | TargetState::Paused)
}

fn seconds(duration: Duration) -> String {
    format!("{:.1} s", duration.as_secs_f64())
}

/// What the executor has in hand while it runs a step.
pub struct Hands<'a> {
    /// Every target of the definition, and the networks.
    pub rig: &'a dyn Rig,
    /// The target the step acts on.
    pub bench: &'a dyn Bench,
    pub clock: &'a dyn Clock,
    /// Whether the run is still wanted. `false` once it has been cancelled.
    pub wanted: &'a dyn Fn() -> bool,
}

impl Hands<'_> {
    pub fn step(&self, step: &CheckStep) -> Done {
        match step {
            CheckStep::Boot(_) => self.boot(),
            CheckStep::Wait(wait) => self.wait(wait),
            CheckStep::Input(input) => self.input(input),
            CheckStep::Copy(copy) => self.copy(copy),
            CheckStep::Fault(fault) => self.fault(fault),
            CheckStep::Assert(assert) => self.assert(assert),
            CheckStep::Sbom(sbom) => super::inventory_step::run(self, sbom),
            CheckStep::Audit(audit) => super::audit_step::run(self, audit),
        }
    }

    /// `boot`: the target is running afterwards. Waits for no stage.
    fn boot(&self) -> Done {
        let started = match self.bench.status() {
            Err(error) => return by_the_table(StepAction::Boot, &error, About::Other),
            Ok(None) => self
                .bench
                .start_new()
                .map(|()| "created from the definition and started"),
            Ok(Some(status)) if alive(status.state) => return Done::pass("already running"),
            Ok(Some(_)) => self
                .bench
                .start_again()
                .map(|()| "started again on the disks it had"),
        };
        match started {
            Ok(what) => Done::pass(what),
            Err(error) => by_the_table(StepAction::Boot, &error, About::Other),
        }
    }

    /// `wait`: synchronise. An approximate source is good enough for that,
    /// and is noted.
    fn wait(&self, wait: &WaitStep) -> Done {
        let condition = match (&wait.serial, &wait.text, wait.stage) {
            (Some(text), None, None) => Condition::Serial(text.clone()),
            (None, Some(text), None) => Condition::Text(text.clone()),
            (None, None, Some(stage)) => Condition::Stage(stage),
            _ => {
                return Done::inconclusive(
                    Reason::ToolError,
                    "a wait with not exactly one condition reached the executor",
                )
            }
        };
        let limit = wait.timeout.map(Duration::from_secs);
        match self.bench.wait(&condition, limit, self.wanted) {
            Ok(hit) => {
                let waited = seconds(Duration::from_millis(hit.waited_ms));
                let what = match (&hit.line, hit.stage) {
                    (Some(line), _) => format!("saw {line:?} after {waited}"),
                    (None, Some(stage)) => format!("reached {} after {waited}", stage.as_str()),
                    (None, None) => format!("came true after {waited}"),
                };
                let mut done = Done::pass(what).from(hit.source);
                if hit.source == TextSource::Ocr {
                    done.limitation = Some(
                        "this wait was satisfied by text recognition, which is approximate"
                            .to_string(),
                    );
                }
                done
            }
            Err(Stopped::OutOfTime(error, sight)) => self.waited_in_vain(&condition, &error, sight),
            Err(end) => stopped(StepAction::Wait, &end),
        }
    }

    /// Not seen in time. That is a `fail` when what was waited for would have
    /// been seen; what text recognition did not see proves nothing (L9,
    /// revision 13).
    fn waited_in_vain(&self, condition: &Condition, error: &ApiError, sight: Sight) -> Done {
        let in_vain = |reason: Reason, why: &str| {
            let (first, scene) = error
                .message
                .split_once('\n')
                .unwrap_or((&error.message, ""));
            Done::inconclusive(reason, format!("{first}; {why}\n{scene}"))
        };
        let read = match (condition, sight) {
            (Condition::Text(_), Sight::Nothing) => {
                return in_vain(
                    Reason::ToolError,
                    "not one picture of the screen could be had in that time",
                )
            }
            (Condition::Text(_), Sight::Picture(read)) => read,
            (Condition::Stage(_), Sight::Picture(read)) if self.nothing_exact_spoke() => read,
            _ => return by_the_table(StepAction::Wait, error, About::Other),
        };
        let made_of_it = match read {
            Ok(lines) if lines.is_empty() => "read nothing on it".to_string(),
            Ok(lines) => format!("read on it: {}", lines.join(" | ")),
            Err(why) => format!("did not work: {why}"),
        };
        in_vain(
            Reason::ApproximateOnly,
            &format!(
                "the screen is a picture, and not finding something on one proves nothing; text recognition {made_of_it}"
            ),
        )
        .from(TextSource::Ocr)
    }

    /// Neither the serial port nor a text screen has told of any stage in
    /// this boot.
    fn nothing_exact_spoke(&self) -> bool {
        matches!(self.bench.status(), Ok(Some(status)) if !told_exactly(&status.stages))
    }

    /// `input`: sent is all it promises.
    fn input(&self, input: &InputStep) -> Done {
        let keys: Vec<String> = input
            .key
            .as_ref()
            .map(|keys| keys.names().into_iter().map(str::to_string).collect())
            .unwrap_or_default();
        let to = input.to.unwrap_or(InputSink::Keyboard);
        match self
            .bench
            .input(input.text.as_deref(), &keys, to, self.wanted)
        {
            Ok(()) => Done::pass("sent"),
            Err(end) => stopped(StepAction::Input, &end),
        }
    }

    /// `copy`: one file in or out.
    fn copy(&self, copy: &CopyStep) -> Done {
        let timeout = copy.timeout.map_or(REACH_DEFAULT, Duration::from_secs);
        match (&copy.to, &copy.src, &copy.from, &copy.dst) {
            (Some(to), Some(src), None, None) => match self.bench.put(src, to, timeout) {
                Ok(moved) => Done::pass(format!(
                    "{} bytes into {to}, sha256 {}",
                    moved.bytes, moved.sha256
                )),
                Err(refusal) => refused(StepAction::CopyInto, &refusal),
            },
            (None, None, Some(from), Some(dst)) => match self.bench.get(from, dst, timeout) {
                Ok(moved) => Done::pass(format!(
                    "{} bytes out of {from}, sha256 {}",
                    moved.bytes, moved.sha256
                )),
                Err(refusal) => refused(StepAction::CopyOutOf, &refusal),
            },
            _ => Done::inconclusive(
                Reason::ToolError,
                "a copy with neither `to`/`src` nor `from`/`dst` reached the executor",
            ),
        }
    }

    /// Whether the target is running, as a step that needs it to be sees it.
    pub(super) fn running(&self, action: StepAction) -> Result<(), Box<Done>> {
        match self.bench.status() {
            Err(error) => Err(Box::new(by_the_table(action, &error, About::Other))),
            Ok(Some(status)) if alive(status.state) => Ok(()),
            Ok(_) => Err(Box::new(Done::inconclusive(
                Reason::TargetExited,
                "the target is not running",
            ))),
        }
    }

    /// `fault`: one of seven kinds (contract L11, N6, N7).
    fn fault(&self, fault: &FaultStep) -> Done {
        match (
            &fault.power_cut,
            &fault.link,
            &fault.unplug,
            &fault.plug,
            &fault.disk_error,
            &fault.memory,
            &fault.clock,
        ) {
            (Some(_), None, None, None, None, None, None) => self.power_cut(fault),
            (None, Some(link), None, None, None, None, None) => self.link(link),
            (None, None, Some(unplug), None, None, None, None) => {
                self.plug(unplug, FaultKind::Unplug, &LinkChange::Unplug)
            }
            (None, None, None, Some(plug), None, None, None) => {
                self.plug(plug, FaultKind::Plug, &LinkChange::Plug)
            }
            (None, None, None, None, Some(disk), None, None) => self.disk_error(disk),
            (None, None, None, None, None, Some(memory), None) => self.memory(memory),
            (None, None, None, None, None, None, Some(clock)) => self.clock(clock),
            _ => Done::inconclusive(
                Reason::ToolError,
                "a fault of not exactly one kind reached the executor",
            ),
        }
    }

    /// `fault link`: the conditions are set, or cleared, and read back
    /// (contract N6).
    fn link(&self, link: &LinkFault) -> Done {
        if let Err(done) = self.running(StepAction::FaultLink) {
            return *done;
        }
        let change = if link.clear {
            LinkChange::Clear
        } else {
            LinkChange::Set(link.conditions())
        };
        match self.bench.link(&link.net, &change) {
            Ok(readback) => Done::pass(if link.clear {
                format!("the conditions on `{}` were cleared", link.net)
            } else {
                format!("the conditions on `{}` are set", link.net)
            })
            .with_fault(FaultKind::Link, readback),
            Err(error) => by_the_table(StepAction::FaultLink, &error, About::Other),
        }
    }

    /// `fault unplug` and `fault plug` (contract N6).
    fn plug(&self, plug: &PlugFault, kind: FaultKind, change: &LinkChange) -> Done {
        if let Err(done) = self.running(StepAction::FaultLink) {
            return *done;
        }
        match self.bench.link(&plug.net, change) {
            Ok(readback) => Done::pass(match kind {
                FaultKind::Unplug => format!("the cable on `{}` is out", plug.net),
                _ => format!("the cable on `{}` is in", plug.net),
            })
            .with_fault(kind, readback),
            Err(error) => by_the_table(StepAction::FaultLink, &error, About::Other),
        }
    }

    /// `fault disk_error`: writes to one disk fail from now on, or no
    /// longer (contract N7.2).
    fn disk_error(&self, disk: &DiskErrorFault) -> Done {
        if let Err(done) = self.running(StepAction::FaultDisk) {
            return *done;
        }
        match self.bench.disk_error(disk.disk, !disk.clear) {
            Ok(readback) => Done::pass(if disk.clear {
                format!("writes to disk {} succeed again", disk.disk)
            } else {
                format!("writes to disk {} fail", disk.disk)
            })
            .with_fault(FaultKind::DiskError, readback),
            Err(error) => by_the_table(StepAction::FaultDisk, &error, About::Other),
        }
    }

    /// `fault memory`: the balloon is asked for its size and read every
    /// second until it is there, or the time is up (contract N7.3). A fault
    /// that did not come about is `fault_not_applied`, and the balloon is
    /// let go at once so that it does not take memory in some later step.
    fn memory(&self, memory: &MemoryFault) -> Done {
        let action = StepAction::FaultMemory;
        if let Err(done) = self.running(action) {
            return *done;
        }
        let full = self.bench.memory_mb();
        let goal = if memory.clear {
            full
        } else {
            memory.mb.unwrap_or(full)
        };
        let reached = |actual: u64| {
            if memory.clear {
                actual + BALLOON_TOLERANCE_MB >= full
            } else {
                actual <= goal + BALLOON_TOLERANCE_MB
            }
        };
        if let Err(error) = self.bench.balloon(Some(goal)) {
            return by_the_table(action, &error, About::Other);
        }
        let limit = Duration::from_secs(memory.timeout.unwrap_or(BALLOON_DEFAULT_TIMEOUT_S));
        let began = self.clock.elapsed();
        let actual = loop {
            let actual = match self.bench.balloon(None) {
                Ok(actual) => actual,
                Err(error) => return by_the_table(action, &error, About::Other),
            };
            let waited = self.clock.elapsed().saturating_sub(began);
            if reached(actual) {
                return Done::pass(format!(
                    "the balloon is at {actual} MiB after {} (asked for {goal} MiB)",
                    seconds(waited)
                ))
                .with_fault(FaultKind::Memory, vec![format!("actual_mb {actual}")]);
            }
            if waited >= limit {
                break actual;
            }
            if !(self.wanted)() {
                return Done::cancelled();
            }
            self.clock.sleep(FAULT_LOOK.min(limit - waited));
        };
        let mut done = Done::inconclusive(
            Reason::FaultNotApplied,
            format!(
                "the balloon was at {actual} MiB after {}, not {goal} MiB: the fault did not come about",
                seconds(limit)
            ),
        )
        .with_fault(FaultKind::Memory, vec![format!("actual_mb {actual}")]);
        if !memory.clear {
            // Let it go, without waiting for it (N7.3).
            let at = self.clock.now();
            let _ = self.bench.balloon(Some(full));
            let after = self.bench.balloon(None).ok();
            if let Some(fault) = done.fault.as_mut() {
                fault.released = Some(BalloonRelease {
                    at,
                    before_mb: Some(actual),
                    after_mb: after,
                });
            }
        }
        done
    }

    /// `fault clock`: the clock of a target that is stopped, or has not been
    /// started yet, is moved; it reads so at the next boot (contract N7.4).
    fn clock(&self, clock: &ClockFault) -> Done {
        let change =
            match (&clock.to, clock.by_s) {
                (Some(to), None) => ClockChange::To(to.clone()),
                (None, Some(by)) => ClockChange::By(by),
                _ => return Done::inconclusive(
                    Reason::ToolError,
                    "a clock fault with not exactly one of `to` and `by_s` reached the executor",
                ),
            };
        match self.bench.clock(&change) {
            Ok(offset) => Done::pass(format!(
                "the hardware clock will be {offset} ms ahead of real time at the next boot"
            ))
            .with_fault(FaultKind::Clock, vec![format!("clock_offset_ms {offset}")]),
            Err(error) => by_the_table(StepAction::FaultClock, &error, About::Other),
        }
    }

    /// `fault power_cut`: the emulator ends at once and the disks stay.
    fn power_cut(&self, fault: &FaultStep) -> Done {
        let Some(cut) = fault.power_cut.as_ref() else {
            return Done::inconclusive(Reason::ToolError, "a power cut without its settings");
        };
        let action = if cut.when_serial.is_some() {
            StepAction::FaultWhenSerial
        } else {
            StepAction::FaultAfter
        };
        if let Err(done) = self.running(action) {
            return *done;
        }
        let began = self.clock.elapsed();
        let moment = match (&cut.when_serial, cut.after_s) {
            (Some(text), None) => {
                let limit = Duration::from_secs(cut.timeout.unwrap_or(POWER_CUT_DEFAULT_TIMEOUT_S));
                let condition = Condition::Serial(text.clone());
                match self.bench.wait(&condition, Some(limit), self.wanted) {
                    Ok(_) => {}
                    Err(end) => return stopped(action, &end),
                }
                // Text a target printed before it ended by itself is found
                // too; cutting the power of what is already off is not this
                // step.
                if let Err(done) = self.running(action) {
                    return *done;
                }
                format!(
                    "saw {text:?} after {}",
                    seconds(self.clock.elapsed().saturating_sub(began))
                )
            }
            (None, Some(after)) => {
                let limit = Duration::from_secs(after);
                loop {
                    let waited = self.clock.elapsed().saturating_sub(began);
                    if waited >= limit {
                        break;
                    }
                    self.clock.sleep(FAULT_LOOK.min(limit - waited));
                    if !(self.wanted)() {
                        return Done::cancelled();
                    }
                    if let Err(done) = self.running(action) {
                        return *done;
                    }
                }
                format!("after {after} s")
            }
            _ => {
                return Done::inconclusive(
                    Reason::ToolError,
                    "a power cut with not exactly one trigger reached the executor",
                )
            }
        };
        let seen = self.clock.elapsed();
        if let Err(error) = self.bench.cut_power() {
            return by_the_table(action, &error, About::Other);
        }
        let took = self.clock.elapsed().saturating_sub(seen);
        match self.bench.status() {
            Err(error) => by_the_table(action, &error, About::Other),
            Ok(Some(status)) if status.state == TargetState::Stopped => Done::pass(format!(
                "{moment}; the power was cut {} later",
                seconds(took)
            )),
            Ok(Some(_)) => Done::inconclusive(
                Reason::ToolError,
                "the emulator was told to end and the target is still running",
            ),
            Ok(None) => Done::inconclusive(
                Reason::ToolError,
                "the target is gone after the power cut; its disks were to stay",
            ),
        }
    }

    fn assert(&self, assert: &AssertStep) -> Done {
        match assert.kind() {
            Some(AssertKind::Serial) => self.assert_serial(assert.serial.as_deref().unwrap_or("")),
            Some(AssertKind::Text) => self.assert_text(assert.text.as_deref().unwrap_or("")),
            Some(AssertKind::Stage) => match assert.stage {
                Some(stage) => self.assert_stage(stage),
                None => Done::inconclusive(Reason::ToolError, "an assertion without a stage"),
            },
            Some(AssertKind::Exec) => self.assert_exec(assert),
            Some(AssertKind::FileSha256) => self.assert_file(assert),
            Some(AssertKind::Port) => match assert.port.as_ref() {
                Some(port) => self.assert_port(port),
                None => Done::inconclusive(Reason::ToolError, "a port assertion without a port"),
            },
            Some(AssertKind::Probe) => self.assert_probe(assert),
            None => Done::inconclusive(
                Reason::ToolError,
                "an assertion of not exactly one kind reached the executor",
            ),
        }
    }

    /// `assert port`: a TCP connection from the probe of the network (contract
    /// N9). Refused, timed out and unreachable are all "not connected".
    fn assert_port(&self, port: &PortCheck) -> Done {
        let timeout = Duration::from_secs(port.timeout.unwrap_or(PORT_DEFAULT_TIMEOUT_S));
        let expect = port.expect.unwrap_or(PortExpect::Open);
        let probe = match self.rig.probe(&port.net, &port.address, port.port, timeout) {
            Ok(probe) => probe,
            Err(error) => return by_the_table(StepAction::AssertPort, &error, About::Other),
        };
        let open = probe.outcome == ProbeOutcome::Open;
        let what = format!(
            "{}:{} on `{}`: {} after {} ms",
            port.address,
            port.port,
            port.net,
            probe.outcome.as_str(),
            probe.elapsed_ms
        );
        let mut done = match (expect, open) {
            (PortExpect::Open, true) | (PortExpect::Closed, false) => Done::pass(what),
            (PortExpect::Open, false) => Done::fail(format!("{what}; expected open")),
            (PortExpect::Closed, true) => Done::fail(format!("{what}; expected closed")),
        };
        done.probe = Some(StepProbe::Port(ProbeRecord {
            net: port.net.clone(),
            address: port.address.clone(),
            port: port.port,
            outcome: probe.outcome.as_str().to_string(),
            elapsed_ms: probe.elapsed_ms,
        }));
        done
    }

    /// `assert serial`: the text is in this boot's serial log, or it is not.
    /// A stopped target is judged just the same.
    fn assert_serial(&self, text: &str) -> Done {
        match self.bench.serial_has(text) {
            Ok(Some(line)) => Done::pass(format!("found in {line:?}")).from(TextSource::Serial),
            Ok(None) => Done::fail(format!("{text:?} is not in the serial log of this boot"))
                .from(TextSource::Serial),
            Err(error) => by_the_table(StepAction::AssertSerial, &error, About::Other),
        }
    }

    /// `assert text`: only the text buffer can say yes or no. Recognised
    /// text can do neither — recognition misses characters, and a miss does
    /// not prove an absence.
    fn assert_text(&self, text: &str) -> Done {
        let screen = match self.bench.screen() {
            Ok(screen) => screen,
            Err(error) => return by_the_table(StepAction::AssertText, &error, About::Other),
        };
        match screen.mode {
            DisplayMode::Text => match screen.lines.iter().find(|line| line.text.contains(text)) {
                Some(line) => Done::pass(format!("on the screen: {:?}", line.text)),
                None => Done::fail(format!("{text:?} is not on the screen")),
            }
            .from(screen.source),
            DisplayMode::Graphics => Done::inconclusive(
                Reason::ApproximateOnly,
                "the screen is in a graphics mode; recognised text can neither confirm nor refute",
            )
            .from(TextSource::Ocr),
            DisplayMode::None => {
                Done::inconclusive(Reason::ToolError, "this target has no display")
            }
        }
    }

    /// `assert stage`: reached, with something exact to show for it. The
    /// status is asked for first — stages are recognised when somebody
    /// looks, and asking is looking.
    fn assert_stage(&self, wanted: sysemble_api::Stage) -> Done {
        let status = match self.bench.status() {
            Ok(Some(status)) => status,
            Ok(None) => return Done::inconclusive(Reason::ToolError, "there is no target"),
            Err(error) => return by_the_table(StepAction::AssertStage, &error, About::Other),
        };
        let reached: Vec<_> = status
            .stages
            .iter()
            .filter(|reached| reached.stage >= wanted)
            .collect();
        if reached.is_empty() {
            if status.display_mode == DisplayMode::Graphics && !told_exactly(&status.stages) {
                return Done::inconclusive(
                    Reason::ApproximateOnly,
                    format!(
                        "{} was not seen, but neither the serial port nor a text screen told of any stage, and the screen is a picture: not finding something on one proves nothing",
                        wanted.as_str()
                    ),
                )
                .from(TextSource::Ocr);
            }
            return Done::fail(format!("{} has not been reached", wanted.as_str()));
        }
        match reached
            .iter()
            .find(|reached| reached.source != TextSource::Ocr)
        {
            Some(exact) => Done::pass(format!(
                "{} reached: {:?}",
                exact.stage.as_str(),
                exact.line
            ))
            .from(exact.source),
            None => Done::inconclusive(
                Reason::ApproximateOnly,
                format!(
                    "{} was reached only by what text recognition saw",
                    wanted.as_str()
                ),
            )
            .from(TextSource::Ocr),
        }
    }

    /// `assert exec`: the command ran to its end and every expectation holds.
    fn assert_exec(&self, assert: &AssertStep) -> Done {
        let command = assert.exec.as_deref().unwrap_or("");
        let timeout = assert.timeout.map_or(REACH_DEFAULT, Duration::from_secs);
        let ran = match self.bench.exec(command, timeout) {
            Ok(ran) => ran,
            Err(refusal) => return refused(StepAction::AssertExec, &refusal),
        };
        let mut done = judge_exec(assert, ran.exit_code, &ran.stdout, ran.stdout_dropped_bytes);
        done.exit_code = Some(ran.exit_code);
        done
    }

    /// `assert file_sha256`: the file in the target has this digest.
    fn assert_file(&self, assert: &AssertStep) -> Done {
        let Some(file) = assert.file_sha256.as_ref() else {
            return Done::inconclusive(Reason::ToolError, "an assertion without a file");
        };
        match self.bench.sha256(&file.path, REACH_DEFAULT) {
            Ok(digest) if digest == file.sha256 => Done::pass(format!("sha256 {digest}")),
            Ok(digest) => Done::fail(format!(
                "the sha256 of {} is {digest}, expected {}",
                file.path, file.sha256
            )),
            Err(refusal) => refused(StepAction::AssertFileSha256, &refusal),
        }
    }
}

/// At most this much of an actual value is quoted in a detail.
const QUOTED_MAX: usize = 200;

fn quoted(text: &str) -> String {
    let mut short: String = text.chars().take(QUOTED_MAX).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    format!("{short:?}")
}

/// The expectations of an `exec` assertion against what the command did.
///
/// Output that was cut short cannot be shown to equal or to contain
/// anything, nor to fail to: an expectation about it is then the tool's to
/// answer for, not the target's (amendment 9). The exit code is judged
/// regardless, and a wrong one is a fail whatever became of the output.
pub fn judge_exec(assert: &AssertStep, exit_code: i32, stdout: &str, dropped: u64) -> Done {
    if let Some(expected) = assert.effective_expect_exit() {
        if exit_code != expected {
            return Done::fail(format!("exit {exit_code}, expected {expected}"));
        }
    }
    let about_stdout = assert.expect_stdout.is_some() || assert.expect_stdout_contains.is_some();
    if about_stdout && dropped > 0 {
        return Done::inconclusive(
            Reason::ToolError,
            format!(
                "the output was cut short ({dropped} bytes dropped), so what is expected of it can be neither confirmed nor refuted"
            ),
        );
    }
    if let Some(expected) = &assert.expect_stdout {
        let actual = stdout.strip_suffix('\n').unwrap_or(stdout);
        if actual != expected {
            return Done::fail(format!(
                "the output is {}, expected {}",
                quoted(actual),
                quoted(expected)
            ));
        }
    }
    if let Some(expected) = &assert.expect_stdout_contains {
        if !stdout.contains(expected.as_str()) {
            return Done::fail(format!(
                "the output {} does not contain {}",
                quoted(stdout),
                quoted(expected)
            ));
        }
    }
    Done::pass(format!("exit {exit_code}; every expectation holds"))
}
