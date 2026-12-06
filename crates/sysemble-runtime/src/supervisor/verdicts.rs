//! `verify.run`: a check definition executed in a machine no agent can
//! enter, and the evidence of it (M2 contract L8, L10; design 0014).
//!
//! Three stretches, and what a failure in each leaves (design 0014 §1.4):
//!
//! 1. **The method.** Everything that can be told without doing anything —
//!    the workspace, the two definitions, whether each file they name is a
//!    plain file of an allowed size, the memory budget, whether a verdict
//!    is already running — is answered at once. No job, nothing touched.
//! 2. **The job, until the verifier is up.** The inputs are taken into the
//!    artifact store (each a private copy, hashed), a save point of the
//!    workspace is made if it runs, the verifier is started with those
//!    inputs as its read-only `/work`. A failure here ends the job with
//!    that error: no evidence, no result.
//! 3. **From then on.** The executor of design 0013 runs the definition on
//!    a bench made of the target in the verifier. However that ends — pass,
//!    fail, no conclusion, cancelled, the verifier lost half way — evidence
//!    is written and registered, and the job carries the result. Only when
//!    the evidence itself cannot be written does the job fail.
//!
//! The executor and its rules are those of a self-test, to the line: the
//! bench here is the same [`SiteBench`], on a different [`Site`].

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use sysemble_api::{
    About, ApiError, Arch, CheckDefinition, CheckRunParams, CheckRunStarted, EmulatorInfo,
    ErrorCode, EvidenceEnvironment, EvidenceInputs, EvidenceManifest, EvidenceOrigin, InputFile,
    InputRole, Outcome, Protection, Reason, Sealed, TargetDefinition, Verdict, COPY_MAX_BYTES,
};

use super::checks::parse_check;
use super::targets::about_of;
use super::Supervisor;
use crate::artifacts::{self, TakeError};
use crate::check::site::{Site, SiteBench};
use crate::check::{exit_code_of, Executor, WallClock};
use crate::evidence::Staging;
use crate::jobs::{HostJobContext, Judged};
use crate::runner::{Runner, RunnerConfig, RunnerSpec};
use crate::target::driver::{ExecReport, Moved, ProbedKind, TargetDriver};
use crate::target::reach::{self, Reach, Reaching};
use crate::target::recognize::Recognizer;
use crate::target::screen::LastReading;
use crate::target::service::{parse_definition, Target};
use crate::target::store::{EmulatorSeen, TargetStore};
use crate::target::text::serial_text;

/// What these jobs are called, and what a job's log line is filed under.
const KIND: &str = "verify.run";

/// A main disk or an existing disk may be this long, no longer (design
/// 0014 §1.1: taking inputs has a stop).
pub const IMAGE_MAX_BYTES: u64 = 64 * 1024 * 1024 * 1024;
/// A private key may be this long.
pub const KEY_MAX_BYTES: u64 = 64 * 1024;
/// All inputs together must be taken within this.
pub const TAKE_TIME_LIMIT: Duration = Duration::from_secs(600);
/// The verifier has the target's memory plus this, and at least
/// [`VERIFIER_MEMORY_MIN_MB`] (contract L8).
pub const VERIFIER_MEMORY_OVERHEAD_MB: u64 = 1024;
pub const VERIFIER_MEMORY_MIN_MB: u64 = 2048;
/// One verdict keeps at most this many frames, and this many bytes of them.
pub const FRAMES_MAX: u32 = 2000;
pub const FRAMES_MAX_BYTES: u64 = 512 * 1024 * 1024;

/// How long looking at the verifier's kernel log may take.
const KERNEL_LOG_TIMEOUT: Duration = Duration::from_secs(20);

/// What the target in a verifier is called in messages.
const LABEL: &str = "the verifier";

/// The memory a verifier gets for a target of `target_mb`.
pub fn verifier_memory_mb(target_mb: u64) -> u64 {
    (target_mb + VERIFIER_MEMORY_OVERHEAD_MB).max(VERIFIER_MEMORY_MIN_MB)
}

/// One file the definitions name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wanted {
    role: InputRole,
    path: String,
    limit: u64,
}

fn role_name(role: InputRole) -> &'static str {
    match role {
        InputRole::Image => "the image",
        InputRole::Disk => "a disk",
        InputRole::Key => "the private key",
        InputRole::CopySrc => "a file to copy in",
    }
}

/// Every file the two definitions name, once each, in a fixed order: the
/// image, the disks, the key, the files to copy in.
fn wanted(target: &TargetDefinition, check: &CheckDefinition) -> Vec<Wanted> {
    let mut all = vec![Wanted {
        role: InputRole::Image,
        path: target.image.clone(),
        limit: IMAGE_MAX_BYTES,
    }];
    for disk in target.disks.iter().filter_map(|disk| disk.image.as_deref()) {
        all.push(Wanted {
            role: InputRole::Disk,
            path: disk.to_string(),
            limit: IMAGE_MAX_BYTES,
        });
    }
    if let Some(key) = target
        .access
        .as_ref()
        .and_then(|access| access.ssh.as_ref())
        .and_then(|ssh| ssh.key.as_deref())
    {
        all.push(Wanted {
            role: InputRole::Key,
            path: key.to_string(),
            limit: KEY_MAX_BYTES,
        });
    }
    for source in check.referenced_files() {
        all.push(Wanted {
            role: InputRole::CopySrc,
            path: source.to_string(),
            limit: COPY_MAX_BYTES,
        });
    }
    // A file named twice is one input, under the role named first.
    let mut seen = BTreeSet::new();
    all.retain(|one| seen.insert(one.path.clone()));
    all
}

/// Why a file cannot be an input, as the method's or the job's error.
fn not_an_input(one: &Wanted, error: &TakeError) -> ApiError {
    let what = format!("`{}` ({})", one.path, role_name(one.role));
    match error {
        TakeError::NotPlain => ApiError::new(
            ErrorCode::SysembleNotFound,
            format!(
                "{what} is not there, is (or lies behind) a symbolic link, or is not a regular file"
            ),
        ),
        TakeError::TwoNames => ApiError::new(
            ErrorCode::SysembleNotFound,
            format!(
                "{what} has a second name (a hard link); a verdict takes only files that have one"
            ),
        )
        .with_next("copy it to a file of its own (cp, not ln) and name that one"),
        TakeError::BadPath => {
            ApiError::invalid(format!("{what} is not a plain path under /work"))
        }
        TakeError::TooLarge { size, limit } => ApiError::invalid(format!(
            "{what} is {size} bytes; for a verdict it may be at most {limit}"
        )),
        TakeError::NoSpace { needed, free } => ApiError::internal(format!(
            "{what} would have to be copied in full, and there is no room where verdicts keep their inputs: {needed} bytes needed, {free} free"
        )),
        TakeError::Stopped => ApiError::new(
            ErrorCode::SysembleCancelled,
            format!("stopped while taking {what}"),
        ),
        TakeError::Failed(message) => {
            ApiError::internal(format!("{what} could not be taken: {message}"))
        }
    }
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What the method worked out and the job needs.
struct Plan {
    workspace: String,
    /// Whether the workspace was running when the verdict was asked for.
    running: bool,
    shared_root: PathBuf,
    check_text: Vec<u8>,
    target_text: Vec<u8>,
    definition: CheckDefinition,
    target: TargetDefinition,
    wanted: Vec<Wanted>,
    repeat: u32,
    memory_mb: u64,
}

impl Supervisor {
    /// `verify.run`. Everything that keeps a verdict from starting and can
    /// be told at once is answered here, in the contract's order (L8); the
    /// rest is the job's.
    pub fn verify_run(
        self: &Arc<Self>,
        params: &CheckRunParams,
        session: &str,
    ) -> Result<CheckRunStarted, ApiError> {
        // The workspace: there, not archived, sharing a directory. It need
        // not be running — its files are read on the host, and the check
        // runs elsewhere.
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let record = self.record(&name).ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("there is no workspace `{name}`"),
            )
        })?;
        if record.repo.host.is_empty() {
            return Err(ApiError::invalid(format!(
                "workspace `{name}` shares no directory, so there is nothing a verdict could read its definitions and images from"
            )));
        }
        let shared_root = PathBuf::from(&record.repo.host);

        // The two definitions.
        let check_text = self.read_definition(&record.repo.host, &params.file)?;
        let definition = parse_check(&check_text)?;
        // `check/v2` (several targets, networks, a matrix) is run by the
        // executor of work package M3-4; until then it is refused here.
        let Some(target_path) = definition.v1_target() else {
            return Err(ApiError::invalid(if definition.is_v2() {
                "check/v2 definitions cannot be run by this version yet".to_string()
            } else {
                "target: missing".to_string()
            }));
        };
        if !sysemble_api::is_work_relative_path(target_path) {
            return Err(ApiError::invalid(format!(
                "target: `{target_path}` must be a path under /work (not absolute, no `..`)"
            )));
        }
        let target_text = self.read_definition(&record.repo.host, target_path)?;
        let target = parse_definition(&target_text)?;
        let problems = definition.problems(&target);
        if !problems.is_empty() {
            return Err(ApiError::invalid(format!(
                "the check definition `{}` cannot be run: {}",
                params.file,
                problems.join("; ")
            )));
        }
        let repeat = params.repeat.unwrap_or_else(|| definition.repeat());

        // The files they name: opened the careful way, looked at, closed.
        let wanted = wanted(&target, &definition);
        for one in &wanted {
            let seen = artifacts::look(&shared_root, &one.path)
                .map_err(|error| not_an_input(one, &error))?;
            if seen.size > one.limit {
                return Err(not_an_input(
                    one,
                    &TakeError::TooLarge {
                        size: seen.size,
                        limit: one.limit,
                    },
                ));
            }
        }

        // Room for the verifier.
        let memory_mb = verifier_memory_mb(target.memory_mb());
        let active: Vec<(String, u64)> = self
            .records()
            .values()
            .filter(|record| record.is_active())
            .map(|record| (record.name.clone(), record.memory_mb))
            .collect();
        super::budget::check(
            self.config.limits,
            &active
                .iter()
                .map(|(name, memory)| (name.as_str(), *memory))
                .collect::<Vec<_>>(),
            memory_mb,
        )?;

        // One verdict at a time; and the one validation machine there may
        // be is not in use by a comparison. The place is given back when
        // the job's function is dropped — whether it ran or not.
        let place = self.verdict.take(()).map_err(|occupied| match occupied.0 {
            Some(job) => ApiError::new(
                ErrorCode::SysembleBusy,
                format!("a verdict is already running: job {job}"),
            )
            .with_next(format!(
                "wait for it, or cancel it: sysemble job wait {job}"
            )),
            None => ApiError::new(ErrorCode::SysembleBusy, "a verdict is just starting")
                .with_next("see which: sysemble job list"),
        })?;
        let held = place.guard();
        if crate::runner::active_count(self.home()) > 0 {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                "the validation machine is in use by a comparison (`env diff`); there is one at a time",
            )
            .with_next("try again when it has finished: sysemble job list"));
        }

        let plan = Plan {
            workspace: name.clone(),
            running: record.is_active(),
            shared_root,
            check_text,
            target_text,
            definition,
            target,
            wanted,
            repeat,
            memory_mb,
        };
        let supervisor = Arc::clone(self);
        let job = self
            .jobs
            .spawn_host_judged(KIND, Some(name), session, move |job| {
                let _held = held;
                supervisor.run_verdict(&plan, &job)
            })?;
        place.named(&job);
        Ok(CheckRunStarted { job })
    }

    /// The job behind `verify.run`.
    fn run_verdict(
        self: &Arc<Self>,
        plan: &Plan,
        job: &HostJobContext,
    ) -> Result<Judged, ApiError> {
        match self.judge(plan, job) {
            // Cancelled before the verifier was up: the job is cancelled,
            // with nothing to show — no result, no evidence.
            Err(error) if error.code == ErrorCode::SysembleCancelled && job.cancelled() => {
                Ok(Judged {
                    result: serde_json::Value::Null,
                    exit_code: exit_code_of(Verdict::Inconclusive),
                    stopped_on_request: true,
                })
            }
            other => other,
        }
    }

    fn judge(self: &Arc<Self>, plan: &Plan, job: &HostJobContext) -> Result<Judged, ApiError> {
        // From before the save point is made until after the evidence that
        // names it is registered, this workspace's checkpoints are spoken
        // for: `env.rm` must not decide from the evidence registered so far.
        let _spoken_for = SpokenFor::new(self, &plan.workspace);
        let say = |line: &str| {
            let _ = job.progress(line);
        };
        let cancelled = || {
            ApiError::new(
                ErrorCode::SysembleCancelled,
                "cancelled before the verifier was up; there is no evidence",
            )
        };
        let mut limitations: Vec<String> = Vec::new();

        // ---- Until the verifier is up: a failure ends the job, no evidence.

        // The inputs, each taken once; from here on only these copies count.
        let store = self.artifacts();
        let started = Instant::now();
        let mut inputs: Vec<InputFile> = Vec::with_capacity(plan.wanted.len());
        for one in &plan.wanted {
            let taken = store
                .take(&plan.shared_root, &one.path, Some(one.limit), &|| {
                    !job.cancelled() && started.elapsed() < TAKE_TIME_LIMIT
                })
                .map_err(|error| match error {
                    TakeError::Stopped if job.cancelled() => cancelled(),
                    TakeError::Stopped => ApiError::new(
                        ErrorCode::SysembleTimeout,
                        format!(
                            "the inputs were not all taken within {} s (at `{}`); there is no evidence",
                            TAKE_TIME_LIMIT.as_secs(),
                            one.path
                        ),
                    ),
                    other => not_an_input(one, &other),
                })?;
            say(&format!(
                "input {}: {} bytes, {}, sha256 {}",
                one.path,
                taken.size,
                taken.how.as_str(),
                taken.sha256
            ));
            inputs.push(InputFile {
                role: one.role,
                path: one.path.clone(),
                sha256: taken.sha256,
                size: taken.size,
            });
        }
        if job.cancelled() {
            return Err(cancelled());
        }

        // Where the verdict came from. A workspace that runs gets a save
        // point first; one that cannot be made is noted and nothing more.
        let mut origin = EvidenceOrigin {
            workspace: plan.workspace.clone(),
            checkpoint: None,
            stage: None,
        };
        if plan.running {
            match self.temporary_checkpoint(&plan.workspace, Some("before a verdict")) {
                Ok(checkpoint) => {
                    say(&format!("save point {checkpoint} of the workspace"));
                    origin.checkpoint = Some(checkpoint);
                }
                Err(error) => limitations.push(format!(
                    "no save point of the workspace was made before the verdict: {}",
                    error.message
                )),
            }
        }

        // The verifier, with exactly these inputs as its read-only /work.
        let layout = store.layout_of(&job.job);
        let _laid_out = RemovedOnDrop(layout.clone());
        store
            .lay_out(
                &layout,
                &inputs
                    .iter()
                    .map(|input| (input.path.clone(), input.sha256.clone()))
                    .collect::<Vec<_>>(),
            )
            .map_err(|error| {
                ApiError::internal(format!(
                    "the inputs could not be laid out for the verifier: {error}"
                ))
            })?;
        let mut spec = RunnerSpec::new(Vec::new());
        spec.share = Some(layout);
        spec.config = RunnerConfig {
            memory_mb: plan.memory_mb,
            cpus: plan.target.cpus().max(2),
            ..RunnerConfig::default()
        };
        let runner = Runner::start(self, spec)?;
        let access = runner
            .access()
            .cloned()
            .ok_or_else(|| ApiError::internal("the verifier has no access"))?;
        let driver = self.driver_in(&access)?;
        // What the verifier sees under /work is what was taken.
        let image = &inputs[0];
        let seen = driver
            .probe(std::slice::from_ref(&image.path))
            .map_err(crate::target::service::common)?;
        let as_taken = seen.first().is_some_and(|probed| {
            probed.kind == ProbedKind::File && probed.readable && probed.bytes == image.size
        });
        if !as_taken {
            return Err(ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                format!(
                    "the verifier does not see `{}` as it was taken ({} bytes): {:?}",
                    image.path,
                    image.size,
                    seen.first().map(|probed| (probed.kind, probed.bytes))
                ),
            ));
        }
        if job.cancelled() {
            return Err(cancelled());
        }
        say(&format!(
            "verifier ready: {} MiB for a target of {} MiB",
            plan.memory_mb,
            plan.target.memory_mb()
        ));

        // ---- From here on there will be evidence.

        let staging = self.evidence().staging(&job.job).map_err(|error| {
            ApiError::internal(format!("the evidence could not be begun: {error}"))
        })?;
        let (mut result, kept) = {
            let site = VerifierSite {
                supervisor: self,
                driver,
                store: TargetStore::new(&runner.paths().dir.join("host"), "target")
                    .keeping_frames(FRAMES_MAX as usize),
                runner: &runner,
                memory_mb: plan.memory_mb,
                target_memory_mb: plan.target.memory_mb(),
                reading: Arc::new(LastReading::new()),
                staging: &staging,
                repeated: plan.repeat > 1,
                kept: RefCell::new(Kept::default()),
            };
            let bench = SiteBench {
                site: &site,
                target_text: &plan.target_text,
            };
            let clock = WallClock::new();
            let executor = Executor {
                bench: &bench,
                clock: &clock,
                cancelled: &|| job.cancelled(),
                progress: &say,
            };
            let result = executor.run_all(&plan.definition, plan.repeat, Protection::Sealed);
            (result, site.kept.into_inner())
        };
        // The verifier is done with; what was to be kept of it is on the
        // host already.
        runner.destroy();

        limitations.extend(result.limitations.iter().cloned());
        limitations.extend(kept.limitations);
        let emulator = match kept.emulator {
            Some(seen) => EmulatorInfo {
                version: seen.version,
                machine: seen.machine,
                accel: seen.accel,
                arch: plan.target.arch,
            },
            None => {
                limitations.push(
                    "the target never started, so the emulator's version, machine and acceleration are unknown"
                        .to_string(),
                );
                unknown_emulator(plan.target.arch)
            }
        };
        result.limitations = limitations.clone();

        let (base_image, base_image_sha256) = self.verifier_image();
        let written = staging
            .write("check.yaml", &plan.check_text)
            .and_then(|()| {
                let redacted = serde_yaml::to_string(&plan.target.redacted())
                    .map_err(std::io::Error::other)?;
                staging.write("target.yaml", redacted.as_bytes())
            });
        if let Err(error) = written {
            return Err(ApiError::internal(format!(
                "the evidence could not be written, so none was registered: {error}"
            )));
        }
        let manifest_inputs = EvidenceInputs {
            files: inputs,
            check_sha256: hex(Sha256::digest(&plan.check_text)),
            target_sha256: hex(Sha256::digest(&plan.target_text)),
            base_image,
            base_image_sha256,
            runtime_version: env!("CARGO_PKG_VERSION").to_string(),
            emulator,
        };
        let seal = staging.seal(self.evidence(), self.oplog()?, |id, previous| {
            EvidenceManifest {
                id,
                created_at: super::now_timestamp(),
                job: job.job.clone(),
                workspace: plan.workspace.clone(),
                inputs: manifest_inputs,
                environment: EvidenceEnvironment::Simulated,
                protection: Sealed::Sealed,
                origin: Some(origin),
                verdict: result.verdict,
                reason: result.reason,
                tally: result.tally,
                runs: result.runs.clone(),
                limitations,
                previous,
                targets: Vec::new(),
                networks: Vec::new(),
                matrix: None,
                bisect: None,
            }
        })?;
        say(&format!("evidence {} registered", seal.id));
        result.evidence = Some(seal.id);

        // Stopped because it was asked to: a step was cut short, or an
        // execution never began. A cancel that came too late to leave
        // anything undone is not one.
        let stopped_on_request = job.cancelled()
            && result.runs.iter().any(|run| {
                run.steps.is_empty()
                    || run
                        .steps
                        .iter()
                        .any(|step| step.reason == Some(Reason::Cancelled))
            });
        Ok(Judged {
            exit_code: exit_code_of(result.verdict),
            result: serde_json::to_value(&result)
                .map_err(|error| ApiError::internal(error.to_string()))?,
            stopped_on_request,
        })
    }

    /// The base image a verifier runs, by name and by the digest of its
    /// disk; `unknown` where the image does not say.
    fn verifier_image(&self) -> (String, String) {
        match self.resolve_image(None) {
            Ok(image) => {
                let digest = image
                    .manifest
                    .disk
                    .as_ref()
                    .map(|disk| disk.sha256.clone())
                    .filter(|digest| !digest.is_empty())
                    .unwrap_or_else(|| "unknown".to_string());
                (image.reference, digest)
            }
            Err(_) => ("unknown".to_string(), "unknown".to_string()),
        }
    }
}

/// How much of the end of a serial log is read for `summary`.
const SERIAL_TAIL_BYTES: u64 = 64 * 1024;

fn wire<T: serde::Serialize>(value: &T) -> Option<String> {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
}

/// The verdict a registration's summary line carries (`verdict=fail
/// workspace=dev`), for evidence whose manifest cannot be read.
fn verdict_in(summary: &str) -> Option<(Verdict, String)> {
    let mut verdict = None;
    let mut workspace = None;
    for part in summary.split_whitespace() {
        if let Some(value) = part.strip_prefix("verdict=") {
            verdict = match value {
                "pass" => Some(Verdict::Pass),
                "fail" => Some(Verdict::Fail),
                "inconclusive" => Some(Verdict::Inconclusive),
                _ => None,
            };
        } else if let Some(value) = part.strip_prefix("workspace=") {
            workspace = Some(value.to_string());
        }
    }
    Some((verdict?, workspace?))
}

/// The last lines of the serial log that goes with `run` in the evidence
/// directory `dir`: of its last boot, the readable copy.
fn serial_tail(dir: &std::path::Path, run: u32, repeated: bool) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let logs = if repeated {
        dir.join("serial").join(format!("run-{run}"))
    } else {
        dir.join("serial")
    };
    let last = std::fs::read_dir(&logs)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            let boot: u32 = name
                .strip_prefix("boot-")?
                .strip_suffix(".log")?
                .parse()
                .ok()?;
            Some((boot, entry.path()))
        })
        .max_by_key(|(boot, _)| *boot);
    let Some((_, path)) = last else {
        return Vec::new();
    };
    let Ok(mut file) = std::fs::File::open(&path) else {
        return Vec::new();
    };
    let length = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    let from = length.saturating_sub(SERIAL_TAIL_BYTES);
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(from)).is_err() || file.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    if from > 0 && !lines.is_empty() {
        // The first line was cut somewhere in its middle.
        lines.remove(0);
    }
    let lines: Vec<String> = lines
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect();
    let keep = crate::nodes::summary::SERIAL_LINES;
    lines[lines.len().saturating_sub(keep)..].to_vec()
}

impl Supervisor {
    /// Whether a verdict asked from `workspace` is under way: it may have
    /// taken a save point of it that no registered evidence names yet, and
    /// will name it when it seals.
    ///
    /// For `env.rm`, which holds the workspace's reservation when it asks.
    /// The order that makes this enough: the verdict says it is under way
    /// *before* it takes the save point, taking the save point needs the
    /// reservation `env.rm` holds, and the verdict stops saying so only
    /// *after* its evidence is registered. So `env.rm` either sees the
    /// verdict under way, or sees its evidence registered (the operation
    /// log has grown, and what is kept of it is read anew), or the save
    /// point was never taken.
    pub(super) fn verdict_under_way_of(&self, workspace: &str) -> bool {
        self.verdict_of
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_deref()
            == Some(workspace)
    }

    /// For `summary`: the most recent registered verdict that was not
    /// `pass` — which step decided it, why, and how the serial log ended.
    /// `None` when there is none, and when the operation log cannot be read
    /// (then nothing can be said, and `summary` is no place for an error).
    pub(super) fn last_not_pass(&self) -> Option<crate::nodes::summary::LastVerdict> {
        let oplog = self.oplog().ok()?;
        // Not known what is registered: nothing to say, and nothing kept.
        let registered = self.registered_evidence()?;
        self.last_not_pass.at(
            oplog.last_seq(),
            || self.find_last_not_pass(&registered),
            |_| true,
        )
    }

    fn find_last_not_pass(
        &self,
        registered: &[crate::evidence::Registered],
    ) -> Option<crate::nodes::summary::LastVerdict> {
        use crate::nodes::summary::LastVerdict;
        for one in registered.iter().rev() {
            let Some(manifest) = self.evidence().manifest_of(&one.id) else {
                // Registered, and its manifest is gone or damaged: all that
                // is known of it is what its registration says.
                match verdict_in(&one.summary) {
                    Some((Verdict::Pass, _)) | None => continue,
                    Some((verdict, workspace)) => {
                        return Some(LastVerdict {
                            evidence: one.id.clone(),
                            workspace,
                            verdict,
                            step: None,
                            reason: None,
                            detail: Some(
                                "its evidence directory is missing or cannot be read".to_string(),
                            ),
                            serial_tail: Vec::new(),
                        })
                    }
                }
            };
            if manifest.verdict == Verdict::Pass {
                continue;
            }
            // The step that decided it: in the first execution that ended
            // as the whole did, the first step with that verdict (and, for
            // "no conclusion", that reason).
            let run = manifest
                .runs
                .iter()
                .find(|run| run.verdict == manifest.verdict && run.reason == manifest.reason)
                .or_else(|| {
                    manifest
                        .runs
                        .iter()
                        .find(|run| run.verdict != Verdict::Pass)
                });
            let step = run.and_then(|run| {
                run.steps
                    .iter()
                    .find(|step| step.verdict == run.verdict && step.reason == run.reason)
            });
            return Some(LastVerdict {
                evidence: manifest.id.clone(),
                workspace: manifest.workspace.clone(),
                verdict: manifest.verdict,
                step: step.map(|step| {
                    (
                        step.index as usize,
                        wire(&step.kind).unwrap_or_else(|| "step".to_string()),
                    )
                }),
                reason: manifest.reason.as_ref().and_then(wire),
                detail: step.and_then(|step| step.detail.clone()),
                serial_tail: run
                    .map(|run| {
                        serial_tail(
                            &self.evidence().dir_of(&manifest.id),
                            run.run,
                            manifest.runs.len() > 1,
                        )
                    })
                    .unwrap_or_default(),
            });
        }
        None
    }
}

fn unknown_emulator(arch: Arch) -> EmulatorInfo {
    EmulatorInfo {
        version: "unknown".to_string(),
        machine: "unknown".to_string(),
        accel: "unknown".to_string(),
        arch,
    }
}

/// Says, for as long as it lives, that a verdict of this workspace is under
/// way (see [`Supervisor::verdict_under_way_of`]).
struct SpokenFor<'a>(&'a Supervisor);

impl<'a> SpokenFor<'a> {
    fn new(supervisor: &'a Supervisor, workspace: &str) -> Self {
        *supervisor
            .verdict_of
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(workspace.to_string());
        SpokenFor(supervisor)
    }
}

impl Drop for SpokenFor<'_> {
    fn drop(&mut self) {
        *self
            .0
            .verdict_of
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }
}

/// Removes a directory when the job is over.
struct RemovedOnDrop(PathBuf);

impl Drop for RemovedOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What the site keeps track of while a verdict runs.
#[derive(Default)]
struct Kept {
    /// The execution and the step in progress.
    run: u32,
    index: u32,
    /// Frames kept in this execution, and in the verdict so far.
    frames_in_run: u32,
    frames: u32,
    frame_bytes: u64,
    /// Frames of the target's store already looked at, by name, with the
    /// number each was kept under (`None`: not kept, the verdict was full).
    frames_seen: BTreeMap<String, Option<u32>>,
    /// Frames kept since the step in progress began.
    frames_of_step: Vec<u32>,
    /// Whether one more look was taken when the step in progress ended.
    looked: bool,
    /// Per boot of this execution: how much of its serial log is kept.
    serial: BTreeMap<u32, u64>,
    /// Files being brought out: `dst` → the name to take it by.
    coming_out: BTreeMap<String, String>,
    emulator: Option<EmulatorSeen>,
    limitations: Vec<String>,
    /// Limitations that are said once however often they apply.
    said: BTreeSet<&'static str>,
}

/// Where the target of a verdict is: in the verifier. Nothing here is
/// addressed by a workspace's name, and no agent's call can reach it.
struct VerifierSite<'a> {
    supervisor: &'a Supervisor,
    driver: Arc<dyn TargetDriver>,
    store: TargetStore,
    runner: &'a Runner,
    memory_mb: u64,
    target_memory_mb: u64,
    reading: Arc<LastReading>,
    staging: &'a Staging,
    /// Whether the definition is executed more than once (then everything
    /// kept is under `run-<n>/`).
    repeated: bool,
    kept: RefCell<Kept>,
}

impl VerifierSite<'_> {
    fn target(&self) -> Target<'_> {
        Target {
            name: LABEL,
            store: self.store.clone(),
            driver: self.driver.as_ref(),
        }
    }

    /// `frames`, `serial` or `steps`, with `run-<n>/` when repeated.
    fn under(&self, top: &str, run: u32) -> String {
        if self.repeated {
            format!("{top}/run-{run}")
        } else {
            top.to_string()
        }
    }

    /// Note something that could not be kept. It changes no result.
    fn limitation(&self, text: String) {
        self.kept.borrow_mut().limitations.push(text);
    }

    fn limitation_once(&self, key: &'static str, text: String) {
        let mut kept = self.kept.borrow_mut();
        if kept.said.insert(key) {
            kept.limitations.push(text);
        }
    }

    fn step_label(&self) -> String {
        let kept = self.kept.borrow();
        format!("run {} step {}", kept.run, kept.index)
    }

    /// Bring what the current boot has written to its serial port to the
    /// host and add what is new to the evidence.
    fn keep_serial(&self) {
        let cursor = match self.target().serial_to_the_end() {
            Ok(Some(cursor)) => cursor,
            Ok(None) => return,
            Err(error) => {
                self.limitation(format!(
                    "{}: the serial log could not be fetched to its end: {}",
                    self.step_label(),
                    error.message
                ));
                return;
            }
        };
        let (run, have) = {
            let kept = self.kept.borrow();
            (
                kept.run,
                kept.serial.get(&cursor.boot).copied().unwrap_or(0),
            )
        };
        let on_host = self.store.serial_len(cursor.boot);
        if on_host > have {
            let appended = self.store.read_serial(cursor.boot, have).and_then(|bytes| {
                self.staging.append(
                    &format!("{}/boot-{}.raw", self.under("serial", run), cursor.boot),
                    &bytes,
                )
            });
            match appended {
                Ok(()) => {
                    self.kept.borrow_mut().serial.insert(cursor.boot, on_host);
                }
                Err(error) => self.limitation(format!(
                    "{}: the serial log of boot {} could not be kept: {error}",
                    self.step_label(),
                    cursor.boot
                )),
            }
        }
        if cursor.truncated {
            self.limitation_once(
                "serial-truncated",
                format!(
                    "the serial log of a boot (run {run}, boot {}) is longer than is kept; its end is missing",
                    cursor.boot
                ),
            );
        }
    }

    /// Add the frames the target's store has gained to the evidence.
    fn keep_frames(&self) {
        let frames = self.target().frames_stored();
        let run = self.kept.borrow().run;
        // A (re)start empties the target's store and numbers its frames
        // from one again: a name that is no longer there is forgotten, so
        // that a frame of the next boot under the same name is a new one.
        let there: BTreeSet<String> = frames
            .iter()
            .map(|frame| format!("{}-{}", frame.sequence, frame.digest_start))
            .collect();
        self.kept
            .borrow_mut()
            .frames_seen
            .retain(|name, _| there.contains(name));
        for frame in frames {
            let name = format!("{}-{}", frame.sequence, frame.digest_start);
            if self.kept.borrow().frames_seen.contains_key(&name) {
                continue;
            }
            self.kept
                .borrow_mut()
                .frames_seen
                .insert(name.clone(), None);
            let size = std::fs::metadata(&frame.path).map(|m| m.len()).unwrap_or(0);
            let full = {
                let kept = self.kept.borrow();
                kept.frames >= FRAMES_MAX || kept.frame_bytes + size > FRAMES_MAX_BYTES
            };
            if full {
                self.limitation_once(
                    "frames-full",
                    format!(
                        "more frames were seen than a verdict keeps ({FRAMES_MAX} frames, {FRAMES_MAX_BYTES} bytes); the later ones are missing"
                    ),
                );
                continue;
            }
            let number = self.kept.borrow().frames_in_run + 1;
            let copied = self
                .staging
                .place(&format!("{}/{number}.png", self.under("frames", run)))
                .and_then(|place| std::fs::copy(&frame.path, place));
            match copied {
                Ok(_) => {
                    let mut kept = self.kept.borrow_mut();
                    kept.frames_in_run = number;
                    kept.frames += 1;
                    kept.frame_bytes += size;
                    kept.frames_of_step.push(number);
                    kept.frames_seen.insert(name, Some(number));
                }
                Err(error) => self.limitation(format!(
                    "{}: a frame could not be kept: {error}",
                    self.step_label()
                )),
            }
        }
    }

    /// Take one more look at the screen, for the record. Reads nothing and
    /// sends nothing to the target. A target without a display has no
    /// screen, and one that is not running (or is not there) shows nothing:
    /// neither is a look that failed.
    ///
    /// Whether the screen was seen.
    fn look_once_more(&self, when: &str) -> bool {
        let target = self.target();
        if !target.has_display() {
            return false;
        }
        match target.frame(None, None) {
            Ok(_) => true,
            Err(error)
                if matches!(
                    error.code,
                    ErrorCode::SysembleTargetExited | ErrorCode::SysembleNotFound
                ) =>
            {
                false
            }
            Err(error) => {
                self.limitation(format!(
                    "{when}: the screen could not be looked at once more: {}",
                    error.message
                ));
                false
            }
        }
    }

    /// The screen as it is now belongs to the step in progress, whether or
    /// not looking at it made a new frame: a screen that has not changed
    /// since an earlier step looked is kept once, under that step's number,
    /// and is named here again.
    fn name_the_latest_frame(&self) {
        let Some(latest) = self.target().frames_stored().pop() else {
            return;
        };
        let name = format!("{}-{}", latest.sequence, latest.digest_start);
        let mut kept = self.kept.borrow_mut();
        if let Some(Some(number)) = kept.frames_seen.get(&name).copied() {
            if !kept.frames_of_step.contains(&number) {
                kept.frames_of_step.push(number);
            }
        }
    }

    fn note_emulator(&self) {
        if self.kept.borrow().emulator.is_some() {
            return;
        }
        if let Ok(Some(record)) = self.store.load() {
            self.kept.borrow_mut().emulator = record.emulator;
        }
    }
}

impl Site for VerifierSite<'_> {
    fn with<T>(
        &self,
        action: impl FnOnce(&Target<'_>, u64) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        action(&self.target(), self.memory_mb)
    }

    fn reach<T>(
        &self,
        reaching: Reaching<'_>,
        run: impl FnOnce(&Target<'_>, &Reach) -> Result<T, reach::Outcome>,
    ) -> Result<T, (ApiError, About)> {
        let target = self.target();
        let told = |outcome: reach::Outcome| {
            let about = about_of(&outcome, reaching);
            (target.reach_error(outcome, reaching), about)
        };
        let prepared = target.reach_prepare().map_err(&told)?;
        run(&target, &prepared).map_err(|outcome| told(target.reach_settle(&prepared, outcome)))
    }

    fn recognizer(&self) -> Arc<dyn Recognizer> {
        self.supervisor.recognizer()
    }

    fn reading(&self) -> Arc<LastReading> {
        Arc::clone(&self.reading)
    }

    fn store(&self) -> TargetStore {
        self.store.clone()
    }

    fn out_path(&self, dst: &str) -> Result<String, reach::Outcome> {
        // Not back into a shared directory: into the verifier's hand-over
        // place, from where it goes into the evidence.
        let (name, path) = self
            .driver
            .outbox()
            .map_err(|error| reach::Outcome::Tool(error.message))?;
        self.kept
            .borrow_mut()
            .coming_out
            .insert(dst.to_string(), name);
        Ok(path)
    }

    fn out_of_memory(&self) -> Option<String> {
        let argv: Vec<String> = ["sudo", "-n", "dmesg"]
            .iter()
            .map(|part| part.to_string())
            .collect();
        let events = crate::server::event::EventSink::discard("verifier-kernel-log");
        let output = self.runner.run(&argv, KERNEL_LOG_TIMEOUT, &events).ok()?;
        emulator_killed_for_memory(&output.stdout).then(|| {
            format!(
                "the verifier ({} MiB) ran out of memory and its kernel killed the emulator of a target of {} MiB; this says nothing about the target — the verifier's memory is the target's plus {VERIFIER_MEMORY_OVERHEAD_MB} MiB (at least {VERIFIER_MEMORY_MIN_MB}), and that was not enough here",
                self.memory_mb, self.target_memory_mb
            )
        })
    }

    fn ran(&self, report: &ExecReport) {
        let (run, index) = {
            let kept = self.kept.borrow();
            (kept.run, kept.index)
        };
        let dir = format!("{}/{index}", self.under("steps", run));
        let mut written = self
            .staging
            .write(&format!("{dir}/stdout"), &report.stdout)
            .and_then(|()| self.staging.write(&format!("{dir}/stderr"), &report.stderr));
        if report.stdout_dropped > 0 || report.stderr_dropped > 0 {
            written = written.and_then(|()| {
                self.staging.write(
                    &format!("{dir}/truncated"),
                    format!(
                        "stdout {}\nstderr {}\n",
                        report.stdout_dropped, report.stderr_dropped
                    )
                    .as_bytes(),
                )
            });
        }
        if let Err(error) = written {
            self.limitation(format!(
                "{}: the command's output could not be kept: {error}",
                self.step_label()
            ));
        }
    }

    fn brought_out(&self, dst: &str, _path: &str, moved: &Moved) {
        let Some(name) = self.kept.borrow_mut().coming_out.remove(dst) else {
            return;
        };
        let (run, index) = {
            let kept = self.kept.borrow();
            (kept.run, kept.index)
        };
        let kept = self
            .driver
            .take_out(&name, COPY_MAX_BYTES)
            .map_err(|error| error.message)
            .and_then(|bytes| {
                if bytes.len() as u64 != moved.bytes || hex(Sha256::digest(&bytes)) != moved.sha256
                {
                    return Err("what arrived is not what the target sent".to_string());
                }
                self.staging
                    .write(
                        &format!("{}/{index}/files/{dst}", self.under("steps", run)),
                        &bytes,
                    )
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = kept {
            self.limitation(format!(
                "{}: the file brought out as `{dst}` could not be kept: {error}",
                self.step_label()
            ));
        }
    }

    fn step_began(&self, run: u32, index: u32, kind: sysemble_api::StepKind) {
        let same_execution = {
            let mut kept = self.kept.borrow_mut();
            let same_execution = kept.run == run;
            if !same_execution {
                // A new execution: its target is a new one.
                kept.frames_in_run = 0;
                kept.frames_seen.clear();
                kept.serial.clear();
            }
            kept.run = run;
            kept.index = index;
            kept.looked = false;
            kept.frames_of_step.clear();
            kept.coming_out.clear();
            same_execution
        };
        // A boot may start the target again, and starting it discards the
        // log of the boot before. What that boot wrote since the last step
        // ended — a target that shut itself down after a command returned,
        // say — is fetched now, or it would be in no evidence. (Not at the
        // first step of an execution: the target there is the one of the
        // execution before, whose log was kept when that ended.)
        if same_execution && kind == sysemble_api::StepKind::Boot {
            self.keep_serial();
        }
    }

    fn step_ended(&self, _run: u32, _index: u32, outcome: Outcome) -> Vec<u32> {
        self.note_emulator();
        // What the screen showed when a step did not pass is what one wants
        // to see afterwards.
        let mut seen = false;
        if outcome.verdict != Verdict::Pass {
            seen = self.look_once_more(&self.step_label());
            // "Just looked" is a look that saw the screen: one that failed
            // leaves the look at the end of the execution to be taken.
            self.kept.borrow_mut().looked = seen;
        }
        self.keep_frames();
        if seen {
            self.name_the_latest_frame();
        }
        // Before the next step: a restart discards the log of this boot.
        self.keep_serial();
        std::mem::take(&mut self.kept.borrow_mut().frames_of_step)
    }

    fn run_ended(&self, run: u32) {
        let looked = {
            let mut kept = self.kept.borrow_mut();
            if kept.run != run {
                // Not one step of it was executed: there is nothing to keep.
                return;
            }
            kept.frames_of_step.clear();
            kept.looked
        };
        // How the screen was left — unless the last step executed has just
        // had that look taken.
        if !looked {
            let _ = self.look_once_more(&format!("run {run}, at its end"));
        }
        self.keep_frames();
        self.keep_serial();
        // The same logs with the control sequences taken out, to read.
        let boots: Vec<u32> = self.kept.borrow().serial.keys().copied().collect();
        for boot in boots {
            let stem = format!("{}/boot-{boot}", self.under("serial", run));
            let plain =
                std::fs::read(self.staging.dir().join(format!("{stem}.raw"))).and_then(|raw| {
                    self.staging
                        .write(&format!("{stem}.log"), serial_text(&raw).as_bytes())
                });
            if let Err(error) = plain {
                self.limitation(format!(
                    "run {run}: the readable copy of the serial log of boot {boot} could not be written: {error}"
                ));
            }
        }
    }
}

/// Whether a kernel log says the emulator was killed because memory ran
/// out: one line that has `out of memory`, `Killed process` (or `Kill
/// process`, as older kernels wrote), and, as the name of the process, one
/// that begins with `qemu-system-`. Another process being killed is not it.
pub fn emulator_killed_for_memory(kernel_log: &str) -> bool {
    kernel_log.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        if !lower.contains("out of memory") {
            return false;
        }
        ["killed process ", "kill process "].iter().any(|marker| {
            lower.find(marker).is_some_and(|at| {
                // "… Killed process 1234 (qemu-system-x86) …"
                lower[at + marker.len()..]
                    .split_once('(')
                    .is_some_and(|(pid, name)| {
                        pid.trim().bytes().all(|byte| byte.is_ascii_digit())
                            && !pid.trim().is_empty()
                            && name.starts_with("qemu-system-")
                    })
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_verifier_gets_the_targets_memory_and_a_gigabyte_and_never_less_than_two() {
        assert_eq!(verifier_memory_mb(256), 2048);
        assert_eq!(verifier_memory_mb(1024), 2048);
        assert_eq!(verifier_memory_mb(1025), 2049);
        assert_eq!(verifier_memory_mb(4096), 5120);
    }

    #[test]
    fn a_registrations_summary_says_the_verdict_and_the_workspace() {
        assert_eq!(
            verdict_in("verdict=fail workspace=dev"),
            Some((Verdict::Fail, "dev".to_string()))
        );
        assert_eq!(
            verdict_in("verdict=inconclusive workspace=a-b"),
            Some((Verdict::Inconclusive, "a-b".to_string()))
        );
        assert_eq!(verdict_in("verdict=maybe workspace=dev"), None);
        assert_eq!(verdict_in("verdict=pass"), None);
        assert_eq!(verdict_in(""), None);
    }

    #[test]
    fn the_serial_tail_is_the_end_of_the_last_boot_without_empty_lines() {
        let dir = std::env::temp_dir().join(format!(
            "sysemble-serial-tail-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("serial/run-2")).unwrap();
        std::fs::write(dir.join("serial/boot-1.log"), "old boot\n").unwrap();
        let many: String = (1..=20).map(|n| format!("line {n}\n\n")).collect();
        std::fs::write(dir.join("serial/boot-10.log"), many).unwrap();
        std::fs::write(dir.join("serial/boot-10.raw"), "not this one\n").unwrap();
        std::fs::write(dir.join("serial/run-2/boot-1.log"), "second run\n").unwrap();
        let tail = serial_tail(&dir, 1, false);
        assert_eq!(tail.len(), crate::nodes::summary::SERIAL_LINES);
        assert_eq!(tail.first().map(String::as_str), Some("line 13"));
        assert_eq!(tail.last().map(String::as_str), Some("line 20"));
        assert_eq!(serial_tail(&dir, 2, true), ["second run"]);
        // No log of that execution: nothing, not an error.
        assert!(serial_tail(&dir, 3, true).is_empty());
        // A long log is read from near its end, and the line cut in the
        // middle is dropped.
        let long: String = (0..20_000).map(|n| format!("entry {n:06}\n")).collect();
        std::fs::write(dir.join("serial/boot-11.log"), long).unwrap();
        let tail = serial_tail(&dir, 1, false);
        assert_eq!(tail.last().map(String::as_str), Some("entry 019999"));
        assert!(tail.iter().all(|line| line.len() == "entry 000000".len()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_emulator_killed_for_lack_of_memory_counts() {
        for yes in [
            "[  812.4] Out of memory: Killed process 1234 (qemu-system-x86) total-vm:3246568kB, anon-rss:745432kB",
            "[  812.4] Out of memory: Kill process 77 (qemu-system-aar) score 912 or sacrifice child",
            "[ 9.1] Memory cgroup out of memory: Killed process 5 (qemu-system-x86_64) total-vm:1kB",
            "noise\n[1.0] oom-kill:constraint=CONSTRAINT_NONE\n[1.1] Out of memory: Killed process 9 (qemu-system-x86)\nmore",
        ] {
            assert!(emulator_killed_for_memory(yes), "{yes}");
        }
        for no in [
            "",
            "[  812.4] Out of memory: Killed process 1234 (python3) total-vm:1kB",
            "[  812.4] Killed process 1234 (qemu-system-x86)",
            "[  812.4] qemu-system-x86 invoked oom-killer: gfp_mask=0x100cca",
            "[  812.4] Out of memory: Killed process (qemu-system-x86)",
            "[  812.4] Out of memory: Killed process 12 (not-qemu-system-x86)",
            "[  1.0] Out of memory: Killed process 7 (sshd)\n[  2.0] qemu-system-x86[9]: segfault",
        ] {
            assert!(!emulator_killed_for_memory(no), "{no}");
        }
    }

    fn definitions(target: &str, steps: serde_json::Value) -> (TargetDefinition, CheckDefinition) {
        let target = parse_definition(target.as_bytes()).unwrap();
        let check: CheckDefinition = serde_json::from_value(serde_json::json!({
            "apiVersion": "sysemble.dev/check/v1",
            "target": "target.yaml",
            "steps": steps,
        }))
        .unwrap();
        (target, check)
    }

    #[test]
    fn every_named_file_is_wanted_once_with_its_role_and_limit() {
        let (target, check) = definitions(
            "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\ndisks:\n  - image: out/data.img\n    readonly: true\n  - size_gb: 1\naccess:\n  ssh:\n    user: root\n    key: keys/id\n",
            serde_json::json!([
                {"boot": {}},
                {"copy": {"src": "tools/a.sh", "to": "/root/a.sh"}},
                {"copy": {"src": "tools/a.sh", "to": "/root/b.sh"}},
                {"copy": {"from": "/etc/version", "dst": "out/version"}},
                {"copy": {"src": "out/disk.img", "to": "/root/copy.img"}},
            ]),
        );
        let all = wanted(&target, &check);
        assert_eq!(
            all.iter()
                .map(|one| (one.role, one.path.as_str(), one.limit))
                .collect::<Vec<_>>(),
            [
                (InputRole::Image, "out/disk.img", IMAGE_MAX_BYTES),
                (InputRole::Disk, "out/data.img", IMAGE_MAX_BYTES),
                (InputRole::Key, "keys/id", KEY_MAX_BYTES),
                (InputRole::CopySrc, "tools/a.sh", COPY_MAX_BYTES),
            ]
        );
    }

    #[test]
    fn why_a_file_is_no_input_says_which_file_and_what_to_do() {
        let one = Wanted {
            role: InputRole::Image,
            path: "out/disk.img".to_string(),
            limit: IMAGE_MAX_BYTES,
        };
        let missing = not_an_input(&one, &TakeError::NotPlain);
        assert_eq!(missing.code, ErrorCode::SysembleNotFound);
        assert!(missing.message.contains("`out/disk.img` (the image)"));
        let linked = not_an_input(&one, &TakeError::TwoNames);
        assert_eq!(linked.code, ErrorCode::SysembleNotFound);
        assert!(linked.message.contains("hard link"));
        assert!(linked.next.as_deref().unwrap_or("").contains("cp"));
        let large = not_an_input(
            &one,
            &TakeError::TooLarge {
                size: IMAGE_MAX_BYTES + 1,
                limit: IMAGE_MAX_BYTES,
            },
        );
        assert_eq!(large.code, ErrorCode::SysembleInvalidArgument);
        assert_eq!(
            not_an_input(&one, &TakeError::NoSpace { needed: 2, free: 1 }).code,
            ErrorCode::SysembleInternal
        );
        assert_eq!(
            not_an_input(&one, &TakeError::BadPath).code,
            ErrorCode::SysembleInvalidArgument
        );
    }
}
