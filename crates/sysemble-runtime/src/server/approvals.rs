//! The approval points in the dispatch (M4 contract Q4, design 0017 §2, §4):
//! stopping a request on a gate that is on, and the four methods `gate.get`,
//! `gate.set`, `approval.list`, `approval.decide`.

use std::sync::Arc;

use serde_json::Value;
use sysemble_api::{
    ApiError, ApprovalDecideParams, ApprovalDecideResult, ApprovalFilter, ApprovalListParams,
    ApprovalListResult, Auth, BaselineWaiveParams, BaselineWaiveResult, Client, Decision,
    EnvForwardParams, EnvRmParams, EnvUpParams, ErrorBody, ErrorCode, ForwardAction, ForwardBy,
    ForwardResult, Gate, JobState, MethodSpec, Owner, TargetForwardParams, TargetUpParams,
};

use super::dispatch::RequestContext;
use super::Runtime;
use crate::approval::{approval_required, summary_of, Held, HeldDecision};
use crate::supervisor::forwards::{Asked, ForwardPlan};
use crate::supervisor::{Supervisor, UpAs, UpOutcome};
use crate::target::peer::devices::OutboundGrant;

pub(crate) fn parse<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, ApiError> {
    serde_json::from_value(params.clone()).map_err(|error| {
        ApiError::internal(format!(
            "params passed validation but did not deserialize: {error}"
        ))
    })
}

/// Stop a request on a gate that is on (design 0017 §2). `Ok(None)` lets it
/// through; `Ok(Some(error))` is the `SYSEMBLE_APPROVAL_REQUIRED` to answer
/// with, the request now waiting in a job; `Err` is a check that failed, to
/// answer with as if there were no gate.
pub(crate) fn intercept(
    runtime: &Runtime,
    spec: &MethodSpec,
    params: &Value,
    client: &Client,
) -> Result<Option<ApiError>, ApiError> {
    let Some(supervisor) = runtime.supervisor() else {
        return Ok(None);
    };
    let policy = runtime.policy().state();
    // The sentence the user reads; for a credential it names the entry the
    // runtime found, not anything the agent wrote.
    let mut summary = None;
    let mut about = None;
    let (gate, env) = match spec.name {
        "env.up" if policy.gates.is_on(Gate::Network) => {
            let typed: EnvUpParams = parse(params)?;
            let (network, name) =
                supervisor.up_wants_network(&typed, &client.session, &client.cwd)?;
            if !network {
                return Ok(None);
            }
            (Gate::Network, name)
        }
        // The waiver gate cannot be switched off (Q4 item 1).
        "baseline.waive" => {
            let typed: BaselineWaiveParams = parse(params)?;
            let env = supervisor.waive_checks(&typed.job, &typed.deviation)?;
            // A waiver already waiting for the same deviation of the same
            // job: that one, not a second (Q13).
            if let Some(waiting) = supervisor.jobs.held().into_iter().find(|record| {
                record.state == "awaiting_approval"
                    && record.approval.as_ref().is_some_and(|held| {
                        held.method == "baseline.waive"
                            && held.params.get("job") == params.get("job")
                            && held.params.get("deviation") == params.get("deviation")
                    })
            }) {
                return Err(ApiError::invalid(format!(
                    "a waiver of `{}` for job `{}` is already waiting for the user: job {}",
                    typed.deviation, typed.job, waiting.job
                ))
                .with_details(serde_json::json!({"job": waiting.job}))
                .with_next(format!("sysemble job wait {}", waiting.job)));
            }
            let env = env.unwrap_or_default();
            if !env.is_empty() {
                user_holds(supervisor, &env)?;
            }
            (Gate::Waiver, env)
        }
        "credential.attach" if policy.gates.is_on(Gate::Credential) => {
            let typed: sysemble_api::CredentialAttachParams = parse(params)?;
            let plan = supervisor.attach_checks(&typed, &client.session)?;
            // Already on: nothing to approve.
            if plan.already {
                return Ok(None);
            }
            summary = Some(format!(
                "attach credential {} ({}, for {}) to workspace {}",
                plan.entry.name,
                plan.entry.kind.as_str(),
                plan.entry.hosts.join(", "),
                plan.env
            ));
            (Gate::Credential, plan.env)
        }
        "env.rm" if policy.gates.is_on(Gate::Rm) => {
            let typed: EnvRmParams = parse(params)?;
            let (remove, name) = supervisor.rm_would_remove(&typed, &client.session)?;
            if !remove {
                return Ok(None);
            }
            (Gate::Rm, name)
        }
        // A card that reaches out is the user's to give at every start,
        // whether or not the gate of the workspaces' networks is on (design
        // 0029 §3).
        "target.up" => {
            let typed: TargetUpParams = parse(params)?;
            if !supervisor.target_up_mentions_outbound(&typed, &client.session) {
                return Ok(None);
            }
            let UpOutcome::ToAsk {
                env,
                target,
                definition,
            } = supervisor.target_up_as(&typed, &client.session, UpAs::Checking)?
            else {
                return Ok(None);
            };
            summary = Some(format!(
                "start target {target} of workspace {env} with a network card that reaches out"
            ));
            about = Some(definition);
            (Gate::Network, env)
        }
        "env.forward" if policy.gates.is_on(Gate::Forward) => {
            let typed: EnvForwardParams = parse(params)?;
            let Some(plan) = forward_to_ask(supervisor, Asked::from(&typed), client)? else {
                return Ok(None);
            };
            summary = Some(plan.summary);
            (Gate::Forward, plan.env)
        }
        "target.forward" if policy.gates.is_on(Gate::Forward) => {
            let typed: TargetForwardParams = parse(params)?;
            let Some(plan) = forward_to_ask(supervisor, Asked::from(&typed), client)? else {
                return Ok(None);
            };
            summary = Some(plan.summary);
            (Gate::Forward, plan.env)
        }
        _ => return Ok(None),
    };
    let held = Held::new(
        gate,
        spec.name,
        params.clone(),
        client,
        summary.unwrap_or_else(|| summary_of(gate, Some(&env))),
        policy.approval_timeout_s,
    )
    .about(about);
    let job = supervisor
        .jobs
        .hold(spec.name, Some(env), &client.session, held)?;
    Ok(Some(approval_required(&job, gate)))
}

/// Opening a forward waits for the user; closing one does not, nor does
/// asking for one that is open.
fn forward_to_ask(
    supervisor: &Supervisor,
    asked: Asked<'_>,
    client: &Client,
) -> Result<Option<ForwardPlan>, ApiError> {
    if asked.action == ForwardAction::Remove {
        return Ok(None);
    }
    let plan = supervisor.forward_checks(asked, &client.session)?;
    Ok((!plan.already).then_some(plan))
}

pub(crate) fn handle_gate_get(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    super::dispatch::encode(context.runtime.policy().state().view())
}

pub(crate) fn handle_gate_set(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    super::dispatch::encode(context.runtime.policy().set(&context.params)?)
}

pub(crate) fn handle_approval_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: ApprovalListParams = parse(&context.params)?;
    let supervisor = super::dispatch::supervisor(context)?;
    let mut held = supervisor.jobs.held();
    held.retain(|record| {
        let waiting = record.state == "awaiting_approval";
        let wanted = match params.state {
            ApprovalFilter::Waiting => waiting,
            ApprovalFilter::Decided => !waiting,
            ApprovalFilter::All => true,
        };
        wanted
            && params
                .env
                .as_deref()
                .is_none_or(|env| record.env.as_deref() == Some(env))
    });
    // Newest first.
    held.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.job.cmp(&a.job)));
    held.truncate(params.limit as usize);
    let approvals = held
        .iter()
        .filter_map(|record| {
            record
                .approval
                .as_ref()
                .map(|approval| approval.info(&record.job, record.env.clone(), &record.state))
        })
        .collect();
    super::dispatch::encode(ApprovalListResult { approvals })
}

pub(crate) fn handle_approval_decide(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: ApprovalDecideParams = parse(&context.params)?;
    let supervisor = Arc::clone(super::dispatch::supervisor(context)?);
    let record = supervisor
        .jobs
        .held()
        .into_iter()
        .find(|record| record.job == params.job)
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("no request waiting for approval as job `{}`", params.job),
            )
        })?;
    if record.state != "awaiting_approval" {
        return Err(ApiError::invalid(format!(
            "job `{}` is not waiting for approval: it is {}",
            params.job, record.state
        )));
    }
    let held = record
        .approval
        .clone()
        .expect("held() returns only held jobs");
    if params.decision == Decision::Approve
        && matches!(held.gate, Gate::Waiver | Gate::Release | Gate::EvidenceSign)
        && params.auth != Some(Auth::DeviceOwner)
    {
        return Err(ApiError::invalid(format!(
            "approving `{}` needs the device owner's verification (auth: device_owner)",
            held.gate.as_str()
        )));
    }
    let decision = HeldDecision::by_user(params.decision, params.note.clone(), params.auth);
    match params.decision {
        Decision::Deny => {
            let message = match params.note.as_deref() {
                Some(note) if !note.is_empty() => format!("the user denied this: {note}"),
                _ => "the user denied this".to_string(),
            };
            supervisor.jobs.close_held(
                &params.job,
                "failed",
                ErrorBody::new(ErrorCode::SysembleApprovalDenied, message),
                decision,
            )?;
        }
        Decision::Approve => let_go(&supervisor, &record.job, &held, decision)?,
    }
    let state = supervisor
        .jobs
        .held()
        .into_iter()
        .find(|other| other.job == params.job)
        .map(|other| job_state(&other.state))
        .unwrap_or(JobState::Queued);
    super::dispatch::encode(ApprovalDecideResult {
        job: params.job,
        state,
    })
}

fn job_state(state: &str) -> JobState {
    serde_json::from_value(Value::String(state.to_string())).unwrap_or(JobState::Queued)
}

/// The user holds the workspace: the request fails as it would have from
/// the start (K4), now that it runs (M4 contract Q4 item 7).
fn user_holds(supervisor: &Supervisor, env: &str) -> Result<(), ApiError> {
    match supervisor.owner_of(env) {
        Some(Owner::User) | Some(Owner::AgentToUser) => Err(ApiError::new(
            ErrorCode::SysembleUserInControl,
            format!("workspace `{env}` is controlled by the user"),
        )),
        _ => Ok(()),
    }
}

/// Open an approved forward in the job that held it, and write its row.
fn open_forward(
    supervisor: &Arc<Supervisor>,
    job: &str,
    held: &Held,
    decision: HeldDecision,
    open: impl FnOnce(&Supervisor, &str) -> Result<ForwardResult, ApiError> + Send + 'static,
) -> Result<(), ApiError> {
    let runner = Arc::clone(supervisor);
    let session = held.session.clone();
    supervisor
        .jobs
        .start_held_call(job, decision, move |_context| {
            let answer = open(&runner, &session)?;
            if answer.changed {
                runner.forwards().record_approved(&answer.forward, &session);
            }
            super::dispatch::encode(answer)
        })
        .map(|_| ())
}

/// Run the held request in its own job (design 0017 §4).
fn let_go(
    supervisor: &Arc<Supervisor>,
    job: &str,
    held: &Held,
    decision: HeldDecision,
) -> Result<(), ApiError> {
    match held.method.as_str() {
        "env.up" => {
            let params: EnvUpParams = parse(&held.params)?;
            let session = held.session.clone();
            let cwd = held.cwd.clone();
            let env = params.name.clone();
            let checked = env
                .as_deref()
                .map(|env| user_holds(supervisor, env))
                .unwrap_or(Ok(()))
                .and_then(|()| {
                    supervisor.up_approved(&params, &session, &cwd, job, decision.clone())
                });
            if let Err(error) = checked {
                // The checks failed now: the job ends with that error.
                supervisor
                    .jobs
                    .close_held(job, "failed", error.clone().into_body(), decision)?;
            }
            Ok(())
        }
        "credential.attach" => {
            let params: sysemble_api::CredentialAttachParams = parse(&held.params)?;
            let session = held.session.clone();
            let runner = Arc::clone(supervisor);
            supervisor
                .jobs
                .start_held_call(job, decision, move |_context| {
                    let answer = runner.credential_attach(&params, &session)?;
                    serde_json::to_value(answer).map_err(|error| {
                        ApiError::internal(format!("cannot encode result: {error}"))
                    })
                })
                .map(|_| ())
        }
        "env.rm" => {
            let params: EnvRmParams = parse(&held.params)?;
            let session = held.session.clone();
            let runner = Arc::clone(supervisor);
            supervisor
                .jobs
                .start_held_call(job, decision, move |_context| {
                    let env = runner.resolve_existing(params.env.as_deref(), &session)?;
                    user_holds(&runner, &env)?;
                    let answer = runner.rm(&params, &session)?;
                    serde_json::to_value(answer).map_err(|error| {
                        ApiError::internal(format!("cannot encode result: {error}"))
                    })
                })
                .map(|_| ())
        }
        "target.up" => {
            let params: TargetUpParams = parse(&held.params)?;
            let session = held.session.clone();
            let definition = held.about.clone();
            let runner = Arc::clone(supervisor);
            let (Some(grant), Some(definition)) = (OutboundGrant::approved(&decision), definition)
            else {
                return Err(ApiError::internal(
                    "a held `target.up` without a yes or without its definition",
                ));
            };
            supervisor
                .jobs
                .start_held_call(job, decision, move |_context| {
                    let env = runner.resolve_existing(params.env.as_deref(), &session)?;
                    user_holds(&runner, &env)?;
                    let how = UpAs::Allowed {
                        grant,
                        definition: Some(&definition),
                    };
                    let UpOutcome::Started(answer) = runner.target_up_as(&params, &session, how)?
                    else {
                        return Err(ApiError::internal("target.up answered without starting"));
                    };
                    super::dispatch::encode(answer)
                })
                .map(|_| ())
        }
        "env.forward" => {
            let params: EnvForwardParams = parse(&held.params)?;
            open_forward(supervisor, job, held, decision, move |runner, session| {
                runner.forward(Asked::from(&params), session, ForwardBy::Agent)
            })
        }
        "target.forward" => {
            let params: TargetForwardParams = parse(&held.params)?;
            open_forward(supervisor, job, held, decision, move |runner, session| {
                runner.forward(Asked::from(&params), session, ForwardBy::Agent)
            })
        }
        "baseline.waive" => {
            let params: BaselineWaiveParams = parse(&held.params)?;
            let runner = Arc::clone(supervisor);
            let approval = job.to_string();
            let note = decision.note.clone();
            supervisor
                .jobs
                .start_held_call(job, decision, move |_context| {
                    let env = runner.waive_checks(&params.job, &params.deviation)?;
                    if let Some(env) = env.filter(|env| !env.is_empty()) {
                        user_holds(&runner, &env)?;
                    }
                    runner.waivers().add(
                        &params.job,
                        &params.deviation,
                        crate::baseline::WaiverRecord {
                            reason: params.reason.clone(),
                            note,
                            approved_at: crate::oplog::now_timestamp(),
                            approval,
                        },
                    )?;
                    serde_json::to_value(BaselineWaiveResult {
                        job: params.job.clone(),
                        deviation: params.deviation.clone(),
                        waived: true,
                    })
                    .map_err(|error| ApiError::internal(format!("cannot encode result: {error}")))
                })
                .map(|_| ())
        }
        "evidence.sign" => super::evidence_out::let_go(supervisor, job, held, decision),
        other => Err(ApiError::internal(format!(
            "no way to let a held `{other}` go yet"
        ))),
    }
}
