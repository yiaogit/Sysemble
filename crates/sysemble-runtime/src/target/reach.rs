//! Reaching into a running target: a command, a file in, a file out
//! (design 0011 §3).
//!
//! Every call has two parts. The first is done while the caller holds the
//! workspace's one-target-call-at-a-time lock: is there a target, can it be
//! logged in to, is it running. The second — the driver call, which lasts as
//! long as the command does — is done without that lock, so the target's
//! status, its screen and another command are served meanwhile.
//!
//! How a call ended is said with an [`Outcome`], not with an API error code.
//! Two readers translate it: [`Target::reach_error`] into the API's codes,
//! and the check executor into a verdict. The codes cannot serve both: "the
//! destination directory is missing in the workspace" and "the target could
//! not read the file" are the same code and opposite verdicts.

use std::time::Duration;

use sysemble_api::{AccessChannel, ApiError, ErrorCode};

use super::driver::{DriverError, DriverErrorKind, ExecReport, Login, LoginSecret, Moved};
use super::launch::Instance;
use super::service::{parse_definition, Target};

/// Longest command handed to the target's shell, in bytes (contract L5).
pub const COMMAND_MAX: usize = sysemble_api::methods::EXEC_COMMAND_MAX;
/// Longest path inside the target, in bytes.
pub const TARGET_PATH_MAX: usize = 4_096;

/// How a call into the target ended when it did not succeed. The text in a
/// variant is what the tool or the target said, never the login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// This workspace has no target.
    NoTarget,
    /// The definition gives no way in that can do this: no `access`, or the
    /// serial channel.
    NoAccess(NoAccess),
    /// The request itself cannot be carried out as given: a command that is
    /// too long, a source that is not a regular file or is too large, a file
    /// coming out that is larger than a copy may move.
    Invalid(String),
    /// The target this call was talking to is not there to talk to: stopped
    /// at the start, or stopped, taken down, started again or replaced on
    /// the way. The text is the whole message; empty until
    /// [`Target::reach_settle`] has filled it in.
    TargetExited { message: String, now: Now },
    /// Logging in did not work, or the connection failed.
    Unreachable(String),
    /// The time limit ran out.
    Timeout,
    /// Into the target: the source is not there in the workspace.
    SourceMissing(String),
    /// Out of the target: the directory to write into is not there in the
    /// workspace.
    DestinationMissing(String),
    /// Out of the target: the target could not read the file.
    ReadRefused(String),
    /// Into the target: the target could not write the file.
    WriteRefused(String),
    /// The tool's answer was not one this runtime accepts, or the tool
    /// failed on its own account.
    Tool(String),
}

/// What is in the workspace after the target a call was talking to went
/// away. Decides what the caller is told to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Now {
    /// The same target, stopped.
    Stopped,
    /// No target.
    Removed,
    /// A running target: the same one started again, or another one.
    Running,
}

/// Why a definition gives no usable way in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoAccess {
    /// No `access` at all.
    Missing,
    /// `access.serial`: logging in only (contract L4).
    Serial,
}

/// Which call an [`Outcome`] is about; the wording of the API error depends
/// on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reaching<'a> {
    Exec {
        timeout: Duration,
    },
    Into {
        src: &'a str,
        to: &'a str,
        timeout: Duration,
    },
    OutOf {
        from: &'a str,
        dst: &'a str,
        timeout: Duration,
    },
    /// The digest of a file in the target (the check executor's
    /// `assert file_sha256`); nothing is written anywhere.
    Digest {
        path: &'a str,
        timeout: Duration,
    },
    /// A look from outside (`assert: {probe: …}`); nobody logs in.
    Outside {
        timeout: Duration,
    },
}

/// What the first part of a call established.
pub struct Reach {
    instance: Instance,
    /// The boot the target was in when the call began.
    boot: u32,
    login: Login,
}

/// POSIX single-quote one argument. A single quote cannot stand inside a
/// single-quoted string, so the string is closed, the quote escaped, and the
/// string opened again.
pub fn quote_argument(argument: &str) -> String {
    format!("'{}'", argument.replace('\'', "'\\''"))
}

/// The command line handed to the target's login shell (contract L5): one
/// argument as it is — so pipes and redirections can be written — and
/// several each quoted, so each stays one argument.
pub fn command_line(argv: &[String]) -> Result<String, Outcome> {
    let command = match argv {
        [] => return Err(Outcome::Invalid("the command is empty".to_string())),
        [only] => only.clone(),
        several => several
            .iter()
            .map(|argument| quote_argument(argument))
            .collect::<Vec<_>>()
            .join(" "),
    };
    if command.is_empty() {
        return Err(Outcome::Invalid("the command is empty".to_string()));
    }
    if command.contains('\0') {
        return Err(Outcome::Invalid(
            "the command contains a NUL byte".to_string(),
        ));
    }
    if command.len() > COMMAND_MAX {
        return Err(Outcome::Invalid(format!(
            "the command is {} bytes long; the limit is {COMMAND_MAX}",
            command.len()
        )));
    }
    Ok(command)
}

/// A path inside the target: absolute, 1 through 4096 bytes, no NUL and no
/// line break (design 0011 §2).
pub fn target_path(field: &str, path: &str) -> Result<(), Outcome> {
    if path.starts_with('/') && path.len() <= TARGET_PATH_MAX && !path.contains(['\0', '\n', '\r'])
    {
        return Ok(());
    }
    Err(Outcome::Invalid(format!(
        "{field}: a path inside the target is absolute, at most {TARGET_PATH_MAX} bytes, and has no NUL or line break"
    )))
}

/// A path under the workspace's `/work`, as the tool will be given it. The
/// API type has already refused absolute paths and `..`; what is left to
/// refuse is what cannot be handed over on a command line.
pub fn work_path(field: &str, path: &str) -> Result<String, Outcome> {
    if path.is_empty() || path.len() > TARGET_PATH_MAX || path.contains(['\0', '\n', '\r']) {
        return Err(Outcome::Invalid(format!(
            "{field}: a path under /work is 1 through {TARGET_PATH_MAX} bytes and has no NUL or line break"
        )));
    }
    Ok(format!("/work/{path}"))
}

fn exited_on_the_way() -> Outcome {
    Outcome::TargetExited {
        message: String::new(),
        now: Now::Stopped,
    }
}

fn tool(error: DriverError) -> Outcome {
    Outcome::Tool(format!("{:?}: {}", error.kind, error.message))
}

/// What a failed `exec` means.
fn exec_outcome(error: DriverError) -> Outcome {
    match error.kind {
        DriverErrorKind::NotFound => Outcome::NoTarget,
        DriverErrorKind::NotRunning => exited_on_the_way(),
        DriverErrorKind::Unreachable => Outcome::Unreachable(error.message),
        DriverErrorKind::Timeout => Outcome::Timeout,
        DriverErrorKind::Invalid => Outcome::Invalid(error.message),
        _ => tool(error),
    }
}

/// What a failed `put` (`into`) or `get` means.
///
/// The tool says `not_found` both for a target that is not there and for the
/// workspace-side file or directory that is not. Here it is read as the
/// second; [`Target::reach_settle`] then looks whether the target the call
/// began with is still known. If it is, the tool cannot have meant the
/// target; if it is not, that is what is answered.
fn copy_outcome(error: DriverError, into: bool) -> Outcome {
    match (error.kind, into) {
        (DriverErrorKind::NotFound, true) => Outcome::SourceMissing(error.message),
        (DriverErrorKind::NotFound, false) => Outcome::DestinationMissing(error.message),
        (DriverErrorKind::Refused, true) => Outcome::WriteRefused(error.message),
        (DriverErrorKind::Refused, false) => Outcome::ReadRefused(error.message),
        (DriverErrorKind::NotRunning, _) => exited_on_the_way(),
        (DriverErrorKind::Unreachable, _) => Outcome::Unreachable(error.message),
        (DriverErrorKind::Timeout, _) => Outcome::Timeout,
        (DriverErrorKind::Invalid, _) => Outcome::Invalid(error.message),
        _ => tool(error),
    }
}

impl Target<'_> {
    /// The first part of a call. The caller holds the target-call lock.
    ///
    /// The login is read from the stored definition every time: the record
    /// keeps no password (design 0008 §5.3).
    pub fn reach_prepare(&self) -> Result<Reach, Outcome> {
        let internal = |error: ApiError| Outcome::Tool(error.message);
        let Some((mut record, status)) = self.present().map_err(internal)? else {
            return Err(Outcome::NoTarget);
        };
        let stored = self.store.definition().map_err(|error| {
            Outcome::Tool(format!("the stored definition cannot be read: {error}"))
        })?;
        let definition = parse_definition(&stored).map_err(internal)?;
        let ssh = match definition.channel() {
            Some(AccessChannel::Ssh) => definition
                .access
                .as_ref()
                .and_then(|access| access.ssh.as_ref()),
            Some(AccessChannel::Serial) => return Err(Outcome::NoAccess(NoAccess::Serial)),
            None => None,
        };
        let Some(ssh) = ssh else {
            return Err(Outcome::NoAccess(NoAccess::Missing));
        };
        let secret = match (&ssh.password, &ssh.key) {
            (Some(password), None) => LoginSecret::Password(password.clone()),
            (None, Some(key)) => LoginSecret::Key(format!("/work/{key}")),
            _ => return Err(Outcome::NoAccess(NoAccess::Missing)),
        };
        if !status.running {
            return Err(Outcome::TargetExited {
                message: self.exited(&mut record).message,
                now: Now::Stopped,
            });
        }
        Ok(Reach {
            boot: record.boot,
            instance: record.instance,
            login: Login {
                user: ssh.user.clone(),
                secret,
            },
        })
    }

    /// Run `command` in the target. No lock is held.
    pub fn reach_exec(
        &self,
        reach: &Reach,
        command: &str,
        timeout: Duration,
    ) -> Result<ExecReport, Outcome> {
        self.driver
            .exec(&reach.instance, &reach.login, command, timeout)
            .map_err(exec_outcome)
    }

    /// Send the workspace's file `work` to `to` in the target. The file is
    /// read inside the workspace: the host does not open, or even look at,
    /// anything in that directory (contract L12).
    pub fn reach_put(
        &self,
        reach: &Reach,
        work: &str,
        to: &str,
        timeout: Duration,
    ) -> Result<Moved, Outcome> {
        self.driver
            .put(&reach.instance, &reach.login, work, to, timeout)
            .map_err(|error| copy_outcome(error, true))
    }

    /// Fetch `from` in the target into the workspace's file `work`.
    pub fn reach_get(
        &self,
        reach: &Reach,
        from: &str,
        work: &str,
        timeout: Duration,
    ) -> Result<Moved, Outcome> {
        self.driver
            .get(&reach.instance, &reach.login, from, work, timeout)
            .map_err(|error| copy_outcome(error, false))
    }

    /// The digest of `path` in the target, for the check executor.
    pub fn reach_sha256(
        &self,
        reach: &Reach,
        path: &str,
        timeout: Duration,
    ) -> Result<Moved, Outcome> {
        self.driver
            .file_sha256(&reach.instance, &reach.login, path, timeout)
            .map_err(|error| copy_outcome(error, false))
    }

    /// Look at the target from outside, for the check executor.
    pub fn reach_look(
        &self,
        reach: &Reach,
        question: super::outside::Question,
    ) -> Result<sysemble_api::OutsideProbeRecord, Outcome> {
        self.driver
            .look_from_outside(&reach.instance, question)
            .map_err(exec_outcome)
    }

    /// Finish an outcome by looking at the target once more. The caller
    /// holds the target-call lock again.
    ///
    /// Between the two parts of a call nothing holds the target still: it
    /// can be stopped, taken down, started again, or replaced by another.
    /// What the tool then says is true of the moment it looked and is not
    /// enough to answer with — "no such target" and "no such file" are one
    /// word to it, and "cannot connect" is also what a target that was
    /// started again looks like. So whenever the answer depends on whether
    /// the target is still the one the call began with, that is asked here.
    pub fn reach_settle(&self, reach: &Reach, outcome: Outcome) -> Outcome {
        let exited = matches!(outcome, Outcome::TargetExited { .. });
        let about_the_target = match &outcome {
            Outcome::TargetExited { message, .. } => message.is_empty(),
            Outcome::NoTarget
            | Outcome::Unreachable(_)
            | Outcome::SourceMissing(_)
            | Outcome::DestinationMissing(_) => true,
            _ => false,
        };
        if !about_the_target {
            return outcome;
        }
        let name = self.name;
        let gone = |message: String, now: Now| Outcome::TargetExited { message, now };
        match self.present() {
            // Not to be had right now: answer with what the tool said.
            Err(_) => outcome,
            Ok(None) => gone(
                format!("the target of `{name}` was taken down while this was running"),
                Now::Removed,
            ),
            Ok(Some((record, _))) if record.instance != reach.instance => gone(
                format!(
                    "the target of `{name}` was replaced by another one while this was running"
                ),
                Now::Running,
            ),
            // From here on it is the target the call began with. The tool
            // looks at the workspace's side of a copy before it looks at the
            // target at all, and "not there" can now only have been about
            // that file or directory: true whatever has become of the
            // target since, so it stands.
            Ok(Some(_))
                if matches!(
                    outcome,
                    Outcome::SourceMissing(_) | Outcome::DestinationMissing(_)
                ) =>
            {
                outcome
            }
            Ok(Some((mut record, status))) if !status.running => {
                gone(self.exited(&mut record).message, Now::Stopped)
            }
            Ok(Some((record, _))) if record.boot != reach.boot => gone(
                format!(
                    "the target of `{name}` was stopped and started again while this was running"
                ),
                Now::Running,
            ),
            // The same target in the same boot, running.
            Ok(Some(_)) if exited => Outcome::Tool(
                "the tool reported the target as stopped, and it is running".to_string(),
            ),
            Ok(Some(_)) if outcome == Outcome::NoTarget => {
                Outcome::Tool("the tool reported no such target, and it is there".to_string())
            }
            Ok(Some(_)) => outcome,
        }
    }

    /// The API's answer for an outcome (design 0011 §3.4).
    pub fn reach_error(&self, outcome: Outcome, reaching: Reaching<'_>) -> ApiError {
        let name = self.name;
        match outcome {
            Outcome::NoTarget => self.no_target(),
            Outcome::NoAccess(NoAccess::Missing) => ApiError::invalid(format!(
                "the target of `{name}` has no `access` in its definition, so there is no way into it"
            ))
            .with_next("add `access.ssh` (user and password, or user and key) to target.yaml and start the target again"),
            Outcome::NoAccess(NoAccess::Serial) => ApiError::invalid(format!(
                "the target of `{name}` is reached over its serial port, which is for logging in only: commands and files need `access.ssh`"
            ))
            .with_next(format!(
                "its serial port can still be read and typed into: sysemble target serial {workspace}{named}; sysemble target input {workspace}{named} --to serial --type <text>",
                workspace = name,
                named = self.store.name_option()
            )),
            Outcome::Invalid(message) => ApiError::invalid(message),
            Outcome::TargetExited { message, now } => {
                let message = if message.is_empty() {
                    format!("the target of `{name}` stopped while this was running")
                } else {
                    message
                };
                let next = match now {
                    Now::Stopped => self.exited_next(),
                    Now::Removed => {
                        format!(
                            "start a new one: sysemble target up {name}{} --file target.yaml",
                            self.store.name_option()
                        )
                    }
                    Now::Running => format!(
                        "a target is running there now; see how far it has booted, then run this again: sysemble target status {name}{}",
                        self.store.name_option()
                    ),
                };
                ApiError::new(ErrorCode::SysembleTargetExited, message).with_next(next)
            }
            Outcome::Unreachable(said) => ApiError::new(
                ErrorCode::SysembleGuestUnreachable,
                match reaching {
                    Reaching::Outside { .. } => {
                        format!("the target of `{name}` could not be looked at from outside: {said}")
                    }
                    _ => format!("could not log in to the target of `{name}`: {said}"),
                },
            )
            .with_next(format!(
                "see how far it has booted: sysemble target status {workspace}{named}; sysemble target serial {workspace}{named} --tail 50",
                workspace = name,
                named = self.store.name_option()
            )),
            Outcome::Timeout => {
                let (seconds, after) = match reaching {
                    Reaching::Exec { timeout } => (
                        timeout.as_secs(),
                        "the command may still be running in the target".to_string(),
                    ),
                    Reaching::Into { to, timeout, .. } => (
                        timeout.as_secs(),
                        format!("part of the file may have been written to `{to}` in the target"),
                    ),
                    Reaching::OutOf { dst, timeout, .. } => (
                        timeout.as_secs(),
                        format!("`{dst}` in the workspace was not changed"),
                    ),
                    Reaching::Digest { path, timeout } => (
                        timeout.as_secs(),
                        format!("the digest of `{path}` in the target was not obtained"),
                    ),
                    Reaching::Outside { timeout } => (
                        timeout.as_secs(),
                        "the look from outside gave no answer".to_string(),
                    ),
                };
                ApiError::new(
                    ErrorCode::SysembleTimeout,
                    format!("not finished within {seconds} s; {after}"),
                )
                .with_next("give it longer: --timeout <seconds>")
            }
            Outcome::SourceMissing(said) => {
                let src = match reaching {
                    Reaching::Into { src, .. } => src,
                    _ => "",
                };
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("in the workspace, the source `{src}` (under /work) is not there: {said}"),
                )
            }
            Outcome::DestinationMissing(said) => {
                let dst = match reaching {
                    Reaching::OutOf { dst, .. } => dst,
                    _ => "",
                };
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!(
                        "in the workspace, the directory to write `{dst}` into (under /work) is not there: {said}"
                    ),
                )
            }
            Outcome::ReadRefused(said) => {
                let from = match reaching {
                    Reaching::OutOf { from, .. } => from,
                    Reaching::Digest { path, .. } => path,
                    _ => "",
                };
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("in the target, `{from}` could not be read: {said}"),
                )
            }
            Outcome::WriteRefused(said) => {
                let to = match reaching {
                    Reaching::Into { to, .. } => to,
                    _ => "",
                };
                ApiError::new(
                    ErrorCode::SysembleNotFound,
                    format!("in the target, `{to}` could not be written: {said}"),
                )
            }
            Outcome::Tool(said) => ApiError::internal(format!(
                "the target tool did not give a usable answer: {said}"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::target::fake::FakeTarget;
    use crate::target::launch::in_workspace;
    use crate::target::store::TargetStore;

    const SSH: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\naccess:\n  ssh:\n    user: dev\n    password: only-for-this-test\n";
    const KEY: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\naccess:\n  ssh:\n    user: dev\n    key: keys/id\n";
    const SERIAL: &str = "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\naccess:\n  serial:\n    user: root\n    password: \"\"\n";
    const NO_ACCESS: &str =
        "apiVersion: sysemble.dev/target/v1\nimage: out/disk.img\narch: x86_64\n";

    const MINUTE: Duration = Duration::from_secs(60);
    const EXEC: Reaching<'static> = Reaching::Exec { timeout: MINUTE };
    const INTO: Reaching<'static> = Reaching::Into {
        src: "tools/a.sh",
        to: "/tmp/a.sh",
        timeout: MINUTE,
    };
    const OUT_OF: Reaching<'static> = Reaching::OutOf {
        from: "/var/log/x",
        dst: "out/x",
        timeout: MINUTE,
    };

    struct Bench {
        root: PathBuf,
        driver: FakeTarget,
    }

    impl Bench {
        fn new(tag: &str, definition: &str) -> Bench {
            let root = std::env::temp_dir().join(format!(
                "sysemble-target-reach-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            let bench = Bench {
                root,
                driver: FakeTarget::new(),
            };
            bench
                .target()
                .up_new(definition.as_bytes(), 4096, &in_workspace)
                .expect("up");
            bench.driver.set_login("dev", "only-for-this-test");
            bench
        }

        fn target(&self) -> Target<'_> {
            Target {
                name: "dev",
                store: TargetStore::new(&self.root.join("targets"), "dev"),
                driver: &self.driver,
            }
        }

        fn reach(&self) -> Reach {
            self.target().reach_prepare().expect("prepare")
        }

        fn exec(&self, command: &str) -> Result<ExecReport, Outcome> {
            let target = self.target();
            let reach = target.reach_prepare()?;
            target
                .reach_exec(&reach, command, MINUTE)
                .map_err(|outcome| target.reach_settle(&reach, outcome))
        }

        fn reached(&self, call: &str) -> bool {
            self.driver.calls().iter().any(|made| made == call)
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn driver_says(kind: DriverErrorKind, message: &str) -> DriverError {
        DriverError::new(kind, message)
    }

    #[test]
    fn one_argument_goes_as_it_is_and_several_are_each_quoted() {
        assert_eq!(
            command_line(&["ls -l | wc -l > /tmp/n".to_string()]).unwrap(),
            "ls -l | wc -l > /tmp/n"
        );
        let argv: Vec<String> = ["echo", "a b", "it's", "$HOME", "`id`", "", "-n"]
            .iter()
            .map(|argument| (*argument).to_string())
            .collect();
        assert_eq!(
            command_line(&argv).unwrap(),
            "'echo' 'a b' 'it'\\''s' '$HOME' '`id`' '' '-n'"
        );
    }

    #[test]
    fn a_command_that_is_empty_too_long_or_holds_a_nul_is_refused() {
        for argv in [
            vec![],
            vec![String::new()],
            vec!["a\0b".to_string()],
            vec!["x".repeat(COMMAND_MAX + 1)],
            // Within the limit before quoting, beyond it after.
            vec!["x".repeat(COMMAND_MAX - 1), "y".to_string()],
        ] {
            assert!(
                matches!(command_line(&argv), Err(Outcome::Invalid(_))),
                "accepted {} argument(s)",
                argv.len()
            );
        }
        assert_eq!(
            command_line(&["x".repeat(COMMAND_MAX)]).unwrap().len(),
            COMMAND_MAX
        );
    }

    #[test]
    fn paths_on_both_sides_are_checked_before_anything_is_asked() {
        assert!(target_path("to", "/tmp/a b'c").is_ok());
        for path in ["", "relative", "/a\nb", "/a\0b"] {
            assert!(target_path("to", path).is_err(), "{path:?}");
        }
        assert!(target_path("to", &format!("/{}", "x".repeat(TARGET_PATH_MAX))).is_err());
        assert_eq!(work_path("src", "tools/a.sh").unwrap(), "/work/tools/a.sh");
        for path in ["", "a\nb", "a\rb"] {
            assert!(work_path("src", path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn a_command_runs_with_the_login_from_the_stored_definition() {
        let bench = Bench::new("exec", SSH);
        bench
            .driver
            .set_command("id -un", b"dev\n", b"", 0, Duration::ZERO);
        let report = bench.exec("id -un").expect("exec");
        assert_eq!(
            (report.exit_code, report.stdout.as_slice()),
            (0, &b"dev\n"[..])
        );

        // A command that fails is a report, not a failure.
        bench
            .driver
            .set_command("false", b"", b"no\n", 3, Duration::ZERO);
        let report = bench.exec("false").expect("exec");
        assert_eq!(
            (report.exit_code, report.stderr.as_slice()),
            (3, &b"no\n"[..])
        );

        // A key is handed over as its path inside the workspace.
        let bench = Bench::new("exec-key", KEY);
        bench.driver.set_login("dev", "/work/keys/id");
        bench.exec("true").expect("exec with a key");
    }

    #[test]
    fn no_target_is_not_found_and_says_how_to_start_one() {
        let bench = Bench::new("none", SSH);
        bench.target().down(false).expect("down");
        let outcome = bench.exec("true").unwrap_err();
        assert_eq!(outcome, Outcome::NoTarget);
        for reaching in [EXEC, INTO, OUT_OF] {
            let error = bench.target().reach_error(outcome.clone(), reaching);
            assert_eq!(error.code, ErrorCode::SysembleNotFound);
            assert!(error.next.as_deref().unwrap_or("").contains("target up"));
        }
        assert!(!bench.reached("exec"));
    }

    #[test]
    fn no_access_and_serial_access_are_refused_before_the_driver_is_asked() {
        for (tag, definition, why, word) in [
            ("no-access", NO_ACCESS, NoAccess::Missing, "access"),
            ("serial", SERIAL, NoAccess::Serial, "serial"),
        ] {
            let bench = Bench::new(tag, definition);
            let outcome = bench.exec("true").unwrap_err();
            assert_eq!(outcome, Outcome::NoAccess(why));
            let error = bench.target().reach_error(outcome, EXEC);
            assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
            assert!(error.message.contains(word), "{}", error.message);
            assert!(error.next.is_some());
            assert!(!bench.reached("exec"));
        }
    }

    #[test]
    fn a_stopped_target_is_target_exited_with_its_last_serial_lines() {
        let bench = Bench::new("stopped", SSH);
        bench.driver.print_serial(b"last words\r\n");
        bench.driver.exit_by_itself(7);
        let outcome = bench.exec("true").unwrap_err();
        let error = bench.target().reach_error(outcome, EXEC);
        assert_eq!(error.code, ErrorCode::SysembleTargetExited);
        assert!(error.message.contains("exit code 7"), "{}", error.message);
        assert!(error.message.contains("last words"), "{}", error.message);
        assert!(!bench.reached("exec"));
    }

    #[test]
    fn a_target_that_stops_on_the_way_is_target_exited_too() {
        let bench = Bench::new("stops", SSH);
        let target = bench.target();
        let reach = bench.reach();
        bench.driver.print_serial(b"going down\r\n");
        bench.driver.exit_by_itself(0);
        let outcome = target.reach_exec(&reach, "true", MINUTE).unwrap_err();
        assert!(matches!(&outcome, Outcome::TargetExited { message, .. } if message.is_empty()));
        let settled = target.reach_settle(&reach, outcome);
        let error = target.reach_error(settled, EXEC);
        assert_eq!(error.code, ErrorCode::SysembleTargetExited);
        assert!(error.message.contains("going down"), "{}", error.message);

        // Taken down on the way: still "it stopped", and the way on is a new
        // one, not "start it again on the same disk".
        let bench = Bench::new("removed", SSH);
        let target = bench.target();
        let reach = bench.reach();
        target.down(false).expect("down");
        let outcome = target
            .reach_put(&reach, "/work/a", "/tmp/a", MINUTE)
            .unwrap_err();
        let settled = target.reach_settle(&reach, outcome);
        assert!(matches!(
            settled,
            Outcome::TargetExited {
                now: Now::Removed,
                ..
            }
        ));
        let error = target.reach_error(settled, INTO);
        assert_eq!(error.code, ErrorCode::SysembleTargetExited);
        assert!(error.next.as_deref().unwrap_or("").contains("--file"));
    }

    fn lost() -> DriverError {
        driver_says(DriverErrorKind::Unreachable, "connection lost")
    }

    fn absent() -> DriverError {
        driver_says(DriverErrorKind::NotFound, "nothing of that name")
    }

    /// Nothing holds the target still between the two parts of a call. What
    /// the tool says about a failure is then not enough: whether the target
    /// is still the one the call began with is looked up before answering.
    #[test]
    fn a_target_started_again_or_replaced_on_the_way_is_not_called_stopped() {
        // Stopped and started again: to the tool, a connection that failed
        // to a target that is running.
        let bench = Bench::new("again", SSH);
        let target = bench.target();
        let reach = bench.reach();
        target.down(true).expect("down, kept");
        target.up_again().expect("up again");
        bench.driver.fail_next_exec(lost());
        let outcome = target.reach_exec(&reach, "true", MINUTE).unwrap_err();
        assert!(matches!(outcome, Outcome::Unreachable(_)));
        let settled = target.reach_settle(&reach, outcome);
        let Outcome::TargetExited { message, now } = &settled else {
            panic!("{settled:?}");
        };
        assert_eq!(*now, Now::Running);
        assert!(message.contains("started again"), "{message}");
        let error = target.reach_error(settled, EXEC);
        assert_eq!(error.code, ErrorCode::SysembleTargetExited);
        assert!(!error.message.contains("not running"), "{}", error.message);
        let next = error.next.unwrap_or_default();
        assert!(
            next.contains("target status dev") && !next.contains("target up"),
            "{next}"
        );

        // Taken down and another one started: to the tool, no such target —
        // the word it also has for a file that is not there.
        let bench = Bench::new("replaced", SSH);
        let target = bench.target();
        let reach = bench.reach();
        target.down(false).expect("down");
        target
            .up_new(SSH.as_bytes(), 4096, &in_workspace)
            .expect("another one");
        for (failed, reaching) in [
            (
                {
                    bench.driver.fail_next_exec(absent());
                    target.reach_exec(&reach, "true", MINUTE).unwrap_err()
                },
                EXEC,
            ),
            (
                {
                    bench.driver.fail_next_put(absent());
                    target
                        .reach_put(&reach, "/work/tools/a.sh", "/tmp/a.sh", MINUTE)
                        .unwrap_err()
                },
                INTO,
            ),
            (
                {
                    bench.driver.fail_next_get(absent());
                    target
                        .reach_get(&reach, "/var/log/x", "/work/out/x", MINUTE)
                        .unwrap_err()
                },
                OUT_OF,
            ),
        ] {
            let settled = target.reach_settle(&reach, failed);
            let Outcome::TargetExited { message, now } = &settled else {
                panic!("{settled:?}");
            };
            assert_eq!(*now, Now::Running);
            assert!(message.contains("replaced"), "{message}");
            let error = target.reach_error(settled, reaching);
            assert_eq!(error.code, ErrorCode::SysembleTargetExited);
        }
    }

    #[test]
    fn a_target_taken_down_on_the_way_is_not_called_a_missing_file() {
        let bench = Bench::new("taken-down", SSH);
        let target = bench.target();
        let reach = bench.reach();
        target.down(false).expect("down");
        for failed in [
            {
                bench.driver.fail_next_exec(absent());
                target.reach_exec(&reach, "true", MINUTE).unwrap_err()
            },
            {
                bench.driver.fail_next_put(absent());
                target
                    .reach_put(&reach, "/work/tools/a.sh", "/tmp/a.sh", MINUTE)
                    .unwrap_err()
            },
            {
                bench.driver.fail_next_get(absent());
                target
                    .reach_get(&reach, "/var/log/x", "/work/out/x", MINUTE)
                    .unwrap_err()
            },
            {
                bench.driver.fail_next_exec(lost());
                target.reach_exec(&reach, "true", MINUTE).unwrap_err()
            },
        ] {
            let settled = target.reach_settle(&reach, failed);
            assert!(
                matches!(
                    settled,
                    Outcome::TargetExited {
                        now: Now::Removed,
                        ..
                    }
                ),
                "{settled:?}"
            );
        }
    }

    #[test]
    fn with_the_same_target_still_there_the_tools_word_stands() {
        // Running, in the same boot: a missing file is a missing file and a
        // failed connection is a failed connection.
        let bench = Bench::new("same", SSH);
        let target = bench.target();
        let reach = bench.reach();
        bench.driver.fail_next_exec(lost());
        let outcome = target.reach_exec(&reach, "true", MINUTE).unwrap_err();
        assert!(matches!(
            target.reach_settle(&reach, outcome),
            Outcome::Unreachable(_)
        ));
        let outcome = target
            .reach_put(&reach, "/work/tools/a.sh", "/tmp/a.sh", MINUTE)
            .unwrap_err();
        assert!(matches!(
            target.reach_settle(&reach, outcome),
            Outcome::SourceMissing(_)
        ));
        // What cannot be true of a target that is there and running is the
        // tool's failure, not an answer about the target.
        for said in [
            absent(),
            driver_says(DriverErrorKind::NotRunning, "stopped"),
        ] {
            bench.driver.fail_next_exec(said);
            let outcome = target.reach_exec(&reach, "true", MINUTE).unwrap_err();
            let settled = target.reach_settle(&reach, outcome);
            assert!(matches!(settled, Outcome::Tool(_)), "{settled:?}");
        }

        // Stopped, the same one: a failed connection was the target going
        // away. A file that is not there is not there all the same — the
        // tool looks at the workspace's side before it looks at the target
        // (the two halves joined hold it to that order).
        let failures = |bench: &Bench| {
            bench.driver.fail_next_exec(lost());
            let failed_connection = target.reach_exec(&reach, "true", MINUTE).unwrap_err();
            bench.driver.fail_next_put(absent());
            let missing_file = target
                .reach_put(&reach, "/work/tools/a.sh", "/tmp/a.sh", MINUTE)
                .unwrap_err();
            bench.driver.fail_next_get(absent());
            let missing_directory = target
                .reach_get(&reach, "/var/log/x", "/work/out/x", MINUTE)
                .unwrap_err();
            (failed_connection, missing_file, missing_directory)
        };
        let (failed_connection, missing_file, missing_directory) = failures(&bench);
        bench.driver.exit_by_itself(1);
        assert!(matches!(
            target.reach_settle(&reach, failed_connection),
            Outcome::TargetExited {
                now: Now::Stopped,
                ..
            }
        ));
        assert!(matches!(
            target.reach_settle(&reach, missing_file),
            Outcome::SourceMissing(_)
        ));
        assert!(matches!(
            target.reach_settle(&reach, missing_directory),
            Outcome::DestinationMissing(_)
        ));

        // Started again, the same one: likewise.
        let (failed_connection, missing_file, missing_directory) = failures(&bench);
        target.up_again().expect("up again");
        assert!(matches!(
            target.reach_settle(&reach, failed_connection),
            Outcome::TargetExited {
                now: Now::Running,
                ..
            }
        ));
        assert!(matches!(
            target.reach_settle(&reach, missing_file),
            Outcome::SourceMissing(_)
        ));
        assert!(matches!(
            target.reach_settle(&reach, missing_directory),
            Outcome::DestinationMissing(_)
        ));
    }

    #[test]
    fn a_login_that_fails_is_unreachable_with_what_was_said_and_where_to_look() {
        let bench = Bench::new("login", SSH);
        bench.driver.set_login("dev", "another-password");
        let outcome = bench.exec("true").unwrap_err();
        assert!(matches!(outcome, Outcome::Unreachable(_)));
        let error = bench.target().reach_error(outcome, EXEC);
        assert_eq!(error.code, ErrorCode::SysembleGuestUnreachable);
        assert!(error.message.contains("login failed"), "{}", error.message);
        let next = error.next.unwrap_or_default();
        assert!(next.contains("target status dev") && next.contains("target serial dev --tail 50"));
        for text in [&error.message, &next] {
            assert!(!text.contains("only-for-this-test"));
            assert!(!text.contains("another-password"));
        }
    }

    #[test]
    fn a_time_limit_says_what_may_have_been_left_behind() {
        let bench = Bench::new("timeout", SSH);
        let target = bench.target();
        let reach = bench.reach();
        bench
            .driver
            .set_command("slow", b"", b"", 0, Duration::from_secs(5));
        let outcome = target
            .reach_exec(&reach, "slow", Duration::from_millis(50))
            .unwrap_err();
        assert_eq!(outcome, Outcome::Timeout);
        let error = target.reach_error(outcome, EXEC);
        assert_eq!(error.code, ErrorCode::SysembleTimeout);
        assert!(
            error.message.contains("may still be running"),
            "{}",
            error.message
        );

        let into = target.reach_error(Outcome::Timeout, INTO);
        assert_eq!(into.code, ErrorCode::SysembleTimeout);
        assert!(into.message.contains("/tmp/a.sh"), "{}", into.message);
        let out_of = target.reach_error(Outcome::Timeout, OUT_OF);
        assert!(out_of.message.contains("out/x"), "{}", out_of.message);
    }

    #[test]
    fn a_file_goes_in_and_comes_out_through_the_workspace() {
        let bench = Bench::new("copy", SSH);
        let target = bench.target();
        let reach = bench.reach();
        bench
            .driver
            .set_work_file("/work/tools/a.sh", b"#!/bin/sh\n");
        let moved = target
            .reach_put(&reach, "/work/tools/a.sh", "/tmp/a.sh", MINUTE)
            .expect("put");
        assert_eq!(moved.bytes, 10);
        let digest = target
            .reach_sha256(&reach, "/tmp/a.sh", MINUTE)
            .expect("sha256");
        assert_eq!(digest, moved);
        let back = target
            .reach_get(&reach, "/tmp/a.sh", "/work/tools/back.sh", MINUTE)
            .expect("get");
        assert_eq!(back, moved);
        assert_eq!(
            bench.driver.work_file("/work/tools/back.sh").as_deref(),
            Some(&b"#!/bin/sh\n"[..])
        );
    }

    #[test]
    fn each_way_a_copy_fails_has_its_own_name_and_says_which_side() {
        let bench = Bench::new("copy-fails", SSH);
        let target = bench.target();
        let reach = bench.reach();
        bench.driver.set_file("/var/log/x", b"log\n");

        // The source is not in the workspace.
        let outcome = target
            .reach_put(&reach, "/work/tools/a.sh", "/tmp/a.sh", MINUTE)
            .unwrap_err();
        assert!(matches!(outcome, Outcome::SourceMissing(_)));
        let error = target.reach_error(outcome, INTO);
        assert_eq!(error.code, ErrorCode::SysembleNotFound);
        assert!(error.message.contains("in the workspace") && error.message.contains("tools/a.sh"));
        assert!(
            error.next.is_none(),
            "only a missing target points at `target up`"
        );

        // The directory to write into is not in the workspace.
        let outcome = target
            .reach_get(&reach, "/var/log/x", "/work/out/x", MINUTE)
            .unwrap_err();
        assert!(matches!(outcome, Outcome::DestinationMissing(_)));
        let error = target.reach_error(outcome, OUT_OF);
        assert_eq!(error.code, ErrorCode::SysembleNotFound);
        assert!(error.message.contains("in the workspace") && error.message.contains("out/x"));

        // The target cannot read the file.
        let outcome = target
            .reach_get(&reach, "/var/log/none", "/work/x", MINUTE)
            .unwrap_err();
        assert!(matches!(outcome, Outcome::ReadRefused(_)));
        let error = target.reach_error(outcome, OUT_OF);
        assert_eq!(error.code, ErrorCode::SysembleNotFound);
        assert!(error.message.contains("in the target") && error.message.contains("/var/log/x"));

        // The target cannot write the file.
        bench.driver.set_work_file("/work/tools/a.sh", b"x");
        bench.driver.fail_next_put(driver_says(
            DriverErrorKind::Refused,
            "sh: 1: cannot create /tmp/a.sh: Directory nonexistent",
        ));
        let outcome = target
            .reach_put(&reach, "/work/tools/a.sh", "/tmp/a.sh", MINUTE)
            .unwrap_err();
        assert!(matches!(outcome, Outcome::WriteRefused(_)));
        let error = target.reach_error(outcome, INTO);
        assert_eq!(error.code, ErrorCode::SysembleNotFound);
        assert!(error.message.contains("in the target") && error.message.contains("/tmp/a.sh"));
        assert!(
            error.message.contains("Directory nonexistent"),
            "{}",
            error.message
        );

        // What the tool finds wrong with the request itself: a source that is
        // not a regular file or is too large, a file coming out too large.
        bench.driver.fail_next_put(driver_says(
            DriverErrorKind::Invalid,
            "the source is not a regular file",
        ));
        let outcome = target
            .reach_put(&reach, "/work/tools/a.sh", "/tmp/a.sh", MINUTE)
            .unwrap_err();
        assert_eq!(
            target.reach_error(outcome, INTO).code,
            ErrorCode::SysembleInvalidArgument
        );
        bench.driver.fail_next_get(driver_says(
            DriverErrorKind::Invalid,
            "the received file exceeds the 67108864-byte limit",
        ));
        let outcome = target
            .reach_get(&reach, "/var/log/x", "/work/x", MINUTE)
            .unwrap_err();
        let error = target.reach_error(outcome, OUT_OF);
        assert_eq!(error.code, ErrorCode::SysembleInvalidArgument);
        assert!(error.message.contains("67108864"), "{}", error.message);
    }

    #[test]
    fn an_answer_the_host_does_not_accept_is_internal() {
        let bench = Bench::new("tool", SSH);
        let target = bench.target();
        let reach = bench.reach();
        for kind in [
            DriverErrorKind::Malformed,
            DriverErrorKind::Internal,
            // Not an answer `exec` can give.
            DriverErrorKind::Refused,
        ] {
            bench
                .driver
                .fail_next_exec(driver_says(kind, "not as agreed"));
            let outcome = target.reach_exec(&reach, "true", MINUTE).unwrap_err();
            assert!(matches!(outcome, Outcome::Tool(_)), "{kind:?}");
            assert_eq!(
                target.reach_error(outcome, EXEC).code,
                ErrorCode::SysembleInternal
            );
        }
    }

    #[test]
    fn a_login_does_not_show_its_secret_when_printed() {
        for secret in [
            LoginSecret::Password("only-for-this-test".to_string()),
            LoginSecret::Key("/work/keys/id".to_string()),
        ] {
            let login = Login {
                user: "dev".to_string(),
                secret,
            };
            let printed = format!("{login:?}");
            assert!(printed.contains("dev"));
            assert!(!printed.contains("only-for-this-test") && !printed.contains("keys/id"));
        }
    }
}
