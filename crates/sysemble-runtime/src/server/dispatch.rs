//! Request dispatch: envelope checks, readiness gate, control hook, parameter
//! validation, the handler table, and operation-log recording.

use std::collections::BTreeMap;
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};
use sysemble_api::envelope::{check_protocol_version, Actor, Client, Request};
use sysemble_api::{
    find, ApiError, DoctorParams, EnvCheckpointParams, EnvCheckpointsParams, EnvDownParams,
    EnvExecParams, EnvFinishParams, EnvInspectParams, EnvListParams, EnvResetParams,
    EnvRestoreParams, EnvRmParams, EnvRunParams, EnvStatusParams, EnvTakeoverParams, EnvUpParams,
    ErrorCode, ForwardBy, GcParams, HelloParams, HelloResult, HistoryQueryParams,
    HistoryQueryResult, HistoryVerifyParams, JobCancelParams, JobListParams, JobLogsParams,
    JobStatusParams, JobWaitParams, MethodParams, MethodSpec, METHODS, PROTOCOL_VERSION,
};

use super::event::EventSink;
use super::Runtime;
use crate::control::check_control;
use crate::oplog::{params_sha256, since_to_millis, OplogEntry, QueryFilters};
use crate::supervisor::forwards::Asked;
use crate::supervisor::{UpAs, UpOutcome};
use crate::target::peer::devices::OutboundGrant;

/// A typed handler. It receives a context with typed parameter access, the
/// caller information and an event sink, and returns a typed result.
pub(crate) type Handler = fn(&mut RequestContext<'_>) -> Result<Value, ApiError>;

/// Where a request came in (M4 contract Q3, design 0017 §7). Methods that
/// only the user may call are refused from the socket whatever `actor` the
/// request claims; only the app's in-process entry can make them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    Socket,
    InProcess,
}

/// Everything a handler may use.
pub(crate) struct RequestContext<'a> {
    pub runtime: &'a Runtime,
    pub method: &'static str,
    pub params: Value,
    #[allow(dead_code)]
    pub client: &'a Client,
    #[allow(dead_code)]
    pub actor: Actor,
    #[allow(dead_code)]
    pub events: EventSink,
    pub origin: Origin,
}

impl RequestContext<'_> {
    /// Whether the user asks in person: in the app, not through the socket,
    /// whatever a request there says of itself.
    fn by_the_user(&self) -> bool {
        self.origin == Origin::InProcess && self.actor == Actor::User
    }

    /// Parse the already-validated params into the method's typed struct.
    pub(crate) fn parse_params<T: MethodParams>(&self) -> Result<T, ApiError> {
        serde_json::from_value(self.params.clone()).map_err(|error| {
            ApiError::internal(format!(
                "params passed validation but did not deserialize: {error}"
            ))
        })
    }
}

pub(crate) fn encode<T: Serialize>(value: T) -> Result<Value, ApiError> {
    serde_json::to_value(value)
        .map_err(|error| ApiError::internal(format!("cannot encode result: {error}")))
}

/// Build the method-name → handler table from the API registry. Every
/// registered method gets a handler, so the table and the registry cannot
/// drift apart silently.
pub(crate) fn build_handlers() -> BTreeMap<&'static str, Handler> {
    let mut handlers = BTreeMap::new();
    for spec in METHODS {
        handlers.insert(spec.name, select_handler(spec.name));
    }
    handlers
}

fn select_handler(name: &'static str) -> Handler {
    match name {
        "hello" => handle_hello,
        "env.up" => handle_env_up,
        "env.list" => handle_env_list,
        "env.status" => handle_env_status,
        "env.inspect" => handle_env_inspect,
        "env.exec" => handle_env_exec,
        "env.run" => handle_env_run,
        "env.checkpoint" => handle_env_checkpoint,
        "env.checkpoints" => handle_env_checkpoints,
        "env.tree" => handle_env_tree,
        "summary" => handle_summary,
        "target.up" => handle_target_up,
        "target.list" => handle_target_list,
        "target.link" => handle_target_link,
        "target.fault" => handle_target_fault,
        "target.status" => handle_target_status,
        "target.down" => handle_target_down,
        "target.serial" => handle_target_serial,
        "target.ui" => handle_target_ui,
        "target.frame" => handle_target_frame,
        "env.frame" => handle_env_frame,
        "target.display" => handle_target_display,
        "env.window" => handle_env_window,
        "target.window" => handle_target_window,
        "env.suspend" => handle_env_suspend,
        "target.suspend" => handle_target_suspend,
        "target.input" => handle_target_input,
        "target.exec" => handle_target_exec,
        "target.copy" => handle_target_copy,
        "target.checkpoint" => handle_target_checkpoint,
        "target.restore" => handle_target_restore,
        "target.diff" => handle_target_diff,
        "check.run" => handle_check_run,
        "verify.run" => handle_verify_run,
        "bisect.run" => handle_bisect_run,
        "evidence.list" => handle_evidence_list,
        "evidence.get" => handle_evidence_get,
        "evidence.verify" => handle_evidence_verify,
        "target.wait" => handle_target_wait,
        "net.create" => handle_net_create,
        "net.rm" => handle_net_rm,
        "net.list" => handle_net_list,
        "gate.get" => super::approvals::handle_gate_get,
        "gate.set" => super::approvals::handle_gate_set,
        "approval.list" => super::approvals::handle_approval_list,
        "approval.decide" => super::approvals::handle_approval_decide,
        "review.request" => handle_review_request,
        "review.list" => handle_review_list,
        "review.decide" => handle_review_decide,
        "review.pack" => handle_review_pack,
        "baseline.list" => handle_baseline_list,
        "baseline.show" => handle_baseline_show,
        "baseline.result" => handle_baseline_result,
        "install.start" => super::installs::handle_start,
        "install.list" => super::installs::handle_list,
        "install.window" => super::installs::handle_window,
        "install.stop" => super::installs::handle_stop,
        "install.resume" => super::installs::handle_resume,
        "install.attach" => super::installs::handle_attach,
        "install.detach" => super::installs::handle_detach,
        "install.grow" => super::installs::handle_grow,
        "install.finish" => super::installs::handle_finish,
        "install.abandon" => super::installs::handle_abandon,
        "image.list" => super::installs::handle_image_list,
        "image.rm" => super::installs::handle_image_rm,
        "image.grow" => super::installs::handle_image_grow,
        "env.grow" => super::installs::handle_env_grow,
        // Never reached: the waiver gate always holds it (design 0019 §4).
        "baseline.waive" => handle_baseline_waive,
        "review.diff" => handle_review_diff,
        "credential.list" => handle_credential_list,
        "credential.add" => handle_credential_add,
        "credential.rm" => handle_credential_rm,
        // Reached when the `credential` gate is off; otherwise it is held.
        "credential.attach" => handle_credential_attach,
        "credential.detach" => handle_credential_detach,
        "env.diff" => handle_env_diff,
        "env.restore" => handle_env_restore,
        "env.reset" => handle_env_reset,
        "env.down" => handle_env_down,
        "env.rm" => handle_env_rm,
        "env.finish" => handle_env_finish,
        "env.takeover" => handle_env_takeover,
        "env.handback" => handle_env_handback,
        "job.list" => handle_job_list,
        "job.status" => handle_job_status,
        "job.logs" => handle_job_logs,
        "job.wait" => handle_job_wait,
        "job.cancel" => handle_job_cancel,
        "history.query" => handle_history_query,
        "history.verify" => handle_history_verify,
        "doctor" => handle_doctor,
        "env.forward" => handle_env_forward,
        "target.forward" => handle_target_forward,
        "forward.list" => handle_forward_list,
        "gc" => handle_gc,
        "evidence.export" => super::evidence_out::handle_evidence_export,
        // Never answers directly: signing always waits for the user.
        "evidence.sign" => super::evidence_out::handle_evidence_sign,
        "evidence.sbom_diff" => super::evidence_out::handle_evidence_sbom_diff,
        "image.export" => super::portable::handle_image_export,
        "image.import" => super::portable::handle_image_import,
        "checkpoint.export" => super::portable::handle_checkpoint_export,
        "checkpoint.import" => super::portable::handle_checkpoint_import,
        "state.list" => super::portable::handle_state_list,
        "state.rm" => super::portable::handle_state_rm,
        "verify.replay" => super::portable::handle_verify_replay,
        "verify.compare" => handle_verify_compare,
        "verify.probe" => handle_verify_probe,
        "claim.add" => handle_claim_add,
        "claim.list" => handle_claim_list,
        "claim.withdraw" => handle_claim_withdraw,
        "check.confirm" => handle_check_confirm,
        "check.status" => handle_check_status,
        "check.show" => handle_check_show,
        "audit.run" => handle_audit_run,
        "audit.rules" => handle_audit_rules,
        _ => handle_unimplemented,
    }
}

fn handle_hello(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let _: HelloParams = context.parse_params()?;
    encode(HelloResult {
        protocol: PROTOCOL_VERSION,
        app_version: context.runtime.app_version().to_string(),
        ready: context.runtime.ready(),
    })
}

fn handle_history_query(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: HistoryQueryParams = context.parse_params()?;
    let since_ms = match params.since.as_deref() {
        Some(text) => Some(since_to_millis(text).map_err(ApiError::invalid)?),
        None => None,
    };
    let until_ms = match params.until.as_deref() {
        Some(text) => Some(since_to_millis(text).map_err(ApiError::invalid)?),
        None => None,
    };
    let result = match params.result.as_deref() {
        None => None,
        Some("ok") => Some(true),
        Some("error") => Some(false),
        Some(other) => {
            return Err(ApiError::invalid(format!(
                "result must be `ok` or `error`, got `{other}`"
            )))
        }
    };
    let outcome = context
        .runtime
        .oplog()
        .query(&QueryFilters {
            env: params.env,
            method: params.method,
            since_ms,
            until_ms,
            result,
            limit: params.limit as usize,
        })
        .map_err(|error| ApiError::internal(format!("cannot read the operation log: {error}")))?;
    let returned = outcome.records.len() as u64;
    encode(HistoryQueryResult {
        records: outcome.records,
        matched: outcome.matched,
        returned,
        truncated: outcome.matched > returned,
    })
}

fn handle_history_verify(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let _: HistoryVerifyParams = context.parse_params()?;
    let report =
        context.runtime.oplog().verify().map_err(|error| {
            ApiError::internal(format!("cannot verify the operation log: {error}"))
        })?;
    encode(report)
}

pub(crate) fn supervisor<'a>(
    context: &'a RequestContext<'_>,
) -> Result<&'a std::sync::Arc<crate::supervisor::Supervisor>, ApiError> {
    context.runtime.supervisor().ok_or_else(|| {
        ApiError::internal("the workspace supervisor is not configured in this runtime")
    })
}

fn handle_env_up(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvUpParams = context.parse_params()?;
    let supervisor = supervisor(context)?;
    encode(supervisor.up(params, &context.client.session, &context.client.cwd)?)
}

fn handle_env_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvListParams = context.parse_params()?;
    encode(supervisor(context)?.list_with(params.all))
}

fn handle_env_status(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvStatusParams = context.parse_params()?;
    encode(supervisor(context)?.status(&params, &context.client.session)?)
}

fn handle_env_inspect(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvInspectParams = context.parse_params()?;
    encode(supervisor(context)?.inspect(
        &params,
        &context.client.session,
        context.actor,
        &context.events,
    )?)
}

fn handle_env_exec(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvExecParams = context.parse_params()?;
    encode(supervisor(context)?.exec(
        &params,
        &context.client.session,
        context.actor,
        &context.events,
    )?)
}

fn handle_env_run(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvRunParams = context.parse_params()?;
    encode(supervisor(context)?.run(
        &params,
        &context.client.session,
        context.actor,
        &context.events,
    )?)
}

fn handle_env_checkpoint(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvCheckpointParams = context.parse_params()?;
    // The checkpoint's own record is written after this handler returns; the
    // node remembers where the log stood just before it.
    let checkpoint = crate::supervisor::CheckpointContext {
        kind: None,
        oplog_seq: Some(context.runtime.oplog().last_seq()),
        over_commands: false,
    };
    encode(supervisor(context)?.checkpoint_with(&params, &context.client.session, checkpoint)?)
}

fn handle_env_tree(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::EnvTreeParams = context.parse_params()?;
    encode(supervisor(context)?.tree(&params, &context.client.session)?)
}

fn handle_review_request(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::ReviewRequestParams = context.parse_params()?;
    encode(supervisor(context)?.review_request(&params, &context.client.session)?)
}

fn handle_credential_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let _: sysemble_api::CredentialListParams = context.parse_params()?;
    encode(supervisor(context)?.credential_list())
}

fn handle_credential_add(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::CredentialAddParams = context.parse_params()?;
    encode(supervisor(context)?.credential_add(&params)?)
}

fn handle_credential_rm(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::CredentialRmParams = context.parse_params()?;
    encode(supervisor(context)?.credential_rm(&params.name)?)
}

fn handle_credential_attach(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::CredentialAttachParams = context.parse_params()?;
    encode(supervisor(context)?.credential_attach(&params, &context.client.session)?)
}

fn handle_credential_detach(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::CredentialDetachParams = context.parse_params()?;
    let by_user = context.actor == Actor::User;
    encode(supervisor(context)?.credential_detach(&params, &context.client.session, by_user)?)
}

fn handle_review_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::ReviewListParams = context.parse_params()?;
    let reviews = supervisor(context)?
        .reviews()
        .list(params.state, params.env.as_deref());
    encode(sysemble_api::ReviewListResult { reviews })
}

fn handle_baseline_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let _: sysemble_api::BaselineListParams = context.parse_params()?;
    encode(supervisor(context)?.baseline_list())
}

fn handle_baseline_show(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::BaselineShowParams = context.parse_params()?;
    encode(supervisor(context)?.baseline_show(&params.name)?)
}

fn handle_baseline_result(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::BaselineResultParams = context.parse_params()?;
    encode(supervisor(context)?.baseline_result(&params.job)?)
}

fn handle_baseline_waive(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let _: sysemble_api::BaselineWaiveParams = context.parse_params()?;
    let _ = supervisor(context)?;
    Err(ApiError::internal(
        "a waiver goes through the waiver gate; it is never answered directly",
    ))
}

fn handle_review_pack(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::ReviewPackParams = context.parse_params()?;
    let pack = crate::review::pack::pack(supervisor(context)?, &params, &context.client.session)?;
    encode(sysemble_api::ReviewPackResult { pack })
}

fn handle_review_diff(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::ReviewDiffParams = context.parse_params()?;
    encode(crate::review::pack::start_diff(
        supervisor(context)?,
        &params,
        &context.client.session,
    )?)
}

fn handle_review_decide(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::ReviewDecideParams = context.parse_params()?;
    let record = supervisor(context)?.reviews().decide(
        &params.review,
        params.decision,
        params.note.clone(),
    )?;
    encode(sysemble_api::ReviewDecideResult {
        review: record.review,
        state: record.state,
    })
}

fn handle_summary(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let _: sysemble_api::SummaryParams = context.parse_params()?;
    encode(supervisor(context)?.summary())
}

fn handle_target_up(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetUpParams = context.parse_params()?;
    let supervisor = supervisor(context)?;
    let session = &context.client.session;
    if !context.by_the_user() {
        return encode(supervisor.target_up(&params, session)?);
    }
    // Asked by the user: asking is saying yes (design 0029 §3).
    let how = UpAs::Allowed {
        grant: OutboundGrant::asked_by_the_user(),
        definition: None,
    };
    match supervisor.target_up_as(&params, session, how)? {
        UpOutcome::Started(result) => encode(result),
        _ => Err(ApiError::internal("target.up answered without starting")),
    }
}

/// `env.forward` and `target.forward`, past the gate.
fn forward(context: &RequestContext<'_>, asked: Asked<'_>) -> Result<Value, ApiError> {
    let by = if context.by_the_user() {
        ForwardBy::User
    } else {
        ForwardBy::Agent
    };
    encode(supervisor(context)?.forward(asked, &context.client.session, by)?)
}

fn handle_env_forward(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::EnvForwardParams = context.parse_params()?;
    forward(context, Asked::from(&params))
}

fn handle_target_forward(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetForwardParams = context.parse_params()?;
    forward(context, Asked::from(&params))
}

fn handle_forward_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::ForwardListParams = context.parse_params()?;
    encode(supervisor(context)?.forward_list(&params, &context.client.session)?)
}

fn handle_target_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetListParams = context.parse_params()?;
    encode(supervisor(context)?.target_list(&params, &context.client.session)?)
}

fn handle_target_link(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetLinkParams = context.parse_params()?;
    encode(supervisor(context)?.target_link(&params, &context.client.session)?)
}

fn handle_target_fault(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetFaultParams = context.parse_params()?;
    encode(supervisor(context)?.target_fault(&params, &context.client.session)?)
}

fn handle_net_create(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::NetCreateParams = context.parse_params()?;
    encode(supervisor(context)?.net_create(&params, &context.client.session)?)
}

fn handle_net_rm(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::NetRmParams = context.parse_params()?;
    encode(supervisor(context)?.net_rm(&params, &context.client.session)?)
}

fn handle_net_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::NetListParams = context.parse_params()?;
    encode(supervisor(context)?.net_list(&params, &context.client.session)?)
}

fn handle_target_status(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetQueryParams = context.parse_params()?;
    encode(supervisor(context)?.target_status(&params, &context.client.session)?)
}

fn handle_target_down(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetDownParams = context.parse_params()?;
    encode(supervisor(context)?.target_down(&params, &context.client.session)?)
}

fn handle_target_serial(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetSerialParams = context.parse_params()?;
    encode(supervisor(context)?.target_serial(&params, &context.client.session)?)
}

fn handle_target_ui(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetQueryParams = context.parse_params()?;
    encode(supervisor(context)?.target_ui(&params, &context.client.session)?)
}

fn handle_target_frame(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetFrameParams = context.parse_params()?;
    encode(supervisor(context)?.target_frame(&params, &context.client.session)?)
}

fn handle_env_frame(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::EnvFrameParams = context.parse_params()?;
    encode(supervisor(context)?.env_frame(&params, &context.client.session)?)
}

fn handle_target_display(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetDisplayParams = context.parse_params()?;
    encode(supervisor(context)?.target_display(&params, &context.client.session)?)
}

fn handle_env_window(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::EnvWindowParams = context.parse_params()?;
    encode(supervisor(context)?.env_window(&params, context.client.answer_lang())?)
}

fn handle_target_window(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetWindowParams = context.parse_params()?;
    encode(supervisor(context)?.target_window(&params, context.client.answer_lang())?)
}

fn handle_env_suspend(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::EnvSuspendParams = context.parse_params()?;
    encode(supervisor(context)?.env_suspend(&params)?)
}

fn handle_target_suspend(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetSuspendParams = context.parse_params()?;
    encode(supervisor(context)?.target_suspend(&params)?)
}

fn handle_target_input(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetInputParams = context.parse_params()?;
    encode(supervisor(context)?.target_input(&params, &context.client.session, &context.events)?)
}

fn handle_target_exec(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetExecParams = context.parse_params()?;
    encode(supervisor(context)?.target_exec(&params, &context.client.session)?)
}

fn handle_target_copy(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetCopyParams = context.parse_params()?;
    encode(supervisor(context)?.target_copy(&params, &context.client.session)?)
}

fn handle_target_checkpoint(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetQueryParams = context.parse_params()?;
    encode(supervisor(context)?.target_checkpoint(&params, &context.client.session)?)
}

fn handle_target_restore(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetRestoreParams = context.parse_params()?;
    encode(supervisor(context)?.target_restore(&params, &context.client.session)?)
}

fn handle_target_diff(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetDiffParams = context.parse_params()?;
    encode(supervisor(context)?.target_diff(&params, &context.client.session)?)
}

fn handle_check_run(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::CheckRunParams = context.parse_params()?;
    encode(supervisor(context)?.check_run(&params, &context.client.session)?)
}

fn handle_audit_run(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::AuditRunParams = context.parse_params()?;
    encode(supervisor(context)?.audit_run(&params, &context.client.session)?)
}

fn handle_audit_rules(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let _: sysemble_api::AuditRulesParams = context.parse_params()?;
    let lang = context.client.answer_lang();
    encode(sysemble_api::AuditRulesResult::in_language(lang))
}

fn handle_verify_run(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::VerifyRunParams = context.parse_params()?;
    encode(supervisor(context)?.verify_run(&params, &context.client.session)?)
}

fn handle_bisect_run(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::BisectRunParams = context.parse_params()?;
    let actor = context.client.actor();
    encode(supervisor(context)?.bisect_run(&params, &context.client.session, actor)?)
}

fn handle_verify_compare(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::VerifyCompareParams = context.parse_params()?;
    encode(supervisor(context)?.verify_compare(&params, &context.client.session)?)
}

fn handle_verify_probe(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::VerifyProbeParams = context.parse_params()?;
    encode(supervisor(context)?.verify_probe(&params, &context.client.session)?)
}

fn handle_claim_add(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::ClaimAddParams = context.parse_params()?;
    let actor = context.actor;
    encode(supervisor(context)?.claim_add(&params, &context.client.session, actor)?)
}

fn handle_claim_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::ClaimListParams = context.parse_params()?;
    encode(supervisor(context)?.claim_list(&params, &context.client.session)?)
}

fn handle_claim_withdraw(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::ClaimWithdrawParams = context.parse_params()?;
    let actor = context.actor;
    encode(supervisor(context)?.claim_withdraw(&params, &context.client.session, actor)?)
}

fn handle_check_confirm(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::CheckConfirmParams = context.parse_params()?;
    let actor = context.actor;
    encode(supervisor(context)?.check_confirm(&params, &context.client.session, actor)?)
}

fn handle_check_status(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::CheckStatusParams = context.parse_params()?;
    encode(supervisor(context)?.check_status(&params, &context.client.session)?)
}

fn handle_check_show(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::CheckShowParams = context.parse_params()?;
    encode(supervisor(context)?.check_show(&params, &context.client.session)?)
}

fn handle_evidence_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::EvidenceListParams = context.parse_params()?;
    if let Some(verdict) = params.verdict.as_deref() {
        if !matches!(verdict, "pass" | "fail" | "inconclusive") {
            return Err(ApiError::invalid(format!(
                "verdict must be pass, fail or inconclusive, got `{verdict}`"
            )));
        }
    }
    let filtered = params.workspace.is_some()
        || params.verdict.is_some()
        || params.image.is_some()
        || params.check.is_some()
        || params.job.is_some()
        || params.since.is_some()
        || params.until.is_some()
        || params.limit.is_some();
    let mut evidence = if filtered {
        supervisor(context)?
            .evidence()
            .list_filtered(context.runtime.oplog(), &params)?
    } else {
        supervisor(context)?
            .evidence()
            .list(context.runtime.oplog())?
    };
    supervisor(context)?.with_pairs(&mut evidence.evidence);
    encode(evidence)
}

fn handle_evidence_get(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::EvidenceGetParams = context.parse_params()?;
    let mut found = supervisor(context)?
        .evidence()
        .get(context.runtime.oplog(), &params.id)?;
    found.pair = supervisor(context)?.evidence_pair(&found.manifest.workspace, &params.id);
    encode(found)
}

fn handle_evidence_verify(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::EvidenceVerifyParams = context.parse_params()?;
    encode(
        supervisor(context)?
            .evidence()
            .verify(context.runtime.oplog(), params.id.as_deref())?,
    )
}

fn handle_target_wait(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::TargetWaitParams = context.parse_params()?;
    encode(supervisor(context)?.target_wait(&params, &context.client.session, &context.events)?)
}

fn handle_env_diff(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::EnvDiffParams = context.parse_params()?;
    encode(crate::diff::start(
        supervisor(context)?,
        &params,
        &context.client.session,
    )?)
}

fn handle_env_checkpoints(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvCheckpointsParams = context.parse_params()?;
    encode(supervisor(context)?.checkpoints(&params, &context.client.session)?)
}

fn handle_env_restore(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvRestoreParams = context.parse_params()?;
    encode(supervisor(context)?.restore(&params, &context.client.session)?)
}

fn handle_env_reset(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvResetParams = context.parse_params()?;
    encode(supervisor(context)?.reset(&params, &context.client.session)?)
}

fn handle_env_down(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvDownParams = context.parse_params()?;
    encode(supervisor(context)?.down(&params, &context.client.session)?)
}

fn handle_env_rm(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvRmParams = context.parse_params()?;
    encode(supervisor(context)?.rm(&params, &context.client.session)?)
}

fn handle_env_finish(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvFinishParams = context.parse_params()?;
    encode(supervisor(context)?.finish(&params, &context.client.session)?)
}

fn handle_env_takeover(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EnvTakeoverParams = context.parse_params()?;
    encode(supervisor(context)?.takeover(&params, &context.client.session)?)
}

fn handle_env_handback(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: sysemble_api::EnvHandbackParams = context.parse_params()?;
    encode(supervisor(context)?.handback(&params, &context.client.session)?)
}

fn handle_job_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let _: JobListParams = context.parse_params()?;
    let supervisor = supervisor(context)?;
    encode(supervisor.jobs.list(None))
}

fn handle_job_status(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: JobStatusParams = context.parse_params()?;
    let supervisor = supervisor(context)?;
    let _reservation = supervisor.job_shared(&params.job, "job.status")?;
    encode(supervisor.jobs.status(&params.job, supervisor)?)
}

fn handle_job_logs(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: JobLogsParams = context.parse_params()?;
    let supervisor = supervisor(context)?;
    let _reservation = supervisor.job_shared(&params.job, "job.logs")?;
    encode(supervisor.jobs.logs(&params.job, params.tail, supervisor)?)
}

fn handle_job_wait(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: JobWaitParams = context.parse_params()?;
    let supervisor = supervisor(context)?;
    let _reservation = supervisor.job_shared(&params.job, "job.wait")?;
    encode(supervisor.jobs.wait(
        &params.job,
        std::time::Duration::from_secs(params.timeout_s),
        supervisor,
    )?)
}

fn handle_job_cancel(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: JobCancelParams = context.parse_params()?;
    let supervisor = supervisor(context)?;
    encode(supervisor.cancel_job(&params.job)?)
}

fn handle_doctor(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let _: DoctorParams = context.parse_params()?;
    let supervisor = context.runtime.supervisor().cloned();
    encode(crate::doctor::run(
        context.runtime.home(),
        supervisor,
        crate::doctor::DoctorOptions {
            for_the_user: context.by_the_user(),
            ..Default::default()
        },
    ))
}

fn handle_gc(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: GcParams = context.parse_params()?;
    encode(crate::gc::run(
        context.runtime,
        params,
        context.by_the_user(),
    )?)
}

fn handle_unimplemented(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    // Params were already validated by the dispatcher; do not touch them.
    Err(ApiError::internal(format!(
        "not implemented in this build: {}",
        context.method
    )))
}

/// Whether a request is written to the operation log. Revised K4/K11 derive
/// this from the single read-only set in the registry; unknown methods are
/// recorded (they at least reached dispatch).
pub(crate) fn should_record(method: &str) -> bool {
    find(method).is_none_or(|spec| !spec.read_only)
}

/// The workspace a request targets, used by the control hook. The params field
/// comes from the registry (`target_param`); methods without one, such as the
/// job methods, need the supervisor to resolve a target and are left to a
/// later round.
fn control_target(spec: &MethodSpec, params: &Value) -> Option<String> {
    spec.target_param
        .and_then(|field| params.get(field))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Resolve every workspace a non-read-only method can affect. The handler
/// still does its own resolution; this is only the control-hook target set.
fn control_targets(
    spec: &MethodSpec,
    params: &Value,
    session: &str,
    cwd: &str,
    runtime: &Runtime,
) -> Vec<String> {
    if spec.name == "job.cancel" {
        return params
            .get("job")
            .and_then(Value::as_str)
            .and_then(|job| runtime.supervisor().and_then(|s| s.job_env(job)))
            .into_iter()
            .collect();
    }
    // `env.finish` is the documented exception (K16): it evaluates each
    // workspace itself and reports `skipped` for user-controlled ones.
    if spec.name == "env.finish" {
        return Vec::new();
    }
    let Some(field) = spec.target_param else {
        return Vec::new();
    };
    if let Some(target) = params.get(field).and_then(Value::as_str) {
        return vec![target.to_string()];
    }
    if spec.name == "env.up" {
        let repo = params
            .get("repo")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                let name = params.get("name").and_then(Value::as_str);
                name.map(|_| cwd.to_string())
            })
            .unwrap_or_else(|| cwd.to_string());
        return vec![crate::names::resolve_name(
            None,
            std::path::Path::new(&repo),
        )];
    }
    runtime
        .supervisor()
        .and_then(|supervisor| supervisor.resolve(None, session).ok())
        .into_iter()
        .collect()
}

fn record_target(spec: Option<&MethodSpec>, params: &Value) -> String {
    if let Some(target) = spec.and_then(|spec| super::installs::target(spec.name, params)) {
        return target;
    }
    let from_spec = spec.and_then(|spec| control_target(spec, params));
    let from_unknown = if spec.is_none() {
        params
            .get("env")
            .or_else(|| params.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string)
    } else {
        None
    };
    from_spec
        .or(from_unknown)
        .or_else(|| {
            params
                .get("job")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        // What an export is about is the evidence it names.
        .or_else(|| {
            spec.filter(|spec| spec.name == crate::bundle::sign::EXPORT_METHOD)
                .and_then(|_| params.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// A one-line, non-sensitive summary. Command output is never included and
/// script content is never included. Truncated to 200 characters (K11).
pub(crate) fn summarize(method: &str, params: &Value) -> String {
    if let Some(sentence) = super::installs::sentence(method, params) {
        return sentence.chars().take(200).collect();
    }
    let short = method.rsplit('.').next().unwrap_or(method);
    let detail = match method {
        "env.up" => params
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| params.get("repo").and_then(Value::as_str))
            .map(str::to_string),
        "env.exec" | "target.exec" => params.get("argv").and_then(Value::as_array).map(|argv| {
            argv.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        }),
        "env.run" => params
            .get("origin")
            .and_then(Value::as_str)
            .map(str::to_string),
        "env.checkpoint" => params
            .get("label")
            .and_then(Value::as_str)
            .map(str::to_string),
        "env.restore" | "target.restore" => params
            .get("checkpoint")
            .and_then(Value::as_str)
            .map(str::to_string),
        "env.diff" | "target.diff" => params
            .get("from")
            .and_then(Value::as_str)
            .map(str::to_string),
        "check.run" | "verify.run" => params
            .get("file")
            .and_then(Value::as_str)
            .map(str::to_string),
        "audit.run" => params
            .get("image")
            .and_then(Value::as_str)
            .map(str::to_string),
        "env.finish" => params.get("keep").and_then(Value::as_array).map(|keep| {
            keep.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(",")
        }),
        // The record of the user opening or closing a window: which target's,
        // what was asked, and full screen when it was named.
        "verify.compare" => {
            let said: Vec<&str> = ["check", "base", "head"]
                .iter()
                .filter_map(|field| params.get(*field).and_then(Value::as_str))
                .collect();
            Some(said.join(" "))
        }
        "verify.probe" => {
            let said: Vec<&str> = ["check", "defect"]
                .iter()
                .filter_map(|field| params.get(*field).and_then(Value::as_str))
                .collect();
            Some(said.join(" "))
        }
        "claim.add" => params
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_string),
        "claim.withdraw" => params.get("id").and_then(Value::as_str).map(str::to_string),
        "check.confirm" => params
            .get("path")
            .and_then(Value::as_str)
            .map(str::to_string),
        "env.window" | "target.window" => {
            let name = params.get("name").and_then(Value::as_str);
            let action = params.get("action").and_then(Value::as_str);
            let fullscreen = match params.get("fullscreen").and_then(Value::as_bool) {
                Some(true) => Some("fullscreen on"),
                Some(false) => Some("fullscreen off"),
                None => None,
            };
            let said: Vec<&str> = [name, action, fullscreen].into_iter().flatten().collect();
            Some(said.join(" "))
        }
        "evidence.export" => params.get("id").and_then(Value::as_str).map(str::to_string),
        "env.forward" | "target.forward" => return forward_summary(params, None),
        // Which target's, and what was asked, as a sentence.
        "env.suspend" | "target.suspend" => {
            let asked = match params.get("action").and_then(Value::as_str) {
                Some("suspend") => crate::i18n::tr("挂起（连同内存）"),
                Some("resume") => crate::i18n::tr("继续运行"),
                Some("discard") => crate::i18n::tr("丢弃挂起的内存"),
                _ => "",
            };
            let name = params.get("name").and_then(Value::as_str);
            let said: Vec<&str> = name.into_iter().chain([asked]).collect();
            Some(said.join(" ").trim().to_string())
        }
        "history.query" => {
            let env = params.get("env").and_then(Value::as_str);
            let method = params.get("method").and_then(Value::as_str);
            match (env, method) {
                (Some(env), Some(method)) => Some(format!("env={env} method={method}")),
                (Some(env), None) => Some(format!("env={env}")),
                (None, Some(method)) => Some(format!("method={method}")),
                (None, None) => None,
            }
        }
        "image.export" | "image.import" | "checkpoint.export" | "checkpoint.import"
        | "state.rm" | "verify.replay" => super::portable::summary(params),
        _ => params
            .get("env")
            .and_then(Value::as_str)
            .or_else(|| params.get("job").and_then(Value::as_str))
            .map(str::to_string),
    };
    let text = match detail {
        Some(detail) if !detail.is_empty() => format!("{short}: {detail}"),
        _ => short.to_string(),
    };
    text.chars().take(200).collect()
}

/// The record of opening or closing a forward: which target's, and the two
/// ports. `opened`: the forward itself, once there is one.
fn forward_summary(params: &Value, opened: Option<&Value>) -> String {
    let port = |field: &str| {
        opened
            .and_then(|forward| forward.get(field))
            .or_else(|| params.get(field))
            .and_then(Value::as_u64)
    };
    let mut text = "forward:".to_string();
    let name = opened
        .and_then(|forward| forward.get("target"))
        .or_else(|| params.get("name"))
        .and_then(Value::as_str);
    for word in [params.get("action").and_then(Value::as_str), name]
        .into_iter()
        .flatten()
    {
        text.push(' ');
        text.push_str(word);
    }
    let host = port("host_port").unwrap_or(0);
    text.push_str(&format!(" {}:{host}", sysemble_api::FORWARD_HOST));
    if let Some(guest) = port("guest_port") {
        text.push_str(&format!(" -> {guest}"));
    }
    text.chars().take(200).collect()
}

fn job_of(outcome: &Result<Value, ApiError>) -> Option<String> {
    outcome
        .as_ref()
        .ok()
        .and_then(|value| value.get("job"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn normalize_params(params: &Value) -> Result<Value, ApiError> {
    match params {
        Value::Null => Ok(json!({})),
        Value::Object(_) => Ok(params.clone()),
        other => Err(ApiError::invalid(format!(
            "params: expected a JSON object, found {}",
            json_type(other)
        ))),
    }
}

fn json_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Dispatch one raw request. Returns the request id (when recoverable) and
/// the typed result or error. Events are written through `events`.
pub(crate) fn dispatch(
    runtime: &Runtime,
    raw: Value,
    events: EventSink,
) -> (Option<String>, Result<Value, ApiError>) {
    let id = raw.get("id").and_then(Value::as_str).map(str::to_string);

    // An envelope that is refused here never reaches `dispatch_request`;
    // its error can quote what was sent, so it passes the masking too.
    if let Err(error) = check_protocol_version(&raw) {
        return (id, masked(runtime.masker().as_ref(), Err(error)));
    }

    let request: Request = match serde_json::from_value(raw) {
        Ok(request) => request,
        Err(error) => {
            let error = ApiError::invalid(format!("request: {error}"));
            return (id, masked(runtime.masker().as_ref(), Err(error)));
        }
    };
    let actor = runtime.socket_actor(&request.client);
    dispatch_request(runtime, request, actor, Origin::Socket, events)
}

/// The shared dispatch path after envelope parsing. The socket calls it with
/// the actor derived from the trust setting; the in-process entry calls it with
/// an explicit `user`/`system` identity.
pub(crate) fn dispatch_request(
    runtime: &Runtime,
    request: Request,
    actor: Actor,
    origin: Origin,
    events: EventSink,
) -> (Option<String>, Result<Value, ApiError>) {
    let id = Some(request.id.clone());
    let started = Instant::now();
    let params = request.params.clone();
    let spec = find(&request.method);
    // Everything written for people while this request is handled is in the
    // caller's language (protocol 8; unstated means Chinese).
    let _answer = crate::i18n::answer_in(request.client.answer_lang());

    let outcome: Result<Value, ApiError> = (|| {
        let Some(spec) = spec else {
            return Err(ApiError::invalid(format!(
                "unknown method `{}`; known methods: {}",
                request.method,
                METHODS
                    .iter()
                    .map(|method| method.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        };

        // Readiness gate (contract K3): only `hello` works before the
        // recovery inventory has finished.
        if spec.name != "hello" && !runtime.ready() {
            return Err(ApiError::new(
                ErrorCode::SysembleNotReady,
                "runtime is not ready: the recovery inventory has not finished",
            )
            .with_next("poll `hello` until `ready` is true, then retry"));
        }

        let params = normalize_params(&params)?;

        // M4 contract Q3: a user's decision comes only from the app itself.
        // Judged by where the request came in, before the control hook and
        // whatever the request says about its actor.
        if spec.requires_user && origin == Origin::Socket {
            return Err(crate::control::user_only(spec.name).into());
        }

        // K16: resolve the workspace target before the control hook, so an
        // omitted selector cannot bypass `SYSEMBLE_USER_IN_CONTROL`.
        let targets = control_targets(
            spec,
            &params,
            &request.client.session,
            &request.client.cwd,
            runtime,
        );
        if targets.is_empty() {
            if let Some(error) = check_control(spec, actor, None, runtime.ownership()) {
                return Err(error.into());
            }
        } else {
            for target in &targets {
                if let Some(error) = check_control(spec, actor, Some(target), runtime.ownership()) {
                    return Err(error.into());
                }
            }
        }

        let problems = sysemble_api::validate::check_params(spec, &params);
        if !problems.is_empty() {
            return Err(ApiError::invalid(problems.join("; ")));
        }

        // M4 contract Q4: an agent's request on a gate that is on waits for
        // the user, after every check it would have made anyway.
        if origin == Origin::Socket {
            if let Some(held) =
                super::approvals::intercept(runtime, spec, &params, &request.client)?
            {
                return Err(held);
            }
        }

        let Some(handler) = runtime.handler(spec.name) else {
            return Err(ApiError::internal(format!(
                "no handler registered for method `{}`",
                spec.name
            )));
        };

        let mut context = RequestContext {
            runtime,
            method: spec.name,
            params,
            client: &request.client,
            actor,
            events,
            origin,
        };
        handler(&mut context)
    })();

    let duration = started.elapsed();
    let mut summary = summarize(&request.method, &params);
    if let Ok(value) = &outcome {
        if request.method == "gc" {
            summary = crate::gc::summary(value);
        } else if request.method == crate::bundle::sign::EXPORT_METHOD {
            // Which files left: signing later looks for this very manifest.
            let what = match value["manifest_sha256"].as_str() {
                Some(sha256) => crate::bundle::sign::export_mark(sha256),
                None => value["format"].as_str().unwrap_or("").to_string(),
            };
            summary = format!("{summary} -> {what}");
        } else if let Some(more) = super::installs::outcome(&request.method, value) {
            summary = format!("{summary}{more}");
        } else if let Some(checkpoint) = value.get("checkpoint").and_then(Value::as_str) {
            summary = format!("{summary} -> {checkpoint}");
        } else if let Some(forward) = value.get("forward") {
            // The port the system assigned, too.
            summary = forward_summary(&params, Some(forward));
            if value.get("changed") == Some(&json!(false)) {
                summary.push_str(" (open already)");
            }
        }
    }
    let mut params_for_record = match &params {
        Value::Null => json!({}),
        other => other.clone(),
    };
    // The one exception to K11: a credential's value leaves no digest
    // behind either (M4 contract Q7 item 1).
    if request.method == "credential.add" {
        if let Some(object) = params_for_record.as_object_mut() {
            object.remove("value");
        }
    }
    // What the tool writes down passes the masking too (Q7 item 4).
    let masker = runtime.masker();
    if let Some(masker) = &masker {
        summary = masker.mask_str(&summary).into_owned();
    }
    if should_record(&request.method) {
        let entry = OplogEntry {
            session: request.client.session.clone(),
            actor,
            method: request.method.clone(),
            target: record_target(spec, &params_for_record),
            params_sha256: params_sha256(&params_for_record),
            summary,
            result: match &outcome {
                Ok(_) => "ok".to_string(),
                Err(error) => error.code.as_str().to_string(),
            },
            duration_ms: duration.as_millis() as u64,
            job: job_of(&outcome),
        };
        if let Err(error) = runtime.oplog().append(entry) {
            eprintln!("sysemble-runtime: cannot append to the operation log: {error}");
            return (
                id,
                Err(ApiError::internal(format!(
                    "cannot append to the operation log before replying: {error}"
                ))),
            );
        }
    }

    // The answer's exit (Q7 item 4): before it leaves for a socket or the
    // app.
    (id, masked(masker.as_ref(), outcome))
}

/// Every string of an answer or an error, keys included, masked.
fn masked(
    masker: Option<&std::sync::Arc<crate::credential::mask::Masker>>,
    outcome: Result<Value, ApiError>,
) -> Result<Value, ApiError> {
    let Some(masker) = masker else {
        return outcome;
    };
    match outcome {
        Ok(mut value) => {
            masker.mask_value(&mut value);
            Ok(value)
        }
        Err(mut error) => {
            error.message = masker.mask_str(&error.message).into_owned();
            error.next = error.next.map(|next| masker.mask_str(&next).into_owned());
            if let Some(details) = error.details.as_mut() {
                masker.mask_value(details);
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exempt_methods_are_not_recorded() {
        for spec in METHODS {
            assert_eq!(
                should_record(spec.name),
                !spec.read_only,
                "{}: recording must follow read_only",
                spec.name
            );
        }
        assert!(should_record("unknown.method"));
    }

    #[test]
    fn summaries_do_not_include_script_or_output() {
        let params = json!({
            "env": "dev",
            "script": "#!/bin/sh\necho secret\n",
            "origin": "script.sh"
        });
        let summary = summarize("env.run", &params);
        assert_eq!(summary, "run: script.sh");
        assert!(!summary.contains("secret"));

        let long = json!({"argv": (0..300).map(|index| format!("arg{index}")).collect::<Vec<_>>()});
        let summary = summarize("env.exec", &long);
        assert_eq!(summary.chars().count(), 200);
    }

    #[test]
    fn the_summary_of_a_window_method_says_what_was_asked() {
        for (method, params, expected) in [
            (
                "env.window",
                json!({"env": "dev", "action": "open"}),
                "window: open",
            ),
            (
                "env.window",
                json!({"env": "dev", "action": "open", "fullscreen": false}),
                "window: open fullscreen off",
            ),
            (
                "target.window",
                json!({"env": "dev", "name": "t1", "action": "open", "fullscreen": true}),
                "window: t1 open fullscreen on",
            ),
            (
                "target.window",
                json!({"env": "dev", "action": "close"}),
                "window: close",
            ),
            // Refused requests are recorded too, whatever they hold.
            ("env.window", json!([1]), "window"),
        ] {
            assert_eq!(summarize(method, &params), expected, "{method} {params}");
        }
    }

    /// MV contract 2.1 item 4, rows 0 to 2, in their order.
    #[test]
    fn window_methods_check_the_shape_then_who_asks_then_the_parameters() {
        use sysemble_api::i18n::has_chinese;

        let home = std::env::temp_dir().join(format!("sysemble-window-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let handle = crate::server::start_runtime(
            crate::server::RuntimeConfig::new(&home)
                .with_ready(true)
                .with_trust_client_actor(true),
        )
        .expect("start runtime");
        let ask = |method: &str, params: Value, actor: Actor, origin: Origin| {
            let client = Client::new("0.0.1", "s", "a", "/tmp")
                .with_actor(actor)
                .with_lang(sysemble_api::Lang::En);
            let request = Request::new("w1", method, params, client);
            let error = dispatch_request(
                handle.runtime(),
                request,
                actor,
                origin,
                EventSink::discard("w1"),
            )
            .1
            .expect_err("refused");
            assert!(!has_chinese(&error.message), "{error:?}");
            assert!(
                !has_chinese(error.next.as_deref().unwrap_or("")),
                "{error:?}"
            );
            error.code
        };
        let nobody_else = [
            (Actor::User, Origin::Socket),
            (Actor::Agent, Origin::Socket),
            (Actor::Agent, Origin::InProcess),
        ];
        for method in ["env.window", "target.window"] {
            let good = json!({"env": "dev", "action": "open"});
            let bad = json!({"env": "dev", "action": "close", "fullscreen": true});
            for (actor, origin) in nobody_else {
                // Row 0 comes before who asks; row 1 before the parameters.
                assert_eq!(
                    ask(method, json!(["dev"]), actor, origin),
                    ErrorCode::SysembleInvalidArgument
                );
                for params in [&good, &bad] {
                    assert_eq!(
                        ask(method, params.clone(), actor, origin),
                        ErrorCode::SysembleUserInControl,
                        "{method} {params} {actor:?} {origin:?}"
                    );
                }
            }
            let user = |params| ask(method, params, Actor::User, Origin::InProcess);
            assert_eq!(user(json!("dev")), ErrorCode::SysembleInvalidArgument);
            assert_eq!(user(bad), ErrorCode::SysembleInvalidArgument);
            // Past every check: this runtime has no supervisor to ask.
            assert_eq!(user(good), ErrorCode::SysembleInternal);
        }
        drop(handle);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn control_target_reads_the_registry_selector() {
        let up = find("env.up").unwrap();
        assert_eq!(
            control_target(up, &json!({"name": "dev"})),
            Some("dev".to_string())
        );
        let exec = find("env.exec").unwrap();
        assert_eq!(
            control_target(exec, &json!({"env": "dev"})),
            Some("dev".to_string())
        );
        let list = find("env.list").unwrap();
        assert_eq!(control_target(list, &json!({})), None);
        let cancel = find("job.cancel").unwrap();
        assert_eq!(control_target(cancel, &json!({"job": "j0123456789"})), None);
    }

    #[test]
    fn every_registered_method_has_a_handler() {
        let handlers = build_handlers();
        for spec in METHODS {
            assert!(
                handlers.contains_key(spec.name),
                "{} has no handler",
                spec.name
            );
        }
        assert_eq!(handlers.len(), METHODS.len());
    }
}
