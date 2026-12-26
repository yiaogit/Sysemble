//! Markdown skill guide generated from the method registry.
//!
//! Contract K10 fixes the shape: the first line is `sysemble skill v<version>`
//! and the last line is `<!-- sysemble-skill-end -->`. Every method has one
//! section with usage, a parameter table, a result table and its error codes.
//! The hand-written sections (design 0004 §5.1) are not generated: the
//! command line supplies them through [`render_with_conventions`], and
//! [`render`] shows a placeholder in their place. Every text is rendered in
//! the language asked for (see [`crate::i18n`]).

use serde_json::Value;

use crate::error::ErrorCode;
use crate::i18n::{fill, tr, Lang};
use crate::registry::{CliArg, CliValueKind, MethodSpec, METHODS};
use crate::{PROTOCOL_VERSION, VERSION};

/// Last line of the guide.
pub const GUIDE_MARKER_END: &str = "<!-- sysemble-skill-end -->";

/// Render the complete guide in `lang`, with the placeholder where the
/// hand-written conventions go.
pub fn render(lang: Lang) -> String {
    let placeholder = format!(
        "{}\n\n{}\n\n",
        tr(lang, "## 使用约定（占位）"),
        tr(
            lang,
            "（本节是 0004 §5.1 手写使用约定的占位。后面的方法部分由代码里的类型和登记表生成，不需要手写。）"
        )
    );
    render_with_conventions(lang, &placeholder)
}

/// Render the complete guide in `lang`, with `conventions` (Markdown that
/// ends with a blank line) where the hand-written conventions go.
pub fn render_with_conventions(lang: Lang, conventions: &str) -> String {
    let mut text = String::new();
    text.push_str(&format!("sysemble skill v{VERSION}\n\n"));
    text.push_str(tr(lang, "# Sysemble 使用指南"));
    text.push_str("\n\n");
    text.push_str(&fill(
        lang,
        "本指南由 `sysemble-api` 的方法登记表生成，随已安装的版本走。协议版本 v{protocol}，程序版本 {version}。",
        &[("protocol", &PROTOCOL_VERSION), ("version", &VERSION)],
    ));
    text.push_str("\n\n");
    text.push_str(tr(
        lang,
        "语言：本指南、`--help`、错误说明和命令行输出默认用英文；用 `--lang zh`、环境变量 `SYSEMBLE_LANG=zh` 或 `sysemble config set language zh` 改成中文。命令、参数、字段、错误码和退出码不随语言变化。",
    ));
    text.push_str("\n\n");
    text.push_str(conventions);
    text.push_str(tr(lang, "## 本机协议"));
    text.push_str("\n\n");
    text.push_str(tr(
        lang,
        "每个请求一条 Unix 套接字连接，一行一个 JSON 对象；一个请求最多一条结果或一条错误，流式方法在结果前另有零到多条事件。",
    ));
    text.push_str("\n\n");
    text.push_str("```text\n");
    text.push_str(&format!(
        "→ {{\"v\":{PROTOCOL_VERSION},\"id\":\"c1\",\"method\":\"hello\",\"params\":{{}},\"client\":{{\"cli\":\"…\",\"session\":\"default\",\"agent\":\"…\",\"cwd\":\"…\",\"lang\":\"{}\"}}}}\n",
        lang.as_str()
    ));
    text.push_str("← {\"id\":\"c1\",\"event\":\"stdout\",\"data\":\"…\"}\n");
    text.push_str("← {\"id\":\"c1\",\"result\":{…}}\n");
    text.push_str("← {\"id\":\"c1\",\"error\":{\"code\":\"…\",\"message\":\"…\",\"retryable\":false,\"next\":null}}\n");
    text.push_str("```\n\n");
    text.push_str(tr(
        lang,
        "`SYSEMBLE_NOT_READY`（可重试）表示运行时还没恢复完清单；先轮询 `hello` 直到 `ready` 为真。",
    ));
    text.push_str("\n\n");

    for spec in METHODS {
        render_method(&mut text, spec, lang);
    }

    text.push_str(GUIDE_MARKER_END);
    text.push('\n');
    text
}

fn render_method(text: &mut String, spec: &MethodSpec, lang: Lang) {
    text.push_str(&format!("## `{}`\n\n", spec.name));
    text.push_str(tr(lang, spec.summary));
    text.push_str("\n\n");
    text.push_str(tr(lang, spec.description));
    text.push_str("\n\n");

    let line =
        |source: &str, value: &str| format!("{}\n", fill(lang, source, &[("value", &value)]));
    text.push_str(&line("- 只读：{value}", yes_no(lang, spec.read_only)));
    text.push_str(&line(
        "- 返回任务号：{value}",
        yes_no(lang, spec.long_running),
    ));
    text.push_str(&line("- 流式：{value}", yes_no(lang, spec.streaming)));
    text.push_str(&line(
        "- 调用方必须是 `user`：{value}",
        yes_no(lang, spec.requires_user),
    ));
    let control = if !spec.follows_control() {
        tr(lang, "只读方法，不拦截")
    } else if spec.read_only {
        tr(
            lang,
            "只读，但看的是控制方正在做的事：用户接管该工位时，来自 agent 的请求返回 `SYSEMBLE_USER_IN_CONTROL`",
        )
    } else {
        tr(
            lang,
            "用户接管该工位时，来自 agent 的请求返回 `SYSEMBLE_USER_IN_CONTROL`",
        )
    };
    text.push_str(&line("- 控制权：{value}", control));
    text.push('\n');

    text.push_str(tr(lang, "### 用法"));
    text.push_str("\n\n");
    match spec.cli {
        Some(_) => {
            text.push_str("```text\n");
            text.push_str(&cli_usage(spec, lang));
            text.push_str("\n```\n\n");
        }
        None => {
            text.push_str(tr(lang, "（仅 App 界面；命令行不暴露。）"));
            text.push_str("\n\n");
        }
    }
    text.push_str(tr(lang, "示例参数："));
    text.push_str("\n\n```json\n");
    text.push_str(&serde_json::to_string_pretty(&(spec.example_params)()).expect("example json"));
    text.push_str("\n```\n\n");

    text.push_str(tr(lang, "### 参数"));
    text.push_str("\n\n");
    text.push_str(&field_table(&(spec.params_schema)(), lang));
    text.push('\n');

    text.push_str(tr(lang, "### 结果"));
    text.push_str("\n\n");
    text.push_str(&field_table(&(spec.result_schema)(), lang));
    text.push('\n');

    text.push_str(tr(lang, "### 错误码"));
    text.push_str("\n\n");
    text.push_str(tr(lang, "| 错误码 | 可重试 | 退出码 | 说明 |"));
    text.push_str("\n|---|---|---|---|\n");
    for code in spec.possible_errors() {
        text.push_str(&format!(
            "| `{}` | {} | {} | {} |\n",
            code.as_str(),
            yes_no(lang, code.retryable()),
            code.exit_code(),
            code.description_in(lang)
        ));
    }
    text.push('\n');
}

/// Render the command line for a method from its registry entry.
///
/// Optional arguments are bracketed, repeated arguments get an ellipsis, and
/// arguments after `--` are appended last. `--wait` is a client-side flag for
/// methods that return a job id, so it is added for `long_running` methods.
pub fn cli_usage(spec: &MethodSpec, lang: Lang) -> String {
    let Some(path) = spec.cli else {
        return tr(lang, "（仅 App 界面；命令行不暴露）").to_string();
    };
    let mut usage = format!("sysemble {path}");
    for arg in spec.cli_args.iter().filter(|arg| !arg.trailing) {
        usage.push(' ');
        let token = cli_arg_token(arg, lang);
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
        usage.push_str(&cli_arg_token(arg, lang));
        if arg.repeatable {
            usage.push('…');
        }
    }
    if spec.long_running {
        usage.push_str(&format!(" [--wait[={}]]", tr(lang, "秒")));
    }
    usage
}

/// One argument of a method's command line, as the usage line shows it.
pub fn cli_arg_token(arg: &CliArg, lang: Lang) -> String {
    let value = tr(lang, arg.value_name.unwrap_or("VALUE"));
    match arg.option {
        Some(option) if matches!(arg.kind, CliValueKind::Bool | CliValueKind::Off) => {
            option.to_string()
        }
        Some(option) if arg.kind == CliValueKind::Extra => format!("{option}[={value}]"),
        Some(option) => format!("{option} <{value}>"),
        None => format!("<{value}>"),
    }
}

fn yes_no(lang: Lang, value: bool) -> &'static str {
    match (lang, value) {
        (Lang::Zh, true) => "是",
        (Lang::Zh, false) => "否",
        (Lang::En, true) => "yes",
        (Lang::En, false) => "no",
    }
}

fn field_table(schema: &Value, lang: Lang) -> String {
    let mut text = format!(
        "{}\n|---|---|---|---|---|\n",
        tr(lang, "| 字段 | 必填 | 类型 | 约束 | 说明 |")
    );
    let none = format!("| {} | — | — | — | — |\n", tr(lang, "（无字段）"));
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        text.push_str(&none);
        return text;
    };
    if properties.is_empty() {
        text.push_str(&none);
        return text;
    }
    let required = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    for (name, property) in properties {
        let required = yes_no(lang, required.contains(&name.as_str()));
        let description = property
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        text.push_str(&format!(
            "| `{}` | {} | `{}` | {} | {} |\n",
            cell(name),
            required,
            cell(&type_label(property)),
            cell(&constraint_text(property, lang)),
            cell(tr(lang, description))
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

fn constraint_text(schema: &Value, lang: Lang) -> String {
    let mut parts = Vec::new();
    if let Some(pattern) = schema.get("pattern").and_then(Value::as_str) {
        parts.push(fill(lang, "匹配 `{pattern}`", &[("pattern", &pattern)]));
    }
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        let separator = tr(lang, "、");
        let values = values
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(separator);
        parts.push(fill(lang, "取值为 {values}", &[("values", &values)]));
    }
    if let Some(items) = schema.get("minItems").and_then(Value::as_u64) {
        parts.push(fill(lang, "至少 {n} 项", &[("n", &items)]));
    }
    if let Some(items) = schema.get("maxItems").and_then(Value::as_u64) {
        parts.push(fill(lang, "至多 {n} 项", &[("n", &items)]));
    }
    if let Some(length) = schema.get("minLength").and_then(Value::as_u64) {
        parts.push(fill(lang, "至少 {n} 字符", &[("n", &length)]));
    }
    if let Some(length) = schema.get("maxLength").and_then(Value::as_u64) {
        parts.push(fill(lang, "至多 {n} 字符", &[("n", &length)]));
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
        parts.push(fill(lang, "默认 {value}", &[("value", &compact(default))]));
    }
    if let Some(pattern) = schema
        .get("propertyNames")
        .and_then(|names| names.get("pattern"))
        .and_then(Value::as_str)
    {
        parts.push(fill(lang, "键匹配 `{pattern}`", &[("pattern", &pattern)]));
    }
    if let Some(additional) = schema.get("additionalProperties") {
        if additional == &Value::Bool(false) {
            parts.push(tr(lang, "不允许额外字段").to_string());
        } else if additional.get("type").and_then(Value::as_str) == Some("string") {
            parts.push(tr(lang, "值为字符串").to_string());
        }
    }
    if parts.is_empty() {
        "—".to_string()
    } else {
        parts.join(tr(lang, "；"))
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
        let text = render(Lang::Zh);
        assert_eq!(
            text.lines().next(),
            Some(format!("sysemble skill v{VERSION}").as_str())
        );
        assert_eq!(text.lines().last(), Some(GUIDE_MARKER_END));
    }

    #[test]
    fn every_cli_method_appears() {
        let text = render(Lang::Zh);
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
        assert!(render(Lang::Zh).contains("## 使用约定（占位）"));
    }

    #[test]
    fn guide_marks_read_only_task_and_streaming() {
        let text = render(Lang::Zh);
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
        let text = render(Lang::Zh);
        assert!(text.contains("sysemble env up [--name <N>]"));
        assert!(text.contains("sysemble env exec [<N>]"));
        assert!(text.contains("sysemble env finish [--keep <N>]…"));
        assert!(text.contains("sysemble job wait <JOB> [--timeout <秒>]"));
        assert!(text.contains("sysemble history [--env <N>] [--method <M>]"));
    }

    #[test]
    fn guide_has_parameter_and_result_tables() {
        let text = render(Lang::Zh);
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
