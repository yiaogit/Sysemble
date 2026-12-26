//! Local commands: `version`, `skill`, and `doctor` (contract K4).
//!
//! None of these needs a running runtime to produce its local part. `doctor`
//! merges the runtime's own checks when the runtime answers, but a runtime that
//! is absent, not ready, or still missing its doctor implementation is reported
//! as such rather than treated as a client failure.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_api::{DoctorCheck, DoctorResult, ErrorCode, HelloResult, Lang, VERSION};
use sysemble_core::API_VERSION;

use crate::client;
use crate::error::CliError;
use crate::format;

/// Bound for the helper's `probe --json`; doctor must not hang on a bad helper.
const HELPER_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// `sysemble version`.
pub fn version(json: bool) -> u8 {
    let hello = client::hello_once();
    if json {
        let runtime = match hello {
            Ok(hello) => json!({
                "app_version": hello.app_version,
                "ready": hello.ready,
            }),
            Err(_) => Value::Null,
        };
        let data = json!({
            "cli": VERSION,
            "api": API_VERSION,
            "protocol": sysemble_api::PROTOCOL_VERSION,
            "runtime": runtime,
        });
        println!(
            "{}",
            serde_json::to_string(&format::success_envelope(&data)).expect("version JSON")
        );
    } else {
        println!(
            "sysemble {} (spec {}, protocol {})",
            VERSION,
            API_VERSION,
            sysemble_api::PROTOCOL_VERSION
        );
        match hello {
            Ok(hello) => println!(
                "runtime: {} ({})",
                hello.app_version,
                if hello.ready { "ready" } else { "starting" }
            ),
            Err(error) => println!(
                "runtime: not running ({}); socket: {}",
                one_line(error.message()),
                client::socket_path().display()
            ),
        }
    }
    0
}

/// `sysemble skill`: the generated guide with the hand-written conventions.
pub fn skill(json: bool) -> u8 {
    let text = guide_text(crate::lang::current());
    if json {
        let data = json!({"guide": text});
        println!(
            "{}",
            serde_json::to_string(&format::success_envelope(&data)).expect("skill JSON")
        );
    } else {
        print!("{text}");
    }
    0
}

/// When to reach for Sysemble, and which commands start each kind of work.
/// It comes before the conventions, so that an agent reading the guide once
/// sees the whole range of the tool and not only how to call it.
pub const WHEN_TO_USE: &str = "\
## 什么时候用 Sysemble

需要一整台 Linux 机器（自己的内核、磁盘和网络），而不只是一个进程时，用 Sysemble。\
下面每一类后面是起手的命令；参数、结果和错误码见后面的方法部分。

1. **在干净的 Linux 里构建和运行。** 用 `sysemble env up` 加 `--wait` 起一个工位，\
仓库挂在 `/work`；再用 `sysemble env exec` 跑命令，或用 `sysemble env run` 逐步跑脚本。
2. **先存档，再冒险。** 改系统、装软件、跑迁移之前先 `sysemble env checkpoint`；\
弄坏了就 `sysemble env restore`，要知道改了什么用 `sysemble env diff`。存档不包括挂进来的仓库。
3. **把造出来的系统当成机器启动。** 写一份被测机定义（镜像、磁盘、内存、怎么登录），\
用 `sysemble target up` 启动，用 `sysemble target wait` 等到某个启动阶段或某行文字；\
看串口用 `sysemble target serial`，看屏幕用 `sysemble target ui` 或 `sysemble target frame`，\
打字用 `sysemble target input`，登录后用 `sysemble target exec` 和 `sysemble target copy`。\
与宿主同架构的云镜像（Apple 芯片上是 arm64）要接近原生速度时，定义里写 `backend: peer`；这种被测机的 `check/v1` 检验可以做自测与封闭判定，判定时它出不了网（封闭判定里的 `copy`、`assert exec`、`assert file_sha256` 由另起的一台检验机来做，本机要有它的镜像；`assert probe` 由它从外面看：连点名的端口、问 SSH 收不收口令，只在封闭判定里有）；`check/v2`、矩阵、二分、基线、`assert text` 还不做，也没有存档与故障注入（`check/v1` 的 `power_cut` 除外）。
4. **故意弄坏它。** 多台被测机放进没有出口的命名网络（`sysemble net create`）；\
拔网线、加延迟和丢包用 `sysemble target link`；磁盘写错误、内存压力和拨表用 `sysemble target fault`；\
检验文件里还能写断电。故障没能造成时，那一步的结果是“没有结论”，不会算作通过。
5. **从外面看造出来的盘。** 系统还起不来、里面没有包管理器时也能用：`sysemble audit` 另起一台只读盘的机器，\
把一块裸盘逐条与规则对照，不执行盘上的任何程序，造的时候反复用。先写一份系统说明书\
（`apiVersion: sysemble.dev/system/v1`）：系统**应该**由哪些部件组成，有哪些账户、端口和能提权的程序；\
用 `sysemble validate` 检查它，用 `--system` 给它。没写在上面的就是问题；看过、决定接受的写进 `accept`，说明理由。\
`--draft` 写出的草稿照抄盘上已有的东西，不读不改就用，什么也查不出来。\
`not_applicable` 只说明这条规则在这里没有话说，不是通过。有哪些规则：`sysemble audit --rules`。\
要留证据，把 `- audit: {system: system.yaml}` 写进检验文件，由 `sysemble verify` 判定。
6. **出结论。** 把要证明的事写成检验文件，结果只有通过、不通过、没有结论三种。\
先用 `sysemble check run` 自测（不留证据）；要交给人的结论用 `sysemble verify`：\
它在你进不去的封闭机器里重跑，并留下证据，`sysemble evidence verify` 能查出事后的改动。\
同一份检验要跑多组设置时在检验文件里写矩阵；要找出是哪个提交弄坏的，用 `sysemble bisect`；\
加 `--baseline minimal` 会同时跑 App 自带、不是你写的基线检查。
7. **交给人。** 删工位、开网络、挂凭据可能要等人批准：请求会变成一个等待中的任务，\
用 `sysemble job wait` 等结果，不要绕开。想请人看某个存档时用 `sysemble review request`。

结论的分量取决于检验写了什么：断言要覆盖你声称做到的事。不要为了通过而删断言或改检验；\
请人审查时，对比会标出检验被改过、断言比上次少。

";

/// The seven usage conventions from design 0004 §5.1, rewritten as imperative
/// instructions for an agent (contract K10 / M1-7 item 8).
pub const CONVENTIONS: &str = "\
## 使用约定

1. **一轮做完一组动作，最后打印一次观察。** 把动作、等待预期结果、再观察放进同一次调用；\
观察放在最后，下一轮直接基于它决策，省一次调用。
2. **用最便宜的观察。** 用 `--json` 的结果、`sysemble env status`、\
`sysemble job status`、`sysemble job logs --tail <行数>` 取需要的那一部分，\
不要把整份日志或整棵目录拉回来。
3. **等条件，不等时间。** 用 `sysemble job wait` 等任务结束，或用带 \
`--wait` 的 `sysemble env up` 等工位就绪；不要用固定的 `sleep` 猜时间。
4. **动作回执不等于结果。** `sysemble env exec --detach` 返回任务号只表示任务已创建；\
用 `sysemble job wait` 等它结束，再用 `sysemble job status`/\
`sysemble job logs --tail <行数>` 确认结果。
5. **卡住时在原地恢复。** 不要新开一个工位来绕过坏掉的那个；重置它，或者停下来问人。
6. **人接管就是硬停。** 收到“用户正在控制”的错误码后不重试、不绕行，等用户明确说继续。用户交还之后，先用 `sysemble env status` 读“最近一次交接”那一项（handover）：其中的 discarded 为真，工位与你离开时一样；为假，用户改过它，要知道改了什么就执行其中 next 给出的命令。仓库目录不在冻结与撤回的范围里。
7. **收尾。** 任务结束时调用一次 `sysemble env finish`，只保留用户需要看的东西。

";

/// [`WHEN_TO_USE`] in English.
pub const WHEN_TO_USE_EN: &str = "\
## When to use Sysemble

Use Sysemble when the work needs a whole Linux machine (its own kernel, disks and network) \
rather than a process. Each kind of work below names the commands to start with; parameters, \
results and error codes are in the method sections further down.

1. **Build and run in a clean Linux.** Start a workspace with `sysemble env up` plus `--wait`; \
the repository is mounted at `/work`. Then run commands with `sysemble env exec`, or a script \
step by step with `sysemble env run`.
2. **Save before you take a risk.** Before changing the system, installing software or running \
a migration, take a checkpoint with `sysemble env checkpoint`; if it breaks, go back with \
`sysemble env restore`; to see what changed, use `sysemble env diff`. A checkpoint does not \
include the mounted repository.
3. **Boot what you built as a machine.** Write a target definition (image, disks, memory, how to \
log in), start it with `sysemble target up`, and wait for a boot stage or a line of text with \
`sysemble target wait`. Read the serial console with `sysemble target serial` and the screen \
with `sysemble target ui` or `sysemble target frame`, type with `sysemble target input`, and \
once it is up use `sysemble target exec` and `sysemble target copy`. For a cloud image of the \
host's own architecture (arm64 on Apple silicon) \
at near-native speed, write `backend: peer` in the definition; such a target can be self-tested \
and given a sealed verdict by a `check/v1` check, with no way out during a verdict (a sealed verdict's `copy`, \
`assert exec` and `assert file_sha256` go in from a separate checker machine, whose image has \
to be on this host; `assert probe` is that machine's own look from outside, at a TCP port you \
name or at whether SSH takes passwords, and exists in sealed verdicts only). `check/v2`, matrices, bisection, baselines and `assert text` are not there \
yet; neither are checkpoints or \
fault injection (except `check/v1`'s `power_cut`).
4. **Break it on purpose.** Put several targets on named networks with no way out \
(`sysemble net create`); pull a cable, or add delay and loss, with `sysemble target link`; \
cause disk write errors, memory pressure or a clock change with `sysemble target fault`; a check \
file can also cut the power. When a fault could not be brought about, that step ends in \
\"no conclusion\", never in a pass.
5. **Look at the disk you built from outside.** This works before the system can start and \
without a package manager in it: `sysemble audit` starts a machine that only reads disks and holds \
a raw disk against the rules, running nothing that is on it; use it again and again while you \
build. Write a declaration of the system first (`apiVersion: sysemble.dev/system/v1`): what it is \
*meant* to be made of, and which accounts, ports and privileged programs it has. Check it with \
`sysemble validate` and pass it with `--system`. What it does not name is a finding; what you have \
looked at and accept goes into `accept`, with the reason. A `--draft` copies what is on the disk: \
used without being read and corrected, it finds nothing. `not_applicable` only means that a rule \
has nothing to say here; it is no pass. `sysemble audit --rules` lists the rules. To keep \
evidence, write `- audit: {system: system.yaml}` into the check file and judge it with \
`sysemble verify`.
6. **Reach a verdict.** Write what you need to prove as a check file; it only ever ends in pass, \
fail or no conclusion. Self-test first with `sysemble check run` (no evidence). For a verdict to \
hand to a person, use `sysemble verify`: it runs the check again in a sealed machine you cannot \
enter and leaves evidence, in which `sysemble evidence verify` finds any later change. To run one \
check over several settings, write a matrix in the check file; to find the commit that broke \
something, use `sysemble bisect`; `--baseline minimal` also runs the app's own baseline checks, \
which you did not write.
7. **Hand over to a person.** Removing a workspace, enabling the network and attaching a \
credential may wait for approval: the request becomes a waiting job. Wait for its outcome with \
`sysemble job wait`, and do not work around it. To ask a person to look at a checkpoint, use \
`sysemble review request`.

A verdict is only as strong as what the check asserts: the assertions must cover what you claim \
to have done. Do not remove assertions or change the check to make it pass; when a person \
reviews, the comparison flags a changed check and fewer assertions than before.

";

/// [`CONVENTIONS`] in English.
pub const CONVENTIONS_EN: &str = "\
## Usage conventions

1. **Do a set of actions in one turn and print one observation at the end.** Put the actions, \
the wait for the expected result and the observation in the same call; with the observation \
last, the next turn decides on it directly and saves a call.
2. **Use the cheapest observation.** Take only the part you need from `--json` results, \
`sysemble env status`, `sysemble job status` and `sysemble job logs --tail <lines>`; do not pull \
back a whole log or a whole directory tree.
3. **Wait for conditions, not for time.** Wait for a job to end with `sysemble job wait`, or for \
a workspace to be ready with `sysemble env up` and `--wait`; do not guess with a fixed `sleep`.
4. **An acknowledgement is not a result.** A job id from `sysemble env exec --detach` only means \
that the job exists; wait for it to end with `sysemble job wait`, then confirm the result with \
`sysemble job status`/`sysemble job logs --tail <lines>`.
5. **When stuck, recover in place.** Do not start a new workspace to get around a broken one; \
reset it, or stop and ask the person.
6. **A person taking over is a hard stop.** On the \"user in control\" error code, do not retry \
and do not work around it; wait until the person explicitly says to go on. After they hand back, \
first read the last handover (handover) with `sysemble env status`: if its discarded is true, the \
workspace is as you left it; if false, the person changed it, and to know what changed run the \
command its next gives. The repository directory is outside freezing and undoing.
7. **Finish.** At the end of the task call `sysemble env finish` once, keeping only what the \
person needs to see.

";

/// The hand-written sections of the guide in `lang`.
pub fn conventions(lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("{WHEN_TO_USE}{CONVENTIONS}"),
        Lang::En => format!("{WHEN_TO_USE_EN}{CONVENTIONS_EN}"),
    }
}

/// The guide in `lang`, with the hand-written sections in place of the
/// generated guide's placeholder.
pub fn guide_text(lang: Lang) -> String {
    sysemble_api::guide::render_with_conventions(lang, &conventions(lang))
}

/// One doctor check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

impl Check {
    fn new(name: &str, ok: bool, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            ok,
            detail: detail.into(),
        }
    }
}

/// The runtime half of `doctor`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeHalf {
    pub available: bool,
    pub ready: bool,
    pub checks: Vec<Check>,
    /// Present when the runtime could not run its half. A note never fails the
    /// command (the skeleton currently answers "not implemented" here).
    pub note: Option<String>,
}

/// Replaceable source of every doctor check.
pub trait DoctorProbe {
    fn system(&self) -> Check;
    fn helper(&self) -> Check;
    fn base_image(&self) -> Check;
    fn home_writable(&self) -> Check;
    fn disk_space(&self) -> Check;
    fn socket(&self) -> Check;
    fn runtime(&self) -> Check;
    fn runtime_half(&self) -> RuntimeHalf;
}

/// Name of the runtime's own "the data directory is writable" check.
const RUNTIME_ROOT_CHECK: &str = "runtime-root";

/// Evaluate every check once.
pub fn evaluate(probe: &dyn DoctorProbe) -> (Vec<Check>, RuntimeHalf) {
    let mut checks = vec![
        probe.system(),
        probe.helper(),
        probe.base_image(),
        probe.home_writable(),
        probe.disk_space(),
        probe.socket(),
        probe.runtime(),
    ];
    let runtime = probe.runtime_half();
    defer_home_to_runtime(&mut checks, &runtime);
    (checks, runtime)
}

/// Let the running runtime's answer stand in for the local `home` check.
///
/// The local check asks whether *this process* can write the data
/// directory. A caller inside a sandbox (an agent's shell, typically)
/// cannot, yet nothing it does needs to: every command goes through the
/// runtime. Reporting a failure there made a healthy setup look broken to
/// exactly the callers this tool is for. So when the runtime is up, ready
/// and reports the directory writable, the local failure becomes a pass
/// whose detail still says what this process could not do. With no such
/// answer from the runtime the local failure stands.
fn defer_home_to_runtime(checks: &mut [Check], runtime: &RuntimeHalf) {
    let runtime_can_write = runtime.available
        && runtime.ready
        && runtime
            .checks
            .iter()
            .any(|check| check.name == RUNTIME_ROOT_CHECK && check.ok);
    if !runtime_can_write {
        return;
    }
    if let Some(home) = checks
        .iter_mut()
        .find(|check| check.name == "home" && !check.ok)
    {
        home.ok = true;
        home.detail = format!(
            "{}; not a problem: the running runtime can write it and every command goes \
             through the runtime (this process is probably sandboxed)",
            home.detail
        );
    }
}

/// Whether every local check and every real runtime check passed. A runtime
/// note (for example "doctor is not implemented in this build") is not a
/// failure.
pub fn passed(checks: &[Check], runtime: &RuntimeHalf) -> bool {
    checks.iter().all(|check| check.ok) && runtime.checks.iter().all(|check| check.ok)
}

/// The `data` object shared by the success and failure envelopes: every check.
pub fn doctor_data(checks: &[Check], runtime: &RuntimeHalf, passed: bool) -> Value {
    let runtime_json = json!({
        "available": runtime.available,
        "ready": runtime.ready,
        "checks": runtime.checks.iter().map(check_json).collect::<Vec<_>>(),
        "note": runtime.note,
    });
    json!({
        "passed": passed,
        "checks": checks.iter().map(check_json).collect::<Vec<_>>(),
        "runtime": runtime_json,
    })
}

fn failed_names(checks: &[Check], runtime: &RuntimeHalf) -> Vec<String> {
    checks
        .iter()
        .chain(runtime.checks.iter())
        .filter(|check| !check.ok)
        .map(|check| check.name.clone())
        .collect()
}

fn doctor_exit(passed: bool) -> u8 {
    if passed {
        0
    } else {
        // 0005 §4.5 maps a failed host condition to
        // SYSEMBLE_HOST_UNSUPPORTED (71).
        ErrorCode::SysembleHostUnsupported.exit_code()
    }
}

/// The `--json` envelope: success when every check passed, otherwise a
/// `SYSEMBLE_HOST_UNSUPPORTED` failure that still carries all checks in `data`
/// (K14).
pub fn doctor_json(checks: &[Check], runtime: &RuntimeHalf, passed: bool) -> Value {
    let data = doctor_data(checks, runtime, passed);
    if passed {
        format::success_envelope(&data)
    } else {
        let failed = failed_names(checks, runtime);
        let error = CliError::new(
            ErrorCode::SysembleHostUnsupported,
            format!(
                "doctor: {} check(s) failed: {}",
                failed.len(),
                if failed.is_empty() {
                    "unknown".to_string()
                } else {
                    failed.join(", ")
                }
            ),
        )
        .with_next("fix the failed checks and run `sysemble doctor` again");
        format::failure_envelope_with(&error, None, Some(&data))
    }
}

/// `sysemble doctor`: local checks first, then the runtime's half when present.
pub fn doctor(json: bool) -> u8 {
    let probe = SystemProbe::new();
    let (checks, runtime) = evaluate(&probe);
    let passed = passed(&checks, &runtime);
    if json {
        println!(
            "{}",
            serde_json::to_string(&doctor_json(&checks, &runtime, passed)).expect("doctor JSON")
        );
    } else {
        println!("doctor");
        for check in &checks {
            println!("{}", check_line(check));
        }
        println!("runtime half:");
        if runtime.available {
            if runtime.checks.is_empty() {
                println!("  (no checks returned)");
            }
            for check in &runtime.checks {
                println!("{}", check_line(check));
            }
            if !runtime.ready {
                println!(
                    "  note: {}",
                    sysemble_api::i18n::tr(
                        crate::lang::current(),
                        "运行时还没就绪，doctor 部分暂不可用"
                    )
                );
            }
        } else {
            println!("  unavailable (runtime is not answering)");
        }
        if let Some(note) = &runtime.note {
            println!("  note: {note}");
        }
        println!(
            "doctor: {}",
            if passed {
                "all checks passed".to_string()
            } else {
                let failed = checks.iter().filter(|check| !check.ok).count()
                    + runtime.checks.iter().filter(|check| !check.ok).count();
                format!("{failed} check(s) failed")
            }
        );
    }
    doctor_exit(passed)
}

fn check_json(check: &Check) -> Value {
    json!({"name": check.name, "ok": check.ok, "detail": check.detail})
}

fn check_line(check: &Check) -> String {
    format!(
        "  {:<4} {:<16} {}",
        if check.ok { "ok" } else { "FAIL" },
        check.name,
        check.detail
    )
}

/// The production probe.
pub struct SystemProbe {
    home: PathBuf,
    socket: PathBuf,
    hello: Result<HelloResult, CliError>,
}

impl SystemProbe {
    pub fn new() -> Self {
        let hello = client::hello_once();
        Self {
            home: sysemble_runtime::home_from_env(),
            socket: client::socket_path(),
            hello,
        }
    }
}

impl DoctorProbe for SystemProbe {
    fn system(&self) -> Check {
        let ok = cfg!(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "linux", target_arch = "x86_64")
        ));
        let said = match (std::env::consts::OS, ok) {
            ("linux", true) => "x86_64 Linux",
            ("linux", false) => "on Linux only x86_64 is supported",
            (_, true) => "Apple Silicon macOS",
            (_, false) => "M1 supports Apple Silicon macOS only",
        };
        Check::new(
            "system",
            ok,
            format!(
                "{} {} ({said})",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
        )
    }

    fn helper(&self) -> Check {
        // Share the runtime's helper resolver; the CLI does not read the
        // development override itself.
        let (candidate, development_override) = sysemble_runtime::supervisor::helper_for_executable(
            &crate::launcher::current_executable(),
        );
        let path = candidate;
        let output = match run_helper_probe(&path) {
            Ok(output) => output,
            Err(reason) => {
                return Check::new(
                    "helper",
                    false,
                    if development_override {
                        format!("{reason} (using the SYSEMBLE_VM_HELPER development override)")
                    } else {
                        reason
                    },
                );
            }
        };
        if !output.status.success() {
            return Check::new(
                "helper",
                false,
                format!(
                    "`{} probe --json` exited {}: {}",
                    path.display(),
                    output.status,
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            );
        }
        let probe: Value = match serde_json::from_slice(&output.stdout) {
            Ok(value) => value,
            Err(error) => {
                return Check::new(
                    "helper",
                    false,
                    format!("`probe --json` did not print JSON: {error}"),
                )
            }
        };
        let entitled = probe
            .get("entitled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let supported = probe.get("supported");
        let supported_ok = supported != Some(&Value::Bool(false));
        let reason = probe
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // The Linux helper's reason names what is missing; entitlements are a
        // macOS matter.
        if cfg!(target_os = "linux") {
            let said = match reason {
                "" if supported_ok => "supported",
                "" => "this host is not supported",
                reason => reason,
            };
            let origin = if development_override {
                " (using the SYSEMBLE_VM_HELPER development override)"
            } else {
                ""
            };
            return Check::new(
                "helper",
                supported_ok,
                format!("{}: {said}{origin}", path.display()),
            );
        }
        Check::new(
            "helper",
            entitled && supported_ok,
            format!(
                "{}: entitled={entitled}, supported={}{}",
                path.display(),
                supported
                    .map(Value::to_string)
                    .unwrap_or_else(|| "unknown".to_string()),
                if reason.is_empty() {
                    String::new()
                } else {
                    format!("; {reason}")
                }
            ) + if development_override {
                " (using the SYSEMBLE_VM_HELPER development override)"
            } else {
                ""
            },
        )
    }

    fn base_image(&self) -> Check {
        match sysemble_runtime::supervisor::resolve_default_image(&self.home) {
            Ok(resolved) => {
                let note = if resolved.development_override {
                    " (using the SYSEMBLE_VM_IMAGE_DIR development override)"
                } else {
                    ""
                };
                Check::new(
                    "base-image",
                    true,
                    format!("{}{note}", resolved.image.dir.display()),
                )
            }
            Err(error) if cfg!(target_os = "linux") => Check::new(
                "base-image",
                false,
                format!(
                    "cannot resolve the base image: {}; place it under \
                     $SYSEMBLE_HOME/images/<name>-<version>/",
                    error.message
                ),
            ),
            Err(error) => Check::new(
                "base-image",
                false,
                format!(
                    "cannot resolve the base image: {}; install Sysemble.app or place it under \
                     $SYSEMBLE_HOME/images/<name>-<version>/",
                    error.message
                ),
            ),
        }
    }

    fn home_writable(&self) -> Check {
        let result = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(&self.home)?;
            let probe = self.home.join(".doctor-write-test");
            std::fs::write(&probe, b"doctor")?;
            std::fs::remove_file(probe)
        })();
        match result {
            Ok(()) => Check::new("home", true, format!("{} is writable", self.home.display())),
            Err(error) => Check::new(
                "home",
                false,
                format!("{} is not writable: {error}", self.home.display()),
            ),
        }
    }

    fn disk_space(&self) -> Check {
        match free_bytes(&self.home) {
            Ok(free) => {
                let needed = 5 * 1024 * 1024 * 1024_u64;
                Check::new(
                    "disk",
                    free >= needed,
                    format!(
                        "{:.1} GiB free on {} (need {:.1} GiB)",
                        free as f64 / 1024.0 / 1024.0 / 1024.0,
                        self.home.display(),
                        needed as f64 / 1024.0 / 1024.0 / 1024.0
                    ),
                )
            }
            Err(error) => Check::new(
                "disk",
                false,
                format!(
                    "cannot read free space for {}: {error}",
                    self.home.display()
                ),
            ),
        }
    }

    fn socket(&self) -> Check {
        let exists = self.socket.exists();
        let detail = if exists {
            format!("{} exists", self.socket.display())
        } else {
            format!(
                "{} does not exist; start the Sysemble app (or set SYSEMBLE_APP to its path) \
                 so the runtime creates the socket",
                self.socket.display()
            )
        };
        Check::new("socket", exists, detail)
    }

    fn runtime(&self) -> Check {
        match &self.hello {
            Ok(hello) => Check::new(
                "runtime",
                true,
                format!(
                    "{} ({})",
                    hello.app_version,
                    if hello.ready { "ready" } else { "starting" }
                ),
            ),
            Err(error) => Check::new(
                "runtime",
                false,
                format!(
                    "{}; start the Sysemble app (or set SYSEMBLE_APP to its path) and retry",
                    one_line(error.message())
                ),
            ),
        }
    }

    fn runtime_half(&self) -> RuntimeHalf {
        let hello = match &self.hello {
            Ok(hello) => hello,
            Err(_) => {
                return RuntimeHalf {
                    available: false,
                    ready: false,
                    checks: Vec::new(),
                    note: None,
                }
            }
        };
        if !hello.ready {
            return RuntimeHalf {
                available: true,
                ready: false,
                checks: Vec::new(),
                note: Some(
                    sysemble_api::i18n::tr(
                        crate::lang::current(),
                        "运行时还没就绪；doctor 部分暂不可用",
                    )
                    .to_string(),
                ),
            };
        }
        match client::call_once("doctor", json!({})) {
            Ok(value) => match serde_json::from_value::<DoctorResult>(value) {
                Ok(result) => RuntimeHalf {
                    available: true,
                    ready: true,
                    checks: result
                        .checks
                        .into_iter()
                        .map(|check: DoctorCheck| Check::new(&check.name, check.ok, check.detail))
                        .collect(),
                    note: None,
                },
                Err(error) => RuntimeHalf {
                    available: true,
                    ready: true,
                    checks: vec![Check::new(
                        "runtime.doctor",
                        false,
                        format!("runtime doctor returned an unexpected shape: {error}"),
                    )],
                    note: None,
                },
            },
            Err(error) if is_not_implemented(&error) => RuntimeHalf {
                available: true,
                ready: true,
                checks: Vec::new(),
                note: Some(sysemble_api::i18n::fill(
                    crate::lang::current(),
                    "运行时部分不可用：{message}",
                    &[("message", &error.message())],
                )),
            },
            Err(error) => RuntimeHalf {
                available: true,
                ready: true,
                checks: vec![Check::new("runtime.doctor", false, error.to_string())],
                note: None,
            },
        }
    }
}

/// Run `probe --json` with a small bound so `doctor` always terminates.
fn run_helper_probe(path: &Path) -> Result<Output, String> {
    let mut child = Command::new(path)
        .args(["probe", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run `{} probe --json`: {error}", path.display()))?;
    let deadline = Instant::now() + HELPER_PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child.wait_with_output().map_err(|error| {
                    format!("cannot read `{} probe --json`: {error}", path.display())
                });
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "`{} probe --json` did not finish within {} second(s)",
                    path.display(),
                    HELPER_PROBE_TIMEOUT.as_secs()
                ));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "cannot wait for `{} probe --json`: {error}",
                    path.display()
                ));
            }
        }
    }
}

fn is_not_implemented(error: &CliError) -> bool {
    error.code() == ErrorCode::SysembleInternal
        && error.message().contains("not implemented in this build")
}

fn one_line(text: &str) -> String {
    text.lines().next().unwrap_or("").trim().to_string()
}

#[cfg(unix)]
fn free_bytes(path: &Path) -> std::io::Result<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    // The home may not exist yet; statvfs its closest existing ancestor.
    let mut target = path.to_path_buf();
    while !target.exists() {
        match target.parent() {
            Some(parent) if parent != target => target = parent.to_path_buf(),
            _ => break,
        }
    }
    let bytes = target.as_os_str().as_bytes();
    let c_path = CString::new(bytes)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has a NUL"))?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: the pointer comes from a live CString and `stat` is a valid,
    // fully owned out-parameter for the duration of the call.
    let result = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((stat.f_bavail as u128 * stat.f_frsize as u128)
        .try_into()
        .unwrap_or(u64::MAX))
}

#[cfg(not(unix))]
fn free_bytes(_path: &Path) -> std::io::Result<u64> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "disk checks are implemented for Unix only",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_starts_and_ends_with_the_contract_markers() {
        let text = guide_text(Lang::Zh);
        assert_eq!(
            text.lines().next(),
            Some(format!("sysemble skill v{}", VERSION).as_str())
        );
        assert_eq!(
            text.lines().last(),
            Some(sysemble_api::guide::GUIDE_MARKER_END)
        );
        assert!(!text.contains("使用约定（占位）"));
        assert!(text.contains("## 使用约定"));
        for expected in [
            "一轮做完一组动作",
            "最便宜的观察",
            "等条件，不等时间",
            "动作回执不等于结果",
            "卡住时在原地恢复",
            "人接管就是硬停",
            "收尾",
            "env finish",
        ] {
            assert!(text.contains(expected), "missing convention `{expected}`");
        }
        let conventions = text
            .split("## 使用约定")
            .nth(1)
            .unwrap()
            .split("## 本机协议")
            .next()
            .unwrap();
        for number in 1..=7 {
            assert!(
                conventions.contains(&format!("{number}. **")),
                "convention {number} is missing"
            );
        }
    }

    #[test]
    fn skill_says_when_to_use_sysemble_before_the_conventions() {
        let text = guide_text(Lang::Zh);
        let when = text
            .find("## 什么时候用 Sysemble")
            .expect("when-to-use section");
        let conventions = text.find("## 使用约定").expect("conventions section");
        assert!(when < conventions, "when-to-use must come first");
        let section = &text[when..conventions];
        for number in 1..=6 {
            assert!(
                section.contains(&format!("\n{number}. **")),
                "item {number} is missing"
            );
        }
        for command in [
            "sysemble env up",
            "sysemble env checkpoint",
            "sysemble env restore",
            "sysemble target up",
            "sysemble target wait",
            "sysemble net create",
            "sysemble target link",
            "sysemble target fault",
            "sysemble check run",
            "sysemble verify",
            "sysemble evidence verify",
            "sysemble bisect",
            "sysemble job wait",
            "sysemble review request",
        ] {
            assert!(
                section.contains(&format!("`{command}`")),
                "`{command}` is missing"
            );
        }
    }

    #[test]
    fn skill_lists_every_cli_method() {
        let text = guide_text(Lang::Zh);
        for spec in sysemble_api::METHODS {
            if spec.cli.is_some() {
                assert!(
                    text.contains(&format!("## `{}`", spec.name)),
                    "{} is missing from skill output",
                    spec.name
                );
            }
        }
    }

    struct FakeProbe {
        system: bool,
        helper: bool,
        base_image: bool,
        home_writable: bool,
        disk_space: bool,
        socket: bool,
        runtime: bool,
        runtime_half_ok: bool,
    }

    impl FakeProbe {
        fn all_ok() -> Self {
            Self {
                system: true,
                helper: true,
                base_image: true,
                home_writable: true,
                disk_space: true,
                socket: true,
                runtime: true,
                runtime_half_ok: true,
            }
        }
    }

    impl DoctorProbe for FakeProbe {
        fn system(&self) -> Check {
            Check::new("system", self.system, "fake")
        }
        fn helper(&self) -> Check {
            Check::new("helper", self.helper, "fake")
        }
        fn base_image(&self) -> Check {
            Check::new("base-image", self.base_image, "fake")
        }
        fn home_writable(&self) -> Check {
            Check::new("home", self.home_writable, "fake")
        }
        fn disk_space(&self) -> Check {
            Check::new("disk", self.disk_space, "fake")
        }
        fn socket(&self) -> Check {
            Check::new("socket", self.socket, "fake")
        }
        fn runtime(&self) -> Check {
            Check::new("runtime", self.runtime, "fake")
        }
        fn runtime_half(&self) -> RuntimeHalf {
            RuntimeHalf {
                available: true,
                ready: true,
                checks: vec![Check::new("runtime.doctor", self.runtime_half_ok, "fake")],
                note: None,
            }
        }
    }

    /// A sandboxed caller cannot write the data directory, but the running
    /// runtime can: doctor must not report a healthy setup as broken.
    #[test]
    fn a_sandboxed_caller_defers_the_home_check_to_the_running_runtime() {
        struct Sandboxed {
            runtime_root_ok: bool,
            ready: bool,
        }
        impl DoctorProbe for Sandboxed {
            fn system(&self) -> Check {
                Check::new("system", true, "fake")
            }
            fn helper(&self) -> Check {
                Check::new("helper", true, "fake")
            }
            fn base_image(&self) -> Check {
                Check::new("base-image", true, "fake")
            }
            fn home_writable(&self) -> Check {
                Check::new(
                    "home",
                    false,
                    "/data is not writable: Operation not permitted",
                )
            }
            fn disk_space(&self) -> Check {
                Check::new("disk", true, "fake")
            }
            fn socket(&self) -> Check {
                Check::new("socket", true, "fake")
            }
            fn runtime(&self) -> Check {
                Check::new("runtime", true, "fake")
            }
            fn runtime_half(&self) -> RuntimeHalf {
                RuntimeHalf {
                    available: true,
                    ready: self.ready,
                    checks: vec![Check::new(RUNTIME_ROOT_CHECK, self.runtime_root_ok, "fake")],
                    note: None,
                }
            }
        }

        // The runtime is ready and can write: the local failure is not one.
        let (checks, half) = evaluate(&Sandboxed {
            runtime_root_ok: true,
            ready: true,
        });
        let home = checks.iter().find(|check| check.name == "home").unwrap();
        assert!(home.ok, "{home:?}");
        assert!(home.detail.contains("Operation not permitted"), "{home:?}");
        assert!(home.detail.contains("runtime can write"), "{home:?}");
        assert!(passed(&checks, &half));
        assert_eq!(doctor_exit(passed(&checks, &half)), 0);

        // The runtime cannot write either: both failures stand.
        let (checks, half) = evaluate(&Sandboxed {
            runtime_root_ok: false,
            ready: true,
        });
        assert!(!checks.iter().find(|check| check.name == "home").unwrap().ok);
        assert!(!passed(&checks, &half));

        // The runtime has not finished starting: its answer is not used.
        let (checks, half) = evaluate(&Sandboxed {
            runtime_root_ok: true,
            ready: false,
        });
        assert!(!checks.iter().find(|check| check.name == "home").unwrap().ok);
        assert!(!passed(&checks, &half));
    }

    /// Acceptance item 15: every check has a passing and a failing case.
    #[test]
    fn every_doctor_check_can_pass_and_fail() {
        let pass = FakeProbe::all_ok();
        let (checks, half) = evaluate(&pass);
        assert!(passed(&checks, &half));

        type Fail = fn(&mut FakeProbe);
        let fields: [(&str, Fail); 8] = [
            ("system", |probe| probe.system = false),
            ("helper", |probe| probe.helper = false),
            ("base-image", |probe| probe.base_image = false),
            ("home", |probe| probe.home_writable = false),
            ("disk", |probe| probe.disk_space = false),
            ("socket", |probe| probe.socket = false),
            ("runtime", |probe| probe.runtime = false),
            ("runtime.doctor", |probe| probe.runtime_half_ok = false),
        ];
        for (name, fail) in fields {
            let mut probe = FakeProbe::all_ok();
            fail(&mut probe);
            let (checks, half) = evaluate(&probe);
            let found = checks
                .iter()
                .chain(half.checks.iter())
                .find(|check| check.name == name)
                .unwrap_or_else(|| panic!("check `{name}` is missing"));
            assert!(!found.ok, "check `{name}` should fail");
            assert!(!passed(&checks, &half), "`{name}` failure must fail doctor");
        }
    }

    #[test]
    fn doctor_json_failure_lists_failed_checks_and_carries_all_of_them() {
        let mut probe = FakeProbe::all_ok();
        probe.helper = false;
        probe.runtime_half_ok = false;
        let (checks, half) = evaluate(&probe);
        let passed = passed(&checks, &half);
        assert!(!passed);
        let value = doctor_json(&checks, &half, passed);
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["code"], "SYSEMBLE_HOST_UNSUPPORTED");
        assert_eq!(value["error"]["retryable"], false);
        let message = value["error"]["message"].as_str().unwrap();
        assert!(message.contains("helper"), "{message}");
        assert!(message.contains("runtime.doctor"), "{message}");
        assert_eq!(value["data"]["passed"], false);
        assert_eq!(value["data"]["checks"].as_array().unwrap().len(), 7);
        assert_eq!(
            value["data"]["runtime"]["checks"].as_array().unwrap().len(),
            1
        );
        assert_eq!(doctor_exit(passed), 71);
    }

    #[test]
    fn doctor_json_success_is_ok_true_and_exit_zero() {
        let probe = FakeProbe::all_ok();
        let (checks, half) = evaluate(&probe);
        assert!(passed(&checks, &half));
        let value = doctor_json(&checks, &half, true);
        assert_eq!(value["ok"], true);
        assert!(value.get("error").is_none());
        assert_eq!(doctor_exit(true), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_linux_host_is_supported_on_x86_64_and_its_image_hint_names_no_bundle() {
        let nowhere = PathBuf::from("/nonexistent/sysemble-doctor");
        let probe = SystemProbe {
            home: nowhere.clone(),
            socket: nowhere.join("run/api.sock"),
            hello: Err(CliError::new(ErrorCode::SysembleInternal, "no answer")),
        };
        let system = probe.system();
        assert_eq!(system.ok, cfg!(target_arch = "x86_64"), "{system:?}");
        assert!(!system.detail.contains("macOS"), "{system:?}");
        let image = probe.base_image();
        assert!(!image.detail.contains("Sysemble.app"), "{image:?}");
    }

    #[test]
    fn unavailable_runtime_half_is_not_a_failure() {
        let probe = FakeProbe::all_ok();
        let (checks, _) = evaluate(&probe);
        let half = RuntimeHalf {
            available: true,
            ready: true,
            checks: Vec::new(),
            note: Some("运行时部分不可用：not implemented in this build".to_string()),
        };
        assert!(passed(&checks, &half));
    }

    #[test]
    fn resolved_cli_finds_the_bundled_helper_in_contents_helpers() {
        use std::os::unix::fs::symlink;
        let root =
            std::env::temp_dir().join(format!("sysemble-cli-helper-layout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let app = root.join("X.app");
        let helpers = app.join("Contents/Helpers");
        std::fs::create_dir_all(&helpers).unwrap();
        let cli = helpers.join("sysemble");
        std::fs::write(&cli, b"cli").unwrap();
        let helper = helpers.join("sysemble-vm");
        {
            use std::io::Write as _;
            use std::process::{Command, Stdio};
            let mut child = Command::new("sh")
                .arg("-c")
                .arg("cat > \"$1\" && chmod 755 \"$1\"")
                .arg("sh")
                .arg(&helper)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(b"#!/bin/sh\nexit 0\n")
                .unwrap();
            assert!(child.wait().unwrap().success());
        }
        std::fs::create_dir_all(root.join("bin")).unwrap();
        let link = root.join("bin/sysemble");
        symlink("../X.app/Contents/Helpers/sysemble", &link).unwrap();
        let resolved = crate::launcher::resolve_executable(&link);
        assert_eq!(resolved, std::fs::canonicalize(&cli).unwrap());
        let found = sysemble_env::find_helper(None, &resolved, None);
        assert_eq!(found, Some(std::fs::canonicalize(&helper).unwrap()));
        let _ = std::fs::remove_dir_all(root);
    }
}
