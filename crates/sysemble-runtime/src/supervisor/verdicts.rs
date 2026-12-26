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
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use sysemble_api::{
    definitions_of_cell, matrix_verdict, About, ApiError, Arch, AuditStep, CheckDefinition,
    CheckResult, CheckRunStarted, EmulatorInfo, ErrorCode, EvidenceEnvironment, EvidenceInputs,
    EvidenceManifest, EvidenceOrigin, InputFile, InputRole, MachineDevices, MachineDisplay,
    MachineHelper, MachineHost, MachineRecord, MatrixCellResult, Outcome, PeerNetworkMode,
    Protection, Reason, Sealed, TargetDefinition, Verdict, VerifyRunParams, COPY_MAX_BYTES,
};

use super::audit_looks::{AtInput, Looks};
use super::beside;
use super::checks::parse_check;
use super::peers::{
    check_v2_peer_refusal, checker_label, kept_for_reader, kept_for_verdict, peer_step_refusal,
    verdict_label, PeerGate,
};
use super::probe_gate::no_checker_for_a_probe;
use super::targets::{about_of, peer_network_port};
use super::verdict_checker::{VerdictChecker, INTERNAL_LINK, WITH_A_CHECKER};
use super::verdict_inventory::{transcript_name, KeptAt};
use super::Supervisor;
use crate::artifacts::{self, TakeError};
use crate::audit::{declaration, Look};
use crate::check::bench::{not_here, Bench, Lone, Rig};
use crate::check::site::{Site, SiteBench};
use crate::check::{exit_code_of, RigExecutor, WallClock};
use crate::evidence::Staging;
use crate::jobs::{HostJobContext, Judged};
use crate::runner::{Runner, RunnerConfig, RunnerSpec};
use crate::target::change::{ClockChange, Probe};
use crate::target::driver::{ExecReport, Moved, ProbedKind, StopReason, TargetDriver};
use crate::target::launch::in_workspace;
use crate::target::outside::ports_named;
use crate::target::peer::checker::{self, Checker, NotReady, ThroughChecker};
use crate::target::peer::{clone, PeerDriver, PeerMachines};
use crate::target::reach::{self, Reach, Reaching};
use crate::target::recognize::Recognizer;
use crate::target::roster::{NetworkBook, NetworkEntry};
use crate::target::screen::LastReading;
use crate::target::service::Target;
use crate::target::service::{Placement, SlotChoice};
use crate::target::store::MadeBy;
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
pub(super) struct Wanted {
    pub(super) role: InputRole,
    pub(super) path: String,
    pub(super) limit: u64,
}

fn role_name(role: InputRole) -> &'static str {
    match role {
        InputRole::Image => "the image",
        InputRole::Disk => "a disk",
        InputRole::Key => "the private key",
        InputRole::CopySrc => "a file to copy in",
        InputRole::System => "the declaration of a system",
    }
}

/// Every file the definitions name, once each, in a fixed order: for each
/// target (by name) its image, disks and key; then the declarations and the
/// files to copy in; then the images a matrix names (contract N9, N10). For
/// `check/v1` that is M2's order.
pub(super) fn wanted<'t>(
    targets: impl IntoIterator<Item = &'t TargetDefinition>,
    check: &CheckDefinition,
) -> Vec<Wanted> {
    let mut all = Vec::new();
    for target in targets {
        all.push(Wanted {
            role: InputRole::Image,
            path: target.image.clone(),
            limit: IMAGE_MAX_BYTES,
        });
        for disk in target.disks.iter().filter_map(|disk| disk.image.as_deref()) {
            all.push(Wanted {
                role: InputRole::Disk,
                path: disk.to_string(),
                limit: IMAGE_MAX_BYTES,
            });
        }
        // A verdict that does not go into a peer target needs no key (MP2
        // contract item 11).
        if !target.is_peer() || checker::logs_in(check) {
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
        }
    }
    for system in check
        .audits()
        .filter_map(|(_, audit)| audit.system.as_ref())
    {
        all.push(Wanted {
            role: InputRole::System,
            path: system.clone(),
            limit: declaration::MAX_BYTES,
        });
    }
    for source in check.referenced_files() {
        all.push(Wanted {
            role: InputRole::CopySrc,
            path: source.to_string(),
            limit: COPY_MAX_BYTES,
        });
    }
    for image in check.matrix_images() {
        all.push(Wanted {
            role: InputRole::Image,
            path: image.to_string(),
            limit: IMAGE_MAX_BYTES,
        });
    }
    // A file named twice is one input, under the role named first.
    let mut seen = BTreeSet::new();
    all.retain(|one| seen.insert(one.path.clone()));
    all
}

/// Why a file cannot be an input, as the method's or the job's error.
pub(super) fn not_an_input(one: &Wanted, error: &TakeError) -> ApiError {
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

pub(super) fn hex(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What the method worked out and the job needs.
#[derive(Clone)]
pub(super) struct Plan {
    pub(super) workspace: String,
    /// Whether the workspace was running when the verdict was asked for.
    pub(super) running: bool,
    pub(super) shared_root: PathBuf,
    /// Where the inputs are read, below the shared root: empty for
    /// `verify.run`, one step's source directory in a bisection (contract
    /// N9, "input root"; design 0015 §5.1). Each input is read at
    /// `<shared root>/<below>/<path>`, every level opened without following
    /// a link, and recorded under `<path>`.
    pub(super) below: String,
    pub(super) check_text: Vec<u8>,
    /// The check definition's file as the call named it (`file`); `None`
    /// for a baseline check (design 0019 §2).
    pub(super) check_file: Option<String>,
    pub(super) definition: CheckDefinition,
    /// Each target's definition, as written and as read. `check/v1` has
    /// one, `main`.
    pub(super) targets: BTreeMap<String, (Vec<u8>, TargetDefinition)>,
    pub(super) wanted: Vec<Wanted>,
    pub(super) repeat: u32,
    /// A baseline check's: the inputs the agent's verdict already took
    /// (reused by path and role instead of taken again), where it came
    /// from (no save point of its own), and its label (design 0019 §3).
    pub(super) after: Option<AfterVerdict>,
}

/// The checks of a baseline, each made into a plan, or why it cannot be.
pub(super) struct BaselinePlans {
    name: String,
    checks: Vec<(String, Result<Plan, Reason>)>,
}

/// What a verdict took and where it came from, for the baseline checks
/// after it.
pub(super) struct Shared {
    pub(super) inputs: Vec<InputFile>,
    pub(super) origin: EvidenceOrigin,
}

/// What a baseline check shares with the verdict it follows.
#[derive(Clone)]
pub(super) struct AfterVerdict {
    pub(super) taken: Vec<InputFile>,
    pub(super) origin: EvidenceOrigin,
    /// `None` for a replay, which is no baseline check.
    pub(super) label: Option<sysemble_api::BaselineLabel>,
}

impl Plan {
    /// Where `path` of a definition is read, relative to the shared root.
    pub(super) fn source(&self, path: &str) -> String {
        if self.below.is_empty() {
            path.to_string()
        } else {
            format!("{}/{path}", self.below)
        }
    }
}

/// What a verdict is called by, and what it says it is part of.
pub(super) struct Tag {
    /// The name of its layout and of its evidence while it is written: the
    /// job, or `<job>-<step>` for a step of a bisection. A matrix adds
    /// `-<cell>`.
    pub(super) name: String,
    /// The bisection step it is (contract N11).
    pub(super) bisect: Option<sysemble_api::BisectLabel>,
}

/// The definitions a verdict reads from the shared root, read and checked
/// as `verify.run` does (M2 L8 step 2): the check definition, then every
/// target definition it names.
pub(super) struct Definitions {
    pub(super) check_text: Vec<u8>,
    pub(super) definition: CheckDefinition,
    pub(super) targets: BTreeMap<String, (Vec<u8>, TargetDefinition)>,
}

/// Which entry is reading a definition: the peer gate differs by entry
/// (MP2 contract item 1).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DefinitionsEntry {
    VerifyRun,
    VerifyRunWithBaseline,
    BisectRun,
}

impl Supervisor {
    /// The check definition `file` and the target definitions it names, read
    /// from the shared root at `host` and checked, as `verify.run` reads
    /// them (M2 L8 step 2). The answers are `verify.run`'s.
    pub(super) fn read_definitions(
        &self,
        host: &str,
        file: &str,
        entry: DefinitionsEntry,
    ) -> Result<Definitions, ApiError> {
        let check_text = self.read_definition(host, file)?;
        let definition = parse_check(&check_text)?;
        if !definition.is_v2() && definition.v1_target().is_none() {
            return Err(ApiError::invalid("target: missing"));
        }
        let mut targets: BTreeMap<String, (Vec<u8>, TargetDefinition)> = BTreeMap::new();
        for (target, path) in definition.target_paths() {
            let field = if definition.is_v2() {
                format!("targets.{target}")
            } else {
                "target".to_string()
            };
            if !sysemble_api::is_work_relative_path(&path) {
                return Err(ApiError::invalid(format!(
                    "{field}: `{path}` must be a path under /work (not absolute, no `..`)"
                )));
            }
            let text = self.read_definition(host, &path)?;
            let parsed = self.definition_for_here(&text).map_err(|error| {
                if definition.is_v2() {
                    ApiError::new(error.code, format!("{field}: {}", error.message))
                } else {
                    error
                }
            })?;
            if let Some(error) = super::states::entry_refusal(entry, &definition, &parsed) {
                return Err(error);
            }
            // A bisection or a verdict with a baseline keeps the first
            // package's refusal for a peer target (MP2 contract item 1);
            // a plain `verify.run` goes on to the MP2 refusal table below.
            if parsed.is_peer()
                && matches!(
                    entry,
                    DefinitionsEntry::VerifyRunWithBaseline | DefinitionsEntry::BisectRun
                )
            {
                return Err(crate::target::peer::verdict_refusal());
            }
            targets.insert(target, (text, parsed));
        }
        let parsed: BTreeMap<String, TargetDefinition> = targets
            .iter()
            .map(|(name, (_, target))| (name.clone(), target.clone()))
            .collect();
        let problems = match parsed.values().next() {
            Some(only) if !definition.is_v2() => definition.problems(only),
            _ => definition.problems_with(&parsed),
        };
        if !problems.is_empty() {
            return Err(ApiError::invalid(format!(
                "the check definition `{file}` cannot be run: {}",
                problems.join("; ")
            )));
        }
        if let Some(error) = no_checker_for_a_probe(PeerGate::VerifyRun, &definition, &parsed) {
            return Err(error);
        }
        if entry == DefinitionsEntry::VerifyRun {
            if definition.is_v2() {
                if targets.values().any(|(_, target)| target.is_peer()) {
                    return Err(check_v2_peer_refusal(PeerGate::VerifyRun));
                }
            } else if let Some((_, target)) = targets.values().find(|(_, target)| target.is_peer())
            {
                if let Some(error) = peer_step_refusal(
                    PeerGate::VerifyRun,
                    &definition,
                    target,
                    self.reads_screens(),
                ) {
                    return Err(error);
                }
            }
        }
        Ok(Definitions {
            check_text,
            definition,
            targets,
        })
    }

    /// `verify.run`. Everything that keeps a verdict from starting and can
    /// be told at once is answered here, in the contract's order (L8); the
    /// rest is the job's.
    pub fn verify_run(
        self: &Arc<Self>,
        params: &VerifyRunParams,
        session: &str,
    ) -> Result<CheckRunStarted, ApiError> {
        self.start_verdict(KIND, params, session, |supervisor, plan, after, job| {
            supervisor.run_verdict(plan, after, job)
        })
    }

    /// What `verify.run` answers at once and takes, then a job called
    /// `kind` that does `work` with the plan. The one place for a verdict is
    /// held until `work` is over.
    pub(super) fn start_verdict(
        self: &Arc<Self>,
        kind: &str,
        params: &VerifyRunParams,
        session: &str,
        work: impl FnOnce(
                &Arc<Self>,
                &Plan,
                Option<&BaselinePlans>,
                &HostJobContext,
            ) -> Result<Judged, ApiError>
            + Send
            + 'static,
    ) -> Result<CheckRunStarted, ApiError> {
        let baseline = params
            .baseline
            .as_deref()
            .map(|name| crate::baseline::load(self.baselines_dir().as_deref(), name))
            .transpose()?;
        let params = &params.check();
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

        // The definitions.
        let read = self.read_definitions(
            &record.repo.host,
            &params.file,
            if baseline.is_some() {
                DefinitionsEntry::VerifyRunWithBaseline
            } else {
                DefinitionsEntry::VerifyRun
            },
        )?;
        // The workspace itself is judged elsewhere (MC contract, section 1).
        if read.targets.values().any(|(_, one)| one.is_workspace()) {
            let plan = self.state_plan(&name, &params.file, params.repeat, read)?;
            let plan = plan.ok_or_else(|| ApiError::internal("a check without its target"))?;
            return self.verify_state(plan, session);
        }
        let Definitions {
            check_text,
            definition,
            targets,
        } = read;
        let parsed: BTreeMap<String, TargetDefinition> = targets
            .iter()
            .map(|(name, (_, target))| (name.clone(), target.clone()))
            .collect();
        let repeat = params.repeat.unwrap_or_else(|| definition.repeat());
        let peer = parsed.values().any(TargetDefinition::is_peer);
        // A second machine that holds the SSH client, only for a check that
        // goes into the target (MP2b contract items 1 and 3).
        let with_checker = peer && checker::needed_by(&definition);
        if with_checker {
            self.checker_image()?;
        }

        // The files they name: opened the careful way, looked at, closed.
        let wanted = wanted(parsed.values(), &definition);
        if parsed
            .values()
            .any(|target| target.is_peer() && !target.disks.is_empty())
        {
            return Err(super::peers::verdict_disks_refusal());
        }
        let local = local_image_of(parsed.values());
        if let Some(name) = &local {
            self.local_images
                .look(name)
                .map_err(super::installs::unusable)?;
        }
        for one in &wanted {
            let (root, path) = self.where_taken(&shared_root, &one.path, local.as_deref());
            let seen = artifacts::look(&root, &path).map_err(|error| not_an_input(one, &error))?;
            if seen.size > one.limit {
                return Err(not_an_input(
                    one,
                    &TakeError::TooLarge {
                        size: seen.size,
                        limit: one.limit,
                    },
                ));
            }
            if peer && one.role == InputRole::Image {
                let file = artifacts::open_plain(&root, &path)
                    .map_err(|error| not_an_input(one, &error))?;
                clone::check_image_file(&file, &one.path)
                    .map_err(|refusal| ApiError::invalid(refusal.0))?;
            }
        }

        // The disks to be looked at, and room for the machine that does it:
        // before the others', so that theirs is what is left beside it.
        let looks = self.looks_ahead(&definition, &parsed, &shared_root, true)?;

        // Room for the verifier. With a matrix each cell is a verifier of
        // its own, and one that does not fit is recorded as such (N10).
        let targets_memory_mb: u64 = parsed.values().map(TargetDefinition::memory_mb).sum();
        let memory_mb = verifier_memory_mb(targets_memory_mb);
        let mut room = None;
        if definition.matrix.is_empty() {
            if peer {
                room = Some(self.peer_verdict_room(targets_memory_mb, with_checker)?);
            } else {
                self.verifier_would_fit(memory_mb)?;
            }
        }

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
        // The verdict's own peer target takes the one validation-machine
        // slot too (MP2 contract item 8), after the active-count check so
        // that it does not see its own slot as a comparison.
        let verdict_slot = if peer {
            Some(crate::runner::acquire_slot(
                self.home(),
                crate::runner::RunnerConfig::default().max_concurrent.max(1),
            )?)
        } else {
            None
        };
        // The check that counts for a verifier: now that no other validation
        // machine can be under way. Held for the whole verdict.
        let verifier = (definition.matrix.is_empty() && !peer)
            .then(|| self.verifier_room(memory_mb))
            .transpose()?;

        let plan = Plan {
            workspace: name.clone(),
            running: record.is_active(),
            shared_root,
            below: String::new(),
            check_text,
            check_file: Some(params.file.clone()),
            definition,
            targets,
            wanted,
            repeat,
            after: None,
        };
        let after = baseline
            .map(|baseline| self.baseline_plans(&plan, baseline))
            .transpose()?;
        let supervisor = Arc::clone(self);
        let job = self
            .jobs
            .spawn_host_judged(kind, Some(name), session, move |job| {
                let _held = held;
                let _verdict_slot = verdict_slot;
                let _reader = looks.inspect(|looks| kept_for_reader(&looks.room, &job.job));
                let _room = room.map(|room| room.of_job(&job.job, &supervisor));
                let _verifier = verifier.inspect(|room| kept_for_verdict(room, &job.job));
                work(&supervisor, &plan, after.as_ref(), &job)
            })?;
        place.named(&job);
        Ok(CheckRunStarted { job })
    }

    /// The job behind `verify.run`.
    fn run_verdict(
        self: &Arc<Self>,
        plan: &Plan,
        baseline: Option<&BaselinePlans>,
        job: &HostJobContext,
    ) -> Result<Judged, ApiError> {
        match self.judge(plan, baseline, job) {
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

    fn judge(
        self: &Arc<Self>,
        plan: &Plan,
        baseline: Option<&BaselinePlans>,
        job: &HostJobContext,
    ) -> Result<Judged, ApiError> {
        let tag = Tag {
            name: job.job.clone(),
            bisect: None,
        };
        let (mut result, shared) = self.verdict_with(plan, job, &tag)?;
        if let Some(baseline) = baseline {
            result.baseline = Some(self.judge_baseline(baseline, shared, job));
        }
        result.check_confirmed =
            Some(self.check_is_confirmed(&plan.workspace, &hex(Sha256::digest(&plan.check_text))));

        // Stopped because it was asked to: a step was cut short, or an
        // execution never began. A cancel that came too late to leave
        // anything undone is not one.
        let stopped_on_request = job.cancelled()
            && (result
                .cells
                .iter()
                .any(|cell| cell.not_started.as_deref() == Some("cancelled"))
                || result.runs.iter().any(|run| {
                    run.steps.is_empty()
                        || run
                            .steps
                            .iter()
                            .any(|step| step.reason == Some(Reason::Cancelled))
                }));
        Ok(Judged {
            exit_code: exit_code_of(result.verdict),
            result: serde_json::to_value(&result)
                .map_err(|error| ApiError::internal(error.to_string()))?,
            stopped_on_request,
        })
    }

    /// Each check of `baseline` made into a plan of its own after `plan`
    /// (design 0019 §2): its targets are the agent's of the same names. A
    /// name the agent's check does not have is noted, not an error.
    fn baseline_plans(
        &self,
        plan: &Plan,
        baseline: crate::baseline::Baseline,
    ) -> Result<BaselinePlans, ApiError> {
        let paths = crate::baseline::agent_paths(&plan.definition);
        let mut checks = Vec::new();
        for check in &baseline.checks {
            let targets: BTreeMap<String, (Vec<u8>, TargetDefinition)> = plan
                .targets
                .iter()
                .filter(|(name, _)| check.targets.contains(name))
                .map(|(name, both)| (name.clone(), both.clone()))
                .collect();
            let parsed: BTreeMap<String, TargetDefinition> = targets
                .iter()
                .map(|(name, (_, target))| (name.clone(), target.clone()))
                .collect();
            // The networks those targets are on, as the agent's check
            // declares them.
            let networks: BTreeMap<String, sysemble_api::NetworkSpec> = parsed
                .values()
                .flat_map(|target| target.networks.iter().map(|nic| nic.name.clone()))
                .filter_map(|name| {
                    plan.definition
                        .networks
                        .get(&name)
                        .map(|spec| (name, spec.clone()))
                })
                .collect();
            match crate::baseline::instantiate_with(check, &paths, &networks) {
                Ok((check_text, definition)) => {
                    let problems = definition.problems_with(&parsed);
                    if !problems.is_empty() {
                        return Err(ApiError::invalid(format!(
                            "baseline `{}` check `{}` cannot run with this check's targets: {}",
                            baseline.name,
                            check.name,
                            problems.join("; ")
                        )));
                    }
                    let wanted = wanted(parsed.values(), &definition);
                    let repeat = definition.repeat();
                    checks.push((
                        check.name.clone(),
                        Ok(Plan {
                            workspace: plan.workspace.clone(),
                            running: plan.running,
                            shared_root: plan.shared_root.clone(),
                            below: plan.below.clone(),
                            check_text,
                            check_file: None,
                            definition,
                            targets,
                            wanted,
                            repeat,
                            after: None,
                        }),
                    ));
                }
                Err(crate::baseline::Instantiation::Conflict(why)) => {
                    return Err(ApiError::invalid(format!(
                        "baseline `{}` check `{}` cannot run with this check's targets: {why}",
                        baseline.name, check.name
                    )))
                }
                Err(crate::baseline::Instantiation::Missing(_)) => {
                    checks.push((check.name.clone(), Err(Reason::BaselineTargetMissing)))
                }
                Err(crate::baseline::Instantiation::Broken(why)) => {
                    return Err(ApiError::internal(format!(
                        "baseline `{}` is damaged: checks/{}.yaml: {why}",
                        baseline.name, check.name
                    )))
                }
            }
        }
        Ok(BaselinePlans {
            name: baseline.name,
            checks,
        })
    }

    /// The baseline's checks, one verdict each, after the agent's (Q8 item
    /// 3): the same inputs, the same origin, evidence of their own.
    fn judge_baseline(
        self: &Arc<Self>,
        baseline: &BaselinePlans,
        shared: Shared,
        job: &HostJobContext,
    ) -> sysemble_api::BaselineRun {
        let mut checks = Vec::new();
        let mut deviations = Vec::new();
        for (index, (name, planned)) in baseline.checks.iter().enumerate() {
            let not_judged = |reason| crate::baseline::not_judged(name, reason);
            let (outcome, found) = match planned {
                _ if job.cancelled() => {
                    let (outcome, deviation) = not_judged(Reason::Cancelled);
                    (outcome, vec![deviation])
                }
                Err(reason) => {
                    let _ = job.progress(&format!(
                        "baseline check {name}: the check has no target it names"
                    ));
                    let (outcome, deviation) = not_judged(*reason);
                    (outcome, vec![deviation])
                }
                Ok(planned) => {
                    let _ = job.progress(&format!("baseline check {name}"));
                    let mut plan = planned.clone();
                    plan.after = Some(AfterVerdict {
                        taken: shared.inputs.clone(),
                        origin: shared.origin.clone(),
                        label: Some(sysemble_api::BaselineLabel {
                            job: job.job.clone(),
                            name: baseline.name.clone(),
                            check: name.clone(),
                        }),
                    });
                    let tag = Tag {
                        name: format!("{}-b{}", job.job, index + 1),
                        bisect: None,
                    };
                    match self.verdict_of(&plan, job, &tag) {
                        Ok(result) => (
                            sysemble_api::BaselineCheckOutcome {
                                name: name.clone(),
                                verdict: result.verdict,
                                reason: result.reason,
                                evidence: result.evidence.clone(),
                            },
                            crate::baseline::deviations(name, &result),
                        ),
                        Err(error) => {
                            let _ =
                                job.progress(&format!("baseline check {name}: {}", error.message));
                            let reason = if error.code == ErrorCode::SysembleCancelled {
                                Reason::Cancelled
                            } else {
                                Reason::ToolError
                            };
                            let (outcome, deviation) = not_judged(reason);
                            (outcome, vec![deviation])
                        }
                    }
                }
            };
            checks.push(outcome);
            deviations.extend(found);
        }
        sysemble_api::BaselineRun {
            name: baseline.name.clone(),
            checks,
            deviations,
        }
    }

    /// One verdict, all of it: the inputs taken from the plan's input root,
    /// a save point, the verifier (one for each cell of a matrix), the
    /// executor, the evidence. A failure before a verifier is up is the
    /// error; from then on there is a result and evidence.
    pub(super) fn verdict_of(
        self: &Arc<Self>,
        plan: &Plan,
        job: &HostJobContext,
        tag: &Tag,
    ) -> Result<CheckResult, ApiError> {
        self.verdict_with(plan, job, tag).map(|(result, _)| result)
    }

    /// [`Self::verdict_of`], and what a baseline check after it shares with
    /// it: the inputs taken and where the verdict came from.
    pub(super) fn verdict_with(
        self: &Arc<Self>,
        plan: &Plan,
        job: &HostJobContext,
        tag: &Tag,
    ) -> Result<(CheckResult, Shared), ApiError> {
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
        if plan.targets.values().any(|(_, target)| target.is_peer()) {
            if let Some(hook) = &self.config.peer_verdict_before_take {
                hook();
            }
        }

        // The inputs, each taken once; from here on only these copies count.
        let store = self.artifacts();
        let started = Instant::now();
        let mut inputs: Vec<InputFile> = Vec::with_capacity(plan.wanted.len());
        let local = local_image_of(plan.targets.values().map(|(_, target)| target));
        for one in &plan.wanted {
            if let Some(before) = plan.after.as_ref().and_then(|after| {
                after
                    .taken
                    .iter()
                    .find(|input| input.path == one.path && input.role == one.role)
            }) {
                say(&format!(
                    "input {}: the copy the verdict before took, sha256 {}",
                    one.path, before.sha256
                ));
                inputs.push(before.clone());
                continue;
            }
            let (root, path) =
                self.where_taken(&plan.shared_root, &plan.source(&one.path), local.as_deref());
            let taken = store
                .take(&root, &path, Some(one.limit), &|| {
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

        let looks = self.looks_on(&plan.definition, &inputs, job)?;

        // Where the verdict came from. A workspace that runs gets a save
        // point first; one that cannot be made is noted and nothing more.
        let mut origin = EvidenceOrigin {
            workspace: plan.workspace.clone(),
            checkpoint: None,
            stage: None,
        };
        if let Some(after) = &plan.after {
            origin = after.origin.clone();
        } else if plan.running {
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

        // Exactly these inputs, as every verifier's read-only /work.
        let layout = store.layout_of(&tag.name);
        let _laid_out = RemovedOnDrop(layout.clone());
        if !plan.targets.values().any(|(_, target)| target.is_peer()) {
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
        }

        let matrix = !plan.definition.matrix.is_empty();
        let cells = if plan.definition.is_v2() {
            plan.definition.matrix_cells()
        } else {
            vec![Vec::new()]
        };
        let count = cells.len() as u32;
        let base: BTreeMap<String, TargetDefinition> = plan
            .targets
            .iter()
            .map(|(name, (_, target))| (name.clone(), target.clone()))
            .collect();
        let mut done: Vec<(MatrixCellResult, Option<CheckResult>)> = Vec::new();
        for (index, settings) in cells.iter().enumerate() {
            let cell = index as u32 + 1;
            let begun = Instant::now();
            let not_started = |why: &str| MatrixCellResult {
                cell,
                settings: settings.clone(),
                verdict: Verdict::Inconclusive,
                reason: Some(Reason::NotRun),
                tally: sysemble_api::Tally {
                    inconclusive: plan.repeat,
                    ..sysemble_api::Tally::default()
                },
                evidence: None,
                not_started: Some(why.to_string()),
                elapsed_ms: super::checks::millis(begun),
                verdict_ms: 0,
            };
            if matrix && job.cancelled() {
                done.push((not_started("cancelled"), None));
                continue;
            }
            let definitions = definitions_of_cell(&base, settings);
            let texts: BTreeMap<String, Vec<u8>> = definitions
                .iter()
                .map(|(name, definition)| {
                    let changed = settings.iter().any(|setting| &setting.target == name);
                    let text = if changed {
                        serde_json::to_vec(definition).unwrap_or_default()
                    } else {
                        plan.targets[name].0.clone()
                    };
                    (name.clone(), text)
                })
                .collect();
            let memory_mb =
                verifier_memory_mb(definitions.values().map(TargetDefinition::memory_mb).sum());
            // Held until the cell is over; without a matrix whoever asked for
            // the verdict holds it.
            let _room = if matrix {
                match self.validation_room(&verdict_label(&job.job), memory_mb, true) {
                    Ok(room) => Some(room),
                    Err(error) => {
                        say(&format!("cell {cell}/{count}: no room: {}", error.message));
                        done.push((not_started("budget"), None));
                        continue;
                    }
                }
            } else {
                None
            };
            if matrix {
                say(&format!(
                    "cell {cell}/{count}: {}",
                    settings
                        .iter()
                        .map(|setting| format!(
                            "{}.{}={}",
                            setting.target, setting.field, setting.value
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let label =
                matrix.then(|| sysemble_api::MatrixLabel::of(&job.job, cell, count, settings));
            let judging = Instant::now();
            let judged = self.judge_one(
                plan,
                job,
                &layout,
                &inputs,
                looks.as_ref(),
                &origin,
                &limitations,
                &definitions,
                &texts,
                memory_mb,
                label,
                tag.bisect.clone(),
                if matrix {
                    format!("{}-{cell}", tag.name)
                } else {
                    tag.name.clone()
                },
            );
            let verdict_ms = super::checks::millis(judging);
            match judged {
                Ok(result) => done.push((
                    MatrixCellResult {
                        cell,
                        settings: settings.clone(),
                        verdict: result.verdict,
                        reason: result.reason,
                        tally: result.tally,
                        evidence: result.evidence.clone(),
                        not_started: None,
                        elapsed_ms: super::checks::millis(begun),
                        verdict_ms,
                    },
                    Some(result),
                )),
                // Without a matrix a failure before the verifier was up ends
                // the job as in M2; in a matrix it ends the cell.
                Err(error) if !matrix => return Err(error),
                Err(error) => {
                    say(&format!("cell {cell}/{count}: {}", error.message));
                    let why = if error.code == ErrorCode::SysembleCancelled {
                        "cancelled"
                    } else {
                        "tool_error"
                    };
                    done.push((not_started(why), None));
                }
            }
        }

        let result = if matrix {
            let cells: Vec<MatrixCellResult> = done.iter().map(|(cell, _)| cell.clone()).collect();
            let (verdict, reason) = matrix_verdict(&cells);
            let mut tally = sysemble_api::Tally::default();
            for cell in &cells {
                tally.pass += cell.tally.pass;
                tally.fail += cell.tally.fail;
                tally.inconclusive += cell.tally.inconclusive;
            }
            CheckResult {
                protection: Protection::Sealed,
                verdict,
                reason,
                tally,
                runs: Vec::new(),
                evidence: None,
                limitations: done
                    .iter()
                    .filter_map(|(cell, result)| result.as_ref().map(|result| (cell.cell, result)))
                    .flat_map(|(cell, result)| {
                        result
                            .limitations
                            .iter()
                            .map(move |text| format!("cell {cell}: {text}"))
                    })
                    .collect(),
                cells,
                baseline: None,
                check_confirmed: None,
            }
        } else {
            done.pop()
                .and_then(|(_, result)| result)
                .ok_or_else(|| ApiError::internal("the verdict produced no result"))?
        };

        Ok((result, Shared { inputs, origin }))
    }

    /// One verdict: a verifier for these targets, the executor, evidence.
    #[allow(clippy::too_many_arguments)]
    fn judge_one(
        self: &Arc<Self>,
        plan: &Plan,
        job: &HostJobContext,
        layout: &std::path::Path,
        inputs: &[InputFile],
        looks: Option<&Looks<'_>>,
        origin: &EvidenceOrigin,
        limitations_before: &[String],
        definitions: &BTreeMap<String, TargetDefinition>,
        texts: &BTreeMap<String, Vec<u8>>,
        memory_mb: u64,
        matrix: Option<sysemble_api::MatrixLabel>,
        bisect: Option<sysemble_api::BisectLabel>,
        staging_name: String,
    ) -> Result<CheckResult, ApiError> {
        let say = |line: &str| {
            let _ = job.progress(line);
        };
        let cancelled = || {
            ApiError::new(
                ErrorCode::SysembleCancelled,
                "cancelled before the verifier was up; there is no evidence",
            )
        };
        if definitions
            .values()
            .next()
            .is_some_and(TargetDefinition::is_peer)
        {
            return self.judge_one_peer(
                plan,
                job,
                inputs,
                looks,
                origin,
                limitations_before,
                definitions,
                texts,
                staging_name,
            );
        }
        let v2 = plan.definition.is_v2();
        let targets_memory_mb: u64 = definitions.values().map(TargetDefinition::memory_mb).sum();
        let mut limitations: Vec<String> = limitations_before.to_vec();
        let mut spec = RunnerSpec::new(Vec::new());
        spec.share = Some(layout.to_path_buf());
        spec.config = RunnerConfig {
            memory_mb,
            cpus: definitions
                .values()
                .map(TargetDefinition::cpus)
                .max()
                .unwrap_or(2)
                .max(2),
            ..RunnerConfig::default()
        };
        spec.label = Some(verdict_label(&job.job));
        let runner = Runner::start(self, spec)?;
        let access = runner
            .access()
            .cloned()
            .ok_or_else(|| ApiError::internal("the verifier has no access"))?;
        let main_driver = self.driver_in(&access)?;
        // What the verifier sees under /work is what was taken.
        let image = definitions
            .values()
            .next()
            .and_then(|first| inputs.iter().find(|input| input.path == first.image))
            .unwrap_or(&inputs[0]);
        let seen = main_driver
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
            "verifier ready: {memory_mb} MiB for targets of {targets_memory_mb} MiB"
        ));

        // ---- From here on there will be evidence.

        let staging = self.evidence().staging(&staging_name).map_err(|error| {
            ApiError::internal(format!("the evidence could not be begun: {error}"))
        })?;
        // The networks of the definition, numbered in the verifier.
        let book = NetworkBook {
            version: crate::target::roster::NETWORKS_VERSION,
            networks: plan
                .definition
                .networks
                .iter()
                .enumerate()
                .map(|(index, (name, spec))| NetworkEntry {
                    name: name.clone(),
                    subnet: spec.subnet.clone(),
                    id: index as u8 + 1,
                    attach: false,
                    made_by: MadeBy::Check,
                })
                .collect(),
        };
        let host = runner.paths().dir.join("host");
        let shared = RefCell::new(SharedKept {
            several: definitions.len() > 1,
            ..SharedKept::default()
        });
        let mut sites: BTreeMap<String, VerifierSite<'_>> = BTreeMap::new();
        for (slot, name) in definitions.keys().enumerate() {
            let (store, prefix, driver) = if v2 {
                (
                    TargetStore::new(&host.join("targets"), name).named(name),
                    format!("targets/{name}/"),
                    self.driver_beside(&access, name)?,
                )
            } else {
                (
                    TargetStore::new(&host, "target"),
                    String::new(),
                    Arc::clone(&main_driver),
                )
            };
            sites.insert(
                name.clone(),
                VerifierSite {
                    supervisor: self,
                    driver,
                    store: store.keeping_frames(FRAMES_MAX as usize),
                    runner: &runner,
                    memory_mb,
                    targets_memory_mb,
                    reading: Arc::new(LastReading::new()),
                    staging: &staging,
                    repeated: plan.repeat > 1,
                    prefix,
                    slot: slot as u8 + 1,
                    networks: &book,
                    shared: &shared,
                    kept: RefCell::new(Kept::default()),
                    audited: looks.and_then(|looks| {
                        let image = &definitions[name].image;
                        let image = inputs.iter().find(|input| input.path == *image)?;
                        Some(AtInput { looks, image })
                    }),
                },
            );
        }
        let benches: BTreeMap<String, SiteBench<'_, VerifierSite<'_>>> = sites
            .iter()
            .map(|(name, site)| (name.clone(), SiteBench::new(site, &texts[name])))
            .collect();
        let clock = WallClock::new();
        let mut result = if v2 {
            let rig = VerifierRig {
                benches: &benches,
                shared: &shared,
                networks: &book,
                driver: Arc::clone(&main_driver),
            };
            RigExecutor {
                rig: &rig,
                clock: &clock,
                cancelled: &|| job.cancelled(),
                progress: &say,
            }
            .run_all(&plan.definition, plan.repeat, Protection::Sealed)
        } else {
            let bench = benches
                .values()
                .next()
                .ok_or_else(|| ApiError::internal("a check/v1 verdict without its target"))?;
            let rig = Lone(bench);
            RigExecutor {
                rig: &rig,
                clock: &clock,
                cancelled: &|| job.cancelled(),
                progress: &say,
            }
            .run_all(&plan.definition, plan.repeat, Protection::Sealed)
        };
        // What the evidence needs of each target, before the verifier — and
        // the host's records of its targets with it — goes.
        let facts: BTreeMap<String, (Option<EmulatorSeen>, i64)> = sites
            .iter()
            .map(|(name, site)| {
                let offset = site
                    .store
                    .load()
                    .ok()
                    .flatten()
                    .map_or(0, |record| record.clock_offset_ms);
                (name.clone(), (site.kept.borrow().emulator.clone(), offset))
            })
            .collect();
        drop(benches);
        drop(sites);
        // The verifier is done with; what was to be kept of it is on the
        // host already.
        runner.destroy();

        limitations.extend(result.limitations.iter().cloned());
        limitations.extend(shared.borrow().limitations.iter().cloned());
        let seen_of = |name: &str| facts.get(name).and_then(|(seen, _)| seen.clone());
        let first_arch = definitions
            .values()
            .next()
            .map(TargetDefinition::written_arch)
            .unwrap_or(Arch::X86_64);
        let emulator = match definitions.keys().find_map(|name| seen_of(name)) {
            Some(seen) => EmulatorInfo {
                version: seen.version,
                machine: seen.machine,
                accel: seen.accel,
                arch: first_arch,
            },
            None => {
                limitations.push(
                    "no target started, so the emulator's version, machine and acceleration are unknown"
                        .to_string(),
                );
                unknown_emulator(first_arch)
            }
        };
        result.limitations = limitations.clone();

        // What goes into the evidence besides what the steps kept.
        let (base_image, base_image_sha256) = self.verifier_image();
        let mut written = staging.write("check.yaml", &plan.check_text);
        let mut records: Vec<sysemble_api::TargetRecord> = Vec::new();
        for (name, definition) in definitions {
            let redacted =
                serde_yaml::to_string(&definition.redacted()).map_err(std::io::Error::other);
            let path = if v2 {
                format!("targets/{name}/target.yaml")
            } else {
                "target.yaml".to_string()
            };
            written = written.and_then(|()| staging.write(&path, redacted?.as_bytes()));
            if v2 {
                let seen = seen_of(name);
                records.push(sysemble_api::TargetRecord {
                    name: name.clone(),
                    definition_sha256: hex(Sha256::digest(&texts[name])),
                    emulator: match &seen {
                        Some(seen) => EmulatorInfo {
                            version: seen.version.clone(),
                            machine: seen.machine.clone(),
                            accel: seen.accel.clone(),
                            arch: definition.written_arch(),
                        },
                        None => unknown_emulator(definition.written_arch()),
                    },
                    argv: seen.map(|seen| seen.argv).unwrap_or_default(),
                    clock_offset_ms: facts.get(name).map_or(0, |(_, offset)| *offset),
                    interfaces: definition
                        .networks
                        .iter()
                        .map(|nic| sysemble_api::InterfaceRecord {
                            net: nic.name.clone(),
                            mac: definition.mac_on(name, &nic.name).unwrap_or_default(),
                        })
                        .collect(),
                });
            }
        }
        if let Err(error) = written {
            return Err(ApiError::internal(format!(
                "the evidence could not be written, so none was registered: {error}"
            )));
        }
        let target_sha256 = if v2 {
            targets_sha256(
                records
                    .iter()
                    .map(|record| (record.name.as_str(), record.definition_sha256.as_str())),
            )
        } else {
            texts
                .values()
                .next()
                .map(|text| hex(Sha256::digest(text)))
                .unwrap_or_default()
        };
        let manifest_inputs = EvidenceInputs {
            files: inputs.to_vec(),
            check_sha256: hex(Sha256::digest(&plan.check_text)),
            check_file: plan.check_file.clone(),
            target_sha256,
            base_image: Some(base_image),
            base_image_sha256: Some(base_image_sha256),
            runtime_version: env!("CARGO_PKG_VERSION").to_string(),
            emulator: Some(emulator),
        };
        let networks: Vec<sysemble_api::NetworkRecord> = book
            .networks
            .iter()
            .map(|entry| sysemble_api::NetworkRecord {
                name: entry.name.clone(),
                subnet: entry.subnet.clone(),
            })
            .collect();
        let seal = staging.seal(self.evidence(), self.oplog()?, |id, previous| {
            EvidenceManifest {
                id,
                created_at: super::now_timestamp(),
                job: job.job.clone(),
                workspace: plan.workspace.clone(),
                inputs: manifest_inputs,
                environment: EvidenceEnvironment::Simulated,
                protection: Sealed::Sealed,
                origin: Some(origin.clone()),
                verdict: result.verdict,
                reason: result.reason,
                tally: result.tally,
                runs: result.runs.clone(),
                limitations,
                previous,
                targets: records,
                networks,
                matrix,
                bisect,
                baseline: plan.after.as_ref().and_then(|after| after.label.clone()),
                machine: None,
            }
        })?;
        say(&format!("evidence {} registered", seal.id));
        result.evidence = Some(seal.id);
        Ok(result)
    }

    /// Where an input is read: the shared directory, or for the image a peer
    /// target names with `local:` the runtime's own store.
    pub(super) fn where_taken(
        &self,
        shared_root: &std::path::Path,
        path: &str,
        local: Option<&str>,
    ) -> (PathBuf, String) {
        match local {
            Some(name) if sysemble_api::local_image_name(path) == Some(name) => (
                self.local_images.root().to_path_buf(),
                crate::local_images::LocalImages::disk_below_root(name),
            ),
            _ => (shared_root.to_path_buf(), path.to_string()),
        }
    }

    /// One verdict on a peer target: no verifier, a clone of the artifact
    /// store's image under `runners/<id>/peer/`, and the same executor over
    /// the same evidence entry (MP2 contract items 7-9).
    #[allow(clippy::too_many_arguments)]
    fn judge_one_peer(
        self: &Arc<Self>,
        plan: &Plan,
        job: &HostJobContext,
        inputs: &[InputFile],
        looks: Option<&Looks<'_>>,
        origin: &EvidenceOrigin,
        limitations_before: &[String],
        definitions: &BTreeMap<String, TargetDefinition>,
        texts: &BTreeMap<String, Vec<u8>>,
        staging_name: String,
    ) -> Result<CheckResult, ApiError> {
        let say = |line: &str| {
            let _ = job.progress(line);
        };
        let cancelled = || {
            ApiError::new(
                ErrorCode::SysembleCancelled,
                "cancelled before the verdict machine was ready; there is no evidence",
            )
        };
        let definition = definitions
            .values()
            .next()
            .ok_or_else(|| ApiError::internal("a peer verdict without its target"))?;
        let memory_mb = definition.memory_mb();
        let mut limitations: Vec<String> = limitations_before.to_vec();
        let with_checker = checker::needed_by(&plan.definition);
        if with_checker {
            limitations.push(WITH_A_CHECKER.to_string());
        } else {
            limitations.push("这次判定没有检验机，被测机是平级虚拟机".to_string());
            if definition.network() == Some(PeerNetworkMode::Ssh) {
                limitations.push("判定时被测机没有网卡（定义的网络是 ssh）".to_string());
            }
        }

        // The image the verdict took: the artifact store's own copy is
        // checked again, on the descriptor the clone is made from.
        let image = inputs
            .iter()
            .find(|input| input.role == InputRole::Image && input.path == definition.image)
            .or_else(|| inputs.iter().find(|input| input.role == InputRole::Image))
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "the image `{}` is not among the inputs of the verdict",
                    definition.image
                ))
            })?;
        let artifact_store = self.artifacts();
        let image_file =
            std::fs::File::open(artifact_store.path_of(&image.sha256)).map_err(|error| {
                ApiError::internal(format!(
                    "the verdict's image cannot be opened from the artifact store: {error}"
                ))
            })?;
        let checked = clone::check_image_file(&image_file, &image.path)
            .map_err(|refusal| ApiError::invalid(refusal.0))?;
        if checked != image.size {
            return Err(ApiError::invalid(format!(
                "image: `{}` is {checked} bytes in the artifact store, not the {} bytes the verdict took",
                image.path, image.size
            )));
        }
        let on_disk = image_file
            .metadata()
            .map(|metadata| metadata.blocks().saturating_mul(512))
            .unwrap_or(0);
        // A local image: what was taken is what its manifest says, and the
        // variable store the installation left goes with it (design 0031
        // §2, §5).
        let efi = definition
            .local_image()
            .map(|name| self.local_images.efi_beside(name, &image.sha256))
            .transpose()
            .map_err(super::installs::unusable)?;
        // The helper is read once, before the first start: what is in the
        // evidence is the program that was there then, not what the path
        // says after the executor has run.
        let helper_sha256 = std::fs::read(&self.config.helper_program)
            .map(|bytes| hex(Sha256::digest(&bytes)))
            .unwrap_or_else(|_| "unknown".to_string());

        let keep_going = || !job.cancelled();
        let checker_image = with_checker
            .then(|| self.take_checker_image(&keep_going))
            .transpose()?;

        let id = crate::runner::new_runner_id();
        let runner_dir = self.runner_paths(&id).dir;
        let peer_dir = runner_dir.join("peer");
        let store = TargetStore::new(&peer_dir, "target");
        let mut cleanup = PeerVerdictCleanup {
            dir: runner_dir.clone(),
            store: store.clone(),
            driver: None,
            checker: None,
            machines: Arc::clone(&self.peers),
            job: job.job.clone(),
        };
        let state = super::HelperStateRecord {
            state: "running".to_string(),
            pid: std::process::id() as i32,
            ..Default::default()
        };
        install_runner_dir(&runner_dir, &state)?;
        if let Some(hook) = &self.config.peer_verdict_runner_dir_installed {
            hook(&runner_dir);
        }

        place_verdict_disk(
            &image_file,
            image.size,
            on_disk,
            &peer_dir,
            &keep_going,
            self.config.peer_verdict_force_copy,
            self.config.peer_verdict_copy_pause,
        )?;
        place_efi(&peer_dir, efi.as_deref())?;
        if let Some(hook) = &self.config.peer_verdict_disk_placed {
            hook(&peer_dir.join(clone::DISK_NAME));
        }
        let provisioned = checker_image
            .map(|image| {
                self.provision_checker(
                    &runner_dir,
                    &image,
                    &plan.definition,
                    definition,
                    inputs,
                    &keep_going,
                )
                .map(|nonce| (image, nonce))
            })
            .transpose()?;
        if job.cancelled() {
            return Err(cancelled());
        }

        let staging = self.evidence().staging(&staging_name).map_err(|error| {
            ApiError::internal(format!("the evidence could not be begun: {error}"))
        })?;
        for sub in ["frames", "serial"] {
            std::fs::create_dir_all(staging.dir().join(sub)).map_err(|error| {
                ApiError::internal(format!(
                    "the verdict's {sub} directory could not be made: {error}"
                ))
            })?;
        }
        say("verdict machine ready");
        if let Some(hook) = &self.config.peer_verdict_after_ready {
            hook();
        }

        // Started before the first step, and waited for when it is needed
        // (MP2b contract item 12).
        let verdict_checker = provisioned.map(|(image, nonce)| {
            let named = ports_named(&plan.definition);
            self.start_checker(&runner_dir, &job.job, &nonce, image, named)
        });
        cleanup.checker = verdict_checker.as_ref().map(|one| Arc::clone(&one.checker));
        let mut driver = self.peer_verdict_driver(&runner_dir, &verdict_label(&job.job));
        if let Some(one) = &verdict_checker {
            driver = driver
                .with_network(peer_network_port(definition))
                .with_reach(Arc::new(ThroughChecker(Arc::clone(&one.checker))));
        }
        let driver = Arc::new(driver);
        cleanup.driver = Some(Arc::clone(&driver) as Arc<dyn TargetDriver>);
        let shared = RefCell::new(SharedKept::default());
        let site = PeerVerdictSite {
            supervisor: self,
            driver: Arc::clone(&driver),
            store: store.clone(),
            memory_mb,
            reading: Arc::new(LastReading::new()),
            staging: &staging,
            repeated: plan.repeat > 1,
            prefix: String::new(),
            slot: 1,
            shared: &shared,
            kept: RefCell::new(Kept::default()),
            peer_dir: peer_dir.clone(),
            image: &image_file,
            image_bytes: image.size,
            image_on_disk: on_disk,
            efi: efi.as_deref(),
            keep_going: &keep_going,
            checker: verdict_checker.as_ref(),
            audited: looks.map(|looks| AtInput { looks, image }),
        };
        let target_text = texts
            .values()
            .next()
            .ok_or_else(|| ApiError::internal("a peer verdict without its target definition"))?;
        let bench = SiteBench::new(&site, target_text);
        let clock = WallClock::new();
        let mut result = {
            let rig = Lone(&bench);
            RigExecutor {
                rig: &rig,
                clock: &clock,
                cancelled: &|| job.cancelled(),
                progress: &say,
            }
            .run_all(&plan.definition, plan.repeat, Protection::Sealed)
        };

        limitations.extend(result.limitations.iter().cloned());
        limitations.extend(shared.borrow().limitations.iter().cloned());
        result.limitations = limitations.clone();

        // The evidence: the same writer, with `virtualized` and the
        // machine record instead of the verifier's three fields.
        let mut written = staging.write("check.yaml", &plan.check_text);
        let redacted = serde_yaml::to_string(&definition.redacted()).map_err(std::io::Error::other);
        written = written.and_then(|()| staging.write("target.yaml", redacted?.as_bytes()));
        if let Some(one) = &verdict_checker {
            one.checker.stop();
            written = written.and_then(|()| one.write_record(&staging, definition));
        }
        if let Err(error) = written {
            return Err(ApiError::internal(format!(
                "the evidence could not be written, so none was registered: {error}"
            )));
        }
        let target_sha256 = texts
            .values()
            .next()
            .map(|text| hex(Sha256::digest(text)))
            .unwrap_or_default();
        let manifest_inputs = EvidenceInputs {
            files: inputs.to_vec(),
            check_sha256: hex(Sha256::digest(&plan.check_text)),
            check_file: plan.check_file.clone(),
            target_sha256,
            base_image: None,
            base_image_sha256: None,
            runtime_version: env!("CARGO_PKG_VERSION").to_string(),
            emulator: None,
        };
        let firmware = shared.borrow().firmware.clone();
        let mut machine = self.peer_machine_record(
            definition,
            &helper_sha256,
            firmware.as_ref(),
            efi.as_deref(),
        );
        if with_checker {
            machine.devices.network = Some(INTERNAL_LINK.to_string());
        }
        let seal = staging.seal(self.evidence(), self.oplog()?, |id, previous| {
            EvidenceManifest {
                id,
                created_at: super::now_timestamp(),
                job: job.job.clone(),
                workspace: plan.workspace.clone(),
                inputs: manifest_inputs,
                environment: EvidenceEnvironment::Virtualized,
                protection: Sealed::Sealed,
                origin: Some(origin.clone()),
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
                baseline: plan.after.as_ref().and_then(|after| after.label.clone()),
                machine: Some(machine),
            }
        })?;
        say(&format!("evidence {} registered", seal.id));
        result.evidence = Some(seal.id);
        Ok(result)
    }

    /// The machine record of a peer verdict (MP2 contract item 9): what
    /// the runtime gave the helper and what the host can say about itself,
    /// never what was observed of a target that may not have started.
    fn peer_machine_record(
        &self,
        definition: &TargetDefinition,
        helper_sha256: &str,
        firmware: Option<&beside::Firmware>,
        efi: Option<&[u8]>,
    ) -> MachineRecord {
        let host = host_system();
        let (default, origin) = super::helper::default_helper_program_with_origin(None);
        let helper_version = peer_helper_version(
            &self.config.helper_program,
            self.config.helper_from_development_override,
            &default,
            origin,
        );
        let display = crate::target::peer::PEER_DISPLAY;
        MachineRecord {
            helper: MachineHelper {
                version: helper_version,
                sha256: helper_sha256.to_string(),
            },
            recognizer: if self.reads_screens() {
                format!(
                    "host text recognition, {} {} ({})",
                    host.os, host.version, host.build
                )
            } else {
                "none".to_string()
            },
            host,
            arch: self.arch_beside(definition),
            cpus: definition.cpus(),
            memory_mb: definition.memory_mb(),
            display: MachineDisplay {
                width: display.0,
                height: display.1,
            },
            devices: MachineDevices {
                disk: beside::DISK.to_string(),
                keyboard: beside::KEYBOARD.to_string(),
                pointer: "usb".to_string(),
                serial: "virtio-console".to_string(),
                network: None,
            },
            boot: beside::boot(firmware, efi.map(|efi| hex(Sha256::digest(efi))).as_deref()),
            checkpoint_sha256: None,
        }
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

/// The version to record for the helper a peer verdict used. The helper
/// shipped with the app carries the runtime's version; a helper chosen by
/// an override (the development path, a test stand-in) has no version to
/// speak of, so it is `unknown`.
pub(super) fn peer_helper_version(
    program: &std::path::Path,
    from_development_override: bool,
    default_program: &std::path::Path,
    default_from_origin: bool,
) -> String {
    if !from_development_override && !default_from_origin && program == default_program {
        env!("CARGO_PKG_VERSION").to_string()
    } else {
        "unknown".to_string()
    }
}

/// The digest that stands for the definitions of all the targets of a
/// `check/v2` verdict (design 0014 §11.3): each target's own digest is in
/// `targets`; this one is the digest of `<name>\t<digest>\n` lines in name
/// order.
fn targets_sha256<'a>(targets: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut lines: Vec<String> = targets
        .map(|(name, digest)| format!("{name}\t{digest}\n"))
        .collect();
    lines.sort();
    hex(Sha256::digest(lines.concat().as_bytes()))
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
        let one = oplog.last_not_pass()?;
        // One that was meant to fail is not news (MC contract item 20), and
        // a replay says nothing of any workspace here (design 0034 §10).
        let control = |one: &crate::evidence::Registered| {
            verdict_in(&one.summary).is_some_and(|(_, workspace)| {
                super::replay::is_a_replay(&workspace)
                    || self.is_a_control(&workspace, one.job.as_deref(), &one.id)
            })
        };
        if !control(&one) {
            return self.last_not_pass_of(&one);
        }
        let registered = oplog.registered_evidence()?;
        let one = registered.iter().rev().find(|one| {
            verdict_in(&one.summary).is_some_and(|(verdict, _)| verdict != Verdict::Pass)
                && !control(one)
        })?;
        self.last_not_pass_of(one)
    }

    fn last_not_pass_of(
        &self,
        one: &crate::evidence::Registered,
    ) -> Option<crate::nodes::summary::LastVerdict> {
        use crate::nodes::summary::LastVerdict;
        let Some(manifest) = self.evidence().manifest_of(&one.id) else {
            return match verdict_in(&one.summary) {
                Some((Verdict::Pass, _)) | None => None,
                Some((verdict, workspace)) => Some(LastVerdict {
                    evidence: one.id.clone(),
                    workspace,
                    verdict,
                    step: None,
                    reason: None,
                    detail: Some("its evidence directory is missing or cannot be read".to_string()),
                    serial_tail: Vec::new(),
                }),
            };
        };
        if manifest.verdict == Verdict::Pass {
            return None;
        }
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
        Some(LastVerdict {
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
        })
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

/// The host's product version and build, from the kernel's own names on
/// macOS; `unknown` elsewhere and when the call fails.
#[cfg(target_os = "macos")]
fn sysctl_string(name: &str) -> Option<String> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut buffer = [0u8; 256];
    let mut length = buffer.len() as libc::size_t;
    // SAFETY: the name is a C string, the buffer has `length` bytes and
    // `sysctlbyname` only writes into them and `length`.
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buffer.as_mut_ptr() as *mut libc::c_void,
            &mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 || length == 0 || length > buffer.len() {
        return None;
    }
    let text = String::from_utf8_lossy(&buffer[..length])
        .trim_end_matches('\0')
        .trim()
        .to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn sysctl_string(_name: &str) -> Option<String> {
    None
}

/// The host's system as evidence names it: on macOS the product's version
/// and build, on Linux the kernel's release and what the distribution calls
/// itself.
#[cfg(not(target_os = "linux"))]
pub(super) fn host_system() -> MachineHost {
    let read = |name: &str| sysctl_string(name).unwrap_or_else(|| "unknown".to_string());
    MachineHost {
        os: "macOS".to_string(),
        version: read("kern.osproductversion"),
        build: read("kern.osversion"),
    }
}

#[cfg(target_os = "linux")]
pub(super) fn host_system() -> MachineHost {
    let unknown = || "unknown".to_string();
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|text| text.trim().to_string())
        .ok()
        .filter(|text| !text.is_empty());
    let distribution = ["/etc/os-release", "/usr/lib/os-release"]
        .iter()
        .find_map(|path| std::fs::read(path).ok())
        .map(|text| crate::inventory::parse::os_release(&text).shown());
    MachineHost {
        os: "Linux".to_string(),
        version: kernel.unwrap_or_else(unknown),
        build: distribution.unwrap_or_else(unknown),
    }
}

pub(super) fn make_private_dir(dir: &std::path::Path) -> Result<(), ApiError> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|error| ApiError::internal(format!("cannot create {}: {error}", dir.display())))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|error| {
        ApiError::internal(format!("cannot set 0700 on {}: {error}", dir.display()))
    })?;
    Ok(())
}

/// Prefix of a runner directory being built in the home before its rename
/// into `runners/`.
pub(super) const RUNNER_STAGING_PREFIX: &str = ".runner-staging-";

/// Put the verdict's runner directory in place with its state already in it.
///
/// The directory is built in the home, where `gc` and `doctor` look for no
/// runner directories, with `peer/` and `state.json` in it, and only then
/// renamed to `runners/<id>`. From the first moment that directory is
/// visible its state names this runtime's pid as its owner (MP2 contract
/// item 8); no directory that `gc` or `doctor` could take for an abandoned
/// runner is ever seen.
pub(super) fn install_runner_dir(
    runner_dir: &std::path::Path,
    state: &super::HelperStateRecord,
) -> Result<(), ApiError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let home = runner_dir
        .parent()
        .and_then(std::path::Path::parent)
        .ok_or_else(|| {
            ApiError::internal(format!(
                "the verdict machine's directory {} has no home",
                runner_dir.display()
            ))
        })?;
    let staging = home.join(format!(
        "{RUNNER_STAGING_PREFIX}{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let built = (|| -> Result<(), ApiError> {
        if staging.exists() {
            let _ = std::fs::remove_dir_all(&staging);
        }
        make_private_dir(&staging)?;
        make_private_dir(&staging.join("peer"))?;
        super::write_json_atomic(&staging.join("state.json"), state).map_err(|error| {
            ApiError::internal(format!(
                "the verdict machine's state cannot be written: {error}"
            ))
        })?;
        std::fs::rename(&staging, runner_dir).map_err(|error| {
            ApiError::internal(format!(
                "the verdict machine's directory cannot be put in place: {error}"
            ))
        })
    })();
    if built.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    built
}

pub(super) fn place_verdict_disk(
    file: &std::fs::File,
    bytes: u64,
    on_disk: u64,
    dir: &std::path::Path,
    keep_going: &dyn Fn() -> bool,
    force_copy: bool,
    pause: Option<Duration>,
) -> Result<(), ApiError> {
    match clone::place_verdict(file, bytes, on_disk, dir, keep_going, force_copy, pause) {
        Ok(_) => Ok(()),
        Err(clone::VerdictPlaceError::Stopped) => Err(ApiError::new(
            ErrorCode::SysembleCancelled,
            "cancelled while the verdict's disk was being copied",
        )),
        Err(clone::VerdictPlaceError::NoSpace { needed, free }) => {
            Err(ApiError::internal(format!(
                "the verdict's disk needs {needed} bytes free where verdicts keep it, and there are {free} free"
            )))
        }
        Err(clone::VerdictPlaceError::Failed(message)) => Err(ApiError::internal(format!(
            "the verdict's disk cannot be put in place: {message}"
        ))),
    }
}

/// Give a verdict's machine the variable store of the local image it starts
/// from, if it starts from one.
fn place_efi(dir: &std::path::Path, efi: Option<&[u8]>) -> Result<(), ApiError> {
    let Some(efi) = efi else { return Ok(()) };
    crate::local_images::place_efi(dir, efi).map_err(|error| {
        ApiError::internal(format!(
            "the verdict's variable store cannot be put in place: {error}"
        ))
    })
}

/// The local image a verdict's peer target starts from.
pub(super) fn local_image_of<'t>(
    targets: impl IntoIterator<Item = &'t TargetDefinition>,
) -> Option<String> {
    targets
        .into_iter()
        .find_map(|target| target.local_image().map(str::to_string))
}

/// Stops the verdict's peer target and removes its runner directory when
/// the job is over, however it ended (MP2 contract item 8).
struct PeerVerdictCleanup {
    dir: PathBuf,
    store: TargetStore,
    driver: Option<Arc<dyn TargetDriver>>,
    checker: Option<Arc<Checker>>,
    machines: Arc<PeerMachines>,
    job: String,
}

impl Drop for PeerVerdictCleanup {
    fn drop(&mut self) {
        if let Some(driver) = self.driver.take() {
            if let Ok(Some(record)) = self.store.load() {
                let _ = driver.down(&record.instance, false, StopReason::Down);
            }
        }
        if let Some(checker) = self.checker.take() {
            checker.stop();
        }
        // Whatever the above could not find, because a record could not be
        // read: neither machine outlives the verdict. Opens no file.
        for label in [verdict_label(&self.job), checker_label(&self.job)] {
            self.machines.stop_labelled(&label);
        }
        crate::runner::remove_dir_eventually(&self.dir, Duration::from_secs(2));
        // A directory that could not be removed is no longer said to be of
        // a machine that runs, so that `gc` may take it.
        let _ = std::fs::remove_file(self.dir.join("state.json"));
    }
}

/// Says, for as long as it lives, that a verdict of this workspace is under
/// way (see [`Supervisor::verdict_under_way_of`]).
pub(super) struct SpokenFor<'a>(&'a Supervisor);

impl<'a> SpokenFor<'a> {
    pub(super) fn new(supervisor: &'a Supervisor, workspace: &str) -> Self {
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

/// What the verdict as a whole keeps track of while it runs (shared by the
/// sites of all its targets).
#[derive(Default)]
struct SharedKept {
    /// The execution and the step in progress.
    run: u32,
    index: u32,
    /// Frames kept in the verdict so far, all targets together (the limit
    /// is the whole evidence's: contract N11).
    frames: u32,
    frame_bytes: u64,
    /// Files being brought out: `dst` → the name to take it by.
    coming_out: BTreeMap<String, String>,
    /// What the first start of a peer target went through.
    firmware: Option<beside::Firmware>,
    limitations: Vec<String>,
    /// Limitations that are said once however often they apply.
    said: BTreeSet<&'static str>,
    /// Whether the check has several targets, each with an inventory of its
    /// own (design 0036).
    several: bool,
    /// How often the checker was asked in a step that takes an inventory;
    /// `None` in any other step.
    inventory_asked: Option<u32>,
}

/// What the site of one target keeps track of while a verdict runs.
#[derive(Default)]
struct Kept {
    /// The execution this target's per-execution state belongs to.
    run: u32,
    /// Frames of this target kept in this execution.
    frames_in_run: u32,
    /// Frames of the target's store already looked at, by name, with the
    /// number each was kept under (`None`: not kept, the verdict was full).
    frames_seen: BTreeMap<String, Option<u32>>,
    /// Frames kept since the step in progress began.
    frames_of_step: Vec<u32>,
    /// Whether one more look was taken when the step in progress ended.
    looked: bool,
    /// Per boot of this execution: how much of its serial log is kept.
    serial: BTreeMap<u32, u64>,
    emulator: Option<EmulatorSeen>,
}

/// Where a target of a verdict is: in the verifier. Nothing here is
/// addressed by a workspace's name, and no agent's call can reach it.
struct VerifierSite<'a> {
    supervisor: &'a Supervisor,
    driver: Arc<dyn TargetDriver>,
    store: TargetStore,
    runner: &'a Runner,
    memory_mb: u64,
    /// The memory of all the targets together, for the words about a
    /// verifier that ran out of it.
    targets_memory_mb: u64,
    reading: Arc<LastReading>,
    staging: &'a Staging,
    /// Whether the definition is executed more than once (then everything
    /// kept is under `run-<n>/`).
    repeated: bool,
    /// Where this target's frames and serial logs go in the evidence:
    /// nothing for `check/v1` (as in M2), `targets/<name>/` for `check/v2`.
    prefix: String,
    /// Its number in the verifier (design 0008 §8.1).
    slot: u8,
    /// The networks of the verdict, for a target that joins them.
    networks: &'a NetworkBook,
    shared: &'a RefCell<SharedKept>,
    kept: RefCell<Kept>,
    /// Its disk as it was handed in, for a check that wants it looked at.
    audited: Option<AtInput<'a>>,
}

impl VerifierSite<'_> {
    fn target(&self) -> Target<'_> {
        Target {
            name: LABEL,
            store: self.store.clone(),
            driver: self.driver.as_ref(),
        }
    }

    /// `frames` or `serial` of this target, with `run-<n>/` when repeated.
    fn under(&self, top: &str, run: u32) -> String {
        if self.repeated {
            format!("{}{top}/run-{run}", self.prefix)
        } else {
            format!("{}{top}", self.prefix)
        }
    }

    /// `steps`, shared by all targets, with `run-<n>/` when repeated.
    fn steps_under(&self, run: u32) -> String {
        if self.repeated {
            format!("steps/run-{run}")
        } else {
            "steps".to_string()
        }
    }

    /// Note something that could not be kept. It changes no result.
    fn limitation(&self, text: String) {
        self.shared.borrow_mut().limitations.push(text);
    }

    fn limitation_once(&self, key: &'static str, text: String) {
        let mut shared = self.shared.borrow_mut();
        if shared.said.insert(key) {
            shared.limitations.push(text);
        }
    }

    fn step_label(&self) -> String {
        let shared = self.shared.borrow();
        format!("run {} step {}", shared.run, shared.index)
    }

    /// A new execution: this target is a new one.
    fn enter_run(&self, run: u32) -> bool {
        let mut kept = self.kept.borrow_mut();
        let same_execution = kept.run == run;
        if !same_execution {
            kept.frames_in_run = 0;
            kept.frames_seen.clear();
            kept.serial.clear();
            kept.run = run;
        }
        kept.looked = false;
        kept.frames_of_step.clear();
        same_execution
    }

    /// Bring what the current boot has written to its serial port to the
    /// host and add what is new to the evidence.
    fn keep_serial(&self) {
        let cursor = match self.target().serial_to_the_end() {
            Ok(Some(cursor)) => cursor,
            Ok(None) => return,
            Err(error) => {
                self.limitation(format!(
                    "{}: the serial log{} could not be fetched to its end: {}",
                    self.step_label(),
                    self.whose(),
                    error.message
                ));
                return;
            }
        };
        let run = self.shared.borrow().run;
        let have = self
            .kept
            .borrow()
            .serial
            .get(&cursor.boot)
            .copied()
            .unwrap_or(0);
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
                    "{}: the serial log{} of boot {} could not be kept: {error}",
                    self.step_label(),
                    self.whose(),
                    cursor.boot
                )),
            }
        }
        if cursor.truncated {
            self.limitation_once(
                "serial-truncated",
                format!(
                    "the serial log of a boot (run {run}, boot {}{}) is longer than is kept; its end is missing",
                    cursor.boot,
                    self.whose()
                ),
            );
        }
    }

    /// ` of target <name>`, for `check/v2`; nothing for `check/v1`.
    fn whose(&self) -> String {
        if self.prefix.is_empty() {
            String::new()
        } else {
            format!(" of target {}", self.store.target_name())
        }
    }

    /// Add the frames the target's store has gained to the evidence.
    fn keep_frames(&self) {
        let frames = self.target().frames_stored();
        let run = self.shared.borrow().run;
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
                let shared = self.shared.borrow();
                shared.frames >= FRAMES_MAX || shared.frame_bytes + size > FRAMES_MAX_BYTES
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
                    {
                        let mut shared = self.shared.borrow_mut();
                        shared.frames += 1;
                        shared.frame_bytes += size;
                    }
                    let mut kept = self.kept.borrow_mut();
                    kept.frames_in_run = number;
                    kept.frames_of_step.push(number);
                    kept.frames_seen.insert(name, Some(number));
                }
                Err(error) => self.limitation(format!(
                    "{}: a frame{} could not be kept: {error}",
                    self.step_label(),
                    self.whose()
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
                    "{when}: the screen{} could not be looked at once more: {}",
                    self.whose(),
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

    /// A step begins. On this target, when it is the one the step acts on
    /// and the step is a boot: a restart discards the log of the boot
    /// before, and what that boot wrote since the last step ended — a
    /// target that shut itself down after a command returned, say — is
    /// fetched now, or it would be in no evidence. (Not at the first step
    /// of an execution: the target there is the one of the execution
    /// before, whose log was kept when that ended.)
    fn began(&self, run: u32, kind: sysemble_api::StepKind, acting: bool) {
        let same_execution = self.enter_run(run);
        if acting && same_execution && kind == sysemble_api::StepKind::Boot {
            self.keep_serial();
        }
    }

    /// A step has ended. Returns the frames kept for it on this target.
    fn ended(&self, outcome: Outcome, acting: bool) -> Vec<u32> {
        self.note_emulator();
        let mut seen = false;
        if acting {
            // What the screen showed when a step did not pass is what one
            // wants to see afterwards.
            if outcome.verdict != Verdict::Pass {
                seen = self.look_once_more(&self.step_label());
                // "Just looked" is a look that saw the screen: one that
                // failed leaves the look at the end of the execution to be
                // taken.
                self.kept.borrow_mut().looked = seen;
            }
            self.keep_frames();
            if seen {
                self.name_the_latest_frame();
            }
        }
        // Before the next step: a restart discards the log of this boot.
        self.keep_serial();
        std::mem::take(&mut self.kept.borrow_mut().frames_of_step)
    }

    /// An execution is over: how the screen was left, the frames and the
    /// serial log to their end, and the logs without control sequences.
    fn finished(&self, run: u32) {
        let looked = {
            let mut kept = self.kept.borrow_mut();
            if kept.run != run {
                // Not one step of it touched this target: nothing to keep.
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
        self.note_emulator();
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
                    "run {run}: the readable copy of the serial log of boot {boot}{} could not be written: {error}",
                    self.whose()
                ));
            }
        }
    }

    fn shortage(&self) -> Option<String> {
        let argv: Vec<String> = ["sudo", "-n", "dmesg"]
            .iter()
            .map(|part| part.to_string())
            .collect();
        let events = crate::server::event::EventSink::discard("verifier-kernel-log");
        let output = self.runner.run(&argv, KERNEL_LOG_TIMEOUT, &events).ok()?;
        emulator_killed_for_memory(&output.stdout).then(|| {
            format!(
                "the verifier ({} MiB) ran out of memory and its kernel killed the emulator of a target; the targets have {} MiB together; this says nothing about them — the verifier's memory is theirs plus {VERIFIER_MEMORY_OVERHEAD_MB} MiB (at least {VERIFIER_MEMORY_MIN_MB}), and that was not enough here",
                self.memory_mb, self.targets_memory_mb
            )
        })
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
        let prepared = target.reach_prepare().map_err(told)?;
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
        self.shared
            .borrow_mut()
            .coming_out
            .insert(dst.to_string(), name);
        Ok(path)
    }

    fn start(
        &self,
        target: &Target<'_>,
        hosting_memory_mb: u64,
        text: &[u8],
        clocks: Vec<ClockChange>,
    ) -> Result<(), ApiError> {
        let mut placement = Placement::alone(hosting_memory_mb, &in_workspace);
        placement.clocks = clocks;
        placement.slot = SlotChoice::Known(self.slot);
        placement.networks = self.networks;
        target.up_placed(text, &placement, MadeBy::Check)?;
        // The command line of the first start is the one the evidence
        // keeps (design 0014 §11.3); a start after a power cut has another
        // `-rtc base=`.
        self.note_emulator();
        Ok(())
    }

    fn start_again(&self, target: &Target<'_>, hosting_memory_mb: u64) -> Result<(), ApiError> {
        // After a power cut: the same slot and the networks of this
        // execution, made again first if they are gone.
        let mut placement = Placement::alone(hosting_memory_mb, &in_workspace);
        placement.slot = SlotChoice::Known(self.slot);
        placement.networks = self.networks;
        target.up_again_placed(None, &placement).map(|_| ())
    }

    fn out_of_memory(&self) -> Option<String> {
        self.shortage()
    }

    fn ran(&self, report: &ExecReport) {
        let (run, index) = {
            let shared = self.shared.borrow();
            (shared.run, shared.index)
        };
        let dir = format!("{}/{index}", self.steps_under(run));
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
        let Some(name) = self.shared.borrow_mut().coming_out.remove(dst) else {
            return;
        };
        let (run, index) = {
            let shared = self.shared.borrow();
            (shared.run, shared.index)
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
                        &format!("{}/{index}/files/{dst}", self.steps_under(run)),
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
        {
            let mut shared = self.shared.borrow_mut();
            shared.run = run;
            shared.index = index;
            shared.coming_out.clear();
            shared.inventory_asked = (kind == sysemble_api::StepKind::Sbom).then_some(0);
        }
        self.began(run, kind, true);
    }

    fn step_ended(&self, _run: u32, _index: u32, outcome: Outcome) -> Vec<u32> {
        self.ended(outcome, true)
    }

    fn run_ended(&self, run: u32) {
        self.finished(run);
    }

    fn keep_inventory(
        &self,
        document: &[u8],
        raw: &[(String, Vec<u8>)],
    ) -> std::io::Result<Option<String>> {
        let shared = self.shared.borrow();
        KeptAt {
            staging: self.staging,
            run: self.repeated.then_some(shared.run),
            index: shared.index,
            target: shared.several.then(|| self.store.target_name()),
        }
        .keep(document, raw)
        .map(Some)
    }

    fn look_at_disk(&self, step: &AuditStep, wanted: &dyn Fn() -> bool) -> Result<Look, ApiError> {
        look_at(self.audited, step, wanted)
    }

    fn keep_look(&self, look: &Look, report: Option<&[u8]>) -> std::io::Result<Option<String>> {
        let shared = self.shared.borrow();
        KeptAt {
            staging: self.staging,
            run: self.repeated.then_some(shared.run),
            index: shared.index,
            target: shared.several.then(|| self.store.target_name()),
        }
        .keep_look(look, report)
    }
}

/// The look an `audit` step asks for at the disk of one target of a verdict.
fn look_at(
    audited: Option<AtInput<'_>>,
    step: &AuditStep,
    wanted: &dyn Fn() -> bool,
) -> Result<Look, ApiError> {
    match audited {
        Some(at) => at.look(step, wanted),
        None => Err(not_here("have a disk looked at")),
    }
}

/// Where a target of a virtualized verdict is: a peer target of the
/// runtime's own, under `runners/<id>/peer/`, in no workspace's roster.
struct PeerVerdictSite<'a> {
    supervisor: &'a Supervisor,
    driver: Arc<PeerDriver>,
    store: TargetStore,
    memory_mb: u64,
    reading: Arc<LastReading>,
    staging: &'a Staging,
    /// Whether the definition is executed more than once.
    repeated: bool,
    /// Where this target's frames and serial logs go in the evidence
    /// (nothing for `check/v1`).
    prefix: String,
    /// Its number in the (virtualized) verdict.
    slot: u8,
    shared: &'a RefCell<SharedKept>,
    kept: RefCell<Kept>,
    peer_dir: PathBuf,
    image: &'a std::fs::File,
    image_bytes: u64,
    image_on_disk: u64,
    /// The variable store every execution starts with; `None`: a new one.
    efi: Option<&'a [u8]>,
    keep_going: &'a dyn Fn() -> bool,
    /// The machine that goes into the target, for a check that does.
    checker: Option<&'a VerdictChecker>,
    /// Its disk as it was handed in, for a check that wants it looked at.
    audited: Option<AtInput<'a>>,
}

impl PeerVerdictSite<'_> {
    /// Keep what the checker was asked in this step and answered (MP2b
    /// contract item 17); say once what became of a checker that broke.
    fn keep_transcript(&self, checker: &Checker) {
        let Some(transcript) = checker.take_transcript() else {
            return;
        };
        let (run, index, asked) = {
            let mut shared = self.shared.borrow_mut();
            // An inventory asks many times in one step; each is kept.
            shared.inventory_asked = shared.inventory_asked.map(|asked| asked + 1);
            (shared.run, shared.index, shared.inventory_asked)
        };
        let written = serde_json::to_vec_pretty(&transcript)
            .map_err(std::io::Error::other)
            .and_then(|mut text| {
                text.push(b'\n');
                let dir = format!("{}/{index}", self.steps_under(run));
                self.staging.write(&transcript_name(&dir, asked), &text)
            });
        if let Err(error) = written {
            self.limitation(format!(
                "{}: what the checker machine did could not be kept: {error}",
                self.step_label()
            ));
        }
    }

    /// The error of a step whose checker is of no use: never what is being
    /// judged, and never a timeout (MP2b contract items 11 and 13).
    fn checker_broke(&self, why: String) -> (ApiError, About) {
        self.limitation_once("checker-broke", format!("{}: {why}", self.step_label()));
        (ApiError::internal(why), About::Other)
    }

    fn target(&self) -> Target<'_> {
        Target {
            name: LABEL,
            store: self.store.clone(),
            driver: self.driver.as_ref(),
        }
    }

    /// The disk of this execution is in place, or is cloned from the
    /// checked descriptor in the artifact store (a later execution of
    /// `repeat`).
    fn ensure_disk(&self) -> Result<(), ApiError> {
        if self.peer_dir.join(clone::DISK_NAME).is_file() {
            return Ok(());
        }
        make_private_dir(&self.peer_dir)?;
        place_verdict_disk(
            self.image,
            self.image_bytes,
            self.image_on_disk,
            &self.peer_dir,
            self.keep_going,
            self.supervisor.config.peer_verdict_force_copy,
            self.supervisor.config.peer_verdict_copy_pause,
        )?;
        place_efi(&self.peer_dir, self.efi)?;
        if let Some(hook) = &self.supervisor.config.peer_verdict_disk_placed {
            hook(&self.peer_dir.join(clone::DISK_NAME));
        }
        Ok(())
    }

    /// There is no verifier whose kernel log could say a target was killed
    /// for lack of memory.
    fn shortage(&self) -> Option<String> {
        None
    }

    fn under(&self, top: &str, run: u32) -> String {
        if self.repeated {
            format!("{}{top}/run-{run}", self.prefix)
        } else {
            format!("{}{top}", self.prefix)
        }
    }

    fn steps_under(&self, run: u32) -> String {
        if self.repeated {
            format!("steps/run-{run}")
        } else {
            "steps".to_string()
        }
    }

    fn limitation(&self, text: String) {
        self.shared.borrow_mut().limitations.push(text);
    }

    fn limitation_once(&self, key: &'static str, text: String) {
        let mut shared = self.shared.borrow_mut();
        if shared.said.insert(key) {
            shared.limitations.push(text);
        }
    }

    fn step_label(&self) -> String {
        let shared = self.shared.borrow();
        format!("run {} step {}", shared.run, shared.index)
    }

    fn enter_run(&self, run: u32) -> bool {
        let mut kept = self.kept.borrow_mut();
        let same_execution = kept.run == run;
        if !same_execution {
            kept.frames_in_run = 0;
            kept.frames_seen.clear();
            kept.serial.clear();
            kept.run = run;
        }
        kept.looked = false;
        kept.frames_of_step.clear();
        same_execution
    }

    fn keep_serial(&self) {
        let cursor = match self.target().serial_to_the_end() {
            Ok(Some(cursor)) => cursor,
            Ok(None) => return,
            Err(error) => {
                self.limitation(format!(
                    "{}: the serial log{} could not be fetched to its end: {}",
                    self.step_label(),
                    self.whose(),
                    error.message
                ));
                return;
            }
        };
        let run = self.shared.borrow().run;
        let have = self
            .kept
            .borrow()
            .serial
            .get(&cursor.boot)
            .copied()
            .unwrap_or(0);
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
                    "{}: the serial log{} of boot {} could not be kept: {error}",
                    self.step_label(),
                    self.whose(),
                    cursor.boot
                )),
            }
        }
        if cursor.truncated {
            self.limitation_once(
                "serial-truncated",
                format!(
                    "the serial log of a boot (run {run}, boot {}{}) is longer than is kept; its end is missing",
                    cursor.boot,
                    self.whose()
                ),
            );
        }
    }

    fn whose(&self) -> String {
        if self.prefix.is_empty() {
            String::new()
        } else {
            format!(" of target {}", self.store.target_name())
        }
    }

    fn keep_frames(&self) {
        let frames = self.target().frames_stored();
        let run = self.shared.borrow().run;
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
                let shared = self.shared.borrow();
                shared.frames >= FRAMES_MAX || shared.frame_bytes + size > FRAMES_MAX_BYTES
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
                    {
                        let mut shared = self.shared.borrow_mut();
                        shared.frames += 1;
                        shared.frame_bytes += size;
                    }
                    let mut kept = self.kept.borrow_mut();
                    kept.frames_in_run = number;
                    kept.frames_of_step.push(number);
                    kept.frames_seen.insert(name, Some(number));
                }
                Err(error) => self.limitation(format!(
                    "{}: a frame{} could not be kept: {error}",
                    self.step_label(),
                    self.whose()
                )),
            }
        }
    }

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
                    "{when}: the screen{} could not be looked at once more: {}",
                    self.whose(),
                    error.message
                ));
                false
            }
        }
    }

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

    fn began(&self, run: u32, kind: sysemble_api::StepKind, acting: bool) {
        let same_execution = self.enter_run(run);
        if acting && same_execution && kind == sysemble_api::StepKind::Boot {
            self.keep_serial();
        }
    }

    fn ended(&self, outcome: Outcome, acting: bool) -> Vec<u32> {
        self.note_emulator();
        let mut seen = false;
        if acting {
            if outcome.verdict != Verdict::Pass {
                seen = self.look_once_more(&self.step_label());
                self.kept.borrow_mut().looked = seen;
            }
            self.keep_frames();
            if seen {
                self.name_the_latest_frame();
            }
        }
        self.keep_serial();
        std::mem::take(&mut self.kept.borrow_mut().frames_of_step)
    }

    fn finished(&self, run: u32) {
        let looked = {
            let mut kept = self.kept.borrow_mut();
            if kept.run != run {
                return;
            }
            kept.frames_of_step.clear();
            kept.looked
        };
        if !looked {
            let _ = self.look_once_more(&format!("run {run}, at its end"));
        }
        self.keep_frames();
        self.keep_serial();
        self.note_emulator();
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
                    "run {run}: the readable copy of the serial log of boot {boot}{} could not be written: {error}",
                    self.whose()
                ));
            }
        }
    }
}

impl Site for PeerVerdictSite<'_> {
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
        let prepared = target.reach_prepare().map_err(told)?;
        let checker = self.checker.map(|one| &one.checker);
        if let Some(checker) = checker {
            match checker.wait_ready(self.keep_going) {
                Ok(()) => {}
                Err(NotReady::Cancelled) => {
                    return Err((
                        ApiError::new(
                            ErrorCode::SysembleCancelled,
                            "cancelled while the checker machine was starting",
                        ),
                        About::Other,
                    ))
                }
                Err(NotReady::Broken(why)) => return Err(self.checker_broke(why)),
            }
        }
        let done = run(&target, &prepared);
        if let Some(checker) = checker {
            self.keep_transcript(checker);
            if let (Err(_), Some(why)) = (&done, checker.broken()) {
                return Err(self.checker_broke(why));
            }
        }
        done.map_err(|outcome| told(target.reach_settle(&prepared, outcome)))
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
        let (name, path) = self
            .checker
            .map(|one| one.checker.outbox())
            .ok_or_else(|| reach::Outcome::Tool("this verdict has no checker".to_string()))?;
        self.shared
            .borrow_mut()
            .coming_out
            .insert(dst.to_string(), name);
        Ok(path)
    }

    fn start(
        &self,
        target: &Target<'_>,
        hosting_memory_mb: u64,
        text: &[u8],
        clocks: Vec<ClockChange>,
    ) -> Result<(), ApiError> {
        self.ensure_disk()?;
        let mut placement = Placement::alone(hosting_memory_mb, &in_workspace);
        placement.clocks = clocks;
        placement.slot = SlotChoice::Known(self.slot);
        target.up_placed(text, &placement, MadeBy::Check)?;
        if self.shared.borrow().firmware.is_none() {
            self.shared.borrow_mut().firmware = beside::Firmware::used(&self.peer_dir);
        }
        self.note_emulator();
        Ok(())
    }

    fn start_again(&self, target: &Target<'_>, hosting_memory_mb: u64) -> Result<(), ApiError> {
        let mut placement = Placement::alone(hosting_memory_mb, &in_workspace);
        placement.slot = SlotChoice::Known(self.slot);
        target.up_again_placed(None, &placement).map(|_| ())
    }

    fn out_of_memory(&self) -> Option<String> {
        self.shortage()
    }

    fn ran(&self, report: &ExecReport) {
        let (run, index) = {
            let shared = self.shared.borrow();
            (shared.run, shared.index)
        };
        let dir = format!("{}/{index}", self.steps_under(run));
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
        let Some(name) = self.shared.borrow_mut().coming_out.remove(dst) else {
            return;
        };
        let (run, index) = {
            let shared = self.shared.borrow();
            (shared.run, shared.index)
        };
        let kept = self
            .checker
            .and_then(|one| one.checker.take_out(&name))
            .ok_or_else(|| "the checker did not bring it".to_string())
            .and_then(|bytes| {
                if bytes.len() as u64 != moved.bytes || hex(Sha256::digest(&bytes)) != moved.sha256
                {
                    return Err("what arrived is not what the target sent".to_string());
                }
                self.staging
                    .write(
                        &format!("{}/{index}/files/{dst}", self.steps_under(run)),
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
        {
            let mut shared = self.shared.borrow_mut();
            shared.run = run;
            shared.index = index;
            shared.coming_out.clear();
            shared.inventory_asked = (kind == sysemble_api::StepKind::Sbom).then_some(0);
        }
        self.began(run, kind, true);
    }

    fn step_ended(&self, _run: u32, _index: u32, outcome: Outcome) -> Vec<u32> {
        self.ended(outcome, true)
    }

    fn run_ended(&self, run: u32) {
        self.finished(run);
    }

    fn via(&self) -> sysemble_api::SbomVia {
        match self.checker {
            Some(_) => sysemble_api::SbomVia::Checker,
            None => sysemble_api::SbomVia::Guest,
        }
    }

    fn keep_inventory(
        &self,
        document: &[u8],
        raw: &[(String, Vec<u8>)],
    ) -> std::io::Result<Option<String>> {
        let shared = self.shared.borrow();
        KeptAt {
            staging: self.staging,
            run: self.repeated.then_some(shared.run),
            index: shared.index,
            target: None,
        }
        .keep(document, raw)
        .map(Some)
    }

    fn look_at_disk(&self, step: &AuditStep, wanted: &dyn Fn() -> bool) -> Result<Look, ApiError> {
        look_at(self.audited, step, wanted)
    }

    fn keep_look(&self, look: &Look, report: Option<&[u8]>) -> std::io::Result<Option<String>> {
        let shared = self.shared.borrow();
        KeptAt {
            staging: self.staging,
            run: self.repeated.then_some(shared.run),
            index: shared.index,
            target: None,
        }
        .keep_look(look, report)
    }
}

/// The targets of a `check/v2` verdict and the networks between them, in
/// the verifier (design 0014 §11.2).
struct VerifierRig<'a> {
    benches: &'a BTreeMap<String, SiteBench<'a, VerifierSite<'a>>>,
    shared: &'a RefCell<SharedKept>,
    /// The definition's networks, in the verifier's numbering.
    networks: &'a NetworkBook,
    /// Any target's driver: the networks are the machine's.
    driver: Arc<dyn TargetDriver>,
}

impl VerifierRig<'_> {
    fn sites(&self) -> impl Iterator<Item = (&String, &VerifierSite<'_>)> {
        self.benches.iter().map(|(name, bench)| (name, bench.site))
    }
}

impl Rig for VerifierRig<'_> {
    fn bench(&self, name: &str) -> Option<&dyn Bench> {
        self.benches.get(name).map(|bench| bench as &dyn Bench)
    }

    fn begin_run(&self, _run: u32) -> Result<(), ApiError> {
        for bench in self.benches.values() {
            bench.remove()?;
        }
        for entry in &self.networks.networks {
            let subnet = entry.subnet().ok_or_else(|| {
                ApiError::internal(format!(
                    "network `{}` has a subnet that is not one",
                    entry.name
                ))
            })?;
            self.driver
                .net_down(entry.id)
                .map_err(crate::target::service::common)?;
            self.driver
                .net_up(&crate::target::driver::NetUp {
                    id: entry.id,
                    subnet,
                    attach: false,
                })
                .map_err(crate::target::service::common)?;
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
        let entry = self.networks.get(net).ok_or_else(|| {
            ApiError::new(ErrorCode::SysembleNotFound, format!("no network `{net}`"))
        })?;
        let parsed: std::net::Ipv4Addr = address
            .parse()
            .map_err(|_| ApiError::invalid(format!("`{address}` is not an IPv4 address")))?;
        self.driver
            .net_probe(entry.id, parsed, port, timeout)
            .map_err(crate::target::service::common)
    }

    fn out_of_memory(&self) -> Option<String> {
        self.sites().next().and_then(|(_, site)| site.shortage())
    }

    fn step_began(&self, run: u32, index: u32, kind: sysemble_api::StepKind, target: &str) {
        {
            let mut shared = self.shared.borrow_mut();
            shared.run = run;
            shared.index = index;
            shared.coming_out.clear();
            shared.inventory_asked = (kind == sysemble_api::StepKind::Sbom).then_some(0);
        }
        for (name, site) in self.sites() {
            site.began(run, kind, name == target);
        }
    }

    fn step_ended(&self, _run: u32, _index: u32, outcome: Outcome, target: &str) -> Vec<u32> {
        let mut frames = Vec::new();
        for (name, site) in self.sites() {
            let kept = site.ended(outcome, name == target);
            if name == target {
                frames = kept;
            }
        }
        frames
    }

    fn run_ended(&self, run: u32) {
        for (_, site) in self.sites() {
            site.finished(run);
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
    fn a_bundled_helper_has_the_runtime_version_and_an_overridden_one_is_unknown() {
        let bundled =
            std::path::Path::new("/Applications/Sysemble.app/Contents/Helpers/sysemble-vm");
        let overridden = std::path::Path::new("/tmp/a-test-helper");
        assert_eq!(
            peer_helper_version(bundled, false, bundled, false),
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(
            peer_helper_version(overridden, false, bundled, false),
            "unknown"
        );
        assert_eq!(
            peer_helper_version(bundled, true, bundled, false),
            "unknown"
        );
        assert_eq!(
            peer_helper_version(bundled, false, bundled, true),
            "unknown"
        );
        assert_eq!(
            peer_helper_version(overridden, true, bundled, true),
            "unknown"
        );
    }

    #[test]
    fn the_digest_of_several_targets_is_that_of_their_lines_in_name_order() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let expected = hex(Sha256::digest(
            format!("client\t{b}\nserver\t{a}\n").as_bytes(),
        ));
        assert_eq!(
            targets_sha256([("server", a.as_str()), ("client", b.as_str())].into_iter()),
            expected
        );
        assert_eq!(
            targets_sha256([("client", b.as_str()), ("server", a.as_str())].into_iter()),
            expected
        );
        // Not the digest of either line alone, nor of the two without the
        // separators.
        assert_ne!(expected, hex(Sha256::digest(format!("{b}{a}").as_bytes())));
    }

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
        let target = crate::target::service::parse_definition(target.as_bytes()).unwrap();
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
        let all = wanted([&target], &check);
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
