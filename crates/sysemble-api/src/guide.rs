//! Markdown skill guide generated from the method registry.
//!
//! Contract K10 fixes the shape: the first line is `sysemble skill v<version>`
//! and the last line is `<!-- sysemble-skill-end -->`. Every method has one
//! section with usage, a parameter table, a result table and its error codes.
//! The hand-written usage conventions (design 0004 §5.1) are a placeholder
//! section for now; a later session fills it in without changing the generated
//! structure.

use serde_json::Value;

use crate::error::ErrorCode;
use crate::registry::{CliArg, CliValueKind, MethodSpec, METHODS};
use crate::{PROTOCOL_VERSION, VERSION};

/// First line of the guide.
pub const GUIDE_MARKER_END: &str = "<!-- sysemble-skill-end -->";

/// Render the complete guide.
pub fn render() -> String {
    let mut text = String::new();
    text.push_str(&format!("sysemble skill v{VERSION}\n\n"));
    text.push_str("# Sysemble 使用指南\n\n");
    text.push_str(&format!(
        "本指南由 `sysemble-api` 的方法登记表生成，随已安装的版本走。协议版本 v{PROTOCOL_VERSION}，程序版本 {VERSION}。\n\n"
    ));
    text.push_str("## 使用约定（占位）\n\n");
    text.push_str(
        "（本节是 0004 §5.1 手写使用约定的占位。后面的方法部分由代码里的类型和登记表生成，不需要手写。）\n\n",
    );
    text.push_str("## 本机协议\n\n");
    text.push_str(
        "每个请求一条 Unix 套接字连接，一行一个 JSON 对象；一个请求最多一条结果或一条错误，流式方法在结果前另有零到多条事件。\n\n",
    );
    text.push_str("```text\n");
    text.push_str("→ {\"v\":1,\"id\":\"c1\",\"method\":\"hello\",\"params\":{},\"client\":{\"cli\":\"…\",\"session\":\"default\",\"agent\":\"…\",\"cwd\":\"…\"}}\n");
    text.push_str("← {\"id\":\"c1\",\"event\":\"stdout\",\"data\":\"…\"}\n");
    text.push_str("← {\"id\":\"c1\",\"result\":{…}}\n");
    text.push_str("← {\"id\":\"c1\",\"error\":{\"code\":\"…\",\"message\":\"…\",\"retryable\":false,\"next\":null}}\n");
    text.push_str("```\n\n");
    text.push_str(
        "`SYSEMBLE_NOT_READY`（可重试）表示运行时还没恢复完清单；先轮询 `hello` 直到 `ready` 为真。\n\n",
    );

    for spec in METHODS {
        render_method(&mut text, spec);
    }

    text.push_str(GUIDE_MARKER_END);
    text.push('\n');
    text
}

fn render_method(text: &mut String, spec: &MethodSpec) {
    text.push_str(&format!("## `{}`\n\n", spec.name));
    text.push_str(spec.summary);
    text.push_str("\n\n");
    text.push_str(spec.description);
    text.push_str("\n\n");

    text.push_str(&format!("- 只读：{}\n", yes_no(spec.read_only)));
    text.push_str(&format!("- 返回任务号：{}\n", yes_no(spec.long_running)));
    text.push_str(&format!("- 流式：{}\n", yes_no(spec.streaming)));
    text.push_str(&format!(
        "- 调用方必须是 `user`：{}\n",
        yes_no(spec.requires_user)
    ));
    text.push_str(&format!(
        "- 控制权：{}\n\n",
        if !spec.follows_control() {
            "只读方法，不拦截".to_string()
        } else if spec.read_only {
            "只读，但看的是控制方正在做的事：用户接管该工位时，来自 agent 的请求返回 `SYSEMBLE_USER_IN_CONTROL`".to_string()
        } else {
            "用户接管该工位时，来自 agent 的请求返回 `SYSEMBLE_USER_IN_CONTROL`".to_string()
        }
    ));

    text.push_str("### 用法\n\n");
    match spec.cli {
        Some(_) => {
            text.push_str("```text\n");
            text.push_str(&cli_usage(spec));
            text.push_str("\n```\n\n");
        }
        None => {
            text.push_str("（仅 App 界面；命令行不暴露。）\n\n");
        }
    }
    text.push_str("示例参数：\n\n```json\n");
    text.push_str(&serde_json::to_string_pretty(&(spec.example_params)()).expect("example json"));
    text.push_str("\n```\n\n");

    text.push_str("### 参数\n\n");
    text.push_str(&field_table(&(spec.params_schema)()));
    text.push('\n');

    text.push_str("### 结果\n\n");
    text.push_str(&field_table(&(spec.result_schema)()));
    text.push('\n');

    text.push_str("### 错误码\n\n");
    text.push_str("| 错误码 | 可重试 | 退出码 | 说明 |\n|---|---|---|---|\n");
    for code in spec.possible_errors() {
        text.push_str(&format!(
            "| `{}` | {} | {} | {} |\n",
            code.as_str(),
            yes_no(code.retryable()),
            code.exit_code(),
            code.description()
        ));
    }
    text.push('\n');
}

/// Render the command line for a method from its registry entry.
///
/// Optional arguments are bracketed, repeated arguments get an ellipsis, and
/// arguments after `--` are appended last. `--wait` is a client-side flag for
/// methods that return a job id, so it is added for `long_running` methods.
fn cli_usage(spec: &MethodSpec) -> String {
    let Some(path) = spec.cli else {
        return "（仅 App 界面；命令行不暴露）".to_string();
    };
    let mut usage = format!("sysemble {path}");
    for arg in spec.cli_args.iter().filter(|arg| !arg.trailing) {
        usage.push(' ');
        let token = cli_arg_token(arg);
        if arg.required {
            usage.push_str(&token);
        } else {
            usage.push('[');
            usage.push_str(&token);
            usage.push(']');
        }
        if arg.repeatable {
            usage.push('…');
        }
    }
    for arg in spec.cli_args.iter().filter(|arg| arg.trailing) {
        usage.push_str(" -- ");
        usage.push_str(&cli_arg_token(arg));
        if arg.repeatable {
            usage.push('…');
        }
    }
    if spec.long_running {
        usage.push_str(" [--wait[=秒]]");
    }
    usage
}

fn cli_arg_token(arg: &CliArg) -> String {
    let value = arg.value_name.unwrap_or("VALUE");
    match arg.option {
        Some(option) if arg.kind == CliValueKind::Bool => option.to_string(),
        Some(option) => format!("{option} <{value}>"),
        None => format!("<{value}>"),
    }
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "是"
    } else {
        "否"
    }
}

fn field_table(schema: &Value) -> String {
    let mut text = String::from("| 字段 | 必填 | 类型 | 约束 | 说明 |\n|---|---|---|---|---|\n");
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        text.push_str("| （无字段） | — | — | — | — |\n");
        return text;
    };
    if properties.is_empty() {
        text.push_str("| （无字段） | — | — | — | — |\n");
        return text;
    }
    let required = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    for (name, property) in properties {
        let required = if required.contains(&name.as_str()) {
            "是"
        } else {
            "否"
        };
        let description = property
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        text.push_str(&format!(
            "| `{}` | {} | `{}` | {} | {} |\n",
            cell(name),
            required,
            cell(&type_label(property)),
            cell(&constraint_text(property)),
            cell(description)
        ));
    }
    text
}

fn type_label(schema: &Value) -> String {
    if let Some(types) = schema.get("type") {
        match types {
            Value::String(kind) => return kind.clone(),
            Value::Array(kinds) => {
                return kinds
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" | ")
            }
            _ => {}
        }
    }
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        return format!(
            "enum({})",
            values
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    "any".to_string()
}

fn constraint_text(schema: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(pattern) = schema.get("pattern").and_then(Value::as_str) {
        parts.push(format!("匹配 `{pattern}`"));
    }
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        parts.push(format!(
            "取值为 {}",
            values
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if let Some(items) = schema.get("minItems").and_then(Value::as_u64) {
        parts.push(format!("至少 {items} 项"));
    }
    if let Some(items) = schema.get("maxItems").and_then(Value::as_u64) {
        parts.push(format!("至多 {items} 项"));
    }
    if let Some(length) = schema.get("minLength").and_then(Value::as_u64) {
        parts.push(format!("至少 {length} 字符"));
    }
    if let Some(length) = schema.get("maxLength").and_then(Value::as_u64) {
        parts.push(format!("至多 {length} 字符"));
    }
    match (
        schema.get("minimum").and_then(Value::as_i64),
        schema.get("maximum").and_then(Value::as_i64),
    ) {
        (Some(minimum), Some(maximum)) => parts.push(format!("{minimum}–{maximum}")),
        (Some(minimum), None) => parts.push(format!("≥ {minimum}")),
        (None, Some(maximum)) => parts.push(format!("≤ {maximum}")),
        (None, None) => {}
    }
    if let Some(default) = schema.get("default") {
        parts.push(format!("默认 {}", compact(default)));
    }
    if let Some(pattern) = schema
        .get("propertyNames")
        .and_then(|names| names.get("pattern"))
        .and_then(Value::as_str)
    {
        parts.push(format!("键匹配 `{pattern}`"));
    }
    if let Some(additional) = schema.get("additionalProperties") {
        if additional == &Value::Bool(false) {
            parts.push("不允许额外字段".to_string());
        } else if additional.get("type").and_then(Value::as_str) == Some("string") {
            parts.push("值为字符串".to_string());
        }
    }
    if parts.is_empty() {
        "—".to_string()
    } else {
        parts.join("；")
    }
}

fn compact(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 40 {
        format!("{}…", text.chars().take(40).collect::<String>())
    } else {
        text
    }
}

fn cell(text: &str) -> String {
    text.replace('\n', " ").replace('|', "\\|")
}

/// Error codes that appear in the guide, exposed for tests.
pub fn documented_error_codes() -> Vec<ErrorCode> {
    ErrorCode::ALL.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_starts_and_ends_with_the_contract_markers() {
        let text = render();
        assert_eq!(
            text.lines().next(),
            Some(format!("sysemble skill v{VERSION}").as_str())
        );
        assert_eq!(text.lines().last(), Some(GUIDE_MARKER_END));
    }

    #[test]
    fn every_cli_method_appears() {
        let text = render();
        for spec in METHODS {
            if spec.cli.is_some() {
                assert!(
                    text.contains(&format!("## `{}`", spec.name)),
                    "{} is missing from the guide",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn placeholder_section_is_present() {
        assert!(render().contains("## 使用约定（占位）"));
    }

    #[test]
    fn guide_marks_read_only_task_and_streaming() {
        let text = render();
        let section = |name: &str| {
            let start = text
                .find(&format!("## `{name}`"))
                .unwrap_or_else(|| panic!("{name} section"));
            let end = text[start + 4..]
                .find("\n## `")
                .map(|offset| start + 4 + offset)
                .unwrap_or(text.len());
            text[start..end].to_string()
        };

        let list = section("env.list");
        assert!(list.contains("- 只读：是"));
        assert!(list.contains("- 返回任务号：否"));
        assert!(list.contains("- 流式：否"));

        let up = section("env.up");
        assert!(up.contains("- 只读：否"));
        assert!(up.contains("- 返回任务号：是"));
        assert!(up.contains("[--wait[=秒]]"));

        let exec = section("env.exec");
        assert!(exec.contains("- 流式：是"));
        assert!(exec.contains("-- <ARG>…"), "usage: {exec}");
    }

    #[test]
    fn cli_usage_is_generated_from_the_registry() {
        let text = render();
        assert!(text.contains("sysemble env up [--name <N>]"));
        assert!(text.contains("sysemble env exec [<N>]"));
        assert!(text.contains("sysemble env finish [--keep <N>]…"));
        assert!(text.contains("sysemble job wait <JOB> [--timeout <秒>]"));
        assert!(text.contains("sysemble history [--env <N>] [--method <M>]"));
    }

    #[test]
    fn guide_has_parameter_and_result_tables() {
        let text = render();
        let start = text.find("## `env.up`").expect("env.up section");
        let end = text.find("## `env.list`").expect("env.list section");
        let section = &text[start..end];
        assert!(
            section.contains("| `cpus` | 否 | `integer \\| null` | 1–8 |"),
            "cpus row missing from the guide: {section}"
        );
        assert!(
            section.contains("| `job` | 是 | `string` | — |"),
            "result row missing from the guide"
        );
        assert!(section.contains("### 错误码"));
    }
}
