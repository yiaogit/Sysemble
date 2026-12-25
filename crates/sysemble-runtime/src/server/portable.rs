//! Handlers of what can be carried to another machine (design 0034).

use serde_json::Value;
use sysemble_api::{
    ApiError, CheckpointExportParams, CheckpointImportParams, ImageExportParams, ImageImportParams,
    StateListParams, StateRmParams, VerifyReplayParams,
};

use super::dispatch::{encode, supervisor, RequestContext};

pub(crate) fn handle_image_export(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: ImageExportParams = context.parse_params()?;
    let client = context.client;
    encode(supervisor(context)?.image_export(&params, &client.session, &client.cwd)?)
}

pub(crate) fn handle_image_import(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: ImageImportParams = context.parse_params()?;
    let client = context.client;
    encode(supervisor(context)?.image_import(&params, &client.session, &client.cwd)?)
}

pub(crate) fn handle_checkpoint_export(
    context: &mut RequestContext<'_>,
) -> Result<Value, ApiError> {
    let params: CheckpointExportParams = context.parse_params()?;
    let client = context.client;
    encode(supervisor(context)?.checkpoint_export(&params, &client.session, &client.cwd)?)
}

pub(crate) fn handle_checkpoint_import(
    context: &mut RequestContext<'_>,
) -> Result<Value, ApiError> {
    let params: CheckpointImportParams = context.parse_params()?;
    let client = context.client;
    encode(supervisor(context)?.checkpoint_import(&params, &client.session, &client.cwd)?)
}

pub(crate) fn handle_state_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let _: StateListParams = context.parse_params()?;
    encode(supervisor(context)?.state_list())
}

pub(crate) fn handle_state_rm(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: StateRmParams = context.parse_params()?;
    encode(supervisor(context)?.state_rm(&params)?)
}

pub(crate) fn handle_verify_replay(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let params: VerifyReplayParams = context.parse_params()?;
    let client = context.client;
    encode(supervisor(context)?.verify_replay(&params, &client.session, &client.cwd)?)
}

/// What the history says of one of these requests: what it was about and,
/// for an export, where it went.
pub(crate) fn summary(params: &Value) -> Option<String> {
    let text = |field: &str| params.get(field).and_then(Value::as_str);
    let what = match (text("env"), text("checkpoint")) {
        (Some(env), Some(checkpoint)) => Some(format!("{env}:{checkpoint}")),
        (None, Some(checkpoint)) => Some(checkpoint.to_string()),
        _ => None,
    }
    .or_else(|| {
        let bundle = text("bundle")?;
        Some(format!("{bundle} on {}", text("state").unwrap_or("?")))
    })
    .or_else(|| {
        text("image")
            .or(text("file"))
            .or(text("state"))
            .map(str::to_string)
    })?;
    Some(match text("out") {
        Some(out) => format!("{what} to {out}"),
        None => what,
    })
}
