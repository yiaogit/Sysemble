//! `bisect.run`: the first commit on a first-parent line whose sealed
//! verdict fails (contract N13; design 0015).
//!
//! The method answers what can be told at once (§1) and starts a job. The
//! job prepares a source directory in the workspace, lists the candidates
//! there, and then takes one step at a time: check the commit out clean,
//! build it in the workspace, look at the files the definitions name in
//! that directory, wait for the verifier, and judge — the same verdict as
//! `verify.run`, read from the step's source directory (the input root of
//! N9) and labelled with the commit. [`Search`] decides which commit comes
//! next and when to stop.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sysemble_api::{
    Actor, ApiError, BisectClass, BisectLabel, BisectResult, BisectRunParams, BisectStatus,
    BisectStep, CheckRunStarted, ErrorCode, Reason, TargetDefinition, Verdict,
    BISECT_BUILD_TIMEOUT_DEFAULT_S, BISECT_CANDIDATES_MAX,
};

use super::audits::wants_openscap;
use super::peers::{kept_for_reader, kept_for_verdict};
use super::verdicts::{
    not_an_input, verifier_memory_mb, wanted, Definitions, DefinitionsEntry, Plan, Tag,
};
use super::Supervisor;
use crate::artifacts::{self, TakeError};
use crate::bisect::workbench::{source_below, tail_of, tail_with, BisectOf, WorkError, Workbench};
use crate::bisect::{At, Ending, Next, Search};
use crate::jobs::{HostJobContext, Judged};
use crate::target::peer::reader;
use crate::target::peer::room::Room;

const KIND: &str = "bisect.run";

/// How often a step waiting for the verifier looks again.
const WAIT_STEP: Duration = Duration::from_secs(1);

/// What the method worked out and the job keeps for every step.
struct Fixed {
    workspace: String,
    actor: Actor,
    /// The definitions read once at the start, and the files they name; its
    /// `below` is set for each step.
    plan: Plan,
    good: String,
    bad: String,
    build: String,
    build_timeout: Duration,
}

/// How the steps ended, short of an error.
struct Finished {
    good: String,
    line: Vec<String>,
    search: Search,
    /// `None` when the job was cancelled.
    ending: Option<Ending>,
}

/// One step done.
struct Stepped {
    step: BisectStep,
    /// It reached a verdict.
    judged: bool,
    /// The job was cancelled during it.
    cancelled: bool,
}

impl Supervisor {
    /// `bisect.run`: the preconditions of N13, in its order (design 0015
    /// §1), then the job.
    pub fn bisect_run(
        self: &Arc<Self>,
        params: &BisectRunParams,
        session: &str,
        actor: Actor,
    ) -> Result<CheckRunStarted, ApiError> {
        // Who controls the workspace was asked by the dispatcher already.
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let (record, _access) = self.ready_access(&name)?;
        if record.repo.host.is_empty()
            || !crate::nodes::repo::has_git_dir(Path::new(&record.repo.host))
        {
            return Err(ApiError::invalid(format!(
                "workspace `{name}` shares no directory with a `.git` directory in it; a bisection lists and checks out commits there"
            )));
        }
        let Definitions {
            check_text,
            definition,
            targets,
        } = self.read_definitions(&record.repo.host, &params.file, DefinitionsEntry::BisectRun)?;
        if !definition.matrix.is_empty() {
            return Err(ApiError::invalid(format!(
                "the check definition `{}` cannot be used for a bisection: it has a matrix, and each step of a bisection is one verdict with one piece of evidence; write the values of the one cell into the definition instead",
                params.file
            )));
        }
        // The disks and declarations are each step's own; what looks at them
        // is not.
        if definition.audits().next().is_some() {
            self.reader_image(wants_openscap(&definition))?;
        }
        let parsed: Vec<TargetDefinition> =
            targets.values().map(|(_, target)| target.clone()).collect();
        let wanted = wanted(parsed.iter(), &definition);
        let repeat = params.repeat.unwrap_or_else(|| definition.repeat());

        // One bisection at a time in a workspace.
        let place = self
            .bisects
            .take(name.clone())
            .map_err(|occupied| match occupied.0 {
                Some(job) => ApiError::new(
                    ErrorCode::SysembleBusy,
                    format!("workspace `{name}` already has a bisection running: job {job}"),
                )
                .with_next(format!(
                    "wait for it, or cancel it: sysemble job wait {job}"
                )),
                None => ApiError::new(
                    ErrorCode::SysembleBusy,
                    format!("workspace `{name}` has a bisection that is just starting"),
                )
                .with_next(format!("see which: sysemble job list {name}")),
            })?;
        let fixed = Fixed {
            workspace: name.clone(),
            actor,
            plan: Plan {
                workspace: name.clone(),
                running: true,
                shared_root: PathBuf::from(&record.repo.host),
                below: String::new(),
                check_text,
                check_file: Some(params.file.clone()),
                definition,
                targets,
                wanted,
                repeat,
                after: None,
            },
            good: params.good.clone(),
            bad: params.bad.clone(),
            build: params.build.clone(),
            build_timeout: Duration::from_secs(
                params
                    .build_timeout
                    .unwrap_or(BISECT_BUILD_TIMEOUT_DEFAULT_S),
            ),
        };
        let supervisor = Arc::clone(self);
        let held = place.guard();
        let job = self
            .jobs
            .spawn_host_judged(KIND, Some(name), session, move |job| {
                let _held = held;
                supervisor.run_bisect(&fixed, &job)
            })?;
        place.named(&job);
        Ok(CheckRunStarted { job })
    }

    /// The workspace side of a bisection: the stand-in of the tests, or the
    /// workspace itself.
    fn bisect_workbench(self: &Arc<Self>, of: BisectOf) -> Box<dyn Workbench> {
        match &self.config.bisect_workbench {
            Some(maker) => maker.make(&of),
            None => Box::new(super::bisect_guest::GuestWorkbench::new(
                Arc::clone(self),
                of,
            )),
        }
    }

    /// The job behind `bisect.run`.
    fn run_bisect(
        self: &Arc<Self>,
        fixed: &Fixed,
        job: &HostJobContext,
    ) -> Result<Judged, ApiError> {
        // A verifier that can never fit beside this workspace would be
        // waited for for ever (design 0015 §5.3). Only the workspace itself
        // counts here: other workspaces and peer targets can be stopped, and
        // whether there is room now is asked before each step.
        let reader_mb = Self::bisect_reader_mb(fixed);
        let verifier_mb = self.bisect_verifier_mb(fixed) + reader_mb;
        let own_mb = self
            .record(&fixed.workspace)
            .map(|record| record.memory_mb)
            .unwrap_or(0);
        super::budget::check(
            self.config.limits,
            &[(fixed.workspace.as_str(), own_mb)],
            verifier_mb,
        )
        .map_err(|error| {
            let with_reader = match reader_mb {
                0 => "",
                _ => " with the machine that reads their disks",
            };
            ApiError::new(
                error.code,
                format!(
                    "the verifier of these definitions{with_reader} ({verifier_mb} MiB) never fits beside workspace `{}` ({own_mb} MiB): {}",
                    fixed.workspace, error.message
                ),
            )
        })?;

        let bench = self.bisect_workbench(BisectOf {
            workspace: fixed.workspace.clone(),
            job: job.job.clone(),
            shared_root: fixed.plan.shared_root.clone(),
            actor: fixed.actor,
        });
        let mut steps: Vec<BisectStep> = Vec::new();
        let finished = self.bisect_steps(&*bench, fixed, job, &mut steps);

        // Cleaning up, whatever happened — unless the user controls the
        // workspace, which is then not touched again (§7).
        let below = source_below(&job.job);
        let directory = format!("/work/{}", below.trim_end_matches("/src"));
        let user_in_control =
            matches!(&finished, Err(error) if error.code == ErrorCode::SysembleUserInControl);
        let leftover = if user_in_control {
            Some(format!(
                "{directory} was left in the workspace: the user controls it"
            ))
        } else {
            match bench.remove() {
                Ok(()) => None,
                Err(error) => Some(format!(
                    "{directory} was left in the workspace: {}",
                    error.into_api(&fixed.workspace).message
                )),
            }
        };

        let finished = match finished {
            Ok(finished) => finished,
            Err(error) => {
                let mut message = error.message.clone();
                if !steps.is_empty() {
                    message.push_str(&format!(
                        "; {} step(s) done before it ({}), their evidence: sysemble evidence list --job {}",
                        steps.len(),
                        steps
                            .iter()
                            .map(|step| format!(
                                "{} {}",
                                short(&step.commit),
                                class_name(step.class)
                            ))
                            .collect::<Vec<_>>()
                            .join(", "),
                        job.job
                    ));
                }
                if let Some(leftover) = &leftover {
                    message.push_str(&format!("; {leftover}"));
                }
                return Err(ApiError::new(error.code, message).with_next(format!(
                    "the evidence of the steps done: sysemble evidence list --job {}",
                    job.job
                )));
            }
        };

        let commit = |index: usize| finished.line[index].clone();
        let named = |range: std::ops::RangeInclusive<usize>| range.map(commit).collect::<Vec<_>>();
        let last_good = |index: Option<usize>| Some(index.map_or(finished.good.clone(), commit));
        let (status, first_bad, last_good, remaining, exit_code) = match &finished.ending {
            Some(Ending::Found {
                first_bad,
                last_good: lg,
            }) => (
                BisectStatus::Found,
                Some(commit(*first_bad)),
                last_good(*lg),
                Vec::new(),
                0,
            ),
            Some(Ending::Ambiguous {
                remaining,
                last_good: lg,
            }) => (
                BisectStatus::Ambiguous,
                Some(commit(*remaining.start())),
                last_good(*lg),
                named(remaining.clone()),
                2,
            ),
            Some(Ending::EndpointsInvalid) => {
                (BisectStatus::EndpointsInvalid, None, None, Vec::new(), 1)
            }
            None => (
                BisectStatus::Cancelled,
                None,
                None,
                finished.search.remaining().map(named).unwrap_or_default(),
                2,
            ),
        };
        let result = BisectResult {
            status,
            first_bad,
            last_good,
            remaining,
            candidates: finished.line.len() as u32,
            steps,
            leftover,
        };
        let _ = job.progress(&format!(
            "bisection {}{}",
            status_name(status),
            result
                .first_bad
                .as_deref()
                .map(|first| format!(": first bad {}", short(first)))
                .unwrap_or_default()
        ));
        Ok(Judged {
            result: serde_json::to_value(&result)
                .map_err(|error| ApiError::internal(error.to_string()))?,
            exit_code,
            stopped_on_request: status == BisectStatus::Cancelled,
        })
    }

    /// The source directory, the candidates, then the steps until the
    /// search is done or the job is cancelled.
    fn bisect_steps(
        self: &Arc<Self>,
        bench: &dyn Workbench,
        fixed: &Fixed,
        job: &HostJobContext,
        steps: &mut Vec<BisectStep>,
    ) -> Result<Finished, ApiError> {
        let say = |line: &str| {
            let _ = job.progress(line);
        };
        let work = |error: WorkError| error.into_api(&fixed.workspace);

        bench.prepare().map_err(work)?;
        let resolve = |rev: &str, which: &str| -> Result<String, ApiError> {
            bench.resolve(rev).map_err(work)?.ok_or_else(|| {
                ApiError::invalid(format!(
                    "{which}: `git` in workspace `{}` does not know `{rev}` as a commit",
                    fixed.workspace
                ))
            })
        };
        let good = resolve(&fixed.good, "good")?;
        let bad = resolve(&fixed.bad, "bad")?;
        if good == bad {
            return Err(ApiError::invalid(format!(
                "good and bad are the same commit, {good}"
            )));
        }
        if !bench.is_ancestor(&good, &bad).map_err(work)? {
            return Err(ApiError::invalid(format!(
                "bad ({bad}) is not a descendant of good ({good})"
            )));
        }
        let mut line = bench
            .first_parent_line(&good, &bad, BISECT_CANDIDATES_MAX + 1)
            .map_err(work)?;
        if line.len() > BISECT_CANDIDATES_MAX {
            return Err(ApiError::invalid(format!(
                "there are more than {BISECT_CANDIDATES_MAX} commits between good and bad along the first parents"
            )));
        }
        line.reverse();
        if line.last() != Some(&bad) {
            return Err(work(WorkError::Malformed(format!(
                "the first-parent line from {good} to {bad} does not end at {bad}"
            ))));
        }
        if bench.first_parent(&line[0]).map_err(work)?.as_deref() != Some(good.as_str()) {
            return Err(ApiError::invalid(format!(
                "good ({good}) is not on the first-parent line of bad ({bad}): it came in through a merge; give a good commit on that line"
            )));
        }
        say(&format!(
            "{} candidate(s) from {} to {}",
            line.len(),
            short(&good),
            short(&bad)
        ));

        let mut search = Search::new(line.len());
        loop {
            if job.cancelled() {
                return Ok(Finished {
                    good,
                    line,
                    search,
                    ending: None,
                });
            }
            let at = match search.next() {
                Next::Done(ending) => {
                    return Ok(Finished {
                        good,
                        line,
                        search,
                        ending: Some(ending),
                    })
                }
                Next::Try(at) => at,
            };
            let commit = match at {
                At::GoodEnd => good.clone(),
                At::Candidate(index) => line[index].clone(),
            };
            let stepped = self.bisect_step(bench, fixed, job, steps.len() as u32 + 1, &commit)?;
            search.record(at, stepped.step.class, stepped.judged);
            say(&format!(
                "step {}: {} {}{}",
                steps.len() + 1,
                short(&commit),
                class_name(stepped.step.class),
                search
                    .remaining()
                    .map(|range| format!(", {} left", range.count()))
                    .unwrap_or_default()
            ));
            steps.push(stepped.step);
            if stepped.cancelled {
                return Ok(Finished {
                    good,
                    line,
                    search,
                    ending: None,
                });
            }
        }
    }

    /// One step: check out, build, look at the inputs, wait for the
    /// verifier, judge (design 0015 §3.3, §4).
    fn bisect_step(
        self: &Arc<Self>,
        bench: &dyn Workbench,
        fixed: &Fixed,
        job: &HostJobContext,
        number: u32,
        commit: &str,
    ) -> Result<Stepped, ApiError> {
        let say = |line: &str| {
            let _ = job.progress(line);
        };
        let begun = Instant::now();
        let work = |error: WorkError| error.into_api(&fixed.workspace);
        let subject = bench.subject(commit).map_err(work)?;
        say(&format!("step {number}: {} {subject}", short(commit)));
        let skipped = |build_exit: Option<i32>, build_ms: u64, tail: String| BisectStep {
            commit: commit.to_string(),
            subject: subject.clone(),
            build_exit,
            build_ms,
            build_output_tail: tail,
            evidence: None,
            verdict: None,
            reason: None,
            class: BisectClass::Skipped,
            elapsed_ms: super::checks::millis(begun),
            verdict_ms: 0,
        };

        if let Err(output) = bench.check_out(commit).map_err(work)? {
            say(&format!("step {number}: the check-out did not work"));
            return Ok(Stepped {
                step: skipped(None, 0, tail_of(output.as_bytes())),
                judged: false,
                cancelled: false,
            });
        }
        let cancelled = || job.cancelled();
        let built = bench
            .build(&fixed.build, commit, fixed.build_timeout, &cancelled)
            .map_err(work)?;
        say(&format!(
            "step {number}: build {} in {:.1} s",
            match (built.exit, built.timed_out, built.stopped) {
                (_, _, true) => "stopped".to_string(),
                (_, true, _) => "ran out of time".to_string(),
                (Some(code), _, _) => format!("exited {code}"),
                (None, _, _) => "was ended by a signal".to_string(),
            },
            built.ms as f64 / 1000.0
        ));
        if built.stopped || job.cancelled() {
            return Ok(Stepped {
                step: skipped(built.exit, built.ms, built.tail),
                judged: false,
                cancelled: true,
            });
        }
        if !built.succeeded() {
            return Ok(Stepped {
                step: skipped(built.exit, built.ms, built.tail),
                judged: false,
                cancelled: false,
            });
        }

        // What the definitions name, in this step's source directory.
        let mut plan = fixed.plan.clone();
        plan.below = source_below(&job.job);
        plan.running = self
            .record(&fixed.workspace)
            .is_some_and(|record| record.is_active());
        for one in &plan.wanted {
            let looked =
                artifacts::look(&plan.shared_root, &plan.source(&one.path)).and_then(|seen| {
                    if seen.size > one.limit {
                        Err(TakeError::TooLarge {
                            size: seen.size,
                            limit: one.limit,
                        })
                    } else {
                        Ok(seen)
                    }
                });
            if let Err(error) = looked {
                let why = not_an_input(one, &error).message;
                say(&format!("step {number}: no usable input: {why}"));
                return Ok(Stepped {
                    step: skipped(
                        built.exit,
                        built.ms,
                        tail_with(&built.tail, &format!("[sysemble] {why}")),
                    ),
                    judged: false,
                    cancelled: false,
                });
            }
        }

        // A declaration that was not one yet at this commit is no reason to
        // give up the bisection either.
        let place = |path: &str| plan.source(path);
        if let Some(why) = self.declarations_problem(&plan.definition, &plan.shared_root, &place) {
            say(&format!("step {number}: no usable input: {why}"));
            return Ok(Stepped {
                step: skipped(
                    built.exit,
                    built.ms,
                    tail_with(&built.tail, &format!("[sysemble] {why}")),
                ),
                judged: false,
                cancelled: false,
            });
        }

        // The verifier, when it is free and fits.
        let judging = Instant::now();
        let Some(held) = self.wait_for_verifier(fixed, job)? else {
            return Ok(Stepped {
                step: skipped(built.exit, built.ms, built.tail),
                judged: false,
                cancelled: true,
            });
        };
        let tag = Tag {
            name: format!("{}-{number}", job.job),
            bisect: Some(BisectLabel {
                job: job.job.clone(),
                commit: commit.to_string(),
                commit_source: "workspace".to_string(),
            }),
        };
        let judged = self.verdict_of(&plan, job, &tag);
        drop(held);
        let verdict_ms = super::checks::millis(judging);
        let result = match judged {
            Ok(result) => result,
            Err(error) if error.code == ErrorCode::SysembleCancelled && job.cancelled() => {
                return Ok(Stepped {
                    step: skipped(built.exit, built.ms, built.tail),
                    judged: false,
                    cancelled: true,
                });
            }
            Err(error) => return Err(error),
        };
        let cancelled = result.reason == Some(Reason::Cancelled);
        let class = match result.verdict {
            _ if cancelled => BisectClass::Skipped,
            Verdict::Pass => BisectClass::Good,
            Verdict::Fail => BisectClass::Bad,
            Verdict::Inconclusive => BisectClass::Skipped,
        };
        say(&format!(
            "step {number}: verdict {} ({})",
            verdict_name(result.verdict),
            result.evidence.as_deref().unwrap_or("no evidence")
        ));
        Ok(Stepped {
            step: BisectStep {
                commit: commit.to_string(),
                subject,
                build_exit: built.exit,
                build_ms: built.ms,
                build_output_tail: built.tail,
                evidence: result.evidence.clone(),
                verdict: Some(result.verdict),
                reason: result.reason,
                class,
                elapsed_ms: super::checks::millis(begun),
                verdict_ms,
            },
            judged: true,
            cancelled,
        })
    }

    /// The memory of the machine that looks at the disks, when the check
    /// wants any looked at.
    fn bisect_reader_mb(fixed: &Fixed) -> u64 {
        match fixed.plan.definition.audits().next() {
            Some(_) => reader::MEMORY_MB,
            None => 0,
        }
    }

    /// The memory a verifier of the bisection's definitions takes.
    fn bisect_verifier_mb(&self, fixed: &Fixed) -> u64 {
        verifier_memory_mb(
            fixed
                .plan
                .targets
                .values()
                .map(|(_, target)| target.memory_mb())
                .sum(),
        )
    }

    /// Wait until the verdict's place is free, no comparison uses the
    /// verifier and the verifier fits; then hold the place and the memory
    /// (given back in the other order), that of the machine that looks at
    /// the disks included. `None` when the job was cancelled while waiting
    /// (design 0015 §5.2).
    #[allow(clippy::type_complexity)]
    fn wait_for_verifier(
        &self,
        fixed: &Fixed,
        job: &HostJobContext,
    ) -> Result<Option<(Room, Option<Room>, super::slots::Guard<()>)>, ApiError> {
        let memory_mb = self.bisect_verifier_mb(fixed);
        let room_for_both = || {
            // The reader's first: the verifier's is what is left beside it.
            let reader = (Self::bisect_reader_mb(fixed) > 0)
                .then(|| self.reader_room(true))
                .transpose()?;
            self.verifier_room(memory_mb).map(|room| (room, reader))
        };
        let mut said: Option<String> = None;
        loop {
            if job.cancelled() {
                return Ok(None);
            }
            let waiting = match self.verdict.take(()) {
                Err(occupied) => match occupied.0 {
                    Some(other) => format!("a verdict is running: job {other}"),
                    None => "a verdict is just starting".to_string(),
                },
                Ok(place) => {
                    if crate::runner::active_count(self.home()) > 0 {
                        "a comparison (`env diff`) is using the verifier".to_string()
                    } else {
                        match room_for_both() {
                            Err(error) => {
                                format!("no room for the verifier yet: {}", error.message)
                            }
                            Ok((room, reader)) => {
                                kept_for_verdict(&room, &job.job);
                                if let Some(reader) = &reader {
                                    kept_for_reader(reader, &job.job);
                                }
                                let guard = place.guard();
                                place.named(&job.job);
                                return Ok(Some((room, reader, guard)));
                            }
                        }
                    }
                }
            };
            if said.as_deref() != Some(waiting.as_str()) {
                let _ = job.progress(&format!("waiting for the verifier: {waiting}"));
                said = Some(waiting);
            }
            std::thread::sleep(WAIT_STEP);
        }
    }
}

/// The first twelve characters of a commit id.
fn short(commit: &str) -> &str {
    &commit[..commit.len().min(12)]
}

fn class_name(class: BisectClass) -> &'static str {
    match class {
        BisectClass::Good => "good",
        BisectClass::Bad => "bad",
        BisectClass::Skipped => "skipped",
    }
}

fn verdict_name(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Pass => "pass",
        Verdict::Fail => "fail",
        Verdict::Inconclusive => "inconclusive",
    }
}

fn status_name(status: BisectStatus) -> &'static str {
    match status {
        BisectStatus::Found => "found",
        BisectStatus::Ambiguous => "ambiguous",
        BisectStatus::EndpointsInvalid => "endpoints_invalid",
        BisectStatus::Cancelled => "cancelled",
    }
}
