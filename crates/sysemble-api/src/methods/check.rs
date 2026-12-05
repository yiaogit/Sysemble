//! Check definitions (`check/v1`), the three-valued verdict, and the two
//! methods that run a definition: `check.run` (self-test) and `verify.run`
//! (sealed verdict). M2 contract L8–L11.
//!
//! This module holds the vocabulary and the rules that can be stated without
//! running anything: what a definition may contain, how a method's error
//! becomes a step's result, and how step results add up. The executor in the
//! runtime applies them; it does not have rules of its own.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::target::{
    copy_direction, is_key_name, is_target_absolute_path, is_work_relative_path, InputSink, Stage,
    TargetDefinition, TextSource, MAX_TIMEOUT_S,
};
use super::MethodParams;
use crate::ErrorCode;

/// `apiVersion` of a check definition.
pub const CHECK_API_VERSION: &str = "sysemble.dev/check/v1";

/// A definition may be repeated at most this many times (L9).
pub const REPEAT_MAX: u32 = 100;

/// The longest command an `assert: {exec: …}` may carry, in bytes (L9,
/// amendment 7). The same limit holds for `target.exec`.
pub const EXEC_COMMAND_MAX: usize = 65536;

// ---------------------------------------------------------------------------
// check/v1
// ---------------------------------------------------------------------------

/// `boot`: make sure the target is running. Takes no parameters and waits
/// for no stage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BootStep {}

/// `wait`: synchronise on one condition. Not an assertion.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WaitStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// 单位秒。默认：等阶段取被测机定义的 `boot_timeout_s`，等文字 60。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

/// One key or several, so that `key: enter` and `key: [esc, enter]` both
/// read naturally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Keys {
    One(String),
    Many(Vec<String>),
}

impl Keys {
    pub fn names(&self) -> Vec<&str> {
        match self {
            Keys::One(name) => vec![name.as_str()],
            Keys::Many(names) => names.iter().map(String::as_str).collect(),
        }
    }
}

/// `input`: type text or press keys. Exactly one of `type` and `key`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputStep {
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Keys>,
    /// 默认 `keyboard`；`serial` 只支持 `type`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<InputSink>,
}

/// `copy`: one file into the target (`to` with `src`) or out of it (`from`
/// with `dst`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopyStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dst: Option<String>,
    /// 单位秒，默认 60。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

/// A power cut: the emulator is killed at once, with no notice to the system
/// under test (L11). Exactly one trigger.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PowerCut {
    /// 从这一步开始计时，多少秒后断电，不超过 3600。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_s: Option<u64>,
    /// 这段文字在这次启动的串口日志里出现的那一刻断电；已经出现过就立即断电。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_serial: Option<String>,
    /// 只与 `when_serial` 同用：等多久，单位秒，默认 300。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

/// Default wait for `when_serial`, in seconds (L11).
pub const POWER_CUT_DEFAULT_TIMEOUT_S: u64 = 300;

/// `fault`: in M2 the only fault is a power cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FaultStep {
    pub power_cut: PowerCut,
}

/// The file whose digest `assert: {file_sha256: …}` compares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileDigest {
    /// 被测机里的绝对路径。
    pub path: String,
    /// 期望的 SHA-256，64 位小写十六进制。
    #[schemars(regex(pattern = "^[0-9a-f]{64}$"))]
    pub sha256: String,
}

/// `assert`: exactly one of the five kinds. The `expect_*` fields and
/// `timeout` belong to `exec` only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssertStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_sha256: Option<FileDigest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_exit: Option<i32>,
    /// 去掉末尾一个换行后的整体相等。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_stdout: Option<String>,
    /// 子串。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_stdout_contains: Option<String>,
    /// 单位秒，默认 60。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
}

/// The kind of an assertion, once it is known to be exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssertKind {
    Serial,
    Text,
    Stage,
    Exec,
    FileSha256,
}

impl AssertStep {
    /// The kind, when exactly one is written.
    pub fn kind(&self) -> Option<AssertKind> {
        let kinds = [
            (self.serial.is_some(), AssertKind::Serial),
            (self.text.is_some(), AssertKind::Text),
            (self.stage.is_some(), AssertKind::Stage),
            (self.exec.is_some(), AssertKind::Exec),
            (self.file_sha256.is_some(), AssertKind::FileSha256),
        ];
        let mut present = kinds.iter().filter(|(given, _)| *given);
        match (present.next(), present.next()) {
            (Some((_, kind)), None) => Some(*kind),
            _ => None,
        }
    }

    /// The exit code an `exec` assertion expects when nothing at all is
    /// written: no expectation is the same as `expect_exit: 0`.
    pub fn effective_expect_exit(&self) -> Option<i32> {
        if self.expect_exit.is_none()
            && self.expect_stdout.is_none()
            && self.expect_stdout_contains.is_none()
        {
            Some(0)
        } else {
            self.expect_exit
        }
    }
}

/// One step. Written in a definition as a map with a single key, for example
/// `- wait: {stage: login}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStep {
    Boot(BootStep),
    Wait(WaitStep),
    Input(InputStep),
    Copy(CopyStep),
    Fault(FaultStep),
    Assert(AssertStep),
}

/// The six kinds of step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Boot,
    Wait,
    Input,
    Copy,
    Fault,
    Assert,
}

impl CheckStep {
    pub fn kind(&self) -> StepKind {
        match self {
            CheckStep::Boot(_) => StepKind::Boot,
            CheckStep::Wait(_) => StepKind::Wait,
            CheckStep::Input(_) => StepKind::Input,
            CheckStep::Copy(_) => StepKind::Copy,
            CheckStep::Fault(_) => StepKind::Fault,
            CheckStep::Assert(_) => StepKind::Assert,
        }
    }
}

/// A check definition (`check.yaml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckDefinition {
    #[serde(rename = "apiVersion")]
    pub api_version: String,
    /// 被测机定义的路径，相对于工位的 `/work`。
    pub target: String,
    pub steps: Vec<CheckStep>,
    /// 把整份定义从头执行多少次，1 到 100，默认 1。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 100))]
    pub repeat: Option<u32>,
}

fn timeout_problem(field: &str, timeout: Option<u64>) -> Option<String> {
    match timeout {
        Some(seconds) if !(1..=MAX_TIMEOUT_S).contains(&seconds) => Some(format!(
            "{field}.timeout: {seconds} is outside 1–{MAX_TIMEOUT_S}"
        )),
        _ => None,
    }
}

impl CheckDefinition {
    pub fn repeat(&self) -> u32 {
        self.repeat.unwrap_or(1)
    }

    /// Whether the definition asserts anything at all. One that does not can
    /// never be a pass (L9).
    pub fn has_assert(&self) -> bool {
        self.steps
            .iter()
            .any(|step| matches!(step, CheckStep::Assert(_)))
    }

    /// Files under `/work` the steps refer to: the `src` of every copy into
    /// the target. Together with the target definition's own files, these are
    /// what must exist before anything starts.
    pub fn referenced_files(&self) -> Vec<&str> {
        self.steps
            .iter()
            .filter_map(|step| match step {
                CheckStep::Copy(copy) if copy.to.is_some() => copy.src.as_deref(),
                _ => None,
            })
            .collect()
    }

    /// Everything that is refused before execution starts and that can be
    /// told from the two definitions alone (L9). Each problem names its
    /// field. The size of a file to be copied in is checked by the runtime,
    /// which can see the file.
    pub fn problems(&self, target: &TargetDefinition) -> Vec<String> {
        let mut problems = Vec::new();
        if self.api_version != CHECK_API_VERSION {
            problems.push(format!(
                "apiVersion: expected `{CHECK_API_VERSION}`, found `{}`",
                self.api_version
            ));
        }
        if !is_work_relative_path(&self.target) {
            problems.push(format!(
                "target: `{}` must be a path under /work (not absolute, no `..`)",
                self.target
            ));
        }
        if !(1..=REPEAT_MAX).contains(&self.repeat()) {
            problems.push(format!(
                "repeat: {} is outside 1–{REPEAT_MAX}",
                self.repeat()
            ));
        }
        match self.steps.first() {
            None => problems.push("steps: there are no steps".to_string()),
            Some(CheckStep::Boot(_)) => {}
            Some(_) => problems.push("steps[0]: the first step must be `boot`".to_string()),
        }
        let no_display = "the target has `display: false`, so there is no screen and no keyboard";
        for (index, step) in self.steps.iter().enumerate() {
            let field = format!("steps[{index}]");
            match step {
                CheckStep::Boot(_) => {}
                CheckStep::Wait(wait) => {
                    let given = [
                        wait.serial.is_some(),
                        wait.text.is_some(),
                        wait.stage.is_some(),
                    ]
                    .iter()
                    .filter(|given| **given)
                    .count();
                    if given != 1 {
                        problems.push(format!(
                            "{field}.wait: write exactly one of `serial`, `text` and `stage`"
                        ));
                    }
                    if wait.text.is_some() && !target.display() {
                        problems.push(format!("{field}.wait.text: {no_display}"));
                    }
                    problems.extend(timeout_problem(&format!("{field}.wait"), wait.timeout));
                }
                CheckStep::Input(input) => {
                    if input.text.is_some() == input.key.is_some() {
                        problems.push(format!(
                            "{field}.input: write exactly one of `type` and `key`"
                        ));
                    }
                    let sink = input.to.unwrap_or_default();
                    if let Some(keys) = &input.key {
                        if sink == InputSink::Serial {
                            problems.push(format!(
                                "{field}.input.key: keys cannot be sent to the serial port; use `type`"
                            ));
                        }
                        let names = keys.names();
                        if names.is_empty() {
                            problems.push(format!("{field}.input.key: no key is named"));
                        }
                        for name in names {
                            if !is_key_name(name) {
                                problems
                                    .push(format!("{field}.input.key: `{name}` is not a key name"));
                            }
                        }
                    }
                    if sink == InputSink::Keyboard && !target.display() {
                        problems.push(format!("{field}.input: {no_display}"));
                    }
                }
                CheckStep::Copy(copy) => {
                    if let Err(problem) = copy_direction(
                        copy.to.as_deref(),
                        copy.src.as_deref(),
                        copy.from.as_deref(),
                        copy.dst.as_deref(),
                    ) {
                        problems.push(format!("{field}.copy: {problem}"));
                    }
                    problems.extend(timeout_problem(&format!("{field}.copy"), copy.timeout));
                }
                CheckStep::Fault(fault) => {
                    let cut = &fault.power_cut;
                    let field = format!("{field}.fault.power_cut");
                    match (&cut.after_s, &cut.when_serial) {
                        (Some(seconds), None) => {
                            if *seconds > MAX_TIMEOUT_S {
                                problems.push(format!(
                                    "{field}.after_s: {seconds} is more than {MAX_TIMEOUT_S}"
                                ));
                            }
                            if cut.timeout.is_some() {
                                problems.push(format!(
                                    "{field}.timeout: only meaningful together with `when_serial`"
                                ));
                            }
                        }
                        (None, Some(text)) => {
                            if text.is_empty() {
                                problems.push(format!("{field}.when_serial: must not be empty"));
                            }
                            problems.extend(timeout_problem(&field, cut.timeout));
                        }
                        _ => problems.push(format!(
                            "{field}: write exactly one of `after_s` and `when_serial`"
                        )),
                    }
                }
                CheckStep::Assert(assert) => {
                    let field = format!("{field}.assert");
                    let Some(kind) = assert.kind() else {
                        problems.push(format!(
                            "{field}: write exactly one of `serial`, `text`, `stage`, `exec` and `file_sha256`"
                        ));
                        continue;
                    };
                    if kind != AssertKind::Exec
                        && (assert.expect_exit.is_some()
                            || assert.expect_stdout.is_some()
                            || assert.expect_stdout_contains.is_some()
                            || assert.timeout.is_some())
                    {
                        problems.push(format!(
                            "{field}: `expect_exit`, `expect_stdout`, `expect_stdout_contains` and `timeout` belong to `exec` only"
                        ));
                    }
                    match kind {
                        AssertKind::Text if !target.display() => {
                            problems.push(format!("{field}.text: {no_display}"));
                        }
                        AssertKind::Exec => {
                            let command = assert.exec.as_deref().unwrap_or("");
                            if command.is_empty() {
                                problems.push(format!("{field}.exec: must not be empty"));
                            }
                            if command.len() > EXEC_COMMAND_MAX {
                                problems.push(format!(
                                    "{field}.exec: the command is {} bytes long; the limit is {EXEC_COMMAND_MAX}",
                                    command.len()
                                ));
                            }
                            problems.extend(timeout_problem(&field, assert.timeout));
                        }
                        AssertKind::FileSha256 => {
                            let file = assert.file_sha256.as_ref().expect("kind says so");
                            if !is_target_absolute_path(&file.path) {
                                problems.push(format!(
                                    "{field}.file_sha256.path: `{}` must be an absolute path inside the target",
                                    file.path
                                ));
                            }
                            let hex = file.sha256.len() == 64
                                && file
                                    .sha256
                                    .bytes()
                                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
                            if !hex {
                                problems.push(format!(
                                    "{field}.file_sha256.sha256: must be 64 lowercase hexadecimal digits"
                                ));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        problems
    }
}

// ---------------------------------------------------------------------------
// The three-valued verdict
// ---------------------------------------------------------------------------

/// The only three results there are (L9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Inconclusive,
}

/// Why something is inconclusive. The set is closed (L9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Only an approximate source was available.
    ApproximateOnly,
    /// No `access` that can do this, or the login failed.
    NoAccess,
    /// The target was not running and the step needed it to be.
    TargetExited,
    /// The tool's own failure: anything no other reason covers.
    ToolError,
    /// The verifier ran out of memory (L8).
    VerifierMemory,
    /// The run was cancelled by the time this step was due: it was waiting
    /// and stopped, or it had not begun.
    Cancelled,
    /// Not executed: an earlier step failed, or the run was cancelled.
    NotRun,
    /// The whole definition contains no assertion. Only ever on a run, never
    /// on a step.
    NoAssert,
}

impl Reason {
    /// Whether the steps after an inconclusive step with this reason are
    /// still executed. After most reasons they are: the later steps can still
    /// say something. After exactly these three they are not (L9, rule 3).
    pub fn stops_the_run(self) -> bool {
        matches!(
            self,
            Reason::TargetExited | Reason::VerifierMemory | Reason::Cancelled
        )
    }
}

/// The result of one step: a verdict, and a reason exactly when the verdict
/// is inconclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub verdict: Verdict,
    pub reason: Option<Reason>,
}

impl Outcome {
    pub const PASS: Outcome = Outcome {
        verdict: Verdict::Pass,
        reason: None,
    };
    pub const FAIL: Outcome = Outcome {
        verdict: Verdict::Fail,
        reason: None,
    };

    pub const fn inconclusive(reason: Reason) -> Outcome {
        Outcome {
            verdict: Verdict::Inconclusive,
            reason: Some(reason),
        }
    }

    /// Whether the pairing of verdict and reason is one the contract allows.
    pub fn is_well_formed(&self) -> bool {
        match self.verdict {
            Verdict::Inconclusive => self.reason.is_some(),
            _ => self.reason.is_none(),
        }
    }
}

/// What a step was doing when a method returned an error. The same error
/// code means different things in different places, so the mapping needs to
/// know the place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepAction {
    Boot,
    Wait,
    Input,
    CopyInto,
    CopyOutOf,
    FaultAfter,
    FaultWhenSerial,
    AssertSerial,
    AssertText,
    AssertStage,
    AssertExec,
    AssertFileSha256,
}

/// What an error from the method underneath was about. The methods report
/// several different things with one code, and the table gives them
/// different results: `INVALID_ARGUMENT` may say that there is no way in, or
/// that a file is too large; `NOT_FOUND` may be about a file in the target
/// or about one in the workspace (amendment 9).
///
/// Whoever turns the failure into an error knows which it was and says so
/// here, so that nothing has to be read out of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum About {
    /// No `access`, or this channel cannot do the operation.
    NoAccess,
    /// A file taken out of the target is larger than the limit.
    FileTooLarge,
    /// The target's side of a file: it is not there or cannot be read, or
    /// it cannot be written (no such directory, no permission, disk full).
    TargetFile,
    /// The workspace's side of a file: the one to send has gone, or the
    /// directory to put one into is not there.
    WorkspaceFile,
    /// Anything else.
    Other,
}

/// How a method's error becomes a step's result: the third table of L9, row
/// for row. Anything the table does not name is the tool's own error.
///
/// `boot` is the one step with a row of its own outside that table: an
/// emulator that does not come up is `target_exited`.
pub fn outcome_of_error(action: StepAction, code: ErrorCode, about: About) -> Outcome {
    use StepAction::*;
    let needs_access = matches!(action, CopyInto | CopyOutOf | AssertExec | AssertFileSha256);
    match code {
        ErrorCode::SysembleTimeout
            if matches!(
                action,
                Wait | CopyInto | CopyOutOf | AssertExec | AssertFileSha256 | FaultWhenSerial
            ) =>
        {
            Outcome::FAIL
        }
        // The target's side of a file: what is being tested did not have
        // it, could not show it, or would not take it.
        ErrorCode::SysembleNotFound
            if matches!(action, CopyInto | CopyOutOf | AssertFileSha256)
                && about == About::TargetFile =>
        {
            Outcome::FAIL
        }
        // The workspace's side says nothing about the target: the tool's.
        ErrorCode::SysembleInvalidArgument if needs_access && about == About::NoAccess => {
            Outcome::inconclusive(Reason::NoAccess)
        }
        ErrorCode::SysembleGuestUnreachable if needs_access => {
            Outcome::inconclusive(Reason::NoAccess)
        }
        ErrorCode::SysembleTargetExited
            if matches!(
                action,
                Boot | Wait
                    | Input
                    | CopyInto
                    | CopyOutOf
                    | FaultAfter
                    | FaultWhenSerial
                    | AssertText
                    | AssertExec
                    | AssertFileSha256
            ) =>
        {
            Outcome::inconclusive(Reason::TargetExited)
        }
        ErrorCode::SysembleCancelled => Outcome::inconclusive(Reason::Cancelled),
        _ => Outcome::inconclusive(Reason::ToolError),
    }
}

/// The verdict of one execution of a definition, from its step results in
/// order (L9, "一次执行的整体判定").
///
/// - any `fail` → `fail`;
/// - otherwise any `inconclusive` → `inconclusive`, with the reason of the
///   first inconclusive step;
/// - otherwise `pass`, unless the definition asserts nothing, which is
///   `inconclusive` / `no_assert`.
///
/// An execution with no step results at all (it never started) is
/// `inconclusive` / `not_run`.
pub fn run_outcome(steps: &[Outcome], has_assert: bool) -> Outcome {
    if steps.is_empty() {
        return Outcome::inconclusive(Reason::NotRun);
    }
    if steps.iter().any(|step| step.verdict == Verdict::Fail) {
        return Outcome::FAIL;
    }
    if let Some(first) = steps
        .iter()
        .find(|step| step.verdict == Verdict::Inconclusive)
    {
        return Outcome::inconclusive(first.reason.unwrap_or(Reason::ToolError));
    }
    if has_assert {
        Outcome::PASS
    } else {
        Outcome::inconclusive(Reason::NoAssert)
    }
}

/// What happens to the step after `previous`: executed, or recorded as not
/// run. A step is not executed after a `fail`, nor after an inconclusive
/// step whose reason stops the run (L9, rules 1 and 3).
///
/// `not_run` is not one of the reasons that stop a run; it is what the steps
/// after the stop are recorded as. A step that follows one that was not run
/// is therefore not run either: the stop carries through to the end.
pub fn runs_after(previous: Outcome) -> bool {
    match (previous.verdict, previous.reason) {
        (Verdict::Pass, _) => true,
        (Verdict::Fail, _) => false,
        (Verdict::Inconclusive, Some(Reason::NotRun)) => false,
        (Verdict::Inconclusive, reason) => !reason.is_some_and(Reason::stops_the_run),
    }
}

/// How many executions ended in each verdict.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tally {
    pub pass: u32,
    pub fail: u32,
    pub inconclusive: u32,
}

impl Tally {
    pub fn of(runs: &[Verdict]) -> Tally {
        let mut tally = Tally::default();
        for verdict in runs {
            match verdict {
                Verdict::Pass => tally.pass += 1,
                Verdict::Fail => tally.fail += 1,
                Verdict::Inconclusive => tally.inconclusive += 1,
            }
        }
        tally
    }

    /// The verdict over all repetitions: `pass` only when every one passed,
    /// `fail` when any one failed, otherwise `inconclusive` (L9, "重复").
    pub fn verdict(&self) -> Verdict {
        if self.fail > 0 {
            Verdict::Fail
        } else if self.inconclusive > 0 || self.pass == 0 {
            Verdict::Inconclusive
        } else {
            Verdict::Pass
        }
    }
}

// ---------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------

/// How far a result can be trusted (0005 §12.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    /// Ran in the workspace, where the agent can reach everything.
    SelfTest,
    /// Ran in a sealed verifier the agent cannot enter.
    Sealed,
}

/// A range of bytes in a serial log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

/// The record of one step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StepRecord {
    /// Position in the definition, from 1.
    pub index: u32,
    pub kind: StepKind,
    /// The step as written. A password never appears here: steps do not
    /// carry one.
    pub params: Value,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
    /// 给人看的一句说明：等到了什么、哪条期望不成立、错误的原文。
    pub detail: Option<String>,
    /// RFC 3339 UTC；没有执行的步骤两项都是 `null`。
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    /// 这一步的结果依据的来源级别；不依据文字的步骤是 `null`。
    pub source: Option<TextSource>,
    /// 相关的帧的序号。
    pub frames: Vec<u32>,
    /// 相关的串口日志的字节范围。
    pub serial_range: Option<ByteRange>,
    /// `exec` 的退出码。
    pub exit_code: Option<i32>,
}

/// The record of one execution of the definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunRecord {
    /// Which repetition, from 1.
    pub run: u32,
    pub verdict: Verdict,
    pub reason: Option<Reason>,
    pub steps: Vec<StepRecord>,
}

/// The result of `check.run` and of `verify.run`, delivered as the job's
/// result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckResult {
    pub protection: Protection,
    /// 全部重复合起来的判定。
    pub verdict: Verdict,
    /// 只执行一次时是那一次的原因；重复时是第一次没有结论的那一次的原因。
    pub reason: Option<Reason>,
    pub tally: Tally,
    pub runs: Vec<RunRecord>,
    /// 证据的编号；自测没有证据，是 `null`。
    pub evidence: Option<String>,
    /// 用到的近似来源、没能取得的东西，逐条。
    pub limitations: Vec<String>,
}

/// Parameters of `check.run` and `verify.run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckRunParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// 检验定义的路径，相对于工位的 `/work`。
    pub file: String,
    /// 覆盖定义里的 `repeat`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 100))]
    pub repeat: Option<u32>,
}

impl MethodParams for CheckRunParams {
    fn example() -> Value {
        json!({"env": "dev", "file": "check.yaml"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        match params.get("file").and_then(Value::as_str) {
            Some(file) if !is_work_relative_path(file) => vec![format!(
                "/params/file: `{file}` must be a path under /work (not absolute, no `..`)"
            )],
            _ => Vec::new(),
        }
    }
}

/// What `check.run` and `verify.run` return at once: the job that carries
/// the [`CheckResult`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckRunStarted {
    pub job: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::methods::target::TARGET_API_VERSION;

    fn target(display: bool) -> TargetDefinition {
        serde_json::from_value(json!({
            "apiVersion": TARGET_API_VERSION,
            "image": "out/disk.img",
            "arch": "x86_64",
            "display": display,
        }))
        .unwrap()
    }

    fn check(steps: Value) -> CheckDefinition {
        serde_json::from_value(json!({
            "apiVersion": CHECK_API_VERSION,
            "target": "target.yaml",
            "steps": steps,
        }))
        .unwrap()
    }

    #[test]
    fn the_example_in_the_contract_parses_and_is_valid() {
        let definition: CheckDefinition = serde_json::from_value(json!({
            "apiVersion": "sysemble.dev/check/v1",
            "target": "target.yaml",
            "steps": [
                {"boot": {}},
                {"wait": {"stage": "login"}},
                {"assert": {"exec": "systemctl is-system-running", "expect_exit": 0}},
                {"fault": {"power_cut": {"when_serial": "Applying update", "timeout": 120}}},
                {"boot": {}},
                {"wait": {"stage": "login"}},
                {"assert": {"exec": "cat /etc/version", "expect_stdout": "1.0"}},
            ],
            "repeat": 1,
        }))
        .unwrap();
        assert_eq!(definition.problems(&target(true)), Vec::<String>::new());
        assert!(definition.has_assert());
        assert_eq!(definition.repeat(), 1);
        let kinds: Vec<StepKind> = definition.steps.iter().map(CheckStep::kind).collect();
        assert_eq!(
            kinds,
            [
                StepKind::Boot,
                StepKind::Wait,
                StepKind::Assert,
                StepKind::Fault,
                StepKind::Boot,
                StepKind::Wait,
                StepKind::Assert
            ]
        );
    }

    #[test]
    fn unknown_steps_and_unknown_assertions_do_not_parse() {
        for steps in [
            json!([{"boot": {}}, {"reboot": {}}]),
            json!([{"boot": {}}, {"assert": {"port": 22}}]),
            json!([{"boot": {"wait": true}}]),
            json!([{"boot": {}}, {"wait": {"stage": "desktop"}}]),
        ] {
            let result = serde_json::from_value::<CheckDefinition>(json!({
                "apiVersion": CHECK_API_VERSION,
                "target": "target.yaml",
                "steps": steps,
            }));
            assert!(result.is_err(), "{steps}");
        }
    }

    fn one_problem(definition: &CheckDefinition, display: bool, starts_with: &str) {
        let problems = definition.problems(&target(display));
        assert_eq!(problems.len(), 1, "{starts_with}: {problems:?}");
        assert!(
            problems[0].starts_with(starts_with),
            "{starts_with}: {problems:?}"
        );
    }

    #[test]
    fn what_is_refused_before_execution_starts() {
        // The first step must be `boot`.
        one_problem(
            &check(json!([{"wait": {"stage": "login"}}])),
            true,
            "steps[0]:",
        );
        one_problem(&check(json!([])), true, "steps:");

        // Missing or contradictory parameters.
        one_problem(
            &check(json!([{"boot": {}}, {"wait": {}}])),
            true,
            "steps[1].wait:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"wait": {"stage": "login", "serial": "x"}}])),
            true,
            "steps[1].wait:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"input": {}}])),
            true,
            "steps[1].input:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"input": {"type": "a", "key": "enter"}}])),
            true,
            "steps[1].input:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"copy": {"to": "/a"}}])),
            true,
            "steps[1].copy:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"fault": {"power_cut": {}}}])),
            true,
            "steps[1].fault.power_cut:",
        );
        one_problem(
            &check(
                json!([{"boot": {}}, {"fault": {"power_cut": {"after_s": 5, "when_serial": "x"}}}]),
            ),
            true,
            "steps[1].fault.power_cut:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"fault": {"power_cut": {"after_s": 3601}}}])),
            true,
            "steps[1].fault.power_cut.after_s",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"assert": {}}])),
            true,
            "steps[1].assert:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"assert": {"serial": "a", "text": "b"}}])),
            true,
            "steps[1].assert:",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"assert": {"serial": "a", "expect_exit": 0}}])),
            true,
            "steps[1].assert:",
        );
        one_problem(
            &check(
                json!([{"boot": {}}, {"assert": {"file_sha256": {"path": "etc/x", "sha256": "0".repeat(64)}}}]),
            ),
            true,
            "steps[1].assert.file_sha256.path",
        );
        one_problem(
            &check(
                json!([{"boot": {}}, {"assert": {"file_sha256": {"path": "/etc/x", "sha256": "ABC"}}}]),
            ),
            true,
            "steps[1].assert.file_sha256.sha256",
        );

        // Keys: unknown names, and keys to the serial port.
        one_problem(
            &check(json!([{"boot": {}}, {"input": {"key": ["enter", "return"]}}])),
            true,
            "steps[1].input.key",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"input": {"key": "enter", "to": "serial"}}])),
            true,
            "steps[1].input.key",
        );

        // `repeat` outside 1–100.
        for repeat in [0, 101] {
            let mut definition = check(json!([{"boot": {}}]));
            definition.repeat = Some(repeat);
            one_problem(&definition, true, "repeat:");
        }
    }

    #[test]
    fn limits_and_misplaced_fields_in_steps() {
        // A fault's timeout belongs to `when_serial`.
        one_problem(
            &check(json!([{"boot": {}}, {"fault": {"power_cut": {"after_s": 5, "timeout": 10}}}])),
            true,
            "steps[1].fault.power_cut.timeout",
        );
        one_problem(
            &check(
                json!([{"boot": {}}, {"fault": {"power_cut": {"when_serial": "x", "timeout": 3601}}}]),
            ),
            true,
            "steps[1].fault.power_cut.timeout",
        );
        one_problem(
            &check(json!([{"boot": {}}, {"fault": {"power_cut": {"when_serial": ""}}}])),
            true,
            "steps[1].fault.power_cut.when_serial",
        );
        // The boundaries of `after_s` and of every timeout.
        for (step, ok) in [
            (json!({"fault": {"power_cut": {"after_s": 0}}}), true),
            (json!({"fault": {"power_cut": {"after_s": 3600}}}), true),
            (json!({"wait": {"stage": "login", "timeout": 1}}), true),
            (json!({"wait": {"stage": "login", "timeout": 3600}}), true),
            (json!({"wait": {"stage": "login", "timeout": 0}}), false),
            (json!({"wait": {"stage": "login", "timeout": 3601}}), false),
            (
                json!({"copy": {"to": "/a", "src": "a", "timeout": 0}}),
                false,
            ),
            (json!({"assert": {"exec": "true", "timeout": 3601}}), false),
            (json!({"assert": {"exec": "true", "timeout": 3600}}), true),
        ] {
            let problems = check(json!([{"boot": {}}, step.clone()])).problems(&target(true));
            assert_eq!(problems.is_empty(), ok, "{step}: {problems:?}");
        }
        one_problem(
            &check(json!([{"boot": {}}, {"assert": {"exec": ""}}])),
            true,
            "steps[1].assert.exec",
        );
        // Both directions of a copy, and the kinds of path each takes.
        for (step, ok) in [
            (json!({"copy": {"to": "/tmp/a", "src": "out/a"}}), true),
            (
                json!({"copy": {"from": "/var/log/a", "dst": "logs/a"}}),
                true,
            ),
            (json!({"copy": {"to": "tmp/a", "src": "out/a"}}), false),
            (json!({"copy": {"to": "/tmp/a", "src": "/out/a"}}), false),
            (
                json!({"copy": {"from": "var/log/a", "dst": "logs/a"}}),
                false,
            ),
            (
                json!({"copy": {"from": "/var/log/a", "dst": "../a"}}),
                false,
            ),
            (json!({"copy": {"to": "/tmp/a", "dst": "a"}}), false),
        ] {
            let problems = check(json!([{"boot": {}}, step.clone()])).problems(&target(true));
            assert_eq!(problems.is_empty(), ok, "{step}: {problems:?}");
        }
    }

    #[test]
    fn results_round_trip() {
        let result = CheckResult {
            protection: Protection::SelfTest,
            verdict: Verdict::Fail,
            reason: None,
            tally: Tally {
                pass: 1,
                fail: 1,
                inconclusive: 0,
            },
            runs: vec![RunRecord {
                run: 1,
                verdict: Verdict::Fail,
                reason: None,
                steps: vec![
                    StepRecord {
                        index: 1,
                        kind: StepKind::Boot,
                        params: json!({}),
                        verdict: Verdict::Pass,
                        reason: None,
                        detail: None,
                        started_at: Some("2026-12-04T03:00:00Z".to_string()),
                        finished_at: Some("2026-12-04T03:00:01Z".to_string()),
                        source: None,
                        frames: vec![],
                        serial_range: None,
                        exit_code: None,
                    },
                    StepRecord {
                        index: 2,
                        kind: StepKind::Assert,
                        params: json!({"exec": "false"}),
                        verdict: Verdict::Fail,
                        reason: None,
                        detail: Some("expected exit 0, got 1".to_string()),
                        started_at: Some("2026-12-04T03:00:01Z".to_string()),
                        finished_at: Some("2026-12-04T03:00:02Z".to_string()),
                        source: None,
                        frames: vec![3, 4],
                        serial_range: Some(ByteRange { start: 10, end: 90 }),
                        exit_code: Some(1),
                    },
                    StepRecord {
                        index: 3,
                        kind: StepKind::Wait,
                        params: json!({"serial": "done"}),
                        verdict: Verdict::Inconclusive,
                        reason: Some(Reason::NotRun),
                        detail: None,
                        started_at: None,
                        finished_at: None,
                        source: None,
                        frames: vec![],
                        serial_range: None,
                        exit_code: None,
                    },
                ],
            }],
            evidence: None,
            limitations: vec![],
        };
        let value = serde_json::to_value(&result).unwrap();
        assert_eq!(value["protection"], json!("self_test"));
        assert_eq!(value["runs"][0]["steps"][2]["reason"], json!("not_run"));
        assert_eq!(value["runs"][0]["steps"][1]["kind"], json!("assert"));
        let back: CheckResult = serde_json::from_value(value).unwrap();
        assert_eq!(back, result);
        // Unknown fields are refused, so a newer writer cannot slip a field
        // past an older reader unnoticed.
        let mut extra = serde_json::to_value(&result).unwrap();
        extra["signature"] = json!("x");
        assert!(serde_json::from_value::<CheckResult>(extra).is_err());
    }

    #[test]
    fn screen_steps_are_refused_when_the_target_has_no_display() {
        let screen_steps = [
            (json!({"wait": {"text": "login"}}), "steps[1].wait.text"),
            (json!({"assert": {"text": "login"}}), "steps[1].assert.text"),
            (json!({"input": {"type": "ls"}}), "steps[1].input:"),
            (json!({"input": {"key": "enter"}}), "steps[1].input:"),
        ];
        for (step, field) in screen_steps {
            let definition = check(json!([{"boot": {}}, step]));
            assert_eq!(definition.problems(&target(true)), Vec::<String>::new());
            one_problem(&definition, false, field);
        }
        // What does not need the screen stays allowed.
        let definition = check(json!([
            {"boot": {}},
            {"wait": {"serial": "login:"}},
            {"wait": {"stage": "login"}},
            {"input": {"type": "root\n", "to": "serial"}},
            {"assert": {"serial": "Linux version"}},
        ]));
        assert_eq!(definition.problems(&target(false)), Vec::<String>::new());
    }

    #[test]
    fn an_exec_assertion_with_no_expectation_expects_exit_zero() {
        let bare: AssertStep = serde_json::from_value(json!({"exec": "true"})).unwrap();
        assert_eq!(bare.effective_expect_exit(), Some(0));
        let exit: AssertStep =
            serde_json::from_value(json!({"exec": "x", "expect_exit": 3})).unwrap();
        assert_eq!(exit.effective_expect_exit(), Some(3));
        // Once any expectation is written, the exit code is only checked if
        // asked for.
        let stdout: AssertStep =
            serde_json::from_value(json!({"exec": "x", "expect_stdout": "1.0"})).unwrap();
        assert_eq!(stdout.effective_expect_exit(), None);
    }

    #[test]
    fn files_to_check_before_starting() {
        let definition = check(json!([
            {"boot": {}},
            {"copy": {"to": "/tmp/a", "src": "tools/a.sh"}},
            {"copy": {"from": "/var/log/b", "dst": "logs/b"}},
        ]));
        assert_eq!(definition.problems(&target(true)), Vec::<String>::new());
        assert_eq!(definition.referenced_files(), ["tools/a.sh"]);
        assert!(!definition.has_assert());
    }

    // ---- the error table of L9, row by row --------------------------------

    use About::{FileTooLarge, NoAccess, Other, TargetFile, WorkspaceFile};
    use ErrorCode::*;
    use StepAction::*;

    const ALL_ACTIONS: [StepAction; 12] = [
        Boot,
        Wait,
        Input,
        CopyInto,
        CopyOutOf,
        FaultAfter,
        FaultWhenSerial,
        AssertSerial,
        AssertText,
        AssertStage,
        AssertExec,
        AssertFileSha256,
    ];

    fn expect_for(code: ErrorCode, invalid: About, expected: &[(StepAction, Outcome)]) {
        for action in ALL_ACTIONS {
            let want = expected
                .iter()
                .find(|(listed, _)| *listed == action)
                .map(|(_, outcome)| *outcome)
                .unwrap_or(Outcome::inconclusive(Reason::ToolError));
            assert_eq!(
                outcome_of_error(action, code, invalid),
                want,
                "{action:?} / {code:?} / {invalid:?}"
            );
        }
    }

    #[test]
    fn a_timeout_is_a_fail_where_the_table_says_so() {
        let fail = Outcome::FAIL;
        expect_for(
            SysembleTimeout,
            Other,
            &[
                (Wait, fail),
                (CopyInto, fail),
                (CopyOutOf, fail),
                (AssertExec, fail),
                (AssertFileSha256, fail),
                (FaultWhenSerial, fail),
            ],
        );
    }

    #[test]
    fn a_file_the_target_lacks_cannot_show_or_will_not_take_is_a_fail() {
        expect_for(
            SysembleNotFound,
            TargetFile,
            &[
                (CopyInto, Outcome::FAIL),
                (CopyOutOf, Outcome::FAIL),
                (AssertFileSha256, Outcome::FAIL),
            ],
        );
    }

    #[test]
    fn a_file_the_workspace_lacks_says_nothing_about_the_target() {
        // The file to send has gone since the run began; the directory to
        // put one into is not there. Both are `NOT_FOUND`, neither is a fail.
        expect_for(SysembleNotFound, WorkspaceFile, &[]);
        // And a `NOT_FOUND` nobody said anything about is not guessed at.
        expect_for(SysembleNotFound, Other, &[]);
        for about in [WorkspaceFile, Other, NoAccess, FileTooLarge] {
            for action in [CopyInto, CopyOutOf, AssertFileSha256] {
                assert_eq!(
                    outcome_of_error(action, SysembleNotFound, about),
                    Outcome::inconclusive(Reason::ToolError),
                    "{action:?} / {about:?}"
                );
            }
        }
    }

    #[test]
    fn a_command_longer_than_the_limit_is_refused_before_anything_starts() {
        let at_the_limit = check(json!([
            {"boot": {}},
            {"assert": {"exec": "x".repeat(EXEC_COMMAND_MAX)}},
        ]));
        assert_eq!(at_the_limit.problems(&target(true)), Vec::<String>::new());
        let over = check(json!([
            {"boot": {}},
            {"assert": {"exec": "x".repeat(EXEC_COMMAND_MAX + 1)}},
        ]));
        let problems = over.problems(&target(true));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("steps[1].assert.exec: the command is 65537 bytes long"));
    }

    #[test]
    fn no_channel_and_no_login_are_no_access() {
        let no_access = Outcome::inconclusive(Reason::NoAccess);
        let rows = [
            (CopyInto, no_access),
            (CopyOutOf, no_access),
            (AssertExec, no_access),
            (AssertFileSha256, no_access),
        ];
        expect_for(SysembleInvalidArgument, NoAccess, &rows);
        expect_for(SysembleGuestUnreachable, Other, &rows);
    }

    #[test]
    fn a_file_too_large_to_take_out_is_the_tools_error() {
        expect_for(SysembleInvalidArgument, FileTooLarge, &[]);
        assert_eq!(
            outcome_of_error(CopyOutOf, SysembleInvalidArgument, FileTooLarge),
            Outcome::inconclusive(Reason::ToolError)
        );
    }

    #[test]
    fn a_target_that_is_not_running_is_target_exited_except_where_it_does_not_matter() {
        let exited = Outcome::inconclusive(Reason::TargetExited);
        expect_for(
            SysembleTargetExited,
            Other,
            &[
                (Boot, exited),
                (Wait, exited),
                (Input, exited),
                (CopyInto, exited),
                (CopyOutOf, exited),
                (FaultAfter, exited),
                (FaultWhenSerial, exited),
                (AssertText, exited),
                (AssertExec, exited),
                (AssertFileSha256, exited),
            ],
        );
        // `assert serial` and `assert stage` only read what is already
        // stored; they never get this error, and if they did it would be the
        // tool's own.
        for action in [AssertSerial, AssertStage] {
            assert_eq!(
                outcome_of_error(action, SysembleTargetExited, Other),
                Outcome::inconclusive(Reason::ToolError)
            );
        }
    }

    #[test]
    fn every_other_error_is_the_tools_error_and_every_outcome_is_well_formed() {
        for code in ErrorCode::ALL {
            for action in ALL_ACTIONS {
                for invalid in [NoAccess, FileTooLarge, Other] {
                    let outcome = outcome_of_error(action, code, invalid);
                    assert!(outcome.is_well_formed(), "{action:?} {code:?}");
                    assert_ne!(outcome.verdict, Verdict::Pass, "an error is never a pass");
                    assert_ne!(outcome.reason, Some(Reason::NoAssert));
                    assert_ne!(outcome.reason, Some(Reason::NotRun));
                }
            }
        }
        for code in [
            SysembleInternal,
            SysembleBusy,
            SysembleIntegrity,
            SysembleNotReady,
        ] {
            expect_for(code, Other, &[]);
        }
        assert_eq!(
            outcome_of_error(Wait, SysembleCancelled, Other),
            Outcome::inconclusive(Reason::Cancelled)
        );
    }

    // ---- adding step results up -------------------------------------------

    const PASS: Outcome = Outcome::PASS;
    const FAIL: Outcome = Outcome::FAIL;
    fn inc(reason: Reason) -> Outcome {
        Outcome::inconclusive(reason)
    }

    #[test]
    fn the_verdict_of_one_execution() {
        // All pass, with an assertion.
        assert_eq!(run_outcome(&[PASS, PASS, PASS], true), PASS);
        // All pass, but nothing was asserted: not a pass.
        assert_eq!(run_outcome(&[PASS, PASS], false), inc(Reason::NoAssert));
        // Any fail is a fail, whatever else there is.
        assert_eq!(run_outcome(&[PASS, FAIL, inc(Reason::NotRun)], true), FAIL);
        assert_eq!(
            run_outcome(&[inc(Reason::NoAccess), PASS, FAIL], true),
            FAIL
        );
        assert_eq!(run_outcome(&[PASS, FAIL], false), FAIL);
        // No fail, something inconclusive: the first reason wins.
        assert_eq!(
            run_outcome(
                &[PASS, inc(Reason::NoAccess), inc(Reason::ApproximateOnly)],
                true
            ),
            inc(Reason::NoAccess)
        );
        // Cancelled with no fail so far.
        assert_eq!(
            run_outcome(&[PASS, inc(Reason::Cancelled), inc(Reason::NotRun)], true),
            inc(Reason::Cancelled)
        );
        // Cancelled after a fail is still a fail.
        assert_eq!(
            run_outcome(&[FAIL, inc(Reason::NotRun), inc(Reason::NotRun)], true),
            FAIL
        );
        // Never started.
        assert_eq!(run_outcome(&[], true), inc(Reason::NotRun));
        // An inconclusive step outranks "no assertion".
        assert_eq!(
            run_outcome(&[PASS, inc(Reason::TargetExited)], false),
            inc(Reason::TargetExited)
        );
    }

    #[test]
    fn which_steps_still_run() {
        assert!(runs_after(PASS));
        assert!(!runs_after(FAIL));
        for reason in [Reason::ApproximateOnly, Reason::NoAccess, Reason::ToolError] {
            assert!(runs_after(inc(reason)), "{reason:?}");
            assert!(!reason.stops_the_run(), "{reason:?}");
        }
        // Exactly the three reasons the contract names stop a run.
        for reason in [
            Reason::TargetExited,
            Reason::VerifierMemory,
            Reason::Cancelled,
        ] {
            assert!(!runs_after(inc(reason)), "{reason:?}");
            assert!(reason.stops_the_run(), "{reason:?}");
        }
        // `not_run` is not a fourth: it is how the steps after the stop are
        // recorded, and the stop carries through them.
        assert!(!Reason::NotRun.stops_the_run());
        assert!(!Reason::NoAssert.stops_the_run());
        assert!(!runs_after(inc(Reason::NotRun)));
    }

    /// Walking a whole run with the two rules gives the records the contract
    /// describes: after a fail everything is `not_run`; after `no_access`
    /// the run goes on; after `target_exited` it does not.
    #[test]
    fn a_run_walked_step_by_step() {
        fn walk(results: &[Outcome]) -> Vec<Outcome> {
            let mut recorded: Vec<Outcome> = Vec::new();
            for result in results {
                let runs = recorded.last().is_none_or(|last| runs_after(*last));
                recorded.push(if runs { *result } else { inc(Reason::NotRun) });
            }
            recorded
        }
        assert_eq!(
            walk(&[PASS, FAIL, PASS, PASS]),
            [PASS, FAIL, inc(Reason::NotRun), inc(Reason::NotRun)]
        );
        assert_eq!(
            walk(&[PASS, inc(Reason::NoAccess), PASS, FAIL, PASS]),
            [PASS, inc(Reason::NoAccess), PASS, FAIL, inc(Reason::NotRun)]
        );
        assert_eq!(
            walk(&[PASS, inc(Reason::TargetExited), PASS, PASS]),
            [
                PASS,
                inc(Reason::TargetExited),
                inc(Reason::NotRun),
                inc(Reason::NotRun)
            ]
        );
        assert_eq!(
            run_outcome(&walk(&[PASS, inc(Reason::TargetExited), PASS]), true),
            inc(Reason::TargetExited)
        );
    }

    #[test]
    fn the_verdict_over_repetitions() {
        use Verdict::*;
        assert_eq!(Tally::of(&[Pass, Pass, Pass]).verdict(), Pass);
        // The contract's example: five runs, the third fails.
        let tally = Tally::of(&[Pass, Pass, Fail, Pass, Pass]);
        assert_eq!(
            tally,
            Tally {
                pass: 4,
                fail: 1,
                inconclusive: 0
            }
        );
        assert_eq!(tally.verdict(), Fail);
        assert_eq!(Tally::of(&[Fail, Fail]).verdict(), Fail);
        assert_eq!(Tally::of(&[Pass, Inconclusive]).verdict(), Inconclusive);
        assert_eq!(Tally::of(&[Inconclusive, Fail]).verdict(), Fail);
        assert_eq!(Tally::of(&[]).verdict(), Inconclusive);
    }

    #[test]
    fn the_wire_names_are_the_contracts() {
        assert_eq!(
            serde_json::to_value(Verdict::Inconclusive).unwrap(),
            json!("inconclusive")
        );
        let names: Vec<Value> = [
            Reason::ApproximateOnly,
            Reason::NoAccess,
            Reason::TargetExited,
            Reason::ToolError,
            Reason::VerifierMemory,
            Reason::Cancelled,
            Reason::NotRun,
            Reason::NoAssert,
        ]
        .iter()
        .map(|reason| serde_json::to_value(reason).unwrap())
        .collect();
        assert_eq!(
            names,
            [
                json!("approximate_only"),
                json!("no_access"),
                json!("target_exited"),
                json!("tool_error"),
                json!("verifier_memory"),
                json!("cancelled"),
                json!("not_run"),
                json!("no_assert")
            ]
        );
        assert_eq!(
            serde_json::to_value(Protection::SelfTest).unwrap(),
            json!("self_test")
        );
        assert_eq!(
            serde_json::to_value(AssertKind::FileSha256).unwrap(),
            json!("file_sha256")
        );
        assert!(Outcome::PASS.is_well_formed() && Outcome::FAIL.is_well_formed());
        assert!(!Outcome {
            verdict: Verdict::Inconclusive,
            reason: None
        }
        .is_well_formed());
        assert!(!Outcome {
            verdict: Verdict::Pass,
            reason: Some(Reason::NoAccess)
        }
        .is_well_formed());
    }

    #[test]
    fn run_params() {
        serde_json::from_value::<CheckRunParams>(CheckRunParams::example()).unwrap();
        assert!(CheckRunParams::semantic_checks(&json!({"file": "checks/pass.yaml"})).is_empty());
        assert_eq!(
            CheckRunParams::semantic_checks(&json!({"file": "/etc/check.yaml"})).len(),
            1
        );
    }
}
