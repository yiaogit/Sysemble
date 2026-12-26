//! `verify.probe` (MC contract, section 3): proof that a check can fail.
//!
//! The check is judged as it is; when it passes, it is judged again on
//! another copy of the same state, where a known defect is made after the
//! first boot. The defect is a step like any other, put among the check's
//! own, so what it was and what it printed is in the evidence, and it works
//! wherever a command can be run: in a workspace's state and in an image.

use std::sync::Arc;

use sha2::{Digest, Sha256};
use sysemble_api::{
    defect_of_meta, parse_defect_header, ApiError, AssertStep, CheckDefinition, CheckResult,
    CheckRunStarted, CheckStep, DefectInfo, ErrorCode, InputFile, ProbeResult, Verdict,
    VerifyProbeParams, VerifyRunParams, CHECK_META_FILE, EXEC_COMMAND_MAX,
};

use super::claims::{RunEntry, RunState};
use super::compare::{json, side_of, side_text, verdict_name};
use super::peers::{peer_step_refusal, PeerGate};
use super::states::{cut_short, quote, Judging};
use super::verdicts::{hex, wanted, DefinitionsEntry, SpokenFor, Tag};
use super::{now_timestamp, Supervisor};
use crate::jobs::{HostJobContext, Judged};

pub(super) const PROBE: &str = "verify.probe";

/// How long a defect script may take, in seconds.
const DEFECT_TIMEOUT_S: u64 = 60;

/// How the step that makes a defect begins: by this a verdict with one is
/// told from an ordinary one, also in an exported bundle.
pub(super) const DEFECT_STEP: &str = "# verify.probe: a known defect, made on purpose: ";

/// The defect of a probe, and the check with it among its steps.
struct Defect {
    info: DefectInfo,
    definition: CheckDefinition,
    /// Where the defect's step is, from 0.
    step: usize,
}

/// One of the two verdicts of a probe.
struct Once {
    result: CheckResult,
    checkpoint: Option<String>,
    /// What was judged besides a checkpoint: the files taken.
    inputs: Vec<InputFile>,
}

/// What a probe is about.
struct About<'a> {
    workspace: &'a str,
    check: &'a str,
    check_sha256: String,
}

/// `definition` with the defect made after its first boot: before the first
/// step that is neither `boot` nor `wait`. An `audit` is passed over as well:
/// it is about the disk as it was handed in, which no defect made in a
/// running copy is on, and it may stand before the first boot.
fn with_defect(
    definition: &CheckDefinition,
    info: DefectInfo,
    script: &str,
) -> Result<Defect, ApiError> {
    let boots = |step: &CheckStep| matches!(step, CheckStep::Boot(_));
    if !definition.steps.iter().any(boots) {
        return Err(ApiError::invalid(
            "the check starts no machine, so there is none to make a defect in",
        )
        .with_next(
            "a look at a disk is examined with defects of its own: see `exam` of each rule in its report",
        ));
    }
    let step = definition
        .steps
        .iter()
        .position(|step| {
            !matches!(
                step,
                CheckStep::Boot(_) | CheckStep::Wait(_) | CheckStep::Audit(_)
            )
        })
        .unwrap_or(definition.steps.len());
    // Said in the step itself, for whoever reads the evidence.
    let command = format!(
        "{DEFECT_STEP}{} ({})\n/bin/sh -c 'as=; [ \"$(id -u)\" -eq 0 ] || as=\"sudo -n\"; $as /bin/sh -c \"$1\" && $as sync' sh {}",
        info.name,
        info.description,
        quote(script)
    );
    if command.len() > EXEC_COMMAND_MAX {
        return Err(ApiError::invalid(format!(
            "defect: the script does not fit into a command of {EXEC_COMMAND_MAX} bytes; it has too many single quotes, or is too long"
        )));
    }
    let mut definition = definition.clone();
    definition.steps.insert(
        step,
        CheckStep::Assert(AssertStep {
            exec: Some(command),
            timeout: Some(DEFECT_TIMEOUT_S),
            ..AssertStep::default()
        }),
    );
    Ok(Defect {
        info,
        definition,
        step,
    })
}

/// Why the defect was not made in `result`; `None` when it was.
fn not_made(defect: &Defect, result: &CheckResult) -> Option<String> {
    let step = result
        .runs
        .first()
        .and_then(|run| run.steps.get(defect.step));
    match step {
        Some(step) if step.verdict == Verdict::Pass => None,
        Some(step) => Some(format!(
            "the defect `{}` could not be made: {}",
            defect.info.name,
            step.detail
                .as_deref()
                .unwrap_or("the machine did not get that far")
        )),
        None => Some(format!(
            "the defect `{}` could not be made: the machine did not get that far",
            defect.info.name
        )),
    }
}

impl Supervisor {
    /// `verify.probe`.
    pub fn verify_probe(
        self: &Arc<Self>,
        params: &VerifyProbeParams,
        session: &str,
    ) -> Result<CheckRunStarted, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let host = self
            .record(&name)
            .map(|record| record.repo.host)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("there is no workspace `{name}`"),
                )
            })?;
        let read = self.read_definitions(&host, &params.check, DefinitionsEntry::VerifyRun)?;
        if read.definition.is_v2() {
            return Err(ApiError::invalid(
                "a probe needs a check of one machine: write it as `check/v1`",
            ));
        }
        let file = match &params.defect {
            Some(file) => file.clone(),
            None => self.defect_beside(&host, &params.check)?,
        };
        let script = self.read_definition(&host, &file)?;
        let (defect_name, description) = parse_defect_header(&script)
            .map_err(|problem| ApiError::invalid(format!("defect: `{file}`: {problem}")))?;
        let info = DefectInfo {
            name: defect_name,
            description,
            sha256: hex(Sha256::digest(&script)),
            file,
        };
        let script = String::from_utf8_lossy(&script).into_owned();
        let defect = with_defect(&read.definition, info, &script)?;

        for (_, target) in read.targets.values().filter(|(_, one)| one.is_peer()) {
            // The defect goes into the machine the way the check does.
            if !crate::target::peer::checker::needed_by(&read.definition) {
                return Err(ApiError::invalid(
                    "the check never goes into the machine, so there is no way in for a defect either",
                )
                .with_next("give the check a step that runs a command in the machine"));
            }
            if let Some(error) = peer_step_refusal(
                PeerGate::VerifyRun,
                &defect.definition,
                target,
                self.reads_screens(),
            ) {
                return Err(error);
            }
        }
        if let Some(plan) = self.state_plan(&name, &params.check, Some(1), read)? {
            return self.start_state_job(PROBE, plan, session, move |supervisor, plan, job| {
                let _spoken_for = SpokenFor::new(supervisor, &plan.workspace);
                let inputs = supervisor.state_inputs(plan, job)?;
                let checkpoint = supervisor.state_now(plan, job)?;
                let about = About {
                    workspace: &plan.workspace,
                    check: &plan.check_file,
                    check_sha256: plan.check_sha256.clone(),
                };
                supervisor.probe(&about, &defect, job, &|with| {
                    let one = Judging {
                        name: format!("{}-{}", job.job, if with { "defect" } else { "control" }),
                        repeat: 1,
                        inputs: &inputs,
                        definition: if with {
                            &defect.definition
                        } else {
                            &plan.definition
                        },
                        note: with.then(|| {
                            format!(
                                "a known defect was made in this copy before the check: `{}` ({}), sha256 {}",
                                defect.info.name, defect.info.description, defect.info.sha256
                            )
                        }),
                    };
                    Ok(Once {
                        result: supervisor.judge_state(plan, &checkpoint, &one, job)?,
                        checkpoint: Some(checkpoint.clone()),
                        inputs: inputs.clone(),
                    })
                })
            });
        }

        // An image: an ordinary verdict each, its copy of the image thrown
        // away with its machine.
        let run = VerifyRunParams {
            env: Some(name),
            file: params.check.clone(),
            repeat: Some(1),
            baseline: None,
        };
        self.start_verdict(PROBE, &run, session, move |supervisor, plan, _, job| {
            let about = About {
                workspace: &plan.workspace,
                check: plan.check_file.as_deref().unwrap_or_default(),
                check_sha256: hex(Sha256::digest(&plan.check_text)),
            };
            // The check may have been edited since the defect was put among
            // its steps.
            let mut expected = plan.definition.clone();
            let at = defect.step.min(expected.steps.len());
            expected
                .steps
                .insert(at, defect.definition.steps[defect.step].clone());
            if expected != defect.definition {
                return Err(ApiError::invalid(
                    "the check was edited while the probe was starting; start it again",
                ));
            }
            let mut broken = plan.clone();
            broken.definition = defect.definition.clone();
            // A check that only looks from outside takes no key; the defect
            // goes into the machine and needs it. Both verdicts take the
            // same files, so that what they judge can be compared.
            broken.wanted = wanted(
                broken.targets.values().map(|(_, target)| target),
                &broken.definition,
            );
            let mut plain = plan.clone();
            plain.wanted = broken.wanted.clone();
            supervisor.probe(&about, &defect, job, &|with| {
                let tag = Tag {
                    name: format!("{}-{}", job.job, if with { "defect" } else { "control" }),
                    bisect: None,
                };
                let (result, shared) =
                    supervisor.verdict_with(if with { &broken } else { &plain }, job, &tag)?;
                Ok(Once {
                    result,
                    checkpoint: shared.origin.checkpoint,
                    inputs: shared.inputs,
                })
            })
        })
    }

    /// The defect that the file beside the check `check` names for it.
    fn defect_beside(&self, host: &str, check: &str) -> Result<String, ApiError> {
        let beside = match check.rsplit_once('/') {
            Some((directory, _)) => format!("{directory}/{CHECK_META_FILE}"),
            None => CHECK_META_FILE.to_string(),
        };
        let meta = self.read_definition(host, &beside).map_err(|_| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("no defect was given, and there is no `{beside}` that can be read and names one"),
            )
            .with_next("name the defect script: --defect <file>")
        })?;
        defect_of_meta(check, &meta)
            .map_err(|problem| ApiError::invalid(format!("`{beside}`: {problem}")))
    }

    /// The two verdicts and what they come to. `judge` makes one, with the
    /// defect or without.
    fn probe(
        self: &Arc<Self>,
        about: &About<'_>,
        defect: &Defect,
        job: &HostJobContext,
        judge: &dyn Fn(bool) -> Result<Once, ApiError>,
    ) -> Result<Judged, ApiError> {
        let entry = self.begin_run(
            about.workspace,
            RunEntry {
                id: String::new(),
                kind: PROBE.to_string(),
                job: job.job.clone(),
                state: RunState::Running,
                at: now_timestamp(),
                finished_at: None,
                check: about.check.to_string(),
                check_sha256: about.check_sha256.clone(),
                base: None,
                head: None,
                compare: None,
                probe: None,
            },
        )?;
        let judged = self.probe_twice(about, defect, job, judge);
        let (result, stopped) = self.failed_if_error(about.workspace, &entry, judged)?;
        let ended = self.end_run(about.workspace, &entry, |entry| {
            entry.state = if stopped {
                RunState::Cancelled
            } else {
                RunState::Done
            };
            entry.head = result
                .control
                .as_ref()
                .and_then(|control| control.checkpoint.clone());
            entry.probe = Some(result.clone());
        })?;
        let said = match result.sensitive {
            Some(true) => "sensitive",
            Some(false) => "not sensitive",
            None => "inconclusive",
        };
        self.link(
            about.workspace,
            &ended,
            &format!(
                "probe: {said} to {} (control {}; with it {})",
                defect.info.name,
                side_text(result.control.as_ref()),
                result.evidence.as_deref().unwrap_or("not judged")
            ),
        )?;
        Ok(Judged {
            exit_code: match result.sensitive {
                Some(true) => 0,
                Some(false) => 1,
                None => 2,
            },
            result: json(&result)?,
            stopped_on_request: stopped,
        })
    }

    fn probe_twice(
        &self,
        about: &About<'_>,
        defect: &Defect,
        job: &HostJobContext,
        judge: &dyn Fn(bool) -> Result<Once, ApiError>,
    ) -> Result<(ProbeResult, bool), ApiError> {
        let mut result = ProbeResult {
            check: about.check.to_string(),
            check_sha256: about.check_sha256.clone(),
            check_confirmed: self.check_is_confirmed(about.workspace, &about.check_sha256),
            defect: defect.info.clone(),
            control: None,
            evidence: None,
            result: None,
            sensitive: None,
            why: None,
        };
        let cancelled = |mut result: ProbeResult| {
            result.why = Some("cancelled".to_string());
            Ok((result, true))
        };
        let _ = job.progress("without the defect");
        let control = judge(false)?;
        result.control = Some(side_of(control.checkpoint.as_deref(), &control.result));
        if job.cancelled() {
            return cancelled(result);
        }
        if control.result.verdict != Verdict::Pass {
            result.why = Some(format!(
                "the check does not pass on the unmodified state ({}), so failing with the defect would show nothing",
                verdict_name(control.result.verdict)
            ));
            return Ok((result, false));
        }
        let _ = job.progress(&format!("with the defect {}", defect.info.name));
        let with = match judge(true) {
            Err(error) if error.code == ErrorCode::SysembleCancelled && job.cancelled() => {
                return cancelled(result);
            }
            other => other?,
        };
        result.evidence = with.result.evidence.clone();
        result.result = Some(with.result.verdict);
        if with.inputs != control.inputs {
            result.why = Some(
                "what is judged changed between the two verdicts, so the defect is not the only difference"
                    .to_string(),
            );
        } else if let Some(why) = not_made(defect, &with.result) {
            result.why = Some(why);
        } else {
            match with.result.verdict {
                Verdict::Fail => result.sensitive = Some(true),
                Verdict::Pass => result.sensitive = Some(false),
                Verdict::Inconclusive => {
                    result.why = Some("the check came to no conclusion with the defect".to_string())
                }
            }
        }
        let stopped = job.cancelled() && cut_short(&with.result);
        Ok((result, stopped))
    }
}
