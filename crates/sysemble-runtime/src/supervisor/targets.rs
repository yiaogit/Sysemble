//! The `target.*` methods (M2 contract L5; design 0008 §5.4).
//!
//! Before the driver is asked anything, the workspace is checked the way M1
//! checks it for a command: it has to exist (`SYSEMBLE_NOT_FOUND`), must not
//! be archived (`SYSEMBLE_PROTECTED`) and has to be ready (`SYSEMBLE_BUSY`).
//! One `target.*` call runs per workspace at a time; a second one is told to
//! retry rather than made to wait behind a start that can take many seconds.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use sysemble_api::{
    ApiError, ErrorCode, TargetDownParams, TargetDownResult, TargetQueryParams, TargetSerialParams,
    TargetSerialResult, TargetStatusResult, TargetUpParams, TargetUpResult,
};

use super::{checkpoint, Supervisor};
use crate::exec::{CapturedOutput, ExecError, ExecRequest, Executor, WorkspaceAccess};
use crate::nodes::repo::{open_root, read_small};
use crate::target::exchange::Exchange;
use crate::target::guest::{GuestDriver, ToolRunner, EXCHANGE_NAME, GUEST_EXCHANGE_DIR};
use crate::target::launch::in_workspace;
use crate::target::service::{Target, DEFINITION_MAX_BYTES};
use crate::target::store::TargetStore;
use crate::target::TargetDriver;

/// Runs the delivered tool in a workspace through the executor.
struct ExecutorRunner {
    executor: Arc<dyn Executor>,
    access: WorkspaceAccess,
    /// The tool on the host, for putting it back (see `run`).
    tool: std::path::PathBuf,
}

/// The command line that runs `sysemble-guest target <args…>` in a workspace.
///
/// As root, like every other use of the delivered tool: it is installed for
/// root only (`exec::ssh::guest_tool_install_script`), and the workspace's
/// own user must not be able to disturb a target's state directory by
/// accident. `-n`: never wait for a password that nobody will type. (Found
/// on the first run in a real workspace: started as the workspace's user,
/// the tool could not even be executed.)
fn tool_argv(args: &[String]) -> Vec<String> {
    let mut argv = vec![
        "sudo".to_string(),
        "-n".to_string(),
        checkpoint::GUEST_TOOL.to_string(),
        "target".to_string(),
    ];
    argv.extend_from_slice(args);
    argv
}

/// The command line that asks whether the tool is in the workspace at all.
/// It prints one word, so that an answer can be told from no answer.
fn tool_presence_argv() -> Vec<String> {
    vec![
        "sudo".to_string(),
        "-n".to_string(),
        "sh".to_string(),
        "-c".to_string(),
        format!(
            "test -e {tool} && echo present || echo absent",
            tool = checkpoint::GUEST_TOOL
        ),
    ]
}

/// How long the question "is the tool there" may take.
const TOOL_PRESENCE_TIMEOUT: Duration = Duration::from_secs(10);

/// Run the tool once; put it back and run it once more only when it is
/// known not to have been there.
///
/// The tool always prints a line. Nothing at all, and a failure, has two
/// very different causes. The tool was not there — it lives on a memory file
/// system and is gone if the machine was restarted underneath without the
/// runtime noticing; then nothing was done, and running the command again
/// repeats nothing. Or the tool was started and ended without a word —
/// killed, out of memory — after doing part of its work; running `up`,
/// `keys` or `serial-write` again then would start, press or send twice. The
/// exit code cannot tell the two apart (the command that raises the tool to
/// root reports a missing program with a plain failure). So the workspace is
/// asked: only the answer "absent" allows a second run. Any other answer, or
/// none, and the first result stands and is reported as it is.
fn run_tool(
    capture: &dyn Fn(&ExecRequest) -> Result<CapturedOutput, ExecError>,
    put_back: &dyn Fn() -> Result<bool, ExecError>,
    args: &[String],
    timeout: Duration,
) -> Result<CapturedOutput, ExecError> {
    let request = ExecRequest {
        argv: tool_argv(args),
        env: BTreeMap::new(),
        timeout: Some(timeout),
    };
    let answer = capture(&request)?;
    if answer.exit_code == 0 || !answer.stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok(answer);
    }
    let presence = capture(&ExecRequest {
        argv: tool_presence_argv(),
        env: BTreeMap::new(),
        timeout: Some(TOOL_PRESENCE_TIMEOUT),
    });
    let absent = matches!(
        &presence,
        Ok(found) if found.exit_code == 0
            && String::from_utf8_lossy(&found.stdout).trim() == "absent"
    );
    if absent && put_back().is_ok() {
        return capture(&request);
    }
    Ok(answer)
}

impl ToolRunner for ExecutorRunner {
    fn run(&self, args: &[String], timeout: Duration) -> Result<CapturedOutput, ExecError> {
        run_tool(
            &|request| self.executor.capture(&self.access, request),
            &|| {
                self.executor
                    .deliver_tool(&self.access, &self.tool, checkpoint::GUEST_TOOL)
            },
            args,
            timeout,
        )
    }
}

/// Marks a workspace as having a `target.*` call in progress.
struct TargetCall<'a> {
    supervisor: &'a Supervisor,
    name: String,
}

impl Drop for TargetCall<'_> {
    fn drop(&mut self) {
        self.supervisor
            .target_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.name);
    }
}

impl Supervisor {
    fn targets_root(&self) -> std::path::PathBuf {
        self.config.home.join("targets")
    }

    /// Drop what the host knows about the target of `name`. Called whenever
    /// the workspace's machine goes away or its disk is replaced: the target
    /// ran inside it and is gone with it. A state directory the disk may
    /// still carry is cleared by the driver the next time one is created.
    pub(crate) fn forget_target(&self, name: &str) {
        let _ = TargetStore::new(&self.targets_root(), name).remove();
        // The machine is going away or coming back: the tool has to be
        // looked at again before it is next used.
        self.target_tool_ready
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(name);
    }

    fn begin_target_call(&self, name: &str) -> Result<TargetCall<'_>, ApiError> {
        let mut calls = self
            .target_calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !calls.insert(name.to_string()) {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("another target operation is in progress in workspace `{name}`"),
            )
            .with_next("retry in a moment"));
        }
        Ok(TargetCall {
            supervisor: self,
            name: name.to_string(),
        })
    }

    fn target_driver(
        &self,
        name: &str,
        access: &WorkspaceAccess,
    ) -> Result<Arc<dyn TargetDriver>, ApiError> {
        if let Some(driver) = &self.config.target_driver {
            return Ok(Arc::clone(driver));
        }
        let ready = self
            .target_tool_ready
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(name);
        if !ready {
            self.ensure_guest_tool(access)?;
            self.target_tool_ready
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(name.to_string());
        }
        let control = access.control_dir.as_path();
        let opened = match (
            control.parent(),
            control.file_name().and_then(|name| name.to_str()),
        ) {
            (Some(root), Some(shared)) => {
                Exchange::open(root, shared, EXCHANGE_NAME, GUEST_EXCHANGE_DIR)
            }
            _ => Err(crate::target::DriverError::malformed(
                "the workspace has no control directory",
            )),
        };
        let exchange = opened.map_err(|error| ApiError::internal(error.message))?;
        Ok(Arc::new(GuestDriver::new(
            Box::new(ExecutorRunner {
                executor: Arc::clone(&self.config.executor),
                access: access.clone(),
                tool: self.guest_tool()?,
            }),
            exchange,
        )))
    }

    /// The text of the definition file `relative` (a path under the
    /// workspace's `/work`), read from the shared directory on the host.
    /// That directory is writable from inside the workspace, so the file is
    /// read like the files under `.git` are: no symbolic link is followed on
    /// the way, only a regular file with one name is read, and never more
    /// than a definition can be.
    fn read_definition(&self, repo_host: &str, relative: &str) -> Result<Vec<u8>, ApiError> {
        let unreadable = || {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!(
                    "`{relative}` cannot be read from the workspace's shared directory: it is missing, is (or lies behind) a symbolic link, is not a regular file with a single name, or is larger than {DEFINITION_MAX_BYTES} bytes"
                ),
            )
        };
        if repo_host.is_empty() {
            return Err(ApiError::invalid(
                "this workspace shares no directory, so there is nowhere to read a definition from",
            ));
        }
        let components: Vec<&str> = relative.split('/').collect();
        if components
            .iter()
            .any(|part| part.is_empty() || *part == "." || *part == "..")
        {
            return Err(ApiError::invalid(format!(
                "`{relative}` is not a plain path under /work"
            )));
        }
        let root = open_root(Path::new(repo_host)).ok_or_else(unreadable)?;
        read_small(&root, &components, DEFINITION_MAX_BYTES).ok_or_else(unreadable)
    }

    /// Run `action` on the target of the workspace `env` names.
    fn with_target<T>(
        &self,
        env: Option<&str>,
        session: &str,
        kind: &str,
        action: impl FnOnce(&Target<'_>, &super::WorkspaceRecord) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let name = self.resolve_for_operation(env, session)?;
        let (record, access) = self.ready_access(&name)?;
        // Keeps the workspace from being stopped or replaced underneath.
        let _reservation = self.reserve_shared(&name, kind)?;
        let _call = self.begin_target_call(&name)?;
        let driver = self.target_driver(&name, &access)?;
        let target = Target {
            name: &name,
            store: TargetStore::new(&self.targets_root(), &name),
            driver: driver.as_ref(),
        };
        action(&target, &record)
    }

    pub fn target_up(
        &self,
        params: &TargetUpParams,
        session: &str,
    ) -> Result<TargetUpResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.up",
            |target, record| match &params.file {
                Some(file) => {
                    let text = self.read_definition(&record.repo.host, file)?;
                    target.up_new(&text, record.memory_mb, &in_workspace)
                }
                None => target.up_again(),
            },
        )
    }

    pub fn target_status(
        &self,
        params: &TargetQueryParams,
        session: &str,
    ) -> Result<TargetStatusResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.status",
            |target, _| target.status(),
        )
    }

    pub fn target_down(
        &self,
        params: &TargetDownParams,
        session: &str,
    ) -> Result<TargetDownResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.down",
            |target, _| target.down(params.keep),
        )
    }

    pub fn target_serial(
        &self,
        params: &TargetSerialParams,
        session: &str,
    ) -> Result<TargetSerialResult, ApiError> {
        self.with_target(
            params.env.as_deref(),
            session,
            "target.serial",
            |target, _| target.serial(params.since, params.tail),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_is_run_as_root_without_ever_asking_for_a_password() {
        let argv = tool_argv(&[
            "status".to_string(),
            "--state-dir".to_string(),
            "/d".to_string(),
        ]);
        assert_eq!(
            argv,
            [
                "sudo",
                "-n",
                "/run/sysemble-tools/sysemble-guest",
                "target",
                "status",
                "--state-dir",
                "/d"
            ]
        );
    }

    /// What the workspace is scripted to say, and what was asked of it.
    struct Scripted {
        answers: std::cell::RefCell<Vec<Result<CapturedOutput, ExecError>>>,
        asked: std::cell::RefCell<Vec<Vec<String>>>,
        put_back: std::cell::Cell<usize>,
        put_back_fails: bool,
    }

    impl Scripted {
        fn new(answers: Vec<Result<CapturedOutput, ExecError>>) -> Self {
            Scripted {
                answers: std::cell::RefCell::new(answers),
                asked: std::cell::RefCell::new(Vec::new()),
                put_back: std::cell::Cell::new(0),
                put_back_fails: false,
            }
        }

        fn run(&self, command: &str) -> Result<CapturedOutput, ExecError> {
            run_tool(
                &|request| {
                    self.asked.borrow_mut().push(request.argv.clone());
                    self.answers.borrow_mut().remove(0)
                },
                &|| {
                    self.put_back.set(self.put_back.get() + 1);
                    if self.put_back_fails {
                        Err(ExecError::Failed("cannot install".to_string()))
                    } else {
                        Ok(true)
                    }
                },
                &[
                    command.to_string(),
                    "--state-dir".to_string(),
                    "/d".to_string(),
                ],
                Duration::from_secs(5),
            )
        }

        fn tool_runs(&self) -> usize {
            self.asked
                .borrow()
                .iter()
                .filter(|argv| argv.get(2).map(String::as_str) == Some(checkpoint::GUEST_TOOL))
                .count()
        }
    }

    fn said(exit_code: i32, stdout: &str) -> Result<CapturedOutput, ExecError> {
        Ok(CapturedOutput {
            exit_code,
            stdout: stdout.as_bytes().to_vec(),
        })
    }

    /// Every command that must not be done twice, and one that may.
    const COMMANDS: [&str; 5] = ["up", "keys", "serial-write", "down", "status"];

    #[test]
    fn a_tool_that_was_started_and_ended_without_a_word_is_never_run_again() {
        // Killed (137), out of memory, crashed (139), or a plain failure: the
        // tool is there, so it may have done part of the work.
        for command in COMMANDS {
            for exit_code in [1, 137, 139, 143] {
                let scripted = Scripted::new(vec![said(exit_code, ""), said(0, "present\n")]);
                let answer = scripted.run(command).expect("the first result stands");
                assert_eq!(answer.exit_code, exit_code, "{command}");
                assert!(answer.stdout.is_empty(), "{command}");
                assert_eq!(scripted.tool_runs(), 1, "{command} was run again");
                assert_eq!(scripted.put_back.get(), 0, "{command}");
                assert_eq!(scripted.asked.borrow()[1], tool_presence_argv());
            }
        }
    }

    #[test]
    fn a_tool_that_is_not_there_is_put_back_and_run_once_more() {
        for command in COMMANDS {
            let scripted = Scripted::new(vec![
                said(1, ""),
                said(0, "absent\n"),
                said(0, "{\"ok\":true}\n"),
            ]);
            let answer = scripted.run(command).expect("second run");
            assert_eq!(answer.exit_code, 0, "{command}");
            assert_eq!(scripted.tool_runs(), 2, "{command}");
            assert_eq!(scripted.put_back.get(), 1, "{command}");
            let asked = scripted.asked.borrow();
            assert_eq!(asked[0], asked[2], "the same command line both times");
        }
    }

    #[test]
    fn without_a_clear_answer_that_the_tool_is_absent_nothing_is_run_again() {
        // The question itself fails, cannot be asked, or answers something
        // else: not knowing is not a licence to repeat.
        let unclear: Vec<Result<CapturedOutput, ExecError>> = vec![
            said(1, ""),
            said(1, "absent\n"),
            said(0, ""),
            said(0, "absent present\n"),
            said(0, "sudo: a password is required\n"),
            Err(ExecError::Failed("connection lost".to_string())),
        ];
        for presence in unclear {
            let scripted = Scripted::new(vec![said(127, " \n"), presence]);
            let answer = scripted.run("up").expect("the first result stands");
            assert_eq!(answer.exit_code, 127);
            assert_eq!(scripted.tool_runs(), 1);
            assert_eq!(scripted.put_back.get(), 0);
        }
    }

    #[test]
    fn a_tool_that_answers_is_asked_once_and_nothing_else_is_asked() {
        // A failure the tool reports in its own words is an answer.
        for (exit_code, stdout) in [(0, "{\"ok\":true}\n"), (1, "{\"error\":{}}\n")] {
            let scripted = Scripted::new(vec![said(exit_code, stdout)]);
            let answer = scripted.run("keys").expect("answer");
            assert_eq!(answer.stdout, stdout.as_bytes());
            assert_eq!(scripted.asked.borrow().len(), 1);
            assert_eq!(scripted.put_back.get(), 0);
        }
    }

    #[test]
    fn a_tool_that_cannot_be_put_back_leaves_the_first_result() {
        let mut scripted = Scripted::new(vec![said(1, ""), said(0, "absent\n")]);
        scripted.put_back_fails = true;
        let answer = scripted.run("up").expect("the first result stands");
        assert_eq!(answer.exit_code, 1);
        assert_eq!(scripted.tool_runs(), 1);
        assert_eq!(scripted.put_back.get(), 1);
    }

    #[test]
    fn a_first_call_that_cannot_be_made_is_an_error_and_nothing_follows() {
        let scripted = Scripted::new(vec![Err(ExecError::Failed("unreachable".to_string()))]);
        assert!(scripted.run("up").is_err());
        assert_eq!(scripted.asked.borrow().len(), 1);
        assert_eq!(scripted.put_back.get(), 0);
    }
}
