//! 做法甲：`api/v1.json` 是唯一来源。
//!
//! 命令行、请求校验、Markdown 指南、契约清单都在运行时从这份 JSON 生成。
//! 验证用的小程序，不是产品代码。

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::Path;

use clap::{Arg, ArgAction, ArgMatches, Command};
use serde::Deserialize;
use serde_json::{json, Map, Value};

const VERSION: &str = "0.1.0";
const GUIDE_END: &str = "<!-- END OF SYSEMBLE GUIDE -->";
const INCLUDED_API: &str = include_str!("../../api/v1.json");

#[derive(Debug, Deserialize)]
struct Api {
    version: u64,
    title: String,
    #[serde(default)]
    description: String,
    client: Value,
    #[serde(default)]
    error_codes: BTreeMap<String, String>,
    methods: BTreeMap<String, Method>,
}

#[derive(Debug, Deserialize)]
struct Method {
    summary: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    streaming: bool,
    #[serde(default)]
    long_running: bool,
    #[serde(default)]
    errors: Vec<String>,
    params: Value,
    result: Value,
    #[serde(default)]
    stream: Option<Value>,
    #[serde(rename = "x-cli", default)]
    cli: CliHints,
    #[serde(rename = "x-contract")]
    contract: Contract,
}

#[derive(Debug, Default, Deserialize)]
struct CliHints {
    #[serde(default)]
    positional: Vec<String>,
    #[serde(default)]
    trailing: Option<String>,
    #[serde(default)]
    value_names: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct Contract {
    minimal: Value,
    invalid: Value,
    #[serde(default)]
    invalid_note: String,
}

fn load_api() -> Api {
    // 允许用 S13_API 指向做法乙导出的 JSON，验证两份定义可以互操作。
    let text = match env::var("S13_API") {
        Ok(path) => fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("读不了 S13_API={path}: {e}")),
        Err(_) => INCLUDED_API.to_string(),
    };
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("接口定义不是合法 JSON: {e}"))
}

fn kebab(name: &str) -> String {
    name.replace('_', "-")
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

fn help_text(prop: &Value) -> String {
    let desc = prop
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let c = constraint_text(prop);
    if c == "—" {
        desc
    } else if desc.is_empty() {
        format!("（{c}）")
    } else {
        format!("{desc}（{c}）")
    }
}

fn default_value(prop: &Value) -> Option<String> {
    prop.get("default").map(|d| d.to_string())
}

fn arg_for(
    pname: &str,
    prop: &Value,
    method: &Method,
    required: bool,
) -> Option<Arg> {
    let mut arg = Arg::new(pname.to_string())
        .help(help_text(prop))
        .value_name(
            method
                .cli
                .value_names
                .get(pname)
                .cloned()
                .unwrap_or_else(|| pname.to_ascii_uppercase()),
        );
    match type_of(prop) {
        "integer" => {
            let min = prop.get("minimum").and_then(Value::as_i64).unwrap_or(i64::MIN);
            let max = prop.get("maximum").and_then(Value::as_i64).unwrap_or(i64::MAX);
            arg = arg
                .long(kebab(pname))
                .value_parser(clap::value_parser!(i64).range(min..=max));
            if let Some(d) = default_value(prop) {
                arg = arg.default_value(d);
            }
            if required {
                arg = arg.required(true);
            }
        }
        "string" => {
            if method.cli.positional.iter().any(|p| p == pname) {
                arg = arg.required(required);
            } else {
                arg = arg.long(kebab(pname)).required(required);
            }
        }
        "array" => {
            let trailing = method.cli.trailing.as_deref() == Some(pname);
            arg = arg
                .num_args(1..)
                .action(ArgAction::Append)
                .allow_hyphen_values(true)
                .required(required);
            if trailing {
                arg = arg.last(true);
            } else {
                arg = arg.long(kebab(pname));
            }
        }
        "object" => {
            arg = arg
                .long(kebab(pname))
                .value_name("KEY=VALUE")
                .action(ArgAction::Append)
                .required(false);
        }
        _ => return None,
    }
    Some(arg)
}

fn method_command(sub: &str, method: &Method) -> Command {
    let mut cmd = Command::new(sub.to_string())
        .about(method.summary.clone())
        .long_about(if method.description.is_empty() {
            method.summary.clone()
        } else {
            format!("{}\n\n{}", method.summary, method.description)
        });
    for (pname, prop) in props(&method.params) {
        if let Some(arg) = arg_for(pname, prop, method, is_required(&method.params, pname)) {
            cmd = cmd.arg(arg);
        }
    }
    cmd
}

fn cli(api: &Api) -> Command {
    let mut groups: BTreeMap<String, Command> = BTreeMap::new();
    for (name, method) in &api.methods {
        let (group, sub) = name
            .split_once('.')
            .unwrap_or_else(|| panic!("方法名必须是 group.method: {name}"));
        let group_cmd = groups
            .remove(group)
            .unwrap_or_else(|| Command::new(group.to_string()).about(format!("{group} 相关方法")));
        groups.insert(
            group.to_string(),
            group_cmd.subcommand(method_command(sub, method)),
        );
    }
    let mut root = Command::new("s13-a")
        .version(VERSION)
        .about(format!(
            "Sysemble 接口验证（做法甲：数据为源），接口 v{}",
            api.version
        ));
    for (_, group) in groups {
        root = root.subcommand(group);
    }
    root.subcommand(
        Command::new("validate")
            .about("校验一条请求 JSON；合法则打印 OK，非法则逐条列出字段")
            .arg(
                Arg::new("file")
                    .value_name("FILE")
                    .required(true)
                    .help("请求 JSON 文件；- 表示标准输入"),
            ),
    )
    .subcommand(
        Command::new("check-result")
            .about("按接口定义校验一条结果 JSON")
            .arg(Arg::new("method").value_name("METHOD").required(true))
            .arg(Arg::new("file").value_name("FILE").required(true)),
    )
    .subcommand(
        Command::new("simulate")
            .about("校验后交给处理函数（演示：处理函数拿到 serde_json::Value）")
            .arg(Arg::new("file").value_name("FILE").required(true)),
    )
    .subcommand(Command::new("guide").about("生成 Markdown 使用指南"))
    .subcommand(Command::new("contract").about("生成契约测试清单（并自检）"))
    .subcommand(
        Command::new("schema")
            .about("打印某个方法的参数 / 结果 JSON Schema")
            .arg(Arg::new("method").value_name("METHOD").required(true))
            .arg(
                Arg::new("part")
                    .value_name("PART")
                    .value_parser(["params", "result", "stream"])
                    .default_value("params"),
            ),
    )
}

fn build_params(sm: &ArgMatches, schema: &Value) -> Result<Value, String> {
    let mut out = Map::new();
    for (pname, prop) in props(schema) {
        match type_of(prop) {
            "integer" => {
                if let Some(v) = sm.get_one::<i64>(pname) {
                    out.insert(pname.clone(), json!(v));
                }
            }
            "string" => {
                if let Some(v) = sm.get_one::<String>(pname) {
                    out.insert(pname.clone(), json!(v));
                }
            }
            "array" => {
                if let Some(vs) = sm.get_many::<String>(pname) {
                    out.insert(pname.clone(), json!(vs.collect::<Vec<_>>()));
                }
            }
            "object" => {
                if let Some(vs) = sm.get_many::<String>(pname) {
                    let mut obj = Map::new();
                    for pair in vs {
                        let (k, v) = pair.split_once('=').ok_or_else(|| {
                            format!("--{pname} 需要 KEY=VALUE 形式，收到 {pair:?}")
                        })?;
                        obj.insert(k.to_string(), json!(v));
                    }
                    out.insert(pname.clone(), Value::Object(obj));
                }
            }
            _ => {}
        }
    }
    Ok(Value::Object(out))
}

fn method_from_matches(api: &Api, matches: &ArgMatches) -> Option<(String, Value)> {
    for (mname, method) in &api.methods {
        let (group, sub) = mname.split_once('.')?;
        let Some(gm) = matches.subcommand_matches(group) else {
            continue;
        };
        let Some(sm) = gm.subcommand_matches(sub) else {
            continue;
        };
        let params = build_params(sm, &method.params).unwrap_or_else(|e| {
            eprintln!("SYSEMBLE_INVALID_ARGUMENT: {e}");
            std::process::exit(64);
        });
        return Some((mname.clone(), params));
    }
    None
}

fn client_json() -> Value {
    json!({
        "cli": VERSION,
        "session": env::var("SYSEMBLE_SESSION").unwrap_or_else(|_| "default".into()),
        "agent": "s13-spike",
        "cwd": env::current_dir().map(|p| p.display().to_string()).unwrap_or_default(),
    })
}

fn envelope(api: &Api, method: &str, params: Value) -> Value {
    json!({
        "v": api.version,
        "id": "c1",
        "method": method,
        "params": params,
        "client": client_json(),
    })
}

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

fn validate_request(api: &Api, req: &Value) -> Vec<String> {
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
        Some(v) if v == &json!(api.version) => {}
        Some(v) => errs.push(format!("/v: 期望 {}，收到 {v}", api.version)),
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
    let Some(method) = api.methods.get(mname) else {
        errs.push(format!(
            "/method: 未知方法 {mname:?}；已定义：{}",
            api.methods.keys().cloned().collect::<Vec<_>>().join(", ")
        ));
        return errs;
    };
    if let Some(params) = obj.get("params") {
        errs.extend(validate_at(&method.params, params, "/params"));
    }
    if let Some(client) = obj.get("client") {
        errs.extend(validate_at(&api.client, client, "/client"));
    }
    errs
}

fn method_usage(name: &str, method: &Method) -> String {
    let mut s = name.replace('.', " ");
    let schema = &method.params;
    for (pname, _prop) in props(schema) {
        if !method.cli.positional.iter().any(|p| p == pname) {
            continue;
        }
        let label = method
            .cli
            .value_names
            .get(pname)
            .cloned()
            .unwrap_or_else(|| pname.to_ascii_uppercase());
        if is_required(schema, pname) {
            s.push_str(&format!(" <{label}>"));
        } else {
            s.push_str(&format!(" [{label}]"));
        }
    }
    for (pname, prop) in props(schema) {
        if method.cli.positional.iter().any(|p| p == pname)
            || method.cli.trailing.as_deref() == Some(pname)
        {
            continue;
        }
        let label = method
            .cli
            .value_names
            .get(pname)
            .cloned()
            .unwrap_or_else(|| pname.to_ascii_uppercase());
        let flag = format!("--{} <{label}>", kebab(pname));
        if is_required(schema, pname) {
            s.push(' ');
            s.push_str(&flag);
        } else {
            s.push_str(&format!(" [{flag}]"));
            if type_of(prop) == "object" {
                s.push_str("...");
            }
        }
    }
    if let Some(trailing) = &method.cli.trailing {
        let label = method
            .cli
            .value_names
            .get(trailing)
            .cloned()
            .unwrap_or_else(|| trailing.to_ascii_uppercase());
        s.push_str(&format!(" -- <{label}>..."));
    }
    s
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

fn guide(api: &Api) -> String {
    let mut s = format!(
        "# Sysemble 本机接口使用指南 v{}\n\n生成器 {} · 来源：api/v1.json（做法甲）\n\n",
        api.version, VERSION
    );
    s.push_str(&format!("{}\n\n", api.title));
    if !api.description.is_empty() {
        s.push_str(&format!("{}\n\n", api.description));
    }
    s.push_str("## 通用约定\n\n");
    s.push_str("每个请求是一条 JSON，形状如下：\n\n```json\n");
    s.push_str("{\"v\":1,\"id\":\"c1\",\"method\":\"env.up\",\"params\":{},\"client\":{\"cli\":\"");
    s.push_str(VERSION);
    s.push_str("\",\"session\":\"default\",\"agent\":\"claude-code\",\"cwd\":\"/Users/x/proj\"}}\n```\n\n");
    s.push_str("- `id` 由调用方生成，流式事件和最终结果都带同一个 `id`。\n");
    s.push_str("- 成功只有一条 `result`；失败只有一条 `error`；流式方法在两者之间另有零到多条事件。\n");
    s.push_str("- 错误码是稳定契约，文字可以改。\n\n");

    for (name, method) in &api.methods {
        s.push_str(&format!("## `{name}`\n\n{}\n\n", method.summary));
        if !method.description.is_empty() {
            s.push_str(&format!("{}\n\n", method.description));
        }
        s.push_str(&format!(
            "- 流式：{}；耗时：{}\n",
            if method.streaming { "是" } else { "否" },
            if method.long_running { "是" } else { "否" }
        ));
        s.push_str("\n### 用法\n\n```text\n");
        s.push_str(&method_usage(name, method));
        s.push_str("\n```\n\n### 参数\n\n");
        s.push_str(&field_table(&method.params));
        s.push_str("\n### 结果\n\n");
        s.push_str(&field_table(&method.result));
        if let Some(stream) = &method.stream {
            s.push_str("\n流式事件（零到多条，发生在结果之前）：\n\n");
            s.push_str(&field_table(stream));
        }
        s.push_str("\n### 错误码\n\n| 错误码 | 说明 |\n|---|---|\n");
        if method.errors.is_empty() {
            s.push_str("| — | 无 |\n");
        }
        for code in &method.errors {
            let desc = api.error_codes.get(code).map(String::as_str).unwrap_or("");
            s.push_str(&format!("| `{code}` | {desc} |\n"));
        }
        s.push('\n');
    }
    s.push_str(GUIDE_END);
    s.push('\n');
    s
}

fn contract(api: &Api) -> Result<Value, String> {
    let mut cases = Vec::new();
    for (name, method) in &api.methods {
        let ok = envelope(api, name, method.contract.minimal.clone());
        let bad = envelope(api, name, method.contract.invalid.clone());
        let ok_errs = validate_request(api, &ok);
        let bad_errs = validate_request(api, &bad);
        if !ok_errs.is_empty() {
            return Err(format!("{name} 的最小合法请求被拒绝：{ok_errs:?}"));
        }
        if bad_errs.is_empty() {
            return Err(format!("{name} 的非法请求没有被拒绝"));
        }
        cases.push(json!({
            "method": name,
            "success": ok,
            "failure": bad,
            "expected_failure": method.contract.invalid_note,
            "observed_errors": bad_errs,
        }));
    }
    Ok(json!({
        "version": api.version,
        "generated_by": VERSION,
        "checked": true,
        "cases": cases,
    }))
}

fn simulate(req: &Value) -> Value {
    let method = req["method"].as_str().unwrap_or("");
    let p = &req["params"];
    match method {
        // 处理函数拿到的是 Value，字段只能逐层取。
        "env.up" => json!({
            "name": p["name"].as_str().unwrap_or("?"),
            "state": "running",
            "ip": "192.0.2.10",
            "ssh_command": format!("ssh {}@192.0.2.10", p["name"].as_str().unwrap_or("?")),
        }),
        "env.exec" => {
            let argv: Vec<&str> = p["argv"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            println!("（模拟）exec in {:?}: {argv:?}", p["env"].as_str());
            json!({"exit_code": 0, "duration_ms": 42})
        }
        "job.wait" => {
            println!(
                "（模拟）wait {:?} for {}s",
                p["job"].as_str(),
                p["timeout_s"].as_u64().unwrap_or(60)
            );
            json!({"job": p["job"].as_str().unwrap_or("?"), "state": "exited", "exit_code": 0})
        }
        _ => json!({"error": "unknown"}),
    }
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

fn main() {
    let api = load_api();
    let matches = cli(&api).get_matches();

    if let Some(m) = matches.subcommand_matches("validate") {
        let file = m.get_one::<String>("file").expect("required");
        match read_json(file) {
            Ok(req) => {
                let errs = validate_request(&api, &req);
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
        }
        return;
    }

    if let Some(m) = matches.subcommand_matches("check-result") {
        let method = m.get_one::<String>("method").expect("required");
        let file = m.get_one::<String>("file").expect("required");
        let Some(spec) = api.methods.get(method) else {
            eprintln!("SYSEMBLE_INVALID_ARGUMENT: 未知方法 {method}");
            std::process::exit(64);
        };
        match read_json(file) {
            Ok(v) => {
                let errs = validate_at(&spec.result, &v, "/result");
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
        return;
    }

    if let Some(m) = matches.subcommand_matches("schema") {
        let method = m.get_one::<String>("method").expect("required");
        let part = m.get_one::<String>("part").expect("default");
        let Some(spec) = api.methods.get(method) else {
            eprintln!("SYSEMBLE_INVALID_ARGUMENT: 未知方法 {method}");
            std::process::exit(64);
        };
        let schema = match part.as_str() {
            "result" => &spec.result,
            "stream" => spec
                .stream
                .as_ref()
                .unwrap_or_else(|| panic!("{method} 没有 stream")),
            _ => &spec.params,
        };
        println!("{}", serde_json::to_string_pretty(schema).unwrap());
        return;
    }

    if let Some(m) = matches.subcommand_matches("simulate") {
        let file = m.get_one::<String>("file").expect("required");
        match read_json(file) {
            Ok(req) => {
                let errs = validate_request(&api, &req);
                if !errs.is_empty() {
                    println!("INVALID {} 处：", errs.len());
                    for e in errs {
                        println!("  {e}");
                    }
                    std::process::exit(1);
                }
                println!("{}", serde_json::to_string_pretty(&simulate(&req)).unwrap());
            }
            Err(e) => {
                eprintln!("SYSEMBLE_INVALID_ARGUMENT: {e}");
                std::process::exit(64);
            }
        }
        return;
    }

    if matches.subcommand_matches("guide").is_some() {
        print!("{}", guide(&api));
        return;
    }

    if matches.subcommand_matches("contract").is_some() {
        match contract(&api) {
            Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
            Err(e) => {
                eprintln!("契约自检失败：{e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if let Some((method, params)) = method_from_matches(&api, &matches) {
        let req = envelope(&api, &method, params);
        println!("{}", serde_json::to_string_pretty(&req).unwrap());
        let errs = validate_request(&api, &req);
        if !errs.is_empty() {
            eprintln!("注意：生成的请求没有通过校验（{} 处）：", errs.len());
            for e in errs {
                eprintln!("  {e}");
            }
        }
        return;
    }

    // 没有匹配到任何方法：让 clap 打印帮助并以 2 退出。
    let _ = cli(&api).print_help();
    eprintln!("\n缺少子命令。");
    std::process::exit(2);
}

#[allow(dead_code)]
fn _path_is_file(p: &Path) -> bool {
    p.is_file()
}
