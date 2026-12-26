//! `junit.xml`: one test suite for the check file, one case for each step.

use sysemble_api::{StepRecord, Verdict};

use super::words::wire;
use super::Facts;
use crate::oplog::parse_timestamp;

/// Text for XML 1.0, where some characters cannot be written at all.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
    out
}

fn millis(step: &StepRecord) -> i64 {
    let at = |text: &Option<String>| text.as_deref().and_then(parse_timestamp);
    match (at(&step.started_at), at(&step.finished_at)) {
        (Some(from), Some(to)) => (to - from).max(0),
        _ => 0,
    }
}

fn seconds(millis: i64) -> String {
    format!("{}.{:03}", millis / 1000, millis % 1000)
}

/// What the step does, as short as it can be recognised by.
pub(super) fn step_name(step: &StepRecord) -> String {
    let what = step
        .params
        .as_object()
        .into_iter()
        .flat_map(|params| params.keys())
        .find(|key| {
            !matches!(
                key.as_str(),
                "target"
                    | "timeout"
                    | "expect_exit"
                    | "expect_stdout"
                    | "expect_stdout_contains"
                    | "src"
                    | "dst"
                    | "system"
                    | "fail_on"
                    | "openscap"
            )
        })
        .map(|key| format!(" {key}"))
        .unwrap_or_default();
    format!("step {}: {}{what}", step.index, wire(step.kind))
}

pub(super) fn render(facts: &Facts) -> String {
    let manifest = &facts.manifest;
    let suite = manifest
        .inputs
        .check_file
        .clone()
        .unwrap_or_else(|| "check.yaml".to_string());
    let mut cases = String::new();
    let (mut tests, mut failures, mut skipped, mut total) = (0, 0, 0, 0);
    for (run, step) in facts.steps() {
        let mut name = step_name(step);
        if manifest.runs.len() > 1 {
            name = format!("run {run} {name}");
        }
        let time = millis(step);
        total += time;
        tests += 1;
        cases.push_str(&format!(
            "    <testcase classname=\"{}\" name=\"{}\" time=\"{}\"",
            escape(&suite),
            escape(&name),
            seconds(time)
        ));
        let detail = escape(step.detail.as_deref().unwrap_or(""));
        match step.verdict {
            Verdict::Pass => cases.push_str("/>\n"),
            Verdict::Fail => {
                failures += 1;
                cases.push_str(&format!(
                    ">\n      <failure type=\"fail\" message=\"{detail}\"/>\n    </testcase>\n"
                ));
            }
            Verdict::Inconclusive => {
                skipped += 1;
                let reason = step.reason.map(wire).unwrap_or_default();
                let message = if detail.is_empty() {
                    reason
                } else {
                    format!("{reason}: {detail}")
                };
                cases.push_str(&format!(
                    ">\n      <skipped message=\"{message}\"/>\n    </testcase>\n"
                ));
            }
        }
    }
    // A verdict that no step shows (a check that asserts nothing, say) must
    // not look like a pass.
    let shown = match manifest.verdict {
        Verdict::Pass => true,
        Verdict::Fail => failures > 0,
        Verdict::Inconclusive => skipped > 0,
    };
    if !shown {
        tests += 1;
        let element = if manifest.verdict == Verdict::Fail {
            failures += 1;
            "failure"
        } else {
            skipped += 1;
            "skipped"
        };
        cases.push_str(&format!(
            "    <testcase classname=\"{}\" name=\"verdict\" time=\"0.000\">\n      <{element} message=\"{}\"/>\n    </testcase>\n",
            escape(&suite),
            manifest.reason.map(wire).unwrap_or_else(|| wire(manifest.verdict)),
        ));
    }
    let properties: String = [
        ("sysemble.evidence", manifest.id.clone()),
        ("sysemble.verdict", wire(manifest.verdict)),
        ("sysemble.workspace", manifest.workspace.clone()),
        (
            "sysemble.checkpoint",
            facts.checkpoint().unwrap_or("").to_string(),
        ),
        ("sysemble.environment", wire(manifest.environment)),
        (
            "sysemble.check_sha256",
            manifest.inputs.check_sha256.clone(),
        ),
        ("sysemble.evidence_digest", facts.registered.digest.clone()),
    ]
    .iter()
    .map(|(name, value)| {
        format!(
            "      <property name=\"{name}\" value=\"{}\"/>\n",
            escape(value)
        )
    })
    .collect();
    let counts = format!(
        "tests=\"{tests}\" failures=\"{failures}\" errors=\"0\" skipped=\"{skipped}\" time=\"{}\"",
        seconds(total)
    );
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites {counts}>\n  <testsuite name=\"{}\" {counts} timestamp=\"{}\">\n    <properties>\n{properties}    </properties>\n{cases}  </testsuite>\n</testsuites>\n",
        escape(&suite),
        escape(facts.started_at().unwrap_or(&manifest.created_at)),
    )
}
