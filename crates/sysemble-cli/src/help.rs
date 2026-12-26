//! Help pages derived from the method registry.
//!
//! `sysemble --help`, `sysemble <group> --help` and `sysemble <method> --help`
//! all come from here. The local spec commands keep their own pages in
//! `spec_commands.rs`.

use sysemble_api::i18n::{fill, tr, Lang};
use sysemble_api::registry::MethodSpec;
use sysemble_api::{ErrorCode, PROTOCOL_VERSION, VERSION};

use crate::registry_cli::{argument_token, tree, usage, Node};

/// The top-level page: registry commands plus the local commands and exit codes.
pub fn general() -> String {
    let lang = crate::lang::current();
    let mut text = String::new();
    text.push_str(&fill(
        lang,
        "sysemble {version}（协议 v{protocol}）\n\n",
        &[("version", &VERSION), ("protocol", &PROTOCOL_VERSION)],
    ));
    text.push_str(tr(lang, "用法：sysemble <命令> [选项]\n\n"));
    text.push_str(tr(lang, "命令：\n"));
    let roots = tree();
    for root in &roots {
        for path in method_paths(root) {
            let spec = find_node(&roots, &path)
                .and_then(|node| node.spec)
                .expect("method path has a spec");
            text.push_str(&format!(
                "  {:<38} {}\n",
                format!("sysemble {path}"),
                one_line(tr(lang, spec.summary))
            ));
        }
    }
    text.push('\n');
    text.push_str(tr(lang, "本机命令（本机部分不需要运行时）：\n"));
    for (name, summary) in [
        (
            "validate <file>",
            "校验 buildspec.yaml 或系统说明书并报告诊断",
        ),
        ("plan <file>", "把 buildspec.yaml 解析成构建计划"),
        ("version", "命令行、协议和运行时的版本"),
        ("skill", "输出与已安装版本匹配的 agent 使用指南"),
        ("config", "查看或设置命令行的设置（语言）"),
        ("stages", "列出构建生命周期阶段"),
        ("help [command]", "显示帮助"),
    ] {
        text.push_str(&format!("  {:<30} {}\n", name, tr(lang, summary)));
    }
    text.push('\n');
    text.push_str(tr(lang, "全局选项：\n"));
    text.push_str(&option_line("--json", "输出恰好一个 JSON 对象", 27));
    text.push_str(&option_line(
        &format!("--wait[={}]", tr(lang, "秒")),
        "耗时方法：拿到任务号后等待它结束",
        27,
    ));
    text.push_str(&option_line(
        "--lang <en|zh>",
        "这一次用的语言（默认英文；也可以用 SYSEMBLE_LANG 或 sysemble config）",
        27,
    ));
    text.push_str(&option_line("-h, --help", "显示帮助", 27));
    text.push_str(&option_line("-V, --version", "显示版本", 27));
    text.push('\n');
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
    let lang = crate::lang::current();
    let mut text = format!("sysemble {}\n\n", node.path);
    text.push_str(&fill(
        lang,
        "用法：sysemble {path} <子命令> [选项]\n\n",
        &[("path", &node.path)],
    ));
    text.push_str(tr(lang, "子命令：\n"));
    let mut methods = Vec::new();
    collect_methods(node, &mut methods);
    for spec in methods {
        text.push_str(&format!(
            "  {:<40} {}\n",
            format!("sysemble {}", spec.cli.unwrap_or(spec.name)),
            one_line(tr(lang, spec.summary))
        ));
    }
    text.push('\n');
    text.push_str(tr(lang, "全局选项：\n"));
    text.push_str(&option_line("--json", "输出恰好一个 JSON 对象", 13));
    text.push_str(&option_line("-h, --help", "显示帮助", 13));
    text
}

/// Help for one registry-backed method.
pub fn method(spec: &MethodSpec) -> String {
    let lang = crate::lang::current();
    let mut text = format!("sysemble {}\n\n", spec.cli.unwrap_or(spec.name));
    text.push_str(&one_line(tr(lang, spec.summary)));
    text.push_str("\n\n");
    text.push_str(tr(lang, spec.description));
    text.push_str("\n\n");
    let mut usage_text = usage(spec);
    if crate::command::writes_a_picture(spec.name) {
        usage_text.push_str(&format!(" --out <{}>", tr(lang, "路径")));
    }
    if spec.name == "target.exec" {
        text.push_str(tr(
            lang,
            "退出码是被测机里那条命令的退出码；它返回的数恰好等于某个接口错误的退出码时，\
             两者从退出码上分不开，要分清用 `--json` 看回执的 `ok`。被测机里的命令被信号\
             结束时报 255。超时之后被测机里的命令可能还在跑。命令把后台进程留在标准输出或\
             标准错误上不放时要等到时限才返回：留后台进程就把它的输出重定向走。",
        ));
        text.push_str("\n\n");
    }
    text.push_str(&fill(lang, "用法：{usage}\n\n", &[("usage", &usage_text)]));
    text.push_str(tr(lang, "参数：\n"));
    let mut any = false;
    for arg in spec.cli_args {
        any = true;
        text.push_str(&format!(
            "  {:<28} {}",
            argument_token(arg),
            one_line(tr(lang, arg.help))
        ));
        let mut notes: Vec<String> = Vec::new();
        if arg.required {
            notes.push(tr(lang, "必填").to_string());
        }
        if arg.repeatable {
            notes.push(tr(lang, "可重复").to_string());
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
        text.push_str(&format!("  {}\n", tr(lang, "（没有参数）")));
    }
    if crate::command::writes_a_picture(spec.name) {
        text.push_str(&option_line(
            &format!("--out <{}>", tr(lang, "路径")),
            "必填；PNG 写到这个文件（命令行处理，不发运行时）",
            28,
        ));
    }
    text.push('\n');
    text.push_str(tr(lang, "全局选项：\n"));
    text.push_str(&option_line("--json", "输出恰好一个 JSON 对象", 13));
    if spec.long_running {
        text.push_str(&option_line(
            &format!("--wait[={}]", tr(lang, "秒")),
            "拿到任务号后用 job.wait 等它结束；超时不取消",
            13,
        ));
    }
    text.push_str(&option_line("-h, --help", "显示帮助", 13));
    text.push('\n');
    text.push_str(tr(lang, "退出码：\n"));
    for code in spec.possible_errors() {
        text.push_str(&format!(
            "  {:<3} {:<28} {}\n",
            code.exit_code(),
            code.as_str(),
            code.description_in(lang)
        ));
    }
    if spec.name == "doctor" {
        text.push_str(tr(lang, "\n本机检查： "));
        text.push_str(tr(
            lang,
            "系统与芯片、helper 与虚拟化权限、基础镜像、SYSEMBLE_HOME 可写、\
             磁盘空间、套接字、运行时应答；运行时在的话再合并它的 doctor 结果。",
        ));
        text.push('\n');
    }
    text
}

/// Help for the local commands that are not part of the method tree.
pub fn local(name: &str) -> String {
    let lang = crate::lang::current();
    match name {
        "version" => {
            let mut text = tr(
                lang,
                "sysemble version\n\n\
                 打印命令行的版本、协议版本，以及运行时正在跑时的版本与就绪状态。运行时不在不算错误。\n\n\
                 用法：sysemble version [--json]\n\n\
                 选项：\n  --json      打印成一个 JSON 对象\n  -h, --help  显示这份帮助\n",
            )
            .to_string();
            text.push('\n');
            text.push_str(&exit_codes());
            text
        }
        "skill" => tr(
            lang,
            "sysemble skill\n\n\
             打印由方法登记表与手写的使用约定生成的 agent 指南。第一行是 `sysemble skill v<version>`，\
             最后一行是 `<!-- sysemble-skill-end -->`。\n\n\
             用法：sysemble skill\n",
        )
        .to_string(),
        "config" => tr(
            lang,
            "sysemble config\n\n\
             查看或修改命令行的设置。唯一的设置是 `language`：`en`（默认）或 `zh`。\
             它决定帮助、指南、错误说明以及运行时交回的文字所用的语言；\
             命令、选项、字段、错误码与退出码不变。`--lang` 与 SYSEMBLE_LANG 优先于设置。\
             设置保存在 $SYSEMBLE_HOME/settings.json。\n\n\
             用法：sysemble config [get [language]] [--json]\n\
             \x20      sysemble config set language <en|zh> [--json]\n\
             \x20      sysemble config unset language [--json]\n",
        )
        .to_string(),
        _ => tr(lang, "用法：sysemble <命令> [选项]\n").to_string(),
    }
}

fn one_line(text: &str) -> String {
    text.lines().next().unwrap_or("").trim().to_string()
}

/// `  <option padded to width> <description in the current language>`.
fn option_line(option: &str, description: &str, width: usize) -> String {
    format!(
        "  {:<width$} {}\n",
        option,
        tr(crate::lang::current(), description)
    )
}

fn exit_codes() -> String {
    let lang: Lang = crate::lang::current();
    let mut text = String::from(tr(lang, "退出码：\n"));
    for code in ErrorCode::ALL {
        let retryable = if code.retryable() {
            tr(lang, "是")
        } else {
            tr(lang, "否")
        };
        let suffix = fill(lang, "（可重试：{value}）", &[("value", &retryable)]);
        text.push_str(&format!(
            "  {:<3} {:<28} {} {}\n",
            code.exit_code(),
            code.as_str(),
            code.description_in(lang),
            suffix
        ));
    }
    text.push_str(&format!(
        "  {}  {}\n",
        tr(lang, "远端"),
        tr(
            lang,
            "`env exec`、`target exec` 成功送达时是远端命令的退出码"
        )
    ));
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
    fn every_help_page_reads_in_english_without_chinese() {
        let _en = crate::lang::scoped(sysemble_api::Lang::En);
        let mut pages = vec![
            general(),
            local("version"),
            local("skill"),
            local("config"),
            crate::spec_commands::help_page(crate::args::HelpTopic::General),
            crate::spec_commands::help_page(crate::args::HelpTopic::Validate),
            crate::spec_commands::help_page(crate::args::HelpTopic::Plan),
        ];
        fn walk(node: &Node, pages: &mut Vec<String>) {
            pages.push(super::node(node));
            for child in &node.children {
                walk(child, pages);
            }
        }
        for root in tree() {
            walk(&root, &mut pages);
        }
        for spec in METHODS.iter().filter(|spec| spec.cli.is_some()) {
            pages.push(method(spec));
        }
        for page in pages {
            assert!(
                !sysemble_api::i18n::has_chinese(&page),
                "a help page still has Chinese:\n{page}"
            );
        }
    }

    #[test]
    fn help_pages_read_in_chinese_when_asked() {
        let _zh = crate::lang::scoped(sysemble_api::Lang::Zh);
        let env_list = method(sysemble_api::find("env.list").unwrap());
        assert!(env_list.contains("用法：sysemble env list"), "{env_list}");
        assert!(env_list.contains("全局选项："), "{env_list}");
        assert!(env_list.contains("退出码："), "{env_list}");
        let general_page = general();
        assert!(
            general_page.contains("用法：sysemble <命令>"),
            "{general_page}"
        );
        for page in [
            general_page,
            local("version"),
            local("skill"),
            local("config"),
            env_list,
            crate::spec_commands::help_page(crate::args::HelpTopic::General),
            crate::spec_commands::help_page(crate::args::HelpTopic::Validate),
            crate::spec_commands::help_page(crate::args::HelpTopic::Plan),
        ] {
            assert!(
                sysemble_api::i18n::has_chinese(&page),
                "a Chinese help page has no Chinese:\n{page}"
            );
        }
    }

    #[test]
    fn long_running_methods_document_wait() {
        let text = method(sysemble_api::find("env.diff").unwrap());
        assert!(text.contains("--wait[=seconds]"), "{text}");
        {
            let _zh = crate::lang::scoped(sysemble_api::Lang::Zh);
            let text = method(sysemble_api::find("env.diff").unwrap());
            assert!(text.contains("--wait[=秒]"), "{text}");
        }
        let text = method(sysemble_api::find("env.list").unwrap());
        assert!(!text.contains("--wait"), "{text}");
    }

    #[test]
    fn doctor_help_mentions_the_local_checks() {
        let text = method(sysemble_api::find("doctor").unwrap());
        assert!(text.contains("local checks:"), "{text}");
    }
}
