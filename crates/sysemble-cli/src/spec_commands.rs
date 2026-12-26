//! Local commands kept after the K10 switch: `validate`, `plan`, `stages`,
//! `version` and their help pages. Environment commands always go through the
//! registry-driven runtime client in `command.rs`.

use std::path::Path;

use sysemble_core::{
    load_spec, resolve_plan, validate_spec, Diagnostic, SpecError, Stage, API_VERSION, VERSION,
};

use sysemble_runtime::audit::declaration;

use crate::args::{self, Command, HelpTopic};
use crate::output;

/// Everything went as asked.
const EXIT_OK: u8 = 0;
/// The spec/env is invalid, unparseable, or an operation failed.
const EXIT_SPEC: u8 = 1;
/// Bad usage, or a file could not be read.
const EXIT_USAGE_OR_IO: u8 = 2;

/// Whether this command line belongs to the local (non-runtime) commands.
///
/// After K10 this is only `validate`, `plan`, `stages`, `version` and the help
/// pages for them; `env up/status/down` always go to `command.rs`.
pub fn handles(args: &[String]) -> bool {
    let mut positional = args
        .iter()
        .filter(|argument| *argument != "--json" && !argument.starts_with("--wait"));
    let Some(first) = positional.next().map(String::as_str) else {
        return false;
    };
    match first {
        "validate" | "plan" | "stages" => true,
        "help" => match positional
            .map(|argument| argument.as_str())
            .collect::<Vec<_>>()
            .as_slice()
        {
            // `sysemble help` uses the registry general page, the same as
            // `sysemble --help`.
            [] => false,
            [topic] => matches!(*topic, "validate" | "plan" | "version" | "stages" | "help"),
            _ => false,
        },
        // `env` and every runtime command are parsed by `command.rs`.
        _ => false,
    }
}

/// Run one of the local spec/version commands.
pub fn run(args: &[String]) -> u8 {
    let command = match args::parse(args.iter().cloned()) {
        Ok(command) => command,
        Err(error) => {
            report_usage_error(&error);
            return EXIT_USAGE_OR_IO;
        }
    };

    match command {
        Command::Help(topic) => {
            print_help(topic);
            EXIT_OK
        }
        Command::Version => crate::local::version(false),
        Command::Stages => {
            for stage in Stage::ALL {
                println!("{}", stage.as_str());
            }
            EXIT_OK
        }
        Command::Validate { file, json } => validate_command(&file, json),
        Command::Plan { file, json } => plan_command(&file, json),
    }
}

/// `sysemble validate <file> [--json]`.
fn validate_command(file: &str, json: bool) -> u8 {
    // The declaration of a system says by its `apiVersion` that it is one;
    // every other file is taken for a build spec.
    let declaration = std::fs::read_to_string(file)
        .ok()
        .filter(|text| declaration::claims_to_be_one(text));
    if let Some(text) = declaration {
        return report_diagnostics(&output::declaration_diagnostics(&text), json);
    }

    let spec = match load_spec(Path::new(file)) {
        Ok(spec) => spec,
        Err(error) => return report_spec_error(&error, json),
    };
    report_diagnostics(&validate_spec(&spec), json)
}

fn report_diagnostics(diagnostics: &[Diagnostic], json: bool) -> u8 {
    if json {
        match output::diagnostics_json(diagnostics) {
            Ok(encoded) => println!("{encoded}"),
            Err(error) => {
                eprintln!("error: cannot encode diagnostics as JSON: {error}");
                return EXIT_USAGE_OR_IO;
            }
        }
    } else {
        for diagnostic in diagnostics {
            eprintln!("{}", output::diagnostic_line(diagnostic));
        }
    }

    if diagnostics.iter().any(Diagnostic::is_error) {
        EXIT_SPEC
    } else {
        EXIT_OK
    }
}

/// `sysemble plan <file> [--json]`.
///
/// `--json` is accepted for compatibility but changes nothing: the plan is
/// always the pretty JSON document on stdout. On failure, diagnostics go to
/// stderr in the same human-readable format as `validate`.
fn plan_command(file: &str, _json: bool) -> u8 {
    let spec = match load_spec(Path::new(file)) {
        Ok(spec) => spec,
        Err(error) => return report_spec_error(&error, false),
    };

    match resolve_plan(&spec) {
        Ok(plan) => {
            match output::plan_json(&plan) {
                Ok(encoded) => println!("{encoded}"),
                Err(error) => {
                    eprintln!("error: cannot encode plan as JSON: {error}");
                    return EXIT_USAGE_OR_IO;
                }
            }
            eprintln!("{}", output::plan_summary(&plan));
            EXIT_OK
        }
        Err(error) => {
            eprintln!("error: {error}");
            for diagnostic in error.validation_errors() {
                eprintln!("{}", output::diagnostic_line(diagnostic));
            }
            EXIT_SPEC
        }
    }
}

/// Report a spec that could not be loaded and return the matching exit code.
///
/// An unreadable file is an IO problem (exit 2); a file that is readable but
/// not a valid build spec is a spec error (exit 1). With `--json`, the failure
/// is still emitted as a diagnostics array so machine consumers always get
/// parseable output.
fn report_spec_error(error: &SpecError, json: bool) -> u8 {
    if json {
        let diagnostic = output::spec_error_diagnostic(error);
        match output::diagnostics_json(&[diagnostic]) {
            Ok(encoded) => println!("{encoded}"),
            Err(encode_error) => {
                eprintln!("error: cannot encode diagnostics as JSON: {encode_error}");
                return EXIT_USAGE_OR_IO;
            }
        }
    } else {
        eprintln!("error: {error}");
    }

    match error {
        SpecError::Read { .. } => EXIT_USAGE_OR_IO,
        SpecError::Parse { .. } => EXIT_SPEC,
    }
}

fn report_usage_error(error: &args::UsageError) {
    eprintln!("error: {error}");
    eprintln!("usage: sysemble <command> [args]");
    eprintln!("run `sysemble --help` for details");
}

fn print_help(topic: HelpTopic) {
    print!("{}", help_page(topic));
}

/// The text of a local help page, in the language chosen for this run.
pub fn help_page(topic: HelpTopic) -> String {
    let lang = crate::lang::current();
    match topic {
        HelpTopic::General => sysemble_api::i18n::fill(
            lang,
            "sysemble {version}（规格 {api}）\n\n\
             用法：sysemble <命令> [参数]\n\n\
             命令：\n\
             \x20 validate <file> [--json]  校验一个构建规格\n\
             \x20 plan <file> [--json]      解析构建计划并打印成 JSON\n\
             \x20 env <子命令>              管理开发工位（运行时）\n\
             \x20 version                   打印版本与规格修订\n\
             \x20 stages                    打印构建生命周期\n\
             \x20 help [命令]               显示这份帮助\n\n\
             选项：\n\
             \x20 -h, --help     显示帮助\n\
             \x20 -V, --version  显示版本\n\n\
             退出码：\n\
             \x20 0  成功\n\
             \x20 1  规格不合法或无法生成计划\n\
             \x20 2  用法错误或规格文件读不了\n\n\
             `env` 与其他运行时命令使用接口错误的退出码；\n\
             见 `sysemble env --help` 与 `sysemble --help`。\n",
            &[("version", &VERSION), ("api", &API_VERSION)],
        ),
        HelpTopic::Validate => sysemble_api::i18n::tr(
            lang,
            "sysemble validate\n\n\
             解析一个构建规格或系统说明书，并报告校验诊断。\n\n\
             用法：sysemble validate <file> [--json]\n\n\
             参数：\n\
             \x20 <file>      构建规格（buildspec.yaml，也接受 JSON）或系统说明书（apiVersion 是 sysemble.dev/system/v1）的路径\n\n\
             选项：\n\
             \x20 --json      把诊断作为格式化的 JSON 数组打印到标准输出\n\
             \x20 -h, --help  显示这份帮助\n\n\
             诊断写到标准错误，格式是 `error[code] /path: message`。\n\n\
             退出码：\n\
             \x20 0  没有校验错误（仍可能打印警告）\n\
             \x20 1  有校验错误，或文件解析不了\n\
             \x20 2  用法错误或文件读不了\n",
        )
        .to_string(),
        HelpTopic::Plan => sysemble_api::i18n::tr(
            lang,
            "sysemble plan\n\n\
             把构建规格解析成构建计划。\n\n\
             用法：sysemble plan <file> [--json]\n\n\
             参数：\n\
             \x20 <file>      构建规格文件的路径（buildspec.yaml，也接受 JSON）\n\n\
             选项：\n\
             \x20 --json      为了兼容而接受；计划总是打印成 JSON\n\
             \x20 -h, --help  显示这份帮助\n\n\
             格式化的计划 JSON 写到标准输出；一行摘要写到标准错误。\n\
             无法生成计划的规格，诊断写到标准错误。\n\n\
             退出码：\n\
             \x20 0  计划已解析\n\
             \x20 1  规格不合法，或它的基础不被 P0 计划器支持\n\
             \x20 2  用法错误或规格文件读不了\n",
        )
        .to_string(),
    }
}
