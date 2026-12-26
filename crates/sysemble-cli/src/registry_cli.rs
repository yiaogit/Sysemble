//! The command tree and argument parser generated from `sysemble_api::METHODS`.
//!
//! There is no second list of methods or flags here: the tree is built from
//! each spec's `cli` path and the parser reads `cli_args`. Anything the registry
//! does not describe (`validate`, `plan`, `stages`, `version`, `help` and
//! `version`/`skill`/`doctor`) is handled by `spec_commands.rs` / `command.rs` and is not part of
//! this tree.

use serde_json::{Map, Number, Value};
use sysemble_api::registry::{CliArg, CliValueKind, MethodSpec};
use sysemble_api::{is_env_var_name, METHODS};

use crate::error::CliError;

/// One node of the generated command tree.
#[derive(Clone)]
pub struct Node {
    /// Literal token matched on the command line, e.g. `env`.
    pub segment: &'static str,
    /// Full path from the root, e.g. `env checkpoint`.
    pub path: String,
    /// The method this node runs, if any.
    pub spec: Option<&'static MethodSpec>,
    /// Longer command paths that start with this node.
    pub children: Vec<Node>,
}

impl Node {
    pub fn child(&self, token: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.segment == token)
    }
}

/// Build the whole tree from the registry, preserving registry order.
pub fn tree() -> Vec<Node> {
    let mut roots: Vec<Node> = Vec::new();
    for spec in METHODS {
        let Some(path) = spec.cli else {
            continue;
        };
        let segments: Vec<&'static str> = path.split(' ').collect();
        insert(&mut roots, &segments, "", spec);
    }
    roots
}

fn insert(
    nodes: &mut Vec<Node>,
    segments: &[&'static str],
    prefix: &str,
    spec: &'static MethodSpec,
) {
    let Some((&segment, rest)) = segments.split_first() else {
        return;
    };
    let path = if prefix.is_empty() {
        segment.to_string()
    } else {
        format!("{prefix} {segment}")
    };
    let index = match nodes.iter().position(|node| node.segment == segment) {
        Some(index) => index,
        None => {
            nodes.push(Node {
                segment,
                path: path.clone(),
                spec: None,
                children: Vec::new(),
            });
            nodes.len() - 1
        }
    };
    if rest.is_empty() {
        nodes[index].spec = Some(spec);
    } else {
        insert(&mut nodes[index].children, rest, &path, spec);
    }
}

/// How long the client should wait for a long-running method's job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// No `--wait`.
    None,
    /// `--wait`: let the runtime use its own `job.wait` default.
    Default,
    /// `--wait=<seconds>`.
    Seconds(u64),
}

/// A fully parsed registry-backed invocation.
#[derive(Clone)]
pub struct MethodInvocation {
    pub spec: &'static MethodSpec,
    pub params: Value,
    pub json: bool,
    pub wait: Wait,
    /// The file this command line writes itself and never tells the runtime
    /// of: `target frame --out`.
    pub out: Option<String>,
    /// Those a look at a disk writes: `audit --draft`, `--findings`.
    pub files: Vec<WriteTo>,
}

impl std::fmt::Debug for MethodInvocation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MethodInvocation")
            .field("method", &self.spec.name)
            .field("params", &self.params)
            .field("json", &self.json)
            .field("wait", &self.wait)
            .field("out", &self.out)
            .field("files", &self.files)
            .finish()
    }
}

/// The command line for a method, generated from its registry entry.
pub fn usage(spec: &MethodSpec) -> String {
    let Some(path) = spec.cli else {
        return "sysemble <method>".to_string();
    };
    let mut usage = format!("sysemble {path}");
    // K14 binding rule in the usage line: the optional `[N]` selector first,
    // then options, then required positionals (required binds from the right).
    let non_trailing: Vec<&CliArg> = spec.cli_args.iter().filter(|arg| !arg.trailing).collect();
    for arg in non_trailing
        .iter()
        .filter(|arg| arg.option.is_none() && !arg.required)
    {
        append_usage_argument(&mut usage, arg);
    }
    for arg in non_trailing.iter().filter(|arg| arg.option.is_some()) {
        append_usage_argument(&mut usage, arg);
    }
    for arg in non_trailing
        .iter()
        .filter(|arg| arg.option.is_none() && arg.required)
    {
        append_usage_argument(&mut usage, arg);
    }
    for arg in spec.cli_args.iter().filter(|arg| arg.trailing) {
        usage.push_str(" -- ");
        usage.push_str(&argument_token(arg));
        if arg.repeatable {
            usage.push('…');
        }
    }
    if spec.long_running {
        usage.push_str(&format!(
            " [--wait[={}]]",
            sysemble_api::i18n::tr(crate::lang::current(), "秒")
        ));
    }
    usage
}

fn append_usage_argument(usage: &mut String, arg: &CliArg) {
    usage.push(' ');
    let token = argument_token(arg);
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

/// `--name <N>` / `--full` / `<N>`, used by usage lines and help.
pub fn argument_token(arg: &CliArg) -> String {
    let value = sysemble_api::i18n::tr(crate::lang::current(), arg.value_name.unwrap_or("VALUE"));
    match (arg.option, arg.kind) {
        (Some(option), CliValueKind::Bool | CliValueKind::Off) => option.to_string(),
        (Some(option), CliValueKind::Extra) => format!("{option}[=<{value}>]"),
        (Some(option), _) => format!("{option} <{value}>"),
        (None, _) => format!("<{value}>"),
    }
}

/// What of the result goes into which file of the person's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteTo {
    /// The field that asked for it, which is also where it is in the result.
    pub field: &'static str,
    pub path: String,
}

/// The arguments of a method, as they are sent, and the files that are written
/// here when the answer has come ([`CliValueKind::WriteTo`]).
#[derive(Debug)]
pub struct Arguments {
    pub params: Value,
    pub files: Vec<WriteTo>,
}

/// Parse the tokens after the command path into the method's params object.
///
/// `tokens` still contains the `--` marker (and everything after it); global
/// options have already been removed by `command.rs`.
pub fn parse_arguments(
    spec: &'static MethodSpec,
    tokens: &[String],
) -> Result<Arguments, CliError> {
    let mut values: Map<String, Value> = Map::new();
    let mut positionals: Vec<String> = Vec::new();
    let mut trailing: Vec<String> = Vec::new();
    let mut files = Vec::new();
    let mut after_double_dash = false;
    let mut seen: Vec<&'static str> = Vec::new();
    let has_trailing = spec.cli_args.iter().any(|arg| arg.trailing);

    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        index += 1;

        if !after_double_dash && token == "--" {
            after_double_dash = true;
            continue;
        }

        if !after_double_dash && token.starts_with("--") {
            let (name, inline) = match token.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (token.as_str(), None),
            };
            let Some(arg) = spec.cli_args.iter().find(|arg| arg.option == Some(name)) else {
                return Err(CliError::invalid(format!(
                    "unknown option `{name}` for `{}`",
                    spec.cli.unwrap_or(spec.name)
                ))
                .with_next(usage(spec)));
            };
            if !arg.repeatable && seen.contains(&arg.field) {
                return Err(
                    CliError::invalid(format!("`{name}` may be given at most once"))
                        .with_next(usage(spec)),
                );
            }
            seen.push(arg.field);

            if matches!(arg.kind, CliValueKind::Bool | CliValueKind::Off) {
                if inline.is_some() {
                    return Err(CliError::invalid(format!("`{name}` does not take a value"))
                        .with_next(usage(spec)));
                }
                let on = arg.kind == CliValueKind::Bool;
                values.insert(arg.field.to_string(), Value::Bool(on));
                continue;
            }
            if arg.kind == CliValueKind::Extra {
                // Never the next word: that may be a positional.
                let extra = extra_value(arg, name, inline.as_deref())
                    .map_err(|error| error.with_next(usage(spec)))?;
                values.insert(arg.field.to_string(), extra);
                continue;
            }

            let value = match inline {
                Some(value) => value,
                None => {
                    let Some(next) = tokens.get(index) else {
                        return Err(CliError::invalid(format!("`{name}` requires a value"))
                            .with_next(usage(spec)));
                    };
                    if next == "--" || next.starts_with("--") {
                        return Err(CliError::invalid(format!("`{name}` requires a value"))
                            .with_next(usage(spec)));
                    }
                    index += 1;
                    next.clone()
                }
            };
            if arg.kind == CliValueKind::WriteTo {
                if value.is_empty() {
                    return Err(CliError::invalid(format!("`{name}` requires a file path"))
                        .with_next(usage(spec)));
                }
                values.insert(arg.field.to_string(), Value::Bool(true));
                files.push(WriteTo {
                    field: arg.field,
                    path: value,
                });
                continue;
            }
            insert_value(&mut values, arg, &value).map_err(|error| error.with_next(usage(spec)))?;
            continue;
        }

        if !after_double_dash && token.starts_with('-') && token != "-" {
            return Err(CliError::invalid(format!(
                "unknown option `{token}` for `{}`",
                spec.cli.unwrap_or(spec.name)
            ))
            .with_next(usage(spec)));
        }

        if after_double_dash && has_trailing {
            trailing.push(token.clone());
        } else {
            positionals.push(token.clone());
        }
    }

    // Required options.
    for arg in spec.cli_args.iter().filter(|arg| arg.required) {
        if arg.trailing {
            continue;
        }
        if arg.option.is_some() && !values.contains_key(arg.field) {
            return Err(missing_argument(spec, arg));
        }
    }

    // Positionals: required ones bind from the right so that the optional
    // leading `[N]` can be omitted without swallowing a required script or
    // checkpoint argument. This is the documented-for-now rule; the contract
    // leaves the ambiguity open (see `target/reports/M1-7.md`).
    let positional_args: Vec<&CliArg> = spec
        .cli_args
        .iter()
        .filter(|arg| arg.option.is_none() && !arg.trailing)
        .collect();
    if positionals.len() > positional_args.len() {
        return Err(CliError::invalid(format!(
            "unexpected argument `{}`; `{}` takes at most {} positional argument(s)",
            positionals[positional_args.len()],
            spec.cli.unwrap_or(spec.name),
            positional_args.len()
        ))
        .with_next(usage(spec)));
    }
    let required_positionals = positional_args.iter().filter(|arg| arg.required).count();
    let optional_positionals = positional_args.len() - required_positionals;
    let optional_tokens = positionals
        .len()
        .saturating_sub(required_positionals)
        .min(optional_positionals);
    let mut cursor = 0;
    for arg in positional_args
        .iter()
        .filter(|arg| !arg.required)
        .take(optional_tokens)
    {
        insert_value(&mut values, arg, &positionals[cursor])
            .map_err(|error| error.with_next(usage(spec)))?;
        cursor += 1;
    }
    for arg in positional_args.iter().filter(|arg| arg.required) {
        if cursor < positionals.len() {
            insert_value(&mut values, arg, &positionals[cursor])
                .map_err(|error| error.with_next(usage(spec)))?;
            cursor += 1;
        }
    }
    for arg in &positional_args {
        if arg.required && !values.contains_key(arg.field) {
            return Err(missing_argument(spec, arg));
        }
    }

    if let Some(arg) = spec.cli_args.iter().find(|arg| arg.trailing) {
        if trailing.is_empty() {
            if arg.required {
                return Err(missing_argument(spec, arg));
            }
        } else {
            values.insert(
                arg.field.to_string(),
                Value::Array(trailing.into_iter().map(Value::String).collect()),
            );
        }
    }

    let params = Value::Object(values);
    let problems = sysemble_api::validate::check_params(spec, &params);
    if !problems.is_empty() {
        return Err(CliError::invalid(problems.join("; ")).with_next(usage(spec)));
    }
    Ok(Arguments { params, files })
}

/// `--openscap` is `{}`, and `--openscap=general` is `{"profile": "general"}`.
fn extra_value(arg: &CliArg, name: &str, inline: Option<&str>) -> Result<Value, CliError> {
    let mut extra = Map::new();
    if let Some(value) = inline {
        if value.is_empty() {
            return Err(CliError::invalid(format!(
                "`{name}=` has nothing after the `=`; leave the `=` out or write a value"
            )));
        }
        let key = arg.value_name.unwrap_or("value").to_lowercase();
        extra.insert(key, Value::String(value.to_string()));
    }
    Ok(Value::Object(extra))
}

fn missing_argument(spec: &MethodSpec, arg: &CliArg) -> CliError {
    let label = argument_token(arg);
    CliError::invalid(format!(
        "missing required argument `{label}` for `{}`",
        spec.cli.unwrap_or(spec.name)
    ))
    .with_next(usage(spec))
}

fn insert_value(
    values: &mut Map<String, Value>,
    arg: &CliArg,
    value: &str,
) -> Result<(), CliError> {
    let label = arg.option.unwrap_or(arg.value_name.unwrap_or(arg.field));
    let converted = match arg.kind {
        // An option of these kinds is taken before; a positional is none.
        CliValueKind::Bool | CliValueKind::Off | CliValueKind::Extra | CliValueKind::WriteTo => {
            return Err(CliError::invalid(format!(
                "`{label}` does not take a value"
            )));
        }
        CliValueKind::Integer => parse_integer(value, label)?,
        CliValueKind::Enum => {
            if arg.choices.contains(&value) {
                Value::String(value.to_string())
            } else {
                return Err(CliError::invalid(format!(
                    "`{label}` expects one of {}, got `{value}`",
                    arg.choices
                        .iter()
                        .map(|choice| format!("`{choice}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
        }
        CliValueKind::Map => {
            let Some((key, item)) = value.split_once('=') else {
                return Err(CliError::invalid(format!(
                    "`{label}` expects KEY=VALUE, got `{value}`"
                )));
            };
            if !is_env_var_name(key) {
                return Err(CliError::invalid(format!(
                    "`{label}` key `{key}` is not a valid environment variable name"
                )));
            }
            let entry = values
                .entry(arg.field.to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            let Some(object) = entry.as_object_mut() else {
                return Err(CliError::internal("map argument is not an object"));
            };
            object.insert(key.to_string(), Value::String(item.to_string()));
            return Ok(());
        }
        CliValueKind::Strings => {
            let entry = values
                .entry(arg.field.to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            let Some(array) = entry.as_array_mut() else {
                return Err(CliError::internal("list argument is not an array"));
            };
            array.push(Value::String(value.to_string()));
            return Ok(());
        }
        CliValueKind::FileOrStdin => {
            let (contents, origin) = read_script(value)?;
            values.insert(arg.field.to_string(), Value::String(contents));
            // `env.run` records where the script came from; `origin` is the one
            // params field deliberately not in `cli_args` (the registry's test
            // exempts it).
            values.insert("origin".to_string(), Value::String(origin));
            return Ok(());
        }
        CliValueKind::String if arg.field == "loss_pct" => {
            let parsed = value.parse::<f64>().map_err(|_| {
                CliError::invalid(format!("`{label}` expects a number, got `{value}`"))
            })?;
            Value::Number(Number::from_f64(parsed).ok_or_else(|| {
                CliError::invalid(format!("`{label}` expects a finite number, got `{value}`"))
            })?)
        }
        CliValueKind::String | CliValueKind::Path => Value::String(value.to_string()),
    };
    values.insert(arg.field.to_string(), converted);
    Ok(())
}

fn parse_integer(value: &str, label: &str) -> Result<Value, CliError> {
    match value.parse::<u64>() {
        Ok(number) => Ok(Value::Number(Number::from(number))),
        Err(_) => Err(CliError::invalid(format!(
            "`{label}` expects a non-negative integer, got `{value}`"
        ))),
    }
}

fn read_script(value: &str) -> Result<(String, String), CliError> {
    if value == "-" {
        let mut contents = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut contents).map_err(|error| {
            CliError::invalid(format!(
                "cannot read the script from standard input: {error}"
            ))
        })?;
        return Ok((contents, "-".to_string()));
    }
    let contents = std::fs::read_to_string(value).map_err(|error| {
        CliError::invalid(format!("cannot read script file `{value}`: {error}"))
    })?;
    Ok((contents, value.to_string()))
}

#[cfg(test)]
fn integer_sample(spec: &MethodSpec, arg: &CliArg) -> String {
    if let Some(default) = arg.default {
        return default.to_string();
    }
    if arg.field == "host_port" {
        // 0 or 1024 and up: the smallest that is not 0 would be refused.
        return "18000".to_string();
    }
    let schema = (spec.params_schema)();
    let minimum = schema
        .get("properties")
        .and_then(|properties| properties.get(arg.field))
        .and_then(|field| field.get("minimum"))
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .max(1);
    minimum.to_string()
}

/// Arguments that are mutually exclusive in the registry's semantic checks.
/// Samples must give exactly one of each group.
#[cfg(test)]
pub fn one_of_fields(spec: &MethodSpec) -> &'static [&'static str] {
    match spec.name {
        "target.wait" => &["serial", "text", "stage"],
        "target.input" => &["text", "keys", "pointer"],
        "target.link" => &[
            "delay_ms",
            "jitter_ms",
            "loss_pct",
            "clear",
            "unplug",
            "plug",
        ],
        "target.fault" => &["disk_error", "memory_mb", "clock_to", "clock_by_s", "clear"],
        "review.pack" | "review.diff" => &["review", "node"],
        _ => &[],
    }
}

/// Arguments left out of a sample line because they cannot stand next to the
/// others: `env up --from` excludes `--file` (contract L12). It has a sample
/// line of its own in the tests.
#[cfg(test)]
pub fn left_out_of_samples(spec: &MethodSpec, arg: &CliArg) -> bool {
    spec.name == "env.up" && arg.field == "from"
}

/// One valid sample line per mutually exclusive choice. Methods without such
/// a choice have exactly one sample.
#[cfg(test)]
pub fn sample_argument_variants(spec: &'static MethodSpec, script_path: &str) -> Vec<Vec<String>> {
    if spec.name == "target.copy" {
        let base = sample_arguments_excluding(spec, script_path, &["to", "src", "from", "dst"]);
        let mut into = base.clone();
        into.push("--to=/tmp/inside".to_string());
        into.push("--src=inside".to_string());
        let mut out_of = base;
        out_of.push("--from=/tmp/inside".to_string());
        out_of.push("--dst=outside".to_string());
        return vec![into, out_of];
    }
    let group = one_of_fields(spec);
    if group.is_empty() {
        return vec![sample_arguments_excluding(spec, script_path, &[])];
    }
    group
        .iter()
        .map(|field| {
            let mut args = sample_arguments_excluding(spec, script_path, group);
            let arg = spec
                .cli_args
                .iter()
                .find(|arg| arg.field == *field)
                .expect("group field exists");
            args.push(option_sample(spec, arg));
            args
        })
        .collect()
}

#[cfg(test)]
fn first_group_argument(spec: &MethodSpec) -> Option<&CliArg> {
    let field = one_of_fields(spec).first()?;
    spec.cli_args.iter().find(|arg| arg.field == *field)
}

/// A text value the argument accepts: most take anything, a target save
/// point has to look like one.
#[cfg(test)]
fn text_sample(arg: &CliArg) -> &'static str {
    if arg.value_name == Some("保存点") {
        "t1"
    } else if arg.value_name == Some("STATE") {
        "rs-0123456789ab"
    } else if arg.field == "loss_pct" {
        "10"
    } else if arg.field == "subnet" {
        "10.80.0.0/24"
    } else if arg.field == "clock_to" {
        "2030-01-01T00:00:00Z"
    } else {
        "sample"
    }
}

#[cfg(test)]
fn option_sample(spec: &MethodSpec, arg: &CliArg) -> String {
    let option = arg.option.expect("group options have an option name");
    match arg.kind {
        CliValueKind::Enum => format!("{option}={}", arg.choices[0]),
        CliValueKind::Integer => format!("{option}={}", integer_sample(spec, arg)),
        CliValueKind::Bool | CliValueKind::Off => option.to_string(),
        CliValueKind::Strings if arg.field == "keys" => format!("{option}=enter"),
        CliValueKind::Strings if arg.field == "pointer" => format!("{option}=click:10,20"),
        _ => format!("{option}={}", text_sample(arg)),
    }
}

#[cfg(test)]
fn sample_arguments_excluding(
    spec: &'static MethodSpec,
    script_path: &str,
    excluded: &[&str],
) -> Vec<String> {
    let mut args = Vec::new();
    for arg in spec.cli_args {
        if left_out_of_samples(spec, arg) || excluded.contains(&arg.field) {
            continue;
        }
        if let Some(option) = arg.option {
            match arg.kind {
                CliValueKind::Bool | CliValueKind::Off => args.push(option.to_string()),
                CliValueKind::Enum => args.push(format!("{option}={}", arg.choices[0])),
                CliValueKind::Integer => {
                    args.push(format!("{option}={}", integer_sample(spec, arg)))
                }
                CliValueKind::Map => args.push(format!("{option}=SAMPLE=value")),
                CliValueKind::Strings => args.push(format!("{option}=sample")),
                CliValueKind::FileOrStdin => args.push(format!("{option}={script_path}")),
                CliValueKind::String
                | CliValueKind::Path
                | CliValueKind::Extra
                | CliValueKind::WriteTo => args.push(format!("{option}={}", text_sample(arg))),
            }
        }
    }
    for arg in spec
        .cli_args
        .iter()
        .filter(|arg| arg.option.is_none() && !arg.trailing)
    {
        if arg.kind == CliValueKind::FileOrStdin {
            args.push(script_path.to_string());
        } else {
            args.push(text_sample(arg).to_string());
        }
    }
    if spec.cli_args.iter().any(|arg| arg.trailing) {
        args.push("--".to_string());
        args.push("-flag".to_string());
        args.push("a b".to_string());
        args.push(String::new());
    }
    args
}
#[cfg(test)]
mod tests {
    use super::*;
    use sysemble_api::registry::METHODS;

    fn parse(spec: &'static MethodSpec, args: &[&str]) -> Result<Value, CliError> {
        let tokens: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
        parse_arguments(spec, &tokens).map(|arguments| arguments.params)
    }

    fn temp_script(label: &str) -> (std::path::PathBuf, String) {
        let script = std::env::temp_dir().join(format!(
            "sysemble-cli-{label}-{}-script.sh",
            std::process::id()
        ));
        std::fs::write(&script, "#!/bin/sh\n#@step one\ntrue\n").unwrap();
        let path = script.to_string_lossy().into_owned();
        (script, path)
    }

    /// A value that satisfies the common positional patterns, derived only from
    /// the registry metadata (so a shape change does not need a test edit).
    fn positional_value(arg: &CliArg, script: &str) -> String {
        if arg.kind == CliValueKind::FileOrStdin {
            return script.to_string();
        }
        if arg.field == "env" {
            return "dev".to_string();
        }
        if arg.field == "job" {
            return "j0123456789".to_string();
        }
        if arg.value_name == Some("证据编号") {
            return "e1".to_string();
        }
        if matches!(arg.value_name, Some("保存点" | "STATE")) {
            return text_sample(arg).to_string();
        }
        if arg.field == "checkpoint" || arg.value_name == Some("编号") {
            return "c1".to_string();
        }
        "sample".to_string()
    }

    fn option_value(arg: &CliArg) -> Option<String> {
        match arg.kind {
            CliValueKind::Bool | CliValueKind::Off | CliValueKind::Extra => None,
            CliValueKind::Integer => Some(arg.default.unwrap_or("1").to_string()),
            CliValueKind::Enum => Some(arg.choices.first().copied().unwrap_or("x").to_string()),
            CliValueKind::Map => Some("SAMPLE=value".to_string()),
            CliValueKind::Strings
            | CliValueKind::String
            | CliValueKind::Path
            | CliValueKind::WriteTo => Some(text_sample(arg).to_string()),
            CliValueKind::FileOrStdin => Some("sample".to_string()),
        }
    }

    /// The smallest command line that satisfies every required argument.
    fn minimal_arguments(spec: &MethodSpec, script: &str) -> Vec<String> {
        let mut args = Vec::new();
        for arg in spec.cli_args.iter().filter(|arg| arg.required) {
            if let Some(option) = arg.option {
                match option_value(arg) {
                    Some(value) => args.push(format!("{option}={value}")),
                    None => args.push(option.to_string()),
                }
            }
        }
        if spec.name == "target.copy" {
            args.push("--to=/tmp/inside".to_string());
            args.push("--src=inside".to_string());
        } else if matches!(spec.name, "env.forward" | "target.forward") {
            // Needed with the `add` that is the action's first choice.
            args.push("--guest-port=1".to_string());
        } else if let Some(arg) = first_group_argument(spec) {
            args.push(option_sample(spec, arg));
        }
        let positionals: Vec<&CliArg> = spec
            .cli_args
            .iter()
            .filter(|arg| arg.option.is_none() && !arg.trailing)
            .collect();
        for arg in positionals
            .iter()
            .filter(|arg| !arg.required)
            .chain(positionals.iter().filter(|arg| arg.required))
        {
            args.push(positional_value(arg, script));
        }
        if let Some(arg) = spec
            .cli_args
            .iter()
            .find(|arg| arg.trailing && arg.required)
        {
            args.push("--".to_string());
            args.push("arg".to_string());
            let _ = arg;
        }
        args
    }

    fn insert_before_double_dash(mut args: Vec<String>, extra: String) -> Vec<String> {
        match args.iter().position(|arg| arg == "--") {
            Some(index) => {
                args.insert(index, extra);
                args
            }
            None => {
                args.push(extra);
                args
            }
        }
    }

    #[test]
    fn tree_contains_every_cli_path() {
        let roots = tree();
        fn walk<'a>(nodes: &'a [Node], found: &mut Vec<&'a str>) {
            for node in nodes {
                if node.spec.is_some() {
                    found.push(node.path.as_str());
                }
                walk(&node.children, found);
            }
        }
        let mut found = Vec::new();
        walk(&roots, &mut found);
        found.sort_unstable();
        let mut expected: Vec<&str> = METHODS.iter().filter_map(|spec| spec.cli).collect();
        expected.sort_unstable();
        assert_eq!(found, expected);
    }

    /// K14: besides the optional `[N]` selector there is no second optional
    /// positional argument. This keeps the from-the-right binding unambiguous.
    /// A method that has no selector may have one optional positional of its
    /// own, which is just as unambiguous; the M2 contract (L5) has exactly
    /// one: `evidence verify [<编号>]`.
    #[test]
    fn no_method_has_more_than_one_optional_positional() {
        for spec in METHODS {
            let optional: Vec<&CliArg> = spec
                .cli_args
                .iter()
                .filter(|arg| arg.option.is_none() && !arg.trailing && !arg.required)
                .collect();
            assert!(
                optional.len() <= 1,
                "{} declares {} optional positionals ({:?}); K14 allows only the selector",
                spec.name,
                optional.len(),
                optional.iter().map(|arg| arg.field).collect::<Vec<_>>()
            );
            if let Some(arg) = optional.first() {
                let expected = if spec.name == "evidence.verify" {
                    "id"
                } else {
                    "env"
                };
                assert_eq!(
                    arg.field, expected,
                    "{}: the one optional positional must be the `[N]` selector",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn up_from_parses_and_its_rules_are_checked_before_sending() {
        let spec = sysemble_api::find("env.up").unwrap();
        let params = parse(spec, &["--from", "dev:c4", "--name", "exp"]).unwrap();
        assert_eq!(params["from"], "dev:c4");
        assert_eq!(params["name"], "exp");
        // The three ways the request itself can be wrong.
        for (args, needle) in [
            (
                vec!["--from", "dev", "--name", "exp"],
                "<workspace>:<checkpoint>",
            ),
            (vec!["--from", "dev:c4"], "`name`"),
            (
                vec!["--from", "dev:c4", "--name", "exp", "--file", "env.yaml"],
                "`file`",
            ),
        ] {
            let error = parse(spec, &args).unwrap_err().to_string();
            assert!(error.contains("SYSEMBLE_INVALID_ARGUMENT"), "{error}");
            assert!(error.contains(needle), "{args:?}: {error}");
        }
        // The one argument the generated samples leave out is this one.
        let left_out: Vec<&str> = METHODS
            .iter()
            .flat_map(|spec| {
                spec.cli_args
                    .iter()
                    .filter(move |arg| left_out_of_samples(spec, arg))
                    .map(|arg| arg.field)
            })
            .collect();
        assert_eq!(left_out, ["from"]);
    }

    /// Acceptance item 1: every method with a CLI path parses to a request with
    /// the right method name and params. The method name comes straight from the
    /// registry entry the parser was handed.
    #[test]
    fn every_cli_method_parses_to_the_right_request() {
        let (script, script_path) = temp_script("sample");
        for spec in METHODS {
            if spec.cli.is_none() {
                continue;
            }
            for args in sample_argument_variants(spec, &script_path) {
                let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                let params = parse(spec, &refs)
                    .unwrap_or_else(|error| panic!("{}: {error} (args {args:?})", spec.name));
                let group = one_of_fields(spec);
                let selected = group.iter().find(|field| {
                    let option = spec
                        .cli_args
                        .iter()
                        .find(|arg| arg.field == **field)
                        .and_then(|arg| arg.option)
                        .expect("group option");
                    args.iter()
                        .any(|arg| arg == option || arg.starts_with(&format!("{option}=")))
                });
                for arg in spec.cli_args {
                    if left_out_of_samples(spec, arg) {
                        continue;
                    }
                    if spec.name == "target.copy"
                        && ["to", "src", "from", "dst"].contains(&arg.field)
                    {
                        continue;
                    }
                    if group.contains(&arg.field) {
                        if selected == Some(&arg.field) {
                            assert!(
                                params.get(arg.field).is_some(),
                                "{}: selected group field `{}` missing ({params})",
                                spec.name,
                                arg.field
                            );
                        } else {
                            assert!(
                                params.get(arg.field).is_none(),
                                "{}: unselected group field `{}` present ({params})",
                                spec.name,
                                arg.field
                            );
                        }
                        continue;
                    }
                    let actual = params.get(arg.field);
                    assert!(
                        actual.is_some(),
                        "{}: `{}` did not produce params field `{}` ({params})",
                        spec.name,
                        args.join(" "),
                        arg.field
                    );
                    match arg.kind {
                        CliValueKind::Bool | CliValueKind::WriteTo => {
                            assert_eq!(actual.unwrap(), true, "{}", spec.name)
                        }
                        CliValueKind::Off => assert_eq!(actual.unwrap(), false, "{}", spec.name),
                        CliValueKind::Extra => assert_eq!(
                            actual.unwrap(),
                            &serde_json::json!({
                                arg.value_name.unwrap().to_lowercase(): text_sample(arg),
                            }),
                            "{}",
                            spec.name
                        ),
                        CliValueKind::Integer => {
                            let expected: u64 = integer_sample(spec, arg).parse().unwrap();
                            assert_eq!(actual.unwrap(), expected, "{}", spec.name);
                        }
                        CliValueKind::Enum => {
                            assert_eq!(actual.unwrap(), arg.choices[0], "{}", spec.name)
                        }
                        CliValueKind::Map => {
                            assert_eq!(actual.unwrap()["SAMPLE"], "value", "{}", spec.name)
                        }
                        CliValueKind::Strings if arg.trailing => assert_eq!(
                            actual.unwrap(),
                            &serde_json::json!(["-flag", "a b", ""]),
                            "{}",
                            spec.name
                        ),
                        CliValueKind::Strings if arg.repeatable => {
                            assert_eq!(actual.unwrap(), &serde_json::json!(["sample"]))
                        }
                        CliValueKind::FileOrStdin => {
                            assert_eq!(
                                actual.unwrap(),
                                "#!/bin/sh\n#@step one\ntrue\n",
                                "{}",
                                spec.name
                            );
                            assert_eq!(params["origin"], script_path, "{}", spec.name);
                        }
                        _ => assert_eq!(actual.unwrap(), text_sample(arg), "{}", spec.name),
                    }
                }
                assert!(
                    sysemble_api::validate::check_params(spec, &params).is_empty(),
                    "{}: sample params should validate: {}",
                    spec.name,
                    params
                );
            }
        }
        let _ = std::fs::remove_file(script);
    }

    #[test]
    fn target_alternative_samples_are_all_exercised() {
        let (script, script_path) = temp_script("target-alternatives");
        for (name, fields) in [
            ("target.wait", vec!["serial", "text", "stage"]),
            ("target.input", vec!["text", "keys", "pointer"]),
        ] {
            let spec = sysemble_api::find(name).unwrap();
            let variants = sample_argument_variants(spec, &script_path);
            assert_eq!(variants.len(), fields.len(), "{name}");
            for (variant, field) in variants.iter().zip(&fields) {
                let refs: Vec<&str> = variant.iter().map(String::as_str).collect();
                let params = parse(spec, &refs).unwrap();
                assert!(
                    params.get(*field).is_some(),
                    "{name}: {field} missing from {variant:?}"
                );
                for other in fields.iter().filter(|other| *other != field) {
                    assert!(
                        params.get(*other).is_none(),
                        "{name}: {other} unexpectedly present in {variant:?}"
                    );
                }
            }
        }
        let _ = std::fs::remove_file(script);
    }

    #[test]
    fn target_copy_samples_cover_both_pairs() {
        let (script, script_path) = temp_script("target-copy-samples");
        let spec = sysemble_api::find("target.copy").unwrap();
        let variants = sample_argument_variants(spec, &script_path);
        assert_eq!(variants.len(), 2);
        for (variant, selected) in variants.iter().zip([["to", "src"], ["from", "dst"]]) {
            let refs: Vec<&str> = variant.iter().map(String::as_str).collect();
            let params = parse(spec, &refs).unwrap();
            for field in ["to", "src", "from", "dst"] {
                if selected.contains(&field) {
                    assert!(
                        params.get(field).is_some(),
                        "{field} missing from {variant:?}"
                    );
                } else {
                    assert!(
                        params.get(field).is_none(),
                        "{field} present in {variant:?}"
                    );
                }
            }
        }
        let _ = std::fs::remove_file(script);
    }

    #[test]
    fn target_link_loss_is_sent_as_a_decimal_number() {
        let spec = sysemble_api::find("target.link").unwrap();
        let params = parse(
            spec,
            &["dev", "--name", "main", "--net", "lan", "--loss", "2.5"],
        )
        .unwrap();
        assert_eq!(params["loss_pct"], 2.5);
    }

    /// `audit`: an extra that stands alone, one that is turned off, and a
    /// file that is written here.
    #[test]
    fn the_options_of_a_look_at_a_disk() {
        let spec = sysemble_api::find("audit.run").unwrap();
        let taken = |args: &[&str]| {
            let tokens: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
            parse_arguments(spec, &tokens)
        };
        let plain = taken(&["dev", "out/disk.raw"]).unwrap();
        assert_eq!(
            plain.params,
            serde_json::json!({"env": "dev", "image": "out/disk.raw"})
        );
        assert_eq!(plain.files, []);
        // The word after a bare `--openscap` is not its value.
        let all = taken(&[
            "--openscap",
            "out/disk.raw",
            "--no-exam",
            "--draft",
            "new/system.yaml",
            "--findings=all.jsonl",
            "--system=system.yaml",
        ])
        .unwrap();
        assert_eq!(
            all.params,
            serde_json::json!({
                "image": "out/disk.raw", "openscap": {}, "exam": false, "draft": true,
                "findings": true, "system": "system.yaml",
            })
        );
        let files = [("draft", "new/system.yaml"), ("findings", "all.jsonl")];
        let files = files.map(|(field, path)| WriteTo {
            field,
            path: path.to_string(),
        });
        assert_eq!(all.files, files);
        let named = taken(&["out/disk.raw", "--openscap=cis_level1_server"]).unwrap();
        assert_eq!(
            named.params["openscap"],
            serde_json::json!({"profile": "cis_level1_server"})
        );
        for (args, word) in [
            (vec!["d.raw", "--openscap="], "nothing after the `=`"),
            (vec!["d.raw", "--openscap=a b"], "not a name"),
            (vec!["d.raw", "--no-exam=true"], "does not take a value"),
            (vec!["d.raw", "--draft"], "requires a value"),
            (vec!["d.raw", "--draft="], "requires a file path"),
            (vec!["d.raw", "--no-openscap"], "unknown option"),
            (vec!["d.raw", "--profile", "cis"], "unknown option"),
            (vec!["--no-exam"], "missing required argument"),
        ] {
            let error = taken(&args).unwrap_err().to_string();
            assert!(error.contains(word), "{args:?}: {error}");
        }
        let usage = usage(spec);
        for part in [
            "[--openscap[=<PROFILE>]]",
            "[--no-exam]",
            "[--draft <FILE>]",
            "[--findings <FILE>]",
        ] {
            assert!(usage.contains(part), "{usage}");
        }
    }

    #[test]
    fn net_create_positionals_parse_in_contract_order() {
        let spec = sysemble_api::find("net.create").unwrap();
        let params = parse(spec, &["dev", "lan", "--subnet", "10.80.0.0/24"]).unwrap();
        assert_eq!(params["env"], "dev");
        assert_eq!(params["net"], "lan");
        assert_eq!(params["subnet"], "10.80.0.0/24");
    }

    #[test]
    fn exec_keeps_everything_after_double_dash_verbatim() {
        let spec = sysemble_api::find("env.exec").unwrap();
        let params = parse(
            spec,
            &[
                "dev", "--env", "A=1", "--detach", "--", "-flag", "a b", "", "--json",
            ],
        )
        .unwrap();
        assert_eq!(params["env"], "dev");
        assert_eq!(
            params["argv"],
            serde_json::json!(["-flag", "a b", "", "--json"])
        );
        assert_eq!(params["env_vars"]["A"], "1");
        assert_eq!(params["detach"], true);
    }

    /// K14 binding rule, checked for every method from its registry metadata:
    /// required positionals bind from the right, the optional `[N]` from the
    /// left. This passes both before and after `env.diff` moves its checkpoint
    /// to `--from`.
    #[test]
    fn positional_binding_follows_the_registry() {
        let (script, script_path) = temp_script("positional");
        for spec in METHODS {
            let positionals: Vec<&CliArg> = spec
                .cli_args
                .iter()
                .filter(|arg| arg.option.is_none() && !arg.trailing)
                .collect();
            if positionals.is_empty() {
                continue;
            }
            let args = minimal_arguments(spec, &script_path);
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let params = parse(spec, &refs)
                .unwrap_or_else(|error| panic!("{}: {error} (args {args:?})", spec.name));
            for arg in positionals {
                if arg.kind == CliValueKind::FileOrStdin {
                    assert_eq!(
                        params[arg.field], "#!/bin/sh\n#@step one\ntrue\n",
                        "{}",
                        spec.name
                    );
                    assert_eq!(params["origin"], script_path, "{}", spec.name);
                } else {
                    assert_eq!(
                        params[arg.field],
                        positional_value(arg, &script_path),
                        "{}: `{}` bound to the wrong positional ({args:?})",
                        spec.name,
                        arg.field
                    );
                }
            }
        }
        let _ = std::fs::remove_file(script);
    }

    #[test]
    fn defaults_are_documented_but_not_sent() {
        for name in ["env.up", "history.query", "gc", "env.diff"] {
            let spec = sysemble_api::find(name).unwrap();
            let params = parse(spec, &[]).unwrap();
            for arg in spec.cli_args {
                if arg.default.is_some() {
                    assert!(
                        params.get(arg.field).is_none(),
                        "{name}: `{}` must not send its documented default ({params})",
                        arg.field
                    );
                }
            }
        }
        let wait = sysemble_api::find("job.wait").unwrap();
        let params = parse(wait, &["j0123456789"]).unwrap();
        assert_eq!(params["job"], "j0123456789");
        assert!(params.get("timeout_s").is_none());

        let exec = sysemble_api::find("env.exec").unwrap();
        let params = parse(exec, &["--", "true"]).unwrap();
        assert!(params.get("detach").is_none());

        // `default` still shows up in the generated help.
        let up_help = crate::help::method(sysemble_api::find("env.up").unwrap());
        for expected in ["4", "4096", "rw", "on"] {
            assert!(
                up_help.contains(expected),
                "env.up help must show the default `{expected}`:\n{up_help}"
            );
        }
    }

    #[test]
    fn repeated_lists_integers_and_maps_are_checked() {
        let (script, script_path) = temp_script("repeated");
        let list_spec = METHODS
            .iter()
            .find(|spec| {
                spec.cli_args.iter().any(|arg| {
                    arg.kind == CliValueKind::Strings && arg.option.is_some() && arg.repeatable
                })
            })
            .expect("a repeatable string list argument");
        let list_arg = list_spec
            .cli_args
            .iter()
            .find(|arg| arg.kind == CliValueKind::Strings && arg.option.is_some() && arg.repeatable)
            .unwrap();
        let mut args = minimal_arguments(list_spec, &script_path);
        let option = list_arg.option.unwrap();
        args.push(format!("{option}=a"));
        args.push(format!("{option}=b"));
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let params = parse(list_spec, &refs).unwrap();
        assert_eq!(params[list_arg.field], serde_json::json!(["a", "b"]));

        let up = sysemble_api::find("env.up").unwrap();
        for arg in up
            .cli_args
            .iter()
            .filter(|arg| arg.kind == CliValueKind::Integer)
        {
            let option = arg.option.unwrap();
            let error =
                parse(up, &[&format!("{option}=abc")]).expect_err("a non-integer must be rejected");
            assert_eq!(
                error.code(),
                sysemble_api::ErrorCode::SysembleInvalidArgument,
                "{}: {error}",
                arg.field
            );
            let error = parse(up, &[&format!("{option}=999999999")])
                .expect_err("an out-of-range integer must be rejected");
            assert_eq!(
                error.code(),
                sysemble_api::ErrorCode::SysembleInvalidArgument,
                "{}: {error}",
                arg.field
            );
        }

        let exec = sysemble_api::find("env.exec").unwrap();
        let params = parse(exec, &["--env", "A=b=c", "--", "true"]).unwrap();
        assert_eq!(params["env_vars"]["A"], "b=c");

        let map_spec = METHODS
            .iter()
            .find(|spec| {
                spec.cli_args
                    .iter()
                    .any(|arg| arg.kind == CliValueKind::Map)
            })
            .expect("a map argument");
        let map_arg = map_spec
            .cli_args
            .iter()
            .find(|arg| arg.kind == CliValueKind::Map)
            .unwrap();
        let mut args = minimal_arguments(map_spec, &script_path);
        args = insert_before_double_dash(args, format!("{}=1BAD=x", map_arg.option.unwrap()));
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let error = parse(map_spec, &refs).expect_err("an invalid env key must be rejected");
        assert_eq!(
            error.code(),
            sysemble_api::ErrorCode::SysembleInvalidArgument
        );
        let _ = std::fs::remove_file(script);
    }

    #[test]
    fn invalid_arguments_are_invalid_argument_errors() {
        let (script, script_path) = temp_script("invalid");
        let up = sysemble_api::find("env.up").unwrap();
        let enum_arg = up
            .cli_args
            .iter()
            .find(|arg| arg.kind == CliValueKind::Enum)
            .expect("env.up has an enum argument");
        let enum_option = enum_arg.option.unwrap();
        let exec = sysemble_api::find("env.exec").unwrap();
        let run = sysemble_api::find("env.run").unwrap();

        let cases: Vec<(&'static MethodSpec, Vec<String>)> = vec![
            (
                sysemble_api::find("env.list").unwrap(),
                vec!["--bogus".to_string()],
            ),
            (sysemble_api::find("job.status").unwrap(), Vec::new()),
            (
                sysemble_api::find("env.list").unwrap(),
                vec!["unexpected".to_string()],
            ),
            (
                exec,
                insert_before_double_dash(
                    minimal_arguments(exec, &script_path),
                    "--env=1BAD=x".to_string(),
                ),
            ),
            (run, vec!["/nonexistent/script.sh".to_string()]),
            (up, vec![format!("--{enum_option}=not-a-choice")]),
        ];
        for (spec, args) in cases {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let error = parse(spec, &refs).expect_err("arguments must be rejected");
            assert_eq!(
                error.code(),
                sysemble_api::ErrorCode::SysembleInvalidArgument,
                "{} {args:?}: {error}",
                spec.name
            );
            assert_eq!(error.exit_code(), 64);
            assert!(
                error.next().is_some(),
                "{}: invalid arguments must point at the usage",
                spec.name
            );
        }
        let _ = std::fs::remove_file(script);
    }

    #[test]
    fn usage_puts_the_optional_selector_before_required_positionals() {
        for spec in METHODS {
            if spec.cli.is_none() {
                continue;
            }
            let usage = usage(spec);
            assert!(usage.starts_with("sysemble "), "{usage}");
            let optional: Vec<&CliArg> = spec
                .cli_args
                .iter()
                .filter(|arg| arg.option.is_none() && !arg.trailing && !arg.required)
                .collect();
            let required: Vec<&CliArg> = spec
                .cli_args
                .iter()
                .filter(|arg| arg.option.is_none() && !arg.trailing && arg.required)
                .collect();
            if let (Some(optional), Some(required)) = (optional.first(), required.first()) {
                let optional_at = usage
                    .find(&argument_token(optional))
                    .expect("optional token");
                let required_at = usage
                    .find(&argument_token(required))
                    .expect("required token");
                assert!(
                    optional_at < required_at,
                    "{}: `[N]` must come before required positionals: {usage}",
                    spec.name
                );
            }
        }
        assert!(usage(sysemble_api::find("env.exec").unwrap()).contains(" -- <ARG>…"));
        assert!(usage(sysemble_api::find("env.diff").unwrap()).contains("[--wait[=seconds]]"));
        let _zh = crate::lang::scoped(sysemble_api::Lang::Zh);
        assert!(usage(sysemble_api::find("env.diff").unwrap()).contains("[--wait[=秒]]"));
    }
}
