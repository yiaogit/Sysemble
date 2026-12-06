//! `check.run`: a self-test in the workspace (M2 contract L9, design 0013).
//!
//! The executor (`crate::check`) knows nothing of workspaces. This file is
//! the other half: what is refused before anything starts, the bench that
//! stands for "the target of this workspace", and the job the run lives in.

use std::sync::Arc;

use sysemble_api::{
    About, ApiError, CheckDefinition, CheckRunParams, CheckRunStarted, ErrorCode, Protection,
    Reason, COPY_MAX_BYTES,
};

use super::Supervisor;
use crate::check::site::{Site, SiteBench};
use crate::check::{exit_code_of, Executor, WallClock};
use crate::jobs::{HostJobContext, Judged};
use crate::target::driver::{ProbedKind, PROBE_FILES_MAX};
use crate::target::reach::{self, Reach, Reaching};
use crate::target::recognize::Recognizer;
use crate::target::screen::LastReading;
use crate::target::service::{parse_definition, Target};
use crate::target::store::{MadeBy, TargetStore};

/// What the job of a `check.run` is called.
const KIND: &str = "check.run";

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

pub(super) fn parse_check(text: &[u8]) -> Result<CheckDefinition, ApiError> {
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
        // `check/v2` (several targets, networks, a matrix) is run by the
        // executor of work package M3-4; until then it is refused here.
        let Some(target_path) = definition.v1_target() else {
            return Err(ApiError::invalid(if definition.is_v2() {
                "check/v2 definitions cannot be run by this version yet".to_string()
            } else {
                "target: missing".to_string()
            }));
        };
        if !sysemble_api::is_work_relative_path(target_path) {
            return Err(ApiError::invalid(format!(
                "target: `{target_path}` must be a path under /work (not absolute, no `..`)"
            )));
        }
        let target_text = self.read_definition(&record.repo.host, target_path)?;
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

        // One self-test at a time in a workspace. The place is taken here
        // and given back when the job's function is dropped — whether it ran
        // or not.
        let place = self
            .checks
            .take(name.clone())
            .map_err(|occupied| match occupied.0 {
                Some(job) => ApiError::new(
                    ErrorCode::SysembleBusy,
                    format!("workspace `{name}` already has a self-test running: job {job}"),
                )
                .with_next(format!(
                    "wait for it, or cancel it: sysemble job wait {job}"
                )),
                None => ApiError::new(
                    ErrorCode::SysembleBusy,
                    format!("workspace `{name}` has a self-test that is just starting"),
                )
                .with_next(format!("see which: sysemble job list {name}")),
            })?;
        let supervisor = Arc::clone(self);
        let (env, owner) = (name.clone(), session.to_string());
        let held = place.guard();
        let job = self
            .jobs
            .spawn_host_judged(KIND, Some(name), session, move |job| {
                let _held = held;
                Ok(supervisor.run_check(&env, &owner, &definition, &target_text, repeat, &job))
            })?;
        place.named(&job);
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
        let site = WorkspaceSite {
            supervisor: self,
            name,
            session,
        };
        let bench = SiteBench {
            site: &site,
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

/// Where the target of a self-test is: in this workspace (design 0013
/// §3.2). Every call goes the way an agent's `target.*` call goes — the
/// workspace is resolved, must be ready, is held for the call.
struct WorkspaceSite<'a> {
    supervisor: &'a Supervisor,
    name: &'a str,
    session: &'a str,
}

impl Site for WorkspaceSite<'_> {
    fn with<T>(
        &self,
        action: impl FnOnce(&Target<'_>, u64) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        self.supervisor
            .with_target(Some(self.name), self.session, KIND, |target, record| {
                action(target, record.memory_mb)
            })
    }

    fn reach<T>(
        &self,
        reaching: Reaching<'_>,
        run: impl FnOnce(&Target<'_>, &Reach) -> Result<T, reach::Outcome>,
    ) -> Result<T, (ApiError, About)> {
        self.supervisor
            .reach_target_told(Some(self.name), self.session, KIND, reaching, run)
    }

    fn recognizer(&self) -> Arc<dyn Recognizer> {
        self.supervisor.recognizer()
    }

    fn reading(&self) -> Arc<LastReading> {
        self.supervisor.reading_of(self.name)
    }

    fn store(&self) -> TargetStore {
        TargetStore::new(&self.supervisor.targets_root(), self.name)
    }

    fn out_path(&self, dst: &str) -> Result<String, reach::Outcome> {
        // Back into the workspace's shared directory.
        reach::work_path("dst", dst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The power-cut procedure of the real-machine suite is a template in
    /// the repository; filled in, it must be a definition that can be run.
    #[test]
    fn the_power_cut_template_is_a_runnable_definition_once_filled_in() {
        let template = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tools/e2e/fixtures/m2/checks/power-cut.yaml.in"),
        )
        .expect("the template is in the repository");
        let text = template
            .replace("@TARGET@", "m2/target.yaml")
            .replace("@WRITER@", "m2/seq-writer.sh")
            .replace("@AFTER_S@", "13");
        assert!(!text.contains('@'), "something was left to fill in: {text}");
        let definition = parse_check(text.as_bytes()).expect("it parses");
        let target = crate::target::service::parse_definition(
            b"apiVersion: sysemble.dev/target/v1\nimage: m2/cloud.qcow2\narch: x86_64\naccess:\n  ssh:\n    user: tester\n    password: test-only-password\n",
        )
        .expect("a target one can log in to");
        assert_eq!(definition.problems(&target), Vec::<String>::new());
        assert_eq!(definition.target.as_deref(), Some("m2/target.yaml"));
        assert_eq!(definition.referenced_files(), ["m2/seq-writer.sh"]);
        assert_eq!(definition.steps.len(), 9);
        // The cut is the sixth step, and the file is read in the ninth: the
        // program that judges the cut from the evidence goes by these.
        assert_eq!(definition.steps[5].kind(), sysemble_api::StepKind::Fault);
        assert_eq!(definition.steps[8].kind(), sysemble_api::StepKind::Assert);
    }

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
