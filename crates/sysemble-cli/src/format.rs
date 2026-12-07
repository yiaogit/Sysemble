//! Human-readable presentations and the `--json` envelope.
//!
//! Each registry method gets one concise rendering here. This module is about
//! presentation only: command paths, flags and validation all come from the
//! registry. Unexpected result shapes fall back to pretty JSON instead of
//! hiding data.

use crate::error::CliError;
use serde_json::{json, Map, Value};

/// Maximum number of text lines for a diff in the human presentation (K9).
pub const DIFF_TEXT_MAX_LINES: usize = 60;

/// Cap for each captured stream in `env exec --json`, in bytes.
///
/// The two streams are captured separately; bytes beyond the cap are counted
/// in `stdout_dropped_bytes` / `stderr_dropped_bytes`.
pub const STREAM_JSON_CAP_BYTES: usize = 256 * 1024;

/// Render a method result as human-readable lines.
pub fn method_lines(method: &str, data: &Value) -> Vec<String> {
    match method {
        "hello" => kv(&[
            ("protocol", number(data, "protocol")),
            ("app_version", text(data, "app_version")),
            ("ready", boolean(data, "ready")),
        ]),
        "env.up" => kv(&[("job", text(data, "job")), ("name", text(data, "name"))]),
        "env.list" => env_list(data),
        "env.status" => env_status(data),
        "env.inspect" => env_inspect(data),
        "env.exec" => env_exec(data),
        "env.run" => env_run(data),
        "env.checkpoint" => kv(&[
            ("checkpoint", text(data, "checkpoint")),
            ("kind", text(data, "kind")),
            ("stage", text(data, "stage")),
            ("duration_ms", number(data, "duration_ms")),
            ("parent", text(data, "parent")),
            ("repo_commit", text(data, "repo_commit")),
            ("repo_dirty", boolean(data, "repo_dirty")),
        ]),
        "env.checkpoints" => checkpoints(data),
        "env.restore" => kv(&[
            ("env", text(data, "env")),
            ("checkpoint", text(data, "checkpoint")),
            ("state", text(data, "state")),
            ("memory_preserved", boolean(data, "memory_preserved")),
            ("note", text(data, "note")),
            ("repo_commit", text(data, "repo_commit")),
            ("repo_dirty", boolean(data, "repo_dirty")),
            ("repo_note", text(data, "repo_note")),
        ]),
        "env.reset" | "env.down" => {
            kv(&[("env", text(data, "env")), ("state", text(data, "state"))])
        }
        "env.diff" => kv(&[
            ("from", text(data, "from")),
            ("to", text(data, "to")),
            ("job", text(data, "job")),
        ]),
        "env.rm" => env_rm(data),
        "env.tree" => env_tree(data),
        "summary" => summary(data),
        "target.up" => kv(&[
            ("created", boolean(data, "created")),
            ("arch", text(data, "arch")),
            ("memory_mb", number(data, "memory_mb")),
            ("display", boolean(data, "display")),
            ("access", text(data, "access")),
        ]),
        "target.status" => target_status(data),
        "target.down" => kv(&[("was", text(data, "was")), ("kept", boolean(data, "kept"))]),
        "target.serial" => target_serial(data),
        "target.exec" => Vec::new(),
        "target.copy" => target_copy(data),
        "target.checkpoint" => vec![text(data, "checkpoint")],
        "target.restore" => target_restore(data),
        "target.diff" => kv(&[("job", text(data, "job"))]),
        "check.run" | "verify.run" | "bisect.run" => kv(&[("job", text(data, "job"))]),
        "evidence.list" => evidence_list(data),
        "evidence.get" => evidence_show(data),
        "evidence.verify" => evidence_verify(data),
        "target.ui" => target_ui(data),
        "target.wait" => target_wait(data),
        "target.input" => target_input(data),
        "env.finish" => finish(data),
        "job.list" => job_list(data),
        "job.status" => job_status(data),
        "job.logs" => job_logs(data),
        "job.wait" => job_wait(data),
        "job.cancel" => kv(&[("job", text(data, "job")), ("state", text(data, "state"))]),
        "history.query" => history(data),
        "history.verify" => history_verify(data),
        "gc" => gc(data),
        _ => fallback(data),
    }
}

fn env_list(data: &Value) -> Vec<String> {
    let Some(envs) = data.get("envs").and_then(Value::as_array) else {
        return fallback(data);
    };
    if envs.is_empty() {
        return vec!["no workspaces".to_string()];
    }
    let rows: Vec<Vec<String>> = envs
        .iter()
        .map(|item| {
            vec![
                text(item, "name"),
                text(item, "state"),
                text(item, "address"),
                text(item, "owner"),
                text(item, "session"),
                text(item, "memory_mb"),
            ]
        })
        .collect();
    table(
        &["NAME", "STATE", "ADDRESS", "OWNER", "SESSION", "MEMORY_MB"],
        rows,
    )
}

fn env_status(data: &Value) -> Vec<String> {
    if !data.is_object() {
        return fallback(data);
    }
    let mut lines = kv(&[
        ("name", text(data, "name")),
        ("id", text(data, "id")),
        ("state", text(data, "state")),
        ("ready", boolean(data, "ready")),
        ("address", text(data, "address")),
        ("owner", text(data, "owner")),
        ("session", text(data, "session")),
        ("created_at", text(data, "created_at")),
        ("cpus", number(data, "cpus")),
        ("memory_mb", number(data, "memory_mb")),
        ("image", text(data, "image")),
        ("image_dir", text(data, "image_dir")),
        ("mac", text(data, "mac")),
    ]);
    if let Some(repo) = data.get("repo").filter(|value| value.is_object()) {
        lines.push(format!(
            "  repo: {} -> {} ({})",
            text(repo, "host"),
            text(repo, "guest"),
            text(repo, "access")
        ));
    }
    if let Some(channels) = data.get("channels").filter(|value| value.is_object()) {
        lines.push(format!(
            "  channels: repo={} network={} credentials={}",
            text(channels, "repo"),
            text(channels, "network"),
            text(channels, "credentials")
        ));
    }
    if let Some(base) = data.get("base").filter(|value| value.is_object()) {
        lines.push(format!(
            "  base: {} ({})",
            text(base, "ref"),
            text(base, "disk_sha256")
        ));
    }
    if let Some(ssh) = data.get("ssh").filter(|value| value.is_object()) {
        lines.push(format!("  ssh: {}", text(ssh, "command")));
    }
    if let Some(helper) = data.get("helper").filter(|value| value.is_object()) {
        lines.push(format!(
            "  helper: state={} pid={} ready={} paused={}",
            text(helper, "state"),
            text(helper, "pid"),
            boolean(helper, "ready"),
            boolean(helper, "paused")
        ));
    }
    lines.extend(warnings_lines(data));
    lines
}

fn env_inspect(data: &Value) -> Vec<String> {
    if !data.is_object() {
        return fallback(data);
    }
    let mut lines = Vec::new();
    if let Some(system) = data.get("system").filter(|value| value.is_object()) {
        lines.push(format!(
            "system: {} {} {} ({})",
            text(system, "os"),
            text(system, "kernel"),
            text(system, "arch"),
            text(system, "hostname")
        ));
    }
    lines.push(format!("uptime_s: {}", number(data, "uptime_s")));
    let units = data
        .get("failed_units")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    lines.push(format!(
        "failed_units: {}",
        if units.is_empty() { "none" } else { &units }
    ));
    if let Some(listening) = data.get("listening").and_then(Value::as_array) {
        if listening.is_empty() {
            lines.push("listening: none".to_string());
        } else {
            let rows = listening
                .iter()
                .map(|item| {
                    vec![
                        text(item, "address"),
                        text(item, "port"),
                        text(item, "process"),
                    ]
                })
                .collect();
            lines.push("listening:".to_string());
            lines.extend(indent(table(&["ADDRESS", "PORT", "PROCESS"], rows), 2));
        }
    }
    if let Some(disks) = data.get("disks").and_then(Value::as_array) {
        if disks.is_empty() {
            lines.push("disks: none".to_string());
        } else {
            let rows = disks
                .iter()
                .map(|item| {
                    vec![
                        text(item, "mount"),
                        text(item, "total_bytes"),
                        text(item, "available_bytes"),
                    ]
                })
                .collect();
            lines.push("disks:".to_string());
            lines.extend(indent(
                table(&["MOUNT", "TOTAL_BYTES", "AVAILABLE_BYTES"], rows),
                2,
            ));
        }
    }
    if let Some(memory) = data.get("memory").filter(|value| value.is_object()) {
        lines.push(format!(
            "memory: {} MiB total, {} MiB available",
            text(memory, "total_mb"),
            text(memory, "available_mb")
        ));
    }
    let targets = data
        .get("targets")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| format!("{} ({})", text(item, "id"), text(item, "stage")))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    lines.push(format!(
        "targets: {}",
        if targets.is_empty() { "none" } else { &targets }
    ));
    match data.get("last_assertion") {
        Some(assertion) if assertion.is_object() => lines.push(format!(
            "last_assertion: {} at {}: {}",
            boolean(assertion, "ok"),
            text(assertion, "at"),
            text(assertion, "summary")
        )),
        _ => lines.push("last_assertion: none".to_string()),
    }
    lines
}

fn env_exec(data: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(job) = data.get("job").and_then(Value::as_str) {
        lines.push(format!("job: {job}"));
        lines.push(format!("next: sysemble job wait {job}"));
    }
    lines
}

fn env_run(data: &Value) -> Vec<String> {
    let Some(steps) = data.get("steps").and_then(Value::as_array) else {
        return fallback(data);
    };
    if steps.is_empty() {
        return vec!["no steps".to_string()];
    }
    let mut lines = Vec::new();
    for step in steps {
        lines.push(format!(
            "step {}: exit {}, {} ms",
            text(step, "name"),
            text(step, "exit_code"),
            text(step, "duration_ms")
        ));
        for (label, field, dropped) in [
            ("stdout", "stdout", "stdout_dropped_bytes"),
            ("stderr", "stderr", "stderr_dropped_bytes"),
        ] {
            let output = text(step, field);
            let dropped_bytes = number(step, dropped);
            let has_b64 = step
                .get(format!("{field}_b64"))
                .and_then(Value::as_str)
                .is_some();
            if output.is_empty() && dropped_bytes == "0" && !has_b64 {
                continue;
            }
            lines.push(format!("  {label}:"));
            if !has_b64 {
                lines.extend(indent(prefix_lines(&output, "    "), 2));
            }
            if dropped_bytes != "0" {
                lines.push(format!("  {label} dropped: {dropped_bytes} bytes"));
            }
        }
    }
    if data.get("failed") == Some(&Value::Bool(true)) {
        lines.push("failed: true (later steps were not run)".to_string());
    }
    lines
}

fn checkpoints(data: &Value) -> Vec<String> {
    let Some(items) = data.get("checkpoints").and_then(Value::as_array) else {
        return fallback(data);
    };
    if items.is_empty() {
        return vec!["no checkpoints".to_string()];
    }
    let rows = items
        .iter()
        .map(|item| {
            let kind = match item.get("stage").and_then(Value::as_str) {
                Some(stage) => format!("{}:{stage}", text(item, "kind")),
                None => text(item, "kind"),
            };
            let repo = match item.get("repo_commit").and_then(Value::as_str) {
                Some(commit) => {
                    let short: String = commit.chars().take(12).collect();
                    let dirty = item.get("repo_dirty").and_then(Value::as_bool) == Some(true);
                    format!("{short}{}", if dirty { "+" } else { "" })
                }
                None => "-".to_string(),
            };
            vec![
                text(item, "id"),
                kind,
                text(item, "label"),
                text(item, "parent"),
                text(item, "created_at"),
                repo,
            ]
        })
        .collect();
    table(
        &["ID", "KIND", "LABEL", "PARENT", "CREATED_AT", "REPO"],
        rows,
    )
}

/// `env rm`: removed for good, or only archived because something still
/// refers to its checkpoints.
fn env_rm(data: &Value) -> Vec<String> {
    let mut lines = kv(&[
        ("env", text(data, "env")),
        ("removed", boolean(data, "removed")),
        ("archived", boolean(data, "archived")),
    ]);
    if data.get("archived").and_then(Value::as_bool) == Some(true) {
        let kept: Vec<&str> = data
            .get("kept_checkpoints")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        lines.push(format!(
            "archived, not removed: {} checkpoint(s) kept ({}) because evidence or another \
             workspace refers to them",
            kept.len(),
            kept.join(", ")
        ));
        lines.push(
            "the live disk is gone; `sysemble env list --all` still shows it, and \
             `sysemble env up --from <name>:<checkpoint> --name <new>` starts a new one from it"
                .to_string(),
        );
    }
    lines
}

fn env_tree(data: &Value) -> Vec<String> {
    match serde_json::from_value::<sysemble_api::EnvTreeResult>(data.clone()) {
        Ok(tree) => crate::tree::lines(&tree),
        Err(_) => fallback(data),
    }
}

/// `summary` is text already; it is printed as it came.
fn summary(data: &Value) -> Vec<String> {
    match data.get("text").and_then(Value::as_str) {
        Some(text) => text.lines().map(str::to_string).collect(),
        None => fallback(data),
    }
}

fn target_status(data: &Value) -> Vec<String> {
    let mut lines = kv(&[
        ("state", text(data, "state")),
        ("started_at", text(data, "started_at")),
        ("stopped_at", text(data, "stopped_at")),
        ("exit_code", number(data, "exit_code")),
        ("display_mode", text(data, "display_mode")),
        ("last_frame_at", text(data, "last_frame_at")),
        ("access", text(data, "access")),
    ]);
    let stages: Vec<String> = data
        .get("stages")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    format!(
                        "{} ({}, {})",
                        text(item, "stage"),
                        text(item, "source"),
                        text(item, "at")
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    lines.push(if stages.is_empty() {
        "stages: none reached yet".to_string()
    } else {
        format!("stages: {}", stages.join(" -> "))
    });
    let saves: Vec<&str> = data
        .get("checkpoints")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !saves.is_empty() {
        lines.push(format!("checkpoints: {}", saves.join(", ")));
    }
    lines
}

/// The serial text as it is, then one line saying where to continue from.
fn target_copy(data: &Value) -> Vec<String> {
    let digest = text(data, "sha256");
    let short: String = digest.chars().take(12).collect();
    vec![format!(
        "copied {} bytes, sha256 {short}",
        number(data, "bytes")
    )]
}

const CHECK_SUMMARY_WIDTH: usize = 40;
const CHECK_RESULT_WIDTH: usize = 16;
const CHECK_DETAIL_WIDTH: usize = 80;

fn check_clean(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

fn check_truncate(value: &str, width: usize) -> String {
    let value = check_clean(value);
    if value.chars().count() <= width {
        return value;
    }
    let mut short: String = value.chars().take(width.saturating_sub(1)).collect();
    short.push('…');
    short
}

fn check_quote(value: &str) -> String {
    format!("\"{}\"", check_clean(value))
}

fn check_step_summary(kind: &str, params: &Value) -> String {
    match kind {
        "boot" => "boot".to_string(),
        "wait" => {
            if let Some(stage) = params.get("stage").and_then(Value::as_str) {
                format!("wait stage={}", check_clean(stage))
            } else if let Some(serial) = params.get("serial").and_then(Value::as_str) {
                format!("wait serial={}", check_quote(serial))
            } else if let Some(text) = params.get("text").and_then(Value::as_str) {
                format!("wait text={}", check_quote(text))
            } else {
                "wait".to_string()
            }
        }
        "input" => {
            let mut summary = if let Some(text) = params.get("type").and_then(Value::as_str) {
                format!("input type={}", check_quote(text))
            } else if let Some(keys) = params.get("key") {
                let names = match keys {
                    Value::String(name) => vec![name.clone()],
                    Value::Array(items) => items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                    _ => Vec::new(),
                };
                format!("input key={}", check_clean(&names.join(",")))
            } else {
                "input".to_string()
            };
            if params.get("to").and_then(Value::as_str) == Some("serial") {
                summary.push_str(" to=serial");
            }
            summary
        }
        "copy" => {
            if let (Some(src), Some(to)) = (
                params.get("src").and_then(Value::as_str),
                params.get("to").and_then(Value::as_str),
            ) {
                format!("copy {} -> {}", check_clean(src), check_clean(to))
            } else if let (Some(from), Some(dst)) = (
                params.get("from").and_then(Value::as_str),
                params.get("dst").and_then(Value::as_str),
            ) {
                format!("copy {} <- {}", check_clean(from), check_clean(dst))
            } else {
                "copy".to_string()
            }
        }
        "fault" => {
            let mut summary = "fault power_cut".to_string();
            if let Some(power_cut) = params.get("power_cut") {
                if let Some(after) = power_cut.get("after_s").and_then(Value::as_u64) {
                    summary.push_str(&format!(" after_s={after}"));
                } else if let Some(serial) = power_cut.get("when_serial").and_then(Value::as_str) {
                    summary.push_str(&format!(" when_serial={}", check_quote(serial)));
                }
            }
            summary
        }
        "assert" => {
            if let Some(serial) = params.get("serial").and_then(Value::as_str) {
                format!("assert serial {}", check_quote(serial))
            } else if let Some(text) = params.get("text").and_then(Value::as_str) {
                format!("assert text {}", check_quote(text))
            } else if let Some(stage) = params.get("stage").and_then(Value::as_str) {
                format!("assert stage {}", check_clean(stage))
            } else if let Some(command) = params.get("exec").and_then(Value::as_str) {
                format!("assert exec {}", check_quote(command))
            } else if let Some(file) = params.get("file_sha256") {
                format!(
                    "assert file_sha256 {}",
                    check_clean(file.get("path").and_then(Value::as_str).unwrap_or(""))
                )
            } else {
                "assert".to_string()
            }
        }
        other => check_clean(other),
    }
}

fn check_step_result(step: &Value) -> String {
    match step.get("verdict").and_then(Value::as_str).unwrap_or("") {
        "inconclusive" => step
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("inconclusive")
            .replace('_', " "),
        verdict => check_clean(verdict),
    }
}

fn check_step_line(step: &Value) -> String {
    let index = step.get("index").and_then(Value::as_u64).unwrap_or(0);
    let kind = step.get("kind").and_then(Value::as_str).unwrap_or("");
    let params = step.get("params").unwrap_or(&Value::Null);
    let summary = check_truncate(&check_step_summary(kind, params), CHECK_SUMMARY_WIDTH);
    let result = check_step_result(step);
    let mut line =
        format!("{index:>4} {summary:<CHECK_SUMMARY_WIDTH$} {result:<CHECK_RESULT_WIDTH$}");
    if result != "not run" {
        if let Some(detail) = step.get("detail").and_then(Value::as_str) {
            let first = detail.lines().next().unwrap_or("");
            if !first.is_empty() {
                line.push(' ');
                line.push_str(&check_truncate(first, CHECK_DETAIL_WIDTH));
            }
        }
    }
    line.trim_end().to_string()
}

fn check_run_title(run: &Value) -> String {
    let number = run.get("run").and_then(Value::as_u64).unwrap_or(0);
    let verdict = run.get("verdict").and_then(Value::as_str).unwrap_or("");
    let mut title = format!("run {number}: {verdict}");
    if verdict == "inconclusive" {
        if let Some(reason) = run.get("reason").and_then(Value::as_str) {
            title.push_str(&format!(" ({reason})"));
        }
    }
    title
}

/// Whether a job's result is that of a check: `job.wait` hands back the
/// result without saying what kind of job produced it.
pub(crate) fn is_check_result(result: &Value) -> bool {
    result.get("protection").is_some_and(Value::is_string)
        && result.get("verdict").is_some_and(Value::is_string)
        && result.get("tally").is_some_and(Value::is_object)
        && result.get("runs").is_some_and(Value::is_array)
}

pub(crate) fn check_result_lines(result: &Value) -> Vec<String> {
    let protection = match result.get("protection").and_then(Value::as_str) {
        Some("self_test") => "self-test".to_string(),
        Some(other) => other.to_string(),
        None => "-".to_string(),
    };
    let tally = result.get("tally").unwrap_or(&Value::Null);
    let pass = tally.get("pass").and_then(Value::as_u64).unwrap_or(0);
    let fail = tally.get("fail").and_then(Value::as_u64).unwrap_or(0);
    let inconclusive = tally
        .get("inconclusive")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total = pass + fail + inconclusive;
    let sealed = result.get("protection").and_then(Value::as_str) == Some("sealed");
    let verdict = result.get("verdict").and_then(Value::as_str).unwrap_or("");
    let mut first = format!("{}: {verdict}", if sealed { "verdict" } else { "check" });
    if verdict == "inconclusive" {
        if let Some(reason) = result.get("reason").and_then(Value::as_str) {
            first.push_str(&format!(" ({reason})"));
        }
    }
    let mut qualifiers = protection;
    if let Some(evidence) = result
        .get("evidence")
        .and_then(Value::as_str)
        .filter(|evidence| !evidence.is_empty())
    {
        qualifiers.push_str(&format!("; evidence {evidence}"));
    }
    first.push_str(&format!(
        "  ({qualifiers}; {total} run{}: {pass} pass, {fail} fail, {inconclusive} inconclusive)",
        if total == 1 { "" } else { "s" }
    ));
    let mut lines = vec![first];
    let empty = Vec::new();
    let runs = result
        .get("runs")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let expand_all = runs.len() <= 5;
    for run in runs {
        let verdict = run.get("verdict").and_then(Value::as_str).unwrap_or("");
        lines.push(check_run_title(run));
        if expand_all || verdict != "pass" {
            for step in run.get("steps").and_then(Value::as_array).unwrap_or(&empty) {
                lines.push(check_step_line(step));
            }
        }
    }
    lines.push("limitations:".to_string());
    let limits = result
        .get("limitations")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    if limits.is_empty() {
        lines.push("  (none)".to_string());
    } else {
        for limit in limits {
            if let Some(limit) = limit.as_str() {
                lines.push(format!("  {}", check_clean(limit)));
            }
        }
    }
    lines
}

fn evidence_list(data: &Value) -> Vec<String> {
    let Some(items) = data.get("evidence").and_then(Value::as_array) else {
        return vec!["no evidence".to_string()];
    };
    if items.is_empty() {
        return vec!["no evidence".to_string()];
    }
    let mut rows = Vec::new();
    for item in items {
        let verdict = text(item, "verdict");
        let reason = item.get("reason").and_then(Value::as_str);
        let verdict = match reason {
            Some(reason) if !reason.is_empty() => format!("{verdict}/{reason}"),
            _ => verdict,
        };
        let mut job = text(item, "job");
        if let Some(problem) = item
            .get("problem")
            .and_then(Value::as_str)
            .filter(|problem| !problem.is_empty())
        {
            job.push_str(&format!("  ! {}", check_clean(problem)));
        }
        rows.push(vec![
            text(item, "id"),
            text(item, "created_at"),
            text(item, "workspace"),
            check_clean(&verdict),
            job,
        ]);
    }
    table(&["ID", "CREATED", "WORKSPACE", "VERDICT", "JOB"], rows)
}

fn evidence_verify(data: &Value) -> Vec<String> {
    let checked: Vec<&str> = data
        .get("checked")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if checked.is_empty() {
        vec!["ok: (no evidence)".to_string()]
    } else {
        vec![format!("ok: {}", checked.join(" "))]
    }
}

fn evidence_sha12(value: &str) -> String {
    value.chars().take(12).collect()
}

fn evidence_inputs(manifest: &Value) -> Vec<String> {
    let empty = Vec::new();
    let files = manifest
        .get("inputs")
        .and_then(|inputs| inputs.get("files"))
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    if files.is_empty() {
        return vec!["inputs:".to_string(), "  (none)".to_string()];
    }
    let role_width = files
        .iter()
        .map(|file| text(file, "role").chars().count())
        .max()
        .unwrap_or(0);
    let path_width = files
        .iter()
        .map(|file| check_clean(&text(file, "path")).chars().count())
        .max()
        .unwrap_or(0);
    let mut lines = vec!["inputs:".to_string()];
    for file in files {
        let role = check_clean(&text(file, "role"));
        let path = check_clean(&text(file, "path"));
        let digest = evidence_sha12(&text(file, "sha256"));
        lines.push(format!(
            "  {role:<role_width$}  {path:<path_width$}  sha256 {digest}  {} bytes",
            number(file, "size")
        ));
    }
    lines
}

fn evidence_files(data: &Value) -> Vec<String> {
    let empty = Vec::new();
    let files = data
        .get("files")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    if files.is_empty() {
        return vec!["files: 0".to_string()];
    }
    let path_width = files
        .iter()
        .map(|file| check_clean(&text(file, "path")).chars().count())
        .max()
        .unwrap_or(0);
    let size_width = files
        .iter()
        .map(|file| number(file, "size").chars().count())
        .max()
        .unwrap_or(0);
    let mut lines = vec![format!("files: {}", files.len())];
    for file in files {
        let path = check_clean(&text(file, "path"));
        let size = number(file, "size");
        let digest = evidence_sha12(&text(file, "sha256"));
        lines.push(format!(
            "  {path:<path_width$}  {size:>size_width$}  {digest}"
        ));
    }
    lines
}

pub(crate) fn evidence_result_tail(data: &Value) -> Vec<String> {
    let manifest = data.get("manifest").unwrap_or(&Value::Null);
    let mut lines = evidence_inputs(manifest);
    lines.push(format!(
        "evidence: {}  {}",
        text(manifest, "id"),
        text(data, "dir")
    ));
    lines
}

pub(crate) fn evidence_unavailable_line(id: &str, message: &str) -> String {
    format!(
        "evidence: {id}  (could not be read: {})",
        check_clean(message)
    )
}

fn evidence_show(data: &Value) -> Vec<String> {
    let manifest = data.get("manifest").unwrap_or(&Value::Null);
    let id = text(manifest, "id");
    let protection = text(manifest, "protection");
    let environment = text(manifest, "environment");
    let mut manifest_view = manifest.as_object().cloned().unwrap_or_default();
    manifest_view.insert("evidence".to_string(), Value::String(id.clone()));
    let manifest_view = Value::Object(manifest_view);
    let mut lines = vec![format!(
        "evidence {id}  ({protection}; {environment})  {}  workspace {}  job {}",
        text(manifest, "created_at"),
        text(manifest, "workspace"),
        text(manifest, "job")
    )];
    lines.extend(check_result_lines(&manifest_view));
    lines.extend(evidence_inputs(manifest));
    let check = manifest
        .get("inputs")
        .and_then(|inputs| inputs.get("check_sha256"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let target = manifest
        .get("inputs")
        .and_then(|inputs| inputs.get("target_sha256"))
        .and_then(Value::as_str)
        .unwrap_or("");
    lines.push(format!(
        "definitions: check sha256 {}  target sha256 {}",
        evidence_sha12(check),
        evidence_sha12(target)
    ));
    let inputs = manifest.get("inputs").unwrap_or(&Value::Null);
    let emulator = inputs.get("emulator").unwrap_or(&Value::Null);
    lines.push(format!(
        "verifier: {} (sha256 {})  runtime {}  emulator {} {} {} {}",
        text(inputs, "base_image"),
        evidence_sha12(&text(inputs, "base_image_sha256")),
        text(inputs, "runtime_version"),
        text(emulator, "version"),
        text(emulator, "machine"),
        text(emulator, "accel"),
        text(emulator, "arch")
    ));
    if let Some(origin) = manifest.get("origin").filter(|origin| origin.is_object()) {
        let workspace = text(origin, "workspace");
        if let Some(checkpoint) = origin.get("checkpoint").and_then(Value::as_str) {
            lines.push(format!(
                "origin: workspace {workspace}, checkpoint {checkpoint}"
            ));
        } else {
            lines.push(format!("origin: workspace {workspace} (no save point)"));
        }
    } else {
        lines.push("origin: (none)".to_string());
    }
    if let Some(previous) = manifest
        .get("previous")
        .filter(|previous| previous.is_object())
    {
        lines.push(format!(
            "previous: {} (sha256 {})",
            text(previous, "id"),
            evidence_sha12(&text(previous, "digest"))
        ));
    } else {
        lines.push("previous: (none)".to_string());
    }
    lines.push(format!("digest: {}", text(data, "digest")));
    lines.extend(evidence_files(data));
    lines.push(format!("dir: {}", text(data, "dir")));
    lines
}

fn target_restore(data: &Value) -> Vec<String> {
    let checkpoint = text(data, "checkpoint");
    vec![
        format!("restored {checkpoint}"),
        format!("the disks are back to {checkpoint}; boot numbers and logs continue"),
    ]
}

fn is_target_diff_result(result: &Value) -> bool {
    result.get("version").and_then(Value::as_u64) == Some(1)
        && result.get("disks").is_some_and(Value::is_array)
}

fn target_diff_title(disk: &Value, partition: &Value) -> String {
    let disk_name = text(disk, "disk");
    let number = partition.get("number").and_then(Value::as_u64).unwrap_or(0);
    let filesystem = text(partition, "filesystem");
    let subject = if number == 0 {
        "whole disk".to_string()
    } else {
        format!("partition {number}")
    };
    let mut title = format!("{disk_name}, {subject} ({filesystem})");
    if partition.get("system").and_then(Value::as_bool) == Some(false) {
        title.push_str(", files only");
    }
    title
}

fn target_diff_skipped_lines(result: &Value) -> Vec<String> {
    let Some(items) = result.get("skipped").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for item in items.iter().take(10) {
        let disk = text(item, "disk");
        let reason = text(item, "reason");
        if let Some(number) = item.get("partition").and_then(Value::as_u64) {
            lines.push(format!("skipped: {disk}, partition {number}: {reason}"));
        } else {
            lines.push(format!("skipped: {disk}: {reason}"));
        }
    }
    if items.len() > 10 {
        lines.push(format!("… and {} more skipped", items.len() - 10));
    }
    lines
}

/// Render the target-diff report. `max_lines` is the body budget, excluding
/// the job header. The fixed lines (first line, firmware line, titles and
/// skipped lines) are reserved before distributing the rest among partitions
/// that actually differ.
fn target_diff_lines(result: &Value, max_lines: usize) -> Vec<String> {
    enum Section<'a> {
        NoDifference(String),
        Changed(String, &'a Value),
    }
    let from = text(result, "from");
    let to = match result.get("to").and_then(Value::as_str) {
        Some(to) => to.to_string(),
        None => "now".to_string(),
    };
    let mut header = vec![format!("target diff: {from} -> {to}")];
    if result.get("firmware_vars").and_then(Value::as_str) == Some("changed") {
        header.push("firmware variables: changed".to_string());
    }
    let empty = Vec::new();
    let disks = result
        .get("disks")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let mut sections = Vec::new();
    let mut changed = 0;
    for disk in disks {
        let partitions = disk
            .get("partitions")
            .and_then(Value::as_array)
            .unwrap_or(&empty);
        for partition in partitions {
            let title = target_diff_title(disk, partition);
            match partition.get("report") {
                Some(report) if has_diff_items(report) => {
                    changed += 1;
                    sections.push(Section::Changed(title, report));
                }
                _ => sections.push(Section::NoDifference(title)),
            }
        }
    }
    let skipped = target_diff_skipped_lines(result);
    let nothing = sections.is_empty() && skipped.is_empty();
    let fixed = header.len() + sections.len() + skipped.len() + usize::from(nothing);
    let mut available = max_lines.saturating_sub(fixed);
    let mut per_changed = 3;
    let mut remainder = 0;
    if changed > 0 {
        per_changed = available.checked_div(changed).unwrap_or(0).max(3);
        available = available.saturating_sub(per_changed * changed);
        remainder = available;
    }
    let mut lines = header;
    for section in sections {
        match section {
            Section::NoDifference(title) => {
                lines.push(format!("{title}: no differences"));
            }
            Section::Changed(title, report) => {
                lines.push(title);
                let budget = per_changed + usize::from(remainder > 0);
                remainder = remainder.saturating_sub(usize::from(remainder > 0));
                for line in diff_lines(report, budget) {
                    lines.push(format!("  {line}"));
                }
            }
        }
    }
    lines.extend(skipped);
    if nothing {
        lines.push("(nothing to compare)".to_string());
    }
    lines.into_iter().take(max_lines).collect()
}

fn target_ui(data: &Value) -> Vec<String> {
    let frame = data.get("frame").unwrap_or(&Value::Null);
    let digest = text(frame, "digest");
    let short: String = digest.chars().take(12).collect();
    let mut lines = vec![format!(
        "{} ({}) {}x{} frame {} {}",
        text(data, "mode"),
        text(data, "source"),
        text(frame, "width"),
        text(frame, "height"),
        short,
        text(frame, "taken_at")
    )];
    let graphics = text(data, "mode") == "graphics";
    let empty = Vec::new();
    let ui_lines = data
        .get("lines")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    if graphics {
        for line in ui_lines {
            lines.push(format!(
                "[{}] {} {}",
                text(line, "id"),
                if line.get("cell").is_some_and(|cell| !cell.is_null()) {
                    text(line, "cell")
                } else {
                    "-".to_string()
                },
                text(line, "text")
            ));
        }
        let omitted = data
            .get("omitted_lines")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if omitted > 0 {
            lines.push(format!("({omitted} more line(s) not shown)"));
        }
        if let Some(note) = data
            .get("note")
            .and_then(Value::as_str)
            .filter(|note| !note.is_empty())
        {
            lines.push(format!("note: {note}"));
        }
    } else {
        let mut texts: Vec<String> = ui_lines.iter().map(|line| text(line, "text")).collect();
        while texts.last().is_some_and(|line| line.trim().is_empty()) {
            texts.pop();
        }
        lines.extend(texts);
    }
    lines
}

fn target_wait(data: &Value) -> Vec<String> {
    let waited_ms = data.get("waited_ms").and_then(Value::as_u64).unwrap_or(0);
    let seconds = waited_ms as f64 / 1000.0;
    let line = data.get("line").and_then(Value::as_str).unwrap_or("");
    if let Some(stage) = data.get("stage").and_then(Value::as_str) {
        let mut text = format!(
            "reached {stage} after {seconds:.1} s ({})",
            text(data, "source")
        );
        if !line.is_empty() {
            text.push_str(&format!(": {line}"));
        }
        return vec![text];
    }
    let mut text = format!(
        "found on {} after {seconds:.1} s: {line}",
        text(data, "source")
    );
    if let Some(digest) = data.get("frame_digest").and_then(Value::as_str) {
        let short: String = digest.chars().take(12).collect();
        text.push_str(&format!(" (frame {short})"));
    }
    vec![text]
}

fn target_input(data: &Value) -> Vec<String> {
    let sent = number(data, "sent");
    if text(data, "to") == "serial" {
        vec![format!("sent {sent} byte(s) to the serial port")]
    } else {
        vec![format!("sent {sent} key press(es) to the keyboard")]
    }
}

fn target_serial(data: &Value) -> Vec<String> {
    let Some(text) = data.get("text").and_then(Value::as_str) else {
        return fallback(data);
    };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    lines.push(format!("-- offset {}", number(data, "offset")));
    lines
}

fn finish(data: &Value) -> Vec<String> {
    let Some(items) = data.get("outcomes").and_then(Value::as_array) else {
        return fallback(data);
    };
    if items.is_empty() {
        return vec!["no workspaces to finish".to_string()];
    }
    let rows = items
        .iter()
        .map(|item| vec![text(item, "env"), text(item, "action"), text(item, "error")])
        .collect();
    table(&["ENV", "ACTION", "ERROR"], rows)
}

fn job_list(data: &Value) -> Vec<String> {
    let Some(items) = data.get("jobs").and_then(Value::as_array) else {
        return fallback(data);
    };
    if items.is_empty() {
        return vec!["no jobs".to_string()];
    }
    let rows = items
        .iter()
        .map(|item| {
            vec![
                text(item, "job"),
                text(item, "kind"),
                text(item, "state"),
                text(item, "env"),
                text(item, "created_at"),
            ]
        })
        .collect();
    table(&["JOB", "KIND", "STATE", "ENV", "CREATED_AT"], rows)
}

fn job_status(data: &Value) -> Vec<String> {
    let mut lines = kv(&[
        ("job", text(data, "job")),
        ("kind", text(data, "kind")),
        ("state", text(data, "state")),
        ("env", text(data, "env")),
        ("created_at", text(data, "created_at")),
        ("started_at", text(data, "started_at")),
        ("finished_at", text(data, "finished_at")),
        ("exit_code", text(data, "exit_code")),
    ]);
    if let Some(error) = data.get("error").filter(|error| !error.is_null()) {
        lines.push(format!(
            "error: {}: {}",
            text(error, "code"),
            text(error, "message")
        ));
        if let Some(next) = error.get("next").and_then(Value::as_str) {
            lines.push(format!("next: {next}"));
        }
    }
    if let Some(logs) = data.get("logs").filter(|value| value.is_object()) {
        lines.push(format!(
            "  logs: {} / {}",
            text(logs, "stdout"),
            text(logs, "stderr")
        ));
    }
    if let Some(result) = data.get("result").filter(|value| !value.is_null()) {
        if is_target_diff_result(result) {
            let budget = DIFF_TEXT_MAX_LINES.saturating_sub(lines.len()).max(1);
            lines.extend(target_diff_lines(result, budget));
        } else {
            lines.push("result:".to_string());
            lines.extend(indent(pretty(result), 2));
        }
    }
    lines
}

fn job_logs(data: &Value) -> Vec<String> {
    let stdout = text(data, "stdout");
    let stderr = text(data, "stderr");
    let stdout_dropped = number(data, "stdout_dropped_bytes");
    let stderr_dropped = number(data, "stderr_dropped_bytes");
    let mut lines = Vec::new();
    let stdout_b64 = data.get("stdout_b64").and_then(Value::as_str).is_some();
    let stderr_b64 = data.get("stderr_b64").and_then(Value::as_str).is_some();
    if !stdout.is_empty() || stdout_dropped != "0" || stdout_b64 {
        lines.push(format!("stdout ({} bytes dropped):", stdout_dropped));
        if !stdout_b64 {
            lines.extend(prefix_lines(&stdout, ""));
        }
    }
    if !stderr.is_empty() || stderr_dropped != "0" || stderr_b64 {
        lines.push(format!("stderr ({} bytes dropped):", stderr_dropped));
        if !stderr_b64 {
            lines.extend(prefix_lines(&stderr, ""));
        }
    }
    if lines.is_empty() {
        lines.push("no output".to_string());
    }
    lines
}

/// Raw result bytes that must be written verbatim in text mode (K16):
/// `env.run` per-step and `job.logs` `stdout_b64`/`stderr_b64`.
pub fn raw_outputs(
    method: &str,
    data: &Value,
) -> Result<Vec<(sysemble_api::EventKind, Vec<u8>)>, String> {
    use sysemble_api::EventKind;
    let mut outputs = Vec::new();
    let mut push = |kind: EventKind, value: Option<&Value>| -> Result<(), String> {
        let Some(text) = value.and_then(Value::as_str) else {
            return Ok(());
        };
        let bytes = sysemble_api::base64_decode(text)
            .map_err(|error| format!("invalid base64 output: {error}"))?;
        outputs.push((kind, bytes));
        Ok(())
    };
    match method {
        "env.run" => {
            if let Some(steps) = data.get("steps").and_then(Value::as_array) {
                for step in steps {
                    push(EventKind::Stdout, step.get("stdout_b64"))?;
                    push(EventKind::Stderr, step.get("stderr_b64"))?;
                }
            }
        }
        "job.logs" => {
            push(EventKind::Stdout, data.get("stdout_b64"))?;
            push(EventKind::Stderr, data.get("stderr_b64"))?;
        }
        _ => {}
    }
    Ok(outputs)
}

fn job_wait(data: &Value) -> Vec<String> {
    let mut lines = kv(&[
        ("job", text(data, "job")),
        ("state", text(data, "state")),
        ("exit_code", text(data, "exit_code")),
    ]);
    if let Some(result) = data.get("result").filter(|value| !value.is_null()) {
        if is_target_diff_result(result) {
            let budget = DIFF_TEXT_MAX_LINES.saturating_sub(lines.len()).max(1);
            lines.extend(target_diff_lines(result, budget));
        } else if is_diff_result(result) {
            // K9: the whole text presentation of a diff stays at 60 lines,
            // including the job/state/exit-code header above.
            let budget = DIFF_TEXT_MAX_LINES.saturating_sub(lines.len()).max(1);
            lines.extend(diff_lines(result, budget));
        } else {
            lines.push("result:".to_string());
            lines.extend(indent(pretty(result), 2));
        }
    }
    lines
}

fn is_diff_result(result: &Value) -> bool {
    result.is_object()
        && (result.get("files").is_some_and(Value::is_object)
            || result.get("packages").is_some_and(Value::is_object))
}

/// Render the `env.diff` payload from a finished job (contract K9): at most
/// [`DIFF_TEXT_MAX_LINES`] lines, with the number of omitted items on the last
/// line. `--json` always carries the full payload.
pub fn diff_lines(result: &Value, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();

    if let Some(baseline) = result.get("baseline") {
        lines.push(format!("baseline: {}", baseline_text(baseline)));
    }

    let files = result.get("files");
    lines.push("files:".to_string());
    for (label, field) in [
        ("added", "added"),
        ("removed", "removed"),
        ("modified", "modified"),
    ] {
        let items = files
            .and_then(|value| value.get(field))
            .and_then(Value::as_array);
        push_items(&mut lines, label, items);
    }

    let packages = result.get("packages");
    let manager = packages
        .and_then(|value| value.get("manager"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    lines.push(format!("packages ({manager}):"));
    for (label, field) in [
        ("installed", "installed"),
        ("removed", "removed"),
        ("changed", "changed"),
    ] {
        let items = packages
            .and_then(|value| value.get(field))
            .and_then(Value::as_array);
        push_items(&mut lines, label, items);
    }

    let services = result.get("services");
    let manager = services
        .and_then(|value| value.get("manager"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    lines.push(format!("services ({manager}):"));
    for (label, field) in [("enabled", "enabled"), ("disabled", "disabled")] {
        let items = services
            .and_then(|value| value.get(field))
            .and_then(Value::as_array);
        push_items(&mut lines, label, items);
    }

    if let Some(accounts) = result.get("accounts").filter(|value| value.is_object()) {
        lines.push("accounts:".to_string());
        for (label, field) in [
            ("users added", "users_added"),
            ("users removed", "users_removed"),
            ("groups added", "groups_added"),
            ("groups removed", "groups_removed"),
        ] {
            let items = accounts.get(field).and_then(Value::as_array);
            push_items(&mut lines, label, items);
        }
    }

    if let Some(skipped) = result.get("skipped").and_then(Value::as_array) {
        push_items(&mut lines, "skipped", Some(skipped));
    }

    if let Some(timings) = result.get("timings_ms").and_then(Value::as_object) {
        let field = |name: &str| {
            timings
                .get(name)
                .and_then(Value::as_u64)
                .map(|value| format!("{value} ms"))
                .unwrap_or_else(|| "-".to_string())
        };
        lines.push(format!(
            "timings: checkpoint {}, runner {}, deliver {}, compare {}, destroy {}, total {}",
            field("temporary_checkpoint"),
            field("runner_start"),
            field("deliver"),
            field("compare"),
            field("destroy"),
            field("total"),
        ));
    }

    if !has_diff_items(result) {
        lines.push("(no differences)".to_string());
    }
    if lines.len() > max_lines && max_lines > 1 {
        let keep = max_lines - 1;
        let omitted = lines[keep..]
            .iter()
            .filter(|line| line.starts_with("    "))
            .count();
        lines.truncate(keep);
        lines.push(format!("（已省略 {omitted} 项；--json 给全量）"));
    }
    lines
}

fn has_diff_items(result: &Value) -> bool {
    fn non_empty(result: &Value, section: &str, fields: &[&str]) -> bool {
        let Some(object) = result.get(section).and_then(Value::as_object) else {
            return false;
        };
        fields.iter().any(|field| {
            object
                .get(*field)
                .and_then(Value::as_array)
                .map(|items| !items.is_empty())
                .unwrap_or(false)
        })
    }
    non_empty(result, "files", &["added", "removed", "modified"])
        || non_empty(result, "packages", &["installed", "removed", "changed"])
        || non_empty(result, "services", &["enabled", "disabled"])
        || non_empty(
            result,
            "accounts",
            &[
                "users_added",
                "users_removed",
                "users_modified",
                "groups_added",
                "groups_removed",
                "groups_modified",
                "id_ranges",
            ],
        )
        || result
            .get("skipped")
            .and_then(Value::as_array)
            .map(|items| !items.is_empty())
            .unwrap_or(false)
}

fn baseline_text(baseline: &Value) -> String {
    let kind = baseline
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    match kind {
        "checkpoint" | "head" => {
            let id = baseline
                .get("checkpoint")
                .and_then(Value::as_str)
                .unwrap_or("?");
            if kind == "head" {
                format!("head checkpoint {id}")
            } else {
                format!("checkpoint {id}")
            }
        }
        "base_image" => format!(
            "base image {}",
            baseline.get("image").and_then(Value::as_str).unwrap_or("?")
        ),
        other => other.to_string(),
    }
}

/// One line for an item of the guest JSON: objects carry the useful fields
/// (`path`, `name`, `name`+`version`, `scope`+`unit`), strings stay as they are.
fn diff_item_text(item: &Value) -> String {
    if let Some(text) = item.as_str() {
        return text.to_string();
    }
    if let Some(path) = item.get("path").and_then(Value::as_str) {
        let reasons = item
            .get("reasons")
            .and_then(Value::as_array)
            .map(|reasons| {
                reasons
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default();
        return if reasons.is_empty() {
            path.to_string()
        } else {
            format!("{path} [{reasons}]")
        };
    }
    if let (Some(scope), Some(unit)) = (
        item.get("scope").and_then(Value::as_str),
        item.get("unit").and_then(Value::as_str),
    ) {
        return format!("{scope}: {unit}");
    }
    if let (Some(name), Some(from), Some(to)) = (
        item.get("name").and_then(Value::as_str),
        item.get("from").and_then(Value::as_str),
        item.get("to").and_then(Value::as_str),
    ) {
        return format!("{name} {from} -> {to}");
    }
    let mut text = item
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if let Some(version) = item.get("version").and_then(Value::as_str) {
        text.push(' ');
        text.push_str(version);
    }
    if !text.is_empty() {
        return text;
    }
    item.to_string()
}

fn push_items(lines: &mut Vec<String>, label: &str, items: Option<&Vec<Value>>) {
    let Some(items) = items.filter(|items| !items.is_empty()) else {
        return;
    };
    lines.push(format!("  {label}: {}", items.len()));
    for item in items {
        let mut value = diff_item_text(item);
        if value.chars().count() > 140 {
            value = format!("{}…", value.chars().take(140).collect::<String>());
        }
        lines.push(format!("    {value}"));
    }
}

fn history(data: &Value) -> Vec<String> {
    let Some(records) = data.get("records").and_then(Value::as_array) else {
        return fallback(data);
    };
    if records.is_empty() {
        return vec!["no operation records".to_string()];
    }
    let rows = records
        .iter()
        .map(|record| {
            vec![
                text(record, "seq"),
                text(record, "ts"),
                text(record, "method"),
                text(record, "target"),
                text(record, "actor"),
                text(record, "result"),
                text(record, "duration_ms"),
            ]
        })
        .collect();
    let mut lines = table(
        &["SEQ", "TIME", "METHOD", "TARGET", "ACTOR", "RESULT", "MS"],
        rows,
    );
    if data.get("truncated") == Some(&Value::Bool(true)) {
        lines.push(format!(
            "showing {} of {} matching records",
            text(data, "returned"),
            text(data, "matched")
        ));
    }
    lines
}

fn history_verify(data: &Value) -> Vec<String> {
    let mut lines = kv(&[
        ("ok", boolean(data, "ok")),
        ("files", number(data, "files")),
        ("lines", number(data, "lines")),
    ]);
    match data.get("first_break") {
        Some(first) if first.is_object() => lines.push(format!(
            "first_break: {}:{}: {}",
            text(first, "file"),
            text(first, "line"),
            text(first, "reason")
        )),
        _ => lines.push("first_break: none".to_string()),
    }
    lines
}

fn gc(data: &Value) -> Vec<String> {
    let mut lines = vec![
        format!("dry_run: {}", boolean(data, "dry_run")),
        format!(
            "reclaimed: {} item(s), {} bytes",
            data.get("removed")
                .and_then(Value::as_array)
                .map_or(0, Vec::len),
            number(data, "bytes_freed")
        ),
    ];
    if let Some(items) = data.get("removed").and_then(Value::as_array) {
        if items.is_empty() {
            lines.push("nothing to reclaim".to_string());
        } else {
            let rows = items
                .iter()
                .map(|item| {
                    vec![
                        text(item, "kind"),
                        text(item, "id"),
                        text(item, "bytes"),
                        text(item, "path"),
                    ]
                })
                .collect();
            lines.extend(table(&["KIND", "ID", "BYTES", "PATH"], rows));
        }
    }
    if let Some(items) = data.get("skipped").and_then(Value::as_array) {
        if !items.is_empty() {
            let rows = items
                .iter()
                .map(|item| vec![text(item, "id"), text(item, "reason")])
                .collect();
            lines.push("skipped:".to_string());
            lines.extend(indent(table(&["ID", "REASON"], rows), 2));
        }
    }
    lines
}

fn fallback(data: &Value) -> Vec<String> {
    if data.is_object() && data.as_object().is_some_and(Map::is_empty) {
        return vec!["{}".to_string()];
    }
    pretty(data)
}

fn warnings_lines(data: &Value) -> Vec<String> {
    data.get("warnings")
        .and_then(Value::as_array)
        .map(|warnings| {
            warnings
                .iter()
                .filter_map(Value::as_str)
                .map(|warning| format!("warning: {warning}"))
                .collect()
        })
        .unwrap_or_default()
}

/// Success envelope from K3: `{ok, data, warnings, job}`.
pub fn success_envelope(data: &Value) -> Value {
    let warnings = data
        .get("warnings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let job = data.get("job").cloned().unwrap_or(Value::Null);
    json!({
        "ok": true,
        "data": data,
        "warnings": warnings,
        "job": job,
    })
}

/// Failure envelope from K3/K14: `{ok, error}` plus the two optional fields
/// `job` (a `--wait` timeout) and `data` (only `doctor`). The hard stop passes
/// `None, None`, which is the only shape it may have.
pub fn failure_envelope_with(error: &CliError, job: Option<&Value>, data: Option<&Value>) -> Value {
    let mut object = Map::new();
    object.insert("ok".to_string(), Value::Bool(false));
    object.insert("error".to_string(), error.error_value());
    // The hard stop is the one failure shape with nothing but ok and error.
    if !error.is_user_in_control() {
        if let Some(job) = job {
            object.insert("job".to_string(), job.clone());
        }
        if let Some(data) = data {
            object.insert("data".to_string(), data.clone());
        }
    }
    Value::Object(object)
}

/// Failure envelope without the optional fields (normal errors and the hard
/// stop).
pub fn failure_envelope(error: &CliError) -> Value {
    failure_envelope_with(error, None, None)
}

/// Captured stream plus the number of bytes that did not fit.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CappedStream {
    bytes: Vec<u8>,
    dropped_bytes: u64,
}

impl CappedStream {
    /// Append raw output and keep only the last [`STREAM_JSON_CAP_BYTES`]
    /// bytes (K14/K16). If the cut lands inside a multi-byte UTF-8 sequence,
    /// the continuation bytes are dropped too, so the retained segment never
    /// starts in the middle of a character.
    pub fn push(&mut self, chunk: &[u8]) {
        self.bytes.extend_from_slice(chunk);
        if self.bytes.len() <= STREAM_JSON_CAP_BYTES {
            return;
        }
        let mut cut = self.bytes.len() - STREAM_JSON_CAP_BYTES;
        while cut < self.bytes.len() && (self.bytes[cut] & 0xc0) == 0x80 {
            cut += 1;
        }
        if cut > 0 {
            self.dropped_bytes = self.dropped_bytes.saturating_add(cut as u64);
            self.bytes.drain(..cut);
        }
    }

    /// The retained bytes rendered with replacement characters for invalid
    /// UTF-8 (the `stdout`/`stderr` string field in `--json`).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    /// Present only when the retained segment is not valid UTF-8 (K16).
    pub fn b64(&self) -> Option<String> {
        if std::str::from_utf8(&self.bytes).is_err() {
            Some(sysemble_api::base64_encode(&self.bytes))
        } else {
            None
        }
    }

    pub fn dropped_bytes(&self) -> u64 {
        self.dropped_bytes
    }
}

/// Both captured streams for a streaming method in `--json` mode.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StreamCapture {
    pub stdout: CappedStream,
    pub stderr: CappedStream,
}

impl StreamCapture {
    pub fn push(&mut self, kind: sysemble_api::EventKind, data: &[u8]) {
        match kind {
            sysemble_api::EventKind::Stdout => self.stdout.push(data),
            sysemble_api::EventKind::Stderr => self.stderr.push(data),
            sysemble_api::EventKind::Progress => {}
        }
    }

    /// Add the captured streams and their dropped-byte counts to the result.
    /// `stdout`/`stderr` are always lossy strings; `stdout_b64`/`stderr_b64`
    /// appear only when the retained segment is not valid UTF-8 (K16).
    pub fn merge(&self, result: &Value) -> Value {
        let mut object = match result {
            Value::Object(object) => object.clone(),
            other => {
                let mut map = Map::new();
                map.insert("result".to_string(), other.clone());
                map
            }
        };
        object.insert("stdout".to_string(), Value::String(self.stdout.text()));
        object.insert("stderr".to_string(), Value::String(self.stderr.text()));
        object.remove("stdout_b64");
        object.remove("stderr_b64");
        if let Some(encoded) = self.stdout.b64() {
            object.insert("stdout_b64".to_string(), Value::String(encoded));
        }
        if let Some(encoded) = self.stderr.b64() {
            object.insert("stderr_b64".to_string(), Value::String(encoded));
        }
        object.insert(
            "stdout_dropped_bytes".to_string(),
            Value::Number(self.stdout.dropped_bytes().into()),
        );
        object.insert(
            "stderr_dropped_bytes".to_string(),
            Value::Number(self.stderr.dropped_bytes().into()),
        );
        // K14 lists the six exec fields; `job` stays only when `--detach`
        // actually produced one.
        if object.get("job").is_some_and(Value::is_null) {
            object.remove("job");
        }
        Value::Object(object)
    }
}

fn table(headers: &[&str], rows: Vec<Vec<String>>) -> Vec<String> {
    let mut widths: Vec<usize> = headers.iter().map(|header| header.len()).collect();
    for row in &rows {
        for (index, cell) in row.iter().enumerate() {
            if index < widths.len() {
                widths[index] = widths[index].max(cell.chars().count());
            }
        }
    }
    let mut lines = vec![render_row(
        &headers
            .iter()
            .map(|header| header.to_string())
            .collect::<Vec<_>>(),
        &widths,
    )];
    for row in rows {
        lines.push(render_row(&row, &widths));
    }
    lines
}

fn render_row(cells: &[String], widths: &[usize]) -> String {
    let mut line = String::new();
    for (index, cell) in cells.iter().enumerate() {
        if index + 1 == cells.len() {
            line.push_str(cell);
        } else {
            line.push_str(cell);
            let pad = widths.get(index).copied().unwrap_or(0) + 2 - cell.chars().count();
            line.push_str(&" ".repeat(pad.max(1)));
        }
    }
    line.trim_end().to_string()
}

fn kv(pairs: &[(&str, String)]) -> Vec<String> {
    let width = pairs
        .iter()
        .map(|(key, _)| key.chars().count())
        .max()
        .unwrap_or(0);
    pairs
        .iter()
        .map(|(key, value)| format!("  {key:width$}  {value}", key = key, width = width))
        .collect()
}

fn indent(lines: Vec<String>, spaces: usize) -> Vec<String> {
    let prefix = " ".repeat(spaces);
    lines
        .into_iter()
        .map(|line| format!("{prefix}{line}"))
        .collect()
}

fn prefix_lines(text: &str, prefix: &str) -> Vec<String> {
    text.lines().map(|line| format!("{prefix}{line}")).collect()
}

fn pretty(value: &Value) -> Vec<String> {
    serde_json::to_string_pretty(value)
        .unwrap_or_else(|_| value.to_string())
        .lines()
        .map(str::to_string)
        .collect()
}

fn text(data: &Value, field: &str) -> String {
    match data.get(field) {
        None | Some(Value::Null) => "-".to_string(),
        Some(Value::String(value)) => value.clone(),
        Some(Value::Bool(value)) => value.to_string(),
        Some(Value::Number(value)) => value.to_string(),
        Some(Value::Array(items)) if items.is_empty() => "-".to_string(),
        Some(other) => other.to_string(),
    }
}

fn number(data: &Value, field: &str) -> String {
    match data.get(field).and_then(Value::as_u64) {
        Some(value) => value.to_string(),
        None => text(data, field),
    }
}

fn boolean(data: &Value, field: &str) -> String {
    match data.get(field).and_then(Value::as_bool) {
        Some(value) => value.to_string(),
        None => text(data, field),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_lists_say_they_are_empty() {
        assert_eq!(
            method_lines("env.list", &json!({"envs": []})),
            ["no workspaces"]
        );
        assert_eq!(method_lines("job.list", &json!({"jobs": []})), ["no jobs"]);
        assert_eq!(
            method_lines("env.checkpoints", &json!({"checkpoints": []})),
            ["no checkpoints"]
        );
        assert_eq!(
            method_lines("history.query", &json!({"records": []})),
            ["no operation records"]
        );
    }

    #[test]
    fn tables_align_columns() {
        let lines = method_lines(
            "env.list",
            &json!({"envs": [
                {"name": "dev", "state": "ready", "address": "192.168.64.200",
                 "owner": "agent", "session": "default", "memory_mb": 4096},
                {"name": "a", "state": "stopped", "address": null,
                 "owner": "user", "session": "default", "memory_mb": 2048}
            ]}),
        );
        assert_eq!(lines[0].split_whitespace().next(), Some("NAME"));
        assert!(lines[1].starts_with("dev"));
        assert!(lines[2].starts_with("a"));
    }

    #[test]
    fn streams_are_capped_at_the_constant_and_count_dropped_bytes() {
        let mut stream = CappedStream::default();
        let chunk = "x".repeat(1024);
        for _ in 0..300 {
            stream.push(chunk.as_bytes());
        }
        assert_eq!(stream.text().len(), STREAM_JSON_CAP_BYTES);
        assert_eq!(
            stream.dropped_bytes(),
            (300 * 1024 - STREAM_JSON_CAP_BYTES) as u64
        );
    }

    #[test]
    fn cap_keeps_the_tail_and_never_splits_a_utf8_character() {
        let mut stream = CappedStream::default();
        stream.push("a".repeat(STREAM_JSON_CAP_BYTES - 1).as_bytes());
        stream.push("é".as_bytes());
        assert!(stream.text().is_char_boundary(stream.text().len()));
        assert_eq!(stream.text().len(), STREAM_JSON_CAP_BYTES);
        assert!(stream.text().ends_with('é'));
        assert_eq!(stream.dropped_bytes(), 1);
    }

    #[test]
    fn cap_keeps_the_most_recent_bytes() {
        let mut stream = CappedStream::default();
        stream.push(b"OLD-START");
        stream.push("x".repeat(STREAM_JSON_CAP_BYTES).as_bytes());
        stream.push(b"NEW-END");
        assert_eq!(stream.text().len(), STREAM_JSON_CAP_BYTES);
        assert!(stream.text().ends_with("NEW-END"));
        assert!(!stream.text().contains("OLD-START"));
        assert_eq!(
            stream.dropped_bytes(),
            ("OLD-START".len() + "NEW-END".len()) as u64
        );
    }

    #[test]
    fn capture_merges_both_streams_into_the_result() {
        let mut capture = StreamCapture::default();
        capture.push(sysemble_api::EventKind::Stdout, b"out");
        capture.push(sysemble_api::EventKind::Stderr, b"err");
        let merged = capture.merge(&json!({"exit_code": 3, "duration_ms": 1, "job": null}));
        assert_eq!(merged["stdout"], "out");
        assert_eq!(merged["stderr"], "err");
        assert_eq!(merged["exit_code"], 3);
        assert_eq!(merged["stdout_dropped_bytes"], 0);
    }

    #[test]
    fn capture_adds_b64_only_for_invalid_utf8_and_counts_raw_drops() {
        let mut capture = StreamCapture::default();
        capture.push(sysemble_api::EventKind::Stdout, b"ok");
        capture.push(sysemble_api::EventKind::Stderr, &[0xff, 0xfe]);
        let merged = capture.merge(&json!({"exit_code": 0}));
        assert_eq!(merged["stdout"], "ok");
        assert!(merged.get("stdout_b64").is_none());
        assert_eq!(merged["stderr"], "\u{FFFD}\u{FFFD}");
        assert_eq!(merged["stderr_b64"], "//4=");
        assert_eq!(merged["stderr_dropped_bytes"], 0);
    }

    #[test]
    fn capture_cut_never_starts_mid_character_and_keeps_b64() {
        let mut capture = StreamCapture::default();
        capture.push(
            sysemble_api::EventKind::Stdout,
            "a".repeat(STREAM_JSON_CAP_BYTES - 1).as_bytes(),
        );
        // One byte removed, then the two-byte é that straddles the cap.
        capture.push(sysemble_api::EventKind::Stdout, "é".as_bytes());
        assert_eq!(capture.stdout.text().len(), STREAM_JSON_CAP_BYTES);
        assert!(capture.stdout.text().ends_with('é'));
        assert_eq!(capture.stdout.dropped_bytes(), 1);
        assert!(capture.stdout.b64().is_none());
    }

    #[test]
    fn success_and_failure_envelopes_have_the_contract_keys() {
        let success = success_envelope(&json!({"name": "dev", "job": "j0123456789"}));
        assert_eq!(success["ok"], true);
        assert_eq!(success["job"], "j0123456789");
        assert!(success["warnings"].is_array());

        let body = CliError::new(sysemble_api::ErrorCode::SysembleNotFound, "missing");
        let failure = failure_envelope(&body);
        assert_eq!(failure["ok"], false);
        assert_eq!(failure["error"]["code"], "SYSEMBLE_NOT_FOUND");
    }

    #[test]
    fn diff_text_is_bounded_to_sixty_lines_and_reports_omissions() {
        let added: Vec<String> = (0..100)
            .map(|index| format!("/tmp/added-{index}"))
            .collect();
        let result = json!({
            "files": {"added": added, "removed": [], "modified": []},
            "packages": {"manager": "dpkg", "installed": [], "removed": [], "changed": []},
            "services": {"manager": "systemd", "enabled": [], "disabled": []},
            "accounts": {"users_added": [], "users_removed": [],
                          "groups_added": [], "groups_removed": []},
            "skipped": []
        });
        let lines = diff_lines(&result, DIFF_TEXT_MAX_LINES);
        assert!(
            lines.len() <= DIFF_TEXT_MAX_LINES,
            "diff text has {} lines",
            lines.len()
        );
        assert!(
            lines.last().unwrap().contains("已省略"),
            "last line must report omissions: {:?}",
            lines.last()
        );
    }

    #[test]
    fn small_diff_text_lists_every_item() {
        let result = json!({
            "files": {"added": ["a"], "removed": [], "modified": ["b"]},
            "packages": {"manager": "dpkg", "installed": ["curl"],
                          "removed": [], "changed": []},
            "services": {"manager": "systemd", "enabled": ["sshd"], "disabled": []},
            "accounts": {"users_added": [], "users_removed": [],
                          "groups_added": [], "groups_removed": []},
            "skipped": ["/proc"]
        });
        let lines = diff_lines(&result, DIFF_TEXT_MAX_LINES);
        assert!(lines.len() < DIFF_TEXT_MAX_LINES);
        let text = lines.join("\n");
        for expected in ["a", "b", "curl", "sshd", "/proc"] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
    }

    #[test]
    fn env_diff_without_wait_prints_the_job_and_with_wait_renders_the_payload() {
        let started = json!({"job": "jabc", "from": "c1", "to": null});
        let lines = method_lines("env.diff", &started);
        let text = lines.join("\n");
        assert!(text.contains("jabc"), "{text}");
        assert!(text.contains("c1"), "{text}");

        let payload = json!({
            "baseline": {"kind": "head", "checkpoint": "c1"},
            "files": {"added": [{"path": "/etc/new.conf"}], "removed": [],
                      "modified": [{"path": "/etc/greeting.txt", "reasons": ["size"]}]},
            "packages": {"manager": "dpkg", "installed": [{"name": "tree", "version": "2.2.1"}],
                         "removed": [], "changed": []},
            "services": {"manager": "systemd", "enabled": [],
                         "disabled": [{"scope": "multi-user.target", "unit": "sshd.service"}]},
            "accounts": {"users_added": [{"name": "alice"}], "users_removed": [],
                         "users_modified": [], "groups_added": [], "groups_removed": [],
                         "groups_modified": [], "id_ranges": []},
            "skipped": [],
            "timings_ms": {"temporary_checkpoint": 5, "runner_start": 10, "deliver": 1,
                           "compare": 2, "destroy": 1, "total": 19}
        });
        let waited = json!({
            "job": "jabc", "state": "succeeded", "exit_code": 0,
            "result": payload, "error": null
        });
        let lines = method_lines("job.wait", &waited);
        let text = lines.join("\n");
        assert!(text.contains("baseline: head checkpoint c1"), "{text}");
        assert!(text.contains("/etc/greeting.txt [size]"), "{text}");
        assert!(text.contains("tree 2.2.1"), "{text}");
        assert!(text.contains("multi-user.target: sshd.service"), "{text}");
        assert!(text.contains("alice"), "{text}");
        assert!(lines.len() <= DIFF_TEXT_MAX_LINES, "{} lines", lines.len());
    }

    #[test]
    fn diff_renders_the_guest_object_shape_and_timings() {
        let result = json!({
            "baseline": {"kind": "checkpoint", "checkpoint": "c1"},
            "files": {
                "added": [{"path": "/etc/sysemble-test.conf", "kind": "file"}],
                "removed": [],
                "modified": [{"path": "/etc/hosts", "reasons": ["size", "content"]}]
            },
            "packages": {
                "manager": "dpkg",
                "installed": [{"name": "hello", "version": "2.10-2"}],
                "removed": [],
                "changed": [{"name": "tree", "from": "1.8", "to": "2.1"}]
            },
            "services": {
                "manager": "systemd",
                "enabled": [{"scope": "multi-user.target", "unit": "getty@tty1.service"}],
                "disabled": []
            },
            "accounts": {"users_added": [], "users_removed": [], "users_modified": [],
                         "groups_added": [], "groups_removed": [], "groups_modified": [],
                         "id_ranges": []},
            "skipped": [],
            "timings_ms": {"temporary_checkpoint": 10, "runner_start": 20,
                           "deliver": 1, "compare": 2, "destroy": 3, "total": 36}
        });
        let lines = diff_lines(&result, DIFF_TEXT_MAX_LINES);
        let text = lines.join("\n");
        assert!(text.contains("baseline: checkpoint c1"), "{text}");
        assert!(text.contains("/etc/sysemble-test.conf"), "{text}");
        assert!(text.contains("/etc/hosts [size,content]"), "{text}");
        assert!(text.contains("hello 2.10-2"), "{text}");
        assert!(text.contains("tree 1.8 -> 2.1"), "{text}");
        assert!(
            text.contains("multi-user.target: getty@tty1.service"),
            "{text}"
        );
        assert!(
            text.contains("timings: checkpoint 10 ms, runner 20 ms"),
            "{text}"
        );
        assert!(lines.len() <= DIFF_TEXT_MAX_LINES);
        assert!(!text.contains("(no differences)"), "{text}");
    }

    #[test]
    fn an_empty_guest_diff_says_no_differences() {
        let empty = json!({
            "baseline": {"kind": "base_image", "image": "sysemble-vm:test"},
            "files": {"added": [], "removed": [], "modified": []},
            "packages": {"manager": "dpkg", "installed": [], "removed": [], "changed": []},
            "services": {"manager": "systemd", "enabled": [], "disabled": []},
            "accounts": {"users_added": [], "users_removed": [], "users_modified": [],
                         "groups_added": [], "groups_removed": [], "groups_modified": [],
                         "id_ranges": []},
            "skipped": [],
            "timings_ms": {"temporary_checkpoint": 1, "runner_start": 2, "deliver": 1,
                           "compare": 1, "destroy": 1, "total": 6}
        });
        let lines = diff_lines(&empty, DIFF_TEXT_MAX_LINES);
        let text = lines.join("\n");
        assert!(text.contains("(no differences)"), "{text}");
        assert!(
            text.contains("baseline: base image sysemble-vm:test"),
            "{text}"
        );
        assert!(lines.len() <= DIFF_TEXT_MAX_LINES);
    }

    #[test]
    fn job_wait_diff_header_and_body_stay_within_sixty_lines() {
        let added: Vec<String> = (0..100).map(|index| format!("f{index}")).collect();
        let data = json!({
            "job": "j0123456789",
            "state": "succeeded",
            "exit_code": 0,
            "result": {
                "files": {"added": added, "removed": [], "modified": []},
                "packages": {"manager": "dpkg", "installed": [], "removed": [], "changed": []},
                "services": {"manager": "systemd", "enabled": [], "disabled": []}
            }
        });
        let lines = method_lines("job.wait", &data);
        assert!(
            lines.len() <= DIFF_TEXT_MAX_LINES,
            "job.wait diff text has {} lines",
            lines.len()
        );
    }

    #[test]
    fn each_method_has_a_human_rendering() {
        for spec in sysemble_api::METHODS {
            let lines = method_lines(spec.name, &json!({}));
            if spec.streaming || spec.name == "target.exec" {
                // Streaming output, or target.exec's two raw streams, are
                // written directly rather than through this presentation.
                continue;
            }
            assert!(!lines.is_empty(), "{} has no human presentation", spec.name);
        }
    }

    fn target_partition(number: u64, filesystem: &str, system: bool, added: Vec<Value>) -> Value {
        json!({
            "number": number,
            "filesystem": filesystem,
            "system": system,
            "report": {
                "files": {"added": added, "removed": [], "modified": []},
                "packages": {"manager": "dpkg", "installed": [], "removed": [], "changed": []},
                "services": {"manager": "systemd", "enabled": [], "disabled": []},
                "accounts": {
                    "users_added": [], "users_removed": [],
                    "groups_added": [], "groups_removed": []
                },
                "skipped": []
            }
        })
    }

    fn target_report(disks: Vec<Value>, skipped: Vec<Value>, to: Value) -> Value {
        json!({
            "version": 1,
            "from": "t1",
            "to": to,
            "firmware_vars": "same",
            "disks": disks,
            "skipped": skipped
        })
    }

    #[test]
    fn target_checkpoint_and_restore_are_exact() {
        assert_eq!(
            method_lines("target.checkpoint", &json!({"checkpoint": "t1"})),
            ["t1"]
        );
        assert_eq!(
            method_lines("target.restore", &json!({"checkpoint": "t1"})),
            [
                "restored t1",
                "the disks are back to t1; boot numbers and logs continue"
            ]
        );
    }

    #[test]
    fn target_diff_sections_are_exact() {
        let changed = target_partition(
            1,
            "ext4",
            true,
            vec![
                json!({"path": "a"}),
                json!({"path": "b"}),
                json!({"path": "c"}),
            ],
        );
        let unchanged = target_partition(15, "vfat", false, Vec::new());
        let result = target_report(
            vec![json!({"disk": "main", "partitions": [changed, unchanged]})],
            vec![json!({"disk": "main", "partition": 14, "reason": "no filesystem"})],
            json!("t2"),
        );
        let lines = target_diff_lines(&result, 60);
        assert_eq!(
            lines,
            [
                "target diff: t1 -> t2",
                "main, partition 1 (ext4)",
                "  files:",
                "    added: 3",
                "      a",
                "      b",
                "      c",
                "  packages (dpkg):",
                "  services (systemd):",
                "  accounts:",
                "main, partition 15 (vfat), files only: no differences",
                "skipped: main, partition 14: no filesystem",
            ]
        );
    }

    #[test]
    fn target_diff_first_line_firmware_whole_disk_and_null_partition() {
        let whole = target_partition(0, "ext4", false, Vec::new());
        let mut result = target_report(
            vec![json!({"disk": "main", "partitions": [whole]})],
            vec![json!({"disk": "disk-1", "partition": null, "reason": "cannot attach"})],
            Value::Null,
        );
        result["firmware_vars"] = json!("changed");
        let lines = target_diff_lines(&result, 60);
        assert_eq!(lines[0], "target diff: t1 -> now");
        assert_eq!(lines[1], "firmware variables: changed");
        assert_eq!(
            lines[2],
            "main, whole disk (ext4), files only: no differences"
        );
        assert_eq!(lines[3], "skipped: disk-1: cannot attach");

        result["firmware_vars"] = json!("same");
        let lines = target_diff_lines(&result, 60);
        assert!(!lines
            .iter()
            .any(|line| line.starts_with("firmware variables")));
        result["firmware_vars"] = Value::Null;
        let lines = target_diff_lines(&result, 60);
        assert!(!lines
            .iter()
            .any(|line| line.starts_with("firmware variables")));
    }

    #[test]
    fn target_diff_nothing_to_compare_and_job_status() {
        let empty = target_report(Vec::new(), Vec::new(), json!("t2"));
        assert_eq!(
            target_diff_lines(&empty, 60),
            ["target diff: t1 -> t2", "(nothing to compare)"]
        );
        let status = json!({
            "job": "j1", "kind": "target.diff", "state": "succeeded",
            "env": "dev", "created_at": "T", "started_at": "T",
            "finished_at": "T", "exit_code": 0,
            "result": empty
        });
        let lines = method_lines("job.status", &status);
        assert!(lines.len() <= DIFF_TEXT_MAX_LINES, "{}", lines.len());
        assert!(
            lines.contains(&"target diff: t1 -> t2".to_string()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"(nothing to compare)".to_string()),
            "{lines:?}"
        );
    }

    #[test]
    fn target_diff_body_stays_within_sixty_lines_with_job_header() {
        let many: Vec<Value> = (0..500).map(|i| json!({"path": format!("f{i}")})).collect();
        let one = target_report(
            vec![json!({"disk": "main", "partitions": [target_partition(1, "ext4", true, many)]})],
            Vec::new(),
            json!("t2"),
        );
        let data = json!({"job": "j1", "state": "succeeded", "exit_code": 0, "result": one});
        let lines = method_lines("job.wait", &data);
        assert!(lines.len() <= DIFF_TEXT_MAX_LINES, "{}", lines.len());
        assert!(lines.last().unwrap().contains("省略"), "{:?}", lines.last());

        let three = target_report(
            (0..3)
                .map(|p| {
                    let items: Vec<Value> =
                        (0..200).map(|i| json!({"path": format!("p{p}-f{i}")})).collect();
                    json!({"disk": "main", "partitions": [target_partition(p + 1, "ext4", true, items)]})
                })
                .collect(),
            Vec::new(),
            json!("t2"),
        );
        let data = json!({"job": "j2", "state": "succeeded", "exit_code": 0, "result": three});
        let lines = method_lines("job.wait", &data);
        assert!(lines.len() <= DIFF_TEXT_MAX_LINES, "{}", lines.len());
        assert!(lines.last().unwrap().contains("省略"), "{:?}", lines.last());

        let skipped: Vec<Value> = (0..40)
            .map(|i| json!({"disk": "main", "partition": i, "reason": format!("reason {i}")}))
            .collect();
        let no_disks = target_report(Vec::new(), skipped, json!("t2"));
        let data = json!({"job": "j3", "state": "succeeded", "exit_code": 0, "result": no_disks});
        let lines = method_lines("job.wait", &data);
        assert!(lines.len() <= DIFF_TEXT_MAX_LINES, "{}", lines.len());
        assert!(
            lines.last().unwrap().contains("more skipped"),
            "{:?}",
            lines.last()
        );
    }

    fn check_step(
        index: u64,
        kind: &str,
        verdict: &str,
        params: Value,
        reason: Option<&str>,
        detail: Option<&str>,
    ) -> Value {
        json!({
            "index": index,
            "kind": kind,
            "params": params,
            "verdict": verdict,
            "reason": reason,
            "detail": detail
        })
    }

    fn check_result(verdict: &str, reason: Option<&str>, runs: Vec<Value>) -> Value {
        let mut tally = json!({"pass": 0, "fail": 0, "inconclusive": 0});
        for run in &runs {
            match run["verdict"].as_str().unwrap_or("") {
                "pass" => tally["pass"] = json!(tally["pass"].as_u64().unwrap() + 1),
                "fail" => tally["fail"] = json!(tally["fail"].as_u64().unwrap() + 1),
                _ => tally["inconclusive"] = json!(tally["inconclusive"].as_u64().unwrap() + 1),
            }
        }
        json!({
            "protection": "self_test",
            "verdict": verdict,
            "reason": reason,
            "tally": tally,
            "runs": runs,
            "evidence": null,
            "limitations": []
        })
    }

    #[test]
    fn check_result_renders_pass_and_limitations() {
        let result = check_result(
            "pass",
            None,
            vec![json!({
                "run": 1, "verdict": "pass", "reason": null,
                "steps": [check_step(1, "boot", "pass", json!({}), None, None)]
            })],
        );
        let lines = check_result_lines(&result);
        assert_eq!(
            lines[0],
            "check: pass  (self-test; 1 run: 1 pass, 0 fail, 0 inconclusive)"
        );
        assert!(lines.contains(&"run 1: pass".to_string()));
        assert!(lines
            .iter()
            .any(|line| line.contains("boot") && line.contains("pass")));
        assert_eq!(lines.last().unwrap(), "  (none)");
    }

    #[test]
    fn check_result_renders_fail_and_not_run_without_detail() {
        let result = check_result(
            "fail",
            None,
            vec![json!({
                "run": 1, "verdict": "fail", "reason": null,
                "steps": [
                    check_step(1, "assert", "fail", json!({"exec": "false"}),
                               None, Some("exit 1")),
                    check_step(2, "boot", "inconclusive", json!({}),
                               Some("not_run"), Some("must not be shown"))
                ]
            })],
        );
        let lines = check_result_lines(&result);
        assert_eq!(
            lines[0],
            "check: fail  (self-test; 1 run: 0 pass, 1 fail, 0 inconclusive)"
        );
        assert!(lines.iter().any(|line| line.contains("not run")));
        assert!(!lines.iter().any(|line| line.contains("must not be shown")));
    }

    #[test]
    fn check_result_marks_inconclusive_reason_and_step() {
        let result = check_result(
            "inconclusive",
            Some("no_access"),
            vec![json!({
                "run": 1, "verdict": "inconclusive", "reason": "no_access",
                "steps": [check_step(1, "assert", "inconclusive",
                                     json!({"serial": "x"}), Some("no_access"), None)]
            })],
        );
        let lines = check_result_lines(&result);
        assert_eq!(
            lines[0],
            "check: inconclusive (no_access)  (self-test; 1 run: 0 pass, 0 fail, 1 inconclusive)"
        );
        assert!(lines.contains(&"run 1: inconclusive (no_access)".to_string()));
        assert!(lines.iter().any(|line| line.contains("no access")));
    }

    #[test]
    fn check_result_repeats_six_only_expand_non_pass() {
        let mut runs = Vec::new();
        for number in 1..=5 {
            runs.push(json!({
                "run": number, "verdict": "pass", "reason": null,
                "steps": [check_step(1, "boot", "pass", json!({}), None, None)]
            }));
        }
        runs.push(json!({
            "run": 6, "verdict": "fail", "reason": null,
            "steps": [check_step(1, "assert", "fail", json!({"exec": "false"}),
                                  None, Some("exit 1"))]
        }));
        let result = check_result("fail", None, runs);
        let lines = check_result_lines(&result);
        for number in 1..=5 {
            assert!(lines.contains(&format!("run {number}: pass")));
        }
        assert!(lines.contains(&"run 6: fail".to_string()));
        assert_eq!(lines.iter().filter(|line| line.contains("boot")).count(), 0);
        assert_eq!(
            lines.iter().filter(|line| line.contains("assert")).count(),
            1
        );
    }

    #[test]
    fn check_step_summaries_cover_the_step_shapes() {
        for (kind, params, expected) in [
            ("boot", json!({}), "boot"),
            ("wait", json!({"stage": "login"}), "wait stage=login"),
            (
                "wait",
                json!({"serial": "login:"}),
                "wait serial=\"login:\"",
            ),
            ("wait", json!({"text": "ready"}), "wait text=\"ready\""),
            ("input", json!({"type": "hello"}), "input type=\"hello\""),
            (
                "input",
                json!({"key": ["enter", "esc"]}),
                "input key=enter,esc",
            ),
            (
                "input",
                json!({"type": "hello", "to": "serial"}),
                "input type=\"hello\" to=serial",
            ),
            ("copy", json!({"src": "a", "to": "/b"}), "copy a -> /b"),
            ("copy", json!({"from": "/b", "dst": "a"}), "copy /b <- a"),
            (
                "fault",
                json!({"power_cut": {"after_s": 5}}),
                "fault power_cut after_s=5",
            ),
            (
                "fault",
                json!({"power_cut": {"when_serial": "bye"}}),
                "fault power_cut when_serial=\"bye\"",
            ),
            ("assert", json!({"serial": "ok"}), "assert serial \"ok\""),
            ("assert", json!({"text": "ok"}), "assert text \"ok\""),
            ("assert", json!({"stage": "login"}), "assert stage login"),
            ("assert", json!({"exec": "true"}), "assert exec \"true\""),
            (
                "assert",
                json!({"file_sha256": {"path": "/etc/hosts"}}),
                "assert file_sha256 /etc/hosts",
            ),
        ] {
            assert_eq!(check_step_summary(kind, &params), expected);
        }
    }

    #[test]
    fn check_summary_and_detail_truncate_and_clean_controls() {
        let long = "x".repeat(100);
        let step = check_step(
            1,
            "assert",
            "fail",
            json!({"exec": format!("bad\nline\t{}{}", long, '\u{1b}')}),
            None,
            Some(&format!("first\nsecond\t{}{}", long, '\u{1b}')),
        );
        let line = check_step_line(&step);
        assert!(!line.contains('\n'));
        assert!(!line.contains('\t'));
        assert!(!line.contains('\u{1b}'));
        assert!(line.contains('…'));
        let summary = check_truncate(&long, 40);
        assert_eq!(summary.chars().count(), 40);
        assert!(summary.ends_with('…'));
        let detail = check_truncate(&format!("{long}\tmore"), 80);
        assert_eq!(detail.chars().count(), 80);
        assert!(detail.ends_with('…'));
    }

    fn evidence_manifest() -> Value {
        json!({
            "id": "e7",
            "created_at": "2026-12-05T15:34:56Z",
            "job": "jxil9m1qgsv",
            "workspace": "dev",
            "inputs": {
                "files": [{
                    "role": "image", "path": "out/disk.img",
                    "sha256": "3b1f0c0000000000000000000000000000000000000000000000000000000000",
                    "size": 2147483648u64
                }],
                "check_sha256": "303d92c719510000000000000000000000000000000000000000000000000000",
                "target_sha256": "a89077fc05360000000000000000000000000000000000000000000000000000",
                "base_image": "sysemble-vm:0.4.1",
                "base_image_sha256": "abc0000000000000000000000000000000000000000000000000000000000000",
                "runtime_version": "0.0.1",
                "emulator": {"version": "9.2.0", "machine": "pc-q35", "accel": "hvf", "arch": "x86_64"}
            },
            "environment": "simulated",
            "protection": "sealed",
            "origin": {"workspace": "dev", "checkpoint": "c2", "stage": null},
            "verdict": "pass",
            "reason": null,
            "tally": {"pass": 1, "fail": 0, "inconclusive": 0},
            "runs": [{
                "run": 1, "verdict": "pass", "reason": null,
                "steps": [check_step(1, "boot", "pass", json!({}), None, None)]
            }],
            "limitations": [],
            "previous": {
                "id": "e6",
                "digest": "a68182fc612c0000000000000000000000000000000000000000000000000000"
            }
        })
    }

    fn evidence_get() -> Value {
        json!({
            "manifest": evidence_manifest(),
            "files": [
                {"path": "check.yaml", "size": 344, "sha256": "303d92c719510000000000000000000000000000000000000000000000000000"},
                {"path": "manifest.json", "size": 5381, "sha256": "5fdd382d00190000000000000000000000000000000000000000000000000000"}
            ],
            "digest": "a41f970e2b1f0000000000000000000000000000000000000000000000000000",
            "dir": "/Users/example/Sysemble/evidence/e7"
        })
    }

    #[test]
    fn sealed_result_first_line_and_evidence() {
        let mut result = check_result(
            "pass",
            None,
            vec![json!({
                "run": 1, "verdict": "pass", "reason": null,
                "steps": [check_step(1, "boot", "pass", json!({}), None, None)]
            })],
        );
        result["protection"] = json!("sealed");
        result["evidence"] = json!("e7");
        let lines = check_result_lines(&result);
        assert_eq!(
            lines[0],
            "verdict: pass  (sealed; evidence e7; 1 run: 1 pass, 0 fail, 0 inconclusive)"
        );
        let self_test = check_result(
            "pass",
            None,
            vec![json!({
                "run": 1, "verdict": "pass", "reason": null,
                "steps": [check_step(1, "boot", "pass", json!({}), None, None)]
            })],
        );
        assert_eq!(
            check_result_lines(&self_test)[0],
            "check: pass  (self-test; 1 run: 1 pass, 0 fail, 0 inconclusive)"
        );
    }

    #[test]
    fn evidence_list_has_three_rows_and_empty() {
        let data = json!({"evidence": [
            {"id": "e1", "created_at": "2026-12-05T15:34:56Z", "workspace": "dev",
             "verdict": "pass", "reason": null, "job": "jxil9m1qgsv", "problem": null},
            {"id": "e2", "created_at": "2026-12-05T15:40:02Z", "workspace": "dev",
             "verdict": "inconclusive", "reason": "cancelled", "job": "ja6s3t4bf1k", "problem": null},
            {"id": "e3", "created_at": "2026-12-05T15:41:10Z", "workspace": "dev",
             "verdict": "pass", "reason": null, "job": "jb7", "problem": "directory missing"}
        ]});
        let lines = method_lines("evidence.list", &data);
        assert_eq!(lines[0].split_whitespace().next(), Some("ID"));
        assert!(lines[1].contains("e1") && lines[1].contains("pass"));
        assert!(lines[2].contains("inconclusive/cancelled"));
        assert!(lines[3].contains("! directory missing"));
        assert_eq!(
            method_lines("evidence.list", &json!({"evidence": []})),
            ["no evidence"]
        );
    }

    #[test]
    fn evidence_show_prints_every_section() {
        let lines = method_lines("evidence.get", &evidence_get());
        let text = lines.join(
            "
",
        );
        assert_eq!(
            lines[0],
            "evidence e7  (sealed; simulated)  2026-12-05T15:34:56Z  workspace dev  job jxil9m1qgsv"
        );
        for expected in [
            "verdict: pass  (sealed; evidence e7;",
            "run 1: pass",
            "limitations:",
            "inputs:",
            "image",
            "out/disk.img",
            "sha256 3b1f0c000000",
            "definitions: check sha256 303d92c71951  target sha256 a89077fc0536",
            "verifier: sysemble-vm:0.4.1 (sha256 abc000000000)  runtime 0.0.1  emulator 9.2.0 pc-q35 hvf x86_64",
            "origin: workspace dev, checkpoint c2",
            "previous: e6 (sha256 a68182fc612c)",
            "digest: a41f970e2b1f0000000000000000000000000000000000000000000000000000",
            "files: 2",
            "check.yaml",
            "manifest.json",
            "dir: /Users/example/Sysemble/evidence/e7",
        ] {
            assert!(text.contains(expected), "missing {expected}:\n{text}");
        }
    }

    #[test]
    fn evidence_show_handles_empty_origin_previous_and_inputs() {
        let mut data = evidence_get();
        data["manifest"]["inputs"]["files"] = json!([]);
        data["manifest"]["origin"] = Value::Null;
        data["manifest"]["previous"] = Value::Null;
        data["files"] = json!([]);
        let text = method_lines("evidence.get", &data).join(
            "
",
        );
        assert!(text.contains("inputs:\n  (none)"), "{text}");
        assert!(text.contains("origin: (none)"), "{text}");
        assert!(text.contains("previous: (none)"), "{text}");
        assert!(text.contains("files: 0"), "{text}");
    }

    #[test]
    fn evidence_verify_success_and_empty() {
        assert_eq!(
            method_lines("evidence.verify", &json!({"checked": ["e1", "e2", "e3"]})),
            ["ok: e1 e2 e3"]
        );
        assert_eq!(
            method_lines("evidence.verify", &json!({"checked": []})),
            ["ok: (no evidence)"]
        );
    }

    #[test]
    fn evidence_result_tail_has_inputs_and_directory() {
        let lines = evidence_result_tail(&evidence_get());
        assert!(lines[0] == "inputs:");
        assert!(lines.iter().any(|line| line.contains("out/disk.img")));
        assert_eq!(
            lines.last().unwrap(),
            "evidence: e7  /Users/example/Sysemble/evidence/e7"
        );
        assert_eq!(
            evidence_unavailable_line("e7", "bad\nthing"),
            "evidence: e7  (could not be read: bad thing)"
        );
    }
}
