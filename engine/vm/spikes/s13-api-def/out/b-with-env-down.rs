//! 做法乙：Rust 类型是唯一来源。
//!
//! `serde` 定义线上的形状，`clap` 的派生宏从同一组字段生成命令行，
//! `schemars` 从同一组类型导出 JSON Schema，再拼成对外的接口定义。
//! 验证用的小程序，不是产品代码。

use std::collections::BTreeMap;
use std::env;
use std::fs;

use clap::{Args, Parser, Subcommand};
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Map, Value};

const VERSION: &str = "0.1.0";
const GUIDE_END: &str = "<!-- END OF SYSEMBLE GUIDE -->";
const NAME_PATTERN: &str = "^[a-z][a-z0-9-]{0,31}$";
const ENV_VAR_PATTERN: &str = "^[A-Za-z_][A-Za-z0-9_]*$";

// ---------------------------------------------------------------------------
// 框架：命令行外壳（每个方法只增加一个 enum 变体）
// ---------------------------------------------------------------------------

#[derive(Debug, Parser)]
#[command(name = "s13-b", version = VERSION, about = "Sysemble 接口验证（做法乙：代码为源）")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// 工位：创建、执行
    Env {
        #[command(subcommand)]
        cmd: EnvCmd,
    },
    /// 后台任务：等待
    Job {
        #[command(subcommand)]
        cmd: JobCmd,
    },
    /// 校验一条请求 JSON；合法则打印 OK，非法则逐条列出字段
    Validate {
        /// 请求 JSON 文件；- 表示标准输入
        file: String,
    },
    /// 按类型校验一条结果 JSON
    CheckResult {
        /// 方法名，如 env.up
        method: String,
        /// 结果 JSON 文件
        file: String,
    },
    /// 生成 Markdown 使用指南
    Guide,
    /// 生成契约测试清单（并自检）
    Contract,
    /// 导出对外的接口定义 JSON
    Export,
    /// 校验后交给有类型的处理函数（演示运行时）
    Simulate {
        /// 请求 JSON 文件
        file: String,
    },
}

#[derive(Debug, Subcommand)]
enum EnvCmd {
    /// 创建并启动一个工位。
    Up(EnvUpParams),
    /// 在工位里执行命令，流式返回 stdout/stderr。
    Exec(EnvExecParams),
    /// 停止并删除一个工位。
    Down(EnvDownParams),
}

#[derive(Debug, Subcommand)]
enum JobCmd {
    /// 等待一个后台任务结束，最多等 timeout_s 秒。
    Wait(JobWaitParams),
}

// ---------------------------------------------------------------------------
// 方法 env.up 的类型（一次性的；每加一个方法要照此写一段）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[command(next_help_heading = "参数")]
struct EnvUpParams {
    /// 工位名：小写字母开头，只含小写字母、数字和连字符，最长 32 个字符
    #[arg(value_name = "NAME")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    name: String,

    /// vCPU 数（1–8，默认 4）
    #[arg(long, value_name = "N", default_value_t = 4, value_parser = clap::value_parser!(u8).range(1..=8))]
    #[serde(default = "default_cpus")]
    #[schemars(range(min = 1, max = 8), extend("default" = 4))]
    cpus: u8,

    /// 内存，单位 MiB（2048–16384，默认 4096）
    #[arg(long, value_name = "MB", default_value_t = 4096, value_parser = clap::value_parser!(u64).range(2048..=16384))]
    #[serde(default = "default_memory_mb")]
    #[schemars(range(min = 2048, max = 16384), extend("default" = 4096))]
    memory_mb: u64,

    /// 可选：挂载进工位的仓库路径（宿主路径）
    #[arg(long, value_name = "PATH")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    repo: Option<String>,
}

fn default_cpus() -> u8 {
    4
}
fn default_memory_mb() -> u64 {
    4096
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EnvUpResult {
    /// 工位名
    name: String,
    /// 工位状态
    state: EnvState,
    /// 虚拟机地址
    ip: String,
    /// 可直接执行的 ssh 命令
    ssh_command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum EnvState {
    Running,
    Stopped,
}

// ---------------------------------------------------------------------------
// 方法 env.exec 的类型
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[command(next_help_heading = "参数")]
struct EnvExecParams {
    /// 工位名
    #[arg(long, value_name = "ENV")]
    env: String,

    /// 要执行的命令和参数；命令行上写在 -- 之后
    #[arg(last = true, required = true, num_args = 1.., value_name = "ARG", allow_hyphen_values = true)]
    #[schemars(length(min = 1))]
    argv: Vec<String>,

    /// 可选：超时秒数
    #[arg(long, value_name = "SECONDS")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64", range(min = 1))]
    timeout_s: Option<u64>,

    /// 可选：额外环境变量；键必须是合法 shell 标识符
    #[arg(long = "env-vars", value_name = "KEY=VALUE", value_parser = parse_env_var)]
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        serialize_with = "env_vars_as_map",
        deserialize_with = "env_vars_from_map"
    )]
    #[schemars(schema_with = "env_vars_schema")]
    env_vars: Vec<(String, String)>,
}

fn parse_env_var(s: &str) -> Result<(String, String), String> {
    let (k, v) = s
        .split_once('=')
        .ok_or_else(|| format!("需要 KEY=VALUE 形式，收到 {s:?}"))?;
    Ok((k.to_string(), v.to_string()))
}

fn env_vars_as_map<S: Serializer>(
    pairs: &[(String, String)],
    ser: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = ser.serialize_map(Some(pairs.len()))?;
    for (k, v) in pairs {
        map.serialize_entry(k, v)?;
    }
    map.end()
}

fn env_vars_from_map<'de, D: Deserializer<'de>>(
    de: D,
) -> Result<Vec<(String, String)>, D::Error> {
    let map = BTreeMap::<String, String>::deserialize(de)?;
    Ok(map.into_iter().collect())
}

fn env_vars_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({
        "type": "object",
        "propertyNames": { "pattern": ENV_VAR_PATTERN },
        "additionalProperties": { "type": "string" },
        "description": "可选：额外环境变量；键必须是合法 shell 标识符"
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EnvExecResult {
    /// 远端命令退出码
    #[schemars(range(min = 0, max = 255))]
    exit_code: u8,
    /// 执行耗时，毫秒
    duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StreamEvent {
    /// 事件类型
    event: StreamKind,
    /// 这一段的文本
    data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum StreamKind {
    Stdout,
    Stderr,
}

// ---------------------------------------------------------------------------
// 方法 job.wait 的类型
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[command(next_help_heading = "参数")]
struct JobWaitParams {
    /// 任务号
    #[arg(value_name = "JOB")]
    #[schemars(length(min = 1))]
    job: String,

    /// 可选：最多等多少秒，默认 60
    #[arg(long, value_name = "SECONDS", default_value_t = 60, value_parser = clap::value_parser!(u64).range(1..))]
    #[serde(default = "default_timeout_s")]
    #[schemars(range(min = 1), extend("default" = 60))]
    timeout_s: u64,
}

fn default_timeout_s() -> u64 {
    60
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct JobWaitResult {
    /// 任务号
    job: String,
    /// 任务状态
    state: JobState,
    /// 任务结束时才有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit_code: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum JobState {
    Running,
    Exited,
    Failed,
}

// ---- 第四个方法 env.down 的类型 ----
#[derive(Debug, Clone, Args, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[command(next_help_heading = "参数")]
struct EnvDownParams {
    /// 工位名
    #[arg(value_name = "NAME")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EnvDownResult {
    /// 工位名
    name: String,
    /// 固定为 stopped
    state: EnvDownState,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum EnvDownState {
    Stopped,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Client {
    /// 命令行版本
    cli: String,
    /// 会话标识，来自 SYSEMBLE_SESSION，缺省 default
    session: String,
    /// 调用方 agent 的名字
    agent: String,
    /// 调用方工作目录
    cwd: String,
}

// ---------------------------------------------------------------------------
// 框架：方法清单。每加一个方法，这里加一项（名字、摘要、错误码、例子、用法）。
// ---------------------------------------------------------------------------

struct MethodSpec {
    name: &'static str,
    summary: &'static str,
    description: &'static str,
    streaming: bool,
    long_running: bool,
    errors: &'static [&'static str],
    params: fn() -> Value,
    result: fn() -> Value,
    stream: Option<fn() -> Value>,
    minimal: &'static str,
    invalid: &'static str,
    invalid_note: &'static str,
    usage: &'static str,
}

const METHODS: &[MethodSpec] = &[
    MethodSpec {
        name: "env.up",
        summary: "创建并启动一个工位。",
        description: "幂等：同名工位已存在时直接返回它当前的状态，不重复创建。repo 给出时挂载到工位的 /workspace。",
        streaming: false,
        long_running: false,
        errors: &["SYSEMBLE_INVALID_ARGUMENT", "SYSEMBLE_BUDGET_EXCEEDED"],
        params: schema_value::<EnvUpParams>,
        result: schema_value::<EnvUpResult>,
        stream: None,
        minimal: r#"{"name":"dev"}"#,
        invalid: r#"{"name":"Dev","cpus":99}"#,
        invalid_note: "name 违反模式，cpus 超出 1–8",
        usage: "env up <NAME> [--cpus <N>] [--memory-mb <MB>] [--repo <PATH>]",
    },
    MethodSpec {
        name: "env.exec",
        summary: "在工位里执行命令，流式返回 stdout/stderr。",
        description: "命令行上 -- 之后的所有参数原样进入 argv。stdout/stderr 是零到多条流式事件，最后恰好一条结果。",
        streaming: true,
        long_running: true,
        errors: &[
            "SYSEMBLE_INVALID_ARGUMENT",
            "SYSEMBLE_NOT_FOUND",
            "SYSEMBLE_GUEST_UNREACHABLE",
            "SYSEMBLE_TIMEOUT",
        ],
        params: schema_value::<EnvExecParams>,
        result: schema_value::<EnvExecResult>,
        stream: Some(schema_value::<StreamEvent>),
        minimal: r#"{"env":"dev","argv":["make","test"]}"#,
        invalid: r#"{"env":"dev","argv":["true"],"env_vars":{"1BAD":"x"}}"#,
        invalid_note: "env_vars 的键以数字开头",
        usage: "env exec --env <ENV> [--timeout-s <SECONDS>] [--env-vars <KEY=VALUE>]... -- <ARG>...",
    },
    MethodSpec {
        name: "job.wait",
        summary: "等待一个后台任务结束，最多等 timeout_s 秒。",
        description: "任务已结束时立即返回；仍在运行时最多等到超时，超时返回 SYSEMBLE_TIMEOUT（可重试）。",
        streaming: false,
        long_running: true,
        errors: &["SYSEMBLE_NOT_FOUND", "SYSEMBLE_TIMEOUT"],
        params: schema_value::<JobWaitParams>,
        result: schema_value::<JobWaitResult>,
        stream: None,
        minimal: r#"{"job":"job-1"}"#,
        invalid: r#"{"job":"job-1","timeout_s":"soon"}"#,
        invalid_note: "timeout_s 应为整数",
        usage: "job wait <JOB> [--timeout-s <SECONDS>]",
    },
    MethodSpec {
        name: "env.down",
        summary: "停止并删除一个工位。",
        description: "第四个方法的实验：类型、注册表、命令行、分发四处都要改。",
        streaming: false,
        long_running: false,
        errors: &["SYSEMBLE_INVALID_ARGUMENT", "SYSEMBLE_NOT_FOUND"],
        params: schema_value::<EnvDownParams>,
        result: schema_value::<EnvDownResult>,
        stream: None,
        minimal: r#"{"name":"dev"}"#,
        invalid: r#"{"name":"Dev"}"#,
        invalid_note: "name 违反模式",
        usage: "env down <NAME>",
    },
];

fn error_description(code: &str) -> &'static str {
    match code {
        "SYSEMBLE_INVALID_ARGUMENT" => "参数不对（退出码 64）",
        "SYSEMBLE_NOT_FOUND" => "工位、被测机、任务或检查点不存在（退出码 68）",
        "SYSEMBLE_BUDGET_EXCEEDED" => "超过数量或内存预算（退出码 69）",
        "SYSEMBLE_TIMEOUT" => "等待超时（可重试，退出码 70）",
        "SYSEMBLE_GUEST_UNREACHABLE" => "虚拟机没响应（可重试，退出码 72）",
        _ => "",
    }
}

fn spec(method: &str) -> Option<&'static MethodSpec> {
    METHODS.iter().find(|m| m.name == method)
}

fn schema_value<T: JsonSchema>() -> Value {
    // inline_subschemas：把 enum 等子 schema 内联，指南表格和导出的 JSON 都更好读。
    let settings = schemars::generate::SchemaSettings::draft2020_12()
        .with(|s| s.inline_subschemas = true);
    let schema = settings.into_generator().into_root_schema_for::<T>();
    serde_json::to_value(schema).expect("schema 序列化失败")
}

fn client() -> Client {
    Client {
        cli: VERSION.to_string(),
        session: env::var("SYSEMBLE_SESSION").unwrap_or_else(|_| "default".into()),
        agent: "s13-spike".into(),
        cwd: env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
    }
}

fn envelope(method: &str, params: Value) -> Value {
    json!({
        "v": 1,
        "id": "c1",
        "method": method,
        "params": params,
        "client": client(),
    })
}

// ---------------------------------------------------------------------------
// 框架：校验、指南、契约、导出（与做法甲的同名函数逻辑相同）
// ---------------------------------------------------------------------------

fn validate_at(schema: &Value, value: &Value, base: &str) -> Vec<String> {
    let validator = match jsonschema::validator_for(schema) {
        Ok(v) => v,
        Err(e) => return vec![format!("{base}: 定义的 schema 本身无效: {e}")],
    };
    validator
        .iter_errors(value)
        .map(|e| {
            let p = e.instance_path().as_str();
            let path = if p.is_empty() {
                base.to_string()
            } else {
                format!("{base}{p}")
            };
            format!("{path}: {e}")
        })
        .collect()
}

fn validate_request(req: &Value) -> Vec<String> {
    let Some(obj) = req.as_object() else {
        return vec!["$: 请求必须是 JSON 对象".into()];
    };
    let mut errs = Vec::new();
    const ALLOWED: [&str; 5] = ["v", "id", "method", "params", "client"];
    for k in obj.keys() {
        if !ALLOWED.contains(&k.as_str()) {
            errs.push(format!("/{k}: 未知字段"));
        }
    }
    for k in ALLOWED {
        if !obj.contains_key(k) {
            errs.push(format!("/{k}: 缺少必填字段"));
        }
    }
    match obj.get("v") {
        Some(v) if v == &json!(1) => {}
        Some(v) => errs.push(format!("/v: 期望 1，收到 {v}")),
        None => {}
    }
    match obj.get("id").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => {}
        Some(_) => errs.push("/id: 不能是空字符串".into()),
        None => {}
    }
    let Some(mname) = obj.get("method").and_then(Value::as_str) else {
        return errs;
    };
    let Some(m) = spec(mname) else {
        errs.push(format!(
            "/method: 未知方法 {mname:?}；已定义：{}",
            METHODS
                .iter()
                .map(|m| m.name)
                .collect::<Vec<_>>()
                .join(", ")
        ));
        return errs;
    };
    if let Some(params) = obj.get("params") {
        errs.extend(validate_at(&(m.params)(), params, "/params"));
    }
    if let Some(c) = obj.get("client") {
        errs.extend(validate_at(&schema_value::<Client>(), c, "/client"));
    }
    errs
}

fn type_of(prop: &Value) -> &str {
    match prop.get("type") {
        Some(Value::String(s)) => s,
        _ => "any",
    }
}

fn props(schema: &Value) -> &Map<String, Value> {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .expect("schema 缺少 properties")
}

fn required_list(schema: &Value) -> Vec<String> {
    schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn is_required(schema: &Value, name: &str) -> bool {
    required_list(schema).iter().any(|n| n == name)
}

fn constraint_text(prop: &Value) -> String {
    let mut bits = Vec::new();
    if let Some(p) = prop.get("pattern").and_then(Value::as_str) {
        bits.push(format!("匹配 `{p}`"));
    }
    if let Some(items) = prop.get("minItems").and_then(Value::as_u64) {
        bits.push(format!("至少 {items} 项"));
    }
    if let Some(values) = prop.get("enum").and_then(Value::as_array) {
        bits.push(format!(
            "取值为 {}",
            values
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if let Some(len) = prop.get("minLength").and_then(Value::as_u64) {
        bits.push(format!("至少 {len} 字符"));
    }
    match (
        prop.get("minimum").and_then(Value::as_i64),
        prop.get("maximum").and_then(Value::as_i64),
    ) {
        (Some(min), Some(max)) => bits.push(format!("{min}–{max}")),
        (Some(min), None) => bits.push(format!("≥ {min}")),
        (None, Some(max)) => bits.push(format!("≤ {max}")),
        (None, None) => {}
    }
    if let Some(d) = prop.get("default") {
        bits.push(format!("默认 {d}"));
    }
    if let Some(pn) = prop.get("propertyNames") {
        if let Some(p) = pn.get("pattern").and_then(Value::as_str) {
            bits.push(format!("键匹配 `{p}`"));
        }
    }
    if let Some(ap) = prop.get("additionalProperties") {
        if ap == &json!(false) {
            bits.push("不允许额外字段".into());
        } else if ap.get("type").and_then(Value::as_str) == Some("string") {
            bits.push("值为字符串".into());
        }
    }
    if bits.is_empty() {
        "—".into()
    } else {
        bits.join("；")
    }
}

fn schema_type_label(schema: &Value) -> String {
    if let Some(t) = schema.get("type") {
        match t {
            Value::String(s) => return s.clone(),
            Value::Array(a) => {
                return a
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" | ")
            }
            _ => {}
        }
    }
    if let Some(e) = schema.get("enum").and_then(Value::as_array) {
        return format!(
            "enum({})",
            e.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ")
        );
    }
    "any".into()
}

fn field_table(schema: &Value) -> String {
    let mut s = String::from("| 字段 | 必填 | 类型 | 约束 | 说明 |\n|---|---|---|---|---|\n");
    let Some(ps) = schema.get("properties").and_then(Value::as_object) else {
        return s + "| （无字段） | — | — | — | — |\n";
    };
    for (name, prop) in ps {
        let req = if is_required(schema, name) { "是" } else { "否" };
        let desc = prop.get("description").and_then(Value::as_str).unwrap_or("");
        s.push_str(&format!(
            "| `{name}` | {req} | `{}` | {} | {desc} |\n",
            schema_type_label(prop),
            constraint_text(prop)
        ));
    }
    s
}

fn guide() -> String {
    let mut s = format!(
        "# Sysemble 本机接口使用指南 v1\n\n生成器 {VERSION} · 来源：Rust 类型（做法乙）\n\n"
    );
    s.push_str("Sysemble 本机接口（S13 验证子集）\n\n");
    s.push_str("每个请求是一条 JSON，形状如下：\n\n```json\n");
    s.push_str("{\"v\":1,\"id\":\"c1\",\"method\":\"env.up\",\"params\":{},\"client\":{\"cli\":\"");
    s.push_str(VERSION);
    s.push_str("\",\"session\":\"default\",\"agent\":\"claude-code\",\"cwd\":\"/Users/x/proj\"}}\n```\n\n");
    s.push_str("- `id` 由调用方生成，流式事件和最终结果都带同一个 `id`。\n");
    s.push_str("- 成功只有一条 `result`；失败只有一条 `error`；流式方法在两者之间另有零到多条事件。\n");
    s.push_str("- 错误码是稳定契约，文字可以改。\n\n");
    for m in METHODS {
        s.push_str(&format!("## `{}`\n\n{}\n\n", m.name, m.summary));
        if !m.description.is_empty() {
            s.push_str(&format!("{}\n\n", m.description));
        }
        s.push_str(&format!(
            "- 流式：{}；耗时：{}\n\n",
            if m.streaming { "是" } else { "否" },
            if m.long_running { "是" } else { "否" }
        ));
        s.push_str("### 用法\n\n```text\n");
        s.push_str(m.usage);
        s.push_str("\n```\n\n### 参数\n\n");
        s.push_str(&field_table(&(m.params)()));
        s.push_str("\n### 结果\n\n");
        s.push_str(&field_table(&(m.result)()));
        if let Some(stream) = m.stream {
            s.push_str("\n流式事件（零到多条，发生在结果之前）：\n\n");
            s.push_str(&field_table(&stream()));
        }
        s.push_str("\n### 错误码\n\n| 错误码 | 说明 |\n|---|---|\n");
        if m.errors.is_empty() {
            s.push_str("| — | 无 |\n");
        }
        for code in m.errors {
            s.push_str(&format!("| `{code}` | {} |\n", error_description(code)));
        }
        s.push('\n');
    }
    s.push_str(GUIDE_END);
    s.push('\n');
    s
}

fn contract() -> Result<Value, String> {
    let mut cases = Vec::new();
    for m in METHODS {
        let minimal: Value = serde_json::from_str(m.minimal).expect("minimal 不是 JSON");
        let invalid: Value = serde_json::from_str(m.invalid).expect("invalid 不是 JSON");
        let ok = envelope(m.name, minimal);
        let bad = envelope(m.name, invalid);
        let ok_errs = validate_request(&ok);
        let bad_errs = validate_request(&bad);
        if !ok_errs.is_empty() {
            return Err(format!("{} 的最小合法请求被拒绝：{ok_errs:?}", m.name));
        }
        if bad_errs.is_empty() {
            return Err(format!("{} 的非法请求没有被拒绝", m.name));
        }
        cases.push(json!({
            "method": m.name,
            "success": ok,
            "failure": bad,
            "expected_failure": m.invalid_note,
            "observed_errors": bad_errs,
        }));
    }
    Ok(json!({
        "version": 1,
        "generated_by": VERSION,
        "checked": true,
        "cases": cases,
    }))
}

fn export() -> Value {
    let mut methods = Map::new();
    for m in METHODS {
        let mut obj = Map::new();
        obj.insert("summary".into(), json!(m.summary));
        obj.insert("description".into(), json!(m.description));
        obj.insert("long_running".into(), json!(m.long_running));
        obj.insert("streaming".into(), json!(m.streaming));
        obj.insert("errors".into(), json!(m.errors));
        obj.insert("params".into(), (m.params)());
        obj.insert("result".into(), (m.result)());
        if let Some(stream) = m.stream {
            obj.insert("stream".into(), stream());
        }
        obj.insert(
            "x-contract".into(),
            json!({
                "minimal": serde_json::from_str::<Value>(m.minimal).unwrap(),
                "invalid": serde_json::from_str::<Value>(m.invalid).unwrap(),
                "invalid_note": m.invalid_note,
            }),
        );
        methods.insert(m.name.to_string(), Value::Object(obj));
    }
    json!({
        "version": 1,
        "title": "Sysemble 本机接口（S13 验证子集）",
        "description": "0005 §4.2 报文里的方法子集。做法乙由 Rust 类型导出。",
        "client": schema_value::<Client>(),
        "error_codes": {
            "SYSEMBLE_INVALID_ARGUMENT": "参数不对（退出码 64）",
            "SYSEMBLE_NOT_FOUND": "工位、被测机、任务或检查点不存在（退出码 68）",
            "SYSEMBLE_BUDGET_EXCEEDED": "超过数量或内存预算（退出码 69）",
            "SYSEMBLE_TIMEOUT": "等待超时（可重试，退出码 70）",
            "SYSEMBLE_GUEST_UNREACHABLE": "虚拟机没响应（可重试，退出码 72）"
        },
        "methods": methods,
    })
}

fn read_json(path: &str) -> Result<Value, String> {
    let text = if path == "-" {
        use std::io::Read;
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| format!("读 stdin: {e}"))?;
        s
    } else {
        fs::read_to_string(path).map_err(|e| format!("读 {path}: {e}"))?
    };
    serde_json::from_str(&text).map_err(|e| format!("{path} 不是合法 JSON: {e}"))
}

// ---------------------------------------------------------------------------
// 运行时处理函数拿到的类型（演示用）
// ---------------------------------------------------------------------------

fn handle_env_up(p: EnvUpParams) -> EnvUpResult {
    EnvUpResult {
        name: p.name,
        state: EnvState::Running,
        ip: "192.0.2.10".into(),
        ssh_command: "ssh dev@192.0.2.10".into(),
    }
}

fn handle_env_exec(p: EnvExecParams) -> EnvExecResult {
    println!(
        "（模拟）exec in {}: {:?}, env_vars={}",
        p.env,
        p.argv,
        p.env_vars.len()
    );
    EnvExecResult {
        exit_code: 0,
        duration_ms: 42,
    }
}

fn handle_env_down(p: EnvDownParams) -> EnvDownResult {
    EnvDownResult {
        name: p.name,
        state: EnvDownState::Stopped,
    }
}

fn handle_job_wait(p: JobWaitParams) -> JobWaitResult {
    println!("（模拟）wait {} for {}s", p.job, p.timeout_s);
    JobWaitResult {
        job: p.job,
        state: JobState::Exited,
        exit_code: Some(0),
    }
}

fn main() {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Env { cmd } => match cmd {
            EnvCmd::Up(p) => {
                let req = envelope("env.up", serde_json::to_value(&p).unwrap());
                println!("{}", serde_json::to_string_pretty(&req).unwrap());
                let errs = validate_request(&req);
                if !errs.is_empty() {
                    eprintln!("注意：生成的请求没有通过校验（{} 处）：", errs.len());
                    for e in errs {
                        eprintln!("  {e}");
                    }
                }
            }
            EnvCmd::Exec(p) => {
                let req = envelope("env.exec", serde_json::to_value(&p).unwrap());
                println!("{}", serde_json::to_string_pretty(&req).unwrap());
                let errs = validate_request(&req);
                if !errs.is_empty() {
                    eprintln!("注意：生成的请求没有通过校验（{} 处）：", errs.len());
                    for e in errs {
                        eprintln!("  {e}");
                    }
                }
            }
            EnvCmd::Down(p) => {
                let req = envelope("env.down", serde_json::to_value(&p).unwrap());
                println!("{}", serde_json::to_string_pretty(&req).unwrap());
                let errs = validate_request(&req);
                if !errs.is_empty() {
                    eprintln!("注意：生成的请求没有通过校验（{} 处）：", errs.len());
                    for e in errs {
                        eprintln!("  {e}");
                    }
                }
            }
        },
        Cmd::Job { cmd } => match cmd {
            JobCmd::Wait(p) => {
                let req = envelope("job.wait", serde_json::to_value(&p).unwrap());
                println!("{}", serde_json::to_string_pretty(&req).unwrap());
                let errs = validate_request(&req);
                if !errs.is_empty() {
                    eprintln!("注意：生成的请求没有通过校验（{} 处）：", errs.len());
                    for e in errs {
                        eprintln!("  {e}");
                    }
                }
            }
        },
        Cmd::Validate { file } => match read_json(&file) {
            Ok(req) => {
                let errs = validate_request(&req);
                if errs.is_empty() {
                    let method = req["method"].as_str().unwrap_or("?");
                    println!("OK method={method}");
                } else {
                    println!("INVALID {} 处：", errs.len());
                    for e in &errs {
                        println!("  {e}");
                    }
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("SYSEMBLE_INVALID_ARGUMENT: {e}");
                std::process::exit(64);
            }
        },
        Cmd::CheckResult { method, file } => {
            let Some(m) = spec(&method) else {
                eprintln!("SYSEMBLE_INVALID_ARGUMENT: 未知方法 {method}");
                std::process::exit(64);
            };
            match read_json(&file) {
                Ok(v) => {
                    let errs = validate_at(&(m.result)(), &v, "/result");
                    if errs.is_empty() {
                        println!("OK result method={method}");
                    } else {
                        println!("INVALID result {} 处：", errs.len());
                        for e in errs {
                            println!("  {e}");
                        }
                        std::process::exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("SYSEMBLE_INVALID_ARGUMENT: {e}");
                    std::process::exit(64);
                }
            }
        }
        Cmd::Guide => print!("{}", guide()),
        Cmd::Contract => match contract() {
            Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
            Err(e) => {
                eprintln!("契约自检失败：{e}");
                std::process::exit(1);
            }
        },
        Cmd::Export => println!("{}", serde_json::to_string_pretty(&export()).unwrap()),
        Cmd::Simulate { file } => {
            let req = match read_json(&file) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("SYSEMBLE_INVALID_ARGUMENT: {e}");
                    std::process::exit(64);
                }
            };
            let errs = validate_request(&req);
            if !errs.is_empty() {
                println!("INVALID {} 处：", errs.len());
                for e in errs {
                    println!("  {e}");
                }
                std::process::exit(1);
            }
            let mname = req["method"].as_str().unwrap();
            let params = req["params"].clone();
            // 处理函数拿到的是反序列化后的结构体，不是 Value。
            let result = match mname {
                "env.up" => serde_json::to_value(handle_env_up(
                    serde_json::from_value(params).expect("已通过 schema 校验"),
                )),
                "env.exec" => serde_json::to_value(handle_env_exec(
                    serde_json::from_value(params).expect("已通过 schema 校验"),
                )),
                "job.wait" => serde_json::to_value(handle_job_wait(
                    serde_json::from_value(params).expect("已通过 schema 校验"),
                )),
                "env.down" => serde_json::to_value(handle_env_down(
                    serde_json::from_value(params).expect("已通过 schema 校验"),
                )),
                other => unreachable!("未知方法 {other}"),
            }
            .unwrap();
            println!("{}", serde_json::to_string_pretty(&result).unwrap());
        }
    }
}
