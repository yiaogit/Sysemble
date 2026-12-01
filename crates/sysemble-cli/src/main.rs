//! Sysemble command line interface.
//!
//! The CLI only parses arguments, calls `sysemble-core` / `sysemble-env`, and
//! formats the result; validation and planning rules stay in the core crate and
//! the environment lifecycle stays in `sysemble-env`. See
//! `docs/plan/P0-workplan.md` (build commands) and `docs/plan/P2-env-workplan.md`
//! (env commands) for the frozen command contracts.

mod args;
mod output;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use sysemble_core::{
    load_spec, resolve_plan, validate_spec, Diagnostic, SpecError, Stage, API_VERSION, VERSION,
};
use sysemble_env::{EnvError, EnvRecord, Manager, ManagerConfig};

use args::{Command, EnvSelector, HelpTopic};

/// Everything went as asked.
const EXIT_OK: u8 = 0;
/// The spec/env is invalid, unparseable, or an operation failed.
const EXIT_SPEC: u8 = 1;
/// Bad usage, or a file could not be read.
const EXIT_USAGE_OR_IO: u8 = 2;
/// `env status` found the environment stopped or stale.
const EXIT_NOT_RUNNING: u8 = 3;

fn main() -> ExitCode {
    ExitCode::from(run())
}

fn run() -> u8 {
    let command = match args::parse(std::env::args().skip(1)) {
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
        Command::Version => {
            println!("sysemble {VERSION} (spec {API_VERSION})");
            EXIT_OK
        }
        Command::Stages => {
            for stage in Stage::ALL {
                println!("{}", stage.as_str());
            }
            EXIT_OK
        }
        Command::Validate { file, json } => validate_command(&file, json),
        Command::Plan { file, json } => plan_command(&file, json),
        Command::EnvUp {
            env,
            image_dir,
            timeout,
            json,
        } => env_up(env.as_deref(), image_dir.as_deref(), timeout, json),
        Command::EnvStatus { selector, json } => env_status(&selector, json),
        Command::EnvDown { selector, json } => env_down(&selector, json),
    }
}

/// `sysemble validate <file> [--json]`.
fn validate_command(file: &str, json: bool) -> u8 {
    let spec = match load_spec(Path::new(file)) {
        Ok(spec) => spec,
        Err(error) => return report_spec_error(&error, json),
    };

    let diagnostics = validate_spec(&spec);

    if json {
        match output::diagnostics_json(&diagnostics) {
            Ok(encoded) => println!("{encoded}"),
            Err(error) => {
                eprintln!("error: cannot encode diagnostics as JSON: {error}");
                return EXIT_USAGE_OR_IO;
            }
        }
    } else {
        for diagnostic in &diagnostics {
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

// ---------------------------------------------------------------------------
// `sysemble env ...`
// ---------------------------------------------------------------------------

/// Build a manager from the process environment.
///
/// `need_helper` is false for status/down: they only read local state and must
/// keep working when the helper is not installed.
fn environment_manager(timeout_secs: u64, need_helper: bool) -> Result<Manager, EnvError> {
    let mut config = ManagerConfig::new(
        sysemble_env::envs_root(),
        sysemble_env::engine_vm_root_from_env(),
    );
    config.ready_timeout = Duration::from_secs(timeout_secs.max(1));

    if config.allow_vm && need_helper {
        let executable = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("sysemble"));
        let explicit = std::env::var_os("SYSEMBLE_VM_HELPER");
        config.helper = Some(sysemble_env::resolve_helper(
            explicit.as_deref(),
            &executable,
        )?);
    }
    Ok(Manager::new(config))
}

fn env_up(env: Option<&str>, image_dir: Option<&str>, timeout: u64, json: bool) -> u8 {
    let env_path = env
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("env.yaml"));

    let manager = match environment_manager(timeout, true) {
        Ok(manager) => manager,
        Err(error) => return report_env_error(&error, json),
    };

    match manager.up(&env_path, image_dir.map(Path::new)) {
        Ok(outcome) => {
            print_env_record(
                &outcome.record,
                json,
                output::EnvAction::Up,
                outcome.already_running,
            );
            EXIT_OK
        }
        Err(error) => report_env_error(&error, json),
    }
}

fn env_status(selector: &EnvSelector, json: bool) -> u8 {
    let name = match resolve_env_name(selector) {
        Ok(name) => name,
        Err(error) => return report_env_error(&error, json),
    };
    let manager = match environment_manager(300, false) {
        Ok(manager) => manager,
        Err(error) => return report_env_error(&error, json),
    };
    match manager.status(&name) {
        Ok(record) => {
            print_env_record(&record, json, output::EnvAction::Status, false);
            if record.state == "running" {
                EXIT_OK
            } else {
                EXIT_NOT_RUNNING
            }
        }
        Err(error) => report_env_error(&error, json),
    }
}

fn env_down(selector: &EnvSelector, json: bool) -> u8 {
    let name = match resolve_env_name(selector) {
        Ok(name) => name,
        Err(error) => return report_env_error(&error, json),
    };
    let manager = match environment_manager(300, false) {
        Ok(manager) => manager,
        Err(error) => return report_env_error(&error, json),
    };
    match manager.down(&name) {
        Ok(record) => {
            print_env_record(&record, json, output::EnvAction::Down, false);
            EXIT_OK
        }
        Err(error) => report_env_error(&error, json),
    }
}

/// Resolve `--name`, `--env`, or the single existing environment.
fn resolve_env_name(selector: &EnvSelector) -> Result<String, EnvError> {
    match selector {
        EnvSelector::Name(name) => {
            if !sysemble_env::is_env_name(name) {
                return Err(EnvError::usage(format!(
                    "invalid env name `{name}`: use 1-32 lowercase letters, digits, or hyphens, \
                     starting with a letter"
                )));
            }
            Ok(name.clone())
        }
        EnvSelector::EnvFile(path) => Ok(sysemble_env::load(Path::new(path))?.name),
        EnvSelector::None => {
            let root = sysemble_env::envs_root();
            let names = sysemble_env::list_env_names(&root);
            match names.as_slice() {
                [only] => Ok(only.clone()),
                [] => Err(EnvError::usage(format!(
                    "no environments exist under `{}`; run `sysemble env up --env <env.yaml>` first",
                    root.display()
                ))),
                _ => Err(EnvError::usage(format!(
                    "multiple environments exist under `{}` ({}); select one with `--name` or \
                     `--env`",
                    root.display(),
                    names.join(", ")
                ))),
            }
        }
    }
}

fn print_env_record(record: &EnvRecord, json: bool, action: output::EnvAction, reused: bool) {
    if json {
        match output::env_json(record) {
            Ok(encoded) => println!("{encoded}"),
            Err(error) => eprintln!("error: cannot encode env JSON: {error}"),
        }
        return;
    }

    for line in output::env_human(record, action, reused) {
        println!("{line}");
    }
    for warning in &record.warnings {
        eprintln!("warning: {warning}");
    }
}

fn report_env_error(error: &EnvError, json: bool) -> u8 {
    if json && !error.diagnostics().is_empty() {
        match output::diagnostics_json(error.diagnostics()) {
            Ok(encoded) => println!("{encoded}"),
            Err(encode_error) => {
                eprintln!("error: cannot encode diagnostics as JSON: {encode_error}")
            }
        }
    } else {
        eprintln!("error: {error}");
    }
    error.exit_code()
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
    match topic {
        HelpTopic::General => {
            println!("sysemble {VERSION} (spec {API_VERSION})");
            println!();
            println!("usage: sysemble <command> [args]");
            println!();
            println!("commands:");
            println!("  validate <file> [--json]  validate a build spec");
            println!("  plan <file> [--json]      resolve a build plan and print it as JSON");
            println!("  env up|status|down        manage a development environment");
            println!("  version                   print version and spec revision");
            println!("  stages                    print the build lifecycle");
            println!("  help [command]            print this help");
            println!();
            println!("options:");
            println!("  -h, --help     print help");
            println!("  -V, --version  print version");
            println!();
            println!("exit codes:");
            println!("  0  success");
            println!("  1  invalid or unplannable spec, or a failed env operation");
            println!("  2  usage error or unreadable spec file");
            println!("  3  env status: the environment is stopped or stale");
            println!("  4  env up: timed out waiting for the environment");
        }
        HelpTopic::Validate => {
            println!("sysemble validate");
            println!();
            println!("Parse a build spec and report validation diagnostics.");
            println!();
            println!("usage: sysemble validate <file> [--json]");
            println!();
            println!("arguments:");
            println!("  <file>      path to a buildspec.yaml (JSON is also accepted)");
            println!();
            println!("options:");
            println!("  --json      print diagnostics as a pretty JSON array to stdout");
            println!("  -h, --help  print this help");
            println!();
            println!("Diagnostics go to stderr as `error[code] /path: message`.");
            println!();
            println!("exit codes:");
            println!("  0  no validation errors (warnings may still be printed)");
            println!("  1  validation errors, or the spec could not be parsed");
            println!("  2  usage error or unreadable spec file");
        }
        HelpTopic::Plan => {
            println!("sysemble plan");
            println!();
            println!("Resolve a build spec into a build plan.");
            println!();
            println!("usage: sysemble plan <file> [--json]");
            println!();
            println!("arguments:");
            println!("  <file>      path to a buildspec.yaml (JSON is also accepted)");
            println!();
            println!("options:");
            println!(
                "  --json      accepted for compatibility; the plan is always printed as JSON"
            );
            println!("  -h, --help  print this help");
            println!();
            println!("The pretty-printed plan JSON goes to stdout; a one-line summary goes to");
            println!("stderr. Diagnostics for an unplannable spec go to stderr.");
            println!();
            println!("exit codes:");
            println!("  0  plan resolved");
            println!("  1  spec is invalid, or its base is not supported by the P0 planner");
            println!("  2  usage error or unreadable spec file");
        }
        HelpTopic::Env => {
            println!("sysemble env");
            println!();
            println!("Manage a development environment booted by the macOS");
            println!("Virtualization.framework helper (`sysemble-vm serve`).");
            println!();
            println!("usage:");
            println!("  sysemble env up     [--env <env.yaml>] [--image-dir <dir>]");
            println!("                      [--timeout 300] [--json]");
            println!("  sysemble env status [--name <env> | --env <env.yaml>] [--json]");
            println!("  sysemble env down   [--name <env> | --env <env.yaml>] [--json]");
            println!();
            println!("subcommands:");
            println!(
                "  up      validate env.yaml, resolve the dev image, boot the VM, wait for SSH"
            );
            println!("  status  report the live state (running, stopped, stale, or failed)");
            println!("  down    stop the helper; the cloned disk and SSH keys are kept");
            println!();
            println!("notes:");
            println!("  `--env` defaults to ./env.yaml for `env up`.");
            println!("  status/down use the only environment when exactly one exists.");
            println!("  the guest IP must be inside the host's VZ NAT subnet (192.168.64.0/24).");
            println!();
            println!("exit codes:");
            println!("  0  success");
            println!("  1  invalid env/spec, image, or runtime failure");
            println!("  2  usage error");
            println!("  3  env status: the environment is not running");
            println!("  4  env up: timed out");
        }
        HelpTopic::EnvUp => {
            println!("sysemble env up");
            println!();
            println!("Validate env.yaml, resolve the dev image, start the VM helper, and wait");
            println!("until SSH is reachable. This is idempotent: an identical, already-running");
            println!("environment is returned unchanged.");
            println!();
            println!("usage: sysemble env up [--env <env.yaml>] [--image-dir <dir>]");
            println!("                       [--timeout 300] [--json]");
            println!();
            println!("options:");
            println!("  --env <path>       env.yaml (default: ./env.yaml)");
            println!("  --image-dir <dir>  image directory; overrides env.yaml/spec image refs");
            println!("  --timeout <secs>   total wait for the guest to become ready (default 300)");
            println!("  --json             print the env record as JSON");
            println!("  -h, --help         print this help");
            println!();
            println!("Image resolution: --image-dir > env.yaml `image` > built-in");
            println!("default (sysemble-vm:0.3.0).");
            println!();
            println!("exit codes:");
            println!("  0  running and SSH healthy");
            println!("  1  invalid env/spec, image, helper, guest, or SSH failure");
            println!("  2  usage error");
            println!("  4  timed out waiting for the guest");
        }
        HelpTopic::EnvStatus => {
            println!("sysemble env status");
            println!();
            println!("Report the live state of an environment by combining env.json,");
            println!("state.json, and helper process liveness.");
            println!();
            println!("usage: sysemble env status [--name <env> | --env <env.yaml>] [--json]");
            println!();
            println!("options:");
            println!("  --name <env>       environment name");
            println!("  --env <path>       read the name from an env.yaml");
            println!("  --json             print the env record as JSON");
            println!("  -h, --help         print this help");
            println!();
            println!("exit codes:");
            println!("  0  running");
            println!("  1  unknown environment");
            println!("  2  usage error (no selector and not exactly one environment)");
            println!("  3  stopped or stale");
        }
        HelpTopic::EnvDown => {
            println!("sysemble env down");
            println!();
            println!("Stop the VM helper with SIGTERM, wait up to 60s, then SIGKILL. The");
            println!("cloned disk (vm-disk.img) and the SSH keys are kept, so the next");
            println!("`env up` reuses them. Stopping an already stopped environment is a");
            println!("no-op success. The signal is only sent when the pid, its command line,");
            println!("and state.json all identify this environment's helper; otherwise the");
            println!("status becomes `stale` and nothing is signalled.");
            println!();
            println!("usage: sysemble env down [--name <env> | --env <env.yaml>] [--json]");
            println!();
            println!("options:");
            println!("  --name <env>       environment name");
            println!("  --env <path>       read the name from an env.yaml");
            println!("  --json             print the env record as JSON");
            println!("  -h, --help         print this help");
            println!();
            println!("exit codes:");
            println!("  0  stopped (or already stopped)");
            println!("  1  unknown environment or a stop failure");
            println!("  2  usage error");
        }
    }
}
