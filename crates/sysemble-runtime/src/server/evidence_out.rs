//! The handlers of `evidence.export` and `evidence.sign` (design 0032),
//! what runs once signing is approved, and `evidence.sbom_diff` (design
//! 0036).

use std::path::Path;
use std::sync::Arc;

use serde_json::Value;
use sysemble_api::{
    Actor, ApiError, EvidenceExportParams, EvidenceSignParams, EvidenceSignResult, Gate,
};

use super::dispatch::{encode, supervisor, RequestContext};
use super::event::EventSink;
use crate::approval::{approval_required, Held, HeldDecision};
use crate::bundle::sign::{self, SIGN_METHOD};
use crate::bundle::{export, Sources};
use crate::oplog::OplogEntry;
use crate::supervisor::Supervisor;

pub(crate) fn handle_evidence_export(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EvidenceExportParams = super::approvals::parse(&context.params)?;
    let supervisor = supervisor(context)?;
    let runtime = context.runtime;
    let ask = |method: &str, params: Value| -> Option<Value> {
        let spec = sysemble_api::find(method)?;
        let handler = runtime.handler(spec.name)?;
        handler(&mut RequestContext {
            runtime,
            method: spec.name,
            params,
            client: context.client,
            actor: context.actor,
            origin: context.origin,
            events: EventSink::discard("evidence-export"),
        })
        .ok()
    };
    encode(export(
        &Sources {
            home: runtime.home(),
            store: supervisor.evidence(),
            oplog: runtime.oplog(),
            masker: runtime.masker(),
            ask: &ask,
        },
        &params,
        Path::new(&context.client.cwd),
        context.client.answer_lang().into(),
    )?)
}

/// Signing is never answered directly, whoever asks: it waits for the
/// decision like the other grants, and approving it needs the device
/// owner.
pub(crate) fn handle_evidence_sign(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: EvidenceSignParams = super::approvals::parse(&context.params)?;
    let supervisor = supervisor(context)?;
    let order = sign::plan(
        context.runtime.oplog(),
        &params,
        Path::new(&context.client.cwd),
    )?;
    let held = Held::new(
        Gate::EvidenceSign,
        SIGN_METHOD,
        encode(&order)?,
        context.client,
        order.summary(),
        context.runtime.policy().state().approval_timeout_s,
    );
    let job = supervisor
        .jobs
        .hold(SIGN_METHOD, None, &context.client.session, held)?;
    Err(approval_required(&job, Gate::EvidenceSign))
}

/// Run an approved signing in the job that held it.
pub(crate) fn let_go(
    supervisor: &Arc<Supervisor>,
    job: &str,
    held: &Held,
    decision: HeldDecision,
) -> Result<(), ApiError> {
    let order = sign::order_of(&held.params)?;
    let runner = Arc::clone(supervisor);
    let session = held.session.clone();
    supervisor
        .jobs
        .start_held_call(job, decision, move |context| {
            let started = std::time::Instant::now();
            let oplog = runner.oplog()?;
            let signed = sign::carry_out(runner.home(), oplog, &order, &|| context.cancelled());
            // The decision has its row; what came of it gets one too.
            oplog
                .append(OplogEntry {
                    session,
                    actor: Actor::User,
                    method: SIGN_METHOD.to_string(),
                    target: order.evidence.clone(),
                    params_sha256: order.manifest_sha256.clone(),
                    summary: format!("sign: {} key={}", order.evidence, order.key_fingerprint),
                    result: match &signed {
                        Ok(_) => "ok".to_string(),
                        Err(error) => error.code.as_str().to_string(),
                    },
                    duration_ms: started.elapsed().as_millis() as u64,
                    job: Some(context.job.clone()),
                })
                .map_err(|error| {
                    ApiError::internal(format!("cannot append to the operation log: {error}"))
                })?;
            encode::<EvidenceSignResult>(signed?)
        })
        .map(|_| ())
}

pub(crate) fn handle_evidence_sbom_diff(
    context: &mut RequestContext<'_>,
) -> Result<Value, ApiError> {
    let params: sysemble_api::EvidenceSbomDiffParams = super::approvals::parse(&context.params)?;
    encode(crate::inventory::diff::sbom_diff(
        supervisor(context)?.evidence(),
        context.runtime.oplog(),
        &params,
    )?)
}
