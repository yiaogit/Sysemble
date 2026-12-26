//! Sealed verdicts on the state of a workspace itself (MC contract, section
//! 1): a check whose target is `backend: workspace`, judged on the disk of
//! one named checkpoint.
//!
//! The executor, its rules and the evidence writer are those of every other
//! verdict; what is new is the bench — the machine of
//! [`crate::runner::state`] — and which state it is made from. `verify.run`,
//! `verify.compare` and `verify.probe` all judge through
//! [`Supervisor::judge_state`]; `verify.replay` has a disk that is no
//! checkpoint of a workspace here and goes to [`Supervisor::judge_disk`],
//! which is what the other one comes to.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use sysemble_api::{
    About, AccessChannel, ApiError, AssertKind, AuditStep, CheckDefinition, CheckResult,
    CheckRunStarted, CheckStep, DisplayMode, ErrorCode, EvidenceEnvironment, EvidenceInputs,
    EvidenceManifest, EvidenceOrigin, InputFile, InputSink, MachineDevices, MachineDisplay,
    MachineHelper, MachineRecord, Outcome, Protection, Reason, Sealed, StepKind, TargetBackend,
    TargetCopyResult, TargetDefinition, TargetExecResult, TargetState, TargetStatusResult,
    TargetUiResult, TargetWaitResult, TextSource, Verdict, VerdictSide, EXEC_OUTPUT_MAX_BYTES,
};
use sysemble_env::ResolvedImage;

use super::audit_looks::{DiskFile, Looks};
use super::peers::kept_for_reader;
use super::verdict_inventory::KeptAt;
use super::verdicts::{
    hex, host_system, not_an_input, peer_helper_version, wanted, Definitions, DefinitionsEntry,
    SpokenFor, Wanted, TAKE_TIME_LIMIT,
};
use super::Supervisor;
use crate::artifacts::{self, TakeError};
use crate::audit::Look;
use crate::check::bench::{not_here, Asked, Bench, Lone, Refusal, Stopped};
use crate::check::{exit_code_of, RigExecutor, WallClock};
use crate::evidence::Staging;
use crate::exec::{ExecError, ExecRequest};
use crate::jobs::{HostJobContext, Judged};
use crate::runner::state::{StateMachine, StateSpec};
use crate::target::text::serial_text;
use crate::target::wait::Condition;

/// How the machine record of such a verdict begins its `boot`: by this a
/// verdict on a workspace's state is told from one on an image.
pub(super) const STATE_BOOT: &str = "linux, workspace checkpoint";

/// At most this much of each boot's serial log is kept.
const SERIAL_MAX: usize = 4 * 1024 * 1024;

/// Whether `manifest` is the evidence of a verdict on a workspace's state.
pub(crate) fn is_state_verdict(manifest: &EvidenceManifest) -> bool {
    manifest
        .machine
        .as_ref()
        .is_some_and(|machine| machine.boot.starts_with(STATE_BOOT))
}

fn refusal(message: &str, next: &str, step: Option<usize>) -> ApiError {
    let mut details = serde_json::json!({"backend": "workspace"});
    if let Some(step) = step {
        details["step"] = serde_json::json!(step);
    }
    ApiError::invalid(message)
        .with_next(next)
        .with_details(details)
}

/// What every method but a verdict says to a `backend: workspace` target.
pub(crate) fn only_for_a_verdict() -> ApiError {
    refusal(
        "a `backend: workspace` target is the workspace itself, copied into a sealed machine: only a verdict can use it",
        "try the commands with `sysemble env exec`, then judge: sysemble verify --file <check>",
        None,
    )
}

/// Why a definition that names `target` cannot be judged through `entry`
/// (MC contract items 5 and 6).
pub(super) fn entry_refusal(
    entry: DefinitionsEntry,
    definition: &CheckDefinition,
    target: &TargetDefinition,
) -> Option<ApiError> {
    if !target.is_workspace() {
        return None;
    }
    if entry != DefinitionsEntry::VerifyRun {
        return Some(refusal(
            "a `backend: workspace` target cannot be used in a bisection or together with a baseline",
            "judge it on its own: sysemble verify --file <check>",
            None,
        ));
    }
    if definition.is_v2() {
        return Some(refusal(
            "a `backend: workspace` target is the only one of its check",
            "write the check as `check/v1`",
            None,
        ));
    }
    definition
        .steps
        .iter()
        .enumerate()
        .find_map(|(index, step)| {
            let what = match step {
                CheckStep::Boot(_) => None,
                CheckStep::Assert(assert) => match assert.kind() {
                    Some(AssertKind::Exec | AssertKind::FileSha256) => None,
                    // Looked at from a checker, which only a peer target has.
                    Some(AssertKind::Probe) => Some("`assert probe`"),
                    _ => Some("`assert serial`, `text` or `stage`"),
                },
                CheckStep::Fault(fault) => fault
                    .power_cut
                    .as_ref()
                    .is_none_or(|cut| cut.when_serial.is_some())
                    .then_some("a power cut by `when_serial`"),
                CheckStep::Copy(copy) => copy.from.is_some().then_some("`copy` out of the machine"),
                CheckStep::Wait(wait) => wait
                    .stage
                    .is_none()
                    .then_some("a `wait` for text on the serial console or the screen"),
                CheckStep::Input(_) => Some("`input`"),
                CheckStep::Sbom(_) | CheckStep::Audit(_) => None,
            }?;
            Some(refusal(
                &format!(
                    "steps[{index}]: {what} is not there for a `backend: workspace` target"
                ),
                "it has `boot`, `wait` for a stage, `copy` into the machine, `assert exec`, `assert file_sha256`, `sbom`, `audit` and `fault power_cut` with `after_s`; write what the others would do as a command",
                Some(index + 1),
            ))
        })
}

/// A check of a workspace's state, read once.
pub(super) struct StatePlan {
    pub(super) workspace: String,
    pub(super) check_file: String,
    pub(super) check_text: Vec<u8>,
    pub(super) check_sha256: String,
    pub(super) definition: CheckDefinition,
    target_text: Vec<u8>,
    target: TargetDefinition,
    pub(super) repeat: u32,
    shared_root: PathBuf,
    /// The files it copies into the machine.
    wanted: Vec<Wanted>,
}

/// The disk a verdict is on, with what its machine takes from the workspace
/// it was: a checkpoint of a workspace here, or an imported replay state.
pub(super) struct JudgedDisk {
    pub(super) disk: PathBuf,
    /// Its digest, where one is on record: another disk is not judged for it.
    pub(super) expected_sha256: Option<String>,
    /// What it is, for whoever reads the evidence.
    pub(super) said: String,
    /// The checkpoint's name in this runtime; a replay state has none.
    pub(super) checkpoint: Option<String>,
    /// Its kernel and initial RAM disk start the machine.
    pub(super) image: ResolvedImage,
    /// The image the disk came from, as the evidence names it.
    pub(super) base_image: String,
    pub(super) base_image_sha256: String,
    pub(super) address: Option<String>,
    pub(super) mac: String,
}

/// The one place for a verdict, held by a job until it is over.
pub(super) struct VerdictPlace {
    _held: Box<dyn Send>,
    _slot: crate::runner::ConcurrencySlot,
}

impl StatePlan {
    /// A plan whose definitions come from somewhere else than a shared
    /// directory, and whose inputs the caller takes: a replay's.
    pub(super) fn given(
        workspace: String,
        check_file: String,
        check_text: Vec<u8>,
        definition: CheckDefinition,
        (target_text, target): (Vec<u8>, TargetDefinition),
        repeat: u32,
    ) -> Self {
        StatePlan {
            workspace,
            check_file,
            check_sha256: hex(Sha256::digest(&check_text)),
            check_text,
            definition,
            target_text,
            target,
            repeat,
            shared_root: PathBuf::new(),
            wanted: Vec::new(),
        }
    }
}

impl Supervisor {
    /// The plan of the check `file` of workspace `name`, whose target must
    /// be the workspace. `None` when its target is something else.
    pub(super) fn state_plan(
        &self,
        name: &str,
        file: &str,
        repeat: Option<u32>,
        read: Definitions,
    ) -> Result<Option<StatePlan>, ApiError> {
        let Definitions {
            check_text,
            definition,
            targets,
        } = read;
        let Some((_, (target_text, target))) = targets
            .into_iter()
            .find(|(_, (_, target))| target.is_workspace())
        else {
            return Ok(None);
        };
        self.refuse_other_arch(&target)?;
        let shared_root = self
            .record(name)
            .map(|record| PathBuf::from(record.repo.host))
            .unwrap_or_default();
        // Looked at now, taken by the job: as for any verdict.
        let wanted = wanted(std::iter::empty::<&TargetDefinition>(), &definition);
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
        Ok(Some(StatePlan {
            workspace: name.to_string(),
            check_file: file.to_string(),
            check_sha256: hex(Sha256::digest(&check_text)),
            check_text,
            repeat: repeat.unwrap_or_else(|| definition.repeat()),
            definition,
            target_text,
            target,
            shared_root,
            wanted,
        }))
    }

    /// The files the plan's check copies into the machine, each taken once:
    /// every machine of the job gets these, and the evidence names them.
    pub(super) fn state_inputs(
        &self,
        plan: &StatePlan,
        job: &HostJobContext,
    ) -> Result<Vec<InputFile>, ApiError> {
        let started = Instant::now();
        plan.wanted
            .iter()
            .map(|one| {
                let taken = self
                    .artifacts()
                    .take(&plan.shared_root, &one.path, Some(one.limit), &|| {
                        !job.cancelled() && started.elapsed() < TAKE_TIME_LIMIT
                    })
                    .map_err(|error| match error {
                        TakeError::Stopped if job.cancelled() => cancelled(),
                        TakeError::Stopped => ApiError::new(
                            ErrorCode::SysembleTimeout,
                            "the files to copy in were not all taken in time; there is no evidence",
                        ),
                        other => not_an_input(one, &other),
                    })?;
                let _ = job.progress(&format!("input {}: sha256 {}", one.path, taken.sha256));
                Ok(InputFile {
                    role: one.role,
                    path: one.path.clone(),
                    sha256: taken.sha256,
                    size: taken.size,
                })
            })
            .collect()
    }

    /// What can be told before there is a job, then the job: `work` holds
    /// the one place for a verdict while it runs. A plan that was given has
    /// no shared directory, and whoever gave it has looked at its inputs.
    pub(super) fn start_state_job(
        self: &Arc<Self>,
        kind: &str,
        plan: StatePlan,
        session: &str,
        work: impl FnOnce(&Arc<Self>, &StatePlan, &HostJobContext) -> Result<Judged, ApiError>
            + Send
            + 'static,
    ) -> Result<CheckRunStarted, ApiError> {
        let looks =
            self.looks_ahead(&plan.definition, &BTreeMap::new(), &plan.shared_root, true)?;
        let room = self.peer_verdict_room(plan.target.memory_mb(), false)?;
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
        let held = VerdictPlace {
            _held: Box::new(place.guard()),
            _slot: crate::runner::acquire_slot(self.home(), 1)?,
        };
        let supervisor = Arc::clone(self);
        let workspace = plan.workspace.clone();
        let job = self
            .jobs
            .spawn_host_judged(kind, Some(workspace), session, move |job| {
                let _held = held;
                let _reader = looks.inspect(|looks| kept_for_reader(&looks.room, &job.job));
                let _room = room.of_job(&job.job, &supervisor);
                match work(&supervisor, &plan, &job) {
                    Err(error) if error.code == ErrorCode::SysembleCancelled && job.cancelled() => {
                        Ok(Judged {
                            result: serde_json::Value::Null,
                            exit_code: exit_code_of(sysemble_api::Verdict::Inconclusive),
                            stopped_on_request: true,
                        })
                    }
                    other => other,
                }
            })?;
        place.named(&job);
        Ok(CheckRunStarted { job })
    }

    /// `verify.run` of a check whose target is the workspace: its state now.
    pub(super) fn verify_state(
        self: &Arc<Self>,
        plan: StatePlan,
        session: &str,
    ) -> Result<CheckRunStarted, ApiError> {
        self.start_state_job("verify.run", plan, session, |supervisor, plan, job| {
            // The save point is spoken for before it is made (see
            // `verdict_under_way_of`).
            let _spoken_for = SpokenFor::new(supervisor, &plan.workspace);
            let inputs = supervisor.state_inputs(plan, job)?;
            let checkpoint = supervisor.state_now(plan, job)?;
            let one = Judging {
                name: job.job.clone(),
                repeat: plan.repeat,
                inputs: &inputs,
                definition: &plan.definition,
                note: None,
            };
            let mut result = supervisor.judge_state(plan, &checkpoint, &one, job)?;
            result.check_confirmed =
                Some(supervisor.check_is_confirmed(&plan.workspace, &plan.check_sha256));
            Ok(Judged {
                exit_code: exit_code_of(result.verdict),
                stopped_on_request: job.cancelled() && cut_short(&result),
                result: serde_json::to_value(&result)
                    .map_err(|error| ApiError::internal(error.to_string()))?,
            })
        })
    }

    /// The state of the workspace now, as a checkpoint. Without one there
    /// is nothing to judge.
    pub(super) fn state_now(
        &self,
        plan: &StatePlan,
        job: &HostJobContext,
    ) -> Result<String, ApiError> {
        if job.cancelled() {
            return Err(cancelled());
        }
        let checkpoint = self
            .temporary_checkpoint(&plan.workspace, Some("before a verdict"))
            .map_err(|error| {
                ApiError::new(
                    error.code,
                    format!(
                        "no checkpoint of the workspace could be made, so there is no state to judge: {}",
                        error.message
                    ),
                )
            })?;
        let _ = job.progress(&format!("save point {checkpoint} of the workspace"));
        Ok(checkpoint)
    }

    /// One sealed verdict on `checkpoint` of the plan's workspace, with its
    /// evidence. The caller has said whose verdict is under way.
    pub(super) fn judge_state(
        self: &Arc<Self>,
        plan: &StatePlan,
        checkpoint: &str,
        one: &Judging<'_>,
        job: &HostJobContext,
    ) -> Result<CheckResult, ApiError> {
        if job.cancelled() {
            return Err(cancelled());
        }
        let record = self.record(&plan.workspace).ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("there is no workspace `{}`", plan.workspace),
            )
        })?;
        let disk = self
            .checkpoint_disk_path(&plan.workspace, checkpoint)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("checkpoint `{checkpoint}` does not exist"),
                )
            })?;
        let judged = JudgedDisk {
            disk,
            expected_sha256: None,
            said: format!(
                "workspace `{}` as of checkpoint {checkpoint}",
                plan.workspace
            ),
            checkpoint: Some(checkpoint.to_string()),
            image: self.resolve_image(Some(&record.image.reference))?,
            base_image: record.image.reference.clone(),
            base_image_sha256: record.image.disk_sha256.clone(),
            address: record.address.clone(),
            mac: record.mac.clone(),
        };
        self.judge_disk(plan, &judged, one, job)
    }

    /// The verdict of an earlier comparison on the state that `checkpoint`
    /// holds, where one would come out the same: the disk, the check with
    /// every file it uses and the machine that judges are what they were.
    /// `None` when there is none, or when any of it cannot be told.
    pub(super) fn judged_before(
        &self,
        plan: &StatePlan,
        checkpoint: &str,
        inputs: &[InputFile],
        job: &HostJobContext,
    ) -> Option<VerdictSide> {
        // What a look at the disk says is also up to the reader's image, with
        // the rules in it, and to the declaration: neither is compared below.
        if plan.definition.audits().next().is_some() {
            return None;
        }
        let record = self.record(&plan.workspace)?;
        let disk = self.checkpoint_disk_path(&plan.workspace, checkpoint)?;
        let image = self.resolve_image(Some(&record.image.reference)).ok()?;
        let helper = std::fs::read(&self.config.helper_program).ok()?;
        let machine =
            self.state_machine_record(plan, &image.reference, &hex(Sha256::digest(&helper)));
        let target_sha256 = hex(Sha256::digest(&plan.target_text));
        let runs = self.runs_of(&plan.workspace).ok()?;
        // Of comparisons only: a probe judges the same check with a defect
        // in the machine, and its evidence looks much the same.
        let before = runs
            .runs
            .iter()
            .rev()
            .filter(|run| run.kind == super::compare::COMPARE)
            .filter(|run| run.check_sha256 == plan.check_sha256)
            .filter_map(|run| Some((run, run.compare.as_ref()?)))
            .flat_map(|(run, pair)| [(run, pair.base.as_ref()), (run, pair.head.as_ref())])
            .filter_map(|(run, side)| Some((run, side?)))
            .filter(|(_, side)| side.judged_at.is_none() && side.result != Verdict::Inconclusive);
        let mut digest = None;
        for (run, side) in before {
            let Some(manifest) = self.evidence().manifest_of(&side.evidence) else {
                continue;
            };
            let Some(mut judge) = manifest.machine.clone() else {
                continue;
            };
            let judged_disk = judge.checkpoint_sha256.take();
            let alike = manifest.job == run.job
                && manifest.verdict == side.result
                && judge == machine
                && manifest.inputs.check_sha256 == plan.check_sha256
                && manifest.inputs.target_sha256 == target_sha256
                && manifest.inputs.files == inputs
                && manifest.inputs.runtime_version == env!("CARGO_PKG_VERSION")
                && manifest.inputs.base_image_sha256.as_ref() == Some(&record.image.disk_sha256)
                && manifest.runs.len() == plan.repeat as usize;
            if !alike || judged_disk.is_none() {
                continue;
            }
            // Read through once at most, and only when the rest is alike.
            let now = match &digest {
                Some(now) => now,
                None => {
                    let (now, _) = self
                        .carried
                        .digests
                        .of(&disk, &|| !job.cancelled())
                        .ok()??;
                    digest.insert(now)
                }
            };
            if judged_disk.as_ref() != Some(now) || !self.same_programs_since(&run.at) {
                continue;
            }
            // It still is what was registered.
            let intact = self
                .oplog()
                .and_then(|oplog| self.evidence().verify(oplog, Some(&side.evidence)))
                .is_ok_and(|verified| verified.checked == [side.evidence.clone()]);
            if intact {
                return Some(VerdictSide {
                    checkpoint: Some(checkpoint.to_string()),
                    evidence: side.evidence.clone(),
                    result: side.result,
                    judged_at: Some(manifest.created_at),
                });
            }
        }
        None
    }

    /// Whether the host's programs that make a machine are those of `at`.
    /// The evidence does not name them; on macOS there are none.
    fn same_programs_since(&self, at: &str) -> bool {
        use std::os::unix::fs::MetadataExt;
        let Some(at) = crate::oplog::parse_timestamp(at) else {
            return false;
        };
        crate::doctor::host_programs(&self.config.helper_program).is_some_and(|programs| {
            programs.iter().all(|program| {
                // By when the file was put there: its own time is the
                // packager's.
                std::fs::metadata(program)
                    .is_ok_and(|found| found.ctime() * 1000 + found.ctime_nsec() / 1_000_000 < at)
            })
        })
    }

    /// One sealed verdict on a copy of `judged`, with its evidence.
    pub(super) fn judge_disk(
        self: &Arc<Self>,
        plan: &StatePlan,
        judged: &JudgedDisk,
        one: &Judging<'_>,
        job: &HostJobContext,
    ) -> Result<CheckResult, ApiError> {
        let repeat = one.repeat;
        let say = |line: &str| {
            let _ = job.progress(line);
        };
        if job.cancelled() {
            return Err(cancelled());
        }
        let looks = self.looks_on(one.definition, one.inputs, job)?;
        let helper_sha256 = std::fs::read(&self.config.helper_program)
            .map(|bytes| hex(Sha256::digest(&bytes)))
            .unwrap_or_else(|_| "unknown".to_string());
        let staging = self.evidence().staging(&one.name).map_err(|error| {
            ApiError::internal(format!("the evidence could not be begun: {error}"))
        })?;
        say(&format!("judging {}", judged.said));

        // ---- From here on there will be evidence.

        let wanted = || !job.cancelled();
        let (result, kept, digest) = std::thread::scope(|scope| {
            // Beside the machine, which takes its time to start: a large
            // disk takes a while to read through.
            let digest = std::thread::Builder::new()
                .name("disk-digest".to_string())
                .spawn_scoped(scope, || {
                    self.carried.digests.of(&judged.disk, &|| !job.cancelled())
                });
            let bench = StateBench {
                supervisor: self,
                make: Box::new(|| {
                    StateMachine::new(
                        self,
                        StateSpec {
                            disk: judged.disk.clone(),
                            image: judged.image.clone(),
                            cpus: plan.target.cpus(),
                            memory_mb: plan.target.memory_mb(),
                            address: judged.address.clone(),
                            mac: judged.mac.clone(),
                            boot_timeout: Duration::from_secs(plan.target.boot_timeout_s()),
                        },
                    )
                }),
                staging: &staging,
                repeated: repeat > 1,
                inputs: one.inputs,
                looks: looks.as_ref(),
                disk: &judged.disk,
                wanted: &wanted,
                state: RefCell::default(),
            };
            let clock = WallClock::new();
            let result = {
                let rig = Lone(&bench);
                RigExecutor {
                    rig: &rig,
                    clock: &clock,
                    cancelled: &|| job.cancelled(),
                    progress: &say,
                }
                .run_all(one.definition, repeat, Protection::Sealed)
            };
            let mut kept = bench.state.take();
            // The machine is done with, and its disk with it.
            drop(kept.machine.take());
            let digest = match digest {
                Err(error) => Err(ApiError::internal(format!(
                    "the digest of the disk that is judged cannot be worked out: {error}"
                ))),
                Ok(digest) => {
                    if !digest.is_finished() {
                        say("the check is through; working out the digest of the disk it was on");
                    }
                    digest
                        .join()
                        .unwrap_or_else(|_| Err(ApiError::internal("the digest was given up")))
                }
            };
            (result, kept, digest)
        });
        let mut result = result;
        let checkpoint_sha256 = match digest? {
            None => None,
            Some((sha256, seen)) => {
                if !seen.is_still(&judged.disk) {
                    return Err(super::state_digest::changed());
                }
                if let Some(expected) = judged
                    .expected_sha256
                    .as_ref()
                    .filter(|expected| **expected != sha256)
                {
                    return Err(ApiError::new(
                        ErrorCode::SysembleIntegrity,
                        format!(
                            "the disk of {} has the digest {sha256}, not the {expected} on record for it; there is no evidence",
                            judged.said
                        ),
                    ));
                }
                Some(sha256)
            }
        };

        let mut limitations = vec![format!(
            "the machine judged is {}; it answers with the programs on its own disk",
            judged.said
        )];
        if checkpoint_sha256.is_none() {
            limitations.push(
                "cancelled before the digest of the disk that was judged was worked out"
                    .to_string(),
            );
        }
        limitations.extend(one.note.clone());
        limitations.extend(result.limitations.iter().cloned());
        limitations.extend(kept.limitations);
        result.limitations = limitations.clone();

        let redacted =
            serde_yaml::to_string(&plan.target.redacted()).map_err(std::io::Error::other);
        staging
            .write("check.yaml", &plan.check_text)
            .and_then(|()| staging.write("target.yaml", redacted?.as_bytes()))
            .map_err(|error| {
                ApiError::internal(format!(
                    "the evidence could not be written, so none was registered: {error}"
                ))
            })?;
        let inputs = EvidenceInputs {
            files: one.inputs.to_vec(),
            check_sha256: plan.check_sha256.clone(),
            check_file: Some(plan.check_file.clone()),
            target_sha256: hex(Sha256::digest(&plan.target_text)),
            base_image: Some(judged.base_image.clone()),
            base_image_sha256: Some(judged.base_image_sha256.clone()),
            runtime_version: env!("CARGO_PKG_VERSION").to_string(),
            emulator: None,
        };
        let mut machine = self.state_machine_record(plan, &judged.image.reference, &helper_sha256);
        machine.checkpoint_sha256 = checkpoint_sha256;
        let origin = EvidenceOrigin {
            workspace: plan.workspace.clone(),
            checkpoint: judged.checkpoint.clone(),
            stage: None,
        };
        let seal = staging.seal(self.evidence(), self.oplog()?, |id, previous| {
            EvidenceManifest {
                id,
                created_at: super::now_timestamp(),
                job: job.job.clone(),
                workspace: plan.workspace.clone(),
                inputs,
                environment: EvidenceEnvironment::Virtualized,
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
                baseline: None,
                machine: Some(machine),
            }
        })?;
        say(&format!("evidence {} registered", seal.id));
        result.evidence = Some(seal.id);
        Ok(result)
    }

    fn state_machine_record(
        &self,
        plan: &StatePlan,
        image: &str,
        helper_sha256: &str,
    ) -> MachineRecord {
        let (default, origin) = super::helper::default_helper_program_with_origin(None);
        MachineRecord {
            helper: MachineHelper {
                version: peer_helper_version(
                    &self.config.helper_program,
                    self.config.helper_from_development_override,
                    &default,
                    origin,
                ),
                sha256: helper_sha256.to_string(),
            },
            host: host_system(),
            arch: self.arch_beside(&plan.target),
            cpus: plan.target.cpus(),
            memory_mb: plan.target.memory_mb(),
            display: MachineDisplay::default(),
            devices: MachineDevices {
                disk: super::beside::DISK.to_string(),
                keyboard: "none".to_string(),
                pointer: "none".to_string(),
                serial: "virtio-console".to_string(),
                network: Some(
                    "virtio, its other end held by the runtime: SSH in, nothing out".to_string(),
                ),
            },
            boot: format!("{STATE_BOOT}; kernel and initrd of {image}"),
            recognizer: "none".to_string(),
            checkpoint_sha256: None,
        }
    }
}

pub(super) fn cancelled() -> ApiError {
    ApiError::new(
        ErrorCode::SysembleCancelled,
        "cancelled before the machine was made; there is no evidence",
    )
}

/// Whether a cancellation left something of `result` undone.
pub(super) fn cut_short(result: &CheckResult) -> bool {
    result.runs.iter().any(|run| {
        run.steps.is_empty()
            || run
                .steps
                .iter()
                .any(|step| step.reason == Some(Reason::Cancelled))
    })
}

/// One verdict of a plan: under which name, with what.
pub(super) struct Judging<'a> {
    /// The name of its evidence while it is written.
    pub(super) name: String,
    pub(super) repeat: u32,
    pub(super) inputs: &'a [InputFile],
    /// The steps to execute: the plan's, or those with a defect among them.
    pub(super) definition: &'a CheckDefinition,
    /// Something the evidence is to say about it.
    pub(super) note: Option<String>,
}

/// `text` as one word of a shell command.
pub(super) fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Copy `from` into `directory` as a new file with a name that cannot be
/// guessed; the name. The directory is the machine's to write in as well,
/// so nothing that is there already is opened.
fn place_beside(from: &std::path::Path, directory: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let mut random = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
    let name = format!("in-{}", hex(random));
    let mut target = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(directory.join(&name))?;
    std::io::copy(&mut std::fs::File::open(from)?, &mut target)?;
    Ok(name)
}

/// A file that is removed when this is dropped.
struct Gone(PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// ---------------------------------------------------------------------------
// The bench
// ---------------------------------------------------------------------------

#[derive(Default)]
struct BenchState {
    machine: Option<StateMachine>,
    run: u32,
    index: u32,
    started_at: String,
    stopped_at: Option<String>,
    limitations: Vec<String>,
    waited: bool,
}

/// The machine of a checkpoint as a bench: what [`entry_refusal`] lets
/// through is what it can do.
struct StateBench<'a> {
    supervisor: &'a Arc<Supervisor>,
    make: Box<dyn Fn() -> Result<StateMachine, ApiError> + 'a>,
    staging: &'a Staging,
    repeated: bool,
    /// What was taken for `copy`, by the path the check names.
    inputs: &'a [InputFile],
    /// For a check that wants the disk itself looked at: this one, which no
    /// machine has written to.
    looks: Option<&'a Looks<'a>>,
    disk: &'a std::path::Path,
    wanted: &'a dyn Fn() -> bool,
    state: RefCell<BenchState>,
}

/// What one command printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ran {
    exit_code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdout_dropped: u64,
    stderr_dropped: u64,
    duration_ms: u64,
}

/// Runs `$1` with the shell `$2` (the login shell when it is empty) and
/// prints a line with its exit code and how much it printed on each stream,
/// then the beginnings of the two. What is printed is kept in memory where
/// there is such a place: a check may be about a disk that is full.
const FRAMED: &str = r#"d=$(mktemp -d "${TMPDIR:-/dev/shm}/sysemble-check.XXXXXX" 2>/dev/null) || d=$(mktemp -d /tmp/sysemble-check.XXXXXX) || exit 97
s=$2; [ -n "$s" ] || s=${SHELL:-/bin/sh}
"$s" -c "$1" >"$d/o" 2>"$d/e" </dev/null; c=$?
o=$(wc -c <"$d/o"); e=$(wc -c <"$d/e")
printf 'sysemble-ran %d %d %d\n' "$c" "$o" "$e"
head -c 65536 "$d/o"; head -c 65536 "$d/e"
rm -rf "$d""#;

/// Read back what [`FRAMED`] printed.
fn unframed(printed: &[u8], duration_ms: u64) -> Option<Ran> {
    let end = printed.iter().position(|byte| *byte == b'\n')?;
    let line = std::str::from_utf8(&printed[..end]).ok()?;
    let mut numbers = line.strip_prefix("sysemble-ran ")?.split(' ');
    let exit_code: i32 = numbers.next()?.parse().ok()?;
    let sizes: [u64; 2] = [numbers.next()?.parse().ok()?, numbers.next()?.parse().ok()?];
    let limit = EXEC_OUTPUT_MAX_BYTES as u64;
    let body = &printed[end + 1..];
    let first = usize::try_from(sizes[0].min(limit)).ok()?;
    let second = usize::try_from(sizes[1].min(limit)).ok()?;
    (body.len() == first + second).then(|| Ran {
        exit_code,
        stdout: body[..first].to_vec(),
        stderr: body[first..].to_vec(),
        stdout_dropped: sizes[0].saturating_sub(limit),
        stderr_dropped: sizes[1].saturating_sub(limit),
        duration_ms,
    })
}

impl StateBench<'_> {
    fn under(&self, top: &str, run: u32) -> String {
        if self.repeated {
            format!("{top}/run-{run}")
        } else {
            top.to_string()
        }
    }

    fn limitation(&self, text: String) {
        self.state.borrow_mut().limitations.push(text);
    }

    /// Run `command` in the machine: as root with `/bin/sh`, or as the
    /// workspace's user with the login shell.
    fn run(&self, command: &str, root: bool, timeout: Duration) -> Result<Ran, ApiError> {
        let access = {
            let mut state = self.state.borrow_mut();
            match state.machine.as_mut().map(|one| (one.is_running(), one)) {
                Some((true, machine)) => machine.access().clone(),
                _ => {
                    return Err(ApiError::new(
                        ErrorCode::SysembleTargetExited,
                        "the machine is not running",
                    ))
                }
            }
        };
        let mut argv: Vec<String> = Vec::new();
        if root {
            argv.extend(["sudo", "-n"].map(str::to_string));
        }
        argv.extend(["sh", "-c", FRAMED, "sh", command].map(str::to_string));
        argv.push(if root { "/bin/sh" } else { "" }.to_string());
        let started = Instant::now();
        let output = self
            .supervisor
            .executor()
            .capture(
                &access,
                &ExecRequest {
                    argv,
                    env: Default::default(),
                    timeout: Some(timeout),
                },
            )
            .map_err(|error| match error {
                ExecError::Timeout => ApiError::new(
                    ErrorCode::SysembleTimeout,
                    format!("the command did not end within {} s", timeout.as_secs()),
                ),
                other => ApiError::new(ErrorCode::SysembleGuestUnreachable, other.to_string()),
            })?;
        unframed(&output.stdout, started.elapsed().as_millis() as u64).ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                format!(
                    "the command could not be run in the machine (ssh exited {})",
                    output.exit_code
                ),
            )
        })
    }

    /// Keep what a command printed below `dir` of the evidence.
    fn keep(&self, dir: &str, ran: &Ran) {
        let mut written = self
            .staging
            .write(&format!("{dir}/stdout"), &ran.stdout)
            .and_then(|()| self.staging.write(&format!("{dir}/stderr"), &ran.stderr));
        if ran.stdout_dropped > 0 || ran.stderr_dropped > 0 {
            written = written.and_then(|()| {
                self.staging.write(
                    &format!("{dir}/truncated"),
                    format!(
                        "stdout {}\nstderr {}\n",
                        ran.stdout_dropped, ran.stderr_dropped
                    )
                    .as_bytes(),
                )
            });
        }
        if let Err(error) = written {
            self.limitation(format!("{dir}: the output could not be kept: {error}"));
        }
    }

    /// Keep the serial log of the boot that is over, or about to be.
    fn keep_serial(&self) {
        let (log, run, boot): (PathBuf, u32, u32) = {
            let state = self.state.borrow();
            let Some(machine) = state.machine.as_ref().filter(|machine| machine.boots > 0) else {
                return;
            };
            (machine.serial_log(), state.run, machine.boots)
        };
        // No log is what a machine that printed nothing leaves.
        let Ok(bytes) = std::fs::read(&log) else {
            return;
        };
        let from = bytes.len().saturating_sub(SERIAL_MAX);
        if from > 0 {
            self.limitation(format!(
                "run {run} boot {boot}: the first {from} bytes of the serial log were left out"
            ));
        }
        let place = format!("{}/boot-{boot}", self.under("serial", run));
        let written = self
            .staging
            .write(&format!("{place}.raw"), &bytes[from..])
            .and_then(|()| {
                self.staging.write(
                    &format!("{place}.log"),
                    serial_text(&bytes[from..]).as_bytes(),
                )
            });
        if let Err(error) = written {
            self.limitation(format!(
                "run {run} boot {boot}: the serial log could not be kept: {error}"
            ));
        }
    }

    fn start(&self) -> Result<(), ApiError> {
        let mut state = self.state.borrow_mut();
        let machine = state
            .machine
            .as_mut()
            .ok_or_else(|| ApiError::internal("there is no machine to start"))?;
        machine.start(self.wanted)?;
        state.started_at = super::now_timestamp();
        state.stopped_at = None;
        Ok(())
    }
}

impl Bench for StateBench<'_> {
    fn status(&self) -> Result<Option<TargetStatusResult>, ApiError> {
        let mut state = self.state.borrow_mut();
        let Some(running) = state.machine.as_mut().map(StateMachine::is_running) else {
            return Ok(None);
        };
        if !running && state.stopped_at.is_none() {
            state.stopped_at = Some(super::now_timestamp());
        }
        Ok(Some(TargetStatusResult {
            state: if running {
                TargetState::Running
            } else {
                TargetState::Stopped
            },
            exit_code: None,
            stopped_at: state.stopped_at.clone(),
            started_at: state.started_at.clone(),
            stages: Vec::new(),
            display_mode: DisplayMode::None,
            last_frame_at: None,
            access: Some(AccessChannel::Ssh),
            checkpoints: Vec::new(),
            paused_reason: None,
            interfaces: Vec::new(),
            disk_errors: Vec::new(),
            balloon: None,
            clock_offset_ms: None,
            backend: TargetBackend::Workspace,
            peer: None,
            window: None,
            warnings: Vec::new(),
            forwards: Vec::new(),
            suspend: None,
        }))
    }

    fn remove(&self) -> Result<(), ApiError> {
        // Dropped outside the borrow: ending a machine takes a moment.
        let machine = self.state.borrow_mut().machine.take();
        drop(machine);
        Ok(())
    }

    fn start_new(&self) -> Result<(), ApiError> {
        let machine = (self.make)()?;
        self.state.borrow_mut().machine = Some(machine);
        self.start()
    }

    fn start_again(&self) -> Result<(), ApiError> {
        self.start()
    }

    fn cut_power(&self) -> Result<(), ApiError> {
        if let Some(machine) = self.state.borrow_mut().machine.as_mut() {
            machine.cut();
        }
        self.keep_serial();
        Ok(())
    }

    fn wait(
        &self,
        condition: &Condition,
        _limit: Option<Duration>,
        _wanted: &dyn Fn() -> bool,
    ) -> Result<TargetWaitResult, Stopped> {
        let Condition::Stage(stage) = condition else {
            return Err(Stopped::Failed(not_here("wait for text")));
        };
        let mut state = self.state.borrow_mut();
        if !state.machine.as_mut().is_some_and(StateMachine::is_running) {
            return Err(Stopped::Failed(ApiError::new(
                ErrorCode::SysembleTargetExited,
                "the machine is not running",
            )));
        }
        // `boot` is over only when the runtime has logged in: every stage
        // is behind the machine by then.
        if !std::mem::replace(&mut state.waited, true) {
            state.limitations.push(
                "a wait for a stage was satisfied by the runtime's own login, not by text on the console"
                    .to_string(),
            );
        }
        Ok(TargetWaitResult {
            source: TextSource::Serial,
            line: None,
            frame_digest: None,
            stage: Some(*stage),
            waited_ms: 0,
        })
    }

    fn serial_has(&self, _text: &str) -> Result<Option<String>, ApiError> {
        Err(not_here("search the serial log"))
    }

    fn screen(&self) -> Result<TargetUiResult, ApiError> {
        Err(not_here("look at a screen"))
    }

    fn input(
        &self,
        _text: Option<&str>,
        _keys: &[String],
        _to: InputSink,
        _wanted: &dyn Fn() -> bool,
    ) -> Result<(), Stopped> {
        Err(Stopped::Failed(not_here("type")))
    }

    fn exec(&self, command: &str, timeout: Duration) -> Result<TargetExecResult, Refusal> {
        let ran = self.run(command, false, timeout)?;
        let place = {
            let state = self.state.borrow();
            format!("{}/{}", self.under("steps", state.run), state.index)
        };
        self.keep(&place, &ran);
        Ok(TargetExecResult {
            exit_code: ran.exit_code,
            stdout: String::from_utf8_lossy(&ran.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&ran.stderr).into_owned(),
            stdout_dropped_bytes: ran.stdout_dropped,
            stderr_dropped_bytes: ran.stderr_dropped,
            duration_ms: ran.duration_ms,
            channel: AccessChannel::Ssh,
        })
    }

    /// Through the machine's control directory: the runtime makes a file
    /// there under a name nothing in the machine can know beforehand, and a
    /// command inside puts it in its place.
    fn put(&self, src: &str, to: &str, timeout: Duration) -> Result<TargetCopyResult, Refusal> {
        let input = self
            .inputs
            .iter()
            .find(|input| input.path == src)
            .ok_or_else(|| ApiError::internal(format!("`{src}` was not taken")))?;
        let control = match self.state.borrow().machine.as_ref() {
            Some(machine) => machine.access().control_dir.clone(),
            None => return Err(Refusal::from(not_here("copy into no machine"))),
        };
        let name = place_beside(
            &self.supervisor.artifacts().path_of(&input.sha256),
            &control,
        )
        .map_err(|error| {
            ApiError::internal(format!(
                "`{src}` could not be handed to the machine: {error}"
            ))
        })?;
        let _gone = Gone(control.join(&name));
        let ran = self.run(
            &format!(
                "cat < /run/sysemble/{name} > {to} && [ \"$(wc -c < {to})\" -eq {} ]",
                input.size,
                to = quote(to)
            ),
            false,
            timeout,
        )?;
        if ran.exit_code != 0 {
            let said = String::from_utf8_lossy(&ran.stderr);
            return Err(Refusal {
                error: ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!(
                        "`{to}` cannot be written in the machine: {}",
                        said.lines().last().unwrap_or("no message")
                    ),
                ),
                about: About::TargetFile,
            });
        }
        Ok(TargetCopyResult {
            bytes: input.size,
            sha256: input.sha256.clone(),
        })
    }

    fn get(
        &self,
        _from: &str,
        _dst: &str,
        _timeout: Duration,
    ) -> Result<TargetCopyResult, Refusal> {
        Err(Refusal::from(not_here("copy a file out")))
    }

    fn sha256(&self, path: &str, timeout: Duration) -> Result<String, Refusal> {
        let ran = self.run(&format!("sha256sum < {}", quote(path)), true, timeout)?;
        let digest: String = String::from_utf8_lossy(&ran.stdout)
            .chars()
            .take(64)
            .collect();
        if ran.exit_code == 0 && digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Ok(digest);
        }
        Err(Refusal {
            error: ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("`{path}` cannot be read in the machine"),
            ),
            about: About::TargetFile,
        })
    }

    fn serial_offset(&self) -> Option<u64> {
        None
    }

    fn step_began(&self, run: u32, index: u32, _kind: StepKind) {
        let mut state = self.state.borrow_mut();
        state.run = run;
        state.index = index;
    }

    fn step_ended(&self, _run: u32, _index: u32, _outcome: Outcome) -> Vec<u32> {
        Vec::new()
    }

    fn run_ended(&self, _run: u32) {
        // A boot whose power was cut has been kept already.
        let running = self
            .state
            .borrow_mut()
            .machine
            .as_mut()
            .is_some_and(StateMachine::is_running);
        if running {
            self.keep_serial();
        }
    }

    /// As the workspace's user, like every command of the check.
    fn ask(&self, command: &str, timeout: Duration) -> Result<Asked, Refusal> {
        let ran = self.run(command, false, timeout)?;
        Ok(Asked {
            exit_code: ran.exit_code,
            stdout: ran.stdout,
            stdout_dropped: ran.stdout_dropped,
        })
    }

    fn keep_inventory(
        &self,
        document: &[u8],
        raw: &[(String, Vec<u8>)],
    ) -> std::io::Result<Option<String>> {
        let state = self.state.borrow();
        KeptAt {
            staging: self.staging,
            run: self.repeated.then_some(state.run),
            index: state.index,
            target: None,
        }
        .keep(document, raw)
        .map(Some)
    }

    fn look_at_disk(&self, step: &AuditStep, wanted: &dyn Fn() -> bool) -> Result<Look, ApiError> {
        match self.looks {
            Some(looks) => looks.for_step(step, &DiskFile::open(self.disk)?, wanted),
            None => Err(not_here("have a disk looked at")),
        }
    }

    fn keep_look(&self, look: &Look, report: Option<&[u8]>) -> std::io::Result<Option<String>> {
        let state = self.state.borrow();
        KeptAt {
            staging: self.staging,
            run: self.repeated.then_some(state.run),
            index: state.index,
            target: None,
        }
        .keep_look(look, report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn framed(command: &str) -> Ran {
        let output = std::process::Command::new("sh")
            .args(["-c", FRAMED, "sh", command, "/bin/sh"])
            .output()
            .unwrap();
        unframed(&output.stdout, 7).unwrap_or_else(|| panic!("{output:?}"))
    }

    fn said(exit_code: i32, stdout: &[u8], stderr: &[u8]) -> Ran {
        Ran {
            exit_code,
            stdout: stdout.to_vec(),
            stderr: stderr.to_vec(),
            stdout_dropped: 0,
            stderr_dropped: 0,
            duration_ms: 7,
        }
    }

    #[test]
    fn a_commands_two_streams_and_exit_code_come_back_apart() {
        assert_eq!(
            framed("printf 'a\\nb'; printf 'err\\n' >&2; exit 3"),
            said(3, b"a\nb", b"err\n")
        );
        assert_eq!(framed("true"), said(0, b"", b""));
        let long = framed("head -c 70000 /dev/zero");
        assert_eq!((long.exit_code, long.stdout.len()), (0, 65536));
        assert_eq!(long.stdout_dropped, 70000 - 65536);
        // What the command prints cannot pass for the first line.
        assert_eq!(
            framed("echo 'sysemble-ran 0 0 0'; exit 5"),
            said(5, b"sysemble-ran 0 0 0\n", b"")
        );
    }

    #[test]
    fn anything_else_is_not_an_answer() {
        for printed in [
            &b""[..],
            b"sysemble-ran 0 0 0",
            b"sysemble-ran 0 4 0\nab",
            b"sysemble-ran x 0 0\n",
            b"hello\n",
        ] {
            assert!(unframed(printed, 0).is_none());
        }
    }
}
