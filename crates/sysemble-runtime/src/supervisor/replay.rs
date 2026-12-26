//! `verify.replay`: the verdict of an evidence bundle, run again on an
//! imported state (design 0034 §4).
//!
//! Nothing here judges. The bundle is checked, the check and the inputs are
//! put into the plan `verify.run` would have made of them, and
//! [`Supervisor::verdict_of`] does what it does for every sealed verdict:
//! the same verifier, the same rules, ordinary evidence. A verdict on a
//! workspace's own disk goes to [`Supervisor::judge_disk`] in the same way,
//! with the state's disk. Then the two are compared.
//!
//! The method answers what can be told from the bundle's small files and
//! the state's description. The job checks every digest and the signature
//! before anything runs.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use sha2::{Digest, Sha256};
use sysemble_api::{
    Actor, ApiError, CheckDefinition, CheckResult, ErrorCode, EvidenceOrigin, InputFile, InputRole,
    PortableStarted, Reason, ReplayOutcome, ReplayResult, ReplayedBundle, ReplayedState,
    StateListResult, TargetDefinition, VerifyReplayParams, REDACTED,
};
use sysemble_env::ResolvedImage;

use super::audits::wants_openscap;
use super::checks::parse_check;
use super::leases::HostNetwork;
use super::peers::{kept_for_reader, kept_for_verdict};
use super::portable::{disk_digest, host_path, KeptState};
use super::probe::DEFECT_STEP;
use super::states::{entry_refusal, JudgedDisk, Judging, StatePlan};
use super::verdicts::{
    local_image_of, verifier_memory_mb, wanted, AfterVerdict, DefinitionsEntry, Plan, Tag, Wanted,
};
use super::Supervisor;
use crate::archive::hex;
use crate::artifacts::TakeError;
use crate::jobs::{HostJobContext, Judged};
use crate::oplog::{now_timestamp, OplogEntry};
use crate::replay::{environment_differences, first_difference, verify_bundle, Bundle};
use crate::target::peer::checker;
use crate::target::peer::own_image::OwnImage;
use crate::target::service::parse_definition;

const KIND: &str = "verify.replay";
/// How the workspace of a replay's evidence begins; no workspace can have
/// such a name.
const OF_A_REPLAY: &str = "replay:";

/// Whether evidence with this workspace is a replay's.
pub(super) fn is_a_replay(workspace: &str) -> bool {
    workspace.starts_with(OF_A_REPLAY)
}

pub const RECORD_FORMAT: &str = "sysemble.dev/replay-record/v1";
/// Bounds the repetitions a bundle can ask for, as `verify.run` does.
const REPEAT_MAX: usize = 100;

fn unfit(what: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleIntegrity,
        format!("{what}; nothing was run"),
    )
}

/// What is replayed, read and checked before there is a job.
struct Replay {
    bundle: Bundle,
    /// `evidence/manifest.json` of the bundle.
    evidence: Value,
    signers: Option<PathBuf>,
    withheld: Option<PathBuf>,
    state: KeptState,
    tied_by: &'static str,
    check_text: Vec<u8>,
    check_sha256: String,
    definition: CheckDefinition,
    targets: BTreeMap<String, (Vec<u8>, TargetDefinition)>,
    /// Each input, with the digest the original verdict took it by.
    inputs: Vec<(Wanted, InputFile)>,
    /// The local image the target starts from: it is here, the same one.
    local: Option<String>,
    repeat: u32,
    /// The state's own disk, when that is what the verdict judged.
    own_disk: Option<JudgedDisk>,
}

impl Supervisor {
    /// `state.list`.
    pub fn state_list(&self) -> StateListResult {
        let mut replays: Vec<(u64, ReplayResult)> = std::fs::read_dir(self.replays_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let number = name
                    .strip_prefix('e')?
                    .strip_suffix(".json")?
                    .parse()
                    .ok()?;
                let bytes = std::fs::read(entry.path()).ok()?;
                Some((number, serde_json::from_slice(&bytes).ok()?))
            })
            .collect();
        replays.sort_by_key(|(number, _)| *number);
        StateListResult {
            states: self.replay_states(),
            replays: replays.into_iter().map(|(_, replay)| replay).collect(),
        }
    }

    fn replays_dir(&self) -> PathBuf {
        self.home().join("replays")
    }

    /// `verify.replay`.
    pub fn verify_replay(
        self: &Arc<Self>,
        params: &VerifyReplayParams,
        session: &str,
        cwd: &str,
    ) -> Result<PortableStarted, ApiError> {
        let state = self.kept_state(&params.state)?;
        let bundle = Bundle::open(&host_path(&params.bundle, cwd))?;
        let replay = self.read_replay(
            bundle,
            state,
            params.signers.as_deref().map(|path| host_path(path, cwd)),
            params.withheld.as_deref().map(|path| host_path(path, cwd)),
        )?;

        let peer = replay.targets.values().any(|(_, target)| target.is_peer());
        let memory_mb: u64 = replay
            .targets
            .values()
            .map(|(_, target)| target.memory_mb())
            .sum();
        // Before the others', as in `start_verdict`: the declarations and the
        // disks are the bundle's, and were checked with its other inputs.
        let reader = replay
            .definition
            .audits()
            .next()
            .map(|_| self.reader_room(true))
            .transpose()?;
        let mut room = None;
        if replay.own_disk.is_some() {
            room = Some(self.peer_verdict_room(memory_mb, false)?);
        } else if peer {
            // With the steps that go into it there is a checker beside it
            // (MP2b contract item 4).
            let with_checker = checker::needed_by(&replay.definition);
            room = Some(self.peer_verdict_room(memory_mb, with_checker)?);
        } else {
            self.verifier_would_fit(verifier_memory_mb(memory_mb))?;
        }
        // One verdict at a time, a replay being one; and the state stays
        // while it is used.
        let place = self.verdict.take(()).map_err(|occupied| {
            ApiError::new(
                ErrorCode::SysembleBusy,
                match occupied.0 {
                    Some(job) => format!("a verdict is already running: job {job}"),
                    None => "a verdict is just starting".to_string(),
                },
            )
            .with_next("see which: sysemble job list")
        })?;
        let held = place.guard();
        if crate::runner::active_count(self.home()) > 0 {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                "the validation machine is in use by a comparison (`env diff`); there is one at a time",
            )
            .with_next("try again when it has finished: sysemble job list"));
        }
        let slots = if replay.own_disk.is_some() {
            Some(1)
        } else {
            peer.then(|| crate::runner::RunnerConfig::default().max_concurrent.max(1))
        };
        let slot = slots
            .map(|limit| crate::runner::acquire_slot(self.home(), limit))
            .transpose()?;
        // As in `start_verdict`: the check that counts for a verifier.
        let verifier = room
            .is_none()
            .then(|| self.verifier_room(verifier_memory_mb(memory_mb)))
            .transpose()?;
        let state_in_use = self.use_state(&params.state)?;
        let state_held = state_in_use.guard();
        let supervisor = Arc::clone(self);
        let job = self
            .jobs
            .spawn_host_judged(KIND, None, session, move |job| {
                let _held = (held, slot, state_held);
                let _reader = reader.inspect(|room| kept_for_reader(room, &job.job));
                let _room = room.map(|room| room.of_job(&job.job, &supervisor));
                let _verifier = verifier.inspect(|room| kept_for_verdict(room, &job.job));
                supervisor.replay(replay, &job)
            })?;
        place.named(&job);
        state_in_use.named(&job);
        Ok(PortableStarted { job })
    }

    /// Everything of a replay that can be told without running anything.
    fn read_replay(
        &self,
        bundle: Bundle,
        state: KeptState,
        signers: Option<PathBuf>,
        withheld: Option<PathBuf>,
    ) -> Result<Replay, ApiError> {
        // The check: the copy in the bundle must be what was run.
        let file = bundle
            .text("/check/file")
            .ok_or_else(|| unfit("the bundle does not say where its check file is"))?;
        let check_text = bundle.read(file)?;
        let check_sha256 = hex(Sha256::digest(&check_text));
        if bundle.text("/check/file_sha256") != Some(&check_sha256) {
            return Err(unfit(
                "the check file in the bundle is not the one `verdict.json` names",
            ));
        }
        if bundle.text("/check/sha256") != Some(&check_sha256) {
            return Err(unfit(
                "the check file in the bundle is not what the verdict ran: values in it were masked when the evidence was sealed",
            ));
        }
        let evidence = bundle.json("evidence/manifest.json")?;
        let mut definition = parse_check(&check_text)?;
        // Evidence of a matrix is one cell's; its targets are written as
        // that cell changed them, so the matrix itself is done with.
        definition.matrix = Default::default();

        if with_a_defect(&evidence) {
            return Err(ApiError::invalid(
                "the verdict in the bundle was made with a known defect planted on purpose (`verify.probe`); its check file alone does not repeat it; nothing was run",
            )
            .with_next("replay the bundle of the same probe's verdict without the defect"));
        }

        let mut targets = BTreeMap::new();
        let mut own_disk = false;
        for (name, path) in definition.target_paths() {
            let kept = if definition.is_v2() {
                format!("evidence/targets/{name}/target.yaml")
            } else {
                "evidence/target.yaml".to_string()
            };
            let text = bundle.read(&kept)?;
            let parsed = parse_definition(&text)?;
            self.refuse_replay_of_other_arch(&parsed, &evidence["machine"]["arch"])?;
            if parsed.is_workspace() {
                own_disk = true;
                if let Some(refused) =
                    entry_refusal(DefinitionsEntry::VerifyRun, &definition, &parsed)
                {
                    return Err(refused);
                }
            }
            let (text, parsed) = if has_redacted(&text) {
                let sha256 = if definition.is_v2() {
                    evidence["targets"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|target| target["name"] == name.as_str())
                        .and_then(|target| target["definition_sha256"].as_str())
                } else {
                    evidence["inputs"]["target_sha256"].as_str()
                };
                let text = given(withheld.as_deref(), &path, sha256.unwrap_or_default())
                    .map_err(|why| {
                        left_out(&format!(
                            "the target definition `{path}` has a password, which evidence never holds"
                        ), &why)
                    })?;
                let parsed = parse_definition(&text)?;
                (text, parsed)
            } else {
                (text, parsed)
            };
            targets.insert(name, (text, parsed));
        }

        // The inputs, by the digests the verdict took them by.
        let taken: Vec<InputFile> = serde_json::from_value(evidence["inputs"]["files"].clone())
            .map_err(|error| unfit(format!("the evidence's inputs cannot be read: {error}")))?;
        let mut inputs = Vec::new();
        let files_of = targets
            .values()
            .map(|(_, target)| target)
            .filter(|target| !target.is_workspace());
        for one in wanted(files_of, &definition) {
            let input = taken
                .iter()
                .find(|input| input.path == one.path && input.role == one.role)
                .or_else(|| taken.iter().find(|input| input.path == one.path))
                .cloned()
                .ok_or_else(|| {
                    unfit(format!(
                        "the check names `{}`, and the evidence has no such input",
                        one.path
                    ))
                })?;
            inputs.push((one, input));
        }
        let tied_by = tie(&bundle, &state, (!own_disk).then_some(&inputs))?;
        let local = local_image_of(targets.values().map(|(_, target)| target));
        if let Some(name) = &local {
            self.same_local_image(name, &inputs, &evidence["machine"]["boot"])?;
        }
        for (one, input) in &inputs {
            if local.is_some() && one.role == InputRole::Image {
                continue;
            }
            if state.input(&input.sha256).is_none() {
                given(withheld.as_deref(), &input.path, &input.sha256).map_err(|why| {
                    left_out(
                        &format!("the archive of the state does not hold `{}`", input.path),
                        &why,
                    )
                })?;
            }
        }

        // The same base image under the verifier, or the one whose kernel
        // starts the state's disk. A peer target has none.
        let base_image = bundle.text("/machine/base_image_sha256");
        if own_disk && base_image.is_none() {
            return Err(unfit(
                "`verdict.json` does not say which image the workspace came from",
            ));
        }
        let mut machine = None;
        if let Some(expected) = base_image {
            let name = bundle.text("/machine/base_image").unwrap_or("unknown");
            let asked = own_disk.then_some(name);
            let here = self.resolve_image(asked).map_err(|error| {
                ApiError::new(
                    error.code,
                    format!("the verifier's image {name} is not here: {}", error.message),
                )
                .with_next(format!(
                    "import the image {name} with `sysemble image import <file>`"
                ))
            })?;
            if expected != "unknown" && disk_digest(&here).map(String::as_str) != Some(expected) {
                return Err(ApiError::new(
                    ErrorCode::SysembleHostUnsupported,
                    format!(
                        "the verdict ran on the image {name} (disk sha256 {expected}), and the verifier here runs {} (disk sha256 {})",
                        here.reference,
                        disk_digest(&here).map_or("unknown", String::as_str)
                    ),
                )
                .with_next(format!(
                    "import the image {name} with `sysemble image import <file>`, and replay with the version of Sysemble that uses it"
                )));
            }
            if own_disk {
                machine = Some(state_disk(&state, here, name, expected)?);
            }
        }

        // The same checker's image, where the verdict had a checker.
        let peer = targets.values().any(|(_, target)| target.is_peer());
        if peer && checker::needed_by(&definition) {
            let record = bundle.json("evidence/checker/checker.json")?;
            same_own_image("checker", &record, &self.checker_image()?)?;
        }

        let repeat = bundle.verdict["runs"].as_array().map_or(0, Vec::len);
        // And the same reader's, for every look that was made: another one
        // may have other rules.
        for (index, _) in definition.audits() {
            let here = self.reader_image(wants_openscap(&definition))?;
            let above = if repeat > 1 { "run-1/" } else { "" };
            let record = format!("evidence/steps/{above}{}/audit/reader.json", index + 1);
            if let Ok(record) = bundle.json(&record) {
                same_own_image("reader", &record, &here)?;
            }
        }
        if repeat == 0 || repeat > REPEAT_MAX {
            return Err(unfit(format!(
                "the verdict in the bundle has {repeat} executions, and a verdict has 1 to {REPEAT_MAX}"
            )));
        }
        Ok(Replay {
            bundle,
            evidence,
            signers,
            withheld,
            state,
            tied_by,
            check_text,
            check_sha256,
            definition,
            targets,
            inputs,
            local,
            repeat: repeat as u32,
            own_disk: machine,
        })
    }

    /// Whether the local image `name` a verdict started from is here, the
    /// very same: its disk by the digest the verdict took it by, its variable
    /// store by the one `boot` in the evidence names. A person installed it
    /// on one host and it is in no archive (design 0031 §2), so everywhere
    /// else such a verdict cannot be run again.
    fn same_local_image(
        &self,
        name: &str,
        inputs: &[(Wanted, InputFile)],
        boot: &Value,
    ) -> Result<(), ApiError> {
        let not_here = |why: &str| {
            ApiError::new(
                ErrorCode::SysembleHostUnsupported,
                format!(
                    "the verdict started from the local image `{name}`, which the user installed on the host it ran on and which no archive holds; {why}; nothing was run"
                ),
            )
            .with_next(
                "replay it on that host while the image is there as it was; for a verdict that can be replayed elsewhere, name an image in the shared directory",
            )
        };
        let here = self
            .local_images
            .look(name)
            .map_err(|unusable| not_here(unusable.message()))?;
        let taken = inputs.iter().find(|(one, _)| one.role == InputRole::Image);
        if taken.is_none_or(|(_, input)| input.sha256 != here.sha256) {
            return Err(not_here("the one of that name here has another disk"));
        }
        if !super::beside::started_with(boot, &here.efi.sha256) {
            return Err(not_here(
                "the one of that name here has another variable store",
            ));
        }
        Ok(())
    }

    /// The job behind `verify.replay`.
    fn replay(self: &Arc<Self>, replay: Replay, job: &HostJobContext) -> Result<Judged, ApiError> {
        let keep_going = || !job.cancelled();
        let signature = match verify_bundle(&replay.bundle, replay.signers.as_deref(), &keep_going)
        {
            Ok(signature) => signature,
            Err(error) => return stopped(job, error),
        };
        let _ = job.progress(match &signature.signer {
            Some(_) => "the bundle holds, and its signature too",
            None => "the bundle holds; it is not signed",
        });

        // The inputs go through the artifact store as every verdict's do;
        // that hashes them, so what runs is what the bundle names.
        let mut taken = Vec::new();
        for (one, input) in &replay.inputs {
            let (root, path) = match replay.state.input(&input.sha256) {
                Some(path) => (replay.state.dir.clone(), path),
                None => self.where_taken(
                    replay.withheld.as_deref().unwrap_or(Path::new("")),
                    &input.path,
                    replay.local.as_deref(),
                ),
            };
            let copy = match self
                .artifacts()
                .take(&root, &path, Some(one.limit), &keep_going)
            {
                Ok(copy) => copy,
                Err(TakeError::Stopped) => {
                    return stopped(
                        job,
                        ApiError::new(ErrorCode::SysembleCancelled, "cancelled; nothing was run"),
                    )
                }
                Err(error) => {
                    return Err(unfit(format!("`{}` cannot be taken: {error}", input.path)))
                }
            };
            if copy.sha256 != input.sha256 {
                return Err(unfit(format!(
                    "`{}` has the digest {}, not the {} the verdict took",
                    input.path, copy.sha256, input.sha256
                )));
            }
            taken.push(InputFile {
                role: one.role,
                path: one.path.clone(),
                sha256: copy.sha256,
                size: copy.size,
            });
        }

        // A replay belongs to no workspace: this name cannot be one.
        let workspace = format!("{OF_A_REPLAY}{}", replay.state.id);
        let judged = match &replay.own_disk {
            Some(disk) => self.replay_on_disk(&replay, disk, workspace, &taken, job),
            None => self.replay_on_files(&replay, workspace, taken, job),
        };
        let result = match judged {
            Ok(result) => result,
            Err(error) => return stopped(job, error),
        };

        let cut_short = job.cancelled()
            && result.runs.iter().any(|run| {
                run.steps.is_empty()
                    || run
                        .steps
                        .iter()
                        .any(|step| step.reason == Some(Reason::Cancelled))
            });
        let difference = first_difference(&replay.bundle.verdict, &result);
        let (outcome, exit_code) = match &difference {
            _ if cut_short => (ReplayOutcome::Incomplete, 2),
            None => (ReplayOutcome::Reproduced, 0),
            Some(_) => (ReplayOutcome::Differs, 1),
        };
        let here = result
            .evidence
            .as_deref()
            .and_then(|id| self.evidence().manifest_of(id))
            .and_then(|manifest| serde_json::to_value(manifest).ok())
            .unwrap_or(Value::Null);
        let text = |pointer| replay.bundle.text(pointer).map(str::to_string);
        let record = ReplayResult {
            format: RECORD_FORMAT.to_string(),
            outcome,
            evidence: result.evidence.clone(),
            verdict: result.verdict,
            reason: result.reason,
            original: ReplayedBundle {
                evidence: text("/evidence").unwrap_or_default(),
                verdict: text("/verdict").unwrap_or_default(),
                reason: text("/reason"),
                registered_hash: text("/registered/hash"),
                manifest_sha256: replay.bundle.manifest_sha256(),
                signature,
            },
            state: ReplayedState {
                id: replay.state.id.clone(),
                state_sha256: replay.state.archive.state_sha256.clone(),
                tied_by: replay.tied_by.to_string(),
            },
            check_sha256: replay.check_sha256.clone(),
            first_difference: if cut_short { None } else { difference },
            environment_differences: environment_differences(&replay.evidence, &here),
            job: job.job.clone(),
            at: now_timestamp(),
        };
        self.keep_replay(&record)?;
        Ok(Judged {
            result: serde_json::to_value(&record)
                .map_err(|error| ApiError::internal(error.to_string()))?,
            exit_code,
            stopped_on_request: cut_short,
        })
    }

    /// The files the verdict judged, in the verifier or beside it.
    fn replay_on_files(
        self: &Arc<Self>,
        replay: &Replay,
        workspace: String,
        taken: Vec<InputFile>,
        job: &HostJobContext,
    ) -> Result<CheckResult, ApiError> {
        let plan = Plan {
            workspace: workspace.clone(),
            running: false,
            shared_root: replay.state.dir.clone(),
            below: String::new(),
            check_text: replay.check_text.clone(),
            check_file: replay.bundle.text("/check/path").map(str::to_string),
            definition: replay.definition.clone(),
            targets: replay.targets.clone(),
            wanted: replay.inputs.iter().map(|(one, _)| one.clone()).collect(),
            repeat: replay.repeat,
            after: Some(AfterVerdict {
                taken,
                origin: EvidenceOrigin {
                    workspace,
                    checkpoint: None,
                    stage: None,
                },
                label: None,
            }),
        };
        let tag = Tag {
            name: job.job.clone(),
            bisect: None,
        };
        self.verdict_of(&plan, job, &tag)
    }

    /// The state's own disk, in the sealed machine of the MC contract,
    /// section 1.
    fn replay_on_disk(
        self: &Arc<Self>,
        replay: &Replay,
        disk: &JudgedDisk,
        workspace: String,
        taken: &[InputFile],
        job: &HostJobContext,
    ) -> Result<CheckResult, ApiError> {
        let target = replay
            .targets
            .values()
            .next()
            .cloned()
            .ok_or_else(|| ApiError::internal("the replay has no target"))?;
        let plan = StatePlan::given(
            workspace,
            replay
                .bundle
                .text("/check/path")
                .unwrap_or("check.yaml")
                .to_string(),
            replay.check_text.clone(),
            replay.definition.clone(),
            target,
            replay.repeat,
        );
        let one = Judging {
            name: job.job.clone(),
            repeat: replay.repeat,
            inputs: taken,
            definition: &replay.definition,
            note: None,
        };
        self.judge_disk(&plan, disk, &one, job)
    }

    /// The record beside the evidence it is about, and its digest in the
    /// operation log.
    fn keep_replay(&self, record: &ReplayResult) -> Result<(), ApiError> {
        let id = record
            .evidence
            .as_deref()
            .ok_or_else(|| ApiError::internal("a replay ended without evidence"))?;
        let bytes = serde_json::to_vec_pretty(record)
            .map_err(|error| ApiError::internal(error.to_string()))?;
        let not_kept = |error: &dyn std::fmt::Display| {
            ApiError::internal(format!(
                "the replay ran and left evidence {id}, but the record of it could not be kept: {error}"
            ))
        };
        super::write_bytes_atomic(&self.replays_dir().join(format!("{id}.json")), &bytes)
            .map_err(|error| not_kept(&error))?;
        let outcome = serde_json::to_value(record.outcome).unwrap_or_default();
        self.oplog()?
            .append(OplogEntry {
                session: "system".to_string(),
                actor: Actor::System,
                method: KIND.to_string(),
                target: id.to_string(),
                params_sha256: crate::oplog::sha256_hex(&bytes),
                summary: format!(
                    "replay: {} of {} on {}, bundle {}",
                    outcome.as_str().unwrap_or("-"),
                    record.original.evidence,
                    record.state.id,
                    &record.original.manifest_sha256[..12]
                ),
                result: "ok".to_string(),
                duration_ms: 0,
                job: Some(record.job.clone()),
            })
            .map(|_| ())
            .map_err(|error| not_kept(&error))
    }
}

/// A cancel before the verifier was up ends the job as cancelled, with
/// nothing to show.
fn stopped(job: &HostJobContext, error: ApiError) -> Result<Judged, ApiError> {
    if error.code == ErrorCode::SysembleCancelled && job.cancelled() {
        return Ok(Judged {
            result: Value::Null,
            exit_code: 2,
            stopped_on_request: true,
        });
    }
    Err(error)
}

/// What ties the bundle to the state; an error when they do not belong
/// together. `inputs` are the files the verdict judged, `None` when it
/// judged the workspace's own disk.
fn tie(
    bundle: &Bundle,
    state: &KeptState,
    inputs: Option<&[(Wanted, InputFile)]>,
) -> Result<&'static str, ApiError> {
    let archive = &state.archive;
    // Evidence from before the digest was recorded has none, and so has
    // that of a verdict on files.
    if let Some(digest) = bundle.text("/machine/checkpoint_sha256") {
        return if digest == archive.state_sha256 {
            Ok("state_digest")
        } else {
            Err(unfit(format!(
                "the bundle is about a state with the digest {digest}, and `{}` has {}",
                state.id, archive.state_sha256
            )))
        };
    }
    if let Some(inputs) = inputs {
        // Every image `verdict.json` says was judged must be one the
        // evidence lists, and one a verdict from this state was given.
        let named = bundle.verdict["machine"]["images"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let judged: Vec<&str> = inputs
            .iter()
            .filter(|(one, _)| matches!(one.role, InputRole::Image | InputRole::Disk))
            .map(|(_, input)| input.sha256.as_str())
            .collect();
        let of_state = |sha256: &str| {
            archive
                .verdicts
                .iter()
                .flat_map(|verdict| &verdict.inputs)
                .any(|input| input.sha256 == sha256)
        };
        if let Some(other) = judged
            .iter()
            .find(|sha256| !named.iter().any(|image| image["sha256"] == **sha256))
        {
            return Err(unfit(format!(
                "`verdict.json` does not name the image {other} its evidence says was judged"
            )));
        }
        return match judged.iter().find(|sha256| !of_state(sha256)) {
            None if !judged.is_empty() => Ok("input_digests"),
            _ => Err(unfit(format!(
                "the bundle's verdict judged files that no verdict from the state `{}` was given",
                state.id
            ))),
        };
    }
    let same = bundle.text("/machine/workspace") == Some(&archive.workspace)
        && bundle.text("/machine/checkpoint") == Some(&archive.checkpoint)
        && bundle.text("/machine/base_image_sha256") == Some(&archive.base_image.disk_sha256);
    if same {
        Ok("names")
    } else {
        Err(unfit(format!(
            "the bundle is about {}:{}, and `{}` is {}:{} on another base image or of another name",
            bundle.text("/machine/workspace").unwrap_or("?"),
            bundle.text("/machine/checkpoint").unwrap_or("?"),
            state.id,
            archive.workspace,
            archive.checkpoint
        )))
    }
}

/// The state's disk as something to judge. The kernel and the initial RAM
/// disk are those of `image`, which has the digest the verdict's had.
fn state_disk(
    state: &KeptState,
    image: ResolvedImage,
    base_image: &str,
    base_image_sha256: &str,
) -> Result<JudgedDisk, ApiError> {
    let machine = &state.archive.machine;
    // Written by whoever made the archive, and given to the helper.
    let mac = machine.mac.split(':').collect::<Vec<_>>();
    if mac.len() != 6
        || !mac
            .iter()
            .all(|part| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(unfit(format!(
            "the state `{}` has no usable address for the machine's network card",
            state.id
        )));
    }
    let address = machine
        .address
        .as_deref()
        .map(|text| {
            text.parse::<Ipv4Addr>().map_err(|_| {
                unfit(format!(
                    "the state `{}` has an address that is none",
                    state.id
                ))
            })
        })
        .transpose()?;
    let mut said = format!(
        "replay state `{}`: workspace `{}` as of checkpoint {}",
        state.id, state.archive.workspace, state.archive.checkpoint
    );
    // The guest network of another host may be another one. Then the machine
    // gets an address of this host's, and whoever reads the evidence is told.
    let network = HostNetwork::from_env();
    let here = |address: &Ipv4Addr| network.candidates().any(|one| one == *address);
    if let Some(other) = address.filter(|address| !here(address)) {
        said.push_str(&format!(
            " (its address {other} is not one of this host's guest network, so it has another here)"
        ));
    }
    Ok(JudgedDisk {
        disk: state.disk(),
        expected_sha256: Some(state.archive.state_sha256.clone()),
        said,
        checkpoint: None,
        image,
        base_image: base_image.to_string(),
        base_image_sha256: base_image_sha256.to_string(),
        address: address.filter(here).map(|address| address.to_string()),
        mac: machine.mac.clone(),
    })
}

/// Whether the evidence is a probe's with the defect in it.
fn with_a_defect(evidence: &Value) -> bool {
    evidence["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|run| run["steps"].as_array())
        .flatten()
        .filter_map(|step| step["params"]["exec"].as_str())
        .any(|command| command.starts_with(DEFECT_STEP))
}

/// Whether the image of one of the runtime's own machines is here as the
/// verdict had it, by what `record` says of the machine.
fn same_own_image(machine: &str, record: &Value, here: &OwnImage) -> Result<(), ApiError> {
    let image = &record["image"];
    let expected = image["sha256"].as_str().unwrap_or("unknown");
    let here = &here.manifest;
    if here.disk.sha256 == expected {
        return Ok(());
    }
    let name = format!(
        "{}:{}",
        image["name"].as_str().unwrap_or(&here.name),
        image["version"].as_str().unwrap_or("unknown")
    );
    Err(ApiError::new(
        ErrorCode::SysembleHostUnsupported,
        format!(
            "the verdict's {machine} machine ran the image {name} (disk sha256 {expected}), and the one here is {}:{} (disk sha256 {})",
            here.name, here.version, here.disk.sha256
        ),
    )
    .with_next(format!(
        "import the image {name} with `sysemble image import <file>`"
    )))
}

fn has_redacted(text: &[u8]) -> bool {
    fn holds(value: &serde_yaml::Value) -> bool {
        match value {
            serde_yaml::Value::String(text) => text == REDACTED,
            serde_yaml::Value::Mapping(map) => map.values().any(holds),
            serde_yaml::Value::Sequence(list) => list.iter().any(holds),
            _ => false,
        }
    }
    serde_yaml::from_slice(text).is_ok_and(|value| holds(&value))
}

/// A small file the person replaying supplies, if it is the right one.
fn given(dir: Option<&Path>, path: &str, sha256: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let dir = dir.ok_or("no directory with what is left out was given")?;
    let file = crate::artifacts::open_plain(dir, path)
        .map_err(|error| format!("{}: {error}", dir.join(path).display()))?;
    let mut hasher = Sha256::new();
    let mut kept = Vec::new();
    let mut block = vec![0u8; 1024 * 1024];
    let mut file = std::io::BufReader::new(file);
    loop {
        let read = file.read(&mut block).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&block[..read]);
        if kept.len() < 1024 * 1024 {
            kept.extend_from_slice(&block[..read]);
        }
    }
    if hex(hasher.finalize()) != sha256 {
        return Err(format!(
            "{} is not the file the verdict was given",
            dir.join(path).display()
        ));
    }
    Ok(kept)
}

fn left_out(what: &str, why: &str) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleNotFound,
        format!("{what} ({why}); nothing was run"),
    )
    .with_next(
        "put what is left out into a directory, at the paths the check uses, and give it with --withheld <dir>",
    )
}
