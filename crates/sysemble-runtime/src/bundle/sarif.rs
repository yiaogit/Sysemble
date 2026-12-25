//! `results.sarif`: SARIF 2.1.0 for a check that carries
//! `security_baseline`. The check is the rule; each failed step is a result.

use serde_json::{json, Value};
use sysemble_api::{ApiError, StepRecord, Verdict};

use super::junit::step_name;
use super::words::wire;
use super::Facts;

/// Where the finding is: the machine's state and, when the step names one,
/// the path in it.
fn location(facts: &Facts, step: &StepRecord) -> Value {
    let machine = match &step.target {
        Some(target) => format!("{}/{target}", facts.state()),
        None => facts.state(),
    };
    let path = step.params["file_sha256"]["path"].as_str();
    json!({
        "logicalLocations": [{
            "name": path.unwrap_or(&machine),
            "fullyQualifiedName": format!("{machine}{}", path.unwrap_or("")),
            "kind": "resource",
        }]
    })
}

pub(super) fn render(facts: &Facts) -> Result<Value, ApiError> {
    let manifest = &facts.manifest;
    let rule = facts
        .requirement
        .as_ref()
        .filter(|rule| !rule.id.trim().is_empty())
        .ok_or_else(|| {
            ApiError::invalid(format!(
                "the check of evidence `{}` is not marked as a security baseline check, so SARIF has no rule to report on",
                manifest.id
            ))
            .with_next(
                "write `security_baseline: {id: <rule id>}` at the top of the check file and run the verdict again, or export with --format junit",
            )
        })?;
    let title = rule.title.clone().unwrap_or_else(|| rule.id.clone());
    let level = rule.level.unwrap_or_default().as_str();
    let mut results = Vec::new();
    let mut unsettled = Vec::new();
    for (run, step) in facts.steps() {
        let said = |outcome: &str| {
            let detail = step.detail.as_deref().unwrap_or("");
            let separator = if detail.is_empty() { "" } else { ": " };
            format!("{} {outcome}{separator}{detail}", step_name(step))
        };
        match step.verdict {
            Verdict::Pass => {}
            Verdict::Fail => results.push(json!({
                "ruleId": rule.id,
                "ruleIndex": 0,
                "kind": "fail",
                "level": level,
                "message": {"text": said("failed")},
                "locations": [location(facts, step)],
                "properties": {"run": run, "step": step.index},
            })),
            Verdict::Inconclusive => unsettled.push(json!({
                "level": "warning",
                "message": {"text": said(&format!(
                    "reached no conclusion ({})",
                    step.reason.map(wire).unwrap_or_default()
                ))},
            })),
        }
    }
    // No result means the rule is met only when the verdict says so.
    let concluded = manifest.verdict != Verdict::Inconclusive;
    if !concluded && unsettled.is_empty() {
        unsettled.push(json!({
            "level": "warning",
            "message": {"text": format!(
                "the verdict reached no conclusion ({})",
                manifest.reason.map(wire).unwrap_or_default()
            )},
        }));
    }
    let mut invocation = json!({
        "executionSuccessful": concluded,
        "toolExecutionNotifications": unsettled,
    });
    if let Some(at) = facts.started_at() {
        invocation["startTimeUtc"] = json!(at);
    }
    if let Some(at) = facts.finished_at() {
        invocation["endTimeUtc"] = json!(at);
    }
    Ok(json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {"driver": {
                "name": "Sysemble",
                "version": manifest.inputs.runtime_version,
                "rules": [{
                    "id": rule.id,
                    "shortDescription": {"text": title},
                    "defaultConfiguration": {"level": level},
                }],
            }},
            "invocations": [invocation],
            "results": results,
            "properties": {
                "evidence": manifest.id,
                "verdict": manifest.verdict,
                "machine": facts.state(),
                "checkFile": manifest.inputs.check_file,
                "checkSha256": manifest.inputs.check_sha256,
                "evidenceDigest": facts.registered.digest,
            },
        }],
    }))
}
