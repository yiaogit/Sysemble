//! `check.run`: a self-test in the workspace (M2 contract L9, design 0013).
//!
//! The executor (`crate::check`) knows nothing of workspaces. This file is
//! the other half: what is refused before anything starts, the bench that
//! stands for "the target of this workspace", and the job the run lives in.

use std::sync::Arc;
use std::time::Duration;

use sysemble_api::{
    About, ApiError, CheckDefinition, CheckRunParams, CheckRunStarted, ErrorCode, InputSink,
    Protection, Reason, TargetCopyResult, TargetExecResult, TargetStatusResult, TargetUiResult,
    TargetWaitResult, COPY_MAX_BYTES,
};

use super::Supervisor;
use crate::check::{exit_code_of, Bench, Executor, Refusal, Stopped, WallClock};
use crate::jobs::{HostJobContext, Judged};
use crate::target::driver::{ProbedKind, PROBE_FILES_MAX};
use crate::target::launch::in_workspace;
use crate::target::reach::{self, Reaching};
use crate::target::service::parse_definition;
use crate::target::store::{MadeBy, TargetStore};
use crate::target::wait::{timed_out_without_scene, wait_loop, Condition, WaitEnd, WaitState};

/// What the job of a `check.run` is called.
const KIND: &str = "check.run";

/// Removes the workspace from the set of those with a self-test in progress
/// when the job is over, however it ends.
struct Running {
    supervisor: Arc<Supervisor>,
    name: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.supervisor
            .checks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.name);
    }
}

/// A check definition from its YAML text.
///
/// The text is read as plain data first and the definition is built from
/// that. Read directly, a step would have to be written as a YAML tag
/// (`- !boot {}`); what the contract shows, and what people write, is a map
/// with one key (`- boot: {}`).
/// The paths to ask the workspace about, in groups one `probe` can take:
/// no more than it accepts at once, and few enough bytes that its answer —
/// one line that names every path again — stays well inside what the tool
/// may print.
fn asked_together(files: &[String]) -> Vec<&[String]> {
    const BYTES_MAX: usize = 16 * 1024;
    let mut groups = Vec::new();
    let (mut start, mut bytes) = (0, 0);
    for (index, file) in files.iter().enumerate() {
        let full = index - start == PROBE_FILES_MAX || bytes + file.len() > BYTES_MAX;
        if full && index > start {
            groups.push(&files[start..index]);
            (start, bytes) = (index, 0);
        }
        bytes += file.len();
    }
    if start < files.len() {
        groups.push(&files[start..]);
    }
    groups
}

fn parse_check(text: &[u8]) -> Result<CheckDefinition, ApiError> {
    let unparsable = |error: &dyn std::fmt::Display| {
        ApiError::invalid(format!("the check definition does not parse: {error}"))
    };
    let data: serde_json::Value =
        serde_yaml::from_slice(text).map_err(|error| unparsable(&error))?;
    serde_json::from_value(data).map_err(|error| unparsable(&error))
}

impl Supervisor {
    /// `check.run`. Everything that keeps a run from starting is answered
    /// here, with no job and nothing in the workspace touched (design 0013
    /// §1.2, §3.1); from the moment there is a job there will be a result.
    pub fn check_run(
        self: &Arc<Self>,
        params: &CheckRunParams,
        session: &str,
    ) -> Result<CheckRunStarted, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let (record, _access) = self.ready_access(&name)?;

        // The two definitions.
        let check_text = self.read_definition(&record.repo.host, &params.file)?;
        let definition = parse_check(&check_text)?;
        if !sysemble_api::is_work_relative_path(&definition.target) {
            return Err(ApiError::invalid(format!(
                "target: `{}` must be a path under /work (not absolute, no `..`)",
                definition.target
            )));
        }
        let target_text = self.read_definition(&record.repo.host, &definition.target)?;
        let target = parse_definition(&target_text)?;
        if let Some(problem) = target.memory_problem(record.memory_mb) {
            return Err(ApiError::invalid(problem));
        }
        let problems = definition.problems(&target);
        if !problems.is_empty() {
            return Err(ApiError::invalid(format!(
                "the check definition `{}` cannot be run: {}",
                params.file,
                problems.join("; ")
            )));
        }
        let repeat = params.repeat.unwrap_or_else(|| definition.repeat());

        // The files the two definitions refer to, as the workspace sees them.
        let sources: Vec<&str> = definition.referenced_files();
        let mut files: Vec<String> = target
            .referenced_files()
            .into_iter()
            .chain(sources.iter().copied())
            .map(str::to_string)
            .collect();
        files.sort();
        files.dedup();
        let probed = {
            let mut probed = Vec::with_capacity(files.len());
            for some in asked_together(&files) {
                probed.extend(self.with_target(Some(&name), session, KIND, |target, _| {
                    target
                        .driver
                        .probe(some)
                        .map_err(crate::target::service::common)
                })?);
            }
            probed
        };
        for file in &probed {
            let is_source = sources.contains(&file.path.as_str());
            match file.kind {
                ProbedKind::File if !file.readable => {
                    return Err(ApiError::new(
                        ErrorCode::SysembleNotFound,
                        format!("`{}` (under /work) cannot be read", file.path),
                    ))
                }
                ProbedKind::File if is_source && file.bytes > COPY_MAX_BYTES => {
                    return Err(ApiError::invalid(format!(
                        "`{}` is {} bytes; a copy moves at most {COPY_MAX_BYTES}",
                        file.path, file.bytes
                    )))
                }
                ProbedKind::File => {}
                ProbedKind::Missing => {
                    return Err(ApiError::new(
                        ErrorCode::SysembleNotFound,
                        format!("`{}` (under /work) is not there", file.path),
                    ))
                }
                ProbedKind::Dir | ProbedKind::Other if is_source => {
                    return Err(ApiError::invalid(format!(
                        "`{}` is not a regular file under /work, and only one can be copied",
                        file.path
                    )))
                }
                ProbedKind::Dir | ProbedKind::Other => {
                    return Err(ApiError::new(
                        ErrorCode::SysembleNotFound,
                        format!("`{}` is not a regular file under /work", file.path),
                    ))
                }
            }
        }

        // A target an agent made, or has put work into, is not replaced.
        let made_by = self.with_target(Some(&name), session, KIND, |target, _| target.made_by())?;
        if made_by == Some(MadeBy::Agent) {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!(
                    "workspace `{name}` has a target that a self-test did not leave there; a check starts from a new one and will not remove this one"
                ),
            )
            .with_next(format!("remove it first: sysemble target down {name}")));
        }

        // One self-test at a time in a workspace. The set is held from the
        // look to the entry, so two calls cannot both find it free; the job,
        // which leaves the set when it ends, waits for the entry to be made.
        let mut checks = self
            .checks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(job) = checks.get(&name) {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!("workspace `{name}` already has a self-test running: job {job}"),
            )
            .with_next(format!(
                "wait for it, or cancel it: sysemble job wait {job}"
            )));
        }
        let supervisor = Arc::clone(self);
        let (env, owner) = (name.clone(), session.to_string());
        let job = self
            .jobs
            .spawn_host_judged(KIND, Some(name.clone()), session, move |job| {
                let _running = Running {
                    supervisor: Arc::clone(&supervisor),
                    name: env.clone(),
                };
                // Entered only once the caller has put this job in the set.
                drop(
                    supervisor
                        .checks
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()),
                );
                Ok(supervisor.run_check(&env, &owner, &definition, &target_text, repeat, &job))
            })?;
        checks.insert(name, job.clone());
        Ok(CheckRunStarted { job })
    }

    /// The job behind `check.run`.
    fn run_check(
        &self,
        name: &str,
        session: &str,
        definition: &CheckDefinition,
        target_text: &[u8],
        repeat: u32,
        job: &HostJobContext,
    ) -> Judged {
        let bench = WorkspaceBench {
            supervisor: self,
            name,
            session,
            target_text,
        };
        let clock = WallClock::new();
        let executor = Executor {
            bench: &bench,
            clock: &clock,
            cancelled: &|| job.cancelled(),
            progress: &|line| {
                let _ = job.progress(line);
            },
        };
        let result = executor.run_all(definition, repeat, Protection::SelfTest);
        // Stopped because it was asked to: a step was cut short, or an
        // execution never began. A cancel that came after the last step is
        // not that — the run is told as it ended.
        let stopped_on_request = job.cancelled()
            && result.runs.iter().any(|run| {
                run.steps.is_empty()
                    || run
                        .steps
                        .iter()
                        .any(|step| step.reason == Some(Reason::Cancelled))
            });
        Judged {
            exit_code: exit_code_of(result.verdict),
            result: serde_json::to_value(&result).unwrap_or(serde_json::Value::Null),
            stopped_on_request,
        }
    }
}

/// The target of one workspace, as a bench (design 0013 §3.2). Every method
/// is the function behind the `target.*` method of that name: nothing is
/// checked less here than when an agent calls it.
struct WorkspaceBench<'a> {
    supervisor: &'a Supervisor,
    name: &'a str,
    session: &'a str,
    /// The definition every execution creates its target from.
    target_text: &'a [u8],
}

impl WorkspaceBench<'_> {
    fn told<T>((error, about): (ApiError, About)) -> Result<T, Refusal> {
        Err(Refusal { error, about })
    }

    fn invalid(outcome: reach::Outcome) -> Refusal {
        Refusal::from(match outcome {
            reach::Outcome::Invalid(message) => ApiError::invalid(message),
            other => ApiError::internal(format!("{other:?}")),
        })
    }
}

impl Bench for WorkspaceBench<'_> {
    fn status(&self) -> Result<Option<TargetStatusResult>, ApiError> {
        let status =
            self.supervisor
                .with_target(Some(self.name), self.session, KIND, |target, _| {
                    target.status()
                });
        match status {
            Ok(status) => Ok(Some(status)),
            // "No target" is an answer here, not a failure.
            Err(error) if error.code == ErrorCode::SysembleNotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn remove(&self) -> Result<(), ApiError> {
        self.supervisor
            .with_target(Some(self.name), self.session, KIND, |target, _| {
                target.down(false)
            })
            .map(|_| ())
    }

    fn start_new(&self) -> Result<(), ApiError> {
        self.supervisor
            .with_target(Some(self.name), self.session, KIND, |target, record| {
                target.up_new_for(
                    self.target_text,
                    record.memory_mb,
                    &in_workspace,
                    MadeBy::Check,
                )
            })
            .map(|_| ())
    }

    fn start_again(&self) -> Result<(), ApiError> {
        self.supervisor
            .with_target(Some(self.name), self.session, KIND, |target, _| {
                target.up_again_for(None)
            })
            .map(|_| ())
    }

    fn cut_power(&self) -> Result<(), ApiError> {
        self.supervisor
            .with_target(Some(self.name), self.session, KIND, |target, _| {
                target.down(true)
            })
            .map(|_| ())
    }

    fn wait(
        &self,
        condition: &Condition,
        limit: Option<Duration>,
        wanted: &dyn Fn() -> bool,
    ) -> Result<TargetWaitResult, Stopped> {
        let supervisor = self.supervisor;
        let (env, session) = (Some(self.name), self.session);
        let recognizer = supervisor.recognizer();
        let unless_told = supervisor
            .with_target(env, session, KIND, |target, _| target.wait_begin(condition))
            .map_err(Stopped::Failed)?;
        let limit = limit.unwrap_or(unless_told);
        let state = std::cell::RefCell::new(WaitState::default());
        let started = std::time::Instant::now();
        wait_loop(
            condition.interval(),
            limit,
            &mut || {
                supervisor.with_target(env, session, KIND, |target, _| {
                    target.wait_round(
                        condition,
                        recognizer.as_ref(),
                        &supervisor.reading_of(target.name),
                        &mut state.borrow_mut(),
                    )
                })
            },
            &mut |waited| {
                supervisor
                    .with_target(env, session, KIND, |target, _| {
                        Ok(target.wait_timed_out(
                            condition,
                            waited,
                            recognizer.as_ref(),
                            &supervisor.reading_of(target.name),
                            &mut state.borrow_mut(),
                        ))
                    })
                    .unwrap_or_else(|error| timed_out_without_scene(condition, waited, &error))
            },
            wanted,
            &|| started.elapsed(),
            &std::thread::sleep,
        )
        .map_err(|end| match end {
            WaitEnd::Failed(error) => Stopped::Failed(error),
            WaitEnd::CallerGone => Stopped::NotWanted,
        })
    }

    fn serial_has(&self, text: &str) -> Result<Option<String>, ApiError> {
        let condition = Condition::Serial(text.to_string());
        let recognizer = self.supervisor.recognizer();
        let looked =
            self.supervisor
                .with_target(Some(self.name), self.session, KIND, |target, _| {
                    target.wait_round(
                        &condition,
                        recognizer.as_ref(),
                        &self.supervisor.reading_of(target.name),
                        &mut WaitState::default(),
                    )
                });
        match looked {
            Ok(Some(hit)) => Ok(Some(hit.line.unwrap_or_else(|| text.to_string()))),
            Ok(None) => Ok(None),
            // A stopped target whose log does not have the text: it is not
            // there, and that is the whole answer.
            Err(error) if error.code == ErrorCode::SysembleTargetExited => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn screen(&self) -> Result<TargetUiResult, ApiError> {
        let recognizer = self.supervisor.recognizer();
        self.supervisor
            .with_target(Some(self.name), self.session, KIND, |target, _| {
                target.ui(
                    recognizer.as_ref(),
                    &self.supervisor.reading_of(target.name),
                )
            })
    }

    fn input(
        &self,
        text: Option<&str>,
        keys: &[String],
        to: InputSink,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(), Stopped> {
        let sent = self
            .supervisor
            .with_target(Some(self.name), self.session, KIND, |target, _| {
                target.input(text, keys, to, wanted)
            });
        match sent {
            Ok(_) => Ok(()),
            Err(_) if !wanted() => Err(Stopped::NotWanted),
            Err(error) => Err(Stopped::Failed(error)),
        }
    }

    fn exec(&self, command: &str, timeout: Duration) -> Result<TargetExecResult, Refusal> {
        let command =
            reach::command_line(&[command.to_string()]).map_err(WorkspaceBench::invalid)?;
        let report = self
            .supervisor
            .reach_target_told(
                Some(self.name),
                self.session,
                KIND,
                Reaching::Exec { timeout },
                |target, reach| target.reach_exec(reach, &command, timeout),
            )
            .or_else(WorkspaceBench::told)?;
        Ok(TargetExecResult {
            exit_code: report.exit_code,
            stdout: String::from_utf8_lossy(&report.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&report.stderr).into_owned(),
            stdout_dropped_bytes: report.stdout_dropped,
            stderr_dropped_bytes: report.stderr_dropped,
            duration_ms: report.duration_ms,
            channel: sysemble_api::AccessChannel::Ssh,
        })
    }

    fn put(&self, src: &str, to: &str, timeout: Duration) -> Result<TargetCopyResult, Refusal> {
        reach::target_path("to", to).map_err(WorkspaceBench::invalid)?;
        let work = reach::work_path("src", src).map_err(WorkspaceBench::invalid)?;
        let moved = self
            .supervisor
            .reach_target_told(
                Some(self.name),
                self.session,
                KIND,
                Reaching::Into { src, to, timeout },
                |target, reach| target.reach_put(reach, &work, to, timeout),
            )
            .or_else(WorkspaceBench::told)?;
        Ok(TargetCopyResult {
            bytes: moved.bytes,
            sha256: moved.sha256,
        })
    }

    fn get(&self, from: &str, dst: &str, timeout: Duration) -> Result<TargetCopyResult, Refusal> {
        reach::target_path("from", from).map_err(WorkspaceBench::invalid)?;
        let work = reach::work_path("dst", dst).map_err(WorkspaceBench::invalid)?;
        let moved = self
            .supervisor
            .reach_target_told(
                Some(self.name),
                self.session,
                KIND,
                Reaching::OutOf { from, dst, timeout },
                |target, reach| target.reach_get(reach, from, &work, timeout),
            )
            .or_else(WorkspaceBench::told)?;
        Ok(TargetCopyResult {
            bytes: moved.bytes,
            sha256: moved.sha256,
        })
    }

    fn sha256(&self, path: &str, timeout: Duration) -> Result<String, Refusal> {
        reach::target_path("path", path).map_err(WorkspaceBench::invalid)?;
        let moved = self
            .supervisor
            .reach_target_told(
                Some(self.name),
                self.session,
                KIND,
                Reaching::Digest { path, timeout },
                |target, reach| target.reach_sha256(reach, path, timeout),
            )
            .or_else(WorkspaceBench::told)?;
        Ok(moved.sha256)
    }

    fn serial_offset(&self) -> Option<u64> {
        // What has been fetched of this boot's log so far. Read from the
        // record on the host; no call into the workspace for it.
        TargetStore::new(&self.supervisor.targets_root(), self.name)
            .load()
            .ok()
            .flatten()
            .map(|record| record.serial.fetched)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_asked_about_in_groups_a_probe_can_answer() {
        let few: Vec<String> = (0..3).map(|n| format!("out/{n}.img")).collect();
        assert_eq!(asked_together(&few), vec![&few[..]]);
        assert!(asked_together(&[]).is_empty());

        // More than one call takes at a time.
        let many: Vec<String> = (0..150).map(|n| format!("f{n}")).collect();
        let groups = asked_together(&many);
        assert_eq!(
            groups.iter().map(|group| group.len()).collect::<Vec<_>>(),
            [64, 64, 22]
        );
        assert_eq!(groups.concat(), many);

        // Paths so long that sixty-four of them would not fit in an answer.
        let long: Vec<String> = (0..10)
            .map(|n| format!("{n}{}", "x".repeat(4000)))
            .collect();
        let groups = asked_together(&long);
        assert!(groups.len() > 1);
        assert!(groups
            .iter()
            .all(|group| group.iter().map(String::len).sum::<usize>() <= 16 * 1024));
        assert_eq!(groups.concat(), long);
    }
}
