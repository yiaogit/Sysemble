//! Help pages derived from the method registry.
//!
//! `sysemble --help`, `sysemble <group> --help` and `sysemble <method> --help`
//! all come from here. The local spec commands keep their own pages in
//! `spec_commands.rs`.

use sysemble_api::registry::MethodSpec;
use sysemble_api::{ErrorCode, PROTOCOL_VERSION, VERSION};

use crate::registry_cli::{argument_token, tree, usage, Node};

/// The top-level page: registry commands plus the local commands and exit codes.
pub fn general() -> String {
    let mut text = String::new();
    text.push_str(&format!(
        "sysemble {} (protocol v{})\n\n",
        VERSION, PROTOCOL_VERSION
    ));
    text.push_str("usage: sysemble <command> [options]\n\n");
    text.push_str("commands:\n");
    let roots = tree();
    for root in &roots {
        for path in method_paths(root) {
            let spec = find_node(&roots, &path)
                .and_then(|node| node.spec)
                .expect("method path has a spec");
            text.push_str(&format!(
                "  {:<38} {}\n",
                format!("sysemble {path}"),
                one_line(spec.summary)
            ));
        }
    }
    text.push('\n');
    text.push_str("local commands (no runtime needed for the local part):\n");
    for (name, summary) in [
        ("validate <file>", "校验 buildspec.yaml 并报告诊断"),
        ("plan <file>", "把 buildspec.yaml 解析成构建计划"),
        ("version", "命令行、协议和运行时的版本"),
        ("skill", "输出与已安装版本匹配的 agent 使用指南"),
        ("stages", "列出构建生命周期阶段"),
        ("help [command]", "显示帮助"),
    ] {
        text.push_str(&format!("  {:<30} {}\n", name, summary));
    }
    text.push('\n');
    text.push_str("global options:\n");
    text.push_str("  --json                     输出恰好一个 JSON 对象\n");
    text.push_str("  --wait[=秒]                耗时方法：拿到任务号后等待它结束\n");
    text.push_str("  -h, --help                 显示帮助\n");
    text.push_str("  -V, --version              显示版本\n\n");
    text.push_str(&exit_codes());
    text
}

fn method_paths(node: &Node) -> Vec<String> {
    let mut paths = Vec::new();
    if node.spec.is_some() {
        paths.push(node.path.clone());
    }
    for child in &node.children {
        paths.extend(method_paths(child));
    }
    paths
}

fn find_node<'a>(nodes: &'a [Node], path: &str) -> Option<&'a Node> {
    for node in nodes {
        if node.path == path {
            return Some(node);
        }
        if let Some(found) = find_node(&node.children, path) {
            return Some(found);
        }
    }
    None
}

/// Help for a group (`env`, `job`) or a method with a CLI path.
pub fn node(node: &Node) -> String {
    match node.spec {
        Some(spec) => method(spec),
        None => group(node),
    }
}

fn collect_methods<'a>(node: &'a Node, methods: &mut Vec<&'a MethodSpec>) {
    for child in &node.children {
        if let Some(spec) = child.spec {
            methods.push(spec);
        }
        collect_methods(child, methods);
    }
}

fn group(node: &Node) -> String {
    let mut text = format!("sysemble {}\n\n", node.path);
    text.push_str(&format!(
        "usage: sysemble {} <subcommand> [options]\n\n",
        node.path
    ));
    text.push_str("subcommands:\n");
    let mut methods = Vec::new();
    collect_methods(node, &mut methods);
    for spec in methods {
        text.push_str(&format!(
            "  {:<40} {}\n",
            format!("sysemble {}", spec.cli.unwrap_or(spec.name)),
            one_line(spec.summary)
        ));
    }
    text.push('\n');
    text.push_str("global options:\n");
    text.push_str("  --json        输出恰好一个 JSON 对象\n");
    text.push_str("  -h, --help    显示帮助\n");
    text
}

/// Help for one registry-backed method.
pub fn method(spec: &MethodSpec) -> String {
    let mut text = format!("sysemble {}\n\n", spec.cli.unwrap_or(spec.name));
    text.push_str(&one_line(spec.summary));
    text.push_str("\n\n");
    text.push_str(spec.description);
    text.push_str("\n\n");
    let mut usage_text = usage(spec);
    if crate::command::writes_a_picture(spec.name) {
        usage_text.push_str(" --out <路径>");
    }
    if spec.name == "target.exec" {
        text.push_str(
            "退出码是被测机里那条命令的退出码；它返回的数恰好等于某个接口错误的退出码时，\
             两者从退出码上分不开，要分清用 `--json` 看回执的 `ok`。被测机里的命令被信号\
             结束时报 255。超时之后被测机里的命令可能还在跑。命令把后台进程留在标准输出或\
             标准错误上不放时要等到时限才返回：留后台进程就把它的输出重定向走。\n\n",
        );
    }
    text.push_str(&format!("usage: {usage_text}\n\n"));
    text.push_str("arguments:\n");
    let mut any = false;
    for arg in spec.cli_args {
        any = true;
        text.push_str(&format!(
            "  {:<28} {}",
            argument_token(arg),
            one_line(arg.help)
        ));
        let mut notes: Vec<String> = Vec::new();
        if arg.required {
            notes.push("required".to_string());
        }
        if arg.repeatable {
            notes.push("repeatable".to_string());
        }
        if arg.key_value {
            notes.push("KEY=VALUE".to_string());
        }
        if !arg.choices.is_empty() {
            notes.push(arg.choices.join("|"));
        }
        if let Some(default) = arg.default {
            notes.push(default.to_string());
        }
        if !notes.is_empty() {
            text.push_str(&format!(" ({})", notes.join("; ")));
        }
        text.push('\n');
    }
    if !any {
        text.push_str("  （没有参数）\n");
    }
    if crate::command::writes_a_picture(spec.name) {
        text.push_str(
            "  --out <路径>                 必填；PNG 写到这个文件（命令行处理，不发运行时）\n",
        );
    }
    text.push('\n');
    text.push_str("global options:\n");
    text.push_str("  --json        输出恰好一个 JSON 对象\n");
    if spec.long_running {
        text.push_str("  --wait[=秒]   拿到任务号后用 job.wait 等它结束；超时不取消\n");
    }
    text.push_str("  -h, --help    显示帮助\n\n");
    text.push_str("exit codes:\n");
    for code in spec.possible_errors() {
        text.push_str(&format!(
            "  {:<3} {:<28} {}\n",
            code.exit_code(),
            code.as_str(),
            code.description()
        ));
    }
    if spec.name == "doctor" {
        text.push_str(
            "\nlocal checks: 系统与芯片、helper 与虚拟化权限、基础镜像、SYSEMBLE_HOME 可写、\
             磁盘空间、套接字、运行时应答；运行时在的话再合并它的 doctor 结果。\n",
        );
    }
    text
}

/// Help for the local commands that are not part of the method tree.
pub fn local(name: &str) -> String {
    match name {
        "version" => {
            let mut text = String::from(
                "sysemble version\n\n\
                 Print the command-line version, the protocol version, and — when the runtime is \
                 running — its version and readiness. A missing runtime is not an error.\n\n\
                 usage: sysemble version [--json]\n\n\
                 options:\n  --json      print the version as one JSON object\n  -h, --help  show this help\n",
            );
            text.push('\n');
            text.push_str(&exit_codes());
            text
        }
        "skill" => String::from(
            "sysemble skill\n\n\
             Print the agent guide generated from the method registry plus the hand-written usage \
             conventions. The first line is `sysemble skill v<version>`; the last line is \
             `<!-- sysemble-skill-end -->`.\n\n\
             usage: sysemble skill\n",
        ),
        _ => String::from("usage: sysemble <command> [options]\n"),
    }
}

fn one_line(text: &str) -> String {
    text.lines().next().unwrap_or("").trim().to_string()
}

fn exit_codes() -> String {
    let mut text = String::from("exit codes:\n");
    for code in ErrorCode::ALL {
        text.push_str(&format!(
            "  {:<3} {:<28} {} (retryable: {})\n",
            code.exit_code(),
            code.as_str(),
            code.description(),
            if code.retryable() { "yes" } else { "no" }
        ));
    }
    text.push_str("  remote  `env exec`、`target exec` 成功送达时是远端命令的退出码\n");
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use sysemble_api::METHODS;

    #[test]
    fn general_help_lists_every_registry_path_and_local_command() {
        let text = general();
        for path in METHODS.iter().filter_map(|spec| spec.cli) {
            assert!(
                text.contains(path),
                "general help is missing `{path}`:\n{text}"
            );
        }
        for local in ["validate", "plan", "version", "skill", "doctor", "stages"] {
            assert!(text.contains(local), "general help is missing `{local}`");
        }
        assert!(text.contains("--json"));
        assert!(text.contains("SYSEMBLE_USER_IN_CONTROL"));
    }

    #[test]
    fn every_registry_method_has_usage_and_arguments() {
        for spec in METHODS {
            if spec.cli.is_none() {
                continue;
            }
            let text = method(spec);
            assert!(
                text.contains(&format!("usage: sysemble {}", spec.cli.unwrap())),
                "{} help:\n{text}",
                spec.name
            );
            for arg in spec.cli_args {
                let token = argument_token(arg);
                assert!(
                    text.contains(&token),
                    "{} misses {token}:\n{text}",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn long_running_methods_document_wait() {
        let text = method(sysemble_api::find("env.diff").unwrap());
        assert!(text.contains("--wait[=秒]"), "{text}");
        let text = method(sysemble_api::find("env.list").unwrap());
        assert!(!text.contains("--wait"), "{text}");
    }

    #[test]
    fn doctor_help_mentions_the_local_checks() {
        let text = method(sysemble_api::find("doctor").unwrap());
        assert!(text.contains("local checks:"), "{text}");
    }
}
